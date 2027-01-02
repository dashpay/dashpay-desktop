//! A move of the Shielded balance to the wallet's own Dash wallet or
//! Platform address that takes more notes than one transition carries
//! ([`bound::max_notes`]): one transfer of up to [`MAX_TRANSITIONS`]
//! transitions, quoted, reviewed and authorised once.
//!
//! The balance is every account the library spends from
//! (`ShieldedLib::spend_sources`): account 0, then each identity's tip
//! account. Each transition spends one account's notes, and its record
//! names that account ([`MoveStep::account`]): its quote, its check and its
//! send read that account alone, never another.
//!
//! The plan is the library's own largest-first selection
//! ([`bound::select`]) run once per transition over the notes of its
//! account left by the transitions before it. An amount one transition of
//! some account carries is one transition of the first such account, as the
//! ordinary spend picks (`shielded_pool::spend_fee`), and the move is that
//! ordinary spend, unchanged. A larger one is the fewest transitions that
//! reach it, chosen across every account (the ones that move the most),
//! laid out account 0's first, then each tip account's. Every transition
//! but the last spends its notes whole: a change note is the library's only
//! once a pass finds it, and would change a later transition's selection.
//! So an amount that would leave its last transition under the minimum (an
//! amount within Platform's withdrawal minimum, about 1,190 duffs, above
//! where one transition's notes end) is refused at the quote with the most
//! under it that moves; a move to a Platform address never is (its minimum
//! is a credit). Max counts a transition only when it moves at least the
//! minimum and a duff, so Max in whole duffs always plans. The quote is the
//! plan's totals: what arrives, the sum of every transition's fee, and a
//! grant of both.
//!
//! The move is a durable record in the wallet's local settings scope
//! (`shielded-move:<id>`, JSON of version [`RECORD_V`]; a backup carries
//! none, so a restore revives no move), written under the spend's hold
//! before the first transition is handed to the library. It keeps each
//! transition's account, amount, fee and the nullifiers of its notes, and
//! a tag over them ([`MoveRecord::tag`]): a MAC under a key the lease's
//! shielded spend key derives from the seed for move records alone
//! ([`dw_vault::ShieldedSpendKey::move_record_tag`]), the same from a
//! lease's own key as from the vault's. A start tags its record once its
//! first transition's lease is begun; a finish checks the tag under the
//! lease its grant begins, before its first transition is handed off. A
//! record whose tag does not verify never runs: it is marked
//! (`shielded-move-forged:<id>`) and reads unreadable from then on. A record
//! with no tag, of another version (version 1, which no tag covered,
//! included), or whose step count or totals are out of bounds
//! ([`MoveRecord::totals`]) reads unreadable at once. An unreadable record
//! holds no note: what it planned stays in Shielded, free for a new move.
//! The tag covers what the review fixed (the destination, each
//! transition's account, amount, fee and notes), not what a run notes as it
//! goes: what a writer of the record can still do is mark a step otherwise
//! (display only, and the notes decide each step's state), or undo a
//! dismissal or the opening flag of a move that was reviewed and tagged,
//! which then runs only as reviewed. A transition
//! signs only when the record's address is the wallet's own, the fee of its
//! notes is still the reviewed fee, and the selection under its hold is
//! exactly those notes and that amount ([`pool::arm_checked`]). An address
//! not the wallet's or another fee stops the move before that transition
//! is signed; another selection with every one of its notes still free (a
//! note received since: the library chooses its notes itself) leaves it
//! unfinished. The notes are the transition's identity across a restart: a
//! transition whose notes are no longer free is never sent again, and a
//! transition whose notes all read free never reached the library, or
//! Platform refuses its nullifiers.
//!
//! A transition's state is derived on every read, from its note and the
//! notes now:
//! - noted done, or (handed off) every note spent: done;
//! - handed off and no note free: pending (the library finishes it);
//! - every note free: ready;
//! - otherwise blocked: a note was spent by something else.
//!
//! "Handed off and every note spent" is this move's own transition: every
//! spend of the wallet selects its notes in [`pool::arm_checked`] (or the
//! pool-funded create) under the wallet's lock, after
//! [`settle_for_spend`] notes planned again each handed-off transition
//! whose notes read free. A handed-off transition's notes are so never
//! free to another spend: they are held for it, or it is planned again
//! first.
//!
//! The move is done when every transition is; pending while one is; while
//! the first not done is ready and the move was not dismissed, unfinished
//! ([`DashPay::shielded_move_finish`] runs the rest, under a grant of at
//! least what is left of the reviewed total); else stopped, with what
//! moved. A new move's opening transition handed off with its outcome not
//! noted and its notes free never went: the move reads stopped. A listing
//! while a move or a finish of the wallet runs reads any handed-off
//! transition whose notes read free pending: it may be with the library. A
//! record that does not read as this build's is shown unreadable and never
//! acted on.
//!
//! [`DashPay::shielded_move_finish`]: super::dashpay::DashPay

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, PoisonError};

use dpp::version::PlatformVersion;
use platform_wallet::PlatformWalletError;
use platform_wallet::wallet::shielded::ShieldedNote;
use platform_wallet::wallet::shielded::note_selection::ShieldedFeeKind;
use serde::{Deserialize, Serialize};

use super::errors::{PlatformError, ShieldedError};
use super::flows::{BudgetPurpose, FlowKind};
use super::incoming::{HandedStep, MovePurchase, PurchaseLink, still_stops};
use super::lease::{Lease, LeaseError};
use super::payment_sync::{MovePurpose, ReviewedMove};
use super::registration::grant_cap;
use super::registration_flow::CREDITS_PER_DUFF;
use super::shielded::{
    ShieldedPendingReason, ShieldedSpendOutcome, ShieldedSpendQuote, ShieldedSpendState,
    UnresolvedSpend, UnshieldToPlatformOutcome,
};
use super::shielded_bound as bound;
use super::shielded_pool::{self as pool, MEMO_BYTES, ShieldedLib, To};
use super::withdrawal::{Rules, expected_duffs};
use crate::{EngineError, NetworkSession, WalletId};

/// The most transitions one move plans under a lease that signs with the
/// vault's key (the vault unlocked, or unencrypted), which has no key
/// lifetime of its own: 144 notes, at about 21 s each about eight and a
/// half minutes, the wallet's shielded lock held throughout. A balance in
/// more notes than that moves in more moves ([`ShieldedMost::rest`]).
pub const MAX_TRANSITIONS: usize = 24;

/// The most transitions one move plans when its lease holds its own copy of
/// the key (a locked vault opened for the payment alone: passphrase, PIN,
/// Touch ID or Windows Hello), whose key lapses 120 s after the redemption
/// (`LeaseConfig::key_ttl`). Measured on testnet at protocol 15
/// (2026-12-13): a transition of six notes takes 17.5 to 24.0 s, about 21 s,
/// hold and pass included; one of a single note about 8 s. A transition
/// that is armed before the key lapses completes (its keys are out), so the
/// arms fall at 0, 21, 42, 63 and 84 s; a sixth, at about 105 s, is too
/// close to 120 s on a slow day, and one armed after it is refused, leaving
/// the move unfinished for a second authorisation.
pub const MAX_TRANSITIONS_OWN_KEY: usize = 5;

/// Settings key prefix, in its wallet's local scope, of the gift card payment
/// a move is made for ([`MovePurchase::key_of`]). A row of its own with all of
/// it in the key: an older app that finishes the move writes the record
/// without what it does not know, and leaves this row (#2688).
const PURCHASE_PREFIX: &str = "shielded-move-purchase:";

/// Settings key prefix of a move record in its wallet's local scope.
pub(crate) const MOVE_PREFIX: &str = "shielded-move:";

/// Settings key prefix of a record of another version the user left.
const LEFT_PREFIX: &str = "shielded-move-left:";

/// Settings key prefix of a record whose tag did not verify: it reads
/// unreadable from then on.
const FORGED_PREFIX: &str = "shielded-move-forged:";

/// The version of the record this build writes and acts on: 2, tagged
/// ([`MoveRecord::tag`]). Version 1 had no tag; it reads unreadable.
pub const RECORD_V: u32 = 2;

/// A finished or dismissed record is kept this long, for History.
const KEEP_SECS: u64 = 30 * 24 * 3600;

/// Where a move goes: the wallet's own Dash wallet (a withdrawal to a fresh
/// receive address) or its own Platform address (an unshield).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShieldedMoveTo {
    Core,
    Platform,
}

impl ShieldedMoveTo {
    fn kind(self) -> ShieldedFeeKind {
        match self {
            Self::Core => ShieldedFeeKind::Withdrawal,
            Self::Platform => ShieldedFeeKind::Unshield,
        }
    }
}

/// Which spend [`DashPay::shielded_most`] reads the most of.
///
/// [`DashPay::shielded_most`]: super::dashpay::DashPay
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShieldedSpendKind {
    Send,
    Core,
    Platform,
}

impl ShieldedSpendKind {
    fn fee_kind(self) -> ShieldedFeeKind {
        match self {
            Self::Send => ShieldedFeeKind::Base,
            Self::Core => ShieldedFeeKind::Withdrawal,
            Self::Platform => ShieldedFeeKind::Unshield,
        }
    }
}

/// The most a spend moves out of the Shielded balance now, fee out, in
/// credits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShieldedMost {
    /// In one transition.
    pub one: u64,
    /// `one` takes every spendable note.
    pub one_every: bool,
    /// In up to [`MAX_TRANSITIONS`] transitions (a move to Core or Platform).
    pub whole: u64,
    /// `whole` takes every spendable note.
    pub whole_every: bool,
    /// What later moves would move after `whole` (Core, Platform; 0 for
    /// Send): what transitions of every note move with no ceiling, less
    /// `whole`. 0 when `whole` takes every note that moves. Never more than
    /// they move: a note over one withdrawal's limit counts that limit, its
    /// change none.
    pub rest: u64,
    /// The spendable balance.
    pub spendable: u64,
}

/// A transition's amount and Platform's fee for it, and its first and
/// nullifier-identified notes, as the move's record keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MoveStep {
    /// The account its notes are of: account 0, or an identity's tip
    /// account. Its quote, its check and its send read that account alone.
    /// A record written before the field planned account 0 alone, and reads
    /// as 0.
    #[serde(default)]
    pub account: u32,
    pub credits: u64,
    pub fee: u64,
    /// The nullifiers of the notes it spends, hex, sorted.
    pub notes: Vec<String>,
    pub noted: StepNote,
    /// Its activity row's id, hex, once it was handed off and the library
    /// recorded one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity: Option<String>,
}

impl MoveStep {
    /// What it takes out of the pool: what it moves and its fee.
    pub(crate) fn gross(&self) -> u64 {
        self.credits.saturating_add(self.fee)
    }
}

/// What the record knows of a transition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum StepNote {
    /// Not handed to the library.
    Planned,
    /// Handed to the library; its outcome was not noted (it runs, or the
    /// app stopped meanwhile).
    Sending,
    /// Platform executed it.
    Done,
    /// The library could not confirm it and finishes it.
    Pending,
    /// Refused with nothing of it sent (`code`).
    Refused { code: String },
}

/// The record of a move.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MoveRecord {
    /// [`RECORD_V`].
    pub v: u32,
    pub id: String,
    pub to: ShieldedMoveTo,
    /// The address every transition pays.
    pub address: String,
    pub created_at: u64,
    pub steps: Vec<MoveStep>,
    #[serde(default)]
    pub dismissed: bool,
    /// The move's first transition was handed to the library and its
    /// outcome is not noted yet: should its notes read free, it never went,
    /// and the move reads stopped, never unfinished (#2411). A record
    /// written before the field reads `false`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub opening: bool,
    /// The MAC over what the review fixed ([`Signed`]), hex: written by the
    /// start, checked by a finish before its first transition. A record
    /// without one reads unreadable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    /// The gift card payment a move to Core is made for (#2688), which each
    /// of its transitions is linked to: from its own row
    /// ([`PURCHASE_PREFIX`]), not of the record as stored.
    #[serde(skip)]
    pub(super) purchase: Option<MovePurchase>,
}

impl MoveRecord {
    pub fn credits(&self) -> u64 {
        (self.steps.iter()).fold(0u64, |t, s| t.saturating_add(s.credits))
    }

    pub fn fee(&self) -> u64 {
        (self.steps.iter()).fold(0u64, |t, s| t.saturating_add(s.fee))
    }

    /// What arrives and the sum of the fees, when the record is in bounds:
    /// one to [`MAX_TRANSITIONS`] steps, and every amount and fee summed
    /// with no overflow. A record out of them reads unreadable, so the
    /// sums over a read record never overflow.
    pub fn totals(&self) -> Option<(u64, u64)> {
        if self.steps.is_empty() || self.steps.len() > MAX_TRANSITIONS {
            return None;
        }
        let (mut credits, mut fee) = (0u64, 0u64);
        for s in &self.steps {
            credits = credits.checked_add(s.credits)?;
            fee = fee.checked_add(s.fee)?;
        }
        credits.checked_add(fee)?;
        Some((credits, fee))
    }
}

/// What a record's tag covers: what the review fixed, bound to the wallet.
/// Not what a run notes as it goes (each step's note and activity row, the
/// dismissal, the opening flag), which a listing or a dismissal rewrites
/// with no key.
#[derive(Serialize)]
struct Signed<'a> {
    domain: &'static str,
    wallet: String,
    v: u32,
    id: &'a str,
    to: ShieldedMoveTo,
    address: &'a str,
    created_at: u64,
    steps: Vec<(u32, u64, u64, &'a [String])>,
}

fn signed(wallet: WalletId, record: &MoveRecord) -> Result<Vec<u8>, ShieldedError> {
    let signed = Signed {
        domain: "dashwallet-desktop shielded move record",
        wallet: wallet.to_string(),
        v: record.v,
        id: &record.id,
        to: record.to,
        address: &record.address,
        created_at: record.created_at,
        steps: (record.steps.iter())
            .map(|s| (s.account, s.credits, s.fee, s.notes.as_slice()))
            .collect(),
    };
    serde_json::to_vec(&signed).map_err(|e| {
        PlatformError::Internal {
            detail: e.to_string(),
        }
        .into()
    })
}

/// `record`'s tag under `key` ([`MoveRecord::tag`]), hex.
pub(crate) fn tag_of(
    key: &dw_vault::ShieldedSpendKey,
    wallet: WalletId,
    record: &MoveRecord,
) -> Result<String, ShieldedError> {
    let tag = key
        .move_record_tag(&signed(wallet, record)?)
        .map_err(key_error)?;
    Ok(hex::encode(tag))
}

fn key_error(e: dw_vault::SignerError) -> ShieldedError {
    let e = match e {
        dw_vault::SignerError::Locked => LeaseError::Locked,
        _ => LeaseError::Vault("shielded move record key"),
    };
    PlatformError::from(e).into()
}

/// Whether `record`'s tag verifies under `key`; `Err` when the key could
/// not be read (nothing known of the tag).
fn tag_verifies(
    key: &dw_vault::ShieldedSpendKey,
    wallet: WalletId,
    record: &MoveRecord,
) -> Result<bool, ShieldedError> {
    let Some(tag) = record.tag.as_deref().and_then(|t| hex::decode(t).ok()) else {
        return Ok(false);
    };
    key.verify_move_record_tag(&signed(wallet, record)?, &tag)
        .map_err(key_error)
}

/// Where a transition stands, derived ([module doc](self)).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepState {
    Done,
    Pending,
    Ready,
    Blocked,
}

/// Where a move stands, derived ([module doc](self)).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShieldedMoveState {
    Done,
    Pending,
    Unfinished,
    Stopped,
    /// A record that does not read as this build's (another version, no
    /// tag or one that did not verify, out of bounds): shown, never acted
    /// on.
    Unreadable,
}

/// A move as the views and the call's answer show it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShieldedMoveView {
    /// The record's id; `None` for a move of one transition (no record).
    pub id: Option<String>,
    pub to: ShieldedMoveTo,
    /// The address every transition pays.
    pub address: String,
    /// What arrives once every transition is done, in credits.
    pub credits: u64,
    /// The sum of every transition's fee.
    pub fee_credits: u64,
    /// What the done transitions moved (arriving amounts).
    pub moved_credits: u64,
    /// What of the notes of the transitions not done is still free in
    /// Shielded now, in credits.
    pub left_credits: u64,
    /// What is left to sign: the amounts and fees of the transitions not
    /// done, while the move is unfinished; else 0.
    pub remaining_credits: u64,
    /// For a move to Core, what reaches the Dash wallet once every
    /// transition is done, in duffs.
    pub expected_duffs: Option<u64>,
    pub transitions: u32,
    pub done_transitions: u32,
    pub state: ShieldedMoveState,
    pub created_at: u64,
    /// The amount of each transition, in order.
    pub steps: Vec<u64>,
    /// The activity row ids of the transitions handed off: the rows History
    /// groups.
    pub activities: Vec<String>,
    /// An unfinished move's next transition would sign now as reviewed: the
    /// library's own pick for its amount is its notes (a note received
    /// since can take their place until it is spent). Read by the moves;
    /// `false` in a call's answer.
    pub can_finish: bool,
    /// An unfinished move waits for its address to be the wallet's again, as
    /// a sync resolves it ([`views`]); `false` in a call's answer.
    pub resolving: bool,
}

/// What a move call did: the move, and what the last transition left.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShieldedMoveOutcome {
    pub view: ShieldedMoveView,
    /// The shielded balance after.
    pub balance: u64,
    /// The refusal that stopped the move (or left it unfinished), when one
    /// did: its code.
    pub stopped: Option<String>,
    /// For a pending transition, the library's record of it.
    pub unresolved: Option<UnresolvedSpend>,
    pub pending_reason: Option<ShieldedPendingReason>,
    /// A move of one transition to Platform: its `FromShielded` row.
    pub record: Option<String>,
}

/// Per-transition bounds of a move: Platform's withdrawal range for Core,
/// more than nothing for Platform.
#[derive(Debug, Clone, Copy)]
struct Limits {
    min: u64,
    max: u64,
}

fn limits(to: ShieldedMoveTo, version: &PlatformVersion) -> Result<Limits, ShieldedError> {
    Ok(match to {
        ShieldedMoveTo::Core => {
            let rules = Rules::at(version)?;
            Limits {
                min: rules.min,
                max: rules.max,
            }
        }
        ShieldedMoveTo::Platform => {
            super::own_address_end::for_shielded(version)?;
            Limits {
                min: 1,
                max: i64::MAX as u64,
            }
        }
    })
}

fn hex32(n: &[u8; 32]) -> String {
    hex::encode(n)
}

fn sorted_notes<'a>(notes: impl IntoIterator<Item = &'a ShieldedNote>) -> Vec<String> {
    let mut out: Vec<String> = notes.into_iter().map(|n| hex32(&n.nullifier)).collect();
    out.sort_unstable();
    out
}

/// The most one transition moves from `pool` with no change, at most `cap`
/// (Platform's limit for one withdrawal), and how many of its largest notes
/// it spends (the fewest that reach it).
fn most_in_one(
    pool: &[&ShieldedNote],
    max: usize,
    cap: u64,
    kind: ShieldedFeeKind,
    version: &PlatformVersion,
) -> Result<(u64, usize), ShieldedError> {
    let mut values: Vec<u64> = pool.iter().map(|n| n.value).collect();
    values.sort_unstable_by(|a, b| b.cmp(a));
    let (mut sum, mut most, mut taken) = (0u64, 0u64, 0usize);
    for (i, value) in values.into_iter().take(max).enumerate() {
        sum = sum.saturating_add(value);
        let moved = sum.saturating_sub(bound::fee(kind, i + 1, sum, version)?);
        if moved > cap {
            break;
        }
        if moved > most {
            (most, taken) = (moved, i + 1);
        }
    }
    Ok((most, taken))
}

fn unspent(notes: &[ShieldedNote]) -> Vec<&ShieldedNote> {
    let mut pool: Vec<&ShieldedNote> = notes.iter().filter(|n| !n.is_spent).collect();
    pool.sort_by_key(|n| std::cmp::Reverse(n.value));
    pool
}

/// The notes a spend may select, by account: account 0 first, then each
/// tip account (`ShieldedLib::spend_sources`).
pub(crate) type Sources = BTreeMap<u32, Vec<ShieldedNote>>;

/// One account's transitions ([`runs`]).
struct Run {
    /// What each moves, each no more than the one before.
    moves: Vec<u64>,
    /// Whether they take every note.
    every: bool,
    /// Whether the last leaves change: a note that alone moves more than
    /// one withdrawal's limit.
    change: bool,
}

/// What each transition of `kind` moves from one account's `notes`, the
/// most it can with no change, largest notes first, at most `limits.max`
/// (the limit of one withdrawal), at most `transitions` of them: one that
/// would move less than `limits.min` and a duff ([`SLACK`]) ends them. A
/// note so large that it alone moves more than `limits.max` ends them too,
/// as a transition of `limits.max` that leaves change, which only a plan's
/// last transition may: the library selects that note first for any
/// transition of its account, and its change has no nullifier a step could
/// name until the library has it.
fn runs(
    notes: &[ShieldedNote],
    kind: ShieldedFeeKind,
    version: &PlatformVersion,
    limits: Limits,
    transitions: usize,
) -> Result<Run, ShieldedError> {
    let max = bound::max_notes(kind, version)?;
    let mut pool = unspent(notes);
    let mut moves = Vec::new();
    while moves.len() < transitions {
        let (most, taken) = most_in_one(&pool, max, limits.max, kind, version)?;
        if taken == 0 && !pool.is_empty() {
            let (over, _) = most_in_one(&pool[..1], 1, u64::MAX, kind, version)?;
            if over > limits.max {
                moves.push(limits.max);
                return Ok(Run {
                    moves,
                    every: false,
                    change: true,
                });
            }
        }
        if most < limits.min.saturating_add(SLACK) {
            break;
        }
        moves.push(most);
        pool.drain(..taken);
    }
    Ok(Run {
        moves,
        every: pool.is_empty(),
        change: false,
    })
}

/// What an amount shown in whole duffs may fall short of its credits: a
/// transition is counted only when it moves at least the minimum and this
/// much, so Max floored to duffs still leaves its last transition at the
/// minimum.
const SLACK: u64 = CREDITS_PER_DUFF - 1;

type Runs = BTreeMap<u32, Run>;

fn runs_of(
    sources: &Sources,
    kind: ShieldedFeeKind,
    version: &PlatformVersion,
    limits: Limits,
    transitions: usize,
) -> Result<Runs, ShieldedError> {
    (sources.iter())
        .map(|(account, notes)| Ok((*account, runs(notes, kind, version, limits, transitions)?)))
        .collect()
}

/// How many of each account's [`runs`] the `n` transitions that move the
/// most take, at most one of them leaving change (the first account's): a
/// plan has one last transition. Each account's moves no more than the one
/// before, so they are its first ones.
fn best(runs: &Runs, n: usize) -> BTreeMap<u32, usize> {
    let mut all: Vec<(u64, u32, usize)> = (runs.iter())
        .flat_map(|(account, run)| run.moves.iter().enumerate().map(|(i, v)| (*v, *account, i)))
        .collect();
    all.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    let mut counts: BTreeMap<u32, usize> = runs.keys().map(|a| (*a, 0)).collect();
    let (mut taken, mut change) = (0, false);
    for (_, account, i) in all {
        if taken == n {
            break;
        }
        let run = &runs[&account];
        let changes = run.change && i + 1 == run.moves.len();
        if changes && change {
            continue;
        }
        change |= changes;
        taken += 1;
        *counts.entry(account).or_default() += 1;
    }
    counts
}

/// The accounts `counts` takes transitions of, in the order a plan lays
/// them out: account order, but the one whose transitions end in change
/// last.
fn order(runs: &Runs, counts: &BTreeMap<u32, usize>) -> Vec<(u32, usize)> {
    let (mut out, last): (Vec<_>, Vec<_>) = (counts.iter())
        .filter(|(_, n)| **n > 0)
        .map(|(a, n)| (*a, *n))
        .partition(|(a, n)| !(runs[a].change && *n == runs[a].moves.len()));
    out.extend(last);
    out
}

/// The most up to `transitions` transitions of `kind` move from every
/// account's notes, each transition's notes one account's, and whether
/// that takes every note of every account. A transition that would move
/// less than `limits.min` and a duff is left out ([`runs`]).
fn whole(
    sources: &Sources,
    kind: ShieldedFeeKind,
    version: &PlatformVersion,
    limits: Limits,
    transitions: usize,
) -> Result<(u64, bool), ShieldedError> {
    let runs = runs_of(sources, kind, version, limits, transitions)?;
    let counts = best(&runs, transitions);
    let (mut total, mut every) = (0u64, true);
    for (account, run) in &runs {
        let taken = counts[account];
        total = (run.moves[..taken].iter()).fold(total, |t, v| t.saturating_add(*v));
        every &= run.every && taken == run.moves.len();
    }
    Ok((total, every))
}

/// The transitions that move `credits` from `sources` ([module doc](self)),
/// or `None` when they would be more than `ceiling` or one would fall
/// outside `limits`. An amount one transition of some account carries is
/// one transition of the first such account, as the ordinary spend picks
/// (`shielded_pool::spend_fee`); a larger one the fewest transitions that
/// reach it, account 0's first, then each tip account's, each account's
/// largest notes first, but a transition that leaves change last. One whose
/// last transition would move less than
/// `limits.min` is `shielded.below_minimum` with the most under it that
/// moves ([`ShieldedError::MoveUnderMinimum`]).
fn plan(
    sources: &Sources,
    credits: u64,
    kind: ShieldedFeeKind,
    version: &PlatformVersion,
    limits: Limits,
    ceiling: usize,
) -> Result<Option<Vec<MoveStep>>, ShieldedError> {
    let max = bound::max_notes(kind, version)?;
    if credits <= limits.max {
        for (account, notes) in sources {
            if let Some((step, _)) = transition(&unspent(notes), *account, credits, kind, version)?
                && step.notes.len() <= max
            {
                return Ok(Some(vec![step]));
            }
        }
    }
    let runs = runs_of(sources, kind, version, limits, ceiling)?;
    let mut under = None;
    for n in 2..=ceiling {
        let order = order(&runs, &best(&runs, n));
        match lay_out(sources, &order, credits, kind, version, limits)? {
            Layout::Steps(steps) => return Ok(Some(steps)),
            Layout::Under(most) => {
                under.get_or_insert(most);
            }
            Layout::Short => {}
        }
    }
    match under {
        Some(most) => Err(ShieldedError::MoveUnderMinimum {
            min: limits.min,
            most,
        }),
        None => Ok(None),
    }
}

/// The library's selection of `credits` from `pool` as `account`'s
/// transition, and the total of its notes; `None` when the notes one
/// transition carries do not cover it.
fn transition(
    pool: &[&ShieldedNote],
    account: u32,
    credits: u64,
    kind: ShieldedFeeKind,
    version: &PlatformVersion,
) -> Result<Option<(MoveStep, u64)>, ShieldedError> {
    let owned: Vec<ShieldedNote> = pool.iter().map(|n| (*n).clone()).collect();
    match bound::select(&owned, credits, kind, version) {
        Ok((selected, total, fee)) => Ok(Some((
            MoveStep {
                account,
                credits,
                fee,
                notes: sorted_notes(selected.iter().copied()),
                noted: StepNote::Planned,
                activity: None,
            },
            total,
        ))),
        Err(
            PlatformWalletError::ShieldedInsufficientBalance { .. }
            | PlatformWalletError::ShieldedNoUnspentNotes
            | PlatformWalletError::ShieldedSpendTooManyNotes { .. },
        ) => Ok(None),
        Err(e) => Err(PlatformError::from(e).into()),
    }
}

enum Layout {
    Steps(Vec<MoveStep>),
    /// The transitions do not reach the amount.
    Short,
    /// The last would move less than the minimum: the most under it that
    /// moves, whole duffs.
    Under(u64),
}

/// `credits` in `n` transitions of each `(account, n)` of `order`, in that
/// order, each account's largest notes first, each moving the most it can
/// until the last. Every transition but the last spends its notes whole: a
/// change note is the library's only once a pass finds it, and would
/// change the selection of a later transition of its account.
fn lay_out(
    sources: &Sources,
    order: &[(u32, usize)],
    credits: u64,
    kind: ShieldedFeeKind,
    version: &PlatformVersion,
    limits: Limits,
) -> Result<Layout, ShieldedError> {
    let max = bound::max_notes(kind, version)?;
    let mut left = credits;
    let mut steps: Vec<MoveStep> = Vec::new();
    let mut slots: usize = order.iter().map(|(_, n)| n).sum();
    for (account, count) in order {
        let mut pool = unspent(&sources[account]);
        for _ in 0..*count {
            if left == 0 {
                break;
            }
            slots -= 1;
            let (whole, _) = most_in_one(&pool, max, limits.max, kind, version)?;
            // A note that alone moves more than one withdrawal's limit: only
            // a last transition takes it, leaving change.
            let most = if whole == 0 { limits.max } else { whole };
            let take = left.min(most);
            let rest = left - take;
            if rest > 0 && rest < limits.min && slots > 0 {
                let moved = credits - rest;
                return Ok(Layout::Under(moved - moved % CREDITS_PER_DUFF));
            }
            if take < limits.min {
                return Ok(Layout::Short);
            }
            let Some((step, total)) = transition(&pool, *account, take, kind, version)? else {
                return Ok(Layout::Short);
            };
            let last = take == left;
            if step.notes.len() > max || (!last && total != take.saturating_add(step.fee)) {
                return Ok(Layout::Short);
            }
            let picked: HashSet<&String> = step.notes.iter().collect();
            pool.retain(|n| !picked.contains(&hex32(&n.nullifier)));
            left -= take;
            steps.push(step);
        }
    }
    Ok(if left == 0 {
        Layout::Steps(steps)
    } else {
        Layout::Short
    })
}

/// What a move of `credits` to `to` takes: the plan's transitions and the
/// quote of their totals. Refused as one transition is (`below_minimum`,
/// the version gates). Above the most `ceiling` transitions move: when more
/// moves would move it, `shielded.too_many_notes` whose `most` is what
/// they move ("move up to … first, then the rest"); else, a shortfall
/// across every account, `shielded.insufficient_funds` whose figures give
/// the most every note moves in any number of moves (`available - (needed
/// - credits)`).
pub(crate) async fn move_plan(
    lib: &impl ShieldedLib,
    to: ShieldedMoveTo,
    credits: u64,
    ceiling: usize,
) -> Result<(ShieldedSpendQuote, Vec<MoveStep>), ShieldedError> {
    let version = pool::priced_gate(lib).await?;
    let limits = limits(to, version)?;
    if credits == 0 || credits < limits.min {
        return Err(ShieldedError::BelowMinimum {
            min: limits.min.max(1),
            max: None,
        });
    }
    pool::ready_ledger(lib).await?;
    let sources = lib.spend_sources().await?;
    let kind = to.kind();
    let (most, _) = whole(&sources, kind, version, limits, ceiling)?;
    let free = (sources.values().flatten())
        .filter(|n| !n.is_spent)
        .fold(0u64, |t, n| t.saturating_add(n.value));
    // Every note's worth with no ceiling and no limit on one withdrawal (a
    // note over it moves its change in a later move): above it, a
    // shortfall; under it, the ceiling or that limit is what leaves notes
    // out.
    let unlimited = Limits {
        max: u64::MAX,
        ..limits
    };
    let (all, _) = whole(&sources, kind, version, unlimited, usize::MAX)?;
    let per = bound::max_notes(kind, version)? as u64;
    let short = || {
        if credits <= all {
            ShieldedError::TooManyNotes {
                notes: sources.values().map(|n| n.len() as u64).sum(),
                max: (ceiling as u64).saturating_mul(per),
                most,
            }
        } else {
            ShieldedError::InsufficientFunds {
                needed: credits.saturating_add(free.saturating_sub(all)),
                available: free,
            }
        }
    };
    if credits > most {
        return Err(short());
    }
    let steps = plan(&sources, credits, kind, version, limits, ceiling)?.ok_or_else(short)?;
    let fee: u64 = steps.iter().map(|s| s.fee).sum();
    let expected = match to {
        ShieldedMoveTo::Core => {
            let mut duffs = 0u64;
            for s in &steps {
                duffs = duffs.saturating_add(expected_duffs(s.credits, version)?);
            }
            Some(duffs)
        }
        ShieldedMoveTo::Platform => None,
    };
    let mut quote = pool::spend_quote(credits, fee, expected);
    quote.transitions = steps.len() as u32;
    Ok((quote, steps))
}

pub(crate) async fn move_quote(
    lib: &impl ShieldedLib,
    to: ShieldedMoveTo,
    credits: u64,
    ceiling: usize,
) -> Result<ShieldedSpendQuote, ShieldedError> {
    pool::keyset_closed(lib)?;
    Ok(move_plan(lib, to, credits, ceiling).await?.0)
}

/// Whether a payment authorised now would be signed by a lease holding its
/// own key: the vault holds no full-scope key in memory (locked or mixing
/// only), or a device unlock opened it.
fn own_key_expected(status: &dw_vault::VaultStatus) -> bool {
    use dw_vault::LockState as L;
    status.device_unlocked || !matches!(status.state, L::Unlocked | L::Unencrypted | L::NoKeys)
}

/// The ceiling of a move's transitions for a payment authorised now
/// ([`MAX_TRANSITIONS_OWN_KEY`], [`MAX_TRANSITIONS`]): what quotes and Max
/// read.
pub(crate) fn ceiling(session: &NetworkSession) -> usize {
    if own_key_expected(&session.vault().status()) {
        MAX_TRANSITIONS_OWN_KEY
    } else {
        MAX_TRANSITIONS
    }
}

/// The ceiling of a move under `grant`: a lease's or a vault grant's own
/// key, else as [`ceiling`] reads the vault now.
async fn grant_ceiling(session: &NetworkSession, wallet: WalletId, grant: &str) -> usize {
    let own = match session.lease_for(&wallet, grant) {
        Some(Ok(lease)) => lease.view().map(|v| v.own_key),
        Some(Err(_)) => None,
        None => session.vault().grant_holds_key(grant),
    };
    match own {
        Some(true) => MAX_TRANSITIONS_OWN_KEY,
        Some(false) => MAX_TRANSITIONS,
        None => ceiling(session),
    }
}

/// [`ShieldedMost`] of `kind`, a move's at most `ceiling` transitions.
pub(crate) async fn most(
    lib: &impl ShieldedLib,
    kind: ShieldedSpendKind,
    ceiling: usize,
) -> Result<ShieldedMost, ShieldedError> {
    pool::keyset_closed(lib)?;
    let version = pool::priced_gate(lib).await?;
    let ledger = pool::ready_ledger(lib).await?;
    let sources = lib.spend_sources().await?;
    let limits = match kind {
        ShieldedSpendKind::Send => Limits {
            min: 1,
            max: u64::MAX,
        },
        ShieldedSpendKind::Core => limits(ShieldedMoveTo::Core, version)?,
        ShieldedSpendKind::Platform => limits(ShieldedMoveTo::Platform, version)?,
    };
    let fee_kind = kind.fee_kind();
    let (one, one_every) = whole(&sources, fee_kind, version, limits, 1)?;
    let (whole, whole_every, rest) = match kind {
        ShieldedSpendKind::Send => (one, one_every, 0),
        _ => {
            let (most, every) = whole(&sources, fee_kind, version, limits, ceiling)?;
            let (all, _) = whole(&sources, fee_kind, version, limits, usize::MAX)?;
            (most, every, all.saturating_sub(most))
        }
    };
    Ok(ShieldedMost {
        one,
        one_every,
        whole,
        whole_every,
        rest,
        spendable: ledger.spendable,
    })
}

// MARK: state

/// The notes free to spend now, by nullifier (hex), with their values; and
/// the spent ones.
pub(crate) struct Notes {
    pub(crate) free: HashMap<String, u64>,
    pub(crate) spent: HashSet<String>,
    /// The free notes of each account, as the library selects from them.
    unspent: Sources,
}

fn free_of(sources: &Sources) -> HashMap<String, u64> {
    (sources.values().flatten())
        .map(|n| (hex32(&n.nullifier), n.value))
        .collect()
}

async fn free_notes(lib: &impl ShieldedLib) -> Result<HashMap<String, u64>, ShieldedError> {
    Ok(free_of(&lib.spend_sources().await?))
}

async fn notes_now(lib: &impl ShieldedLib) -> Result<Notes, ShieldedError> {
    let unspent = lib.spend_sources().await?;
    let free = free_of(&unspent);
    let spent = (lib.all_notes().await?.iter())
        .filter(|n| n.is_spent)
        .map(|n| hex32(&n.nullifier))
        .collect();
    Ok(Notes {
        free,
        spent,
        unspent,
    })
}

/// Whether the first transition not done would pass its check now
/// ([`run`]): the library's pick for its amount is its notes at its fee. A
/// fee that changed passes, as a finish then stops the move for good.
fn picks_its_own(
    record: &MoveRecord,
    states: &[StepState],
    unspent: &Sources,
    version: &PlatformVersion,
) -> bool {
    let Some(i) = states.iter().position(|s| *s != StepState::Done) else {
        return false;
    };
    let (step, kind) = (&record.steps[i], record.to.kind());
    if bound::fee(kind, step.notes.len(), step.gross(), version).ok() != Some(step.fee) {
        return true;
    }
    let Some(unspent) = unspent.get(&step.account) else {
        return false;
    };
    matches!(
        bound::select(unspent, step.credits, kind, version),
        Ok((selected, _, fee)) if fee == step.fee && sorted_notes(selected.iter().copied()) == step.notes
    )
}

fn handed(step: &MoveStep) -> bool {
    matches!(step.noted, StepNote::Sending | StepNote::Pending)
}

pub(crate) fn step_state(step: &MoveStep, notes: &Notes) -> StepState {
    let all = |f: &dyn Fn(&String) -> bool| step.notes.iter().all(f);
    match &step.noted {
        StepNote::Done => StepState::Done,
        _ if handed(step) && all(&|n| notes.spent.contains(n)) => StepState::Done,
        _ if all(&|n| notes.free.contains_key(n)) => StepState::Ready,
        _ if handed(step) && all(&|n| !notes.free.contains_key(n)) => StepState::Pending,
        _ => StepState::Blocked,
    }
}

fn states(record: &MoveRecord, notes: &Notes) -> Vec<StepState> {
    (record.steps.iter())
        .map(|s| step_state(s, notes))
        .collect()
}

/// The record's opening transition was handed off and never went: its
/// outcome was not noted and its notes read free ([`MoveRecord::opening`]).
/// Derived from the state now, never written.
fn opening_never_went(record: &MoveRecord, states: &[StepState]) -> bool {
    record.opening && states.first() == Some(&StepState::Ready)
}

pub(crate) fn move_state(record: &MoveRecord, states: &[StepState]) -> ShieldedMoveState {
    if states.iter().all(|s| *s == StepState::Done) {
        return ShieldedMoveState::Done;
    }
    if states.contains(&StepState::Pending) {
        return ShieldedMoveState::Pending;
    }
    if opening_never_went(record, states) {
        return ShieldedMoveState::Stopped;
    }
    match states.iter().find(|s| **s != StepState::Done) {
        Some(StepState::Ready) if !record.dismissed => ShieldedMoveState::Unfinished,
        _ => ShieldedMoveState::Stopped,
    }
}

/// `record`'s view at `states`; `free`: the notes free now, for what is
/// left (none known: 0).
pub(crate) fn view_of(
    record: &MoveRecord,
    states: &[StepState],
    free: Option<&HashMap<String, u64>>,
    version: Option<&PlatformVersion>,
) -> ShieldedMoveView {
    let state = move_state(record, states);
    let done = |i: usize| states.get(i) == Some(&StepState::Done);
    let not_done = || (record.steps.iter().enumerate()).filter(|(i, _)| !done(*i));
    let moved = (record.steps.iter().enumerate())
        .filter(|(i, _)| done(*i))
        .fold(0u64, |t, (_, s)| t.saturating_add(s.credits));
    let left = free.map_or(0, |free| {
        not_done()
            .flat_map(|(_, s)| s.notes.iter())
            .filter_map(|n| free.get(n))
            .fold(0u64, |t, v| t.saturating_add(*v))
    });
    let remaining = match state {
        ShieldedMoveState::Unfinished => not_done().fold(0u64, |t, (_, s)| {
            t.saturating_add(s.credits).saturating_add(s.fee)
        }),
        _ => 0,
    };
    let expected_duffs = match (record.to, version) {
        (ShieldedMoveTo::Core, Some(v)) => (record.steps.iter())
            .map(|s| expected_duffs(s.credits, v).ok())
            .sum::<Option<u64>>(),
        _ => None,
    };
    ShieldedMoveView {
        id: Some(record.id.clone()),
        to: record.to,
        address: record.address.clone(),
        credits: record.credits(),
        fee_credits: record.fee(),
        moved_credits: moved,
        left_credits: left,
        remaining_credits: remaining,
        expected_duffs,
        transitions: record.steps.len() as u32,
        done_transitions: states.iter().filter(|s| **s == StepState::Done).count() as u32,
        state,
        created_at: record.created_at,
        steps: record.steps.iter().map(|s| s.credits).collect(),
        activities: (record.steps.iter())
            .filter_map(|s| s.activity.clone())
            .collect(),
        can_finish: false,
        resolving: false,
    }
}

// MARK: records

/// A record as stored: the record and the exact text it was read from or
/// written as, which the next write compares against.
#[derive(Debug, Clone)]
pub(crate) struct Stored {
    pub(crate) record: MoveRecord,
    raw: String,
}

/// A record that does not read as this build's version: its id, and what
/// else of it reads.
#[derive(Debug, Clone)]
pub(crate) struct Other {
    pub(crate) id: String,
    to: ShieldedMoveTo,
    created_at: u64,
}

#[derive(Default)]
pub(crate) struct Records {
    pub(crate) known: Vec<Stored>,
    pub(crate) other: Vec<Other>,
}

fn scope(wallet: WalletId) -> String {
    dw_appdb::local_scope(&wallet.to_string())
}

fn key_of(id: &str) -> String {
    format!("{MOVE_PREFIX}{id}")
}

/// `raw` as the record `id`: this build's version, tagged and in bounds,
/// else what of it reads ([`Other`]). The tag is checked only where a key
/// is at hand ([`authenticate`]).
fn read_record(id: &str, raw: String) -> Result<Stored, Other> {
    match serde_json::from_str::<MoveRecord>(&raw) {
        Ok(record)
            if record.v == RECORD_V
                && record.id == id
                && record.tag.is_some()
                && record.totals().is_some() =>
        {
            Ok(Stored { record, raw })
        }
        _ => {
            let value = serde_json::from_str::<serde_json::Value>(&raw).unwrap_or_default();
            Err(Other {
                id: id.to_owned(),
                to: (value.get("to").cloned())
                    .and_then(|to| serde_json::from_value(to).ok())
                    .unwrap_or(ShieldedMoveTo::Core),
                created_at: (value.get("createdAt"))
                    .and_then(|t| t.as_u64())
                    .unwrap_or(0),
            })
        }
    }
}

fn engine(e: EngineError) -> ShieldedError {
    PlatformError::Storage {
        detail: e.to_string(),
    }
    .into()
}

fn json(record: &MoveRecord) -> Result<String, ShieldedError> {
    serde_json::to_string(record).map_err(|e| {
        PlatformError::Internal {
            detail: e.to_string(),
        }
        .into()
    })
}

pub(crate) async fn records(
    session: &NetworkSession,
    wallet: WalletId,
) -> Result<Records, ShieldedError> {
    let scope = scope(wallet);
    let rows = session
        .appdb_op(move |db| {
            let rows = db.settings_with_prefix_lossy(&scope, MOVE_PREFIX)?;
            let left = db.settings_with_prefix_lossy(&scope, LEFT_PREFIX)?;
            let forged = db.settings_with_prefix_lossy(&scope, FORGED_PREFIX)?;
            let purchases = db.settings_with_prefix_lossy(&scope, PURCHASE_PREFIX)?;
            Ok((rows, left, forged, purchases))
        })
        .await
        .map_err(engine)?;
    let (rows, left, forged, purchases) = rows;
    let mut purchases: HashMap<String, MovePurchase> = purchases_of(purchases);
    let ids = |rows: Vec<(String, Option<String>)>, prefix: &str| -> HashSet<String> {
        (rows.into_iter())
            .map(|(k, _)| k[prefix.len()..].to_owned())
            .collect()
    };
    let (left, forged) = (ids(left, LEFT_PREFIX), ids(forged, FORGED_PREFIX));
    let mut all = Records::default();
    for (key, raw) in rows {
        let id = &key[MOVE_PREFIX.len()..];
        // One that is not text is as unreadable as any other, and fails no other.
        match readable(id, raw.unwrap_or_default(), forged.contains(id)) {
            Ok(mut stored) => {
                stored.record.purchase = purchases.remove(id);
                all.known.push(stored);
            }
            Err(other) if !left.contains(&other.id) => {
                tracing::warn!(%key, "a shielded move record is unreadable");
                all.other.push(other);
            }
            Err(_) => {}
        }
    }
    all.known.sort_by(|a, b| {
        (a.record.created_at, &a.record.id).cmp(&(b.record.created_at, &b.record.id))
    });
    Ok(all)
}

/// The payments of the [`PURCHASE_PREFIX`] rows, by move id.
fn purchases_of(rows: Vec<(String, Option<String>)>) -> HashMap<String, MovePurchase> {
    (rows.iter())
        .filter_map(|(key, _)| MovePurchase::of_key(key.strip_prefix(PURCHASE_PREFIX)?))
        .collect()
}

/// The transitions handed to the library of every move made for a payment, as
/// [`made_for`] names those of one. A record that does not read names none.
pub(super) async fn made_for_any(
    session: &NetworkSession,
    wallet: WalletId,
) -> Result<Vec<HandedStep>, ShieldedError> {
    let scope = scope(wallet);
    let (mut purchases, rows, forged) = session
        .appdb_op(move |db| {
            let purchases = purchases_of(db.settings_with_prefix_lossy(&scope, PURCHASE_PREFIX)?);
            if purchases.is_empty() {
                return Ok(Default::default());
            }
            let rows = db.settings_with_prefix_lossy(&scope, MOVE_PREFIX)?;
            let forged = db.settings_with_prefix_lossy(&scope, FORGED_PREFIX)?;
            Ok((purchases, rows, forged))
        })
        .await
        .map_err(engine)?;
    let forged: HashSet<&str> = (forged.iter())
        .map(|(key, _)| &key[FORGED_PREFIX.len()..])
        .collect();
    let network = session.vault().network();
    Ok((rows.into_iter())
        .filter_map(|(key, raw)| {
            let id = &key[MOVE_PREFIX.len()..];
            let purchase = purchases.remove(id)?;
            let stored = readable(id, raw?, forged.contains(id)).ok()?;
            handed_steps(network, &stored.record, &purchase).ok()
        })
        .flatten()
        .collect())
}

/// `record`'s transitions handed to the library, as made for `purchase`. One
/// noted planned again took no notes: a later spend of them is another's.
fn handed_steps(
    network: dashcore::Network,
    record: &MoveRecord,
    purchase: &MovePurchase,
) -> Result<Vec<HandedStep>, ShieldedError> {
    let script = pool::core_address(network, &record.address)?.script_pubkey();
    let sent = |step: &MoveStep| match step.noted {
        StepNote::Done | StepNote::Pending => Some(true),
        StepNote::Sending => Some(false),
        StepNote::Planned | StepNote::Refused { .. } => None,
    };
    Ok((record.steps.iter())
        .filter_map(|step| {
            Some(HandedStep {
                sent: sent(step)?,
                link: PurchaseLink::of_step(
                    purchase.clone(),
                    &script,
                    step.credits,
                    record.created_at,
                ),
                notes: step.notes.iter().filter_map(|n| id_of(n)).collect(),
                activity: step.activity.as_deref().and_then(id_of),
            })
        })
        .collect())
}

/// The transitions handed to the library of the moves made for the gift card
/// order hashed `order` ([`handed_steps`]). A record of theirs that does not
/// read fails the call, for a day ([`still_stops`]).
pub(super) async fn made_for(
    session: &NetworkSession,
    wallet: WalletId,
    order: &str,
) -> Result<Vec<HandedStep>, ShieldedError> {
    let (rows, prefix) = (scope(wallet), format!("{PURCHASE_PREFIX}{order}:"));
    let named = session
        .appdb_op(move |db| db.settings_with_prefix_lossy(&rows, &prefix))
        .await
        .map_err(engine)?;
    let ids = purchases_of(named);
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let all = records(session, wallet).await?;
    let now = crate::coins::now_secs();
    let stops = |o: &Other| still_stops(o.created_at, now);
    if (all.other.iter()).any(|o| ids.contains_key(&o.id) && stops(o)) {
        return Err(PlatformError::Storage {
            detail: "an unreadable record of a payment's move".into(),
        }
        .into());
    }
    let network = session.vault().network();
    let mut out = Vec::new();
    for record in all.known.into_iter().map(|s| s.record) {
        if let Some(purchase) = ids.get(&record.id) {
            out.extend(handed_steps(network, &record, purchase)?);
        }
    }
    Ok(out)
}

fn id_of(hex: &str) -> Option<[u8; 32]> {
    hex::decode(hex).ok()?.try_into().ok()
}

/// [`read_record`], and unreadable once its tag failed ([`FORGED_PREFIX`]).
fn readable(id: &str, raw: String, forged: bool) -> Result<Stored, Other> {
    match read_record(id, raw) {
        Ok(stored) if forged => Err(Other {
            id: id.to_owned(),
            to: stored.record.to,
            created_at: stored.record.created_at,
        }),
        read => read,
    }
}

fn unreadable() -> ShieldedError {
    PlatformError::InvalidArgument {
        detail: "the shielded move record is unreadable".into(),
    }
    .into()
}

/// Marks the record `id` as one whose tag did not verify: it reads
/// unreadable from then on, and is never run.
async fn mark_forged(session: &NetworkSession, wallet: WalletId, id: &str) {
    let (scope, key) = (scope(wallet), format!("{FORGED_PREFIX}{id}"));
    let marked = session
        .appdb_op(move |db| db.set_scoped_settings_if_durable(None, &[(&scope, &key, Some("1"))]))
        .await;
    if let Err(e) = marked {
        tracing::warn!(error = %e, "a shielded move record that did not verify was not marked");
    }
}

async fn record(
    session: &NetworkSession,
    wallet: WalletId,
    id: &str,
) -> Result<Result<Stored, Other>, ShieldedError> {
    let (scope, key) = (scope(wallet), key_of(id));
    let forged = format!("{FORGED_PREFIX}{id}");
    let (rows, forged, purchases) = session
        .appdb_op(move |db| {
            Ok((
                db.settings_with_prefix_lossy(&scope, &key)?,
                db.setting(&scope, &forged)?,
                db.settings_with_prefix_lossy(&scope, PURCHASE_PREFIX)?,
            ))
        })
        .await
        .map_err(engine)?;
    let value = rows.into_iter().find(|(k, _)| *k == key_of(id));
    let (_, raw) = value.ok_or_else(|| PlatformError::InvalidArgument {
        detail: "no such shielded move".into(),
    })?;
    Ok(
        readable(id, raw.unwrap_or_default(), forged.is_some()).map(|mut stored| {
            stored.record.purchase = purchases_of(purchases).remove(id);
            stored
        }),
    )
}

/// Writes `after` in place of the record stored as `before` (`None`: a new
/// record, with its payment's row), durably and only if the stored text is
/// still `before`.
async fn replace(
    session: &NetworkSession,
    wallet: WalletId,
    before: Option<&Stored>,
    after: MoveRecord,
) -> Result<Stored, ShieldedError> {
    let (scope, key) = (scope(wallet), key_of(&after.id));
    let old = before.map(|b| b.raw.clone());
    let named = purchase_key(&after).filter(|_| before.is_none());
    let new = json(&after)?;
    let raw = new.clone();
    let written = session
        .appdb_op(move |db| {
            let mut writes = vec![(&*scope, &*key, Some(&*new))];
            writes.extend(named.as_deref().map(|named| (&*scope, named, Some("1"))));
            db.set_scoped_settings_if_durable(Some((&scope, &key, old.as_deref())), &writes)
        })
        .await
        .map_err(engine)?;
    if !written {
        return Err(PlatformError::Internal {
            detail: "the shielded move record changed".into(),
        }
        .into());
    }
    Ok(Stored { record: after, raw })
}

/// The key of `record`'s [`PURCHASE_PREFIX`] row, if it is made for a payment.
fn purchase_key(record: &MoveRecord) -> Option<String> {
    let purchase = record.purchase.as_ref()?;
    Some(format!("{PURCHASE_PREFIX}{}", purchase.key_of(&record.id)))
}

/// Forgets finished and dismissed records older than [`KEEP_SECS`].
async fn prune(session: &NetworkSession, wallet: WalletId, lib: &impl ShieldedLib) {
    let Ok(all) = records(session, wallet).await else {
        return;
    };
    let now = crate::coins::now_secs();
    let Ok(notes) = notes_now(lib).await else {
        return;
    };
    for r in all.known.into_iter().map(|s| s.record) {
        if now.saturating_sub(r.created_at) < KEEP_SECS {
            continue;
        }
        let state = move_state(&r, &states(&r, &notes));
        if matches!(state, ShieldedMoveState::Done | ShieldedMoveState::Stopped) {
            let (scope, key, named) = (scope(wallet), key_of(&r.id), purchase_key(&r));
            let _ = session
                .appdb_op(move |db| {
                    let mut writes = vec![(&*scope, &*key, None)];
                    writes.extend(named.as_deref().map(|named| (&*scope, named, None)));
                    db.set_scoped_settings_if_durable(None, &writes)
                })
                .await;
        }
    }
}

// MARK: settle

/// `record` with each handed-off transition whose notes all read free noted
/// planned again; `None` when there is none.
fn settled(record: &MoveRecord, free: &HashMap<String, u64>) -> Option<MoveRecord> {
    let mut after = record.clone();
    for s in after.steps.iter_mut() {
        if handed(s) && s.notes.iter().all(|n| free.contains_key(n)) {
            s.noted = StepNote::Planned;
        }
    }
    (after != *record).then_some(after)
}

async fn settle(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    stored: Stored,
    free: &HashMap<String, u64>,
) -> Result<Stored, ShieldedError> {
    let settled = settled(&stored.record, free);
    let record = settled.as_ref().unwrap_or(&stored.record);
    match attributed(lib, record).await.or(settled) {
        Some(after) => replace(session, wallet, Some(&stored), after).await,
        None => Ok(stored),
    }
}

/// Before any spend of `wallet` selects its notes, under the wallet's lock
/// and the held passes: every move's handed-off transition whose notes all
/// read free is noted planned again ([module doc](self)), so no other spend
/// takes notes a move counts as its own. One that may still go through (an
/// unrecorded spend) is noted planned too: should it go through, it reads
/// as a spend elsewhere, never as moved for another's.
pub(super) async fn settle_for_spend(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &impl ShieldedLib,
) -> Result<(), ShieldedError> {
    let all = records(session, wallet).await?;
    if !(all.known.iter()).any(|s| s.record.steps.iter().any(handed)) {
        return Ok(());
    }
    let free = free_notes(lib).await?;
    for stored in all.known {
        settle(session, wallet, lib, stored, &free).await?;
    }
    Ok(())
}

// MARK: moves

fn not_own() -> ShieldedError {
    ShieldedError::InvalidAddress {
        detail: "not this wallet's address".into(),
    }
}

/// Why a record's address does not pass ([`destination`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NotOwn {
    /// A Core address of the network the wallet's keys do not derive now:
    /// one a reload has not resolved yet may later (#2275's class), so the
    /// move waits rather than stops.
    Unresolved,
    /// Not the wallet's: another network's, not an address, or not its
    /// Platform account's.
    Never,
}

/// Where `record`'s transitions pay: only the wallet's own address of the
/// network, read from the wallet's keys and Platform account, never from
/// the record alone; `Ok(Err(_))` when it is not (yet) the wallet's.
async fn destination(
    lib: &impl ShieldedLib,
    record: &MoveRecord,
    purpose: MovePurpose,
) -> Result<Result<To, NotOwn>, ShieldedError> {
    Ok(match record.to {
        ShieldedMoveTo::Core => match pool::core_address(lib.network(), &record.address) {
            Err(_) => Err(NotOwn::Never),
            Ok(address) if lib.owns_core_address(&address).await? => {
                Ok(To::Core(address, Some(purpose), record.purchase.clone()))
            }
            Ok(_) => Err(NotOwn::Unresolved),
        },
        ShieldedMoveTo::Platform => match pool::platform_address(lib.network(), &record.address) {
            Err(_) => Err(NotOwn::Never),
            Ok(address) if lib.owns_platform_address(&address).await? => {
                Ok(To::Platform(address, None))
            }
            Ok(_) => Err(NotOwn::Unresolved),
        },
    })
}

fn noted(record: &MoveRecord, i: usize, note: StepNote, activity: Option<String>) -> MoveRecord {
    let mut after = record.clone();
    after.steps[i].noted = note;
    if activity.is_some() {
        after.steps[i].activity = activity;
    }
    after
}

/// The sync or a rescan refused it: nothing of it left the wallet.
pub(super) fn held_back(e: &ShieldedError) -> bool {
    matches!(
        e,
        ShieldedError::Platform(PlatformError::SyncNotReady { .. })
    )
}

/// Whether a refusal may still go through ([`pool::send_armed`]): such a
/// transition is noted pending, never refused.
fn may_have_gone(e: &ShieldedError) -> bool {
    matches!(
        e,
        ShieldedError::Platform(PlatformError::BroadcastUnknown { .. })
    )
}

struct Ran {
    record: MoveRecord,
    balance: Option<u64>,
    stopped: Option<String>,
    unresolved: Option<UnresolvedSpend>,
    pending_reason: Option<ShieldedPendingReason>,
}

impl Ran {
    fn of(record: MoveRecord) -> Self {
        Self {
            record,
            balance: None,
            stopped: None,
            unresolved: None,
            pending_reason: None,
        }
    }
}

/// The record as it runs: written (`Stored`), or not yet.
enum Current {
    Fresh(MoveRecord),
    Stored(Stored),
}

impl Current {
    fn record(&self) -> &MoveRecord {
        match self {
            Self::Fresh(r) => r,
            Self::Stored(s) => &s.record,
        }
    }

    fn stored(&self) -> Option<&Stored> {
        match self {
            Self::Fresh(_) => None,
            Self::Stored(s) => Some(s),
        }
    }
}

/// The activity row a transition's call added: the library's record of a
/// pending one, else the one row new since `before` that is this step's:
/// an outgoing row of the move's kind to its address, spending the step's
/// notes where the row names them. Never another row that came meanwhile
/// (a payment received as the pass after the call ran).
async fn activity_of(
    lib: &impl ShieldedLib,
    record: &MoveRecord,
    step: &MoveStep,
    before: Option<&HashSet<[u8; 32]>>,
    unresolved: Option<&UnresolvedSpend>,
) -> Option<String> {
    if let Some(u) = unresolved {
        return Some(u.activity_id.clone());
    }
    let before = before?;
    let rows = lib.activity(0, ACTIVITY_READ).await.ok()?;
    let rows = moves_rows(record, rows, lib.network());
    let mut own = (rows.iter())
        .filter(|(id, _)| !before.contains(id))
        .filter(|(_, notes)| notes.as_ref().is_none_or(|n| *n == step.notes));
    match (own.next(), own.next()) {
        (Some((id, _)), None) => Some(hex32(id)),
        _ => None,
    }
}

/// The rows among `rows` that can be a transition of `record`: outgoing,
/// of the move's kind, to its address; each with the notes it spends,
/// sorted, where it names them.
fn moves_rows(
    record: &MoveRecord,
    rows: Vec<platform_wallet::wallet::shielded::ShieldedActivityEntry>,
    network: dashcore::Network,
) -> Vec<([u8; 32], Option<Vec<String>>)> {
    use super::shielded::{ShieldedActivityKind as Kind, ShieldedDirection as Direction};
    let kind = match record.to {
        ShieldedMoveTo::Core => Kind::Withdrawal,
        ShieldedMoveTo::Platform => Kind::Unshield,
    };
    (rows.into_iter())
        .filter_map(|e| {
            let id = e.id;
            let notes =
                (!e.spent_nullifiers.is_empty()).then(|| sorted_nullifiers(&e.spent_nullifiers));
            let a = pool::activity(e, network);
            (a.kind == kind
                && a.direction != Direction::In
                && a.counterparty.as_deref() == Some(record.address.as_str()))
            .then_some((id, notes))
        })
        .collect()
}

/// `stored` as stored now when a settle since it was read gave its
/// transitions activity rows and changed nothing else; `None` otherwise.
async fn rows_added(session: &NetworkSession, wallet: WalletId, stored: &Stored) -> Option<Stored> {
    let now = (records(session, wallet).await.ok()?.known.into_iter())
        .find(|s| s.record.id == stored.record.id)?;
    if now.raw == stored.raw || now.record.steps.len() != stored.record.steps.len() {
        return None;
    }
    let mut bare = now.record.clone();
    for (b, s) in bare.steps.iter_mut().zip(&stored.record.steps) {
        if s.activity.is_none() {
            b.activity = None;
        }
    }
    (bare == stored.record).then_some(now)
}

/// `record` with each transition handed off or done that has no activity
/// row given the one row that is its own and names exactly its notes (a
/// quit during the transition's library call left none noted), none
/// another transition has; `None` when nothing changes. A transition with
/// no such row, or more than one, stays without.
async fn attributed(lib: &impl ShieldedLib, record: &MoveRecord) -> Option<MoveRecord> {
    let wants = |s: &MoveStep| {
        s.activity.is_none()
            && matches!(
                s.noted,
                StepNote::Sending | StepNote::Pending | StepNote::Done
            )
    };
    if !record.steps.iter().any(wants) {
        return None;
    }
    let rows = lib.activity(0, ACTIVITY_READ).await.ok()?;
    let rows = moves_rows(record, rows, lib.network());
    let mut taken: HashSet<String> = (record.steps.iter())
        .filter_map(|s| s.activity.clone())
        .collect();
    let mut after = record.clone();
    for step in after.steps.iter_mut().filter(|s| wants(s)) {
        let mut own = (rows.iter())
            .map(|(id, notes)| (hex32(id), notes))
            .filter(|(id, notes)| !taken.contains(id) && notes.as_ref() == Some(&step.notes));
        if let (Some((id, _)), None) = (own.next(), own.next()) {
            taken.insert(id.clone());
            step.activity = Some(id);
        }
    }
    (after != *record).then_some(after)
}

/// How many of the newest activity rows [`activity_of`] reads: a
/// transition adds one, a pass meanwhile a few.
const ACTIVITY_READ: u32 = 64;

fn sorted_nullifiers(nullifiers: &[[u8; 32]]) -> Vec<String> {
    let mut out: Vec<String> = nullifiers.iter().map(hex32).collect();
    out.sort_unstable();
    out
}

/// Runs `record`'s ready transitions in order under `grant`, from the
/// first not done ([module doc](self)); `Current::Fresh`: the record is not
/// written yet, and is written under the first transition's hold before
/// its hand-off. A transition to an address not the wallet's, or whose fee
/// no longer matches the record, stops the move for good, nothing of it
/// signed; one whose selection differs while its notes are all free leaves
/// it unfinished. A refusal of the first transition of a fresh move is the
/// call's error. Called under the wallet's shielded lock.
async fn run(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    current: Current,
    grant: String,
    purpose: MovePurpose,
) -> Result<Ran, ShieldedError> {
    let mut held: Option<Lease> = None;
    let vault_grant = session.lease_for(&wallet, &grant).is_none();
    let ran = run_steps(
        session,
        wallet,
        lib,
        (current, purpose),
        grant.clone(),
        &mut held,
    )
    .await;
    if let Some(lease) = held {
        if vault_grant && ran.as_ref().is_err_and(held_back) {
            session.give_back_unused(&lease, &grant);
        } else {
            let unsent = ran.as_ref().ok().map(|r| unsent(&r.record));
            let grant = vault_grant.then_some(grant.as_str());
            give_back(session, &lease, grant, unsent);
        }
    }
    ran
}

/// What `record`'s transitions not handed off take, fee included: none of
/// it was signed.
fn unsent(record: &MoveRecord) -> u64 {
    (record.steps.iter())
        .filter(|s| matches!(s.noted, StepNote::Planned | StepNote::Refused { .. }))
        .fold(0u64, |t, s| {
            t.saturating_add(s.credits).saturating_add(s.fee)
        })
}

/// Ends the move's lease, which no transition of the move uses again, and
/// gives what it left unused back to the signing window its vault grant
/// (`grant`) was charged to, if it was ([`dw_vault::Vault::return_window_charge`]):
/// a partly run move does not count its remainder against the window
/// twice when a finish asks for it again. Unused: what its `unsent`
/// transitions take, at most the lease's credits; without a record, what
/// the lease never charged (a refused call's charge stays).
fn give_back(session: &NetworkSession, lease: &Lease, grant: Option<&str>, unsent: Option<u64>) {
    let unused = (lease.view().into_iter())
        .flat_map(|v| v.budgets)
        .find(|b| b.purpose == BudgetPurpose::Credits)
        .map(|b| match unsent {
            Some(unsent) => unsent.min(b.ceiling),
            None => b.ceiling.saturating_sub(b.spent),
        });
    lease.end();
    if let (Some(grant), Some(unused)) = (grant, unused) {
        session
            .vault()
            .return_window_charge(grant, unused / dw_vault::CREDITS_PER_DUFF);
    }
}

async fn run_steps(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    (mut current, purpose): (Current, MovePurpose),
    grant: String,
    held: &mut Option<Lease>,
) -> Result<Ran, ShieldedError> {
    let mut grant = grant;
    let initial = matches!(current, Current::Fresh(_));
    let mut ran = Ran::of(current.record().clone());
    let mut first = true;
    loop {
        let fresh = matches!(current, Current::Fresh(_));
        // What `arm_checked`'s settle would note, noted here, so the
        // record this call holds stays the one stored.
        let notes = match notes_now(lib).await {
            Ok(notes) => notes,
            Err(e) if first => return Err(e),
            Err(e) => {
                ran.stopped = Some(e.code().to_owned());
                break;
            }
        };
        if let Current::Stored(stored) = current {
            let record = stored.record.clone();
            current = Current::Stored(
                match settle(session, wallet, lib, stored, &notes.free).await {
                    Ok(stored) => stored,
                    Err(e) => {
                        ran.record = record;
                        ran.stopped = Some(e.code().to_owned());
                        return Ok(ran);
                    }
                },
            );
        }
        let mut record = current.record().clone();
        let states = states(&record, &notes);
        let Some(i) = states.iter().position(|s| *s != StepState::Done) else {
            break;
        };
        if states[i] == StepState::Blocked {
            ran.stopped = Some(ShieldedError::CoinsChanged.code().to_owned());
        }
        if states[i] != StepState::Ready || record.dismissed || opening_never_went(&record, &states)
        {
            break;
        }
        let step = record.steps[i].clone();
        let began = std::time::Instant::now();
        let version = match pool::priced_gate(lib).await {
            Ok(version) => version,
            Err(e) if first => return Err(e),
            Err(e) => {
                ran.stopped = Some(e.code().to_owned());
                break;
            }
        };
        let kind = record.to.kind();
        // Asked with the first transition alone: a move cut after it would leave
        // the payment short even once the sync runs again.
        let purpose = if first { purpose } else { MovePurpose::Own };
        let to = match destination(lib, &record, purpose).await {
            Ok(Ok(to)) => to,
            Ok(Err(why)) => {
                // Stopped for good only for an address that is never the
                // wallet's; an unresolved one waits, nothing signed.
                if why == NotOwn::Never
                    && let Current::Stored(stored) = &current
                {
                    current = Current::Stored(stop(session, wallet, stored.clone()).await);
                }
                if first {
                    return Err(not_own());
                }
                ran.stopped = Some(not_own().code().to_owned());
                break;
            }
            Err(e) if first => return Err(e),
            Err(e) => {
                ran.stopped = Some(e.code().to_owned());
                break;
            }
        };
        let fee_now = match lib.transition_fee(kind, step.notes.len(), step.gross(), version) {
            Ok(fee) => fee,
            Err(e) if first && fresh => return Err(e),
            Err(e) => {
                ran.stopped = Some(e.code().to_owned());
                break;
            }
        };
        if fee_now != step.fee {
            // The fee of its notes is not the reviewed fee (the protocol
            // changed): never signed.
            if let Current::Stored(stored) = &current {
                current = Current::Stored(stop(session, wallet, stored.clone()).await);
            }
            if first && fresh {
                return Err(ShieldedError::CoinsChanged);
            }
            ran.stopped = Some(ShieldedError::CoinsChanged.code().to_owned());
            break;
        }
        let check = |quote: &ShieldedSpendQuote, notes: &[ShieldedNote]| {
            let same = quote.credits == step.credits && quote.fee_credits == step.fee;
            let selected = bound::select(notes, step.credits, kind, version)
                .map(|(s, _, fee)| (sorted_notes(s), fee));
            match selected {
                Ok((notes, fee)) if same && fee == step.fee && notes == step.notes => Ok(()),
                _ => Err(ShieldedError::CoinsChanged),
            }
        };
        let armed = pool::arm_checked(
            session,
            wallet,
            lib,
            (step.credits, to.quoting()),
            &grant,
            FlowKind::ShieldedSpend,
            (Some(step.account), check),
        )
        .await;
        let armed = match armed {
            Ok(armed) => armed,
            Err(e) if first && fresh => return Err(e),
            Err(e) => {
                // Refused before signing (another selection over notes
                // all still free, a lease that ended): the move waits,
                // unfinished.
                ran.stopped = Some(e.code().to_owned());
                break;
            }
        };
        if held.is_none() {
            *held = Some(armed.lease.clone());
            grant = armed.lease.id_string();
        }
        if first {
            authenticate(session, wallet, &armed.lease, &mut current).await?;
            record = current.record().clone();
        }
        // Arming settled every record, this one too: one that gained only
        // activity rows meanwhile is carried on from, as stored.
        if let Some(stored) = current.stored()
            && let Some(now) = rows_added(session, wallet, stored).await
        {
            record = now.record.clone();
            current = Current::Stored(now);
        }
        let opening = initial && first;
        let mut sending = noted(&record, i, StepNote::Sending, None);
        sending.opening = opening;
        let stored = match replace(session, wallet, current.stored(), sending).await {
            Ok(stored) => stored,
            Err(e) if first => return Err(e),
            Err(e) => {
                ran.stopped = Some(e.code().to_owned());
                break;
            }
        };
        current = Current::Stored(stored.clone());
        let armed_in = began.elapsed();
        first = false;
        let ids_before = lib.activity_ids().await.ok();
        let sent = pool::send_armed(session, wallet, lib, armed, &to, [0; MEMO_BYTES]).await;
        let (note, go_on) = match &sent {
            Ok(spent) if spent.state == ShieldedSpendState::Done => (StepNote::Done, true),
            Ok(_) => (StepNote::Pending, false),
            Err(e) if may_have_gone(e) => (StepNote::Pending, false),
            Err(e) => (
                StepNote::Refused {
                    code: e.code().to_owned(),
                },
                false,
            ),
        };
        tracing::info!(
            transition = i,
            of = stored.record.steps.len(),
            notes = step.notes.len(),
            hold_and_quote_ms = armed_in.as_millis() as u64,
            proof_and_broadcast_ms = (began.elapsed() - armed_in).as_millis() as u64,
            "a shielded move's transition ran"
        );
        let activity = match (&note, &sent) {
            (StepNote::Refused { .. }, _) => None,
            (_, Ok(spent)) => {
                let unresolved = spent.unresolved.as_ref();
                activity_of(lib, &record, &step, ids_before.as_ref(), unresolved).await
            }
            _ => activity_of(lib, &record, &step, ids_before.as_ref(), None).await,
        };
        let mut after = noted(&stored.record, i, note, activity);
        after.opening = false;
        // The first transition refused with nothing sent: the move never
        // began, and nothing of it runs later.
        let refused_first = opening && matches!(after.steps[i].noted, StepNote::Refused { .. });
        after.dismissed |= refused_first;
        let written = replace(session, wallet, Some(&stored), after).await;
        match &written {
            Ok(stored) => current = Current::Stored(stored.clone()),
            // The record still reads `Sending`, which the notes settle.
            Err(e) => {
                tracing::warn!(error = %e, "a shielded move's transition outcome was not noted")
            }
        }
        match sent {
            Ok(spent) => {
                ran.balance = Some(spent.balance);
                ran.unresolved = spent.unresolved;
                ran.pending_reason = spent.pending_reason;
            }
            Err(e) if refused_first => return Err(e),
            Err(e) => ran.stopped = Some(e.code().to_owned()),
        }
        if !go_on || written.is_err() {
            break;
        }
    }
    ran.record = current.record().clone();
    Ok(ran)
}

/// Tags a new record, or checks a stored one's tag, under `lease`'s
/// shielded spend key: the lease its grant began, before the call's first
/// transition is handed off. A stored record whose tag does not verify is
/// never run: it is marked, and reads unreadable from then on.
async fn authenticate(
    session: &NetworkSession,
    wallet: WalletId,
    lease: &Lease,
    current: &mut Current,
) -> Result<(), ShieldedError> {
    let key = lease
        .call_shielded_spend_key()
        .map_err(PlatformError::from)?;
    match current {
        Current::Fresh(record) => record.tag = Some(tag_of(&key, wallet, record)?),
        Current::Stored(stored) => {
            if !tag_verifies(&key, wallet, &stored.record)? {
                let id = &stored.record.id;
                tracing::warn!(%id, "a shielded move record's tag did not verify: never run");
                mark_forged(session, wallet, id).await;
                return Err(unreadable());
            }
        }
    }
    Ok(())
}

/// The record given up for good: no transition of it runs again. Best
/// effort: a record that cannot be written stays as it was, and its next
/// transition's check refuses again.
async fn stop(session: &NetworkSession, wallet: WalletId, stored: Stored) -> Stored {
    let mut after = stored.record.clone();
    after.dismissed = true;
    if after == stored.record {
        return stored;
    }
    match replace(session, wallet, Some(&stored), after).await {
        Ok(written) => written,
        Err(e) => {
            tracing::warn!(error = %e, "a stopped shielded move was not noted");
            stored
        }
    }
}

/// What the record's notes say of each transition, without the notes now:
/// for an outcome whose read of them failed after a transition went.
fn noted_states(record: &MoveRecord) -> Vec<StepState> {
    (record.steps.iter())
        .map(|s| match s.noted {
            StepNote::Done => StepState::Done,
            StepNote::Sending | StepNote::Pending => StepState::Pending,
            StepNote::Planned | StepNote::Refused { .. } => StepState::Ready,
        })
        .collect()
}

async fn outcome(lib: &impl ShieldedLib, ran: Ran) -> Result<ShieldedMoveOutcome, ShieldedError> {
    let (states, free) = match notes_now(lib).await {
        Ok(notes) => (states(&ran.record, &notes), Some(notes.free)),
        Err(e) if (ran.record.steps.iter()).any(|s| s.noted != StepNote::Planned) => {
            tracing::warn!(error = %e, "a shielded move's notes could not be read after it ran");
            (noted_states(&ran.record), None)
        }
        Err(e) => return Err(e),
    };
    let version = pool::priced_gate(lib).await.ok();
    let balance = match ran.balance {
        Some(b) => b,
        None => pool::ready_ledger(lib).await.map_or(0, |l| l.spendable),
    };
    Ok(ShieldedMoveOutcome {
        view: view_of(&ran.record, &states, free.as_ref(), version),
        balance,
        stopped: ran.stopped,
        unresolved: ran.unresolved,
        pending_reason: ran.pending_reason,
        record: None,
    })
}

/// A one-transition move's view: `quote`'s amounts, and `fee` (the fee the
/// transition was armed with, quoted again under its hold).
fn single_view(
    to: ShieldedMoveTo,
    address: String,
    quote: &ShieldedSpendQuote,
    fee: u64,
    done: bool,
) -> ShieldedMoveView {
    ShieldedMoveView {
        id: None,
        to,
        address,
        credits: quote.credits,
        fee_credits: fee,
        moved_credits: if done { quote.credits } else { 0 },
        left_credits: 0,
        remaining_credits: 0,
        expected_duffs: quote.expected_duffs,
        transitions: 1,
        done_transitions: u32::from(done),
        state: if done {
            ShieldedMoveState::Done
        } else {
            ShieldedMoveState::Pending
        },
        created_at: crate::coins::now_secs(),
        steps: vec![quote.credits],
        activities: Vec::new(),
        can_finish: false,
        resolving: false,
    }
}

fn from_spend(
    to: ShieldedMoveTo,
    quote: &ShieldedSpendQuote,
    fee: u64,
    o: ShieldedSpendOutcome,
) -> ShieldedMoveOutcome {
    let done = o.state == ShieldedSpendState::Done;
    ShieldedMoveOutcome {
        view: single_view(to, o.to, quote, fee, done),
        balance: o.balance,
        stopped: None,
        unresolved: o.unresolved,
        pending_reason: o.pending_reason,
        record: None,
    }
}

fn from_unshield(
    quote: &ShieldedSpendQuote,
    fee: u64,
    o: UnshieldToPlatformOutcome,
) -> ShieldedMoveOutcome {
    let done = o.state == ShieldedSpendState::Done;
    ShieldedMoveOutcome {
        view: single_view(ShieldedMoveTo::Platform, o.to, quote, fee, done),
        balance: o.balance,
        stopped: None,
        unresolved: o.unresolved,
        pending_reason: o.pending_reason,
        record: o.record,
    }
}

/// A move of `credits` to `to` under `grant` ([module doc](self)). A plan
/// of one transition is the ordinary spend ([`pool::unshield`],
/// [`pool::unshield_to_platform_fee`]), unchanged. A larger one is refused
/// before anything is reserved or signed when the grant does not cover its
/// total (`platform.grant_exceeded`, the grant kept); its first transition's
/// refusal is the call's error, and its record, written before the
/// hand-off, is kept dismissed until pruned. `purchase`: the gift card
/// payment a move to Core is made for. `reviewed`: asked of the plan that is
/// signed, in one transition or several, whatever the grant would cover.
pub(crate) async fn start(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    (to, purchase): (ShieldedMoveTo, Option<MovePurchase>),
    (credits, reviewed): (u64, Option<ReviewedMove>),
    grant: &str,
    (confirmed, purpose): (bool, MovePurpose),
) -> Result<ShieldedMoveOutcome, ShieldedError> {
    if to == ShieldedMoveTo::Core {
        session.check_move(wallet, purpose).await?;
    }
    pool::unhooked(lib).await?;
    let ceiling = grant_ceiling(session, wallet, grant).await;
    let (quote, steps) = pool::planned(session, move_plan(lib, to, credits, ceiling)).await?;
    if steps.len() <= 1 {
        return match to {
            ShieldedMoveTo::Core => {
                let (o, fee) = pool::unshield_fee(
                    session,
                    wallet,
                    lib,
                    (credits, reviewed),
                    (None, purchase),
                    grant,
                    (confirmed, purpose),
                )
                .await?;
                Ok(from_spend(to, &quote, fee, o))
            }
            ShieldedMoveTo::Platform => {
                let to = (None, None);
                let credits = (credits, reviewed);
                let (o, fee) = pool::unshield_to_platform_fee(
                    session, wallet, lib, credits, to, grant, confirmed,
                )
                .await?;
                Ok(from_unshield(&quote, fee, o))
            }
        };
    }
    let lock = pool::wallet_lock(session, wallet);
    let _moving = lock.lock().await;
    let _running = Moving::mark(session, wallet);
    pool::confirm_unrecorded(session, wallet, confirmed).await?;
    let (quote, steps) = pool::planned(session, move_plan(lib, to, credits, ceiling)).await?;
    if let Some(reviewed) = reviewed {
        reviewed.check(&quote)?;
    }
    let remaining = grant_cap(session, wallet, grant, BudgetPurpose::Credits).await?;
    if quote.total_credits > remaining {
        return Err(PlatformError::GrantExceeded {
            purpose: BudgetPurpose::Credits,
            needed: quote.total_credits,
            remaining,
        }
        .into());
    }
    let address = match to {
        ShieldedMoveTo::Core => {
            let address = lib.receive_address().await?;
            pool::core_address(lib.network(), &address)?;
            address.trim().to_owned()
        }
        ShieldedMoveTo::Platform => pool::own_platform_address(lib, None)
            .await?
            .to_bech32m_string(lib.network()),
    };
    let record = MoveRecord {
        v: RECORD_V,
        id: hex::encode(rand::random::<[u8; 16]>()),
        to,
        address,
        created_at: crate::coins::now_secs(),
        steps,
        dismissed: false,
        opening: false,
        tag: None,
        purchase,
    };
    prune(session, wallet, lib).await;
    let ran = run(
        session,
        wallet,
        lib,
        Current::Fresh(record),
        grant.to_owned(),
        purpose,
    )
    .await?;
    outcome(lib, ran).await
}

/// Runs the rest of the unfinished move `id` under `grant`, which must
/// cover what is left of its reviewed total: `platform.grant_exceeded`
/// before anything is signed, the grant kept. Only the record's own
/// transitions run, each only as reviewed, and only to the wallet's own
/// address: another is `shielded.invalid_address` before the grant is
/// read, and the move stops. A record whose tag does not verify under the
/// lease the grant begins is `invalid_argument` before its first
/// transition, nothing signed, and reads unreadable from then on.
pub(crate) async fn finish(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    id: &str,
    grant: &str,
) -> Result<ShieldedMoveOutcome, ShieldedError> {
    pool::unhooked(lib).await?;
    let lock = pool::wallet_lock(session, wallet);
    let _moving = lock.lock().await;
    let _running = Moving::mark(session, wallet);
    pool::confirm_unrecorded(session, wallet, false).await?;
    let stored = record(session, wallet, id)
        .await?
        .map_err(|_| unreadable())?;
    let notes = notes_now(lib).await?;
    let stored = settle(session, wallet, lib, stored, &notes.free).await?;
    let states = states(&stored.record, &notes);
    let view = view_of(&stored.record, &states, None, None);
    if view.state != ShieldedMoveState::Unfinished {
        return outcome(lib, Ran::of(stored.record)).await;
    }
    match destination(lib, &stored.record, MovePurpose::Own).await? {
        Ok(_) => {}
        Err(why) => {
            if why == NotOwn::Never {
                stop(session, wallet, stored).await;
            }
            return Err(not_own());
        }
    }
    let remaining = grant_cap(session, wallet, grant, BudgetPurpose::Credits).await?;
    if view.remaining_credits > remaining {
        return Err(PlatformError::GrantExceeded {
            purpose: BudgetPurpose::Credits,
            needed: view.remaining_credits,
            remaining,
        }
        .into());
    }
    let ran = run(
        session,
        wallet,
        lib,
        Current::Stored(stored),
        grant.to_owned(),
        MovePurpose::Own,
    )
    .await?;
    outcome(lib, ran).await
}

fn other_view(other: &Other) -> ShieldedMoveView {
    ShieldedMoveView {
        id: Some(other.id.clone()),
        to: other.to,
        address: String::new(),
        credits: 0,
        fee_credits: 0,
        moved_credits: 0,
        left_credits: 0,
        remaining_credits: 0,
        expected_duffs: None,
        transitions: 0,
        done_transitions: 0,
        state: ShieldedMoveState::Unreadable,
        created_at: other.created_at,
        steps: Vec::new(),
        activities: Vec::new(),
        can_finish: false,
        resolving: false,
    }
}

/// Gives up the rest of the move `id`: no transition of it runs again, and
/// what is left stays in Shielded. A transition the library holds still
/// finishes. A record that does not read as this build's (unreadable) is
/// left as it is and no longer shown.
pub(crate) async fn dismiss(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    id: &str,
) -> Result<ShieldedMoveView, ShieldedError> {
    let lock = pool::wallet_lock(session, wallet);
    let _moving = lock.lock().await;
    let stored = match record(session, wallet, id).await? {
        Ok(stored) => stored,
        Err(other) => {
            let (scope, key) = (scope(wallet), format!("{LEFT_PREFIX}{id}"));
            session
                .appdb_op(move |db| {
                    db.set_scoped_settings_if_durable(None, &[(&scope, &key, Some("1"))])
                })
                .await
                .map_err(engine)?;
            return Ok(other_view(&other));
        }
    };
    let after = if stored.record.dismissed {
        stored
    } else {
        let mut after = stored.record.clone();
        after.dismissed = true;
        replace(session, wallet, Some(&stored), after).await?
    };
    // Dismissed for good either way: a failed read of the notes answers
    // from the record, as an outcome does.
    Ok(match notes_now(lib).await {
        Ok(notes) => view_of(
            &after.record,
            &states(&after.record, &notes),
            Some(&notes.free),
            pool::priced_gate(lib).await.ok(),
        ),
        Err(e) => {
            tracing::warn!(error = %e, "a dismissed shielded move's notes could not be read");
            view_of(&after.record, &noted_states(&after.record), None, None)
        }
    })
}

/// Gives up the rest of every move made for the gift card order `order` of
/// `provider`, as [`dismiss`] does for one: a payment about to move that
/// rest itself (#2688) asks first, so an unfinished move's own finish never
/// moves it too. Waits for a run of the wallet's under its lock.
pub(crate) async fn stop_for_purchase(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    provider: &str,
    order: &str,
) -> Result<(), ShieldedError> {
    let lock = pool::wallet_lock(session, wallet);
    let _moving = lock.lock().await;
    for stored in records(session, wallet).await?.known {
        let made_for = (stored.record.purchase.as_ref()).is_some_and(|p| p.is_for(provider, order));
        if made_for && !stored.record.dismissed {
            let mut after = stored.record.clone();
            after.dismissed = true;
            replace(session, wallet, Some(&stored), after).await?;
        }
    }
    Ok(())
}

/// A move's run of the wallet, under its lock: while it lives a transition
/// may be with the library, noted handed off with its notes still free.
/// Dropped on any exit, an error's or a panic's too.
struct Moving<'s> {
    session: &'s NetworkSession,
    wallet: WalletId,
}

impl<'s> Moving<'s> {
    fn mark(session: &'s NetworkSession, wallet: WalletId) -> Self {
        *(session.platform.shielded_moving.lock())
            .unwrap_or_else(PoisonError::into_inner)
            .entry(wallet)
            .or_default() += 1;
        Self { session, wallet }
    }

    fn runs(session: &NetworkSession, wallet: WalletId) -> bool {
        (session.platform.shielded_moving.lock())
            .unwrap_or_else(PoisonError::into_inner)
            .contains_key(&wallet)
    }
}

impl Drop for Moving<'_> {
    fn drop(&mut self) {
        let mut moving =
            (self.session.platform.shielded_moving.lock()).unwrap_or_else(PoisonError::into_inner);
        if let Some(n) = moving.get_mut(&self.wallet) {
            *n -= 1;
            if *n == 0 {
                moving.remove(&self.wallet);
            }
        }
    }
}

/// The wallet's moves, oldest first, then those of another version.
pub(crate) async fn views(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &impl ShieldedLib,
) -> Result<Vec<ShieldedMoveView>, ShieldedError> {
    // Settled only while no move or spend of the wallet runs (one that
    // runs may hand a transition off between its note and its
    // reservation), the dispatch journal is read and no spend of unknown
    // result is marked (whose notes read free while it may still go
    // through). Best effort: a record that cannot be settled reads as it
    // is; every spend settles first anyway ([`settle_for_spend`]).
    let lock = pool::wallet_lock(session, wallet);
    let idle = lock.try_lock().ok();
    // A move running as the unlocked read begins may finish before it ends.
    let moving_then = idle.is_none() && Moving::runs(session, wallet);
    let all = records(session, wallet).await?;
    if all.known.is_empty() && all.other.is_empty() {
        return Ok(Vec::new());
    }
    let mut notes = notes_now(lib).await?;
    let settles = idle.is_some()
        && session.leases.journal_ready()
        && !session.leases.marks_unrecorded(wallet).await;
    let mut known = Vec::with_capacity(all.known.len());
    for stored in all.known {
        if !settles {
            known.push(
                attributed(lib, &stored.record)
                    .await
                    .unwrap_or(stored.record),
            );
            continue;
        }
        match settle(session, wallet, lib, stored.clone(), &notes.free).await {
            Ok(settled) => known.push(settled.record),
            Err(e) => {
                tracing::warn!(error = %e, "a shielded move record was not settled");
                known.push(stored.record);
            }
        }
    }
    // A call holding the lock may have a transition with the library, noted
    // handed off and its notes still free until it goes: in flight.
    // A move of the wallet runs (not another listing, nor a spend): its
    // transitions may be with the library.
    let busy = idle.is_none() && (moving_then || Moving::runs(session, wallet));
    // Held through the last read of the notes, so no transition is handed
    // off between the records read above and the notes below; let go before
    // anything that may go to the network. Never waited for.
    if settles {
        notes = notes_now(lib).await?;
    }
    drop(idle);
    let version = pool::priced_gate(lib).await.ok();
    let mut out = Vec::with_capacity(known.len() + all.other.len());
    for mut r in known {
        let mut states = states(&r, &notes);
        if busy {
            for (step, state) in r.steps.iter().zip(states.iter_mut()) {
                if handed(step) && *state == StepState::Ready {
                    *state = StepState::Pending;
                }
            }
        }
        let unfinished = move_state(&r, &states) == ShieldedMoveState::Unfinished;
        // An unfinished one whose address is never the wallet's reads
        // stopped; one not resolved yet waits, and offers no Finish; one
        // whose address could not be read keeps its Finish, which reads it
        // again.
        let (own, resolving) = if unfinished {
            match destination(lib, &r, MovePurpose::Own).await {
                Ok(Ok(_)) | Err(_) => (true, false),
                Ok(Err(NotOwn::Never)) => {
                    r.dismissed = true;
                    (false, false)
                }
                Ok(Err(NotOwn::Unresolved)) => (false, true),
            }
        } else {
            (false, false)
        };
        let mut view = view_of(&r, &states, Some(&notes.free), version);
        view.resolving = resolving && view.state == ShieldedMoveState::Unfinished;
        view.can_finish = view.state == ShieldedMoveState::Unfinished
            && own
            && version.is_some_and(|v| picks_its_own(&r, &states, &notes.unspent, v));
        out.push(view);
    }
    out.extend(all.other.iter().map(other_view));
    Ok(out)
}

#[cfg(test)]
pub(crate) mod plan_tests {
    use super::*;

    /// [`rows_added`] over `record` as read from `raw`, against what is
    /// stored now.
    pub(crate) async fn rows_added_after(
        session: &NetworkSession,
        wallet: WalletId,
        record: &MoveRecord,
        raw: &str,
    ) -> Option<MoveRecord> {
        let stored = Stored {
            record: record.clone(),
            raw: raw.to_owned(),
        };
        rows_added(session, wallet, &stored).await.map(|s| s.record)
    }

    pub(crate) fn plan_of(
        notes: &[ShieldedNote],
        credits: u64,
        to: ShieldedMoveTo,
        version: &PlatformVersion,
    ) -> Option<Vec<MoveStep>> {
        plan_of_sources(&account_0(notes), credits, to, version, MAX_TRANSITIONS)
    }

    pub(crate) fn account_0(notes: &[ShieldedNote]) -> Sources {
        Sources::from([(dw_vault::SHIELDED_ACCOUNT, notes.to_vec())])
    }

    pub(crate) fn plan_of_sources(
        sources: &Sources,
        credits: u64,
        to: ShieldedMoveTo,
        version: &PlatformVersion,
        ceiling: usize,
    ) -> Option<Vec<MoveStep>> {
        let limits = limits(to, version).unwrap();
        plan(sources, credits, to.kind(), version, limits, ceiling).unwrap()
    }

    pub(crate) async fn write(session: &NetworkSession, wallet: WalletId, record: &MoveRecord) {
        replace(session, wallet, None, record.clone())
            .await
            .unwrap();
    }

    /// Writes `raw` as the record `id`, as it is.
    pub(crate) async fn write_raw(session: &NetworkSession, wallet: WalletId, id: &str, raw: &str) {
        let (scope, key, raw) = (scope(wallet), key_of(id), raw.to_owned());
        session
            .appdb_op(move |db| {
                db.set_scoped_settings_if_durable(None, &[(&scope, &key, Some(&raw))])
            })
            .await
            .unwrap();
    }

    pub(crate) async fn read_raw(
        session: &NetworkSession,
        wallet: WalletId,
        id: &str,
    ) -> Option<String> {
        let (scope, key) = (scope(wallet), key_of(id));
        session
            .appdb_op(move |db| db.setting(&scope, &key))
            .await
            .unwrap()
    }

    pub(crate) async fn read_all(session: &NetworkSession, wallet: WalletId) -> Vec<MoveRecord> {
        (records(session, wallet).await.unwrap().known.into_iter())
            .map(|s| s.record)
            .collect()
    }

    /// [`lay_out`] of `credits` in the transitions of `order`, as a plan.
    pub(crate) fn lay_out_of(
        sources: &Sources,
        order: &[(u32, usize)],
        credits: u64,
        to: ShieldedMoveTo,
        version: &PlatformVersion,
    ) -> Option<Vec<MoveStep>> {
        let limits = limits(to, version).unwrap();
        match lay_out(sources, order, credits, to.kind(), version, limits).unwrap() {
            Layout::Steps(steps) => Some(steps),
            Layout::Short | Layout::Under(_) => None,
        }
    }

    /// [`run`] of the stored record `id` under `grant`, past the checks a
    /// finish makes first.
    pub(crate) async fn run_stored(
        session: &Arc<NetworkSession>,
        wallet: WalletId,
        lib: &impl ShieldedLib,
        id: &str,
        grant: &str,
    ) -> Result<MoveRecord, ShieldedError> {
        let stored = record(session, wallet, id)
            .await?
            .map_err(|_| unreadable())?;
        let ran = run(
            session,
            wallet,
            lib,
            Current::Stored(stored),
            grant.to_owned(),
            MovePurpose::Own,
        )
        .await?;
        Ok(ran.record)
    }

    /// Marks (or unmarks) a move of `wallet` as running, as a move's run does.
    pub(crate) fn set_moving(session: &NetworkSession, wallet: WalletId, on: bool) {
        let mut moving =
            (session.platform.shielded_moving.lock()).unwrap_or_else(PoisonError::into_inner);
        let n = moving.entry(wallet).or_default();
        *n = if on { *n + 1 } else { n.saturating_sub(1) };
        if *n == 0 {
            moving.remove(&wallet);
        }
    }

    /// Prunes the wallet's records now.
    pub(crate) async fn prune_now(
        session: &NetworkSession,
        wallet: WalletId,
        lib: &impl ShieldedLib,
    ) {
        prune(session, wallet, lib).await;
    }

    pub(crate) fn min_of(to: ShieldedMoveTo, version: &PlatformVersion) -> u64 {
        limits(to, version).unwrap().min
    }

    pub(crate) fn whole_of(
        notes: &[ShieldedNote],
        to: ShieldedMoveTo,
        version: &PlatformVersion,
    ) -> (u64, bool) {
        whole_of_sources(&account_0(notes), to, version, MAX_TRANSITIONS)
    }

    pub(crate) fn whole_of_sources(
        sources: &Sources,
        to: ShieldedMoveTo,
        version: &PlatformVersion,
        ceiling: usize,
    ) -> (u64, bool) {
        let limits = limits(to, version).unwrap();
        whole(sources, to.kind(), version, limits, ceiling).unwrap()
    }
}
