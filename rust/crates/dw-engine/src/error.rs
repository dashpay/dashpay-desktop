use dpp::platform_value::string_encoding::Encoding;
use dw_vault::{SignerError, VaultError};
use platform_wallet::PlatformWalletError;
use platform_wallet::error::promote_identity_insufficient_balance;
use platform_wallet_storage::WalletStorageError;
use std::sync::atomic::{AtomicBool, Ordering};

/// Engine error. The `Display` text is diagnostic detail for logs; the UI maps
/// the variant (and `code()`) to localized copy and never shows this text raw.
#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("invalid configuration: {0}")]
    InvalidConfig(String),
    #[error("invalid argument: {0}")]
    InvalidArgument(String),
    #[error("network session is not open: {0}")]
    NetworkNotOpen(String),
    /// The data root is held by another process (its instance lock,
    /// `dw_fs::instance`), or the wallet database for this network is still
    /// held by a previous session in this process (SqlitePersister's
    /// open-path registry). `retryable`: whether trying again in this
    /// process may succeed; false when only a restart clears it.
    #[error("wallet storage in use: {detail}")]
    StorageInUse { detail: String, retryable: bool },
    #[error("storage error: {0}")]
    Storage(String),
    /// The wallet database or `app.sqlite` was written by a newer build: its
    /// schema history is beyond what this build knows (DP3-04b D35), met
    /// outside the open's store-upgrade check (which reports the wallet
    /// database's as [`Self::StoreRefused`] with cause `SchemaTooNew`).
    /// Nothing was changed.
    #[error("this wallet file was written by a newer build: {0}")]
    StorageTooNew(String),
    /// The open's store-upgrade check refused the network's wallet data
    /// (dw-store-upgrade): nothing in the folder was changed. Carries the
    /// cause and the way out the folder's proved state allows.
    #[error("this build can't safely open the wallet data in {}: {}", .0.folder.display(), .0.detail)]
    StoreRefused(Box<crate::store_upgrade::StoreRefusal>),
    /// The data root, a directory above it, or one on a symlinked network
    /// directory's path lets someone other than the user or root replace its
    /// entries ([`dw_fs::insecure_ancestor`]): the open refused it before
    /// reading or writing anything below. `folder` is that directory; its
    /// mode was left as it is.
    #[error("the data folder is not private: {detail}")]
    DataFolderNotPrivate {
        folder: std::path::PathBuf,
        reason: dw_fs::InsecureReason,
        detail: String,
    },
    /// A requested or part-done restore stopped the open, or a restore
    /// command was refused (dw-store-upgrade): its state says what changed.
    #[error("the restore in {} stopped ({:?}, {}): {}", .0.folder.display(), .0.state, .0.cause, .0.detail)]
    StoreRestore(Box<crate::store_upgrade::RestoreFailure>),
    /// The open's store upgrade stopped on the machine (the disk full or not
    /// writable, an I/O fault) and runs again at the next start: quit and
    /// open again, never an earlier version, as the file may be
    /// part-upgraded (`copy::retry_copy_for`).
    #[error("the upgrade of the wallet data in {} stopped: {}", .0.folder.display(), .0.detail)]
    StoreRetry(Box<crate::store_upgrade::RetryFailure>),
    /// The open's store-upgrade step failed for the machine (disk full, an
    /// I/O error, the snapshot), not the data: trying again may succeed.
    #[error("io error: {0}")]
    RetryableIo(String),
    #[error("wallet not found: {0}")]
    WalletNotFound(String),
    /// The phrase is not a valid BIP39 mnemonic in any supported wordlist.
    #[error("invalid mnemonic: {0}")]
    InvalidMnemonic(String),
    /// A wallet with the same id is already registered on this network.
    #[error("wallet already exists: {0}")]
    WalletAlreadyExists(String),
    /// The wallet can't have accounts: it is one, or its recovery phrase
    /// isn't here (watch-only, hardware, raw seed).
    #[error("this wallet cannot have accounts")]
    NoAccounts,
    /// Every account number a restore would look at holds an account that
    /// was never used ([`crate::accounts::ACCOUNT_GAP`]).
    #[error("none of the wallet's last accounts was used for good yet")]
    EmptyAccounts,
    /// As [`Self::EmptyAccounts`], while one of them isn't read through to
    /// now, so it may have been used.
    #[error("the wallet's last accounts are not synced yet")]
    AccountsNotSynced,
    /// The wallet has as many accounts as it can.
    #[error("the wallet has all its accounts")]
    AccountLimit,
    /// The wallet has other accounts than the caller named to the user, which
    /// its removal would take along.
    #[error("the wallet's accounts are not the ones that were named")]
    AccountsChanged,
    /// The keys of this account of the wallet (its number, 1 for the first
    /// after the wallet itself) are here, but adding it was stopped: adding an
    /// account ends it, and a removal that names it takes it along.
    #[error("account {0} of the wallet was not added to the end")]
    AccountUnfinished(u32),
    /// "Forgot passphrase" found keys that may be an account's, and couldn't
    /// read which wallets were added as accounts. It replaced nothing.
    #[error("the accounts could not be read, and the vault was not replaced: {0}")]
    AccountsUnread(String),
    /// The call needs this account of the wallet open.
    #[error("account {0} is closed")]
    AccountClosed(String),
    #[error("wallet error: {0}")]
    Wallet(String),
    #[error("platform sdk error: {0}")]
    Sdk(String),
    /// The identity's credit balance cannot cover a Platform operation
    /// (`platform.insufficient_credits{needed, available}`, DASHPAY §3.6).
    /// `identity_id` is Base58.
    #[error(
        "identity {identity_id} has insufficient credits: {needed} needed, {available} available"
    )]
    InsufficientCredits {
        identity_id: String,
        needed: u64,
        available: u64,
    },
    #[error("spv error: {0}")]
    Spv(String),
    #[error("io error: {0}")]
    Io(String),
    #[error("not implemented: {0}")]
    NotImplemented(String),
    /// The call needs a running SPV client.
    #[error("spv is not running")]
    SpvNotRunning,
    /// The call needs the SPV client stopped (`reset_chain_data`).
    #[error("spv is running")]
    SpvRunning,
    /// A rescan runs (`start_rescan`), or a spend meets a replay of the
    /// filter scan: the wallet checkpoint is below the highest one seen
    /// (`replay_guard`).
    #[error("a rescan is in progress")]
    RescanInProgress,
    /// The wallet could not identify coins a fork restored.
    #[error("Run Rescan from block {0} or earlier before spending.")]
    RescanFirst(u32),
    /// A rescan the user stopped part way must run again before a spend.
    #[error("a rescan was interrupted")]
    RescanInterrupted,
    /// Not a BIP44 account-level extended public key of this network.
    #[error("invalid xpub: {0}")]
    InvalidXpub(String),
    #[error(transparent)]
    Hardware(#[from] dw_hw::Error),
    /// The transaction's state forbids abandon or resend.
    #[error("{}", .0.message())]
    TxActionRefused(crate::TxActionRefusal),
    /// No connected peer to announce a transaction to.
    #[error("no connected peers")]
    NoPeers,
    /// A block height above the known tip.
    #[error("height {0} is out of range")]
    HeightOutOfRange(u32),
    /// A history query with a bad limit, date range or search text.
    #[error("invalid history query: {0}")]
    InvalidQuery(String),
    /// A history cursor from a different query, or one that cannot be parsed.
    #[error("stale history cursor")]
    StaleCursor,
    /// The wallet has no transaction with this txid.
    #[error("transaction not found: {0}")]
    TxNotFound(String),
    /// Issuing another receive address would leave more unused addresses
    /// than the gap limit lets a restore find.
    #[error("receive gap limit reached")]
    GapLimit,
    /// No stored payment request has this id.
    #[error("receive request {0} not found")]
    RequestNotFound(u64),
    /// A wallet name that is empty or longer than 64 characters after
    /// trimming.
    #[error("wallet name rejected: {0}")]
    NameRejected(String),
    /// The vault refused the operation (no vault, locked, bad grant, …).
    #[error("vault: {0}")]
    Vault(VaultError),
    /// The vault signer refused or failed.
    #[error("signer: {0}")]
    Signer(SignerError),
    /// Not a Dash address of this network.
    #[error("invalid address: {0}")]
    InvalidAddress(String),
    /// A valid address the wallet holds no signing key for here: a P2SH
    /// address, or one of its DIP-3 owner keys (MG-04 D50).
    #[error("address does not refer to a key: {0}")]
    AddressNoKey(String),
    /// The address is not one of the wallet's addresses.
    #[error("address not in wallet: {0}")]
    AddressNotMine(String),
    /// A bug: a panic inside an engine task, a poisoned lock, a runtime that
    /// could not be built.
    #[error("internal error: {0}")]
    Internal(String),
    /// A payment could not be drafted, prepared or sent (`send.*` codes).
    #[error("send: {0}")]
    Send(crate::send::SendFailure),
    /// An address-book rule was violated (`labels.*` codes).
    #[error("labels: {0}")]
    Labels(crate::labels::LabelsFailure),
    /// Not an unspent output of the wallet (`coins.outpoint_not_found`).
    #[error("outpoint not found: {0}")]
    OutpointNotFound(dashcore::OutPoint),
    /// A Dash Core file or export failed (`compat.*` codes).
    #[error("compat: {0}")]
    Compat(crate::compat::CompatFailure),
    /// A backup could not be written or restored (`backup.*` codes).
    #[error("backup: {0}")]
    Backup(crate::backup::BackupFailure),
    /// A PSBT could not be read, signed or sent (`psbt.*` codes).
    #[error("psbt: {0}")]
    Psbt(crate::send::psbt::PsbtFailure),
    /// A CoinJoin call failed (`coinjoin.*` codes, M3).
    #[error("coinjoin: {0}")]
    CoinJoin(crate::coinjoin::CoinJoinFailure),
    /// A masternode keychain call failed (`masternode.*` codes, M3).
    #[error("masternode: {0}")]
    Masternode(crate::masternode_keys::MasternodeFailure),
    /// Repair refused to resolve a stuck funding step (E0-04 §6.5): the
    /// refusal's own code says what the user can do (review Opus O-5).
    #[error("stuck funding: {0}")]
    StuckFunding(crate::platform::lease::StuckFundingRefusal),
    /// A contact payment's refusal (DP3-01): the contact's, Platform's or
    /// the identity's code (`contact.*`, `platform.*`, `identity.*`).
    #[error("contact: {0}")]
    Contact(crate::platform::ContactError),
    /// Close Wallet, or an in-app network close or switch, while a wallet
    /// holds a shielded spend whose result is not known (DEC-1046, m4
    /// §2.13): unloading it would delete the library's stored transition
    /// and its reservations (platform-wallet has no detach at the pin).
    #[error("a shielded payment is still being confirmed; wait, or quit and reopen the app")]
    ShieldedSpendUnresolved,
    /// The user's removal of a wallet that holds a shielded spend whose
    /// result is not known (Q86 Q-PURGE C2): the removal would delete the
    /// spend's record and its notes' hold. Nothing was removed. Code
    /// `shielded_spend_unresolved`, with why it holds.
    #[error(
        "a shielded payment from this wallet may still be going through; nothing was removed ({0:?})"
    )]
    ShieldedSpendHeld(ShieldedHold),
    /// `set_load_on_startup` would leave no wallet on the load-on-startup
    /// list: with no wallet open the app starts in onboarding, where closed
    /// wallets cannot be reached.
    #[error("at least one wallet opens at start")]
    LastStartupWallet,
    /// The network's data was restored from its backup: funds actions wait
    /// for its first full sync (the money gate, `restore_gate`).
    #[error("funds actions wait for the first sync after a restore")]
    Restored,
    #[error(
        "the wallet data is a restore not yet synced; reconnect a hardware wallet or restore a software wallet from its recovery phrase"
    )]
    RestoreOnly,
}

/// Why a wallet's removal is refused ([`EngineError::ShieldedSpendHeld`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShieldedHold {
    /// A spend the library stored, or reserved notes for, may still be going
    /// through: the hold clears once it resolves.
    InFlight,
    /// A spend this build did not make or cannot read: a DEC-1057 marker, a
    /// fork-era hold, or a marker, journal, outcome or store that does not
    /// read. A confirmation alone does not clear it.
    CarriedOver,
}

impl EngineError {
    /// Stable machine-readable code for each variant.
    pub fn code(&self) -> &'static str {
        match self {
            EngineError::InvalidConfig(_) => "invalid_config",
            EngineError::InvalidArgument(_) => "invalid_argument",
            EngineError::NetworkNotOpen(_) => "network_not_open",
            EngineError::StorageInUse { .. } => "storage_in_use",
            EngineError::Storage(_) | EngineError::AccountsUnread(_) => "storage",
            EngineError::StorageTooNew(_) => "storage_too_new",
            EngineError::StoreRefused(_) => "storage_refused",
            EngineError::DataFolderNotPrivate { .. } => "storage_not_private",
            EngineError::StoreRestore(_) => "storage_restore",
            EngineError::StoreRetry(_) => "storage_retry",
            EngineError::RetryableIo(_) => "io",
            EngineError::WalletNotFound(_) => "wallet_not_found",
            EngineError::InvalidMnemonic(_) => "invalid_mnemonic",
            EngineError::WalletAlreadyExists(_) => "wallet_already_exists",
            EngineError::NoAccounts => "no_accounts",
            EngineError::EmptyAccounts => "empty_accounts",
            EngineError::AccountsNotSynced => "accounts_not_synced",
            EngineError::AccountLimit => "account_limit",
            EngineError::AccountsChanged => "accounts_changed",
            EngineError::AccountUnfinished(_) => "account_unfinished",
            EngineError::AccountClosed(_) => "account_closed",
            EngineError::Wallet(_) => "wallet",
            EngineError::Sdk(_) => "sdk",
            EngineError::InsufficientCredits { .. } => "insufficient_credits",
            EngineError::Spv(_) => "spv",
            EngineError::Io(_) => "io",
            EngineError::NotImplemented(_) => "not_implemented",
            EngineError::SpvNotRunning => "spv_not_running",
            EngineError::SpvRunning => "spv_running",
            EngineError::RescanInProgress => "rescan_in_progress",
            EngineError::RescanInterrupted => "rescan_interrupted",
            EngineError::InvalidXpub(_) => "invalid_xpub",
            EngineError::Hardware(_) => "hardware",
            EngineError::TxActionRefused(_) | EngineError::RescanFirst(_) => "tx_action_refused",
            EngineError::NoPeers => "no_peers",
            EngineError::HeightOutOfRange(_) => "height_out_of_range",
            EngineError::InvalidQuery(_) => "invalid_query",
            EngineError::StaleCursor => "stale_cursor",
            EngineError::TxNotFound(_) => "tx_not_found",
            EngineError::GapLimit => "gap_limit",
            EngineError::RequestNotFound(_) => "request_not_found",
            EngineError::NameRejected(_) => "name_rejected",
            EngineError::Vault(_) => "vault",
            EngineError::Signer(_) => "signer",
            EngineError::InvalidAddress(_) => "invalid_address",
            EngineError::AddressNoKey(_) => "address_no_key",
            EngineError::AddressNotMine(_) => "address_not_mine",
            EngineError::Internal(_) => "internal",
            EngineError::Send(_) => "send",
            EngineError::Labels(_) => "labels",
            EngineError::OutpointNotFound(_) => "outpoint_not_found",
            EngineError::Compat(_) => "compat",
            EngineError::Backup(_) => "backup",
            EngineError::Psbt(_) => "psbt",
            EngineError::CoinJoin(_) => "coinjoin",
            EngineError::Masternode(_) => "masternode",
            EngineError::StuckFunding(_) => "stuck_funding",
            EngineError::Contact(_) => "contact",
            EngineError::ShieldedSpendUnresolved | EngineError::ShieldedSpendHeld(_) => {
                "shielded_spend_unresolved"
            }
            EngineError::LastStartupWallet => "last_startup_wallet",
            EngineError::Restored => "restored",
            EngineError::RestoreOnly => "restore_only",
        }
    }
}

impl From<std::io::Error> for EngineError {
    fn from(e: std::io::Error) -> Self {
        EngineError::Io(e.to_string())
    }
}

impl From<crate::platform::ContactError> for EngineError {
    fn from(e: crate::platform::ContactError) -> Self {
        EngineError::Contact(e)
    }
}

impl From<VaultError> for EngineError {
    fn from(e: VaultError) -> Self {
        EngineError::Vault(e)
    }
}

impl From<dw_appdb::AppDbError> for EngineError {
    fn from(e: dw_appdb::AppDbError) -> Self {
        let detail = format!("app.sqlite: {e}");
        match e {
            dw_appdb::AppDbError::SchemaTooNew { .. } => EngineError::StorageTooNew(detail),
            _ => EngineError::Storage(detail),
        }
    }
}

impl EngineError {
    /// A held store that may clear in this process: a close in progress
    /// releases it, or another process exits.
    pub(crate) fn storage_in_use(detail: impl Into<String>) -> Self {
        Self::StorageInUse {
            detail: detail.into(),
            retryable: true,
        }
    }
}

impl From<SignerError> for EngineError {
    fn from(e: SignerError) -> Self {
        EngineError::Signer(e)
    }
}

impl From<WalletStorageError> for EngineError {
    fn from(e: WalletStorageError) -> Self {
        match e {
            WalletStorageError::AlreadyOpen { .. } => EngineError::storage_in_use(e.to_string()),
            WalletStorageError::SchemaVersionUnsupported {
                found,
                max_supported,
            } => EngineError::StorageTooNew(format!(
                "schema version {found}, this build supports up to {max_supported}"
            )),
            other => EngineError::Storage(other.to_string()),
        }
    }
}

impl From<PlatformWalletError> for EngineError {
    fn from(e: PlatformWalletError) -> Self {
        // Most Platform calls (contact requests, DPNS, transfers, tokens)
        // hand back the balance refusal still inside the SDK error.
        if let PlatformWalletError::Sdk(source)
        | PlatformWalletError::TokenOperationFailed { source, .. } = &e
            && let Some(promoted) = promote_identity_insufficient_balance(source)
        {
            return promoted.into();
        }
        match e {
            PlatformWalletError::SpvAlreadyRunning | PlatformWalletError::SpvError(_) => {
                EngineError::Spv(e.to_string())
            }
            PlatformWalletError::PersisterLoad(_) | PlatformWalletError::PersisterRestore(_) => {
                EngineError::Storage(e.to_string())
            }
            PlatformWalletError::WalletAlreadyExists(_) => {
                EngineError::WalletAlreadyExists(e.to_string())
            }
            PlatformWalletError::WalletNotFound(_) => EngineError::WalletNotFound(e.to_string()),
            PlatformWalletError::InsufficientIdentityCredits {
                identity_id,
                required,
                available,
            } => EngineError::InsufficientCredits {
                identity_id: identity_id.to_string(Encoding::Base58),
                needed: required,
                available,
            },
            other => EngineError::Wallet(other.to_string()),
        }
    }
}

impl From<dash_sdk::Error> for EngineError {
    fn from(e: dash_sdk::Error) -> Self {
        // Platform's balance refusal (`IdentityInsufficientBalanceError`)
        // keeps its figures instead of becoming SDK text.
        match promote_identity_insufficient_balance(&e) {
            Some(promoted) => promoted.into(),
            None => EngineError::Sdk(e.to_string()),
        }
    }
}

/// The detail of the `Internal` error a panicking engine task becomes. The
/// panic's message is withheld: it may quote the task's inputs, and this
/// text reaches hosts and logs.
pub const TASK_PANICKED: &str = "engine task panicked (message withheld)";

impl EngineError {
    /// Whether this is a panicking engine task's error (`TASK_PANICKED`):
    /// the task's outcome is unknown.
    pub fn is_task_panic(&self) -> bool {
        matches!(self, EngineError::Internal(d) if d == TASK_PANICKED)
    }
}

/// Set once an engine task panicked (DEC-110). Never cleared.
static POISONED: AtomicBool = AtomicBool::new(false);

/// Whether an engine task has panicked in this process: the engine may be
/// wedged, whatever became of the task's result (an error mapped to text,
/// a timeout waiting for state the task never set, a logged warning, or a
/// task nobody awaits). A host checks it before stopping SPV or shutting
/// the engine down, and probes the engine if it is set.
///
/// The panic hook the first [`crate::Engine::new`] installs sets it for a
/// panic on the engine's threads, and calls the hook it replaced; a host
/// that sets its own hook later must call the one it replaces for this to
/// hold. A task's panic that becomes [`TASK_PANICKED`] sets it too.
pub fn engine_poisoned() -> bool {
    POISONED.load(Ordering::SeqCst)
}

pub(crate) fn poison() {
    POISONED.store(true, Ordering::SeqCst);
}

impl From<tokio::task::JoinError> for EngineError {
    fn from(e: tokio::task::JoinError) -> Self {
        if e.is_panic() {
            poison();
            EngineError::Internal(TASK_PANICKED.into())
        } else {
            EngineError::Internal(format!("engine task cancelled: {e}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dash_sdk::error::StateTransitionBroadcastError;
    use dpp::consensus::ConsensusError;
    use dpp::consensus::codes::ErrorWithCode;
    use dpp::consensus::state::identity::IdentityInsufficientBalanceError;
    use dpp::prelude::Identifier;

    /// A task's panic message never reaches the error (review DW-E0-09 r2
    /// finding 3), and the error says it was a panic.
    #[test]
    fn a_task_panic_withholds_its_message() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let e: EngineError = rt
            .block_on(async {
                tokio::spawn(async {
                    panic!("task panic carrying dashpay://invite?pk=PANIC-SECRET")
                })
                .await
            })
            .unwrap_err()
            .into();
        assert!(e.is_task_panic());
        assert_eq!(e.code(), "internal");
        assert_eq!(e.to_string(), format!("internal error: {TASK_PANICKED}"));
        assert!(!format!("{e:?}").contains("PANIC-SECRET"));
        assert!(!EngineError::Internal("other".into()).is_task_panic());
        // The conversion marks the engine poisoned (DEC-110).
        assert!(engine_poisoned());
    }

    const IDENTITY: [u8; 32] = [9u8; 32];

    fn assert_insufficient_credits(e: EngineError, needed: u64, available: u64) {
        assert_eq!(e.code(), "insufficient_credits");
        match e {
            EngineError::InsufficientCredits {
                identity_id,
                needed: n,
                available: a,
            } => {
                assert_eq!(
                    identity_id,
                    Identifier::from(IDENTITY).to_string(Encoding::Base58)
                );
                assert_eq!((n, a), (needed, available));
            }
            other => panic!("expected InsufficientCredits, got {other:?}"),
        }
    }

    #[test]
    fn maps_the_typed_platform_wallet_refusal() {
        let e = PlatformWalletError::InsufficientIdentityCredits {
            identity_id: Identifier::from(IDENTITY),
            required: 25_018_360_000,
            available: 24_818_360_000,
        };
        assert_insufficient_credits(e.into(), 25_018_360_000, 24_818_360_000);
    }

    fn balance_refusal() -> ConsensusError {
        IdentityInsufficientBalanceError::new(
            Identifier::from(IDENTITY),
            24_818_360_000,
            25_018_360_000,
        )
        .into()
    }

    /// The wait-stream shape a rejected broadcast arrives in.
    fn broadcast_refusal() -> dash_sdk::Error {
        let cause = balance_refusal();
        dash_sdk::Error::StateTransitionBroadcastError(StateTransitionBroadcastError {
            code: cause.code(),
            message: cause.to_string(),
            cause: Some(cause),
        })
    }

    #[test]
    fn maps_the_balance_refusal_from_the_sdk() {
        let check_tx = dash_sdk::Error::Protocol(dpp::ProtocolError::ConsensusError(Box::new(
            balance_refusal(),
        )));
        assert_insufficient_credits(check_tx.into(), 25_018_360_000, 24_818_360_000);
        assert_insufficient_credits(broadcast_refusal().into(), 25_018_360_000, 24_818_360_000);
    }

    #[test]
    fn maps_the_balance_refusal_wrapped_by_platform_wallet() {
        let sdk = PlatformWalletError::Sdk(broadcast_refusal());
        assert_insufficient_credits(sdk.into(), 25_018_360_000, 24_818_360_000);
        let token = PlatformWalletError::TokenOperationFailed {
            operation: "transfer",
            source: broadcast_refusal(),
        };
        assert_insufficient_credits(token.into(), 25_018_360_000, 24_818_360_000);
    }

    #[test]
    fn other_sdk_errors_keep_their_codes() {
        let e: EngineError = dash_sdk::Error::Generic("boom".to_string()).into();
        assert_eq!(e.code(), "sdk");
        let e: EngineError =
            PlatformWalletError::Sdk(dash_sdk::Error::Generic("boom".to_string())).into();
        assert_eq!(e.code(), "wallet");
    }
}
