//! Platform key operations of a [`VaultSigner`] (DASHPAY §3.1 `signers.rs`):
//! identity-key signatures and the DIP-15 contact crypto. The engine's
//! adapters implement dpp's `Signer<IdentityPublicKey>` and platform-wallet's
//! `ContactCryptoProvider` over these, so derived scalars stay in this crate;
//! only signatures, public keys, ECDH and HMAC products, ciphertexts and the
//! private contact request entries a scan opened leave it, with two
//! exceptions: the auto-accept key DIP-15 hands out on
//! purpose, and the master key of an identity scan ([`ScanKey`]), which
//! platform-wallet's `ScanKeyResolver` requires and only a `PlatformOp`
//! grant releases.
//!
//! Each operation checks the shape of its path whatever the signer's scope,
//! then the scope's [`KeyUse`] rule. The counterparts are
//! `rs-sdk-ffi/src/mnemonic_resolver_core_signer.rs` (resolver signer) and
//! `rs-platform-wallet-ffi/src/sign_with_mnemonic_resolver.rs` (identity
//! signing) at platform `bc321362b9`; the library's test
//! `SeedCryptoProvider` (`contact_requests.rs:171-345`) is the reference
//! for the outputs.

use dash_sdk::platform::dashpay::{
    PrivateContactRequest, PrivateContactRequestSender, seal_private_contact_request,
};
use dash_sdk::platform::private_document_entries::PrivateDocumentEntries;
use dash_sdk::platform::private_document_scan::PrivateDocumentScan;
use dashcore::hashes::hash160;
use dashcore::signer::double_sha;
use dpp::identity::{Identity, KeyID};
use dpp::platform_value::BinaryData;
use dpp::prelude::{DataContract, Identifier};
use dpp::version::PlatformVersion;
use key_wallet::bip32::{ChildNumber, DerivationPath, ExtendedPrivKey};
use key_wallet::dip9::{
    DASHPAY_CONTACT_INFO_ENC_TO_USER_ID_CHILD, DASHPAY_CONTACT_INFO_PRIVATE_DATA_CHILD,
};
use platform_encryption::PrivateDocumentTarget;
use platform_wallet::PrivateDocumentKeyPaths;
use secp256k1::{PublicKey, SecretKey};
use zeroize::Zeroizing;

use crate::SignerError;
use crate::crypto::Key32;
use crate::signer::{KeyUse, Op, SignerScope, VaultSigner, WalletSigner, sign_compact};
use crate::types::{GrantKind, GrantPurpose, GrantToken, KeyHold, WalletId};
use crate::vault::Vault;
use crate::{dip15, paths};

/// The two DIP-15 contactInfo ciphertexts to publish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContactInfoSealed {
    /// `encToUserId`: AES-256-ECB of the 32-byte contact id.
    pub enc_to_user_id: [u8; 32],
    /// `privateData`: `iv ‖ AES-256-CBC`.
    pub private_data: Vec<u8>,
}

/// A contactInfo document opened with the wallet's keys. `private_data` is
/// the decrypted alias and note: erased on drop, and never shown by `Debug`.
#[derive(Clone, PartialEq, Eq)]
pub struct ContactInfoOpened {
    pub contact_id: [u8; 32],
    pub private_data: Zeroizing<Vec<u8>>,
}

impl std::fmt::Debug for ContactInfoOpened {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContactInfoOpened")
            .field("contact_id", &hex::encode(self.contact_id))
            .field("private_data_len", &self.private_data.len())
            .finish()
    }
}

/// Whether the compressed public key `derived` is the on-chain identity key
/// `key_data`: the key itself (33 bytes, `ECDSA_SECP256K1`) or its HASH160
/// (20 bytes, `ECDSA_HASH160`); any other length never matches.
/// platform-wallet `pubkey_binds_expected_key_data`.
fn key_data_matches(derived: &[u8; 33], key_data: &[u8]) -> bool {
    match key_data.len() {
        33 => derived[..] == *key_data,
        20 => hash160::Hash::hash(derived).as_byte_array()[..] == *key_data,
        _ => false,
    }
}

fn require(shape: bool, path: &DerivationPath) -> Result<(), SignerError> {
    if shape {
        Ok(())
    } else {
        Err(SignerError::PathNotAllowed(path.to_string()))
    }
}

fn secret_bytes(x: &ExtendedPrivKey) -> Zeroizing<[u8; 32]> {
    x.private_key.to_bytes()
}

impl Op<'_> {
    /// The secp256k1 secret key of the identity key at `path`, for key
    /// agreement. A copy: the caller erases it, or hands it to the SDK's
    /// scan-key derivation, which does.
    fn secret_key(&self, path: &DerivationPath) -> Result<SecretKey, SignerError> {
        self.with_key(path, KeyUse::Agreement, |x| {
            SecretKey::from_secret_bytes(*secret_bytes(x))
                .map_err(|e| SignerError::Derivation(e.to_string()))
        })?
    }
}

impl VaultSigner {
    fn require_identity_key(&self, path: &DerivationPath) -> Result<(), SignerError> {
        require(
            paths::identity_auth_key(path, self.network()).is_some(),
            path,
        )
    }

    /// Whether the identity key at `path` is the on-chain key `key_data`
    /// (33-byte public key or its 20-byte HASH160).
    pub fn identity_key_matches(
        &self,
        path: &DerivationPath,
        key_data: &[u8],
    ) -> Result<bool, SignerError> {
        self.require_identity_key(path)?;
        self.with_key(path, KeyUse::PublicKey, |x| {
            key_data_matches(&x.private_key.public_key().to_compressed(), key_data)
        })
    }

    /// Signs `data` with the identity key at `path`, once that key is shown
    /// to be `key_data`: the 65-byte compact recoverable signature over
    /// double-SHA256 that `dashcore::signer::sign` makes (and
    /// `dash_sdk_sign_with_mnemonic_resolver_and_path`, which binds the key
    /// the same way before signing). A key that does not match is
    /// [`SignerError::KeyMismatch`] and nothing is signed. `data` is hashed
    /// before the key is derived, so a large input does not hold up a lock.
    pub fn sign_identity(
        &self,
        path: &DerivationPath,
        key_data: &[u8],
        data: &[u8],
    ) -> Result<[u8; 65], SignerError> {
        self.require_identity_key(path)?;
        let digest: [u8; 32] = double_sha(data)
            .try_into()
            .map_err(|_| SignerError::Derivation("digest length".into()))?;
        self.with_key(path, KeyUse::Sign, |x| {
            let public = x.private_key.public_key().to_compressed();
            if !key_data_matches(&public, key_data) {
                return Err(SignerError::KeyMismatch(path.to_string()));
            }
            Ok(sign_compact(digest, &x.private_key))
        })?
    }

    fn require_platform_address(&self, path: &DerivationPath) -> Result<(), SignerError> {
        require(
            paths::is_platform_payment_address(path, self.network()),
            path,
        )
    }

    /// Whether the DIP-17 payment key at `path` is the one whose HASH160 is
    /// the P2PKH Platform address `hash`.
    pub fn platform_address_matches(
        &self,
        path: &DerivationPath,
        hash: &[u8; 20],
    ) -> Result<bool, SignerError> {
        self.require_platform_address(path)?;
        self.with_key(path, KeyUse::PublicKey, |x| {
            key_data_matches(&x.private_key.public_key().to_compressed(), hash)
        })
    }

    /// Signs `data` with the DIP-17 payment key at `path`, once its HASH160
    /// is shown to be the P2PKH Platform address `hash`: the same 65-byte
    /// compact recoverable signature over double-SHA256 as
    /// [`Self::sign_identity`] (dpp's `AddressWitness::P2pkh` carries it).
    /// Another key is [`SignerError::KeyMismatch`] and nothing is signed.
    pub fn sign_platform_address(
        &self,
        path: &DerivationPath,
        hash: &[u8; 20],
        data: &[u8],
    ) -> Result<[u8; 65], SignerError> {
        self.require_platform_address(path)?;
        let digest: [u8; 32] = double_sha(data)
            .try_into()
            .map_err(|_| SignerError::Derivation("digest length".into()))?;
        self.with_key(path, KeyUse::Sign, |x| {
            let public = x.private_key.public_key().to_compressed();
            if !key_data_matches(&public, hash) {
                return Err(SignerError::KeyMismatch(path.to_string()));
            }
            Ok(sign_compact(digest, &x.private_key))
        })?
    }

    /// DIP-15 ECDH between the identity key at `path` (an encryption or
    /// decryption key) and `peer`: `SHA256((y&1|2) ‖ x)` of the shared
    /// point (as `platform_encryption::derive_shared_key_ecdh`).
    pub fn ecdh_shared_secret(
        &self,
        path: &DerivationPath,
        peer: &PublicKey,
    ) -> Result<Zeroizing<[u8; 32]>, SignerError> {
        self.require_identity_key(path)?;
        self.with_key(path, KeyUse::Agreement, |x| {
            let mut secret = SecretKey::from_secret_bytes(*x.private_key.to_bytes())
                .map_err(|e| SignerError::Derivation(e.to_string()))?;
            let shared = dip15::ecdh(&secret, peer);
            secret.non_secure_erase();
            Ok(shared)
        })?
    }

    /// DIP-15 `accountReference`: the identity key at `path` keys the
    /// HMAC mask over `compact_xpub`.
    pub fn account_reference(
        &self,
        path: &DerivationPath,
        compact_xpub: &[u8],
        account_index: u32,
        version: u32,
    ) -> Result<u32, SignerError> {
        self.require_identity_key(path)?;
        self.with_key(path, KeyUse::Agreement, |x| {
            dip15::account_reference(&secret_bytes(x), compact_xpub, account_index, version)
        })
    }

    /// Inverse of [`Self::account_reference`]: `(version, account_index)`.
    pub fn unmask_account_reference(
        &self,
        path: &DerivationPath,
        compact_xpub: &[u8],
        account_reference: u32,
    ) -> Result<(u32, u32), SignerError> {
        self.require_identity_key(path)?;
        self.with_key(path, KeyUse::Agreement, |x| {
            dip15::unmask_account_reference(account_reference, &secret_bytes(x), compact_xpub)
        })
    }

    /// Runs `f` on the `(encToUserId, privateData)` contactInfo AES keys
    /// `root/65536'/derivation_index'` and `root/65537'/derivation_index'`
    /// (`root` an identity key), in one operation, so whatever `f` makes
    /// with them exists before any later lock returns and is released only
    /// under the epoch it was made in.
    fn with_contact_info_keys<T>(
        &self,
        root: &DerivationPath,
        derivation_index: u32,
        f: impl FnOnce(&Key32, &Key32) -> T,
    ) -> Result<T, SignerError> {
        self.require_identity_key(root)?;
        let step = |i| {
            key_wallet::bip32::ChildIndex::new(i)
                .map(|i| ChildNumber::from_idx(i, true))
                .map_err(|e| SignerError::Derivation(e.to_string()))
        };
        let index = step(derivation_index)?;
        let enc_path = root.extend([step(DASHPAY_CONTACT_INFO_ENC_TO_USER_ID_CHILD)?, index]);
        let data_path = root.extend([step(DASHPAY_CONTACT_INFO_PRIVATE_DATA_CHILD)?, index]);
        self.run(
            &[
                (KeyUse::ContactInfo, &enc_path),
                (KeyUse::ContactInfo, &data_path),
            ],
            |op| {
                let enc_key = op.with_key(&enc_path, KeyUse::ContactInfo, secret_bytes)?;
                let data_key = op.with_key(&data_path, KeyUse::ContactInfo, secret_bytes)?;
                Ok(f(&enc_key, &data_key))
            },
        )
    }

    /// DIP-15 contactInfo seal: `encToUserId` (AES-256-ECB) and
    /// `privateData` (AES-256-CBC with `iv`) under the two keys at
    /// `root/65536'/derivation_index'` and `root/65537'/derivation_index'`.
    pub fn contact_info_seal(
        &self,
        root: &DerivationPath,
        derivation_index: u32,
        contact_id: &[u8; 32],
        private_data: &[u8],
        iv: &[u8; 16],
    ) -> Result<ContactInfoSealed, SignerError> {
        self.with_contact_info_keys(root, derivation_index, |enc_key, data_key| {
            ContactInfoSealed {
                enc_to_user_id: dip15::encrypt_enc_to_user_id(enc_key, contact_id),
                private_data: dip15::encrypt_private_data(data_key, iv, private_data),
            }
        })
    }

    /// Inverse of [`Self::contact_info_seal`].
    pub fn contact_info_open(
        &self,
        root: &DerivationPath,
        derivation_index: u32,
        enc_to_user_id: &[u8; 32],
        private_data: &[u8],
    ) -> Result<ContactInfoOpened, SignerError> {
        self.with_contact_info_keys(root, derivation_index, |enc_key, data_key| {
            Ok(ContactInfoOpened {
                contact_id: dip15::decrypt_enc_to_user_id(enc_key, enc_to_user_id),
                private_data: dip15::decrypt_private_data(data_key, private_data)?,
            })
        })?
    }

    /// Sorts each of `pages`, each read from its start position of the
    /// store of the private document type `document_type_name` of
    /// `data_contract_id`, with the identity keys at `keys`: the entries the
    /// wallet's identities received, sent, and refused
    /// (`PrivateDocumentScanKeys::scan_page`). Every key and the outgoing
    /// viewing keys built from them are derived and erased in this one
    /// operation; only the sorted entries leave.
    pub fn scan_private_document_pages(
        &self,
        keys: &PrivateDocumentKeyPaths,
        data_contract_id: Identifier,
        document_type_name: &str,
        pages: &[(u64, &PrivateDocumentEntries)],
    ) -> Result<Vec<PrivateDocumentScan>, SignerError> {
        let paths: Vec<&DerivationPath> = keys
            .recipients
            .iter()
            .flat_map(|(_, keys)| keys.iter().map(|(_, path)| path))
            .chain(keys.senders.iter().map(|(_, _, path)| path))
            .collect();
        for path in &paths {
            self.require_identity_key(path)?;
        }
        let uses: Vec<(KeyUse, &DerivationPath)> = paths
            .iter()
            .map(|path| (KeyUse::Agreement, *path))
            .collect();
        let target = PrivateDocumentTarget {
            contract_id: data_contract_id.to_buffer(),
            document_type_name,
        };
        self.run(&uses, |op| {
            let scan_keys = keys.scan_keys(|path| op.secret_key(path))?;
            Ok(pages
                .iter()
                .map(|(start_position, page)| scan_keys.scan_page(&target, *start_position, page))
                .collect())
        })
    }

    /// Seals `request` from `sender`, whose encryption key
    /// `sender_encryption_key_id` is the identity key at
    /// `sender_encryption_key_path`, to the key `recipient_key_id` of
    /// `recipient`, with `signature`, the identity signer's signature of the
    /// request by `signing_key_id` (dash-sdk `seal_private_contact_request`).
    /// This signs nothing. The encryption key and the outgoing viewing key
    /// the SDK derives from it are erased here; only the sealed entry leaves.
    /// The outer error is the signer's; the inner one the SDK's refusal.
    #[allow(clippy::too_many_arguments)]
    pub fn seal_private_contact_request(
        &self,
        sender_encryption_key_path: &DerivationPath,
        dashpay_contract: &DataContract,
        sender: &Identity,
        sender_encryption_key_id: KeyID,
        signing_key_id: KeyID,
        signature: &[u8; 65],
        recipient: &Identity,
        recipient_key_id: KeyID,
        request: &PrivateContactRequest,
        esk_seed: &[u8; 32],
        platform_version: &PlatformVersion,
    ) -> Result<Result<BinaryData, Box<dash_sdk::Error>>, SignerError> {
        self.with_encryption_key(sender_encryption_key_path, |secret| {
            seal_private_contact_request(
                dashpay_contract,
                &PrivateContactRequestSender {
                    identity: sender,
                    encryption_key_id: sender_encryption_key_id,
                    encryption_secret_key: secret,
                    signing_key_id,
                    signature,
                },
                recipient,
                recipient_key_id,
                request,
                esk_seed,
                platform_version,
            )
            .map_err(Box::new)
        })
    }

    fn with_encryption_key<T>(
        &self,
        path: &DerivationPath,
        f: impl FnOnce(&SecretKey) -> T,
    ) -> Result<T, SignerError> {
        /// Erased on drop, so a panic in `f` erases it too.
        struct Erased(SecretKey);
        impl Drop for Erased {
            fn drop(&mut self) {
                self.0.non_secure_erase();
            }
        }
        self.require_identity_key(path)?;
        self.run(&[(KeyUse::Agreement, path)], |op| {
            let secret = Erased(op.secret_key(path)?);
            Ok(f(&secret.0))
        })
    }

    /// The DIP-15 auto-accept private key at `m/9'/coin'/16'/expiry'`: the
    /// one key that leaves the vault on purpose (the `dapk` QR is a bearer
    /// credential for contact auto-acceptance only). Any other path is
    /// refused whatever the scope, as the resolver signer's
    /// `export_auto_accept_private_key` does (stricter: the coin type must
    /// be the vault's).
    pub fn export_auto_accept_key(
        &self,
        path: &DerivationPath,
    ) -> Result<Zeroizing<[u8; 32]>, SignerError> {
        require(paths::is_auto_accept_key(path, self.network()), path)?;
        self.with_key(path, KeyUse::Export, secret_bytes)
    }
}

/// The seed and master key of one wallet for an identity scan
/// (platform-wallet's `ScanKeyResolver`, whose discovery derives every probed
/// identity key from the seed, so nothing narrower serves). Holds no secret:
/// each is read when [`Self::seed`] or [`Self::master_key`] is called, and that
/// stops working once the vault locks, changes unlock scope or changes its
/// passphrase. A key already
/// returned is the caller's: the vault cannot revoke it, and it erases itself
/// only when dropped. Issued by [`Vault::scan_key`] under an
/// `IdentityScan` grant.
#[derive(Clone)]
pub struct ScanKey {
    signer: VaultSigner,
}

impl std::fmt::Debug for ScanKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScanKey")
            .field("wallet_id", &hex::encode(self.signer.wallet_id()))
            .finish_non_exhaustive()
    }
}

impl ScanKey {
    pub(crate) fn new(signer: VaultSigner) -> Self {
        debug_assert_eq!(signer.scope(), SignerScope::Full);
        Self { signer }
    }

    pub fn wallet_id(&self) -> WalletId {
        self.signer.wallet_id()
    }

    /// The wallet's master extended private key: every key of the wallet.
    /// It erases itself when dropped (key-wallet `ExtendedPrivKey: Drop`).
    pub fn master_key(&self) -> Result<ExtendedPrivKey, SignerError> {
        self.signer
            .with_key(&DerivationPath::master(), KeyUse::Export, |x| x.clone())
    }

    /// The wallet's 64-byte seed, for a scan that also checks the keys whose
    /// trees start at the seed (post-quantum and P-384 identity keys), which
    /// no BIP32 key reaches. The rules are those of [`Self::master_key`].
    pub fn seed(&self) -> Result<Zeroizing<[u8; 64]>, SignerError> {
        self.signer.export_seed()
    }
}

impl Vault {
    /// The [`ScanKey`] of `wallet`, authorized by a redeemed `IdentityScan`
    /// grant for that wallet whose key is the vault's (review DW-E0-03 M1:
    /// the master key never leaves without one). Any other grant, a capped
    /// `PlatformOp` flow grant included, is `GrantPurposeMismatch` (E0-04
    /// design §3.2). The unattended bring-up (DASHPAY §3.2) authorizes that
    /// grant itself with `Credential::None`, which works only while the full
    /// key needs no prompt (`Unencrypted`, or `Unlocked` with scope Full). A
    /// passphrase grant on a locked or mixing-only vault carries its own key
    /// and issues the scan key only through its hold
    /// ([`Vault::scan_key_held`]); here it is `InvalidArgument`. Lifetime
    /// rules are those of [`Vault::platform_signer`]. Engine-only: dw-engine's
    /// `engine_only_vault_calls` test keeps it out of the hosts.
    pub fn scan_key(
        &self,
        wallet: &WalletId,
        token: &GrantToken,
    ) -> Result<ScanKey, crate::VaultError> {
        self.scan_key_with(wallet, None, token)
    }

    /// [`Vault::scan_key`] for a token whose key `hold` holds: the scan key
    /// stops when the hold drops (a master key already returned is the
    /// caller's). Engine-only, as `scan_key`.
    pub fn scan_key_held(
        &self,
        wallet: &WalletId,
        hold: &KeyHold,
        token: &GrantToken,
    ) -> Result<ScanKey, crate::VaultError> {
        self.scan_key_with(wallet, Some(hold), token)
    }

    fn scan_key_with(
        &self,
        wallet: &WalletId,
        hold: Option<&KeyHold>,
        token: &GrantToken,
    ) -> Result<ScanKey, crate::VaultError> {
        if token.purpose().kind() != GrantKind::IdentityScan {
            return Err(crate::VaultError::GrantPurposeMismatch);
        }
        self.token_signer(wallet, token, SignerScope::Full, hold)
            .map(ScanKey::new)
    }
}

/// The seed of one wallet for a registration resumed from its tracked asset
/// lock: platform-wallet derives the new identity's keys from it once more,
/// before anything is signed, so a funded lock never registers the keys of
/// another slot. Holds no secret; its rules are those of [`ScanKey::seed`].
/// Issued by [`Vault::registration_seed`] under a `PlatformOp` grant that
/// caps credits.
#[derive(Clone)]
pub struct RegistrationSeed {
    signer: VaultSigner,
}

impl std::fmt::Debug for RegistrationSeed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RegistrationSeed")
            .field("wallet_id", &hex::encode(self.signer.wallet_id()))
            .finish_non_exhaustive()
    }
}

impl RegistrationSeed {
    pub fn seed(&self) -> Result<Zeroizing<[u8; 64]>, SignerError> {
        self.signer.export_seed()
    }
}

impl Vault {
    /// The [`RegistrationSeed`] of `wallet`, authorized by a redeemed
    /// `PlatformOp` grant for that wallet that caps credits and whose key is
    /// the vault's. Any other grant is `GrantPurposeMismatch`; one with its
    /// own key issues only through its hold
    /// ([`Self::registration_seed_held`]). Engine-only, as
    /// [`Self::scan_key`]: dw-engine asks for it in a registration's lease.
    pub fn registration_seed(
        &self,
        wallet: &WalletId,
        token: &GrantToken,
    ) -> Result<RegistrationSeed, crate::VaultError> {
        self.registration_seed_with(wallet, None, token)
    }

    /// [`Self::registration_seed`] for a token whose key `hold` holds: it
    /// stops when the hold drops.
    pub fn registration_seed_held(
        &self,
        wallet: &WalletId,
        hold: &KeyHold,
        token: &GrantToken,
    ) -> Result<RegistrationSeed, crate::VaultError> {
        self.registration_seed_with(wallet, Some(hold), token)
    }

    fn registration_seed_with(
        &self,
        wallet: &WalletId,
        hold: Option<&KeyHold>,
        token: &GrantToken,
    ) -> Result<RegistrationSeed, crate::VaultError> {
        if !matches!(token.purpose(), GrantPurpose::PlatformOp { max_credits, .. } if max_credits > 0)
        {
            return Err(crate::VaultError::GrantPurposeMismatch);
        }
        self.token_signer(wallet, token, SignerScope::Full, hold)
            .map(|signer| RegistrationSeed { signer })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_data_binding() {
        let sk = dashcore::ecdsa::EcdsaSecretKey::from_bytes(&[7; 32]).unwrap();
        let pk = sk.public_key().to_compressed();
        assert!(key_data_matches(&pk, &pk));
        let h = hash160::Hash::hash(&pk);
        assert!(key_data_matches(&pk, h.as_byte_array()));
        let mut other = pk;
        other[5] ^= 1;
        assert!(!key_data_matches(&pk, &other));
        assert!(!key_data_matches(&pk, &h.as_byte_array()[..19]));
        assert!(!key_data_matches(&pk, &[]));
        assert!(!key_data_matches(&pk, &[0; 32]));
    }
}
