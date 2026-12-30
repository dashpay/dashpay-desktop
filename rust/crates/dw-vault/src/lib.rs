//! Secret vault of dashwallet-desktop (DESIGN-opus §1.8, DESIGN.md R2 "PIN").
//!
//! One vault per network, in `<network dir>/vault/`:
//! - a random 256-bit data key (DEK) encrypts every record with
//!   XChaCha20-Poly1305; the AAD binds vault id, network, schema version and
//!   record id;
//! - wrap slots unwrap the DEK: **P** (passphrase → Argon2id, calibrated
//!   ≥ 0.5 s, m ≥ 256 MiB, t ≥ 3), **O** (the DEK itself in the OS secret
//!   store, only while unencrypted), **B** (quick unlock: the DEK under a
//!   random 256-bit key the OS keeps behind biometrics; spend-limited);
//! - lock states `NoVault/NoKeys/Unencrypted/Locked/UnlockedMixingOnly/Unlocked`;
//! - single-use, expiring [`AuthGrant`]s checked here, so a buggy view
//!   cannot sign, reveal or wipe without one (the one grant-less signer,
//!   [`Vault::dashpay_crypto_signer`], signs nothing and is engine-only:
//!   dw-engine's `engine_only_vault_calls` test keeps it out of the hosts);
//! - [`VaultSigner`] implements key_wallet's [`key_wallet::Signer`] over the
//!   stored seed; a mixing-only unlock signs CoinJoin-account paths only;
//! - Platform signers are scoped ([`SignerScope`], DASHPAY §3.3): identity
//!   keys, DashPay contact crypto (which never signs) and asset-lock
//!   funding, each refusing every path outside its own ([`paths`]); the
//!   identity signatures and DIP-15 crypto run here so derived scalars stay
//!   in this crate. Two keys leave it: the DIP-15 auto-accept key, and the
//!   master key of an identity scan ([`ScanKey`], under an `IdentityScan`
//!   grant), which platform-wallet's `ScanKeyResolver` requires;
//! - a lease's own key is held by one [`KeyHold`], through which alone its
//!   tokens issue signers; dropping the hold erases the key and no use
//!   begins after it (E0-04 design §3.5).
//!
//! dash-qt parity: "Encrypt wallet" adds slot P and removes slot O, "Change
//! passphrase" re-wraps the DEK (the seed is unchanged), and there is no
//! decrypt back to unencrypted.
//!
//! Residual risks: derived secp256k1 keys are erased with
//! `non_secure_erase` (the compiler may elide it), and key-wallet's
//! `derive_priv` intermediates are not erased; key-wallet's
//! `Mnemonic::phrase` and `to_seed` return unzeroized temporaries that are
//! copied into `Zeroizing` buffers at once; the DEK is not mlocked. The
//! DIP-15 helpers (`dip15`) erase every buffer they own, including the whole
//! state of the SHA-256 under their HMAC (their own implementation, since
//! sha2's hasher cannot erase itself); not libsecp256k1's ECDH stack, nor
//! round variables held in registers or spilled by the compiler. Two
//! outputs leave in types that cannot erase themselves, because
//! platform-wallet's traits name them: the auto-accept key as a secp256k1
//! `SecretKey`, and opened contactInfo plaintext as the library's
//! `ContactInfoOpened` (a plain `Vec`).

pub mod app_connect;
mod crypto;
mod dip15;
mod error;
#[cfg(all(debug_assertions, any(test, feature = "fault-inject")))]
pub mod fault;
mod file;
#[cfg(test)]
mod lock_race_tests;
pub mod mnemonic;
pub mod os_store;
mod owner;
pub mod paths;
mod platform;
#[cfg(test)]
mod sealed_kinds_tests;
mod shared;
mod shielded;
mod signer;
mod types;
mod vault;
mod vote;
mod withdrawal;

pub use crypto::{CALIBRATION_TARGET, KdfParams, KdfPolicy};
pub use error::{MnemonicError, SignerError, VaultError};
pub use os_store::{KeyringOsStore, MemoryOsStore, OsSecretStore};
pub use owner::OwnerKey;
pub use paths::{is_bip44_address, is_bip44_path, is_coinjoin_path};
pub use platform::{ContactInfoOpened, ContactInfoSealed, RegistrationSeed, ScanKey};
pub use shielded::{SHIELDED_ACCOUNT, ShieldedSpendKey};
pub use signer::{SignerScope, VaultSigner, WalletSigner};
pub use types::{
    AuthGrant, CREDITS_PER_DUFF, Clock, Credential, DEFAULT_GRANT_TTL_SECS,
    DEFAULT_QUICK_UNLOCK_SPEND_LIMIT, DeviceAuth, DeviceFailure, DeviceOperation, GrantKind,
    GrantPurpose, GrantToken, KeyHold, LockState, PASSPHRASE_MAX_AGE_SECS, PolicyCommitments,
    QUICK_UNLOCK_SPEND_LIMITS, QuickUnlockPolicy, RevealedMnemonic, SIGNING_WINDOW_SECS,
    SeedDerivation, SignerLife, SystemClock, UnlockScope, VaultConfig, VaultStatus, WalletId,
    WalletSecret,
};
pub use vault::{
    ALL_LINK_KINDS, CheckedPassphraseChange, CoreMnemonicCheck, MASTERNODE_KEY_ROLES,
    MAX_MASTERNODE_KEY_BYTES, MAX_PASSPHRASE_BYTES, MAX_STASHED_LINK_BYTES, MAX_STASHED_LINKS,
    OTHER_KIND, StashedLinkKind, StashedLinkMeta, Vault, WalletBackupBundle, reads_bundle_version,
    throttle_wait_secs,
};
pub use vote::{
    FundingOutcome, FundingVote, NameChoice, NameVote, SignedNameVote, VoteSigner, VotingKey,
    is_contested_label,
};
pub use withdrawal::{WithdrawalDestination, WithdrawalKey};

/// Directory of the vault inside a network data directory.
pub const VAULT_DIR: &str = "vault";

/// What a vault directory holds, read without opening the vault.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VaultDirInfo {
    /// A vault file exists (readable or not).
    pub has_vault: bool,
    /// The vault file names an OS-store slot and the OS store holds its
    /// key. `false` when the store cannot be reached.
    pub has_os_store_key: bool,
}

/// Inspects `dir` (a network's `vault/` directory) for IOS-009's
/// existing-wallet detection. Reads the file and queries the OS store only.
pub fn inspect_vault_dir(dir: &std::path::Path, os_store: &dyn OsSecretStore) -> VaultDirInfo {
    let has_vault = file::file_path(dir).is_file();
    let slot = match file::read(dir) {
        Ok(Some(f)) => f.slot_o,
        _ => None,
    };
    let has_os_store_key = slot.is_some_and(|o| {
        <[u8; 32]>::try_from(o.service.as_slice()).is_ok_and(|service| {
            match os_store.get(&service, &o.label) {
                Ok(v) => v.is_some(),
                Err(e) => {
                    tracing::warn!(error = %e, "OS store unavailable while inspecting a vault");
                    false
                }
            }
        })
    });
    VaultDirInfo {
        has_vault,
        has_os_store_key,
    }
}
