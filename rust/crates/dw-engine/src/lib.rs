//! dashwallet-desktop engine.
//!
//! [`Engine`] owns the tokio runtime and the per-network [`NetworkSession`]s.
//! A session wraps one `platform_wallet::PlatformWalletManager` backed by
//! `platform_wallet_storage::SqlitePersister` (`<data_root>/<network>/wallet.sqlite`)
//! and a `dash_sdk::Sdk` with a trusted HTTPS quorum context provider, the same
//! trust model iOS uses (DESIGN.md R2, "Platform proof trust").
//!
//! Each session also owns the network's dw-vault [`dw_vault::Vault`]
//! (`<data_root>/<network>/vault`). Wallets are created and imported through
//! it (seed stored and read back before registration), and signing goes
//! through its `VaultSigner`.
//!
//! Every async method spawns its work onto the engine's runtime and awaits the
//! join handle, so callers may poll these futures from any executor (UniFFI's
//! foreign executor, `block_on`, another tokio runtime).

// The `Send` proof of CoinJoin's `ready_to_mix` future overflows the default
// limit of 128 on newer compilers (rust-lang/rust#159228). On the fuzz job's
// pinned nightly, that overflow took dw-engine's rustc past 11 GB.
#![recursion_limit = "256"]

pub mod accounts;
#[cfg(test)]
mod accounts_tests;
pub mod backup;
#[cfg(test)]
mod blocking_io_tests;
pub mod boot_clock;
mod bounded_read;
mod chain_files;
mod chain_gaps;
pub mod coinjoin;
mod coins;
pub mod compat;
mod contact_coverage;
mod context;
pub mod csv_export;
#[cfg(test)]
#[path = "../tests/common/device_auth.rs"]
mod device_auth;
mod dex_rows;
mod engine;
mod error;
mod events;
mod experimental;
#[cfg(test)]
mod failed_open_tests;
mod fees;
mod fork_marks;
mod fsutil;
mod gate;
mod gift_card_rows;
pub mod governance;
mod hand_over;
#[cfg(test)]
mod held_writes;
pub mod history;
mod history_ops;
mod home_pools;
mod input_authorization;
mod keys;
#[cfg(test)]
mod kill9;
mod labels;
pub mod masternode_keys;
pub mod masternodes;
#[cfg(test)]
mod mempool_sync_tests;
mod mined_records;
mod multiwallet;
mod network;
pub mod network_choice;
mod network_folders;
mod off_chain;
pub mod platform;
mod pump;
#[cfg(test)]
mod quit_lock_tests;
pub mod rates;
mod receive;
mod replay_record;
mod rescan_hold;
mod restore;
#[cfg(all(test, unix))]
mod restore_order_tests;
#[cfg(test)]
mod restore_tests;
mod scanned_before;
mod scanned_block;
mod seller_posts;
pub(crate) mod send;
mod session;
mod settled;
mod spv_watch;
mod standstill;
#[cfg(test)]
mod startup_list_tests;
mod status_recheck;
mod store;
mod store_repair;
pub mod store_upgrade;
pub mod sync;
mod trezor;
// Present only with the `test-support` feature, which the dev-dependencies
// of dwcli and dw-app and dwcli's `invitation-create-test` feature alone
// enable, in a debug build: never in a release or dist build (MG-03 D40,
// DP5-02 D18). The send path's broadcaster seam (`TxDraft::broadcaster`)
// is under the same gate.
#[cfg(all(debug_assertions, feature = "test-support"))]
#[doc(hidden)]
pub mod test_support;

// The regtest suite's CoinJoin-account funding (dwcli `mix-shield-test`,
// debug builds only).
#[cfg(all(debug_assertions, feature = "test-mix-shield"))]
#[doc(hidden)]
pub mod mix_shield_test;

/// A marker the release check reads (MG-04b r2-m4): `test_support` gives
/// it `SHARED_SEND_OVERRIDE`, so its presence shows whether the
/// sending override is compiled in.
#[doc(hidden)]
pub struct TestSupportProbe;

mod fork_restore;
mod restore_gate;
mod tools;
mod tx_actions;
mod unlisted;
#[cfg(test)]
mod unlisted_tests;
mod wallet_read;
mod wallets;
mod withhold;

pub use accounts::{ACCOUNT_GAP, AccountOf};
pub use backup::{BackupFailure, BackupInfo, BackupPolicy, OpensWith};
pub use coinjoin::CoinJoinFailure;
pub use coins::{CoinFence, CoinFilter, CoinInfo, DUST_PROTECTION_MAX};
pub use compat::{
    CompatFailure, CoreExportFormat, CoreMnemonicCompatibility, ExportReport, ExportWarning,
    ImportReport, KeyMaterial, P2pkOmission, WalletFileKind, inspect_wallet_file,
};
pub use dw_appdb::{BookPurpose, NoteImport, TaxCategory, TxNoteRow};
pub use dw_hw::{
    Error as HardwareError, Prompt as TrezorPromptKind, validate_message as validate_trezor_message,
};
pub use engine::{CloseRefused, Engine, EngineConfig};
pub use error::{EngineError, ShieldedHold, TASK_PANICKED, engine_poisoned};
pub use events::{
    ConnectStep, ConnectStepStatus, EngineEvent, EventSink, MoveProgressStatus, MoveStage,
    NoticeCode, PlatformChange,
};
pub use experimental::{ExperimentalFeature, ExperimentalOverrides};
pub use fees::{
    CoinSelectionSummary, FEE_TARGETS, FeePolicy, FeeSource, FeeTarget, MAX_BROADCAST_RATE_PER_KB,
    SummaryRecipient, SummaryRefusal, fee_policy,
};
pub use history::{
    AddressChain, DropCause, DropState, HistoryFilter, HistoryPage, HistoryQuery, HistorySort,
    TxCategory, TxDetail, TxDrop, TxInputDetail, TxOutputDetail, TxRecord, TxStatus, TxStatusKind,
    TxType, WatchOnlyFilter,
};
pub use home_pools::HomePools;
pub use keys::{CORE_COMPAT_LOOKAHEAD, ImportOptions, MAX_LOOKAHEAD, PaymentAuthentication};
pub use labels::{BookEntryInfo, LabelsFailure, MAX_TX_NOTE_CHARS};
pub use masternode_keys::{
    MasternodeFailure, MasternodeKeyInfo, MasternodeKeyRole, RevealedMasternodeKey,
};
pub use multiwallet::{AccountXpub, NetworkDataInfo, WalletLoadState, WatchOnlyOptions};
pub use network::DashNetwork;
pub use platform::{
    CREATED_HERE_BUDGET, DashPayStartup, PaymentSync, PlatformCadence, PlatformStatus,
    ProtocolCompatibility, SpvState, StartupStatus, SyncLoop, SyncLoopStatus,
};
pub use receive::{AddressFilter, AddressInfo, ReceivePool, ReceiveRequest};
pub use restore_gate::{RestoreStatus, RestoreWait};
pub use seller_posts::SellerPost;
pub use send::psbt::{PsbtAnalysis, PsbtFailure, PsbtOutputInfo, PsbtSignability};
pub use send::route::{
    ROUTE_REST, RouteAuto, RouteAutoRefusal, RoutePlan, RouteRecord, RouteSource, RouteState,
    RouteStep1, RouteView, Step1Evidence, Step1Running, route_finish_cap, route_in_flight,
    route_step2_fee,
};
pub use send::{
    BroadcastOutcome, ChangePolicy, CoinSource, ContactRecipient, FeeMode, MAX_TX_FEE,
    PaymentPayee, PaymentTerms, PreparedInput, PreparedOutput, PreparedSummary, PreparedTx,
    RECOMMENDED_FEE_PER_KB, Recipient, SMALL_CHANGE, SendFailure, TxDraft, TxEstimate,
};
pub use session::{CreatedWallet, NetworkSession, SessionOptions, WalletBalances, WalletId};
pub use sync::{
    DataCheck, PeerInfo, RescanFrom, ScanProgress, SyncPhase, SyncPhaseProgress, SyncSnapshot,
};
pub use tools::{
    BUILD_VERSION, ChainLockInfo, ENGINE_VERSION, EngineWarning, HistoryGap, MasternodeCount,
    NodeInfo, RescanProgress, USER_AGENT, WarningCode,
};
pub use tx_actions::{
    DroppedNotice, TxActionRefusal, TxDetailExtras, TxNotice, is_coinjoin_internal,
};
pub use unlisted::UnlistedWallet;
pub use wallets::{MAX_WALLET_NAME, WalletInfo};
pub use withhold::ExclusionReason;
