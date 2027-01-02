//! The one error every command rejects with (E0-13 D-row "errors").
//!
//! `AppError { code, message, data }`:
//!
//! - `code` is a stable string the UI picks its copy by. In TypeScript it is
//!   a union of string literals ([`ErrorCode`]), so a `switch` over it is
//!   checked and a misspelt code does not compile. The strings are the
//!   engine's contract codes (m1–m4: `wallet_not_found`, `vault.locked`,
//!   `send.dust_amount`, `platform.grant_exceeded`, …) plus `app.*` for the
//!   binding's own refusals.
//! - `message` is diagnostic text for logs, never shown as copy.
//! - `data` carries the fields some codes have ([`ErrorData`]).
//!
//! Each engine error type maps here through one `From` with an exhaustive
//! `match`, so a new engine variant fails to compile until it has a code.

mod engine;
mod governance;
mod masternodes;
mod nested;
mod platform;
mod rates;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::dto::governance::{GovernanceSyncPhaseName, ProposalFieldName};
use crate::dto::platform::{
    BudgetPurposeName, DashPayProfile, DispatchStateName, EligibilityName, KeyPurposeName,
    ProfileFieldName, RevokeCauseName, UsernameRuleName,
};

pub use engine::{EngineCode, VaultCode};
pub use governance::GovernanceCode;
pub use masternodes::MasternodesCode;
pub use nested::{
    BackupCode, CoinJoinCode, CompatCode, ConsoleCode, LabelsCode, MasternodeCode, PsbtCode,
    SendCode, SignerCode, UriCode,
};
pub use platform::{
    AvatarCode, ConnectCode, ConnectFailureName, ConnectNetworkName, ContactCode, CreditsCode,
    IdentityCode, InvitationCode, NameCode, PlatformCode, ProfileCode, RegistrationCode,
    ShieldedCode, SignCode,
};
pub use rates::RatesCode;

/// Error returned by every command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, thiserror::Error)]
#[serde(rename_all = "camelCase")]
#[error("{}: {message}", code.as_str())]
pub struct AppError {
    pub code: ErrorCode,
    /// Diagnostic detail for logs; the UI's copy comes from `code`.
    pub message: String,
    pub data: Option<ErrorData>,
}

/// Every code a command can reject with, by domain. Serialised as the bare
/// code string.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(untagged)]
pub enum ErrorCode {
    App(AppCode),
    Engine(EngineCode),
    Vault(VaultCode),
    Signer(SignerCode),
    Send(SendCode),
    Labels(LabelsCode),
    Compat(CompatCode),
    Backup(BackupCode),
    Psbt(PsbtCode),
    CoinJoin(CoinJoinCode),
    Masternode(MasternodeCode),
    Uri(UriCode),
    Console(ConsoleCode),
    Platform(PlatformCode),
    Identity(IdentityCode),
    Profile(ProfileCode),
    Registration(RegistrationCode),
    Name(NameCode),
    Contact(ContactCode),
    Invitation(InvitationCode),
    Connect(ConnectCode),
    Sign(SignCode),
    Avatar(AvatarCode),
    Credits(CreditsCode),
    Shielded(ShieldedCode),
    Governance(GovernanceCode),
    Masternodes(MasternodesCode),
    Rates(RatesCode),
}

/// Declares a code enum: each variant serialises as its string, and
/// `as_str` returns it.
macro_rules! codes {
    ($(#[$meta:meta])* $name:ident { $($(#[doc = $doc:literal])* $variant:ident = $code:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, ts_rs::TS)]
        pub enum $name {
            $($(#[doc = $doc])* #[serde(rename = $code)] $variant),+
        }

        impl $name {
            pub const ALL: &[$name] = &[$($name::$variant),+];

            pub fn as_str(self) -> &'static str {
                match self {
                    $($name::$variant => $code),+
                }
            }
        }
    };
}
pub(crate) use codes;

codes! {
    /// The binding's own refusals (`app.*`).
    AppCode {
        /// A self-test command in a normal launch.
        NotSelftest = "app.not_selftest",
        /// A developer-only command in a release build.
        NotDeveloperBuild = "app.not_developer_build",
        /// The self-test report could not be written.
        Selftest = "app.selftest",
        /// The self-test's passphrase file cannot be read, or is not the
        /// user's alone (on Unix: a regular file the user owns, mode 0600 or
        /// stricter, its final component not a symlink).
        SelftestPassphraseFile = "app.selftest_passphrase_file",
        /// The data root cannot be found (the platform's app-data directory
        /// is unknown), created or locked.
        DataDir = "app.data_dir",
        /// Another process holds the data root's instance lock: the wallet
        /// is not opened twice (U-01 D2).
        AlreadyRunning = "app.already_running",
        /// A handle id that is not (or no longer) open.
        UnknownHandle = "app.unknown_handle",
        /// More than `SendHandles::MAX` handles of a kind are open.
        TooManyHandles = "app.too_many_handles",
        /// The window's content protection change could not run (no main
        /// window, the event loop is gone; `shell_sync`, U-02 D27): the
        /// renderer keeps secrets hidden.
        ScreenProtection = "app.screen_protection",
        /// No file dialog could be shown, or the chosen path is not UTF-8
        /// (U-05 D2).
        FileDialog = "app.file_dialog",
        /// The chosen file is at or above its purpose's limit (a PSBT: 100 MiB).
        FileTooLarge = "app.file_too_large",
        /// The chosen file could not be read, or is not a regular file.
        FileRead = "app.file_read",
        /// The file could not be written where the user chose.
        FileWrite = "app.file_write",
        /// Not a PNG, JPEG or BMP image the QR decoder reads, or too large
        /// (DP2-08 D9).
        ImageUnreadable = "app.image_unreadable",
        /// The image holds no QR code that decodes.
        NoQrCode = "app.no_qr_code",
        /// This OS or desktop session offers no screen-region picker (macOS;
        /// Linux without the desktop portal; DP2-08 D10).
        ScreenCaptureUnavailable = "app.screen_capture_unavailable",
        /// The screen capture failed.
        ScreenCapture = "app.screen_capture",
        /// This device has no such native call (`api::device`; every call
        /// on the desktop).
        DeviceUnsupported = "app.device_unsupported",
        /// The OS refused or failed a native call (`api::device`).
        Device = "app.device",
        /// `switch_network` refused: closing the network would cut what
        /// runs on it ([`ErrorData::NetworkBusy`] names it). Nothing changed.
        NetworkBusy = "app.network_busy",
        /// `switch_network` could not open the chosen network
        /// ([`ErrorData::NetworkSwitch`]): the window is back on the
        /// network it left, or, when that reopen failed too, on none (the
        /// splash's Retry opens it). The choice was not saved.
        NetworkSwitchFailed = "app.network_switch_failed",
        /// The system browser could not be opened for an Insight transaction
        /// (`open_tx_in_explorer`).
        ExplorerOpen = "app.explorer_open",
        /// The system browser could not be opened (`open_releases_page`).
        BrowserOpen = "app.browser_open",
        /// An App Connect approval or resend added the keys and sent the
        /// response, but the WalletConnect request had expired first: the
        /// app was told so, and may still read the keys from Platform.
        ConnectExpiredGranted = "app.connect_expired_granted",
        /// No automatic backup has made the backup folder yet
        /// (`open_backup_directory`).
        BackupFolderMissing = "app.backup_folder_missing",
        /// The backup folder exists but no file manager opened it
        /// (`open_backup_directory`).
        FolderOpen = "app.folder_open",
        /// This copy cannot update itself (`UpdateAvailability`: a build
        /// without the updater key, a Flatpak, a package-manager install).
        UpdatesUnavailable = "app.updates_unavailable",
        /// The update feed could not be reached or read, or did not answer
        /// within 30 s.
        UpdateCheck = "app.update_check",
        /// The Latest release publishes no update feed (`stable-update.json`
        /// on the stable track, `latest.json` on the candidate track), or the
        /// signed manifest has expired or has nothing for this copy.
        UpdateNotPublished = "app.update_not_published",
        /// The update could not be downloaded, or no data came for 60 s.
        UpdateDownload = "app.update_download",
        /// The update's signature does not verify against its track's key,
        /// or names another version than the feed announced; or the stable
        /// manifest, or the file it names, fails its checks: nothing was
        /// installed.
        UpdateSignature = "app.update_signature",
        /// The verified update could not be put in place.
        UpdateInstall = "app.update_install",
        /// The step does not fit the update's state: no update (or another
        /// version) on offer, one already being installed, or a restart
        /// before the install.
        UpdateState = "app.update_state",
        /// Install or Restart would close the engine while something runs
        /// ([`ErrorData::UpdateBusy`] names it). Nothing changed.
        UpdateBusy = "app.update_busy",
        /// A network switch's close waited on a transfer that is still
        /// being prepared ([`ErrorData::NetworkCloseRefused`]). Nothing
        /// changed.
        TransferPreparing = "app.transfer_preparing",
        /// A shared-masternode send on a network this release doesn't send
        /// them on ([`ErrorData::SharedSendNetwork`]): mainnet. Nothing was
        /// signed or sent.
        SharedSendOff = "app.shared_send_off",
        /// `mn_shared_send_maintenance` on a session kind this release
        /// doesn't send ([`ErrorData::SharedUnsupported`]): a key change.
        /// Nothing was signed or sent.
        SharedSendUnsupported = "app.shared_send_unsupported",
        /// This device can't protect a wallet with its lock now: no secure
        /// lock screen, or (biometric unlock) no enrolled biometric.
        /// `deviceUnlockStatus` gives the reason as a field.
        DeviceUnlockUnavailable = "app.device_unlock_unavailable",
        /// This device can't protect a wallet with its lock at all: no
        /// hardware key store, an OS too old, or not a phone. Setting a
        /// screen lock would not help.
        DeviceUnlockUnsupported = "app.device_unlock_unsupported",
        /// The user closed the system prompt. Nothing changed.
        DeviceUnlockCancelled = "app.device_unlock_cancelled",
        /// Too many failed biometric or screen-lock attempts: the OS refuses
        /// for now. Nothing changed.
        DeviceUnlockLockedOut = "app.device_unlock_locked_out",
        /// The device key that protects this wallet is gone or no longer
        /// opens it (the screen lock was removed, the store is damaged).
        /// Only the recovery phrase restores the wallet.
        DeviceUnlockKeyLost = "app.device_unlock_key_lost",
        /// The system prompt got no answer in time and was closed.
        DeviceUnlockTimeout = "app.device_unlock_timeout",
        /// The secure store failed for another reason (the message says).
        DeviceUnlockFailed = "app.device_unlock_failed",
        /// The wallet is not protected by the device lock: it has a
        /// passphrase, or no vault exists.
        DeviceUnlockNotProtected = "app.device_unlock_not_protected",
        /// The wallet unlocks with the device lock: a typed passphrase is
        /// refused without counting an attempt (its passphrase is a secret
        /// nobody types).
        DeviceUnlockRequired = "app.device_unlock_required",
        /// A vault write may have finished after it failed: only a new
        /// session, which reads the vault from disk, can tell. Restart the app.
        DeviceUnlockRestart = "app.device_unlock_restart",
        /// An earlier recovery from the recovery phrase never finished saving
        /// its new vault. Finish recovery before changing the unlock method.
        DeviceUnlockRecoveryUnfinished = "app.device_unlock_recovery_unfinished",
        /// A device-protected wallet's backup file would open only on this
        /// phone: the recovery phrase is its backup. Nothing was written.
        DeviceProtectedBackup = "app.device_protected_backup",
        /// A wrong app PIN. [`ErrorData::PinWrong`] carries the attempts
        /// left once there are three or fewer. The attempt was counted.
        PinWrong = "app.pin_wrong",
        /// Wrong PINs: no attempt is taken until the wait
        /// ([`ErrorData::RetryAfter`]) ends. Nothing was counted.
        PinWait = "app.pin_wait",
        /// The last allowed PIN attempt failed: the PIN and biometric items
        /// are gone, and only the recovery phrase restores the wallet.
        PinDestroyed = "app.pin_destroyed",
        /// The PIN's biometric item no longer opens (a new fingerprint or
        /// face was enrolled): it is gone; the PIN still works.
        PinBiometricChanged = "app.pin_biometric_changed",
        /// No biometric item, or no enrolled biometric: use the PIN.
        PinBiometricUnavailable = "app.pin_biometric_unavailable",
        /// The wallet unlocks with its PIN: a typed passphrase or the device
        /// lock is refused, and no attempt is counted.
        PinRequired = "app.pin_required",
        /// A PIN was given for a wallet that has none.
        PinNotProtected = "app.pin_not_protected",
        /// A PIN that is not one of `PIN_LENGTHS` digits, or not as many as
        /// this wallet's PIN has. Nothing changed, nothing counted.
        PinRejected = "app.pin_rejected",
        /// This build or device has no app PIN (no hardware key store).
        PinUnavailable = "app.pin_unavailable",
        /// The secure store says the PIN's key was permanently invalidated
        /// (on Android, the screen lock was removed): the PIN can never open
        /// the wallet again. Nothing was deleted; a biometric item may still
        /// open it, and the recovery phrase always does. Never a wrong PIN.
        PinInvalidated = "app.pin_invalidated",
        /// No wallet is added: the phone lost the key that opens this vault
        /// again. A new PIN can be set now (`replaceLostPin`), then the
        /// wallet added.
        NewPinNeeded = "app.new_pin_needed",
        /// No wallet is added: nothing on this phone opens this vault again
        /// once it locks. Its recovery phrase restores it.
        RestoreNeeded = "app.restore_needed",
        /// The new PIN of a wallet whose key the phone lost is not in the
        /// vault: its write failed. Only the open app still has the wallet's
        /// key, so the PIN is set again now; closing the app loses the wallet.
        NewPinUnsaved = "app.new_pin_unsaved",
    }
}

/// Why a network's close refused itself ([`ErrorData::NetworkCloseRefused`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum CloseRefusalReason {
    /// A wallet is still opening.
    WalletOpening,
    /// A shielded spend's result is not known yet.
    ShieldedSpendUnresolved,
    /// A transfer waits on its wallet's start-up to go on.
    TransferPreparing,
}

/// Why a wallet's removal is refused ([`ErrorData::ShieldedHold`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ShieldedHoldReason {
    /// A shielded payment of the wallet may still be going through; the
    /// hold clears once it resolves.
    InFlight,
    /// A shielded payment from an earlier build, or a record that does not
    /// read: a confirmation alone does not clear it.
    CarriedOver,
}

impl From<dw_engine::ShieldedHold> for ShieldedHoldReason {
    fn from(h: dw_engine::ShieldedHold) -> Self {
        match h {
            dw_engine::ShieldedHold::InFlight => Self::InFlight,
            dw_engine::ShieldedHold::CarriedOver => Self::CarriedOver,
        }
    }
}

/// Why the data folder is not private ([`ErrorData::NotPrivate`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum NotPrivateReason {
    /// Its group can write to it.
    GroupWritable,
    /// Every account can write to it.
    OtherWritable,
    /// Another account owns it.
    OtherOwner,
}

impl From<dw_fs::InsecureReason> for NotPrivateReason {
    fn from(r: dw_fs::InsecureReason) -> Self {
        match r {
            dw_fs::InsecureReason::GroupWritable => Self::GroupWritable,
            dw_fs::InsecureReason::OtherWritable => Self::OtherWritable,
            dw_fs::InsecureReason::OtherOwner => Self::OtherOwner,
        }
    }
}

/// What `app.update_busy` waits for ([`ErrorData::UpdateBusy`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum UpdateBusyReason {
    /// The engine is still starting.
    Startup,
    /// A payment's broadcast has not returned.
    Payment,
    /// A wallet mixes.
    Mixing,
    /// A Dash Platform flow holds a lease.
    Platform,
}

/// Fields some codes carry. Credit amounts are decimal strings (see
/// `dto::credits`); duff amounts are numbers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ErrorData {
    /// `vault.locked` from the lock gate (`locked`): the command was refused before it ran.
    LockGate,
    /// A draft PSBT failed local checks before reaching the broadcaster.
    NotDispatched,
    #[serde(rename = "hardware")]
    Hardware { reason: HardwareReason },
    /// The provider's input-amount bound for a DASH sell quote.
    DexSellLimit { duffs: u64, minimum: bool },
    /// Only a local validation error requires editing the address before retrying.
    DexAddressRefused {
        role: DexAddressRole,
        permanent: bool,
    },
    /// `vault.throttled`: when to allow the next try.
    RetryAfter { secs: u64 },
    /// `app.network_busy`: what runs on the network the window would leave.
    NetworkBusy {
        /// The Platform flows holding a lease.
        flows: Vec<crate::dto::platform::FlowKindName>,
        /// Every one of `flows` waits for a proof or a grant; locking the
        /// wallet ends their leases.
        stalled: bool,
        /// A wallet mixes.
        mixing: bool,
        /// A broadcast has not returned.
        broadcast: bool,
        /// The network's operations already running did not finish in
        /// time; nothing else is named.
        draining: bool,
    },
    /// `app.update_busy`: what Install or Restart waits for.
    UpdateBusy { reason: UpdateBusyReason },
    /// `wallet` or `shielded_spend_unresolved` from `switch_network`: the
    /// network's close refused itself. Nothing changed.
    NetworkCloseRefused { reason: CloseRefusalReason },
    /// `account_unfinished`: which account of the wallet, 1 the first after the wallet itself.
    Account { index: u32 },
    /// `storage` from a recovery with a phrase: refused before the vault was replaced. Nothing changed.
    VaultUnchanged,
    /// `shielded_spend_unresolved` from `remove_wallet`: why the wallet
    /// holds a shielded payment. Nothing was removed.
    ShieldedHold { reason: ShieldedHoldReason },
    /// `app.network_switch_failed`: the network that did not open, and
    /// whether the window is back on the one it left.
    NetworkSwitch {
        network: crate::dto::NetworkInfo,
        rolled_back: bool,
    },
    /// `app.pin_wrong`: the attempts left before the PIN is destroyed, from
    /// the first wrong one; none on a wallet whose last attempt destroys
    /// nothing (its phrase is not backed up).
    PinWrong { attempts_left: Option<u32> },
    /// `vault.wrong_passphrase`: failed attempts so far, and the wait before
    /// the next try once the vault throttles.
    WrongPassphrase {
        failed_attempts: u32,
        retry_after_secs: Option<u64>,
    },
    /// `console.rpc_error`: Core's error code and message for the same
    /// failure, shown as "message (code N)".
    Rpc { rpc_code: i32, rpc_message: String },
    /// `console.authorization_required`: the grant to ask for (`authorize`),
    /// and the wallet it is for; then run the line again with it.
    Authorize {
        purpose: Box<crate::api::vault::GrantPurposeSpec>,
        wallet_id: Option<String>,
    },
    /// A duff shortfall (`*.funding_insufficient`, `send.amount_exceeds_balance`,
    /// `send.insufficient_mixed_funds`, …).
    Duffs {
        needed: Option<u64>,
        available: u64,
        #[ts(optional)]
        #[serde(skip_serializing_if = "Option::is_none")]
        held: Option<u64>,
        #[ts(optional)]
        #[serde(skip_serializing_if = "Option::is_none")]
        held_reason: Option<String>,
    },
    /// `connect.failed`: where an approved login stopped.
    ConnectFailure { failure: ConnectFailureName },
    /// `connect.network` / `sign.network`: the network the request is for.
    ConnectNetwork { requested: ConnectNetworkName },
    /// `sign.unknown_identity`: the identity (Base58) this wallet does not hold.
    SignUnknownIdentity { identity: String },
    /// `sign.wrong_wallet`: the identity is held by another wallet in this app.
    SignWrongWallet(Box<SignWrongWalletData>),
    /// `platform.insufficient_credits`: a credit shortfall.
    Credits {
        #[ts(type = "string")]
        #[serde(with = "crate::dto::credits")]
        needed: u64,
        #[ts(type = "string")]
        #[serde(with = "crate::dto::credits")]
        available: u64,
    },
    /// `credits.withdrawal_out_of_range`: what a withdrawal may take, in credits.
    /// `shielded.below_minimum` of a move out of Shielded: the least one
    /// transition moves, and the most under the amount that moves.
    CreditRange {
        #[ts(type = "string")]
        #[serde(with = "crate::dto::credits")]
        min: u64,
        #[ts(type = "string")]
        #[serde(with = "crate::dto::credits")]
        max: u64,
    },
    /// `credits.send_out_of_range`: the least a Platform send may pay, in credits.
    CreditMinimum {
        #[ts(type = "string")]
        #[serde(with = "crate::dto::credits")]
        min: u64,
    },
    /// `insufficient_credits`: the identity (Base58) whose balance is short.
    IdentityCredits {
        identity: String,
        #[ts(type = "string")]
        #[serde(with = "crate::dto::credits")]
        needed: u64,
        #[ts(type = "string")]
        #[serde(with = "crate::dto::credits")]
        available: u64,
    },
    /// `credits.below_minimum`, `vault.quick_unlock_limit_exceeded`,
    /// `psbt.grant_exceeded` (the grant's cap), `coinjoin.insufficient_funds`
    /// (the mixing minimum): a limit in duffs.
    Limit { duffs: u64 },
    /// `credits.below_minimum` and `shielded.below_minimum` of a Core Max:
    /// the floor, what Max would move (the figure held against it), the
    /// spendable coins of the wallet's other accounts and the account's coins
    /// not final yet, all in duffs, and whether Max would clear the floor
    /// once those coins are final.
    MaxMinimum {
        min: u64,
        duffs: u64,
        left_duffs: u64,
        arriving_duffs: u64,
        arriving_clears: bool,
        #[ts(type = "\"held\" | \"inputCap\" | null")]
        arriving_block: Option<dw_engine::platform::CoreMaxArrivalBlock>,
        held_duffs: u64,
        #[ts(optional)]
        #[serde(skip_serializing_if = "Option::is_none")]
        held_reason: Option<String>,
        other_arriving_duffs: u64,
    },
    /// `send.absurd_fee`, `send.amount_with_fee_exceeds_balance`, `psbt.absurd_fee`.
    Fee { fee: u64, available: Option<u64> },
    /// `send.grant_exceeded`: the payment's outflow against the grant's cap, in duffs.
    SpendCap { max_duffs: u64, outflow: u64 },
    /// `send.*` refusals of one recipient (its index in the draft).
    Recipient { index: u32 },
    /// `platform.grant_exceeded`: amounts in the budget's unit (duffs or credits), as strings.
    Budget {
        purpose: BudgetPurposeName,
        #[ts(type = "string")]
        #[serde(with = "crate::dto::credits")]
        needed: u64,
        #[ts(type = "string")]
        #[serde(with = "crate::dto::credits")]
        remaining: u64,
    },
    /// `platform.needs_grant`.
    NeedsGrant { purpose: BudgetPurposeName },
    /// `platform.lease_revoked`.
    Revoked { cause: RevokeCauseName },
    /// `platform.broadcast_unknown`, `platform.will_be_sent`: what to ask
    /// `dispatch_status` about.
    Artifact { artifact: String },
    /// `shielded.earlier_step`: the earlier step a payment is refused for. It
    /// may have been sent, or (`sending`) is still to be.
    EarlierStep { artifact: String, sending: bool },
    /// `app.browser_open` from `open_project_link`: the page that did not
    /// open, for the user to copy.
    Link { url: String },
    /// `contact.payment_locked`, `credits.top_up_pending` (the lock to
    /// resume), and a txid elsewhere.
    Txid { txid: String },
    /// `shielded.paid_since`: the review to show, and to approve, instead.
    FinishReview(Box<crate::api::identity::FinishReviewData>),
    /// `registration.recoverable`: the draft to resume;
    /// `registration.in_progress`: the draft that blocks (or
    /// `registration/<n>/funding` for a funding step whose row is gone).
    Draft { draft: String },
    /// `registration.funding_unknown_recent`: the earlier registration
    /// whose funding may still appear, and how long until a start may pass
    /// it, when known.
    DraftWait {
        draft: String,
        wait_secs: Option<u64>,
    },
    /// `registration.shielded_not_ready`: the first readiness check that
    /// does not hold, and when the notes have rested (`rested`).
    ShieldedNotReady {
        reason: crate::dto::platform::ShieldedCheckName,
        ready_at: Option<u64>,
    },
    /// `name.invalid`: the rules the label breaks.
    UsernameRules { rules: Vec<UsernameRuleName> },
    /// `contact.ineligible`: the eligibility answer that refused.
    Ineligible { reason: EligibilityName },
    /// `identity.keys_missing`.
    KeysMissing { purpose: KeyPurposeName },
    /// `profile.too_long`: the text, its length and the contract's limit, in characters.
    ProfileTooLong {
        field: ProfileFieldName,
        length: u32,
        max: u32,
    },
    /// `profile.conflict`: the profile on Platform now, as `dashpayProfile` shows it.
    ProfileConflict {
        current: Option<Box<DashPayProfile>>,
    },
    /// `platform.feature_off`.
    Feature { feature: String },
    /// `governance.not_synced`: the phase sync is in (no run reached
    /// `synced` yet, or no tip for the clock).
    GovernancePhase { phase: GovernanceSyncPhaseName },
    /// `governance.proposal_not_found`: the hash asked for.
    ProposalHash { hash: String },
    /// `governance.invalid_proposal`: every draft field that failed, in
    /// wizard order.
    ProposalFields { fields: Vec<ProposalFieldName> },
    /// `governance.contest_not_found`, `governance.contest_closed`: the
    /// normalized DPNS label (MG-07 D13).
    ContestLabel { label: String },
    /// `governance.not_a_contender`: the identity id (base58) the poll does
    /// not list (MG-07 D13).
    Contender { identity: String },
    /// `masternodes.key_mismatch`, `masternodes.key_exists`: the role the key
    /// was given for.
    MasternodeKey {
        role: crate::dto::masternodes::AttachedKeyRoleName,
    },
    /// `masternodes.operation_state`: the operation's state now.
    OperationState { state: String },
    /// `masternodes.keys_exhausted`: the keychain role with no unused key.
    KeyRole { role: String },
    /// `masternodes.update_pending`, `masternodes.update_superseded`: the
    /// other operation's id.
    Operation { operation: String },
    /// `masternodes.shared_message`: why a message was refused (never its
    /// text), and the share whose approval doesn't verify.
    SharedMessage { reason: String, share: Option<u16> },
    /// `masternodes.shared_stage`: the stage that refused the call.
    SharedStage { stage: String },
    /// `masternodes.shared_funding_mismatch`: the check that failed, and the
    /// least fee in duffs for `fee_low`.
    SharedFunding { reason: String, needed: Option<u64> },
    /// `masternodes.shared_actor_fee`: the fee in duffs the request takes
    /// from this wallet's share.
    SharedActorFee { fee: u64 },
    /// `app.shared_send_off`: the network the send was refused on, by its
    /// directory name (`mainnet`).
    SharedSendNetwork { network: String },
    /// `app.shared_send_unsupported`: the session kind whose send was refused.
    SharedUnsupported {
        session_kind: crate::dto::masternodes::SharedKindName,
    },
    /// `masternodes.unsupported`: what the call needs that the libraries
    /// lack, and the field that needs it.
    Unsupported {
        feature: String,
        field: Option<String>,
    },
    /// `platform.not_implemented`, `governance.not_implemented`,
    /// `masternodes.not_implemented`, `not_implemented`: the call that is not.
    Call { call: String },
    /// `send.broadcast_rejected`, `send.broadcast_unknown` and their `psbt.*` and
    /// `coinjoin.broadcast_rejected` twins: the peer's or library's reason;
    /// `governance.vote_rejected`: the check that failed;
    /// `governance.submit_refused`: why (`public`, `expired`, `fee_failed`,
    /// `in_flight`)
    /// (mg-engine §4); `shielded.not_synced`: what Shielded is still
    /// syncing (`account`, `tree`, `journal`, `core`, `startup`; m4 §2.13);
    /// `credits.recipient_invalid`: why the address cannot be paid (m4 §2.12).
    Reason { reason: String },
    /// `tx_action_refused`: why the abandon or resend was refused, and for
    /// `recordUnreadable` the wallet whose saved transaction didn't read.
    TxAction {
        refusal: TxActionRefusalName,
        wallet_id: Option<String>,
    },
    /// `request_not_found`, `height_out_of_range`, `backup.unsupported_version`,
    /// `psbt.too_large` (bytes), `shielded.too_many_inputs` (the coins the
    /// shield would spend; at most 50 fit): the number named.
    Number { value: u64 },
    /// `contact.details_too_long`: the details' DIP-15 encoding and its cap,
    /// in bytes.
    Size { bytes: u32, max: u32 },
    /// `send.outpoint_unavailable`, `outpoint_not_found`: the output (txid hex and index).
    Outpoint { txid: String, vout: u32 },
    /// `backup.already_exists`: the wallet (lower-case hex id) the backup would duplicate.
    Wallet { wallet_id: String },
    /// `compat.network_mismatch`: the keys are mainnet keys, or else test-network keys.
    KeysNetwork { mainnet: bool },
    /// `psbt.fee_rate_too_high`: the offending fee rate in duffs per kB.
    FeeRate { duffs_per_kb: u64 },
    /// `shielded.not_active`: the network's protocol version and the one
    /// the shielded pool needs.
    Protocol {
        protocol_version: u32,
        activation_version: u32,
    },
    /// `shielded.pool_too_small`: the notes the network's shielded pool
    /// holds and the number withdrawals need.
    PoolNotes { notes: u64, required: u64 },
    /// `shielded.too_many_notes`: the notes the spend would take, the most
    /// one transition carries, and the most one spend moves, in credits.
    SpendNotes {
        notes: u64,
        max: u64,
        #[ts(type = "string")]
        #[serde(with = "crate::dto::credits")]
        most: u64,
    },
    /// `stuck_funding`: why Repair refused (E0-04 §6.5), and whether the
    /// same Repair may succeed later with nothing done by the user.
    StuckFunding {
        refusal: StuckFundingRefusalName,
        retry_later: bool,
    },
    /// `storage_refused`: the open's store-upgrade check refused the
    /// network's wallet data and changed nothing in it. `screen` is the
    /// store upgrade's own screen with `{folder}` filled in; `folder` is the
    /// network directory; `cause` names the refusal, for tests and logs, and
    /// for a way out the screen doesn't carry yet (the renderer's
    /// `LOCAL_WAYS_OUT`).
    StoreRefused {
        screen: Box<StoreScreen>,
        folder: String,
        cause: String,
    },
    /// `storage_not_private`: the open refused the data root before reading
    /// or writing anything below it. `folder` is the directory someone other
    /// than the user or root can change (the root, one above it, or one on a
    /// symlinked network directory's path), left as it is; trying again opens
    /// only once its permissions change.
    NotPrivate {
        folder: String,
        reason: NotPrivateReason,
    },
    /// `storage_restore`: a requested or part-done restore stopped the open
    /// (or a restore command was refused): `state` picks the
    /// `storeUpgrade.restore.<state>.*` screen, the same for every `cause`,
    /// which names it for tests and logs;
    /// `needed_bytes` is the space the restore's copies need (`noSpace`
    /// only); `folder` is the network directory.
    Restore {
        state: RestoreStateName,
        cause: String,
        needed_bytes: Option<u64>,
        folder: String,
    },
    /// `storage_retry`: the open's store upgrade stopped on the machine (the
    /// disk full or not writable, an I/O fault) and runs again at the next
    /// start: the `storeUpgrade.retry.noSpace.*` screen, never the earlier
    /// version; `folder` is the network directory.
    Retry { folder: String },
    /// `storage_in_use`: whether trying again in this process may succeed;
    /// false means only a restart clears it.
    StorageInUse { retryable: bool },
    /// `io` from the open's store-upgrade step: the machine failed (disk
    /// full, a read error), not the data; trying again may succeed.
    Io { retryable: bool },
}

/// Which swap address failed validation or a quote.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum DexAddressRole {
    Destination,
    Refund,
}

/// Payload for `sign.wrong_wallet` (boxed inside [`ErrorData`] to keep [`AppError`] compact).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SignWrongWalletData {
    pub wallet_id: String,
    pub wallet_name: String,
    pub identity: String,
    pub username: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum HardwareReason {
    Missing,
    Multiple,
    Busy,
    Usb,
    Transport,
    Firmware,
    Model,
    Version,
    Backup,
    Safety,
    Universal,
    NotReady,
    WrongPin,
    PinTimeout,
    PassphraseMismatch,
    InvalidInput,
    Refused,
    Cancelled,
    Protocol,
    Mismatch,
    PairingExpired,
    Unsupported,
    InvalidPath,
    ForbiddenPath,
}

crate::dto::mirror_enum!(dw_engine::HardwareError => HardwareReason {
    Missing, Multiple, Busy, Usb, Transport, Firmware, Model, Version, Backup, Safety, Universal,
    NotReady, WrongPin, PinTimeout, PassphraseMismatch, InvalidInput, Refused, Cancelled, Protocol, Mismatch, PairingExpired, Unsupported,
    InvalidPath, ForbiddenPath,
});

/// Where a restore that stopped the open stands (`storeUpgrade.restore.*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum RestoreStateName {
    /// The request can't be honoured; it was removed and nothing changed.
    Refused,
    /// Not enough disk space for the restore's copies; nothing changed.
    NoSpace,
    /// Stopped before it began replacing files; nothing changed and the
    /// request stays.
    NotStarted,
    /// Stopped partway; no store opens until a start finishes it.
    Incomplete,
    /// The wallet files in place are not the restored data: nothing moved;
    /// Keep the current files runs `keep_current_files`.
    Foreign,
}

impl From<dw_engine::store_upgrade::RestoreState> for RestoreStateName {
    fn from(s: dw_engine::store_upgrade::RestoreState) -> Self {
        use dw_engine::store_upgrade::RestoreState as S;
        match s {
            S::Refused => Self::Refused,
            S::NoSpace => Self::NoSpace,
            S::NotStarted => Self::NotStarted,
            S::Incomplete => Self::Incomplete,
            S::Foreign => Self::Foreign,
        }
    }
}

/// A store refusal's screen, as `dw_engine::store_upgrade::copy::screen_for`
/// gives it: catalog keys with their English, `{folder}` filled in. Its
/// text is `lines` joined as "{intro}: {detail} {unchanged} {wayOut}"
/// (`RefusedScreen::text`); `text_key` is its way out's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct StoreScreen {
    pub title_key: String,
    pub title: String,
    pub text_key: String,
    pub text: String,
    /// The text's lines by their keys, so a language can show each its own
    /// way: intro, detail, unchanged, way out.
    pub lines: Vec<StoreLine>,
    pub buttons: Vec<StoreButton>,
    /// A line under the buttons.
    pub hint: Option<StoreHint>,
}

/// One button of a [`StoreScreen`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct StoreButton {
    pub key: String,
    pub label: String,
    pub destructive: bool,
    pub default_focus: bool,
}

/// One keyed line of a [`StoreScreen`]'s text, or the store upgrade's
/// notice (`OpenedNetwork::notice`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct StoreLine {
    pub key: String,
    pub text: String,
}

/// The line under a [`StoreScreen`]'s buttons.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct StoreHint {
    pub key: String,
    pub text: String,
}

impl StoreScreen {
    pub fn new(screen: &dw_engine::store_upgrade::copy::RefusedScreen, folder: &str) -> Self {
        Self {
            title_key: screen.title.key.into(),
            title: screen.title.text.into(),
            text_key: screen.way_out_line.key.into(),
            text: screen.text(folder),
            lines: [
                &screen.intro,
                &screen.detail,
                &screen.unchanged,
                &screen.way_out_line,
            ]
            .map(|l| StoreLine {
                key: l.key.into(),
                text: l.text.replace("{folder}", folder),
            })
            .into(),
            buttons: (screen.buttons.iter())
                .map(|b| StoreButton {
                    key: b.key.into(),
                    label: b.label.into(),
                    destructive: b.destructive,
                    default_focus: b.default_focus,
                })
                .collect(),
            hint: screen.hint.map(|h| StoreHint {
                key: h.key.into(),
                text: h.text.replace("{folder}", folder),
            }),
        }
    }
}

/// Why Repair refused a stuck funding step (E0-04 §6.5; the engine's
/// `StuckFundingRefusal`). Txids are display hex.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum StuckFundingRefusalName {
    /// The wallet's tracked asset locks were not read yet this session.
    RowsUnknown,
    /// The funding is not stuck: `status` is its dispatch state (`null`:
    /// it never started).
    NotStuck {
        status: Option<DispatchStateName>,
    },
    /// No marker of the funding step stands.
    NoMarker,
    /// A call of the funding step is running.
    CallRunning,
    JournalUnavailable,
    /// This transaction spends the wallet's coins and is not ChainLocked
    /// yet: wait for its ChainLock.
    SpendUnsettled {
        txid: String,
    },
    /// The same of one that is in no block, and whose Abandon Activity offers.
    SpendAbandonable {
        txid: String,
    },
    /// Every coin this asset lock spends is already spent.
    LockInputsSpent {
        txid: String,
    },
    /// The wallet does not count this asset lock's coins yet, and nothing
    /// shows that they are spent: a restart counts them again.
    LockCoinsUncounted {
        txid: String,
    },
    /// Repair abandoned this asset lock, which the wallet recorded as a
    /// payment that never settled: its coins come back after the rescan,
    /// then Resolve again.
    LockAbandoned {
        txid: String,
    },
    /// The self-spend spends no input of this signed asset lock.
    MissesSignedLock {
        txid: String,
    },
    /// This tracked asset lock may be the funding's; its identity is not
    /// known yet.
    UnattributedLock {
        txid: String,
    },
    /// No asset lock the funding signed is known.
    NoKnownLock,
}

impl From<dw_engine::platform::lease::StuckFundingRefusal> for StuckFundingRefusalName {
    fn from(r: dw_engine::platform::lease::StuckFundingRefusal) -> Self {
        use dw_engine::platform::lease::StuckFundingRefusal as R;
        let txid = |t: dashcore::Txid| t.to_string();
        match r {
            R::RowsUnknown => Self::RowsUnknown,
            R::NotStuck(status) => Self::NotStuck {
                status: status.map(Into::into),
            },
            R::NoMarker => Self::NoMarker,
            R::CallRunning => Self::CallRunning,
            R::JournalUnavailable => Self::JournalUnavailable,
            R::SpendUnsettled(t) | R::OwnLockUnfinalized(t) | R::OwnLockUnconfirmed(t) => {
                Self::SpendUnsettled { txid: txid(t) }
            }
            R::SpendAbandonable(t) => Self::SpendAbandonable { txid: txid(t) },
            R::LockInputsSpent(t) => Self::LockInputsSpent { txid: txid(t) },
            R::LockCoinsUncounted(t) => Self::LockCoinsUncounted { txid: txid(t) },
            R::LockAbandoned(t) => Self::LockAbandoned { txid: txid(t) },
            R::MissesSignedLock(t) => Self::MissesSignedLock { txid: txid(t) },
            R::UnattributedLock(t) => Self::UnattributedLock { txid: txid(t) },
            R::NoKnownLock => Self::NoKnownLock,
        }
    }
}

/// Why `abandon_transaction` or `resend_transaction` refused (QT-105).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum TxActionRefusalName {
    Confirmed,
    InstantLocked,
    AlreadyAbandoned,
    Coinbase,
    InMempool,
    NotSentByWallet,
    /// Abandon can go through after a restart and a rescan from the
    /// wallet's birth (the message says so).
    RescanFirst,
    /// This transaction can't be abandoned because a later transaction
    /// that depends on it is already locked or confirmed.
    SettledDescendant,
    /// A saved transaction of the loaded wallet `walletId` names didn't
    /// read at its load, so what descends from this one is unknown.
    RecordUnreadable,
    /// It, or a later transaction that spends from it, funds a Platform
    /// transfer that hasn't finished, which DashPay Desktop sends again.
    PlatformFunding,
    /// The network's data was restored from its backup: Abandon, Resend
    /// and Remove Unconfirmed wait for its first full sync.
    Restored,
    /// The seller of this payment, or of a later one that spends from it,
    /// confirmed it since Abandon was chosen.
    WithSeller,
    /// A later payment that spends from this one was made since Abandon was
    /// chosen.
    Changed,
}

impl From<dw_engine::TxActionRefusal> for TxActionRefusalName {
    fn from(r: dw_engine::TxActionRefusal) -> Self {
        use dw_engine::TxActionRefusal as R;
        match r {
            R::Confirmed => Self::Confirmed,
            R::InstantLocked => Self::InstantLocked,
            R::AlreadyAbandoned => Self::AlreadyAbandoned,
            R::Coinbase => Self::Coinbase,
            R::InMempool => Self::InMempool,
            R::NotSentByWallet => Self::NotSentByWallet,
            R::RescanFirst => Self::RescanFirst,
            R::SettledDescendant => Self::SettledDescendant,
            R::RecordUnreadable(_) => Self::RecordUnreadable,
            R::PlatformFunding => Self::PlatformFunding,
            R::Restored => Self::Restored,
            R::WithSeller(_) => Self::WithSeller,
            R::Changed => Self::Changed,
        }
    }
}

impl AppError {
    pub fn new(code: impl Into<ErrorCode>, message: impl Into<String>) -> Self {
        AppError {
            code: code.into(),
            message: message.into(),
            data: None,
        }
    }

    pub fn with(mut self, data: ErrorData) -> Self {
        self.data = Some(data);
        self
    }

    pub fn app(code: AppCode, message: impl Into<String>) -> Self {
        Self::new(code, message)
    }

    /// The engine's `invalid_argument`, for arguments the binding parses
    /// itself (hex, outpoints, enum strings).
    pub fn invalid_argument(message: impl Into<String>) -> Self {
        Self::new(EngineCode::InvalidArgument, message)
    }

    pub fn code_str(&self) -> &'static str {
        self.code.as_str()
    }
}

macro_rules! into_code {
    ($($variant:ident($ty:ident)),+ $(,)?) => {
        $(impl From<$ty> for ErrorCode {
            fn from(c: $ty) -> Self {
                ErrorCode::$variant(c)
            }
        })+

        impl ErrorCode {
            pub fn as_str(self) -> &'static str {
                match self {
                    $(ErrorCode::$variant(c) => c.as_str(),)+
                }
            }

            /// Every code, in declaration order (the TypeScript union's).
            pub fn all() -> Vec<ErrorCode> {
                let mut all = Vec::new();
                $(all.extend($ty::ALL.iter().map(|c| ErrorCode::$variant(*c)));)+
                all
            }
        }
    };
}

into_code!(
    App(AppCode),
    Engine(EngineCode),
    Vault(VaultCode),
    Signer(SignerCode),
    Send(SendCode),
    Labels(LabelsCode),
    Compat(CompatCode),
    Backup(BackupCode),
    Psbt(PsbtCode),
    CoinJoin(CoinJoinCode),
    Masternode(MasternodeCode),
    Uri(UriCode),
    Console(ConsoleCode),
    Platform(PlatformCode),
    Identity(IdentityCode),
    Profile(ProfileCode),
    Registration(RegistrationCode),
    Name(NameCode),
    Contact(ContactCode),
    Invitation(InvitationCode),
    Connect(ConnectCode),
    Sign(SignCode),
    Avatar(AvatarCode),
    Credits(CreditsCode),
    Shielded(ShieldedCode),
    Governance(GovernanceCode),
    Masternodes(MasternodesCode),
    Rates(RatesCode),
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_serialise_as_their_strings_and_are_unique() {
        let all = ErrorCode::all();
        let mut seen = std::collections::HashSet::new();
        for code in &all {
            let json = serde_json::to_value(code).unwrap();
            assert_eq!(json, serde_json::Value::String(code.as_str().into()));
            assert!(
                seen.insert(code.as_str()),
                "duplicate code {}",
                code.as_str()
            );
        }
    }

    #[test]
    fn an_error_is_code_message_and_data() {
        let e = AppError::new(VaultCode::Throttled, "slow down")
            .with(ErrorData::RetryAfter { secs: 30 });
        assert_eq!(
            serde_json::to_value(&e).unwrap(),
            serde_json::json!({
                "code": "vault.throttled",
                "message": "slow down",
                "data": { "kind": "retryAfter", "secs": 30 }
            })
        );
        let credits = ErrorData::Credits {
            needed: u64::MAX,
            available: 1,
        };
        assert_eq!(
            serde_json::to_value(&credits).unwrap()["needed"],
            serde_json::Value::String(u64::MAX.to_string())
        );
    }
}
