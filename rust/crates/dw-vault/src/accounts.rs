//! Accounts of a wallet: further wallets whose recovery phrases derive from
//! the wallet's own seed, so its phrase backs up all of them
//! (docs/design/ACCOUNTS.md).
//!
//! The derivation is BIP-85's BIP39 application, English, 12 words:
//! `m/83696968'/39'/0'/12'/index'` of the seed's master key, HMAC-SHA512
//! keyed `bip-entropy-from-k` over the child key, the first 16 bytes the
//! phrase's entropy. The account's seed is that phrase's, with no BIP39
//! passphrase. It is the same on every network, as the wallet's own seed is.
//!
//! **Released accounts hold money under it: it never changes.**

use hkdf::hmac::{Hmac, Mac};
use key_wallet::Network;
use key_wallet::bip32::{ChildNumber, DerivationPath, ExtendedPrivKey};
use key_wallet::mnemonic::Mnemonic;
use sha2::Sha512;
use zeroize::Zeroizing;

use crate::MnemonicError;
use crate::mnemonic::{self, Language};
use crate::types::WalletSecret;

/// BIP-85's purpose, its BIP39 application, English and 12 words.
const PATH: [u32; 4] = [83_696_968, 39, 0, 12];
const ENTROPY_KEY: &[u8] = b"bip-entropy-from-k";
const ENTROPY_BYTES: usize = 16;

/// The accounts a wallet can have beside its own first one. It can be raised,
/// never lowered.
pub const MAX_ACCOUNT_INDEX: u32 = 20;

/// The secret of account `index` (1 and up; the wallet itself is the first
/// account and has no index here) of the wallet with `seed`.
pub fn account_secret(seed: &[u8; 64], index: u32) -> Result<WalletSecret, MnemonicError> {
    if !(1..=MAX_ACCOUNT_INDEX).contains(&index) {
        return Err(MnemonicError::Invalid(format!("account index {index}")));
    }
    // The network only tags the key: it does not enter the derivation.
    let master = ExtendedPrivKey::new_master(Network::Mainnet, seed).map_err(invalid)?;
    let phrase = child_phrase(&master, index)?;
    mnemonic::derive_secret(&phrase, b"", false)
}

fn child_phrase(master: &ExtendedPrivKey, index: u32) -> Result<Zeroizing<Vec<u8>>, MnemonicError> {
    let path: DerivationPath = (PATH.into_iter().chain([index]))
        .map(|i| ChildNumber::from_hardened_idx(i).map_err(invalid))
        .collect::<Result<Vec<_>, _>>()?
        .into();
    let child = master.derive_priv(&path).map_err(invalid)?;
    let key = Zeroizing::new(child.private_key.to_bytes());
    let mut mac = Hmac::<Sha512>::new_from_slice(ENTROPY_KEY).map_err(invalid)?;
    mac.update(&key[..]);
    let mut entropy = Zeroizing::new([0u8; 64]);
    entropy.copy_from_slice(&mac.finalize().into_bytes());
    let mnemonic =
        Mnemonic::from_entropy(&entropy[..ENTROPY_BYTES], Language::English).map_err(invalid)?;
    let phrase = Zeroizing::new(mnemonic.phrase());
    Ok(Zeroizing::new(phrase.as_bytes().to_vec()))
}

fn invalid(e: impl std::fmt::Display) -> MnemonicError {
    MnemonicError::Invalid(e.to_string())
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;
    use std::sync::Arc;

    use super::*;
    use crate::types::{
        Credential, GrantKind, GrantPurpose, SeedDerivation, VaultConfig, WalletId,
    };
    use crate::{KdfParams, KdfPolicy, MemoryOsStore, Vault, VaultError};

    const ABANDON: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";

    /// The BIP's own vector for 12 English words, index 0.
    #[test]
    fn a_child_phrase_is_bip85s() {
        let master = ExtendedPrivKey::from_str(
            "xprv9s21ZrQH143K2LBWUUQRFXhucrQqBpKdRRxNVq2zBqsx8HVqFk2uYo8kmbaLLHRdqtQpUm98uKfu3vca1LqdGhUtyoFnCNkfmXRyPXLjbKb",
        )
        .unwrap();
        assert_eq!(
            std::str::from_utf8(&child_phrase(&master, 0).unwrap()).unwrap(),
            "girl mad pet galaxy egg matter matrix prison refuse sense ordinary nose"
        );
    }

    #[test]
    fn accounts_differ_from_the_wallet_and_each_other() {
        let wallet = mnemonic::derive_secret(ABANDON.as_bytes(), b"", false).unwrap();
        let first = account_secret(&wallet.seed, 1).unwrap();
        let second = account_secret(&wallet.seed, 2).unwrap();
        assert_ne!(first.seed[..], second.seed[..]);
        assert_ne!(first.seed[..], wallet.seed[..]);
        assert_eq!(first.derivation, SeedDerivation::Bip39);
        assert!(first.mnemonic_passphrase.is_empty());
        let again = mnemonic::derive_secret(&first.mnemonic, b"", false).unwrap();
        assert_eq!(again.seed[..], first.seed[..]);
    }

    /// A wallet's BIP39 passphrase is part of its seed, so its accounts have
    /// other phrases.
    #[test]
    fn a_bip39_passphrase_changes_the_accounts() {
        let plain = mnemonic::derive_secret(ABANDON.as_bytes(), b"", false).unwrap();
        let other = mnemonic::derive_secret(ABANDON.as_bytes(), b"x", false).unwrap();
        assert_ne!(
            account_secret(&plain.seed, 1).unwrap().mnemonic[..],
            account_secret(&other.seed, 1).unwrap().mnemonic[..]
        );
    }

    #[test]
    fn an_index_outside_the_accounts_is_refused() {
        let wallet = mnemonic::derive_secret(ABANDON.as_bytes(), b"", false).unwrap();
        for index in [0, MAX_ACCOUNT_INDEX + 1, u32::MAX] {
            assert!(account_secret(&wallet.seed, index).is_err(), "{index}");
        }
    }

    fn vault(dir: &std::path::Path) -> Vault {
        let config = VaultConfig {
            kdf: KdfPolicy::Fixed(KdfParams {
                m_kib: 8,
                t: 1,
                p: 1,
            }),
            os_store: Arc::new(MemoryOsStore::new()),
            ..Default::default()
        };
        let v = Vault::open(dir.join("vault"), Network::Regtest, "regtest", config).unwrap();
        v.create(Some(b"old")).unwrap();
        v
    }

    fn id_of(secret: &WalletSecret) -> WalletId {
        mnemonic::wallet_id_for_seed(&secret.seed, Network::Regtest).unwrap()
    }

    /// A new passphrase set with the wallet's phrase keeps the keys of the
    /// accounts named, and loses another wallet's, named or not.
    #[test]
    fn a_recovery_by_phrase_keeps_the_wallets_accounts() {
        let dir = tempfile::tempdir().unwrap();
        let v = vault(dir.path());
        let wallet = mnemonic::derive_secret(ABANDON.as_bytes(), b"", false).unwrap();
        let id = id_of(&wallet);
        v.store_wallet_secret(&id, &wallet).unwrap();
        let mut accounts = Vec::new();
        for index in [1, 3, MAX_ACCOUNT_INDEX] {
            let secret = v.account_secret(&id, index).unwrap();
            v.store_wallet_secret(&id_of(&secret), &secret).unwrap();
            accounts.push((index, id_of(&secret)));
        }
        let stranger = mnemonic::derive_secret(ABANDON.as_bytes(), b"x", false).unwrap();
        v.store_wallet_secret(&id_of(&stranger), &stranger).unwrap();
        let unnamed = v.account_secret(&id, 2).unwrap();
        v.store_wallet_secret(&id_of(&unnamed), &unnamed).unwrap();

        v.lock();
        let mut named: Vec<_> = accounts.iter().map(|(_, id)| *id).collect();
        named.push(id_of(&stranger));
        let mut lost = v
            .recover_with_accounts(&id, ABANDON.as_bytes(), b"", b"new", || Ok(named))
            .unwrap();
        lost.sort();
        let mut gone = [id_of(&stranger), id_of(&unnamed)];
        gone.sort();
        assert_eq!(lost, gone);
        for (index, account) in accounts {
            let grant = v
                .authorize(
                    GrantPurpose::RevealSecret,
                    Some(&account),
                    Credential::Passphrase(b"new"),
                )
                .unwrap();
            assert_eq!(
                v.reveal_mnemonic(&account, &grant.id).unwrap().phrase[..],
                account_secret(&wallet.seed, index).unwrap().mnemonic[..],
                "{index}"
            );
        }
    }

    /// Derived from a vault that a recovery replaced since, an account isn't
    /// stored beside another wallet's keys.
    #[test]
    fn an_account_is_stored_only_beside_its_wallets_phrase() {
        let dir = tempfile::tempdir().unwrap();
        let v = vault(dir.path());
        let wallet = mnemonic::derive_secret(ABANDON.as_bytes(), b"", false).unwrap();
        let other = mnemonic::derive_secret(ABANDON.as_bytes(), b"x", false).unwrap();
        let (id, other_id) = (id_of(&wallet), id_of(&other));
        v.store_wallet_secret(&id, &wallet).unwrap();
        v.store_wallet_secret(&other_id, &other).unwrap();
        let (one, two) = (
            v.account_secret(&id, 1).unwrap(),
            v.account_secret(&id, 2).unwrap(),
        );
        v.store_account_secret(&id, &id_of(&one), &one).unwrap();

        v.recover_with_mnemonic(&other_id, ABANDON.as_bytes(), b"x", b"new")
            .unwrap();
        assert!(matches!(
            v.store_account_secret(&id, &id_of(&two), &two),
            Err(VaultError::NoSecret)
        ));
        assert!(!v.has_wallet_secret(&id_of(&two)));
        assert!(matches!(v.account_ids(&id), Err(VaultError::NoSecret)));
    }

    #[test]
    fn a_locked_vault_and_a_wallet_without_a_phrase_give_no_account() {
        let dir = tempfile::tempdir().unwrap();
        let v = vault(dir.path());
        let mut raw = mnemonic::derive_secret(ABANDON.as_bytes(), b"", false).unwrap();
        raw.derivation = SeedDerivation::RawSeed;
        v.store_wallet_secret(&[7; 32], &raw).unwrap();
        assert!(matches!(
            v.account_secret(&[7; 32], 1),
            Err(VaultError::NoSecret)
        ));
        assert!(matches!(
            v.account_secret(&[8; 32], 1),
            Err(VaultError::NoSecret)
        ));
        v.lock();
        assert!(matches!(
            v.account_secret(&[7; 32], 1),
            Err(VaultError::Locked)
        ));
    }

    /// The grant to remove a wallet takes its accounts' keys, and no other
    /// wallet's.
    #[test]
    fn a_wallets_wipe_grant_covers_its_accounts_only() {
        let dir = tempfile::tempdir().unwrap();
        let v = vault(dir.path());
        let wallet = mnemonic::derive_secret(ABANDON.as_bytes(), b"", false).unwrap();
        let id = id_of(&wallet);
        v.store_wallet_secret(&id, &wallet).unwrap();
        let secret = v.account_secret(&id, 2).unwrap();
        let account = v.account_ids(&id).unwrap()[1];
        assert_eq!(account, id_of(&secret));
        v.store_wallet_secret(&account, &secret).unwrap();
        let stranger = mnemonic::derive_secret(ABANDON.as_bytes(), b"x", false).unwrap();
        let other = id_of(&stranger);
        v.store_wallet_secret(&other, &stranger).unwrap();

        v.lock();
        let grant = v
            .authorize(
                GrantPurpose::Wipe,
                Some(&id),
                Credential::Passphrase(b"old"),
            )
            .unwrap();
        let token = v
            .redeem_grant(&grant.id, GrantKind::Wipe, Some(&id))
            .unwrap();
        for refused in [
            v.wipe_account_secret(&other, &token),
            v.wipe_account_secret(&id, &token),
            v.wipe_wallet_secret(&account, &token),
        ] {
            assert!(matches!(refused, Err(VaultError::GrantPurposeMismatch)));
        }
        assert!(v.wipe_account_secret(&account, &token).unwrap());
        assert!(!v.has_wallet_secret(&account));
        assert!(v.has_wallet_secret(&other));
        assert!(v.wipe_wallet_secret(&id, &token).unwrap());
    }
}
