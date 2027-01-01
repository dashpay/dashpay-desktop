//! Receive addresses and payment requests (QT-081…085, QT-096,
//! IOS-053…055).
//!
//! Core addresses come from the BIP44 account 0 address pools, which key-wallet
//! keeps filled to the gap limit past the highest used address. An address
//! counts as *issued* once it was handed out by `next_receive_address` or a
//! payment request: those are stored in dw-appdb's address book with purpose
//! `receive`, so issuance survives restarts and never repeats an address.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use dashcore::Address;
use dw_appdb::{AppDbError, BookPurpose, LabelKind};
use dw_uri::core::{SendCoinsRecipient, format_request_uri};
use dw_uri::keyio::{AddressKind, classify_address};
use key_wallet::managed_account::address_pool::{AddressPool, AddressState};
use key_wallet::managed_account::managed_account_ref::ManagedAccountRef;
use key_wallet::managed_account::managed_account_trait::ManagedAccountTrait;
use key_wallet::managed_account::managed_account_type::ManagedAccountType;
use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;
use key_wallet::{AccountType, KeySource, account::StandardAccountType};

use crate::events::unix_now;
use crate::history::AddressChain;
use crate::{EngineError, NetworkSession, WalletId};

/// Dash Core `MAX_MONEY` (21 million DASH) in duffs.
const MAX_MONEY: u64 = 21_000_000 * 100_000_000;

/// dw-appdb setting (wallet scope) of "Include my username in payment
/// requests" (DP3-03b): `"0"` is off, absent (the default) is off; `"1"` is on; anything
/// else is corrupt, which the URIs read as off.
pub(crate) const USERNAME_IN_REQUESTS_KEY: &str = "dashpay.username_in_requests";

/// One lock per wallet between "Include my username in payment requests"
/// and the URIs that carry the username (DP3-03b D20): a URI is made under
/// the read side, from the setting's read through the name's to the URI;
/// a change of the setting takes the write side. After turning it off, the
/// Receive QR and requests with an unset override omit the name. A request
/// saved with `Some(true)` keeps its explicit opt-in; `Some(false)` omits it.
#[derive(Default)]
pub(crate) struct UsernameGate {
    /// Never pruned: one empty lock per wallet seen, bounded by the wallets.
    locks: std::sync::Mutex<HashMap<WalletId, Arc<tokio::sync::RwLock<()>>>>,
    /// Tests: holds the next username read after its setting read.
    #[cfg(test)]
    pub(crate) pause_name_read: std::sync::Mutex<Option<Arc<crate::coins::TestPause>>>,
}

impl UsernameGate {
    fn lock(&self, wallet: WalletId) -> Arc<tokio::sync::RwLock<()>> {
        let mut locks = self.locks.lock().unwrap_or_else(|p| p.into_inner());
        Arc::clone(locks.entry(wallet).or_default())
    }

    async fn read(&self, wallet: WalletId) -> tokio::sync::OwnedRwLockReadGuard<()> {
        self.lock(wallet).read_owned().await
    }

    async fn write(&self, wallet: WalletId) -> tokio::sync::OwnedRwLockWriteGuard<()> {
        self.lock(wallet).write_owned().await
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddressInfo {
    pub address: String,
    pub chain: AddressChain,
    pub index: u32,
    /// e.g. `m/44'/1'/0'/0/7`.
    pub derivation_path: String,
    /// Has received funds at least once.
    pub used: bool,
    pub label: Option<String>,
    /// Current balance held by this address.
    pub balance: Option<u64>,
    /// Wallet transactions paying to or spending from this address.
    pub tx_count: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AddressFilter {
    pub chain: Option<AddressChain>,
    pub used: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceivePool {
    Dash,
    Platform,
    Shielded,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceiveRequest {
    pub pool: ReceivePool,
    pub include_username: Option<bool>,
    pub id: u64,
    pub created_at: u64,
    pub address: String,
    pub amount: Option<u64>,
    pub label: Option<String>,
    pub message: Option<String>,
    /// The wallet's DashPay username, as `uri` carries it (DP3-03): read
    /// with the request, not stored with it.
    pub username: Option<String>,
    pub uri: String,
}

/// One pool address with what the list needs.
#[derive(Debug, Clone)]
struct PoolAddress {
    address: Address,
    chain: AddressChain,
    index: u32,
    path: String,
    state: AddressState,
}

/// Snapshot of the BIP44 account 0 pools and per-address balances.
struct PoolView {
    addresses: Vec<PoolAddress>,
    balances: HashMap<Address, u64>,
}

/// The first receiving address free to hand out: no transaction paid it
/// and it is not held reserved.
fn current_receiving<'v>(
    view: &'v PoolView,
    except: &BTreeSet<String>,
) -> Result<&'v PoolAddress, EngineError> {
    view.addresses
        .iter()
        .filter(|a| {
            a.chain == AddressChain::Receiving
                && matches!(a.state, AddressState::Available)
                && !except.contains(&a.address.to_string())
        })
        .min_by_key(|a| a.index)
        .ok_or(EngineError::GapLimit)
}

/// The addresses of `pool`, at the paths the paired Trezor of `device` has them.
fn pool_addresses(
    pool: &AddressPool,
    chain: AddressChain,
    device: Option<&dw_hw::AccountPath>,
    network: dashcore::Network,
) -> Vec<PoolAddress> {
    pool.addresses()
        .values()
        .map(|a| PoolAddress {
            address: a.address.clone(),
            chain,
            index: a.index,
            path: match device {
                Some(device) => device.on_device(a.path.clone(), network).to_string(),
                None => a.path.to_string(),
            },
            state: a.state,
        })
        .collect()
}

/// Whether `pool`, or its next [`SEARCH_WINDOW`](crate::restore::SEARCH_WINDOW)
/// addresses, hold one `is` accepts.
pub(crate) async fn pool_owns(
    mut pool: AddressPool,
    source: KeySource,
    is: impl Fn(&Address) -> bool + Send + 'static,
) -> Result<bool, EngineError> {
    if pool.addresses().values().any(|a| is(&a.address)) {
        return Ok(true);
    }
    let ahead = tokio::task::spawn_blocking(move || {
        pool.generate_addresses(crate::restore::SEARCH_WINDOW, &source)
            .map(|next| next.iter().any(|a| is(&a.address)))
    });
    ahead.await?.map_err(|e| EngineError::Wallet(e.to_string()))
}

/// Builds the `dash:` URI of a request (dash-qt `formatBitcoinURI`, then
/// iOS's `user=`).
fn request_uri(
    address: &str,
    amount: Option<u64>,
    label: Option<&str>,
    message: Option<&str>,
    username: Option<&str>,
) -> String {
    let info = SendCoinsRecipient {
        address: address.to_string(),
        label: label.unwrap_or_default().to_string(),
        message: message.unwrap_or_default().to_string(),
        amount: amount.and_then(|a| i64::try_from(a).ok()).unwrap_or(0),
    };
    format_request_uri(&info, username)
}

impl NetworkSession {
    /// key-wallet still marks an issued address available until it receives a payment.
    pub(crate) async fn issued_receive_addresses(
        &self,
        wallet: WalletId,
    ) -> Result<BTreeSet<String>, EngineError> {
        let appdb = self.live()?.appdb;
        let wallet = wallet.to_string();
        tokio::task::spawn_blocking(move || -> Result<BTreeSet<String>, dw_appdb::AppDbError> {
            let mut issued = appdb
                .address_book(&wallet, Some(BookPurpose::Receive))?
                .into_iter()
                .map(|entry| entry.address)
                .collect::<BTreeSet<_>>();
            issued.extend(
                appdb
                    .receive_requests(&wallet)?
                    .into_iter()
                    .map(|request| request.address),
            );
            Ok(issued)
        })
        .await?
        .map_err(|e| EngineError::Storage(e.to_string()))
    }

    pub(crate) async fn core_tip_addresses(
        &self,
        wallet: WalletId,
    ) -> Result<HashSet<String>, EngineError> {
        let scope = dw_appdb::local_scope(&wallet.to_string());
        let mut tips: HashSet<String> = self
            .appdb_op(move |db| {
                Ok(db
                    .settings_with_prefix(&scope, "tip.core/")?
                    .into_iter()
                    .map(|(_, a)| a)
                    .collect())
            })
            .await?;
        let manager = self.manager()?;
        let wm = manager.wallet_manager_arc();
        let wm = wm.read().await;
        let info = wm
            .get_wallet_info(&wallet.0)
            .ok_or_else(|| EngineError::WalletNotFound(wallet.to_string()))?;
        for identity in info.identity_manager.wallet_managed_identities(&wallet.0) {
            if let Some(bytes) = identity
                .dashpay()
                .profile
                .as_ref()
                .and_then(|p| p.core_payment_address.as_deref())
                && let Some(address) = platform_wallet::profile_payment_address_to_string(
                    platform_wallet::ProfilePaymentAddressKind::Core,
                    bytes,
                    self.network.core_network(),
                )
            {
                tips.insert(address);
            }
        }
        Ok(tips)
    }

    /// Whether `address` is the wallet's: in an account of its own, or up to
    /// [`SEARCH_WINDOW`](crate::restore::SEARCH_WINDOW) past the BIP44 account
    /// 0's receiving pool. `None` until this wallet is scanned as far as Core
    /// is: the pool of a wallet restored from its phrase only then reaches
    /// what was handed out. The scan's height is read first and the wallet's
    /// own checkpoint under the lock the pool is copied under, which a commit
    /// or a rewind of either also takes, so the copy covers that height.
    pub(crate) async fn owns_core_address(
        &self,
        wallet: WalletId,
        address: &str,
    ) -> Result<Option<bool>, EngineError> {
        let address = address
            .parse::<Address<dashcore::address::NetworkUnchecked>>()
            .map_err(|e| EngineError::InvalidArgument(format!("address: {e}")))?
            .require_network(self.network.core_network())
            .map_err(|e| EngineError::InvalidArgument(format!("address: {e}")))?;
        let scanned_to = self.core_scanned_to();
        let (pool, source) = {
            let manager = self.manager()?;
            let wm = manager.wallet_manager_arc();
            let wm = wm.read().await;
            let (core, info) = wm
                .get_wallet_and_info(&wallet.0)
                .ok_or_else(|| EngineError::WalletNotFound(wallet.to_string()))?;
            let mine = (info.core_wallet.accounts.all_accounts().into_iter())
                .map(|a| match a {
                    ManagedAccountRef::Funds(f) => f.managed_account_type(),
                    ManagedAccountRef::Keys(k) => k.managed_account_type(),
                })
                .filter(|t| !t.is_contact_owned())
                .any(|t| t.contains_address(&address));
            if mine {
                return Ok(Some(true));
            }
            if scanned_to.is_none_or(|height| info.core_wallet.synced_height() < height) {
                return Ok(None);
            }
            let source = core.key_source_for_account(AccountType::Standard {
                index: key_wallet::ChildIndex::ZERO,
                standard_account_type: StandardAccountType::BIP44Account,
            });
            let account = info
                .core_wallet
                .accounts
                .standard_bip44_accounts
                .get(&key_wallet::ChildIndex::ZERO);
            match account.map(|a| a.managed_account_type()) {
                Some(ManagedAccountType::Standard {
                    external_addresses, ..
                }) => (external_addresses.clone(), source),
                _ => return Ok(None),
            }
        };
        pool_owns(pool, source, move |a| *a == address)
            .await
            .map(Some)
    }

    fn core_scanned_to(&self) -> Option<u32> {
        #[cfg(test)]
        if let Some(synced) = *self.hub.restore.core_synced.lock().unwrap() {
            return synced.then_some(0);
        }
        self.hub.tracker().scanned_to()
    }

    async fn pool_view(&self, wallet: WalletId) -> Result<PoolView, EngineError> {
        // A damaged path stops the device, not receiving.
        let device = self.trezor_path(wallet).await.ok().flatten();
        let network = self.network.core_network();
        let manager = self.manager()?;
        let wm = manager.wallet_manager_arc();
        let wm = wm.read().await;
        let info = wm
            .get_wallet_info(&wallet.0)
            .ok_or_else(|| EngineError::WalletNotFound(wallet.to_string()))?;
        let account = info
            .core_wallet
            .accounts
            .standard_bip44_accounts
            .get(&key_wallet::ChildIndex::ZERO)
            .ok_or_else(|| EngineError::Wallet("wallet has no BIP44 account 0".into()))?;
        let mut addresses = Vec::new();
        if let ManagedAccountType::Standard {
            external_addresses,
            internal_addresses,
            ..
        } = account.managed_account_type()
        {
            addresses.extend(pool_addresses(
                external_addresses,
                AddressChain::Receiving,
                device.as_ref(),
                network,
            ));
            addresses.extend(pool_addresses(
                internal_addresses,
                AddressChain::Change,
                device.as_ref(),
                network,
            ));
        }
        // An excluded coin (`crate::withhold`) counts in no balance.
        let excluded = self.hub.excluded_coins(wallet, &info.core_wallet);
        let mut balances: HashMap<Address, u64> = HashMap::new();
        for utxo in (account.utxos.values()).filter(|u| !excluded.contains_key(&u.outpoint)) {
            *balances.entry(utxo.address.clone()).or_default() += utxo.txout.value;
        }
        Ok(PoolView {
            addresses,
            balances,
        })
    }

    /// Txs per address (outputs paying it plus known inputs spending from it).
    fn tx_counts(&self, wallet: &WalletId) -> HashMap<String, u32> {
        let network = self.network.core_network();
        let mut counts: HashMap<String, u32> = HashMap::new();
        for entry in self.hub.history.snapshot(wallet).values() {
            let mut touched: HashSet<String> = entry
                .tx
                .output
                .iter()
                .filter_map(|o| Address::from_script(&o.script_pubkey, network).ok())
                .map(|a| a.to_string())
                .collect();
            touched.extend(entry.own_inputs.values().map(|(_, a)| a.to_string()));
            for a in touched {
                *counts.entry(a).or_default() += 1;
            }
        }
        counts
    }

    fn address_info(
        &self,
        a: &PoolAddress,
        view: &PoolView,
        labels: &HashMap<String, String>,
        counts: &HashMap<String, u32>,
    ) -> AddressInfo {
        let text = a.address.to_string();
        AddressInfo {
            label: labels.get(&text).cloned(),
            tx_count: counts.get(&text).copied().unwrap_or(0),
            balance: Some(view.balances.get(&a.address).copied().unwrap_or(0)),
            used: matches!(a.state, AddressState::Used),
            chain: a.chain,
            index: a.index,
            derivation_path: a.path.clone(),
            address: text,
        }
    }

    async fn address_labels(
        &self,
        wallet: WalletId,
    ) -> Result<HashMap<String, String>, EngineError> {
        let appdb = self.live()?.appdb;
        tokio::task::spawn_blocking(move || appdb.labels(&wallet.to_string(), LabelKind::Address))
            .await?
            .map(|v| v.into_iter().collect())
            .map_err(|e| EngineError::Storage(e.to_string()))
    }

    /// Addresses of the BIP44 account (QT-096), by chain then index.
    pub async fn addresses(
        self: &Arc<Self>,
        wallet: WalletId,
        filter: AddressFilter,
    ) -> Result<Vec<AddressInfo>, EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            let view = this.pool_view(wallet).await?;
            let labels = this.address_labels(wallet).await?;
            let counts = this.tx_counts(&wallet);
            let mut out: Vec<AddressInfo> = view
                .addresses
                .iter()
                .map(|a| this.address_info(a, &view, &labels, &counts))
                .filter(|a| filter.chain.is_none_or(|c| c == a.chain))
                .filter(|a| filter.used.is_none_or(|u| u == a.used))
                .collect();
            out.sort_by_key(|a| (a.chain == AddressChain::Change, a.index));
            Ok(out)
        })
        .await
    }

    /// The first unused receiving address (IOS-053). Re-queried after
    /// `HistoryChanged`: once paid, the next one becomes current.
    pub async fn current_receive_address(
        self: &Arc<Self>,
        wallet: WalletId,
    ) -> Result<AddressInfo, EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            let view = this.pool_view(wallet).await?;
            let issued = this.issued_receive_addresses(wallet).await?;
            let mut except = issued;
            except.extend(this.core_tip_addresses(wallet).await?);
            let current = current_receiving(&view, &except)?;
            let labels = this.address_labels(wallet).await?;
            Ok(this.address_info(current, &view, &labels, &this.tx_counts(&wallet)))
        })
        .await
    }

    /// [`Self::current_receive_address`]'s address alone, for a caller
    /// already inside the session (release 0.1: "Move to Dash wallet" pays
    /// it), passing over the addresses `except` names (#1006: the exit of a
    /// held cancel pays one no withdrawal at its inputs pays).
    pub(crate) async fn current_receiving_address(
        &self,
        wallet: WalletId,
        except: &BTreeSet<String>,
    ) -> Result<Address, EngineError> {
        let view = self.pool_view(wallet).await?;
        let mut except = except.clone();
        except.extend(self.issued_receive_addresses(wallet).await?);
        except.extend(self.core_tip_addresses(wallet).await?);
        Ok(current_receiving(&view, &except)?.address.clone())
    }

    /// Whether `address` is one of the wallet's BIP44 account 0 receiving
    /// addresses (a quote's destination, release 0.1).
    pub(crate) async fn is_receiving_address(
        &self,
        wallet: WalletId,
        address: &Address,
    ) -> Result<bool, EngineError> {
        let view = self.pool_view(wallet).await?;
        Ok(view
            .addresses
            .iter()
            .any(|a| a.chain == AddressChain::Receiving && a.address == *address))
    }

    /// Issues a fresh receiving address: unused, not reserved by
    /// key-wallet, different from [`Self::current_receive_address`], and never
    /// issued before. Stored as a `receive` address-book entry with `label`
    /// (dash-qt `getNewDestination(label)`, QT-081). `GapLimit` when every
    /// other address inside the gap is already issued.
    pub async fn next_receive_address(
        self: &Arc<Self>,
        wallet: WalletId,
        label: Option<String>,
    ) -> Result<AddressInfo, EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            this.issue_address(wallet, label).await
        })
        .await
    }

    pub(crate) async fn issue_address(
        &self,
        wallet: WalletId,
        label: Option<String>,
    ) -> Result<AddressInfo, EngineError> {
        let _issue = self.address_issue.lock().await;
        let view = self.pool_view(wallet).await?;
        let fresh = self.fresh_address(wallet, &view).await?;
        let appdb = self.live()?.appdb;
        let w = wallet.to_string();
        let text = fresh.address.to_string();
        let stored_label = label.clone().unwrap_or_default();
        let addr = text.clone();
        tokio::task::spawn_blocking(move || {
            appdb.upsert_book_entry(&w, &addr, BookPurpose::Receive, &stored_label, unix_now())
        })
        .await?
        .map_err(|e| EngineError::Storage(e.to_string()))?;
        let mut labels = HashMap::new();
        if let Some(l) = label.filter(|l| !l.is_empty()) {
            labels.insert(text, l);
        }
        Ok(self.address_info(&fresh, &view, &labels, &self.tx_counts(&wallet)))
    }

    pub(crate) async fn core_tip_address(
        &self,
        wallet: WalletId,
        confirm: Option<&str>,
    ) -> Result<String, EngineError> {
        let _issue = self.address_issue.lock().await;
        let view = self.pool_view(wallet).await?;
        let fresh = self.fresh_address(wallet, &view).await?;
        let address = fresh.address.to_string();
        if confirm == Some(&address) {
            let scope = dw_appdb::local_scope(&wallet.to_string());
            let key = format!("tip.core/{}", fresh.index);
            let value = address.clone();
            self.appdb_op(move |db| db.set_setting_durable(&scope, &key, Some(&value)))
                .await?;
        }
        Ok(address)
    }

    async fn fresh_address(
        &self,
        wallet: WalletId,
        view: &PoolView,
    ) -> Result<PoolAddress, EngineError> {
        let mut issued = self.issued_receive_addresses(wallet).await?;
        issued.extend(self.core_tip_addresses(wallet).await?);
        let current = current_receiving(view, &issued)?;
        issued.insert(current.address.to_string());
        let fresh = current_receiving(view, &issued)?;
        Ok(fresh.clone())
    }

    /// Picks a BIP44 receive address for a Return to Core chunk: prefers a
    /// freshly issued unused address ([`Self::issue_address`]), and when the
    /// receive gap limit is already full of issued-but-unused addresses, falls
    /// back to an available receiving address not already used in this sweep
    /// (preferring one without an open payment request).
    pub(crate) async fn return_receive_address(
        &self,
        wallet: WalletId,
        used_in_sweep: &HashSet<Address>,
    ) -> Result<Address, EngineError> {
        match self.issue_address(wallet, None).await {
            Ok(info) => {
                let addr = info
                    .address
                    .parse::<dashcore::Address<dashcore::address::NetworkUnchecked>>()
                    .map_err(|e| EngineError::Internal(format!("issued address: {e}")))?
                    .require_network(self.network.core_network())
                    .map_err(|e| EngineError::Internal(format!("issued address network: {e}")))?;
                if !used_in_sweep.contains(&addr) {
                    return Ok(addr);
                }
            }
            Err(EngineError::GapLimit) => {}
            Err(e) => return Err(e),
        }
        let view = self.pool_view(wallet).await?;
        let tips = self.core_tip_addresses(wallet).await?;
        let appdb = self.live()?.appdb;
        let w = wallet.to_string();
        let requested: HashSet<String> = tokio::task::spawn_blocking(move || {
            appdb
                .receive_requests(&w)
                .map(|rs| rs.into_iter().map(|r| r.address).collect())
        })
        .await?
        .map_err(|e| EngineError::Storage(e.to_string()))?;
        let mut available: Vec<&PoolAddress> = view
            .addresses
            .iter()
            .filter(|a| {
                a.chain == AddressChain::Receiving
                    && matches!(a.state, AddressState::Available)
                    && !used_in_sweep.contains(&a.address)
                    && !tips.contains(&a.address.to_string())
            })
            .collect();
        available.sort_by_key(|a| a.index);
        let picked = available
            .iter()
            .find(|a| !requested.contains(&a.address.to_string()))
            .or_else(|| available.first())
            .copied()
            .ok_or(EngineError::GapLimit)?;
        Ok(picked.address.clone())
    }

    /// Stores a payment request on a freshly issued address (QT-081/082).
    /// An amount of 0 means "any amount", as in dash-qt.
    pub async fn create_receive_request(
        self: &Arc<Self>,
        wallet: WalletId,
        amount: Option<u64>,
        label: Option<String>,
        message: Option<String>,
    ) -> Result<ReceiveRequest, EngineError> {
        self.create_receive_request_with_username(wallet, amount, label, message, None)
            .await
    }

    /// Stores a per-request choice; `None` follows the wallet setting.
    pub async fn create_receive_request_with_username(
        self: &Arc<Self>,
        wallet: WalletId,
        amount: Option<u64>,
        label: Option<String>,
        message: Option<String>,
        include_username: Option<bool>,
    ) -> Result<ReceiveRequest, EngineError> {
        self.create_receive_request_in_pool(
            wallet,
            ReceivePool::Dash,
            amount,
            label,
            message,
            include_username,
        )
        .await
    }

    pub async fn create_receive_request_in_pool(
        self: &Arc<Self>,
        wallet: WalletId,
        pool: ReceivePool,
        amount: Option<u64>,
        label: Option<String>,
        message: Option<String>,
        include_username: Option<bool>,
    ) -> Result<ReceiveRequest, EngineError> {
        let amount = amount.filter(|a| *a > 0);
        if amount.is_some_and(|a| a > MAX_MONEY) {
            return Err(EngineError::InvalidArgument(
                "amount above the maximum supply".into(),
            ));
        }
        let (destination, include_username) = match pool {
            ReceivePool::Dash => (None, include_username),
            ReceivePool::Platform => {
                let address = self
                    .dashpay(wallet)
                    .platform_receive_address()
                    .await
                    .map_err(|error| EngineError::Wallet(error.to_string()))?;
                (Some(address.address), include_username)
            }
            ReceivePool::Shielded => {
                let address = self
                    .dashpay(wallet)
                    .shielded_new_address()
                    .await
                    .map_err(|error| EngineError::Wallet(error.to_string()))?;
                (Some(address.address), Some(false))
            }
        };
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            this.require_wallet(&wallet)?;
            let label = label.filter(|l| !l.is_empty());
            let message = message.filter(|m| !m.is_empty());
            let destination = match destination {
                Some(address) => address,
                None => this.issue_address(wallet, label.clone()).await?.address,
            };
            let appdb = this.live()?.appdb;
            let created_at = unix_now();
            let (address, l, m) = (destination.clone(), label.clone(), message.clone());
            let id = tokio::task::spawn_blocking(move || {
                appdb.add_receive_request_with_username(
                    &wallet.to_string(),
                    created_at,
                    &address,
                    amount,
                    l.as_deref(),
                    m.as_deref(),
                    include_username,
                )
            })
            .await?
            .map_err(|e| EngineError::Storage(e.to_string()))?;
            let _gate = this.username_gate.read(wallet).await;
            let username = this.request_username(wallet, include_username).await;
            Ok(ReceiveRequest {
                pool,
                include_username,
                id: u64::try_from(id)
                    .map_err(|_| EngineError::Internal(format!("request id {id}")))?,
                created_at,
                uri: request_uri(
                    &destination,
                    amount,
                    label.as_deref(),
                    message.as_deref(),
                    username.as_deref(),
                ),
                address: destination,
                amount,
                label,
                message,
                username,
            })
        })
        .await
    }

    /// Stored requests, newest first (QT-083).
    pub async fn receive_requests(
        self: &Arc<Self>,
        wallet: WalletId,
    ) -> Result<Vec<ReceiveRequest>, EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            this.require_wallet(&wallet)?;
            let appdb = this.live()?.appdb;
            let rows =
                tokio::task::spawn_blocking(move || appdb.receive_requests(&wallet.to_string()))
                    .await?
                    .map_err(|e| EngineError::Storage(e.to_string()))?;
            let _gate = this.username_gate.read(wallet).await;
            let default_username = this.username_of(wallet).await;
            let explicit_username = if rows.iter().any(|r| r.include_username == Some(true)) {
                this.request_username(wallet, Some(true)).await
            } else {
                None
            };
            Ok(rows
                .into_iter()
                .filter_map(|r| {
                    let username = match r.include_username {
                        Some(true) => explicit_username.clone(),
                        Some(false) => None,
                        None => default_username.clone(),
                    };
                    Some(ReceiveRequest {
                        pool: match classify_address(&r.address, this.network.core_network()) {
                            AddressKind::Platform(_) => ReceivePool::Platform,
                            AddressKind::Shielded(_) => ReceivePool::Shielded,
                            AddressKind::Core(_) | AddressKind::Invalid(_) => ReceivePool::Dash,
                        },
                        include_username: r.include_username,
                        id: u64::try_from(r.id).ok()?,
                        created_at: r.created_at,
                        uri: request_uri(
                            &r.address,
                            r.amount,
                            r.label.as_deref(),
                            r.message.as_deref(),
                            username.as_deref(),
                        ),
                        address: r.address,
                        amount: r.amount,
                        label: r.label,
                        message: r.message,
                        username,
                    })
                })
                .collect())
        })
        .await
    }

    /// The username the Receive screen's QR carries as `user=` (IOS-055,
    /// DP3-03): the main name of the wallet's main DashPay identity. `None`
    /// without one, while a sync pass holds the names, while Platform's
    /// state cannot be read, or while [`Self::username_in_requests`] is off:
    /// the QR is then a plain Core one.
    pub async fn receive_username(
        self: &Arc<Self>,
        wallet: WalletId,
    ) -> Result<Option<String>, EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            this.require_wallet(&wallet)?;
            Ok(this.read_username(wallet).await.1)
        })
        .await
    }

    /// The username the wallet's URIs carry, with the read side of its
    /// [`UsernameGate`] (D20): the caller makes its URIs before dropping it.
    /// The name is [`Self::receive_username`]'s: `None` while
    /// [`Self::username_in_requests`] is off or cannot be read, and never an
    /// error, as without it the URI is a plain Core one. The identity read
    /// touches the database, so it runs off the runtime's threads.
    async fn read_username(
        self: &Arc<Self>,
        wallet: WalletId,
    ) -> (tokio::sync::OwnedRwLockReadGuard<()>, Option<String>) {
        let gate = self.username_gate.read(wallet).await;
        (gate, self.username_of(wallet).await)
    }

    async fn username_of(self: &Arc<Self>, wallet: WalletId) -> Option<String> {
        if !self.username_in_requests_of(wallet).await.ok()? {
            return None;
        }
        #[cfg(test)]
        crate::coins::pause_at(&self.username_gate.pause_name_read).await;
        let this = Arc::clone(self);
        (tokio::task::spawn_blocking(move || this.main_username(wallet)).await).ok()?
    }

    async fn request_username(
        self: &Arc<Self>,
        wallet: WalletId,
        included: Option<bool>,
    ) -> Option<String> {
        match included {
            None => self.username_of(wallet).await,
            Some(false) => None,
            Some(true) => {
                let this = Arc::clone(self);
                tokio::task::spawn_blocking(move || this.main_username(wallet))
                    .await
                    .ok()?
            }
        }
    }

    /// "Include my username in payment requests" (DP3-03b, DP3-02 D21):
    /// The default for [`Self::receive_username`] and requests without an explicit
    /// choice. Stored per wallet in this network's app.sqlite; per-request
    /// choices override it when a stored request is read.
    pub async fn username_in_requests(
        self: &Arc<Self>,
        wallet: WalletId,
    ) -> Result<bool, EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            this.require_wallet(&wallet)?;
            this.username_in_requests_of(wallet).await
        })
        .await
    }

    /// Turns [`Self::username_in_requests`] on or off for one wallet. Waits
    /// for URIs being made with the wallet default (D20).
    pub async fn set_username_in_requests(
        self: &Arc<Self>,
        wallet: WalletId,
        on: bool,
    ) -> Result<(), EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            // A removal waits for the write, so it never lands on the wallet
            // a re-import brings back, which starts off (D21).
            let _lifecycle = this.wallet_lifecycle.hold().await;
            this.require_wallet(&wallet)?;
            let _gate = this.username_gate.write(wallet).await;
            let scope = wallet.to_string();
            this.appdb_op(move |db| {
                db.set_setting(
                    &scope,
                    USERNAME_IN_REQUESTS_KEY,
                    Some(if on { "1" } else { "0" }),
                )
            })
            .await
        })
        .await
    }

    async fn username_in_requests_of(&self, wallet: WalletId) -> Result<bool, EngineError> {
        let scope = wallet.to_string();
        self.appdb_op(
            move |db| match db.setting(&scope, USERNAME_IN_REQUESTS_KEY)? {
                None => Ok(false),
                Some(v) if v == "0" => Ok(false),
                Some(v) if v == "1" => Ok(true),
                Some(v) => Err(AppDbError::Corrupt(format!(
                    "{USERNAME_IN_REQUESTS_KEY} {v:?}"
                ))),
            },
        )
        .await
    }

    pub async fn delete_receive_request(
        self: &Arc<Self>,
        wallet: WalletId,
        request_id: u64,
    ) -> Result<(), EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            this.require_wallet(&wallet)?;
            let id =
                i64::try_from(request_id).map_err(|_| EngineError::RequestNotFound(request_id))?;
            let appdb = this.live()?.appdb;
            let deleted = tokio::task::spawn_blocking(move || {
                appdb.delete_receive_request(&wallet.to_string(), id)
            })
            .await?
            .map_err(|e| EngineError::Storage(e.to_string()))?;
            if deleted {
                Ok(())
            } else {
                Err(EngineError::RequestNotFound(request_id))
            }
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_uri_matches_dash_qt_format() {
        assert_eq!(request_uri("yAddr", None, None, None, None), "dash:yAddr");
        assert_eq!(
            request_uri("yAddr", Some(150_000_000), Some("Rent"), Some("May"), None),
            "dash:yAddr?amount=1.50000000&label=Rent&message=May"
        );
        assert_eq!(
            request_uri("yAddr", Some(150_000_000), None, Some("May"), Some("al1ce")),
            "dash:yAddr?amount=1.50000000&message=May&user=al1ce"
        );
        assert_eq!(
            request_uri("yAddr", None, None, None, Some("al1ce")),
            "dash:yAddr?user=al1ce"
        );
    }

    struct NoEvents;

    impl crate::EventSink for NoEvents {
        fn emit(&self, _: crate::EngineEvent) {}
    }

    fn test_engine(root: &std::path::Path) -> crate::Engine {
        crate::Engine::new(
            crate::EngineConfig {
                data_root: root.to_path_buf(),
                worker_threads: Some(2),
                vault: dw_vault::VaultConfig {
                    kdf: dw_vault::KdfPolicy::Fixed(dw_vault::KdfParams::TEST),
                    os_store: Arc::new(dw_vault::MemoryOsStore::new()),
                    ..dw_vault::VaultConfig::default()
                },
            },
            Arc::new(NoEvents),
        )
        .unwrap()
    }

    fn open_regtest(engine: &crate::Engine) -> Arc<NetworkSession> {
        engine
            .block_on(engine.open_network(
                crate::DashNetwork::Regtest,
                crate::SessionOptions {
                    dapi_addresses: vec!["http://127.0.0.1:1".into()],
                    quorum_url: Some("http://127.0.0.1:1".into()),
                    spv_peers: vec!["127.0.0.1:1".into()],
                    ..Default::default()
                },
            ))
            .unwrap()
    }

    #[test]
    fn pool_requests_survive_restart_without_issuing_core_addresses() {
        let dir = dw_testutil::private_tempdir();
        let engine = test_engine(dir.path());
        let running =
            crate::platform::protocol::public_network_version(&crate::DashNetwork::Testnet)
                .unwrap()
                .protocol_version;
        let open = |version: u32| {
            engine
                .block_on(engine.open_network(
                    crate::DashNetwork::Testnet,
                    crate::SessionOptions {
                        dapi_addresses: vec!["http://127.0.0.1:1".into()],
                        quorum_url: Some("http://127.0.0.1:1".into()),
                        spv_peers: vec!["127.0.0.1:1".into()],
                        initial_protocol_version: Some(version),
                        ..Default::default()
                    },
                ))
                .unwrap()
        };
        let session = open(running);
        engine
            .block_on(session.vault_op(|vault| vault.create(None)))
            .unwrap();
        let wallet = engine
            .block_on(session.create_wallet(12))
            .unwrap()
            .wallet_id;
        let dashpay = session.dashpay(wallet);
        let platform = engine.block_on(dashpay.platform_receive_address()).unwrap();
        let shielded = engine.block_on(dashpay.shielded_receive_address()).unwrap();
        let mut saved = Vec::new();
        for (pool, address) in [
            (ReceivePool::Platform, platform.address),
            (ReceivePool::Shielded, shielded.address),
        ] {
            let request = engine
                .block_on(session.create_receive_request_in_pool(
                    wallet,
                    pool,
                    Some(150_000_000),
                    Some("Rent".into()),
                    Some("May".into()),
                    Some(true),
                ))
                .unwrap();
            assert_eq!(request.pool, pool);
            // A Shielded request takes an address of its own, as a Dash one does.
            assert_eq!(request.address == address, pool == ReceivePool::Platform);
            let address = request.address.clone();
            assert_eq!(
                request.include_username,
                Some(pool == ReceivePool::Platform)
            );
            assert_eq!(
                request.uri,
                format!("dash:{address}?amount=1.50000000&label=Rent&message=May")
            );
            saved.push(request);
        }
        engine
            .block_on(engine.close_network(crate::DashNetwork::Testnet))
            .unwrap();
        // The next version pays no address of the old types: the saved ones stay, no new one is made.
        let session = open(running + 1);
        saved.reverse();
        assert_eq!(
            engine.block_on(session.receive_requests(wallet)).unwrap(),
            saved
        );
        let refused = engine.block_on(session.create_receive_request_in_pool(
            wallet,
            ReceivePool::Platform,
            None,
            None,
            None,
            None,
        ));
        assert!(refused.is_err(), "{refused:?}");
        assert_eq!(
            engine.block_on(session.receive_requests(wallet)).unwrap(),
            saved
        );
        assert_eq!(
            engine
                .block_on(session.next_receive_address(wallet, None))
                .unwrap()
                .index,
            1
        );
    }

    /// Issue #1279: on a freshly created wallet, the first `next_receive_address`
    /// must advance to a different unused address rather than repeating
    /// `current_receive_address`, survive restarts without repeating, and stop
    /// at `GapLimit` without deriving past the pool's gap limit.
    #[test]
    fn first_next_receive_address_advances_past_current_within_gap_limit() {
        let dir = dw_testutil::private_tempdir();
        let engine = test_engine(dir.path());
        let session = open_regtest(&engine);
        engine
            .block_on(session.vault_op(|v| v.create(None)))
            .unwrap();
        let wallet = engine
            .block_on(session.create_wallet(12))
            .unwrap()
            .wallet_id;
        engine.block_on(session.store_lookahead(wallet, 30));
        engine
            .block_on(engine.close_network(crate::DashNetwork::Regtest))
            .unwrap();
        let session = open_regtest(&engine);

        let receiving_before = engine
            .block_on(session.addresses(
                wallet,
                AddressFilter {
                    chain: Some(AddressChain::Receiving),
                    used: Some(false),
                },
            ))
            .unwrap();
        let gap = receiving_before.len();
        assert!(gap >= 2, "expected gap limit >= 2, got {gap}");

        let current = engine
            .block_on(session.current_receive_address(wallet))
            .unwrap();
        assert_eq!(current.index, 0);
        assert!(!current.used);

        let first = engine
            .block_on(session.next_receive_address(wallet, None))
            .unwrap();
        assert_ne!(
            first.address, current.address,
            "first New address must not repeat current_receive_address"
        );
        assert_eq!(first.index, 1);
        assert!(!first.used);

        let second = engine
            .block_on(session.next_receive_address(wallet, None))
            .unwrap();
        assert_ne!(second.address, first.address);
        assert_ne!(second.address, current.address);
        assert_eq!(second.index, 2);
        assert!(!second.used);
        assert_eq!(
            engine
                .block_on(session.current_receive_address(wallet))
                .unwrap()
                .address,
            current.address,
            "current_receive_address stays at index 0 until paid"
        );

        // Across a restart, neither current (0) nor already-issued (1, 2) repeats.
        engine
            .block_on(engine.close_network(crate::DashNetwork::Regtest))
            .unwrap();
        let session = open_regtest(&engine);
        assert_eq!(
            engine
                .block_on(session.current_receive_address(wallet))
                .unwrap()
                .address,
            current.address
        );
        let third = engine
            .block_on(session.next_receive_address(wallet, None))
            .unwrap();
        assert_eq!(third.index, 3);
        assert_ne!(third.address, current.address);

        // Exhausting the rest of the gap issues distinct addresses and stops at GapLimit.
        let mut seen = HashSet::from([
            current.address.clone(),
            first.address.clone(),
            second.address.clone(),
            third.address.clone(),
        ]);
        let mut last_err = None;
        for _ in 0..=gap {
            match engine.block_on(session.next_receive_address(wallet, None)) {
                Ok(addr) => {
                    assert!(!addr.used);
                    assert!(
                        seen.insert(addr.address.clone()),
                        "repeated address {addr:?}"
                    );
                }
                Err(e) => {
                    last_err = Some(e);
                    break;
                }
            }
        }
        assert!(
            matches!(last_err, Some(EngineError::GapLimit)),
            "expected GapLimit, got {last_err:?}"
        );
        // A payment address for the profile says the same, by its own code.
        let tip = engine.block_on(session.core_tip_address(wallet, None));
        let refused = crate::platform::PlatformError::from(tip.unwrap_err());
        assert_eq!(refused.code(), "gap_limit");
        assert_eq!(
            seen.len(),
            gap,
            "current + issued addresses must match the gap pool without skipping past it"
        );
        let receiving_after = engine
            .block_on(session.addresses(
                wallet,
                AddressFilter {
                    chain: Some(AddressChain::Receiving),
                    used: Some(false),
                },
            ))
            .unwrap();
        assert_eq!(
            receiving_after.len(),
            gap,
            "issuing up to GapLimit must not derive past the gap limit"
        );
        engine.block_on(engine.shutdown()).unwrap();
    }

    #[test]
    fn reserved_core_tip_remains_in_addresses_and_core_export() {
        let dir = dw_testutil::private_tempdir();
        let engine = test_engine(dir.path());
        let session = open_regtest(&engine);
        engine
            .block_on(session.vault_op(|vault| vault.create(None)))
            .unwrap();
        let wallet = engine
            .block_on(session.create_wallet(12))
            .unwrap()
            .wallet_id;

        let tip = engine
            .block_on(session.core_tip_address(wallet, None))
            .unwrap();
        engine
            .block_on(session.core_tip_address(wallet, Some(&tip)))
            .unwrap();
        let listed = engine
            .block_on(session.addresses(wallet, AddressFilter::default()))
            .unwrap();
        assert!(listed.iter().any(|address| address.address == tip));

        let grant = engine
            .block_on(session.vault_op(move |vault| {
                vault.authorize(
                    dw_vault::GrantPurpose::RevealSecret,
                    Some(&wallet.0),
                    dw_vault::Credential::None,
                )
            }))
            .unwrap()
            .id;
        let path = dir.path().join("tip-dump.txt");
        engine
            .block_on(session.export_for_core(
                wallet,
                crate::CoreExportFormat::DumpWallet,
                path.clone(),
                grant,
            ))
            .unwrap();
        assert!(std::fs::read_to_string(path).unwrap().contains(&tip));
        engine.block_on(engine.shutdown()).unwrap();
    }

    /// Rotation passes over issued addresses and New address skips the displayed one.
    #[test]
    fn next_receive_address_skips_current_after_initial_address_is_paid() {
        use dash_spv::EventHandler;
        use dashcore::{Block, BlockHash, OutPoint, Transaction, TxIn, TxOut, Txid};
        use platform_wallet::key_wallet_manager::{WalletEvent, WalletInterface};

        let dir = dw_testutil::private_tempdir();
        let engine = test_engine(dir.path());
        let session = open_regtest(&engine);
        engine
            .block_on(session.vault_op(|v| v.create(None)))
            .unwrap();
        let wallet = engine
            .block_on(session.create_wallet(12))
            .unwrap()
            .wallet_id;

        let initial = engine
            .block_on(session.current_receive_address(wallet))
            .unwrap();
        assert_eq!(initial.index, 0);

        // An address handed to an in-flight payment must not become the
        // current address after the displayed address is paid.
        let issued = engine
            .block_on(session.next_receive_address(wallet, None))
            .unwrap();
        assert_eq!(issued.index, 1);

        let to = initial
            .address
            .parse::<Address<dashcore::address::NetworkUnchecked>>()
            .unwrap()
            .assume_checked();
        let payment = Transaction {
            version: 2,
            lock_time: 0,
            input: vec![TxIn {
                previous_output: OutPoint::new(Txid::from_byte_array([7; 32]), 0),
                ..Default::default()
            }],
            output: vec![TxOut {
                value: 100_000_000,
                script_pubkey: to.script_pubkey(),
            }],
            special_transaction_payload: None,
        };
        let mut block = Block {
            header: dashcore::blockdata::block::Header {
                version: dashcore::blockdata::block::Version::from_consensus(1),
                prev_blockhash: BlockHash::all_zeros(),
                merkle_root: dashcore::TxMerkleNode::all_zeros(),
                time: 1_793_598_712,
                bits: dashcore::CompactTarget::from_consensus(0x207f_ffff),
                nonce: 0,
            },
            txdata: vec![payment],
        };
        block.header.merkle_root = block.compute_merkle_root().unwrap();
        let manager = session.manager().unwrap();
        let events: Vec<WalletEvent> = engine.block_on(async move {
            let wm = manager.wallet_manager_arc();
            let mut wm = wm.write().await;
            let mut rx = wm.subscribe_events();
            wm.process_block_for_wallets(
                &block,
                block.block_hash(),
                1,
                &BTreeSet::from([wallet.0]),
            )
            .await;
            wm.update_wallet_synced_height(&wallet.0, 1);
            std::iter::from_fn(|| rx.try_recv().ok()).collect()
        });
        for event in &events {
            session.hub.on_wallet_event(event);
        }

        let current = engine
            .block_on(session.current_receive_address(wallet))
            .unwrap();
        assert_eq!(current.index, 2);
        assert_ne!(current.address, initial.address);
        assert_ne!(current.address, issued.address);
        let for_tips = engine
            .block_on(session.current_receiving_address(wallet, &BTreeSet::new()))
            .unwrap();
        assert_eq!(for_tips.to_string(), current.address);

        let next = engine
            .block_on(session.next_receive_address(wallet, None))
            .unwrap();
        assert_eq!(next.index, 3);
        assert_ne!(next.address, current.address);
        assert!(!next.used);
        engine.block_on(engine.shutdown()).unwrap();
    }
}
