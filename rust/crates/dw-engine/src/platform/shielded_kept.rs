//! Shielded rows this device recorded, kept across restarts (issue 1963).
//!
//! The library keeps its activity in memory only, and the engine rebuilds a
//! dispatched spend's row after a restart only while the spend is open
//! ([`super::shielded_pool::keep_spend_rows`]). An executed spend's row was
//! left to the scan, which dates nothing and groups notes by the batch that
//! found them: two payments one batch found read as one undated spend, the
//! second one's change outweighing what the first one spent.
//!
//! So the engine keeps each row the library recorded in `app.sqlite`, and a
//! read adds back the rows the library no longer holds, in place of the
//! scan's rows that hold their notes, as the library itself prefers a live
//! row to the scan's. Nothing here writes the library's store or reads a
//! balance. While a dispatched spend is open, `shielded_pool` rebuilds its
//! row from the kept one, by whose outputs a scan then proves it.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use dashcore::blockdata::transaction::special_transaction::asset_unlock::qualified_asset_unlock::ASSET_UNLOCK_TX_SIZE;
use dashcore::{OutPoint, ScriptBuf};
use dpp::balances::credits::CREDITS_PER_DUFF;
use dw_appdb::dispatch::{ArtifactStatus, ShieldedArtifact};
use dw_vault::Vault;
use platform_wallet::wallet::shielded::{
    ShieldedActivityEntry, ShieldedActivityKind as Kind, ShieldedActivityStatus as Status,
    ShieldedDirection as Direction, sort_activity_for_display,
};
use serde::{Deserialize, Serialize};

use super::shielded_restored::scanned;
use crate::{NetworkSession, WalletId};

pub(super) const PREFIX: &str = "shielded.history_row.";

fn key(id: &[u8; 32]) -> String {
    format!("{PREFIX}{}", hex::encode(id))
}

/// A kept row as `app.sqlite` stores it, its bytes in hex.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Stored {
    kind: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    identity: Option<String>,
    direction: u8,
    amount: u64,
    fee: Option<u64>,
    counterparty: Option<String>,
    memo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    private: Option<String>,
    block_height: Option<u64>,
    status: u8,
    created_at_ms: u64,
    note_cmxs: Vec<String>,
    spent_nullifiers: Vec<String>,
}

#[derive(Serialize, Deserialize, zeroize::ZeroizeOnDrop)]
struct PrivateDetails {
    counterparty: Option<String>,
    memo: Option<String>,
}

// The Core output script and the token ID are public and are also used
// to recognize withdrawals and group token activity while locked.
fn public_counterparty(kind: u8) -> bool {
    kind == Kind::Withdrawal.tag() || kind == Kind::TokenShieldedTransfer.tag()
}

pub(super) fn migrate(
    vault: &Vault,
    wallet: &str,
    key: &str,
    value: &str,
) -> Result<Option<String>, dw_appdb::AppDbError> {
    let mut row: Stored = match serde_json::from_str(value) {
        Ok(row) => row,
        Err(_) => return Ok(None),
    };
    row.seal(vault, wallet, key)?;
    serde_json::to_string(&row)
        .map(Some)
        .map_err(super::shielded_metadata::encode_error)
}

fn identity_of(kind: &Kind) -> Option<[u8; 32]> {
    match kind {
        Kind::IdentityCreate { identity_id }
        | Kind::ShieldFromIdentity { identity_id }
        | Kind::IdentityTopUp { identity_id } => Some(*identity_id),
        Kind::TokenUnshield { identity_id } => *identity_id,
        _ => None,
    }
}

fn hex32(s: &str) -> Option<[u8; 32]> {
    hex::decode(s).ok()?.try_into().ok()
}

impl Stored {
    fn status_tag(status: &Status) -> u8 {
        match status {
            Status::Pending => 0,
            Status::Confirmed => 1,
            Status::Failed => 2,
            Status::Unknown => 3,
        }
    }

    fn of(e: &ShieldedActivityEntry) -> Self {
        Self {
            kind: e.kind.tag(),
            identity: identity_of(&e.kind).map(hex::encode),
            direction: match e.direction {
                Direction::In => 0,
                Direction::Out => 1,
                Direction::SelfTransfer => 2,
            },
            amount: e.amount,
            fee: e.fee,
            counterparty: e.counterparty.as_ref().map(hex::encode),
            memo: e.memo.as_ref().map(hex::encode),
            private: None,
            block_height: e.block_height,
            status: Self::status_tag(&e.status),
            created_at_ms: e.created_at_ms,
            note_cmxs: e.note_cmxs.iter().map(hex::encode).collect(),
            spent_nullifiers: e.spent_nullifiers.iter().map(hex::encode).collect(),
        }
    }

    fn details(&mut self) -> PrivateDetails {
        PrivateDetails {
            counterparty: (!public_counterparty(self.kind))
                .then(|| self.counterparty.take())
                .flatten(),
            memo: self.memo.take(),
        }
    }

    fn seal(&mut self, vault: &Vault, wallet: &str, key: &str) -> Result<(), dw_appdb::AppDbError> {
        let details = self.details();
        if details.counterparty.is_some() || details.memo.is_some() {
            self.private = Some(super::shielded_metadata::seal(
                vault, wallet, key, &details,
            )?);
        }
        Ok(())
    }

    fn opened_entry(
        mut self,
        vault: &Vault,
        wallet: &str,
        key: &str,
        id: [u8; 32],
    ) -> Option<ShieldedActivityEntry> {
        // Legacy plaintext is input to migration only.
        self.details();
        let private = self.private.take();
        let mut entry = self.entry(id)?;
        if let Some(private) = private
            && let Some(details) =
                super::shielded_metadata::open::<PrivateDetails>(vault, wallet, key, &private)
        {
            let decode = |s: Option<&str>| s.and_then(|v| hex::decode(v).ok());
            if !public_counterparty(entry.kind.tag()) {
                entry.counterparty = decode(details.counterparty.as_deref());
            }
            entry.memo = decode(details.memo.as_deref());
        }
        Some(entry)
    }

    fn entry(self, id: [u8; 32]) -> Option<ShieldedActivityEntry> {
        let identity = self.identity.as_deref().map(hex32);
        let bytes = |s: Option<String>| s.map(hex::decode).transpose().ok();
        Some(ShieldedActivityEntry {
            id,
            kind: Kind::from_tag(
                self.kind,
                identity.flatten().unwrap_or_default(),
                identity.is_some(),
            ),
            direction: match self.direction {
                0 => Direction::In,
                1 => Direction::Out,
                2 => Direction::SelfTransfer,
                _ => return None,
            },
            amount: self.amount,
            fee: self.fee,
            counterparty: bytes(self.counterparty)?,
            memo: bytes(self.memo)?,
            block_height: self.block_height,
            status: match self.status {
                0 => Status::Pending,
                1 => Status::Confirmed,
                2 => Status::Failed,
                _ => Status::Unknown,
            },
            created_at_ms: self.created_at_ms,
            min_note_position: None,
            note_cmxs: (self.note_cmxs.iter().map(|c| hex32(c))).collect::<Option<_>>()?,
            spent_nullifiers: (self.spent_nullifiers.iter().map(|n| hex32(n)))
                .collect::<Option<_>>()?,
        })
    }
}

/// `row`, a row the library holds, with what `kept` knows of it that the
/// row lacks: after a restart the engine rebuilds an open spend's row with
/// no recipient, memo or kind of its own ([`super::shielded_pool::keep_spend_rows`]).
/// The status and the height are the library's.
pub(super) fn refine(
    kept: &ShieldedActivityEntry,
    row: &ShieldedActivityEntry,
) -> ShieldedActivityEntry {
    let payment = kept.kind == Kind::ShieldFromAssetLock
        && row.kind == Kind::Sent
        && row.direction == Direction::Out;
    let pick = |k: &[[u8; 32]], r: &[[u8; 32]]| if k.is_empty() { r } else { k }.to_vec();
    ShieldedActivityEntry {
        id: row.id,
        kind: if payment || kept.kind == Kind::ShieldedSpend {
            row.kind.clone()
        } else {
            kept.kind.clone()
        },
        direction: if payment {
            row.direction
        } else {
            kept.direction
        },
        amount: if kept.amount == 0 {
            row.amount
        } else {
            kept.amount
        },
        fee: kept.fee.or(row.fee),
        counterparty: kept
            .counterparty
            .clone()
            .or_else(|| row.counterparty.clone()),
        memo: kept.memo.clone().or_else(|| row.memo.clone()),
        block_height: row.block_height.or(kept.block_height),
        status: row.status,
        created_at_ms: if kept.created_at_ms == 0 {
            row.created_at_ms
        } else {
            kept.created_at_ms
        },
        min_note_position: row.min_note_position,
        note_cmxs: pick(&kept.note_cmxs, &row.note_cmxs),
        spent_nullifiers: pick(&kept.spent_nullifiers, &row.spent_nullifiers),
    }
}

/// The rows of `entries` to keep: those the library recorded (not the
/// scan's), [`refine`]d by what `kept` holds of them, that `kept` lacks or
/// holds differently. A kept confirmed row stays confirmed. A row kept in
/// another status than confirmed or pending is never put back ([`merge`]).
pub(crate) fn to_keep(
    entries: &[ShieldedActivityEntry],
    kept: &[ShieldedActivityEntry],
) -> Vec<ShieldedActivityEntry> {
    let kept: BTreeMap<[u8; 32], &ShieldedActivityEntry> = kept.iter().map(|k| (k.id, k)).collect();
    (entries.iter())
        .filter(|e| !scanned(e))
        .filter_map(|e| {
            let Some(k) = kept.get(&e.id) else {
                return Some(e.clone());
            };
            let mut row = refine(k, e);
            if k.status == Status::Confirmed {
                row.status = Status::Confirmed;
            }
            (Stored::of(k) != Stored::of(&row)).then_some(row)
        })
        .collect()
}

/// `entries` (the library's rows) as the engine shows them: each row the
/// library recorded [`refine`]d by what `kept` holds of it, and each `kept`
/// row the library no longer records put back: a confirmed one, or a
/// pending one whose spend `executed` names (it went through while the app
/// was closed, or before its row read confirmed). A scan row that holds a
/// note or a nullifier of a row put back, or has its id (a payment the scan
/// found on its own), is that row's spend seen by the scan, and is left
/// out, as the library leaves out a scan's cluster a recorded row holds. So
/// is one that holds a note a recorded row learned only after the scan
/// (`shielded_pool::confirm_by_outputs`).
/// Sorted for display.
pub(crate) fn merge(
    entries: Vec<ShieldedActivityEntry>,
    kept: Vec<ShieldedActivityEntry>,
    executed: &HashSet<[u8; 32]>,
) -> Vec<ShieldedActivityEntry> {
    if kept.is_empty() {
        return entries;
    }
    let kept: BTreeMap<[u8; 32], ShieldedActivityEntry> =
        kept.into_iter().map(|k| (k.id, k)).collect();
    let recorded: HashSet<[u8; 32]> = (entries.iter())
        .filter(|e| !scanned(e))
        .map(|e| e.id)
        .collect();
    let back: Vec<ShieldedActivityEntry> = (kept.values())
        .filter(|k| !recorded.contains(&k.id))
        .filter_map(|k| match k.status {
            Status::Confirmed => Some(k.clone()),
            Status::Pending if executed.contains(&k.id) => Some(ShieldedActivityEntry {
                status: Status::Confirmed,
                ..k.clone()
            }),
            _ => None,
        })
        .collect();
    let ids: HashSet<[u8; 32]> = back.iter().map(|k| k.id).collect();
    let cmxs: HashSet<[u8; 32]> = (back.iter())
        .chain(entries.iter().filter(|e| !scanned(e)))
        .flat_map(|k| k.note_cmxs.clone())
        .collect();
    // Not a recorded row's: another device may have spent the notes of one
    // that failed or still waits.
    let nullifiers: HashSet<[u8; 32]> = (back.iter())
        .flat_map(|k| k.spent_nullifiers.clone())
        .collect();
    let seen_by_scan = |e: &ShieldedActivityEntry| {
        scanned(e)
            && (ids.contains(&e.id)
                || e.note_cmxs.iter().any(|c| cmxs.contains(c))
                || e.spent_nullifiers.iter().any(|n| nullifiers.contains(n)))
    };
    let mut rows: Vec<ShieldedActivityEntry> = (entries.into_iter())
        .filter(|e| !seen_by_scan(e))
        .map(|e| match kept.get(&e.id) {
            Some(k) if !scanned(&e) => refine(k, &e),
            _ => e,
        })
        .chain(back)
        .collect();
    sort_activity_for_display(&mut rows);
    rows
}

/// `wallet`'s kept rows. A row that cannot be read is skipped.
pub(crate) fn read(
    db: &dw_appdb::AppDb,
    vault: &Vault,
    wallet: WalletId,
) -> Result<Vec<ShieldedActivityEntry>, dw_appdb::AppDbError> {
    let wallet = wallet.to_string();
    let scope = dw_appdb::local_scope(&wallet);
    Ok((db.settings_with_prefix(&scope, PREFIX)?.into_iter())
        .filter_map(|(key, value)| {
            let id = hex32(&key[PREFIX.len()..])?;
            serde_json::from_str::<Stored>(&value)
                .ok()?
                .opened_entry(vault, &wallet, &key, id)
        })
        .collect())
}

/// Whether `wallet` has a kept row that didn't fail; one that doesn't read
/// counts. Opens no private details, so it needs no unlock.
pub(crate) fn any(db: &dw_appdb::AppDb, wallet: WalletId) -> Result<bool, dw_appdb::AppDbError> {
    let scope = dw_appdb::local_scope(&wallet.to_string());
    let failed = |value: &str| {
        (serde_json::from_str::<Stored>(value))
            .is_ok_and(|row| row.status == Stored::status_tag(&Status::Failed))
    };
    Ok((db.settings_with_prefix(&scope, PREFIX)?.iter()).any(|(_, value)| !failed(value)))
}

/// The row this device kept of the spend `id` of `wallet`, whatever else of
/// its rows doesn't read; `None` where it is missing or doesn't read itself.
/// And whether its private details may open later, but don't now.
pub(super) fn recorded(
    db: &dw_appdb::AppDb,
    vault: &Vault,
    wallet: WalletId,
    id: [u8; 32],
) -> Result<(Option<ShieldedActivityEntry>, bool), dw_appdb::AppDbError> {
    let (wallet, key) = (wallet.to_string(), key(&id));
    let kept = db.setting_lossy(&dw_appdb::local_scope(&wallet), &key)?;
    let stored = kept.and_then(|value| serde_json::from_str::<Stored>(&value).ok());
    let sealed = stored.as_ref().and_then(|stored| stored.private.as_deref());
    let unread = sealed.is_some_and(|sealed| {
        super::shielded_metadata::try_open::<PrivateDetails>(vault, &wallet, &key, sealed).is_err()
    });
    let row = stored.and_then(|stored| stored.opened_entry(vault, &wallet, &key, id));
    Ok((row, unread))
}

/// What Core's asset unlock takes from a withdrawal: its fixed size at the
/// fee rate the engine's Shielded withdrawals ask for, the fee its payload
/// names. Platform carves it out of the payout from asset unlock conversion
/// v1 on; before, it pays the whole amount.
pub(crate) const UNLOCK_FEE: u64 =
    ASSET_UNLOCK_TX_SIZE as u64 * super::shielded_pool::CORE_FEE_PER_BYTE as u64;

/// How long before a withdrawal was recorded its unlock may read: a block's
/// time may run behind the device's clock.
pub(crate) const CLOCK_SKEW_SECS: u64 = 7_200;

/// An asset unlock output paying the wallet.
#[derive(Debug, Clone)]
pub(crate) struct Unlock {
    pub outpoint: OutPoint,
    /// Platform's index of the withdrawal it pays, which each signing of
    /// that withdrawal carries.
    pub index: u64,
    pub script: ScriptBuf,
    pub value: u64,
    /// The Core fee its payload names.
    pub fee: u64,
    /// UNIX seconds the history dates it; `None` when undated.
    pub time: Option<u64>,
}

/// What a recorded move to Core pays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pays {
    /// A Shielded withdrawal of these duffs: the unlock pays them, or them
    /// less [`UNLOCK_FEE`].
    Withdrawn(u64),
    /// The wallet's own "Move to Dash wallet", whose payout was quoted as
    /// these duffs.
    Quoted(u64),
}

/// A move to Core a wallet of this install recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Claim {
    script: ScriptBuf,
    pays: Pays,
    /// UNIX seconds it was recorded; `None` where its payout is not told by
    /// the time.
    at: Option<u64>,
    /// The wallet's own, not another wallet's.
    own: bool,
}

impl Claim {
    /// Whether `u` may be its payout. Another wallet's withdrawal is
    /// checked against the fee the payload names; the wallet's own moves
    /// are matched loosely, as one only keeps an unlock internal.
    fn may_pay(&self, u: &Unlock) -> bool {
        let amount = match self.pays {
            Pays::Withdrawn(duffs) => {
                (u.value == duffs || u.value.checked_add(UNLOCK_FEE) == Some(duffs))
                    && (self.own || u.fee == UNLOCK_FEE)
            }
            Pays::Quoted(duffs) => u.value.abs_diff(duffs) <= UNLOCK_FEE,
        };
        amount
            && self.script == u.script
            && (u.time.zip(self.at)).is_none_or(|(t, at)| at <= t.saturating_add(CLOCK_SKEW_SECS))
    }
}

/// The moves to Core the wallets of this install recorded that may pay an
/// asset unlock of one wallet: another wallet's Shielded withdrawals that
/// left it, and the wallet's own.
#[derive(Debug, Clone, Default)]
pub(crate) struct KeptWithdrawals {
    /// Oldest first.
    claims: Vec<Claim>,
}

impl KeptWithdrawals {
    /// Whether another wallet's withdrawal may pay any unlock here.
    pub(crate) fn any_from_others(&self) -> bool {
        self.claims.iter().any(|c| !c.own)
    }

    /// The outputs of `unlocks` another wallet of this install paid: a
    /// payment received from it, not an own move (issues 2090, 2098).
    ///
    /// The unlocks of one withdrawal index (Platform signed it again under
    /// another txid) are one payout. Oldest first, each payout takes the
    /// oldest move that may have paid it, and a move pays one payout at
    /// most. A payout only another wallet's withdrawals may have paid is
    /// that wallet's; one only the wallet's own moves may have paid is its
    /// own. One both may have paid is ambiguous: it stays internal and
    /// takes the oldest own move and every other wallet's withdrawal that
    /// may have paid it, so none of those names a later payout received.
    pub(crate) fn received(&self, unlocks: Vec<Unlock>) -> HashSet<OutPoint> {
        let mut open = vec![true; self.claims.len()];
        let mut received = HashSet::new();
        for copies in payouts(unlocks) {
            let u = &copies[0];
            let may: Vec<usize> = (0..self.claims.len())
                .filter(|&i| open[i] && self.claims[i].may_pay(u))
                .collect();
            let own = may.iter().copied().find(|&i| self.claims[i].own);
            let others: Vec<usize> = (may.iter().copied())
                .filter(|&i| !self.claims[i].own)
                .collect();
            match (own, others.first()) {
                (Some(i), _) => {
                    open[i] = false;
                    others.iter().for_each(|&j| open[j] = false);
                }
                (None, Some(&j)) => {
                    open[j] = false;
                    received.extend(copies.iter().map(|c| c.outpoint));
                }
                (None, None) => {}
            }
        }
        received
    }
}

/// `unlocks` as payouts, the oldest first: the unlocks of one withdrawal
/// index (Platform signed it again under another txid) are one payout,
/// each payout's copies the oldest first.
fn payouts(unlocks: Vec<Unlock>) -> Vec<Vec<Unlock>> {
    let order = |u: &Unlock| (u.time.is_none(), u.time, u.outpoint);
    let mut payouts: BTreeMap<u64, Vec<Unlock>> = BTreeMap::new();
    for u in unlocks {
        payouts.entry(u.index).or_default().push(u);
    }
    let mut payouts: Vec<Vec<Unlock>> = payouts.into_values().collect();
    for copies in &mut payouts {
        copies.sort_by_key(order);
    }
    payouts.sort_by_key(|copies| order(&copies[0]));
    payouts
}

/// A move to Core of the wallet's own whose payout is awaited
/// ([`super::incoming`]): a "Move to Dash wallet" quoted `duffs`, or a
/// Shielded withdrawal of `duffs`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Awaited {
    pub script: ScriptBuf,
    pub duffs: u64,
    /// A Shielded withdrawal, not a move from Platform.
    pub withdrawn: bool,
    /// UNIX seconds it was recorded; `None` where the script was issued for its
    /// move, so that its payout is known by that, whatever this device's clock
    /// said.
    pub at: Option<u64>,
}

/// Which of `awaited` an output of `unlocks` paid.
pub(crate) fn paid(awaited: &[Awaited], unlocks: Vec<Unlock>) -> Vec<bool> {
    let mut paid = vec![false; awaited.len()];
    for (i, _) in pairs(awaited, unlocks) {
        paid[i] = true;
    }
    paid
}

/// Each of `awaited` an output of `unlocks` paid, with that payout's
/// outputs (every copy Platform signed of it), by the rule of
/// [`KeptWithdrawals::received`]: the oldest payout first, each the payout
/// of the oldest move still open that may have paid it, and a move paid by
/// one payout at most. Those with no time come first, in the order given.
pub(crate) fn pairs(awaited: &[Awaited], unlocks: Vec<Unlock>) -> Vec<(usize, Vec<OutPoint>)> {
    let claims = claims_of(awaited);
    let mut order: Vec<usize> = (0..claims.len()).collect();
    order.sort_by_key(|&i| claims[i].at);
    let mut open = vec![true; claims.len()];
    let mut pairs = Vec::new();
    for copies in payouts(unlocks) {
        let u = &copies[0];
        if let Some(&i) = order.iter().find(|&&i| open[i] && claims[i].may_pay(u)) {
            open[i] = false;
            pairs.push((i, copies.iter().map(|c| c.outpoint).collect()));
        }
    }
    pairs
}

fn claims_of(awaited: &[Awaited]) -> Vec<Claim> {
    (awaited.iter())
        .map(|a| Claim {
            script: a.script.clone(),
            pays: if a.withdrawn {
                Pays::Withdrawn(a.duffs)
            } else {
                Pays::Quoted(a.duffs)
            },
            at: a.at,
            own: true,
        })
        .collect()
}

/// Where an asset unlock of the wallet's history stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Standing {
    /// Mined or InstantSend-locked.
    Settled,
    /// Unmined, and a block may still mine it.
    Minable,
    /// Unmined and never minable (a version 1 unlock past its window), or
    /// abandoned.
    Dead,
}

/// The unmined unlocks of `unlocks` that are the wallet's own: each pays a
/// move of `awaited` by [`pairs`], and nothing a peer could relay makes a
/// second claim on it. dash-spv checks no unlock's quorum signature, so a
/// peer may relay a copy of a real unlock under its index, or a forgery
/// under another, paying the same script and amount. So a move names no
/// unmined unlock once a copy of its payout is settled, nor while more
/// than one payout that may still settle may pay it (none is own until a
/// lock or a block tells them apart), and a payout names one unmined
/// unlock at most: none while two of its copies may still be mined.
pub(crate) fn own_unlocks(
    awaited: &[Awaited],
    unlocks: Vec<(Unlock, Standing)>,
) -> HashSet<dashcore::Txid> {
    let standing: HashMap<OutPoint, Standing> =
        (unlocks.iter()).map(|(u, s)| (u.outpoint, *s)).collect();
    let all: Vec<Unlock> = unlocks.into_iter().map(|(u, _)| u).collect();
    let claims = claims_of(awaited);
    let paired = pairs(awaited, all.clone());
    let live = |copies: &[Unlock]| {
        copies
            .iter()
            .any(|c| standing[&c.outpoint] != Standing::Dead)
    };
    let payouts = payouts(all);
    let mut own = HashSet::new();
    for (i, outs) in &paired {
        if outs.iter().any(|o| standing[o] == Standing::Settled) {
            continue;
        }
        let elsewhere: HashSet<&OutPoint> = (paired.iter())
            .filter(|(j, _)| j != i)
            .flat_map(|(_, o)| o)
            .collect();
        let contenders = (payouts.iter())
            .filter(|copies| {
                live(copies)
                    && claims[*i].may_pay(&copies[0])
                    && !copies.iter().any(|c| elsewhere.contains(&c.outpoint))
            })
            .count();
        if contenders > 1 {
            continue;
        }
        let minable: BTreeSet<dashcore::Txid> = (outs.iter())
            .filter(|o| standing[*o] == Standing::Minable)
            .map(|o| o.txid)
            .collect();
        if let [txid] = minable.into_iter().collect::<Vec<_>>()[..] {
            own.insert(txid);
        }
    }
    own
}

/// The wallet's own moves to Core whose payout an asset unlock may be,
/// with what each was (history's purpose of the unlock): every "Move to
/// Dash wallet" that was signed, executed or may still, as
/// [`own_moves`] counts them, and its Shielded withdrawals that may still
/// pay ([`own_withdrawals`], [`by_link`]). A read that fails names nothing;
/// where only the links can't be read, the recorded time decides which payout
/// is whose, and a withdrawal whose row is damaged is not named.
pub(crate) async fn own_payouts(
    session: &NetworkSession,
    wallet: WalletId,
) -> Vec<(Awaited, crate::history::TxPurpose)> {
    use crate::history::TxPurpose;
    let mut out = Vec::new();
    match super::platform_moves::records(session, wallet).await {
        Ok(moves) => out.extend(own_moves(&moves).into_iter().map(|c| {
            let duffs = match c.pays {
                Pays::Quoted(d) | Pays::Withdrawn(d) => d,
            };
            let awaited = Awaited {
                script: c.script,
                duffs,
                withdrawn: false,
                at: c.at,
            };
            (awaited, TxPurpose::FromPlatform)
        })),
        Err(e) => {
            tracing::warn!(wallet_id = %wallet, error = %e, "the moves to Core could not be read");
        }
    }
    match own_withdrawals(session, wallet).await {
        Ok(mut rows) => {
            let links = super::incoming::links(session, wallet).await;
            let links = links.unwrap_or_else(|e| {
                tracing::warn!(wallet_id = %wallet, error = %e, "the payments of the Shielded withdrawals could not be read");
                Default::default()
            });
            match by_link(session, wallet, &rows, &links).await {
                Ok(followed) => rows.extend(followed),
                Err(e) => {
                    tracing::warn!(wallet_id = %wallet, error = %e, "the damaged rows of Shielded withdrawals could not be read");
                }
            }
            let (_, awaited) = super::incoming::oldest_first(&rows, |id| links.contains_key(id));
            out.extend(awaited.into_iter().map(|a| (a, TxPurpose::FromShielded)));
        }
        Err(e) => {
            tracing::warn!(wallet_id = %wallet, error = %e, "the Shielded withdrawals could not be read");
        }
    }
    out
}

/// [`Stored`]'s status of a confirmed row.
const CONFIRMED: u8 = 1;
/// [`Stored`]'s status of a failed row.
const FAILED: u8 = 2;

/// What [`kept_withdrawals`] reads of a kept row.
#[derive(Deserialize)]
struct KeptWithdrawal {
    kind: u8,
    amount: u64,
    status: u8,
    counterparty: Option<String>,
    #[serde(default)]
    created_at_ms: u64,
}

/// A kept row's status, whatever else of the row reads.
#[derive(Deserialize)]
struct KeptStatus {
    status: u8,
}

/// A kept withdrawal row that did not fail, with its wallet and activity.
pub(crate) struct KeptRow {
    owner: String,
    id: [u8; 32],
    confirmed: bool,
    script: ScriptBuf,
    duffs: u64,
    credits: u64,
    at: u64,
}

/// The script stored as `hex`; `None` where it is damaged: no address's.
pub(super) fn address_script(hex: &str) -> Option<ScriptBuf> {
    let script = ScriptBuf::from(hex::decode(hex).ok()?);
    dashcore::address::Payload::from_script(&script).ok()?;
    Some(script)
}

/// Every wallet's kept withdrawal rows that did not fail. A row that cannot
/// be read is skipped.
pub(crate) fn kept_withdrawal_rows(
    db: &dw_appdb::AppDb,
) -> Result<Vec<KeptRow>, dw_appdb::AppDbError> {
    Ok((db.local_settings_with_prefix(PREFIX)?.into_iter())
        .filter_map(|(owner, key, value)| {
            let r = serde_json::from_str::<KeptWithdrawal>(&value).ok()?;
            if r.kind != Kind::Withdrawal.tag() || r.status == FAILED {
                return None;
            }
            Some(KeptRow {
                owner,
                id: hex32(key.strip_prefix(PREFIX)?)?,
                confirmed: r.status == CONFIRMED,
                script: address_script(&r.counterparty?)?,
                duffs: r.amount / CREDITS_PER_DUFF,
                credits: r.amount,
                at: r.created_at_ms / 1_000,
            })
        })
        .collect())
}

/// What a wallet's dispatch journal says of its spends.
#[derive(Debug, Default)]
pub(crate) struct Outcomes {
    /// The spends the hook let go: their artifact is not settled
    /// unexecuted and their start mark is gone, as the hook writes the
    /// artifact and then removes the mark before it lets a spend go
    /// ([`super::shielded_unsent`]).
    pub let_go: HashSet<[u8; 32]>,
    /// The spends settled unexecuted.
    pub not_executed: HashSet<[u8; 32]>,
}

impl Outcomes {
    /// From `owner`'s artifacts and the transitions it holds start marks of.
    pub(crate) fn of(artifacts: &[ShieldedArtifact], started: &HashSet<[u8; 32]>) -> Self {
        let mut outcomes = Self::default();
        for a in artifacts {
            if a.status == ArtifactStatus::NotExecuted {
                outcomes.not_executed.insert(a.activity);
            } else if a.st_hash.is_none_or(|h| !started.contains(&h)) {
                outcomes.let_go.insert(a.activity);
            }
        }
        outcomes
    }
}

/// `owner`'s artifacts; `None` when the journal does not read.
pub(super) async fn artifacts(
    session: &NetworkSession,
    owner: &str,
) -> Option<Vec<ShieldedArtifact>> {
    let owner = owner.parse::<WalletId>().ok()?;
    if !session.leases.journal_ready() {
        return None;
    }
    match session.leases.shielded_artifacts(owner).await {
        Ok(artifacts) => Some(artifacts),
        Err(e) => {
            tracing::warn!(wallet_id = %owner, error = %e, "the shielded artifacts could not be read");
            None
        }
    }
}

/// `rows` as [`KeptWithdrawals`] of `wallet`. Another wallet's row counts
/// once it is confirmed or its spend was let go; a row kept for a spend
/// never sent pays nothing. The wallet's own row counts unless it is not
/// confirmed and its spend was settled unexecuted: with no outcome read,
/// it may still pay. `outcomes` is by wallet.
pub(crate) fn sort_kept(
    rows: Vec<KeptRow>,
    wallet: WalletId,
    outcomes: &HashMap<String, Outcomes>,
) -> KeptWithdrawals {
    let this = wallet.to_string();
    let mut claims = Vec::new();
    for r in rows {
        let own = r.owner == this;
        let outcome = outcomes.get(&r.owner);
        let counts = r.confirmed
            || match outcome {
                _ if own => outcome.is_none_or(|o| !o.not_executed.contains(&r.id)),
                Some(o) => o.let_go.contains(&r.id),
                None => false,
            };
        if counts {
            claims.push(Claim {
                script: r.script,
                pays: Pays::Withdrawn(r.duffs),
                at: Some(r.at),
                own,
            });
        }
    }
    claims.sort_by_key(|c| c.at);
    KeptWithdrawals { claims }
}

/// The wallet's own "Move to Dash wallet" records as claims: each that was
/// signed, executed or may still, as one of a group Platform took may be
/// the one that executed.
fn own_moves(moves: &[super::platform_moves::MoveRecord]) -> Vec<Claim> {
    use super::platform_addresses::PlatformActivityState as State;
    use super::platform_moves::MoveKind;
    (moves.iter())
        .filter(|m| m.kind == MoveKind::ToCore)
        .filter(|m| m.signed || m.can_land || matches!(m.state, State::Done | State::Pending))
        .filter_map(|m| {
            let to = (m
                .to
                .parse::<dashcore::Address<dashcore::address::NetworkUnchecked>>())
            .ok()?;
            Some(Claim {
                script: to.assume_checked().script_pubkey(),
                pays: Pays::Quoted(m.expected_duffs),
                at: Some(m.at),
                own: true,
            })
        })
        .collect()
}

/// The moves to Core that may pay `wallet`'s asset unlocks
/// ([`sort_kept`], with each wallet's [`Outcomes`] where a row waits on
/// one, and the wallet's own moves to Core). A read that fails leaves
/// every unlock as it was.
pub(crate) async fn kept_withdrawals(
    session: &NetworkSession,
    wallet: WalletId,
) -> KeptWithdrawals {
    let read = session
        .appdb_op(|db| {
            let started = db.local_settings_with_prefix(super::shielded_unsent::STARTED_PREFIX)?;
            Ok((kept_withdrawal_rows(db)?, started))
        })
        .await;
    let (rows, started) = match read {
        Ok(read) => read,
        Err(e) => {
            tracing::warn!(wallet_id = %wallet, error = %e, "the kept shielded withdrawals could not be read");
            return KeptWithdrawals::default();
        }
    };
    let this = wallet.to_string();
    if rows.iter().all(|r| r.owner == this) {
        return KeptWithdrawals::default();
    }
    let mut marks: HashMap<String, HashSet<[u8; 32]>> = HashMap::new();
    for (owner, key, _) in started {
        if let Some(h) = hex32(&key[super::shielded_unsent::STARTED_PREFIX.len()..]) {
            marks.entry(owner).or_default().insert(h);
        }
    }
    let waiting: BTreeSet<&str> = (rows.iter())
        .filter(|r| !r.confirmed)
        .map(|r| r.owner.as_str())
        .collect();
    let mut outcomes = HashMap::new();
    for owner in waiting {
        if let Some(artifacts) = artifacts(session, owner).await {
            let started = marks.remove(owner).unwrap_or_default();
            outcomes.insert(owner.to_owned(), Outcomes::of(&artifacts, &started));
        }
    }
    let mut kept = sort_kept(rows, wallet, &outcomes);
    if !kept.any_from_others() {
        return KeptWithdrawals::default();
    }
    match super::platform_moves::records(session, wallet).await {
        Ok(moves) => kept.claims.extend(own_moves(&moves)),
        Err(e) => {
            tracing::warn!(wallet_id = %wallet, error = %e, "the wallet's moves to Core could not be read");
            return KeptWithdrawals::default();
        }
    }
    kept.claims.sort_by_key(|c| c.at);
    kept
}

/// A Shielded withdrawal of the wallet's own that may still pay out on
/// Core ([`super::incoming`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OwnWithdrawal {
    /// The spend's activity id: its shielded history row's.
    pub id: [u8; 32],
    pub script: ScriptBuf,
    pub credits: u64,
    pub duffs: u64,
    /// UNIX seconds the row was recorded.
    pub at: u64,
}

impl OwnWithdrawal {
    pub(crate) fn awaited(&self) -> Awaited {
        Awaited {
            script: self.script.clone(),
            duffs: self.duffs,
            withdrawn: true,
            at: Some(self.at),
        }
    }
}

/// Whether an own kept withdrawal row, not failed, may still pay: a
/// confirmed one; else one whose spend's dispatch artifact exists and is
/// not settled unexecuted (a spend refused before its artifact was written,
/// or released unsent, has none: its notes are the pool's again). With no
/// artifacts read (`None`) it may.
pub(crate) fn may_still_pay(
    confirmed: bool,
    id: &[u8; 32],
    artifacts: Option<&[ShieldedArtifact]>,
) -> bool {
    confirmed
        || artifacts.is_none_or(|a| {
            (a.iter()).any(|a| {
                a.activity == *id
                    && !matches!(
                        a.status,
                        ArtifactStatus::NotExecuted | ArtifactStatus::Archived
                    )
            })
        })
}

/// `wallet`'s kept withdrawal rows that may still pay ([`may_still_pay`]).
pub(crate) async fn own_withdrawals(
    session: &NetworkSession,
    wallet: WalletId,
) -> Result<Vec<OwnWithdrawal>, crate::EngineError> {
    let this = wallet.to_string();
    let rows = session.appdb_op(kept_withdrawal_rows).await?;
    let rows: Vec<KeptRow> = rows.into_iter().filter(|r| r.owner == this).collect();
    let artifacts = match rows.iter().any(|r| !r.confirmed) {
        true => artifacts(session, &this).await,
        false => None,
    };
    Ok((rows.into_iter())
        .filter(|r| may_still_pay(r.confirmed, &r.id, artifacts.as_deref()))
        .map(|r| OwnWithdrawal {
            id: r.id,
            script: r.script,
            credits: r.credits,
            duffs: r.duffs,
            at: r.at,
        })
        .collect())
}

/// `wallet`'s withdrawals made for a payment whose kept row is damaged, as
/// their link says what they pay: each that may still pay by [`may_still_pay`]
/// and by the row, as far as that reads. `rows`: those a whole row names. One
/// not confirmed counts only with its spend in the journal: a link is written
/// before the spend goes, and may be of one that never went.
async fn by_link(
    session: &NetworkSession,
    wallet: WalletId,
    rows: &[OwnWithdrawal],
    links: &super::incoming::Links,
) -> Result<Vec<OwnWithdrawal>, crate::EngineError> {
    let whole: HashSet<[u8; 32]> = rows.iter().map(|r| r.id).collect();
    let mut damaged: Vec<OwnWithdrawal> = (links.iter())
        .filter(|(id, _)| !whole.contains(*id))
        .filter_map(|(id, link)| link.withdrawal(*id))
        .collect();
    if damaged.is_empty() {
        return Ok(damaged);
    }
    let this = wallet.to_string();
    let scope = dw_appdb::local_scope(&this);
    let kept = (session.appdb_op(move |db| db.settings_with_prefix_lossy(&scope, PREFIX))).await?;
    let ids: HashSet<[u8; 32]> = damaged.iter().map(|w| w.id).collect();
    let status: HashMap<[u8; 32], Option<u8>> = (kept.into_iter())
        .filter_map(|(key, value)| {
            let id = hex32(key.strip_prefix(PREFIX)?).filter(|id| ids.contains(id))?;
            let row = value.and_then(|v| serde_json::from_str::<KeptStatus>(&v).ok());
            Some((id, row.map(|r| r.status)))
        })
        .collect();
    damaged.retain(|w| status.get(&w.id).is_some_and(|s| *s != Some(FAILED)));
    if damaged.is_empty() {
        return Ok(damaged);
    }
    let artifacts = artifacts(session, &this).await.unwrap_or_default();
    damaged.retain(|w| {
        let confirmed = status[&w.id] == Some(CONFIRMED);
        may_still_pay(confirmed, &w.id, Some(&artifacts))
    });
    Ok(damaged)
}

pub(super) fn write_payment(
    db: &dw_appdb::AppDb,
    vault: &Vault,
    wallet: WalletId,
    txid: dashcore::Txid,
    row: &ShieldedActivityEntry,
) -> Result<(), dw_appdb::AppDbError> {
    let name = key(&row.id);
    let mut stored = Stored::of(row);
    stored.seal(vault, &wallet.to_string(), &name)?;
    let value = serde_json::to_string(&stored).map_err(super::shielded_metadata::encode_error)?;
    db.set_scoped_settings_durable(&[
        (
            &dw_appdb::local_scope(&wallet.to_string()),
            &name,
            Some(&value),
        ),
        (
            &format!("shield-dispatch:{wallet}"),
            &format!("activity:{txid}"),
            Some(&hex::encode(row.id)),
        ),
    ])
}

/// Keeps `rows` for `wallet`, durably, replacing what it kept of each.
pub(crate) fn write(
    db: &dw_appdb::AppDb,
    vault: &Vault,
    wallet: WalletId,
    rows: &[ShieldedActivityEntry],
) -> Result<(), dw_appdb::AppDbError> {
    let wallet = wallet.to_string();
    let scope = dw_appdb::local_scope(&wallet);
    let mut replacements = Vec::with_capacity(rows.len());
    for row in rows {
        let name = key(&row.id);
        let mut replacement = Stored::of(row);
        replacement.seal(vault, &wallet, &name)?;
        replacements.push((name, replacement));
    }
    loop {
        let mut batch = Vec::with_capacity(replacements.len());
        for (name, replacement) in &replacements {
            let current = db.setting(&scope, name)?;
            let mut next = replacement.clone();
            if let Some(mut previous) = current
                .as_deref()
                .and_then(|text| serde_json::from_str::<Stored>(text).ok())
            {
                if next.kind == Kind::ShieldFromAssetLock.tag() && previous.kind == Kind::Sent.tag()
                {
                    continue;
                }
                // A generic row read while locked can update status and
                // height without erasing its encrypted details.
                if next.private.is_none() {
                    previous.seal(vault, &wallet, name)?;
                    next.private = previous.private;
                }
            }
            let value =
                serde_json::to_string(&next).map_err(super::shielded_metadata::encode_error)?;
            batch.push((name.as_str(), current, value));
        }
        if batch.is_empty() {
            return Ok(());
        }
        let guards: Vec<_> = batch
            .iter()
            .map(|(name, old, _)| (scope.as_str(), *name, old.as_deref()))
            .collect();
        let writes: Vec<_> = batch
            .iter()
            .map(|(name, _, new)| (scope.as_str(), *name, Some(new.as_str())))
            .collect();
        if db.set_scoped_settings_guarded_durable(&guards, &writes)? {
            return Ok(());
        }
    }
}

/// Keeps `row`, a spend's row as the library holds it before its first
/// send, by the rule of [`to_keep`]: what is kept of it already is only
/// refined.
pub(crate) fn stage(
    db: &dw_appdb::AppDb,
    vault: &Vault,
    wallet: WalletId,
    row: ShieldedActivityEntry,
) -> Result<(), dw_appdb::AppDbError> {
    let wallet_key = wallet.to_string();
    let scope = dw_appdb::local_scope(&wallet_key);
    let name = key(&row.id);
    let kept: Vec<ShieldedActivityEntry> = (db.setting(&scope, &name)?)
        .and_then(|v| {
            serde_json::from_str::<Stored>(&v)
                .ok()?
                .opened_entry(vault, &wallet_key, &name, row.id)
        })
        .into_iter()
        .collect();
    write(db, vault, wallet, &to_keep(&[row], &kept))
}

/// The activity ids of `wallet`'s spends the journal settled executed.
pub(crate) fn executed(artifacts: &[dw_appdb::dispatch::ShieldedArtifact]) -> HashSet<[u8; 32]> {
    (artifacts.iter())
        .filter(|a| a.status == dw_appdb::dispatch::ArtifactStatus::Executed)
        .map(|a| a.activity)
        .collect()
}
