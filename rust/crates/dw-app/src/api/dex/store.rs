//! Per-wallet sealed storage of Dash DEX orders in `app.sqlite` via
//! `NetworkSession::dex_rows` / `write_dex_rows`, sealed to the wallet seed.

use std::sync::Arc;

use dw_engine::{NetworkSession, WalletId};

use super::{DexOrder, fail};
use crate::error::{AppError, ErrorCode, VaultCode};

const ORDER_PREFIX: &str = "dex.order.";
const ORDER_PURPOSE: &str = "dex.order";

fn storage_error() -> AppError {
    fail("Could not read or save Dash DEX orders.")
}

/// An order that was not saved, for the log: what asked says only that a quote
/// or a swap failed. A vault that is locked, or open for mixing only, is no fault.
fn not_saved(e: AppError) -> AppError {
    if !matches!(
        e.code,
        ErrorCode::Vault(VaultCode::Locked | VaultCode::MixingOnly)
    ) {
        crate::ipc::log_failure("dex_order_save", &e);
    }
    storage_error()
}

#[cfg(test)]
#[test]
fn only_non_vault_lock_errors_are_logged() {
    use crate::error::{CreditsCode, NameCode, SignerCode};
    use crate::log_line::tests::kept;

    for code in [VaultCode::Locked, VaultCode::MixingOnly] {
        let error = AppError::new(code, "expected lock");
        let lines = kept(|| assert_eq!(not_saved(error), storage_error()));
        assert!(lines.is_empty(), "{lines:?}");
    }

    let codes: [ErrorCode; 3] = [
        NameCode::Locked.into(),
        CreditsCode::CoinsLocked.into(),
        SignerCode::Locked.into(),
    ];
    for code in codes {
        let error = AppError::new(code, "diagnostic detail");
        let lines = kept(|| assert_eq!(not_saved(error.clone()), storage_error()));
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(
            lines[0].contains("dex_order_save") && lines[0].contains(error.code_str()),
            "{lines:?}"
        );
    }
}

#[derive(Clone)]
pub(super) struct DexStore {
    session: Arc<NetworkSession>,
    wallet: WalletId,
}

impl DexStore {
    pub fn new(session: Arc<NetworkSession>, wallet: WalletId) -> Self {
        Self { session, wallet }
    }

    pub async fn list(&self) -> Result<Vec<DexOrder>, AppError> {
        let rows = self
            .session
            .dex_rows(self.wallet)
            .await
            .map_err(|_| storage_error())?;
        let this = self.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let mut orders = Vec::new();
            for (key, value) in rows {
                if !key.starts_with(ORDER_PREFIX) {
                    continue;
                }
                let bytes = this
                    .session
                    .vault()
                    .open_wallet_data(&this.wallet.0, ORDER_PURPOSE, value.as_bytes())
                    .map_err(|_| storage_error())?;
                let mut order: DexOrder =
                    serde_json::from_slice(&bytes).map_err(|_| storage_error())?;
                super::restore_page(&mut order);
                orders.push(order);
            }
            orders.sort_by_key(|o| std::cmp::Reverse(o.created_at));
            Ok(orders)
        })
        .await
        .map_err(|_| storage_error())?
    }

    /// Needs no unlocked vault.
    pub async fn remove(&self, id: &str) -> Result<(), AppError> {
        self.session
            .write_dex_rows(vec![(self.wallet, format!("{ORDER_PREFIX}{id}"), None)])
            .await
            .map_err(|_| storage_error())
    }

    pub async fn save(&self, order: &DexOrder) -> Result<(), AppError> {
        let key = format!("{ORDER_PREFIX}{}", order.id);
        let plain = serde_json::to_vec(order).map_err(|_| storage_error())?;
        let this = self.clone();
        let sealed = tauri::async_runtime::spawn_blocking(move || {
            this.session
                .vault()
                .seal_wallet_data(&this.wallet.0, ORDER_PURPOSE, &plain)
        })
        .await
        .map_err(|_| storage_error())?
        .map_err(|e| not_saved(e.into()))?;
        let sealed = String::from_utf8(sealed).map_err(|_| storage_error())?;
        self.session
            .write_dex_rows(vec![(self.wallet, key, Some(sealed))])
            .await
            .map_err(|e| not_saved(e.into()))
    }
}
