//! The payment of an invoice (a gift card order) by a shielded send.
//!
//! A Core payment's sent record binds its invoice to a txid
//! (`crate::send::INVOICE_SCOPE`). A shielded send has none, so the dispatch
//! hook binds the invoice to the signed transition's hash instead, durably
//! and before the spend's artifact, which every send needs: no shielded
//! payment of an invoice can leave the wallet without its binding, also when
//! the app stops right after.
//!
//! The binding holds until the dispatch journal reads the transition proved
//! not executed. A transition the journal does not know (a wallet restored on
//! another computer) or cannot be read counts as paid: an invoice is never
//! offered for a second payment on a guess.

use std::collections::{HashMap, HashSet};
use std::sync::PoisonError;

use dw_appdb::dispatch::{ArtifactOrigin, ArtifactStatus};
use platform_wallet::wallet::shielded::SubwalletId;

use super::shielded::ShieldedInvoice;
use super::shielded_pool::read_outcome;
use crate::send::INVOICE_SCOPE;
use crate::tx_actions::{invoice_tx_key, restored_invoice_binding};
use crate::{NetworkSession, WalletId};

/// What marks a bound payment as a transition's hash, not a txid.
const PREFIX: &str = "shielded:";

/// The invoice the wallet's shielded send about to sign pays, standing while
/// this lives. Set under the wallet's shielded lock, so the only transfer the
/// hook is asked about meanwhile is this one.
pub(super) struct InvoiceSlot<'a> {
    session: &'a NetworkSession,
    wallet: WalletId,
}

impl<'a> InvoiceSlot<'a> {
    pub(super) fn set(
        session: &'a NetworkSession,
        wallet: WalletId,
        invoice: ShieldedInvoice,
    ) -> Self {
        (session.platform.invoice_intents.lock())
            .unwrap_or_else(PoisonError::into_inner)
            .insert(wallet, invoice);
        Self { session, wallet }
    }
}

impl Drop for InvoiceSlot<'_> {
    fn drop(&mut self) {
        (self.session.platform.invoice_intents.lock())
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.wallet);
    }
}

fn intent(session: &NetworkSession, wallet: WalletId) -> Option<ShieldedInvoice> {
    (session.platform.invoice_intents.lock())
        .unwrap_or_else(PoisonError::into_inner)
        .get(&wallet)
        .copied()
}

/// Whether `invoice` may still be paid: its deadline ahead, and no payment of
/// it that went out or may have.
pub(super) async fn payable(
    session: &NetworkSession,
    invoice: ShieldedInvoice,
) -> Result<(), String> {
    if tokio::time::Instant::now() >= invoice.deadline {
        return Err("the invoice's quote closed".into());
    }
    match session.invoice_payment_of(invoice.key).await {
        Ok(None) => Ok(()),
        Ok(Some(_)) => Err("the invoice already has a payment".into()),
        Err(e) => Err(format!("the invoice's payment could not be read: {e}")),
    }
}

/// Binds the invoice the wallet's running send pays, if any, to its
/// transition `st_hash`. An `Err` refuses the send.
pub(super) async fn bind(
    session: &NetworkSession,
    wallet: WalletId,
    st_hash: [u8; 32],
) -> Result<(), String> {
    let Some(invoice) = intent(session, wallet) else {
        return Ok(());
    };
    payable(session, invoice).await?;
    let (scope, key) = (wallet.to_string(), hex::encode(invoice.key));
    let value = format!("{PREFIX}{}", hex::encode(st_hash));
    let bound = session
        .appdb_op(move |db| {
            let global = db.setting(INVOICE_SCOPE, &key)?;
            // What `payable` read as never executed gives way to this send.
            let old = match &global {
                Some(old) => Some(old.clone()),
                None => restored_invoice_binding(db, &scope, &key)?,
            }
            .map(|old| invoice_tx_key(&old));
            let reverse = invoice_tx_key(&value);
            let mut writes = vec![
                (INVOICE_SCOPE, key.as_str(), Some(value.as_str())),
                (scope.as_str(), reverse.as_str(), Some(key.as_str())),
            ];
            if let Some(old) = old.as_deref().filter(|old| *old != reverse) {
                writes.push((scope.as_str(), old, None));
            }
            db.set_scoped_settings_if_durable(
                Some((INVOICE_SCOPE, &key, global.as_deref())),
                &writes,
            )
        })
        .await
        .map_err(|e| format!("the invoice's payment was not recorded: {e}"))?;
    if bound {
        Ok(())
    } else {
        Err("the invoice's payment changed".into())
    }
}

/// Drops the binding to transition `st_hash`, if it has one: a send that never
/// left the wallet.
pub(super) async fn unbind(session: &NetworkSession, wallet: WalletId, st_hash: [u8; 32]) {
    let scope = wallet.to_string();
    let value = format!("{PREFIX}{}", hex::encode(st_hash));
    let dropped = session
        .appdb_op(move |db| {
            let reverse = invoice_tx_key(&value);
            let Some(key) = db.setting(&scope, &reverse)? else {
                return Ok(());
            };
            let mut writes = vec![(scope.as_str(), reverse.as_str(), None)];
            if db.setting(INVOICE_SCOPE, &key)?.as_ref() == Some(&value) {
                writes.push((INVOICE_SCOPE, &key, None));
            }
            db.set_scoped_settings_durable(&writes)
        })
        .await;
    if let Err(e) = dropped {
        tracing::warn!(wallet_id = %wallet, error = %e, "an unsent shielded payment's invoice was not freed");
    }
}

/// After a send of the invoice `key` failed: settles its transition not
/// executed when the library's row of it failed and it holds nothing of it, as
/// the next sync pass would, so the invoice is payable again now. Anything
/// less stays the invoice's payment.
pub(super) async fn settle_failed(session: &NetworkSession, wallet: WalletId, key: [u8; 32]) {
    let key = hex::encode(key);
    let bound = session
        .appdb_op(move |db| db.setting(INVOICE_SCOPE, &key))
        .await;
    let unread = |error: String| {
        tracing::warn!(wallet_id = %wallet, error, "a failed shielded payment's records could not be read; its invoice stays paid");
    };
    let bound = match bound {
        Ok(Some(bound)) => bound,
        Ok(None) => return,
        Err(e) => return unread(e.to_string()),
    };
    let artifacts = match session.leases.unarchived_shielded_artifacts(wallet).await {
        Ok(artifacts) => artifacts,
        Err(e) => return unread(e.to_string()),
    };
    let artifact = artifacts.into_iter().find(|a| {
        a.origin == ArtifactOrigin::Dispatched
            && (a.st_hash).is_some_and(|h| bound == format!("{PREFIX}{}", hex::encode(h)))
    });
    let Some(artifact) = artifact else {
        return;
    };
    let manager = match session.manager() {
        Ok(manager) => manager,
        Err(e) => return unread(e.to_string()),
    };
    let (Some(coordinator), Some(st_hash)) =
        (manager.shielded_coordinator().await, artifact.st_hash)
    else {
        return;
    };
    let subwallet = SubwalletId::new(wallet.0, artifact.source_account);
    let outcome = read_outcome(&*coordinator.store().read().await, subwallet, &artifact);
    let (status, disposition) = match outcome {
        Ok(Some((status @ ArtifactStatus::NotExecuted, disposition))) => (status, disposition),
        Ok(_) => return,
        Err(e) => return unread(e.to_string()),
    };
    let settled = (session.leases)
        .settle_shielded_artifact(wallet, st_hash, status, disposition, false)
        .await;
    if let Err(e) = settled {
        tracing::warn!(wallet_id = %wallet, error = %e, "a failed shielded payment's outcome was not written to the journal");
    }
}

/// Of the payments the bindings `bound` name, those that stand: a Core txid as
/// it is; a shielded transition's hash until the journal reads it not executed.
pub(crate) async fn payments(
    session: &NetworkSession,
    wallets: &[WalletId],
    bound: HashMap<[u8; 32], String>,
) -> HashMap<[u8; 32], String> {
    let mut not_executed = HashSet::new();
    if bound.values().any(|b| b.starts_with(PREFIX)) {
        for wallet in wallets {
            let artifacts = session.leases.shielded_artifacts(*wallet).await;
            not_executed.extend(
                (artifacts.into_iter().flatten())
                    .filter(|a| a.status == ArtifactStatus::NotExecuted)
                    .filter_map(|a| a.st_hash.map(hex::encode)),
            );
        }
    }
    (bound.into_iter())
        .filter_map(|(invoice, bound)| match bound.strip_prefix(PREFIX) {
            None => Some((invoice, bound)),
            Some(hash) if not_executed.contains(hash) => None,
            Some(hash) => Some((invoice, hash.to_owned())),
        })
        .collect()
}
