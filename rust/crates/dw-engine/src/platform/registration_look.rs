//! The look for an identity the wallet does not know, before a registration
//! pays for another.
//!
//! The same phrase can be in use in another app. A registration made there
//! while this app runs reaches this wallet as an asset lock paying one of its
//! registration keys, and nothing here looks for identities again before the
//! next bring-up. A restore can hold such a lock too, of an identity its
//! discovery did not reach.
//!
//! A lock names the identity it creates, so Platform is asked for that one
//! ([`RegistrationLib::find_identity`], a proved read that needs no key):
//!
//! - one exists: the seed's identities are searched again
//!   ([`RegistrationLib::search_identities`]), and one found that the wallet
//!   did not know is the answer. The registration is refused, with nothing
//!   paid.
//! - Platform did not answer, or the search could not run: nothing is paid
//!   either.
//! - one exists that the search does not reach: the registration stops once,
//!   with nothing paid, so the user knows a new one costs again. Asked for
//!   again in this session, it goes on.
//! - none exists: the registration goes on.
//!
//! An identity can also leave no lock here: another app got it by an
//! invitation, or paid for it on Platform. So before a wallet's first identity
//! is paid for, the seed's identities are searched for as a bring-up does,
//! whatever its locks say ([`search_before_first`]). The search starts with
//! the quote the registration screen asks for ([`begin_search`]), so that a
//! start rarely waits for it, and its answer serves for [`SEARCH_LASTS`].
//!
//! The other way an identity turns up is a bring-up that finds it while a
//! registration waits. One started in a wallet that had none stops then too
//! ([`overtaken`]). One found before the start, with the user already past the
//! screen that would have shown it, stops the start once ([`known_elsewhere`]).
//!
//! When it goes on, the locks Platform used are no possible lock of a step
//! that lost its marker, so the funding gate passes over them ([`cleared`]).

use std::collections::HashSet;
use std::sync::Arc;

use dashcore::OutPoint;
use dw_appdb::AppDb;

use super::errors::{PlatformError, RegistrationError};
use super::registration::RegistrationWait;
use super::registration_flow::{LockStatus, RegistrationLib};
use super::registration_ledger::Ledger;
use super::restored_locks;
use crate::{NetworkSession, WalletId};

/// How many empty identity indexes in a row end a search: a bring-up's, and
/// one for an identity that Platform says exists.
pub(super) const NEAR_GAP: u32 = 5;
pub(super) const FAR_GAP: u32 = 20;

/// How long a search that found nothing serves, in seconds: a second try, not
/// a screen come back to after the app was away.
const SEARCH_LASTS: u64 = 10 * 60;

/// The mark of a registration started in a wallet with no identity, in the
/// wallet's local scope of `app.sqlite`, by draft. Drafts are never reused.
const FIRST_PREFIX: &str = "registration.first.";

/// The keys, by identity, of when a search first missed one that another
/// device registered with notes this wallet chose (Unix seconds), and how many
/// have. Platform proved that it exists, and it leaves no lock a look could go
/// by. In the wallet's own scope, which a backup carries: a restored wallet must
/// not pay for another either.
const MISSED_PREFIX: &str = "dp_registration_elsewhere_missing/";

/// What the look came to, short of an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Look {
    /// A registration may pay.
    Clear,
    /// An identity of the seed that the wallet did not know is stored now.
    Found,
    /// One exists that the wallet cannot find; said once a session.
    OutOfReach,
    /// One another device registered with this wallet's notes ([`missed`])
    /// exists, and the wallet still cannot find it: nothing pays for another.
    Elsewhere,
}

/// Keeps, durably, that a search missed `identity`, which Platform proved
/// another device registered with notes `wallet` chose; since when, and how
/// many searches have.
pub(super) async fn missed(
    session: &NetworkSession,
    wallet: WalletId,
    identity: &str,
    now: u64,
) -> Result<(u64, u32), PlatformError> {
    let scope = wallet.to_string();
    let key = format!("{MISSED_PREFIX}{identity}");
    (session.appdb_op(move |db| {
        let (since, searches) = (db.setting(&scope, &key)?)
            .and_then(|text| {
                let (since, searches) = text.split_once(' ')?;
                Some((since.parse().ok()?, searches.parse::<u32>().ok()?))
            })
            .unwrap_or((now, 0));
        let searches = searches.saturating_add(1);
        db.set_setting_durable(&scope, &key, Some(&format!("{since} {searches}")))?;
        Ok((since, searches))
    }))
    .await
    .map_err(PlatformError::from)
}

/// Searches again for the identities [`missed`] that the wallet still does not
/// hold.
async fn look_elsewhere<L: RegistrationLib>(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &L,
) -> Result<Look, PlatformError> {
    let scope = wallet.to_string();
    let missed = (session.appdb_op(move |db| db.settings_with_prefix(&scope, MISSED_PREFIX)))
        .await
        .map_err(PlatformError::from)?;
    let missing = async || {
        let held = lib.identities().await?;
        let mut missed = (missed.iter()).filter_map(|(key, _)| key.strip_prefix(MISSED_PREFIX));
        Ok::<_, PlatformError>(missed.any(|id| !held.iter().any(|(_, held)| held == id)))
    };
    if !missing().await? {
        return Ok(Look::Clear);
    }
    // As in [`search_once`].
    if lib.claim_hold() == Some(RegistrationWait::Sync) {
        return Err(PlatformError::ContextUnavailable);
    }
    let searched = lib.search_identities(FAR_GAP).await;
    if !missing().await? {
        return Ok(Look::Found);
    }
    searched?;
    tracing::info!(wallet_id = %wallet, "an identity another device registered with this wallet's notes is still not found");
    Ok(Look::Elsewhere)
}

/// Looks for an identity the wallet does not know. Reads Platform only for a
/// registration lock no row and no step of this install accounts for, and that
/// no look of this session passed, and for an identity [`missed`].
pub(super) async fn unknown_identity<L: RegistrationLib>(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: &L,
) -> Result<Look, PlatformError> {
    match look_elsewhere(session, wallet, lib).await? {
        Look::Clear => {}
        look => return Ok(look),
    }
    let ledger = Ledger::load(session, wallet, lib).await?;
    let checks = &session.platform.identity_checks;
    let passed = checks.cleared(wallet);
    let locks: Vec<_> = (ledger.unaccounted())
        .filter(|l| !passed.contains(&l.outpoint))
        .collect();
    let mut made = Vec::new();
    for lock in &locks {
        if lib.find_identity(lock.outpoint).await?.is_some() {
            made.push(lock.outpoint);
        }
    }
    if !made.is_empty() {
        let searched = lib.search_identities(FAR_GAP).await;
        // First: a search that failed later on has stored what it found, and
        // the next look would take that for an identity already known.
        let known = ledger.identities();
        if (lib.identities().await?.iter()).any(|id| !known.contains(id)) {
            tracing::info!(wallet_id = %wallet, "an identity made elsewhere from this phrase was found before a registration");
            return Ok(Look::Found);
        }
        searched?;
        checks.note_search(wallet);
        if checks.tell(wallet, made.iter().copied()) {
            tracing::info!(wallet_id = %wallet, "an identity made from this phrase is out of the search's reach");
            return Ok(Look::OutOfReach);
        }
        // An identity's lock is used, whether or not that was read here.
        for at in &made {
            restored_locks::record_used(session, wallet, *at).await;
        }
    }
    let used = (locks.iter())
        .filter(|l| l.status == LockStatus::Consumed)
        .map(|l| l.outpoint);
    if checks.clear(wallet, used.chain(made)) {
        session.leases.refresh_funding(wallet).await;
    }
    match ledger.identities().is_empty() {
        true => search_before_first(session, wallet, lib).await,
        false => Ok(Look::Clear),
    }
}

/// Searches for the identities of a wallet that had none, unless a search
/// found none lately; waits for one that runs.
async fn search_before_first<L: RegistrationLib>(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: &L,
) -> Result<Look, PlatformError> {
    let checks = &session.platform.identity_checks;
    let searching = checks.searching(wallet);
    let _one = searching.lock().await;
    search_once(session, wallet, lib).await
}

/// [`search_before_first`] for the one that holds the search's lock.
async fn search_once<L: RegistrationLib>(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: &L,
) -> Result<Look, PlatformError> {
    let checks = &session.platform.identity_checks;
    if !lib.identities().await?.is_empty() {
        return Ok(Look::Found);
    }
    if checks.searched_within(wallet, SEARCH_LASTS) {
        return Ok(Look::Clear);
    }
    // Before masternode sync no answer verifies, and the search would only run
    // out of time. A registration waits for that sync, then looks again.
    if lib.claim_hold() == Some(RegistrationWait::Sync) {
        return Err(PlatformError::ContextUnavailable);
    }
    let searched = lib.search_identities(NEAR_GAP).await;
    if !lib.identities().await?.is_empty() {
        tracing::info!(wallet_id = %wallet, "an identity made elsewhere was found before the wallet's first registration");
        return Ok(Look::Found);
    }
    searched?;
    checks.note_search(wallet);
    Ok(Look::Clear)
}

/// Starts [`search_before_first`] in the background for a wallet with no
/// identity: its registration screen asked what one costs. What it cannot
/// answer the start asks again. A screen asks often, so nothing is started
/// while a search runs: a start would wait for each in turn.
pub(super) fn begin_search<L: RegistrationLib + 'static>(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: Arc<L>,
) {
    let held = Arc::clone(session);
    let task = async move {
        let searching = held.platform.identity_checks.searching(wallet);
        let Ok(_one) = searching.try_lock() else {
            return;
        };
        if !matches!(lib.identities().await, Ok(known) if known.is_empty()) {
            return;
        }
        if let Err(e) = search_once(&held, wallet, &*lib).await {
            tracing::debug!(wallet_id = %wallet, error = %e, "the search before a registration did not finish");
        }
    };
    session.platform.contacts.spawn(&session.rt, task);
}

/// Whether the wallet holds an identity made elsewhere that no start of this
/// session was stopped at yet: a bring-up may have found it after the user
/// chose to register, and only a start asked for again pays for another.
pub(super) fn known_elsewhere(session: &NetworkSession, wallet: WalletId, ledger: &Ledger) -> bool {
    let made = ledger.identities_made_elsewhere().map(str::to_owned);
    (session.platform.identity_checks).tell_of(wallet, made)
}

/// Remembers that registration `draft` was started in a wallet with no
/// identity. Called in the job that inserts its row.
pub(super) fn started_with_none(
    db: &AppDb,
    wallet: WalletId,
    draft: i64,
) -> Result<(), PlatformError> {
    let scope = dw_appdb::local_scope(&wallet.to_string());
    db.set_setting(&scope, &format!("{FIRST_PREFIX}{draft}"), Some("1"))
        .map_err(super::registration_flow::db_error)
}

/// Whether registration `draft`, not paid for yet, was to make the wallet's
/// first identity, and the wallet has got one since that no registration here
/// made: a bring-up or a search found it.
pub(super) async fn overtaken<L: RegistrationLib>(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: &L,
    draft: i64,
) -> Result<bool, PlatformError> {
    let ledger = Ledger::load(session, wallet, lib).await?;
    if ledger.identities_made_elsewhere().next().is_none() {
        return Ok(false);
    }
    let scope = dw_appdb::local_scope(&wallet.to_string());
    let first = session
        .appdb_op(move |db| db.setting(&scope, &format!("{FIRST_PREFIX}{draft}")))
        .await
        .map_err(PlatformError::from)?;
    Ok(first.is_some())
}

/// The used registration locks of `wallet` a look of this session passed:
/// [`unknown_identity`] found no identity of them the wallet can hold, and the
/// user went on.
pub(super) fn cleared(session: &NetworkSession, wallet: WalletId) -> HashSet<OutPoint> {
    session.platform.identity_checks.cleared(wallet)
}

/// Why a start is refused when the look failed with `e`: what the user can do
/// is unlock the wallet, or try again.
pub(super) fn refusal(e: PlatformError) -> RegistrationError {
    match e {
        PlatformError::SignerUnavailable
        | PlatformError::Cancelled
        | PlatformError::WalletNotFound
        | PlatformError::Storage { .. } => e.into(),
        _ => RegistrationError::IdentityUnchecked,
    }
}
