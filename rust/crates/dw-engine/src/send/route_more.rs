//! What is kept beside a two-step payment's record ([`super::route`]), in an
//! entry of its own (`send-route-more:<id>`, JSON): the record stays as
//! 1.0.0 to 1.0.2 write it, which change it only while it reads as they
//! would write it. They leave this entry alone.

use dw_appdb::AppDb;
use serde::{Deserialize, Serialize};

use super::route::{ROUTE_PREFIX, RouteRecord, route_key};
use crate::session::NetworkSession;
use crate::{EngineError, WalletId};

/// Settings key prefix of the entry in its wallet's scope.
const MORE_PREFIX: &str = "send-route-more:";

/// How often a write is tried while another one changes the entry.
const CHANGED_MEANWHILE: usize = 5;

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RouteMore {
    /// The earlier payments to the recipient that the user was warned of at
    /// Start (txids): step 2 asks about any other.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accept_earlier: Vec<String>,
    /// Step 2's hand-off, from its sent mark on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub out: Option<Out>,
}

/// What is known of the hand-off of the transaction `txid`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Out {
    pub txid: String,
    pub answer: Answer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub(crate) enum Answer {
    /// Marked sent; no answer is stored yet.
    Asked,
    /// It ended without one.
    Unknown,
    /// The network took it.
    Taken,
    /// This block had it, which says so from then on.
    Mined {
        height: u32,
        block: dashcore::BlockHash,
    },
    /// A version without this entry marked it sent. The wallet had read the
    /// chain to `read_to` when this one first looked.
    Earlier { read_to: u32 },
}

/// What an answer comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum By {
    /// A hand-off, as it begins, goes on or ends: nothing of it takes back that a
    /// block had the transaction.
    HandOff,
    /// The blocks and locks the wallet knows of.
    Chain,
}

/// `acceptEarlier` as 1.0.3's candidates wrote it into the record.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InRecord {
    #[serde(default)]
    accept_earlier: Vec<String>,
}

/// The key of the entry beside the record of `id`.
pub(super) fn more_key(id: &str) -> String {
    format!("{MORE_PREFIX}{id}")
}

fn read(key: &str, value: Option<&str>) -> RouteMore {
    let Some(value) = value else {
        return RouteMore::default();
    };
    serde_json::from_str(value).unwrap_or_else(|e| {
        tracing::warn!(%key, error = %e, "what is kept beside a two-step payment does not read");
        RouteMore::default()
    })
}

fn write(more: &RouteMore) -> Option<String> {
    (*more != RouteMore::default())
        .then(|| serde_json::to_string(more).expect("a two-step payment's entry serializes"))
}

/// The settings that record a new route.
pub(super) fn begin_writes(
    record: &RouteRecord,
    accept_earlier: Vec<String>,
) -> Result<Vec<(String, String)>, EngineError> {
    let value = serde_json::to_string(record).map_err(|e| EngineError::Internal(e.to_string()))?;
    let more = RouteMore {
        accept_earlier,
        out: None,
    };
    let mut writes = vec![(format!("{ROUTE_PREFIX}{}", record.id), value)];
    writes.extend(write(&more).map(|value| (more_key(&record.id), value)));
    Ok(writes)
}

/// The records in `scope`. One a candidate wrote is stored again without
/// what now has its place in the entry; an entry whose record is gone goes
/// too.
pub(super) fn records(db: &AppDb, scope: &str) -> dw_appdb::Result<Vec<RouteRecord>> {
    // Before the records: a route recorded meanwhile has its record by then.
    let entries = db.settings_with_prefix(scope, MORE_PREFIX)?;
    let rows = db.settings_with_prefix(scope, ROUTE_PREFIX)?;
    let ids: Vec<&str> = (rows.iter())
        .filter_map(|(key, _)| key.get(ROUTE_PREFIX.len()..))
        .collect();
    for (key, value) in entries {
        if !(key.get(MORE_PREFIX.len()..)).is_some_and(|id| ids.contains(&id)) {
            let guard = Some((scope, key.as_str(), Some(value.as_str())));
            db.set_scoped_settings_if_durable(guard, &[(scope, &key, None)])?;
        }
    }
    let mut records = Vec::new();
    for (key, value) in &rows {
        let Ok(record) = serde_json::from_str::<RouteRecord>(value) else {
            tracing::warn!(%key, "a two-step payment record does not read");
            continue;
        };
        let earlier = serde_json::from_str::<InRecord>(value)
            .map(|r| r.accept_earlier)
            .unwrap_or_default();
        if !earlier.is_empty() {
            move_out(db, scope, (key, value), &record, earlier)?;
        }
        records.push(record);
    }
    records.sort_by(|a, b| (a.created_at, &a.id).cmp(&(b.created_at, &b.id)));
    Ok(records)
}

fn move_out(
    db: &AppDb,
    scope: &str,
    (key, value): (&str, &str),
    record: &RouteRecord,
    earlier: Vec<String>,
) -> dw_appdb::Result<()> {
    let beside = more_key(&record.id);
    let old = db.setting(scope, &beside)?;
    let mut more = read(&beside, old.as_deref());
    let fresh: Vec<_> = (earlier.into_iter())
        .filter(|txid| !more.accept_earlier.contains(txid))
        .collect();
    more.accept_earlier.extend(fresh);
    let stored =
        serde_json::to_string(record).map_err(|e| dw_appdb::AppDbError::Invalid(e.to_string()))?;
    db.set_scoped_settings_guarded_durable(
        &[(scope, key, Some(value)), (scope, &beside, old.as_deref())],
        &[
            (scope, key, Some(&stored)),
            (scope, &beside, write(&more).as_deref()),
        ],
    )?;
    Ok(())
}

/// The keys (hex) that the second steps of `wallet`'s two-step payments are bound to,
/// each with its payment's id.
pub(crate) fn step_keys(
    db: &AppDb,
    wallet: WalletId,
) -> dw_appdb::Result<std::collections::HashMap<String, String>> {
    let rows = db.settings_with_prefix_lossy(&wallet.to_string(), ROUTE_PREFIX)?;
    Ok((rows.iter())
        .filter_map(|(key, _)| key.get(ROUTE_PREFIX.len()..))
        .map(|id| (hex::encode(route_key(wallet, id)), id.to_owned()))
        .collect())
}

/// The settings that a sent mark is, each with its value.
type SentRows = Vec<(String, Option<String>)>;

/// The transaction bound to the key `invoice` (hex) of one of `wallet`'s two-step
/// payments, while that is marked sent, and the rows that say so, as far as they read.
pub(super) fn sent_step(
    db: &AppDb,
    wallet: WalletId,
    invoice: &str,
) -> dw_appdb::Result<Option<(dashcore::Txid, SentRows)>> {
    use crate::tx_actions::{INVOICE_TX_PREFIX, SENT_PREFIX, SENT_TX_PREFIX, has_sent_mark};
    let scope = wallet.to_string();
    let rows = db.settings_with_prefix_lossy(&scope, INVOICE_TX_PREFIX)?;
    let bound = (rows.iter())
        .find(|(_, value)| value.as_deref() == Some(invoice))
        .and_then(|(key, _)| key.get(INVOICE_TX_PREFIX.len()..)?.parse().ok());
    let Some(txid) = bound else {
        return Ok(None);
    };
    if !has_sent_mark(db, wallet, txid)? {
        return Ok(None);
    }
    let mut sent = Vec::new();
    for prefix in [SENT_PREFIX, SENT_TX_PREFIX] {
        let key = format!("{prefix}{txid}");
        match db.setting_kept(&scope, &key)? {
            Some(Some(value)) => sent.push((key, Some(value))),
            Some(None) => {}
            None => sent.push((key, None)),
        }
    }
    Ok(Some((txid, sent)))
}

/// The transaction of the second step that the setting `key`, with its `value`, says was
/// handed over.
pub(crate) fn step_handed_over(key: &str, value: &str) -> Option<String> {
    key.strip_prefix(MORE_PREFIX)?;
    Some(read(key, Some(value)).out?.txid)
}

/// What is kept of the answer to `txid`, the second step of the two-step payment `id`.
pub(crate) fn step_answer(
    db: &AppDb,
    wallet: WalletId,
    id: &str,
    txid: dashcore::Txid,
) -> dw_appdb::Result<Option<Answer>> {
    let key = more_key(id);
    let more = read(
        &key,
        db.setting_lossy(&wallet.to_string(), &key)?.as_deref(),
    );
    let out = more.out.filter(|out| out.txid == txid.to_string());
    Ok(out.map(|out| out.answer))
}

/// The write that goes with the sent mark of `txid` under `invoice`, or with
/// its removal: none unless `invoice` is the key of one of the wallet's
/// two-step payments.
pub(super) fn mark_write(
    db: &AppDb,
    wallet: WalletId,
    invoice: &[u8; 32],
    txid: &str,
    sent: bool,
) -> dw_appdb::Result<Option<(String, Option<String>)>> {
    let scope = wallet.to_string();
    let rows = db.settings_with_prefix(&scope, ROUTE_PREFIX)?;
    let Some(id) = (rows.iter())
        .filter_map(|(key, _)| key.get(ROUTE_PREFIX.len()..))
        .find(|id| route_key(wallet, id) == *invoice)
    else {
        return Ok(None);
    };
    let key = more_key(id);
    let mut more = read(&key, db.setting(&scope, &key)?.as_deref());
    more.out = sent.then(|| Out {
        txid: txid.to_owned(),
        answer: Answer::Asked,
    });
    let value = write(&more);
    Ok(Some((key, value)))
}

/// Stores what is known of the hand-off of `txid`, the transaction bound to the route `id`
/// of `wallet`.
pub(super) fn store_answer(
    db: &AppDb,
    (wallet, id, txid): (WalletId, &str, String),
    answer: Answer,
    by: By,
) -> dw_appdb::Result<()> {
    let scope = wallet.to_string();
    let (record, key) = (format!("{ROUTE_PREFIX}{id}"), more_key(id));
    if db.setting(&scope, &record)?.is_none() {
        return Ok(());
    }
    for _ in 0..CHANGED_MEANWHILE {
        let old = db.setting(&scope, &key)?;
        let mut more = read(&key, old.as_deref());
        let noted = more.out.as_ref().filter(|out| out.txid == txid);
        let stays = match noted.map(|out| out.answer) {
            // What the network took stays taken, whatever ends late.
            Some(Answer::Taken) => matches!(answer, Answer::Asked | Answer::Unknown),
            Some(Answer::Mined { .. }) => by == By::HandOff,
            _ => false,
        };
        if stays {
            return Ok(());
        }
        more.out = Some(Out {
            txid: txid.clone(),
            answer,
        });
        let value = write(&more);
        if db.set_scoped_settings_if_durable(
            Some((&scope, &key, old.as_deref())),
            &[(&scope, &key, value.as_deref())],
        )? {
            return Ok(());
        }
    }
    Err(dw_appdb::AppDbError::Invalid(
        "a two-step payment's entry kept changing".into(),
    ))
}

impl NetworkSession {
    pub(super) async fn route_more(
        &self,
        wallet: WalletId,
        id: &str,
    ) -> Result<RouteMore, EngineError> {
        let (scope, key) = (wallet.to_string(), more_key(id));
        self.appdb_op(move |db| Ok(read(&key, db.setting(&scope, &key)?.as_deref())))
            .await
    }

    /// [`store_answer`] of the transaction bound to the route `id`.
    pub(super) async fn route_note_answer(
        &self,
        wallet: WalletId,
        id: &str,
        txid: &str,
        answer: Answer,
        by: By,
    ) -> Result<(), EngineError> {
        let (id, txid) = (id.to_owned(), txid.to_owned());
        self.appdb_op(move |db| store_answer(db, (wallet, &id, txid), answer, by))
            .await
    }

    /// Notes that an earlier version sent `txid`, and up to where the wallet
    /// had read the chain at this first look: only while it is bound to the
    /// route and nothing is noted of it.
    pub(super) async fn route_note_earlier(
        &self,
        wallet: WalletId,
        id: &str,
        txid: &str,
        read_to: u32,
    ) {
        let (scope, id, txid) = (wallet.to_string(), id.to_owned(), txid.to_owned());
        let noted = self
            .appdb_op(move |db| {
                let (invoice, key) = (hex::encode(route_key(wallet, &id)), more_key(&id));
                let old = db.setting(&scope, &key)?;
                let mut more = read(&key, old.as_deref());
                if more.out.as_ref().is_some_and(|out| out.txid == txid) {
                    return Ok(());
                }
                let bound = crate::tx_actions::invoice_tx_key(&txid);
                more.out = Some(Out {
                    txid,
                    answer: Answer::Earlier { read_to },
                });
                let value = write(&more);
                db.set_scoped_settings_guarded_durable(
                    &[
                        (&scope, &bound, Some(&invoice)),
                        (&scope, &key, old.as_deref()),
                    ],
                    &[(&scope, &key, value.as_deref())],
                )
                .map(drop)
            })
            .await;
        if let Err(e) = noted {
            tracing::debug!(error = %e, "a two-step payment is looked at again at a later read");
        }
    }
}
