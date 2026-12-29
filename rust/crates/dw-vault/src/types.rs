//! Public value types of the vault.

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use zeroize::Zeroizing;

use crate::VaultError;
use crate::crypto::{KdfPolicy, Key32};
use crate::os_store::{KeyringOsStore, OsSecretStore};
use crate::withdrawal::WithdrawalDestination;

/// 32-byte network-scoped wallet id (key-wallet's `compute_wallet_id`).
pub type WalletId = [u8; 32];

/// Lock state of a network's vault (QT-022, QT-111/112, IOS-013).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LockState {
    /// No vault file on this network yet.
    NoVault,
    /// Unencrypted vault that holds no wallet secret yet (every wallet is
    /// watch-only). An encrypted vault without secrets reports
    /// `Locked`/`Unlocked`, because adding keys needs the passphrase.
    NoKeys,
    /// The data key lives in the OS secret store (slot O); no passphrase.
    Unencrypted,
    /// Passphrase-protected; the data key is not in memory.
    Locked,
    /// Data key in memory; signing limited to the CoinJoin account (QT-112).
    UnlockedMixingOnly,
    /// Data key in memory.
    Unlocked,
}

/// What `unlock` makes available.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnlockScope {
    Full,
    /// dash-qt "Unlock for mixing only".
    MixingOnly,
}

/// In-memory snapshot of the vault.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultStatus {
    pub state: LockState,
    /// A passphrase slot exists.
    pub encrypted: bool,
    /// Slot B (quick unlock) is enrolled.
    pub quick_unlock_enrolled: bool,
    pub legacy_quick_unlock: bool,
    pub device_unlocked: bool,
    pub failed_attempts: u32,
    /// Seconds until the next passphrase attempt is accepted, when throttled.
    pub retry_after_secs: Option<u64>,
    /// Wallets with a seed record, sorted.
    pub wallets_with_secrets: Vec<WalletId>,
    /// A link stashed before the vault existed (or a seal that failed) is
    /// still plaintext beside the vault: the last seal failed, or a crash
    /// stopped it (DP5-01 D26). The vault works as usual; the next unlock or
    /// stash call that has the key or `stash.pub` seals it.
    pub unsealed_links: bool,
    /// Locked while CoinJoin mixing continues ([`crate::Vault::lock_for_mixing`]):
    /// `state` is `Locked`, and the data key stays in memory for the mixing
    /// signers alone until mixing ends, a lock, an unlock or the process exits.
    pub mixing_continues: bool,
    /// An encrypted vault still has a retiring OS-store copy of a previous
    /// data key recorded in `vault.dwv` because deleting it (or clearing the
    /// record) did not finish yet. The vault is encrypted; retirement retries
    /// after `slot_p` opens on unlock, passphrase change, recovery or destroy.
    pub os_key_retirement_pending: bool,
    /// How many `vault.dwv.replaced-*` copies a Forgot passphrase recovery
    /// left beside the vault: counted at open and at each recovery. They
    /// hold the replaced vault's secrets under its passphrase, and deleting
    /// the vault keeps them.
    pub replaced_vault_copies: u32,
    /// Fully unlocked with the key a backup is sealed with
    /// ([`crate::Vault::backup_bundle`]). [`crate::Vault::unlock_quick`]
    /// does not bring it; the passphrase does, also to an open vault.
    pub backup_key: bool,
}

/// Credential presented to [`crate::Vault::authorize`].
#[derive(Clone, Copy)]
pub enum Credential<'a> {
    /// Vault passphrase bytes. Does not change the lock state: on a locked or
    /// mixing-only vault the unwrapped key serves the issued grant only.
    Passphrase(&'a [u8]),
    /// The 32-byte wrap key the OS biometric store released (slot B). Issues
    /// `Spend`, `Payment`, `PlatformOp`, `ShieldPayment`, `SignMessage` and
    /// `MasternodeWithdraw` grants whose combined value
    /// ([`GrantPurpose::quick_unlock_value`]) is within the quick-unlock
    /// spending limit, only while the passphrase was entered within
    /// [`PASSPHRASE_MAX_AGE_SECS`]. Like `Passphrase`, it does not change the
    /// lock state.
    QuickUnlock(&'a [u8]),
    Device,
    /// No credential: accepted when the vault is unencrypted, or unlocked
    /// with scope Full for purposes other than
    /// [`GrantPurpose::requires_credential`] ones. Whether the app allows
    /// it for a payment is the host's setting: "ask for my passphrase for
    /// every payment", or the post-unlock signing window under the
    /// quick-unlock spend limit.
    None,
}

impl std::fmt::Debug for Credential<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Credential::Passphrase(_) => "Passphrase(<redacted>)",
            Credential::QuickUnlock(_) => "QuickUnlock(<redacted>)",
            Credential::Device => "Device",
            Credential::None => "None",
        })
    }
}

/// What a grant authorizes (DESIGN-opus §1.8 "Auth grants").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GrantPurpose {
    /// Signing a transaction that debits at most `max_duffs`.
    Spend {
        max_duffs: u64,
    },
    /// [`Self::Spend`] for the one payment whose terms hash to `payment`
    /// (whom it pays and how much, dw-engine's `PaymentTerms`): the engine
    /// signs no other under it.
    Payment {
        max_duffs: u64,
        payment: [u8; 32],
    },
    RevealSecret,
    SignMessage,
    ChangeCredential,
    Wipe,
    /// Platform writes (E0-04 design §3.1): `max_duffs` caps the Core
    /// funding (asset locks for registration and top-up), `max_credits` the
    /// credits state transitions spend. A cap of 0 means that part is not
    /// granted. Yields scoped signers ([`crate::Vault::platform_signer`]).
    PlatformOp {
        max_duffs: u64,
        max_credits: u64,
    },
    ShieldPayment {
        max_duffs: u64,
        plan: [u8; 32],
    },
    /// The identity scan (E0-04 design §3.2): the only grant that releases
    /// the wallet's master key ([`crate::Vault::scan_key`]). Uncapped.
    IdentityScan,
    /// Governance votes cast with the wallet's masternode voting keys
    /// (MG-05 §1): yields a [`crate::VoteSigner`], which signs funding votes
    /// and nothing else. Moves no funds, so it has no cap.
    Governance,
    /// Masternode Core transactions (ProRegTx, ProUpRegTx, the shared
    /// masternode's; MG-05 §1, §2, MG-04b §6.3):
    /// `max_duffs` caps what each one takes out of the wallet, the outputs
    /// to scripts it does not own plus the fee. Yields a
    /// [`crate::SignerScope::MasternodeOwner`] signer
    /// ([`crate::Vault::masternode_signer`]).
    MasternodeOp {
        max_duffs: u64,
    },
    /// One Platform credit withdrawal from a masternode's owner identity
    /// (MG-13 P12): `pro_tx_hash` (wire order) is the masternode the user
    /// acted on, `max_credits` caps its amount and `destination` is the
    /// output script the user approved for a payout-key withdrawal (`None`:
    /// an owner-key one, which Drive pays to the registered payout address).
    /// Yields one single-use [`crate::SignerScope::MasternodeWithdrawal`]
    /// signer bound to all three
    /// ([`crate::Vault::masternode_withdrawal_signer`]).
    MasternodeWithdraw {
        pro_tx_hash: [u8; 32],
        max_credits: u64,
        destination: Option<WithdrawalDestination>,
    },
    /// One App Connect login (DashPay Connect): the request whose ephemeral
    /// key hashes to `request` (`hash160`), on the terms whose digest is
    /// `plan`, spending at most `max_credits` of the identity's credits on
    /// the identity update and the response. Yields a
    /// [`crate::SignerScope::PlatformIdentity`] signer and a
    /// [`crate::SignerScope::AppConnect`] one bound to `request`, which
    /// alone derives and seals that request's application keys. Always
    /// needs a credential: the keys leave the wallet, sealed to the app.
    AppConnect {
        max_credits: u64,
        request: [u8; 20],
        plan: [u8; 32],
    },
    /// Disconnecting one App Connect login (`app_connect_disconnect`): the
    /// login on `identity` whose request hashes to `request` (`hash160`),
    /// spending at most `max_credits` of the identity's credits on the
    /// MASTER-signed identity update that disables that app's keys. Yields a
    /// [`crate::SignerScope::PlatformIdentity`] signer only (never
    /// `AppConnect`). Always needs a passphrase: it updates the identity with
    /// its MASTER key.
    AppDisconnect {
        max_credits: u64,
        identity: [u8; 32],
        request: [u8; 20],
        revision: u64,
        confirmed_legacy_keys: bool,
        prior_conflict: Option<[u8; 16]>,
    },
    /// Signing one external Platform state transition (`dashpay://sign`, DIP
    /// pasta-app-connect): bound to the transition's owner `identity`, the
    /// SHA-256 digest of its unsigned canonical `signable_bytes`
    /// (`transition_hash`), and the exact unbound `key_id` the approval sheet
    /// selected. Yields a [`crate::SignerScope::PlatformIdentity`] signer only.
    /// Always needs a credential.
    AppSign {
        identity: [u8; 32],
        transition_hash: [u8; 32],
        key_id: u32,
    },
}

/// [`GrantPurpose`] without its payload; what a call expects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GrantKind {
    Spend,
    Payment,
    RevealSecret,
    SignMessage,
    ChangeCredential,
    Wipe,
    PlatformOp,
    ShieldPayment,
    IdentityScan,
    Governance,
    MasternodeOp,
    MasternodeWithdraw,
    AppConnect,
    AppDisconnect,
    AppSign,
}

/// Platform's fixed rate: credits per duff.
pub const CREDITS_PER_DUFF: u64 = 1000;

impl GrantPurpose {
    pub fn kind(&self) -> GrantKind {
        match self {
            GrantPurpose::Spend { .. } => GrantKind::Spend,
            GrantPurpose::Payment { .. } => GrantKind::Payment,
            GrantPurpose::RevealSecret => GrantKind::RevealSecret,
            GrantPurpose::SignMessage => GrantKind::SignMessage,
            GrantPurpose::ChangeCredential => GrantKind::ChangeCredential,
            GrantPurpose::Wipe => GrantKind::Wipe,
            GrantPurpose::PlatformOp { .. } => GrantKind::PlatformOp,
            GrantPurpose::ShieldPayment { .. } => GrantKind::ShieldPayment,
            GrantPurpose::IdentityScan => GrantKind::IdentityScan,
            GrantPurpose::Governance => GrantKind::Governance,
            GrantPurpose::MasternodeOp { .. } => GrantKind::MasternodeOp,
            GrantPurpose::MasternodeWithdraw { .. } => GrantKind::MasternodeWithdraw,
            GrantPurpose::AppConnect { .. } => GrantKind::AppConnect,
            GrantPurpose::AppDisconnect { .. } => GrantKind::AppDisconnect,
            GrantPurpose::AppSign { .. } => GrantKind::AppSign,
        }
    }

    /// Whether a grant of this purpose acts on one wallet and is bound to it
    /// (every purpose except `ChangeCredential`, which acts on the vault).
    pub fn wallet_scoped(&self) -> bool {
        !matches!(self, GrantPurpose::ChangeCredential)
    }

    /// Whether this purpose needs a credential (passphrase, or quick unlock
    /// in M2) whenever the vault has a passphrase slot, even while it is
    /// unlocked or inside the signing window: revealing the phrase, wiping a
    /// wallet, changing a credential, a vote, and a masternode owner
    /// operation (which can move every future reward for a fee), an App
    /// Connect login (which hands keys to an app), and an App Disconnect
    /// (which updates the identity with its MASTER key).
    pub fn requires_credential(&self) -> bool {
        matches!(
            self,
            GrantPurpose::RevealSecret
                | GrantPurpose::Wipe
                | GrantPurpose::ChangeCredential
                | GrantPurpose::Governance
                | GrantPurpose::MasternodeOp { .. }
                | GrantPurpose::AppConnect { .. }
                | GrantPurpose::AppDisconnect { .. }
                | GrantPurpose::AppSign { .. }
        )
    }

    /// Whether a redeemed grant of this purpose may obtain a full signer.
    /// `PlatformOp` gets scoped signers (`Vault::platform_signer`),
    /// `IdentityScan` the identity-scan key (`Vault::scan_key`),
    /// `Governance` a vote signer (`Vault::vote_signer`), `MasternodeOp`
    /// a `MasternodeOwner` signer (`Vault::masternode_signer`) and
    /// `MasternodeWithdraw` a single-use `MasternodeWithdrawal` signer
    /// (`Vault::masternode_withdrawal_signer`) instead.
    pub(crate) fn signs(&self) -> bool {
        matches!(
            self,
            GrantPurpose::Spend { .. } | GrantPurpose::Payment { .. } | GrantPurpose::SignMessage
        )
    }

    /// What this grant counts against the quick-unlock spending limit, in
    /// duffs (E0-04 design §3.7): `max_duffs` for `Spend`, `Payment` and
    /// `ShieldPayment`; `max_duffs + ceil(max_credits / CREDITS_PER_DUFF)`
    /// for `PlatformOp`; `ceil(max_credits / CREDITS_PER_DUFF)` for
    /// `MasternodeWithdraw`, as `PlatformOp`'s credits count (MG-13 P12);
    /// 0 for `SignMessage`; `None` for a purpose quick unlock never issues,
    /// every [`Self::requires_credential`] one among them (MG-05 D2).
    /// Saturates at `u64::MAX`, which is above every spending limit.
    pub fn quick_unlock_value(&self) -> Option<u64> {
        match *self {
            GrantPurpose::Spend { max_duffs }
            | GrantPurpose::Payment { max_duffs, .. }
            | GrantPurpose::ShieldPayment { max_duffs, .. } => Some(max_duffs),
            GrantPurpose::PlatformOp {
                max_duffs,
                max_credits,
            } => Some(max_duffs.saturating_add(max_credits.div_ceil(CREDITS_PER_DUFF))),
            GrantPurpose::MasternodeWithdraw { max_credits, .. } => {
                Some(max_credits.div_ceil(CREDITS_PER_DUFF))
            }
            GrantPurpose::SignMessage => Some(0),
            _ => None,
        }
    }
}

/// An issued grant. Grants live in vault memory only and are revoked when
/// the vault locks or its unlock scope changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthGrant {
    pub id: String,
    pub purpose: GrantPurpose,
    /// The wallet the grant is bound to; `None` for vault-wide purposes.
    pub wallet: Option<WalletId>,
    /// UNIX seconds after which the grant is refused.
    pub expires_at: u64,
    /// Consumed by its first redemption.
    pub single_use: bool,
}

/// Proof that a grant was redeemed. Not cloneable and only built by the
/// vault, so holding one means the authorization check passed. Bound to
/// the vault that redeemed it: another vault, or the same vault file
/// opened again, refuses it (review DW-E0-03 r2 M1). Valid until that
/// vault locks, changes unlock scope or changes its passphrase; a token
/// from a signing-window grant also ends with its window. A signer it
/// issued before then runs to its own limits.
pub struct GrantToken {
    pub(crate) purpose: GrantPurpose,
    pub(crate) wallet: Option<WalletId>,
    /// The random id of the [`crate::Vault`] instance that redeemed it.
    pub(crate) vault_instance: [u8; 32],
    /// That vault's epoch at redemption.
    pub(crate) epoch: u64,
    /// The signing window a credential-free grant came from.
    pub(crate) window: Option<u64>,
    /// Which data key the token acts with.
    pub(crate) key: KeySource,
    /// Set when the token first issues a signer and never cleared: such a
    /// token is never held ([`crate::Vault::hold_key`]), even once that
    /// signer is gone (review DW-E0-04-P1 r2).
    pub(crate) issued: AtomicBool,
}

/// The data key a grant token or a signer acts with.
#[derive(Clone)]
pub(crate) enum KeySource {
    /// The vault's own key, while it is in memory with full scope.
    Vault,
    /// The grant's own copy (a passphrase or quick-unlock grant on a locked
    /// or mixing-only vault); zeroized when the last holder drops.
    Own(Arc<Key32>),
    /// A grant's own key moved into a [`KeyHold`]; usable only while the
    /// hold lives (E0-04 design §3.5).
    Held(Arc<HeldKey>),
    /// The key [`crate::Vault::lock_for_mixing`] keeps for mixing: only the
    /// CoinJoin signers carry it, and nothing else reads it.
    Mixing,
}

impl KeySource {
    /// A copy of the own key for one use: `Ok(None)` for the vault's key,
    /// `Locked` once a held key's [`KeyHold`] has dropped. Every use of a
    /// held key starts here, so none begins after the drop.
    pub(crate) fn copy(&self) -> Result<Option<Key32>, VaultError> {
        match self {
            KeySource::Vault | KeySource::Mixing => Ok(None),
            KeySource::Own(key) => Ok(Some(Zeroizing::new(***key))),
            KeySource::Held(held) => held.copy().map(Some),
        }
    }

    /// `Locked` once a held key's [`KeyHold`] has dropped; makes no copy.
    pub(crate) fn check(&self) -> Result<(), VaultError> {
        match self {
            KeySource::Held(held) if !held.live() => Err(VaultError::Locked),
            _ => Ok(()),
        }
    }

    fn describe(&self) -> &'static str {
        match self {
            KeySource::Vault => "vault",
            KeySource::Own(_) => "own",
            KeySource::Held(_) => "held",
            KeySource::Mixing => "mixing",
        }
    }
}

/// The key of one [`KeyHold`], present until the hold drops. Liveness is
/// this mutex's state, not a reference count: every use copies the key
/// while holding the mutex, and the hold's `Drop` drops the key in place
/// (erasing its bytes) holding the same mutex. So each use is ordered wholly before
/// or after the drop, and one that begins after it finds nothing, however
/// many copies operations already under way still hold (review
/// DW-E0-04-P1 r1 GPT, high).
pub(crate) struct HeldKey(Mutex<Option<Key32>>);

impl HeldKey {
    fn slot(&self) -> MutexGuard<'_, Option<Key32>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn copy(&self) -> Result<Key32, VaultError> {
        self.slot()
            .as_ref()
            .map(|key| Zeroizing::new(**key))
            .ok_or(VaultError::Locked)
    }

    pub(crate) fn live(&self) -> bool {
        self.slot().is_some()
    }
}

/// The one holder of a grant set's own data key (E0-04 design §3.5), made
/// by [`crate::Vault::hold_key`]. The held tokens issue signers only through
/// it ([`crate::Vault::platform_signer_held`], [`crate::Vault::signer_held`],
/// [`crate::Vault::scan_key_held`]; anywhere else they are refused with
/// `InvalidArgument`). Dropping it erases the key: an operation already
/// under way finishes with the copy it took, and every later call of a
/// signer it issued fails `Locked`. Not cloneable.
pub struct KeyHold {
    pub(crate) key: Arc<HeldKey>,
}

impl KeyHold {
    pub(crate) fn new(key: Key32) -> Self {
        Self {
            key: Arc::new(HeldKey(Mutex::new(Some(key)))),
        }
    }

    /// Whether `token`'s own key was moved into this hold.
    pub fn holds(&self, token: &GrantToken) -> bool {
        matches!(&token.key, KeySource::Held(k) if Arc::ptr_eq(k, &self.key))
    }
}

impl Drop for KeyHold {
    fn drop(&mut self) {
        // Dropped in place, under the mutex: `Zeroizing` erases the bytes
        // where they live. (`take()` would move them out and erase only
        // the copy, leaving the slot's bytes behind.)
        *self.key.slot() = None;
    }
}

/// The life of a signer that stops with its owner whatever key it signs
/// with ([`crate::Vault::shield_drain_signer`]): a vault-key signer
/// otherwise lives until the vault's next epoch. Dropping it ends every
/// signer issued against it: an operation already under way finishes, and
/// every later call fails `Locked`. Not cloneable.
pub struct SignerLife(Arc<()>);

impl SignerLife {
    pub fn new() -> Self {
        Self(Arc::new(()))
    }

    pub(crate) fn watch(&self) -> std::sync::Weak<()> {
        Arc::downgrade(&self.0)
    }
}

impl Default for SignerLife {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for SignerLife {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SignerLife")
    }
}

impl std::fmt::Debug for KeyHold {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("KeyHold(<redacted>)")
    }
}

impl std::fmt::Debug for GrantToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GrantToken")
            .field("purpose", &self.purpose)
            .field("wallet", &self.wallet.map(hex::encode))
            .field("key", &self.key.describe())
            .finish_non_exhaustive()
    }
}

impl GrantToken {
    pub fn purpose(&self) -> GrantPurpose {
        self.purpose
    }

    /// The wallet the grant was bound to.
    pub fn wallet(&self) -> Option<WalletId> {
        self.wallet
    }

    /// The duff cap of a `Spend`, `PlatformOp` or `MasternodeOp` grant.
    pub fn max_duffs(&self) -> Option<u64> {
        match self.purpose {
            GrantPurpose::Spend { max_duffs }
            | GrantPurpose::Payment { max_duffs, .. }
            | GrantPurpose::PlatformOp { max_duffs, .. }
            | GrantPurpose::ShieldPayment { max_duffs, .. }
            | GrantPurpose::MasternodeOp { max_duffs } => Some(max_duffs),
            _ => None,
        }
    }

    /// The credit cap of a `PlatformOp` or `MasternodeWithdraw` grant.
    pub fn max_credits(&self) -> Option<u64> {
        match self.purpose {
            GrantPurpose::PlatformOp { max_credits, .. }
            | GrantPurpose::MasternodeWithdraw { max_credits, .. } => Some(max_credits),
            _ => None,
        }
    }

    /// Whether the token carries a grant's own data key, directly or in a
    /// [`KeyHold`]: it was authorized on a vault that held no full-scope
    /// key.
    pub fn has_own_key(&self) -> bool {
        !matches!(self.key, KeySource::Vault)
    }
}

/// How the 64-byte seed of a wallet was derived from its phrase.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SeedDerivation {
    /// Standard BIP39 (NFKD, full salt).
    Bip39,
    /// Dash Core `CMnemonic::ToSeed` (no NFKD, salt cut at 256 bytes).
    /// `weak_checksum`: only Core's weak checksum accepts the phrase.
    DashCore { weak_checksum: bool },
    /// A raw 64-byte BIP32 seed imported without its phrase (dumpwallet
    /// `# HD seed:`, dashd `dumphdinfo`; QT-107/108). The wallet has no
    /// recovery phrase: no mnemonic records are stored.
    RawSeed,
}

/// Secret material of one wallet, as stored in the vault.
pub struct WalletSecret {
    /// The recovery phrase as the vault returns it on reveal (normalized:
    /// single spaces; lower case for Core-compatible phrases). Empty for
    /// [`SeedDerivation::RawSeed`].
    pub mnemonic: Zeroizing<Vec<u8>>,
    /// BIP39 passphrase ("25th word"); empty when none.
    pub mnemonic_passphrase: Zeroizing<Vec<u8>>,
    /// The seed every key of the wallet derives from.
    pub seed: Zeroizing<[u8; 64]>,
    pub derivation: SeedDerivation,
}

impl std::fmt::Debug for WalletSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WalletSecret")
            .field("derivation", &self.derivation)
            .finish_non_exhaustive()
    }
}

/// A revealed recovery phrase. Both fields are secret.
pub struct RevealedMnemonic {
    pub phrase: Zeroizing<Vec<u8>>,
    pub bip39_passphrase: Zeroizing<Vec<u8>>,
}

impl std::fmt::Debug for RevealedMnemonic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RevealedMnemonic(<redacted>)")
    }
}

/// Wall clock in UNIX seconds. Injected so grant expiry and throttling can be
/// tested without sleeping.
pub trait Clock: Send + Sync {
    fn now_secs(&self) -> u64;

    /// Monotonic instant for deadlines that a wall-clock change must not move.
    /// The default is the process clock. A test clock overrides it so a test
    /// can expire a window without sleeping.
    fn monotonic(&self) -> Instant {
        Instant::now()
    }

    /// The wall clock, compared with [`Self::monotonic`] to notice a sleep
    /// or a clock step. The default is the system clock.
    fn wall(&self) -> SystemTime {
        SystemTime::now()
    }
}

/// [`Clock`] backed by `SystemTime`.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_secs(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceOperation {
    Enroll,
    Open,
}

#[derive(Debug)]
pub struct DeviceFailure {
    pub error: VaultError,
    pub created: bool,
}

pub trait DeviceAuth: Send + Sync {
    fn available(&self) -> bool;
    fn derive(
        &self,
        dir: &std::path::Path,
        label: &str,
        operation: DeviceOperation,
    ) -> Result<Zeroizing<[u8; 32]>, DeviceFailure>;
    fn remove(&self, dir: &std::path::Path, label: &str) -> Result<(), VaultError>;
}

/// Vault construction options.
#[derive(Clone)]
pub struct VaultConfig {
    /// Argon2id parameter choice for new passphrase slots.
    pub kdf: KdfPolicy,
    /// Slot O backend.
    pub os_store: Arc<dyn OsSecretStore>,
    pub device_auth: Option<Arc<dyn DeviceAuth>>,
    pub clock: Arc<dyn Clock>,
    /// Lifetime of issued grants.
    pub grant_ttl_secs: u64,
}

impl Default for VaultConfig {
    fn default() -> Self {
        Self {
            kdf: KdfPolicy::Calibrated,
            os_store: Arc::new(KeyringOsStore::new()),
            device_auth: None,
            clock: Arc::new(SystemClock),
            grant_ttl_secs: DEFAULT_GRANT_TTL_SECS,
        }
    }
}

impl std::fmt::Debug for VaultConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VaultConfig")
            .field("kdf", &self.kdf)
            .field("os_store", &self.os_store.name())
            .field("grant_ttl_secs", &self.grant_ttl_secs)
            .finish_non_exhaustive()
    }
}

/// Where the host keeps, outside the vault file, the generation at which
/// each vault last sealed its spending limit
/// ([`crate::Vault::attach_policy_commitments`]). A file whose policy is
/// older than the commitment counts as having limit 0, and so does every
/// policy while the commitment cannot be read. `commit` raises the stored
/// value to at least `generation` in one durable step, never lowers it, and
/// returns what is stored.
pub trait PolicyCommitments: Send + Sync {
    fn committed(&self, vault_id: &[u8]) -> Result<Option<u64>, String>;
    fn commit(&self, vault_id: &[u8], generation: u64) -> Result<u64, String>;
    fn forget(&self, vault_id: &[u8]) -> Result<(), String>;
}

/// Default grant lifetime: long enough for one confirm-and-sign round.
pub const DEFAULT_GRANT_TTL_SECS: u64 = 120;

/// The iOS biometric spending-limit options (IOS-016): 0, 0.1, 0.5, 1 and
/// 5 DASH, in duffs.
pub const QUICK_UNLOCK_SPEND_LIMITS: [u64; 5] =
    [0, 10_000_000, 50_000_000, 100_000_000, 500_000_000];
/// Spending limit of a new enrolment: 0.5 DASH (iOS default).
pub const DEFAULT_QUICK_UNLOCK_SPEND_LIMIT: u64 = 50_000_000;
/// Quick unlock is refused once the passphrase was last entered longer ago
/// than this: 7 days (iOS).
pub const PASSPHRASE_MAX_AGE_SECS: u64 = 7 * 24 * 60 * 60;

/// How long a passphrase unlock covers signing under the quick-unlock spend
/// limit without asking again. Memory only: it ends at this deadline, at
/// lock, when the machine sleeps, or when the process quits. It is not the
/// 7-day freshness rule above.
pub const SIGNING_WINDOW_SECS: u64 = 5 * 60;

/// Quick-unlock rules `Vault::authorize` enforces (DESIGN-opus §1.8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuickUnlockPolicy {
    /// Slot B exists.
    pub enrolled: bool,
    /// Largest combined value of a quick-unlock grant set
    /// ([`GrantPurpose::quick_unlock_value`]).
    pub spend_limit_duffs: u64,
    pub passphrase_max_age_secs: u64,
    /// Last successful passphrase check (UNIX seconds), if known.
    pub last_passphrase_at: Option<u64>,
    /// While unlocked: the sealed limit no longer authenticates (its
    /// manifest does), so it counts as none: `spend_limit_duffs` is 0, every
    /// payment asks and quick unlock pays nothing until the limit is set
    /// again (#173 item 10). Re-enrolling quick unlock does not repair it.
    pub limit_unreadable: bool,
}
