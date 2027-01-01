//! The wallet's Orchard keys for Platform's shielded pool (0.1 E1;
//! m4-dashpay-engine §2.13, §7 item 72).
//!
//! platform-wallet derives them with ZIP-32 from the seed
//! (`OrchardKeySet::from_seed`, `m_orchard/32'/coin'/account'`, coin 5 on
//! mainnet and 1 elsewhere), as iOS and Android do through the FFI; the
//! wallet spends from account 0 and collects tips from identity accounts. Two scopes reach them, and nothing else of
//! the wallet ([`SignerScope::allows`] refuses them every BIP32 key):
//!
//! - [`SignerScope::ShieldedView`], grant-less like the DashPay crypto
//!   signer, so only while the full key needs no prompt: full viewing keys
//!   for account 0 and identity tip accounts, persisted for pool scans.
//!   The spend authority derived beside it is dropped in the vault.
//! - [`SignerScope::ShieldedSpend`], from a `PlatformOp` grant with credits:
//!   the account's whole key set, spend authority included, because the
//!   library's spends (`operations::transfer`, `withdraw`) take the key set
//!   and no signer. The key set leaves the vault for that one spend; the
//!   engine charges the spend to the grant before it asks.

use hkdf::Hkdf;
use hkdf::hmac::{Hmac, Mac};
use platform_wallet::wallet::shielded::{OrchardKeySet, is_shielded_identity_account};
use sha2::Sha256;
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

use crate::SignerError;
use crate::signer::{SignerScope, VaultSigner, WalletSigner};
use crate::types::{GrantPurpose, GrantToken, KeyHold, WalletId};
use crate::vault::Vault;

/// The Orchard account the wallet uses.
pub const SHIELDED_ACCOUNT: u32 = 0;

/// The HKDF salt of the key that tags a shielded move's record
/// ([`ShieldedSpendKey::move_record_tag`]): no other value is keyed by it.
const MOVE_RECORD_SALT: &[u8] = b"dashwallet-desktop:shielded-move-record:v1";

/// The spend authority of a wallet's Orchard account, issued under a
/// `PlatformOp` grant. Holds no secret: the key set is derived when
/// [`Self::keys`] is called, which stops working once the vault locks,
/// changes unlock scope or changes its passphrase (or the grant's hold
/// drops). A key set already returned is the caller's.
#[derive(Clone)]
pub struct ShieldedSpendKey {
    signer: VaultSigner,
}

impl std::fmt::Debug for ShieldedSpendKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ShieldedSpendKey")
            .field("wallet_id", &hex::encode(self.signer.wallet_id()))
            .finish_non_exhaustive()
    }
}

impl ShieldedSpendKey {
    pub fn wallet_id(&self) -> WalletId {
        self.signer.wallet_id()
    }

    /// The account's key set, spend authority included.
    pub fn keys(&self) -> Result<OrchardKeySet, SignerError> {
        self.account_keys(SHIELDED_ACCOUNT)
    }

    /// The tag of a shielded move's record: HMAC-SHA256 of `message` under
    /// a key HKDF-SHA256 derives from the wallet's seed for move records
    /// alone, bound to the wallet. A lease's own key and the vault's give
    /// the same tag; neither the seed nor the derived key leaves the vault.
    pub fn move_record_tag(&self, message: &[u8]) -> Result<[u8; 32], SignerError> {
        let wallet = self.wallet_id();
        self.signer.with_seed(|seed| {
            let mut key = Zeroizing::new([0u8; 32]);
            Hkdf::<Sha256>::new(Some(MOVE_RECORD_SALT), seed)
                .expand(&wallet, &mut key[..])
                .map_err(|_| SignerError::Derivation("hkdf".into()))?;
            let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(&key[..])
                .map_err(|_| SignerError::Derivation("hmac".into()))?;
            mac.update(message);
            Ok(mac.finalize().into_bytes().into())
        })
    }

    /// Whether `tag` is [`Self::move_record_tag`] of `message`, compared in
    /// constant time.
    pub fn verify_move_record_tag(&self, message: &[u8], tag: &[u8]) -> Result<bool, SignerError> {
        let want = self.move_record_tag(message)?;
        Ok(bool::from(want[..].ct_eq(tag)))
    }

    pub fn account_keys(&self, account: u32) -> Result<OrchardKeySet, SignerError> {
        if account != SHIELDED_ACCOUNT && !is_shielded_identity_account(account) {
            return Err(SignerError::PathNotAllowed("Orchard account".into()));
        }
        let network = self.signer.network();
        self.signer
            .with_seed(|seed| orchard_keys(seed, network, account))
    }
}

fn orchard_keys(
    seed: &[u8],
    network: dashcore::Network,
    account: u32,
) -> Result<OrchardKeySet, SignerError> {
    OrchardKeySet::from_seed(seed, network, account)
        .map_err(|e| SignerError::Derivation(e.to_string()))
}

impl Vault {
    /// The identity's DIP-13 master key hash and dedicated external Orchard
    /// address, derived together so a restored slot can be checked before use.
    pub fn shielded_tip_address(
        &self,
        wallet: &WalletId,
        index: u32,
    ) -> Result<([u8; 20], [u8; 43]), crate::VaultError> {
        use platform_wallet::wallet::identity::network::{
            MASTER_KEY_INDEX, derive_identity_auth_key_hash_from_master,
        };
        let account = platform_wallet::shielded_identity_account_index(index)
            .map_err(|e| crate::VaultError::Internal(e.to_string()))?;
        let signer = self.prompt_free_signer(wallet, SignerScope::ShieldedView)?;
        let network = signer.network();
        signer
            .with_seed(|seed| {
                let master = key_wallet::bip32::ExtendedPrivKey::new_master(network, seed)
                    .map_err(|e| SignerError::Derivation(e.to_string()))?;
                let hash = derive_identity_auth_key_hash_from_master(
                    &master,
                    network,
                    index,
                    MASTER_KEY_INDEX,
                )
                .map_err(|e| SignerError::Derivation(e.to_string()))?;
                Ok((
                    hash,
                    orchard_keys(seed, network, account)?
                        .default_address
                        .to_raw_address_bytes(),
                ))
            })
            .map_err(|e| match e {
                SignerError::Locked => crate::VaultError::Locked,
                e => crate::VaultError::Internal(e.to_string()),
            })
    }

    /// The [`ShieldedSpendKey`] of `wallet`, authorized by a redeemed
    /// `PlatformOp` grant for that wallet whose `max_credits` is not 0 (a
    /// spend's quote is in credits); any other grant is
    /// `GrantPurposeMismatch`. Lifetime rules are those of
    /// [`Vault::platform_signer`]. Engine-only, like the scan key.
    pub fn shielded_spend_key(
        &self,
        wallet: &WalletId,
        token: &GrantToken,
    ) -> Result<ShieldedSpendKey, crate::VaultError> {
        self.shielded_spend_key_with(wallet, None, token)
    }

    /// [`Vault::shielded_spend_key`] for a token whose key `hold` holds:
    /// the spend key stops when the hold drops.
    pub fn shielded_spend_key_held(
        &self,
        wallet: &WalletId,
        hold: &KeyHold,
        token: &GrantToken,
    ) -> Result<ShieldedSpendKey, crate::VaultError> {
        self.shielded_spend_key_with(wallet, Some(hold), token)
    }

    fn shielded_spend_key_with(
        &self,
        wallet: &WalletId,
        hold: Option<&KeyHold>,
        token: &GrantToken,
    ) -> Result<ShieldedSpendKey, crate::VaultError> {
        match token.purpose() {
            GrantPurpose::PlatformOp { max_credits, .. } if max_credits != 0 => {}
            _ => return Err(crate::VaultError::GrantPurposeMismatch),
        }
        self.token_signer(wallet, token, SignerScope::ShieldedSpend, hold)
            .map(|signer| ShieldedSpendKey { signer })
    }

    /// The 96-byte full viewing key of `wallet`'s Orchard account 0
    /// (platform-wallet's `AccountViewingKeys::to_fvk_bytes`). No grant: it
    /// can see the account's notes but not spend them, so, like
    /// [`Vault::dashpay_crypto_signer`], it is read only while the full key
    /// needs no prompt; `Locked` or `MixingOnly` otherwise.
    pub fn shielded_viewing_key(&self, wallet: &WalletId) -> Result<[u8; 96], crate::VaultError> {
        self.shielded_viewing_keys(wallet, &[SHIELDED_ACCOUNT])
            .map(|keys| keys[0].1)
    }

    /// The 64-byte external-scope incoming viewing key (`dk ‖ ivk`) of
    /// `wallet`'s Orchard account 0, for its fundraising page: it decrypts
    /// every note the account receives, so it comes only under a
    /// `revealSecret` grant for `wallet`, which it consumes, as the recovery
    /// phrase does. Nothing else of the key set leaves the vault.
    pub fn reveal_shielded_viewing_key(
        &self,
        wallet: &WalletId,
        grant_id: &str,
    ) -> Result<zeroize::Zeroizing<[u8; 64]>, crate::VaultError> {
        let network = self.network();
        self.with_revealed_seed(wallet, grant_id, |seed| {
            orchard_keys(seed, network, SHIELDED_ACCOUNT)
                .map(|keys| zeroize::Zeroizing::new(keys.incoming_viewing_key.to_bytes()))
        })?
        .map_err(|e| crate::VaultError::Internal(e.to_string()))
    }

    /// [`Vault::shielded_viewing_key`] for each of `accounts`: account 0 and
    /// the identity tip accounts (`SHIELDED_IDENTITY_ACCOUNT_BASE` plus an
    /// identity's index), whose viewing keys platform-wallet's seedless bind
    /// also requires; any other account is refused. One seed read for all.
    pub fn shielded_viewing_keys(
        &self,
        wallet: &WalletId,
        accounts: &[u32],
    ) -> Result<Vec<(u32, [u8; 96])>, crate::VaultError> {
        if let Some(account) =
            (accounts.iter()).find(|&&a| a != SHIELDED_ACCOUNT && !is_shielded_identity_account(a))
        {
            return Err(crate::VaultError::Internal(format!(
                "no viewing key for Orchard account {account}"
            )));
        }
        let signer = self.prompt_free_signer(wallet, SignerScope::ShieldedView)?;
        let network = signer.network();
        signer
            .with_seed(|seed| {
                (accounts.iter())
                    .map(|&account| {
                        orchard_keys(seed, network, account)
                            .map(|keys| (account, keys.viewing_keys().to_fvk_bytes()))
                    })
                    .collect()
            })
            .map_err(|e| match e {
                SignerError::Locked => crate::VaultError::Locked,
                e => crate::VaultError::Internal(e.to_string()),
            })
    }
}
