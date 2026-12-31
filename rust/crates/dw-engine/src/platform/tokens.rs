//! Platform tokens of the wallet's identities.
//!
//! - **The watch list.** No Platform query lists the tokens an identity
//!   holds: balances and history are asked for by token id (the
//!   token-history contract's indexes all start with `tokenId`). The wallet
//!   asks for each token on its list: this build's shortlist for the
//!   network ([`default_tokens`]), then the ones the user added, kept in the
//!   wallet's app.sqlite scope under [`ADDED_PREFIX`] (the backup carries
//!   them, removing the wallet deletes them).
//! - **Proved reads only.** A token's contract and position, its
//!   configuration, an identity's balances and its transfers come from
//!   proved answers (`tokens_net.rs`). A balance Platform did not answer
//!   is `None`, never a guess; a proved absence is 0.
//! - **History.** A token keeps transfer documents only when its
//!   configuration says so; without them the history is `kept: false`.
//! - **Bounded.** Every read ends within [`READ_BUDGET`](crate::bounded_read::READ_BUDGET) for each
//!   round of reads it makes: past it the read is aborted and the call is
//!   `platform.timeout`. An add that ends so, or that is cancelled while it
//!   checks ([`DashPay::cancel_add_token`]), adds nothing.

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::sync::{Arc, Mutex};

use dash_sdk::platform::Fetch;
use dash_sdk::platform::tokens::transitions::TransferResult;
use dash_sdk::query_types::IdentityBalance;
use dpp::dashcore::Network;
use dpp::data_contract::associated_token::token_perpetual_distribution::distribution_function::MAX_DISTRIBUTION_PARAM;
use dpp::document::DocumentV0Getters;
use dpp::identity::Identity;
use dpp::platform_value::btreemap_extensions::BTreeValueMapHelper;
use dpp::platform_value::string_encoding::Encoding;
use dpp::prelude::Identifier;
use dpp::tokens::calculate_token_id;
use futures_util::stream::{self, StreamExt};
use platform_wallet::PlatformWallet;

use super::dashpay::DashPay;
use super::errors::{IdentityError, PlatformError, ShieldedError};
use super::flows::{DOCUMENT_10K_CREDITS, FlowKind};
use super::identity_writes::identity_locks;
use super::lease::FlowOutcome;
use super::names::{NameAuthority, check_credit_cap};
use super::registration_flow::{b58, parse_identity};
use super::requests::{leased, write_permit};
use super::runtime::guard;
use super::shielded_pool as pool;
use super::tokens_net::{RawTransfer, SdkTokens, TokenConfig, TokenNet, transfer_of};
use crate::bounded_read::{
    ReadCancel, ReadStart, abortable, bounded, bounded_unaborted, read_budget, read_handles,
    read_handles_for,
};
use crate::events::unix_now;
use crate::session::Manager;
use crate::{NetworkSession, WalletId};

/// Every user-added token's app.sqlite key starts with this; the rest is
/// the token id in base58, the value the unix seconds it was added.
pub(crate) const ADDED_PREFIX: &str = "tokens.added.";

/// The most tokens a user may add to one wallet.
pub(crate) const MAX_ADDED_TOKENS: usize = 50;

/// The most transfers a history returns.
pub(crate) const MAX_TOKEN_TRANSFERS: usize = 50;

/// Where a token on the watch list comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenSource {
    /// This build's shortlist for the network; it cannot be removed.
    Default,
    /// Added by the user.
    Added,
}

/// A token on the watch list, as its contract configures it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenInfo {
    pub token_id: String,
    pub contract_id: String,
    pub position: u16,
    /// The English singular name (the contract's default form without one).
    pub name: String,
    pub plural_name: String,
    pub decimals: u8,
    pub keeps_transfer_history: bool,
    pub has_shielded_pool: bool,
    pub transferable: bool,
    pub source: TokenSource,
}

/// Why a token on the watch list could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenUnreadable {
    /// Platform proved it has no such token, or no configuration at the
    /// token's contract position (`invalid_argument`).
    NotFound,
    /// The answer did not verify: a proof failed, or the proved contract
    /// and position do not derive the token's id (`proof_invalid`).
    Unverified,
}

/// A token on the watch list with an identity's balance of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenBalance {
    pub token_id: String,
    pub source: TokenSource,
    /// The token as its contract configures it; `None` when it is
    /// unreadable (`unreadable` says why). The row stays, so the user can
    /// still remove a token they added.
    pub token: Option<TokenInfo>,
    /// Why `token` is `None`; `None` when the token was read.
    pub unreadable: Option<TokenUnreadable>,
    /// In the token's smallest unit: `None` when the token is unreadable
    /// or Platform gave no proved answer for it.
    pub balance: Option<u64>,
    pub shielded_balance: Option<u64>,
    pub shielded_reserved: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenDirection {
    Received,
    Sent,
}

/// One transfer of a token to or from the identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenTransfer {
    /// The token-history document's id.
    pub id: String,
    pub direction: TokenDirection,
    /// The other identity: the recipient of a send, the sender of a receipt.
    pub counterparty: String,
    /// In the token's smallest unit.
    pub amount: u64,
    pub created_at_ms: Option<u64>,
    pub public_note: Option<String>,
}

/// An identity's transfers of one token, newest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenHistory {
    pub token: TokenInfo,
    /// Whether Platform keeps this token's transfer history; without it
    /// `transfers` is empty.
    pub kept: bool,
    pub transfers: Vec<TokenTransfer>,
}

/// The most token configurations read at once.
const RESOLVE_AT_ONCE: usize = 8;

// Each round of token reads has `bounded_read::READ_BUDGET`: an add is one
// round, a history two (the check, then the transfers), a list's balances
// one to read the list, then one per `RESOLVE_AT_ONCE` tokens and one for
// the balances.

/// The token adds checking now, so [`DashPay::cancel_add_token`] drops an
/// add before it writes.
#[derive(Default)]
pub(crate) struct TokenAdds {
    checking: Mutex<Checking>,
    /// Tests: holds the next add's write once it is claimed.
    #[cfg(test)]
    pub(crate) hold_write: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// Tests: holds the next token removal under the wallet's Shielded lock.
    #[cfg(test)]
    pub(crate) hold_remove: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// Tests: holds the next add once its write is noted, the wallet
    /// lifecycle still held.
    #[cfg(test)]
    pub(crate) hold_wrote: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// Tests: the reads' Platform, the network's while `None`.
    #[cfg(test)]
    pub(crate) net: Mutex<Option<Arc<super::tokens_tests::FakeNet>>>,
}

#[derive(Default)]
struct Checking {
    last_ticket: u64,
    adds: HashMap<u64, Checked>,
    /// The add that last wrote each wallet's token row, and whether that
    /// write created the row.
    last_write: HashMap<(WalletId, Identifier), (u64, bool)>,
}

struct Checked {
    wallet: WalletId,
    token: Identifier,
    /// The add's own id, the host's: a cancel names it.
    add: String,
    cancel: ReadCancel,
    /// Its check passed and it holds the wallet lifecycle to write.
    writing: bool,
}

impl TokenAdds {
    pub(super) fn begin(
        &self,
        wallet: WalletId,
        token: Identifier,
        add: String,
        cancel: ReadCancel,
    ) -> Adding<'_> {
        let mut checking = guard(&self.checking);
        checking.last_ticket += 1;
        let ticket = checking.last_ticket;
        checking.adds.insert(
            ticket,
            Checked {
                wallet,
                token,
                add,
                cancel,
                writing: false,
            },
        );
        Adding { adds: self, ticket }
    }

    /// Whether the add may write: it was not cancelled. From here a cancel
    /// deletes the row if this add's write creates it.
    pub(super) fn claim_write(&self, ticket: u64) -> bool {
        (guard(&self.checking).adds.get_mut(&ticket))
            .map(|add| add.writing = true)
            .is_some()
    }

    /// The add `ticket` wrote `token`'s row of `wallet`; `created` when the
    /// row was not there before. A row another add wrote since is no longer
    /// that add's to delete.
    pub(super) fn wrote(&self, ticket: u64, wallet: WalletId, token: Identifier, created: bool) {
        (guard(&self.checking).last_write).insert((wallet, token), (ticket, created));
    }

    /// Whether the add is still wanted: not cancelled.
    pub(super) fn live(&self, ticket: u64) -> bool {
        guard(&self.checking).adds.contains_key(&ticket)
    }

    /// Tests: the adds in flight.
    #[cfg(test)]
    pub(super) fn in_flight(&self) -> usize {
        guard(&self.checking).adds.len()
    }

    /// Drops the add `add` of `token` to `wallet` if still in flight, and no
    /// other add; the add's ticket if it was writing.
    pub(super) fn cancel(&self, wallet: WalletId, token: Identifier, add: &str) -> Option<u64> {
        let mut writing = None;
        guard(&self.checking).adds.retain(|ticket, a| {
            let keep = (a.wallet, a.token, a.add.as_str()) != (wallet, token, add);
            if !keep {
                a.cancel.cancel();
                writing = writing.or(a.writing.then_some(*ticket));
            }
            keep
        });
        writing
    }

    /// Whether a cancelled add `ticket` that was writing is the one whose
    /// write created `token`'s row of `wallet`, with no write since; that
    /// row is then the cancel's to delete. Asked under the wallet
    /// lifecycle, after the add's write.
    pub(super) fn created_last(&self, ticket: u64, wallet: WalletId, token: Identifier) -> bool {
        let mut checking = guard(&self.checking);
        let ours = checking.last_write.get(&(wallet, token)) == Some(&(ticket, true));
        if ours {
            checking.last_write.remove(&(wallet, token));
        }
        ours
    }
}

/// One add on [`TokenAdds`], until it ends.
pub(super) struct Adding<'a> {
    adds: &'a TokenAdds,
    pub(super) ticket: u64,
}

impl Drop for Adding<'_> {
    fn drop(&mut self) {
        guard(&self.adds.checking).adds.remove(&self.ticket);
    }
}

/// What [`DashPay::write_added`] did.
#[derive(Debug, PartialEq, Eq)]
enum Write {
    Done,
    /// A new row past [`MAX_ADDED_TOKENS`].
    Full,
    /// The add it writes for was cancelled.
    Dropped,
}

/// This build's shortlist of tokens for `network`, as base58 token ids.
/// Token ids differ per network: each has its own list, and devnets and
/// regtest have none.
pub(crate) fn default_tokens(network: Network) -> &'static [&'static str] {
    match network {
        Network::Mainnet => &[],
        Network::Testnet => &[],
        _ => &[],
    }
}

/// An add's id, the host's own: at most 64 characters, not blank.
fn parse_add(add: String) -> Result<String, PlatformError> {
    if add.trim().is_empty() || add.len() > 64 {
        return Err(PlatformError::InvalidArgument {
            detail: "an add needs its id, at most 64 characters".into(),
        });
    }
    Ok(add)
}

fn parse_token(token: &str) -> Result<Identifier, PlatformError> {
    Identifier::from_string(token.trim(), Encoding::Base58).map_err(|_| {
        PlatformError::InvalidArgument {
            detail: "token is not a base58 identifier".into(),
        }
    })
}

/// The refusal of a token past [`MAX_ADDED_TOKENS`]; the add sheet knows
/// it by "at most" in its text (`tokens_tests.rs` pins it).
pub(crate) fn cap_refused() -> PlatformError {
    PlatformError::InvalidArgument {
        detail: format!("at most {MAX_ADDED_TOKENS} tokens may be added"),
    }
}

fn no_token() -> PlatformError {
    PlatformError::InvalidArgument {
        detail: "Platform has no token with this id".into(),
    }
}

/// The watch list: `defaults` in their order, then `added` (stored rows,
/// `(key, value)`) by the time they were added; a row that does not parse,
/// or that repeats a token, is skipped.
pub(crate) fn watch_list(
    defaults: &[&str],
    added: &[(String, String)],
) -> Vec<(Identifier, TokenSource)> {
    let mut out: Vec<(Identifier, TokenSource)> = Vec::new();
    let mut push = |id: Identifier, source| {
        if !out.iter().any(|(seen, _)| *seen == id) {
            out.push((id, source));
        }
    };
    for token in defaults {
        if let Ok(id) = parse_token(token) {
            push(id, TokenSource::Default);
        }
    }
    let mut rows: Vec<(u64, Identifier)> = added
        .iter()
        .filter_map(|(key, value)| {
            let id = parse_token(key.strip_prefix(ADDED_PREFIX)?).ok()?;
            Some((value.parse().unwrap_or(u64::MAX), id))
        })
        .collect();
    rows.sort();
    for (_, id) in rows {
        push(id, TokenSource::Added);
    }
    out
}

/// `token` as Platform proves it: its contract and position, which must
/// derive the token's id, and its configuration there.
pub(crate) async fn resolve(
    net: &impl TokenNet,
    token: Identifier,
    source: TokenSource,
) -> Result<TokenInfo, PlatformError> {
    let (contract, position) = net.contract_info(token).await?.ok_or_else(no_token)?;
    if Identifier::new(calculate_token_id(contract.as_bytes(), position)) != token {
        return Err(PlatformError::ProofInvalid);
    }
    let TokenConfig {
        singular,
        plural,
        decimals,
        keeps_transfer_history,
        has_shielded_pool,
        transferable,
    } = net
        .token_config(contract, position)
        .await?
        .ok_or_else(no_token)?;
    Ok(TokenInfo {
        token_id: b58(&token),
        contract_id: b58(&contract),
        position,
        name: singular,
        plural_name: plural,
        decimals,
        keeps_transfer_history,
        has_shielded_pool,
        transferable,
        source,
    })
}

/// [`resolve`]'s answer for one row of a list: a token Platform refuses
/// is an unreadable row (`invalid_argument`: none with this id, or no
/// configuration at its position; `proof_invalid`: an answer that did not
/// verify, or a contract and position that do not derive it), any other
/// failure fails the read.
fn readable(
    resolved: Result<TokenInfo, PlatformError>,
) -> Result<Result<TokenInfo, TokenUnreadable>, PlatformError> {
    match resolved {
        Ok(info) => Ok(Ok(info)),
        Err(PlatformError::InvalidArgument { .. }) => Ok(Err(TokenUnreadable::NotFound)),
        Err(PlatformError::ProofInvalid) => Ok(Err(TokenUnreadable::Unverified)),
        Err(e) => Err(e),
    }
}

/// `identity`'s balance of each token on `list`, in the list's order;
/// balances are asked for the readable tokens only.
pub(crate) async fn balances(
    net: &impl TokenNet,
    identity: Option<Identifier>,
    list: &[(Identifier, TokenSource)],
) -> Result<Vec<TokenBalance>, PlatformError> {
    if list.is_empty() {
        return Ok(Vec::new());
    }
    let infos: Vec<Result<TokenInfo, TokenUnreadable>> = stream::iter(list.iter().copied())
        .map(|(token, source)| async move { readable(resolve(net, token, source).await) })
        .buffered(RESOLVE_AT_ONCE)
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .collect::<Result<_, _>>()?;
    let ids: Vec<Identifier> = (list.iter().zip(&infos))
        .filter(|(_, info)| info.is_ok())
        .map(|((token, _), _)| *token)
        .collect();
    let found = match identity {
        Some(id) if !ids.is_empty() => net.balances(id, ids).await?,
        _ => BTreeMap::new(),
    };
    Ok(list
        .iter()
        .zip(infos)
        .map(|((token, source), info)| TokenBalance {
            token_id: b58(token),
            source: *source,
            balance: info
                .as_ref()
                .ok()
                .and_then(|_| found.get(token))
                .map(|b| b.unwrap_or(0)),
            shielded_balance: None,
            shielded_reserved: 0,
            unreadable: info.as_ref().err().copied(),
            token: info.ok(),
        })
        .collect())
}

/// `identity`'s transfers of `token`, both ways, newest first, at most
/// [`MAX_TOKEN_TRANSFERS`]; a transfer to itself is one row, sent.
pub(crate) async fn history(
    net: &impl TokenNet,
    identity: Identifier,
    token: Identifier,
    source: TokenSource,
) -> Result<TokenHistory, PlatformError> {
    let info = resolve(net, token, source).await?;
    if !info.keeps_transfer_history {
        return Ok(TokenHistory {
            token: info,
            kept: false,
            transfers: Vec::new(),
        });
    }
    let limit = MAX_TOKEN_TRANSFERS as u32;
    let mut raw = net.transfers(token, identity, false, limit).await?;
    raw.extend(net.transfers(token, identity, true, limit).await?);
    let mut seen = std::collections::BTreeSet::new();
    let mut rows: Vec<RawTransfer> = raw
        .into_iter()
        .filter(|t| (t.sender == identity || t.recipient == identity) && seen.insert(t.document))
        .collect();
    rows.sort_by_key(|t| std::cmp::Reverse((t.created_at_ms, t.document)));
    rows.truncate(MAX_TOKEN_TRANSFERS);
    let transfers = rows
        .into_iter()
        .map(|t| {
            let sent = t.sender == identity;
            TokenTransfer {
                id: b58(&t.document),
                direction: if sent {
                    TokenDirection::Sent
                } else {
                    TokenDirection::Received
                },
                counterparty: b58(if sent { &t.recipient } else { &t.sender }),
                amount: t.amount,
                created_at_ms: t.created_at_ms,
                public_note: t.public_note,
            }
        })
        .collect();
    Ok(TokenHistory {
        token: info,
        kept: true,
        transfers,
    })
}

fn listed_source(
    list: &[(Identifier, TokenSource)],
    token: Identifier,
) -> Result<TokenSource, PlatformError> {
    list.iter()
        .find(|(t, _)| *t == token)
        .map(|(_, source)| *source)
        .ok_or_else(|| PlatformError::InvalidArgument {
            detail: "the token is not on this wallet's list".into(),
        })
}

pub(super) async fn transfer_plan(
    net: &impl TokenNet,
    list: &[(Identifier, TokenSource)],
    token: Identifier,
    sender: Identifier,
    amount: u64,
) -> Result<TokenInfo, PlatformError> {
    let info = resolve(net, token, listed_source(list, token)?).await?;
    let balances = net.balances(sender, vec![token]).await?;
    let available = balances
        .get(&token)
        .ok_or(PlatformError::ProofInvalid)?
        .unwrap_or(0);
    if amount == 0 || amount > available {
        return Err(PlatformError::InvalidArgument {
            detail: "amount must be positive and within the token balance".into(),
        });
    }
    Ok(info)
}

pub(super) fn transfer_receipt(
    result: &TransferResult,
    token: Identifier,
    sender: Identifier,
    recipient: Identifier,
    amount: u64,
) -> Option<String> {
    // A balance snapshot alone cannot prove this payment executed.
    let TransferResult::HistoricalDocument(document) = result else {
        return None;
    };
    let transfer = transfer_of(document)?;
    (transfer.sender == sender
        && transfer.recipient == recipient
        && transfer.amount == amount
        && document.properties().get_identifier("tokenId").ok()? == token)
        .then(|| b58(&transfer.document))
}

pub(super) fn scanned(pool: &platform_wallet::wallet::shielded::ShieldedTokenPoolBalance) -> bool {
    pool.last_error.is_none()
        && pool.scanned_note_count.is_some()
        && pool.scanned_note_count == pool.pool_note_count
}

pub(super) fn with_pools(
    mut rows: Vec<TokenBalance>,
    pools: Vec<platform_wallet::wallet::shielded::ShieldedTokenPoolBalance>,
) -> Vec<TokenBalance> {
    for pool in pools {
        if pool.account_index != dw_vault::SHIELDED_ACCOUNT {
            continue;
        }
        let id = b58(&pool.watch.token_id);
        if let Some(row) = rows
            .iter_mut()
            .find(|r| r.token_id == id && r.token.as_ref().is_some_and(|t| t.has_shielded_pool))
        {
            row.shielded_reserved = pool.reserved_balance;
            if scanned(&pool) {
                row.shielded_balance = Some(pool.balance);
            }
        }
    }
    rows
}

impl DashPay {
    /// The wallet's watched tokens, including its Shielded account without an identity.
    /// `identity`, when given, must be one of the wallet's (`identity.not_found`).
    /// The list is read first, within [`READ_BUDGET`](crate::bounded_read::READ_BUDGET);
    /// the tokens and balances then within that for each `RESOLVE_AT_ONCE` tokens and
    /// once more, else `platform.timeout`. Each read's quorum waits share one
    /// deadline, [`INTERACTIVE_QUORUM_WAIT`](super::trust::INTERACTIVE_QUORUM_WAIT)
    /// per round counted from that read's start. A close ends the read of the
    /// tokens and balances (`network_not_open`), not the pool's.
    pub async fn token_balances(
        &self,
        identity: Option<String>,
    ) -> Result<Vec<TokenBalance>, PlatformError> {
        let id = identity.as_deref().map(parse_identity).transpose()?;
        let wallet_id = self.wallet_id;
        let list = self
            .token_read(1, move |session, _, _| async move {
                token_list(&session, wallet_id).await
            })
            .await?;
        let rounds = list.len().div_ceil(RESOLVE_AT_ONCE) + 1;
        let rows = self
            .token_read(rounds, move |session, manager, wallet| async move {
                let read = async {
                    if let Some(id) = id {
                        wallet_identity(&wallet, id).await?;
                    }
                    #[cfg(test)]
                    if let Some(net) = test_net(&session) {
                        return balances(&*net, id, &list).await;
                    }
                    balances(&SdkTokens(manager.sdk_arc()), id, &list).await
                };
                session.unless_closed(read).await?
            })
            .await?;
        let watches = rows
            .iter()
            .filter_map(|r| r.token.as_ref())
            .filter(|t| t.has_shielded_pool)
            .map(|t| {
                Ok((
                    parse_token(&t.token_id)?,
                    parse_token(&t.contract_id)?,
                    t.position,
                ))
            })
            .collect::<Result<Vec<_>, PlatformError>>()?;
        if watches.is_empty() {
            return Ok(rows);
        }
        // Not aborted: the pool's first call may bind the Shielded accounts,
        // which must run to its end. Past the budget the rows come without
        // their Shielded balances.
        let read = pool::on_pool(&self.session, wallet_id, move |session, lib| async move {
            let lock = pool::wallet_lock(&session, wallet_id);
            let _locked = lock.lock().await;
            let listed = token_list(&session, wallet_id).await?;
            lib.token_pools(
                watches
                    .into_iter()
                    .filter(|(id, _, _)| listed.iter().any(|(t, _)| t == id)),
            )
            .await
        });
        let pools =
            bounded_unaborted::<_, ShieldedError, _>(read_budget(&self.session), read).await;
        Ok(with_pools(rows, pools.unwrap_or_default()))
    }

    /// `identity`'s transfers of `token`, newest first. The token must be
    /// on the watch list (`invalid_argument`).
    pub async fn token_history(
        &self,
        identity: String,
        token: String,
    ) -> Result<TokenHistory, PlatformError> {
        let id = parse_identity(&identity)?;
        let token = parse_token(&token)?;
        let wallet_id = self.wallet_id;
        self.token_read(2, move |session, manager, wallet| async move {
            wallet_identity(&wallet, id).await?;
            let list = token_list(&session, wallet_id).await?;
            let source = listed_source(&list, token)?;
            #[cfg(test)]
            if let Some(net) = test_net(&session) {
                return history(&*net, id, token, source).await;
            }
            history(&SdkTokens(manager.sdk_arc()), id, token, source).await
        })
        .await
    }

    /// Adds `token` to the wallet's list once Platform proves it exists;
    /// the token as its contract configures it. A token already on the list
    /// is returned as it is; past [`MAX_ADDED_TOKENS`] `invalid_argument`.
    /// Platform's answer is waited for up to [`READ_BUDGET`](crate::bounded_read::READ_BUDGET)
    /// (`platform.timeout`); a [`Self::cancel_add_token`] meanwhile drops
    /// the add (`platform.cancelled`). Either way it adds nothing.
    pub async fn add_token(&self, token: String, add: String) -> Result<TokenInfo, PlatformError> {
        let token = parse_token(&token)?;
        let add = parse_add(add)?;
        let wallet_id = self.wallet_id;
        let (cancel, start) = read_handles();
        let adds = &self.session.platform.token_adds;
        let adding = adds.begin(wallet_id, token, add, cancel.clone());
        let (info, listed) = self
            .abortable_read(1, (cancel, start), move |session, manager, _| async move {
                #[cfg(test)]
                if let Some(net) = test_net(&session) {
                    return check_add(&session, wallet_id, &*net, token).await;
                }
                check_add(&session, wallet_id, &SdkTokens(manager.sdk_arc()), token).await
            })
            .await?;
        if listed != Some(TokenSource::Default) {
            match (self.write_added(token, Some(unix_now().to_string()), Some(adding.ticket)))
                .await?
            {
                Write::Done => {}
                Write::Full => return Err(cap_refused()),
                Write::Dropped => return Err(PlatformError::Cancelled),
            }
        }
        // An add the user left is never answered as a success.
        if !adds.live(adding.ticket) {
            return Err(PlatformError::Cancelled);
        }
        Ok(info)
    }

    /// Drops the [`Self::add_token`] `add` of `token` if still in flight:
    /// the user left it. It adds nothing (`platform.cancelled`); a row its
    /// write created as this came is deleted once written, unless another
    /// add wrote it or found it listed since. Other adds, of this token too, go on. Without
    /// such an add, a no-op.
    pub async fn cancel_add_token(&self, token: String, add: String) -> Result<(), PlatformError> {
        let token = parse_token(&token)?;
        let add = parse_add(add)?;
        if let Some(ticket) = (self.session.platform.token_adds).cancel(self.wallet_id, token, &add)
        {
            self.delete_created(token, ticket).await?;
        }
        Ok(())
    }

    /// Removes a token the user added; a shortlisted token cannot be
    /// removed (`invalid_argument`), one not on the list is a no-op.
    pub async fn remove_token(&self, token: String) -> Result<(), PlatformError> {
        let token = parse_token(&token)?;
        let network = self.session.vault.network();
        if watch_list(default_tokens(network), &[])
            .iter()
            .any(|(t, _)| *t == token)
        {
            return Err(PlatformError::InvalidArgument {
                detail: "a default token cannot be removed".into(),
            });
        }
        let wallet = self.wallet_id;
        let key = format!("{ADDED_PREFIX}{}", b58(&token));
        // The wallet lifecycle, then the wallet's Shielded lock: the order
        // Remove Wallet and Close Wallet take them in. Under both the pool
        // forgets the token and its row goes, so no balance read watches the
        // pool again in between. A Shielded call of the wallet (a send
        // proving) is waited for without the lifecycle, which every wallet's
        // imports, removals and backups need.
        let removed = pool::on_pool(&self.session, wallet, move |session, lib| async move {
            let lock = pool::wallet_lock(&session, wallet);
            let (_lifecycle, _locked) = loop {
                let lifecycle = session.wallet_lifecycle.hold().await;
                if let Ok(locked) = lock.try_lock() {
                    break (lifecycle, locked);
                }
                drop(lifecycle);
                drop(lock.lock().await);
            };
            #[cfg(test)]
            crate::coins::pause_at(&session.platform.token_adds.hold_remove).await;
            session
                .require_wallet(&wallet)
                .map_err(PlatformError::from)?;
            if let Err(e) = lib.forget_token_pool(token).await {
                return Ok(Err(e));
            }
            let scope = wallet.to_string();
            session
                .appdb_op(move |db| db.set_setting_durable(&scope, &key, None))
                .await
                .map_err(PlatformError::from)?;
            Ok(Ok(()))
        })
        .await;
        match removed {
            Ok(Ok(())) => Ok(()),
            // Only the pool's own refusal (a spend still holds the token's
            // notes) stops the removal.
            Ok(Err(e)) => Err(match e {
                ShieldedError::Platform(p) => p,
                _ => PlatformError::Unavailable,
            }),
            // A Shielded store that cannot open keeps the token's watch and
            // notes as they are, so nothing is forgotten.
            Err(_) => self.write_added(token, None, None).await.map(drop),
        }
    }

    /// [`Self::abortable_read`] for a read nothing else aborts.
    pub(super) async fn token_read<T, F, Fut>(
        &self,
        rounds: usize,
        body: F,
    ) -> Result<T, PlatformError>
    where
        T: Send + 'static,
        F: FnOnce(Arc<NetworkSession>, Arc<Manager>, Arc<PlatformWallet>) -> Fut + Send + 'static,
        Fut: Future<Output = Result<T, PlatformError>> + Send + 'static,
    {
        self.abortable_read(rounds, read_handles_for(rounds as u32), body)
            .await
    }

    /// [`Self::on_wallet`] within [`READ_BUDGET`](crate::bounded_read::READ_BUDGET) for each of `rounds`
    /// ([`bounded`]).
    async fn abortable_read<T, F, Fut>(
        &self,
        rounds: usize,
        (cancel, start): (ReadCancel, ReadStart),
        body: F,
    ) -> Result<T, PlatformError>
    where
        T: Send + 'static,
        F: FnOnce(Arc<NetworkSession>, Arc<Manager>, Arc<PlatformWallet>) -> Fut + Send + 'static,
        Fut: Future<Output = Result<T, PlatformError>> + Send + 'static,
    {
        let read = self.on_wallet(move |session, manager, wallet| {
            abortable(start, body(session, manager, wallet))
        });
        bounded(read_budget(&self.session) * rounds as u32, &cancel, read).await
    }

    async fn token_payment(
        &self,
        token: &str,
        amount: u64,
    ) -> Result<pool::TokenPayment, PlatformError> {
        let token = parse_token(token)?;
        let wallet = self.wallet_id;
        self.token_read(1, move |session, manager, _| async move {
            let list = token_list(&session, wallet).await?;
            let source = listed_source(&list, token)?;
            let info = resolve(&SdkTokens(manager.sdk_arc()), token, source).await?;
            if amount == 0 || !info.has_shielded_pool || !info.transferable {
                return Err(PlatformError::InvalidArgument {
                    detail: "expected a positive amount of a transferable shielded token".into(),
                });
            }
            Ok(pool::TokenPayment {
                token,
                contract: parse_token(&info.contract_id)?,
                position: info.position,
                amount,
            })
        })
        .await
    }

    pub async fn shielded_token_quote(
        &self,
        token: String,
        amount: u64,
        recipient: String,
    ) -> Result<super::ShieldedSpendQuote, ShieldedError> {
        let payment = self.token_payment(&token, amount).await?;
        // Not aborted: the pool call may bind the Shielded accounts first.
        let wallet = self.wallet_id;
        let quote = pool::on_pool_notes(&self.session, wallet, move |session, lib| async move {
            pool::token_quote(&session, wallet, &lib, &payment, &recipient).await
        });
        bounded_unaborted(read_budget(&self.session), quote).await
    }

    pub async fn shielded_token_transfer(
        &self,
        token: String,
        amount: u64,
        recipient: String,
        grant: String,
    ) -> Result<(), ShieldedError> {
        let wallet = self.wallet_id;
        self.session.refuse_platform_funds(wallet)?;
        let payment = self.token_payment(&token, amount).await?;
        pool::on_pool_signing_keyset(&self.session, wallet, move |session, lib| async move {
            pool::send_token(&session, wallet, &lib, payment, &recipient, &grant).await
        })
        .await
    }

    /// The proved transfer document id, or `None` when execution is uncertain.
    pub async fn token_transfer(
        &self,
        identity: String,
        token: String,
        amount: u64,
        recipient: String,
        note: Option<String>,
        grant: String,
    ) -> Result<Option<String>, PlatformError> {
        let sender = parse_identity(&identity)?;
        let recipient = parse_identity(recipient.trim())?;
        let token = parse_token(&token)?;
        if sender == recipient || !(1..=MAX_DISTRIBUTION_PARAM).contains(&amount) {
            return Err(PlatformError::InvalidArgument {
                detail: "a token transfer needs a different recipient and an amount within Platform's limits".into(),
            });
        }
        if note
            .as_ref()
            .is_some_and(|n| n.len() > dpp::tokens::MAX_TOKEN_NOTE_LEN)
        {
            return Err(PlatformError::InvalidArgument {
                detail: "public token note too long".into(),
            });
        }
        let wallet_id = self.wallet_id;
        self.session.refuse_platform_funds(wallet_id)?;
        self.on_wallet(move |session, manager, wallet| async move {
            let _refresh = session.after_spend(wallet_id, sender);
            let locks = identity_locks(wallet_id, sender);
            let _write = locks.write.lock().await;
            let (index, _) = super::withdrawal::own(&wallet, sender).await?;
            // The lease asks again; here, before Platform is read.
            session.require_asked(&grant)?;
            check_credit_cap(
                &session,
                wallet_id,
                &NameAuthority::Grant(grant.clone()),
                DOCUMENT_10K_CREDITS,
            )
            .await?;
            let net = SdkTokens(manager.sdk_arc());
            let list = token_list(&session, wallet_id).await?;
            let info = transfer_plan(&net, &list, token, sender, amount).await?;
            if !info.transferable {
                return Err(PlatformError::InvalidArgument {
                    detail: "this token is not transferable".into(),
                });
            }
            if note.is_some() && !info.keeps_transfer_history {
                return Err(PlatformError::InvalidArgument {
                    detail: "this token does not keep transfer notes".into(),
                });
            }
            let contract = parse_token(&info.contract_id)?;
            Identity::fetch(&net.0, recipient)
                .await?
                .ok_or(IdentityError::NotFound)?;
            let available = IdentityBalance::fetch(&net.0, sender)
                .await?
                .ok_or(IdentityError::NotFound)?;
            if available < DOCUMENT_10K_CREDITS {
                return Err(PlatformError::InsufficientCredits {
                    needed: DOCUMENT_10K_CREDITS,
                    available,
                });
            }
            let lease = session
                .begin_asked_lease(wallet_id, FlowKind::TokenTransfer, grant)
                .await?;
            let permit = write_permit(&lease, "token_transfer", DOCUMENT_10K_CREDITS)?;
            let signer = permit.identity_signer(&[index])?;
            let result = leased(
                &lease,
                wallet.identity().token_transfer_with_external_signer(
                    sender,
                    contract,
                    info.position,
                    recipient,
                    amount,
                    note,
                    &signer,
                ),
            )
            .await;
            drop(signer);
            let outcome = permit.finish(result.is_ok());
            match result {
                Ok(written) => Ok(transfer_receipt(
                    &written.value,
                    token,
                    sender,
                    recipient,
                    amount,
                )),
                Err(_) if outcome == FlowOutcome::MaybeSent => Ok(None),
                Err(e) => Err(e.into()),
            }
        })
        .await
    }

    /// Writes (`Some`) or deletes one user-added row of this wallet on
    /// the engine runtime, under the session and the wallet lifecycle, so
    /// a dropped call cannot land a write after the wallet is removed. A
    /// new row past [`MAX_ADDED_TOKENS`] is not written, nor one for an add
    /// (`ticket`) cancelled meanwhile. An add's write is noted with whether
    /// it created the row, before the lifecycle is let go: a cancel after
    /// the claim takes the lifecycle after it ([`Self::delete_created`]).
    /// An add keeps a row already there, noted as its own but not created,
    /// so another add's cancel leaves the row this add answers with.
    async fn write_added(
        &self,
        token: Identifier,
        value: Option<String>,
        ticket: Option<u64>,
    ) -> Result<Write, PlatformError> {
        let session = Arc::clone(&self.session);
        let wallet = self.wallet_id;
        let key = format!("{ADDED_PREFIX}{}", b58(&token));
        let written = self
            .session
            .on_runtime(async move {
                let _op = session.enter().await?;
                let _lifecycle = session.wallet_lifecycle.hold().await;
                session.require_wallet(&wallet)?;
                let adds = &session.platform.token_adds;
                if ticket.is_some_and(|t| !adds.claim_write(t)) {
                    return Ok(Write::Dropped);
                }
                #[cfg(test)]
                {
                    let held = guard(&adds.hold_write).take();
                    if let Some(pause) = held {
                        pause.mark_reached();
                        pause.release.notified().await;
                    }
                }
                let scope = wallet.to_string();
                let (written, created) = session
                    .appdb_op(move |db| {
                        let rows = db.settings_with_prefix(&scope, ADDED_PREFIX)?;
                        let there = rows.iter().any(|(k, _)| *k == key);
                        if ticket.is_some() && there {
                            return Ok((Write::Done, false));
                        }
                        if value.is_some() && !there && rows.len() >= MAX_ADDED_TOKENS {
                            return Ok((Write::Full, false));
                        }
                        db.set_setting_durable(&scope, &key, value.as_deref())?;
                        Ok((Write::Done, !there))
                    })
                    .await?;
                if let Some(ticket) = ticket
                    && written == Write::Done
                {
                    adds.wrote(ticket, wallet, token, created);
                    #[cfg(test)]
                    {
                        let held = guard(&adds.hold_wrote).take();
                        if let Some(pause) = held {
                            pause.mark_reached();
                            pause.release.notified().await;
                        }
                    }
                }
                Ok(written)
            })
            .await?;
        Ok(written)
    }

    /// Deletes `token`'s row for the cancelled add `ticket` if that add's
    /// write created it and no add wrote it since; under the wallet
    /// lifecycle, so after the add's own write.
    async fn delete_created(&self, token: Identifier, ticket: u64) -> Result<(), PlatformError> {
        let session = Arc::clone(&self.session);
        let wallet = self.wallet_id;
        let key = format!("{ADDED_PREFIX}{}", b58(&token));
        self.session
            .on_runtime(async move {
                let _op = session.enter().await?;
                let _lifecycle = session.wallet_lifecycle.hold().await;
                session.require_wallet(&wallet)?;
                if !(session.platform.token_adds).created_last(ticket, wallet, token) {
                    return Ok(());
                }
                let scope = wallet.to_string();
                session
                    .appdb_op(move |db| db.set_setting_durable(&scope, &key, None))
                    .await
            })
            .await?;
        Ok(())
    }
}

/// [`DashPay::add_token`]'s check: whether the token is listed already,
/// the cap, and the token as Platform proves it.
async fn check_add(
    session: &NetworkSession,
    wallet_id: WalletId,
    net: &impl TokenNet,
    token: Identifier,
) -> Result<(TokenInfo, Option<TokenSource>), PlatformError> {
    let list = token_list(session, wallet_id).await?;
    let listed = list.iter().find(|(t, _)| *t == token).map(|(_, s)| *s);
    let added = (list.iter())
        .filter(|(_, s)| *s == TokenSource::Added)
        .count();
    if listed.is_none() && added >= MAX_ADDED_TOKENS {
        return Err(cap_refused());
    }
    let source = listed.unwrap_or(TokenSource::Added);
    let info = resolve(net, token, source).await?;
    Ok((info, listed))
}

#[cfg(test)]
fn test_net(session: &NetworkSession) -> Option<Arc<super::tokens_tests::FakeNet>> {
    guard(&session.platform.token_adds.net).clone()
}

/// The wallet's watch list as stored: the network's shortlist, then the
/// user's tokens.
async fn token_list(
    session: &NetworkSession,
    wallet_id: WalletId,
) -> Result<Vec<(Identifier, TokenSource)>, PlatformError> {
    let scope = wallet_id.to_string();
    let added = session
        .appdb_op(move |db| db.settings_with_prefix(&scope, ADDED_PREFIX))
        .await?;
    Ok(watch_list(default_tokens(session.vault.network()), &added))
}

/// `id` as one of `wallet`'s identities, watched ones included.
async fn wallet_identity(
    wallet: &platform_wallet::PlatformWallet,
    id: Identifier,
) -> Result<(), PlatformError> {
    let state = crate::wallet_read::info_of(wallet).await?;
    (state.identity_manager.managed_identity(&id))
        .filter(|m| m.wallet_id == Some(wallet.wallet_id()))
        .map(drop)
        .ok_or(PlatformError::Identity(IdentityError::NotFound))
}
