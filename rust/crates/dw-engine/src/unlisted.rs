//! Wallets that aren't in the list while the vault holds their keys: after an
//! import that stopped half way and could not be undone, or with a wallet store
//! that was lost. They can be opened again, and "Delete All" removes their keys
//! too.

use std::collections::BTreeSet;
use std::sync::Arc;

use dw_vault::{GrantKind, Vault, VaultError};

use crate::accounts::{AccountOf, account_of};
use crate::compat::ImportedState;
use crate::gate::Lifecycle;
use crate::history_ops::StoredSpends;
use crate::keys::{AutoBackup, Checked, Origin};
use crate::platform::shielded_pool::{removal_hold, wallet_lock};
use crate::session::WALLET_DB_FILE;
use crate::store::registered_wallet_ids;
use crate::{EngineError, ImportOptions, NetworkSession, WalletId};

/// A wallet whose keys are in the vault, but that isn't in the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnlistedWallet {
    pub wallet_id: WalletId,
    /// The name it had, where the app still knows it.
    pub name: Option<String>,
    /// The wallet it comes back under, as its account. That one may be unlisted
    /// too.
    pub account: Option<AccountOf>,
}

impl NetworkSession {
    /// The wallets whose keys are in the vault, but that aren't in the list,
    /// open or closed. One the store still has a row of is in the list, even if
    /// it didn't load. Waits for an import or a removal under way.
    pub async fn unlisted_wallets(self: &Arc<Self>) -> Result<Vec<UnlistedWallet>, EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            let _held = this.wallet_lifecycle.hold().await;
            let appdb = Arc::clone(&this.live()?.appdb);
            Ok((this.unlisted_ids().await?.into_iter())
                .map(|id| UnlistedWallet {
                    wallet_id: id,
                    name: this.hub.name_of(&id).map(|n| n.name),
                    account: this.account_shown(&appdb, id),
                })
                .collect())
        })
        .await
    }

    /// Puts an unlisted wallet back into the list, with the keys the vault has
    /// and the name it had. Scanned from the start, as nothing says since when
    /// it was used; an account as [`Self::add_account`] scans it. An account
    /// comes back under its wallet, which is opened first if it is unlisted
    /// too. Needs the open vault.
    ///
    /// Errors: `WalletAlreadyExists` for one in the list; `NoSecret`; those of
    /// [`Self::import_wallet`]. Whatever fails, the keys stay.
    pub async fn open_unlisted_wallet(self: &Arc<Self>, id: WalletId) -> Result<(), EngineError> {
        crate::store_upgrade::refuse_while_restored(self.data_dir())?;
        let this = Arc::clone(self);
        self.on_runtime(async move {
            // It may have a stored shielded spend: not between an in-app
            // close's check and its commit, as for `load_wallet`.
            let _admitted = this.platform.wallet_loads.read().await;
            let _op = this.enter().await?;
            let held = this.wallet_lifecycle.hold().await;
            this.require_unlisted(id).await?;
            let Some(of) = this.account_held(id)? else {
                return this.open_from_keys(&held, id).await;
            };
            if this.unlisted_ids().await?.contains(&of.wallet_id) {
                this.open_from_keys(&held, of.wallet_id).await?;
            }
            (this.add_account_at(&held, of.wallet_id, of.index, None)).await?;
            Ok(())
        })
        .await
    }

    /// [`Self::account_shown`], where a failed read says so: it makes no account
    /// a wallet of its own.
    fn account_held(&self, id: WalletId) -> Result<Option<AccountOf>, EngineError> {
        let of = account_of(&self.live()?.appdb, id)?;
        Ok(of.filter(|of| self.vault.has_wallet_mnemonic(&of.wallet_id.0)))
    }

    async fn open_from_keys(
        self: &Arc<Self>,
        held: &Lifecycle<'_>,
        id: WalletId,
    ) -> Result<(), EngineError> {
        let vault = self.vault.clone();
        let secret = tokio::task::spawn_blocking(move || vault.wallet_secret(&id.0)).await??;
        let options = Checked::new(ImportOptions {
            birth_height: Some(0),
            ..Default::default()
        })?;
        self.import_secret_locked(
            held,
            options,
            secret,
            AutoBackup::Schedule,
            Origin::Imported,
            ImportedState::default(),
        )
        .await?;
        self.give_accounts_keys(held, id).await;
        Ok(())
    }

    /// Deletes an unlisted wallet's keys, and what the app still has of it,
    /// under a `Wipe` grant for it. Its paid proposals are kept, as
    /// [`Self::remove_wallet`] keeps them. The keys go last: until then it can
    /// be removed again, whatever failed. Those of an account go first.
    ///
    /// Errors, with nothing changed: `WalletAlreadyExists` for a wallet in the
    /// list, which [`Self::remove_wallet_and_accounts`] removes; `NoSecret`;
    /// `ShieldedSpendHeld`.
    pub async fn remove_unlisted_wallet(
        self: &Arc<Self>,
        id: WalletId,
        grant_id: String,
    ) -> Result<(), EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            let _held = this.wallet_lifecycle.hold().await;
            this.require_unlisted(id).await?;
            this.require_journal()?;
            (this.vault).check_grant(&grant_id, GrantKind::Wipe, Some(&id.0))?;
            let live = this.live()?;
            let _shielded = wallet_lock(&this, id).lock_owned().await;
            if let Some(hold) = removal_hold(&this, &live.manager, &live.appdb, id).await {
                return Err(EngineError::ShieldedSpendHeld(hold));
            }
            let vault = this.vault.clone();
            let token = tokio::task::spawn_blocking(move || {
                vault.redeem_grant(&grant_id, GrantKind::Wipe, Some(&id.0))
            })
            .await??;
            let wipe = move |vault: &Vault| vault.wipe_wallet_secret(&id.0, &token);
            let is_account = this.account_held(id)?.is_some();
            (this.forget_unregistered(&live, id, is_account, wipe)).await?;
            this.erase_removed_rows(&live, id).await;
            Ok(())
        })
        .await
    }

    /// What the app still has of the payments of wallet `id`, before it is added:
    /// those of one whose store was lost may not have been mined yet. `None` for
    /// one it has none of, as of any wallet that is new here. As an open reads
    /// them, and fails where they don't read: their coins would be offered again.
    pub(crate) async fn payments_left(
        &self,
        id: WalletId,
    ) -> Result<Option<StoredSpends>, EngineError> {
        use crate::tx_actions as marks;
        let wallet = id.to_string();
        let any = self.appdb_op(move |db| {
            for prefix in [
                marks::SENT_PREFIX,
                marks::ABANDONED_PREFIX,
                marks::DROPPED_PREFIX,
                marks::DROP_HOLDS_PREFIX,
                crate::restore_gate::RESTORE_HOLD_PREFIX,
            ] {
                if !db.settings_with_prefix_lossy(&wallet, prefix)?.is_empty() {
                    return Ok(true);
                }
            }
            Ok(!db.dp_payment_locks(&wallet)?.is_empty()
                || !db.dp_contact_payouts(&wallet)?.is_empty())
        });
        if !any.await? {
            return Ok(None);
        }
        let live = self.live()?;
        let (persister, appdb) = (Arc::clone(&live.persister), Arc::clone(&live.appdb));
        let store = self.data_dir().join(WALLET_DB_FILE);
        let holds = tokio::task::spawn_blocking(move || {
            marks::finish_marked_abandons(&persister, &appdb, &store, &[id])
        })
        .await??;
        self.hub.note_dropped_holds(holds);
        Ok(Some(self.stored_spends(id).await?))
    }

    /// Once wallet `id` is registered: lists those payments, and holds the
    /// contacts whose payment's result isn't known, as an open does.
    pub(crate) async fn load_payments_left(
        self: &Arc<Self>,
        manager: &crate::session::Manager,
        id: WalletId,
    ) {
        if let Err(e) = self.load_history_for(vec![id]).await {
            tracing::warn!(wallet_id = %id, error = %e, "the history of an added wallet did not load");
            self.hub.history.with_wallet(id, |h| {
                h.load_incomplete = true;
                h.abandoned_unread = true;
            });
        }
        self.refresh_wallet_state(manager, id).await;
        self.load_identity_choices(id).await;
        self.load_payment_locks(id).await;
    }

    async fn require_unlisted(&self, id: WalletId) -> Result<(), EngineError> {
        if self.unlisted_ids().await?.contains(&id) {
            return Ok(());
        }
        Err(match self.vault.has_wallet_secret(&id.0) {
            true => EngineError::WalletAlreadyExists(id.to_string()),
            false => VaultError::NoSecret.into(),
        })
    }

    async fn unlisted_ids(&self) -> Result<BTreeSet<WalletId>, EngineError> {
        let (vault, store) = (self.vault.clone(), self.data_dir().join(WALLET_DB_FILE));
        let (held, stored) = tokio::task::spawn_blocking(move || {
            let held = vault.wallets_held()?;
            let stored = match held.is_empty() {
                true => Vec::new(),
                false => registered_wallet_ids(&store)
                    .map_err(|e| EngineError::Storage(e.to_string()))?,
            };
            Ok::<_, EngineError>((held, stored))
        })
        .await??;
        let mut listed = self.wallets_here()?;
        listed.extend(stored.into_iter().map(WalletId));
        Ok((held.into_iter().map(WalletId))
            .filter(|id| !listed.contains(id))
            .collect())
    }
}
