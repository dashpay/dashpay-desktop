//! Who a payment was with (DP3-02; DASHPAY F15): the counterparty of
//! history records, contact activity and the frequent strip. Not part of
//! the facade: `payments.rs` holds the records and the calls.
//!
//! - **By address first.** DIP-15 gives each ordered pair of identities its
//!   own address chain, and the Core wallet's DashPay accounts carry both
//!   ids (`DashpayAccountKey`): an output to a receival account's address
//!   is a payment received from that account's friend, and one to an
//!   external account's address, in a transaction the wallet funded, a
//!   payment sent to its friend. Every address of the accounts' pools
//!   counts, used or not.
//!   A script two accounts hold is nobody's, and so is every address of
//!   two accounts with one xpub: a contact chooses the xpub it gives us,
//!   so it can derive another contact's addresses, or ours.
//! - **The library's word for the rest.** After a restore an external pool
//!   holds only the gap past its last used index as key-wallet sees it, so
//!   a payment sent further out matches no address. The library's DashPay
//!   pass rebuilds those (`reconcile_sent_payments_from_tx_history` walks
//!   past the gap) as `Sent` payment entries: a transaction with exactly
//!   one payee record and `Sent` entries (not failed) naming one contact is
//!   attributed to that contact. Received payments need no fallback: an
//!   output is only detected through a receival pool's address.
//! - **Not attributed:** a payment between two identities of one wallet
//!   (all outputs the wallet's own: an internal transfer), a mixed debit
//!   transaction (`Other`), coinbase and Platform transfers.
//! - **What it shows.** `Counterparty` is display data with no provenance
//!   flag (m4 §5): the contact's id, its username from the contacts' name
//!   cache (fetched in the background as `contacts` fetches it; a landing
//!   name signals `Platform{Contacts}` for the owner) and the cached
//!   contact profile's display name and avatar URL.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::str::FromStr;
use std::sync::Arc;

use dashcore::hashes::sha256;
use dashcore::{ScriptBuf, Transaction, Txid};
use dpp::identity::accessors::IdentityGettersV0;
use dpp::platform_value::string_encoding::Encoding;
use dpp::prelude::Identifier;
use key_wallet::managed_account::ManagedCoreFundsAccount;
use key_wallet::managed_account::managed_account_trait::ManagedAccountTrait;
use platform_wallet::PlatformWalletInfo;
use platform_wallet::wallet::identity::{PaymentDirection, PaymentStatus};

use super::contacts::{ContactSummary, Relation};
use super::contacts_model::identifier;
use super::errors::{ContactError, IdentityError, PlatformError};
use super::payment_locks::Payout;
use super::payments::{
    ActivityDirection, ActivityFilter, ActivityItem, ActivityPage, Counterparty, PaymentSource,
    PayoutState,
};
use super::runtime::guard;
use crate::history::{ChainView, Part, TxEntry, TxStatusKind, TxType, decompose, status_of};
use crate::history_ops::ViewParts;
use crate::{EngineError, NetworkSession, WalletId};

/// Items on one page of contact activity.
pub(crate) const ACTIVITY_PAGE: usize = 50;
/// The frequent strip's window (Android's `TIMESPAN`): 90 days.
pub(crate) const FREQUENT_WINDOW_SECS: u64 = 90 * 24 * 60 * 60;
/// The most contacts the frequent strip returns.
pub(crate) const MAX_FREQUENT: u32 = 20;

/// One side of an attributed payment: the wallet's identity, the other
/// identity and which way the money went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Side {
    pub(crate) owner: Identifier,
    pub(crate) contact: Identifier,
    pub(crate) direction: ActivityDirection,
}

/// The wallet's DashPay payees, built from the library's state under its
/// lock and read without it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Payees {
    /// Every address script of the DashPay accounts; `None` where two
    /// accounts share it (D22): a contact chooses the xpub it gives us, so
    /// it can derive another contact's addresses, or ours for it.
    scripts: HashMap<ScriptBuf, Option<Side>>,
    /// The library's `Sent` payment entries (not failed), by transaction:
    /// `(owner, contact)`.
    sent: HashMap<Txid, BTreeSet<(Identifier, Identifier)>>,
    /// `(owner, contact)` of each external account on an xpub another
    /// side's account shares: the library's word never names them, even
    /// for an address past both pools (D23).
    shared_pairs: BTreeSet<(Identifier, Identifier)>,
    /// Who each contact is, as shown.
    parties: BTreeMap<Identifier, Counterparty>,
}

/// Whether a record part is a payee of a send (not change, not data).
fn is_payee(p: &Part) -> bool {
    matches!(
        p.tx_type,
        TxType::SendToAddress | TxType::SendToOther | TxType::CoinJoinSend
    ) && p.vout.is_some()
}

impl Payees {
    /// From the library's memory: the wallet's DashPay accounts, its
    /// identities' payment entries and cached contact profiles.
    pub(crate) fn of(info: &PlatformWalletInfo, wallet: &WalletId) -> Self {
        let mut payees = Self::default();
        let accounts = &info.core_wallet.accounts;
        let accounts: Vec<(Side, &ManagedCoreFundsAccount)> = [
            (
                ActivityDirection::Received,
                &accounts.dashpay_receival_accounts,
            ),
            (ActivityDirection::Sent, &accounts.dashpay_external_accounts),
        ]
        .into_iter()
        .flat_map(|(direction, map)| {
            map.iter().map(move |(key, account)| {
                let side = Side {
                    owner: Identifier::from(key.user_identity_id),
                    contact: Identifier::from(key.friend_identity_id),
                    direction,
                };
                (side, account)
            })
        })
        .collect();
        // Two sides' accounts with one first address derive from one xpub:
        // all their addresses are shared, past where the other pool reaches.
        let mut roots = HashMap::new();
        for (side, account) in &accounts {
            if let Some(root) = root_of(account) {
                hold(&mut roots, root, *side);
            }
        }
        for (side, account) in accounts {
            let shared = root_of(account).is_some_and(|r| roots[&r].is_none());
            if shared && side.direction == ActivityDirection::Sent {
                payees.shared_pairs.insert((side.owner, side.contact));
            }
            for pool in account.managed_account_type().address_pools() {
                for info in pool.addresses().values() {
                    let script = info.address.script_pubkey();
                    match shared {
                        true => payees.add_shared(script, side.contact),
                        false => payees.add_script(script, side),
                    }
                }
            }
        }
        let identities = || info.identity_manager.wallet_managed_identities(&wallet.0);
        for m in identities() {
            let owner = m.identity.id();
            for (txid, p) in &m.dashpay().payments {
                if p.direction == PaymentDirection::Sent
                    && p.status != PaymentStatus::Failed
                    && let Ok(txid) = Txid::from_str(txid)
                {
                    payees.add_sent(txid, owner, p.counterparty_id);
                }
            }
        }
        // After every party exists: a profile may be cached on another
        // identity than the one whose entry named the contact.
        for m in identities() {
            for (contact, cached) in &m.dashpay().contact_profiles {
                if let (Some(party), Some(profile)) =
                    (payees.parties.get_mut(contact), &cached.profile)
                {
                    party.display_name =
                        (profile.display_name.as_deref()).and_then(dw_uri::text::profile_name);
                    party.avatar_url = profile.avatar_url.clone();
                }
            }
        }
        payees
    }

    fn party(&mut self, contact: Identifier) {
        self.parties.entry(contact).or_insert_with(|| Counterparty {
            identity: contact.to_string(Encoding::Base58),
            username: None,
            display_name: None,
            avatar_url: None,
        });
    }

    /// Joins the usernames the contacts' name cache holds.
    pub(crate) fn name(mut self, label: impl Fn(&Identifier) -> Option<String>) -> Self {
        for (contact, party) in &mut self.parties {
            party.username = label(contact);
        }
        self
    }

    /// Each contact a payment could be attributed to, by owner (every
    /// DashPay account and `Sent` entry): the usernames a read may show.
    pub(crate) fn shown(&self) -> BTreeMap<Identifier, BTreeSet<Identifier>> {
        let mut shown: BTreeMap<Identifier, BTreeSet<Identifier>> = BTreeMap::new();
        let pairs = (self.scripts.values().flatten()).map(|s| (s.owner, s.contact));
        for (owner, contact) in pairs.chain(self.sent.values().flatten().copied()) {
            shown.entry(owner).or_default().insert(contact);
        }
        shown
    }

    /// The side of each of `parts`, the records of `tx` (`None` where it
    /// is not a contact payment).
    pub(crate) fn sides(&self, txid: &Txid, tx: &Transaction, parts: &[Part]) -> Vec<Option<Side>> {
        let mut sides: Vec<Option<Side>> = (parts.iter())
            .map(|p| {
                let want = match p.tx_type {
                    TxType::RecvWithAddress => ActivityDirection::Received,
                    _ if is_payee(p) => ActivityDirection::Sent,
                    _ => return None,
                };
                let script = &tx.output.get(p.vout? as usize)?.script_pubkey;
                (*self.scripts.get(script)?).filter(|s| s.direction == want)
            })
            .collect();
        // The library's word, for a send past the resident pool: only when
        // no output pays a DashPay address the wallet knows, shared ones
        // included. Otherwise its entry may name that output (one the
        // wallet owns, as a payment to its own other identity, or one two
        // accounts share), not the payee.
        let mut payees = (0..parts.len()).filter(|&i| is_payee(&parts[i]));
        if let (Some(only), None) = (payees.next(), payees.next())
            && sides[only].is_none()
            && !(tx.output.iter()).any(|o| self.scripts.contains_key(&o.script_pubkey))
            && let Some(pairs) = self.sent.get(txid)
            && pairs.len() == 1
            && let Some(&(owner, contact)) = pairs.first()
            && !self.shared_pairs.contains(&(owner, contact))
        {
            sides[only] = Some(Side {
                owner,
                contact,
                direction: ActivityDirection::Sent,
            });
        }
        sides
    }

    /// `script` pays or is paid by `side`; a script another side already
    /// holds is nobody's.
    pub(crate) fn add_script(&mut self, script: ScriptBuf, side: Side) {
        hold(&mut self.scripts, script, side);
        self.party(side.contact);
    }

    /// `script` belongs to an account another side's shares.
    fn add_shared(&mut self, script: ScriptBuf, contact: Identifier) {
        self.scripts.insert(script, None);
        self.party(contact);
    }

    /// The library holds a `Sent` entry of `txid` for the pair.
    pub(crate) fn add_sent(&mut self, txid: Txid, owner: Identifier, contact: Identifier) {
        self.sent.entry(txid).or_default().insert((owner, contact));
        self.party(contact);
    }

    /// The contact a payment to `script` pays, unless two sides share it.
    pub(crate) fn sent_to(&self, script: &ScriptBuf) -> Option<Identifier> {
        (*self.scripts.get(script)?)
            .filter(|s| s.direction == ActivityDirection::Sent)
            .map(|s| s.contact)
    }

    /// Whether somebody else than `pair`'s contact has `script`.
    pub(crate) fn somebody_else_has(
        &self,
        script: &ScriptBuf,
        pair: &(Identifier, Identifier),
    ) -> bool {
        let theirs = |side: &Option<Side>| {
            side.is_some_and(|s| {
                (s.owner, s.contact) == *pair && s.direction == ActivityDirection::Sent
            })
        };
        self.scripts.get(script).is_some_and(|side| !theirs(side))
    }

    /// The library's `Sent` entries for `pair`, and whether no other side's
    /// account is on the same xpub.
    pub(crate) fn payments_to(&self, pair: &(Identifier, Identifier)) -> (HashSet<Txid>, bool) {
        let of = |(txid, pairs): (&Txid, &BTreeSet<_>)| pairs.contains(pair).then_some(*txid);
        let payments = self.sent.iter().filter_map(of).collect();
        (payments, !self.shared_pairs.contains(pair))
    }

    /// The counterparty record of `contact`.
    pub(crate) fn counterparty(&self, contact: &Identifier) -> Option<Counterparty> {
        self.parties.get(contact).cloned()
    }
}

impl NetworkSession {
    /// The wallet's payees with the usernames the cache holds now.
    pub(crate) fn payees(&self, info: &PlatformWalletInfo, wallet: &WalletId) -> Payees {
        let names = &self.platform.contacts.names;
        Payees::of(info, wallet).name(|c| names.shown(wallet, c))
    }

    /// After a read that showed `payees`: fetches the usernames due, as a
    /// contacts read does, so a landing name signals `Platform{Contacts}`
    /// for its owner.
    pub(crate) fn fetch_payee_names(&self, wallet: WalletId, payees: &Payees) {
        for (owner, contacts) in payees.shown() {
            let owner = owner.to_string(Encoding::Base58);
            self.fetch_contact_names(wallet, &owner, contacts);
        }
    }
}

/// Records that `side` holds `key`: a key two sides hold is nobody's.
fn hold<K: Eq + std::hash::Hash>(held: &mut HashMap<K, Option<Side>>, key: K, side: Side) {
    let held = held.entry(key).or_insert(Some(side));
    if *held != Some(side) {
        *held = None;
    }
}

/// An account's first address, which its xpub alone decides.
fn root_of(account: &ManagedCoreFundsAccount) -> Option<ScriptBuf> {
    let pools = account.managed_account_type().address_pools();
    Some(pools.first()?.addresses().get(&0)?.address.script_pubkey())
}

/// A transaction's attributed payments: per side, the duffs of its outputs.
fn payments_of(txid: &Txid, entry: &TxEntry, view: &ChainView<'_>) -> Vec<(Side, u64)> {
    let d = decompose(entry, view);
    let (status, _) = status_of(entry, view, d.all_from_me);
    // Never moved money.
    if matches!(
        status.kind,
        TxStatusKind::Abandoned | TxStatusKind::NotAccepted | TxStatusKind::Conflicted
    ) {
        return Vec::new();
    }
    let sides = view.payees.sides(txid, &entry.tx, &d.parts);
    let mut by_side: Vec<(Side, u64)> = Vec::new();
    for (part, side) in d.parts.iter().zip(sides) {
        let (Some(side), Some(vout)) = (side, part.vout) else {
            continue;
        };
        let value = entry.tx.output.get(vout as usize).map_or(0, |o| o.value);
        match by_side.iter_mut().find(|(s, _)| *s == side) {
            Some((_, sum)) => *sum += value,
            None => by_side.push((side, value)),
        }
    }
    by_side
}

/// The block time of a mined transaction (DEC-114: authoritative only).
fn block_time(entry: &TxEntry) -> Option<u64> {
    entry.block_time()
}

/// Where an activity item sorts, newest first: mined ones by block time,
/// unmined ones before them all; then the txid, then the direction (`r`
/// before `s`; one transaction is never both for one pair). The page
/// cursor is its query's tag ([`query_tag`]), then 9 hex digits of the
/// time key (a block time is a `u32`; unmined is 2^32), the txid's first
/// 39 hex digits and `s` or `r` (64 characters, m4's id form).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct ActivityKey {
    time: Reverse<u64>,
    txid: String,
    direction: char,
}

impl ActivityKey {
    const TIME_DIGITS: usize = 9;
    const TXID_DIGITS: usize = 39;
    /// After every block time.
    const UNMINED: u64 = 1 << 32;

    fn new(entry: &TxEntry, txid: &Txid, direction: ActivityDirection) -> Self {
        let mut txid = txid.to_string();
        txid.truncate(Self::TXID_DIGITS);
        Self {
            time: Reverse(block_time(entry).unwrap_or(Self::UNMINED)),
            txid,
            direction: match direction {
                ActivityDirection::Sent => 's',
                ActivityDirection::Received => 'r',
            },
        }
    }

    /// A payout's (C-funding P11): its Core transaction's time once mined,
    /// else unmined; its reference's SHA-256 in place of a txid.
    fn payout(seen: Option<&TxEntry>, reference: &str) -> Self {
        let mut txid = hex::encode(sha256::Hash::hash(reference.as_bytes()).as_byte_array());
        txid.truncate(Self::TXID_DIGITS);
        Self {
            time: Reverse(seen.and_then(block_time).unwrap_or(Self::UNMINED)),
            txid,
            direction: 's',
        }
    }

    fn cursor(&self, tag: &str) -> String {
        format!("{tag}{:09x}{}{}", self.time.0, self.txid, self.direction)
    }

    /// A cursor this query issued (`tag`), else `None`.
    fn parse(cursor: &str, tag: &str) -> Option<Self> {
        let hex = |s: &str| s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        let cursor = cursor.strip_prefix(tag)?;
        if cursor.len() != Self::TIME_DIGITS + Self::TXID_DIGITS + 1 || !cursor.is_ascii() {
            return None;
        }
        let (time, rest) = cursor.split_at(Self::TIME_DIGITS);
        let (txid, direction) = rest.split_at(Self::TXID_DIGITS);
        let direction = direction
            .chars()
            .next()
            .filter(|d| matches!(d, 's' | 'r'))?;
        if !hex(time) || !hex(txid) {
            return None;
        }
        let time = u64::from_str_radix(time, 16).ok()?;
        Some(Self {
            time: Reverse((time <= Self::UNMINED).then_some(time)?),
            txid: txid.to_owned(),
            direction,
        })
    }
}

/// Hex digits of [`query_tag`].
const TAG_DIGITS: usize = 15;

/// What a cursor is bound to: the first [`TAG_DIGITS`] hex digits of
/// SHA-256 over the owner, the contact and the filter. A cursor of another
/// query is refused except with probability 2^-60; one accepted only
/// positions this query's own results (D9).
pub(crate) fn query_tag(
    owner: &Identifier,
    contact: &Identifier,
    filter: ActivityFilter,
) -> String {
    let mut bytes = Vec::with_capacity(65);
    bytes.extend_from_slice(&owner.to_buffer());
    bytes.extend_from_slice(&contact.to_buffer());
    bytes.push(match filter {
        ActivityFilter::All => 0,
        ActivityFilter::Sent => 1,
        ActivityFilter::Received => 2,
    });
    let digest = sha256::Hash::hash(&bytes);
    let mut tag = hex::encode(&digest.as_byte_array()[..TAG_DIGITS.div_ceil(2)]);
    tag.truncate(TAG_DIGITS);
    tag
}

/// `owner`'s payments with `contact` in the view and its `payouts`,
/// filtered, newest first, the page after `after`.
pub(crate) fn activity(
    view: &ChainView<'_>,
    payouts: &[Payout],
    owner: &Identifier,
    contact: &Identifier,
    filter: ActivityFilter,
    after: Option<&str>,
) -> Result<ActivityPage, PlatformError> {
    let tag = query_tag(owner, contact, filter);
    let after = (after.map(|c| {
        ActivityKey::parse(c, &tag).ok_or_else(|| PlatformError::InvalidArgument {
            detail: "not an activity cursor".into(),
        })
    }))
    .transpose()?;
    let wanted = |d: ActivityDirection| match filter {
        ActivityFilter::All => true,
        ActivityFilter::Sent => d == ActivityDirection::Sent,
        ActivityFilter::Received => d == ActivityDirection::Received,
    };
    let mut items: BTreeMap<ActivityKey, ActivityItem> = BTreeMap::new();
    for (txid, entry) in view.history {
        for (side, amount) in payments_of(txid, entry, view) {
            if side.owner != *owner || side.contact != *contact || !wanted(side.direction) {
                continue;
            }
            let key = ActivityKey::new(entry, txid, side.direction);
            if after.as_ref().is_some_and(|a| key <= *a) {
                continue;
            }
            let height = entry.context.block_info().map(|b| b.height());
            items.insert(
                key,
                ActivityItem {
                    txid: txid.to_string(),
                    direction: side.direction,
                    amount,
                    height,
                    timestamp: crate::history::timestamp_of(entry),
                    source: PaymentSource::Core,
                    reference: txid.to_string(),
                    core_txid: Some(txid.to_string()),
                },
            );
        }
    }
    // A payout never sent is left out, as an abandoned transaction is. Its
    // Core arrival (P12), an asset unlock the wallet did not fund, is found
    // by its address and amount; it is no payment of the wallet's own.
    for p in payouts {
        if p.pair != (*owner, *contact)
            || p.state == PayoutState::NotSent
            || !wanted(ActivityDirection::Sent)
        {
            continue;
        }
        let seen = (p.script.as_ref()).and_then(|script| {
            (view.history.iter()).find(|(_, e)| {
                (e.tx.output.iter())
                    .any(|o| o.script_pubkey == *script && o.value == p.expected_duffs)
            })
        });
        let key = ActivityKey::payout(seen.map(|(_, e)| e), &p.reference);
        if after.as_ref().is_some_and(|a| key <= *a) {
            continue;
        }
        items.insert(
            key,
            ActivityItem {
                txid: p.reference.clone(),
                direction: ActivityDirection::Sent,
                amount: p.expected_duffs,
                height: seen.and_then(|(_, e)| e.context.block_info().map(|b| b.height())),
                timestamp: seen
                    .and_then(|(_, e)| crate::history::timestamp_of(e))
                    .or(Some(p.since)),
                source: p.source,
                reference: p.reference.clone(),
                core_txid: seen.map(|(t, _)| t.to_string()),
            },
        );
    }
    let more = items.len() > ACTIVITY_PAGE;
    let page: Vec<(ActivityKey, ActivityItem)> = items.into_iter().take(ACTIVITY_PAGE).collect();
    Ok(ActivityPage {
        next_cursor: page.last().filter(|_| more).map(|(k, _)| k.cursor(&tag)),
        items: page.into_iter().map(|(_, item)| item).collect(),
    })
}

/// How often `owner` paid and was paid by each contact in the window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Score {
    pub(crate) sent: u32,
    pub(crate) last_sent: u64,
    pub(crate) received: u32,
    pub(crate) last_received: u64,
}

/// Each contact's score for `owner`: the transactions in the
/// [`FREQUENT_WINDOW_SECS`] before `now` (by block time; an unmined one
/// counts as now), one per direction.
pub(crate) fn scores(
    view: &ChainView<'_>,
    payouts: &[Payout],
    owner: &Identifier,
    now: u64,
) -> BTreeMap<Identifier, Score> {
    let since = now.saturating_sub(FREQUENT_WINDOW_SECS);
    let mut scores: BTreeMap<Identifier, Score> = BTreeMap::new();
    for (txid, entry) in view.history {
        let at = block_time(entry).unwrap_or(now);
        if at < since {
            continue;
        }
        for (side, _) in payments_of(txid, entry, view) {
            if side.owner != *owner {
                continue;
            }
            let score = scores.entry(side.contact).or_default();
            let (count, last) = match side.direction {
                ActivityDirection::Sent => (&mut score.sent, &mut score.last_sent),
                ActivityDirection::Received => (&mut score.received, &mut score.last_received),
            };
            *count += 1;
            *last = (*last).max(at);
        }
    }
    for p in payouts {
        if p.pair.0 != *owner || p.state == PayoutState::NotSent || p.since < since {
            continue;
        }
        let score = scores.entry(p.pair.1).or_default();
        score.sent += 1;
        score.last_sent = score.last_sent.max(p.since);
    }
    scores
}

/// The frequent strip (Android's `getTopContacts`): established contacts
/// that are not hidden, the most often paid first, then, to fill `limit`,
/// the most often paying; ties by the latest payment, then the id. Only
/// contacts with a payment in the window.
pub(crate) fn frequent(
    contacts: Vec<(Identifier, ContactSummary)>,
    scores: &BTreeMap<Identifier, Score>,
    limit: usize,
) -> Vec<ContactSummary> {
    let ranked = |count: fn(&Score) -> (u32, u64)| {
        let mut ranked: Vec<_> = (contacts.iter())
            .filter_map(|(id, s)| {
                let c = count(scores.get(id)?);
                (c.0 > 0).then_some((Reverse(c), s.contact.as_str(), id))
            })
            .collect();
        ranked.sort();
        ranked
            .into_iter()
            .map(|(_, _, id)| *id)
            .collect::<Vec<Identifier>>()
    };
    let mut chosen: Vec<Identifier> = ranked(|s| (s.sent, s.last_sent));
    chosen.truncate(limit);
    for id in ranked(|s| (s.received, s.last_received)) {
        if chosen.len() >= limit {
            break;
        }
        if !chosen.contains(&id) {
            chosen.push(id);
        }
    }
    let mut by_id: BTreeMap<Identifier, ContactSummary> = contacts.into_iter().collect();
    (chosen.iter()).filter_map(|id| by_id.remove(id)).collect()
}

impl NetworkSession {
    /// `DashPay::contact_activity`.
    pub(super) async fn contact_activity_of(
        &self,
        wallet: WalletId,
        identity: String,
        contact: String,
        cursor: Option<String>,
        filter: ActivityFilter,
    ) -> Result<ActivityPage, ContactError> {
        let _op = self.enter().await.map_err(PlatformError::from)?;
        self.require_wallet(&wallet).map_err(PlatformError::from)?;
        let owner = identifier(&identity)?;
        let contact = identifier(&contact)?;
        if owner == contact {
            return Err(ContactError::IsSelf);
        }
        let manager = self.manager().map_err(PlatformError::from)?;
        let owned = {
            let wm = manager.wallet_manager_arc();
            let wm = wm.read().await;
            (wm.get_wallet_info(&wallet.0)).is_some_and(|info| {
                (info.identity_manager.wallet_managed_identities(&wallet.0))
                    .any(|m| m.identity.id() == owner)
            })
        };
        if !owned {
            return Err(PlatformError::from(IdentityError::NotFound).into());
        }
        let payouts = self.platform.payments.payouts(&wallet);
        let page = self
            .with_view(&manager, wallet, |view| {
                activity(view, &payouts, &owner, &contact, filter, cursor.as_deref())
            })
            .await
            .map_err(PlatformError::from)??;
        Ok(page)
    }

    /// The wallet's view parts, live when the library's state is free, else
    /// the last ones (`None` before any): a sync read never waits.
    fn view_parts_now(&self, wallet: &WalletId) -> Result<Option<Arc<ViewParts>>, EngineError> {
        let manager = self.manager()?;
        let wm = manager.wallet_manager_arc();
        let views = &self.platform.contacts.views;
        if let Ok(wm) = wm.try_read() {
            let parts =
                (wm.get_wallet_info(&wallet.0)).map(|info| Arc::new(self.view_parts(info, wallet)));
            match &parts {
                Some(p) => guard(views).insert(*wallet, Arc::clone(p)),
                None => guard(views).remove(wallet),
            };
            return Ok(parts);
        }
        Ok(guard(views).get(wallet).cloned())
    }

    /// `DashPay::frequent_contacts`: from the contacts read (live or its
    /// snapshot) and the in-memory history.
    pub(super) fn frequent_of(
        &self,
        wallet: WalletId,
        identity: String,
        limit: u32,
    ) -> Result<Vec<ContactSummary>, ContactError> {
        let op = self.try_enter().map_err(PlatformError::from)?;
        let owner = identifier(&identity)?;
        let contacts = self.with_contacts_entered(&op, wallet, &identity, |owned, join, _| {
            Ok((owned.into_iter().flat_map(|o| &o.entries))
                .filter(|e| e.relation == Relation::Contact && !e.private.hidden)
                .map(|e| (e.contact, e.summary(join)))
                .collect::<Vec<_>>())
        })?;
        if contacts.is_empty() {
            return Ok(Vec::new());
        }
        let Some(parts) = self.view_parts_now(&wallet).map_err(PlatformError::from)? else {
            return Ok(Vec::new());
        };
        let network = self.network.core_network();
        let now = crate::events::unix_now();
        let payouts = self.platform.payments.payouts(&wallet);
        let scores = (self.hub.history).read_wallet(&wallet, |history| {
            scores(&parts.view(history, network), &payouts, &owner, now)
        });
        let limit = limit.clamp(1, MAX_FREQUENT) as usize;
        Ok(frequent(contacts, &scores, limit))
    }
}
