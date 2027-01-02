//! The nonces of an identity that are known to be used (#994), kept over a restart as
//! Platform itself keeps them: the newest one, and which of the 24 below it are not
//! known to be used. Merged from what Platform proved after the wallet's own writes,
//! they say which answers are from before: one that shows a nonce open that is known
//! to be used. So nothing is signed at a used nonce, and what an earlier write did is
//! not taken for the next one's effect.
//!
//! One value per identity in the wallet's local settings. No backup holds it, a
//! restore from one keeps it, and it goes with the wallet. It never falls but with a
//! test network that was started over, as the rows of [`super::unconfirmed`] do. Where
//! it can't be read, only an answer of a block well after that was noticed stands in
//! for it: what was kept was used before.

use dpp::dashcore::Network;
use dpp::identity::identity_nonce::{
    IDENTITY_NONCE_VALUE_FILTER, IDENTITY_NONCE_VALUE_FILTER_MAX_BYTES,
};
use dpp::platform_value::string_encoding::Encoding;
use dpp::prelude::Identifier;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::errors::PlatformError;
use super::unconfirmed::{self, is_old};
use super::withdrawal::{READ_BACK_TRIES, Signed, shows_used};
use crate::events::unix_now;
use crate::{NetworkSession, WalletId};

const PREFIX: &str = dw_appdb::USED_NONCE_PREFIX;

/// The version of [`StoredNonces`].
const USED_NONCE_VERSION: u8 = 1;

/// How far this device's clock and Platform's are taken to be apart at most.
const CLOCK_SECS: u64 = 5 * 60;

/// The used nonces as Platform's nonce state says them ([`newest`], [`below`]), when
/// that was known, in unix seconds, and the checksum of both for the [`Place`] they are
/// stored at: a damaged value, or one of another wallet, identity or network, doesn't
/// read.
#[derive(Serialize, Deserialize)]
struct StoredNonces {
    v: u8,
    state: u64,
    at: u64,
    sum: String,
}

/// Where the used nonces of an identity are stored: the scope says the wallet and the key
/// the identity.
struct Place {
    network: Network,
    scope: String,
    key: String,
}

impl Place {
    fn new(session: &NetworkSession, wallet: &str, id: Identifier) -> Self {
        Self {
            network: session.vault.network(),
            scope: dw_appdb::local_scope(wallet),
            key: format!("{PREFIX}{}", id.to_string(Encoding::Base58)),
        }
    }

    fn sum(&self, state: u64, at: u64) -> String {
        let Self {
            network,
            scope,
            key,
        } = self;
        let text = format!("{USED_NONCE_VERSION}\n{network}\n{scope}\n{key}\n{state}\n{at}");
        hex::encode(&Sha256::digest(text)[..8])
    }

    /// The value that says `state`, known at `at`.
    fn value(&self, state: u64, at: u64) -> String {
        let (v, sum) = (USED_NONCE_VERSION, self.sum(state, at));
        serde_json::json!(StoredNonces { v, state, at, sum }).to_string()
    }

    fn read(&self, value: &str) -> Option<StoredNonces> {
        let kept: StoredNonces = serde_json::from_str(value).ok()?;
        let (newest, open) = (newest(kept.state), below(kept.state));
        // None is below the first.
        let possible = newest > 0 && open & !below(only(newest)) == 0;
        let whole = kept.v == USED_NONCE_VERSION && kept.sum == self.sum(kept.state, kept.at);
        (whole && possible).then_some(kept)
    }
}

/// How often a value that changed between its read and its write is read again.
pub(super) const WRITE_TRIES: usize = 8;

const NEWEST_BITS: u32 = IDENTITY_NONCE_VALUE_FILTER_MAX_BYTES as u32;
const ALL_BELOW: u64 = u64::MAX >> NEWEST_BITS;

/// The newest nonce of `state`; 0: none.
pub(super) fn newest(state: u64) -> u64 {
    state & IDENTITY_NONCE_VALUE_FILTER
}

/// The nonces below the newest that are not used: bit `i` is the one `i + 1` below it.
fn below(state: u64) -> u64 {
    state >> NEWEST_BITS
}

/// The state of an identity of which only `nonce` is known to be used.
pub(super) fn only(nonce: u64) -> u64 {
    let open = match nonce.saturating_sub(1) {
        n if n < u64::from(64 - NEWEST_BITS) => (1 << n) - 1,
        _ => ALL_BELOW,
    };
    nonce | open << NEWEST_BITS
}

/// The state in which a nonce is used that is so in `a` or in `b`.
pub(super) fn merged(a: u64, b: u64) -> u64 {
    let (a, b) = if newest(a) < newest(b) {
        (b, a)
    } else {
        (a, b)
    };
    let ahead = newest(a) - newest(b);
    let open = if ahead == 0 {
        below(b)
    } else if ahead > u64::from(64 - NEWEST_BITS) {
        ALL_BELOW
    } else {
        below(b) << ahead | ((1 << (ahead - 1)) - 1)
    };
    newest(a) | (below(a) & open) << NEWEST_BITS
}

/// Whether `state`, `id`'s nonce state as Platform just proved it, is from before what
/// is known: it shows a nonce open that is known to be used. `platform.unavailable`
/// while what is kept can't be read and no answer stands in for it yet.
pub(super) async fn is_behind(
    session: &NetworkSession,
    wallet: WalletId,
    id: Identifier,
    state: u64,
) -> Result<bool, PlatformError> {
    let nonces = &session.withdrawal_nonces;
    if !nonces.is_loaded(wallet, id) {
        let own = Place::new(session, &wallet.to_string(), id);
        let (scope, key) = (own.scope.clone(), own.key.clone());
        let (value, others) = session
            .appdb_op(move |db| Ok((there(db, &scope, &key)?, db.local_settings_of_key(&key)?)))
            .await
            .map_err(unconfirmed::storage)?;
        // What another wallet of this app knows of the same identity.
        for (other, value) in &others {
            if let Some(kept) = Place::new(session, other, id).read(value) {
                nonces.learn(id, kept.state, kept.at);
            }
        }
        match value.map(|v| v.as_deref().and_then(|v| own.read(v))) {
            None => {}
            Some(Some(kept)) => nonces.learn(id, kept.state, kept.at),
            Some(None) => {
                // A slow clock is no earlier than a block that Platform has proved by
                // then.
                let (state, at) = state_now(session, id).await?;
                let since = nonces.unread_since(wallet, id, unix_now().max(at));
                if at < since.saturating_add(CLOCK_SECS) {
                    return Err(PlatformError::Unavailable);
                }
                nonces.learn(id, state, unix_now());
                write(session, wallet, id, None, true).await?;
            }
        }
        nonces.loaded(wallet, id);
    }
    let Some((known, at)) = nonces.known(id) else {
        return Ok(false);
    };
    let behind = merged(known, state) != state;
    if behind && session.vault.network() != Network::Mainnet && is_old(at) {
        // No answer about the network it was of is this old.
        let Place { scope, key, .. } = Place::new(session, &wallet.to_string(), id);
        session
            .appdb_op(move |db| db.set_setting_durable(&scope, &key, None))
            .await
            .map_err(unconfirmed::storage)?;
        nonces.drop_known(id);
        return Ok(false);
    }
    let (kept, shown) = (newest(known), newest(state));
    if kept > shown + u64::from(64 - NEWEST_BITS) {
        // Further than any one write goes past what Platform shows: an old answer, or a
        // fault of ours.
        tracing::error!("nonce {kept} is known to be used, and Platform shows {shown}");
    }
    Ok(behind)
}

/// Keeps what `state`, `id`'s nonce state as Platform proved it after a write, shows.
pub(super) async fn learn(session: &NetworkSession, wallet: WalletId, id: Identifier, state: u64) {
    session.withdrawal_nonces.learn(id, state, unix_now());
    if let Err(e) = write(session, wallet, id, None, false).await {
        tracing::warn!("the used nonces are not kept: {}", e.code());
    }
}

/// `wallet`'s writes at `id`'s `nonce` are decided, and it is used, as `state` shows or
/// the document of one of them, or too far behind to be used any more, which `state`
/// says in its own way: keeps that, and with `done` deletes what is stored of
/// them, both or neither. Where neither, the row is read, and decided, once more after
/// a restart.
pub(super) async fn used(
    session: &NetworkSession,
    wallet: WalletId,
    id: Identifier,
    (nonce, state): (u64, u64),
    done: bool,
) {
    let nonces = &session.withdrawal_nonces;
    // At the end of the window Platform goes on showing it open: no answer may be
    // taken for an older one for that.
    let shown = match shows_used(state, nonce, id) {
        true => state,
        false => merged(state, only(nonce)),
    };
    nonces.learn(id, shown, unix_now());
    let row = done.then_some((nonce, None));
    if let Err(e) = write(session, wallet, id, row, false).await {
        tracing::warn!("the used nonces are not kept: {}", e.code());
    }
    nonces.settle(wallet, id, nonce);
}

/// A write of `id` at `nonce` that DashPay Sign sent for another app is confirmed:
/// keeps that the nonce is used once Platform shows it.
pub(super) async fn confirmed(
    session: &NetworkSession,
    wallet: WalletId,
    id: Identifier,
    nonce: u64,
) {
    for _ in 0..READ_BACK_TRIES {
        match state_now(session, id).await {
            Ok((state, _)) if shows_used(state, nonce, id) => {
                return learn(session, wallet, id, state).await;
            }
            Ok(_) => {}
            Err(e) => {
                return tracing::info!("reading a confirmed request's nonce: {}", e.code());
            }
        }
    }
}

/// `id`'s nonce state on Platform, and the time, in unix seconds, of the block it is
/// proved at.
#[cfg(not(test))]
async fn state_now(session: &NetworkSession, id: Identifier) -> Result<(u64, u64), PlatformError> {
    use dash_sdk::platform::Fetch;
    use dash_sdk::query_types::IdentityNonceFetcher;
    let sdk = session.manager()?.sdk_arc();
    let (state, at) = IdentityNonceFetcher::fetch_with_metadata(&sdk, id, None).await?;
    let state = state.map_or(0, |IdentityNonceFetcher(n)| n);
    Ok((state, at.time_ms / 1000))
}

#[cfg(test)]
async fn state_now(session: &NetworkSession, id: Identifier) -> Result<(u64, u64), PlatformError> {
    let mut answers = session.withdrawal_nonces.answers.lock().unwrap();
    let of_id = answers.entry(id).or_default();
    let next = if of_id.len() > 1 {
        of_id.pop_front()
    } else {
        of_id.front().copied()
    };
    next.ok_or(PlatformError::Unavailable)
}

/// What is kept of `id`, if it can be read.
#[cfg(test)]
pub(super) fn kept(session: &NetworkSession, wallet: WalletId, id: Identifier) -> Option<u64> {
    let own = Place::new(session, &wallet.to_string(), id);
    let value = session.live().unwrap().appdb.setting(&own.scope, &own.key);
    own.read(&value.unwrap()?).map(|s| s.state)
}

/// What `wallet` would store of `id`.
#[cfg(test)]
pub(super) fn value(
    session: &NetworkSession,
    wallet: &str,
    id: Identifier,
    (state, at): (u64, u64),
) -> String {
    Place::new(session, wallet, id).value(state, at)
}

/// Writes what is known of `id`, with what is there already, and deletes the row at the
/// nonce in `row`: one that ends with its write, where it names one. Over a value that
/// can't be read only with `over`.
pub(super) async fn write(
    session: &NetworkSession,
    wallet: WalletId,
    id: Identifier,
    row: Option<(u64, Option<Signed>)>,
    over: bool,
) -> Result<(), PlatformError> {
    let known = session.withdrawal_nonces.known(id);
    let own = Place::new(session, &wallet.to_string(), id);
    let row = row.map(|(nonce, signed)| (nonce, signed, unconfirmed::key(id, nonce)));
    let written = session
        .appdb_op(move |db| {
            let (scope, key) = (&own.scope, &own.key);
            for _ in 0..WRITE_TRIES {
                let old = there(db, scope, key)?;
                let was = match old.as_ref().map(|v| v.as_deref().and_then(|v| own.read(v))) {
                    None => Some(0),
                    Some(Some(kept)) => Some(kept.state),
                    Some(None) => over.then_some(0),
                };
                let value = was.zip(known).and_then(|(was, (known, at))| {
                    let state = merged(was, known);
                    (state != was).then(|| own.value(state, at))
                });
                let (mut guards, mut writes) = (Vec::new(), Vec::new());
                if let Some(value) = &value {
                    if !matches!(old, Some(None)) {
                        guards.push((
                            scope.as_str(),
                            key.as_str(),
                            old.as_ref().and_then(|v| v.as_deref()),
                        ));
                    }
                    writes.push((scope.as_str(), key.as_str(), Some(value.as_str())));
                }
                let stored = match &row {
                    Some((_, _, row)) => db.setting(scope, row)?,
                    None => None,
                };
                if let Some((nonce, signed, row)) = &row
                    && signed.is_none_or(|s| unconfirmed::ends_with(*nonce, stored.as_deref(), s))
                {
                    guards.push((scope.as_str(), row.as_str(), stored.as_deref()));
                    writes.push((scope.as_str(), row.as_str(), None));
                }
                if db.set_scoped_settings_guarded_durable(&guards, &writes)? {
                    return Ok(true);
                }
            }
            Ok(false)
        })
        .await
        .map_err(unconfirmed::storage)?;
    match written {
        true => Ok(()),
        false => Err(unconfirmed::storage("the used nonces change all the time")),
    }
}

/// What is stored at `key`, `None` inside for what is no text.
fn there(
    db: &dw_appdb::AppDb,
    scope: &str,
    key: &str,
) -> Result<Option<Option<String>>, dw_appdb::AppDbError> {
    let found = db.settings_with_prefix_lossy(scope, key)?;
    Ok((found.into_iter().find(|(k, _)| k == key)).map(|(_, v)| v))
}

#[cfg(test)]
#[path = "used_nonce_tests.rs"]
mod tests;
