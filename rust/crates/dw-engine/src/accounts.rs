//! Accounts of a wallet (docs/design/ACCOUNTS.md). Each is a wallet of its
//! own here, whose seed derives from its wallet's (`dw_vault::accounts`).
//! This module adds them, and knows which wallet is an account of which.
//!
//! That link is only ever derived: [`ACCOUNT_OF`] is written when the
//! account's id was derived from the wallet's seed on this device, in the
//! local scope, which no backup carries.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use dw_appdb::{AppDb, local_scope};
use dw_vault::accounts::MAX_ACCOUNT_INDEX;

use crate::compat::ImportedState;
use crate::gate::Lifecycle;
use crate::keys::{AutoBackup, Checked, Origin};
use crate::platform::DashPayStatus;
use crate::{DashNetwork, EngineError, ImportOptions, NetworkSession, WalletId};

/// dw-appdb setting (the account's local scope): `1:<wallet id>:<index>`.
pub(crate) const ACCOUNT_OF: &str = "account.of";
const ACCOUNT_OF_VERSION: &str = "1";
/// dw-appdb setting (the account's local scope): it had permanent evidence of
/// use when it was closed.
const ACCOUNT_USED: &str = "account.used";
/// dw-appdb setting (a wallet's local scope): the user set its birth height,
/// so it no longer says when this device made the wallet.
const BIRTH_EDITED: &str = "account.birth_edited";

/// How many accounts past the last one known to be used there can be: after
/// as many unused ones in a row there are no more, so that "Add account"
/// brings back every one after a restore. Never lowered.
pub const ACCOUNT_GAP: u32 = 3;

/// The wallet an account belongs to, and its number: the wallet itself is the
/// first account and has none, the next is 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccountOf {
    pub wallet_id: WalletId,
    pub index: u32,
}

impl AccountOf {
    fn parse(value: &str) -> Option<Self> {
        let mut parts = value.split(':');
        let (version, wallet, index) = (parts.next()?, parts.next()?, parts.next()?);
        if version != ACCOUNT_OF_VERSION || parts.next().is_some() {
            return None;
        }
        Some(Self {
            wallet_id: wallet.parse().ok()?,
            index: index
                .parse()
                .ok()
                .filter(|i| (1..=MAX_ACCOUNT_INDEX).contains(i))?,
        })
    }

    fn encode(self) -> String {
        format!("{ACCOUNT_OF_VERSION}:{}:{}", self.wallet_id, self.index)
    }
}

/// The name of account `index` until the user gives it one.
pub(crate) fn default_name(index: u32) -> String {
    format!("Account {}", index + 1)
}

pub(crate) fn account_of(db: &AppDb, id: WalletId) -> Result<Option<AccountOf>, EngineError> {
    db.setting(&local_scope(&id.to_string()), ACCOUNT_OF)
        .map(|v| v.as_deref().and_then(AccountOf::parse))
        .map_err(|e| EngineError::Storage(e.to_string()))
}

/// A height before which no account was used: this feature was made then.
pub(crate) fn accounts_from(network: &DashNetwork) -> u32 {
    match network {
        DashNetwork::Mainnet => 2_598_000,
        DashNetwork::Testnet => 1_621_000,
        DashNetwork::Devnet { .. } | DashNetwork::Regtest => 0,
    }
}

impl NetworkSession {
    /// The wallet `id` is an account of, while that one's phrase is here:
    /// without it the account is a wallet of its own. A failed read shows
    /// none.
    pub(crate) fn account_shown(&self, db: &AppDb, id: WalletId) -> Option<AccountOf> {
        (account_of(db, id).ok().flatten())
            .filter(|of| self.vault.has_wallet_mnemonic(&of.wallet_id.0))
    }

    pub(crate) async fn store_account_of(
        &self,
        id: WalletId,
        of: AccountOf,
    ) -> Result<(), EngineError> {
        let scope = local_scope(&id.to_string());
        self.appdb_op(move |db| db.set_setting_durable(&scope, ACCOUNT_OF, Some(&of.encode())))
            .await
    }

    /// The accounts of `wallet` registered here, open or closed, by number.
    pub(crate) fn accounts_of(
        &self,
        wallet: WalletId,
    ) -> Result<Vec<(u32, WalletId)>, EngineError> {
        // Not through `appdb_op`: the tests' first-job hold of a removal is
        // the deletion's.
        let rows = (self.live()?.appdb.local_settings_of_key(ACCOUNT_OF))
            .map_err(|e| EngineError::Storage(e.to_string()))?;
        let registered = self.wallets_here()?;
        let mut accounts: Vec<_> = (rows.into_iter())
            .filter_map(|(id, value)| {
                let of = AccountOf::parse(&value)?;
                Some((of, id.parse::<WalletId>().ok()?))
            })
            .filter(|(of, id)| of.wallet_id == wallet && registered.contains(id))
            .map(|(of, id)| (of.index, id))
            .collect();
        accounts.sort();
        Ok(accounts)
    }

    /// Each account's wallet, whose recovery phrase restores it: whether an
    /// account is backed up is whether that wallet is. Not an account whose
    /// wallet's phrase isn't here: that one goes by its own.
    pub fn account_wallets(&self) -> Result<BTreeMap<WalletId, WalletId>, EngineError> {
        let rows = (self.live()?.appdb.local_settings_of_key(ACCOUNT_OF))
            .map_err(|e| EngineError::Storage(e.to_string()))?;
        Ok((rows.into_iter())
            .filter_map(|(id, value)| Some((id.parse().ok()?, AccountOf::parse(&value)?.wallet_id)))
            .filter(|(_, wallet): &(WalletId, WalletId)| self.vault.has_wallet_mnemonic(&wallet.0))
            .collect())
    }

    /// Every wallet of this network, open or closed.
    fn wallets_here(&self) -> Result<BTreeSet<WalletId>, EngineError> {
        let live = self.live()?;
        Ok((live.manager.list_wallet_ids_blocking().into_iter())
            .chain(live.store.unloaded())
            .map(WalletId)
            .collect())
    }

    /// Adds `wallet`'s next account: the lowest number no wallet here has the
    /// keys of, so one removed before comes back, with its history, and one a
    /// stopped removal left without keys gets them again. Needs the open
    /// vault, as adding a wallet does.
    ///
    /// It is scanned and looked for as a restored wallet is, never taken for
    /// new: another device with the phrase may have used it.
    ///
    /// Errors: `NoAccounts` for a wallet that is an account, or whose phrase
    /// isn't here; `EmptyAccounts` while it would be out of a restore's reach,
    /// or `AccountsNotSynced` while that may only seem so;
    /// `AccountLimit`; those of [`Self::import_wallet`].
    pub async fn add_account(
        self: &Arc<Self>,
        wallet: WalletId,
        name: Option<String>,
    ) -> Result<WalletId, EngineError> {
        crate::store_upgrade::refuse_while_restored(self.data_dir())?;
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            let held = this.wallet_lifecycle.hold().await;
            this.require_wallet(&wallet)?;
            if !this.vault.has_wallet_mnemonic(&wallet.0)
                || account_of(&this.live()?.appdb, wallet)?.is_some()
            {
                return Err(EngineError::NoAccounts);
            }
            let ids = this.account_ids(wallet).await?;
            let registered = this.wallets_here()?;
            let (index, id) = (1..)
                .zip(&ids)
                .find(|(_, id)| !registered.contains(id) || !this.vault.has_wallet_secret(&id.0))
                .ok_or(EngineError::AccountLimit)?;
            let mut used = 0;
            for (below, id) in (1..index).zip(&ids) {
                if this.permanently_used(*id).await? {
                    used = below;
                }
            }
            if index > used + ACCOUNT_GAP {
                for (_, id) in (1..index).zip(&ids).skip(used as usize) {
                    if !this.read_through(*id) {
                        return Err(EngineError::AccountsNotSynced);
                    }
                }
                return Err(EngineError::EmptyAccounts);
            }
            // One that is here without its keys gets them back.
            let here = registered.contains(id);
            if here && this.require_wallet(id).is_err() {
                return Err(EngineError::AccountClosed(id.to_string()));
            }
            let link = !here || this.whole_from(*id).await?;
            this.add_account_at(&held, wallet, index, name, link).await
        })
        .await
    }

    async fn add_account_at(
        self: &Arc<Self>,
        held: &Lifecycle<'_>,
        wallet: WalletId,
        index: u32,
        name: Option<String>,
        link: bool,
    ) -> Result<WalletId, EngineError> {
        let options = Checked::new(ImportOptions {
            birth_height: Some(self.account_birth(wallet).await?),
            name,
            ..Default::default()
        })?;
        let vault = self.vault.clone();
        let secret =
            tokio::task::spawn_blocking(move || vault.account_secret(&wallet.0, index)).await??;
        let state = ImportedState {
            account: link.then_some(AccountOf {
                wallet_id: wallet,
                index,
            }),
            ..Default::default()
        };
        let added = self
            .import_secret_locked(
                held,
                options,
                secret,
                AutoBackup::Schedule,
                Origin::Imported,
                state,
            )
            .await?;
        Ok(added.wallet_id)
    }

    /// Before the user's birth height of `id` is stored.
    pub(crate) async fn note_birth_edited(&self, id: WalletId) -> Result<(), EngineError> {
        let scope = local_scope(&id.to_string());
        self.appdb_op(move |db| db.set_setting_durable(&scope, BIRTH_EDITED, Some("1")))
            .await
    }

    async fn account_ids(&self, wallet: WalletId) -> Result<Vec<WalletId>, EngineError> {
        let vault = self.vault.clone();
        let ids = tokio::task::spawn_blocking(move || vault.account_ids(&wallet.0)).await??;
        Ok(ids.into_iter().map(WalletId).collect())
    }

    /// Where an account's scan starts: [`accounts_from`], or `wallet`'s birth
    /// when this device made the wallet and that is later. A restored or
    /// edited birth is the user's guess.
    async fn account_birth(&self, wallet: WalletId) -> Result<u32, EngineError> {
        let from = accounts_from(&self.network);
        let scope = local_scope(&wallet.to_string());
        let edited = self.appdb_op(move |db| db.setting(&scope, BIRTH_EDITED));
        if edited.await?.is_some() || !self.made_here(wallet).await? {
            return Ok(from);
        }
        let manager = self.manager()?;
        let birth = crate::keys::birth_checkpoint(&manager, wallet).await;
        Ok(from.max(birth.saturating_add(1)))
    }

    /// Whether any later restore finds wallet `id` used, whatever happened
    /// since: a transaction in a ChainLocked block it scans, or an identity
    /// at an index its search reaches.
    /// Not a Shielded note: that a first pass marks one that was spent before
    /// it isn't shown. Of a closed wallet, what was known when it closed.
    async fn permanently_used(&self, id: WalletId) -> Result<bool, EngineError> {
        let scope = local_scope(&id.to_string());
        let noted = self.appdb_op(move |db| db.setting(&scope, ACCOUNT_USED));
        if noted.await?.is_some() {
            return Ok(true);
        }
        let chainlock = self.hub.tracker().chainlock_height();
        let from = accounts_from(&self.network);
        let mined = (self.hub.history).read(&id, |txs| {
            (txs.values()).any(|tx| {
                crate::history::chain_locked(&tx.context, chainlock)
                    && tx.context.block_info().is_some_and(|b| b.height() >= from)
            })
        });
        // Only one that the restore's search gets to from index 0.
        let found = self.identity_summaries(id).unwrap_or_default();
        Ok(mined || crate::platform::takeover::any_restorable(found.iter().map(|i| i.index)))
    }

    /// Whether all that [`Self::permanently_used`] goes by was read for
    /// wallet `id` up to now, so that finding nothing says something. Only
    /// for what a refusal says: nothing is taken for unused on its account.
    fn read_through(&self, id: WalletId) -> bool {
        #[cfg(test)]
        if self.accounts_read.lock().unwrap().contains(&id) {
            return true;
        }
        let tip = {
            let tracker = self.hub.tracker();
            (tracker.scanned_to()).filter(|_| !tracker.peers().is_empty())
        };
        read_to_now(
            tip,
            self.wallet_scan_height(&id),
            self.dashpay_status_of(id).ok().as_ref(),
        )
    }

    /// Before account `id` closes: what [`Self::permanently_used`] knows of
    /// it. A failure leaves it counted as unused, which only refuses more.
    pub(crate) async fn note_account_used(&self, id: WalletId) {
        let noted = async {
            if account_of(&self.live()?.appdb, id)?.is_some() && self.permanently_used(id).await? {
                let scope = local_scope(&id.to_string());
                self.appdb_op(move |db| db.set_setting(&scope, ACCOUNT_USED, Some("1")))
                    .await?;
            }
            Ok::<_, EngineError>(())
        };
        if let Err(e) = noted.await {
            tracing::warn!(wallet_id = %id, error = %e, "could not note whether a closed account was used");
        }
    }

    /// Links a wallet whose seed was just stored with the others here: to
    /// the wallet it is an account of, and to its own accounts, which get
    /// their keys back if they have none. Not one that its wallet's phrase
    /// would not bring back whole ([`Self::whole_from`]).
    pub(crate) async fn link_accounts(self: &Arc<Self>, held: &Lifecycle<'_>, id: WalletId) {
        if let Err(e) = self.link_accounts_of(held, id).await {
            tracing::warn!(wallet_id = %id, error = %e, "could not look for accounts among the wallets here");
        }
    }

    async fn link_accounts_of(
        self: &Arc<Self>,
        held: &Lifecycle<'_>,
        id: WalletId,
    ) -> Result<(), EngineError> {
        let appdb = Arc::clone(&self.live()?.appdb);
        let others: Vec<WalletId> = (self.wallets_here()?.into_iter())
            .filter(|w| *w != id)
            .collect();
        let has_accounts = |w: &WalletId| {
            self.vault.has_wallet_mnemonic(&w.0)
                && account_of(&appdb, *w).is_ok_and(|of| of.is_none())
        };
        if others.is_empty() || !has_accounts(&id) {
            return Ok(());
        }
        for wallet in others.iter().filter(|w| has_accounts(w)) {
            let ids = self.account_ids(*wallet).await?;
            if let Some(index) = (1..).zip(ids).find_map(|(i, a)| (a == id).then_some(i)) {
                if self.whole_from(id).await? {
                    let of = AccountOf {
                        wallet_id: *wallet,
                        index,
                    };
                    self.store_account_of(id, of).await?;
                }
                return Ok(());
            }
        }
        for (index, account) in (1..).zip(self.account_ids(id).await?) {
            if !others.contains(&account) {
                continue;
            }
            // One that fails, as a closed one without keys does, keeps none
            // of the others from theirs.
            if let Err(e) = self.link_account(held, id, index, account).await {
                tracing::warn!(wallet_id = %account, error = %e, "could not link an account to its wallet");
            }
        }
        Ok(())
    }

    /// Links `account`, here as `wallet`'s number `index`, and gives it its
    /// keys back if it has none.
    async fn link_account(
        self: &Arc<Self>,
        held: &Lifecycle<'_>,
        wallet: WalletId,
        index: u32,
        account: WalletId,
    ) -> Result<(), EngineError> {
        if !self.vault.has_wallet_secret(&account.0) {
            let link = self.whole_from(account).await?;
            Box::pin(self.add_account_at(held, wallet, index, None, link)).await?;
        } else if account_of(&self.live()?.appdb, account)?.is_none()
            && self.whole_from(account).await?
        {
            let of = AccountOf {
                wallet_id: wallet,
                index,
            };
            self.store_account_of(account, of).await?;
        }
        Ok(())
    }

    /// Whether a restore of its wallet's phrase would bring account `id` back
    /// with all it has here: it has no accounts of its own, and no
    /// transaction from before [`accounts_from`].
    async fn whole_from(&self, id: WalletId) -> Result<bool, EngineError> {
        let from = accounts_from(&self.network);
        let older = (self.hub.history).read(&id, |txs| {
            (txs.values()).any(|tx| tx.context.block_info().is_some_and(|b| b.height() < from))
        });
        Ok(!older && self.accounts_of(id)?.is_empty())
    }
}

/// [`NetworkSession::read_through`] of the network's `tip` while connected and
/// caught up, a wallet's `scanned` height, and its `status`.
pub(crate) fn read_to_now(
    tip: Option<u32>,
    scanned: Option<u32>,
    status: Option<&DashPayStatus>,
) -> bool {
    tip.is_some_and(|tip| scanned.is_some_and(|height| height >= tip))
        && matches!(
            status,
            Some(
                DashPayStatus::NoIdentity { reason: None }
                    | DashPayStatus::Ready { .. }
                    | DashPayStatus::ContestPending { .. }
            )
        )
}

/// Tests: runs with the step a wallet's removal has just done ("wiped",
/// "deleted") and that wallet.
#[cfg(test)]
pub(crate) static AT_REMOVAL_STEP: std::sync::Mutex<Option<RemovalHook>> =
    std::sync::Mutex::new(None);
#[cfg(test)]
pub(crate) type RemovalHook = Box<dyn Fn(&str, WalletId) + Send>;

#[cfg(test)]
pub(crate) fn removal_step(step: &str, id: WalletId) {
    if let Some(at) = &*AT_REMOVAL_STEP.lock().unwrap_or_else(|e| e.into_inner()) {
        at(step, id);
    }
}
