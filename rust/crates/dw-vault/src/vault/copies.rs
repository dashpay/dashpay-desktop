//! Automatic backups the app made under an earlier passphrase, which are made
//! over for the current one. Nothing here is deleted, and nothing touches a
//! file the user saved. The vault files a recovery replaced stay.

use super::Vault;
use super::compat::{
    self, BUNDLE_VERSION, BackupKek, BackupKeySlot, VAULT_PASSPHRASE_SLOT_AAD, WalletBackupBundle,
};
use crate::VaultError;
use crate::crypto::{self, Key32};

impl Vault {
    /// The backup KEK of slot P as it is now: `Locked` without one.
    fn current_backup_kek(&self) -> Result<BackupKek, VaultError> {
        let inner = self.inner();
        let slot = (inner.file.as_ref())
            .ok_or(VaultError::NoVault)?
            .slot_p
            .as_ref()
            .ok_or(VaultError::NotEncrypted)?;
        (inner.backup_kek.as_ref())
            .filter(|k| k.kdf == slot.kdf && k.salt == slot.salt)
            .cloned()
            .ok_or(VaultError::Locked)
    }

    /// What identifies the passphrase the copies the app made under earlier
    /// ones are to follow: `None` unless a change set one the user types. A
    /// secret nobody types is never one, nor is the passphrase a vault was
    /// made, reset or encrypted with, which has no earlier one. A vault
    /// file an earlier version wrote says neither: `typed` is the caller's
    /// word on it, `true` only when it knows that no secret of the device
    /// opens this vault.
    pub fn old_copies_follow(&self, typed: bool) -> Option<Vec<u8>> {
        let inner = self.inner();
        let slot = inner.file.as_ref()?.slot_p.as_ref()?;
        (slot.copies_follow.unwrap_or(typed)).then(|| slot.salt.clone())
    }

    /// `bundle`, which this vault wrote under an earlier passphrase, made to
    /// open with the current one instead. Its records and its payload stay
    /// as they are, sealed under the bundle's own key; only the slot around
    /// that key is new. The bundle is opened whole first and the new slot
    /// afterwards, so what comes back is known to restore. `Corrupt` for a
    /// bundle that does not open; `InvalidArgument` for one that is not such
    /// a bundle ([`Self::own_key_only`]) or is of version 1, whose key is the
    /// vault's data key.
    pub fn reseal_backup_bundle(
        &self,
        bundle: &WalletBackupBundle,
        header: &[u8],
    ) -> Result<WalletBackupBundle, VaultError> {
        let refused = || VaultError::InvalidArgument("not an earlier passphrase's bundle".into());
        if bundle.version != BUNDLE_VERSION
            || !matches!(bundle.slot, BackupKeySlot::VaultPassphrase { .. })
            || !self.own_key_only(bundle)
        {
            return Err(refused());
        }
        let wallet = bundle.wallet_id().ok_or_else(refused)?;
        let dek = self.full_dek()?;
        let kek = self.current_backup_kek()?;
        let key = compat::own_bundle_key(bundle, &dek, &wallet, false)?;
        compat::open_with_key(bundle, &key, &wallet, false, header)?;
        let mut next = bundle.clone();
        next.slot = compat::vault_passphrase_slot(&kek, &key, &bundle.vault_id, &bundle.network)?;
        if !opens_with(&next, &kek, &key) {
            return Err(VaultError::Corrupt("the new backup slot".into()));
        }
        Ok(next)
    }
}

/// Whether `bundle`'s passphrase slot, under `kek`, gives `key`.
fn opens_with(bundle: &WalletBackupBundle, kek: &BackupKek, key: &Key32) -> bool {
    let BackupKeySlot::VaultPassphrase {
        kdf,
        salt,
        wrapped_key,
    } = &bundle.slot
    else {
        return false;
    };
    let aad = compat::slot_aad(
        VAULT_PASSPHRASE_SLOT_AAD,
        &bundle.vault_id,
        &bundle.network,
        kdf,
        salt,
    );
    *kdf == kek.kdf
        && *salt == kek.salt
        && crypto::open(&kek.key, wrapped_key, &aad)
            .is_some_and(|opened| subtle::ConstantTimeEq::ct_eq(&opened[..], &key[..]).into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file;
    use crate::types::WalletId;
    use crate::{KdfParams, KdfPolicy, MemoryOsStore, UnlockScope, VaultConfig, mnemonic};
    use key_wallet::Network;
    use std::sync::Arc;

    const PHRASE: &[u8] =
        b"abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
    const OLD: &[u8] = b"old pw";
    const NEW: &[u8] = b"new pw";

    fn reopen(dir: &std::path::Path) -> Vault {
        let config = VaultConfig {
            kdf: KdfPolicy::Fixed(KdfParams {
                m_kib: 8,
                t: 1,
                p: 1,
            }),
            os_store: Arc::new(MemoryOsStore::new()),
            ..Default::default()
        };
        Vault::open(dir.join("vault"), Network::Regtest, "regtest", config).unwrap()
    }

    /// A vault with the phrase's wallet and one more, and the first's id.
    fn two_wallets(dir: &std::path::Path) -> (Vault, WalletId) {
        let v = reopen(dir);
        v.create(Some(OLD)).unwrap();
        let secret = mnemonic::derive_secret(PHRASE, b"", false).unwrap();
        let id = mnemonic::wallet_id_for_seed(&secret.seed, Network::Regtest).unwrap();
        v.store_wallet_secret(&id, &secret).unwrap();
        v.store_wallet_secret(&[2; 32], &secret).unwrap();
        (v, id)
    }

    /// Only a change to a typed passphrase has the copies follow, from the
    /// write that sets it: one that failed before it leaves the vault as it
    /// was, and the next secret nobody types takes the mark away.
    #[test]
    fn copies_follow_only_a_typed_passphrase_that_was_set() {
        let dir = tempfile::tempdir().unwrap();
        let (v, id) = two_wallets(dir.path());
        assert_eq!(v.old_copies_follow(true), None, "as it was made");
        let to_typed = |old: &[u8], new: &[u8]| {
            v.apply_passphrase_change(v.check_passphrase_change(old, new)?.copies_follow())
        };
        let staging = dir.path().join("vault").join(file::TMP_NAME);
        std::fs::create_dir(&staging).unwrap();
        assert!(to_typed(OLD, NEW).is_err());
        assert_eq!(v.old_copies_follow(true), None, "the write failed");
        std::fs::remove_dir(&staging).unwrap();

        to_typed(OLD, NEW).unwrap();
        let first = v.old_copies_follow(true).expect("a typed one");
        let disk = file::read(&dir.path().join("vault")).unwrap().unwrap();
        assert_eq!(disk.slot_p.unwrap().copies_follow, Some(true));
        v.change_passphrase(NEW, b"a secret").unwrap();
        assert_eq!(v.old_copies_follow(true), None);
        v.recover_with_mnemonic(&id, PHRASE, b"", b"a secret")
            .unwrap();
        assert_eq!(v.old_copies_follow(true), None);
        to_typed(b"a secret", NEW).unwrap();
        assert!(v.old_copies_follow(true).is_some_and(|salt| salt != first));
    }

    /// The vault a start over kept aside is the only copy of the wallets' keys: it stays, also once the
    /// user sets a passphrase and every wallet is back.
    #[test]
    fn a_vault_a_start_over_kept_stays() {
        let dir = tempfile::tempdir().unwrap();
        let (v, id) = two_wallets(dir.path());
        let secret = mnemonic::derive_secret(PHRASE, b"", false).unwrap();
        v.lock();
        assert_eq!(v.start_over(b"a secret").unwrap().len(), 2);
        assert_eq!(v.old_copies_follow(true), None);
        v.apply_passphrase_change(
            v.check_passphrase_change(b"a secret", NEW)
                .unwrap()
                .copies_follow(),
        )
        .unwrap();
        for wallet in [&id, &[2; 32]] {
            v.store_wallet_secret(wallet, &secret).unwrap();
        }
        assert_eq!(file::replaced_copies(&dir.path().join("vault")), 1);
    }

    /// The kept copy's name could not be made durable: the start over stops, and the old vault still
    /// opens.
    #[test]
    fn a_start_over_whose_copy_is_not_durable_replaces_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (v, _) = two_wallets(dir.path());
        let vault = dir.path().join("vault");
        let file = file::file_path(&vault);
        v.lock();
        let before = std::fs::read(&file).unwrap();
        crate::fault::arm(&vault, crate::fault::Fault::KeepCopySync);
        v.start_over(b"a secret").unwrap_err();
        assert_eq!(std::fs::read(&file).unwrap(), before);
        assert_eq!(file::replaced_copies(&vault), 1);
        assert_eq!(v.start_over(b"a secret").unwrap().len(), 2);
        assert_eq!(file::replaced_copies(&vault), 2);
    }

    /// A vault file from before the mark does not say whether its passphrase
    /// is one the user types: the caller does. Other writes keep it unsaid;
    /// the next passphrase says.
    #[test]
    fn a_vault_file_that_does_not_say_leaves_it_to_the_caller() {
        let dir = tempfile::tempdir().unwrap();
        let (v, id) = two_wallets(dir.path());
        let path = file::file_path(&dir.path().join("vault"));
        let mut old: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let slot = old["slot_p"].as_object_mut().unwrap();
        assert_eq!(slot.remove("copies_follow"), Some(false.into()));
        std::fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();
        drop(v);
        let v = reopen(dir.path());
        let salt = v.old_copies_follow(true).expect("the caller's word");
        assert_eq!(v.old_copies_follow(false), None);
        v.unlock(OLD, UnlockScope::Full).unwrap();
        let secret = mnemonic::derive_secret(PHRASE, b"", false).unwrap();
        v.store_wallet_secret(&[3; 32], &secret).unwrap();
        assert_eq!(v.old_copies_follow(true), Some(salt));
        assert_eq!(v.old_copies_follow(false), None);
        v.recover_with_mnemonic(&id, PHRASE, b"", NEW).unwrap();
        assert_eq!(v.old_copies_follow(true), None);
    }
}
