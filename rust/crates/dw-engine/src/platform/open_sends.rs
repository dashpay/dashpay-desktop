//! Payments from the Shielded balance that may still go through, before a new
//! payment to the same person, whichever balance pays that one.
//!
//! Such a payment is open while the dispatch journal has not settled it and one
//! of the notes it spends reads unspent, as `shielded_spend_pending` reads it:
//! Platform's proof that it went out flags its notes at once, a finished pass
//! settles the others. Whom it paid is in three records of `app.sqlite`, by its
//! activity id: its Activity row (the address), and for a username whom Send
//! named ([`pool::kept_payee_of`]). None of this reads the store of notes,
//! which a scan keeps to itself.
//!
//! One whose records don't say whom it paid may have been to anyone: the user
//! is warned of it. It is known by its activity id, written as a txid is.
//!
//! A few no pass can settle, so their warning would never end ([`note_stuck`]).
//! It ends once a new payment went past it; nothing else of them changes.
//!
//! A payment that is being sent is in no record before its proof is made: a
//! new one to the same person waits for it ([`after_sends`]).

use std::collections::HashSet;
use std::sync::PoisonError;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use dashcore::{Address, ScriptBuf, Txid};
use dpp::address_funds::OrchardAddress;
use dpp::balances::credits::CREDITS_PER_DUFF;
use dpp::platform_value::string_encoding::Encoding;
use dw_appdb::dispatch::{ArtifactKind, ArtifactStatus};
use platform_wallet::wallet::shielded::{NetworkShieldedCoordinator, ShieldedActivityKind as Kind};
use tokio::time::Instant;

use super::abandoned_payment::{self, To};
use super::attribution::Payees;
use super::errors::{PlatformError, ShieldedError};
use super::shielded_kept;
use super::shielded_pool::{self as pool, KeptPayee};
use super::withdrawal::expected_duffs;
use crate::{EngineError, NetworkSession, WalletId};

/// How far behind a node that answers a pass may be.
const LAGS_BEHIND: Duration = Duration::from_secs(24 * 60 * 60);

/// A payment from the Shielded balance to the recipient of a new one, or to
/// one its records don't name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct OpenSend {
    pub(super) id: Txid,
    /// Its records say that it was to them.
    pub(super) sure: bool,
    /// What it pays; `None` where they don't say.
    pub(super) duffs: Option<u64>,
    /// Which of the asked Dash addresses it pays.
    pub(super) to: Option<Address>,
    /// Its warning ends once a new payment went past it.
    pub(super) ends: bool,
}

/// The id that stands for the open payments whose records can't be read: the user
/// is warned once, whatever they are.
const UNREAD: [u8; 32] = [0; 32];

impl OpenSend {
    pub(super) fn is_unread(&self) -> bool {
        self.id == Txid::from_byte_array(UNREAD)
    }
}

/// What the records say an open payment paid.
enum Paid {
    Nothing,
    Shielded(Option<OrchardAddress>, KeptPayee),
    Dash(Option<ScriptBuf>),
}

/// The open payments of the wallet's Shielded balance to `to`, or that may have
/// been, oldest first.
pub(super) async fn to_them(
    session: &NetworkSession,
    wallet: WalletId,
    to: &To,
) -> Result<Vec<OpenSend>, EngineError> {
    if to.addresses.is_empty() && to.identity.is_none() && to.shielded.is_none() {
        return Ok(Vec::new());
    }
    let mut open = match open(session, wallet).await {
        Ok(open) if open.is_empty() => return Ok(Vec::new()),
        Ok(open) => open,
        // Without its secret a wallet has no Shielded balance to pay from.
        Err(_) if !session.vault().has_wallet_secret(&wallet.0) => return Ok(Vec::new()),
        // A payment to a known person needs the journal, as any to a Shielded
        // address does.
        Err(error) if to.identity.is_none() && to.shielded.is_none() => {
            tracing::warn!(%wallet, %error, "the open payments could not be read");
            return Ok(vec![OpenSend {
                id: Txid::from_byte_array(UNREAD),
                sure: false,
                duffs: None,
                to: None,
                ends: false,
            }]);
        }
        Err(error) => return Err(error),
    };
    open.sort_by_key(|o| (o.at, o.id));
    let vault = session.vault().clone();
    let read = session.appdb_op(move |db| {
        (open.into_iter())
            .map(|Open { id, kind, .. }| {
                let (row, unread) = shielded_kept::recorded(db, &vault, wallet, id)?;
                let payee = pool::kept_payee_of(db, &vault, wallet, id)?;
                let past = abandoned_payment::is_past(db, wallet, Txid::from_byte_array(id))?;
                let unread = unread || matches!(payee, KeptPayee::Unread);
                Ok((id, kind, row, payee, past, unread))
            })
            .collect::<Result<Vec<_>, dw_appdb::AppDbError>>()
    });
    let read = read.await?;
    let stuck = stuck(session).clone();
    let mut found = Vec::new();
    for (id, kind, row, payee, past, unread) in read {
        if past {
            continue;
        }
        let named = matches!(payee, KeptPayee::Named(_));
        let lost = matches!(payee, KeptPayee::Lost);
        let counterparty = row.as_ref().and_then(|row| row.counterparty.as_deref());
        let paid = match (kind, row.as_ref().map(|row| &row.kind)) {
            (Some(ArtifactKind::Withdraw), _) | (None, Some(Kind::Withdrawal)) => Paid::Dash(
                counterparty.and_then(|raw| shielded_kept::address_script(&hex::encode(raw))),
            ),
            (
                Some(ArtifactKind::Transfer) | None,
                None | Some(Kind::Sent | Kind::ShieldedSpend),
            ) => {
                let raw = counterparty.and_then(|raw| raw.try_into().ok());
                Paid::Shielded(
                    raw.and_then(|raw| OrchardAddress::from_raw_bytes(raw).ok()),
                    payee,
                )
            }
            // The wallet's own, or a payment of tokens.
            _ => Paid::Nothing,
        };
        let Some((sure, address)) = theirs(session, wallet, to, &paid, kind.is_none()).await?
        else {
            continue;
        };
        let duffs = row.as_ref().and_then(|row| match &paid {
            // Core's fee may come out of it; not said where that isn't known.
            Paid::Dash(_) => expected_duffs(row.amount, session.known_rules()?).ok(),
            _ => Some(row.amount / CREDITS_PER_DUFF),
        });
        found.push(OpenSend {
            id: Txid::from_byte_array(id),
            sure,
            duffs: duffs.filter(|duffs| *duffs != 0),
            to: address,
            // Not one whose records name somebody who still has to be warned.
            ends: !unread
                && stuck.contains(&(wallet, id))
                && match sure {
                    true => !lost,
                    false => !named && counterparty.is_none(),
                },
        });
    }
    Ok(found)
}

/// A payment that is still open.
struct Open {
    /// Its activity id.
    id: [u8; 32],
    /// `None` where only its mark was kept.
    st_hash: Option<[u8; 32]>,
    anchor: Option<[u8; 32]>,
    kind: Option<ArtifactKind>,
    at: u64,
    /// The journal says that its outcome is unknown for good.
    unknown: bool,
}

/// The payments whose record the library lost, once the user `confirmed` that
/// one may still go through (`pool::confirm_unrecorded`): they are not asked
/// about those twice. Not one that was surely `to` the person: that says more.
pub(super) async fn confirmed(
    session: &NetworkSession,
    wallet: WalletId,
    to: &To,
    confirmed: bool,
) -> Result<Vec<Txid>, PlatformError> {
    if !confirmed {
        return Ok(Vec::new());
    }
    let marks = session.leases.unrecorded_spends(wallet).await;
    let marks = marks.map_err(|detail| PlatformError::Storage { detail })?;
    let marked: HashSet<_> = (marks.into_iter())
        .map(|mark| Txid::from_byte_array(mark.activity))
        .collect();
    let open = to_them(session, wallet, to).await?;
    Ok((open.into_iter())
        .filter(|open| !open.sure && marked.contains(&open.id))
        .map(|open| open.id)
        .collect())
}

/// Every open payment of the wallet's Shielded balance.
async fn open(session: &NetworkSession, wallet: WalletId) -> Result<Vec<Open>, EngineError> {
    let unread = EngineError::Storage;
    let artifacts = (session.leases.unarchived_shielded_artifacts(wallet).await).map_err(unread)?;
    let marks = (session.leases.unrecorded_spends(wallet).await).map_err(unread)?;
    let unspent = |notes: &[([u8; 32], bool)]| notes.iter().any(|(_, spent)| !spent);
    // One imported from 0.1 without its notes may still be held for them.
    let mut held = Vec::new();
    if artifacts
        .iter()
        .any(|a| a.status.holds() && a.selected.is_empty())
    {
        let drained = (session.leases).shielded_drained_release_candidates().await;
        held = drained.map_err(EngineError::Storage)?;
    }
    let is_held = |hash: Option<[u8; 32]>| {
        held.iter()
            .any(|c| !c.flagged && c.wallet == wallet.0 && Some(c.st_hash) == hash)
    };
    let marked = (marks.iter())
        .filter(|mark| !artifacts.iter().any(|a| a.activity == mark.activity))
        .filter(|mark| unspent(&mark.nullifiers))
        .map(|mark| Open {
            id: mark.activity,
            st_hash: None,
            anchor: None,
            kind: None,
            at: mark.at,
            unknown: false,
        });
    Ok((artifacts.iter())
        .filter(|a| a.status.holds())
        .filter(|a| unspent(&a.selected) || a.selected.is_empty() && is_held(a.st_hash))
        .map(|a| Open {
            id: a.activity,
            st_hash: (a.st_hash)
                .filter(|_| a.status != ArtifactStatus::Unresolved { unrecorded: true }),
            anchor: a.anchor,
            kind: a.kind,
            at: a.at,
            unknown: pool::freed_unknown(a),
        })
        .chain(marked)
        .collect())
}

/// Whether what was `paid` went to `to`: surely, or only as far as nothing says
/// otherwise; and to which of the asked Dash addresses. `None`: to somebody
/// else. `unknown`: not even its kind is known.
async fn theirs(
    session: &NetworkSession,
    wallet: WalletId,
    to: &To,
    paid: &Paid,
    unknown: bool,
) -> Result<Option<(bool, Option<Address>)>, EngineError> {
    let (maybe, no) = (Ok(Some((false, None))), Ok(None));
    match paid {
        Paid::Nothing => no,
        Paid::Shielded(address, payee) => {
            let named = match payee {
                KeptPayee::Named(payee) => to.identity.as_ref().map(|id| *id == payee.identity),
                _ => None,
            };
            if named == Some(true) || (address.is_some() && *address == to.shielded) {
                return Ok(Some((true, None)));
            }
            // A Dash address alone is no username's and no Shielded one's.
            let asked = to.identity.is_some() || to.shielded.is_some();
            match (address, payee) {
                (None, KeptPayee::None) if asked || unknown => maybe,
                (None, KeptPayee::Lost | KeptPayee::Unread) if asked => maybe,
                (None, KeptPayee::Named(_)) if to.identity.is_none() && asked => maybe,
                (Some(_), KeptPayee::Lost | KeptPayee::Unread) if to.identity.is_some() => maybe,
                _ => no,
            }
        }
        Paid::Dash(None) => maybe,
        Paid::Dash(Some(script)) => {
            let manager = session.manager()?;
            let wm = manager.wallet_manager_arc();
            let wm = wm.read().await;
            let Some(info) = wm.get_wallet_info(&wallet.0) else {
                return no;
            };
            let paid = Address::from_script(script, session.network.core_network()).ok();
            if (paid.as_ref())
                .is_some_and(|a| crate::coins::wallet_funds_address(&info.core_wallet, a))
            {
                return no;
            }
            let asked = to.addresses.iter().find(|a| a.script_pubkey() == *script);
            let contact = || {
                let paid = Payees::of(info, &wallet).sent_to(script);
                paid.is_some_and(|id| Some(id.to_string(Encoding::Base58)) == to.identity)
            };
            Ok((asked.is_some() || to.identity.is_some() && contact())
                .then(|| (true, asked.cloned())))
        }
    }
}

fn stuck(session: &NetworkSession) -> std::sync::MutexGuard<'_, HashSet<(WalletId, [u8; 32])>> {
    (session.platform.stuck_sends.lock()).unwrap_or_else(PoisonError::into_inner)
}

/// After a pass that scanned `wallet`: notes the open payments that a later one
/// is not expected to settle either. `forgot`: whether Platform has an anchor
/// no more.
pub(super) async fn note_stuck(
    session: &NetworkSession,
    coordinator: &NetworkShieldedCoordinator,
    wallet: WalletId,
    forgot: impl Fn([u8; 32]) -> bool,
) {
    // What was found before stands where the records can't be read now.
    let unread = |error: &dyn std::fmt::Display| {
        tracing::warn!(%wallet, %error, "which open payments stay open could not be read");
    };
    let open = match open(session, wallet).await {
        Ok(open) => open,
        Err(error) => return unread(&error),
    };
    let mut stays = HashSet::new();
    if !open.is_empty() {
        let kept = (session.leases).shielded_drained_release_candidates().await;
        let kept = match kept {
            Ok(kept) => kept,
            Err(error) => return unread(&error),
        };
        let undecided = |hash| {
            (kept.iter()).any(|c| {
                (c.wallet, c.st_hash) == (wallet.0, hash) && (c.flagged || c.anchor.is_none())
            })
        };
        let Some(lost) = pool::undated_orphans(session, coordinator, wallet).await else {
            return unread(&"what the library still has");
        };
        // A node that answers may be behind, and not know of a new one yet.
        let old = crate::events::unix_now().saturating_sub(LAGS_BEHIND.as_secs());
        let stuck = |o: &Open| match o.st_hash {
            None => true,
            Some(hash) => {
                o.unknown
                    || undecided(hash)
                    || lost.contains(&o.id) && o.at < old && o.anchor.is_some_and(&forgot)
            }
        };
        stays.extend(open.iter().filter(|o| stuck(o)).map(|o| (wallet, o.id)));
    }
    let mut all = stuck(session);
    all.retain(|(of, _)| *of != wallet);
    all.extend(stays);
}

/// Says that the wallet sends from its Shielded balance to `to`, until this is
/// dropped.
pub(crate) struct Sends<'a>(&'a NetworkSession, WalletId, u64);

impl<'a> Sends<'a> {
    pub(crate) fn to(session: &'a NetworkSession, wallet: WalletId, to: To) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let mut all = (session.platform.sends.lock()).unwrap_or_else(PoisonError::into_inner);
        all.push((wallet, id, to));
        Self(session, wallet, id)
    }
}

impl Drop for Sends<'_> {
    fn drop(&mut self) {
        let mut all = (self.0.platform.sends.lock()).unwrap_or_else(PoisonError::into_inner);
        all.retain(|(wallet, id, _)| (*wallet, *id) != (self.1, self.2));
    }
}

/// Waits until no payment from the Shielded balance to `to` is being sent, no
/// longer than a look takes. Not for a caller that holds the wallet's shielded
/// lock, which such a payment needs.
pub(crate) async fn after_sends(
    session: &NetworkSession,
    wallet: WalletId,
    to: &To,
) -> Result<(), ShieldedError> {
    let being_sent = || {
        let all = (session.platform.sends.lock()).unwrap_or_else(PoisonError::into_inner);
        (all.iter()).any(|(of, _, sent)| *of == wallet && sent.meets(to))
    };
    let until = Instant::now() + super::earlier_payment::look_limit(session);
    while being_sent() {
        if Instant::now() >= until {
            let txid = String::new();
            return Err(ShieldedError::EarlierUnchecked { txid });
        }
        #[cfg(test)]
        crate::coins::pause_at(&session.hub.pause_after_sends).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Ok(())
}
