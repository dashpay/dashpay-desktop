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

use dashcore::address::Payload;
use dashcore::{Address, ScriptBuf, Txid};
use dw_appdb::DpContactPayoutRow;
use key_wallet::ChildIndex;
use key_wallet::account::AccountType;
use key_wallet::account::account_collection::DashpayAccountKey;
use key_wallet::bip32::ExtendedPubKey;
use key_wallet::managed_account::ManagedCoreFundsAccount;
use key_wallet::managed_account::address_pool::KeySource;
use key_wallet::managed_account::managed_account_trait::ManagedAccountTrait;
use platform_wallet::changeset::{
    AccountAddressPoolEntry, PlatformWalletChangeSet, PlatformWalletPersistence,
};
use platform_wallet::{ContactRequest, PlatformWallet, PlatformWalletError};

use super::VaultContactCrypto;
use super::errors::PlatformError;
use super::payment_locks::{Pair, pair_of};
use super::payout_blocks::noted;
use super::signers::LockedContactCrypto;
use crate::history::WalletHistory;
use crate::session::Manager;
use crate::{NetworkSession, WalletId};

/// How many addresses past the last one with a payment in a block a contact's
/// wallet watches: the fewest of this app and the official ones.
const AHEAD: usize = 10;
/// How far past the last paid address another paid one is looked for.
const LOOK: u32 = 50;

/// What is known of one address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Use {
    /// Never paid, and not taken.
    Free,
    /// Taken in this run and refused before a payment was given it, so that
    /// nothing was signed for it.
    Taken,
    /// Each payment to it was abandoned, or signed and proved not carried out.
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
    /// How many payouts to the contact don't say which address they paid.
    unknown: usize,
    /// What the history's payments make of each address they pay.
    payments: HashMap<ScriptBuf, Use>,
}

/// What this run did to a contact's addresses, read as one is chosen.
struct Since {
    /// Those that a payment was given.
    given: HashSet<Address>,
    /// Those that were taken, whether a payment was given one or not.
    drawn: HashSet<Address>,
}

/// The contact's addresses by index, with what is known of each.
struct Addresses {
    all: Vec<Address>,
    uses: Vec<Use>,
}

impl NetworkSession {
    /// The address the next payment to `pair`'s contact goes to, stored as used.
    /// The caller keeps it as the pair's reserved one.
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
        // What the contact changed can build their account anew.
        settle_changes(wallet, crypto).await?;
        let known = self.known_of(id, pair).await?;
        #[cfg(test)]
        (self.platform.money_gate)
            .reached(super::money_gate::Point::Known)
            .await;
        let store = self.live()?.store;
        let mut wm = wallet.wallet_manager().write().await;
        let (keys, info) =
            (wm.get_wallet_mut_and_info_mut(&id.0)).ok_or(PlatformError::WalletNotFound)?;
        let me = info.identity_manager.managed_identity(&pair.0);
        if (me.and_then(|me| me.dashpay().incoming_request(&pair.1)))
            .is_some_and(ContactRequest::came_through_key_exchange)
        {
            return Err(no_core_address("their newest request gives none"));
        }
        let key = account_key(&pair);
        let accounts = &mut info.core_wallet.accounts.dashpay_external_accounts;
        let account = keys.accounts.dashpay_external_accounts.get(&key);
        let (Some(account), Some(managed)) = (account, accounts.get_mut(&key)) else {
            return Err(match known.whole {
                true => no_core_address("the wallet has no account of theirs"),
                // Nothing says yet what was paid there.
                false => PlatformError::ContextUnavailable,
            });
        };
        let payments = &self.platform.payments;
        let since = Since {
            given: payments.given(id, pair),
            drawn: payments.drawn(id, pair),
        };
        let mut marked = managed.clone();
        let address = known.take_next(&mut marked, account.account_xpub, &since)?;
        let changes = PlatformWalletChangeSet {
            account_address_pools: pool_entries(&pair, &marked),
            ..Default::default()
        };
        (store.store(id.0, changes)).map_err(|e| unread(e.to_string()))?;
        *managed = marked;
        payments.draw(id, pair, &address);
        Ok(address)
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
        // A payout whose contact doesn't read may be to this one.
        let theirs = move |row: &DpContactPayoutRow| {
            pair_of(&row.identity, &row.contact).map_or(true, |to| to == pair)
        };
        let (rows, noted) = self
            .appdb_op(move |db| {
                let mut rows = db.dp_contact_payouts(&scope)?;
                rows.retain(theirs);
                let mut noted = noted(db, &scope)?;
                noted.retain(|reference, _| rows.iter().any(|r| r.reference == *reference));
                Ok((rows, noted))
            })
            .await
            .map_err(|e| unread(e.to_string()))?;
        let in_blocks = self.still_in_blocks(noted).await;
        let network = self.network.core_network();
        let (mut others, mut unknown) = (Vec::new(), 0);
        for row in rows {
            let of = match row.state.as_str() {
                "not_sent" if self.never_signed(id, &row).await => continue,
                "not_sent" => Use::Abandoned,
                _ if in_blocks.contains(&row.reference) => Use::InBlock,
                _ => Use::Open(row.since),
            };
            // An address is one contact's only. One that doesn't read may be any
            // of theirs.
            match super::payment_locks::row_address(&row, network) {
                Some(address) => others.push((address.script_pubkey(), of)),
                None if row.state == "not_sent" => {}
                None => {
                    whole = false;
                    unknown += usize::from(pair_of(&row.identity, &row.contact).is_ok());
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
        let mut payments = self.hub.history.read_wallet(&id, paid_scripts);
        for (script, of) in &others {
            count(&mut payments, script, *of);
        }
        Ok(Known {
            whole,
            marks,
            unknown,
            payments,
        })
    }
}

impl Known {
    /// Takes the address to pay next in `contact`'s account, and marks there each
    /// one that was used. The library is not asked: it goes by its own records
    /// alone, which lack the payouts from the Platform and the Shielded balance.
    fn take_next(
        &self,
        contact: &mut ManagedCoreFundsAccount,
        xpub: ExtendedPubKey,
        since: &Since,
    ) -> Result<Address, PlatformError> {
        let Addresses { all, uses } = self.uses(contact, xpub, since)?;
        let Some(Next::New(next) | Next::Again(next)) = choose(&uses) else {
            return Err(unread("no address of the contact's is free"));
        };
        // Every DIP-15 address is P2PKH: the planned output's length.
        if !matches!(all[next].payload(), Payload::PubkeyHash(_)) {
            return Err(PlatformError::Internal {
                detail: format!("the contact's payment address {} is not P2PKH", all[next]),
            });
        }
        let used = uses.iter().rposition(|of| *of != Use::Free);
        derive_to(
            contact,
            xpub,
            used.max(Some(next)).map_or(0, |last| last as u32 + 1),
        )?;
        for (index, address) in all.iter().enumerate() {
            if index == next || uses[index] != Use::Free {
                contact.mark_address_used(address);
            }
        }
        Ok(all[next].clone())
    }

    /// `contact`'s addresses, as far as one was paid and [`LOOK`] further. The
    /// account's own marks say nothing: it has those of earlier runs too, also
    /// of an address that was only reserved.
    fn uses(
        &self,
        contact: &ManagedCoreFundsAccount,
        xpub: ExtendedPubKey,
        since: &Since,
    ) -> Result<Addresses, PlatformError> {
        let pools = contact.managed_account_type().address_pools();
        let mut pool = (*pools.first().ok_or_else(|| unread("no addresses"))?).clone();
        let source = KeySource::Public(xpub);
        let taken: HashSet<u32> = (pool.addresses().values())
            .filter(|a| since.drawn.contains(&a.address))
            .map(|a| a.index)
            .collect();
        // A payment the library saw first, as one of the same phrase on a phone,
        // comes to the history later.
        let seen: Vec<ScriptBuf> = (contact.transactions().values())
            .flat_map(|r| r.transaction.output.iter())
            .map(|o| o.script_pubkey.clone())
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
            paid = (indexes.iter())
                .filter_map(|(script, index)| Some((*index, *self.payments.get(script)?)))
                .collect();
            // What says by which payment one is used comes before these.
            let given = since.given.iter().map(Address::script_pubkey);
            let open = (seen.iter().cloned().chain(given)).map(|s| (s, Use::Open(u64::MAX)));
            let marks = self.marks.iter().map(|s| (s.clone(), Use::Marked));
            for (script, of) in open.chain(marks) {
                if let Some(index) = indexes.get(&script) {
                    paid.entry(*index).or_insert(of);
                }
            }
        }
        let use_of = |index: u32| match paid.get(&index) {
            Some(of) => *of,
            None if !taken.contains(&index) => Use::Free,
            None if self.whole => Use::Taken,
            None => Use::Marked,
        };
        let (all, uses): (Vec<Address>, Vec<Use>) = (pool.addresses().iter())
            .map(|(index, a)| (a.address.clone(), use_of(*index)))
            .unzip();
        // The store has each address a payout took. Where it lacks one, that may
        // be any that looks free.
        if self.unknown > uses.iter().filter(|of| **of == Use::Marked).count() {
            return Err(unread("a payout to the contact does not read"));
        }
        Ok(Addresses { all, uses })
    }
}

/// Counts a payment to an address: of several, one in a block, else the oldest
/// open one.
fn count(payments: &mut HashMap<ScriptBuf, Use>, address: &ScriptBuf, of: Use) {
    let known = payments.entry(address.clone()).or_insert(of);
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

/// What the history's payments make of each address they pay. One that can
/// never confirm counts too.
fn paid_scripts(h: &WalletHistory) -> HashMap<ScriptBuf, Use> {
    let mut paid = HashMap::new();
    for e in h.txs.values() {
        let of = match (e.context.block_info(), e.is_abandoned()) {
            (Some(_), _) => Use::InBlock,
            (None, true) => Use::Abandoned,
            _ => Use::Open(e.first_seen.unwrap_or_default()),
        };
        for output in &e.tx.output {
            count(&mut paid, &output.script_pubkey, of);
        }
    }
    paid
}

fn account_key(pair: &Pair) -> DashpayAccountKey {
    DashpayAccountKey {
        index: ChildIndex::ZERO,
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

/// The addresses of `pair`'s contact as the wallet's store takes them.
fn pool_entries(pair: &Pair, contact: &ManagedCoreFundsAccount) -> Vec<AccountAddressPoolEntry> {
    let account_type = AccountType::DashpayExternalAccount {
        index: ChildIndex::ZERO,
        user_identity_id: pair.0.to_buffer(),
        friend_identity_id: pair.1.to_buffer(),
    };
    (contact.managed_account_type().address_pools().into_iter())
        .map(|pool| AccountAddressPoolEntry {
            account_type,
            pool_type: pool.pool_type(),
            addresses: pool.addresses().values().cloned().collect(),
        })
        .collect()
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
            index: ChildIndex::ZERO,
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

fn no_core_address(why: &str) -> PlatformError {
    PlatformWalletError::InvalidIdentityData(format!("no address to pay the contact at: {why}"))
        .into()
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
