//! Which of a contact's addresses the next payment to them goes to (DP3-01 D7,
//! D21), for the Dash wallet, the Platform and the Shielded balance alike.
//!
//! An address counts as used once a payment to it went out or may have. One
//! that was only reserved is offered again after a start.
//!
//! The contact's wallet watches the first [`AHEAD`] addresses and as many past
//! each one with a payment in a block, so none further out is ever paid
//! ([`reach`]). Where each one within that is used, one of them is paid again
//! ([`choose`], `Next::Again`): the only place that does so.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::time::Duration;

use dashcore::{Address, ScriptBuf, Txid};
use dw_appdb::DpContactPayoutRow;
use key_wallet::account::account_collection::DashpayAccountKey;
use key_wallet::bip32::ExtendedPubKey;
use key_wallet::managed_account::ManagedCoreFundsAccount;
use key_wallet::managed_account::address_pool::KeySource;
use key_wallet::managed_account::managed_account_trait::ManagedAccountTrait;
use platform_wallet::PlatformWallet;

use super::VaultContactCrypto;
use super::errors::PlatformError;
use super::payment_locks::{Pair, pair_of};
use super::payout_blocks::{noted, sent_since};
use super::signers::LockedContactCrypto;
use crate::history::WalletHistory;
use crate::session::Manager;
use crate::{NetworkSession, WalletId};

/// How many addresses past the last one with a payment in a block a contact's
/// wallet watches: the fewest of this app and the official ones.
const AHEAD: usize = 10;
/// How far past the last paid address another paid one is looked for.
const LOOK: u32 = 50;
/// How long after it was signed, and after it was first seen as sent, a payout
/// whose block nothing noted counts as in one, by the time of the chain's tip:
/// far longer than Platform's daily limit can hold a withdrawal back.
const LONG_AGO: u64 = 30 * 24 * 60 * 60;

/// What is known of one address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Use {
    /// Never paid, and not taken.
    Free,
    /// Taken in this run and refused before a payment was given it, so that
    /// nothing was signed for it.
    Taken,
    /// Each payment to it was abandoned.
    Abandoned,
    /// A payment to it that is in no block, first seen then.
    Open(u64),
    /// A payment to it is in a block.
    InBlock,
    /// Used, and nothing says by which payment.
    Marked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Next {
    /// The first free address.
    New(usize),
    /// One that was taken before.
    Again(usize),
}

/// How many of the addresses the contact's wallet is sure to watch.
fn reach(uses: &[Use]) -> usize {
    let mut reach = AHEAD;
    for (index, of) in uses.iter().enumerate() {
        if index < reach && *of == Use::InBlock {
            reach = index + 1 + AHEAD;
        }
    }
    reach.min(uses.len())
}

/// The address to pay next, never one past [`reach`].
fn choose(uses: &[Use]) -> Option<Next> {
    let within = &uses[..reach(uses)];
    let first = |wanted: fn(&Use) -> bool| within.iter().position(wanted);
    if let Some(index) = first(|of| *of == Use::Free) {
        return Some(Next::New(index));
    }
    let oldest = || {
        let open = within
            .iter()
            .enumerate()
            .filter_map(|(index, of)| match of {
                Use::Open(since) => Some((*since, index)),
                _ => None,
            });
        open.min().map(|(_, index)| index)
    };
    first(|of| *of == Use::Taken)
        .or_else(|| first(|of| *of == Use::Abandoned))
        .or_else(oldest)
        // Only where the history isn't whole: else one of the last ten is one
        // of those above.
        .or_else(|| first(|_| true))
        .map(Next::Again)
}

/// What the app knows of the payments to a contact beside the history.
struct Known {
    /// The history has every payment, and each payout to the contact reads.
    whole: bool,
    /// Where it hasn't: the addresses the wallet's store has as used.
    marks: HashSet<ScriptBuf>,
    /// The payments from the Platform and the Shielded balance that may have
    /// gone out.
    others: Vec<(ScriptBuf, Use)>,
    /// The addresses that payments of this run were given.
    given: Vec<ScriptBuf>,
    /// How many payouts to the contact don't say which address they paid.
    unknown: usize,
}

/// The contact's addresses by index, with what is known of each.
struct Addresses {
    all: Vec<Address>,
    uses: Vec<Use>,
}

impl NetworkSession {
    /// The address the next payment to `pair`'s contact goes to, taken from the
    /// library, which stores it as used. The caller keeps it as the pair's
    /// reserved one.
    pub(crate) async fn next_contact_address(
        &self,
        id: WalletId,
        wallet: &PlatformWallet,
        pair: Pair,
        crypto: Option<&VaultContactCrypto>,
    ) -> Result<Address, PlatformError> {
        let taken = self.take_contact_address(id, wallet, pair, crypto).await;
        // The library may have built other contacts' accounts on the way.
        if let Ok(manager) = self.manager() {
            self.watch_given_addresses(&manager, id).await;
        }
        taken
    }

    async fn take_contact_address(
        &self,
        id: WalletId,
        wallet: &PlatformWallet,
        pair: Pair,
        crypto: Option<&VaultContactCrypto>,
    ) -> Result<Address, PlatformError> {
        let mut known = self.known_of(id, pair).await?;
        // What the contact changed can build their account anew. The library works
        // it off before it hands out a new address; where the marks count, or one
        // that was taken is chosen, that comes first.
        let mut settled = !known.whole;
        if settled {
            settle_changes(wallet, crypto).await?;
            known = self.known_of(id, pair).await?;
        }
        // An account built anew has nothing marked in it: then once more.
        for _ in 0..3 {
            let found = self.contact_uses(id, wallet, pair, &known, None).await?;
            // Nothing says yet what was paid there.
            if found.is_none() && !known.whole {
                return Err(PlatformError::ContextUnavailable);
            }
            if let Some(found) = found {
                mark_used(wallet, pair, &found).await?;
                if let Some(Next::Again(index)) = choose(&found.uses) {
                    if settled {
                        return Ok(found.all[index].clone());
                    }
                    settle_changes(wallet, crypto).await?;
                    settled = true;
                    known = self.known_of(id, pair).await?;
                    continue;
                }
            }
            let address = crate::send::reserve_contact_address(wallet, pair, crypto).await?;
            let found = self.contact_uses(id, wallet, pair, &known, Some(&address));
            if found.await?.is_some_and(|found| found.is_free(&address)) {
                return Ok(address);
            }
        }
        Err(unread("no address of the contact's is free"))
    }

    /// Watches each contact's addresses as far as payments were given one: a
    /// payout's block is seen only there. Run at a wallet's load and whenever
    /// contacts' accounts may have been built.
    pub(crate) async fn watch_given_addresses(&self, manager: &Manager, id: WalletId) {
        let path = self.data_dir().join(crate::session::WALLET_DB_FILE);
        let read = tokio::task::spawn_blocking(move || stored_reach(&path, &id)).await;
        let reaches = match read.map_err(|e| e.to_string()) {
            Ok(Ok(reaches)) => reaches,
            Ok(Err(e)) => {
                return tracing::warn!(wallet_id = %id, error = %e, "the contacts' addresses do not read");
            }
            Err(error) => {
                return tracing::warn!(wallet_id = %id, %error, "the contacts' addresses do not read");
            }
        };
        let wm = manager.wallet_manager_arc();
        let mut wm = wm.write().await;
        let Some((keys, info)) = wm.get_wallet_mut_and_info_mut(&id.0) else {
            return;
        };
        for (key, count) in reaches {
            let account = keys.accounts.dashpay_external_accounts.get(&key);
            let managed = (info.core_wallet.accounts.dashpay_external_accounts).get_mut(&key);
            if let (Some(account), Some(managed)) = (account, managed)
                && let Err(error) = derive_to(managed, account.account_xpub, count)
            {
                tracing::warn!(wallet_id = %id, %error, "a contact's addresses are not all watched");
            }
        }
    }

    async fn known_of(&self, id: WalletId, pair: Pair) -> Result<Known, PlatformError> {
        let mut whole = (self.hub.history).read_wallet(&id, has_every_payment);
        let scope = id.to_string();
        let tip = self.hub.tracker().last_tip_time();
        let (rows, noted) = self
            .appdb_op({
                let scope = scope.clone();
                move |db| Ok((db.dp_contact_payouts(&scope)?, noted(db, &scope)?))
            })
            .await
            .map_err(|e| unread(e.to_string()))?;
        let in_blocks = self.still_in_blocks(noted).await;
        let open: Vec<String> = (rows.iter())
            .filter(|row| row.state == "sent" && !in_blocks.contains(&row.reference))
            .map(|row| row.reference.clone())
            .collect();
        let seen = self
            .appdb_op(move |db| sent_since(db, &scope, open, tip))
            .await
            .map_err(|e| unread(e.to_string()))?;
        let long_ago = |row: &DpContactPayoutRow| {
            let since = seen.get(&row.reference).map(|seen| row.since.max(*seen));
            (tip.zip(since)).is_some_and(|(tip, since)| tip >= since.saturating_add(LONG_AGO))
        };
        let network = self.network.core_network();
        let (mut others, mut unknown) = (Vec::new(), 0);
        for row in rows {
            let of = match row.state.as_str() {
                "not_sent" => continue,
                _ if in_blocks.contains(&row.reference) => Use::InBlock,
                "sent" if long_ago(&row) => Use::InBlock,
                _ => Use::Open(row.since),
            };
            let to = pair_of(&row.identity, &row.contact);
            if to.as_ref().is_ok_and(|to| *to != pair) {
                continue;
            }
            // An address is one contact's only. One that doesn't read may be any
            // of theirs.
            match super::payment_locks::row_address(&row, network) {
                Some(address) => others.push((address.script_pubkey(), of)),
                None => {
                    whole = false;
                    unknown += usize::from(to.is_ok());
                }
            }
        }
        let marks = match whole {
            true => HashSet::new(),
            false => {
                let path = self.data_dir().join(crate::session::WALLET_DB_FILE);
                let read = tokio::task::spawn_blocking(move || stored_marks(&path, &id, &pair));
                (read.await.map_err(|e| unread(e.to_string()))?)
                    .map_err(|e| unread(e.to_string()))?
            }
        };
        let given = self.platform.payments.given(id, pair);
        Ok(Known {
            whole,
            marks,
            others,
            given: given.iter().map(Address::script_pubkey).collect(),
            unknown,
        })
    }

    /// The contact's addresses, as far as one was paid and [`LOOK`] further;
    /// `None` where the wallet has no account of theirs. `fresh`: the one the
    /// library has just handed out, which it marked for that alone.
    async fn contact_uses(
        &self,
        id: WalletId,
        wallet: &PlatformWallet,
        pair: Pair,
        known: &Known,
        fresh: Option<&Address>,
    ) -> Result<Option<Addresses>, PlatformError> {
        let (mut pool, source) = {
            let wm = wallet.wallet_manager().read().await;
            let (keys, info) =
                (wm.get_wallet_and_info(&id.0)).ok_or(PlatformError::WalletNotFound)?;
            let key = account_key(&pair);
            let accounts = &info.core_wallet.accounts.dashpay_external_accounts;
            let account = keys.accounts.dashpay_external_accounts.get(&key);
            let (Some(account), Some(managed)) = (account, accounts.get(&key)) else {
                return Ok(None);
            };
            let pools = managed.managed_account_type().address_pools();
            let Some(pool) = pools.first() else {
                return Ok(None);
            };
            ((*pool).clone(), KeySource::Public(account.account_xpub))
        };
        let taken: HashSet<u32> = (pool.addresses().values())
            .filter(|a| a.is_used() && Some(&a.address) != fresh)
            .map(|a| a.index)
            .collect();
        let mut indexes: HashMap<ScriptBuf, u32> = HashMap::new();
        let mut paid: BTreeMap<u32, Use> = BTreeMap::new();
        loop {
            let last = paid.keys().chain(&taken).max().map_or(0, |last| last + 1);
            let have = pool.highest_generated().map_or(0, |last| last + 1);
            if !indexes.is_empty() && have >= last + LOOK {
                break;
            }
            if have < last + LOOK {
                (pool.generate_addresses(last + LOOK - have, &source))
                    .map_err(|e| unread(e.to_string()))?;
            }
            indexes = (pool.addresses().values())
                .map(|a| (a.address.script_pubkey(), a.index))
                .collect();
            paid = self.hub.history.read_wallet(&id, |h| paid_in(h, &indexes));
            for (script, of) in &known.others {
                if let Some(index) = indexes.get(script) {
                    count(&mut paid, *index, *of);
                }
            }
            // What says by which payment one is used comes before these.
            let given = known.given.iter().map(|s| (s, Use::Open(u64::MAX)));
            let marks = known.marks.iter().map(|s| (s, Use::Marked));
            for (script, of) in given.chain(marks) {
                if let Some(index) = indexes.get(script) {
                    paid.entry(*index).or_insert(of);
                }
            }
        }
        let use_of = |index: u32| match paid.get(&index) {
            Some(of) => *of,
            None if !taken.contains(&index) => Use::Free,
            None if known.whole => Use::Taken,
            None => Use::Marked,
        };
        let (all, uses): (Vec<Address>, Vec<Use>) = (pool.addresses().iter())
            .map(|(index, a)| (a.address.clone(), use_of(*index)))
            .unzip();
        // The store has each address a payout took. Where it lacks one, that may
        // be any that looks free.
        if known.unknown > uses.iter().filter(|of| **of == Use::Marked).count() {
            return Err(unread("a payout to the contact does not read"));
        }
        Ok(Some(Addresses { all, uses }))
    }
}

impl Addresses {
    /// Whether `address` is free, and one the contact's wallet watches.
    fn is_free(&self, address: &Address) -> bool {
        let index = self.all.iter().position(|a| a == address);
        index.is_some_and(|i| i < reach(&self.uses) && self.uses[i] == Use::Free)
    }
}

/// Counts a payment to the address at `index`: of several, one in a block, else
/// the oldest open one.
fn count(paid: &mut BTreeMap<u32, Use>, index: u32, of: Use) {
    let known = paid.entry(index).or_insert(of);
    *known = match (*known, of) {
        (Use::InBlock, _) | (_, Use::InBlock) => Use::InBlock,
        (Use::Open(a), Use::Open(b)) => Use::Open(a.min(b)),
        (Use::Open(at), _) | (_, Use::Open(at)) => Use::Open(at),
        _ => of,
    };
}

/// Whether the history lacks no payment that this app sent: none it could not
/// load, and none of which only the note from before its hand-over is left,
/// without a transaction that reads. A wallet added in this session has loaded
/// none yet. No payment meets one that is loading: until then its spends wait.
fn has_every_payment(h: &WalletHistory) -> bool {
    let unread = |txid: &Txid| !h.txs.contains_key(txid);
    h.loaded && !h.load_incomplete && !h.unread_sends.iter().any(unread)
}

/// The history's payments to the addresses `indexes` has. One that can never
/// confirm counts too.
fn paid_in(h: &WalletHistory, indexes: &HashMap<ScriptBuf, u32>) -> BTreeMap<u32, Use> {
    let mut paid = BTreeMap::new();
    for e in h.txs.values() {
        let of = match (e.context.block_info(), e.is_abandoned()) {
            (Some(_), _) => Use::InBlock,
            (None, true) => Use::Abandoned,
            _ => Use::Open(e.first_seen.unwrap_or_default()),
        };
        for output in &e.tx.output {
            if let Some(index) = indexes.get(&output.script_pubkey) {
                count(&mut paid, *index, of);
            }
        }
    }
    paid
}

fn account_key(pair: &Pair) -> DashpayAccountKey {
    DashpayAccountKey {
        index: 0,
        user_identity_id: pair.0.to_buffer(),
        friend_identity_id: pair.1.to_buffer(),
    }
}

/// Works off what the contacts changed and waits for a key.
async fn settle_changes(
    wallet: &PlatformWallet,
    crypto: Option<&VaultContactCrypto>,
) -> Result<(), PlatformError> {
    let dashpay = wallet.identity().dashpay();
    match crypto {
        Some(c) => dashpay.drain_pending_contact_crypto_verified(c, None).await,
        None => {
            let locked = &LockedContactCrypto;
            (dashpay.drain_pending_contact_crypto_verified(locked, None)).await
        }
    }?;
    Ok(())
}

/// Marks each used address of `found` in the contact's account, so that the
/// library hands out the first free one.
async fn mark_used(
    wallet: &PlatformWallet,
    pair: Pair,
    found: &Addresses,
) -> Result<(), PlatformError> {
    let mut wm = wallet.wallet_manager().write().await;
    let (keys, info) = (wm.get_wallet_mut_and_info_mut(&wallet.wallet_id()))
        .ok_or(PlatformError::WalletNotFound)?;
    let key = account_key(&pair);
    let accounts = &mut info.core_wallet.accounts.dashpay_external_accounts;
    let account = keys.accounts.dashpay_external_accounts.get(&key);
    let (Some(account), Some(managed)) = (account, accounts.get_mut(&key)) else {
        return Err(PlatformError::ContextUnavailable);
    };
    let last = found.uses.iter().rposition(|of| *of != Use::Free);
    let count = last.map_or(0, |last| last as u32 + 1);
    derive_to(managed, account.account_xpub, count)?;
    for (address, of) in found.all.iter().zip(&found.uses) {
        if *of != Use::Free {
            managed.mark_address_used(address);
        }
    }
    Ok(())
}

/// Derives a contact's first `count` addresses.
fn derive_to(
    contact: &mut ManagedCoreFundsAccount,
    xpub: ExtendedPubKey,
    count: u32,
) -> Result<(), PlatformError> {
    let source = KeySource::Public(xpub);
    for pool in contact.managed_account_type_mut().address_pools_mut() {
        let have = pool.highest_generated().map_or(0, |last| last + 1);
        if have < count {
            (pool.generate_addresses(count - have, &source)).map_err(|e| unread(e.to_string()))?;
        }
    }
    Ok(())
}

/// How many addresses of each contact the wallet's store has up to the last used one.
fn stored_reach(
    path: &Path,
    wallet: &WalletId,
) -> Result<Vec<(DashpayAccountKey, u32)>, rusqlite::Error> {
    let conn = read_only(path)?;
    let mut stmt = conn.prepare(
        "SELECT user_identity_id, friend_identity_id, MAX(address_index) + 1 \
         FROM core_address_pool WHERE wallet_id = ?1 AND account_type = ?2 AND used = 1 \
         GROUP BY user_identity_id, friend_identity_id",
    )?;
    let of = rusqlite::params![wallet.0.as_slice(), crate::store_repair::CONTACT_POOL];
    let rows = stmt.query_map(of, |row| {
        let key = DashpayAccountKey {
            index: 0,
            user_identity_id: row.get(0)?,
            friend_identity_id: row.get(1)?,
        };
        Ok((key, row.get(2)?))
    })?;
    // One that does not read leaves the others.
    Ok(rows.filter_map(Result::ok).collect())
}

fn read_only(path: &Path) -> Result<rusqlite::Connection, rusqlite::Error> {
    let conn = rusqlite::Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(Duration::from_secs(5))?;
    Ok(conn)
}

/// The addresses of `pair`'s contact that the wallet's store has as used.
fn stored_marks(
    path: &Path,
    wallet: &WalletId,
    pair: &Pair,
) -> Result<HashSet<ScriptBuf>, rusqlite::Error> {
    let conn = read_only(path)?;
    let mut stmt = conn.prepare(
        "SELECT script FROM core_address_pool WHERE wallet_id = ?1 AND account_type = ?2 \
         AND user_identity_id = ?3 AND friend_identity_id = ?4 AND used = 1",
    )?;
    let (identity, contact) = (pair.0.to_buffer(), pair.1.to_buffer());
    let of = rusqlite::params![
        wallet.0.as_slice(),
        crate::store_repair::CONTACT_POOL,
        identity.as_slice(),
        contact.as_slice()
    ];
    let rows = stmt.query_map(of, |row| Ok(ScriptBuf::from_bytes(row.get(0)?)))?;
    rows.collect()
}

fn unread(detail: impl Into<String>) -> PlatformError {
    PlatformError::Storage {
        detail: detail.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The addresses of a contact, one letter each: `b` in a block, `o` open,
    /// `a` abandoned, `t` taken, `m` marked, `.` free.
    fn uses(of: &str) -> Vec<Use> {
        let of = format!("{of:.<100}");
        (of.chars().zip(0..))
            .map(|(of, at)| match of {
                'b' => Use::InBlock,
                'o' => Use::Open(at),
                'a' => Use::Abandoned,
                't' => Use::Taken,
                'm' => Use::Marked,
                _ => Use::Free,
            })
            .collect()
    }

    #[test]
    fn a_contact_never_paid_has_ten_addresses() {
        assert_eq!(reach(&uses("")), 10);
        assert_eq!(choose(&uses("")), Some(Next::New(0)));
        assert_eq!(choose(&uses("ooooooooo")), Some(Next::New(9)));
        assert_eq!(choose(&uses("oooooooooo")), Some(Next::Again(0)));
    }

    #[test]
    fn the_10th_past_one_in_a_block_is_the_last() {
        assert_eq!(reach(&uses("b")), 11);
        assert_eq!(choose(&uses("booooooooo")), Some(Next::New(10)));
        assert_eq!(choose(&uses("boooooooooo")), Some(Next::Again(1)));
    }

    /// An old gap: one in a block that is the 10th past the last counts for
    /// more, the 11th only as used.
    #[test]
    fn the_10th_past_extends_the_reach_and_the_11th_does_not() {
        assert_eq!(reach(&uses("b.........b")), 21);
        assert_eq!(reach(&uses("b..........b")), 11);
        assert_eq!(choose(&uses("boooooooooob")), Some(Next::Again(1)));
        assert_eq!(choose(&uses("booooooooob")), Some(Next::New(11)));
        assert_eq!(reach(&uses(".........b")), 20);
        assert_eq!(reach(&uses("..........b")), 10);
    }

    #[test]
    fn a_free_address_comes_before_a_used_one() {
        assert_eq!(choose(&uses("btoooaoooo")), Some(Next::New(10)));
        assert_eq!(choose(&uses("boooaootooo")), Some(Next::Again(7)));
        assert_eq!(choose(&uses("booooaoaooo")), Some(Next::Again(5)));
        let mut open = uses("boooooooooo");
        open[6] = Use::Open(0);
        assert_eq!(choose(&open), Some(Next::Again(6)));
    }

    #[test]
    fn only_marks_leave_the_lowest_paid_address() {
        assert_eq!(choose(&uses("bmmmmmmmmmm")), Some(Next::Again(0)));
        assert_eq!(choose(&uses("bmmmmmmmmmo")), Some(Next::Again(10)));
    }
}
