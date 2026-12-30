//! A wallet's PiggyCards accounts and orders, as rows in the wallet's
//! app.sqlite scope (dw-engine `gift_card_rows`), each value sealed to the
//! wallet's seed (dw-vault `seal_wallet_data`). The wallet's backup carries
//! them and a restore on any computer opens them; removing the wallet,
//! Delete All included, deletes them.

use std::sync::Arc;

use dashcore::hashes::sha256;
use dw_engine::{DashNetwork, NetworkSession, WalletId};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::payments::Bought;
use super::{GiftCardSeller, GiftOrder, GiftSignup, fail};
use crate::error::AppError;

const ACCOUNT: &str = "giftcards.piggy.account.";
const SESSION: &str = "giftcards.session.piggy";
const PENDING: &str = "giftcards.piggy.pending";
const ACTIVE: &str = "giftcards.piggy.active";
const AUTO_RESUME: &str = "giftcards.piggy.auto_resume";
const ORDER: &str = "giftcards.piggy.order.";
const ACCOUNT_PURPOSE: &str = "giftcards.piggy.account";
const ORDER_PURPOSE: &str = "giftcards.piggy.order";

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct AccessToken {
    pub value: Zeroizing<String>,
    pub expires_at: u64,
}

impl AccessToken {
    pub fn new(value: Zeroizing<String>, expires_in: u64, margin: u64) -> Self {
        Self {
            value,
            expires_at: super::now().saturating_add(expires_in.min(86_400).saturating_sub(margin)),
        }
    }

    pub fn live(&self) -> Option<Zeroizing<String>> {
        (self.expires_at > super::now()).then(|| self.value.clone())
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct PiggySession {
    pub account: String,
    pub access: AccessToken,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Account {
    pub signup: GiftSignup,
    pub user_id: String,
    pub password: Option<Zeroizing<String>>,
}

impl Account {
    pub fn key(&self) -> String {
        sha256::Hash::hash(self.user_id.as_bytes()).to_string()
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Order {
    pub view: GiftOrder,
    pub account: String,
    #[serde(default)]
    pub created_at: u64,
    /// Where the seller serves the merchant's logo; `None` for an order an
    /// earlier version kept.
    #[serde(default)]
    pub logo: Option<String>,
}

impl Order {
    pub fn key(&self) -> [u8; 32] {
        super::invoice_key(&self.account, &self.view.id)
    }
}

/// The order in the row `key`, when it is one of PiggyCards'.
pub(super) fn bought(store: &WalletStore, key: &str, value: &str) -> Option<Bought> {
    let order: Order = key.starts_with(ORDER).then(|| store.open(ORDER_PURPOSE, value).ok()).flatten()?;
    Some(Bought {
        seller: GiftCardSeller::Piggy,
        key: order.key(),
        order_id: order.view.id,
        merchant_name: order.view.name,
        merchant_id: None,
        logo: order.logo,
        minor: Some(order.view.cents),
        currency: "USD".to_owned(),
        cards: order.view.quantity,
        txid: order.view.txid,
    })
}

/// Everything stored for one wallet.
#[derive(Default)]
pub(super) struct Book {
    pub accounts: Vec<Account>,
    pub pending: Option<Account>,
    pub active: Option<String>,
    pub auto_resume: bool,
    pub session: Option<PiggySession>,
    /// Newest first.
    pub orders: Vec<Order>,
}

impl Book {
    pub fn account(&self, key: &str) -> Option<&Account> {
        self.accounts.iter().find(|a| a.key() == key)
    }

    pub fn active_account(&self) -> Option<&Account> {
        self.account(self.active.as_deref()?)
    }

    pub fn order(&self, id: &str) -> Result<&Order, AppError> {
        let mut found = self.orders.iter().filter(|o| o.view.id == id);
        match (found.next(), found.next()) {
            (Some(order), None) => Ok(order),
            _ => Err(fail("This gift card order is unavailable for this wallet.")),
        }
    }
}

/// One change to a wallet's rows.
pub(super) enum Change<'a> {
    Account(&'a Account),
    Pending(Option<&'a Account>),
    Active(Option<String>),
    AutoResume(bool),
    Session(Option<&'a PiggySession>),
    Order(&'a Order),
    DeleteOrder([u8; 32]),
}

pub(super) fn storage_error() -> AppError {
    fail("Could not read or save the gift card orders.")
}

pub(super) type WalletScope = (DashNetwork, WalletId);

#[derive(Clone)]
pub(super) struct WalletStore {
    session: Arc<NetworkSession>,
    wallet: WalletId,
}

impl WalletStore {
    pub fn new(session: Arc<NetworkSession>, wallet: WalletId) -> Self {
        Self { session, wallet }
    }

    pub fn wallet(&self) -> WalletId {
        self.wallet
    }

    pub fn scope(&self) -> WalletScope {
        (self.session.network().clone(), self.wallet)
    }

    pub async fn read(&self) -> Result<Book, AppError> {
        let rows = (self.session.gift_card_rows(self.wallet).await).map_err(|_| storage_error())?;
        let this = self.clone();
        let (book, invalid_session) = blocking(move || {
            let mut book = Book::default();
            let mut has_session = false;
            for (key, value) in rows {
                if key.starts_with(ACCOUNT) {
                    book.accounts.push(this.open(ACCOUNT_PURPOSE, &value)?);
                } else if key == PENDING {
                    book.pending = Some(this.open(ACCOUNT_PURPOSE, &value)?);
                } else if key == ACTIVE {
                    book.active = Some(value);
                } else if key == AUTO_RESUME {
                    book.auto_resume = value == "1";
                } else if key == SESSION {
                    has_session = true;
                    book.session = this.open_session(SESSION, &value)?;
                } else if key.starts_with(ORDER) {
                    book.orders.push(this.open(ORDER_PURPOSE, &value)?);
                }
            }
            if has_session {
                book.session = book.session.take().filter(|session| {
                    book.active.as_deref() == Some(session.account.as_str())
                        && book.account(&session.account).is_some()
                });
                book.auto_resume = book.session.is_some();
            }
            book.orders.sort_by_key(|o| std::cmp::Reverse(o.created_at));
            let invalid_session = has_session && book.session.is_none();
            Ok((book, invalid_session))
        })
        .await?;
        if invalid_session {
            self.write(&[Change::Session(None), Change::AutoResume(false)])
                .await?;
        }
        Ok(book)
    }

    pub async fn write(&self, changes: &[Change<'_>]) -> Result<(), AppError> {
        let mut plain = Vec::with_capacity(changes.len());
        for change in changes {
            plain.push(match change {
                Change::Account(a) => (
                    format!("{ACCOUNT}{}", a.key()),
                    Some((ACCOUNT_PURPOSE, encode(a)?)),
                    None,
                ),
                Change::Pending(a) => (
                    PENDING.to_owned(),
                    a.map(encode).transpose()?.map(|b| (ACCOUNT_PURPOSE, b)),
                    None,
                ),
                Change::Active(key) => (ACTIVE.to_owned(), None, key.clone()),
                Change::AutoResume(flag) => (
                    AUTO_RESUME.to_owned(),
                    None,
                    Some(if *flag { "1" } else { "0" }.to_owned()),
                ),
                Change::Session(session) => (
                    SESSION.to_owned(),
                    session.map(encode).transpose()?.map(|b| (SESSION, b)),
                    None,
                ),
                Change::Order(o) => (
                    format!("{ORDER}{}", hex::encode(o.key())),
                    Some((ORDER_PURPOSE, encode(o)?)),
                    None,
                ),
                Change::DeleteOrder(key) => (format!("{ORDER}{}", hex::encode(key)), None, None),
            });
        }
        let this = self.clone();
        let writes = blocking(move || {
            plain
                .into_iter()
                .map(|(key, sealed, clear)| {
                    let value = match sealed {
                        Some((SESSION, bytes)) => {
                            Some(this.seal(&this.session_purpose(SESSION), &bytes)?)
                        }
                        Some((purpose, bytes)) => Some(this.seal(purpose, &bytes)?),
                        None => clear,
                    };
                    Ok((this.wallet, key, value))
                })
                .collect::<Result<Vec<_>, AppError>>()
        })
        .await?;
        (self.session.write_gift_card_rows(writes).await).map_err(|_| storage_error())
    }

    fn seal(&self, purpose: &str, bytes: &[u8]) -> Result<String, AppError> {
        let sealed = (self.session.vault())
            .seal_wallet_data(&self.wallet.0, purpose, bytes)
            .map_err(|_| locked_error())?;
        String::from_utf8(sealed).map_err(|_| storage_error())
    }

    fn open<T: DeserializeOwned>(&self, purpose: &str, value: &str) -> Result<T, AppError> {
        let bytes = (self.session.vault())
            .open_wallet_data(&self.wallet.0, purpose, value.as_bytes())
            .map_err(|e| match e {
                dw_vault::VaultError::Corrupt(_) => storage_error(),
                _ => locked_error(),
            })?;
        serde_json::from_slice(&bytes).map_err(|_| storage_error())
    }

    fn session_purpose(&self, purpose: &str) -> String {
        let network = sha256::Hash::hash(self.session.network().dir_name().as_bytes()).to_string();
        format!("{purpose}.{}", &network[..32])
    }

    pub fn seal_session<T: Serialize>(&self, purpose: &str, value: &T) -> Result<String, AppError> {
        self.seal(&self.session_purpose(purpose), &encode(value)?)
    }

    pub fn open_session<T: DeserializeOwned>(
        &self,
        purpose: &str,
        value: &str,
    ) -> Result<Option<T>, AppError> {
        self.open_legacy_session(&self.session_purpose(purpose), value)
    }

    pub fn open_legacy_session<T: DeserializeOwned>(
        &self,
        purpose: &str,
        value: &str,
    ) -> Result<Option<T>, AppError> {
        let bytes =
            match self
                .session
                .vault()
                .open_wallet_data(&self.wallet.0, purpose, value.as_bytes())
            {
                Ok(bytes) => bytes,
                Err(dw_vault::VaultError::Corrupt(_)) => return Ok(None),
                Err(_) => return Err(locked_error()),
            };
        Ok(serde_json::from_slice(&bytes).ok())
    }

    pub fn seal_ctx<T: serde::Serialize>(
        &self,
        purpose: &str,
        value: &T,
    ) -> Result<String, AppError> {
        self.seal(purpose, &encode(value)?)
    }

    pub fn open_ctx<T: DeserializeOwned>(&self, purpose: &str, value: &str) -> Result<T, AppError> {
        self.open(purpose, value)
    }
}

fn encode<T: Serialize>(value: &T) -> Result<Zeroizing<Vec<u8>>, AppError> {
    serde_json::to_vec(value)
        .map(Zeroizing::new)
        .map_err(|_| storage_error())
}

fn locked_error() -> AppError {
    fail("Unlock the wallet to use gift cards.")
}

pub(super) async fn blocking<T: Send + 'static>(
    job: impl FnOnce() -> Result<T, AppError> + Send + 'static,
) -> Result<T, AppError> {
    tauri::async_runtime::spawn_blocking(job)
        .await
        .map_err(|_| storage_error())?
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::ipc_tests::Demo;

    #[test]
    fn delete_order_removes_only_the_target_order() {
        let demo = Demo::new();
        demo.open();
        demo.ok("create_vault", json!({ "passphrase": null }));
        let created = demo.ok("create_wallet", json!({ "wordCount": 12 }));
        let wallet: WalletId = created["walletId"].as_str().unwrap().parse().unwrap();
        let state = demo.state();
        tauri::async_runtime::block_on(async {
            let (session, _) = state.session_and_epoch().await.unwrap();
            let store = WalletStore::new(session, wallet);
            let make = |id: &str, created_at: u64| Order {
                view: GiftOrder {
                    id: id.into(),
                    name: format!("Card {id}"),
                    cents: 500,
                    quantity: 1,
                    expires_at: 0,
                    invoice: None,
                    txid: None,
                    payment_unknown: false,
                },
                account: "acct-1".into(),
                created_at,
                logo: None,
            };
            let first = make("ord-1", 10);
            let second = make("ord-2", 20);
            store
                .write(&[Change::Order(&first), Change::Order(&second)])
                .await
                .unwrap();
            assert_eq!(store.read().await.unwrap().orders.len(), 2);

            store.write(&[Change::DeleteOrder(first.key())]).await.unwrap();
            let book = store.read().await.unwrap();
            assert_eq!(book.orders.len(), 1);
            assert_eq!(book.orders[0].view.id, "ord-2");
            assert!(book.order("ord-1").is_err());
        });
    }
}
