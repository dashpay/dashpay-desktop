//! The withdrawals and transfers of an identity whose outcome is not known
//! (BL-335): stored before they are sent, so that a restart does not forget
//! them. One row per identity nonce in the wallet's local settings. No backup holds
//! them, a restore from one keeps them, and they go with the wallet. A row has no key
//! and no signature.
//!
//! [`store`] writes a row durably and reads it back before anything is sent. A
//! row that can't be read still says its nonce: it counts as a write whose
//! outcome can't be told. `withdrawal.rs` decides the rows
//! ([`super::withdrawal::nonce_for`]); one decided in this session counts for
//! nothing and goes with the next [`store`] at the latest. One that went through is
//! marked so before its call is answered ([`done`]) and goes once that answer is
//! delivered ([`delivered`]) and its nonce known to be used ([`super::used_nonce`]);
//! until then it says that it was told. One not told and still there after a restart was
//! maybe never seen, and is told once in each start until a later one is stored.

use std::sync::Arc;

use dpp::address_funds::PlatformAddress;
use dpp::platform_value::string_encoding::Encoding;
use dpp::prelude::Identifier;
use serde::{Deserialize, Serialize};

use super::errors::PlatformError;
use super::used_nonce;
use super::withdrawal::{Effect, Signed, name as called};
use crate::events::unix_now;
use crate::{NetworkSession, WalletId};

const PREFIX: &str = dw_appdb::UNCONFIRMED_PREFIX;

/// The version of [`StoredRow`].
const UNCONFIRMED_VERSION: u8 = 1;

/// How long another change of the identity waits for a write to arrive before it
/// takes its nonce.
const WAIT_SECS: u64 = 10 * 60;

/// How old an answer of Platform can be at most.
const PROOF_SECS: u64 = 60 * 60;

/// A write, when it was signed, in unix seconds, whether its own call saw that it went
/// through, and whether that was told while nothing that Platform proved showed its
/// nonce used yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Write {
    pub(super) signed: Signed,
    at: u64,
    done: bool,
    told: bool,
}

/// The writes signed at one nonce of an identity: at most one executes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Row {
    pub(super) nonce: u64,
    pub(super) writes: Vec<Write>,
    /// Something was signed at the nonce that can't be read any more.
    pub(super) unread: bool,
}

impl Row {
    /// Whether one of its writes was signed so lately that it may still arrive. A
    /// time in the future, after a change of the clock, is over.
    pub(super) fn waits(&self) -> bool {
        self.writes.iter().any(|w| waits_since(w.at))
    }

    /// Whether all of it was signed longer ago than any answer of Platform can
    /// be old. Nobody knows when what can't be read was, nor what has a time to come.
    pub(super) fn is_old(&self) -> bool {
        !self.unread && self.writes.iter().all(|w| is_old(w.at))
    }

    /// When the last of it was signed.
    pub(super) fn at(&self) -> u64 {
        self.writes.last().map_or(0, |w| w.at)
    }

    /// Whether the person knows what came of all of it: nothing was signed after what
    /// they were told of.
    pub(super) fn all_told(&self) -> bool {
        !self.unread && self.writes.last().is_some_and(|w| w.told)
    }

    /// The write that went through, if nothing was signed after it.
    pub(super) fn done(&self) -> Option<Signed> {
        let last = self.writes.last().filter(|w| w.done && !self.unread);
        last.map(|w| w.signed)
    }

    pub(super) fn withdrawals_only(&self) -> bool {
        let withdrawal = |w: &Write| matches!(w.signed, Signed::Withdrawal { .. });
        !self.unread && self.writes.iter().all(withdrawal)
    }

    /// The transfer signed at the nonce last, while it may still arrive.
    pub(super) fn waiting_transfer(&self) -> Option<Signed> {
        (self.writes.iter().rev())
            .find(|w| matches!(w.signed, Signed::Transfer { .. }))
            .filter(|w| within(w.at, WAIT_SECS))
            .map(|w| w.signed)
    }
}

/// Whether any answer of Platform is from after `at`, in unix seconds. Not a time to
/// come, after a change of the clock.
pub(super) fn is_old(at: u64) -> bool {
    (unix_now().checked_sub(at)).is_some_and(|ago| ago >= PROOF_SECS)
}

/// Whether another change of the identity still waits for a write signed at `at`.
pub(super) fn waits_since(at: u64) -> bool {
    within(at, WAIT_SECS)
}

fn within(at: u64, secs: u64) -> bool {
    unix_now().checked_sub(at).is_some_and(|ago| ago < secs)
}

/// What a row's value is.
#[derive(Serialize, Deserialize)]
struct StoredRow {
    v: u8,
    unread: bool,
    writes: Vec<StoredWrite>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum StoredWrite {
    Withdrawal {
        document: String,
        credits: u64,
        at: u64,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        done: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        told: bool,
    },
    Transfer {
        transition: String,
        to: String,
        credits: u64,
        to_nonce: u32,
        to_before: u64,
        identity_before: u64,
        at: u64,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        done: bool,
    },
}

impl From<&Write> for StoredWrite {
    fn from(w: &Write) -> Self {
        let (at, done) = (w.at, w.done);
        match w.signed {
            Signed::Withdrawal { document, credits } => Self::Withdrawal {
                document: document.to_string(Encoding::Base58),
                credits,
                at,
                done,
                told: w.told,
            },
            Signed::Transfer { st_hash, effect } => Self::Transfer {
                transition: hex::encode(st_hash),
                to: hex::encode(effect.to.to_bytes()),
                credits: effect.credits,
                to_nonce: effect.to_nonce,
                to_before: effect.to_before,
                identity_before: effect.identity_before,
                at,
                done,
            },
        }
    }
}

impl StoredWrite {
    fn read(self) -> Option<Write> {
        Some(match self {
            Self::Withdrawal {
                document,
                credits,
                at,
                done,
                told,
            } => Write {
                signed: Signed::Withdrawal {
                    document: Identifier::from_string(&document, Encoding::Base58).ok()?,
                    credits,
                },
                at,
                done,
                told,
            },
            Self::Transfer {
                transition,
                to,
                credits,
                to_nonce,
                to_before,
                identity_before,
                at,
                done,
            } => Write {
                signed: Signed::Transfer {
                    st_hash: hex::decode(transition).ok()?.try_into().ok()?,
                    effect: Effect {
                        to: PlatformAddress::from_bytes(&hex::decode(to).ok()?).ok()?,
                        credits,
                        to_nonce,
                        to_before,
                        identity_before,
                    },
                },
                at,
                done,
                told: false,
            },
        })
    }
}

/// The row at `nonce` whose stored value is `value`.
fn read(nonce: u64, value: Option<&str>) -> Row {
    let stored = (value.and_then(|v| serde_json::from_str::<StoredRow>(v).ok()))
        .filter(|s| s.v == UNCONFIRMED_VERSION && (s.unread || !s.writes.is_empty()));
    let unread = stored.as_ref().is_none_or(|s| s.unread);
    let writes: Option<Vec<_>> =
        stored.and_then(|s| s.writes.into_iter().map(StoredWrite::read).collect());
    Row {
        nonce,
        unread: unread || writes.is_none(),
        writes: writes.unwrap_or_default(),
    }
}

/// The key of the row at `nonce`.
pub(super) fn key(id: Identifier, nonce: u64) -> String {
    format!("{}{nonce}", prefix(id))
}

fn prefix(id: Identifier) -> String {
    format!("{PREFIX}{}/", id.to_string(Encoding::Base58))
}

pub(super) fn storage(e: impl std::fmt::Display) -> PlatformError {
    PlatformError::Storage {
        detail: e.to_string(),
    }
}

/// The keys under `prefix` with their values, `None` for one that is no text.
async fn stored(
    session: &NetworkSession,
    wallet: WalletId,
    prefix: &str,
) -> Result<Vec<(String, Option<String>)>, PlatformError> {
    let (scope, prefix) = (
        dw_appdb::local_scope(&wallet.to_string()),
        prefix.to_owned(),
    );
    session
        .appdb_op(move |db| db.settings_with_prefix_lossy(&scope, &prefix))
        .await
        .map_err(storage)
}

/// The rows of `id` this session has not decided, the lowest nonce first.
pub(super) async fn rows(
    session: &NetworkSession,
    wallet: WalletId,
    id: Identifier,
) -> Result<Vec<Row>, PlatformError> {
    let prefix = prefix(id);
    let stored = stored(session, wallet, &prefix).await?;
    let mut rows: Vec<_> = (stored.iter())
        .filter_map(|(key, value)| Some((key[prefix.len()..].parse().ok()?, value.as_deref())))
        .filter(|(nonce, _)| !session.withdrawal_nonces.is_settled(wallet, id, *nonce))
        .map(|(nonce, value)| read(nonce, value))
        .collect();
    rows.sort_unstable_by_key(|r| r.nonce);
    Ok(rows)
}

fn value(row: &Row) -> Result<String, PlatformError> {
    serde_json::to_string(&StoredRow {
        v: UNCONFIRMED_VERSION,
        unread: row.unread,
        writes: row.writes.iter().map(StoredWrite::from).collect(),
    })
    .map_err(storage)
}

/// What a withdrawal or transfer that went through answers, until that is delivered: until
/// [`Self::delivered`], or [`delivered`] with its [`Receipt`], it stays stored, so a
/// process that ends before has it told by the next one.
#[must_use]
pub struct Undelivered<T> {
    outcome: T,
    session: Arc<NetworkSession>,
    wallet: WalletId,
    receipt: Receipt,
}

/// The one write that went through: the identity, its nonce and what the write is called
/// (`super::withdrawal::name`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Receipt {
    id: Identifier,
    nonce: u64,
    name: String,
}

impl std::fmt::Display for Receipt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let id = self.id.to_string(Encoding::Base58);
        write!(f, "{id}/{}/{}", self.nonce, self.name)
    }
}

impl Receipt {
    pub(super) fn read(text: &str) -> Result<Self, PlatformError> {
        let parts = || {
            let mut parts = text.split('/');
            let id = Identifier::from_string(parts.next()?, Encoding::Base58).ok()?;
            let (nonce, name) = (parts.next()?.parse().ok()?, parts.next()?.to_owned());
            let whole = parts.next().is_none() && !name.is_empty();
            whole.then_some(Self { id, nonce, name })
        };
        parts().ok_or_else(|| PlatformError::InvalidArgument {
            detail: "no receipt of a withdrawal or transfer".into(),
        })
    }
}

impl<T: std::fmt::Debug> std::fmt::Debug for Undelivered<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Undelivered").field(&self.outcome).finish()
    }
}

impl<T> Undelivered<T> {
    pub fn outcome(&self) -> &T {
        &self.outcome
    }

    /// The outcome, and what `DashPay::withdrawal_delivered` takes once it is delivered,
    /// for a caller that hears of that later.
    pub fn with_receipt(self) -> (T, String) {
        (self.outcome, self.receipt.to_string())
    }

    /// The answer is delivered: nothing is left to tell. Where that can't be stored the
    /// next start tells it once more.
    pub async fn delivered(self) -> T {
        let Self {
            outcome,
            session,
            wallet,
            receipt,
        } = self;
        let rt = session.rt.clone();
        let gone = rt.spawn(async move { delivered(&session, wallet, receipt).await });
        if let Err(e) = gone.await.unwrap_or_else(|e| Err(storage(e))) {
            let code = e.code();
            tracing::warn!("a withdrawal or transfer that was told stays stored: {code}");
        }
        outcome
    }
}

/// Whether the row at `nonce`, stored as `value`, says that the write called `name` went
/// through, and nothing was signed there since.
pub(super) fn went_through(nonce: u64, value: Option<&str>, name: &str) -> bool {
    read(nonce, value).done().is_some_and(|w| called(w) == name)
}

/// The answer about the write of `receipt` is delivered. Its row goes where its nonce is
/// known to be used, which is kept with that, both or neither; until then it stays and
/// says that it was told. Any other row stays, and a second time nothing is there.
pub(super) async fn delivered(
    session: &NetworkSession,
    wallet: WalletId,
    receipt: Receipt,
) -> Result<(), PlatformError> {
    let Receipt { id, nonce, name } = receipt;
    let nonces = &session.withdrawal_nonces;
    let its = match nonces.is_used(id, nonce) {
        true => used_nonce::write(session, wallet, id, Some((nonce, Some(name))), false).await,
        false => tell(session, wallet, id, nonce, name).await,
    };
    if !matches!(its, Ok(false)) {
        nonces.delivered(wallet, id, nonce);
    }
    its.map(drop)
}

/// The answer that the write `name` at `nonce` went through is delivered while nothing
/// shows its nonce used yet: keeps that, so that it is not told once more, nor as what a
/// later one did. Whether its row is there.
async fn tell(
    session: &NetworkSession,
    wallet: WalletId,
    id: Identifier,
    nonce: u64,
    name: String,
) -> Result<bool, PlatformError> {
    let (scope, key) = (dw_appdb::local_scope(&wallet.to_string()), key(id, nonce));
    let told = session
        .appdb_op(move |db| {
            for _ in 0..used_nonce::WRITE_TRIES {
                let there = db.setting(&scope, &key)?;
                if !went_through(nonce, there.as_deref(), &name) {
                    return Ok(Some(false));
                }
                let mut row = read(nonce, there.as_deref());
                if let Some(last) = row.writes.last_mut() {
                    last.told = true;
                }
                let Ok(value) = value(&row) else {
                    return Ok(None);
                };
                let guard = Some((scope.as_str(), key.as_str(), there.as_deref()));
                let write = (scope.as_str(), key.as_str(), Some(value.as_str()));
                if db.set_scoped_settings_if_durable(guard, &[write])? {
                    return Ok(Some(true));
                }
            }
            Ok(None)
        })
        .await
        .map_err(storage)?;
    told.ok_or_else(|| storage("a told withdrawal or transfer changes all the time"))
}

/// `signed`, the last write of `row`, went through, which is kept before `outcome` is
/// answered. Where it can't be, the row stays as it was.
pub(super) async fn done<T>(
    session: &Arc<NetworkSession>,
    (wallet, id): (WalletId, Identifier),
    mut row: Row,
    signed: Signed,
    outcome: T,
) -> Undelivered<T> {
    let nonce = row.nonce;
    (session.withdrawal_nonces).undelivered(wallet, id, nonce);
    super::app_connect::overtaken(session, wallet, id, nonce).await;
    if let Some(last) = row.writes.last_mut() {
        last.done = true;
    }
    let (key, scope) = (key(id, nonce), dw_appdb::local_scope(&wallet.to_string()));
    let kept = match value(&row) {
        Ok(value) => (session
            .appdb_op(move |db| db.set_setting_durable(&scope, &key, Some(&value))))
        .await
        .map_err(storage),
        Err(e) => Err(e),
    };
    if let Err(e) = kept {
        let code = e.code();
        tracing::warn!("a withdrawal or transfer that went through is not kept so: {code}");
    }
    Undelivered {
        outcome,
        session: Arc::clone(session),
        wallet,
        receipt: Receipt {
            id,
            nonce,
            name: called(signed),
        },
    }
}

/// Stores that `signed` is signed at `nonce`, beside what is already there, and
/// gives the row. Nothing may be sent before this is `Ok`.
pub(super) async fn store(
    session: &NetworkSession,
    wallet: WalletId,
    id: Identifier,
    nonce: u64,
    signed: Signed,
) -> Result<Row, PlatformError> {
    let settled = |n: u64| session.withdrawal_nonces.is_settled(wallet, id, n);
    let prefix = prefix(id);
    let key = format!("{prefix}{nonce}");
    let stored = stored(session, wallet, &prefix).await?;
    let mut row = (stored.iter())
        .find(|(k, _)| *k == key && !settled(nonce))
        .map(|(_, value)| read(nonce, value.as_deref()))
        .unwrap_or(Row {
            nonce,
            writes: Vec::new(),
            unread: false,
        });
    // Of several alike the first and the last say all that counts: when it was signed.
    let mut alike = (row.writes.iter().enumerate()).filter(|(_, w)| w.signed == signed);
    if let (Some(_), Some((last, _))) = (alike.next(), alike.next_back()) {
        row.writes.remove(last);
    }
    row.writes.push(Write {
        signed,
        at: unix_now(),
        done: false,
        told: false,
    });
    let value = value(&row)?;
    let over = |n: u64| settled(n) && !session.withdrawal_nonces.is_undelivered(wallet, id, n);
    let decided: Vec<String> = (stored.into_iter().map(|(k, _)| k))
        .filter(|k| *k != key && k[prefix.len()..].parse().is_ok_and(over))
        .collect();
    let scope = dw_appdb::local_scope(&wallet.to_string());
    let same = session
        .appdb_op(move |db| {
            let mut writes = vec![(key.as_str(), Some(value.as_str()))];
            writes.extend(decided.iter().map(|k| (k.as_str(), None)));
            db.set_settings_durable(&scope, &writes)?;
            Ok(db.setting(&scope, &key)?.as_deref() == Some(&value))
        })
        .await
        .map_err(storage)?;
    if !same {
        return Err(storage(
            "a signed withdrawal or transfer reads back otherwise",
        ));
    }
    session.withdrawal_nonces.unsettle(wallet, id, nonce);
    Ok(row)
}

/// Deletes the row at `nonce`, which is decided. One that stays is read, and
/// decided, once more after a restart.
pub(super) async fn forget(session: &NetworkSession, wallet: WalletId, id: Identifier, nonce: u64) {
    let scope = dw_appdb::local_scope(&wallet.to_string());
    let key = key(id, nonce);
    let deleted = session
        .appdb_op(move |db| db.set_setting_durable(&scope, &key, None))
        .await;
    if let Err(e) = deleted {
        tracing::warn!(error = %e, "a decided withdrawal or transfer stays stored");
    }
}
