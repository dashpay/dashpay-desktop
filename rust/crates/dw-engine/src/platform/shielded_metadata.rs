use std::collections::{HashMap, HashSet};

use dw_appdb::{AppDbError, GLOBAL_SCOPE, local_scope};
use dw_vault::{LockState, Vault, VaultError};
use serde::{Serialize, de::DeserializeOwned};
use zeroize::Zeroizing;

use super::{shielded_kept, shielded_pool};
use crate::{NetworkSession, WalletId};

const SEALED: &str = "v1:";
pub(super) const MIGRATED: &str = "shielded.private_metadata_v1";

pub(super) fn encode_error(_: serde_json::Error) -> AppDbError {
    AppDbError::Corrupt("could not encode Shielded metadata".into())
}

pub(super) fn seal(
    vault: &Vault,
    wallet: &str,
    key: &str,
    value: &impl Serialize,
) -> Result<String, AppDbError> {
    let plaintext = Zeroizing::new(serde_json::to_vec(value).map_err(encode_error)?);
    let ciphertext = vault
        .seal_shielded_metadata(wallet, key, &plaintext)
        .map_err(|_| AppDbError::Corrupt("could not protect Shielded metadata".into()))?;
    Ok(format!("{SEALED}{ciphertext}"))
}

pub(super) fn open<T: DeserializeOwned>(
    vault: &Vault,
    wallet: &str,
    key: &str,
    value: &str,
) -> Option<T> {
    try_open(vault, wallet, key, value).ok().flatten()
}

/// `None` for a value that never opens (a lost data key counts). An error is one of the vault's that
/// may pass: it is locked, or the OS store does not answer.
pub(super) fn try_open<T: DeserializeOwned>(
    vault: &Vault,
    wallet: &str,
    key: &str,
    value: &str,
) -> Result<Option<T>, VaultError> {
    let Some(sealed) = value.strip_prefix(SEALED) else {
        return Ok(None);
    };
    match vault.open_shielded_metadata(wallet, key, sealed) {
        Ok(plaintext) => Ok(serde_json::from_slice(&plaintext).ok()),
        Err(VaultError::Corrupt(_)) => Ok(None),
        Err(e) => Err(e),
    }
}

pub(super) fn can_show(vault: &Vault) -> bool {
    matches!(
        vault.lock_state(),
        LockState::Unlocked | LockState::Unencrypted
    )
}

pub(crate) async fn migrate_best_effort(session: &std::sync::Arc<NetworkSession>) {
    let runtime_session = std::sync::Arc::clone(session);
    if let Err(e) = session
        .on_runtime(async move { migrate(&runtime_session).await })
        .await
    {
        tracing::warn!(error = %e, "Shielded metadata migration did not complete");
    }
}

/// Rewrites legacy rows by comparing the old value in each transaction:
/// settlement can delete an entry, and a concurrent writer can replace it.
async fn migrate(session: &NetworkSession) -> Result<(), crate::EngineError> {
    if !can_show(session.vault()) {
        return Ok(());
    }
    let legacy = session
        .appdb_op(|db| {
            if db.setting(GLOBAL_SCOPE, MIGRATED)?.is_some() {
                return Ok(None);
            }
            Ok(Some((
                db.local_settings_with_prefix(shielded_pool::DISPATCH_ACTIVITY_PREFIX)?,
                db.local_settings_with_prefix(shielded_kept::PREFIX)?,
            )))
        })
        .await?;
    let Some((dispatch, kept)) = legacy else {
        return Ok(());
    };
    let mut executed = HashMap::<String, HashSet<String>>::new();
    for (wallet, _, raw) in &dispatch {
        if raw.starts_with(SEALED) || executed.contains_key(wallet) {
            continue;
        }
        let mut hashes = HashSet::new();
        if let Ok(id) = wallet.parse::<WalletId>() {
            let artifacts = session
                .leases
                .shielded_artifacts(id)
                .await
                .map_err(crate::EngineError::Storage)?;
            hashes.extend(artifacts.into_iter().filter_map(|artifact| {
                (artifact.status == dw_appdb::dispatch::ArtifactStatus::Executed)
                    .then(|| artifact.st_hash.map(shielded_pool::dispatch_activity_key))
                    .flatten()
            }));
        }
        executed.insert(wallet.clone(), hashes);
    }
    let vault = session.vault().clone();
    session
        .appdb_op(move |db| {
            if db.setting(GLOBAL_SCOPE, MIGRATED)?.is_some() {
                return Ok(());
            }
            for (wallet, key, raw) in dispatch {
                let raw = Zeroizing::new(raw);
                if raw.starts_with(SEALED) {
                    continue;
                }
                let value = if executed
                    .get(&wallet)
                    .is_some_and(|keys| keys.contains(&key))
                {
                    None
                } else {
                    shielded_pool::migrate_dispatch_activity(&vault, &wallet, &key, &raw)?
                };
                let scope = local_scope(&wallet);
                db.set_scoped_settings_if_durable(
                    Some((&scope, &key, Some(&raw))),
                    &[(&scope, &key, value.as_deref())],
                )?;
            }
            for (wallet, key, raw) in kept {
                let raw = Zeroizing::new(raw);
                let value = shielded_kept::migrate(&vault, &wallet, &key, &raw)?;
                if value.as_deref() == Some(raw.as_str()) {
                    continue;
                }
                let scope = local_scope(&wallet);
                db.set_scoped_settings_if_durable(
                    Some((&scope, &key, Some(&raw))),
                    &[(&scope, &key, value.as_deref())],
                )?;
            }
            db.compact_and_truncate_wal()?;
            db.set_setting_durable(GLOBAL_SCOPE, MIGRATED, Some("1"))
        })
        .await
}

#[cfg(test)]
pub(super) fn test_vault(dir: &std::path::Path) -> Vault {
    let config = dw_vault::VaultConfig {
        kdf: dw_vault::KdfPolicy::Fixed(dw_vault::KdfParams::TEST),
        os_store: std::sync::Arc::new(dw_vault::MemoryOsStore::new()),
        ..Default::default()
    };
    let vault = Vault::open(dir, dashcore::Network::Regtest, "regtest", config).unwrap();
    vault.create(Some(b"shielded metadata fixture")).unwrap();
    vault
}
