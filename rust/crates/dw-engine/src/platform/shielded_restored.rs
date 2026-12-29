//! Shielded rows a restore or a restart rebuilds (issue 283).
//!
//! The library keeps the pool's activity in memory, so after a restore or a
//! restart every row comes from its scan. The scan dates nothing and groups
//! notes by the batch that found them, so one Core -> Shielded -> Core round
//! trip can read as an undated spend of any amount, and nothing says which
//! Core transactions were its legs.
//!
//! The wallet's Core legs pin those notes down, each to the credit:
//! - a note one of the wallet's asset locks paid in, less exactly
//!   Platform's pool fee, is that shield, dated by its lock, when the locks
//!   of that value are as many as the shields of it (earlier locks take
//!   earlier notes);
//! - spends whose value less their change one of the wallet's asset unlocks
//!   received, less exactly Platform's withdrawal fee and the payout's Core
//!   fee, are that withdrawal, dated by its unlock, when no other spends or
//!   unlock fit the same value.
//!
//! The scan's rows keep only what neither explains. Display only: nothing
//! here is stored, and the rows a device recorded itself stay as they are.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use dashcore::blockdata::transaction::special_transaction::TransactionPayload;
use dashcore::{ScriptBuf, TxOut, Txid};
use dpp::balances::credits::CREDITS_PER_DUFF;
use key_wallet::transaction_checking::TransactionContext;
use platform_wallet::wallet::shielded::{
    ShieldedActivityEntry, ShieldedActivityKind as Kind, ShieldedActivityStatus as Status,
    ShieldedDirection as Direction, ShieldedNote, compute_activity_id, sort_activity_for_display,
};

use crate::history::{LockFamily, TxEntry, timestamp_of};

/// The most spends one withdrawal or send is matched across, and the most
/// unmatched spends for which sets of more than one are tried.
const MAX_SPENDS: usize = 3;
const MAX_SPENDS_SEARCHED: usize = 20;
/// Upper limit for testing the single full-pool set on a change-less Max send.
const MAX_FULL_POOL_SPENDS: usize = 64;

/// One Core transaction of the wallet that moved value to or from the pool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CoreLeg {
    pub(crate) txid: Txid,
    /// A shield lock's credit output, or an unlock output's value, in
    /// credits.
    pub(crate) credits: u64,
    /// The transaction's display time (UNIX seconds), as Core history shows it.
    pub(crate) at: u64,
    /// An unlock output's script; empty for a lock.
    pub(crate) script: Vec<u8>,
}

/// The wallet's shield locks and asset-unlock outputs.
#[derive(Debug, Clone, Default)]
pub(crate) struct CoreLegs {
    pub(crate) shields: Vec<CoreLeg>,
    pub(crate) unlocks: Vec<CoreLeg>,
}

/// Platform's fees, in credits.
pub(crate) trait Fees {
    /// What a shield from Core takes from its lock.
    fn shield(&self) -> u64;
    /// What a withdrawal of `out` credits from `spends` notes takes as
    /// Platform's fee, and what its unlock pays on Core.
    fn withdrawal(&self, out: u64, spends: usize) -> Option<(u64, u64)>;
    /// What a shielded-to-shielded transfer spending `spends` notes takes as
    /// Platform's fee.
    fn transfer(&self, spends: usize) -> Option<u64>;
}

/// Chronological bounds (UNIX seconds) inferred for an undated scan-derived
/// row from dated notes it spent, dated rows that spent its outputs, or
/// commitment-tree order against dated anchors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct TimeBound {
    pub(crate) not_before: Option<u64>,
    pub(crate) not_after: Option<u64>,
}

/// The rows to show, sorted for display, the Core transaction of each row
/// this module matched to a leg, and chronological bounds for remaining
/// undated rows, by row id.
#[derive(Debug, Default)]
pub(crate) struct Restored {
    pub(crate) rows: Vec<ShieldedActivityEntry>,
    pub(crate) legs: HashMap<[u8; 32], Txid>,
    pub(crate) bounds: HashMap<[u8; 32], TimeBound>,
}

impl Restored {
    pub(crate) fn as_they_are(rows: Vec<ShieldedActivityEntry>) -> Self {
        Self {
            rows,
            legs: HashMap::new(),
            bounds: HashMap::new(),
        }
    }
}

/// A row the scan derived: the library records every row of its own with
/// the time it made it.
pub(crate) fn scanned(e: &ShieldedActivityEntry) -> bool {
    e.created_at_ms == 0
}

/// A row this module leaves as it is, whose notes are its own: one the
/// device recorded, or a scan's row other than a receipt or a spend (a send
/// to another address).
fn kept(e: &ShieldedActivityEntry) -> bool {
    !scanned(e) || !matches!(e.kind, Kind::Received | Kind::ShieldedSpend)
}

/// The nullifier a note's `rho` names: the note an action spent beside
/// this output (`orchard::Note` bytes: recipient 43, value 8, rho 32).
pub(super) fn rho(note: &ShieldedNote) -> Option<[u8; 32]> {
    note.note_data.get(51..83)?.try_into().ok()
}

/// One spend of a note no recorded row holds, with the notes the scan links
/// to it as change.
struct Spend<'a> {
    note: &'a ShieldedNote,
    change: Vec<&'a ShieldedNote>,
}

impl Spend<'_> {
    /// What left the pool: the note less its change.
    fn out(&self) -> u64 {
        let change: u64 = self.change.iter().map(|c| c.value).sum();
        self.note.value.saturating_sub(change)
    }
}

/// `entries` (the library's rows, sorted for display) with the scan's rows
/// reconciled against the wallet's `notes` and Core `legs` at `fees`.
pub(crate) fn restore(
    entries: Vec<ShieldedActivityEntry>,
    notes: &[ShieldedNote],
    legs: &CoreLegs,
    fees: &impl Fees,
) -> Restored {
    if !entries.iter().any(scanned) {
        return Restored::as_they_are(entries);
    }
    let recorded = entries.iter().filter(|e| kept(e));
    let held_cmxs: HashSet<[u8; 32]> = recorded
        .clone()
        .flat_map(|e| e.note_cmxs.iter().copied())
        .collect();
    let held_nullifiers: HashSet<[u8; 32]> = recorded
        .clone()
        .flat_map(|e| e.spent_nullifiers.iter().copied())
        .collect();
    let by_nullifier: HashMap<[u8; 32], &ShieldedNote> =
        notes.iter().map(|n| (n.nullifier, n)).collect();
    let by_cmx: HashMap<[u8; 32], &ShieldedNote> = notes.iter().map(|n| (n.cmx, n)).collect();
    let parent =
        |n: &ShieldedNote| rho(n).filter(|r| by_nullifier.get(r).is_some_and(|p| p.cmx != n.cmx));
    let free: Vec<&ShieldedNote> = (notes.iter())
        .filter(|n| !held_cmxs.contains(&n.cmx))
        .collect();
    let mut children: HashMap<[u8; 32], Vec<&ShieldedNote>> = HashMap::new();
    for n in &free {
        if let Some(p) = parent(n) {
            children.entry(p).or_default().push(n);
        }
    }

    let mut explained_cmxs: HashSet<[u8; 32]> = HashSet::new();
    let mut explained_nullifiers: HashSet<[u8; 32]> = HashSet::new();
    let mut made: Vec<(ShieldedActivityEntry, Txid)> = Vec::new();

    // Shields: the locks of one credit value take the notes they paid in
    // only when they are as many as those notes and the shields of that value
    // the device recorded. Any other lock of that value (an identity's
    // registration or top-up, a Platform address's funding) leaves them all as
    // they are. Earlier locks take earlier notes.
    let incoming: Vec<&ShieldedNote> = (free.iter().copied())
        .filter(|n| parent(n).is_none() && n.value > 0)
        .collect();
    let recorded_shields: Vec<&ShieldedActivityEntry> = (entries.iter())
        .filter(|e| !scanned(e) && e.kind == Kind::ShieldFromAssetLock)
        .collect();
    let mut locks_by_value: BTreeMap<u64, Vec<&CoreLeg>> = BTreeMap::new();
    for leg in &legs.shields {
        if let Some(value) = leg.credits.checked_sub(fees.shield()) {
            locks_by_value.entry(value).or_default().push(leg);
        }
    }
    for (value, mut locks) in locks_by_value {
        let mut paid_in: Vec<(Option<u64>, Option<&ShieldedNote>)> = (incoming.iter())
            .filter(|n| n.value == value)
            .map(|n| (Some(n.position), Some(*n)))
            .collect();
        paid_in.extend(
            (recorded_shields.iter())
                .filter(|e| e.amount == value)
                .map(|e| {
                    let own = e.note_cmxs.iter().filter_map(|c| by_cmx.get(c));
                    (own.map(|n| n.position).min(), None)
                }),
        );
        let unordered = paid_in.iter().any(|(position, _)| position.is_none());
        if unordered || paid_in.len() != locks.len() || paid_in.iter().all(|(_, n)| n.is_none()) {
            continue;
        }
        locks.sort_by_key(|l| (l.at, l.txid));
        paid_in.sort_by_key(|(position, _)| *position);
        for (leg, (_, note)) in locks.into_iter().zip(paid_in) {
            if let Some(note) = note {
                explained_cmxs.insert(note.cmx);
                made.push((shield_row(note, leg), leg.txid));
            }
        }
    }

    // Withdrawals: each recorded withdrawal keeps the unlocks to its address
    // its amount and fee paid; all of them when none is, or when it records
    // no fee these fees give.
    let mut unlocks_taken: HashSet<usize> = HashSet::new();
    for e in (entries.iter()).filter(|e| !scanned(e) && e.kind == Kind::Withdrawal) {
        let to = e.counterparty.as_deref();
        let unlocked = e.fee.and_then(|fee| {
            let out = e.amount.checked_add(fee)?;
            let (charged, unlocked) = fees.withdrawal(out, e.spent_nullifiers.len())?;
            (charged == fee).then_some(unlocked)
        });
        let to_it: Vec<usize> = (0..legs.unlocks.len())
            .filter(|&u| to == Some(legs.unlocks[u].script.as_slice()))
            .collect();
        let paid: Vec<usize> = (to_it.iter().copied())
            .filter(|&u| unlocked == Some(legs.unlocks[u].credits))
            .collect();
        unlocks_taken.extend(if paid.is_empty() { to_it } else { paid });
    }
    let spends: Vec<Spend<'_>> = (notes.iter())
        .filter(|n| n.is_spent && !held_nullifiers.contains(&n.nullifier))
        .map(|note| Spend {
            note,
            change: children.get(&note.nullifier).cloned().unwrap_or_default(),
        })
        .collect();
    // An unlock value one set of spends alone could have paid, and one
    // unlock alone received, is that set's withdrawal; a spend two such sets
    // share stays as it is.
    let mut paying: HashMap<u64, Vec<(Vec<usize>, u64, u64)>> = HashMap::new();
    for size in 1..=MAX_SPENDS.min(spends.len()) {
        if size > 1 && spends.len() > MAX_SPENDS_SEARCHED {
            break;
        }
        for set in subsets(spends.len(), size) {
            let out: u64 = set.iter().map(|&i| spends[i].out()).sum();
            if let Some((fee, unlocked)) = fees.withdrawal(out, size) {
                paying.entry(unlocked).or_default().push((set, out, fee));
            }
        }
    }
    let mut found: Vec<(usize, Vec<usize>, u64, u64)> = Vec::new();
    for (unlocked, sets) in paying {
        let [(set, out, fee)] = &sets[..] else {
            continue;
        };
        let mut paid = (0..legs.unlocks.len())
            .filter(|u| !unlocks_taken.contains(u) && legs.unlocks[*u].credits == unlocked);
        if let (Some(u), None) = (paid.next(), paid.next()) {
            found.push((u, set.clone(), *out, *fee));
        }
    }
    let mut sets_per_spend: HashMap<usize, usize> = HashMap::new();
    for i in found.iter().flat_map(|(_, set, ..)| set) {
        *sets_per_spend.entry(*i).or_default() += 1;
    }
    found.retain(|(_, set, ..)| set.iter().all(|i| sets_per_spend[i] == 1));
    found.sort_unstable();
    for (u, set, out, fee) in found {
        let taken: Vec<&Spend<'_>> = set.iter().map(|&i| &spends[i]).collect();
        for s in &taken {
            explained_nullifiers.insert(s.note.nullifier);
            explained_cmxs.extend(s.change.iter().map(|c| c.cmx));
        }
        let leg = &legs.unlocks[u];
        made.push((withdrawal_row(&taken, leg, out, fee), leg.txid));
    }

    let (mut rows, matched) = if made.is_empty() {
        (entries, HashMap::new())
    } else {
        let mut rows: Vec<ShieldedActivityEntry> = (entries.into_iter())
            .filter_map(|e| {
                residual(
                    e,
                    &by_cmx,
                    &by_nullifier,
                    &explained_cmxs,
                    &explained_nullifiers,
                )
            })
            .collect();
        let mut matched = HashMap::new();
        for (row, txid) in made {
            matched.insert(row.id, txid);
            rows.push(row);
        }
        sort_activity_for_display(&mut rows);
        (rows, matched)
    };
    match_sent_spends(&mut rows, notes, &by_cmx, &by_nullifier, fees);
    let bounds = bounds_of(&rows, notes, &matched);
    Restored {
        rows,
        legs: matched,
        bounds,
    }
}

/// Matches scan-derived outgoing `Sent` rows (which lack a Core leg and, on a
/// change-less Max send or partial rho linkage, lack complete `spent_nullifiers`
/// or exact `fee`) to the wallet's unaccounted spent notes by exact transfer
/// value + `fees.transfer(spends)`. Only unique, non-overlapping matches from an
/// untruncated search are accepted.
fn match_sent_spends(
    rows: &mut [ShieldedActivityEntry],
    notes: &[ShieldedNote],
    by_cmx: &HashMap<[u8; 32], &ShieldedNote>,
    by_nullifier: &HashMap<[u8; 32], &ShieldedNote>,
    fees: &impl Fees,
) {
    let claimed_nullifiers: HashSet<[u8; 32]> = rows
        .iter()
        .flat_map(|e| e.spent_nullifiers.iter().copied())
        .collect();
    let free_spends: Vec<&ShieldedNote> = notes
        .iter()
        .filter(|n| n.is_spent && !claimed_nullifiers.contains(&n.nullifier))
        .collect();
    let mut found: Vec<(usize, Vec<usize>, u64)> = Vec::new();

    for (row_idx, row) in rows.iter().enumerate() {
        if !scanned(row) || row.kind != Kind::Sent || row.direction != Direction::Out {
            continue;
        }
        let mut already: Vec<[u8; 32]> = Vec::new();
        let mut already_sum: u64 = 0;
        let mut missing_note = false;
        for nf in &row.spent_nullifiers {
            if already.contains(nf) {
                continue;
            }
            match by_nullifier.get(nf) {
                Some(n) => {
                    already.push(*nf);
                    match already_sum.checked_add(n.value) {
                        Some(v) => already_sum = v,
                        None => {
                            missing_note = true;
                            break;
                        }
                    }
                }
                None => {
                    missing_note = true;
                    break;
                }
            }
        }
        if missing_note {
            continue;
        }
        let Some(change_total) = row
            .note_cmxs
            .iter()
            .filter_map(|c| by_cmx.get(c))
            .try_fold(0u64, |acc, n| acc.checked_add(n.value))
        else {
            continue;
        };
        let Some(target) = row.amount.checked_add(change_total) else {
            continue;
        };

        // Fast path: if the rho-linked inputs alone already balance at the
        // exact consensus transfer fee, no completion search is needed.
        // A scanned fee that does not match the consensus fee (e.g. partial
        // rho linkage of a multi-input send) still enters completion.
        if !already.is_empty()
            && let Some(expected_fee) = fees.transfer(already.len())
            && target.checked_add(expected_fee) == Some(already_sum)
        {
            if row.fee != Some(expected_fee) {
                found.push((row_idx, Vec::new(), expected_fee));
            }
            continue;
        }

        let max_extra = MAX_SPENDS
            .saturating_sub(already.len())
            .min(free_spends.len());
        // If enumerating subsets up to `max_extra` would be truncated, leave
        // the inputs unknown rather than treating a partial search as unique.
        if max_extra > 1 && free_spends.len() > MAX_SPENDS_SEARCHED {
            continue;
        }

        let mut matches: Vec<(Vec<usize>, u64)> = Vec::new();
        let mut check_extra = |extra: Vec<usize>| {
            let total_spends = already.len() + extra.len();
            if total_spends == 0 {
                return;
            }
            let Some(fee) = fees.transfer(total_spends) else {
                return;
            };
            let Some(needed) = target.checked_add(fee) else {
                return;
            };
            let Some(extra_sum) = extra
                .iter()
                .try_fold(0u64, |acc, &i| acc.checked_add(free_spends[i].value))
            else {
                return;
            };
            if already_sum.checked_add(extra_sum) == Some(needed) {
                matches.push((extra, fee));
            }
        };
        let mut tested_full = false;
        for size in 0..=max_extra {
            if size == free_spends.len() {
                tested_full = true;
            }
            for extra in subsets(free_spends.len(), size) {
                check_extra(extra);
            }
        }
        if !tested_full
            && !free_spends.is_empty()
            && already.len() + free_spends.len() <= MAX_FULL_POOL_SPENDS
        {
            check_extra((0..free_spends.len()).collect());
        }
        if let [(extra, fee)] = &matches[..] {
            found.push((row_idx, extra.clone(), *fee));
        }
    }

    let mut rows_per_spend: HashMap<usize, usize> = HashMap::new();
    for i in found.iter().flat_map(|(_, extra, _)| extra) {
        *rows_per_spend.entry(*i).or_default() += 1;
    }
    for (row_idx, extra, fee) in found {
        if !extra.iter().all(|i| rows_per_spend[i] == 1) {
            continue;
        }
        let row = &mut rows[row_idx];
        for i in extra {
            let nf = free_spends[i].nullifier;
            if !row.spent_nullifiers.contains(&nf) {
                row.spent_nullifiers.push(nf);
            }
        }
        row.fee = Some(fee);
    }
}

/// Chronological bounds for every undated row in `entries`, from dated rows
/// (`created_at_ms > 0`) and the wallet's `notes`.
///
/// `core_legs` names rows whose timestamp came from a Core transaction rather
/// than Platform execution: a Core asset lock (`ShieldFromAssetLock`) can be
/// applied later (`resume_shield`), so its time is a valid lower bound only; a
/// Core asset unlock (`Withdrawal`) confirms at or after Platform execution,
/// so its time is a valid upper bound only.
pub(crate) fn bounds_of(
    entries: &[ShieldedActivityEntry],
    notes: &[ShieldedNote],
    core_legs: &HashMap<[u8; 32], Txid>,
) -> HashMap<[u8; 32], TimeBound> {
    if !entries.iter().any(scanned) {
        return HashMap::new();
    }
    let by_cmx: HashMap<[u8; 32], &ShieldedNote> = notes.iter().map(|n| (n.cmx, n)).collect();
    let by_nullifier: HashMap<[u8; 32], &ShieldedNote> =
        notes.iter().map(|n| (n.nullifier, n)).collect();

    let mut note_created_at: HashMap<[u8; 32], u64> = HashMap::new();
    let mut note_spent_at: HashMap<[u8; 32], u64> = HashMap::new();
    let mut lower_anchors: Vec<(u64, u64)> = Vec::new();
    let mut upper_anchors: Vec<(u64, u64)> = Vec::new();

    for e in entries.iter().filter(|e| !scanned(e)) {
        let t = e.created_at_ms / 1000;
        if t == 0 {
            continue;
        }
        let from_core = core_legs.contains_key(&e.id);
        let valid_lower = !(from_core && e.kind == Kind::Withdrawal);
        let valid_upper = !(from_core && e.kind == Kind::ShieldFromAssetLock);

        for c in &e.note_cmxs {
            if let Some(n) = by_cmx.get(c) {
                if valid_lower {
                    note_created_at
                        .entry(n.nullifier)
                        .and_modify(|prev| *prev = (*prev).min(t))
                        .or_insert(t);
                    lower_anchors.push((n.position, t));
                }
                if valid_upper {
                    upper_anchors.push((n.position, t));
                }
            }
        }
        if let Some(pos) = e.min_note_position {
            if valid_lower {
                lower_anchors.push((pos, t));
            }
            if valid_upper {
                upper_anchors.push((pos, t));
            }
        }
        if valid_upper {
            for nf in &e.spent_nullifiers {
                note_spent_at
                    .entry(*nf)
                    .and_modify(|prev| *prev = (*prev).min(t))
                    .or_insert(t);
            }
        }
    }

    if note_created_at.is_empty()
        && note_spent_at.is_empty()
        && lower_anchors.is_empty()
        && upper_anchors.is_empty()
    {
        return HashMap::new();
    }

    lower_anchors.sort_unstable_by_key(|&(pos, _)| pos);
    let mut prefix_max: Vec<u64> = Vec::with_capacity(lower_anchors.len());
    let mut running_max = 0u64;
    for &(_, t) in &lower_anchors {
        running_max = running_max.max(t);
        prefix_max.push(running_max);
    }

    upper_anchors.sort_unstable_by_key(|&(pos, _)| pos);
    let mut suffix_min: Vec<u64> = vec![0; upper_anchors.len()];
    let mut running_min = u64::MAX;
    for (i, &(_, t)) in upper_anchors.iter().enumerate().rev() {
        running_min = running_min.min(t);
        suffix_min[i] = running_min;
    }

    let bump_max = |slot: &mut Option<u64>, t: u64| {
        *slot = Some(slot.map_or(t, |prev| prev.max(t)));
    };
    let bump_min = |slot: &mut Option<u64>, t: u64| {
        *slot = Some(slot.map_or(t, |prev| prev.min(t)));
    };

    let mut bounds = HashMap::new();
    for e in entries.iter().filter(|e| scanned(e)) {
        let mut not_before: Option<u64> = None;
        let mut not_after: Option<u64> = None;

        for nf in &e.spent_nullifiers {
            if let Some(&t) = note_created_at.get(nf) {
                bump_max(&mut not_before, t);
            }
            if let Some(n) = by_nullifier.get(nf) {
                let idx = lower_anchors.partition_point(|&(pos, _)| pos <= n.position);
                if idx > 0 {
                    bump_max(&mut not_before, prefix_max[idx - 1]);
                }
            }
        }

        let own_positions: Vec<u64> = e
            .note_cmxs
            .iter()
            .filter_map(|c| by_cmx.get(c).map(|n| n.position))
            .collect();
        if let Some(min_pos) = own_positions
            .iter()
            .copied()
            .chain(e.min_note_position)
            .min()
        {
            let idx = lower_anchors.partition_point(|&(pos, _)| pos < min_pos);
            if idx > 0 {
                bump_max(&mut not_before, prefix_max[idx - 1]);
            }
        }

        for c in &e.note_cmxs {
            if let Some(n) = by_cmx.get(c)
                && let Some(&t) = note_spent_at.get(&n.nullifier)
            {
                bump_min(&mut not_after, t);
            }
        }
        if let Some(max_pos) = own_positions
            .iter()
            .copied()
            .chain(e.min_note_position)
            .max()
        {
            let idx = upper_anchors.partition_point(|&(pos, _)| pos <= max_pos);
            if idx < upper_anchors.len() {
                bump_min(&mut not_after, suffix_min[idx]);
            }
        }

        if let (Some(b), Some(a)) = (not_before, not_after)
            && b > a
        {
            not_before = Some(a);
            not_after = Some(b);
        }
        if not_before.is_some() || not_after.is_some() {
            bounds.insert(
                e.id,
                TimeBound {
                    not_before,
                    not_after,
                },
            );
        }
    }
    bounds
}

/// Every `size`-element subset of `0..n`, in lexicographic order.
fn subsets(n: usize, size: usize) -> Vec<Vec<usize>> {
    fn go(start: usize, n: usize, size: usize, cur: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
        if cur.len() == size {
            out.push(cur.clone());
            return;
        }
        for i in start..n {
            cur.push(i);
            go(i + 1, n, size, cur, out);
            cur.pop();
        }
    }
    let mut out = Vec::new();
    go(0, n, size, &mut Vec::with_capacity(size), &mut out);
    out
}

/// The row of a shield from Core, as the device that made it records one:
/// its id is the note's (the shield's only output), its time the lock's.
fn shield_row(note: &ShieldedNote, leg: &CoreLeg) -> ShieldedActivityEntry {
    ShieldedActivityEntry {
        id: compute_activity_id(&[note.cmx]),
        kind: Kind::ShieldFromAssetLock,
        direction: Direction::In,
        amount: note.value,
        fee: None,
        counterparty: None,
        memo: None,
        block_height: None,
        status: Status::Confirmed,
        created_at_ms: leg.at.saturating_mul(1000),
        min_note_position: Some(note.position),
        note_cmxs: vec![note.cmx],
        spent_nullifiers: Vec::new(),
    }
}

/// The row of a withdrawal of `out` credits to the wallet's Core address,
/// as the device that made it records one: the amount withdrawn, Platform's
/// fee, and, when it had change, the change outputs' id.
fn withdrawal_row(
    spends: &[&Spend<'_>],
    leg: &CoreLeg,
    out: u64,
    fee: u64,
) -> ShieldedActivityEntry {
    let change: Vec<[u8; 32]> = spends
        .iter()
        .flat_map(|s| s.change.iter().map(|c| c.cmx))
        .collect();
    let nullifiers: Vec<[u8; 32]> = spends.iter().map(|s| s.note.nullifier).collect();
    ShieldedActivityEntry {
        id: compute_activity_id(if change.is_empty() {
            &nullifiers
        } else {
            &change
        }),
        kind: Kind::Withdrawal,
        direction: Direction::Out,
        amount: out.saturating_sub(fee),
        fee: Some(fee),
        counterparty: Some(leg.script.clone()),
        memo: None,
        block_height: None,
        status: Status::Confirmed,
        created_at_ms: leg.at.saturating_mul(1000),
        min_note_position: spends
            .iter()
            .flat_map(|s| &s.change)
            .map(|c| c.position)
            .min(),
        note_cmxs: change,
        spent_nullifiers: nullifiers,
    }
}

/// Whether `e` has the shape of a payment the Dash wallet made to someone
/// else's shielded address (issue 2551): a confirmed send of one note to an
/// address not the wallet's that names none of the wallet's notes spent. A
/// send from the pool spends some: the library records them; the scan or
/// [`match_sent_spends`] links them only when it can, so a scanned row that
/// names none may still have spent some ([`paid_from_core`]).
pub(crate) fn may_be_paid_from_core(e: &ShieldedActivityEntry) -> bool {
    e.kind == Kind::Sent
        && e.direction == Direction::Out
        && e.status == Status::Confirmed
        && e.note_cmxs.len() == 1
        && e.spent_nullifiers.is_empty()
}

/// The rows of `rows` that payments the Dash wallet made to someone else's
/// shielded address added, each with the lock that paid it (issue 2551).
/// Read from the chain alone, so a restored wallet or another install
/// reads them as the device that made them did.
///
/// A row of that shape ([`may_be_paid_from_core`]) spent none of the
/// wallet's notes when the device recorded it, or, for the scan's row, when
/// the wallet's spent `notes` no row names are worth less than its amount:
/// they cannot have paid it. Such a row is paid by the one lock of `locks`
/// (the wallet's shield locks that may pay someone else) that `matched`
/// does not already give a row, whose credits less Platform's pool fee
/// `shield_fee` are the row's amount, when no other row of that amount may
/// claim a lock of it: another row of that shape, or a row that is not a
/// send out (an own shield of it). Anything else is ambiguous, and its rows
/// stay as they are.
pub(crate) fn paid_from_core(
    rows: &[ShieldedActivityEntry],
    locks: &[CoreLeg],
    matched: &HashMap<[u8; 32], Txid>,
    notes: &[ShieldedNote],
    shield_fee: u64,
) -> HashMap<[u8; 32], Txid> {
    let taken: HashSet<&Txid> = matched.values().collect();
    let open: Vec<&ShieldedActivityEntry> = (rows.iter())
        .filter(|e| !matched.contains_key(&e.id))
        .collect();
    let claimed: HashSet<&[u8; 32]> = rows.iter().flat_map(|e| &e.spent_nullifiers).collect();
    let unclaimed = (notes.iter())
        .filter(|n| n.is_spent && !claimed.contains(&n.nullifier))
        .fold(0u64, |sum, n| sum.saturating_add(n.value));
    let spent_none = |e: &ShieldedActivityEntry| !scanned(e) || unclaimed < e.amount;
    let mut paid = HashMap::new();
    for row in (open.iter()).filter(|e| may_be_paid_from_core(e) && spent_none(e)) {
        let fits: BTreeSet<Txid> = (locks.iter())
            .filter(|l| !taken.contains(&l.txid))
            .filter(|l| l.credits.checked_sub(shield_fee) == Some(row.amount))
            .map(|l| l.txid)
            .collect();
        let [txid] = fits.into_iter().collect::<Vec<_>>()[..] else {
            continue;
        };
        let rival = open.iter().any(|e| {
            e.id != row.id
                && e.amount == row.amount
                && (may_be_paid_from_core(e) || e.direction != Direction::Out)
        });
        if !rival {
            paid.insert(row.id, txid);
        }
    }
    paid
}

/// A lock's leg at `at`: the credits of its credit `outputs`.
pub(crate) fn lock_leg<'a>(
    txid: Txid,
    at: u64,
    outputs: impl IntoIterator<Item = &'a TxOut>,
) -> CoreLeg {
    CoreLeg {
        txid,
        credits: (outputs.into_iter())
            .map(|o| o.value)
            .sum::<u64>()
            .saturating_mul(CREDITS_PER_DUFF),
        at,
        script: Vec::new(),
    }
}

/// The settled asset locks of `txs` (mined or InstantSend-locked) with a
/// credit output that pays the wallet's shielded funding account
/// (`funding`), each with the credits of those outputs alone, less those
/// `own` names a shield to the wallet itself: the locks that may have paid
/// someone else's shielded address ([`paid_from_core`]). Ordered by txid.
pub(crate) fn paying_locks(
    txs: &HashMap<Txid, TxEntry>,
    funding: &BTreeMap<ScriptBuf, LockFamily>,
    own: &HashSet<Txid>,
) -> Vec<CoreLeg> {
    let mut locks: Vec<CoreLeg> = (txs.iter())
        .filter(|(txid, _)| !own.contains(*txid))
        .filter_map(|(txid, e)| {
            let Some(TransactionPayload::AssetLockPayloadType(p)) =
                &e.tx.special_transaction_payload
            else {
                return None;
            };
            let settled = e.context.block_info().is_some()
                || e.instant_locked
                || matches!(e.context, TransactionContext::InstantSend(_));
            let shield: Vec<&TxOut> = (p.credit_outputs.iter())
                .filter(|o| funding.get(&o.script_pubkey) == Some(&LockFamily::Shield))
                .collect();
            (settled && !shield.is_empty())
                .then(|| lock_leg(*txid, timestamp_of(e).unwrap_or(0), shield))
        })
        .collect();
    locks.sort_by_key(|l| l.txid);
    locks
}

/// What is left of a scan's receipt or spend row once the Core legs explain
/// some of its notes: the row as it was when they explain none, no row when
/// they explain all of it or it holds only zero-value padding. Notes left
/// with no spend read as the library reads unlinked ones: a receipt stays
/// one, anything else is a self-transfer, never money arriving.
fn residual(
    mut e: ShieldedActivityEntry,
    by_cmx: &HashMap<[u8; 32], &ShieldedNote>,
    by_nullifier: &HashMap<[u8; 32], &ShieldedNote>,
    explained_cmxs: &HashSet<[u8; 32]>,
    explained_nullifiers: &HashSet<[u8; 32]>,
) -> Option<ShieldedActivityEntry> {
    if kept(&e) {
        return Some(e);
    }
    let own: BTreeSet<[u8; 32]> = (e.note_cmxs.iter().copied())
        .filter(|c| by_cmx.contains_key(c))
        .collect();
    let touched = own.iter().any(|c| explained_cmxs.contains(c))
        || e.spent_nullifiers
            .iter()
            .any(|n| explained_nullifiers.contains(n));
    let zero = |c: &[u8; 32]| by_cmx.get(c).is_some_and(|n| n.value == 0);
    if !touched {
        let padding = e.spent_nullifiers.is_empty() && !own.is_empty() && own.iter().all(zero);
        return (!padding).then_some(e);
    }
    let kept: Vec<[u8; 32]> = (own.into_iter())
        .filter(|c| !explained_cmxs.contains(c) && !zero(c))
        .collect();
    let spent: Vec<[u8; 32]> = (e.spent_nullifiers.iter().copied())
        .filter(|n| !explained_nullifiers.contains(n))
        .collect();
    if kept.is_empty() && spent.is_empty() {
        return None;
    }
    let value = |c: &[u8; 32]| by_cmx.get(c).map_or(0, |n| n.value);
    let received: u64 = kept.iter().map(value).sum();
    if spent.is_empty() {
        if e.kind != Kind::Received {
            e.kind = Kind::ShieldedSpend;
            e.direction = Direction::SelfTransfer;
        }
        e.amount = received;
    } else {
        let paid: u64 = (spent.iter())
            .map(|n| by_nullifier.get(n).map_or(0, |n| n.value))
            .sum();
        e.kind = Kind::ShieldedSpend;
        e.direction = Direction::Out;
        e.amount = paid.saturating_sub(received);
    }
    e.min_note_position = kept
        .iter()
        .filter_map(|c| by_cmx.get(c))
        .map(|n| n.position)
        .min();
    e.id = compute_activity_id(if kept.is_empty() { &spent } else { &kept });
    e.note_cmxs = kept;
    e.spent_nullifiers = spent;
    Some(e)
}
