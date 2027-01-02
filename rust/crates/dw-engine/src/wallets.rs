//! Wallet registry: the wallet list with names and balances, rename and
//! remove (QT-014, QT-021, QT-101, IOS-109/110).
//!
//! The synchronous reads use only in-memory state: names cached from
//! dw-appdb at open, balances and scan heights kept from wallet events, the
//! vault's in-memory record index.

use std::collections::BTreeSet;
use std::sync::Arc;

use dw_vault::GrantKind;

use crate::accounts::AccountOf;
use crate::events::{WalletName, unix_now};
use crate::platform::RevokeCause;
use crate::{EngineError, EngineEvent, NetworkSession, WalletBalances, WalletId};

/// Tests: the next wallet removal of a session on one of these data
/// directories fails to delete the wallet's store.
#[cfg(test)]
pub(crate) static FAIL_DELETE_IN: std::sync::Mutex<Vec<std::path::PathBuf>> =
    std::sync::Mutex::new(Vec::new());

/// Tests: the next wallet removal of a session on one of these data
/// directories fails its app-database transaction, after its store is gone.
#[cfg(test)]
pub(crate) static FAIL_LISTING_IN: std::sync::Mutex<Vec<std::path::PathBuf>> =
    std::sync::Mutex::new(Vec::new());

/// Tests: the next wallet removal of a session on one of these data
/// directories stops once its app rows are gone, before the journal's
/// erase, as a process stopped there would.
#[cfg(test)]
pub(crate) static STOP_BEFORE_ERASE_IN: std::sync::Mutex<Vec<std::path::PathBuf>> =
    std::sync::Mutex::new(Vec::new());

/// Tests: the next load-on-startup write on its own fails: the one after
/// a failed removal transaction, or the one that lists a registered wallet.
#[cfg(test)]
pub(crate) static FAIL_LISTING_RETRY_IN: std::sync::Mutex<Vec<std::path::PathBuf>> =
    std::sync::Mutex::new(Vec::new());

/// Longest wallet name, in characters, after trimming.
pub const MAX_WALLET_NAME: usize = 64;

/// One registered wallet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WalletInfo {
    pub wallet_id: WalletId,
    pub name: String,
    /// User-set custom name, when explicitly chosen; `None` when unnamed or cleared.
    pub custom_name: Option<String>,
    /// Verified DPNS username label of the wallet's main identity, without `.dash`.
    pub dpns_username: Option<String>,
    /// No signing keys are available (the vault holds no seed for it).
    pub watch_only: bool,
    pub trezor: bool,
    /// The vault holds the wallet's recovery phrase.
    pub has_mnemonic: bool,
    /// The wallet this one is a further account of (`accounts.rs`).
    pub account: Option<AccountOf>,
    /// The wallet was imported from a Dash Core wallet that had gone further
    /// than a restore of the recovery phrase scans. A failed read counts as
    /// `true`.
    pub legacy_issued: bool,
    /// The stored address lookahead cannot be read. Any other is one a
    /// restore of the recovery phrase scans with.
    pub raised_lookahead: bool,
    /// Every platform-wallet wallet is an HD wallet.
    pub hd: bool,
    pub birth_height: Option<u32>,
    /// When the wallet was added on this device; `None` for wallets added
    /// before names were stored.
    pub created_at: Option<u64>,
    /// The balance known so far (`WalletBalances::catching_up` until the scan
    /// has processed the birth block, review M-3); `None` before the wallet's
    /// state was first read.
    pub balances: Option<WalletBalances>,
}

/// Whether `name` matches an engine-generated default name (`"Wallet N"` or
/// `"Wallet <id8>"`).
pub(crate) fn is_default_wallet_name(name: &str, id: &WalletId) -> bool {
    if name == "Wallet" || name == default_name_for(id) {
        return true;
    }
    let Some(rest) = name.strip_prefix("Wallet ") else {
        return false;
    };
    !rest.is_empty() && !rest.starts_with('0') && rest.bytes().all(|b| b.is_ascii_digit())
}

/// Reads a wallet's user-set name from `settings_kv`, falling back to `stored_name`
/// for legacy wallets renamed before the custom-name setting was recorded.
pub(crate) fn infer_custom_name(
    db: &dw_appdb::AppDb,
    id: &WalletId,
    stored_name: &str,
) -> Option<String> {
    let explicit = db
        .setting(&id.to_string(), dw_appdb::CUSTOM_WALLET_NAME)
        .ok()
        .flatten()
        .as_deref()
        == Some(stored_name);
    let default = is_default_wallet_name(stored_name, id)
        || crate::accounts::account_of(db, *id)
            .ok()
            .flatten()
            .is_some_and(|of| crate::accounts::default_name(of.index) == stored_name);
    (explicit || !default).then(|| stored_name.to_string())
}

/// A bidi formatting character: the Arabic letter mark, the left-to-right and
/// right-to-left marks, the embeddings and overrides, and the isolates. One in
/// a name can reorder the text the name is shown in.
pub(crate) fn is_bidi_control(c: char) -> bool {
    matches!(
        c,
        '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

/// `name` without its bidi formatting characters.
pub(crate) fn without_bidi_controls(name: &str) -> String {
    name.chars().filter(|c| !is_bidi_control(*c)).collect()
}

/// Trims and checks a wallet name (1–64 characters, no control or bidi
/// formatting characters).
pub(crate) fn validate_name(name: &str) -> Result<String, EngineError> {
    let trimmed = name.trim();
    let n = trimmed.chars().count();
    if n == 0 || n > MAX_WALLET_NAME {
        return Err(EngineError::NameRejected(format!(
            "name must be 1-{MAX_WALLET_NAME} characters after trimming, got {n}"
        )));
    }
    if trimmed
        .chars()
        .any(|c| c.is_control() || is_bidi_control(c))
    {
        return Err(EngineError::NameRejected(
            "name contains control or bidi formatting characters".into(),
        ));
    }
    Ok(trimmed.to_string())
}

impl NetworkSession {
    /// Verified DPNS username label of `id`'s main identity, without `.dash`:
    /// a name it shows, so not the label of a contest still open.
    pub(crate) fn verified_dpns_username(&self, id: &WalletId) -> Option<String> {
        let main_id = match self.dashpay_status_of(*id).ok()? {
            crate::platform::DashPayStatus::Ready { main } => main,
            crate::platform::DashPayStatus::ContestPending { identity, .. } => identity,
            _ => return None,
        };
        let summaries = self.identity_summaries(*id).ok()?;
        let main = summaries.into_iter().find(|s| s.identity == main_id)?;
        if main.unverified || main.names_updating {
            return None;
        }
        main.main_name.and_then(|n| {
            let trimmed = n.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        })
    }

    pub(crate) fn paired_trezor(&self, id: WalletId) -> bool {
        self.live().is_ok_and(|live| {
            live.appdb
                .setting(&id.to_string(), crate::multiwallet::TREZOR_SETTING)
                .is_ok_and(|v| v.as_deref() == Some("1"))
        })
    }

    /// Where the paired Trezor of `id` keeps its account; `None` when that
    /// cannot be read.
    pub(crate) fn paired_trezor_path(&self, id: WalletId) -> Option<String> {
        let live = self.live().ok()?;
        let stored = (live.appdb)
            .setting(&id.to_string(), crate::multiwallet::TREZOR_PATH_SETTING)
            .ok()?;
        stored.or_else(|| {
            let first = dw_hw::AccountPath::first(self.network.core_network());
            first.ok().map(|path| path.to_string())
        })
    }

    fn info_of(&self, id: WalletId) -> WalletInfo {
        let name = self.hub.name_of(&id);
        let state = self.hub.wallet_state(&id);
        let has_secret = self.vault.has_wallet_secret(&id.0);
        let live = self.live();
        let scope = id.to_string();
        WalletInfo {
            wallet_id: id,
            name: name
                .as_ref()
                .map(|n| n.name.clone())
                .unwrap_or_else(|| default_name_for(&id)),
            custom_name: name.as_ref().and_then(|n| n.custom_name.clone()),
            dpns_username: self.verified_dpns_username(&id),
            watch_only: !has_secret,
            trezor: !has_secret && self.paired_trezor(id),
            // A wallet imported from a raw seed has keys but no phrase.
            has_mnemonic: self.vault.has_wallet_mnemonic(&id.0),
            account: (live.as_ref().ok()).and_then(|live| self.account_shown(&live.appdb, id)),
            legacy_issued: live.as_ref().map_or(true, |live| {
                live.appdb
                    .setting(&scope, crate::compat::ISSUED_SETTING)
                    .map_or(true, |v| {
                        v.is_some_and(|v| crate::compat::issued_past_lookahead(&v))
                    })
            }),
            raised_lookahead: live.as_ref().map_or(true, |live| {
                live.appdb
                    .setting(&scope, crate::keys::LOOKAHEAD_SETTING)
                    .map_or(true, |gap| {
                        gap.is_some_and(|gap| crate::keys::parse_lookahead(&gap).is_none())
                    })
            }),
            hd: true,
            birth_height: state.as_ref().map(|s| s.birth_height),
            created_at: name.and_then(|n| n.created_at),
            balances: state.map(|s| s.balances()),
        }
    }

    /// Every registered wallet, in the order they were added (wallets
    /// without a stored name last, by id). In-memory except for the settings reads.
    pub fn wallet_infos(&self) -> Result<Vec<WalletInfo>, EngineError> {
        let _op = self.try_enter()?;
        let manager = self.manager()?;
        let mut infos: Vec<WalletInfo> = manager
            .list_wallet_ids_blocking()
            .into_iter()
            .map(|id| self.info_of(WalletId(id)))
            .collect();
        // Named wallets in the order they were added, then the rest by id.
        let order = |w: &WalletInfo| self.hub.name_of(&w.wallet_id).map(|n| n.order);
        infos.sort_by_key(|w| (order(w).is_none(), order(w), w.wallet_id));
        Ok(infos)
    }

    /// One wallet. In-memory read.
    pub fn wallet_info(&self, id: &WalletId) -> Result<WalletInfo, EngineError> {
        let _op = self.try_enter()?;
        self.require_wallet(id)?;
        Ok(self.info_of(*id))
    }

    /// `WalletNotFound` unless the wallet is registered (wait-free).
    pub(crate) fn require_wallet(&self, id: &WalletId) -> Result<(), EngineError> {
        if self.manager()?.list_wallet_ids_blocking().contains(&id.0) {
            Ok(())
        } else {
            Err(EngineError::WalletNotFound(id.to_string()))
        }
    }

    /// Height up to which the wallet's compact filters have been scanned
    /// (its filter checkpoint). A replay the user cancelled before it was
    /// back counts as scanned only to where it stopped, until a rewind
    /// replays what it skipped. In-memory read.
    pub fn wallet_scan_height(&self, id: &WalletId) -> Option<u32> {
        self.hub.wallet_state(id).map(|s| {
            s.replay_cancelled
                .map_or(s.synced_height, |reached| s.synced_height.min(reached))
        })
    }

    /// Balance buckets known so far (`WalletBalances::catching_up` while the
    /// scan has not reached the birth block); `None` before the wallet's
    /// state was first read. In-memory read.
    pub fn balances(&self, id: &WalletId) -> Result<Option<WalletBalances>, EngineError> {
        let _op = self.try_enter()?;
        self.require_wallet(id)?;
        Ok(self.hub.wallet_state(id).map(|s| s.balances()))
    }

    /// Stores the name and optional user-set custom name of a wallet in dw-appdb and the in-memory cache.
    pub(crate) async fn store_name(
        &self,
        id: WalletId,
        name: String,
        custom_name: Option<String>,
        keep_created_at: Option<u64>,
        persist_custom_setting: bool,
    ) -> Result<(), EngineError> {
        let appdb = self.live()?.appdb;
        let now = unix_now();
        let order = match self.hub.name_of(&id) {
            Some(existing) => existing.order,
            None => self.hub.next_name_order(),
        };
        let stored = name.clone();
        let custom_stored = custom_name.clone();
        let scope = id.to_string();
        tokio::task::spawn_blocking(move || -> dw_appdb::Result<()> {
            if persist_custom_setting {
                appdb.set_wallet_name_with_custom(&scope, &stored, now, custom_stored.as_deref())
            } else {
                appdb.set_wallet_name(&scope, &stored, now)
            }
        })
        .await?
        .map_err(|e| EngineError::Storage(e.to_string()))?;
        self.hub.set_name(
            id,
            WalletName {
                name,
                custom_name,
                // The row keeps its first creation time.
                created_at: Some(keep_created_at.unwrap_or(now)),
                order,
            },
        );
        Ok(())
    }

    /// The default name of the next wallet: "Wallet N", N one more than the
    /// number of registered wallets, skipping names in use.
    pub(crate) fn next_default_name(&self) -> String {
        let count = self
            .manager()
            .map(|m| m.list_wallet_ids_blocking().len())
            .unwrap_or(0);
        let used: Vec<String> = self
            .hub
            .names
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .values()
            .map(|n| n.name.clone())
            .collect();
        (count + 1..)
            .map(|n| format!("Wallet {n}"))
            .find(|n| !used.contains(n))
            .unwrap_or_else(|| "Wallet".into())
    }

    /// The fallback default name when clearing a wallet's user-set name: first unused `"Wallet N"`.
    fn clear_default_name(&self, id: &WalletId) -> String {
        let used: Vec<String> = self
            .hub
            .names
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .filter(|(other, _)| *other != id)
            .map(|(_, n)| n.name.clone())
            .collect();
        (1..)
            .map(|n| format!("Wallet {n}"))
            .find(|n| !used.contains(n))
            .unwrap_or_else(|| default_name_for(id))
    }

    /// Sets or clears a wallet's user-set name (1–64 characters after trimming; empty/whitespace clears it).
    pub async fn rename_wallet(
        self: &Arc<Self>,
        id: WalletId,
        name: String,
    ) -> Result<(), EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            let _lifecycle = this.wallet_lifecycle.hold().await;
            let trimmed = name.trim();
            if trimmed.is_empty() {
                this.require_wallet(&id)?;
                let created_at = this.hub.name_of(&id).and_then(|n| n.created_at);
                let account = crate::accounts::account_of(&this.live()?.appdb, id)?;
                let default_name = match account {
                    Some(of) => crate::accounts::default_name(of.index),
                    None => this.clear_default_name(&id),
                };
                return this
                    .store_name(id, default_name, None, created_at, true)
                    .await;
            }
            let valid = validate_name(&name)?;
            this.require_wallet(&id)?;
            let created_at = this.hub.name_of(&id).and_then(|n| n.created_at);
            this.store_name(id, valid.clone(), Some(valid), created_at, true)
                .await
        })
        .await
    }

    /// Removes a wallet: unloads it, deletes its wallet-state rows, its app
    /// metadata and finally its vault records (IOS-109, QT-101). Needs a
    /// `Wipe` grant, redeemed after the wallet is found. Refused (`Storage`)
    /// before anything changes while the dispatch journal is unavailable,
    /// and (`ShieldedSpendHeld`) while the wallet holds a shielded spend
    /// whose result is not known, as Close Wallet is refused, or has one
    /// stored in a shielded store not opened this session
    /// (`shielded_pool::removal_hold`).
    ///
    /// Deleting the vault records needs a full-scope data key: the vault's,
    /// or the grant's own key when it was issued with the passphrase on a
    /// locked or mixing-only vault. For a wallet with a seed the grant is
    /// checked up front without consuming it, so a locked vault with a grant
    /// that carries no key is refused (`Vault(Locked)`) before anything is
    /// consumed or deleted.
    ///
    /// The vault records go first and fail the removal closed (E0-04
    /// DEC-134): if they cannot be deleted (the vault was locked in the
    /// meantime, a write failed), the call returns that error, the wallet
    /// stays listed and usable, and nothing else of it is removed. The
    /// wallet's leases are revoked and the grant is consumed either way.
    /// Once the seed is gone the removal is committed: a later step's
    /// failure is returned and leaves the wallet without a seed. If its
    /// wallet rows could not be deleted, removing it again finishes the
    /// removal, after a reopen of the session when the wallet manager let it
    /// go. If only its app metadata could not be, the wallet is gone: an
    /// import of it in this session deletes the metadata first, or is
    /// refused (`Storage`) while it cannot, and so does the next lone open
    /// of the app database when the wallet was recorded as removed.
    /// The load-on-startup list loses the wallet in the transaction that
    /// deletes its app metadata; when nothing else would be on it, the first
    /// open wallet (the one the app shows next) is put on it. If that
    /// transaction fails, the list is stored on its own, and kept in memory
    /// even if that fails too (logged).
    /// `WalletRemoved` is
    /// sent once the wallet's rows are gone. The removal holds the wallet's
    /// barrier throughout, so a lease begun meanwhile finds no wallet.
    ///
    /// For a wallet without accounts: one with accounts refuses, as nobody
    /// was told of them ([`Self::remove_wallet_and_accounts`]).
    pub async fn remove_wallet(
        self: &Arc<Self>,
        id: WalletId,
        grant_id: String,
    ) -> Result<(), EngineError> {
        self.remove_wallet_and_accounts(id, grant_id, Vec::new())
            .await
    }

    /// [`Self::remove_wallet`], with the wallet's accounts: before it, under
    /// its grant. A stop in between leaves the wallet, whose phrase holds
    /// them all, and removing it again goes on. An account whose wallet's
    /// phrase isn't here is a wallet of its own, and stays.
    ///
    /// `named`: the accounts the caller told the user of. Any other set than
    /// what is found under the lifecycle lock refuses the removal before
    /// anything changes (`AccountsChanged`; `AccountUnfinished` for one that
    /// isn't in the list, as its addition was stopped), as does an account
    /// that is closed or held (`AccountClosed`, `ShieldedSpendHeld`).
    ///
    /// Locks, in this order, and no other path takes two wallets' of a kind:
    /// the session's admission, the lifecycle, every wallet's Shielded calls
    /// by id, then of one wallet at a time its leases' barrier, its
    /// discoveries and the vault's. Nothing goes, and the grant isn't
    /// redeemed, before all the Shielded ones are held: a call under way is
    /// waited for, and a grant that ran out meanwhile refuses the removal.
    pub async fn remove_wallet_and_accounts(
        self: &Arc<Self>,
        id: WalletId,
        grant_id: String,
        named: Vec<WalletId>,
    ) -> Result<(), EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            // Before its wallet check: an import of the wallet runs wholly
            // before or after the removal (DEC-210 (3b)).
            let _lifecycle = this.wallet_lifecycle.hold().await;
            let live = this.live()?;
            this.require_wallet(&id)?;
            this.require_journal()?;
            if this.vault.has_wallet_secret(&id.0) {
                this.vault
                    .check_grant(&grant_id, GrantKind::Wipe, Some(&id.0))?;
            }
            let mut wipe = Wipe::new(id, grant_id);
            let (accounts, unfinished) = match this.vault.has_wallet_mnemonic(&id.0) {
                true => (this.accounts_of(id)?, this.unfinished_accounts(id).await?),
                false => Default::default(),
            };
            let named: BTreeSet<WalletId> = named.into_iter().collect();
            if let Some((index, _)) = unfinished.iter().find(|(_, a)| !named.contains(a)) {
                return Err(EngineError::AccountUnfinished(*index));
            }
            let found: BTreeSet<WalletId> = (accounts.iter().chain(&unfinished))
                .map(|(_, account)| *account)
                .collect();
            if found != named {
                return Err(EngineError::AccountsChanged);
            }
            for (_, account) in &accounts {
                this.require_wallet(account)
                    .map_err(|_| EngineError::AccountClosed(account.to_string()))?;
            }
            // Shielded calls under way end first and none starts until the
            // removal is done, as for Close Wallet: none stores a spend after
            // the checks below.
            let all: BTreeSet<WalletId> = found.into_iter().chain([id]).collect();
            let mut shielded = Vec::new();
            for id in &all {
                let lock = crate::platform::shielded_pool::wallet_lock(&this, *id);
                shielded.push(lock.lock_owned().await);
            }
            // The wallet's own hold too, before the first account goes.
            for id in all {
                let held = crate::platform::shielded_pool::removal_hold(
                    &this,
                    &live.manager,
                    &live.appdb,
                    id,
                );
                if let Some(hold) = held.await {
                    return Err(EngineError::ShieldedSpendHeld(hold));
                }
            }
            this.end_removals(&live, id, &mut wipe).await?;
            for (_, account) in unfinished {
                this.forget_unfinished(&live, account, &mut wipe).await?;
            }
            for (_, account) in accounts {
                this.remove_one(&live, account, &mut wipe).await?;
            }
            this.remove_one(&live, id, &mut wipe).await
        })
        .await
    }

    /// Deletes the rows that an earlier removal of accounts of `wallet` left
    /// behind: everything else of them is gone, and they are in no list. Only
    /// of an id whose row links it to `wallet` and whose keys aren't here.
    async fn end_removals(
        &self,
        live: &crate::session::Live,
        wallet: WalletId,
        wipe: &mut Wipe,
    ) -> Result<(), EngineError> {
        let left = || self.rows_left.lock().unwrap_or_else(|p| p.into_inner());
        if left().is_empty() {
            return Ok(());
        }
        let here = self.accounts_of(wallet)?;
        let held = self.unfinished_accounts(wallet).await?;
        let ids: Vec<_> = (self.account_rows(wallet)?.into_iter())
            .filter(|account| !here.contains(account) && !held.contains(account))
            .map(|(_, id)| id)
            .filter(|id| left().contains(id))
            .collect();
        for id in ids {
            wipe.token(&self.vault).await?;
            let (persister, appdb) = (Arc::clone(&live.persister), Arc::clone(&live.appdb));
            tokio::task::spawn_blocking(move || {
                use platform_wallet_storage::WalletStorageError::WalletNotFound;
                match persister.delete_wallet(id.0) {
                    Ok(_) | Err(WalletNotFound { .. }) => {}
                    Err(e) => return Err(EngineError::from(e)),
                }
                crate::multiwallet::delete_wallet_listing(&appdb, id, None)
                    .map_err(|e| EngineError::Storage(e.to_string()))
            })
            .await??;
            crate::platform::forget_earlier_payments(self, id);
            left().remove(&id);
        }
        Ok(())
    }

    /// An account that isn't registered: its keys, and then what its addition
    /// stored before it was stopped. Keys without a row would be nobody's, a
    /// row without keys is harmless and goes with the next addition. A paid
    /// proposal it has is kept, as [`Self::remove_one`] does.
    async fn forget_unfinished(
        &self,
        live: &crate::session::Live,
        id: WalletId,
        wipe: &mut Wipe,
    ) -> Result<(), EngineError> {
        let (vault, token) = (self.vault.clone(), wipe.token(&self.vault).await?);
        let (appdb, dir) = (Arc::clone(&live.appdb), self.data_dir().to_path_buf());
        let storage = |e: dw_appdb::AppDbError| EngineError::Storage(e.to_string());
        tokio::task::spawn_blocking(move || {
            let wallet = id.to_string();
            let proposals = appdb.proposals(Some(&wallet)).map_err(storage)?;
            if !proposals.is_empty() {
                let kept: Vec<_> = proposals.iter().map(|p| p.hash).collect();
                appdb.keep_proposals(&wallet, &kept).map_err(storage)?;
            }
            dw_store_upgrade::retire_snapshot_for_wallet_removal(&dir, &id.0)
                .map_err(|e| EngineError::Storage(e.to_string()))?;
            vault.wipe_account_secret(&id.0, &token)?;
            crate::multiwallet::delete_wallet_listing(&appdb, id, None)
                .map_err(|e| EngineError::Storage(e.to_string()))
        })
        .await?
    }

    /// [`Self::remove_wallet`] of one wallet, under the lifecycle lock and its
    /// Shielded one.
    async fn remove_one(
        self: &Arc<Self>,
        live: &crate::session::Live,
        id: WalletId,
        wipe: &mut Wipe,
    ) -> Result<(), EngineError> {
        let this = self;
        // Q86 Q-PURGE C2: a wallet holding a shielded spend whose result
        // is not known is not removed, as the removal would delete the
        // spend's record and its notes' hold; refused before anything of
        // it changes, and checked again below.
        let held =
            crate::platform::shielded_pool::removal_hold(this, &live.manager, &live.appdb, id);
        if let Some(hold) = held.await {
            return Err(EngineError::ShieldedSpendHeld(hold));
        }
        // E0-04 §8.6: the wallet's leases end and its permits drain
        // before anything of it goes.
        let _barrier = this.revoke_wallet(id, RevokeCause::WalletRemoved).await;
        let is_account = wipe.wallet != id;
        let wiped = async {
            // MG-06 D23: a proposal whose fee is paid outlives the removal,
            // or the fee is lost with its object. Its failure fails the
            // removal before anything goes.
            let kept = this.governance().kept_on_removal(id)?;
            if !kept.is_empty() {
                tracing::warn!(wallet_id = %id, proposals = kept.len(), "keeping the paid proposals of a removed wallet");
            }
            // On the blocking pool as the deletion below is, not through
            // `appdb_op`: the tests' first-job hold is the deletion's.
            let (appdb, wallet_id) = (Arc::clone(&live.appdb), id.to_string());
            tokio::task::spawn_blocking(move || appdb.keep_proposals(&wallet_id, &kept)).await??;
            // The grant is redeemed (consumed) before anything is deleted. Its
            // token carries the key of a passphrase grant on a locked vault.
            let token = wipe.token(&this.vault).await?;

            // Its discoveries end first, and none starts until the removal
            // is done: none may keep its master key, or apply what it finds,
            // past the removal (review DP1-05 r1 M3).
            let discoveries = this.platform.recovery.end_discoveries(id).await;
            // Again before the seed goes, now that its leases drained: a hold
            // that came up meanwhile keeps the seed.
            let held =
                crate::platform::shielded_pool::removal_hold(this, &live.manager, &live.appdb, id);
            if let Some(hold) = held.await {
                return Err(EngineError::ShieldedSpendHeld(hold));
            }
            crate::platform::preserve_consumed_proofs(this, id).await?;
            let dir = this.data_dir().to_path_buf();
            tokio::task::spawn_blocking(move || {
                dw_store_upgrade::retire_snapshot_for_wallet_removal(&dir, &id.0)
            })
            .await?
            .map_err(|e| EngineError::Storage(e.to_string()))?;
            // DEC-134: the vault records first; their failure fails the
            // removal closed, before anything else of the wallet goes.
            let vault = this.vault.clone();
            tokio::task::spawn_blocking(move || match is_account {
                true => vault.wipe_account_secret(&id.0, &token),
                false => vault.wipe_wallet_secret(&id.0, &token),
            })
            .await??;
            Ok::<_, EngineError>(discoveries)
        };
        // Until the seed is gone the wallet stays as it was: its leases come back.
        let _discoveries = match wiped.await {
            Ok(discoveries) => discoveries,
            Err(e) => {
                this.spawn_ensure_background();
                return Err(e);
            }
        };
        #[cfg(test)]
        crate::accounts::removal_step("wiped", id);
        // Its gate once more, fail closed (`ShieldedSpendUnresolved`,
        // the seed gone: removing it again finishes the removal).
        (this.platform)
            .remove_from_manager(&this.leases, &live.manager, &live.appdb, id)
            .await?;
        this.hub.forget_wallet(&id);
        this.route_auto.forget_wallet(id);
        this.clear_coinjoin_rounds_history(id);
        this.coin_fences.forget(&id);
        this.platform.forget(&id);
        let (persister, appdb) = (Arc::clone(&live.persister), Arc::clone(&live.appdb));
        let was_listed = (this.startup_list.lock())
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .is_none_or(|list| list.contains(&id));
        let startup = this.startup_list_after_removal(live, id);
        for next in startup.iter().flatten() {
            if live.store.is_unloaded(&next.0)
                && let Err(error) = this.mark_closed(*next).await
            {
                tracing::warn!(wallet_id = %next, %error, "the next start opens it without a look back over its last blocks");
            }
        }
        let stored = startup.clone();
        #[cfg(test)]
        let pause = crate::coins::held_appdb_job();
        #[cfg(test)]
        let fail_delete = crate::keys::take_test_failure(&FAIL_DELETE_IN, this.data_dir());
        #[cfg(test)]
        let fail_listing = crate::keys::take_test_failure(&FAIL_LISTING_IN, this.data_dir());
        let wallet_gone = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let gone = Arc::clone(&wallet_gone);
        let deleted = tokio::task::spawn_blocking(move || -> Result<(), EngineError> {
            #[cfg(test)]
            if let Some(pause) = pause {
                pause.hold();
            }
            #[cfg(test)]
            if fail_delete {
                return Err(EngineError::Storage("test: wallet delete failed".into()));
            }
            persister.delete_wallet(id.0)?;
            gone.store(true, std::sync::atomic::Ordering::SeqCst);
            #[cfg(test)]
            if fail_listing {
                return Err(EngineError::Storage("test: app rows delete failed".into()));
            }
            crate::multiwallet::delete_wallet_listing(&appdb, id, stored.as_ref())
                .map_err(|e| EngineError::Storage(e.to_string()))
        })
        .await;
        if matches!(deleted, Ok(Ok(()))) {
            crate::platform::forget_earlier_payments(this, id);
        }
        if let Some(mut list) = startup {
            // A listed wallet still in the store stays listed, beside
            // the next one: the next start loads it and the removal can
            // be retried, and a later list write keeps it.
            if was_listed && !wallet_gone.load(std::sync::atomic::Ordering::SeqCst) {
                list.insert(id);
            }
            if !matches!(deleted, Ok(Ok(()))) {
                this.store_startup_list(live, &list).await;
            }
            *this.startup_list.lock().unwrap_or_else(|p| p.into_inner()) = Some(list);
        }
        // The wallet has left the manager: a journal write begun before
        // is not admitted from here on, even if a delete failed (review
        // DP2-05 r3 finding 1). An import of it deletes what a failed
        // delete left, or is refused (`AppDb::readmit_wallet`).
        live.tap.forget(&id);
        live.replay.forget(id).await;
        (live.store.forks.followed).set_not_taken_back(id, false);
        if is_account && !matches!(deleted, Ok(Ok(()))) {
            let mut left = this.rows_left.lock().unwrap_or_else(|p| p.into_inner());
            left.insert(id);
        }
        deleted??;
        #[cfg(test)]
        crate::accounts::removal_step("deleted", id);
        this.sink.emit(EngineEvent::WalletRemoved {
            network: this.network.clone(),
            wallet_id: id,
        });
        #[cfg(test)]
        if crate::keys::take_test_failure(&STOP_BEFORE_ERASE_IN, this.data_dir()) {
            return Ok(());
        }
        this.erase_dispatch_rows(id).await;
        let appdb = Arc::clone(&live.appdb);
        match tokio::task::spawn_blocking(move || appdb.clear_deleted_rows()).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                tracing::warn!(error = %e, "a removed wallet's rows are deleted, but not yet cleared from the app database's files")
            }
            Err(e) => {
                tracing::warn!(error = %e, "the app database was not cleared after a wallet's removal")
            }
        }
        Ok(())
    }
}

/// The grant of a removal, redeemed when the first wallet of it needs it.
struct Wipe {
    /// The wallet it was given for.
    wallet: WalletId,
    grant: String,
    token: Option<Arc<dw_vault::GrantToken>>,
}

impl Wipe {
    fn new(wallet: WalletId, grant: String) -> Self {
        Self {
            wallet,
            grant,
            token: None,
        }
    }

    async fn token(
        &mut self,
        vault: &dw_vault::Vault,
    ) -> Result<Arc<dw_vault::GrantToken>, EngineError> {
        if let Some(token) = &self.token {
            return Ok(Arc::clone(token));
        }
        let (vault, grant, wallet) = (vault.clone(), self.grant.clone(), self.wallet);
        let token = tokio::task::spawn_blocking(move || {
            vault.redeem_grant(&grant, GrantKind::Wipe, Some(&wallet.0))
        })
        .await??;
        Ok(Arc::clone(self.token.insert(Arc::new(token))))
    }
}

/// Name shown for a wallet that has no stored name.
fn default_name_for(id: &WalletId) -> String {
    format!("Wallet {}", &id.to_string()[..8])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_trimmed_and_bounded() {
        assert_eq!(validate_name("  Savings ").unwrap(), "Savings");
        assert!(validate_name("   ").is_err());
        assert!(validate_name(&"x".repeat(65)).is_err());
        assert_eq!(validate_name(&"é".repeat(64)).unwrap().chars().count(), 64);
        assert!(validate_name("a\nb").is_err());
    }

    #[test]
    fn bidi_formatting_characters_are_refused() {
        for c in [
            '\u{202A}', '\u{202B}', '\u{202C}', '\u{202D}', '\u{202E}', '\u{2066}', '\u{2067}',
            '\u{2068}', '\u{2069}', '\u{200E}', '\u{200F}', '\u{061C}',
        ] {
            assert!(
                matches!(
                    validate_name(&format!("ab{c}cd")),
                    Err(EngineError::NameRejected(_))
                ),
                "U+{:04X}",
                c as u32
            );
        }
        assert_eq!(validate_name("محفظة").unwrap(), "محفظة");
    }

    #[test]
    fn default_name_detection() {
        let id = WalletId([0xaa; 32]);
        assert!(is_default_wallet_name("Wallet 1", &id));
        assert!(is_default_wallet_name("Wallet 42", &id));
        assert!(is_default_wallet_name("Wallet aaaaaaaa", &id));
        assert!(!is_default_wallet_name("Wallet 0", &id));
        assert!(!is_default_wallet_name("Wallet 01", &id));
        assert!(!is_default_wallet_name("Main", &id));
        assert!(is_default_wallet_name("Wallet", &id));
    }
}
