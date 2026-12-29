//! Shielded spends the library saved but the engine has not let leave the
//! wallet (#1716).
//!
//! The library saves a spend's record (its signed transition and the
//! nullifiers of the notes it holds) before it asks the dispatch hook, and
//! keeps its Activity row in memory only. The hook writes the spend's
//! artifact to the dispatch journal before it lets the spend be sent. A kill
//! between the two leaves a record the journal has no artifact of: its
//! notes stay held after a restart, with no row the journal's rows are
//! rebuilt from. Such a record, unless the hook is answering for it now, is:
//! - shown by [`keep_rows`], a pending Activity row from the details the
//!   hook staged ([`super::shielded_pool::DispatchActivity`]) or else from
//!   its signed transition, at the store's open and before each pass;
//! - listed by [`holds`] with the spends whose notes are held, so the
//!   status's held amount includes it and the history reads it held.
//!
//! "No artifact" alone does not prove a spend was never sent: a record the
//! 0.1 build saved before any hook existed has none, nor has any record
//! once the journal is lost and recreated. So the hook marks each spend
//! started in app.sqlite before it reads anything else ([`mark_started`]),
//! and removes the mark durably right after the artifact is written, before
//! anything records the spend as leaving and before it lets the spend go;
//! `admit` removes a mark a stop left the same way before it lets a re-send
//! go. A standing mark with no artifact proves the hook never let the spend
//! go.
//!
//! [`release`] frees the notes of such a spend, after a pass, only when all
//! of these hold: its start mark stands; the journal holds no artifact of its
//! activity, archived ones included; its record claims no re-send
//! (`attempts` 0); it is a transfer or a withdrawal to Core; every note it
//! holds reads unspent in the scan of the pass completed last; and, under
//! the store's write guard, the record still reads the same and is retired
//! durably before the notes are cleared. No spend runs beside a pass
//! (`hold_passes`). Anything else, a read that fails included, stays held
//! until the library's anchor prune proves the spend can never execute.
//! Nothing is released on a timer. A contact payout is a withdrawal: its
//! own evidence settles it not sent once its notes are released.

use std::collections::BTreeSet;

use dpp::serialization::PlatformDeserializableTrusted;
use dpp::state_transition::StateTransition;
use dpp::state_transition::shielded_withdrawal_transition::accessors::ShieldedWithdrawalTransitionAccessorsV0;
use dpp::state_transition::token_shielded_transfer_with_shielded_fee_transition::accessors::TokenShieldedTransferWithShieldedFeeTransitionAccessorsV0;
use dpp::state_transition::unshield_transition::accessors::UnshieldTransitionAccessorsV0;
use dw_vault::SHIELDED_ACCOUNT;
use platform_wallet::manager::shielded_sync::{HeldNullifierState, ShieldedPassEvidence};
use platform_wallet::wallet::shielded::store::PendingRedrive;
use platform_wallet::wallet::shielded::{
    NetworkShieldedCoordinator, ShieldedActivityEntry, ShieldedActivityKind as Kind,
    ShieldedActivityStatus as Status, ShieldedDirection as Direction, ShieldedStore, SubwalletId,
};

use super::shielded_pool::{
    DispatchActivity, Hold, apply_dispatch_details, clear_dispatch_activity, dispatch_activity,
    transition_hash,
};
use crate::{NetworkSession, PlatformChange, WalletId};

/// The activities `wallet`'s journal holds an artifact of, archived ones
/// included; `None` while the journal is not open or does not read.
pub(super) async fn journaled(
    session: &NetworkSession,
    wallet: WalletId,
) -> Option<BTreeSet<[u8; 32]>> {
    if !session.leases.journal_ready() {
        return None;
    }
    match session.leases.shielded_artifacts(wallet).await {
        Ok(artifacts) => Some(artifacts.into_iter().map(|a| a.activity).collect()),
        Err(e) => {
            tracing::warn!(wallet_id = %wallet, error = %e, "the shielded artifacts could not be read");
            None
        }
    }
}

/// The note-spending records of `wallet` the hook is not answering for
/// in this session.
fn saved<S: ShieldedStore>(
    session: &NetworkSession,
    store: &S,
    wallet: WalletId,
) -> Result<Vec<(SubwalletId, PendingRedrive)>, S::Error> {
    let answering = (session.platform.shielded_dispatching.lock())
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    Ok((store.pending_redrives_for_wallet(wallet.0)?.into_iter())
        .filter(|(id, r)| {
            (id.account_index == SHIELDED_ACCOUNT
                || platform_wallet::wallet::shielded::is_shielded_identity_account(
                    id.account_index,
                ))
                && !r.nullifiers.is_empty()
                && !answering.contains(&r.activity_id)
        })
        .collect())
}

/// [`saved`] records of `wallet` whose activity the journal holds no
/// artifact of; empty while the journal is not open or does not read.
async fn unjournaled(
    session: &NetworkSession,
    coordinator: &NetworkShieldedCoordinator,
    wallet: WalletId,
) -> Vec<(SubwalletId, PendingRedrive)> {
    let records = match saved(session, &*coordinator.store().read().await, wallet) {
        Ok(records) => records,
        Err(e) => {
            tracing::warn!(wallet_id = %wallet, error = %e, "the shielded spend records could not be read");
            return Vec::new();
        }
    };
    if records.is_empty() {
        return records;
    }
    let Some(journaled) = journaled(session, wallet).await else {
        return Vec::new();
    };
    (records.into_iter())
        .filter(|(_, r)| !journaled.contains(&r.activity_id))
        .collect()
}

/// The key prefix of a start mark, in its wallet's local scope.
pub(super) const STARTED_PREFIX: &str = "shielded_dispatch_started/";

fn started_key(st_hash: [u8; 32]) -> String {
    format!("{STARTED_PREFIX}{}", hex::encode(st_hash))
}

/// Marks the spend of transition `st_hash` started (module doc), durably.
pub(super) async fn mark_started(
    session: &NetworkSession,
    wallet: WalletId,
    st_hash: [u8; 32],
) -> Result<(), String> {
    set_started(session, wallet, st_hash, Some("1")).await
}

/// Removes the start mark of `st_hash`, durably.
pub(super) async fn clear_started(
    session: &NetworkSession,
    wallet: WalletId,
    st_hash: [u8; 32],
) -> Result<(), String> {
    set_started(session, wallet, st_hash, None).await
}

async fn set_started(
    session: &NetworkSession,
    wallet: WalletId,
    st_hash: [u8; 32],
    value: Option<&'static str>,
) -> Result<(), String> {
    let scope = dw_appdb::local_scope(&wallet.to_string());
    let key = started_key(st_hash);
    session
        .appdb_op(move |db| db.set_setting_durable(&scope, &key, value))
        .await
        .map_err(|e| e.to_string())
}

/// Which of `hashes` stand marked started; `None` when the marks do not read.
pub(super) async fn started(
    session: &NetworkSession,
    wallet: WalletId,
    hashes: Vec<[u8; 32]>,
) -> Option<BTreeSet<[u8; 32]>> {
    let scope = dw_appdb::local_scope(&wallet.to_string());
    let read = session
        .appdb_op(move |db| {
            let mut marked = BTreeSet::new();
            for hash in hashes {
                if db.setting(&scope, &started_key(hash))?.is_some() {
                    marked.insert(hash);
                }
            }
            Ok(marked)
        })
        .await;
    match read {
        Ok(marked) => Some(marked),
        Err(e) => {
            tracing::warn!(wallet_id = %wallet, error = %e, "the shielded start marks could not be read");
            None
        }
    }
}

/// [`unjournaled`] spends of `wallet` as held spends, for the status.
pub(super) async fn holds(
    session: &NetworkSession,
    coordinator: &NetworkShieldedCoordinator,
    wallet: WalletId,
) -> Vec<Hold> {
    (unjournaled(session, coordinator, wallet).await.into_iter())
        .map(|(_, r)| Hold {
            transition: transition_hash(&r.st_bytes),
            activity: r.activity_id,
            nullifiers: r.nullifiers,
        })
        .collect()
}

/// Saves a pending Activity row for each [`unjournaled`] spend of `wallet`
/// the store has no row of. The library keeps rows in memory only, so this
/// runs at the store's open and before each pass, as the journal's rows
/// are kept.
pub(super) async fn keep_rows(
    session: &NetworkSession,
    coordinator: &NetworkShieldedCoordinator,
    wallet: WalletId,
) {
    let can_show = super::shielded_metadata::can_show(session.vault());
    let rowless = {
        let store = coordinator.store().read().await;
        match saved(session, &*store, wallet) {
            Ok(records) => (records.into_iter())
                .filter(|(subwallet, r)| {
                    match store.get_activity_by_entry_id(*subwallet, &r.activity_id) {
                        Ok(Some(row)) => can_show && row.amount == 0,
                        _ => true,
                    }
                })
                .collect::<Vec<_>>(),
            Err(e) => {
                tracing::warn!(wallet_id = %wallet, error = %e, "the shielded spend records could not be read");
                return;
            }
        }
    };
    if rowless.is_empty() {
        return;
    }
    let Some(journaled) = journaled(session, wallet).await else {
        return;
    };
    let rowless: Vec<_> = (rowless.into_iter())
        .filter(|(_, r)| !journaled.contains(&r.activity_id))
        .collect();
    if rowless.is_empty() {
        return;
    }
    let hashes = rowless
        .iter()
        .map(|(_, r)| transition_hash(&r.st_bytes))
        .collect();
    let mut details = dispatch_activity(session, wallet, hashes).await;
    let now = crate::events::unix_now();
    let mut store = coordinator.store().write().await;
    for (subwallet, record) in rowless {
        let staged = details.remove(&transition_hash(&record.st_bytes));
        let row = match (
            store.get_activity_by_entry_id(subwallet, &record.activity_id),
            staged,
        ) {
            (Ok(None), staged) => row(&record, staged, now),
            (Ok(Some(mut row)), Some(details)) if row.amount == 0 => {
                apply_dispatch_details(&mut row, details);
                row
            }
            _ => continue,
        };
        if let Err(e) = store.save_activity(subwallet, &row) {
            tracing::warn!(
                wallet_id = %wallet,
                activity = %hex::encode(record.activity_id),
                error = %e,
                "an unsent shielded spend's row was not kept"
            );
        }
    }
}

/// The pending row of unsent `record`, dated `now` (the record keeps no
/// time): the staged details when the hook wrote them, else what its signed
/// transition shows (a move out of the pool's amount, fee included; none
/// for a send to a shielded address).
fn row(
    record: &PendingRedrive,
    staged: Option<DispatchActivity>,
    now: u64,
) -> ShieldedActivityEntry {
    let (kind, shown, counterparty) = summary(&record.st_bytes);
    let (amount, fee, counterparty, memo) = match staged {
        Some(details) => (
            details.amount,
            details.fee,
            details.counterparty.or(counterparty),
            details.memo,
        ),
        None => (shown, None, counterparty, None),
    };
    ShieldedActivityEntry {
        id: record.activity_id,
        kind,
        direction: Direction::Out,
        amount,
        fee,
        counterparty,
        memo,
        block_height: None,
        status: Status::Pending,
        created_at_ms: now.saturating_mul(1000),
        min_note_position: None,
        note_cmxs: super::shielded_release::spend_output_commitments(&record.st_bytes),
        spent_nullifiers: record.nullifiers.clone(),
    }
}

/// The row kind, the public amount and the counterparty of the signed
/// spend `st_bytes`.
pub(super) fn summary(st_bytes: &[u8]) -> (Kind, u64, Option<Vec<u8>>) {
    match StateTransition::deserialize_from_bytes_trusted(st_bytes) {
        Ok(StateTransition::TokenShieldedTransferWithShieldedFee(t)) => {
            (Kind::TokenShieldedTransfer, 0, Some(t.token_id().to_vec()))
        }
        Ok(StateTransition::ShieldedTransfer(_)) => (Kind::Sent, 0, None),
        Ok(StateTransition::Unshield(t)) => (Kind::Unshield, t.unshielding_amount(), None),
        Ok(StateTransition::ShieldedWithdrawal(t)) => (
            Kind::Withdrawal,
            t.unshielding_amount(),
            Some(t.output_script().as_bytes().to_vec()),
        ),
        _ => (Kind::ShieldedSpend, 0, None),
    }
}

/// Whether a spend of `st_bytes` may be released here: a transfer or a
/// withdrawal to Core.
fn releasable(st_bytes: &[u8]) -> bool {
    matches!(
        StateTransition::deserialize_from_bytes_trusted(st_bytes),
        Ok(StateTransition::ShieldedTransfer(_) | StateTransition::ShieldedWithdrawal(_))
    )
}

/// Releases the notes of each spend of `wallets` the module doc's rule
/// proves never let go of, `evidence`'s pass completed last: the record
/// retired, the notes cleared and the row failed under one store write
/// guard, then the start mark and the staged details removed. Run after the
/// pass, with the passes drained.
pub(super) async fn release(
    session: &NetworkSession,
    coordinator: &NetworkShieldedCoordinator,
    evidence: &ShieldedPassEvidence,
    wallets: &[[u8; 32]],
) -> Result<(), String> {
    let pass = evidence.heights().0;
    if coordinator.last_completed_pass() != Some(pass) {
        return Ok(());
    }
    let mut failure = None;
    for &id in wallets {
        let wallet = WalletId(id);
        let records = saved(session, &*coordinator.store().read().await, wallet);
        let candidates: Vec<_> = match records {
            Ok(records) => (records.into_iter())
                .filter(|(_, r)| r.attempts == 0 && releasable(&r.st_bytes))
                .collect(),
            Err(e) => {
                failure = Some(e.to_string());
                continue;
            }
        };
        if candidates.is_empty() {
            continue;
        }
        let Some(journaled) = journaled(session, wallet).await else {
            continue;
        };
        let candidates: Vec<_> = (candidates.into_iter())
            .filter(|(_, r)| !journaled.contains(&r.activity_id))
            .collect();
        let hashes = (candidates.iter())
            .map(|(_, r)| transition_hash(&r.st_bytes))
            .collect();
        let Some(marked) = started(session, wallet, hashes).await else {
            continue;
        };
        let candidates: Vec<_> = (candidates.into_iter())
            .filter(|(_, r)| marked.contains(&transition_hash(&r.st_bytes)))
            .collect();
        if candidates.is_empty() {
            continue;
        }
        let nullifiers: Vec<_> = (candidates.iter())
            .flat_map(|(_, r)| r.nullifiers.iter().copied())
            .collect();
        let reading = coordinator.read_held_nullifiers(&nullifiers).await;
        if reading.pass_id() != Some(pass) {
            continue;
        }
        let mut released = false;
        for (subwallet, record) in candidates {
            if !(record.nullifiers.iter()).all(|n| reading.state(n) == HeldNullifierState::Unspent)
            {
                continue;
            }
            match retire(coordinator, subwallet, &record).await {
                Ok(true) => {}
                Ok(false) => continue,
                Err(e) => {
                    failure = Some(e);
                    continue;
                }
            }
            released = true;
            let st_hash = transition_hash(&record.st_bytes);
            tracing::info!(
                wallet_id = %wallet,
                activity = %hex::encode(record.activity_id),
                transition = %hex::encode(st_hash),
                "a shielded spend never let go of was released: its notes read unspent"
            );
            clear_dispatch_activity(session, wallet, st_hash).await;
            super::shielded_invoice::unbind(session, wallet, st_hash).await;
            if let Err(e) = clear_started(session, wallet, st_hash).await {
                tracing::warn!(wallet_id = %wallet, error = %e, "a released shielded spend's start mark was not removed");
            }
        }
        if released {
            session
                .hub
                .pump
                .mark_platform(wallet, [PlatformChange::Shielded]);
        }
    }
    failure.map_or(Ok(()), Err)
}

/// Retires unsent `record` and clears its notes' holds under one store write
/// guard, while the store still holds it as read and no re-send was claimed
/// (`retire_undelivered_spend` checks that durably), and fails its pending
/// row. `false` when it changed or was not retired.
async fn retire(
    coordinator: &NetworkShieldedCoordinator,
    subwallet: SubwalletId,
    record: &PendingRedrive,
) -> Result<bool, String> {
    let mut store = coordinator.store().write().await;
    let same = (store.pending_redrives(subwallet))
        .map_err(|e| e.to_string())?
        .iter()
        .any(|r| r.activity_id == record.activity_id && r.st_bytes == record.st_bytes);
    if !same
        || !(store.retire_undelivered_spend(subwallet, &record.activity_id, &[]))
            .map_err(|e| e.to_string())?
    {
        return Ok(false);
    }
    for nullifier in &record.nullifiers {
        if let Err(e) = store.clear_pending(subwallet, nullifier) {
            tracing::warn!(error = %e, "an unsent shielded spend's note hold was not cleared");
        }
    }
    if let Ok(Some(row)) = store.get_activity_by_entry_id(subwallet, &record.activity_id)
        && row.status == Status::Pending
        && let Err(e) = store.save_activity(
            subwallet,
            &ShieldedActivityEntry {
                status: Status::Failed,
                ..row
            },
        )
    {
        tracing::warn!(error = %e, "an unsent shielded spend's row was not failed");
    }
    Ok(true)
}
