//! The vault: lock state, unlocking and locking, credentials and grants,
//! quick unlock, recovery, and the BIP39 helpers hosts call before a wallet
//! exists.
//!
//! Every call that runs Argon2id or writes the vault file goes through
//! `NetworkSession::vault_op` (blocking pool, lock-state event on change);
//! the ones that end the vault's epoch on purpose go through
//! `revoking_vault_op` or `change_passphrase`, as dw-ffi's `Vault` does.
//!
//! Secrets the renderer sends (passphrases,
//! phrases) are moved into `Zeroizing` buffers as soon as the command body
//! starts; the renderer's own copies (DOM values, JS strings) cannot be
//! zeroed (G-01 H-01). Quick-unlock key material never crosses IPC.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use dw_engine::{EngineError, NetworkSession, SendFailure};
use dw_engine::platform::{PlatformPayment, RevokeCause};
use dw_vault::mnemonic::{Checksum, Language};
use dw_vault::{Credential, GrantPurpose, MnemonicError, UnlockScope};
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use zeroize::Zeroizing;

use crate::api::identity::credits::WithdrawAmount;
use crate::api::social::PaymentSourceName;
use crate::dto::platform::LockOutcome;
use crate::payment_words::PaymentWords;
use crate::dto::{LockStatus, mirror_enum};
use crate::device_unlock::{
    DeviceKeyState, DevicePrompt, DeviceSecret, DeviceStoreError, DeviceUnavailableReason, DeviceUnlockStatus, EarlierBackup, KeptWay, PinLimit,
    PinMark, PinProbeStatus, Slot, SlotKind,
};
use crate::error::{AppCode, AppError, EngineCode, VaultCode};
use crate::ipc::commands;
use crate::phrase_backup::PhraseBackup;
use crate::state::{AppState, parse_wallet_id};

pub(crate) const EXCLUDED: &[(&str, &str)] = &[
    (
        "NetworkSession::add_account",
        "dwcli only, until the app has its screens (docs/design/ACCOUNTS.md)",
    ),
    (
        "NetworkSession::remove_wallet",
        "internal: `remove_wallet_and_accounts` for a wallet without accounts",
    ),
    (
        "NetworkSession::account_wallets",
        "internal: an account's phrase backup fact is its wallet's",
    ),
    (
        "Vault::account_secret",
        "internal: `NetworkSession::add_account` derives an account's seed with it; no seed reaches the host",
    ),
    (
        "NetworkSession::unlisted_wallets",
        "not offered yet (#3445)",
    ),
    (
        "NetworkSession::open_unlisted_wallet",
        "not offered yet (#3445)",
    ),
    (
        "NetworkSession::remove_unlisted_wallet",
        "not offered yet (#3445)",
    ),
    (
        "Vault::wallets_held",
        "internal: `NetworkSession::unlisted_wallets` compares them with the list",
    ),
    (
        "Vault::wallet_secret",
        "internal: `NetworkSession::open_unlisted_wallet` adds the wallet with it; no seed reaches the host",
    ),
    (
        "Vault::account_ids",
        "internal: the engine finds the number of a wallet's next account with it",
    ),
    (
        "Vault::store_account_secret",
        "internal: `NetworkSession::add_account` stores the seed it derived with it",
    ),
    (
        "Vault::recover_with_accounts",
        "internal: `NetworkSession::recover_vault` keeps the keys of the wallet's accounts with it",
    ),
    (
        "Vault::wipe_account_secret",
        "internal: `NetworkSession::remove_wallet` takes a wallet's accounts along with it",
    ),
    (
        "Vault::signing_window_open",
        "internal: `quick_unlock_policy` reports it; the host does not call it",
    ),
    (
        "Vault::signing_window_covers",
        "internal: `authorize_set` decides the window under the same lock as the grant insert",
    ),
    (
        "Vault::signing_window_remaining",
        "internal: `quick_unlock_policy` reports the duff still left in the window",
    ),
    (
        "Vault::window_lease_allowed",
        "internal: the engine's lease checks a composed set of window grants against the sealed limit",
    ),
    (
        "NetworkSession::adopt_signing_window_default",
        "internal: `create_vault` stores the signing window for the encrypted vault it made",
    ),
    (
        "NetworkSession::set_payment_auth_row_for_test",
        "test-only (`test-support`): writes a legacy payment-auth row to prove an upgrade still asks",
    ),
    (
        "Vault::end_signing_window",
        "internal: a sleep in this process ends the window; lock drops it with the key",
    ),
    (
        "Vault::attach_policy_commitments",
        "internal: the engine attaches the app database's policy commitments when it opens a session",
    ),
    (
        "Vault::require_signing_window_heartbeat",
        "internal: the app requires the sleep watcher's beats for every vault it opens",
    ),
    (
        "Vault::keep_signing_window_until_locked",
        "internal: a phone's app keeps the window until the lock for every vault it opens (shell::vault_lock::window_lasts)",
    ),
    (
        "Vault::signing_window_until_locked",
        "internal: `quick_unlock_policy` reports it as `signingWindowSecs` 0",
    ),
    (
        "Vault::signing_window_heartbeat",
        "internal: the process sleep watcher beats on every tick it saw no sleep in",
    ),
    (
        "Vault::set_signing_window_allowed",
        "internal: the engine tells the vault the stored \"ask every payment\" choice",
    ),
    (
        "NetworkSession::fail_next_payment_auth_write_for_test",
        "test-only (`test-support`): proves vault creation does not fail on the setting's write",
    ),
    (
        "Vault::signing_window_allowed",
        "internal: tests read the choice the engine gave the vault",
    ),

    (
        "Vault::seal_shielded_metadata",
        "internal: encrypts the engine's local Shielded Activity and dispatch metadata",
    ),
    (
        "Vault::open_shielded_metadata",
        "internal: opens local Shielded metadata for engine Activity reads after full unlock",
    ),
    (
        "Vault::stash_link",
        "internal: the engine's `NetworkSession::stash_link` calls it after classifying the link itself (DP5-01 D3)",
    ),
    (
        "Vault::stashed_links",
        "internal: reached through `NetworkSession::stashed_links` (`stashed_links`)",
    ),
    (
        "Vault::take_stashed_link",
        "internal: reached through `NetworkSession::take_stashed_link` (`open_stashed_link`), which passes only the kinds it hands back",
    ),
    (
        "Vault::read_stashed_invitation",
        "internal: the engine's invitation status and claim read the stashed link in place (DP5-02 D13); never handed to a host",
    ),
    (
        "Vault::hold_stashed_link",
        "internal: the engine holds an open claim's link against the stash's expiry and eviction (DP5-03 D12); never a host's",
    ),
    (
        "Vault::retain_stashed_link_holds",
        "internal: the engine's bring-up keeps only the open claims' link holds (DP5-03 D12); never a host's",
    ),
    (
        "Vault::forget_stashed_link",
        "internal: reached through `NetworkSession::forget_invitation` (`forget_invitation`) and `NetworkSession::forget_stashed_link` (`dismiss_stashed_link`)",
    ),
    (
        "NetworkSession::lock_vault_sync",
        "internal: superseded by `lock` (`lock_vault`, async, awaits the lease drain); dw-ffi's synchronous `Vault::lock` maps to it for the frozen Swift shells, and the console and the relock timer use it",
    ),
    (
        "NetworkSession::lock_for_quit",
        "internal: the app's quit (`AppState::lock_for_quit`) and the engine's shutdown lock for the rest of the process",
    ),
    (
        "NetworkSession::start_hangs",
        "internal: what the app's quit does not wait for (`AppState::begin_quit`)",
    ),
    (
        "NetworkSession::lock_vault_unadmitted",
        "internal: the phone shell's fail-closed Auto-Lock (`shell::vault_lock`) when the engine's auto-lock fails or is held up",
    ),
    (
        "Vault::with_revealed_seed",
        "internal: a closure over the seed for the engine's own key derivations (masternode keys, MG), never a host call",
    ),
    (
        "Vault::store_masternode_key",
        "internal: reached through `Masternodes::attach_key`, which checks the key first (MG-03 D8, MG-01 D7)",
    ),
    (
        "Vault::masternode_key",
        "deferred (MG-03/MG-05): reading an attached key is bound with the Masternodes domain and its grant purposes (MG-01 D11)",
    ),
    (
        "Vault::masternode_key_roles",
        "internal: reached through the masternodes facade's rows (`MasternodeRoles::attached`, MG-03 D8, MG-01 D15)",
    ),
    (
        "Vault::masternode_key_id",
        "internal: the engine records an attached key's id from it after a vault write whose outcome it couldn't tell, and compares every recorded id with it once a session (MG-03 D31, D34)",
    ),
    (
        "Vault::delete_masternode_keys",
        "internal: reached through `Masternodes::untrack` and `detach_key` (MG-03 D8, MG-00 D22)",
    ),
    (
        "Vault::shielded_tip_address",
        "internal: the engine verifies the identity master key and its dedicated Orchard address before publishing a tip address",
    ),
    (
        "Vault::shielded_viewing_key",
        "internal: the engine binds the Orchard account's viewing key from it, prompt-free, at the Platform start or the first shielded call (m4 §2.13); never a host's",
    ),
    (
        "Vault::shielded_viewing_keys",
        "internal: the engine binds account 0's and each identity tip account's viewing key from it, prompt-free, as platform-wallet's seedless bind requires; never a host's",
    ),
    (
        "Vault::shielded_spend_key",
        "internal: reached through `DashPay::shielded_send`, `unshield_to_core` and `unshield_to_platform`, which redeem their `ShieldedSpend` grant for one spend, and `shielded_move`/`shielded_move_finish`, which redeem one for the reviewed transitions of one move (m4 §2.13)",
    ),
    (
        "Vault::shield_drain_signer",
        "internal: the shield drain (\"Move mixed coins\" to Shielded) issues its funding signer from the `Spend` grant it redeems, inside its lease; never a host's",
    ),
    (
        "Vault::shield_drain_signer_held",
        "internal: the shield drain's funding signer for a token whose key the drain's lease holds; never a host's",
    ),
    (
        "Vault::shielded_spend_key_held",
        "internal: the engine's shielded spends read the spend key under the call permit's key hold (m4 §2.13); never a host's",
    ),
    (
        "Vault::grant_identity_key_matches",
        "internal: the engine's contact-request writes ask it before they redeem a grant (DP2-02); the UI sees the refusal",
    ),
    (
        "Vault::redeem_grant_holding_key",
        "internal: the engine's contact-request writes redeem their grant through it (DP2-02); the grant comes from `authorize` as for any write",
    ),
    (
        "Vault::open",
        "internal: the engine opens the vault when it opens a network",
    ),
    (
        "Vault::dir",
        "internal: a path the engine owns",
    ),
    (
        "Vault::vault_id",
        "internal: keys the engine's per-vault settings (`paymentAuthentication`); the id itself means nothing to the UI",
    ),
    (
        "Vault::network",
        "internal: `openNetwork` returns the network",
    ),
    (
        "Vault::lock",
        "internal: `lock` goes through NetworkSession::lock_vault, which revokes the leases around the vault's own lock",
    ),
    (
        "Vault::is_writing",
        "internal: what the app's quit waits for (`AppState::begin_quit`)",
    ),
    (
        "Vault::hold_writes_for_test",
        "test-only (`fault-inject`): keeps a change of the vault file under way",
    ),
    (
        "Vault::end_unlocks",
        "internal: the quit goes through NetworkSession::lock_for_quit, which locks right after it",
    ),
    (
        "Vault::lock_for_mixing",
        "internal: `autoLock` goes through NetworkSession::auto_lock_vault, which revokes the leases around it",
    ),
    (
        "Vault::end_lock_for_mixing",
        "internal: the engine locks fully once mixing ends (NetworkSession::auto_lock_vault)",
    ),
    (
        "Vault::mixing_continues",
        "internal: `Vault::status` carries it (`mixingContinues`)",
    ),
    (
        "Vault::lock_state",
        "internal: `Vault::status` carries the state",
    ),
    (
        "Vault::lock_state_with_origin",
        "internal: the engine separates passphrase and device unlocks for identity discovery",
    ),
    (
        "Vault::retry_device_removals",
        "internal: network session startup retries removal of retired device credentials",
    ),
    (
        "Vault::change_passphrase",
        "internal: `change_passphrase` goes through NetworkSession::change_passphrase, which verifies before it revokes (DEC-134)",
    ),
    (
        "Vault::epoch",
        "internal: the lease table compares epochs around `vault_op`",
    ),
    (
        "Vault::purge_expired_grants",
        "internal: the engine purges grants on its own events",
    ),
    (
        "Vault::check_grant",
        "internal: the engine checks a grant before it spends or signs",
    ),
    (
        "Vault::grant_purpose",
        "internal: the engine reads a grant's purpose to bind it to a lease",
    ),
    (
        "Vault::return_window_charge",
        "internal: a Shielded move gives back to the signing window what it did not send",
    ),
    (
        "Vault::grant_holds_key",
        "internal: a Shielded move reads whether its grant holds its own key to set its ceiling of transitions",
    ),
    (
        "Vault::redeem_grant",
        "internal: the engine redeems the grants the commands pass it",
    ),
    (
        "Vault::hold_key",
        "internal: key holds back the lease table's grants",
    ),
    (
        "Vault::signer",
        "internal: signers never cross the IPC boundary; the engine builds them under a redeemed grant",
    ),
    (
        "Vault::signer_held",
        "internal: signers never cross the IPC boundary; the lease table builds them",
    ),
    (
        "Vault::platform_signer",
        "internal: Platform signers are built by the engine under a PlatformOp grant",
    ),
    (
        "Vault::platform_signer_held",
        "internal: Platform signers are built by the lease table",
    ),
    (
        "Vault::vote_signer",
        "internal: the vote signer is built by the engine under a Governance grant (MG-05)",
    ),
    (
        "Vault::vote_signer_held",
        "internal: the vote signer is built by the lease table (MG-05)",
    ),
    (
        "Vault::masternode_signer",
        "internal: masternode signers are built by the engine under a MasternodeOp grant (MG-05)",
    ),
    (
        "Vault::masternode_signer_held",
        "internal: masternode signers are built by the lease table (MG-05)",
    ),
    (
        "Vault::masternode_withdrawal_signer",
        "internal: the evonode credit withdrawal's single-use signer is built by the engine's lease under a MasternodeWithdraw grant (MG-13 P3, P12)",
    ),
    (
        "Vault::masternode_withdrawal_signer_held",
        "internal: the evonode credit withdrawal's single-use signer is built by the lease table (MG-13 P12)",
    ),
    (
        "Vault::dashpay_crypto_signer",
        "internal: the DashPay signer is built by the engine's bring-up and leases",
    ),
    (
        "Vault::mixing_signer",
        "internal: the CoinJoin session builds its mixing signer",
    ),
    (
        "Vault::mixing_funding_signer",
        "internal: the CoinJoin session builds its funding signer",
    ),
    (
        "Vault::scan_key",
        "internal: the identity scan holds the master key inside the engine",
    ),
    (
        "Vault::scan_key_held",
        "internal: the identity scan holds the master key inside the engine",
    ),
    (
        "Vault::store_wallet_secret",
        "internal: `importWallet` and the backup restore store seeds, never the host directly",
    ),
    (
        "Vault::delete_wallet_secret",
        "internal: `removeWallet` and a failed import delete a wallet's records",
    ),
    (
        "Vault::wipe_wallet_secret",
        "internal: `removeWallet` redeems the Wipe grant and calls it",
    ),
    (
        "Vault::holds_wallet_secret",
        "internal: an import asks it which keys were there before its own; never a host call",
    ),
    (
        "Vault::save_again",
        "internal: an import that finds the keys in the vault already saves them again before the wallet is listed",
    ),
    (
        "Vault::has_wallet_secret",
        "internal: `WalletSummary.watchOnly` and `LockStatus.walletsWithSecrets` report it",
    ),
    (
        "Vault::holds_nothing",
        "internal: whether an open vault whose key the phone lost takes a new PIN; `device_unlock_status` reports that as `newPinDue`",
    ),
    (
        "Vault::has_wallet_mnemonic",
        "internal: `WalletSummary.hasMnemonic` reports it",
    ),
    (
        "Vault::seed_derivation",
        "internal: the engine reads how a stored seed was derived (strict BIP39 or Dash Core) when it restores keys",
    ),
    (
        "Vault::export_wallet_secret",
        "internal: the Dash Core export reads the seed inside the engine",
    ),
    (
        "Vault::core_mnemonic_check",
        "internal: the Dash Core compatibility checks run inside the engine",
    ),
    (
        "Vault::backup_bundle",
        "internal: backup bundles are written by the engine's backup scheduler",
    ),
    (
        "Vault::open_backup_bundle",
        "internal: backup bundles are read by the engine's restore",
    ),
    (
        "Vault::wrote_bundle",
        "internal: the engine's backup bookkeeping",
    ),
    (
        "Vault::own_key_only",
        "internal: the engine's backup bookkeeping",
    ),
    (
        "Vault::takes_current_passphrase",
        "internal: the engine's backup bookkeeping",
    ),
    (
        "Vault::old_copies_follow",
        "internal: the engine has the app's older copies follow only a passphrase the user types",
    ),
    (
        "Vault::reseal_backup_bundle",
        "internal: after a passphrase change the engine makes the automatic backups over for the new passphrase",
    ),
];

/// Dash Core caps `walletpassphrase`'s timeout at this many seconds.
const MAX_RELOCK_SECS: u64 = 100_000_000;

/// The payment a `payment` purpose is for. The engine reads whom it pays and
/// how much from here, binds the grant to that (`dw_engine::PaymentTerms`),
/// and words the phone's own prompt with it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum PaymentTarget {
    /// The open draft `draft`, as it stands when the grant is asked for.
    /// `received_duffs`: what its review says the payees get in all
    /// (`TxEstimate.totalSent`). One that pays another amount by now, as the
    /// fee taken out of it changed, is `send.grant_invalid`: review it again.
    Draft { draft: u64, received_duffs: u64 },
    /// Signing exactly this PSBT (base64).
    Psbt { psbt: String },
    /// One address, before a draft of it exists: a two-step payment's second
    /// step, or a console send. `received_duffs`: with the fee taken out of
    /// the amount, what the payee then gets; `null`: the fee is on top.
    Address {
        address: String,
        amount_duffs: u64,
        received_duffs: Option<u64>,
    },
}

/// The payment a `platformOp` grant is issued for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum PlatformPaymentTarget {
    /// `contactPay` of `credits` by `identity` to `contact` from `source`.
    Contact {
        identity: String,
        contact: String,
        #[ts(type = "string")]
        #[serde(with = "crate::dto::credits")]
        credits: u64,
        source: PaymentSourceName,
    },
    /// `shieldedSend` of `credits` to the Shielded address `to`.
    Shielded {
        to: String,
        #[ts(type = "string")]
        #[serde(with = "crate::dto::credits")]
        credits: u64,
    },
    /// `unshieldToCore` of `credits` to the Dash address `to`.
    Core {
        to: String,
        #[ts(type = "string")]
        #[serde(with = "crate::dto::credits")]
        credits: u64,
    },
    /// `creditsWithdraw` of `amount` of `identity`'s credits to the Dash
    /// address `to`.
    Withdrawal {
        identity: String,
        to: String,
        amount: WithdrawAmount,
    },
}

impl PlatformPaymentTarget {
    fn payment(&self) -> Result<PlatformPayment, AppError> {
        Ok(match self {
            Self::Contact { identity, contact, credits, source } => {
                PlatformPayment::contact(identity.trim(), contact.trim(), *credits, (*source).into())?
            }
            Self::Shielded { to, credits } => PlatformPayment::shielded(to, *credits),
            Self::Core { to, credits } => PlatformPayment::core(to, *credits),
            Self::Withdrawal { identity, to, amount } => {
                PlatformPayment::withdrawal(identity.trim(), to, (*amount).into())?
            }
        })
    }
}

/// What a grant authorizes (E0-04 design §3.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum GrantPurposeSpec {
    ShieldPayment {
        max_duffs: u64,
        #[ts(type = "string")]
        #[serde(with = "crate::dto::hex_array")]
        plan: [u8; 32],
    },
    /// Core coins the engine sends where it chooses itself (CoinJoin moves, a
    /// stuck lock's self-spend, a proposal's fee), at most `max_duffs`. It
    /// pays no one the user names: that is `payment`.
    Spend { max_duffs: u64 },
    /// `draftPrepare`, `signPsbt` and the like: the payment `to` names, debiting
    /// at most `max_duffs`, and no other.
    Payment { max_duffs: u64, to: PaymentTarget },
    /// Revealing the recovery phrase.
    RevealSecret,
    /// `signMessage`.
    SignMessage,
    /// Passphrase change, vault encryption, quick-unlock enrolment and policy.
    /// Not bound to a wallet.
    ChangeCredential,
    /// `removeWallet`.
    Wipe,
    /// Platform writes: Core funding up to `max_duffs`, credits up to `max_credits`.
    /// With `to`, for that payment alone: it pays nothing else, and that payment
    /// takes no other grant.
    PlatformOp {
        max_duffs: u64,
        #[ts(type = "string")]
        #[serde(with = "crate::dto::credits")]
        max_credits: u64,
        #[ts(optional)]
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<PlatformPaymentTarget>,
    },
    /// The identity scan, the only grant that releases the wallet's master key.
    IdentityScan,
    /// Governance votes with the wallet's voting keys; signs no transaction.
    Governance,
    /// Masternode transactions (ProRegTx, ProUpRegTx): each may take at most
    /// `max_duffs` out of the wallet, fee included.
    MasternodeOp { max_duffs: u64 },
    MasternodeWithdraw {
        #[ts(type = "string")]
        #[serde(with = "crate::dto::hex_array")]
        pro_tx_hash: [u8; 32],
        #[ts(type = "string")]
        #[serde(with = "crate::dto::credits")]
        max_credits: u64,
        #[ts(type = "string | null")]
        #[serde(with = "crate::dto::hex_array::option")]
        destination_hash: Option<[u8; 32]>,
    },
    /// One App Connect login (`app_connect_approve`): the request and plan
    /// its quote named, credits up to `max_credits`. Needs the passphrase
    /// every time: never quick unlock or a cached unlock.
    AppConnect {
        #[ts(type = "string")]
        #[serde(with = "crate::dto::credits")]
        max_credits: u64,
        #[ts(type = "string")]
        #[serde(with = "crate::dto::hex_array")]
        request: [u8; 20],
        #[ts(type = "string")]
        #[serde(with = "crate::dto::hex_array")]
        plan: [u8; 32],
    },
    /// Disconnecting one App Connect login (`app_connect_disconnect`): the
    /// login on `identity` whose request hashes to `request` and credits up to
    /// `max_credits`. Needs the passphrase every time: never quick unlock or a
    /// cached unlock.
    AppDisconnect {
        #[ts(type = "string")]
        #[serde(with = "crate::dto::credits")]
        max_credits: u64,
        #[ts(type = "string")]
        #[serde(with = "crate::dto::hex_array")]
        identity: [u8; 32],
        #[ts(type = "string")]
        #[serde(with = "crate::dto::hex_array")]
        request: [u8; 20],
        #[ts(type = "string")]
        #[serde(with = "crate::dto::credits")]
        revision: u64,
        #[serde(default)]
        confirmed_legacy_keys: bool,
        #[ts(type = "string | null")]
        #[serde(default, with = "crate::dto::hex_array::option")]
        prior_conflict: Option<[u8; 16]>,
    },
    /// Signing one external Platform state transition (`app_sign_approve`):
    /// bound to the transition's owner `identity`, its canonical signable
    /// digest (`transition_hash`), and the exact approved `key_id`. Needs the
    /// passphrase every time.
    AppSign {
        #[ts(type = "string")]
        #[serde(with = "crate::dto::hex_array")]
        identity: [u8; 32],
        #[ts(type = "string")]
        #[serde(with = "crate::dto::hex_array")]
        transition_hash: [u8; 32],
        key_id: u32,
    },
}

/// What a payment purpose counts as before its terms are read: enough for
/// its value ([`GrantPurpose::quick_unlock_value`]), never issued.
const UNREAD_PAYMENT: [u8; 32] = [0; 32];

/// What the vault is asked for. It holds no payment: `authorize_specs` binds the
/// one `to` names.
impl From<GrantPurposeSpec> for GrantPurpose {
    fn from(p: GrantPurposeSpec) -> Self {
        use GrantPurposeSpec as S;
        match p {
            S::Spend { max_duffs } => GrantPurpose::Spend { max_duffs },
            S::Payment { max_duffs, .. } => GrantPurpose::Payment {
                max_duffs,
                payment: UNREAD_PAYMENT,
            },
            S::ShieldPayment { max_duffs, plan } => GrantPurpose::ShieldPayment { max_duffs, plan },
            S::RevealSecret => GrantPurpose::RevealSecret,
            S::SignMessage => GrantPurpose::SignMessage,
            S::ChangeCredential => GrantPurpose::ChangeCredential,
            S::Wipe => GrantPurpose::Wipe,
            S::PlatformOp {
                max_duffs,
                max_credits,
                to: _,
            } => GrantPurpose::PlatformOp {
                max_duffs,
                max_credits,
            },
            S::IdentityScan => GrantPurpose::IdentityScan,
            S::Governance => GrantPurpose::Governance,
            S::MasternodeOp { max_duffs } => GrantPurpose::MasternodeOp { max_duffs },
            S::MasternodeWithdraw { mut pro_tx_hash, max_credits, destination_hash } => {
                pro_tx_hash.reverse();
                GrantPurpose::MasternodeWithdraw {
                    pro_tx_hash, max_credits,
                    destination: destination_hash.map(dw_vault::WithdrawalDestination::from_bytes),
                }
            }
            S::AppConnect {
                max_credits,
                request,
                plan,
            } => GrantPurpose::AppConnect {
                max_credits,
                request,
                plan,
            },
            S::AppDisconnect {
                max_credits,
                identity,
                request,
                revision,
                confirmed_legacy_keys,
                prior_conflict,
            } => GrantPurpose::AppDisconnect {
                max_credits,
                identity,
                request,
                revision,
                confirmed_legacy_keys,
                prior_conflict,
            },
            S::AppSign {
                identity,
                transition_hash,
                key_id,
            } => GrantPurpose::AppSign {
                identity,
                transition_hash,
                key_id,
            },
        }
    }
}

/// A payment's grant on its own does not say whom it pays: the vault keeps
/// the payment's id, not its [`PaymentTarget`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnnamedPayment;

impl From<UnnamedPayment> for AppError {
    fn from(_: UnnamedPayment) -> Self {
        AppError::new(EngineCode::Internal, "a payment's approval does not say whom it pays")
    }
}

/// A payment is refused, never made a `spend`, which is bound to none: its
/// caller says the target it asked for ([`AuthGrant::of`]).
impl TryFrom<GrantPurpose> for GrantPurposeSpec {
    type Error = UnnamedPayment;

    fn try_from(p: GrantPurpose) -> Result<Self, UnnamedPayment> {
        use GrantPurpose as P;
        Ok(match p {
            P::Payment { .. } => return Err(UnnamedPayment),
            P::Spend { max_duffs } => Self::Spend { max_duffs },
            P::ShieldPayment { max_duffs, plan } => Self::ShieldPayment { max_duffs, plan },
            P::RevealSecret => Self::RevealSecret,
            P::SignMessage => Self::SignMessage,
            P::ChangeCredential => Self::ChangeCredential,
            P::Wipe => Self::Wipe,
            P::PlatformOp {
                max_duffs,
                max_credits,
            } => Self::PlatformOp {
                max_duffs,
                max_credits,
                to: None,
            },
            P::IdentityScan => Self::IdentityScan,
            P::Governance => Self::Governance,
            P::MasternodeOp { max_duffs } => Self::MasternodeOp { max_duffs },
            P::AppConnect {
                max_credits,
                request,
                plan,
            } => Self::AppConnect {
                max_credits,
                request,
                plan,
            },
            P::AppDisconnect {
                max_credits,
                identity,
                request,
                revision,
                confirmed_legacy_keys,
                prior_conflict,
            } => Self::AppDisconnect {
                max_credits,
                identity,
                request,
                revision,
                confirmed_legacy_keys,
                prior_conflict,
            },
            P::AppSign {
                identity,
                transition_hash,
                key_id,
            } => Self::AppSign {
                identity,
                transition_hash,
                key_id,
            },
            P::MasternodeWithdraw { mut pro_tx_hash, max_credits, destination } => {
                pro_tx_hash.reverse();
                Self::MasternodeWithdraw {
                    pro_tx_hash, max_credits,
                    destination_hash: destination.map(|bound| bound.to_bytes()),
                }
            }
        })
    }
}

/// The credential presented to `authorize`.
#[derive(Deserialize, TS)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum CredentialSpec {
    /// The vault passphrase.
    Passphrase { passphrase: String },
    QuickUnlock,
    /// No credential: an unencrypted vault, or a full-scope unlocked one for
    /// purposes that do not need the passphrase.
    Unencrypted,
    /// The device lock of a device-protected wallet: the app shows the
    /// system prompt and uses the secret it releases as the passphrase
    /// (docs/design/MOBILE-UNLOCK.md). `app.device_unlock_not_protected` on
    /// any other wallet.
    Device { prompt: DevicePrompt },
    /// The app PIN of a PIN wallet (docs/design/MOBILE-UNLOCK.md, "App
    /// PIN"). `app.pin_not_protected` on any other wallet.
    Pin {
        pin: String,
        #[ts(optional)]
        for_passphrase: Option<bool>,
    },
    /// A PIN wallet's biometric item, behind the system biometric prompt.
    /// Refused (`app.pin_required`) for purposes that need the PIN itself:
    /// revealing the recovery phrase, Wipe, key export, credential changes.
    Biometric { prompt: DevicePrompt },
}

impl std::fmt::Debug for CredentialSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            CredentialSpec::Passphrase { .. } => "Passphrase(<redacted>)",
            CredentialSpec::QuickUnlock => "QuickUnlock",
            CredentialSpec::Unencrypted => "Unencrypted",
            CredentialSpec::Device { .. } => "Device",
            CredentialSpec::Pin { .. } => "Pin(<redacted>)",
            CredentialSpec::Biometric { .. } => "Biometric",
        })
    }
}

/// The credential with its bytes in a zeroing buffer.
enum OwnedCredential {
    Passphrase(Zeroizing<Vec<u8>>),
    QuickUnlock,
    None,
    /// A device secret, as the passphrase of the vault it was read for.
    Device {
        passphrase: Zeroizing<Vec<u8>>,
        slot: Slot,
    },
}

/// The credential as the renderer sent it: a device credential is read
/// from the store only once the session is known ([`Self::resolve`]).
enum CredentialInput {
    Owned(OwnedCredential),
    Device(DevicePrompt),
    Pin {
        pin: Zeroizing<String>,
        for_passphrase: bool,
    },
    Biometric(DevicePrompt),
}

impl From<CredentialSpec> for CredentialInput {
    fn from(c: CredentialSpec) -> Self {
        Self::Owned(match c {
            CredentialSpec::Passphrase { passphrase } => {
                OwnedCredential::Passphrase(Zeroizing::new(passphrase.into_bytes()))
            }
            CredentialSpec::QuickUnlock => OwnedCredential::QuickUnlock,
            CredentialSpec::Unencrypted => OwnedCredential::None,
            CredentialSpec::Device { prompt } => return Self::Device(prompt),
            CredentialSpec::Pin {
                pin,
                for_passphrase,
            } => {
                return Self::Pin {
                    pin: Zeroizing::new(pin),
                    for_passphrase: for_passphrase.unwrap_or_default(),
                };
            }
            CredentialSpec::Biometric { prompt } => return Self::Biometric(prompt),
        })
    }
}

impl CredentialInput {
    /// Shows the device prompt for a device credential, before any vault
    /// call: nothing waits on the user while holding the vault.
    async fn resolve(
        self,
        state: &AppState,
        session: &Arc<NetworkSession>,
        purposes: &[GrantPurpose],
        payment: Option<&PaymentWords>,
    ) -> Result<OwnedCredential, AppError> {
        let worded = |prompt: DevicePrompt| match payment {
            Some(words) => prompt.for_payment(words),
            None => prompt,
        };
        match self {
            Self::Owned(c) => {
                if matches!(c, OwnedCredential::Passphrase(_)) {
                    refuse_typed(state, session).await?;
                }
                Ok(c)
            }
            Self::Device(prompt) => {
                let (passphrase, slot) = device_passphrase(state, session, worded(prompt)).await?;
                Ok(OwnedCredential::Device { passphrase, slot })
            }
            Self::Pin {
                pin,
                for_passphrase,
            } => {
                let _changes = if for_passphrase {
                    if purposes != [GrantPurpose::ChangeCredential] {
                        return Err(AppError::new(
                            EngineCode::InvalidArgument,
                            "the PIN conversion check requires a changeCredential grant",
                        ));
                    }
                    let changes = state.device.changes().await;
                    settled(state, session).await?;
                    state
                        .device
                        .require_recovery_finished(session, SlotKind::Pin)
                        .await?;
                    Some(changes)
                } else {
                    None
                };
                let (passphrase, slot) = pin_passphrase(state, session, pin).await?;
                Ok(OwnedCredential::Device { passphrase, slot })
            }
            Self::Biometric(prompt) => {
                if purposes.iter().any(pin_only) {
                    return Err(pin_required());
                }
                let (passphrase, slot) = pin_biometric_passphrase(state, session, worded(prompt)).await?;
                Ok(OwnedCredential::Device { passphrase, slot })
            }
        }
    }
}

/// The slot of the session's vault when it is device-protected.
async fn device_slot(
    state: &AppState,
    session: &NetworkSession,
) -> Result<Option<crate::device_unlock::Slot>, AppError> {
    let vault = session.vault();
    if !vault.status().encrypted {
        return Ok(None);
    }
    state
        .device
        .slot(session.data_dir(), SlotKind::Device, vault.vault_id())
        .await
}

/// Whether the session's vault is device-protected or PIN-protected. An
/// index that can't be read counts as protected: the caller refuses rather
/// than guess.
pub(crate) async fn device_protected(state: &AppState, session: &NetworkSession) -> bool {
    // Nor may a change that failed and took the index with it make one of it.
    state.device.kept_way(session).is_some()
        || state.device.awaits_new_pin(session).is_some()
        || !matches!(device_slot(state, session).await, Ok(None))
        || !matches!(pin_slot(state, session).await, Ok(None))
}

/// The PIN slot of the session's vault when it is a PIN wallet
/// (docs/design/MOBILE-UNLOCK.md, "App PIN").
async fn pin_slot(state: &AppState, session: &NetworkSession) -> Result<Option<Slot>, AppError> {
    let vault = session.vault();
    if !vault.status().encrypted {
        return Ok(None);
    }
    state.device.pin_slot(session.data_dir(), vault.vault_id()).await
}

/// A PIN wallet: an index that can't be read counts as one.
async fn is_pin_wallet(state: &AppState, session: &NetworkSession) -> Result<bool, AppError> {
    match pin_slot(state, session).await {
        Ok(slot) => Ok(slot.is_some()),
        Err(e) if e.code_str() == AppCode::DeviceUnlockKeyLost.as_str() => Ok(true),
        Err(e) => Err(e),
    }
}

fn pin_not_protected() -> AppError {
    AppError::app(AppCode::PinNotProtected, "this wallet has no app PIN")
}

fn pin_destroyed() -> AppError {
    AppError::app(
        AppCode::PinDestroyed,
        "the PIN is gone: restore with the recovery phrase",
    )
}

fn pin_required() -> AppError {
    AppError::app(AppCode::PinRequired, "this wallet takes its app PIN here")
}

/// A new PIN must have one of `PIN_LENGTHS` digits.
fn check_new_pin(pin: &str) -> Result<(), AppError> {
    if crate::pin_unlock::well_formed(pin) {
        Ok(())
    } else {
        Err(AppError::app(AppCode::PinRejected, "a PIN is six or four digits"))
    }
}

/// Purposes the PIN itself must grant, never the biometric item: every
/// purpose that needs a credential, as a desktop's Touch ID or Windows Hello
/// may not grant them (#2230).
fn pin_only(purpose: &GrantPurpose) -> bool {
    purpose.requires_credential()
}

/// A PIN wallet's vault, created and left unlocked, with no wallet in it yet
/// (`create_vault_with_pin`). The caller holds `state.device.changes()`. Also
/// the entry point of a native importer that checked `pin` itself against the
/// wallet it replaces: neither the PIN nor a phrase has to pass through the
/// renderer (docs/design/MOBILE-UNLOCK.md, "Importing a wallet with its PIN").
pub(crate) async fn create_pin_vault(
    state: &AppState,
    session: &Arc<NetworkSession>,
    pin: Zeroizing<String>,
) -> Result<LockStatus, AppError> {
    check_new_pin(&pin)?;
    settled(state, session).await?;
    if session.vault().vault_id().is_some() {
        return Err(EngineError::from(dw_vault::VaultError::AlreadyExists).into());
    }
    new_vault_phrase_backups(state, session).await?;
    let dir = session.data_dir().to_owned();
    let secret = DeviceSecret::generate()?;
    let label = state.device.create_pin(&dir, None, None, &secret, &pin, PinMark::Unmarked).await?;
    drop(pin);
    let passphrase = secret.passphrase();
    drop(secret);
    let created = session
        .vault_op(move |v| v.create(Some(&passphrase)))
        .await
        .map_err(AppError::from);
    let status = match (created, session.vault().vault_id()) {
        (result, Some(vault_id)) => {
            state.device.commit(&dir, SlotKind::Pin, label, vault_id).await;
            forget_set_aside(state, session).await;
            result?
        }
        (Err(e), None) if may_have_written(&e) => {
            tracing::warn!(error = %e, "the vault write failed; its PIN slot stays pending");
            state.device.hold_unsettled(session);
            return Err(e);
        }
        (result, None) => {
            state.device.abandon(&dir, SlotKind::Pin, label).await;
            result?;
            return Err(AppError::new(EngineCode::Internal, "the new vault has no id"));
        }
    };
    if let Err(e) = session.adopt_signing_window_default().await {
        tracing::warn!(error = %e, "the new vault's payment setting was not stored; every payment asks");
    }
    Ok(status.into())
}

/// A vault about to be made holds no wallet from before dw-app kept the backup
/// fact: there is no earlier list to take, so none is ever taken and every
/// wallet it gets is recorded by the path that adds it (or reads as pending).
/// Saved before the vault, which is not made without it.
async fn new_vault_phrase_backups(state: &AppState, session: &NetworkSession) -> Result<(), AppError> {
    let limit = state.device.pin_limit().await;
    crate::phrase_backup::mark_migrated(session.data_dir(), &limit)
        .map_err(|e| EngineError::Storage(e).into())
}

/// The facts in force. An account is backed up when its own words were checked, or when its wallet is,
/// whose phrase restores it. Its words say nothing about the wallet.
fn phrase_facts(session: &NetworkSession) -> Result<crate::phrase_backup::Facts, String> {
    let mut facts = crate::phrase_backup::read(session.data_dir())?;
    for (account, wallet) in session.account_wallets().map_err(|e| e.to_string())? {
        if facts.wallets.get(&account.to_string()) == Some(&PhraseBackup::Verified) {
            continue;
        }
        match facts.of(&wallet.to_string()) {
            Some(state) => facts.wallets.insert(account.to_string(), state),
            None => facts.wallets.remove(&account.to_string()),
        };
    }
    Ok(facts)
}

/// The fact in force for each wallet that has one or holds secrets.
fn phrase_backup_entries(
    session: &NetworkSession,
    facts: &crate::phrase_backup::Facts,
) -> Vec<crate::phrase_backup::PhraseBackupEntry> {
    let status: LockStatus = session.vault().status().into();
    let mut ids: std::collections::BTreeSet<String> = facts.wallets.keys().cloned().collect();
    ids.extend(status.wallets_with_secrets);
    ids.into_iter()
        .filter_map(|wallet_id| {
            facts
                .of(&wallet_id)
                .map(|state| crate::phrase_backup::PhraseBackupEntry { wallet_id, state })
        })
        .collect()
}

/// What a PIN wallet's last attempt may do (src/phrase_backup.rs): destroy
/// only while every wallet with secrets has its recovery phrase backed up.
/// What deletes a key or adds a wallet goes by an answer read under the
/// [`PinLimit`].
fn pin_cap(session: &NetworkSession) -> crate::pin_unlock::Cap {
    let status: LockStatus = session.vault().status().into();
    crate::phrase_backup::cap(
        &phrase_facts(session),
        &status.wallets_with_secrets,
    )
}

/// [`pin_cap`] for what deletes a key: a phrase check that was passed but not saved is saved first.
/// What a destroyed PIN goes by must outlive this process: a restart would take the PIN for one the
/// phone lost. While it can't be saved, nothing is destroyed.
fn saved_pin_cap(session: &NetworkSession, limit: &PinLimit<'_>) -> crate::pin_unlock::Cap {
    let cap = pin_cap(session);
    if cap == crate::pin_unlock::Cap::Destroys
        && let Err(e) = crate::phrase_backup::save_unsaved(session.data_dir(), limit)
    {
        // At every PIN entry, a payment's too: `phrase_backup::confirm` warned of it once.
        tracing::debug!(error = %e, "a phrase backup is not saved: nothing is destroyed");
        return crate::pin_unlock::Cap::Waits;
    }
    cap
}

/// [`saved_pin_cap`] for what only reads, which saves nothing: a check that is not saved yet lets nothing
/// be destroyed, so a biometric item that still opens the wallet is offered.
fn told_pin_cap(session: &NetworkSession) -> crate::pin_unlock::Cap {
    if crate::phrase_backup::has_unsaved(session.data_dir()) {
        return crate::pin_unlock::Cap::Waits;
    }
    pin_cap(session)
}

/// Whether the PIN of `pin` is gone for good: only ever on a backed-up wallet, and once that is saved.
/// Read under the [`PinLimit`].
async fn pin_is_destroyed(state: &AppState, session: &NetworkSession, pin: &Slot, limit: &PinLimit<'_>) -> Result<bool, AppError> {
    Ok(saved_pin_cap(session, limit) == crate::pin_unlock::Cap::Destroys && pin_reads_destroyed(state, session, pin).await?)
}

async fn pin_reads_destroyed(state: &AppState, session: &NetworkSession, pin: &Slot) -> Result<bool, AppError> {
    let cap = told_pin_cap(session);
    Ok(cap == crate::pin_unlock::Cap::Destroys && state.device.pin_state(pin, cap).await?.destroyed)
}

/// Held while the vault gets a wallet's keys: no last PIN attempt goes by a
/// limit read before that wallet was there. Refused once nothing on this phone
/// opens the vault again ([`way_back_in`]): a wallet added then would go
/// with the vault at its next lock.
pub(crate) async fn adding_wallet<'a>(
    state: &'a AppState,
    session: &NetworkSession,
) -> Result<PinLimit<'a>, AppError> {
    let limit = state.device.pin_limit().await;
    match way_back_in(state, session).await? {
        WayBackIn::Open => {
            // Unless a phrase here is known not to be backed up already, the new wallet's says nothing
            // of the others: it opens no way around the PIN for them.
            if pin_slot(state, session).await?.is_some()
                && !session.vault().status().wallets_with_secrets.is_empty()
                && !a_phrase_is_pending(session, true, false)
            {
                crate::phrase_backup::set_phrase_only(session.data_dir(), true, &limit).map_err(EngineError::Storage)?;
            }
            Ok(limit)
        }
        WayBackIn::NewPin => Err(AppError::app(AppCode::NewPinNeeded, "the phone lost this wallet's key: set a new PIN first")),
        WayBackIn::Phrase => Err(AppError::app(
            AppCode::RestoreNeeded,
            "nothing on this phone opens this wallet again: restore it with its recovery phrase",
        )),
    }
}

/// What opens the session's vault again once it locks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WayBackIn {
    /// Its credential, as far as the phone says without a prompt.
    Open,
    /// Nothing but a new PIN, which can be set while the vault is open: the
    /// phone lost the key, and there is a wallet whose recovery phrase nobody
    /// wrote down. There wrong PINs destroy nothing, so an open app is no way
    /// around a PIN whose tries were used up. It stays so when the phrase is
    /// written down after that (`DeviceUnlock::keep_new_pin`).
    NewPin,
    /// The recovery phrase only: every phrase is backed up, or was until the
    /// open app added a wallet, or it is not certain that wrong PINs did not
    /// destroy the PIN.
    Phrase,
}

/// Puts the index back byte for byte after a restore that did not happen: its slot may be marked, and
/// that says that a typed passphrase opens the vault too. Where one that could not be read can't be put
/// back, the wallet still opens with its phrase only, unless its PIN does.
async fn put_back(state: &AppState, session: &Arc<NetworkSession>, kind: SlotKind, index: Option<Vec<u8>>, unread: bool) {
    let Some(bytes) = index else { return };
    if state.device.restore_index(session.data_dir(), kind, bytes).await || !unread {
        return;
    }
    let pin = kind == SlotKind::Pin;
    if pin || matches!(pin_slot(state, session).await, Ok(None)) {
        state.device.keep_way(session, KeptWay::Phrase { pin });
    }
}

/// Whether the vault whose lost key a new PIN replaces is a PIN wallet's, or was before a try that failed.
async fn was_pin_wallet(state: &AppState, session: &NetworkSession) -> bool {
    match (state.device.kept_way(session), state.device.awaits_new_pin(session)) {
        (Some(KeptWay::NewPin { pin } | KeptWay::Phrase { pin }), _) | (None, Some(pin)) => pin,
        (None, None) => !matches!(pin_slot(state, session).await, Ok(None)),
    }
}

/// See [`WayBackIn`]. No prompt; an answer to act on is read under the
/// [`PinLimit`]. A key whose state can't be read is not lost.
async fn way_back_in(state: &AppState, session: &NetworkSession) -> Result<WayBackIn, AppError> {
    let (pin, key) = vault_key(state, session).await?;
    match key {
        VaultKey::Held => return Ok(WayBackIn::Open),
        VaultKey::Unreadable => return Ok(WayBackIn::Phrase),
        VaultKey::Lost => {}
    }
    let status = session.vault().status();
    // A lock the phone has but this app can't ask leaves out the one proof of who sets the PIN.
    let asks = matches!(
        state.device.availability().await?.reason,
        None | Some(DeviceUnavailableReason::NoSecureLockScreen)
    );
    // A vault that holds nothing has nothing to keep from whoever holds the phone.
    let certain = status.state == dw_vault::LockState::Unlocked
        && asks
        && !pin.as_ref().is_some_and(|pin| state.device.may_be_spent(pin))
        && (session.vault().holds_nothing()
            || a_phrase_is_pending(
                session,
                was_pin_wallet(state, session).await,
                state.device.new_pin_stays(session),
            ));
    Ok(if certain { WayBackIn::NewPin } else { WayBackIn::Phrase })
}

/// What the phone says of the key that opens the session's vault, without a prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VaultKey {
    Held,
    /// The PIN's key and its biometric item's, or the device slot's, is gone for good. A key whose
    /// state can't be read is not lost: that is the error.
    Lost,
    /// The file that names the slot can't be read.
    Unreadable,
}

/// See [`VaultKey`], with the vault's PIN slot.
async fn vault_key(state: &AppState, session: &NetworkSession) -> Result<(Option<Slot>, VaultKey), AppError> {
    let unreadable = |e: &AppError| e.code_str() == AppCode::DeviceUnlockKeyLost.as_str();
    let kept = state.device.kept_way(session);
    if matches!(kept, Some(KeptWay::Phrase { .. })) {
        return Ok((None, VaultKey::Unreadable));
    }
    let pin = match pin_slot(state, session).await {
        Ok(slot) => slot,
        Err(e) if unreadable(&e) => return Ok((None, VaultKey::Unreadable)),
        Err(e) => return Err(e),
    };
    let awaited = kept.is_some() || state.device.awaits_new_pin(session).is_some();
    let lost = match &pin {
        _ if kept.is_some() => true,
        Some(pin) if state.device.is_unproven(session, pin) => true,
        Some(pin) if key_is_lost(state, pin).await => {
            let vault_id = session.vault().vault_id();
            match state.device.slot(session.data_dir(), SlotKind::PinBiometric, vault_id).await {
                Ok(Some(item)) => key_is_lost(state, &item).await,
                Ok(None) => true,
                Err(e) if unreadable(&e) => true,
                Err(e) => return Err(e),
            }
        }
        Some(pin) => pin_reads_destroyed(state, session, pin).await?,
        None => match device_slot(state, session).await {
            Ok(Some(device)) => key_is_lost(state, &device).await,
            Ok(None) => awaited,
            Err(e) if unreadable(&e) => return Ok((None, VaultKey::Unreadable)),
            Err(e) => return Err(e),
        },
    };
    Ok((pin, if lost { VaultKey::Lost } else { VaultKey::Held }))
}

/// Whether the phone lost a PIN wallet's key, and the vault may give way to an empty one with nothing
/// but the phone's own lock and a new PIN: `Ok`, or why not. Strict wherever it can't be told that the
/// phone, not wrong PINs, took the key:
/// - wrong PINs delete it only while every phrase is backed up, so every wallet's must be recorded as
///   not backed up. Whoever has one that is restores with it instead, which does the same;
/// - the last attempt was not made in this process, and no change that failed took the index with it;
/// - the app's data did not come out of a phone backup, which leaves the install mark behind.
async fn start_over_allowed(state: &AppState, session: &NetworkSession) -> Result<(), AppError> {
    if state.device.kept_way(session).is_some() {
        return Err(restore_needed());
    }
    let (pin, key) = vault_key(state, session).await?;
    let pin = match (pin, key) {
        (Some(pin), VaultKey::Lost) => pin,
        (Some(pin), VaultKey::Held) => {
            // A store that can't say is its own error, not a PIN that works.
            state.device.key_state(&pin).await?;
            return Err(pin_required());
        }
        _ => return Err(restore_needed()),
    };
    let status: LockStatus = session.vault().status().into();
    let wallets = &status.wallets_with_secrets;
    // One that still mixes counts as locked: `NetworkSession::start_over` locks it fully first.
    let certain = session.vault().lock_state() != dw_vault::LockState::Unlocked
        && !state.device.may_be_spent(&pin)
        && crate::device_unlock::has_install_mark(session.data_dir())
        && (wallets.is_empty()
            || phrase_facts(session)
                .is_ok_and(|facts| !facts.phrase_only && wallets.iter().all(|w| facts.of(w) == Some(PhraseBackup::Pending))));
    if certain { Ok(()) } else { Err(restore_needed()) }
}

/// Before a PIN item is read or made on data that has no install mark, which makes one: such data came
/// out of a phone backup, and its record may be older than a phrase check ([`start_over_allowed`]).
/// `phraseOnly` keeps that, until the PIN is given.
fn keep_missing_mark(session: &NetworkSession, limit: &PinLimit<'_>) -> Result<(), AppError> {
    let dir = session.data_dir();
    if crate::device_unlock::has_install_mark(dir) || session.vault().holds_nothing() {
        return Ok(());
    }
    crate::phrase_backup::set_phrase_only(dir, true, limit).map_err(|e| EngineError::Storage(e).into())
}

/// Whether the record says of a wallet in the vault that its recovery phrase
/// was never backed up. A record that can't be read says nothing, nor does one
/// that is `phrase_only` for a `pin` wallet. `or`: such a record is enough.
fn a_phrase_is_pending(session: &NetworkSession, pin: bool, or: bool) -> bool {
    let status: LockStatus = session.vault().status().into();
    phrase_facts(session)
        .is_ok_and(|facts| {
            !(pin && facts.phrase_only)
                && (or || status.wallets_with_secrets.iter().any(|w| facts.of(w) == Some(PhraseBackup::Pending)))
        })
}

/// Only while the phone lost the key and a new PIN may be set
/// ([`WayBackIn::NewPin`]).
async fn require_new_pin_due(state: &AppState, session: &NetworkSession, _limit: &PinLimit<'_>) -> Result<(), AppError> {
    match way_back_in(state, session).await? {
        WayBackIn::NewPin => Ok(()),
        WayBackIn::Open => Err(pin_required()),
        WayBackIn::Phrase => Err(restore_needed()),
    }
}

/// [`require_new_pin_due`], and `wallet`'s own phrase is recorded as not backed up: only then is it
/// shown without the PIN.
async fn require_phrase_due(state: &AppState, session: &NetworkSession, wallet: &str, limit: &PinLimit<'_>) -> Result<(), AppError> {
    require_new_pin_due(state, session, limit).await?;
    match phrase_facts(session) {
        Ok(facts) if facts.of(wallet) == Some(PhraseBackup::Pending) => Ok(()),
        _ => Err(pin_required()),
    }
}

/// No earlier vault write is in doubt ([`crate::device_unlock::DeviceUnlock::settled`]). A restart
/// settles one, and drops the key of an open vault: it is asked for only where something still opens
/// the vault after it. A locked vault has no key to drop.
async fn settled(state: &AppState, session: &NetworkSession) -> Result<(), AppError> {
    let Err(restart) = state.device.settled(session) else {
        return Ok(());
    };
    if session.vault().lock_state() == dw_vault::LockState::Locked {
        return Err(restart);
    }
    Err(match way_back_in(state, session).await? {
        WayBackIn::Open => restart,
        WayBackIn::NewPin => new_pin_unsaved(),
        WayBackIn::Phrase => restore_needed(),
    })
}

/// [`settled`] for a restore: where only the phrases open the vault again and every one is backed up,
/// a restart is what lets one through.
async fn settled_for_restore(state: &AppState, session: &NetworkSession) -> Result<(), AppError> {
    match settled(state, session).await {
        Err(e) if e.code_str() == AppCode::RestoreNeeded.as_str() && pin_cap(session) == crate::pin_unlock::Cap::Destroys => {
            state.device.settled(session)
        }
        settled => settled,
    }
}

fn new_pin_unsaved() -> AppError {
    AppError::app(AppCode::NewPinUnsaved, "the new PIN was not saved: set it again while the wallet is open")
}

/// The store did not keep the new PIN's entry, or not as written.
fn pin_entry_unsaved(e: AppError) -> AppError {
    let not_kept = [AppCode::DeviceUnlockFailed, AppCode::DeviceUnlockKeyLost];
    if !not_kept.iter().any(|code| e.code_str() == code.as_str()) && !may_have_written(&e) {
        return e;
    }
    tracing::warn!(error = %e, "the new PIN's entry was not kept");
    new_pin_unsaved()
}

fn restore_needed() -> AppError {
    AppError::app(AppCode::RestoreNeeded, "a new PIN takes the recovery phrase here")
}

async fn key_is_lost(state: &AppState, slot: &Slot) -> bool {
    matches!(state.device.key_state(slot).await, Ok(DeviceKeyState::Missing | DeviceKeyState::Invalidated))
}

/// One counted PIN attempt (`pin_unlock::attempt`), then the PIN wallet's
/// passphrase and its PIN slot. The last failed attempt destroys the seal
/// and the biometric item too, but only while every wallet is backed up
/// ([`pin_cap`]).
async fn pin_passphrase(
    state: &AppState,
    session: &NetworkSession,
    pin: Zeroizing<String>,
) -> Result<(Zeroizing<Vec<u8>>, Slot), AppError> {
    let (secret, slot) = pin_secret(state, session, pin).await?;
    Ok((secret.passphrase(), slot))
}

/// [`pin_passphrase`]'s secret itself.
async fn pin_secret(
    state: &AppState,
    session: &NetworkSession,
    pin: Zeroizing<String>,
) -> Result<(DeviceSecret, Slot), AppError> {
    let turn = state.device.pin_turn().await;
    let slot = pin_slot(state, session).await?.ok_or_else(pin_not_protected)?;
    // Its vault write failed: only a new session, which reads the vault from disk, tells whether it
    // takes this secret. Refused here it would be counted, and that write could undo the one before.
    if state.device.is_unproven(session, &slot) || state.device.is_untried(session, &slot) {
        settled(state, session).await?;
    }
    if !crate::pin_unlock::well_formed(&pin) {
        return Err(AppError::app(AppCode::PinRejected, "a PIN is six or four digits"));
    }
    keep_missing_mark(session, turn.limit())?;
    let cap = saved_pin_cap(session, turn.limit());
    match state.device.pin_attempt(&turn, &slot, pin, cap).await {
        Ok(secret) => {
            state.device.release_new_pin();
            // The PIN itself: whoever gave it answers for the wallets added since.
            let dir = session.data_dir();
            if crate::phrase_backup::read(dir).is_ok_and(|facts| facts.phrase_only)
                && let Err(e) = crate::phrase_backup::set_phrase_only(dir, false, turn.limit())
            {
                tracing::warn!(error = %e, "a lost PIN still takes the recovery phrase");
            }
            Ok((secret, slot))
        }
        Err(e) => {
            // The seal is gone: its biometric item goes with it, but only on a
            // backed-up wallet. While a phrase was never backed up it may be the
            // last way in. An invalidated key (`app.pin_invalidated`) leaves it too.
            if e.code_str() == AppCode::PinDestroyed.as_str() && cap == crate::pin_unlock::Cap::Destroys {
                if let Err(f) = state.device.forget(session.data_dir(), SlotKind::PinBiometric).await {
                    tracing::warn!(error = %f, "the PIN's biometric item was not removed");
                }
                // A PIN wallet keeps no device slot; one left by a "Set a PIN" that never
                // committed goes once its mark is gone (cleared before the last attempt).
                match state.device.unmark_from_device(session.data_dir(), &slot).await {
                    Ok(_) => forget_device(state, session, &[SlotKind::Device]).await,
                    Err(f) => tracing::warn!(error = %f, "a destroyed PIN's slot stays marked"),
                }
                // Home's last figures were behind that PIN too.
                if let Err(f) = session.clear_home_pools().await {
                    tracing::warn!(error = %f, "Home's last figures were not removed");
                }
            }
            Err(e)
        }
    }
}

/// The PIN wallet's passphrase behind the system biometric prompt (see
/// [`pin_biometric_secret`]).
async fn pin_biometric_passphrase(
    state: &AppState,
    session: &NetworkSession,
    prompt: DevicePrompt,
) -> Result<(Zeroizing<Vec<u8>>, Slot), AppError> {
    let (secret, slot) = pin_biometric_secret(state, session, prompt).await?;
    Ok((secret.passphrase(), slot))
}

/// The PIN wallet's secret behind the system biometric prompt, with the
/// biometric item's slot. A key the OS invalidated (a new fingerprint or
/// face) goes, and the answer is `app.pin_biometric_changed`; a cancelled
/// prompt counts no PIN attempt.
async fn pin_biometric_secret(
    state: &AppState,
    session: &NetworkSession,
    prompt: DevicePrompt,
) -> Result<(DeviceSecret, Slot), AppError> {
    // The slot is read after the wait: another may have replaced it meanwhile.
    let limit = state.device.pin_limit().await;
    let pin = pin_slot(state, session).await?.ok_or_else(pin_not_protected)?;
    // A seal that is gone takes the biometric item with it on a backed-up
    // wallet; while a phrase was never backed up, or the store invalidated
    // the seal's key, the item still opens the wallet.
    if pin_is_destroyed(state, session, &pin, &limit).await? {
        if let Err(f) = state.device.forget(session.data_dir(), SlotKind::PinBiometric).await {
            tracing::warn!(error = %f, "the PIN's biometric item was not removed");
        }
        return Err(pin_destroyed());
    }
    drop(limit);
    let vault = session.vault();
    let slot = state
        .device
        .slot(session.data_dir(), SlotKind::PinBiometric, vault.vault_id())
        .await?
        .ok_or_else(|| AppError::app(AppCode::PinBiometricUnavailable, "no biometric item"))?;
    match state.device.read_pin_biometric(&slot, prompt).await {
        Ok(secret) => {
            state.device.release_new_pin();
            Ok((secret, slot))
        }
        Err(e) if e.code_str() == AppCode::DeviceUnlockKeyLost.as_str() => {
            // Believed only when the store's state agrees the item is gone.
            match state.device.key_state(&slot).await {
                Ok(DeviceKeyState::Missing | DeviceKeyState::Invalidated) => {}
                Ok(DeviceKeyState::Present) => {
                    return Err(AppError::app(
                        AppCode::DeviceUnlockFailed,
                        "the store refused a biometric item it holds",
                    ));
                }
                Err(f) => return Err(f),
            }
            if let Err(f) = state.device.forget(session.data_dir(), SlotKind::PinBiometric).await {
                tracing::warn!(error = %f, "an invalidated PIN biometric item was not removed");
            }
            Err(AppError::app(AppCode::PinBiometricChanged, "the biometric item was invalidated"))
        }
        Err(e) if e.code_str() == AppCode::DeviceUnlockUnavailable.as_str() => {
            Err(AppError::app(AppCode::PinBiometricUnavailable, e.message))
        }
        Err(e) => Err(e),
    }
}

/// Whether `passphrase` opens the session's vault, changing nothing: one
/// KDF run, which the vault's throttle counts as any typed attempt when it
/// is wrong.
async fn check_opens(session: &Arc<NetworkSession>, passphrase: Zeroizing<Vec<u8>>) -> Result<(), AppError> {
    session
        .vault_op(move |v| v.check_passphrase_change(&passphrase, &passphrase).map(|_| ()))
        .await
        .map_err(AppError::from)
}

/// What a PIN wallet never keeps, left by a conversion that stopped before
/// it removed them: the device slot it came from, and slot B with its key.
/// The caller holds `state.device.changes()`.
/// The status after a credential change that went through: `None` when it
/// can't be read, which never makes the change read as failed.
async fn status_after_change(state: &AppState, session: &Arc<NetworkSession>) -> Option<DeviceUnlockStatus> {
    device_unlock_status_of(state, session)
        .await
        .inspect_err(|e| tracing::warn!(error = %e, "the status after a credential change was not read"))
        .ok()
}

/// The PIN's secret opened the vault (the PIN, or its biometric item): a
/// conversion's mark on `pin` goes, and only once it went do a PIN wallet's
/// leftovers ([`forget_pin_leftovers`]). Not while an earlier vault write may
/// have finished; the next unlock tries again.
async fn pin_opened(state: &AppState, session: &Arc<NetworkSession>, pin: &Slot) {
    if state.device.settled(session).is_err() {
        return;
    }
    match state.device.mark_superseding(session.data_dir(), SlotKind::Pin, pin, false).await {
        Ok(_) => forget_pin_leftovers(state, session).await,
        Err(e) => tracing::warn!(error = %e, "the PIN slot stays marked, and its leftovers stay"),
    }
}

async fn forget_pin_leftovers(state: &AppState, session: &Arc<NetworkSession>) {
    if session.vault().status().quick_unlock_enrolled {
        biometric_off(state, session).await;
    }
    forget_device(state, session, &[SlotKind::Device, SlotKind::Biometric]).await;
}

/// A passphrase a vault is about to be sealed under. The renderer's credential markers
/// (`\0dw:device-lock`, `\0dw:biometric`, `\0dw:pin:…`) are public text, never a passphrase:
/// refused before anything is asked or counted.
fn new_passphrase(passphrase: String) -> Result<Zeroizing<Vec<u8>>, AppError> {
    let passphrase = Zeroizing::new(passphrase.into_bytes());
    if passphrase.starts_with(b"\0dw:") {
        return Err(AppError::invalid_argument(
            "a credential marker is not a passphrase",
        ));
    }
    Ok(passphrase)
}

/// A typed passphrase opened the vault: a device slot marked superseding whose key is gone goes
/// with its index, so a later key-state error can't make the slot answer for the vault again.
async fn forget_keyless_mark(state: &AppState, session: &Arc<NetworkSession>) {
    let vault_id = session.vault().vault_id();
    // Only a marked index is looked at further: an unmarked wallet's unlock waits on no other command.
    if !state.device.device_mark_set(session.data_dir(), vault_id.clone()).await {
        return;
    }
    let _changes = state.device.changes().await;
    if state.device.settled(session).is_err() {
        return;
    }
    if let Err(e) = state.device.forget_keyless_mark(session.data_dir(), vault_id).await {
        tracing::warn!(error = %e, "a stale device-unlock slot was not removed");
    }
}

fn not_protected() -> AppError {
    AppError::app(
        AppCode::DeviceUnlockNotProtected,
        "this wallet is not protected by the device lock",
    )
}

/// A typed passphrase is not offered to a device-protected vault: nobody
/// knows its passphrase, so a typed one would only count failed attempts
/// against the device unlock's own throttle. An index that can't be read
/// refuses it too, as [`device_protected`] does.
pub(crate) async fn refuse_typed(state: &AppState, session: &NetworkSession) -> Result<(), AppError> {
    if is_pin_wallet(state, session).await? || state.device.kept_way(session).is_some() {
        return Err(pin_required());
    }
    match device_slot(state, session).await? {
        Some(_) => Err(AppError::app(
            AppCode::DeviceUnlockRequired,
            "this wallet unlocks with the device lock",
        )),
        None => Ok(()),
    }
}

/// The system prompt, then the device-protected vault's passphrase and the
/// slot it was read from.
async fn device_passphrase(
    state: &AppState,
    session: &NetworkSession,
    prompt: DevicePrompt,
) -> Result<(Zeroizing<Vec<u8>>, Slot), AppError> {
    if is_pin_wallet(state, session).await? {
        return Err(pin_required());
    }
    let slot = device_slot(state, session).await?.ok_or_else(not_protected)?;
    let secret = state.device.read(&slot, prompt).await?;
    state.device.release_new_pin();
    Ok((secret.passphrase(), slot))
}

/// Unlocks the session's vault with the passphrase a device, PIN or
/// biometric slot released, as `unlock_with_device` does. The caller holds
/// `state.device.changes()` from the read to here.
async fn unlock_with_secret(
    state: &AppState,
    session: &Arc<NetworkSession>,
    passphrase: Zeroizing<Vec<u8>>,
    slot: Slot,
    mixing_only: bool,
) -> Result<LockStatus, AppError> {
    let vault_id = slot.vault_id.clone();
    let scope = if mixing_only {
        UnlockScope::MixingOnly
    } else {
        UnlockScope::Full
    };
    let status = session
        .vault_op(move |v| {
            if v.vault_id().as_ref() != Some(&vault_id) {
                return Err(dw_vault::VaultError::CredentialRequired);
            }
            v.unlock(&passphrase, scope)
        })
        .await;
    match status {
        Ok(status) => {
            state.device.release_new_pin();
            let kind = SlotKind::of(&slot.label).unwrap_or(SlotKind::Device);
            if state.device.settled(session).is_ok()
                && let Err(e) = state.device.mark_superseding(session.data_dir(), kind, &slot, false).await
            {
                tracing::warn!(error = %e, "the slot stays marked");
            }
            Ok(status.into())
        }
        Err(e) => Err(stale_device_slot(state, session, &slot, e.into()).await),
    }
}

/// The network's vault no longer uses these slots (a vault replaced it, it
/// got a passphrase, it was deleted, or biometric unlock went off): their
/// secrets go. A failure only leaves an entry nothing reads. The caller
/// holds `state.device.changes()`.
async fn forget_device(state: &AppState, session: &NetworkSession, kinds: &[SlotKind]) {
    for &kind in kinds {
        if let Err(e) = state.device.forget(session.data_dir(), kind).await {
            tracing::warn!(error = %e, ?kind, "a device-unlock slot was not removed");
        }
    }
}

const ALL_SLOTS: &[SlotKind] = &[SlotKind::Device, SlotKind::Biometric, SlotKind::Pin, SlotKind::PinBiometric];

/// Wipe, a new vault, a recovery: every slot goes, and every device slot set aside.
async fn forget_every_slot(state: &AppState, session: &NetworkSession) {
    forget_device(state, session, ALL_SLOTS).await;
    forget_set_aside(state, session).await;
}

/// The device slots set aside hold secrets of an earlier vault: a wipe or a new vault keeps none.
/// One the store refuses to delete stays named in its file for the next new vault, recovery or
/// start on a vault to try again ([`forget_stale_set_aside`]); the wipe or the new vault itself
/// still went through, so the caller is not told it failed.
async fn forget_set_aside(state: &AppState, session: &NetworkSession) {
    if let Err(e) = state.device.forget_set_aside(session.data_dir(), None).await {
        tracing::warn!(error = %e, "a set-aside device slot was not removed; a later one tries again");
    }
}

/// A session that just opened on a vault: device slots set aside for another vault are what a
/// new vault or recovery could not delete, and go now. Without a vault id nothing goes (a vault
/// file that can't be read keeps the slot that may be the key to an earlier copy); the next new
/// vault or recovery deletes them. Run under the session slot, before any command reaches it.
pub(crate) async fn forget_stale_set_aside(state: &AppState, session: &NetworkSession) {
    let Some(keep) = session.vault().vault_id() else {
        return;
    };
    if let Err(e) = state.device.forget_set_aside(session.data_dir(), Some(keep)).await {
        tracing::warn!(error = %e, "a set-aside device slot was not removed; a later one tries again");
    }
}

/// Biometric unlock is off: slot B goes from the vault and its key from the
/// store. The caller holds `state.device.changes()`.
async fn biometric_off(state: &AppState, session: &Arc<NetworkSession>) {
    if let Err(e) = session.vault_op(|v| v.remove_quick_unlock()).await {
        tracing::warn!(error = %e, "slot B was not removed");
    }
    forget_device(state, session, &[SlotKind::Biometric]).await;
}

fn no_biometric_unlock() -> AppError {
    AppError::app(
        AppCode::DeviceUnlockNotProtected,
        "biometric unlock is not on for this wallet",
    )
}

async fn device_unlock_status_of(
    state: &AppState,
    session: &NetworkSession,
) -> Result<DeviceUnlockStatus, AppError> {
    let vault = session.vault();
    let status = vault.status();
    let mut device = state
        .device
        .status(
            session.data_dir(),
            vault.vault_id(),
            status.encrypted,
            status.quick_unlock_enrolled,
            told_pin_cap(session),
        )
        .await?;
    // The next wrong PIN may save the check, and then counts as on any backed-up wallet: that is still said.
    let cap = pin_cap(session);
    if device.pin
        && cap != told_pin_cap(session)
        && let Ok(Some(pin)) = pin_slot(state, session).await
        && let Ok(pin) = state.device.pin_state(&pin, cap).await
    {
        device.pin_attempts_left = pin.attempts_left;
    }
    // The index that would say so could not be put back.
    if let Some(way) = state.device.kept_way(session) {
        device.protected = true;
        device.pin |= matches!(way, KeptWay::NewPin { pin: true } | KeptWay::Phrase { pin: true });
        device.key_lost = true;
    }
    // Only a lost key or a failed save makes one due: a healthy wallet's status asks nothing more.
    let asks = device.key_lost || state.device.settled(session).is_err();
    if status.state != dw_vault::LockState::Unlocked && device.key_lost && device.pin {
        device.start_over_due = start_over_allowed(state, session).await.is_ok().then_some(true);
    }
    if status.state != dw_vault::LockState::Unlocked && device.key_lost {
        device.earlier_backup = match session.has_earlier_backup().await {
            Ok(here) => here.then_some(EarlierBackup::Here),
            Err(e) => {
                tracing::warn!(error = %e, "whether there is an earlier backup was not read");
                Some(EarlierBackup::Unknown)
            }
        };
    }
    if status.state == dw_vault::LockState::Unlocked && asks {
        // Whatever can't be read here leaves the rest of the status as it is.
        match way_back_in(state, session).await {
            Ok(WayBackIn::NewPin) => device.new_pin_due = Some(true),
            Ok(_) => {}
            Err(e) => tracing::warn!(error = %e, "whether a new PIN is due was not read"),
        }
    }
    Ok(device)
}

/// The vault refused the secret read from `slot`. The store authenticates
/// what it returns, so either the vault's passphrase changed since (an "Add
/// a passphrase" that stopped before its slot went, which marked the slot
/// first) or the vault file is damaged. A marked slot goes and the wallet
/// asks for its passphrase, and with a PIN slot so do the slots holding the
/// same secret. An unmarked device slot on a wallet with no PIN is set aside,
/// its entry kept as the only key to an earlier copy of the vault, and the
/// wallet asks for its passphrase too: a typed passphrase the vault takes is
/// never refused for a slot it refuses. Any other unmarked slot stays and
/// the wallet reads as lost. No slot goes while a vault write is in doubt: a restart
/// tells. The caller holds `state.device.changes()`.
async fn stale_device_slot(state: &AppState, session: &NetworkSession, slot: &Slot, e: AppError) -> AppError {
    if e.code_str() != VaultCode::WrongPassphrase.as_str() {
        return e;
    }
    // This session goes by the vault it holds. The file may already need the refused secret.
    if let Err(restart) = settled(state, session).await {
        return restart;
    }
    let dir = session.data_dir();
    let kind = SlotKind::of(&slot.label).unwrap_or(SlotKind::Device);
    // The PIN's biometric item holds the PIN's secret: its refusal says what the PIN's would.
    let forgot = match kind {
        SlotKind::PinBiometric => match pin_slot(state, session).await {
            Ok(Some(pin)) => state.device.forget_superseded(dir, SlotKind::Pin, &pin).await,
            Ok(None) => Ok(false),
            Err(f) => Err(f),
        },
        _ => state.device.forget_superseded(dir, kind, slot).await,
    };
    let forgot = match (kind, forgot) {
        // A marked PIN slot the vault refused: the passphrase changed under it. Its biometric
        // item and any device slot a "Set a PIN" left hold the same refused secret: a PIN wallet
        // keeps neither, and a device slot left would refuse the passphrase that works.
        (SlotKind::Pin | SlotKind::PinBiometric, Ok(true)) => {
            forget_device(state, session, &[SlotKind::PinBiometric, SlotKind::Device]).await;
            Ok(true)
        }
        // An unmarked device slot refused, and no PIN: set aside, so the passphrase is asked for
        // and the vault's own answer decides.
        (SlotKind::Device, Ok(false)) if matches!(pin_slot(state, session).await, Ok(None)) => {
            state.device.retire_refused_device(dir, slot).await
        }
        (_, forgot) => forgot,
    };
    match forgot {
        Ok(true) => AppError::app(
            AppCode::DeviceUnlockNotProtected,
            "the device secret no longer opens this wallet: it asks for its passphrase",
        ),
        Ok(false) => AppError::app(AppCode::DeviceUnlockKeyLost, "the device secret does not open this wallet"),
        Err(f) => {
            tracing::warn!(error = %f, "a stale device-unlock slot was not removed");
            AppError::app(AppCode::DeviceUnlockKeyLost, "the device secret does not open this wallet")
        }
    }
}

/// [`stale_device_slot`] for a caller that doesn't hold the lock.
async fn device_refused(state: &AppState, session: &NetworkSession, slot: &Slot, e: AppError) -> AppError {
    if e.code_str() != VaultCode::WrongPassphrase.as_str() {
        return e;
    }
    let _changes = state.device.changes().await;
    stale_device_slot(state, session, slot, e).await
}

/// A vault write that failed may still have replaced the file (it failed
/// after the rename, syncing the folder): the new slot stays pending, as
/// the vault may need it. So for one that neither held nor was undone.
fn may_have_written(e: &AppError) -> bool {
    let failed = [EngineCode::Storage, EngineCode::Io, EngineCode::Internal];
    change_unclear(e) || failed.iter().any(|c| e.code_str() == c.as_str())
}

/// The error of a change of what opens the vault. One that stopped somewhere may be in force too, so it
/// counts as [`dw_vault::VaultError::ChangeUnclear`]. Any other error left the vault as it was.
fn change_error(e: EngineError) -> AppError {
    let e = AppError::from(e);
    if e.code_str() == EngineCode::Internal.as_str() {
        return AppError::new(VaultCode::ChangeUnclear, e.to_string());
    }
    e
}

/// The change may be in force: no slot goes, old or new, and nothing changes what opens the vault again
/// ([`crate::device_unlock::DeviceUnlock::hold_unsettled`]) until a restart reads it.
fn change_unclear(e: &AppError) -> bool {
    e.code_str() == VaultCode::ChangeUnclear.as_str()
}

/// A change of a typed passphrase has no slot to keep. A second one while the first is in doubt would
/// name the wrong passphrases to keep, so it waits for the restart as well.
fn hold_if_unclear(state: &AppState, session: &Arc<NetworkSession>, e: AppError) -> AppError {
    if change_unclear(&e) {
        state.device.hold_unsettled(session);
    }
    e
}

/// The OS invalidated the biometric key read from `slot`, or it no longer
/// opens slot B: biometric unlock goes off, unless a newer enrollment
/// replaced the slot meanwhile.
async fn stale_biometric_slot(state: &AppState, session: &Arc<NetworkSession>, slot: &Slot) {
    let _changes = state.device.changes().await;
    let current = state
        .device
        .slot(session.data_dir(), SlotKind::Biometric, session.vault().vault_id())
        .await;
    if matches!(current, Ok(Some(s)) if s.label == slot.label) {
        biometric_off(state, session).await;
    }
}

/// The purposes `specs` ask the vault for, each payment bound to its terms
/// as the engine reads them now, and the words of the payment among them. A
/// cap above the most the payment can take is lowered to that: the page's
/// also counts what comes back to the wallet. A payment of another wallet's
/// draft is `invalid_argument`.
async fn bound_purposes(
    state: &AppState,
    session: &Arc<NetworkSession>,
    wallet: Option<dw_engine::WalletId>,
    specs: &mut [GrantPurposeSpec],
) -> Result<(Vec<GrantPurpose>, Option<PaymentWords>), AppError> {
    let mut words = None;
    let mut purposes = Vec::with_capacity(specs.len());
    for spec in specs {
        let GrantPurposeSpec::Payment { max_duffs, to } = spec else {
            purposes.push(spec.clone().into());
            continue;
        };
        let wallet = wallet.ok_or_else(|| AppError::invalid_argument("a payment needs its wallet"))?;
        let terms = match to {
            PaymentTarget::Draft { draft, received_duffs } => {
                let terms = state.sends.draft(*draft)?.terms().await?;
                if terms.amount != *received_duffs {
                    return Err(SendFailure::GrantInvalid.into());
                }
                terms
            }
            PaymentTarget::Psbt { psbt } => {
                session.psbt_terms(wallet, crate::api::send::parse_psbt(psbt)?).await?
            }
            PaymentTarget::Address { address, amount_duffs, received_duffs } => {
                session.address_terms(wallet, address.trim(), *amount_duffs, *received_duffs)?
            }
        };
        if terms.wallet != wallet || words.is_some() {
            return Err(AppError::invalid_argument("one payment of this wallet at a time"));
        }
        *max_duffs = terms.most.map_or(*max_duffs, |most| most.min(*max_duffs));
        words = Some(payment_words(state, session, &terms, *max_duffs));
        purposes.push(GrantPurpose::Payment { max_duffs: *max_duffs, payment: terms.id });
    }
    Ok((purposes, words))
}

fn payment_words(
    state: &AppState,
    session: &Arc<NetworkSession>,
    terms: &dw_engine::PaymentTerms,
    max_duffs: u64,
) -> PaymentWords {
    let dashpay = session.dashpay(terms.wallet);
    let contact = |identity: &str, contact: &str| {
        let found = dashpay.contact(identity.to_owned(), contact.to_owned()).ok()??;
        found.summary.username.filter(|_| !found.summary.unverified)
    };
    PaymentWords {
        // Someone else's change address takes a share only the coins decide:
        // all that may leave is what is said.
        duffs: if terms.most.is_some() { terms.amount } else { max_duffs },
        network: session.network().dir_name().to_string(),
        payees: (terms.payees.iter())
            .map(|p| crate::payment_words::payee(p, &state.proved_names, contact))
            .collect(),
    }
}

/// "Ask for my passphrase for every payment" at the IPC boundary.
///
/// While it is on, an unlocked encrypted vault issues `spend`,
/// `platformOp`, `masternodeOp` and `governance` grants only against the
/// passphrase or the quick-unlock key, never `unencrypted` (MG-05 D11).
/// While it is off, `unencrypted` reaches the vault, which accepts those
/// purposes only inside the signing window and only until the sealed spend
/// limit for the whole window is used up. The check and the grant insert
/// happen under one lock. A purpose the window never issues (reveal, wipe,
/// a credential change) is refused by the vault. A locked vault refuses it
/// itself (`vault.locked`). A mixing-only vault is left to the vault
/// (`vault.mixing_only`) when the setting is off, and is
/// `vault.credential_required` when it is on. A vault with no stored choice
/// is on; a vault this build creates stores the window.
fn check_payment_auth(
    vault: &dw_vault::Vault,
    credential: &OwnedCredential,
    required: bool,
) -> Result<(), dw_vault::VaultError> {
    let status = vault.status();
    if required
        && matches!(credential, OwnedCredential::None)
        && status.encrypted
        && status.state != dw_vault::LockState::Locked
    {
        return Err(dw_vault::VaultError::CredentialRequired);
    }
    Ok(())
}

/// Issues grants through `issue` under "require authentication for every
/// payment" (D11). The setting and its generation are read together under
/// [`PaymentPolicy::gate`](crate::state::PaymentPolicy); once the grants
/// exist the setting is checked again against the vault as it is now. If
/// it is on, or it moved (the setter advances the generation before it
/// writes, under the same gate), or the vault is no longer the one the
/// setting was read for, the stricter rule decides, and a refusal revokes
/// what was issued before the call fails (Sol r2/r3 F1b). So a grant
/// issued once "on" is readable was not judged under "off", and an unlock
/// between the first check and the issue does not let the signing window
/// stand in for "on". One issued before the change keeps its 120 s, as D11
/// says.
async fn issue_grants(
    state: &AppState,
    session: Arc<NetworkSession>,
    purposes: &[GrantPurpose],
    credential: OwnedCredential,
    issue: impl FnOnce(&dw_vault::Vault, Credential<'_>) -> Result<Vec<dw_vault::AuthGrant>, dw_vault::VaultError>
    + Send
    + 'static,
) -> Result<Vec<dw_vault::AuthGrant>, AppError> {
    let payment_policy = Arc::clone(&state.payment_policy);
    let (read_at, policy) = if pays(purposes) {
        #[cfg(test)]
        crate::state::Seam::pass_slot(&state.payment_gate_seam).await;
        let _gate = payment_policy.gate.lock().await;
        let read_at = payment_policy.generation.load(Ordering::SeqCst);
        (read_at, Some(session.payment_authentication().await?))
    } else {
        (0, None)
    };
    #[cfg(test)]
    if policy.is_some() {
        crate::state::Seam::pass_slot(&state.payment_seam).await;
    }
    #[cfg(test)]
    let before_issue = state.before_payment_issue.lock().unwrap().take();
    let device = credential.device_slot().cloned();
    let grants = session
        .vault_op(move |v| {
            credential.check_vault(v)?;
            check_payment_auth(v, &credential, policy.as_ref().is_some_and(|p| p.on))?;
            #[cfg(test)]
            if let Some(hook) = before_issue {
                hook(v);
            }
            let grants = issue(v, credential.as_credential())?;
            if let Some(policy) = &policy
                && (policy.on
                    || payment_policy.generation.load(Ordering::SeqCst) != read_at
                    || v.vault_id() != policy.vault_id)
                && let Err(e) = check_payment_auth(v, &credential, true)
            {
                for grant in &grants {
                    v.revoke_grant(&grant.id);
                }
                return Err(e);
            }
            Ok(grants)
        })
        .await;
    match (grants, device) {
        (Ok(grants), _) => Ok(grants),
        (Err(e), Some(slot)) => Err(device_refused(state, &session, &slot, e.into()).await),
        (Err(e), None) => Err(e.into()),
    }
}

/// One credential for `specs`, one grant each, in order. The payment among
/// them is read and worded before the credential is asked for, so the prompt
/// says what the grant then allows. A `platformOp` that names its payment is
/// bound to it before anyone has its id.
async fn authorize_specs(
    state: &AppState,
    mut specs: Vec<GrantPurposeSpec>,
    wallet: Option<dw_engine::WalletId>,
    credential: CredentialInput,
) -> Result<Vec<AuthGrant>, AppError> {
    let session = state.session().await?;
    let (purposes, words) = bound_purposes(state, &session, wallet, &mut specs).await?;
    let pays = (specs.iter())
        .map(|spec| match spec {
            GrantPurposeSpec::PlatformOp { to: Some(to), .. } => {
                let wallet = wallet.ok_or_else(|| AppError::invalid_argument("a payment needs its wallet"))?;
                to.payment().map(|payment| Some((wallet, payment)))
            }
            _ => Ok(None),
        })
        .collect::<Result<Vec<_>, _>>()?;
    if pays.iter().flatten().count() > PlatformPayment::MOST {
        return Err(AppError::invalid_argument("too many payments at once"));
    }
    let credential = credential
        .resolve(state, &session, &purposes, words.as_ref())
        .await?;
    let issue = purposes.clone();
    let grants = issue_grants(state, Arc::clone(&session), &purposes, credential, move |v, credential| {
        v.authorize_set(&issue, wallet.as_ref().map(|w| &w.0), credential)
    })
    .await?;
    for (grant, payment) in grants.iter().zip(pays) {
        if let Some((wallet, payment)) = payment {
            session.bind_platform_grant(wallet, &grant.id, payment);
        }
    }
    Ok(grants
        .into_iter()
        .zip(specs)
        .map(|(grant, asked)| AuthGrant::of(grant, asked))
        .collect())
}

/// Whether the setting applies: a purpose that moves funds (`spend`,
/// `platformOp`, `masternodeOp`, `masternodeWithdraw`) among `purposes`, or
/// casts votes (`governance`: MG-00's "N votes, one passphrase", MG-05 D11).
fn pays(purposes: &[GrantPurpose]) -> bool {
    purposes.iter().any(|p| {
        matches!(
            p,
            GrantPurpose::Spend { .. }
                | GrantPurpose::Payment { .. }
                | GrantPurpose::PlatformOp { .. }
                | GrantPurpose::ShieldPayment { .. }
                | GrantPurpose::MasternodeOp { .. }
                | GrantPurpose::MasternodeWithdraw { .. }
                | GrantPurpose::Governance
        )
    })
}

impl OwnedCredential {
    fn as_credential(&self) -> Credential<'_> {
        match self {
            Self::Passphrase(p) | Self::Device { passphrase: p, .. } => Credential::Passphrase(p),
            Self::QuickUnlock => Credential::Device,
            Self::None => Credential::None,
        }
    }

    fn device_slot(&self) -> Option<&Slot> {
        match self {
            Self::Device { slot, .. } => Some(slot),
            _ => None,
        }
    }

    /// A device secret read for one vault is not offered to another (a
    /// recovery or wipe ran while the prompt was up): refused as a
    /// credential to ask for again, without a failed attempt.
    fn check_vault(&self, v: &dw_vault::Vault) -> Result<(), dw_vault::VaultError> {
        match self {
            Self::Device { slot, .. } if v.vault_id().as_ref() != Some(&slot.vault_id) => {
                Err(dw_vault::VaultError::CredentialRequired)
            }
            _ => Ok(()),
        }
    }
}

/// A single authorization. Grants live in engine memory only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct AuthGrant {
    /// Opaque id passed to the call the grant authorizes.
    pub id: String,
    pub purpose: GrantPurposeSpec,
    /// The wallet the grant is bound to; `null` for vault-wide purposes.
    pub wallet_id: Option<String>,
    /// UNIX seconds after which the grant is refused.
    pub expires_at: u64,
    /// The grant is consumed by its first successful use.
    pub single_use: bool,
}

impl AuthGrant {
    /// The grant as it was asked for: a payment's purpose keeps its target,
    /// which the vault's own does not have.
    fn of(grant: dw_vault::AuthGrant, asked: GrantPurposeSpec) -> Self {
        let dw_vault::AuthGrant {
            id,
            purpose: _,
            wallet,
            expires_at,
            single_use,
        } = grant;
        AuthGrant {
            id,
            purpose: asked,
            wallet_id: wallet.map(hex::encode),
            expires_at,
            single_use,
        }
    }
}

/// A revealed recovery phrase. Both fields are secret.
#[derive(Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct RevealedMnemonic {
    /// Space-separated phrase.
    pub phrase: String,
    /// The BIP39 passphrase ("25th word"); empty when none.
    pub bip39_passphrase: String,
    /// The written-down check to ask before the wallet counts as backed up
    /// (`confirmPhraseBackup`).
    pub check: crate::phrase_backup::PhraseCheck,
}

impl std::fmt::Debug for RevealedMnemonic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RevealedMnemonic(<redacted>)")
    }
}

impl RevealedMnemonic {
    /// Text for the renderer. The vault's copies are zeroed on drop; the
    /// BIP39 passphrase of a Dash Core import can be any bytes, and text
    /// cannot carry those unchanged.
    fn from_vault(revealed: dw_vault::RevealedMnemonic, dir: &std::path::Path, wallet: &str) -> Result<Self, AppError> {
        let dw_vault::RevealedMnemonic {
            phrase,
            bip39_passphrase,
        } = revealed;
        let text = |bytes: &[u8], what: &str| {
            std::str::from_utf8(bytes).map(str::to_owned).map_err(|_| {
                AppError::new(
                    EngineCode::Internal,
                    format!("the stored {what} is not UTF-8 and cannot be shown as text"),
                )
            })
        };
        let phrase = text(&phrase, "recovery phrase")?;
        let check = crate::phrase_backup::for_reveal(dir, wallet, &phrase)?;
        Ok(RevealedMnemonic {
            phrase,
            bip39_passphrase: text(&bip39_passphrase, "BIP39 passphrase")?,
            check,
        })
    }
}

/// The biometric quick-unlock rules (IOS-011/016), plus the post-unlock
/// signing window. A quick-unlock credential issues a grant only up to
/// `spendLimitDuffs`, and only while the passphrase was entered within
/// `passphraseMaxAgeSecs`. The signing window is the same limit for five
/// minutes after a passphrase unlock, with no biometric key: it is open
/// only in this process, and ends at lock, sleep or quit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct QuickUnlockPolicy {
    pub enrolled: bool,
    pub spend_limit_duffs: u64,
    pub passphrase_max_age_secs: u64,
    /// UNIX seconds of the last successful passphrase entry.
    pub last_passphrase_at: Option<u64>,
    /// A passphrase unlock in this process still covers payments, up to
    /// `spendLimitDuffs` in total for the window.
    pub signing_window_open: bool,
    /// Duff still authorizable from the open window. Absent when it is
    /// closed or the sealed policy does not authenticate.
    pub signing_window_remaining_duffs: Option<u64>,
    /// How long that window lasts after an unlock, in seconds; 0 on a phone,
    /// where it lasts until the wallet locks or the user leaves the app.
    pub signing_window_secs: u64,
    /// The sealed spending limit can't be read (it no longer authenticates):
    /// `spendLimitDuffs` is 0, every payment asks and quick unlock is off
    /// until the limit is set again. Known only while unlocked.
    pub spend_limit_unreadable: bool,
}

impl QuickUnlockPolicy {
    fn of(vault: &dw_vault::Vault) -> Self {
        let p = vault.quick_unlock_policy();
        Self {
            enrolled: p.enrolled,
            spend_limit_duffs: p.spend_limit_duffs,
            passphrase_max_age_secs: p.passphrase_max_age_secs,
            last_passphrase_at: p.last_passphrase_at,
            signing_window_open: vault.signing_window_open(),
            signing_window_remaining_duffs: vault.signing_window_remaining(),
            signing_window_secs: if vault.signing_window_until_locked() {
                0
            } else {
                dw_vault::SIGNING_WINDOW_SECS
            },
            spend_limit_unreadable: p.limit_unreadable,
        }
    }
}

/// Outcome of `recoverWithMnemonic`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct VaultRecovery {
    /// The new vault, unlocked.
    pub status: LockStatus,
    /// Wallets whose secrets were in the old vault and are now watch-only:
    /// import their phrases again to restore their keys.
    pub wallets_without_secrets: Vec<String>,
}

/// BIP39 wordlists (IOS-007: restore in 10 languages).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum MnemonicLanguageName {
    English,
    ChineseSimplified,
    ChineseTraditional,
    Czech,
    French,
    Italian,
    Japanese,
    Korean,
    Portuguese,
    Spanish,
}

mirror_enum!(Language => MnemonicLanguageName { English, ChineseSimplified, ChineseTraditional, Czech, French, Italian, Japanese, Korean, Portuguese, Spanish });
mirror_enum!(MnemonicLanguageName => Language { English, ChineseSimplified, ChineseTraditional, Czech, French, Italian, Japanese, Korean, Portuguese, Spanish });

/// Checksum verdict of `checkMnemonic`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum MnemonicChecksumName {
    /// A valid BIP39 checksum.
    Valid,
    /// Invalid under BIP39 but accepted by Dash Core's weak check (QT-104);
    /// importable only with `coreCompat`.
    CoreOnly,
    Invalid,
}

mirror_enum!(Checksum => MnemonicChecksumName { Valid, CoreOnly, Invalid });

/// Word-by-word validation for the restore screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct MnemonicCheck {
    pub word_count: u32,
    /// Zero-based positions of words not in the detected wordlist.
    pub unknown_word_indices: Vec<u32>,
    /// `null` when no wordlist contains every word.
    pub language: Option<MnemonicLanguageName>,
    pub checksum: MnemonicChecksumName,
}

impl From<dw_vault::mnemonic::MnemonicCheck> for MnemonicCheck {
    fn from(c: dw_vault::mnemonic::MnemonicCheck) -> Self {
        let dw_vault::mnemonic::MnemonicCheck {
            word_count,
            unknown_word_indices,
            language,
            checksum,
        } = c;
        MnemonicCheck {
            word_count,
            unknown_word_indices,
            language: language.map(Into::into),
            checksum: checksum.into(),
        }
    }
}

/// The error codes the engine gives these failures when `importWallet` and
/// `createWallet` hit them.
fn mnemonic_error(e: MnemonicError) -> AppError {
    match e {
        MnemonicError::Invalid(detail) => EngineError::InvalidMnemonic(detail),
        MnemonicError::UnsupportedWordCount(n) => {
            EngineError::InvalidArgument(format!("unsupported word count {n}"))
        }
        MnemonicError::PassphraseNotUtf8 => {
            EngineError::InvalidArgument("BIP39 passphrase is not UTF-8".into())
        }
        MnemonicError::Entropy(detail) => EngineError::Internal(format!("entropy: {detail}")),
    }
    .into()
}

/// The user just typed `id`'s recovery phrase to restore it: it counts as
/// backed up.
async fn restored_from_phrase(state: &AppState, session: &NetworkSession, id: &dw_engine::WalletId) {
    let limit = state.device.pin_limit().await;
    if let Err(e) = crate::phrase_backup::record(
        session.data_dir(),
        &id.to_string(),
        PhraseBackup::Verified,
        &limit,
    ) {
        tracing::warn!(error = %e, "the restored wallet's phrase backup was not recorded");
    }
}

/// A fresh phrase as text; the vault-side buffer is zeroed on drop.
fn generated_phrase(word_count: u8, language: Language) -> Result<String, AppError> {
    let phrase = dw_vault::mnemonic::generate(word_count.into(), language).map_err(mnemonic_error)?;
    std::str::from_utf8(&phrase).map(str::to_owned).map_err(|_| {
        AppError::new(EngineCode::Internal, "the generated phrase is not UTF-8")
    })
}

commands! {
    #[facade("NetworkSession::vault", "Vault::status")]
    fn lock_status(state) -> LockStatus {
        Ok(state.session().await?.vault().status().into())
    }

    /// Full unlock with the vault passphrase. The copy this process owns is
    /// zeroed on drop; the renderer's (a DOM value, a JS string) cannot be
    /// (G-01 H-01).
    #[facade("NetworkSession::vault_op", "Vault::unlock")]
    fn unlock(state, passphrase: String) -> LockStatus {
        let passphrase = Zeroizing::new(passphrase);
        let session = state.session().await?;
        refuse_typed(&state, &session).await?;
        let status = session
            .vault_op(move |v| v.unlock(passphrase.as_bytes(), UnlockScope::Full))
            .await?;
        forget_keyless_mark(&state, &session).await;
        Ok(status.into())
    }

    /// dash-qt "Unlock for mixing only" (QT-112): the data key is in memory
    /// but signing is limited to CoinJoin mixing.
    #[facade("NetworkSession::vault_op", "Vault::unlock")]
    fn unlock_mixing_only(state, passphrase: String) -> LockStatus {
        let passphrase = Zeroizing::new(passphrase.into_bytes());
        let session = state.session().await?;
        refuse_typed(&state, &session).await?;
        let status = session
            .vault_op(move |v| v.unlock(&passphrase, UnlockScope::MixingOnly))
            .await?;
        forget_keyless_mark(&state, &session).await;
        Ok(status.into())
    }

    /// Dash Core's `walletpassphrase` (QT-145): unlocks, then locks again
    /// `timeoutSecs` from now. A later call replaces the timer; `lock` and
    /// closing the network cancel it.
    #[facade("NetworkSession::vault_op", "Vault::unlock", "NetworkSession::relock_after")]
    fn unlock_for(state, passphrase: String, timeout_secs: u64, mixing_only: bool) -> LockStatus {
        let passphrase = Zeroizing::new(passphrase.into_bytes());
        let scope = if mixing_only {
            UnlockScope::MixingOnly
        } else {
            UnlockScope::Full
        };
        let session = state.session().await?;
        refuse_typed(&state, &session).await?;
        let status = session
            .vault_op(move |v| v.unlock(&passphrase, scope))
            .await?;
        // The timer first: removing a stale index may wait on another command's prompt.
        session.relock_after(Duration::from_secs(timeout_secs.min(MAX_RELOCK_SECS)));
        forget_keyless_mark(&state, &session).await;
        Ok(status.into())
    }

    /// Whether a `unlockFor` timer is pending.
    #[facade("NetworkSession::relock_pending")]
    fn relock_pending(state) -> bool {
        Ok(state.session().await?.relock_pending())
    }

    /// The full lock (E0-04 §8.1): revokes leases and returns after their
    /// drain, with its report (each flow it cut and how that ended, bounded
    /// as in D3); `lockProgress` events report it too.
    #[facade("NetworkSession::lock_vault")]
    fn lock(state) -> LockOutcome {
        state.walletconnect.on_vault_locked().await;
        let result: Result<_, AppError> = async {
            Ok(state.session().await?.lock_vault().await?)
        }
        .await;
        state.gift_cards.cancel_all_bitrefill_sign_ins().await;
        Ok(result?.into())
    }

    /// The auto-lock: `lock`, except while a wallet mixes toward its
    /// target. Then the vault locks for everything but mixing, which goes
    /// on (`mixingContinues` in the status), and locks fully once mixing
    /// finishes, stops or fails.
    #[facade("NetworkSession::auto_lock_vault")]
    fn auto_lock(state) -> LockOutcome {
        auto_lock_now(&state).await
    }

    /// The report of the last revocation of every lease on this network
    /// since its session opened, or `null`: whatever revoked them (`lock`,
    /// the relock timer, the console's `walletlock`, `encryptVault`,
    /// `changePassphrase`, `recoverWithMnemonic`, `destroyVault`), it is what that
    /// `lockProgress` `done` said, even if an overflow dropped it (D3).
    /// Kept apart from the event queue.
    #[facade()]
    fn last_lock_report(state) -> Option<LockOutcome> {
        let network = state.session().await?.network().dir_name();
        Ok(state.memory.last_lock_report(&network))
    }

    /// Creates the vault and leaves it unlocked. A passphrase makes it
    /// encrypted (Argon2id); `null` keeps the key in the OS secret store.
    #[facade("NetworkSession::vault_op", "Vault::create")]
    fn create_vault(state, passphrase: Option<String>) -> LockStatus {
        let passphrase = passphrase.map(new_passphrase).transpose()?;
        let session = state.session().await?;
        let _changes = state.device.changes().await;
        if session.vault().vault_id().is_some() {
            return Err(EngineError::from(dw_vault::VaultError::AlreadyExists).into());
        }
        new_vault_phrase_backups(&state, &session).await?;
        let status = session
            .vault_op(move |v| v.create(passphrase.as_ref().map(|p| &p[..])))
            .await?;
        forget_every_slot(&state, &session).await;
        if let Err(e) = session.adopt_signing_window_default().await {
            tracing::warn!(error = %e, "the new vault's payment setting was not stored; every payment asks");
        }
        Ok(status.into())
    }

    /// dash-qt "Encrypt Wallet" (QT-111): adds the passphrase slot to an
    /// unencrypted vault. Needs a `changeCredential` grant. Revokes every
    /// lease and leaves the vault locked.
    #[facade("NetworkSession::encrypt_vault", "Vault::encrypt")]
    fn encrypt_vault(state, new_passphrase: String, grant_id: String) -> LockStatus {
        let new_passphrase = self::new_passphrase(new_passphrase)?;
        let session = state.session().await?;
        let _changes = state.device.changes().await;
        settled(&state, &session).await?;
        match session.encrypt_vault(new_passphrase, grant_id).await.map_err(change_error) {
            Ok(status) => Ok(status.into()),
            Err(e) => Err(hold_if_unclear(&state, &session, e)),
        }
    }

    /// Re-wraps the data key under a new passphrase; the seed is unchanged
    /// (QT-111). A wrong old passphrase revokes nothing (DEC-134); a correct
    /// one revokes every lease.
    #[facade(
        "NetworkSession::change_passphrase",
        "Vault::check_passphrase_change",
        "Vault::apply_passphrase_change"
    )]
    fn change_passphrase(state, old_passphrase: String, new_passphrase: String) -> LockStatus {
        let old = Zeroizing::new(old_passphrase.into_bytes());
        let new = self::new_passphrase(new_passphrase)?;
        let session = state.session().await?;
        refuse_typed(&state, &session).await?;
        let _changes = state.device.changes().await;
        settled(&state, &session).await?;
        let had_quick_unlock = session.vault().status().quick_unlock_enrolled;
        let status = match session.change_passphrase(old, new).await.map_err(change_error) {
            Ok(status) => status,
            Err(e) => return Err(hold_if_unclear(&state, &session, e)),
        };
        if had_quick_unlock && !status.quick_unlock_enrolled {
            forget_device(&state, &session, &[SlotKind::Biometric]).await;
        }
        Ok(status.into())
    }

    /// Checks `credential` and issues a single-use grant for `purpose`. A
    /// `payment` is bound to whom its target pays and how much, read here,
    /// and a phone's own prompt says that, not the words `credential` brings.
    ///
    /// `walletId` binds the grant to its wallet: required for every purpose
    /// except `changeCredential`, which must pass `null`. A passphrase
    /// credential does not change the lock state. While "require
    /// authentication for every payment" is on, `spend` and `platformOp` on
    /// an encrypted vault need a passphrase or quick-unlock credential
    /// (`vault.credential_required`).
    #[facade(
        "NetworkSession::vault_op",
        "Vault::authorize",
        "TxDraft::terms",
        "NetworkSession::psbt_terms",
        "NetworkSession::address_terms",
        "NetworkSession::bind_platform_grant"
    )]
    fn authorize(
        state,
        purpose: GrantPurposeSpec,
        wallet_id: Option<String>,
        credential: CredentialSpec
    ) -> AuthGrant {
        // The secret first: an early return must not drop it unwrapped.
        let credential = CredentialInput::from(credential);
        let wallet = wallet_id.as_deref().map(parse_wallet_id).transpose()?;
        let mut grants = authorize_specs(&state, vec![purpose], wallet, credential).await?;
        grants
            .pop()
            .ok_or_else(|| AppError::new(EngineCode::Internal, "no grant issued"))
    }

    /// `authorize` for the quoted Platform send `operation`
    /// (`platformSendQuote`): a `platformOp` grant with no duffs and the
    /// quote's `credits` (its planned debit), bound to that operation:
    /// `platformSend` refuses any other grant for it, the grant left unused
    /// (`platform.grant_invalid`). It is an ordinary `platformOp` grant
    /// otherwise, as `authorize` issues. A grant an earlier call bound is
    /// revoked, and so is this one if the bind fails. An unknown or sent
    /// operation is `invalid_argument`, and nothing is issued. The payment
    /// rule is `authorize`'s.
    #[facade(
        "DashPay::platform_send_grant",
        "NetworkSession::vault_op",
        "Vault::authorize",
        "DashPay::platform_send_bind"
    )]
    fn authorize_platform_send(
        state,
        wallet_id: String,
        operation: String,
        credential: CredentialSpec
    ) -> AuthGrant {
        // The secret first: an early return must not drop it unwrapped.
        let credential = CredentialInput::from(credential);
        let wallet = parse_wallet_id(&wallet_id)?;
        // One read of the session: the grant, its binding and a revoke all
        // go to the same network's vault, even across a network switch.
        let session = state.session().await?;
        let dashpay = session.dashpay(wallet);
        let cap = dashpay.platform_send_grant(operation.clone()).await?;
        let credential = credential.resolve(&state, &session, &[], None).await?;
        let asked = GrantPurposeSpec::PlatformOp {
            max_duffs: cap.max_duffs,
            max_credits: cap.max_credits,
            to: None,
        };
        let purpose = GrantPurpose::from(asked.clone());
        let grant = issue_grants(&state, Arc::clone(&session), &[purpose], credential, move |v, credential| {
            v.authorize(purpose, Some(&wallet.0), credential)
                .map(|g| vec![g])
        })
        .await?
        .pop()
        .ok_or_else(|| AppError::new(EngineCode::Internal, "no grant issued"))?;
        #[cfg(test)]
        {
            *state.send_grant_issued.lock().unwrap() = Some(grant.id.clone());
            crate::state::Seam::pass_slot(&state.send_bind_seam).await;
        }
        match dashpay.platform_send_bind(operation, grant.id.clone()).await {
            Ok(replaced) => {
                if let Some(old) = replaced {
                    session.vault().revoke_grant(&old);
                }
            }
            Err(e) => {
                session.vault().revoke_grant(&grant.id);
                return Err(e.into());
            }
        }
        Ok(AuthGrant::of(grant, asked))
    }

    /// One credential check for several grants (E0-04 §3.3), one Argon2id
    /// run and one throttle count: "Accept and pay" asks for a `platformOp`
    /// and a `payment` together. Grants come back in the order of `purposes`;
    /// every purpose must be allowed or none is issued; `authorize`'s
    /// payment rule applies to the set.
    #[facade("NetworkSession::vault_op", "Vault::authorize_set", "NetworkSession::bind_platform_grant")]
    fn authorize_set(
        state,
        purposes: Vec<GrantPurposeSpec>,
        wallet_id: Option<String>,
        credential: CredentialSpec
    ) -> Vec<AuthGrant> {
        // The secret first: an early return must not drop it unwrapped.
        let credential = CredentialInput::from(credential);
        let wallet = wallet_id.as_deref().map(parse_wallet_id).transpose()?;
        authorize_specs(&state, purposes, wallet, credential).await
    }

    /// Invalidates a grant before it expires. Unknown ids are ignored.
    #[facade("NetworkSession::vault", "Vault::revoke_grant")]
    fn revoke_grant(state, grant_id: String) -> () {
        state.session().await?.vault().revoke_grant(&grant_id);
        Ok(())
    }

    /// The recovery phrase and BIP39 passphrase of a wallet. Needs a
    /// `revealSecret` grant for it. Both results are secret.
    #[facade("NetworkSession::vault_op", "Vault::reveal_mnemonic")]
    fn reveal_mnemonic(state, wallet_id: String, grant_id: String) -> RevealedMnemonic {
        let id = parse_wallet_id(&wallet_id)?;
        let session = state.session().await?;
        let revealed = session
            .vault_op(move |v| v.reveal_mnemonic(&id.0, &grant_id))
            .await?;
        RevealedMnemonic::from_vault(revealed, session.data_dir(), &id.to_string())
    }

    /// Each wallet's recovery-phrase backup as recorded here
    /// (src/phrase_backup.rs); a wallet not listed has no record yet and
    /// counts as not backed up. Works while locked.
    #[facade()]
    fn phrase_backups(state) -> Vec<crate::phrase_backup::PhraseBackupEntry> {
        let session = state.session().await?;
        let facts = phrase_facts(&session)
            .map_err(|e| AppError::new(EngineCode::Internal, e))?;
        Ok(phrase_backup_entries(&session, &facts))
    }

    /// The written-down check for a phrase `generateMnemonic` handed out in
    /// this run of the app; any other phrase is refused.
    #[facade()]
    fn check_new_phrase(state, phrase: String) -> crate::phrase_backup::PhraseCheck {
        let phrase = Zeroizing::new(phrase);
        crate::phrase_backup::for_generated(&phrase)
    }

    /// The phrase of a wallet that is open now and that nothing on the phone
    /// opens again (`newPinDue` in the status), as `revealMnemonic` without
    /// the PIN the phone lost: the phone's own lock is asked each time, right
    /// before, where it has one. Only while that wallet's phrase is not backed
    /// up; otherwise it takes the PIN (`app.pin_required`), or
    /// `app.restore_needed` as for `replaceLostPin`.
    #[facade("NetworkSession::vault_op", "Vault::reveal_open_mnemonic")]
    fn reveal_lost_phrase(state, wallet_id: String, prompt: DevicePrompt) -> RevealedMnemonic {
        let id = parse_wallet_id(&wallet_id)?;
        let wallet = id.to_string();
        let session = state.session().await?;
        let _changes = state.device.changes().await;
        let limit = state.device.pin_limit().await;
        require_phrase_due(&state, &session, &wallet, &limit).await?;
        drop(limit);
        state.device.confirm_owner(prompt).await?;
        // The prompt may have been up for long: what allows it is read again, and holds meanwhile.
        let turn = state.device.pin_turn().await;
        require_phrase_due(&state, &session, &wallet, turn.limit()).await?;
        let revealed = session.vault_op(move |v| v.reveal_open_mnemonic(&id.0)).await?;
        let revealed = RevealedMnemonic::from_vault(revealed, session.data_dir(), &wallet)?;
        state.device.keep_new_pin(&session);
        Ok(revealed)
    }

    /// The words at the check's positions. Right: a revealed wallet's phrase
    /// is recorded as backed up, a generated one as checked for
    /// `importWallet`. A check is used once, right or wrong. `false`: the
    /// phrase counts as backed up until the app closes, but the phone could
    /// not save that.
    #[facade()]
    fn confirm_phrase_backup(state, ticket: String, words: Vec<String>) -> bool {
        let words = Zeroizing::new(words);
        let limit = state.device.pin_limit().await;
        crate::phrase_backup::confirm(&ticket, &words, &limit)
    }

    /// The check `ticket` is no longer asked (its sheet closed): it goes
    /// from memory. Unknown tickets change nothing.
    #[facade()]
    fn drop_phrase_check(state, ticket: String) -> () {
        crate::phrase_backup::drop_check(&ticket);
        Ok(())
    }

    /// The renderer's earlier "Later" list (`later`, wallet ids), taken once
    /// for the vault's wallets made before dw-app kept the fact: pending when
    /// named, backed up otherwise; on a phone pending either way, as no
    /// published phone build is older than the fact. Taken once only:
    /// afterwards it changes nothing, and a wallet with no fact reads as
    /// pending. The facts in force come back, as `phraseBackups`.
    #[facade()]
    fn adopt_phrase_backups(state, later: Vec<String>) -> Vec<crate::phrase_backup::PhraseBackupEntry> {
        let later = later
            .iter()
            .map(|id| parse_wallet_id(id).map(|id| id.to_string()))
            .collect::<Result<Vec<_>, _>>()?;
        let session = state.session().await?;
        let unlisted = if state.device.on_phone().await {
            PhraseBackup::Pending
        } else {
            PhraseBackup::Verified
        };
        let limit = state.device.pin_limit().await;
        let status: LockStatus = session.vault().status().into();
        // A PIN wallet is made with its record: one with none lost it, and it may have said that
        // every phrase is backed up.
        let gone = !status.wallets_with_secrets.is_empty()
            && pin_slot(&state, &session).await.map_or(true, |pin| pin.is_some());
        crate::phrase_backup::migrate(
            session.data_dir(),
            &status.wallets_with_secrets,
            &later,
            unlisted,
            gone,
            &limit,
        )
        .and_then(|_| phrase_facts(&session))
        .map(|facts| phrase_backup_entries(&session, &facts))
        .map_err(|e| AppError::new(EngineCode::Internal, e))
    }

    #[facade("NetworkSession::vault_op", "Vault::device_available")]
    fn quick_unlock_provider(state) -> Option<String> {
        let session = state.session().await?;
        let available = session.vault_op(|vault| Ok(vault.device_available())).await?;
        Ok(available.then(|| if cfg!(windows) { "Windows Hello".into() } else { "Touch ID".into() }))
    }

    #[facade("NetworkSession::vault", "Vault::device_approval_eligible")]
    fn device_approval_eligible(state, purposes: Vec<GrantPurposeSpec>) -> bool {
        let purposes: Vec<_> = purposes.into_iter().map(GrantPurpose::from).collect();
        Ok(state.session().await?.vault().device_approval_eligible(&purposes))
    }

    #[facade("NetworkSession::vault_op", "Vault::enroll_device")]
    fn enroll_quick_unlock(state, grant_id: String) -> LockStatus {
        let session = state.session().await?;
        Ok(session.vault_op(move |vault| vault.enroll_device(&grant_id)).await?.into())
    }

    /// Unlocks with Touch ID or Windows Hello (the desktop's device key in
    /// slot B). A phone's device-protected wallet unlocks with
    /// `unlock_with_device` instead.
    #[facade("NetworkSession::vault_op", "Vault::unlock_device")]
    fn quick_unlock(state) -> LockStatus {
        let session = state.session().await?;
        Ok(session.vault_op(dw_vault::Vault::unlock_device).await?.into())
    }

    /// Deletes the biometric slot. Idempotent; the spending limit is kept.
    #[facade("NetworkSession::vault_op", "Vault::remove_quick_unlock")]
    fn remove_quick_unlock(state) -> LockStatus {
        let session = state.session().await?;
        let status = session.vault_op(|v| v.remove_quick_unlock()).await?;
        Ok(status.into())
    }

    /// The quick-unlock rules and the post-unlock signing window. In-memory
    /// read; works while locked (the window is then closed).
    #[facade("NetworkSession::vault", "Vault::quick_unlock_policy")]
    fn quick_unlock_policy(state) -> QuickUnlockPolicy {
        Ok(QuickUnlockPolicy::of(state.session().await?.vault()))
    }

    /// "Ask for my passphrase for every payment". Off (the default) is the
    /// post-unlock signing window. Stored for this network next to its vault.
    #[facade("NetworkSession::payment_authentication")]
    fn payment_authentication(state) -> bool {
        let session = state.session().await?;
        let _gate = state.payment_policy.gate.lock().await;
        Ok(session.payment_authentication().await?.on)
    }

    /// Turns "require authentication for every payment" on or off. Needs a
    /// `changeCredential` grant either way, so the passphrase; refused on a
    /// vault without one (`vault.not_encrypted`), where there is nothing to
    /// ask for. Grants issued and flows started before the change keep
    /// working until they are used or expire.
    #[facade("NetworkSession::set_payment_authentication")]
    fn set_payment_authentication(state, on: bool, grant_id: String) -> () {
        let session = state.session().await?;
        let _gate = state.payment_policy.gate.lock().await;
        // Before the write, which makes the value readable: a grant read
        // under the old value sees the change when it is issued (D11). A
        // write that then fails only makes such a grant ask again.
        state.payment_policy.generation.fetch_add(1, Ordering::SeqCst);
        #[cfg(test)]
        state.pause_payment_set(crate::state::SetPause::AfterBump).await;
        session.set_payment_authentication(on, grant_id).await?;
        #[cfg(test)]
        state.pause_payment_set(crate::state::SetPause::AfterWrite).await;
        Ok(())
    }

    /// Sets the spending limit (IOS-016) to one of 0, 0.1, 0.5, 1 or 5 DASH
    /// in duffs. The signing window and quick unlock both use it. Needs a
    /// `changeCredential` grant. Works whether or not quick unlock is enrolled.
    #[facade("NetworkSession::vault_op", "Vault::set_quick_unlock_spend_limit")]
    fn set_quick_unlock_spend_limit(
        state,
        grant_id: String,
        spend_limit_duffs: u64
    ) -> QuickUnlockPolicy {
        let session = state.session().await?;
        session
            .vault_op(move |v| v.set_quick_unlock_spend_limit(&grant_id, spend_limit_duffs))
            .await?;
        Ok(QuickUnlockPolicy::of(session.vault()))
    }

    /// Forgot passphrase (IOS-014): checks that the phrase and BIP39
    /// passphrase derive the wallet (`vault.recovery_mismatch` otherwise),
    /// then replaces the vault with one encrypted with `newPassphrase`
    /// holding only that wallet's secrets. Other wallets become watch-only
    /// and are listed in the result. Revokes every lease; the new vault is
    /// unlocked.
    #[facade("NetworkSession::recover_vault", "Vault::recover_with_mnemonic")]
    fn recover_with_mnemonic(
        state,
        wallet_id: String,
        mnemonic: String,
        bip39_passphrase: String,
        new_passphrase: String
    ) -> VaultRecovery {
        let mnemonic = Zeroizing::new(mnemonic.into_bytes());
        let bip39_passphrase = Zeroizing::new(bip39_passphrase.into_bytes());
        let new_passphrase = self::new_passphrase(new_passphrase)?;
        let id = parse_wallet_id(&wallet_id)?;
        let session = state.session().await?;
        session.wallet_info(&id)?;
        let _changes = state.device.changes().await;
        let lost = session
            .recover_vault(id.0, mnemonic, bip39_passphrase, new_passphrase)
            .await
            .map_err(|e| hold_if_unclear(&state, &session, AppError::from(e)))?;
        forget_every_slot(&state, &session).await;
        // The run the recovery started may have read a slot before it went.
        session.back_up_after_credential_change();
        restored_from_phrase(&state, &session, &id).await;
        Ok(VaultRecovery {
            status: session.vault().status().into(),
            wallets_without_secrets: lost.iter().map(hex::encode).collect(),
        })
    }

    /// Deletes the vault once it holds no secrets (`vault.not_empty`): the
    /// last step of "Delete All" after every wallet was removed. The
    /// credential must be the passphrase on an encrypted vault. Idempotent.
    /// On a phone the kept copies of earlier vaults go too: the app has no way
    /// to open one there.
    #[facade("NetworkSession::revoking_vault_op", "Vault::destroy", "Vault::destroy_with_copies")]
    fn destroy_vault(state, credential: CredentialSpec) -> LockStatus {
        let credential = CredentialInput::from(credential);
        let session = state.session().await?;
        let _changes = state.device.changes().await;
        let credential = credential.resolve(&state, &session, &[GrantPurpose::Wipe], None).await?;
        let device = credential.device_slot().cloned();
        let on_phone = state.device.on_phone().await;
        let status = session
            .revoking_vault_op(RevokeCause::Lock, move |v| {
                credential.check_vault(v)?;
                if on_phone { v.destroy_with_copies(credential.as_credential()) } else { v.destroy(credential.as_credential()) }
            })
            .await;
        let status = match (status, device) {
            (Ok(status), _) => status,
            (Err(e), Some(slot)) => return Err(stale_device_slot(&state, &session, &slot, e.into()).await),
            (Err(e), None) => return Err(e.into()),
        };
        forget_every_slot(&state, &session).await;
        Ok(status.into())
    }

    /// Whether this phone can protect a wallet with its lock, and whether
    /// the network's vault is so protected (docs/design/MOBILE-UNLOCK.md).
    /// No prompt. On the desktop: unavailable, `notSupported`.
    #[facade("NetworkSession::vault", "Vault::status")]
    fn device_unlock_status(state) -> DeviceUnlockStatus {
        let session = state.session().await?;
        device_unlock_status_of(&state, &session).await
    }

    /// Whether this phone can keep a new app PIN, asked only by a screen about to offer one
    /// (docs/design/MOBILE-UNLOCK.md). It answers at once: the probe, a throwaway device-bound
    /// item written and deleted on the store's own worker, runs in the background, and until it
    /// answers this says `pinUnknown`. No prompt; on the desktop, `pinReason: notSupported`.
    #[facade()]
    fn device_unlock_pin_probe(state) -> PinProbeStatus {
        Ok(state.device.pin_probe().into())
    }

    /// Creates a device-protected vault and leaves it unlocked: a random
    /// 256-bit secret, kept by the OS secure store behind the device's
    /// biometrics or screen lock (one system prompt), is the vault's
    /// passphrase. `app.device_unlock_unavailable` without a secure lock
    /// screen; nothing is created then.
    #[facade("NetworkSession::vault_op", "Vault::create")]
    fn create_vault_with_device(state, prompt: DevicePrompt) -> LockStatus {
        let session = state.session().await?;
        let _changes = state.device.changes().await;
        settled(&state, &session).await?;
        if session.vault().vault_id().is_some() {
            return Err(EngineError::from(dw_vault::VaultError::AlreadyExists).into());
        }
        new_vault_phrase_backups(&state, &session).await?;
        let dir = session.data_dir().to_owned();
        let secret = DeviceSecret::generate()?;
        let label = state
            .device
            .create(&dir, SlotKind::Device, None, None, &secret, prompt)
            .await?;
        let passphrase = secret.passphrase();
        drop(secret);
        let created = session
            .vault_op(move |v| v.create(Some(&passphrase)))
            .await
            .map_err(AppError::from);
        let status = match (created, session.vault().vault_id()) {
            (result, Some(vault_id)) => {
                state.device.commit(&dir, SlotKind::Device, label, vault_id).await;
                forget_set_aside(&state, &session).await;
                result?
            }
            (Err(e), None) if may_have_written(&e) => {
                tracing::warn!(error = %e, "the vault write failed; its device slot stays pending");
                state.device.hold_unsettled(&session);
                return Err(e);
            }
            (result, None) => {
                state.device.abandon(&dir, SlotKind::Device, label).await;
                result?;
                return Err(AppError::new(EngineCode::Internal, "the new vault has no id"));
            }
        };
        if let Err(e) = session.adopt_signing_window_default().await {
            tracing::warn!(error = %e, "the new vault's payment setting was not stored; every payment asks");
        }
        Ok(status.into())
    }

    /// Unlocks a device-protected vault after the system prompt: `unlock`
    /// (or `unlockMixingOnly`) with the secret the device releases. A
    /// cancelled prompt, a lockout or a lost key leaves it locked.
    #[facade("NetworkSession::vault_op", "Vault::unlock")]
    fn unlock_with_device(state, mixing_only: bool, prompt: DevicePrompt) -> LockStatus {
        let session = state.session().await?;
        // Held from the read to the unlock, so no "Add a passphrase" lands in between.
        let _changes = state.device.changes().await;
        let (passphrase, slot) = device_passphrase(&state, &session, prompt).await?;
        let vault_id = slot.vault_id.clone();
        let scope = if mixing_only {
            UnlockScope::MixingOnly
        } else {
            UnlockScope::Full
        };
        let status = session
            .vault_op(move |v| {
                if v.vault_id().as_ref() != Some(&vault_id) {
                    return Err(dw_vault::VaultError::CredentialRequired);
                }
                v.unlock(&passphrase, scope)
            })
            .await;
        match status {
            Ok(status) => {
                // The secret still opens the vault as this session read it from disk: an "Add a
                // passphrase" that kept its mark did not change it. After a write that may have
                // landed, only the next session can tell.
                if state.device.settled(&session).is_ok()
                    && let Err(e) = state
                        .device
                        .mark_superseding(session.data_dir(), SlotKind::Device, &slot, false)
                        .await
                {
                    tracing::warn!(error = %e, "the device-unlock slot stays marked");
                }
                Ok(status.into())
            }
            Err(e) => Err(stale_device_slot(&state, &session, &slot, e.into()).await),
        }
    }

    /// "Add a passphrase" on a device-protected vault: after the system
    /// prompt, re-wraps the data key under `newPassphrase` (as
    /// `changePassphrase` does, revoking every lease) and deletes the device
    /// secret. From then on the vault asks for the passphrase.
    #[facade(
        "NetworkSession::change_passphrase",
        "Vault::check_passphrase_change",
        "Vault::apply_passphrase_change"
    )]
    fn add_passphrase(state, new_passphrase: String, prompt: DevicePrompt) -> LockStatus {
        let new = self::new_passphrase(new_passphrase)?;
        let session = state.session().await?;
        let _changes = state.device.changes().await;
        settled(&state, &session).await?;
        state.device.require_recovery_finished(&session, SlotKind::Device).await?;
        let (old, slot) = device_passphrase(&state, &session, prompt).await?;
        let dir = session.data_dir().to_owned();
        let was_marked = state.device.mark_superseding(&dir, SlotKind::Device, &slot, true).await?;
        let status = match session.change_passphrase(old, new).await {
            Ok(status) => status,
            Err(e) => {
                let e = change_error(e);
                if change_unclear(&e) {
                    state.device.await_new_pin(&session, false);
                    state.device.hold_unsettled(&session);
                    return Err(e);
                }
                if !was_marked
                    && let Err(u) = state.device.mark_superseding(&dir, SlotKind::Device, &slot, false).await
                {
                    tracing::warn!(error = %u, "the device-unlock slot stays marked");
                    return Err(e);
                }
                return Err(stale_device_slot(&state, &session, &slot, e).await);
            }
        };
        forget_device(&state, &session, &[SlotKind::Device]).await;
        // The run the change started may have read the slot before it went.
        session.back_up_after_credential_change();
        Ok(status.into())
    }

    /// Forgot passphrase / lost device key, onto a device-protected vault:
    /// `recoverWithMnemonic` whose new vault's passphrase is a new device
    /// secret (one system prompt). The replaced vault's secret is deleted
    /// once the new vault exists.
    #[facade("NetworkSession::recover_vault", "Vault::recover_with_mnemonic")]
    fn recover_with_device(
        state,
        wallet_id: String,
        mnemonic: String,
        bip39_passphrase: String,
        prompt: DevicePrompt
    ) -> VaultRecovery {
        let mnemonic = Zeroizing::new(mnemonic.into_bytes());
        let bip39_passphrase = Zeroizing::new(bip39_passphrase.into_bytes());
        let id = parse_wallet_id(&wallet_id)?;
        let session = state.session().await?;
        session.wallet_info(&id)?;
        let _changes = state.device.changes().await;
        settled_for_restore(&state, &session).await?;
        let dir = session.data_dir().to_owned();
        // The index is put back as it was if the recovery doesn't happen: one that can't be read still
        // says that the wallet is device-protected and takes no typed guesses, and a mark stays.
        let index = state.device.index_bytes(&dir, SlotKind::Device).await?;
        let (previous, unread) = match device_slot(&state, &session).await {
            Ok(previous) => (previous, false),
            Err(e) if e.code_str() == AppCode::DeviceUnlockKeyLost.as_str() => (None, true),
            Err(e) => return Err(e),
        };
        let before = session.vault().vault_id();
        let secret = DeviceSecret::generate()?;
        let label = match state
            .device
            .create(&dir, SlotKind::Device, previous, before.as_deref(), &secret, prompt)
            .await
        {
            Ok(label) => label,
            Err(e) => {
                put_back(&state, &session, SlotKind::Device, index, unread).await;
                return Err(e);
            }
        };
        let recovered = session
            .recover_vault(id.0, mnemonic, bip39_passphrase, secret.passphrase())
            .await
            .map_err(AppError::from);
        drop(secret);
        let lost = match (recovered, session.vault().vault_id()) {
            (result, Some(vault_id)) if before.as_ref() != Some(&vault_id) => {
                state.device.commit(&dir, SlotKind::Device, label, vault_id).await;
                forget_device(&state, &session, &[SlotKind::Biometric, SlotKind::Pin, SlotKind::PinBiometric]).await;
                forget_set_aside(&state, &session).await;
                result?
            }
            (Err(e), _) if may_have_written(&e) => {
                tracing::warn!(error = %e, "the recovery's vault write failed; its device slot stays pending");
                state.device.hold_unsettled(&session);
                return Err(e);
            }
            (result, _) => {
                state.device.abandon(&dir, SlotKind::Device, label).await;
                put_back(&state, &session, SlotKind::Device, index, unread).await;
                result?;
                return Err(AppError::new(EngineCode::Internal, "the recovered vault has no id"));
            }
        };
        restored_from_phrase(&state, &session, &id).await;
        Ok(VaultRecovery {
            status: session.vault().status().into(),
            wallets_without_secrets: lost.iter().map(hex::encode).collect(),
        })
    }

    /// Turns on biometric unlock of a passphrase vault on a phone
    /// (docs/design/MOBILE-UNLOCK.md): enrols slot B with a
    /// `changeCredential` grant (the passphrase issues it) and keeps the
    /// slot B key in the secure store, released only by a strong biometric
    /// and invalidated by a new enrollment (one system prompt). The key never
    /// reaches the renderer. Re-enrolling replaces it; a refused prompt
    /// leaves biometric unlock off.
    #[facade(
        "NetworkSession::vault_op",
        "Vault::enroll_quick_unlock",
        "Vault::remove_quick_unlock"
    )]
    fn enroll_biometric_unlock(state, grant_id: String, prompt: DevicePrompt) -> DeviceUnlockStatus {
        let session = state.session().await?;
        let _changes = state.device.changes().await;
        if device_protected(&state, &session).await {
            return Err(AppError::invalid_argument(
                "a device-protected wallet already unlocks with the device",
            ));
        }
        let availability = state.device.availability().await?;
        if let Some(reason) = availability.reason {
            return Err(DeviceStoreError::Unavailable(reason).into());
        }
        if !availability.biometrics {
            return Err(DeviceStoreError::Unavailable(DeviceUnavailableReason::NoBiometrics).into());
        }
        let dir = session.data_dir().to_owned();
        let vault_id = session
            .vault()
            .vault_id()
            .ok_or_else(|| AppError::from(EngineError::from(dw_vault::VaultError::NoVault)))?;
        let previous = state
            .device
            .slot(&dir, SlotKind::Biometric, Some(vault_id.clone()))
            .await
            .ok()
            .flatten();
        let key = session
            .vault_op(move |v| v.enroll_quick_unlock(&grant_id))
            .await?;
        let secret = DeviceSecret::from_key(key)?;
        let created = state
            .device
            .create(&dir, SlotKind::Biometric, previous, None, &secret, prompt)
            .await;
        drop(secret);
        match created {
            Ok(label) => {
                state
                    .device
                    .commit(&dir, SlotKind::Biometric, label, vault_id)
                    .await;
            }
            Err(e) => {
                biometric_off(&state, &session).await;
                return Err(e);
            }
        }
        device_unlock_status_of(&state, &session).await
    }

    /// Unlocks a passphrase vault with a strong biometric: the system
    /// prompt releases the slot B key, which unlocks under slot B's rules
    /// (`vault.passphrase_stale` once the passphrase is a week old;
    /// `vault.throttled` while a typed attempt would be). A key the OS
    /// invalidated (a new fingerprint or face) or one that no longer opens
    /// slot B turns biometric unlock off.
    #[facade("NetworkSession::vault_op", "Vault::unlock_quick", "Vault::remove_quick_unlock")]
    fn unlock_with_biometrics(state, mixing_only: bool, prompt: DevicePrompt) -> LockStatus {
        let session = state.session().await?;
        if is_pin_wallet(&state, &session).await? {
            let _changes = state.device.changes().await;
            let (passphrase, slot) = pin_biometric_passphrase(&state, &session, prompt).await?;
            let status = unlock_with_secret(&state, &session, passphrase, slot, mixing_only).await?;
            if let Ok(Some(pin)) = pin_slot(&state, &session).await {
                pin_opened(&state, &session, &pin).await;
            }
            return Ok(status);
        }
        let vault = session.vault();
        let slot = state
            .device
            .slot(session.data_dir(), SlotKind::Biometric, vault.vault_id())
            .await?
            .filter(|_| vault.status().quick_unlock_enrolled)
            .ok_or_else(no_biometric_unlock)?;
        let secret = match state.device.read(&slot, prompt).await {
            Ok(secret) => secret,
            Err(e) if e.code_str() == AppCode::DeviceUnlockKeyLost.as_str() => {
                stale_biometric_slot(&state, &session, &slot).await;
                return Err(EngineError::from(dw_vault::VaultError::QuickUnlockUnavailable).into());
            }
            Err(e) => return Err(e),
        };
        let key = Zeroizing::new(secret.bytes().to_vec());
        drop(secret);
        let vault_id = slot.vault_id.clone();
        let scope = if mixing_only {
            UnlockScope::MixingOnly
        } else {
            UnlockScope::Full
        };
        let result = session
            .vault_op(move |v| {
                if v.vault_id().as_ref() != Some(&vault_id) {
                    return Err(dw_vault::VaultError::CredentialRequired);
                }
                v.unlock_quick(&key, scope)
            })
            .await
            .map_err(AppError::from);
        match result {
            Ok(status) => Ok(status.into()),
            Err(e) => {
                if e.code_str() == VaultCode::QuickUnlockUnavailable.as_str() {
                    stale_biometric_slot(&state, &session, &slot).await;
                }
                Err(e)
            }
        }
    }

    /// Turns biometric unlock off: slot B goes from the vault and its key
    /// from the store. No prompt: it only removes a way in.
    #[facade("NetworkSession::vault_op", "Vault::remove_quick_unlock")]
    fn remove_biometric_unlock(state) -> DeviceUnlockStatus {
        let session = state.session().await?;
        let _changes = state.device.changes().await;
        biometric_off(&state, &session).await;
        forget_device(&state, &session, &[SlotKind::PinBiometric]).await;
        device_unlock_status_of(&state, &session).await
    }

    /// Creates a PIN wallet's vault and leaves it unlocked
    /// (docs/design/MOBILE-UNLOCK.md, "App PIN"): a random 256-bit secret is
    /// the vault's passphrase, sealed under `pin` in a device-bound store
    /// entry. No prompt. `app.pin_rejected` for a PIN that is not six or four
    /// digits.
    #[facade("NetworkSession::vault_op", "Vault::create")]
    fn create_vault_with_pin(state, pin: String) -> LockStatus {
        let pin = Zeroizing::new(pin);
        let session = state.session().await?;
        let _changes = state.device.changes().await;
        create_pin_vault(&state, &session, pin).await
    }

    /// Unlocks a PIN wallet: one counted attempt (`app.pin_wrong`,
    /// `app.pin_wait`, `app.pin_destroyed`), then `unlock` (or
    /// `unlockMixingOnly`) with the secret the PIN released.
    #[facade("NetworkSession::vault_op", "Vault::unlock")]
    fn unlock_with_pin(state, pin: String, mixing_only: bool) -> LockStatus {
        let pin = Zeroizing::new(pin);
        let session = state.session().await?;
        let _changes = state.device.changes().await;
        let (passphrase, slot) = pin_passphrase(&state, &session, pin).await?;
        let status = unlock_with_secret(&state, &session, passphrase, slot.clone(), mixing_only).await?;
        pin_opened(&state, &session, &slot).await;
        Ok(status)
    }

    /// Change PIN: the current PIN (counted as any attempt), then the same
    /// secret sealed under `newPin`. The vault does not change. `null`: the
    /// new PIN is in force, but the status could not be read after it.
    #[facade("NetworkSession::vault", "Vault::status")]
    fn change_pin(state, old_pin: String, new_pin: String) -> Option<DeviceUnlockStatus> {
        let old = Zeroizing::new(old_pin);
        let new = Zeroizing::new(new_pin);
        check_new_pin(&new)?;
        let session = state.session().await?;
        let _changes = state.device.changes().await;
        let (secret, slot) = pin_secret(&state, &session, old).await?;
        state.device.reseal_pin(&slot, &secret, &new).await?;
        drop(secret);
        Ok(status_after_change(&state, &session).await)
    }

    /// A new PIN for a wallet whose PIN can no longer open it (the store
    /// invalidated the seal's key, or, on a wallet whose phrase was never
    /// backed up, lost the seal), confirmed with the PIN's biometric item,
    /// which already releases the secret the new PIN seals. The new PIN then
    /// carries every PIN-only grant (the phrase, Wipe, credential changes):
    /// that is sound only because no one holding the biometric alone can
    /// make the seal dead while its biometric item lives (the store keeps the
    /// two keys so; a store change that splits them must be reviewed against
    /// this). Any other PIN wallet is refused (`app.pin_required`: Change PIN
    /// takes the current PIN). The secret goes into a new PIN slot that
    /// replaces the dead one; the vault does not change.
    #[facade("NetworkSession::vault_op", "Vault::check_passphrase_change")]
    fn reset_pin_with_biometric(state, new_pin: String, prompt: DevicePrompt) -> DeviceUnlockStatus {
        let pin = Zeroizing::new(new_pin);
        check_new_pin(&pin)?;
        let session = state.session().await?;
        let _changes = state.device.changes().await;
        settled(&state, &session).await?;
        let slot = pin_slot(&state, &session).await?.ok_or_else(pin_not_protected)?;
        if !state.device.pin_state(&slot, told_pin_cap(&session)).await?.invalidated {
            return Err(pin_required());
        }
        let (secret, _) = pin_biometric_secret(&state, &session, prompt).await?;
        check_opens(&session, secret.passphrase()).await?;
        let dir = session.data_dir().to_owned();
        let vault_id = slot.vault_id.clone();
        let label = state.device.create_pin(&dir, Some(slot), None, &secret, &pin, PinMark::Unmarked).await?;
        drop((pin, secret));
        // The old slot goes: no biometric approval reads it as a destroyed PIN meanwhile.
        let limit = state.device.pin_limit().await;
        state.device.commit(&dir, SlotKind::Pin, label, vault_id).await;
        drop(limit);
        device_unlock_status_of(&state, &session).await
    }

    /// A new PIN for an open wallet whose key the phone lost, PIN or device
    /// lock, with no biometric left that opens it: after the next lock nothing
    /// would. Only while a phrase in the vault was never backed up and wrong
    /// PINs did not destroy the PIN (`newPinDue` in the status); otherwise
    /// `app.restore_needed`, or `app.pin_required` while the wallet still
    /// opens. The phone's own lock is asked first where it has one (one system
    /// prompt). The vault's passphrase becomes a new secret sealed under
    /// `newPin`, as `passphraseToPin` does, revoking every lease.
    #[facade(
        "NetworkSession::change_lost_passphrase",
        "Vault::check_lost_passphrase_change",
        "Vault::apply_passphrase_change"
    )]
    fn replace_lost_pin(state, new_pin: String, prompt: DevicePrompt) -> Option<DeviceUnlockStatus> {
        let pin = Zeroizing::new(new_pin);
        check_new_pin(&pin)?;
        let session = state.session().await?;
        let _changes = state.device.changes().await;
        // A vault write that failed, an earlier try of this or a restore, is what this one makes
        // good: it writes the open vault whole.
        match settled(&state, &session).await {
            Err(e) if e.code_str() != AppCode::NewPinUnsaved.as_str() => return Err(e),
            _ => {}
        }
        let limit = state.device.pin_limit().await;
        require_new_pin_due(&state, &session, &limit).await?;
        drop(limit);
        state.device.confirm_owner(prompt).await?;
        // The prompt may have been up for long: what allows the new PIN is read again, and holds
        // until it is in force.
        let turn = state.device.pin_turn().await;
        require_new_pin_due(&state, &session, turn.limit()).await?;
        let dir = session.data_dir().to_owned();
        let vault_id = session.vault().vault_id().ok_or_else(|| AppError::from(EngineError::from(dw_vault::VaultError::NoVault)))?;
        let old = state.device.pin_slots_to_replace(&dir, &vault_id).await?;
        let index = state.device.index_bytes(&dir, SlotKind::Pin).await?;
        let secret = DeviceSecret::generate()?;
        let was_pin = was_pin_wallet(&state, &session).await;
        // Until the new slot is in force, or the old one named again.
        let _replacing = state.device.replacing_pin();
        let restore = async |state: &AppState| {
            if let Some(bytes) = index {
                state.device.restore_index(&dir, SlotKind::Pin, bytes).await;
            }
            // With nothing in the index, nothing would say that a new PIN is due: it was, a moment ago.
            if matches!(pin_slot(state, &session).await, Ok(None))
                && !matches!(way_back_in(state, &session).await, Ok(WayBackIn::NewPin))
            {
                state.device.keep_way(&session, KeptWay::NewPin { pin: was_pin });
            }
        };
        let label = match state.device.create_pin_in(&turn, &dir, &secret, &pin).await {
            Ok(label) => label,
            Err(e) => {
                restore(&state).await;
                return Err(pin_entry_unsaved(e));
            }
        };
        // Read back before the vault goes by it: nothing else will open this vault.
        if let Err(e) = state.device.reads_back(&turn, &label, &pin, &secret).await {
            state.device.abandon(&dir, SlotKind::Pin, label).await;
            restore(&state).await;
            return Err(pin_entry_unsaved(e));
        }
        drop(pin);
        if let Err(e) = session.change_lost_passphrase(secret.passphrase()).await {
            let e = AppError::from(e);
            if may_have_written(&e) {
                tracing::warn!(error = %e, "the passphrase change failed; its PIN slot stays pending and a new PIN due");
                state.device.hold_unproven(label, old);
                state.device.await_new_pin(&session, was_pin);
                state.device.hold_unsettled(&session);
                return Err(new_pin_unsaved());
            }
            state.device.abandon(&dir, SlotKind::Pin, label).await;
            restore(&state).await;
            return Err(e);
        }
        drop(secret);
        state.device.release_unsettled();
        state.device.release_new_pin();
        state.device.commit(&dir, SlotKind::Pin, label, vault_id).await;
        for old in &old {
            state.device.drop_slot(old).await;
        }
        if let Err(e) = crate::phrase_backup::save_unsaved(&dir, turn.limit()) {
            tracing::warn!(error = %e, "a phrase backup is still not saved");
        }
        forget_device(&state, &session, &[SlotKind::PinBiometric, SlotKind::Device, SlotKind::Biometric]).await;
        drop(turn);
        Ok(status_after_change(&state, &session).await)
    }

    /// "Use a passphrase" on a PIN wallet: the PIN (counted), then the
    /// vault's passphrase changes from the secret to `newPassphrase` (as
    /// `changePassphrase` does, revoking every lease), and the PIN and
    /// biometric items go.
    #[facade(
        "NetworkSession::change_passphrase",
        "Vault::check_passphrase_change",
        "Vault::apply_passphrase_change"
    )]
    fn pin_to_passphrase(state, pin: String, new_passphrase: String) -> LockStatus {
        let pin = Zeroizing::new(pin);
        let new = self::new_passphrase(new_passphrase)?;
        let session = state.session().await?;
        let _changes = state.device.changes().await;
        settled(&state, &session).await?;
        state.device.require_recovery_finished(&session, SlotKind::Pin).await?;
        let (old, slot) = pin_passphrase(&state, &session, pin).await?;
        let dir = session.data_dir().to_owned();
        // A "Set a PIN" that never committed: its secret is shown to open the vault before its
        // mark loses the device origin, so no mark is ever cleared over a refused secret.
        let mark = state.device.pin_mark(&dir, &slot).await?;
        if mark == PinMark::FromDevice
            && let Err(e) = check_opens(&session, old.clone()).await
        {
            return Err(stale_device_slot(&state, &session, &slot, e).await);
        }
        // A PIN wallet keeps no device slot: one left by a "Set a PIN" that never committed holds
        // the secret about to stop opening the vault, so it goes while the PIN still opens it, and
        // before the mark is made plain: the device origin only kept a fallback to that slot away.
        state.device.forget(&dir, SlotKind::Device).await?;
        state.device.mark_superseding(&dir, SlotKind::Pin, &slot, true).await?;
        let mut status = match session.change_passphrase(old, new).await {
            Ok(status) => status,
            Err(e) => {
                let e = change_error(e);
                if change_unclear(&e) {
                    state.device.await_new_pin(&session, true);
                    state.device.hold_unsettled(&session);
                    return Err(e);
                }
                // Refused without a write: the PIN's secret still opens the vault, so this
                // change's mark goes, and so does one a "Set a PIN" left.
                if mark != PinMark::Superseding
                    && let Err(u) = state.device.mark_superseding(&dir, SlotKind::Pin, &slot, false).await
                {
                    tracing::warn!(error = %u, "the PIN slot stays marked");
                    return Err(e);
                }
                return Err(stale_device_slot(&state, &session, &slot, e).await);
            }
        };
        forget_device(&state, &session, &[SlotKind::Pin, SlotKind::PinBiometric, SlotKind::Device]).await;
        // The run the change started may have read the slot before it went.
        session.back_up_after_credential_change();
        if status.quick_unlock_enrolled {
            biometric_off(&state, &session).await;
            status = session.vault().status();
        }
        Ok(status.into())
    }

    /// "Set a PIN" on a passphrase wallet: the typed passphrase changes to a
    /// new secret sealed under `newPin` (revoking every lease). The PIN slot
    /// is written first, marked, so an interrupted change leaves the wallet
    /// a passphrase wallet; biometric unlock (slot B) goes with the
    /// passphrase.
    #[facade(
        "NetworkSession::change_to_device_secret",
        "Vault::check_passphrase_change",
        "Vault::apply_passphrase_change"
    )]
    fn passphrase_to_pin(state, passphrase: String, new_pin: String) -> LockStatus {
        let old = Zeroizing::new(passphrase.into_bytes());
        let pin = Zeroizing::new(new_pin);
        check_new_pin(&pin)?;
        let session = state.session().await?;
        let _changes = state.device.changes().await;
        settled(&state, &session).await?;
        refuse_typed(&state, &session).await?;
        let vault_id = session
            .vault()
            .vault_id()
            .filter(|_| session.vault().status().encrypted)
            .ok_or_else(|| AppError::from(EngineError::from(dw_vault::VaultError::NotEncrypted)))?;
        check_opens(&session, old.clone()).await?;
        let dir = session.data_dir().to_owned();
        let secret = DeviceSecret::generate()?;
        let label = state.device.create_pin(&dir, None, None, &secret, &pin, PinMark::Superseding).await?;
        drop(pin);
        let status = match session.change_to_device_secret(old, secret.passphrase()).await {
            Ok(status) => status,
            Err(e) => {
                let e = change_error(e);
                if change_unclear(&e) {
                    tracing::warn!(error = %e, "the passphrase change failed; its PIN slot stays pending");
                    state.device.hold_untried(label);
                    state.device.hold_unsettled(&session);
                } else {
                    state.device.abandon(&dir, SlotKind::Pin, label).await;
                    // A backup that met the slot was dropped.
                    session.back_up_after_credential_change();
                }
                return Err(e);
            }
        };
        drop(secret);
        if status.quick_unlock_enrolled {
            biometric_off(&state, &session).await;
        }
        state.device.commit(&dir, SlotKind::Pin, label, vault_id).await;
        forget_device(&state, &session, &[SlotKind::Device, SlotKind::Biometric]).await;
        Ok(session.vault().status().into())
    }

    /// "Set a PIN" on a device-protected wallet: the system prompt releases
    /// its secret, which is then sealed under `newPin`; the device slot
    /// goes. The vault does not change. The PIN slot is written marked, so
    /// one stopped before its seal leaves a device-protected wallet; a commit
    /// that fails keeps the device slot until an unlock with the PIN's secret
    /// clears the mark. Once the seal is written the PIN is in force: `null`
    /// when the status could not be read after it, as `changePin`.
    #[facade("NetworkSession::vault_op", "Vault::check_passphrase_change")]
    fn device_to_pin(state, new_pin: String, prompt: DevicePrompt) -> Option<DeviceUnlockStatus> {
        let pin = Zeroizing::new(new_pin);
        check_new_pin(&pin)?;
        let session = state.session().await?;
        let _changes = state.device.changes().await;
        settled(&state, &session).await?;
        if is_pin_wallet(&state, &session).await? {
            return Err(pin_required());
        }
        let slot = device_slot(&state, &session).await?.ok_or_else(not_protected)?;
        let secret = state.device.read(&slot, prompt).await?;
        if let Err(e) = check_opens(&session, secret.passphrase()).await {
            return Err(stale_device_slot(&state, &session, &slot, e).await);
        }
        let dir = session.data_dir().to_owned();
        let label = state.device.create_pin(&dir, None, None, &secret, &pin, PinMark::FromDevice).await?;
        drop((pin, secret));
        if state.device.commit(&dir, SlotKind::Pin, label, slot.vault_id.clone()).await {
            forget_device(&state, &session, &[SlotKind::Device]).await;
        }
        Ok(status_after_change(&state, &session).await)
    }

    /// Forgot PIN / lost PIN, onto a new PIN wallet: `recoverWithMnemonic`
    /// whose new vault's passphrase is a new secret sealed under `pin`. The
    /// replaced vault's slots go once the new vault exists.
    #[facade("NetworkSession::recover_vault", "Vault::recover_with_mnemonic")]
    fn recover_with_pin(state, wallet_id: String, mnemonic: String, bip39_passphrase: String, pin: String) -> VaultRecovery {
        let mnemonic = Zeroizing::new(mnemonic.into_bytes());
        let bip39_passphrase = Zeroizing::new(bip39_passphrase.into_bytes());
        let pin = Zeroizing::new(pin);
        check_new_pin(&pin)?;
        let id = parse_wallet_id(&wallet_id)?;
        let session = state.session().await?;
        session.wallet_info(&id)?;
        let _changes = state.device.changes().await;
        settled_for_restore(&state, &session).await?;
        let dir = session.data_dir().to_owned();
        let index = state.device.index_bytes(&dir, SlotKind::Pin).await?;
        let (previous, unread) = match pin_slot(&state, &session).await {
            Ok(previous) => (previous, false),
            Err(e) if e.code_str() == AppCode::DeviceUnlockKeyLost.as_str() => (None, true),
            Err(e) => return Err(e),
        };
        let before = session.vault().vault_id();
        let limit = state.device.pin_limit().await;
        keep_missing_mark(&session, &limit)?;
        drop(limit);
        let secret = DeviceSecret::generate()?;
        let label = match state
            .device
            .create_pin(&dir, previous, before.as_deref(), &secret, &pin, PinMark::Unmarked)
            .await
        {
            Ok(label) => label,
            Err(e) => {
                put_back(&state, &session, SlotKind::Pin, index, unread).await;
                return Err(e);
            }
        };
        drop(pin);
        let recovered = session
            .recover_vault(id.0, mnemonic, bip39_passphrase, secret.passphrase())
            .await
            .map_err(AppError::from);
        drop(secret);
        let lost = match (recovered, session.vault().vault_id()) {
            (result, Some(vault_id)) if before.as_ref() != Some(&vault_id) => {
                state.device.commit(&dir, SlotKind::Pin, label, vault_id).await;
                forget_device(&state, &session, &[SlotKind::Device, SlotKind::Biometric, SlotKind::PinBiometric]).await;
                forget_set_aside(&state, &session).await;
                result?
            }
            (Err(e), _) if may_have_written(&e) => {
                tracing::warn!(error = %e, "the recovery's vault write failed; its PIN slot stays pending");
                state.device.hold_unsettled(&session);
                return Err(e);
            }
            (result, _) => {
                state.device.abandon(&dir, SlotKind::Pin, label).await;
                put_back(&state, &session, SlotKind::Pin, index, unread).await;
                result?;
                return Err(AppError::new(EngineCode::Internal, "the recovered vault has no id"));
            }
        };
        restored_from_phrase(&state, &session, &id).await;
        Ok(VaultRecovery {
            status: session.vault().status().into(),
            wallets_without_secrets: lost.iter().map(hex::encode).collect(),
        })
    }

    /// Start over: the phone lost a PIN wallet's key and no phrase in the
    /// vault is backed up (`startOverDue` in the status). The vault gives way
    /// to an empty one under a new secret sealed under `pin`, and the old file
    /// is kept aside; every wallet is listed in the result and watch-only
    /// until its file, keys or phrase is imported. `app.pin_required` while
    /// the wallet still opens, `app.restore_needed` wherever it can't be told
    /// that the phone lost the key. The phone's own lock is asked first (one
    /// system prompt); without one it is `app.device_unlock_unavailable`. The
    /// vault file changes only when the new one is in place.
    #[facade("NetworkSession::start_over", "Vault::start_over")]
    fn start_over_with_pin(state, pin: String, prompt: DevicePrompt) -> VaultRecovery {
        let pin = Zeroizing::new(pin);
        check_new_pin(&pin)?;
        let session = state.session().await?;
        let _changes = state.device.changes().await;
        settled(&state, &session).await?;
        let limit = state.device.pin_limit().await;
        start_over_allowed(&state, &session).await?;
        drop(limit);
        state.device.require_phone_lock().await?;
        state.device.confirm_owner(prompt).await?;
        // The prompt may have been up for long: all of it is read again, and holds to the end.
        let turn = state.device.pin_turn().await;
        start_over_allowed(&state, &session).await?;
        state.device.require_phone_lock().await?;
        let dir = session.data_dir().to_owned();
        let before = session.vault().vault_id();
        let previous = pin_slot(&state, &session).await?;
        // The lost PIN's, and one an earlier start over or restore that stopped left pending.
        let old = match &before {
            Some(vault_id) => state.device.pin_slots_to_replace(&dir, vault_id).await?,
            None => Vec::new(),
        };
        // As for a new vault: a wallet added to it is pending until its check.
        crate::phrase_backup::mark_migrated(&dir, turn.limit()).map_err(EngineError::Storage)?;
        let secret = DeviceSecret::generate()?;
        let label = state.device.create_pin_replacing(&turn, &dir, previous, before.as_deref(), &secret, &pin).await?;
        // Read back before the vault goes by it: nothing else will open the new one.
        if let Err(e) = state.device.reads_back(&turn, &label, &pin, &secret).await {
            state.device.abandon(&dir, SlotKind::Pin, label).await;
            return Err(e);
        }
        drop(pin);
        let replaced = session.start_over(secret.passphrase()).await.map_err(AppError::from);
        drop(secret);
        let wallets = match (replaced, session.vault().vault_id()) {
            (result, Some(vault_id)) if before.as_ref() != Some(&vault_id) => {
                if state.device.commit(&dir, SlotKind::Pin, label, vault_id).await {
                    for old in &old {
                        state.device.drop_slot(old).await;
                    }
                }
                forget_device(&state, &session, &[SlotKind::Device, SlotKind::Biometric, SlotKind::PinBiometric]).await;
                forget_set_aside(&state, &session).await;
                result?
            }
            (Err(e), _) if may_have_written(&e) => {
                tracing::warn!(error = %e, "the start over's vault write failed; its PIN slot stays pending");
                state.device.hold_unsettled(&session);
                return Err(e);
            }
            (result, _) => {
                state.device.abandon(&dir, SlotKind::Pin, label).await;
                result?;
                return Err(AppError::new(EngineCode::Internal, "the new vault has no id"));
            }
        };
        Ok(VaultRecovery {
            status: session.vault().status().into(),
            wallets_without_secrets: wallets.iter().map(hex::encode).collect(),
        })
    }

    /// A PIN wallet's biometric item on or off. Both take the PIN (counted);
    /// on then shows the system biometric prompt and keeps the wallet's
    /// secret behind a strong biometric only, invalidated by a new
    /// enrollment.
    #[facade("NetworkSession::vault", "Vault::status")]
    fn set_pin_biometric(state, pin: String, on: bool, prompt: DevicePrompt) -> DeviceUnlockStatus {
        let pin = Zeroizing::new(pin);
        let session = state.session().await?;
        let _changes = state.device.changes().await;
        let (secret, slot) = pin_secret(&state, &session, pin).await?;
        let dir = session.data_dir().to_owned();
        if on {
            let availability = state.device.availability().await?;
            if !availability.biometrics {
                return Err(AppError::app(AppCode::PinBiometricUnavailable, "no strong biometric is enrolled"));
            }
            let previous = state
                .device
                .slot(&dir, SlotKind::PinBiometric, Some(slot.vault_id.clone()))
                .await
                .ok()
                .flatten();
            let label = state
                .device
                .create(&dir, SlotKind::PinBiometric, previous, None, &secret, prompt)
                .await?;
            state.device.commit(&dir, SlotKind::PinBiometric, label, slot.vault_id.clone()).await;
        } else {
            forget_device(&state, &session, &[SlotKind::PinBiometric]).await;
        }
        drop(secret);
        device_unlock_status_of(&state, &session).await
    }

    /// A fresh BIP39 phrase of 12, 15, 18, 21 or 24 words. Nothing is
    /// stored: the UI shows it, checks the user wrote it down (QT-103,
    /// IOS-004) and passes it to `importWallet`. `restore_only` while the
    /// open network's RESTORED mark is set: a new wallet waits for it to
    /// clear.
    #[facade("dw_vault::mnemonic::generate")]
    fn generate_mnemonic(state, word_count: u8, language: MnemonicLanguageName) -> String {
        if let Ok(session) = state.session().await {
            dw_engine::store_upgrade::refuse_while_restored(session.data_dir())?;
        }
        let phrase = generated_phrase(word_count, language.into())?;
        crate::phrase_backup::note_generated(&phrase);
        Ok(phrase)
    }

    /// Validates a typed or pasted phrase without importing it.
    #[facade("dw_vault::mnemonic::check")]
    fn check_mnemonic(state, phrase: String) -> MnemonicCheck {
        let phrase = Zeroizing::new(phrase.into_bytes());
        Ok(dw_vault::mnemonic::check(&phrase).into())
    }
}

/// The auto-lock: the vault locks first, then what follows a lock. A phone's
/// shell locks through `shell::vault_lock` instead.
pub(crate) async fn auto_lock_now(state: &crate::state::AppState) -> Result<LockOutcome, AppError> {
    let result: Result<LockOutcome, AppError> =
        async { Ok(state.session().await?.auto_lock_vault().await?.into()) }.await;
    after_lock(state).await;
    result
}

/// What follows a lock: WalletConnect's relay and the gift-card sign-ins
/// end. A lock's own events clear WalletConnect's keys as well.
pub(crate) async fn after_lock(state: &crate::state::AppState) {
    state.walletconnect.on_vault_locked().await;
    state.gift_cards.cancel_all_bitrefill_sign_ins().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A change that stopped somewhere may be in force: the user is told to keep both, as after an unclear write.
    #[test]
    fn a_change_that_stopped_counts_as_unclear() {
        let code = |e: EngineError| change_error(e).code_str().to_owned();
        let stopped = EngineError::Internal("engine task panicked".into());
        assert_eq!(code(stopped), VaultCode::ChangeUnclear.as_str());
        let unchanged = EngineError::from(dw_vault::VaultError::Storage("no space".into()));
        assert_eq!(code(unchanged), EngineCode::Storage.as_str());
    }

    const ABANDON_12: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";

    #[test]
    fn a_pin_wallets_biometric_never_grants_what_needs_a_credential() {
        for purpose in [
            GrantPurpose::RevealSecret,
            GrantPurpose::Wipe,
            GrantPurpose::ChangeCredential,
            GrantPurpose::Governance,
            GrantPurpose::MasternodeOp { max_duffs: 0 },
            GrantPurpose::AppConnect { max_credits: 1, request: [1; 20], plan: [2; 32] },
            GrantPurpose::AppDisconnect {
                max_credits: 1,
                identity: [3; 32],
                request: [4; 20],
                revision: 1,
                confirmed_legacy_keys: false,
                prior_conflict: None,
            },
            GrantPurpose::AppSign {
                identity: [5; 32],
                transition_hash: [6; 32],
                key_id: 2,
            },
        ] {
            assert!(pin_only(&purpose), "{purpose:?}");
        }
        for purpose in [
            GrantPurpose::Spend { max_duffs: 1 },
            GrantPurpose::PlatformOp { max_duffs: 1, max_credits: 1 },
            GrantPurpose::SignMessage,
        ] {
            assert!(!pin_only(&purpose), "{purpose:?}");
        }
    }

    #[test]
    fn ask_every_payment_covers_an_evonode_credit_withdrawal() {
        let withdraw = GrantPurpose::MasternodeWithdraw {
            pro_tx_hash: [7; 32],
            max_credits: 1,
            destination: None,
        };
        assert!(pays(&[withdraw]));
        assert!(pays(&[GrantPurpose::ShieldPayment {
            max_duffs: 123,
            plan: [7; 32],
        }]));
        assert!(pays(&[GrantPurpose::SignMessage, withdraw]));
        assert!(!pays(&[GrantPurpose::SignMessage, GrantPurpose::IdentityScan]));
    }

    #[test]
    fn grant_purposes_round_trip_with_credits_as_strings() {
        let platform = GrantPurposeSpec::PlatformOp {
            max_duffs: 5,
            max_credits: 123_456_789_012_345_678,
            to: None,
        };
        let json = serde_json::to_value(&platform).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "kind": "platformOp",
                "maxDuffs": 5,
                "maxCredits": "123456789012345678"
            })
        );
        let back: GrantPurposeSpec = serde_json::from_value(json).unwrap();
        assert_eq!(back, platform);
        assert_eq!(
            serde_json::to_value(GrantPurposeSpec::IdentityScan).unwrap(),
            serde_json::json!({ "kind": "identityScan" })
        );
        let all = [
            GrantPurposeSpec::Spend { max_duffs: 7 },
            GrantPurposeSpec::RevealSecret,
            GrantPurposeSpec::SignMessage,
            GrantPurposeSpec::ChangeCredential,
            GrantPurposeSpec::Wipe,
            platform,
            GrantPurposeSpec::ShieldPayment {
                max_duffs: 123,
                plan: [7; 32],
            },
            GrantPurposeSpec::IdentityScan,
        ];
        for p in all {
            assert_eq!(GrantPurposeSpec::try_from(GrantPurpose::from(p.clone())), Ok(p));
        }
    }

    /// The vault's purpose of a payment has its id and not its target: it is
    /// no `spend`, whose grant would be bound to no payment.
    #[test]
    fn a_payments_purpose_never_becomes_an_unbound_spend() {
        let payment = GrantPurpose::Payment { max_duffs: 7, payment: [9; 32] };
        assert_eq!(GrantPurposeSpec::try_from(payment), Err(UnnamedPayment));
        let asked = GrantPurposeSpec::Payment {
            max_duffs: 7,
            to: PaymentTarget::Draft { draft: 3, received_duffs: 6 },
        };
        let issued = dw_vault::AuthGrant {
            id: "g1".into(),
            purpose: payment,
            wallet: Some([0xab; 32]),
            expires_at: 99,
            single_use: true,
        };
        assert_eq!(AuthGrant::of(issued, asked.clone()).purpose, asked);
    }

    fn owned(c: CredentialSpec) -> OwnedCredential {
        match CredentialInput::from(c) {
            CredentialInput::Owned(c) => c,
            CredentialInput::Device(_) | CredentialInput::Pin { .. } | CredentialInput::Biometric(_) => {
                panic!("a device, PIN or biometric credential")
            }
        }
    }

    #[test]
    fn a_pin_credential_parses_and_never_prints() {
        let c: CredentialSpec = serde_json::from_str(r#"{"kind":"pin","pin":"123456"}"#).unwrap();
        assert!(!format!("{c:?}").contains("123456"));
        assert!(matches!(CredentialInput::from(c), CredentialInput::Pin { pin, for_passphrase: false } if pin.as_str() == "123456"));
    }

    #[test]
    fn credentials_parse_and_never_print() {
        let c: CredentialSpec =
            serde_json::from_str(r#"{"kind":"passphrase","passphrase":"hunter2"}"#).unwrap();
        assert!(!format!("{c:?}").contains("hunter2"));
        assert!(matches!(
            owned(c).as_credential(),
            Credential::Passphrase(p) if p == b"hunter2"
        ));
        let c: CredentialSpec = serde_json::from_str(r#"{"kind":"quickUnlock"}"#).unwrap();
        assert!(matches!(
            owned(c).as_credential(),
            Credential::Device
        ));
        let c: CredentialSpec = serde_json::from_str(r#"{"kind":"unencrypted"}"#).unwrap();
        assert!(matches!(
            owned(c).as_credential(),
            Credential::None
        ));
        let c: CredentialSpec = serde_json::from_str(
            r#"{"kind":"device","prompt":{"title":"Unlock","subtitle":null,"cancel":"Cancel"}}"#,
        )
        .unwrap();
        assert!(matches!(CredentialInput::from(c), CredentialInput::Device(p) if p.title == "Unlock"));
        assert!(serde_json::from_str::<CredentialSpec>(r#"{"kind":"bogus"}"#).is_err());
    }

    #[test]
    fn a_grant_maps_every_field() {
        let wallet = dw_engine::WalletId([0xab; 32]);
        let issued = dw_vault::AuthGrant {
            id: "g1".into(),
            purpose: GrantPurpose::Wipe,
            wallet: Some(wallet.0),
            expires_at: 99,
            single_use: true,
        };
        let grant = AuthGrant::of(issued, GrantPurposeSpec::Wipe);
        assert_eq!(grant.wallet_id.as_deref(), Some("ab".repeat(32).as_str()));
        assert_eq!(grant.purpose, GrantPurposeSpec::Wipe);
        assert_eq!((grant.expires_at, grant.single_use), (99, true));
    }

    #[test]
    fn mnemonics_are_generated_checked_and_refused() {
        let phrase = generated_phrase(24, Language::English).unwrap();
        let check = MnemonicCheck::from(dw_vault::mnemonic::check(phrase.as_bytes()));
        assert_eq!(check.word_count, 24);
        assert_eq!(check.language, Some(MnemonicLanguageName::English));
        assert_eq!(check.checksum, MnemonicChecksumName::Valid);

        let err = generated_phrase(13, Language::English).unwrap_err();
        assert_eq!(err.code_str(), "invalid_argument");

        let bad = ABANDON_12.replace("about", "zzz");
        let check = MnemonicCheck::from(dw_vault::mnemonic::check(bad.as_bytes()));
        assert_eq!(check.unknown_word_indices, vec![11]);
        assert_eq!(check.checksum, MnemonicChecksumName::Invalid);
        assert_eq!(
            serde_json::to_value(&check).unwrap()["checksum"],
            serde_json::json!("invalid")
        );

        assert_eq!(
            mnemonic_error(MnemonicError::Invalid("x".into())).code_str(),
            "invalid_mnemonic"
        );
        assert_eq!(
            mnemonic_error(MnemonicError::Entropy("x".into())).code_str(),
            "internal"
        );
    }

    #[test]
    fn a_revealed_phrase_is_text_or_an_error() {
        let ok = RevealedMnemonic::from_vault(dw_vault::RevealedMnemonic {
            phrase: Zeroizing::new(ABANDON_12.as_bytes().to_vec()),
            bip39_passphrase: Zeroizing::new(Vec::new()),
        }, tempfile::tempdir().unwrap().path(), "w")
        .unwrap();
        assert_eq!(ok.phrase, ABANDON_12);
        assert!(ok.bip39_passphrase.is_empty());
        assert_eq!(ok.check.positions.len(), 4);
        assert_eq!(format!("{ok:?}"), "RevealedMnemonic(<redacted>)");

        let err = RevealedMnemonic::from_vault(dw_vault::RevealedMnemonic {
            phrase: Zeroizing::new(ABANDON_12.as_bytes().to_vec()),
            bip39_passphrase: Zeroizing::new(vec![0xff, 0xfe]),
        }, tempfile::tempdir().unwrap().path(), "w")
        .unwrap_err();
        assert_eq!(err.code_str(), "internal");
    }
}
