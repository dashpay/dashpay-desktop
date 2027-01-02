//! Engine events and the per-session hub that turns dash-spv and
//! platform-wallet callbacks into them.
//!
//! [`SessionHub`] is the session's in-memory state that callbacks update:
//! the sync tracker, the history store and each wallet's balance and sync
//! height. Callbacks only update that state and mark the event pump
//! ([`crate::pump`]); the pump task delivers `Sync`, `Balances` and
//! `HistoryChanged` at most 4 times a second per domain and always delivers
//! the last change of a burst (reviews H2, M4).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use dash_spv::EventHandler;
use dash_spv::SyncEvent;
use dash_spv::SyncProgress;
use dash_spv::network::NetworkEvent;
use dashcore::ephemerealdata::instant_lock::InstantLock;
use dashcore::{OutPoint, Transaction, Txid};
use key_wallet::account::AccountType;
use key_wallet::transaction_checking::TransactionContext;
use key_wallet::wallet::balance::WalletCoreBalance;
use key_wallet::wallet::managed_wallet_info::ManagedWalletInfo;
use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;
use platform_wallet::PlatformEventHandler;
use platform_wallet::changeset::BlockSpend;
use platform_wallet::events::WalletEvent;
use platform_wallet::manager::shielded_sync::{ShieldedSyncPassSummary, WalletShieldedOutcome};
use platform_wallet::spv::HeaderLookup;

use crate::history::{ForkRestorations, HistoryStore};
use crate::platform::unfinished_locks::LockKindId;
use crate::pump::{EventPump, NewTxs, PumpTarget, TxidSet};
use crate::returned_coins::{Look, Returned, Watched};
use crate::sync::{CHECK_QUIET, DataCheck, SyncSnapshot, SyncTracker};
use crate::tools::{RescanState, better_chainlock, count_masternodes};
use crate::{DashNetwork, WalletBalances, WalletId};

/// Engine → host signal. Events say *what changed*; hosts pull the data again
/// (DESIGN-opus §1.5 rule 4).
#[derive(Debug, Clone, PartialEq)]
pub enum EngineEvent {
    SessionOpened {
        network: DashNetwork,
    },
    SessionClosed {
        network: DashNetwork,
    },
    /// A wallet was registered, or keys were attached to a registered
    /// wallet. Hosts reload the wallet list.
    WalletCreated {
        network: DashNetwork,
        wallet_id: WalletId,
    },
    /// `remove_wallet` finished.
    WalletRemoved {
        network: DashNetwork,
        wallet_id: WalletId,
    },
    SpvStateChanged {
        network: DashNetwork,
        running: bool,
    },
    /// The sync snapshot changed (≤ 4 Hz, trailing edge kept).
    Sync {
        network: DashNetwork,
        snapshot: SyncSnapshot,
    },
    /// The wallet's balance buckets changed, or whether it is still
    /// catching up (`WalletBalances::catching_up`).
    Balances {
        network: DashNetwork,
        wallet_id: WalletId,
        balances: Option<WalletBalances>,
    },
    /// Transactions were added or changed status. Empty `txids` means
    /// "reload the whole history".
    HistoryChanged {
        network: DashNetwork,
        wallet_id: WalletId,
        txids: Vec<Txid>,
    },
    Notice {
        network: Option<DashNetwork>,
        code: NoticeCode,
        detail: String,
    },
    /// The vault of `network` changed lock state (created, unlocked,
    /// locked, encrypted).
    VaultLockState {
        network: DashNetwork,
        state: dw_vault::LockState,
    },
    /// Transactions of the wallet seen for the first time, batched over
    /// 100 ms as dash-qt batches its popups (QT-031…033). Never sent for
    /// status changes, so a transaction is named once: a payment seen in
    /// the mempool and then mined is in the batch of its mempool sighting
    /// only. One the wallet's own scan finds in an older block, not live,
    /// before that scan has reached the network's tip (a restore, a rescan,
    /// the catch-up after a start) is history and named in none
    /// (`WalletState::scanned_to_tip`, #1668). `catch_up`: SPV was not
    /// caught up when the batch was sent (dash-qt shows no popups during
    /// initial sync).
    NewTransactions {
        network: DashNetwork,
        wallet_id: WalletId,
        txids: Vec<Txid>,
        /// Those of `txids` learned live, in their order: first seen in the
        /// mempool or with an InstantSend lock (dash-spv relays both during
        /// sync too), or in a block at most two blocks (`LIVE_DEPTH`) below the
        /// network's best height when the block was processed. The others
        /// are in older blocks, or in one processed with no best height
        /// known, found once the wallet's scan had reached the tip.
        live: Vec<Txid>,
        catch_up: bool,
    },
    /// A wallet was loaded or unloaded (QT-101).
    WalletLoadChanged {
        network: DashNetwork,
        wallet_id: WalletId,
        loaded: bool,
    },
    /// M3 (QT-041…050): the wallet's mixing status, CoinJoin balances or
    /// progress changed. At most once a second per wallet (dash-qt's panel
    /// timer), trailing edge kept. Hosts re-query `coinjoin_status`.
    CoinJoin {
        network: DashNetwork,
        wallet_id: WalletId,
    },
    /// DashPay data of the wallet changed (DASHPAY §3.5): the changeset tap
    /// saw the library store it. At most 4 times a second, trailing edge
    /// kept; hosts re-query the domain `change` names.
    Platform {
        network: DashNetwork,
        wallet_id: WalletId,
        change: PlatformChange,
    },
    MoveProgress {
        network: DashNetwork,
        wallet_id: WalletId,
        progress_id: u32,
        stage: MoveStage,
        status: MoveProgressStatus,
        /// Whether [`crate::DashPay::cancel_move_check`] may still end it:
        /// `false` from the moment its grant is spent, whatever the stage.
        can_cancel: bool,
    },
    /// App Connect approval progress: emitted as `app_connect_approve` (or
    /// `app_connect_retry_send`) enters and finishes each step
    /// (`Keys` -> `Confirm` -> `Send`).
    AppConnectProgress {
        network: DashNetwork,
        wallet_id: WalletId,
        request: String,
        step: ConnectStep,
        status: ConnectStepStatus,
    },
    /// DashPay news for the OS notifier (DP2-05): journal rows of the
    /// identity that this session added unread and that notify: never
    /// catch-up, our own accept or name, or a payment (the
    /// `NewTransactions` notice covers it). On the `Platform` clock (≤ 4 Hz, trailing edge kept),
    /// at most [`crate::platform::MAX_NEWS`] per event in arrival order,
    /// `more` counting the rest. Public data only: ids, kinds, a label, a
    /// request time or a txid; no alias, note or amount.
    DashPayNews {
        network: DashNetwork,
        wallet_id: WalletId,
        identity: String,
        events: Vec<crate::platform::DashPayEvent>,
        more: u32,
    },
    /// MG-03 (mn-engine §6): a masternode of interest (the wallets' own or
    /// a tracked one) changed in the list, or a track, label or key
    /// changed. At most once a second, trailing edge kept; hosts re-read
    /// what they show. Engine-side until E0-13 binds the facade.
    Masternodes {
        network: DashNetwork,
    },
    /// E0-04 §16.7, engine-side until E0-13: a lease's view changed.
    LeaseChanged {
        network: DashNetwork,
        lease: crate::platform::LeaseView,
    },
    /// E0-04 §16.7, engine-side until E0-13: a lock's drain is running, or
    /// it is done with its report.
    LockProgress {
        network: DashNetwork,
        phase: crate::platform::LockPhase,
    },
    /// E0-04 §16.7, engine-side until E0-13: a provisional outcome settled.
    DispatchResolved {
        network: DashNetwork,
        resolved: crate::platform::DispatchResolved,
    },
    /// MG-02 (mg-engine §5): the governance store, the sync state or the
    /// masternode list's voting keys changed. At most once a second,
    /// trailing edge kept; hosts re-read what they show. Bound for the Tauri
    /// host (BL-232); dw-ffi withholds it (MG-02 D95).
    Governance {
        network: DashNetwork,
    },
    /// MP-01 (rates-engine §5): the rates view changed (a fetch, a setting,
    /// a price turning stale or expiring, a mainnet network opened or
    /// closed). Not a network's: prices are the engine's. Hosts re-read
    /// `Rates::status`. dw-ffi withholds it.
    Rates,
    /// An automatic backup was written (QT-116): hosts re-read the
    /// automatic backups and their failures. dw-ffi withholds it.
    Backups {
        network: DashNetwork,
    },
}

impl EngineEvent {
    /// Variants the frozen bindings do not carry yet (E0-04 §13): dw-ffi
    /// drops them until E0-13 forwards them.
    pub fn engine_side(&self) -> bool {
        match self {
            Self::Platform { .. }
            | Self::MoveProgress { .. }
            | Self::AppConnectProgress { .. }
            | Self::Masternodes { .. }
            | Self::DashPayNews { .. }
            | Self::LeaseChanged { .. }
            | Self::LockProgress { .. }
            | Self::DispatchResolved { .. }
            | Self::Governance { .. }
            | Self::Rates
            | Self::Backups { .. } => true,
            Self::Notice { code, .. } => code.engine_side(),
            _ => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum MoveStage {
    CheckTransfer,
    CoreAssetLock,
    ConfirmCoreLock,
    ShieldedProof,
    BuildPlatformWithdrawal,
    PlatformSubmission,
    ConfirmPlatformWithdrawal,
    CreditPlatform,
    RefreshShielded,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MoveProgressStatus {
    Running,
    Done,
    Pending,
    Failed { code: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ConnectStep {
    Keys,
    Confirm,
    Send,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectStepStatus {
    Active,
    Done,
}

/// The domain of an [`EngineEvent::Platform`] signal (DASHPAY §3.5).
/// Identities are Base58; `draft` is the registration's id, `None` for an
/// asset lock no registration row names (a top-up).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PlatformChange {
    /// Identities, their keys, profiles or names. Contact views re-query
    /// on it too: contact profiles ride the identity snapshots.
    Identities,
    /// The identity's contacts, requests, contact accounts or ignored
    /// senders.
    Contacts { identity: String },
    /// A tracked asset lock.
    Registration { draft: Option<String> },
    /// The identity's DashPay payments.
    Payments { identity: String },
    /// The DPNS name states (the username marketplace).
    Names,
    /// The identity's notifications feed or unread count (DP2-05).
    Events { identity: String },
    /// The wallet's DashPay bring-up outcome, or the identity it named
    /// (`dashpay_startup`, and with it `DashPay::status`; BL-153).
    Startup,
    /// The wallet's Platform-address balances or their activity (a sync
    /// pass changed them, or a move to Core was recorded or settled).
    PlatformAddresses,
    /// The wallet's shielded account: a sync pass, its balance or its
    /// activity (m4 §2.13); hosts re-query `shielded_status` and
    /// `shielded_history`.
    Shielded,
}

/// Non-fatal conditions the UI may surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeCode {
    /// The trusted quorum service could not be reached; Platform proof
    /// verification retries lazily.
    PlatformContextUnavailable,
    /// dash-spv reported a fatal sync error.
    SpvError,
    /// Session shutdown left a worker running (see the detail text).
    UncleanShutdown,
    /// SPV made no progress for 45 s while not caught up (IOS-023). The
    /// engine owns this rule and sends one notice per stall; the host may
    /// offer `rotate_peers`.
    SyncStalled,
    /// An automatic wallet backup failed (QT-116); the detail names the
    /// wallet and the cause. A backup skipped because the data key is not
    /// available is not a failure.
    BackupFailed,
    /// No longer sent: since E0-04 DEC-134 `remove_wallet` fails closed
    /// when it cannot delete the seed, and returns that error instead. Kept
    /// because the frozen bindings carry it.
    WalletSecretNotDeleted,
    /// A wallet's DashPay bring-up ended short of settled (DASHPAY §3.7):
    /// SPV started anyway, and the DIP-15 rescan or a later start finishes
    /// the work. The detail names the wallet and its `StartupStatus`; hosts
    /// read `dashpay_startup`.
    DashPayStartupIncomplete,
    /// A tracked asset-lock row has no dispatch record (unknown
    /// provenance): it is kept and not sent (E0-04 §6.5). Engine-side.
    DispatchRecordMissing,
    /// A hand-off ran outside any dispatch scope, an engine bug; it was not
    /// sent (E0-04 §5.4, H7). Engine-side.
    UnscopedDispatch,
    /// The dispatch journal cannot be opened or is newer than this build:
    /// leased hand-offs are refused (E0-04 §6.4). Engine-side.
    DispatchJournalUnavailable,
    /// SPV and the trusted quorum service disagree on a quorum key (DASHPAY
    /// §2.2 rule 4): every proof citing it is refused with
    /// `platform.trust_mismatch`. Once per quorum and session; the detail
    /// names the quorum. Engine-side.
    PlatformTrustMismatch,
    /// At the session's open, a Dash Core export that did not end had left
    /// its staging file, which holds keys unencrypted; it was deleted. The
    /// detail is its path.
    ExportStagingDeleted,
    /// As [`Self::ExportStagingDeleted`], but the file could not be
    /// deleted: the detail is its path, for the user to delete. Sent again
    /// at each open until a delete succeeds.
    ExportStagingNotDeleted,
    /// The stored chain data had empty places a wallet had been scanned past
    /// (`chain_gaps`): it is scanned again from there. Engine-side.
    BlocksMissed,
}

impl NoticeCode {
    /// Codes the frozen bindings do not carry yet (E0-04 §16.8, E0-05).
    pub fn engine_side(self) -> bool {
        matches!(
            self,
            Self::DashPayStartupIncomplete
                | Self::DispatchRecordMissing
                | Self::UnscopedDispatch
                | Self::DispatchJournalUnavailable
                | Self::PlatformTrustMismatch
                | Self::BlocksMissed
        )
    }
}

/// Receives engine events. Called from engine threads; must not block.
pub trait EventSink: Send + Sync + 'static {
    fn emit(&self, event: EngineEvent);
}

/// How far below the network's best height a block's transactions are
/// still learned live (`EngineEvent::NewTransactions::live`): the block at
/// the tip, and the two before it for a tip that moved while the block was
/// processed.
pub(crate) const LIVE_DEPTH: u32 = 2;

/// What a wallet's CoinJoin status was computed at (`coinjoin.rs`): its
/// tip once scanned to the network's, and its balance.
pub(crate) type CoinMark = (Option<u32>, WalletCoreBalance);

/// Whether a transaction first seen in `context` is learned live, the
/// network's best height being `network_tip`. A block above that height is
/// not: the reading is behind, and may be a whole scan behind.
pub(crate) fn learned_live(context: &TransactionContext, network_tip: Option<u32>) -> bool {
    match context {
        TransactionContext::Mempool | TransactionContext::InstantSend(_) => true,
        TransactionContext::InBlock(block) | TransactionContext::InChainLockedBlock(block) => {
            network_tip
                .and_then(|tip| tip.checked_sub(block.height()))
                .is_some_and(|depth| depth <= LIVE_DEPTH)
        }
    }
}

pub(crate) fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Balance and scan state of one wallet, kept from wallet events so the
/// synchronous calls never wait for the wallet-manager lock.
#[derive(Debug, Clone, Default)]
pub(crate) struct WalletState {
    pub birth_height: u32,
    /// Filter-scan checkpoint (`synced_height`).
    pub synced_height: u32,
    /// Best processed block (`last_processed_height`).
    pub processed_height: u32,
    /// The height up to which the wallet's events, in their order, have told that every block
    /// is read.
    pub heard_height: Option<u32>,
    /// The wallet's `account_generation` when it was read for the first time: another one says
    /// that its height was lowered since, or an account added.
    pub first_generation: Option<u64>,
    /// The store dropped the blocks above the first height, and had read up to the second before:
    /// no height told counts above the first, until one above the second is.
    pub cut: Option<(u32, u32)>,
    pub balance: WalletCoreBalance,
    /// Latest balance per account.
    pub accounts: BTreeMap<AccountType, WalletCoreBalance>,
    /// Fully mixed CoinJoin balance by the QT-043 rule, once the CoinJoin
    /// view of the wallet was computed (`coinjoin.rs`).
    pub fully_mixed: Option<u64>,
    /// The highest filter checkpoint seen (lowered only by a fork): a
    /// replay that rewound the checkpoint is done once it is back here.
    pub scan_target: u32,
    /// The filter checkpoint at which the scan last reached the network's
    /// best height (at most `LIVE_DEPTH` below it), if it has since the hub
    /// first heard of the wallet.
    pub tip_checkpoint: Option<u32>,
    /// The checkpoint a replay `cancel_rescan` stopped had reached: what it
    /// re-credited above it stays in memory (and stored) until a rewind to
    /// it or below replays those blocks (`note_rewind`). Its replay record
    /// keeps the hold across a restart (`crate::replay_record`).
    pub replay_cancelled: Option<u32>,
    /// What the restore holds keep out of the spendable and displayed
    /// pending balances (`restore_gate`, H1).
    pub restore_held: crate::restore_gate::RestoreHeld,
    /// The wallet is being opened and its stored replay not yet resumed:
    /// spends wait (`NetworkSession::load_wallet`).
    pub loading: bool,
    /// The height of the last truncation the hub found in key-wallet
    /// ([`SessionHub::detect_truncation`]) and has not yet heard the
    /// `ChainTruncated` event of: the event at this height, or one above
    /// it that would lower nothing, is that truncation's, heard late.
    pub detected: Option<u32>,
    /// What the wallet's drops hold, summed, the held coins of unknown
    /// value, and whether one awaits what spends it
    /// (`NetworkSession::refresh_held`).
    pub held: (u64, u32, bool),
    /// The share of the excluded coins (`crate::withhold`) in `balance`
    /// and `accounts`, read with them from the manager. An event's
    /// snapshot keeps the last one until the manager is read again.
    pub excluded: crate::withhold::Excluded,
    /// The amount of coins that are free again and that the store does not tell of yet
    /// (`crate::returned_coins`): in the total, and not spendable.
    pub late: u64,
    /// A block at or below the processed height came again: key-wallet may
    /// hold coins a spender it pruned spends
    /// (`crate::withhold::spent_in_block`), so no event's snapshot is
    /// applied until the balances are read again.
    pub reread_due: bool,
}

impl WalletState {
    /// Whether spends wait for a replay at filter checkpoint `checkpoint`
    /// (`NetworkSession::replay_guard`).
    pub fn replaying_at(&self, checkpoint: u32) -> bool {
        checkpoint < self.scan_target || self.replay_cancelled.is_some() || self.loading
    }

    /// The engine rewound the checkpoint to `checkpoint`; the live check
    /// holds spends from there to the target.
    pub fn note_rewind(&mut self, checkpoint: u32) {
        if self
            .replay_cancelled
            .is_some_and(|reached| checkpoint <= reached)
        {
            self.replay_cancelled = None;
        }
    }

    /// The height up to which every block was read before the event that is handled now, or a
    /// lower one.
    pub(crate) fn heard_to(&self) -> u32 {
        let before = self.synced_height.saturating_sub(1);
        let heard = self
            .heard_height
            .map_or(before, |height| height.min(self.synced_height));
        self.cut.map_or(heard, |(height, _)| heard.min(height))
    }

    /// key-wallet's fields of `read` (`refresh_wallet_state`), merged
    /// under the hub's lock: the target and the cancel hold stay this
    /// state's, so an advance or a fork applied since the read stands.
    pub fn take_core(&mut self, read: WalletState) {
        self.note_rewind(read.synced_height);
        *self = WalletState {
            scan_target: self.scan_target.max(read.synced_height),
            tip_checkpoint: self.tip_checkpoint,
            replay_cancelled: self.replay_cancelled,
            loading: self.loading,
            fully_mixed: self.fully_mixed,
            detected: self.detected,
            held: self.held,
            restore_held: self.restore_held,
            late: self.late,
            cut: self.cut,
            first_generation: self.first_generation.or(read.first_generation),
            // No event is told before the wallet is read for the first time.
            heard_height: self.heard_height.or(Some(read.synced_height)),
            ..read
        };
    }

    /// The scan reached the network's tip and was not rewound below that
    /// checkpoint since. Before, it is catching up (a restore, a rescan, the
    /// catch-up after a start): what it finds in an older block is history,
    /// not news (`EngineEvent::NewTransactions`).
    pub fn scanned_to_tip(&self) -> bool {
        self.tip_checkpoint.is_some_and(|c| self.synced_height >= c)
    }

    /// The scan has not processed the birth block yet (review M-3): the
    /// balance holds what the wallet has seen so far, which can miss coins
    /// in blocks not scanned yet.
    pub fn catching_up(&self) -> bool {
        self.synced_height == 0 || self.synced_height < self.birth_height
    }

    /// The balance known so far: confirmed coins the scan found, and the
    /// mempool and InstantSend payments seen while it runs.
    pub fn balances(&self) -> WalletBalances {
        use crate::withhold::Excluded;
        let b = Excluded::subtract(&self.balance, Some(&self.excluded.shown_out()));
        let unproven = self.excluded.unproven_trust.min(b.confirmed());
        let b = WalletCoreBalance::new(
            b.confirmed() - unproven,
            b.unconfirmed().saturating_add(unproven),
            b.immature(),
            b.locked(),
        );
        // Before the CoinJoin view is computed: the CoinJoin accounts'
        // spendable balance (an upper bound of the fully mixed one).
        let coinjoin = if self.excluded.fork_restores_unknown {
            0
        } else {
            self.fully_mixed.unwrap_or_else(|| {
                self.accounts
                    .iter()
                    .filter(|(t, _)| matches!(t, AccountType::CoinJoin { .. }))
                    .map(|(t, b)| Excluded::subtract(b, Some(&self.excluded.account_shown_out(t))))
                    .map(|b| b.confirmed().saturating_add(b.unconfirmed()))
                    .sum()
            })
        };
        let held_confirmed = self.restore_held.confirmed.min(b.confirmed());
        let held_unconfirmed = self.restore_held.unconfirmed.min(b.unconfirmed());
        WalletBalances {
            confirmed: b.confirmed() - held_confirmed,
            unconfirmed: b.unconfirmed().saturating_add(held_confirmed),
            restore_held: held_confirmed.saturating_add(held_unconfirmed),
            immature: b.immature(),
            locked: b.locked(),
            total: b.total().saturating_add(self.late),
            coinjoin,
            withheld: self.excluded.pending,
            catching_up: self.catching_up(),
            held_unfinished: self.held.0,
            held_unvalued: self.held.1,
            held_awaiting: self.held.2,
        }
    }

    /// Best height the wallet has seen, used as the tip for confirmations.
    pub fn tip(&self) -> u32 {
        self.processed_height.max(self.synced_height)
    }
}

/// Tests: moves key-wallet's filter checkpoint to `height`, as a commit
/// of dash-spv's filter batch does (its processed height rises with it,
/// filters/manager.rs:628-634 at 8e7ad2c1) or a rewind does (it stays).
#[cfg(test)]
pub(crate) fn set_checkpoint(
    core: &mut key_wallet::wallet::managed_wallet_info::ManagedWalletInfo,
    height: u32,
) {
    use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;
    core.update_synced_height(height);
    process_to(core, height);
}

/// Tests: key-wallet processed a block at `height`, as before its
/// `BlockProcessed` event (process_block.rs:620-626 at 8e7ad2c1).
#[cfg(test)]
pub(crate) fn process_to(
    core: &mut key_wallet::wallet::managed_wallet_info::ManagedWalletInfo,
    height: u32,
) {
    use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;
    if height > core.last_processed_height() {
        core.update_last_processed_height(height);
    }
}

/// What a fork truncation dropped ([`SessionHub::apply_truncation`]).
#[derive(Clone, Copy)]
pub(crate) struct Truncated<'a> {
    /// Transactions recorded in blocks above the height, gone.
    pub removed: &'a [Txid],
    /// InstantSend-locked transactions recorded in blocks above the
    /// height, out of a block now.
    pub unconfirmed: &'a [Txid],
    /// Transactions recorded out of a block without InstantSend evidence.
    pub unlocked: &'a [Txid],
    pub restored: ForkRestorations<'a>,
    /// A check proved this fork though key-wallet's processed height did
    /// not drop below the hub's: the replacement chain regained it first.
    pub regained: bool,
}

/// Display name and creation time of a wallet (dw-appdb `wallets`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WalletName {
    pub name: String,
    /// User-set custom name, when explicitly chosen; `None` when unnamed or cleared.
    pub custom_name: Option<String>,
    pub created_at: Option<u64>,
    /// Position in the order wallets were added (ties within a second).
    pub order: u64,
}

/// How old a transaction may be to be stamped with the current price
/// (MP-01; Android's rule).
const STAMP_MAX_AGE: u64 = 3 * 3600;

/// Records the news of a wallet's event stream in its sweep rows: whether
/// any changed, `None` when the rows could not be written
/// (`coinjoin::write_beaten`, `coinjoin::delete_beaten_above`).
pub(crate) type SweepNewsHook =
    Box<dyn Fn(WalletId, crate::coinjoin::SweepNews<'_>) -> Option<bool> + Send + Sync>;

/// What the SPV header chain holds at a height (`SpvRuntime::header_hash_at`).
pub(crate) type HeaderSource =
    Arc<dyn Fn(u32) -> futures_util::future::BoxFuture<'static, HeaderLookup> + Send + Sync>;

/// What drops the history's transactions built on a sweep's: the wallet
/// and what the sweep dropped that can never confirm (`tx_actions`, #739).
pub(crate) type SweptDead = dyn Fn(WalletId, u64, crate::tx_actions::Dead) + Send + Sync;

/// What checks the history's pending spends of new transactions' outputs
/// for unsigned claims: the wallet and the new txids (`tx_actions`, #739).
pub(crate) type Funded = dyn Fn(WalletId, BTreeSet<Txid>) + Send + Sync;

/// A hub set's guard; a poisoned one still holds its last state.
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The coins of a payment that may still go through ([`SessionHub::hold_sent`]).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct HeldSend {
    pub coins: BTreeSet<OutPoint>,
    /// They are held until the next start, whatever becomes of it.
    pub until_a_start: bool,
    /// They are held until the payment is known to be over for good ([`Self::over`]).
    pub until_over: bool,
    /// A final block has another payment of one of them
    /// (`crate::history::WalletHistory::lost_for_good`).
    pub over: bool,
    /// The height of the lowest block with another payment of one of them: not held while the
    /// chain has that.
    pub beaten: Option<u32>,
}

impl HeldSend {
    /// Until the next start.
    pub(crate) fn until_a_start(coins: BTreeSet<OutPoint>) -> Self {
        Self {
            coins,
            until_a_start: true,
            ..Self::default()
        }
    }

    /// Until the payment can't go through any more for good.
    pub(crate) fn until_over(coins: BTreeSet<OutPoint>) -> Self {
        Self {
            coins,
            until_over: true,
            ..Self::default()
        }
    }

    /// The lowest height of `spends` at which another payment than `txid` has one of the coins.
    pub(crate) fn beaten_by(&self, txid: &Txid, spends: &[BlockSpend]) -> Option<u32> {
        (spends.iter())
            .filter(|s| s.spender_txid != *txid && self.coins.contains(&s.outpoint))
            .map(|s| s.height)
            .min()
    }
}

/// Notes the blocks of a wallet's payouts to contacts.
type PayoutBlocks = Box<dyn Fn(WalletId, Vec<crate::platform::PaidInBlock>) + Send + Sync>;

/// Claims the coins of a wallet's payments a fork took out of their block, above a height.
type ReplacedClaims = Box<dyn Fn(WalletId, Option<u32>) + Send + Sync>;

/// In-memory state of one session, updated from SPV and wallet callbacks.
pub(crate) struct SessionHub {
    pub network: DashNetwork,
    pub sink: Arc<dyn EventSink>,
    pub tracker: Mutex<SyncTracker>,
    pub pump: EventPump,
    pub history: HistoryStore,
    /// The session's app database, once the session is open and until it
    /// closes: a sweep drops the sent marks of the payments it removed.
    pub appdb: std::sync::OnceLock<std::sync::Weak<dw_appdb::AppDb>>,
    pub wallets: RwLock<BTreeMap<WalletId, WalletState>>,
    pub names: RwLock<HashMap<WalletId, WalletName>>,
    /// The rescan the engine started, until it finishes or is cancelled.
    pub rescan: Mutex<Option<RescanState>>,
    /// Height and block hash of the best ChainLock any wallet applied.
    pub chainlock: Mutex<Option<(u32, dashcore::BlockHash)>>,
    /// When this session last handed a transaction to the network (send or
    /// resend), UNIX seconds.
    pub announced: Mutex<HashMap<Txid, u64>>,
    /// The quorum provider, told when the masternode phase is done.
    pub trust: OnceLock<Arc<crate::platform::trust::TrustProvider>>,
    /// The engine's prices (MP-01): a mainnet session stamps the
    /// transactions it first sees with the fresh price (rates-engine §6).
    rates: OnceLock<std::sync::Weak<crate::rates::RatesHub>>,
    /// The lease table: its catch-up runs on each SPV peers 0 → >0
    /// transition (E0-04 H6 part 2), and its dispatch fence hears the
    /// wallet's positive network evidence (BL-76, [`Self::note_seen`]).
    leases: std::sync::OnceLock<std::sync::Weak<crate::platform::lease::LeaseTable>>,
    /// Starts the duplicate-coin reconcile of a wallet after its block
    /// events (`restore`); unset in hub-only tests.
    reconcile: OnceLock<Box<dyn Fn(WalletId) + Send + Sync>>,
    /// The wallets with a reconcile started and not yet running.
    reconcile_pending: Mutex<HashSet<WalletId>>,
    /// Drains the drops that waited for another wallet's open once a wallet
    /// is unloaded or forgotten (`tx_actions`, #818 S1); unset in hub-only
    /// tests.
    drain_drops: OnceLock<Box<dyn Fn() + Send + Sync>>,
    /// Drops what the history built on a sweep's transactions
    /// (`tx_actions`, #739); unset in hub-only tests.
    swept_dead: OnceLock<Box<SweptDead>>,
    /// Drops the history's pending spends a new transaction shows its
    /// coin's owner never signed (`tx_actions`, #739); unset in hub-only
    /// tests.
    funded: OnceLock<Box<Funded>>,
    /// Runs on each SPV peers 0 -> >0 transition: the recorded sweep
    /// chunks are sent again (`coinjoin`); unset in hub-only tests.
    peers_up: OnceLock<Box<dyn Fn() + Send + Sync>>,
    accepted: OnceLock<Box<dyn Fn(Txid, u64) + Send + Sync>>,
    look_again: Mutex<HashSet<(WalletId, u32)>>,
    /// The wallets whose balances a funding's temporary locks lower
    /// ([`Self::hold_balance`]).
    balance_held: Mutex<HashSet<WalletId>>,
    /// The wallets whose abandoned asset locks miss evidence (`crate::settled`).
    pub(crate) awaits_evidence: crate::settled::AwaitsEvidence,
    /// Reads a wallet's balances again from the manager, after the event
    /// being applied (`update_balance`).
    balance_reread: OnceLock<Box<dyn Fn(WalletId) + Send + Sync>>,
    /// Claims the coins of payments a fork took out of their block, and reads
    /// the balances again.
    replaced_claims: OnceLock<ReplacedClaims>,
    payout_blocks: OnceLock<PayoutBlocks>,
    /// Sweeps a redelivered payment a ChainLock defeat abandoned, before
    /// its balance is published (#1225).
    defeat_resweep: OnceLock<Box<dyn Fn(WalletId, Txid) + Send + Sync>>,
    /// Refreshes the held report of every loaded wallet whose drops hold a
    /// coin: a lock key-wallet heard is noted before a restart forgets it
    /// (#749, Q81c C1).
    held_refresh: OnceLock<Box<dyn Fn() + Send + Sync>>,
    /// A held refresh was started and has not begun reading yet: another
    /// request is covered by it.
    pub(crate) held_refresh_queued: std::sync::atomic::AtomicBool,
    /// Tests: the balance rereads spawned and not yet done.
    #[cfg(test)]
    rereads_running: Arc<std::sync::atomic::AtomicUsize>,
    /// Chooses the spend claims of the wallets again that learned of an
    /// InstantSend lock no event of theirs named, and stores the lock for
    /// them ([`Self::fan_out_lock`]); unset in hub-only tests.
    lock_rerun: OnceLock<Box<LockRerun>>,
    lock_store: OnceLock<std::sync::Weak<crate::store::WalletStore>>,
    lock_events: Mutex<LockEvents>,
    #[cfg(test)]
    pub(crate) lock_retry_millis: std::sync::atomic::AtomicU64,
    /// Records a beaten sweep chunk or a truncation in the sweep rows;
    /// unset in hub-only tests.
    sweep_news: OnceLock<SweepNewsHook>,
    /// The wallets whose sweep rows a truncation could not update: their
    /// rows are checked against the header chain on their next event.
    sweep_retry_due: Mutex<HashSet<WalletId>>,
    drop_registrations: Mutex<HashMap<WalletId, u64>>,
    /// Checks a wallet's sweep rows again (`coinjoin` prune); unset in
    /// hub-only tests.
    sweep_retry: OnceLock<Box<dyn Fn(WalletId) + Send + Sync>>,
    /// The SPV header chain ([`HeaderSource`]); unset, no header answers.
    headers: RwLock<Option<HeaderSource>>,
    /// The last header tip a progress report gave: a lower one (a fork
    /// truncated the header chain, or Rebuild Index) checks every wallet
    /// for a truncation ([`Self::detect_truncation`]).
    header_tip: Mutex<Option<u32>>,
    /// A scan moved on, or the sync did (`crate::scanned_block`).
    pub(crate) scan_moved: Arc<tokio::sync::Notify>,
    /// Payments whose own block a wallet's ChainLock named, by wallet:
    /// their sent marks go at the next history flush.
    final_sends: Mutex<Vec<(WalletId, Vec<Txid>)>>,
    /// The running shielded pass's tree progress (`checked`, `total`), from
    /// its latest batch; cleared when the pass ends.
    shielded_scan: Mutex<Option<(u64, u64)>>,
    /// The batches shielded passes committed to the tree, this session.
    shielded_batches: std::sync::atomic::AtomicU64,
    /// When the last of them came.
    shielded_batch_at: Mutex<Option<tokio::time::Instant>>,
    /// Tests: run once, by the next batch a shielded pass commits.
    #[cfg(test)]
    pub(crate) shielded_batch_probe: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    /// The wallets a shielded pass has synced this session: the first one
    /// establishes the account, which hosts hear even when it found nothing.
    shielded_synced: Mutex<HashSet<WalletId>>,
    /// The wallets whose last shielded pass failed, until one succeeds.
    shielded_failed: Mutex<HashMap<WalletId, Option<&'static str>>>,
    /// The background checks of restored transfers, and what their proved
    /// reads showed in this session (`unfinished_auto`).
    pub(crate) auto_checks: crate::platform::unfinished_auto::AutoChecks,
    /// What each wallet's Platform addresses held at its last pass, in
    /// credits.
    platform_credits: Mutex<HashMap<WalletId, u64>>,
    /// The wallets a status read found ready (a ledger restored from the
    /// store), before any pass of this session scanned them.
    shielded_ready: Mutex<HashSet<WalletId>>,
    /// The wallets a status read found a Shielded balance of whose notes
    /// could not be marked as found.
    shielded_unmarked: Mutex<HashSet<WalletId>>,
    /// Each wallet's last Platform-address pass of this session; absent
    /// (pending) until a pass ran for it.
    platform_addresses: Mutex<HashMap<WalletId, crate::platform::AddressSync>>,
    /// The children of payments key-wallet's conflict sweep took, which it
    /// holds no record of, by wallet, each set with its winner and the
    /// swept payments, and the truncations applied when it was queued:
    /// dropped at the next reconcile (#170 case 4), unless a truncation
    /// came since (#891).
    dead_children: Mutex<Vec<DeadChildren>>,
    /// The invalid verdicts of each unloaded wallet's history at its
    /// unload (`crate::withhold`): another wallet's outputs of those
    /// payments stay out until the wallet's history loads again.
    pub(crate) retired_invalid: Mutex<HashMap<WalletId, BTreeSet<Txid>>>,
    /// The drops that wait, by wallet: for another wallet's open (#818,
    /// S1), or, with no recheck, for key-wallet's risen height to be read
    /// again (#891). Each with its detection's evidence and what it was
    /// found at: taken at the wallet's next drop, which an open's end
    /// runs.
    deferred_drops: Mutex<Vec<(WalletId, DropTake, crate::tx_actions::DeadWork)>>,
    /// The beaten payments whose rechecks ran out while only the proof of
    /// their winner's block was missing, by wallet and root: rechecked with
    /// their detection's evidence at the wallet's next drop, which an
    /// applied ChainLock reaching the block starts (#818, Q99). This
    /// session's only.
    carried_drops: Mutex<BTreeMap<(WalletId, Txid), CarriedDrop>>,
    /// The coins each wallet's drops hold for good, as its open read them
    /// (`tx_actions::finish_marked_abandons`): claimed at its load.
    dropped_holds: Mutex<crate::tx_actions::DroppedHolds>,
    /// Of `dropped_holds`, those an open read: held across a restart, so
    /// a lock on the coin may have been heard before it and lost. Never
    /// released this session.
    carried_holds: Mutex<crate::tx_actions::DroppedHolds>,
    /// The inputs of each verified InstantSend lock heard on the network
    /// that spends a coin the drops hold, whether or not key-wallet hears
    /// it: the held report notes the lock on those coins (#749).
    held_locks: Mutex<HashMap<Txid, BTreeSet<dashcore::OutPoint>>>,
    /// The lowest height a fork truncated each wallet to since its held
    /// report last ran (`NetworkSession::refresh_held`): the spend notes
    /// above it that are not final go.
    held_forks: Mutex<HashMap<WalletId, u32>>,
    /// Coins given back by a sweep while the current client's retry map exists.
    rebroadcast_holds: Mutex<Option<HashMap<WalletId, BTreeSet<dashcore::OutPoint>>>>,
    /// The coins of each payment sent again after an abandon, or on its way at a start that
    /// does not claim them. platform-wallet keeps those of the first for a payment key-wallet
    /// does not hear of, until the wallet is loaded again.
    held_sends: Mutex<HashMap<WalletId, HashMap<Txid, HeldSend>>>,
    /// Each wallet's coins that are free again and that it doesn't have yet.
    returned: Mutex<HashMap<WalletId, Returned>>,
    /// Taken while a wallet's amount of these is worked out and noted: a later one is never
    /// overwritten by an older.
    late_turn: Mutex<()>,
    /// The coins that a replay is for, and whether the wallet has each, held. Those it lacks stay
    /// named: that is done once.
    held_again: Mutex<HashMap<WalletId, BTreeMap<OutPoint, bool>>>,
    /// Tests: the store does not read when it is asked for them.
    #[cfg(test)]
    pub(crate) returned_unread: std::sync::atomic::AtomicBool,
    /// Tests: the scan can't be lowered for their replay.
    #[cfg(test)]
    pub(crate) returned_stays: std::sync::atomic::AtomicBool,
    /// Tests: the longest time a wallet was locked to take them in.
    #[cfg(test)]
    pub(crate) returned_locked_for: Mutex<std::time::Duration>,
    /// Held through each drop of dead transactions
    /// (`NetworkSession::drop_dead`).
    pub(crate) drop_gate: tokio::sync::Mutex<()>,
    /// The restored mark's money gate and its holds (`restore_gate`).
    pub(crate) restore: crate::restore_gate::RestoreGate,
    /// Tests: the sweep row checks started, to wait for.
    #[cfg(test)]
    pub(crate) sweep_checks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    /// Tests: the reconciles started, to wait for.
    #[cfg(test)]
    pub(crate) reconciles: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    /// Tests: the deferred-drop drains a wallet close or removal started,
    /// to wait for. The drain takes the waiting drops out and may put them
    /// back; a read in between sees none (#1216).
    #[cfg(test)]
    pub(crate) drains: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    /// Tests: the claim choices a lock started again, to wait for.
    #[cfg(test)]
    pub(crate) lock_reruns: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    /// The session's replay records, told of each fork truncation.
    replay: OnceLock<std::sync::Weak<crate::replay_record::ReplayRecords>>,
    /// Tests: holds the next first-seen write before it runs.
    #[cfg(test)]
    pub(crate) pause_seen: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// Tests: holds the next wallet open before its replay is resumed.
    #[cfg(test)]
    pub(crate) pause_load: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// Tests: a comparison of a wallet's blocks waits before it notes what it
    /// found.
    #[cfg(test)]
    pub(crate) pause_comparison: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// Tests: a payment stops once its coins were looked at, before the library is
    /// entered.
    #[cfg(test)]
    pub(crate) pause_hand_off: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// Tests: holds the next hand-over before it looks for payments that are being
    /// sent from the Shielded balance.
    #[cfg(test)]
    pub(crate) pause_hand_over: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// Tests: holds the next payment that waits for such a one
    /// (`open_sends::after_sends`).
    #[cfg(test)]
    pub(crate) pause_after_sends: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// Tests: holds the next wallet close just before the hub lets it go.
    #[cfg(test)]
    pub(crate) pause_unload: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// Tests: runs once, when a load or watch-only import has published a
    /// wallet and before it widens the wallet's pools.
    #[cfg(test)]
    pub(crate) on_published: Mutex<Option<PublishedHook>>,
    /// Tests: holds the next wallet open before its spend claims are set.
    #[cfg(test)]
    pub(crate) pause_claims: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// Tests: holds the next spend-claim restore before it takes the
    /// wallet manager's write lock.
    #[cfg(test)]
    pub(crate) pause_spend_claims: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// Tests: holds the next history load once it has read the stored
    /// records, before it reads the wallet.
    #[cfg(test)]
    pub(crate) pause_history: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// Tests: the next history load fails to list the stored records.
    #[cfg(test)]
    pub(crate) fail_history_read: std::sync::atomic::AtomicBool,
    /// Tests: SPV's progress reports leave the sync reading as the test
    /// set it.
    #[cfg(test)]
    pin_progress: std::sync::atomic::AtomicBool,
    /// Tests: the next history load's read of the dropped records fails.
    #[cfg(test)]
    pub(crate) fail_dropped_read: std::sync::atomic::AtomicBool,
    /// Tests: the next history load's read of the fork marks fails.
    #[cfg(test)]
    pub(crate) fail_forks_read: std::sync::atomic::AtomicBool,
    #[cfg(test)]
    pub(crate) fail_abandoned_read: std::sync::atomic::AtomicBool,
    /// Tests: the next history load's read of the store's put-back claims
    /// fails.
    #[cfg(test)]
    pub(crate) fail_restored_read: std::sync::atomic::AtomicBool,
    /// Tests: the next history load's first stored record read goes wrong.
    #[cfg(test)]
    pub(crate) record_read_fault: Mutex<Option<crate::history_ops::RecordFault>>,
    /// Tests: the next history load (`.0`) or stored spend-claims read
    /// (`.1`) cannot read this transaction's record.
    #[cfg(test)]
    pub(crate) unreadable_record: Mutex<(Option<dashcore::Txid>, Option<dashcore::Txid>)>,
    #[cfg(test)]
    pub(crate) pause_abandon: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// Tests: holds the next read of a masternode's operations once it has
    /// judged their states, before it returns them.
    #[cfg(test)]
    pub(crate) pause_ops_read: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// Tests: holds the next Activity Resend once it has checked the
    /// transaction, before its hand-off.
    #[cfg(test)]
    pub(crate) pause_resend: Mutex<Option<Arc<crate::coins::TestPause>>>,
    #[cfg(test)]
    pub(crate) pause_rebroadcast_rearm: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// The last answer of [`crate::NetworkSession::finally_spent`] per wallet.
    pub(crate) final_spends: Mutex<HashMap<WalletId, crate::tx_actions::FinalSpends>>,
    /// The overtaken payments per wallet whose Abandon was refused, and at
    /// which tip: asked again only at another (`platform/lease/unsent.rs`).
    pub(crate) refused_abandons:
        Mutex<HashMap<WalletId, (crate::tx_actions::ChainTip, HashSet<Txid>)>>,
    /// Tests: how often it read the store.
    #[cfg(test)]
    pub(crate) final_spend_reads: std::sync::atomic::AtomicUsize,
    /// Tests: each txid an abandon stopped dash-spv rebroadcasting, with
    /// whether its abandon mark was already written then.
    #[cfg(test)]
    pub(crate) stopped_rebroadcasts: Mutex<Vec<(Txid, bool)>>,
    /// Tests: takes the bytes Activity Resend hands off, in place of the
    /// network.
    #[cfg(test)]
    pub(crate) resend_wire: Mutex<Option<Arc<Mutex<Vec<Txid>>>>>,
    /// Tests: the next abandon quits before its sweep, as at an exit.
    #[cfg(test)]
    pub(crate) quit_before_sweep: std::sync::atomic::AtomicBool,
    /// Tests: how many sweep events' drops of what is built on them ran.
    #[cfg(test)]
    pub(crate) dead_hooks_done: std::sync::atomic::AtomicUsize,
    #[cfg(test)]
    pub(crate) pause_swept_dead: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// Tests: new transactions don't start the check for unsigned claims.
    #[cfg(test)]
    pub(crate) skip_unsigned_check: std::sync::atomic::AtomicBool,
    /// Tests: no payment's outputs are withheld
    /// ([`crate::withhold::pending_unproven`]), as in a build before the
    /// withhold, for a test that sets up the store such a build left.
    #[cfg(test)]
    pub(crate) skip_withhold: std::sync::atomic::AtomicBool,
    /// Tests: a sweep doesn't start the drop of what is built on it, as at
    /// an exit right after the sweep.
    #[cfg(test)]
    pub(crate) skip_dead_hook: std::sync::atomic::AtomicBool,
    /// Tests: key-wallet refuses every drop of a payment that can never
    /// confirm, as when it settled the root meanwhile.
    #[cfg(test)]
    pub(crate) refuse_drops: std::sync::atomic::AtomicBool,
    /// Tests: how many drops [`Self::refuse_drops`] refused.
    #[cfg(test)]
    pub(crate) drops_refused: std::sync::atomic::AtomicUsize,
    /// Tests: the next abandon returns after its sweep, without its rescan.
    #[cfg(test)]
    pub(crate) quit_before_rescan: std::sync::atomic::AtomicBool,
    /// Tests: holds the next abandon after its sweep, before its rescan.
    #[cfg(test)]
    pub(crate) pause_before_rescan: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// Tests: how many abandons pass before [`Self::pause_abandon`] holds one.
    #[cfg(test)]
    pub(crate) pause_abandon_skip: std::sync::atomic::AtomicUsize,
    /// Tests: how long the last abandon held the wallet manager.
    #[cfg(test)]
    pub(crate) last_abandon_hold: Mutex<Option<std::time::Duration>>,
    /// Tests: holds the next abandon between its plan and its sweep.
    #[cfg(test)]
    pub(crate) pause_sweep: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// Tests: holds the next answer of the network before it is noted.
    #[cfg(test)]
    pub(crate) pause_answer: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// Tests: the next abandon of this root fails once its sweep is stored.
    #[cfg(test)]
    pub(crate) fail_after_sweep_of: Mutex<Option<dashcore::Txid>>,
    /// Tests: the coins the last abandon's sweep released.
    #[cfg(test)]
    pub(crate) last_release: Mutex<Option<Vec<dashcore::OutPoint>>>,
    /// Tests: holds the next abandon after its marks are written, before
    /// its sweep.
    #[cfg(test)]
    pub(crate) pause_abandon_sweep: Mutex<Option<Arc<crate::coins::TestPause>>>,
    #[cfg(test)]
    pub(crate) pause_shared_abandon_sign: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// Tests: holds the next dropped payment's release of key-wallet's
    /// reservation, before it runs.
    #[cfg(test)]
    pub(crate) pause_release: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// Tests: the next abandon's write of its abandoned marks fails.
    #[cfg(test)]
    pub(crate) fail_abandon_mark: std::sync::atomic::AtomicBool,
    /// Tests: key-wallet refuses the next abandon's root (abandons
    /// nothing), as it does a root it holds as settled.
    #[cfg(test)]
    pub(crate) refuse_next_abandon: std::sync::atomic::AtomicBool,
    /// Tests: abandons key-wallet refused after their marks were written.
    #[cfg(test)]
    pub(crate) refused_abandon_undos: std::sync::atomic::AtomicUsize,
    /// Tests: the undo write of the next abandon key-wallet refuses fails.
    #[cfg(test)]
    pub(crate) fail_abandon_undo: std::sync::atomic::AtomicBool,
    /// Tests: the next abandon's store of its sweep fails.
    #[cfg(test)]
    pub(crate) fail_abandon_sweep: std::sync::atomic::AtomicBool,
    /// Tests: Remove unconfirmed transactions reads this wallet's sent marks
    /// as not read.
    #[cfg(test)]
    pub(crate) fail_sent_read: Mutex<Option<WalletId>>,
    /// Tests: holds the next payment's metadata write after its wallet read.
    #[cfg(test)]
    pub(crate) pause_metadata: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// Tests: holds the next resume between its record read and its rewind.
    #[cfg(test)]
    pub(crate) pause_resume: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// Tests: holds the next rescan's publication, after its rewind.
    #[cfg(test)]
    pub(crate) pause_publish: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// Tests: holds the next drop of beaten payments between their
    /// detection and its recheck under the write lock.
    #[cfg(test)]
    pub(crate) pause_drop_recheck: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// Tests: holds the next drop of a swept payment's children after it
    /// took them, before the write lock.
    #[cfg(test)]
    pub(crate) pause_drop_child: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// Tests: holds the next drop with no recheck and no swept payment (an
    /// orphan) after it took it, before the write lock.
    #[cfg(test)]
    pub(crate) pause_drop_orphan: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// Tests: holds the next drop of beaten payments after it read its
    /// block's proof, before the write lock.
    #[cfg(test)]
    pub(crate) pause_drop_proven: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// Tests: as [`Self::pause_drop_proven`], at a payment's last recheck.
    #[cfg(test)]
    pub(crate) pause_drop_proven_last: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// Tests: holds the next held report after its read of key-wallet's
    /// spends, before the header chain's.
    #[cfg(test)]
    pub(crate) pause_held_report: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// Tests: holds the next truncation between its heights and the rest.
    #[cfg(test)]
    pub(crate) pause_truncation: Mutex<Option<(Arc<std::sync::Barrier>, Arc<std::sync::Barrier>)>>,
    /// Tests: how many balance rereads want the guard of [`Self::apply_balance_read`].
    #[cfg(test)]
    rereads_at_guard: std::sync::atomic::AtomicUsize,
    /// Tests: holds the next [`Self::publish_core_balance`] or [`Self::take_core`].
    #[cfg(test)]
    pub(crate) pause_balance_write:
        Mutex<Option<(Arc<std::sync::Barrier>, Arc<std::sync::Barrier>)>>,
    /// Held through each fork truncation's application
    /// ([`Self::apply_truncation`]), and through a check for one
    /// ([`Self::detect_truncation`]): a check waits for the heights and
    /// the history of one being applied, not only its heights.
    truncating: Mutex<()>,
    /// Rescans cancelled in this session: a caller that started one tells
    /// from it that its rescan was cancelled, even when another replaced it.
    pub(crate) rescan_cancels: std::sync::atomic::AtomicU64,
    /// How many fork truncations the hub applied, to any wallet, this
    /// session; never lowered. A beaten payment's drop reads it at its
    /// detection and again under the write lock
    /// (`NetworkSession::drop_dead_unmined`).
    truncations: std::sync::atomic::AtomicU64,
    pub(crate) answers: Arc<crate::platform::abandoned_payment::Answers>,
    /// Each wallet's block-spend observations as the last fork check read
    /// them from key-wallet ([`Self::detect_truncation`]). Only a fork
    /// takes one away above key-wallet's finality boundary.
    observed_spends: Mutex<HashMap<WalletId, BTreeMap<dashcore::OutPoint, u32>>>,
    /// The wallets unloaded or removed, and not added again: an event of
    /// one is stale, from before. Held through each event's application
    /// and through a wallet's unload, removal and admission, so an event
    /// is applied wholly before the wallet leaves or not at all, and
    /// through each reading of a wallet's balances from the manager; taken
    /// after the manager's lock and before every other lock of the hub's.
    unloaded: Mutex<HashSet<WalletId>>,
    /// Wallets with a Remove Unconfirmed batch, or a single Abandon, whose
    /// rescan is not made yet.
    abandon_batches: Mutex<HashMap<WalletId, usize>>,
    /// Tests: holds the next event right after its wallet's check.
    #[cfg(test)]
    pub(crate) pause_event: Mutex<Option<(Arc<std::sync::Barrier>, Arc<std::sync::Barrier>)>>,
    /// Tests: holds the next lock's fan-out before it reads the histories.
    #[cfg(test)]
    pub(crate) pause_fan_out:
        Mutex<Option<(std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>)>>,
}

#[cfg(test)]
pub(crate) type PublishedHook = Box<dyn FnOnce(crate::WalletId) -> bool + Send>;

/// A Remove Unconfirmed batch, or a single Abandon, in progress
/// ([`SessionHub::abandon_batch`]).
pub(crate) struct AbandonBatch<'a> {
    hub: &'a SessionHub,
    wallet: WalletId,
}

impl Drop for AbandonBatch<'_> {
    fn drop(&mut self) {
        let done = {
            let mut batches = (self.hub.abandon_batches.lock()).unwrap_or_else(|p| p.into_inner());
            let done = (batches.get_mut(&self.wallet)).is_some_and(|n| {
                *n -= 1;
                *n == 0
            });
            if done {
                batches.remove(&self.wallet);
            }
            done
        };
        if done {
            self.hub.note_unheld(self.wallet);
            self.hub.mark_drops(self.wallet);
        }
    }
}

/// [`SessionHub::checking_data`].
pub(crate) struct CheckingData {
    hub: Arc<SessionHub>,
    shown: tokio::task::JoinHandle<()>,
}

impl Drop for CheckingData {
    fn drop(&mut self) {
        self.shown.abort();
        self.hub.tracker().check_ends();
        self.hub.pump.mark_sync();
    }
}

impl SessionHub {
    /// Tests: runs [`Self::on_published`], if set, for wallet `id`. A load
    /// stops there, as a quit would, when it returns `true`.
    #[cfg(test)]
    pub(crate) fn run_on_published(&self, id: crate::WalletId) -> bool {
        let hook = self.on_published.lock().unwrap().take();
        hook.is_some_and(|hook| hook(id))
    }

    /// The running shielded pass's tree progress, once a batch proved the
    /// pool's size.
    pub(crate) fn shielded_scan(&self) -> Option<crate::platform::ShieldedScanProgress> {
        let scan = *self.shielded_scan.lock().unwrap_or_else(|e| e.into_inner());
        scan.filter(|&(_, total)| total > 0)
            .map(|(checked, total)| crate::platform::ShieldedScanProgress {
                checked: checked.min(total),
                total,
            })
    }

    /// The batches shielded passes committed to the tree this session: a
    /// scan made progress, which a stop throws away, when it grew.
    pub(crate) fn shielded_batches(&self) -> u64 {
        self.shielded_batches
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// The running pass committed a batch.
    pub(crate) fn note_shielded_batch(&self) {
        *lock(&self.shielded_batch_at) = Some(tokio::time::Instant::now());
        (self.shielded_batches).fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    /// When a shielded pass last committed a batch.
    pub(crate) fn last_shielded_batch(&self) -> Option<tokio::time::Instant> {
        *lock(&self.shielded_batch_at)
    }

    /// No pass runs: its tree progress no longer reads.
    pub(crate) fn end_shielded_scan(&self) {
        *lock(&self.shielded_scan) = None;
    }

    /// `wallet`'s Shielded ledger is established this session: a pass
    /// scanned it, or a status read found it ready.
    pub(crate) fn shielded_established(&self, wallet: WalletId) -> bool {
        lock(&self.shielded_synced).contains(&wallet)
            || lock(&self.shielded_ready).contains(&wallet)
    }

    /// A status read found `wallet`'s ledger ready.
    pub(crate) fn note_shielded_ready(&self, wallet: WalletId) {
        lock(&self.shielded_ready).insert(wallet);
    }

    /// `wallet` holds Dash in Shielded, but no mark on disk says so.
    pub(crate) fn note_shielded_unmarked(&self, wallet: WalletId) {
        lock(&self.shielded_unmarked).insert(wallet);
    }

    /// Whether [`Self::note_shielded_unmarked`] said so this session.
    pub(crate) fn shielded_unmarked(&self, wallet: WalletId) -> bool {
        lock(&self.shielded_unmarked).contains(&wallet)
    }

    /// `wallet`'s last Platform-address pass of this session.
    pub(crate) fn platform_addresses(&self, wallet: WalletId) -> crate::platform::AddressSync {
        (lock(&self.platform_addresses).get(&wallet).copied())
            .unwrap_or(crate::platform::AddressSync::Pending)
    }

    /// `wallet`'s last shielded pass of this session failed.
    pub(crate) fn shielded_pass_failed(&self, wallet: WalletId) -> bool {
        lock(&self.shielded_failed).contains_key(&wallet)
    }

    pub(crate) fn shielded_pass_failure_reason(&self, wallet: WalletId) -> Option<&'static str> {
        lock(&self.shielded_failed).get(&wallet).copied().flatten()
    }

    pub(crate) fn note_shielded_pass_hold(
        &self,
        wallets: impl IntoIterator<Item = WalletId>,
        reason: &'static str,
    ) {
        let mut failed = lock(&self.shielded_failed);
        for wallet in wallets {
            if failed.insert(wallet, Some(reason)) != Some(Some(reason)) {
                self.pump.mark_platform(wallet, [PlatformChange::Shielded]);
            }
        }
    }

    pub(crate) fn set_rates(&self, rates: std::sync::Weak<crate::rates::RatesHub>) {
        let _ = self.rates.set(rates);
    }

    /// The price to stamp a transaction first seen now with: on Mainnet,
    /// while the chosen currency's price is fresh.
    pub(crate) fn stamp_rate(&self) -> Option<crate::rates::FiatRate> {
        if self.network != DashNetwork::Mainnet {
            return None;
        }
        self.rates.get()?.upgrade()?.fresh_rate()
    }

    /// Where stamps are written, after [`Self::stamp_rate`]: answers whether
    /// they still may be, so an Off between the read and the write stamps
    /// nothing. Read it before the rate.
    pub(crate) fn stamp_check(&self) -> impl Fn() -> bool + Send + 'static {
        let rates = self.rates.get().cloned().unwrap_or_default();
        let epoch = rates.upgrade().map(|h| h.off_epoch());
        move || match (rates.upgrade(), epoch) {
            (Some(hub), Some(epoch)) => hub.stamps_still_allowed(epoch),
            _ => false,
        }
    }

    /// The stamps for `txids` of `wallet`: each one whose time, the earlier
    /// of its first sight and its block's, is at most [`STAMP_MAX_AGE`] ago,
    /// so a rescan, a restore or a payment seen while no price was fresh is
    /// never stamped with a much later price.
    pub(crate) fn price_stamps(
        &self,
        rate: &crate::rates::FiatRate,
        wallet: &WalletId,
        txids: &[Txid],
        now: u64,
    ) -> Vec<dw_appdb::TxFiat> {
        self.history.read(wallet, |txs| {
            txids
                .iter()
                .filter(|t| {
                    txs.get(*t).is_some_and(|e| {
                        e.first_seen
                            .into_iter()
                            .chain(e.block_time())
                            .min()
                            .is_none_or(|time| now.saturating_sub(time) <= STAMP_MAX_AGE)
                    })
                })
                .map(|t| dw_appdb::TxFiat {
                    txid: t.to_string(),
                    currency: rate.currency.clone(),
                    price: rate.price.clone(),
                    rate_at: rate.rate_at,
                    source: rate.source.stored().to_owned(),
                })
                .collect()
        })
    }

    pub(crate) fn new(network: DashNetwork, sink: Arc<dyn EventSink>) -> Self {
        Self {
            network,
            sink,
            tracker: Mutex::new(SyncTracker::default()),
            pump: EventPump::default(),
            history: HistoryStore::default(),
            appdb: std::sync::OnceLock::new(),
            wallets: RwLock::new(BTreeMap::new()),
            names: RwLock::new(HashMap::new()),
            rescan: Mutex::new(None),
            chainlock: Mutex::new(None),
            announced: Mutex::new(HashMap::new()),
            trust: OnceLock::new(),
            rates: OnceLock::new(),
            leases: std::sync::OnceLock::new(),
            reconcile: OnceLock::new(),
            reconcile_pending: Mutex::new(HashSet::new()),
            drain_drops: OnceLock::new(),
            swept_dead: OnceLock::new(),
            funded: OnceLock::new(),
            peers_up: OnceLock::new(),
            accepted: OnceLock::new(),
            look_again: Mutex::default(),
            balance_held: Mutex::default(),
            awaits_evidence: Default::default(),
            balance_reread: OnceLock::new(),
            replaced_claims: OnceLock::new(),
            payout_blocks: OnceLock::new(),
            defeat_resweep: OnceLock::new(),
            held_refresh: OnceLock::new(),
            held_refresh_queued: std::sync::atomic::AtomicBool::new(false),
            #[cfg(test)]
            rereads_running: Arc::default(),
            lock_rerun: OnceLock::new(),
            lock_store: OnceLock::new(),
            lock_events: Mutex::new(LockEvents::default()),
            #[cfg(test)]
            lock_retry_millis: std::sync::atomic::AtomicU64::new(30_000),
            sweep_news: OnceLock::new(),
            sweep_retry_due: Mutex::new(HashSet::new()),
            drop_registrations: Mutex::new(HashMap::new()),
            sweep_retry: OnceLock::new(),
            headers: RwLock::new(None),
            header_tip: Mutex::new(None),
            scan_moved: Arc::default(),
            final_sends: Mutex::new(Vec::new()),
            shielded_scan: Mutex::new(None),
            shielded_batches: std::sync::atomic::AtomicU64::new(0),
            shielded_batch_at: Mutex::default(),
            #[cfg(test)]
            shielded_batch_probe: Mutex::default(),
            shielded_synced: Mutex::new(HashSet::new()),
            shielded_failed: Mutex::default(),
            auto_checks: Default::default(),
            platform_credits: Mutex::default(),
            shielded_ready: Mutex::new(HashSet::new()),
            shielded_unmarked: Mutex::new(HashSet::new()),
            platform_addresses: Mutex::new(HashMap::new()),
            dead_children: Mutex::new(Vec::new()),
            retired_invalid: Mutex::new(HashMap::new()),
            deferred_drops: Mutex::new(Vec::new()),
            carried_drops: Mutex::new(BTreeMap::new()),
            dropped_holds: Mutex::new(HashMap::new()),
            carried_holds: Mutex::new(HashMap::new()),
            held_locks: Mutex::new(HashMap::new()),
            held_forks: Mutex::new(HashMap::new()),
            rebroadcast_holds: Mutex::new(None),
            held_sends: Mutex::default(),
            returned: Mutex::default(),
            late_turn: Mutex::default(),
            held_again: Mutex::default(),
            #[cfg(test)]
            returned_unread: Default::default(),
            #[cfg(test)]
            returned_stays: Default::default(),
            #[cfg(test)]
            returned_locked_for: Mutex::default(),
            drop_gate: tokio::sync::Mutex::new(()),
            restore: Default::default(),
            #[cfg(test)]
            sweep_checks: Mutex::new(Vec::new()),
            #[cfg(test)]
            reconciles: Mutex::new(Vec::new()),
            #[cfg(test)]
            drains: Mutex::new(Vec::new()),
            #[cfg(test)]
            lock_reruns: Mutex::new(Vec::new()),
            replay: OnceLock::new(),
            #[cfg(test)]
            pause_seen: Mutex::new(None),
            #[cfg(test)]
            pause_load: Mutex::new(None),
            #[cfg(test)]
            pause_comparison: Mutex::new(None),
            #[cfg(test)]
            pause_hand_off: Mutex::new(None),
            #[cfg(test)]
            pause_hand_over: Mutex::new(None),
            #[cfg(test)]
            pause_after_sends: Mutex::new(None),
            #[cfg(test)]
            pause_unload: Mutex::new(None),
            #[cfg(test)]
            on_published: Mutex::new(None),
            #[cfg(test)]
            pause_claims: Mutex::new(None),
            #[cfg(test)]
            pause_spend_claims: Mutex::new(None),
            #[cfg(test)]
            pause_history: Mutex::new(None),
            #[cfg(test)]
            pause_ops_read: Mutex::new(None),
            #[cfg(test)]
            pause_resend: Mutex::new(None),
            #[cfg(test)]
            pause_rebroadcast_rearm: Mutex::new(None),
            final_spends: Mutex::new(HashMap::new()),
            refused_abandons: Mutex::new(HashMap::new()),
            #[cfg(test)]
            final_spend_reads: std::sync::atomic::AtomicUsize::new(0),
            #[cfg(test)]
            stopped_rebroadcasts: Mutex::new(Vec::new()),
            #[cfg(test)]
            resend_wire: Mutex::new(None),
            #[cfg(test)]
            fail_history_read: std::sync::atomic::AtomicBool::new(false),
            #[cfg(test)]
            pin_progress: std::sync::atomic::AtomicBool::new(false),
            #[cfg(test)]
            fail_dropped_read: std::sync::atomic::AtomicBool::new(false),
            #[cfg(test)]
            fail_forks_read: std::sync::atomic::AtomicBool::new(false),
            #[cfg(test)]
            fail_abandoned_read: std::sync::atomic::AtomicBool::new(false),
            #[cfg(test)]
            fail_restored_read: std::sync::atomic::AtomicBool::new(false),
            #[cfg(test)]
            record_read_fault: Mutex::new(None),
            #[cfg(test)]
            unreadable_record: Mutex::default(),
            #[cfg(test)]
            pause_abandon: Mutex::new(None),
            #[cfg(test)]
            quit_before_sweep: Default::default(),
            #[cfg(test)]
            dead_hooks_done: Default::default(),
            #[cfg(test)]
            pause_swept_dead: Mutex::new(None),
            #[cfg(test)]
            skip_unsigned_check: Default::default(),
            #[cfg(test)]
            skip_withhold: Default::default(),
            #[cfg(test)]
            skip_dead_hook: Default::default(),
            #[cfg(test)]
            refuse_drops: Default::default(),
            #[cfg(test)]
            drops_refused: Default::default(),
            #[cfg(test)]
            quit_before_rescan: Default::default(),
            #[cfg(test)]
            pause_before_rescan: Mutex::new(None),
            #[cfg(test)]
            last_release: Mutex::new(None),
            #[cfg(test)]
            fail_after_sweep_of: Mutex::new(None),
            #[cfg(test)]
            pause_sweep: Mutex::new(None),
            #[cfg(test)]
            pause_answer: Mutex::new(None),
            #[cfg(test)]
            pause_abandon_skip: Default::default(),
            #[cfg(test)]
            last_abandon_hold: Mutex::new(None),
            #[cfg(test)]
            pause_abandon_sweep: Mutex::new(None),
            #[cfg(test)]
            pause_shared_abandon_sign: Mutex::new(None),
            #[cfg(test)]
            pause_release: Mutex::new(None),
            #[cfg(test)]
            fail_abandon_mark: Default::default(),
            #[cfg(test)]
            refuse_next_abandon: Default::default(),
            #[cfg(test)]
            refused_abandon_undos: Default::default(),
            #[cfg(test)]
            fail_abandon_undo: Default::default(),
            #[cfg(test)]
            fail_abandon_sweep: Default::default(),
            #[cfg(test)]
            fail_sent_read: Mutex::new(None),
            #[cfg(test)]
            pause_metadata: Mutex::new(None),
            #[cfg(test)]
            pause_resume: Mutex::new(None),
            #[cfg(test)]
            pause_publish: Mutex::new(None),
            #[cfg(test)]
            pause_drop_recheck: Mutex::new(None),
            #[cfg(test)]
            pause_drop_child: Mutex::new(None),
            #[cfg(test)]
            pause_drop_orphan: Mutex::new(None),
            #[cfg(test)]
            pause_drop_proven: Mutex::new(None),
            #[cfg(test)]
            pause_drop_proven_last: Mutex::new(None),
            #[cfg(test)]
            pause_held_report: Mutex::new(None),
            #[cfg(test)]
            pause_truncation: Mutex::new(None),
            #[cfg(test)]
            pause_balance_write: Mutex::new(None),
            #[cfg(test)]
            rereads_at_guard: std::sync::atomic::AtomicUsize::new(0),
            truncating: Mutex::new(()),
            rescan_cancels: std::sync::atomic::AtomicU64::new(0),
            truncations: std::sync::atomic::AtomicU64::new(0),
            answers: Arc::default(),
            observed_spends: Mutex::new(HashMap::new()),
            unloaded: Mutex::new(HashSet::new()),
            abandon_batches: Mutex::new(HashMap::new()),
            #[cfg(test)]
            pause_event: Mutex::new(None),
            #[cfg(test)]
            pause_fan_out: Mutex::new(None),
        }
    }

    /// Runs `leases`' resume pass on every SPV peers 0 → >0 transition and
    /// feeds its fence the wallet's sightings ([`Self::note_seen`]).
    pub(crate) fn attach_leases(&self, leases: &Arc<crate::platform::lease::LeaseTable>) {
        let _ = self.leases.set(Arc::downgrade(leases));
    }

    /// Whether one of `txids`, which an event of `wallet` carries, locks Dash for
    /// Platform and has its InstantSend lock or ChainLock.
    fn settles_asset_lock(&self, wallet: &WalletId, txids: &[Txid]) -> bool {
        if txids.is_empty() {
            return false;
        }
        (self.history).read_wallet(wallet, |h| {
            (txids.iter().filter_map(|t| h.txs.get(t)))
                .any(|e| is_asset_lock(e) && e.network_settled())
        })
    }

    /// The network's InstantSend lock of `txid` was heard: a wallet whose asset lock it
    /// is may have known one it couldn't trust, and no wallet event tells it.
    fn resume_heard_lock(&self, txid: Txid) {
        let Some(leases) = self.lease_table() else {
            return;
        };
        let wallets: Vec<WalletId> = (self.wallets.read().unwrap_or_else(|p| p.into_inner()))
            .keys()
            .copied()
            .collect();
        for wallet in wallets {
            let locks = (self.history)
                .read_wallet(&wallet, |h| h.txs.get(&txid).is_some_and(is_asset_lock));
            if locks {
                leases.request_resume(Some(wallet));
            }
        }
    }

    /// The records `txids` of `wallet` changed as the headers are known: an asset lock
    /// among them may be in its block again, which no wallet event tells.
    pub(crate) fn resume_put_back(&self, wallet: WalletId, txids: &[Txid]) {
        let locks = (self.history).read_wallet(&wallet, |h| {
            (txids.iter().filter_map(|t| h.txs.get(t)))
                .any(|e| is_asset_lock(e) && e.context.block_info().is_some())
        });
        if locks && let Some(leases) = self.lease_table() {
            leases.request_resume(Some(wallet));
        }
    }

    pub(crate) fn lease_table(&self) -> Option<Arc<crate::platform::lease::LeaseTable>> {
        self.leases.get().and_then(std::sync::Weak::upgrade)
    }

    /// Sets what reads a wallet's balances again (once).
    pub(crate) fn attach_balance_reread(&self, run: Box<dyn Fn(WalletId) + Send + Sync>) {
        let _ = self.balance_reread.set(run);
    }

    /// Has the balances of `wallet` read again.
    pub(crate) fn reread_balance(&self, wallet: WalletId) {
        if let Some(reread) = self.balance_reread.get() {
            reread(wallet);
        }
    }

    /// The store has `spends` of `wallet`'s coins in processed blocks: a payment out of
    /// a block that one of them names may be in that block
    /// ([`crate::session::NetworkSession::settle_fork_marks`]). Before them it dropped
    /// those in blocks above `cut`, which the network replaced.
    pub(crate) fn note_block_spends(
        &self,
        wallet: WalletId,
        cut: Option<u32>,
        spends: &[BlockSpend],
    ) {
        let (out, noted) = (self.history).with_wallet(wallet, |h| {
            let out = cut.map_or(Vec::new(), |height| h.cut_block_spends(height));
            (out, h.note_block_spends(spends))
        });
        let mut moved = false;
        for (txid, send) in (lock(&self.held_sends).get_mut(&wallet).into_iter()).flatten() {
            let left = send.beaten.filter(|at| cut.is_none_or(|cut| *at <= cut));
            let by_another = send.beaten_by(txid, spends);
            let beaten = left.into_iter().chain(by_another).min();
            moved |= beaten.is_some() != send.beaten.is_some();
            send.beaten = beaten;
        }
        if !out.is_empty() {
            self.pump.mark_history(wallet, Some(&out));
        } else if noted {
            // What a two-step payment says of itself can turn on another's
            // spend of its coin, which changes no row.
            self.pump.mark_history(wallet, None);
        }
        if (noted || moved || !out.is_empty())
            && let Some(reread) = self.balance_reread.get()
        {
            reread(wallet);
        }
    }

    /// Sets what claims the coins of payments a fork took out of their block
    /// (once).
    pub(crate) fn attach_replaced_claims(&self, run: ReplacedClaims) {
        let _ = self.replaced_claims.set(run);
    }

    /// Sets what notes the blocks of payouts to contacts (once).
    pub(crate) fn attach_payout_blocks(&self, run: PayoutBlocks) {
        let _ = self.payout_blocks.set(run);
    }

    /// The coins of `wallet`'s payments a fork took out of their block are claimed
    /// soon; `above` is the height it left the blocks to, where that is known.
    pub(crate) fn claim_replaced(&self, wallet: WalletId, above: Option<u32>) {
        if let Some(claim) = self.replaced_claims.get() {
            claim(wallet, above);
        }
    }

    /// Sets what sweeps a redelivered ChainLock defeat again (once).
    pub(crate) fn attach_defeat_resweep(&self, run: Box<dyn Fn(WalletId, Txid) + Send + Sync>) {
        let _ = self.defeat_resweep.set(run);
    }

    pub(crate) fn reread_loaded_balances(&self) {
        if let Some(reread) = self.balance_reread.get() {
            let ids: Vec<_> = self
                .wallets
                .read()
                .unwrap_or_else(|p| p.into_inner())
                .keys()
                .copied()
                .collect();
            for id in ids {
                reread(id);
            }
        }
    }

    /// Sets what refreshes the held reports of the wallets with holds
    /// (once).
    pub(crate) fn attach_held_refresh(&self, run: Box<dyn Fn() + Send + Sync>) {
        let _ = self.held_refresh.set(run);
    }

    /// The loaded wallets whose drops hold a coin.
    pub(crate) fn wallets_with_holds(&self) -> Vec<WalletId> {
        let holds = self.dropped_holds.lock().unwrap_or_else(|p| p.into_inner());
        (holds.iter())
            .filter(|(_, held)| !held.is_empty())
            .map(|(id, _)| *id)
            .collect()
    }

    /// A verified lock was heard on the network. When it spends a coin a
    /// drop holds, or a coin a loaded wallet owns, its inputs are kept for
    /// the held report, which notes it once that coin is held, though
    /// key-wallet may never hear it (#749). A lock that arrives before the
    /// hold is still here when the coin becomes held.
    fn held_lock_heard(&self, lock: &InstantLock) {
        let inputs: BTreeSet<dashcore::OutPoint> = lock.inputs.iter().copied().collect();
        let held = {
            let holds = self.dropped_holds.lock().unwrap_or_else(|p| p.into_inner());
            (holds.values()).any(|held| held.iter().any(|o| inputs.contains(o)))
        };
        if !held && !self.history.any_wallet_owns(&inputs) {
            return;
        }
        (self.held_locks.lock().unwrap_or_else(|p| p.into_inner())).insert(lock.txid, inputs);
        self.refresh_held_reports();
    }

    /// The verified locks heard on the network that spend a coin of
    /// `holds`, each with the coins of `holds` it spends.
    pub(crate) fn held_locks(
        &self,
        holds: &BTreeSet<dashcore::OutPoint>,
    ) -> HashMap<Txid, BTreeSet<dashcore::OutPoint>> {
        let locks = self.held_locks.lock().unwrap_or_else(|p| p.into_inner());
        (locks.iter())
            .map(|(t, inputs)| {
                (
                    *t,
                    inputs.intersection(holds).copied().collect::<BTreeSet<_>>(),
                )
            })
            .filter(|(_, spent)| !spent.is_empty())
            .collect()
    }

    /// A lock was heard: key-wallet adds it to every wallet's locks, so
    /// each wallet with holds notes it if it may spend a held coin.
    fn lock_heard(&self) {
        if self.wallets_with_holds().is_empty() {
            return;
        }
        self.refresh_held_reports();
    }

    /// Starts a refresh of the held reports of the wallets with holds,
    /// unless one started has yet to begin.
    fn refresh_held_reports(&self) {
        if let Some(refresh) = self.held_refresh.get()
            && !(self.held_refresh_queued).swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            refresh();
        }
    }

    /// Tests: counts a balance reread as running until the guard drops.
    #[cfg(test)]
    pub(crate) fn reread_started(&self) -> RereadRunning {
        let n = Arc::clone(&self.rereads_running);
        n.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        RereadRunning(n)
    }

    /// Tests: whether a balance reread waits for the guard another read holds.
    #[cfg(test)]
    pub(crate) fn reread_waits(&self) -> bool {
        self.rereads_at_guard
            .load(std::sync::atomic::Ordering::SeqCst)
            > 0
            && self.unloaded.try_lock().is_err()
    }

    /// Tests: the balance rereads (and defeat resweeps) still running.
    #[cfg(test)]
    pub(crate) fn rereads_running(&self) -> usize {
        self.rereads_running
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Tests: waits up to two minutes for the balance rereads the events applied
    /// so far spawned, so a read after them sees what they read.
    #[cfg(test)]
    pub(crate) fn settle_rereads(&self) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
        while self
            .rereads_running
            .load(std::sync::atomic::Ordering::SeqCst)
            > 0
        {
            assert!(
                std::time::Instant::now() < deadline,
                "a balance reread never ended"
            );
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    /// Sets what chooses the spend claims again after a lock (once).
    pub(crate) fn attach_lock_rerun(
        &self,
        store: &Arc<crate::store::WalletStore>,
        run: Box<LockRerun>,
    ) {
        let _ = self.lock_store.set(Arc::downgrade(store));
        let _ = self.lock_rerun.set(run);
    }

    /// Tests: the claim choices a lock started again so far.
    #[cfg(test)]
    pub(crate) fn take_lock_reruns(&self) -> Vec<tokio::task::JoinHandle<()>> {
        std::mem::take(&mut *self.lock_reruns.lock().unwrap_or_else(|p| p.into_inner()))
    }

    pub(crate) fn begin_lock_replay(&self, wallet: WalletId) -> LoadingLocks<'_> {
        let mut events = self.lock_events.lock().unwrap_or_else(|p| p.into_inner());
        let pending = events
            .pending
            .get(&wallet)
            .into_iter()
            .flat_map(|locks| {
                locks
                    .iter()
                    .map(|(txid, pending)| (*txid, pending.lock.clone()))
            })
            .collect();
        events.loading.insert(wallet, pending);
        LoadingLocks { hub: self, wallet }
    }

    pub(crate) fn wallet_replaying_locks(&self, wallet: &WalletId) -> bool {
        self.lock_events
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .loading
            .contains_key(wallet)
    }

    pub(crate) fn pending_locks_for_open(&self, wallet: WalletId) -> Vec<InstantLock> {
        let events = self.lock_events.lock().unwrap_or_else(|p| p.into_inner());
        events
            .pending
            .get(&wallet)
            .into_iter()
            .flat_map(|locks| locks.values())
            .map(|pending| pending.lock.clone())
            .collect()
    }

    pub(crate) fn take_loading_locks(&self, wallet: WalletId) -> HashMap<Txid, InstantLock> {
        let mut events = self.lock_events.lock().unwrap_or_else(|p| p.into_inner());
        let Some(mut locks) = events.loading.remove(&wallet) else {
            return HashMap::new();
        };
        events.closed_targets.remove(&wallet);
        events.closed_incomplete.remove(&wallet);
        self.history.read(&wallet, |txs| {
            locks.retain(|txid, _| txs.get(txid).is_some_and(|e| !e.context.is_chain_locked()));
        });
        if !locks.is_empty() {
            let changed = self.history.with_wallet(wallet, |h| {
                locks
                    .keys()
                    .filter(|txid| {
                        let open =
                            (h.txs.get(*txid)).is_some_and(|e| e.context.block_info().is_none());
                        open && h.set_instant_locked(txid)
                    })
                    .copied()
                    .collect::<Vec<_>>()
            });
            if !changed.is_empty() {
                self.pump.mark_history(wallet, Some(&changed));
            }
        }
        locks
    }

    pub(crate) fn replay_pending_lock(
        &self,
        wallet: WalletId,
        txid: Txid,
        lock: &InstantLock,
    ) -> bool {
        self.lock_events
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .start(wallet, txid, lock, true)
    }

    pub(crate) fn begin_closed_lock_index(&self, wallet: WalletId) {
        self.lock_events
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .closed_incomplete
            .insert(wallet);
    }

    pub(crate) fn closed_lock_index_incomplete(&self, wallet: &WalletId) -> bool {
        self.lock_events
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .closed_incomplete
            .contains(wallet)
    }

    pub(crate) fn index_closed_lock_targets(
        &self,
        wallet: WalletId,
        targets: HashSet<Txid>,
        complete: bool,
    ) {
        let mut events = self.lock_events.lock().unwrap_or_else(|p| p.into_inner());
        events
            .closed_targets
            .entry(wallet)
            .or_default()
            .extend(targets);
        if complete {
            events.closed_incomplete.remove(&wallet);
        }
    }

    #[cfg(test)]
    pub(crate) fn has_pending_lock(&self, wallet: WalletId, txid: Txid) -> bool {
        self.lock_events
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .pending
            .get(&wallet)
            .is_some_and(|locks| locks.contains_key(&txid))
    }

    /// Called once the session's operation gate has drained.
    pub(crate) fn seal_lock_delivery(&self) -> Vec<(WalletId, InstantLock, bool)> {
        let mut events = self.lock_events.lock().unwrap_or_else(|p| p.into_inner());
        events.sealed = true;
        std::mem::take(&mut events.pending)
            .into_iter()
            .flat_map(|(wallet, locks)| {
                locks
                    .into_values()
                    .map(move |pending| (wallet, pending.lock, pending.recordless))
            })
            .collect()
    }

    pub(crate) fn queue_lock_retry(
        &self,
        wallet: WalletId,
        txid: Txid,
        recordless: bool,
        at: tokio::time::Instant,
    ) -> (bool, bool) {
        let mut events = self.lock_events.lock().unwrap_or_else(|p| p.into_inner());
        let Some(pending) = events
            .pending
            .get_mut(&wallet)
            .and_then(|locks| locks.get_mut(&txid))
        else {
            return (false, false);
        };
        let first_failure = !std::mem::replace(&mut pending.retried, true);
        pending.recordless |= recordless;
        pending.retry = Some(at);
        let start = !std::mem::replace(&mut events.retry_running, true);
        (start, first_failure)
    }

    pub(crate) fn take_due_lock_retries(&self) -> LockRetries {
        let mut events = self.lock_events.lock().unwrap_or_else(|p| p.into_inner());
        let now = tokio::time::Instant::now();
        let mut next = None;
        let mut ready = Vec::new();
        for (wallet, locks) in &mut events.pending {
            for pending in locks.values_mut() {
                let Some(at) = pending.retry else {
                    continue;
                };
                if at <= now {
                    pending.retry = None;
                    ready.push((*wallet, pending.lock.clone(), pending.recordless));
                } else {
                    next = Some(next.map_or(at, |other: tokio::time::Instant| other.min(at)));
                }
            }
        }
        if !ready.is_empty() {
            LockRetries::Ready(ready)
        } else if let Some(next) = next {
            LockRetries::Wait(next)
        } else {
            events.retry_running = false;
            LockRetries::Done
        }
    }

    pub(crate) fn finish_pending_lock(&self, wallet: WalletId, txid: Txid) -> bool {
        let mut events = self.lock_events.lock().unwrap_or_else(|p| p.into_inner());
        let Some(locks) = events.pending.get_mut(&wallet) else {
            return true;
        };
        if locks
            .get_mut(&txid)
            .is_some_and(|p| std::mem::take(&mut p.replay))
        {
            return false;
        }
        locks.remove(&txid);
        if locks.is_empty() {
            events.pending.remove(&wallet);
        }
        true
    }

    fn closed_lock_target(&self, events: &LockEvents, wallet: WalletId, txid: &Txid) -> bool {
        events.closed_incomplete.contains(&wallet)
            || events
                .closed_targets
                .get(&wallet)
                .is_some_and(|known| known.contains(txid))
            || self.history.read(&wallet, |txs| {
                txs.get(txid).is_some_and(|e| !e.context.is_chain_locked())
            })
    }

    /// A verified InstantSend lock can reach a wallet without an event of
    /// its own (#828). A load replays its locks once the claims are ready.
    fn fan_out_lock(&self, lock: &InstantLock, unloaded: &HashSet<WalletId>, verified: bool) {
        #[cfg(test)]
        if let Some((reached, release)) = self.pause_fan_out.lock().unwrap().take() {
            let _ = reached.send(());
            let _ = release.recv_timeout(std::time::Duration::from_secs(20));
        }
        let mut events = self.lock_events.lock().unwrap_or_else(|p| p.into_inner());
        if events.sealed {
            return;
        }
        let txid = lock.txid;
        let inputs = verified.then_some(lock.inputs.as_slice());
        for locks in events.loading.values_mut() {
            locks.insert(txid, lock.clone());
        }
        let skip = |id: &WalletId| unloaded.contains(id) || events.loading.contains_key(id);
        let fork_skip = |id: &WalletId| unloaded.contains(id);
        let (mut wallets, withheld) = self
            .history
            .note_instant_lock(&txid, inputs, skip, fork_skip);
        // A lock can hold a coin before key-wallet records its spender
        // (`crate::withhold`), and no wallet event follows it then.
        if let Some(reread) = self.balance_reread.get() {
            for id in withheld {
                reread(id);
            }
        }
        for id in &wallets {
            self.pump.mark_history(*id, Some(&[txid]));
        }
        if verified {
            // The lock of one that is in a block already is stored as well.
            wallets.extend(self.history.in_open_blocks(&txid, skip));
        }
        let Some(rerun) = self.lock_rerun.get() else {
            return;
        };
        if let Some(store) = self.lock_store.get().and_then(std::sync::Weak::upgrade) {
            wallets.extend(store.unloaded().into_iter().map(WalletId).filter(|id| {
                !events.loading.contains_key(id) && self.closed_lock_target(&events, *id, &txid)
            }));
        }
        wallets.retain(|wallet| events.start(*wallet, txid, lock, false));
        drop(events);
        if !wallets.is_empty() {
            rerun(txid, lock.clone(), wallets);
        }
    }

    /// Sets what hears of each transaction of this wallet's the network took
    /// (once).
    pub(crate) fn attach_accepted(&self, run: Box<dyn Fn(Txid, u64) + Send + Sync>) {
        let _ = self.accepted.set(run);
    }

    /// Whether the sync is through and `wallet` has read the chain to `height`.
    pub(crate) fn has_read_to(&self, wallet: WalletId, height: u32) -> bool {
        self.tracker().caught_up()
            && (self.wallet_state(&wallet)).is_some_and(|w| w.synced_height >= height)
    }

    /// Has the host read `wallet`'s history again once [`Self::has_read_to`]
    /// `height`.
    pub(crate) fn look_again_at(&self, wallet: WalletId, height: u32) {
        let mut waits = self.look_again.lock().unwrap_or_else(|p| p.into_inner());
        waits.insert((wallet, height));
    }

    fn look_again(&self) {
        let waits = {
            let waits = self.look_again.lock().unwrap_or_else(|p| p.into_inner());
            waits.clone()
        };
        for (wallet, height) in waits {
            if self.has_read_to(wallet, height) {
                (self.look_again.lock().unwrap_or_else(|p| p.into_inner()))
                    .remove(&(wallet, height));
                self.pump.mark_history(wallet, None);
            }
        }
    }

    /// Sets what runs on each SPV peers 0 -> >0 transition (once).
    pub(crate) fn attach_peers_up(&self, run: Box<dyn Fn() + Send + Sync>) {
        let _ = self.peers_up.set(run);
    }

    /// Sets what records the sweep records' news (once).
    pub(crate) fn attach_sweep_news(&self, note: SweepNewsHook) {
        let _ = self.sweep_news.set(note);
    }

    /// Sets what checks a wallet's sweep rows again (once).
    pub(crate) fn attach_sweep_retry(&self, retry: Box<dyn Fn(WalletId) + Send + Sync>) {
        let _ = self.sweep_retry.set(retry);
    }

    /// Sets the SPV header chain the sweep records' evidence is checked
    /// against.
    pub(crate) fn attach_header_source(&self, headers: HeaderSource) {
        *self.headers.write().unwrap_or_else(|p| p.into_inner()) = Some(headers);
    }

    /// Tests: the headers a chain has; none at another height reads.
    #[cfg(test)]
    pub(crate) fn attach_headers(
        &self,
        headers: Arc<
            dyn Fn(u32) -> futures_util::future::BoxFuture<'static, Option<dashcore::BlockHash>>
                + Send
                + Sync,
        >,
    ) {
        self.attach_header_source(Arc::new(move |height| {
            let found = headers(height);
            Box::pin(async move {
                let unread = || HeaderLookup::Unreadable("a test's".into());
                found.await.map_or_else(unread, HeaderLookup::Found)
            })
        }));
    }

    /// What the SPV header chain holds at `height`.
    pub(crate) async fn header_at(&self, height: u32) -> HeaderLookup {
        let source = (self.headers.read())
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        match source {
            Some(source) => source(height).await,
            None => HeaderLookup::NoSource,
        }
    }

    /// The hash of the block the SPV header chain holds at `height`, if the
    /// header store has one.
    pub(crate) async fn header_hash(&self, height: u32) -> Option<dashcore::BlockHash> {
        match self.header_at(height).await {
            HeaderLookup::Found(hash) => Some(hash),
            _ => None,
        }
    }

    /// [`Self::header_hash`] of each of `heights` that has one.
    pub(crate) async fn header_hashes(
        &self,
        heights: BTreeSet<u32>,
    ) -> HashMap<u32, dashcore::BlockHash> {
        let mut found = HashMap::new();
        for h in heights {
            if let Some(hash) = self.header_hash(h).await {
                found.insert(h, hash);
            }
        }
        found
    }

    /// Tests: the sweep row checks started so far.
    #[cfg(test)]
    pub(crate) fn take_sweep_checks(&self) -> Vec<tokio::task::JoinHandle<()>> {
        std::mem::take(&mut *self.sweep_checks.lock().unwrap_or_else(|p| p.into_inner()))
    }

    /// Checks wallet `id`'s sweep rows again on its next event.
    pub(crate) fn retry_sweep_rows(&self, id: WalletId) {
        (self
            .sweep_retry_due
            .lock()
            .unwrap_or_else(|p| p.into_inner()))
        .insert(id);
    }

    /// Hands `news` of wallet `id` to the sweep records; a change can free
    /// or hold coins, so the balances are read again. A failed write is
    /// checked again on the wallet's next event.
    fn note_sweep_news(&self, id: WalletId, news: crate::coinjoin::SweepNews<'_>) {
        let Some(note) = self.sweep_news.get() else {
            return;
        };
        match note(id, news) {
            Some(true) => self.pump.mark_balances(id),
            Some(false) => {}
            None => self.retry_sweep_rows(id),
        }
    }

    /// Wallet `id`'s due check of its sweep rows ([`Self::retry_sweep_rows`]).
    fn run_sweep_retry(&self, id: WalletId) {
        let due = (self
            .sweep_retry_due
            .lock()
            .unwrap_or_else(|p| p.into_inner()))
        .remove(&id);
        if due && let Some(retry) = self.sweep_retry.get() {
            retry(id);
        }
    }

    /// Installs the session's replay records (once).
    pub(crate) fn attach_replay(&self, replay: &Arc<crate::replay_record::ReplayRecords>) {
        let _ = self.replay.set(Arc::downgrade(replay));
    }

    /// The replay record of `wallet` may end now
    /// ([`crate::replay_record::ReplayNote::Unheld`]).
    fn note_unheld(&self, wallet: WalletId) {
        if let Some(replay) = self.replay.get().and_then(std::sync::Weak::upgrade) {
            replay.note(crate::replay_record::ReplayNote::Unheld(wallet));
        }
    }

    /// `wallet` is open: spends no longer wait for that
    /// ([`WalletState::loading`]).
    pub(crate) fn note_opened(&self, wallet: WalletId) {
        self.update_wallet_state(wallet, |s| s.loading = false);
        self.note_unheld(wallet);
    }

    /// Sets what starts a wallet's duplicate-coin reconcile (once).
    pub(crate) fn attach_reconcile(&self, start: Box<dyn Fn(WalletId) + Send + Sync>) {
        let _ = self.reconcile.set(start);
    }

    /// Sets what drains the drops that waited for another wallet's open
    /// (once).
    pub(crate) fn attach_drain_drops(&self, start: Box<dyn Fn() + Send + Sync>) {
        let _ = self.drain_drops.set(start);
    }

    /// The drops that waited for a wallet the hub no longer holds go: it
    /// was all that kept them, and no open of it ends to drain them.
    fn drain_drops(&self) {
        if let Some(start) = self.drain_drops.get() {
            start();
        }
    }

    /// Sets what drops the history's transactions built on swept ones
    /// (once).
    pub(crate) fn attach_swept_dead(&self, start: Box<SweptDead>) {
        let _ = self.swept_dead.set(start);
    }

    /// Sets what checks the history's pending spends of a new
    /// transaction's outputs (once).
    pub(crate) fn attach_funded(&self, start: Box<Funded>) {
        let _ = self.funded.set(start);
    }

    /// Starts the check for unsigned claims on what `funded` pays, when a
    /// pending, unabandoned transaction of the history spends an output of
    /// one: most new transactions fund none, and start no task.
    fn check_funded(&self, id: WalletId, funded: BTreeSet<Txid>) {
        #[cfg(test)]
        if self
            .skip_unsigned_check
            .load(std::sync::atomic::Ordering::SeqCst)
        {
            return;
        }
        let Some(start) = self.funded.get() else {
            return;
        };
        let spent = self.history.read_wallet(&id, |h| {
            h.txs.values().any(|e| {
                !e.is_abandoned()
                    && e.context.block_info().is_none()
                    && (e.tx.input.iter()).any(|i| funded.contains(&i.previous_output.txid))
            })
        });
        if spent {
            start(id, funded);
        }
    }

    /// Starts wallet `id`'s reconcile unless one is started and not yet
    /// running: events during a run start the next one.
    pub(crate) fn schedule_reconcile(&self, id: WalletId) {
        let Some(start) = self.reconcile.get() else {
            return;
        };
        if self
            .reconcile_pending
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(id)
        {
            start(id);
        }
    }

    /// Records header tip `tip`; whether it is below the last one.
    fn header_tip_dropped(&self, tip: u32) -> bool {
        let mut last = self.header_tip.lock().unwrap_or_else(|p| p.into_inner());
        last.replace(tip).is_some_and(|last| tip < last)
    }

    /// The children of swept payments queued for wallet `id`'s drop: each
    /// set with the take it was queued at, its winner, the swept payments,
    /// and their inputs.
    pub(crate) fn take_dead_children(
        &self,
        id: WalletId,
        registration: u64,
    ) -> Vec<(DropTake, DeadSet)> {
        let unloaded = lock(&self.unloaded);
        if self.drop_registration_locked(id, &unloaded) != Some(registration) {
            return Vec::new();
        }
        let mut queued = (self.dead_children.lock()).unwrap_or_else(|p| p.into_inner());
        let (mine, others) = std::mem::take(&mut *queued)
            .into_iter()
            .partition(|(w, ..)| *w == id);
        *queued = others;
        (mine.into_iter()).map(|(_, t, set)| (t, set)).collect()
    }

    /// Keeps `work`, drops of wallet `id` that wait for another wallet's
    /// open or for the chain to be read again, each with the take it was
    /// found at; one already waiting is kept once.
    pub(crate) fn defer_drops(
        &self,
        id: WalletId,
        registration: u64,
        work: impl IntoIterator<Item = (DropTake, crate::tx_actions::DeadWork)>,
    ) {
        // Under the lock an unload forgets them under: none outlives it.
        let unloaded = self.unloaded.lock().unwrap_or_else(|p| p.into_inner());
        if self.drop_registration_locked(id, &unloaded) != Some(registration) {
            return;
        }
        let mut deferred = lock(&self.deferred_drops);
        for (take, mut w) in work {
            for (_, _, waiting) in deferred.iter_mut().filter(|(d, ..)| *d == id) {
                let orphan = |w: &crate::tx_actions::DeadWork| w.2.is_empty() && w.3.is_none();
                if orphan(waiting) && !orphan(&w) {
                    waiting.0.retain(|root| !w.0.contains(root));
                } else {
                    w.0.retain(|root| !waiting.0.contains(root));
                }
            }
            if !w.0.is_empty() {
                deferred.push((id, take, w));
            }
        }
        deferred.retain(|(_, _, work)| !work.0.is_empty());
    }

    /// The drops of wallet `id` that waited, each with the take it was
    /// found at.
    pub(crate) fn take_deferred_drops(
        &self,
        id: WalletId,
        registration: u64,
    ) -> Vec<(DropTake, crate::tx_actions::DeadWork)> {
        let unloaded = lock(&self.unloaded);
        if self.drop_registration_locked(id, &unloaded) != Some(registration) {
            return Vec::new();
        }
        let mut deferred = (self.deferred_drops.lock()).unwrap_or_else(|p| p.into_inner());
        let (mine, others) = std::mem::take(&mut *deferred)
            .into_iter()
            .partition(|(w, ..)| *w == id);
        *deferred = others;
        mine.into_iter().map(|(_, t, w)| (t, w)).collect()
    }

    /// The wallets with drops that wait.
    pub(crate) fn deferred_drop_wallets(&self) -> BTreeSet<WalletId> {
        let deferred = (self.deferred_drops.lock()).unwrap_or_else(|p| p.into_inner());
        deferred.iter().map(|(w, ..)| *w).collect()
    }

    /// Keeps `roots` of wallet `id`, beaten payments whose rechecks ran out
    /// while only their proof was missing, with `drop`; a root kept already
    /// is kept once, with the later detection.
    pub(crate) fn carry_drops(
        &self,
        id: WalletId,
        registration: u64,
        roots: &[Txid],
        drop: CarriedDrop,
    ) {
        let unloaded = lock(&self.unloaded);
        if self.drop_registration_locked(id, &unloaded) != Some(registration) {
            return;
        }
        let mut carried = (self.carried_drops.lock()).unwrap_or_else(|p| p.into_inner());
        for t in roots {
            carried.insert((id, *t), drop.clone());
        }
    }

    /// The beaten payments of wallet `id` kept to recheck, by root.
    pub(crate) fn take_carried_drops(
        &self,
        id: WalletId,
        registration: u64,
    ) -> Vec<(Txid, CarriedDrop)> {
        let unloaded = lock(&self.unloaded);
        if self.drop_registration_locked(id, &unloaded) != Some(registration) {
            return Vec::new();
        }
        let mut carried = (self.carried_drops.lock()).unwrap_or_else(|p| p.into_inner());
        let (mine, others): (BTreeMap<_, _>, BTreeMap<_, _>) = std::mem::take(&mut *carried)
            .into_iter()
            .partition(|((w, _), _)| *w == id);
        *carried = others;
        mine.into_iter().map(|((_, t), d)| (t, d)).collect()
    }

    /// The roots wallet `id` keeps to recheck (tests only).
    #[cfg(test)]
    pub(crate) fn carried_drop_roots(&self, id: WalletId) -> BTreeSet<Txid> {
        let carried = (self.carried_drops.lock()).unwrap_or_else(|p| p.into_inner());
        (carried.keys())
            .filter(|(w, _)| *w == id)
            .map(|(_, t)| *t)
            .collect()
    }

    /// Whether wallet `id`'s ChainLock applied at `height` reaches the block
    /// of a payment it keeps to recheck, above what that recheck read.
    fn carried_due(&self, id: WalletId, height: u32) -> bool {
        let carried = (self.carried_drops.lock()).unwrap_or_else(|p| p.into_inner());
        (carried.iter()).any(|((w, _), (.., at, seen))| {
            *w == id && *at <= height && seen.is_none_or(|s| height > s)
        })
    }

    /// Keeps the drops' holds an open read, by wallet.
    pub(crate) fn note_dropped_holds(&self, holds: crate::tx_actions::DroppedHolds) {
        let mut carried = self.carried_holds.lock().unwrap_or_else(|p| p.into_inner());
        for (id, coins) in &holds {
            carried
                .entry(*id)
                .or_default()
                .extend(coins.iter().copied());
        }
        (self.dropped_holds.lock().unwrap_or_else(|p| p.into_inner())).extend(holds);
    }

    /// The coins of wallet `id`'s drops held across a restart
    /// ([`Self::note_dropped_holds`]).
    pub(crate) fn carried_holds(&self, id: WalletId) -> BTreeSet<dashcore::OutPoint> {
        let carried = self.carried_holds.lock().unwrap_or_else(|p| p.into_inner());
        carried.get(&id).cloned().unwrap_or_default()
    }

    /// Adds the coins a drop of wallet `id` noted it holds.
    pub(crate) fn add_dropped_holds(
        &self,
        id: WalletId,
        held: impl IntoIterator<Item = dashcore::OutPoint>,
    ) {
        let mut holds = self.dropped_holds.lock().unwrap_or_else(|p| p.into_inner());
        holds.entry(id).or_default().extend(held);
    }

    /// A fork truncated wallet `id` to `height`: its next held report drops
    /// the spend notes above it that are not final.
    pub(crate) fn note_held_fork(&self, id: WalletId, height: u32) {
        let mut forks = self.held_forks.lock().unwrap_or_else(|p| p.into_inner());
        let fork = forks.entry(id).or_insert(height);
        *fork = (*fork).min(height);
    }

    /// The lowest height a fork truncated wallet `id` to since this was last
    /// taken.
    pub(crate) fn take_held_fork(&self, id: WalletId) -> Option<u32> {
        (self.held_forks.lock().unwrap_or_else(|p| p.into_inner())).remove(&id)
    }

    /// Drops `gone` from the coins wallet `id`'s drops hold, after the
    /// notes that named them were deleted.
    pub(crate) fn forget_dropped_holds(&self, id: WalletId, gone: &BTreeSet<dashcore::OutPoint>) {
        if gone.is_empty() {
            return;
        }
        let mut holds = self.dropped_holds.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(held) = holds.get_mut(&id) {
            held.retain(|o| !gone.contains(o));
        }
    }

    /// The coins wallet `id`'s drops hold for good, as its open read them.
    pub(crate) fn dropped_holds(&self, id: WalletId) -> BTreeSet<dashcore::OutPoint> {
        let holds = self.dropped_holds.lock().unwrap_or_else(|p| p.into_inner());
        holds.get(&id).cloned().unwrap_or_default()
    }

    /// A reconcile of wallet `id` begins: later events start another.
    pub(crate) fn reconcile_running(&self, id: WalletId) {
        self.reconcile_pending
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&id);
    }

    /// Publishes key-wallet's own balances for wallet `id` (after the engine
    /// changed its coins), read from `core` under the manager's lock with
    /// the excluded coins' share, and announces them when they differ.
    pub(crate) fn publish_core_balance(&self, id: WalletId, core: &ManagedWalletInfo) {
        let _reading = lock(&self.unloaded);
        if self.balance_held(&id) {
            return;
        }
        let excluded = self.excluded_share(id, core);
        let held = self.restore_held_in(id, core, &excluded);
        let (balance, accounts) = (core.balance(), core.account_balances());
        #[cfg(test)]
        self.balance_write_pause();
        self.publish_balances(id, &balance, &accounts, Some(excluded), Some(held));
    }

    fn publish_balances(
        &self,
        id: WalletId,
        balance: &WalletCoreBalance,
        accounts: &BTreeMap<AccountType, WalletCoreBalance>,
        excluded: Option<crate::withhold::Excluded>,
        restore_held: Option<crate::restore_gate::RestoreHeld>,
    ) {
        let changed = self.write_balances(id, balance, accounts, excluded, restore_held);
        self.reread_if_locked(id, balance, accounts);
        if changed {
            self.pump.mark_balances(id);
        }
    }

    /// BL-76 (E0-04 H12, §4.6): `txids` carry positive network evidence
    /// for wallet `id`: an InstantSend lock, a block that holds them, or a
    /// ChainLock over that block. Each is `Sent` for the dispatch fence
    /// ([`LeaseTable::note_seen`](crate::platform::lease::LeaseTable::note_seen),
    /// which ignores an artifact the wallet never dispatched). A mempool
    /// sighting is not evidence: the wallet records its own transactions
    /// before any peer took them.
    fn note_seen(&self, id: WalletId, txids: impl IntoIterator<Item = Txid>) {
        let Some(leases) = self.lease_table() else {
            return;
        };
        let artifacts = txids
            .into_iter()
            .map(|t| crate::platform::lease::ArtifactId::from_txid(&t));
        leases.note_seen_all(id, artifacts);
    }

    pub(crate) fn note_announced(&self, txid: Txid) {
        self.announced
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(txid, unix_now());
    }

    pub(crate) fn announced_at(&self, txid: &Txid) -> Option<u64> {
        self.announced
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(txid)
            .copied()
    }

    pub(crate) fn rescan(&self) -> std::sync::MutexGuard<'_, Option<RescanState>> {
        self.rescan.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(crate) fn best_chainlock(&self) -> Option<(u32, dashcore::BlockHash)> {
        *self.chainlock.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Keeps the best ChainLock seen (by height).
    pub(crate) fn note_chainlock(&self, height: u32, hash: dashcore::BlockHash) {
        let mut best = self.chainlock.lock().unwrap_or_else(|p| p.into_inner());
        *best = better_chainlock(*best, (height, hash));
    }

    pub(crate) fn emit(&self, event: EngineEvent) {
        self.sink.emit(event);
    }

    pub(crate) fn tracker(&self) -> std::sync::MutexGuard<'_, SyncTracker> {
        self.tracker.lock().unwrap_or_else(|p| p.into_inner())
    }

    #[cfg(test)]
    pub(crate) fn pin_progress(&self, progress: &SyncProgress) {
        let mut tracker = self.tracker();
        self.pin_progress
            .store(true, std::sync::atomic::Ordering::SeqCst);
        tracker.on_progress(progress);
    }

    /// How many fork truncations the hub applied to any wallet this
    /// session ([`Self::truncations`]).
    pub(crate) fn truncations(&self) -> u64 {
        self.truncations.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// The wallet's [`CoinMark`]: a block that confirms its coins moves the
    /// tip, and a payment, or a lock that settles one, moves the balance.
    /// Until its scan reaches the network's tip the tip is left out, so a
    /// catch-up's every block does not count, and reaching it does.
    pub(crate) fn coin_mark(&self, id: &WalletId) -> Option<CoinMark> {
        (self.wallets.read())
            .unwrap_or_else(|p| p.into_inner())
            .get(id)
            .map(|s| (s.scanned_to_tip().then(|| s.tip()), s.balance))
    }

    /// Whether the wallet is still being loaded, and the height it is scanned to.
    pub(crate) fn scan_state(&self, id: &WalletId) -> Option<(bool, u32)> {
        (self.wallets.read())
            .unwrap_or_else(|p| p.into_inner())
            .get(id)
            .map(|s| (s.loading, s.synced_height))
    }

    pub(crate) fn wallet_state(&self, id: &WalletId) -> Option<WalletState> {
        self.wallets
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .get(id)
            .cloned()
    }

    #[cfg(test)]
    pub(crate) fn set_wallet_state(&self, id: WalletId, state: WalletState) {
        self.wallets
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .insert(id, state);
    }

    /// Whether wallet `id`'s scan reached the network's tip
    /// (`WalletState::scanned_to_tip`).
    fn scanned_to_tip(&self, id: &WalletId) -> bool {
        (self.wallets.read().unwrap_or_else(|p| p.into_inner()))
            .get(id)
            .is_some_and(WalletState::scanned_to_tip)
    }

    pub(crate) fn update_wallet_state<R>(
        &self,
        id: WalletId,
        f: impl FnOnce(&mut WalletState) -> R,
    ) -> R {
        let mut map = self.wallets.write().unwrap_or_else(|p| p.into_inner());
        f(map.entry(id).or_default())
    }

    pub(crate) fn name_of(&self, id: &WalletId) -> Option<WalletName> {
        self.names
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .get(id)
            .cloned()
    }

    pub(crate) fn set_name(&self, id: WalletId, name: WalletName) {
        self.names
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .insert(id, name);
    }

    /// The `order` a newly named wallet gets: after every known one.
    pub(crate) fn next_name_order(&self) -> u64 {
        self.names
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .values()
            .map(|n| n.order + 1)
            .max()
            .unwrap_or(0)
    }

    /// Marks a Remove Unconfirmed batch, or a single Abandon, of `wallet` in
    /// progress until the returned guard drops: its abandons store rewind
    /// records it makes only after their sweeps, which a sync commit must
    /// leave stored meanwhile.
    pub(crate) fn abandon_batch(&self, wallet: WalletId) -> AbandonBatch<'_> {
        *(self
            .abandon_batches
            .lock()
            .unwrap_or_else(|p| p.into_inner()))
        .entry(wallet)
        .or_default() += 1;
        AbandonBatch { hub: self, wallet }
    }

    /// Whether a Remove Unconfirmed batch, or a single Abandon, of `wallet`
    /// is in progress.
    pub(crate) fn abandon_batch_pending(&self, wallet: &WalletId) -> bool {
        (self
            .abandon_batches
            .lock()
            .unwrap_or_else(|p| p.into_inner()))
        .contains_key(wallet)
    }

    /// Forgets the in-memory state of an unloaded wallet; its name stays
    /// (the "Open Wallet" menu lists it).
    pub(crate) fn unload_wallet(&self, id: &WalletId) {
        let mut unloaded = self.unloaded.lock().unwrap_or_else(|p| p.into_inner());
        unloaded.insert(*id);
        self.wallets
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .remove(id);
        lock(&self.observed_spends).remove(id);
        let mut lock_events = self.lock_events.lock().unwrap_or_else(|p| p.into_inner());
        let targets = lock_events.closed_targets.entry(*id).or_default();
        (self.history).remove_wallet_with(id, |h| {
            targets.extend(
                h.txs.iter().filter_map(|(txid, entry)| {
                    entry.context.block_info().is_none().then_some(*txid)
                }),
            );
            self.retire_invalid(id, h);
        });
        drop(lock_events);
        if let Some(rescan) = self.rescan().as_mut() {
            rescan.wallets.remove(id);
        }
        self.forget_drops(id);
        (self.held_sends.lock().unwrap_or_else(|p| p.into_inner())).remove(id);
        lock(&self.returned).remove(id);
        lock(&self.held_again).remove(id);
        self.forget_shielded_passes(id);
        drop(unloaded);
        self.drain_drops();
    }

    pub(crate) fn drop_registration(&self, id: WalletId) -> Option<u64> {
        self.drop_registration_locked(id, &lock(&self.unloaded))
    }

    fn drop_registration_locked(&self, id: WalletId, unloaded: &HashSet<WalletId>) -> Option<u64> {
        (!unloaded.contains(&id)).then(|| {
            lock(&self.drop_registrations)
                .get(&id)
                .copied()
                .unwrap_or(0)
        })
    }

    /// Invalidates in-flight work and forgets queued drops under the unload lock.
    fn forget_drops(&self, id: &WalletId) {
        *lock(&self.drop_registrations).entry(*id).or_default() += 1;
        (self
            .deferred_drops
            .lock()
            .unwrap_or_else(|p| p.into_inner()))
        .retain(|(w, ..)| w != id);
        (self.carried_drops.lock().unwrap_or_else(|p| p.into_inner())).retain(|(w, _), _| w != id);
        (self.dead_children.lock().unwrap_or_else(|p| p.into_inner())).retain(|(w, ..)| w != id);
    }

    /// Tests' passes fail for want of Platform: those that pin the rules
    /// of a succeeding pass forget the failures.
    #[cfg(test)]
    pub(crate) fn forget_shielded_failures(&self) {
        (self
            .shielded_failed
            .lock()
            .unwrap_or_else(|e| e.into_inner()))
        .clear();
    }

    /// A wallet loaded again starts its shielded passes afresh: its first
    /// pass establishes its account again, and an earlier failure is not
    /// this load's.
    fn forget_shielded_passes(&self, id: &WalletId) {
        lock(&self.shielded_ready).remove(id);
        lock(&self.shielded_unmarked).remove(id);
        lock(&self.platform_addresses).remove(id);
        lock(&self.platform_credits).remove(id);
        self.auto_checks.forget(id);
        lock(&self.shielded_synced).remove(id);
        lock(&self.shielded_failed).remove(id);
    }

    /// Publishes rescan state: `f` changes the running rescan under the
    /// lock a fork's truncation is applied under, and each wallet's part
    /// is then no higher than its replay target. A truncation either
    /// lowers the target first or finds the published part.
    pub(crate) fn publish_rescan<R>(&self, f: impl FnOnce(&mut Option<RescanState>) -> R) -> R {
        let _truncating = self.truncating.lock().unwrap_or_else(|p| p.into_inner());
        let mut rescan = self.rescan();
        let out = f(&mut rescan);
        if let Some(state) = rescan.as_mut() {
            for id in state.wallets.keys().copied().collect::<Vec<_>>() {
                if let Some(s) = self.wallet_state(&id) {
                    state.truncate(&id, s.scan_target);
                }
            }
        }
        out
    }

    /// An unloaded or removed wallet joins the manager again: its events
    /// are heard, and the transactions key-wallet holds are this load's.
    /// Returns whether it was unloaded or removed.
    pub(crate) fn admit(&self, id: WalletId) -> bool {
        let mut unloaded = self.unloaded.lock().unwrap_or_else(|p| p.into_inner());
        let was = unloaded.remove(&id);
        lock(&self.observed_spends).remove(&id);
        self.history.with_wallet(id, |h| {
            h.session_held.clear();
            h.held_here.clear();
        });
        was
    }

    /// Admits those of `ids`, wallets the manager holds, still unloaded or
    /// removed ([`Self::admit`]): a load from the store registers every
    /// wallet stored and not closed, a removed one whose deletion failed
    /// too.
    pub(crate) fn admit_loaded(&self, ids: impl IntoIterator<Item = WalletId>) {
        let mut unloaded = self.unloaded.lock().unwrap_or_else(|p| p.into_inner());
        for id in ids {
            if unloaded.remove(&id) {
                lock(&self.observed_spends).remove(&id);
                self.restore.forget_wallet_checks(id, true);
                self.history.with_wallet(id, |h| {
                    h.session_held.clear();
                    h.held_here.clear();
                });
            }
        }
    }

    /// Forgets everything about a removed wallet.
    pub(crate) fn forget_wallet(&self, id: &WalletId) {
        let mut unloaded = self.unloaded.lock().unwrap_or_else(|p| p.into_inner());
        unloaded.insert(*id);
        lock(&self.observed_spends).remove(id);
        let mut lock_events = self.lock_events.lock().unwrap_or_else(|p| p.into_inner());
        lock_events.loading.remove(id);
        lock_events.pending.remove(id);
        lock_events.closed_targets.remove(id);
        lock_events.closed_incomplete.remove(id);
        drop(lock_events);
        self.restore.forget_wallet_checks(*id, false);
        self.wallets
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .remove(id);
        self.names
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .remove(id);
        (self.history).remove_wallet_with(id, |h| self.retire_invalid(id, h));
        self.forget_drops(id);
        // Its notes go with its rows: a wallet restored under the same id
        // holds nothing of them.
        (self.dropped_holds.lock().unwrap_or_else(|p| p.into_inner())).remove(id);
        (self.carried_holds.lock().unwrap_or_else(|p| p.into_inner())).remove(id);
        (self.held_sends.lock().unwrap_or_else(|p| p.into_inner())).remove(id);
        lock(&self.returned).remove(id);
        lock(&self.held_again).remove(id);
        (self.held_forks.lock().unwrap_or_else(|p| p.into_inner())).remove(id);
        self.forget_shielded_passes(id);
        drop(unloaded);
        self.drain_drops();
    }

    pub(crate) fn begin_rebroadcast_holds(&self) {
        let mut holds = self
            .rebroadcast_holds
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        holds.get_or_insert_with(HashMap::new);
    }

    pub(crate) fn end_rebroadcast_holds(&self) {
        let holds = self
            .rebroadcast_holds
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
        if let Some(holds) = holds {
            for id in holds.into_keys() {
                if let Some(reread) = self.balance_reread.get() {
                    reread(id);
                }
                self.pump.mark_history(id, None);
            }
        }
    }

    pub(crate) fn hold_rebroadcast_coins(&self, id: WalletId, coins: &[dashcore::OutPoint]) {
        if coins.is_empty() {
            return;
        }
        let mut holds = self
            .rebroadcast_holds
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if let Some(wallets) = holds.as_mut() {
            wallets.entry(id).or_default().extend(coins);
        }
    }

    /// Holds the coins of the payment `txid` of wallet `id` that is sent again, or still on its
    /// way: neither counted nor offered while it may go through ([`HeldSend`]).
    pub(crate) fn hold_sent(&self, id: WalletId, txid: Txid, sent: HeldSend) {
        let mut held = lock(&self.held_sends);
        let send = held.entry(id).or_default().entry(txid).or_default();
        send.coins.extend(sent.coins);
        send.until_a_start |= sent.until_a_start;
        send.until_over |= sent.until_over;
        send.beaten = send.beaten.into_iter().chain(sent.beaten).min();
    }

    /// The payments of wallet `id` whose coins are held now, each with those.
    fn held_sends(&self, id: &WalletId) -> Vec<(Txid, BTreeSet<OutPoint>)> {
        let held = lock(&self.held_sends).get(id).cloned().unwrap_or_default();
        if held.is_empty() {
            return Vec::new();
        }
        (self.history).read_wallet(id, |h| {
            (held.into_iter())
                .filter(|(txid, send)| {
                    let over = || send.beaten.is_some() || h.is_over(txid, &send.coins);
                    send.until_a_start || (!send.over && (send.until_over || !over()))
                })
                .map(|(txid, send)| (txid, send.coins))
                .collect()
        })
    }

    /// Coins of wallet `id` are free again: it gets those it lacks
    /// (`NetworkSession::take_returned_coins`).
    pub(crate) fn note_returned(&self, id: WalletId, mut more: Returned) {
        if more.coins.is_empty() {
            return;
        }
        more.amounts = (self.history).read_wallet(&id, |h| h.amounts_of(&more.coins));
        let mut returned = lock(&self.returned);
        self.add_returned(&mut returned, id, more);
        drop(returned);
        self.schedule_reconcile(id);
    }

    /// No coin is noted from above a cut that counts ([`Self::cut_in_store`]).
    fn add_returned(
        &self,
        returned: &mut HashMap<WalletId, Returned>,
        id: WalletId,
        mut more: Returned,
    ) {
        if let Some((height, _)) = self.wallet_state(&id).and_then(|s| s.cut) {
            more.replaced_above(height);
        }
        returned.entry(id).or_default().add(more);
    }

    /// The same for `coins` that wallet `id` watched until now: `watched` tells from the height
    /// it had read up to. That is asked for as they are noted, so no cut comes between.
    pub(crate) fn note_free(
        &self,
        id: WalletId,
        coins: BTreeSet<OutPoint>,
        dropped: BTreeSet<Txid>,
        watched: impl FnOnce(u32) -> Watched,
    ) {
        if coins.is_empty() {
            return;
        }
        let amounts = (self.history).read_wallet(&id, |h| h.amounts_of(&coins));
        let mut returned = lock(&self.returned);
        let watched = self.wallet_state(&id).map(|s| watched(s.heard_to()));
        let mut more = Returned::of(coins, dropped, watched);
        more.amounts = amounts;
        self.add_returned(&mut returned, id, more);
        drop(returned);
        self.schedule_reconcile(id);
    }

    pub(crate) fn returned_coins(&self, id: &WalletId) -> Option<Returned> {
        lock(&self.returned).get(id).cloned()
    }

    /// The store of wallet `id` is about to drop what the blocks above `height` spent, which the
    /// network replaced. It had read up to `before`. The events of that can still be to come, and
    /// older ones too; a look waits for the store.
    pub(crate) fn cut_in_store(&self, id: WalletId, height: u32, before: u32) {
        let mut wallets = self.wallets.write().unwrap_or_else(|p| p.into_inner());
        if let Some(state) = wallets.get_mut(&id) {
            // The store may never have had the last height: one that waits at a cut is dropped.
            let before = before.max(state.synced_height);
            let (at, read) = state.cut.unwrap_or((height, before));
            state.cut = Some((at.min(height), read.max(before)));
        }
        drop(wallets);
        // After that: coins noted from here on have it from there.
        if let Some(waiting) = lock(&self.returned).get_mut(&id) {
            waiting.replaced_above(height);
        }
    }

    /// The wallet's store or its chain has news: coins that are free again may be told now.
    pub(crate) fn look_for_returned(&self, id: WalletId) {
        if lock(&self.returned).contains_key(&id) || !self.held_until_over(&id).is_empty() {
            self.schedule_reconcile(id);
        }
    }

    /// A replay is due for `coins`, which wallet `id` has, or lacks.
    pub(crate) fn note_held_again(&self, id: &WalletId, coins: &BTreeSet<OutPoint>, has: bool) {
        let mut held = lock(&self.held_again);
        (held.entry(*id).or_default()).extend(coins.iter().map(|coin| (*coin, has)));
    }

    /// Whether a replay was due for `coin`, which wallet `id` lacked.
    pub(crate) fn is_watched(&self, id: &WalletId, coin: &OutPoint) -> bool {
        let held = lock(&self.held_again);
        (held.get(id).and_then(|held| held.get(coin))).is_some_and(|has| !has)
    }

    /// That is over for `coins`. Returns those that the wallet had.
    pub(crate) fn forget_held_again(
        &self,
        id: &WalletId,
        coins: &BTreeSet<OutPoint>,
    ) -> BTreeSet<OutPoint> {
        let mut held = lock(&self.held_again);
        let Some(held) = held.get_mut(id) else {
            return BTreeSet::new();
        };
        (held.extract_if(.., |coin, has| *has && coins.contains(coin)))
            .map(|(coin, _)| coin)
            .collect()
    }

    /// See [`Returned::again`].
    pub(crate) fn reads_again(&self, id: &WalletId, from: u32) {
        let mut returned = lock(&self.returned);
        let again = &mut returned.entry(*id).or_default().again;
        *again = Some(again.map_or(from, |before| before.min(from)));
    }

    /// The scan is at `from` or below. Whether that was all: blocks may be wanted from lower on
    /// by now.
    pub(crate) fn went_back(&self, id: &WalletId, from: u32) -> bool {
        let mut returned = lock(&self.returned);
        let Some(waiting) = returned.get_mut(id) else {
            return true;
        };
        if waiting.again.is_some_and(|again| again < from) {
            return false;
        }
        waiting.again = None;
        if waiting.coins.is_empty() {
            returned.remove(id);
        }
        true
    }

    /// [`Returned::looked`].
    pub(crate) fn looked_for_returned(&self, id: &WalletId, look: &Look) -> bool {
        let mut returned = lock(&self.returned);
        let Some(waiting) = returned.get_mut(id) else {
            return false;
        };
        let slow = waiting.looked(look);
        if waiting.coins.is_empty() && waiting.again.is_none() {
            returned.remove(id);
        }
        drop(returned);
        self.show_late(id);
        slow
    }

    /// The wallet has `coins`, which were free again.
    pub(crate) fn settle_returned(&self, id: &WalletId, coins: &BTreeSet<OutPoint>) {
        if let Some(waiting) = lock(&self.returned).get_mut(id) {
            waiting.settle(coins);
        }
        self.show_late(id);
    }

    fn processed_height(&self, id: &WalletId) -> u32 {
        self.wallet_state(id)
            .map_or(u32::MAX, |s| s.processed_height)
    }

    /// What Home's Dash has of coins that take longer: those whose own payment is in a block or
    /// locked, as the history has it now.
    fn show_late(&self, id: &WalletId) {
        let _turn = lock(&self.late_turn);
        let processed = self.processed_height(id);
        let waiting = lock(&self.returned).get(id).map(|w| w.late(processed));
        let late = match waiting {
            Some(coins) if !coins.is_empty() => (self.history).read_wallet(id, |h| {
                let stands = |coin: &OutPoint| {
                    (h.txs.get(&coin.txid)).is_some_and(crate::history::TxEntry::network_has)
                };
                (coins.iter().filter(|(coin, _)| stands(coin)))
                    .map(|(_, amount)| amount)
                    .sum()
            }),
            _ => 0,
        };
        let changed = self.update_wallet_state(*id, |s| {
            let changed = s.late != late;
            s.late = late;
            changed
        });
        if changed {
            self.pump.mark_balances(*id);
        }
    }

    /// The payments of wallet `id` held until they are over ([`HeldSend::until_over`]).
    pub(crate) fn held_until_over(&self, id: &WalletId) -> BTreeMap<Txid, BTreeSet<OutPoint>> {
        let held: Vec<(Txid, BTreeSet<OutPoint>)> =
            (lock(&self.held_sends).get(id).into_iter().flatten())
                .filter(|(_, send)| send.until_over && !send.over)
                .map(|(txid, send)| (*txid, send.coins.clone()))
                .collect();
        if held.is_empty() {
            return BTreeMap::new();
        }
        let in_a_block = |h: &crate::history::WalletHistory, txid: &Txid| {
            (h.txs.get(txid)).is_some_and(|e| e.context.block_info().is_some())
        };
        (self.history).read_wallet(id, |h| {
            (held.into_iter())
                .filter(|(txid, _)| !in_a_block(h, txid))
                .collect()
        })
    }

    /// The payments `txids` of wallet `id` are over for good: nothing is held for them.
    pub(crate) fn sends_over<'a>(&self, id: &WalletId, txids: impl Iterator<Item = &'a Txid>) {
        let mut held = lock(&self.held_sends);
        for txid in txids {
            if let Some(send) = held.get_mut(id).and_then(|sends| sends.get_mut(txid)) {
                send.over = true;
            }
        }
    }

    /// The coins of wallet `id` held for payments other than `txid`.
    pub(crate) fn held_for_others(&self, id: &WalletId, txid: &Txid) -> BTreeSet<OutPoint> {
        (self.held_sends(id).into_iter())
            .filter(|(other, _)| other != txid)
            .flat_map(|(_, coins)| coins)
            .collect()
    }

    pub(crate) fn rebroadcast_held(&self, id: &WalletId) -> BTreeSet<dashcore::OutPoint> {
        self.rebroadcast_held_but(id, None)
    }

    /// [`Self::rebroadcast_held`] for the payment `again`, which is sent once more: the coins
    /// only it holds are not among them, unless it was abandoned since.
    pub(crate) fn rebroadcast_held_but(
        &self,
        id: &WalletId,
        again: Option<&Txid>,
    ) -> BTreeSet<dashcore::OutPoint> {
        let again = again.filter(|t| {
            (self.history).read_wallet(id, |h| h.txs.get(*t).is_none_or(|e| !e.is_abandoned()))
        });
        let sent: BTreeSet<OutPoint> = (self.held_sends(id).into_iter())
            .filter(|(txid, _)| Some(txid) != again)
            .flat_map(|(_, coins)| coins)
            .collect();
        let holds = self
            .rebroadcast_holds
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        (holds.as_ref())
            .and_then(|wallets| wallets.get(id))
            .into_iter()
            .flatten()
            .copied()
            .chain(sent)
            .collect()
    }

    /// The held coins of the payments of wallet `id` that its history does not list.
    pub(crate) fn held_unlisted(&self, id: &WalletId) -> BTreeSet<dashcore::OutPoint> {
        let held = self.held_sends(id);
        (self.history).read_wallet(id, |h| {
            (held.into_iter())
                .filter(|(txid, _)| !h.txs.contains_key(txid))
                .flat_map(|(_, coins)| coins)
                .collect()
        })
    }

    /// The stored chain data is checked until the value drops: hosts hear of
    /// it once that takes [`CHECK_QUIET`].
    pub(crate) fn checking_data(self: &Arc<Self>, rt: &tokio::runtime::Handle) -> CheckingData {
        self.tracker().check_begins();
        let hub = Arc::clone(self);
        let shown = rt.spawn(async move {
            tokio::time::sleep(CHECK_QUIET).await;
            hub.pump.mark_sync();
            // One that no longer moves says nothing by itself: the host hears
            // for how long.
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(60)).await;
                hub.pump.mark_sync();
            }
        });
        CheckingData {
            hub: Arc::clone(self),
            shown,
        }
    }

    /// Check `number` has looked through `done` of the `size` bytes of the
    /// stored chain data.
    pub(crate) fn data_checked(&self, number: u64, done: u64, size: u64) {
        let percent = (done.min(size) * 100).checked_div(size).unwrap_or(100);
        let percent = u8::try_from(percent).ok().filter(|p| *p < 100);
        self.tracker().check_moved(number, DataCheck { percent });
        self.pump.mark_sync();
    }

    pub(crate) fn set_spv_running(&self, running: bool) {
        if let Some(trust) = self.trust.get() {
            trust.note_spv_running(running);
        }
        if self.tracker().set_running(running) {
            self.pump.mark_sync();
        }
    }

    /// A funding locks coins of `id` for its build alone: until
    /// [`Self::let_go_of_balance`], no balance is taken, neither an event's nor
    /// a read's. Both are called under the manager's write lock, with the
    /// locks; the release then hands over the balances.
    pub(crate) fn hold_balance(&self, id: WalletId) {
        lock(&self.balance_held).insert(id);
    }

    pub(crate) fn let_go_of_balance(&self, id: &WalletId) {
        lock(&self.balance_held).remove(id);
    }

    fn balance_held(&self, id: &WalletId) -> bool {
        lock(&self.balance_held).contains(id)
    }

    /// Applies a wallet event's balance snapshot. Returns whether the
    /// visible balances changed.
    ///
    /// A snapshot with locked coins may have been taken while a funding
    /// held its temporary locks ([`Self::hold_balance`]), and come after they
    /// were released: it is not applied, and the balances are read again.
    ///
    /// The snapshot comes without the excluded coins' share
    /// (`crate::withhold`): while the wallet may hold some, it is not
    /// applied, and the balances are read again from the manager with it,
    /// so no read pairs one with the other's share.
    fn update_balance(
        &self,
        id: WalletId,
        balance: &WalletCoreBalance,
        accounts: &BTreeMap<AccountType, WalletCoreBalance>,
    ) -> bool {
        if self.balance_held(&id) {
            return false;
        }
        let locked = balance.locked() > 0 || accounts.values().any(|b| b.locked() > 0);
        if let Some(reread) = self.balance_reread.get()
            && (locked || self.may_withhold(&id))
        {
            reread(id);
            return false;
        }
        let changed = self.write_balances(id, balance, accounts, None, None);
        self.reread_if_locked(id, balance, accounts);
        changed
    }

    /// Balances with locked coins were read while a funding held its
    /// temporary locks, or while the restore holds are in effect (their
    /// exact figure is read from the manager's coins): they are read
    /// again.
    fn reread_if_locked(
        &self,
        id: WalletId,
        balance: &WalletCoreBalance,
        accounts: &BTreeMap<AccountType, WalletCoreBalance>,
    ) {
        let held = (self.history).read_wallet(&id, |h| !h.restore_holds_in_effect().is_empty());
        if (held || balance.locked() > 0 || accounts.values().any(|b| b.locked() > 0))
            && let Some(reread) = self.balance_reread.get()
        {
            reread(id);
        }
    }

    /// Reconcile a fork before overwriting the wallet's pre-fork coin read.
    /// The caller holds the manager lock across both.
    pub(crate) fn observe_coins(&self, id: WalletId, core: &ManagedWalletInfo) {
        self.detect_truncation(id, core);
        let processed = core.last_processed_height();
        self.update_wallet_state(id, |s| {
            s.processed_height = s.processed_height.max(processed)
        });
        let released = self
            .history
            .with_wallet(id, |h| h.fork_restores.record_read(core));
        if released && let Some(reread) = self.balance_reread.get() {
            reread(id);
        }
    }

    /// Applies the balances of `core`, read from the manager under its
    /// lock, with the excluded coins' share and what of it the restore
    /// holds keep back, unless the wallet is unloaded; announces them when
    /// they changed.
    pub(crate) fn apply_balance_read(&self, id: WalletId, core: &ManagedWalletInfo) {
        #[cfg(test)]
        (self.rereads_at_guard).fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let unloaded = self.unloaded.lock().unwrap_or_else(|p| p.into_inner());
        #[cfg(test)]
        (self.rereads_at_guard).fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        if unloaded.contains(&id) || self.balance_held(&id) {
            return;
        }
        let excluded = self.excluded_share(id, core);
        let held = self.restore_held_in(id, core, &excluded);
        let (balance, accounts) = (core.balance(), core.account_balances());
        if self.write_balances(id, &balance, &accounts, Some(excluded), Some(held)) {
            self.pump.mark_balances(id);
        }
    }

    /// Takes the balances, with the excluded coins' share, and the scan heights of `core`,
    /// read from the manager under its lock.
    pub(crate) fn take_core(&self, id: WalletId, core: &ManagedWalletInfo) {
        let _reading = lock(&self.unloaded);
        let excluded = self.excluded_share(id, core);
        let waiting = excluded.waiting();
        let read = WalletState {
            birth_height: core.birth_height(),
            synced_height: core.synced_height(),
            processed_height: core.last_processed_height(),
            first_generation: Some(core.account_generation()),
            balance: core.balance(),
            accounts: core.account_balances(),
            excluded,
            ..WalletState::default()
        };
        #[cfg(test)]
        self.balance_write_pause();
        if self.balance_held(&id) {
            self.update_wallet_state(id, |s| {
                let (balance, accounts) = (s.balance, std::mem::take(&mut s.accounts));
                let excluded = std::mem::take(&mut s.excluded);
                s.take_core(WalletState {
                    balance,
                    accounts,
                    excluded,
                    ..read
                });
            });
            return;
        }
        self.update_wallet_state(id, |s| s.take_core(read));
        self.release_settled(id, waiting);
    }

    #[cfg(test)]
    fn balance_write_pause(&self) {
        if let Some((reached, release)) = lock(&self.pause_balance_write).take() {
            reached.wait();
            release.wait();
        }
    }

    /// Lets go of the share of each coin of `waiting`, read as waiting for
    /// its rescan with balances just written, whose hold went meanwhile: a
    /// release between that read and its write must not be undone. The
    /// confirmed share of a released coin the restore holds keep back joins
    /// their figure, which skipped it while it was excluded
    /// ([`Self::restore_held_in`]).
    pub(crate) fn release_settled(&self, id: WalletId, waiting: BTreeSet<dashcore::OutPoint>) {
        if waiting.is_empty() {
            return;
        }
        let held = self.rescan_held(&id);
        let gone: BTreeSet<dashcore::OutPoint> = waiting.difference(&held).copied().collect();
        if gone.is_empty() {
            return;
        }
        let (txids, inputs) = self.history.read_wallet(&id, |h| h.restore_held_coins());
        self.update_wallet_state(id, |s| {
            let (mut held_confirmed, mut held_unconfirmed) = (0u64, 0u64);
            for share in (gone.iter())
                .filter(|o| txids.contains(&o.txid) || inputs.contains(*o))
                .filter_map(|o| s.excluded.rescan_share(o))
            {
                held_confirmed = held_confirmed.saturating_add(share.confirmed());
                held_unconfirmed = held_unconfirmed.saturating_add(share.unconfirmed());
            }
            s.excluded.release_rescan(&gone);
            s.restore_held.confirmed = s.restore_held.confirmed.saturating_add(held_confirmed);
            s.restore_held.unconfirmed =
                s.restore_held.unconfirmed.saturating_add(held_unconfirmed);
        });
        self.pump.mark_balances(id);
    }

    /// `excluded`: the excluded coins' share read with the balances;
    /// `None` keeps the last one (an event's snapshot). `restore_held`:
    /// what the restore holds keep back, split by bucket, read from
    /// the manager's coins; `None` (an event's snapshot) keeps the last
    /// reading, raised to the history's bound until the coins are read
    /// again.
    fn write_balances(
        &self,
        id: WalletId,
        balance: &WalletCoreBalance,
        accounts: &BTreeMap<AccountType, WalletCoreBalance>,
        excluded: Option<crate::withhold::Excluded>,
        restore_held: Option<crate::restore_gate::RestoreHeld>,
    ) -> bool {
        let waiting = (excluded.as_ref()).map_or_else(BTreeSet::new, |e| e.waiting());
        let bound = match restore_held {
            Some(_) => crate::restore_gate::RestoreHeld::default(),
            None => self.history.read_wallet(&id, |h| h.restore_held_value()),
        };
        let changed = {
            let mut map = self.wallets.write().unwrap_or_else(|p| p.into_inner());
            let state = map.entry(id).or_default();
            let before = state.balances();
            state.restore_held = restore_held.unwrap_or(crate::restore_gate::RestoreHeld {
                confirmed: state.restore_held.confirmed.max(bound.confirmed),
                unconfirmed: state.restore_held.unconfirmed.max(bound.unconfirmed),
            });
            state.balance = *balance;
            for (t, b) in accounts {
                state.accounts.insert(*t, *b);
            }
            if let Some(excluded) = excluded {
                state.excluded = excluded;
                state.reread_due = false;
            }
            before != state.balances()
        };
        self.release_settled(id, waiting);
        changed
    }

    /// After the restore holds changed: the history's bound on what they
    /// keep out of the spendable balance at once, and the manager's coins
    /// read again for the exact figure. Announces the balance when it
    /// changed.
    pub(crate) fn refresh_restore_held(&self, id: WalletId) {
        let (held, in_effect) = (self.history).read_wallet(&id, |h| {
            (
                h.restore_held_value(),
                !h.restore_holds_in_effect().is_empty(),
            )
        });
        let changed = {
            let mut map = self.wallets.write().unwrap_or_else(|p| p.into_inner());
            let Some(state) = map.get_mut(&id) else {
                return;
            };
            if !in_effect && state.restore_held == crate::restore_gate::RestoreHeld::default() {
                return;
            }
            let before = state.balances();
            state.restore_held = if in_effect {
                crate::restore_gate::RestoreHeld {
                    confirmed: state.restore_held.confirmed.max(held.confirmed),
                    unconfirmed: state.restore_held.unconfirmed.max(held.unconfirmed),
                }
            } else {
                held
            };
            before != state.balances()
        };
        if changed {
            self.pump.mark_balances(id);
        }
        if let Some(reread) = self.balance_reread.get() {
            reread(id);
        }
    }

    /// Records the fully mixed balance the CoinJoin view computed and
    /// announces it as a balance change when it differs.
    pub(crate) fn set_fully_mixed(&self, id: WalletId, value: u64) {
        let changed = {
            let mut map = self.wallets.write().unwrap_or_else(|p| p.into_inner());
            let Some(state) = map.get_mut(&id) else {
                return;
            };
            let before = state.balances();
            state.fully_mixed = Some(value);
            before != state.balances()
        };
        if changed {
            self.pump.mark_balances(id);
        }
    }

    /// Whether wallet `id`'s checkpoint is below its scan target: a rescan
    /// or replay is bringing its coins back.
    fn scanning(&self, id: &WalletId) -> bool {
        (self.wallets.read().unwrap_or_else(|p| p.into_inner()))
            .get(id)
            .is_some_and(|s| s.synced_height < s.scan_target)
    }

    /// Re-reads wallet `id`'s dropped rows, whose state follows the scan
    /// ([`crate::history::scan_facts`]): when it ends, is cancelled, or an
    /// abandon batch is done.
    pub(crate) fn mark_drops(&self, id: WalletId) {
        let txids: Vec<Txid> = self
            .history
            .read_wallet(&id, |h| h.drops.keys().copied().collect());
        if !txids.is_empty() {
            self.pump.mark_history(id, Some(&txids));
        }
        let _ = self.settle_rescan_holds(id, None);
    }

    /// Coins of wallet `id` that still wait for the rescan or the old
    /// SPV client to stop: neither counted nor offered.
    pub(crate) fn rescan_held(&self, id: &WalletId) -> BTreeSet<dashcore::OutPoint> {
        self.rescan_held_but(id, None)
    }

    /// [`Self::rescan_held`], as [`Self::rebroadcast_held_but`].
    pub(crate) fn rescan_held_but(
        &self,
        id: &WalletId,
        again: Option<&Txid>,
    ) -> BTreeSet<dashcore::OutPoint> {
        let mut coins = self.rebroadcast_held_but(id, again);
        self.history
            .read_wallet(id, |h| coins.extend(h.rescan_holds.keys()));
        coins
    }

    /// Lets go of wallet `id`'s holds whose rescan is back, and reads its
    /// balances again when one went. `synced` is key-wallet's synced
    /// height, read under the manager's lock: the hub's can be raised past
    /// a rewind by a height event queued before it. Without it, a hold the
    /// hub's state shows back asks for the balance reread, which reads it.
    /// Returns the released coins, whose marks the caller drops
    /// (`NetworkSession::forget_released_holds`).
    pub(crate) fn settle_rescan_holds(
        &self,
        id: WalletId,
        synced: Option<u32>,
    ) -> BTreeSet<dashcore::OutPoint> {
        let holds = self.history.read_wallet(&id, |h| h.rescan_holds.clone());
        if holds.is_empty() {
            return BTreeSet::new();
        }
        let state = self.wallet_state(&id);
        let rescanning = (self.rescan().as_ref()).is_some_and(|r| r.replaying(&id));
        let mut back = crate::rescan_hold::back(&holds, state.as_ref(), rescanning, synced);
        let retrying = self.rebroadcast_held(&id);
        back.retain(|o| !retrying.contains(o));
        if back.is_empty() {
            return BTreeSet::new();
        }
        if synced.is_none() {
            if let Some(reread) = self.balance_reread.get() {
                reread(id);
            }
            return BTreeSet::new();
        }
        let released: BTreeSet<dashcore::OutPoint> = self.history.with_wallet(id, |h| {
            let mut gone = BTreeSet::new();
            for o in back {
                if h.rescan_holds.contains_key(&o) && h.rescan_holds.get(&o) == holds.get(&o) {
                    h.rescan_holds.remove(&o);
                    gone.insert(o);
                }
            }
            gone
        });
        if !released.is_empty() {
            tracing::info!(wallet = %id, coins = released.len(), "coins given back are released: their rescan is back");
            self.update_wallet_state(id, |s| s.excluded.release_rescan(&released));
            if let Some(reread) = self.balance_reread.get() {
                reread(id);
            }
            self.pump.mark_balances(id);
            // The abandoned payments that spent them no longer say their
            // coins are being checked.
            let spenders: Vec<Txid> = self.history.read(&id, |txs| {
                (txs.iter())
                    .filter(|(_, e)| {
                        e.is_abandoned()
                            && (e.tx.input.iter()).any(|i| released.contains(&i.previous_output))
                    })
                    .map(|(t, _)| *t)
                    .collect()
            });
            if !spenders.is_empty() {
                self.pump.mark_history(id, Some(&spenders));
            }
        }
        released
    }

    /// Advances the wallet's scan heights. Returns whether the wallet
    /// started or stopped catching up.
    fn update_heights(&self, id: WalletId, synced: Option<u32>, processed: Option<u32>) -> bool {
        let tip = synced.and_then(|_| self.tracker().network_tip());
        let mut map = self.wallets.write().unwrap_or_else(|p| p.into_inner());
        let state = map.entry(id).or_default();
        let catching_up = state.catching_up();
        if let Some(h) = synced {
            state.synced_height = h;
            state.heard_height = Some(h);
            state.cut = state.cut.filter(|(_, before)| h <= *before);
            state.scan_target = state.scan_target.max(h);
            if tip.is_some_and(|t| h.saturating_add(LIVE_DEPTH) >= t) {
                state.tip_checkpoint = Some(h);
            }
        }
        if let Some(h) = processed {
            state.processed_height = state.processed_height.max(h);
        }
        catching_up != state.catching_up()
    }

    /// A fork truncated wallet `id` to `height`: the wallet dropped what
    /// the blocks above recorded, kept their InstantSend-locked
    /// transactions unconfirmed and lowered its heights. The hub's heights
    /// follow it, and so do the history, the sweep chunks a winner in
    /// those blocks beat, the running rescan and the replay record. Applied
    /// once: a truncation found ([`Self::detect_truncation`]) only while the
    /// hub's processed height is above `height`, and the event of one found
    /// (at its height, or above it with nothing to lower) not at all.
    /// Returns whether it was applied.
    pub(crate) fn apply_truncation(
        &self,
        _truncating: &std::sync::MutexGuard<'_, ()>,
        id: WalletId,
        height: u32,
        found: Truncated<'_>,
        balance: &WalletCoreBalance,
        accounts: &BTreeMap<AccountType, WalletCoreBalance>,
    ) -> bool {
        let detected = matches!(found.restored, ForkRestorations::Detected { .. });
        // The spends observed above the height went with the fork.
        if let Some(observed) = lock(&self.observed_spends).get_mut(&id) {
            observed.retain(|_, h| *h <= height);
        }
        let lowered = {
            let mut map = self.wallets.write().unwrap_or_else(|p| p.into_inner());
            let state = map.entry(id).or_default();
            // Also where the cut was found before: a height told since then is from before it.
            state.heard_height = state.heard_height.map(|heard| heard.min(height));
            // An event is matched to a found truncation by its height
            // alone. A truncation found from a dropped height is never
            // found above its own event's height while that event reaches
            // the hub before the new chain's progress past it does. One
            // found from what key-wallet lost can be: its event, lower,
            // then applies again, and only lowers what the first lowered.
            let heard = !detected
                && state.detected.is_some_and(|d| {
                    height == d || (height > d && state.processed_height <= height)
                });
            if heard || (!detected && state.detected.is_some_and(|d| height <= d)) {
                state.detected = None;
            }
            let news = !heard && (!detected || state.processed_height > height || found.regained);
            news.then(|| {
                let catching_up = state.catching_up();
                let from = state.scan_target.max(state.processed_height);
                let checkpoint_lowered = height < state.synced_height;
                state.synced_height = state.synced_height.min(height);
                state.scan_target = state.scan_target.min(height);
                state.processed_height = state.processed_height.min(height);
                if detected {
                    state.detected = Some(height);
                }
                (from, catching_up != state.catching_up(), checkpoint_lowered)
            })
        };
        if let Some(waiting) = lock(&self.returned).get_mut(&id) {
            waiting.replaced_above(height);
        }
        let Some((from, flipped, checkpoint_lowered)) = lowered else {
            if let ForkRestorations::Reported(coins) = found.restored
                && self.history.hold_fork_restorations(id, coins)
                && self.update_balance(id, balance, accounts)
            {
                self.pump.mark_balances(id);
            }
            return false;
        };
        (self.truncations).fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        #[cfg(test)]
        if let Some((reached, release)) = self.pause_truncation.lock().unwrap().take() {
            reached.wait();
            release.wait();
        }
        self.note_sweep_news(id, crate::coinjoin::SweepNews::Truncated { height });
        self.note_held_fork(id, height);
        // What spent those may be gone with its block.
        let watched: BTreeSet<OutPoint> = (lock(&self.held_again).get_mut(&id).into_iter())
            .flat_map(|held| held.extract_if(.., |_, has| !*has))
            .map(|(coin, _)| coin)
            .collect();
        self.note_returned(
            id,
            Returned::of(watched, BTreeSet::new(), Some(Watched::to(height))),
        );
        let changed = self.history.truncate(
            id,
            height,
            found.removed,
            found.unconfirmed,
            found.unlocked,
            found.restored,
        );
        // What made a coin that waits may be out of its block now.
        self.show_late(&id);
        self.look_for_returned(id);
        self.rebuild_restore_holds_after_truncation(id);
        // A reader of the wallet's checkpoint hears it go down, as it hears
        // every advance.
        let rescan_moved = self
            .rescan()
            .as_mut()
            .is_some_and(|rescan| rescan.truncate(&id, height));
        if rescan_moved || checkpoint_lowered {
            self.pump.mark_sync();
        }
        if let Some(replay) = self.replay.get().and_then(std::sync::Weak::upgrade) {
            replay.note(crate::replay_record::ReplayNote::Truncated {
                wallet: id,
                height,
                from,
            });
        }
        if !changed.is_empty() {
            self.pump.mark_history(id, Some(&changed));
        }
        let replaced = (self.history).read_wallet(&id, |h| {
            (changed.iter()).any(|t| h.fork_replaced.contains_key(t))
        });
        if replaced {
            self.claim_replaced(id, Some(height));
        }
        self.mark_young(id);
        if self.update_balance(id, balance, accounts) || flipped {
            self.pump.mark_balances(id);
        }
        true
    }

    /// Applies a truncation of wallet `id` that no event announced
    /// (dash-spv truncates with its event monitor stopped), read with
    /// `core` under the manager's lock. Returns the height when applied.
    ///
    /// A fork shows in one of three ways. Key-wallet's processed height is
    /// below the hub's: only a truncation lowers it. Or the replacement
    /// chain regained that height before this check, and the fork shows in
    /// what key-wallet lost: a transaction the history holds in a block
    /// that is not final, which key-wallet held this session and now holds
    /// no record of, or holds out of a block; or a block spend key-wallet
    /// observed above the ChainLocks at the last check that it no longer
    /// observes, whose coin it holds unspent again (only `truncate_above`
    /// gives one back). The fork is applied at the lowest of key-wallet's
    /// height and the heights those prove changed, less one.
    ///
    /// The history drops the transactions mined above that height that
    /// key-wallet no longer holds, and keeps those it holds out of a block
    /// (InstantSend-locked) unconfirmed. The new chain may have advanced
    /// past the fork before the check, so the height can be above it: the
    /// same applies below it to the transactions key-wallet held this
    /// session and neither holds in a block nor finalized, unless the
    /// history has them in a ChainLocked block (no fork replaces one). A
    /// record only read from storage stays: key-wallet never held it, and
    /// nothing tells it apart from one mined below the fork. A ProRegTx the
    /// history keeps out of sight (a contact's record) has no height: it
    /// goes when key-wallet held it this session and now neither holds nor
    /// finalized it. Key-wallet's ChainLock bounds nothing here: it can be
    /// the new chain's.
    pub(crate) fn detect_truncation(
        &self,
        id: WalletId,
        core: &key_wallet::wallet::managed_wallet_info::ManagedWalletInfo,
    ) -> Option<u32> {
        use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;
        let truncating = self.truncating.lock().unwrap_or_else(|p| p.into_inner());
        let processed = core.last_processed_height();
        let hub_processed = self.wallet_state(&id).map(|s| s.processed_height)?;
        let dropped = processed < hub_processed;
        // No fork removes a spend at or below a ChainLock, and key-wallet
        // forgets one there once final: only those above can show a fork.
        let boundary = (core.metadata.last_applied_chain_lock.as_ref())
            .map(|c| c.block_height)
            .max(self.tracker().chainlock_height())
            .unwrap_or(0);
        let observed = core.observed_spent_outpoints();
        let above = (observed.iter())
            .filter(|(_, h)| **h > boundary)
            .map(|(o, h)| (*o, *h))
            .collect();
        let last = lock(&self.observed_spends).insert(id, above);
        let funding = core.accounts.all_funding_accounts();
        let unspent = |o: &dashcore::OutPoint| funding.iter().any(|a| a.utxos.contains_key(o));
        let vanished = (last.iter().flatten())
            .filter(|(o, h)| **h > boundary && !observed.contains_key(*o) && unspent(o))
            .map(|(_, h)| *h)
            .min();
        let accounts = core.accounts.all_accounts();
        let mut records: HashMap<Txid, (bool, bool)> = HashMap::new();
        for (t, r) in (accounts.iter())
            .flat_map(|a| a.transactions().iter())
            .filter(|(_, r)| crate::history::is_wallets(r))
        {
            let record = records.entry(*t).or_default();
            record.0 |= r.context.block_info().is_some();
            record.1 |= matches!(r.context, TransactionContext::InstantSend(_));
        }
        let finalized = |t: &Txid| accounts.iter().any(|a| a.transaction_is_finalized(t));
        let still_recorded = |t: &Txid| accounts.iter().any(|a| a.transactions().contains_key(t));
        let (mut removed, mut unconfirmed, mut unlocked) = (Vec::new(), Vec::new(), Vec::new());
        // The lowest block of a transaction key-wallet held this session
        // that it no longer holds there.
        let mut lost_at: Option<u32> = None;
        self.history.read_wallet(&id, |h| {
            for (txid, entry) in &h.txs {
                let Some(mined) = entry.context.block_info().map(|b| b.height()) else {
                    continue;
                };
                // Key-wallet has no say in it: `HistoryStore::truncate` takes it out.
                if h.in_a_spent_block(txid) {
                    continue;
                }
                let is_final = matches!(entry.context, TransactionContext::InChainLockedBlock(_))
                    || finalized(txid);
                let held_here = h.session_held.contains(txid) && !is_final;
                if mined <= processed && !held_here {
                    continue;
                }
                let lost = match records.get(txid) {
                    None => &mut removed,
                    Some((true, _)) => continue,
                    Some((false, record_locked)) => {
                        if crate::history::out_of_block_stays_locked([
                            *record_locked,
                            crate::history::instant_locked(entry),
                            core.instant_send_locks().contains(txid),
                            h.session_locks.contains(txid),
                        ]) {
                            &mut unconfirmed
                        } else {
                            &mut unlocked
                        }
                    }
                };
                if held_here {
                    lost_at = Some(lost_at.map_or(mined, |l| l.min(mined)));
                } else if !dropped {
                    // Above key-wallet's height with no record this session:
                    // a block it has yet to reach, unless its height fell.
                    continue;
                }
                lost.push(*txid);
            }
            // A ProRegTx kept out of sight has no height: one key-wallet
            // held this session, and now neither holds in an account nor
            // has finalized, went with the fork.
            removed.extend(
                (h.hidden())
                    .map(|(t, _)| *t)
                    .filter(|t| h.session_held.contains(t) && !still_recorded(t) && !finalized(t)),
            );
        });
        let regained = !dropped && (lost_at.is_some() || vanished.is_some());
        if !dropped && !regained {
            return None;
        }
        let height = (lost_at.into_iter().chain(vanished))
            .map(|h| h.saturating_sub(1))
            .fold(processed, u32::min);
        self.apply_truncation(
            &truncating,
            id,
            height,
            Truncated {
                removed: &removed,
                unconfirmed: &unconfirmed,
                unlocked: &unlocked,
                restored: ForkRestorations::Detected {
                    core,
                    prior: hub_processed,
                },
                regained,
            },
            &core.balance(),
            &core.account_balances(),
        )
        .then(|| {
            tracing::warn!(wallet = %id, height, regained, removed = removed.len(), unconfirmed = unconfirmed.len(), "applied a fork truncation no event announced");
            height
        })
    }

    /// Marks history entries whose confirmation count changed with a new
    /// wallet tip.
    fn mark_young(&self, id: WalletId) {
        let tip = self.wallet_state(&id).map(|s| s.tip()).unwrap_or(0);
        let young = self.history.young_txids(&id, tip);
        if !young.is_empty() {
            self.pump.mark_history(id, Some(&young));
        }
    }

    /// Returns the transactions the event carries.
    pub(crate) fn apply_wallet_event(&self, event: &WalletEvent) -> Vec<Txid> {
        let id = WalletId(event.wallet_id());
        let unloaded = self.unloaded.lock().unwrap_or_else(|p| p.into_inner());
        if unloaded.contains(&id) {
            return Vec::new();
        }
        #[cfg(test)]
        if let Some((reached, release)) = self.pause_event.lock().unwrap().take() {
            reached.wait();
            release.wait();
        }
        let now = Some(unix_now());
        self.run_sweep_retry(id);
        let paid = crate::platform::paid_in_blocks(event);
        if !paid.is_empty()
            && let Some(note) = self.payout_blocks.get()
        {
            note(id, paid);
        }
        let carried = carried_txids(event);
        if !carried.is_empty() {
            self.history
                .with_wallet(id, |h| h.session_held.extend(&carried));
        }
        match event {
            WalletEvent::TransactionDetected {
                record,
                balance,
                account_balances,
                ..
            } => {
                // A contact's record shows nowhere; a ProRegTx among them is
                // kept out of sight for its collateral, as at a load.
                if self
                    .history
                    .with_wallet_records(id, |h, locks| h.upsert_with_locks(record, now, locks))
                {
                    let live = learned_live(&record.context, self.tracker().network_tip());
                    if live || self.scanned_to_tip(&id) {
                        self.pump.mark_new_txs(id, &[(record.txid, live)]);
                    }
                }
                if crate::history::is_wallets(record) {
                    self.pump.mark_history(id, Some(&[record.txid]));
                }
                self.check_funded(id, BTreeSet::from([record.txid]));
                #[cfg(test)]
                let skip = self
                    .skip_dead_hook
                    .load(std::sync::atomic::Ordering::SeqCst);
                #[cfg(not(test))]
                let skip = false;
                if matches!(record.context, TransactionContext::Mempool)
                    && !skip
                    && let Some(start) = self.swept_dead.get()
                    && let Some(registration) = self.drop_registration_locked(id, &unloaded)
                {
                    let dead = self.history.read_wallet(&id, |h| {
                        std::iter::once(record.txid)
                            .chain(
                                record
                                    .transaction
                                    .input
                                    .iter()
                                    .map(|i| i.previous_output.txid),
                            )
                            .filter_map(|t| Some((t, h.dead_claim(&t)?)))
                            .collect::<crate::tx_actions::Dead>()
                    });
                    if !dead.is_empty() {
                        start(id, registration, dead);
                    }
                }
                // An event queued before an Abandon this session took its
                // transaction carries the balance from before the sweep:
                // read the manager's instead. One queued while the entry
                // is still abandoned, whatever its own context, is that
                // too; after a restart an event is the transaction seen
                // again, with its own balance.
                let (stale, defeated) = (self.history).read_wallet(&id, |h| {
                    let defeated = h.defeats.contains_key(&record.txid);
                    let stale = h.abandoned_here.contains(&record.txid)
                        && (matches!(record.context, TransactionContext::Mempool)
                            || h.txs.get(&record.txid).is_some_and(|e| e.is_abandoned()));
                    (stale, defeated)
                });
                if !defeated {
                    if stale {
                        if let Some(reread) = self.balance_reread.get() {
                            reread(id);
                        }
                    } else if self.update_balance(id, balance, account_balances) {
                        self.pump.mark_balances(id);
                    }
                }
                // First seen through its InstantSend lock: evidence. In
                // the mempool: none (BL-76).
                if let TransactionContext::InstantSend(lock) = &record.context {
                    self.note_seen(id, [record.txid]);
                    self.lock_heard();
                    if lock.txid == record.txid {
                        self.fan_out_lock(lock, &unloaded, false);
                    } else {
                        tracing::debug!(wallet = %id, txid = %record.txid, lock = %lock.txid,
                            "a detected record's lock names another transaction: not fanned out");
                    }
                }
                // Last: the fan-out marks what has no lock yet, so a resweep
                // started before it could see its own unlock undone.
                if defeated && let Some(run) = self.defeat_resweep.get() {
                    run(id, record.txid);
                }
            }
            WalletEvent::TransactionInstantLocked {
                txid,
                instant_lock,
                balance,
                account_balances,
                ..
            } => {
                let defeated = (self.history).read_wallet(&id, |h| h.defeats.contains_key(txid));
                if self.history.with_wallet(id, |h| h.set_instant_locked(txid)) {
                    self.pump.mark_history(id, Some(&[*txid]));
                }
                if !defeated && self.update_balance(id, balance, account_balances) {
                    self.pump.mark_balances(id);
                }
                self.note_seen(id, [*txid]);
                self.lock_heard();
                if instant_lock.txid == *txid {
                    self.fan_out_lock(instant_lock, &unloaded, false);
                }
                // Last, as for a detected record.
                if defeated && let Some(run) = self.defeat_resweep.get() {
                    run(id, *txid);
                }
            }
            WalletEvent::TransactionsSwept {
                txids,
                superseded_by,
                winner_block,
                released_outpoints,
                balance,
                account_balances,
                ..
            } => {
                self.hold_rebroadcast_coins(id, released_outpoints);
                self.note_free(
                    id,
                    released_outpoints.iter().copied().collect(),
                    txids.iter().copied().collect(),
                    |read| {
                        (winner_block.as_ref())
                            .map_or(Watched::to(read), |b| Watched::in_block(b.height(), read))
                    },
                );
                // Read before the history forgets them: what is built on
                // them is checked against their bytes (#739).
                let (swept, own): (Vec<Transaction>, Vec<_>) =
                    (self.history).read_wallet(&id, |h| {
                        (txids.iter())
                            .filter_map(|t| {
                                h.txs.get(t).map(|e| {
                                    let locked = crate::history::instant_locked(e);
                                    (e.tx.clone(), (e.own_inputs.clone(), locked))
                                })
                            })
                            .unzip()
                    });
                // What can never confirm is recorded as dropped with the
                // marks' removal, so a load drops what is built on it even
                // when the drop below never ran (#739).
                let dead =
                    crate::tx_actions::swept_claims(id, *superseded_by, &swept).unwrap_or_default();
                // The winner may pay no address of the wallet, and then no
                // other event names it: a sweep chunk it beat learns of it
                // here only. A winner that funds a swept claim beat nothing:
                // key-wallet dropped the claim as unsigned and gave back only
                // what it released (rust-dashcore#1523). A claim's coin it
                // released names the drop when the history lacks the claim.
                let mut claims = crate::tx_actions::claim_tree(*superseded_by, &swept);
                if !claims.is_empty()
                    || (released_outpoints.iter()).any(|o| o.txid == *superseded_by)
                {
                    let read: HashSet<Txid> = swept.iter().map(|tx| tx.txid()).collect();
                    claims.extend(txids.iter().filter(|t| !read.contains(*t)));
                    claims = crate::tx_actions::built_on(claims, &swept);
                }
                let beaten: Vec<Txid> = (txids.iter())
                    .filter(|t| !claims.contains(*t))
                    .copied()
                    .collect();
                if !beaten.is_empty() {
                    self.note_sweep_news(
                        id,
                        crate::coinjoin::SweepNews::Beaten {
                            txids: &beaten,
                            winner: *superseded_by,
                            at: match winner_block {
                                Some(b) => crate::coinjoin::BeatenAt::Mined {
                                    height: b.height(),
                                    hash: b.block_hash(),
                                },
                                None => crate::coinjoin::BeatenAt::Is,
                            },
                        },
                    );
                }
                if !dead.is_empty() {
                    self.note_sweep_news(
                        id,
                        crate::coinjoin::SweepNews::Dropped {
                            dead: &dead.keys().copied().collect(),
                            released: released_outpoints,
                        },
                    );
                }
                // An InstantSend-locked payment a ChainLocked spend beat stays
                // listed when the winner is not in this history and it took
                // one of this wallet's coins: only Abandon, with the stored
                // block spend, can free the coins that spend did not take
                // (#1231). A winner this wallet recorded, a child of a swept
                // payment, or a payment whose own coins the sweep gave back
                // is forgotten as before.
                let released: HashSet<OutPoint> = released_outpoints.iter().copied().collect();
                let swept_ids: HashSet<Txid> = swept.iter().map(|tx| tx.txid()).collect();
                let winner_known = self
                    .history
                    .read_wallet(&id, |h| h.txs.contains_key(superseded_by));
                let locked_open: HashSet<Txid> = match winner_known {
                    true => HashSet::new(),
                    false => (swept.iter())
                        .zip(&own)
                        .filter(|(tx, (own_inputs, locked))| {
                            *locked
                                && (tx.input.iter())
                                    .all(|i| !swept_ids.contains(&i.previous_output.txid))
                                && (tx.input.iter().enumerate()).any(|(index, i)| {
                                    own_inputs.contains_key(&(index as u32))
                                        && !released.contains(&i.previous_output)
                                })
                        })
                        .map(|(tx, _)| tx.txid())
                        .collect(),
                };
                // What is built on a never-valid claim stays listed, as
                // dropped: its abandoned mark lists it again at a load, as
                // the other drops of what is built on a claim do (#766).
                let kept: Vec<(Txid, Transaction, crate::tx_actions::OwnInputs)> = (swept.iter())
                    .zip(own)
                    .filter(|(tx, (_, locked))| {
                        !locked
                            && dead.get(&tx.txid())
                                == Some(&crate::history::DropCause::InvalidSource)
                    })
                    .map(|(tx, (own, _))| (tx.txid(), tx.clone(), own))
                    .collect();
                // Upstream deleted these records (provably beaten spends);
                // the history drops them too, and their sent marks go. Their
                // children it holds no record of can never confirm either:
                // the next reconcile drops them, with this winner.
                let (children, claim) = self.history.with_wallet(id, |h| {
                    // A sweep whose winner funds a swept transaction is the
                    // claim rule's (#739): what is built on the claim is
                    // its to judge. So is one whose swept transaction the
                    // history does not hold.
                    let claim = (txids.iter()).any(|t| {
                        h.txs.get(t).is_none_or(|e| {
                            (e.tx.input.iter()).any(|i| i.previous_output.txid == *superseded_by)
                        })
                    });
                    if claim
                        && (txids.iter()).all(|t| {
                            h.txs.get(t).is_none_or(|e| {
                                !(e.tx.input.iter())
                                    .any(|i| i.previous_output.txid == *superseded_by)
                            })
                        })
                    {
                        let unheld: Vec<&Txid> =
                            (txids.iter()).filter(|t| !h.txs.contains_key(*t)).collect();
                        tracing::debug!(wallet = %id, ?unheld, winner = %superseded_by,
                            "a sweep is taken as a claim only because the history lacks a swept transaction");
                    }
                    let children = match claim {
                        true => BTreeSet::new(),
                        false => crate::history::unmined_children(&h.txs, txids),
                    };
                    for t in txids {
                        if locked_open.contains(t) {
                            continue;
                        }
                        match (kept.iter()).any(|(k, ..)| k == t) {
                            true => {
                                if let Some(e) = h.txs.get_mut(t) {
                                    e.abandoned = true;
                                }
                                let info = crate::history::DropInfo::new(
                                    crate::history::DropCause::InvalidSource,
                                );
                                h.drops.insert(*t, info);
                            }
                            false => h.forget(t),
                        }
                        h.swept.insert(*t);
                    }
                    for (t, cause) in &dead {
                        h.drops.entry(*t).or_insert_with(|| crate::history::DropInfo::new(*cause));
                    }
                    (children, claim)
                });
                let queued = !children.is_empty();
                if queued {
                    let winner = crate::history::Winner {
                        txid: Some(*superseded_by),
                        mined: winner_block.as_ref().map(|b| b.height()),
                    };
                    let took = (swept.iter())
                        .flat_map(|tx| tx.input.iter().map(|i| i.previous_output))
                        .collect();
                    let truncations = self.truncations();
                    let take = (
                        truncations,
                        winner_block.as_ref().map(|b| b.height()),
                        winner_block.as_ref().map(|b| b.block_hash()),
                    );
                    (self.dead_children.lock().unwrap_or_else(|p| p.into_inner())).push((
                        id,
                        take,
                        (
                            children.into_iter().collect(),
                            winner,
                            txids.iter().copied().collect(),
                            took,
                        ),
                    ));
                }
                if let Some(appdb) = self.appdb.get().and_then(std::sync::Weak::upgrade) {
                    let drop_ids: Vec<Txid> = (txids.iter())
                        .copied()
                        .filter(|t| !locked_open.contains(t))
                        .collect();
                    let claim_ids: Vec<Txid> = match claim {
                        true => drop_ids.clone(),
                        false => Vec::new(),
                    };
                    let mut dead_store = dead.clone();
                    for t in &locked_open {
                        dead_store.remove(t);
                    }
                    let noted: Vec<Transaction> = (swept.iter())
                        .filter(|tx| !locked_open.contains(&tx.txid()))
                        .cloned()
                        .collect();
                    let sweep = crate::tx_actions::Sweep {
                        winner: *superseded_by,
                        block: winner_block.as_ref().map(|b| (b.height(), b.block_hash())),
                        claim,
                        txs: &noted,
                    };
                    let forgotten = crate::tx_actions::forget_swept(
                        &appdb,
                        id,
                        &drop_ids,
                        &dead_store,
                        &claim_ids,
                        &kept,
                        Some(&sweep),
                    );
                    match forgotten {
                        Ok(()) => {
                            self.history.drop_claims(&id, drop_ids.iter().copied());
                            self.forget_restore_holds(id, &drop_ids);
                            if !locked_open.is_empty() {
                                let rows: Vec<(String, String)> = (locked_open.iter())
                                    .map(|t| (format!("beaten_lock:{t}"), "1".to_string()))
                                    .collect();
                                let writes: Vec<(&str, Option<&str>)> = (rows.iter())
                                    .map(|(k, v)| (k.as_str(), Some(v.as_str())))
                                    .collect();
                                if let Err(e) = appdb.set_settings_durable(&id.to_string(), &writes)
                                {
                                    tracing::warn!(wallet = %id, error = %e, "could not keep a locked payment a ChainLock beat");
                                }
                            }
                        }
                        Err(e) => {
                            tracing::warn!(wallet = %id, error = %e, "could not drop the marks of swept payments")
                        }
                    }
                }
                self.pump.mark_history(id, Some(txids));
                if self.update_balance(id, balance, account_balances) {
                    self.pump.mark_balances(id);
                }
                if queued {
                    self.schedule_reconcile(id);
                }
                if !dead.is_empty() {
                    self.reread_loaded_balances();
                }
                // A swept transaction can never confirm, nor can what the
                // history alone holds built on its outputs (a payment
                // key-wallet has no record of after a restart, #739).
                #[cfg(test)]
                let skip = self
                    .skip_dead_hook
                    .load(std::sync::atomic::Ordering::SeqCst);
                #[cfg(not(test))]
                let skip = false;
                if !dead.is_empty()
                    && !skip
                    && let Some(start) = self.swept_dead.get()
                    && let Some(registration) = self.drop_registration_locked(id, &unloaded)
                {
                    start(id, registration, dead);
                }
                self.look_for_returned(id);
            }
            WalletEvent::ChainTruncated {
                height,
                txids,
                unconfirmed_txids,
                restored_outpoints,
                balance,
                account_balances,
                ..
            } => {
                let truncating = self.truncating.lock().unwrap_or_else(|p| p.into_inner());
                // Key-wallet holds no record of an earlier session, so it names none.
                let mut removed = (self.history).read_wallet(&id, |h| h.stored_above(*height));
                removed.extend(txids);
                self.apply_truncation(
                    &truncating,
                    id,
                    *height,
                    Truncated {
                        removed: &removed,
                        unconfirmed: unconfirmed_txids,
                        unlocked: &[],
                        restored: ForkRestorations::Reported(restored_outpoints),
                        regained: false,
                    },
                    balance,
                    account_balances,
                );
            }
            WalletEvent::BlockProcessed {
                height,
                inserted,
                updated,
                matured,
                balance,
                account_balances,
                ..
            } => {
                self.update_wallet_state(id, |s| s.reread_due |= *height <= s.processed_height);
                let mut new = Vec::new();
                let tip = self.tracker().network_tip();
                let at_tip = self.scanned_to_tip(&id);
                let changed: Vec<Txid> = self.history.with_wallet_records(id, |h, locks| {
                    inserted
                        .iter()
                        .chain(updated)
                        .chain(matured)
                        .filter_map(|r| {
                            if h.upsert_with_locks(r, now, locks) {
                                let live = learned_live(&r.context, tip);
                                if live || at_tip {
                                    new.push((r.txid, live));
                                }
                            }
                            crate::history::is_wallets(r).then_some(r.txid)
                        })
                        .collect()
                });
                if !new.is_empty() {
                    self.pump.mark_new_txs(id, &new);
                }
                self.settle_mined_restore_holds(id);
                let flipped = self.update_heights(id, None, Some(*height));
                if !changed.is_empty() {
                    self.pump.mark_history(id, Some(&changed));
                }
                self.mark_young(id);
                if self.update_balance(id, balance, account_balances) || flipped {
                    self.pump.mark_balances(id);
                }
                // In this block: inserted, or confirmed now. A matured
                // record's block was evidence already.
                self.note_seen(id, inserted.iter().chain(updated).map(|r| r.txid));
                self.schedule_reconcile(id);
                if !inserted.is_empty() || !updated.is_empty() {
                    self.check_funded(id, inserted.iter().chain(updated).map(|r| r.txid).collect());
                }
            }
            WalletEvent::SyncHeightAdvanced { height, .. } => {
                let scanning = self.scanning(&id);
                if self.update_heights(id, Some(*height), Some(*height)) {
                    self.pump.mark_balances(id);
                }
                if scanning && !self.scanning(&id) {
                    self.mark_drops(id);
                }
                let back = self.rescan().as_mut().is_some_and(|rescan| {
                    let replaying = rescan.replaying(&id);
                    rescan.note_height(&id, *height);
                    replaying && !rescan.replaying(&id)
                });
                if back {
                    self.note_unheld(id);
                }
                // A rescan's last height may change no balance: its holds
                // are settled once the rescan has noted it (`crate::rescan_hold`).
                let _ = self.settle_rescan_holds(id, None);
                // A reader of the wallet's checkpoint is told of every advance:
                // the last one can come after the last progress report.
                self.pump.mark_sync();
                self.scan_moved.notify_one();
                self.mark_young(id);
                self.schedule_reconcile(id);
                // The new blocks can be of a chain that replaced the block of one, or have
                // the header one waits for.
                let by_spends = |h: &crate::history::WalletHistory| {
                    !h.in_spent_blocks().is_empty() || !h.spent_in_blocks().is_empty()
                };
                if (self.history).read_wallet(&id, by_spends)
                    && let Some(reread) = self.balance_reread.get()
                {
                    reread(id);
                }
            }
            WalletEvent::ChainLockProcessed {
                chain_lock,
                locked_transactions,
                ..
            } => {
                self.note_chainlock(chain_lock.block_height, chain_lock.block_hash);
                // A ChainLock can settle what a held coin awaits (#906).
                self.lock_heard();
                self.look_for_returned(id);
                if self.carried_due(id, chain_lock.block_height) {
                    self.schedule_reconcile(id);
                }
                let (locked, settled): (Vec<Txid>, Vec<Txid>) = self.history.with_wallet(id, |h| {
                    // key-wallet promotes by height; only a record whose own
                    // block the lock names is final for its sent mark. This
                    // relies on dash-spv dispatching only validated locks
                    // (BLS-verified, header-matched): recheck that on any
                    // rust-dashcore bump.
                    let settled = (locked_transactions.values().flatten())
                        .filter(|t| {
                            (h.txs.get(*t).and_then(|e| e.context.block_info())).is_some_and(|b| {
                                b.height() == chain_lock.block_height
                                    && b.block_hash() == chain_lock.block_hash
                            })
                        })
                        .copied()
                        .collect();
                    let locked = (locked_transactions.values().flatten())
                        .filter(|t| h.set_chain_locked(t))
                        .copied()
                        .collect();
                    (locked, settled)
                });
                let mut changed = locked;
                if !settled.is_empty() {
                    changed.extend(&settled);
                    (self.final_sends.lock().unwrap_or_else(|p| p.into_inner()))
                        .push((id, settled));
                }
                if !changed.is_empty() {
                    self.pump.mark_history(id, Some(&changed));
                }
                self.note_seen(id, locked_transactions.values().flatten().copied());
                // The lock may prune key-wallet's observed spends of a
                // withheld payment's coins (`crate::withhold`).
                if self.may_withhold(&id)
                    && let Some(reread) = self.balance_reread.get()
                {
                    reread(id);
                }
            }
            WalletEvent::DismissalsChanged { .. } => {}
        }
        carried
    }
}

/// A beaten payment kept to recheck: its winner, its detection's evidence,
/// the winner's block height, and the wallet's applied ChainLock its last
/// recheck read.
pub(crate) type CarriedDrop = (
    crate::history::Winner,
    crate::tx_actions::Recheck,
    u32,
    Option<u32>,
);

pub(crate) enum LockRetries {
    Ready(Vec<(WalletId, InstantLock, bool)>),
    Wait(tokio::time::Instant),
    Done,
}

/// Whether the transaction locks Dash for Platform.
fn is_asset_lock(e: &crate::history::TxEntry) -> bool {
    use dashcore::transaction::TransactionPayload::AssetLockPayloadType;
    let payload = &e.tx.special_transaction_payload;
    matches!(payload, Some(AssetLockPayloadType(_)))
}

#[derive(Default)]
struct LockEvents {
    loading: HashMap<WalletId, HashMap<Txid, InstantLock>>,
    pending: HashMap<WalletId, HashMap<Txid, PendingLock>>,
    closed_targets: HashMap<WalletId, HashSet<Txid>>,
    /// Closed wallets whose targets were not all indexed: every verified
    /// lock is theirs until an index completes or the wallet opens.
    closed_incomplete: HashSet<WalletId>,
    retry_running: bool,
    sealed: bool,
}

struct PendingLock {
    lock: InstantLock,
    /// A load completed while the first attempt was pending.
    replay: bool,
    retry: Option<tokio::time::Instant>,
    retried: bool,
    recordless: bool,
}

impl LockEvents {
    fn start(&mut self, wallet: WalletId, txid: Txid, lock: &InstantLock, replay: bool) -> bool {
        use std::collections::hash_map::Entry;
        match self.pending.entry(wallet).or_default().entry(txid) {
            Entry::Occupied(mut slot) => {
                slot.get_mut().replay |= replay;
                false
            }
            Entry::Vacant(slot) => {
                slot.insert(PendingLock {
                    lock: lock.clone(),
                    replay: false,
                    retry: None,
                    retried: false,
                    recordless: false,
                });
                true
            }
        }
    }
}

pub(crate) struct LoadingLocks<'a> {
    hub: &'a SessionHub,
    wallet: WalletId,
}

impl Drop for LoadingLocks<'_> {
    fn drop(&mut self) {
        let wallet = self.wallet;
        let mut events = self
            .hub
            .lock_events
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let Some(buffered) = events.loading.remove(&wallet) else {
            return;
        };
        let Some(rerun) = self.hub.lock_rerun.get() else {
            return;
        };
        let mut matching = Vec::new();
        for (txid, lock) in buffered {
            if !self.hub.closed_lock_target(&events, wallet, &txid) {
                continue;
            }
            if !self
                .hub
                .history
                .note_instant_lock(&txid, None, |id| *id != wallet, |id| *id != wallet)
                .0
                .is_empty()
            {
                self.hub.pump.mark_history(wallet, Some(&[txid]));
            }
            if events.start(wallet, txid, &lock, true) {
                matching.push((txid, lock));
            }
        }
        drop(events);
        for (txid, lock) in matching {
            rerun(txid, lock, vec![wallet]);
        }
    }
}

/// Stores `txid`'s lock for `wallets` and rechecks loaded spend claims.
pub(crate) type LockRerun = dyn Fn(Txid, InstantLock, Vec<WalletId>) + Send + Sync;

/// What a drop with no recheck was found at (#891): the truncations
/// applied, key-wallet's processed height, and the header chain's block at
/// its anchor height ([`crate::tx_actions::take_anchor`]).
pub(crate) type DropTake = (u64, Option<u32>, Option<dashcore::BlockHash>);

/// Children of swept payments queued for a drop, with their wallet and
/// the take they were queued at (truncations, the winner's height, its
/// block).
type DeadChildren = (WalletId, DropTake, DeadSet);

/// Children of swept payments to drop: their txids, the winner, the swept
/// payments, and the coins those spent, read before the history forgot
/// them.
pub(crate) type DeadSet = (
    Vec<Txid>,
    crate::history::Winner,
    BTreeSet<Txid>,
    BTreeSet<dashcore::OutPoint>,
);

/// The transactions a wallet event names.
fn carried_txids(event: &WalletEvent) -> Vec<Txid> {
    match event {
        WalletEvent::TransactionDetected { record, .. } => vec![record.txid],
        WalletEvent::TransactionInstantLocked { txid, .. } => vec![*txid],
        WalletEvent::TransactionsSwept { txids, .. } => txids.clone(),
        WalletEvent::ChainTruncated {
            txids,
            unconfirmed_txids,
            ..
        } => txids.iter().chain(unconfirmed_txids).copied().collect(),
        WalletEvent::BlockProcessed {
            inserted,
            updated,
            matured,
            ..
        } => (inserted.iter().chain(updated).chain(matured))
            .map(|r| r.txid)
            .collect(),
        WalletEvent::SyncHeightAdvanced { .. } | WalletEvent::DismissalsChanged { .. } => {
            Vec::new()
        }
        WalletEvent::ChainLockProcessed {
            locked_transactions,
            ..
        } => locked_transactions.values().flatten().copied().collect(),
    }
}

impl EventHandler for SessionHub {
    /// A verified InstantSend lock, which the mempool manager hands the
    /// wallet as well: a payment to no loaded wallet's address raises no
    /// wallet event (#828).
    fn on_sync_event(&self, event: &SyncEvent) {
        // Here, not where the answer is noted: a block of the payment can be replaced until then.
        let came = self.answers.now();
        if let SyncEvent::InstantLockReceived {
            instant_lock,
            validated: true,
        } = event
        {
            self.held_lock_heard(instant_lock);
            {
                let unloaded = self.unloaded.lock().unwrap_or_else(|p| p.into_inner());
                self.fan_out_lock(instant_lock, &unloaded, true);
            }
            self.resume_heard_lock(instant_lock.txid);
        }
        if let SyncEvent::TransactionBroadcastResult {
            txid,
            result: dash_spv::BroadcastResult::Accepted { .. },
        } = event
            && let Some(run) = self.accepted.get()
        {
            run(*txid, came);
        }
    }

    fn on_progress(&self, progress: &SyncProgress) {
        let (changed, headers_synced, masternodes_synced, list_height, tip) = {
            let mut tracker = self.tracker();
            #[cfg(test)]
            if self.pin_progress.load(std::sync::atomic::Ordering::SeqCst) {
                return;
            }
            let were_synced = tracker.headers_synced();
            (
                tracker.on_progress(progress),
                !were_synced && tracker.headers_synced(),
                // A stopped run's late progress is not this run's sync.
                tracker.running() && tracker.masternodes_synced(),
                tracker
                    .masternode_list_height()
                    .filter(|_| tracker.running()),
                tracker.tip_height(),
            )
        };
        if let Some(trust) = self.trust.get() {
            if let Some(height) = list_height {
                trust.note_masternode_list_height(height);
            }
            if masternodes_synced {
                trust.note_masternodes_synced();
            }
        }
        if changed {
            self.pump.mark_sync();
            self.scan_moved.notify_one();
            self.restore.wake.notify_one();
        }
        // A payment can wait for the header of its block.
        if headers_synced {
            self.reread_loaded_balances();
            self.evidence_may_come(None);
        }
        self.look_again();
        if tip.is_some_and(|tip| self.header_tip_dropped(tip)) {
            let wallets: Vec<WalletId> = (self.wallets.read().unwrap_or_else(|p| p.into_inner()))
                .keys()
                .copied()
                .collect();
            for id in wallets {
                self.schedule_reconcile(id);
            }
        }
    }

    fn on_network_event(&self, event: &NetworkEvent) {
        let (changed, up) = {
            let mut tracker = self.tracker();
            let before = tracker.peer_count();
            let changed = tracker.on_network_event(event);
            (changed, before == 0 && tracker.peer_count() > 0)
        };
        if changed {
            self.pump.mark_sync();
        }
        if up && let Some(leases) = self.lease_table() {
            leases.request_resume(None);
        }
        if up && let Some(run) = self.peers_up.get() {
            run();
        }
    }

    fn on_wallet_event(&self, event: &WalletEvent) {
        let carried = self.apply_wallet_event(event);
        if let WalletEvent::BlockProcessed { height, .. } = event
            && self.tracker().on_block_read(*height)
        {
            self.pump.mark_sync();
        }
        let wallet = WalletId(event.wallet_id());
        if let Some(leases) = self.lease_table()
            && self.settles_asset_lock(&wallet, &carried)
        {
            leases.request_resume(Some(wallet));
        }
        if matches!(event, WalletEvent::ChainLockProcessed { .. }) {
            self.evidence_may_come(Some(wallet));
        }
        self.look_again();
    }

    fn on_error(&self, error: &str) {
        if self.tracker().set_failed() {
            self.pump.mark_sync();
        }
        self.emit(EngineEvent::Notice {
            network: Some(self.network.clone()),
            code: NoticeCode::SpvError,
            detail: error.to_string(),
        });
    }
}

impl PlatformEventHandler for SessionHub {
    /// A Platform-address pass (release 0.1, m4 §2.12): every wallet it
    /// synced re-reads its balance and activity, and a wallet's first
    /// outcome, or a changed one, re-reads its sync status. A skipped pass
    /// (another in flight) names no wallet.
    fn on_platform_address_sync_completed(
        &self,
        summary: &platform_wallet::manager::platform_address_sync::PlatformAddressSyncSummary,
    ) {
        if !summary.wallet_results.is_empty() && summary.wallet_results.values().all(|o| o.is_ok())
        {
            self.restore.note_platform_pass();
        }
        (self.restore).note_wallet_platform_pass(
            (summary.wallet_results.iter())
                .filter(|(_, o)| o.is_ok())
                .map(|(id, _)| WalletId(*id)),
        );
        use crate::platform::AddressSync;
        use platform_wallet::manager::platform_address_sync::WalletSyncOutcome;
        let mut last = lock(&self.platform_addresses);
        for (id, outcome) in &summary.wallet_results {
            let wallet = WalletId(*id);
            let ok = outcome.is_ok();
            let now = if ok {
                AddressSync::Done
            } else {
                AddressSync::Failed
            };
            let changed = last.insert(wallet, now) != Some(now);
            if let WalletSyncOutcome::Ok(pass) = outcome {
                let held = (pass.found.values()).fold(0u64, |sum, f| sum.saturating_add(f.balance));
                if lock(&self.platform_credits).insert(wallet, held) != Some(held) {
                    (self.auto_checks).balance_moved(wallet, LockKindId::PlatformAddress);
                }
            }
            if ok {
                self.pump
                    .mark_platform(wallet, [PlatformChange::PlatformAddresses]);
            }
            if changed {
                self.pump.mark_platform(wallet, [PlatformChange::Startup]);
            }
        }
    }

    /// A shielded sync pass that found notes or spends of a wallet's account
    /// (not a cooldown skip) tells its hosts (m4 §2.13), and so does the
    /// wallet's first pass of the session, which establishes its account
    /// (`ShieldedStatus::ready`) whatever it found. A cooldown skip ran no
    /// pass: it is neither a wallet's first nor a recovery.
    fn on_shielded_sync_completed(&self, summary: &ShieldedSyncPassSummary) {
        let results = || summary.wallet_results.values();
        if !results().any(|o| matches!(o, WalletShieldedOutcome::Err(_)))
            && results().any(|o| matches!(o, WalletShieldedOutcome::Ok(p) if !p.is_cooldown_skip))
        {
            self.restore.note_shielded_pass();
        }
        (self.restore).note_wallet_shielded_pass(
            (summary.wallet_results.iter())
                .filter(|(_, o)| match o {
                    WalletShieldedOutcome::Ok(pass) => !pass.is_cooldown_skip,
                    WalletShieldedOutcome::Skipped => true,
                    WalletShieldedOutcome::Err(_) => false,
                })
                .map(|(id, _)| WalletId(*id)),
        );
        self.end_shielded_scan();
        let mut synced = self
            .shielded_synced
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut failed = self
            .shielded_failed
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        for (id, outcome) in &summary.wallet_results {
            let wallet = WalletId(*id);
            let pass = match outcome {
                WalletShieldedOutcome::Ok(pass) if pass.is_cooldown_skip => continue,
                WalletShieldedOutcome::Ok(pass) => pass,
                WalletShieldedOutcome::Err(_) => {
                    if failed.insert(wallet, None) != Some(None) {
                        self.pump.mark_platform(wallet, [PlatformChange::Shielded]);
                    }
                    continue;
                }
                WalletShieldedOutcome::Skipped => continue,
            };
            let recovered = failed.remove(&wallet).is_some();
            let first = synced.insert(wallet);
            let found = (pass.notes_result.new_notes_per_account.values())
                .chain(pass.newly_spent_per_account.values())
                .any(|n| *n > 0);
            if found {
                (self.auto_checks).balance_moved(wallet, LockKindId::Shielded);
            }
            if first || found || recovered {
                self.pump.mark_platform(wallet, [PlatformChange::Shielded]);
            }
        }
    }

    /// The running pass's tree progress, for `ShieldedStatus::scan`. The
    /// pass's first batch tells the established wallets' hosts a pass runs
    /// (the others read their status until established).
    fn on_shielded_tree_progress(&self, leaves_committed: u64, total_target: u64) {
        self.note_shielded_batch();
        let started = (lock(&self.shielded_scan))
            .replace((leaves_committed, total_target))
            .is_none();
        if started {
            let established: HashSet<WalletId> = (lock(&self.shielded_synced).iter())
                .chain(lock(&self.shielded_ready).iter())
                .copied()
                .collect();
            for wallet in established {
                self.pump.mark_platform(wallet, [PlatformChange::Shielded]);
            }
        }
        #[cfg(test)]
        {
            let probe = lock(&self.shielded_batch_probe).take();
            if let Some(probe) = probe {
                probe();
            }
        }
    }
}

/// Delivers the hub's merged changes. Runs on the pump task, which the
/// session stops before it shuts the manager down.
pub(crate) struct SessionPump {
    pub hub: Arc<SessionHub>,
    pub spv: Arc<platform_wallet::SpvRuntime>,
    pub appdb: Arc<dw_appdb::AppDb>,
    pub vault: dw_vault::Vault,
}

impl PumpTarget for SessionPump {
    async fn flush_sync(&self) {
        let due = self.hub.tracker().tip_time_due();
        if let Some(height) = due {
            let time = self.spv.tip_block_time().await.map(u64::from);
            self.hub.tracker().set_tip_time(height, time);
        }
        let mn_due = self.hub.tracker().masternode_counts_due();
        if let Some(height) = mn_due {
            let counts = self
                .spv
                .masternode_list_summaries()
                .await
                .map(|list| count_masternodes(&list));
            self.hub.tracker().set_masternode_counts(height, counts);
        }
        let snapshot = self.hub.tracker().snapshot();
        self.hub.emit(EngineEvent::Sync {
            network: self.hub.network.clone(),
            snapshot,
        });
    }

    fn flush_balances(&self, wallets: BTreeSet<WalletId>) {
        for wallet_id in wallets {
            let Some(state) = self.hub.wallet_state(&wallet_id) else {
                continue;
            };
            self.hub.emit(EngineEvent::Balances {
                network: self.hub.network.clone(),
                wallet_id,
                balances: Some(state.balances()),
            });
        }
    }

    fn flush_history(&self, changes: BTreeMap<WalletId, TxidSet>) {
        let mut seen: Vec<(WalletId, Vec<String>)> = Vec::new();
        let mut stamps: Vec<(WalletId, Vec<dw_appdb::TxFiat>)> = Vec::new();
        let now = unix_now();
        let stamps_allowed = self.hub.stamp_check();
        let rate = self.hub.stamp_rate();
        for (wallet_id, set) in changes {
            let txids = match set {
                TxidSet::All => Vec::new(),
                TxidSet::Some(set) => set.into_iter().collect(),
            };
            if !txids.is_empty() {
                seen.push((wallet_id, txids.iter().map(Txid::to_string).collect()));
            }
            if let Some(rate) = &rate {
                let rows = self.hub.price_stamps(rate, &wallet_id, &txids, now);
                if !rows.is_empty() {
                    stamps.push((wallet_id, rows));
                }
            }
            self.hub.emit(EngineEvent::HistoryChanged {
                network: self.hub.network.clone(),
                wallet_id,
                txids,
            });
        }
        let finals =
            std::mem::take(&mut *(self.hub.final_sends.lock()).unwrap_or_else(|p| p.into_inner()));
        if seen.is_empty() && finals.is_empty() {
            return;
        }
        // First-seen times keep a mempool payment's arrival time across
        // restarts (the persisted record has only the block time). Price
        // stamps are written once, after the first-seen time.
        let appdb = Arc::clone(&self.appdb);
        let write = move || {
            for (wallet_id, txids) in seen {
                if let Err(e) = appdb.note_txs_seen(&wallet_id.to_string(), &txids, now) {
                    tracing::warn!(%wallet_id, error = %e, "could not store first-seen times");
                }
            }
            // Turned off since the price was read: nothing is stamped.
            let stamps = if stamps_allowed() { stamps } else { Vec::new() };
            for (wallet_id, rows) in stamps {
                if let Err(e) = appdb.stamp_tx_fiat(&wallet_id.to_string(), &rows, now) {
                    tracing::warn!(%wallet_id, error = %e, "could not store price stamps");
                }
            }
            for (wallet_id, txids) in finals {
                let (sent, _) = crate::tx_actions::load_sent(&appdb, wallet_id);
                let marked: Vec<Txid> = (txids.into_iter())
                    .filter(|t| sent.contains_key(t))
                    .collect();
                if let Err(e) = crate::tx_actions::forget_sent(&appdb, wallet_id, &marked) {
                    tracing::warn!(wallet = %wallet_id, error = %e, "could not drop the marks of settled payments");
                }
            }
        };
        #[cfg(test)]
        let write = {
            let pause = self
                .hub
                .pause_seen
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .take();
            move || match pause {
                Some(pause) => pause.hold_then(write),
                None => write(),
            }
        };
        tokio::task::spawn_blocking(write);
    }

    fn flush_new_txs(&self, batches: BTreeMap<WalletId, NewTxs>) {
        let catch_up = !self.hub.tracker().caught_up();
        for (wallet_id, batch) in batches {
            self.hub.emit(EngineEvent::NewTransactions {
                network: self.hub.network.clone(),
                wallet_id,
                live: batch.live_in_order(),
                txids: batch.txids,
                catch_up,
            });
        }
    }

    fn flush_platform(
        &self,
        changes: BTreeMap<WalletId, BTreeSet<PlatformChange>>,
        news: crate::pump::NewsBatch,
    ) {
        for (wallet_id, set) in changes {
            for change in set {
                self.hub.emit(EngineEvent::Platform {
                    network: self.hub.network.clone(),
                    wallet_id,
                    change,
                });
            }
        }
        for (wallet_id, identities) in news {
            for (identity, n) in identities {
                self.hub.emit(EngineEvent::DashPayNews {
                    network: self.hub.network.clone(),
                    wallet_id,
                    identity,
                    events: n.events,
                    more: n.more,
                });
            }
        }
    }

    fn tick(&self) {
        // An unused grant's own copy of the data key goes when the grant
        // expires, not at the next vault call.
        self.vault.purge_expired_grants();
        let stalled = self.hub.tracker().check_stall();
        if stalled {
            let since = self.hub.tracker().snapshot().seconds_since_progress;
            self.hub.emit(EngineEvent::Notice {
                network: Some(self.hub.network.clone()),
                code: NoticeCode::SyncStalled,
                detail: format!("no sync progress for {} s", since.unwrap_or(0)),
            });
            self.hub.pump.mark_sync();
        }
        let now = crate::standstill::Now::read();
        if self.hub.tracker().look_for_a_standstill(now) {
            self.hub.pump.mark_sync();
        }
    }
}

/// Tests: a running balance reread ([`SessionHub::reread_started`]).
#[cfg(test)]
pub(crate) struct RereadRunning(Arc<std::sync::atomic::AtomicUsize>);

#[cfg(test)]
impl Drop for RereadRunning {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use dashcore::{BlockHash, OutPoint, Transaction, TxIn};
    use key_wallet::account::StandardAccountType;
    use key_wallet::managed_account::transaction_record::{
        TransactionDirection, TransactionRecord,
    };
    use key_wallet::transaction_checking::{BlockInfo, TransactionType};

    use super::*;

    struct NoEvents;

    impl EventSink for NoEvents {
        fn emit(&self, _: EngineEvent) {}
    }

    const W: WalletId = WalletId([7; 32]);

    fn tx(n: u8) -> Transaction {
        Transaction {
            version: 2,
            lock_time: 0,
            input: vec![TxIn {
                previous_output: OutPoint::new(Txid::from_byte_array([n; 32]), 0),
                ..Default::default()
            }],
            output: Vec::new(),
            special_transaction_payload: None,
        }
    }

    fn in_block(t: &Transaction, height: u32) -> TransactionRecord {
        seen(
            t,
            TransactionContext::InBlock(BlockInfo::new(height, BlockHash::all_zeros(), 0)),
        )
    }

    fn seen(t: &Transaction, context: TransactionContext) -> TransactionRecord {
        TransactionRecord::new(
            t.clone(),
            AccountType::Standard {
                index: 0,
                standard_account_type: StandardAccountType::BIP44Account,
            },
            context,
            TransactionType::Standard,
            TransactionDirection::Incoming,
            Vec::new(),
            Vec::new(),
            1_000,
        )
    }

    fn truncated(
        height: u32,
        removed: Vec<Txid>,
        unconfirmed: Vec<Txid>,
        balance: u64,
    ) -> WalletEvent {
        WalletEvent::ChainTruncated {
            wallet_id: W.0,
            height,
            txids: removed,
            unconfirmed_txids: unconfirmed,
            restored_outpoints: Vec::new(),
            balance: WalletCoreBalance::new(balance, 0, 0, 0),
            account_balances: BTreeMap::new(),
        }
    }

    fn shielded_pass(
        outcomes: impl IntoIterator<Item = (WalletId, WalletShieldedOutcome)>,
    ) -> ShieldedSyncPassSummary {
        ShieldedSyncPassSummary {
            wallet_results: (outcomes.into_iter()).map(|(w, o)| (w.0, o)).collect(),
            sync_unix_seconds: 1_700_000_000,
            evidence: None,
        }
    }

    fn found_nothing() -> WalletShieldedOutcome {
        WalletShieldedOutcome::Ok(Default::default())
    }

    fn shielded_marks(hub: &SessionHub) -> Vec<WalletId> {
        let marks = hub.pump.platform_marks.lock().unwrap().replace(Vec::new());
        (marks.unwrap_or_default().into_iter())
            .filter(|(_, c)| c.contains(&PlatformChange::Shielded))
            .map(|(w, _)| w)
            .collect()
    }

    fn startup_marks(hub: &SessionHub) -> Vec<WalletId> {
        let marks = hub.pump.platform_marks.lock().unwrap().replace(Vec::new());
        (marks.unwrap_or_default().into_iter())
            .filter(|(_, c)| c.contains(&PlatformChange::Startup))
            .map(|(w, _)| w)
            .collect()
    }

    /// A coin both waiting for its rescan and kept back by a restore hold
    /// stays out of confirmed when its rescan hold settles: the restore
    /// figure takes its confirmed share as the excluded share lets it go.
    #[test]
    fn a_settled_rescan_share_stays_out_of_confirmed_while_restore_held() {
        const COIN: u64 = 100_000_000;
        let hub = SessionHub::new(DashNetwork::Regtest, Arc::new(NoEvents));
        let p = Txid::from_byte_array([3; 32]);
        let (held, free, fork_held) = (
            OutPoint::new(p, 1),
            OutPoint::new(Txid::from_byte_array([4; 32]), 0),
            OutPoint::new(p, 2),
        );
        hub.history.with_wallet(W, |h| {
            h.load_incomplete = true;
            h.restore_holds.insert(p, BTreeSet::new());
        });
        let account = AccountType::Standard {
            index: 0,
            standard_account_type: StandardAccountType::BIP44Account,
        };
        let share = WalletCoreBalance::new(COIN, 0, 0, 0);
        hub.update_wallet_state(W, |s| {
            s.balance = WalletCoreBalance::new(4 * COIN, 0, 0, 0);
            s.excluded = crate::withhold::Excluded {
                balance: WalletCoreBalance::new(3 * COIN, 0, 0, 0),
                accounts: BTreeMap::from([(account, WalletCoreBalance::new(3 * COIN, 0, 0, 0))]),
                pending: 0,
                fork_restores_unknown: false,
                coins: BTreeMap::from([
                    (held, (account, share, crate::ExclusionReason::RescanHold)),
                    (free, (account, share, crate::ExclusionReason::RescanHold)),
                    (
                        fork_held,
                        (account, share, crate::ExclusionReason::ForkKeptLock),
                    ),
                ]),
                in_round: WalletCoreBalance::default(),
                unproven_trust: 0,
                spent_in_block: BTreeMap::new(),
            };
        });
        assert_eq!(hub.wallet_state(&W).unwrap().balances().confirmed, COIN);
        assert_eq!(
            hub.wallet_state(&W).unwrap().excluded.waiting(),
            BTreeSet::from([held, free])
        );

        hub.release_settled(W, BTreeSet::from([held, free, fork_held]));
        let b = hub.wallet_state(&W).unwrap().balances();
        assert_eq!(
            b.confirmed,
            2 * COIN,
            "the restore-held coin counts confirmed: {b:?}"
        );
        assert_eq!(b.unconfirmed, COIN, "{b:?}");
        assert_eq!(b.restore_held, COIN, "{b:?}");
        assert_eq!(b.total, 3 * COIN, "{b:?}");
    }

    #[test]
    fn balances_reports_restore_held_separately_from_unconfirmed_receipts() {
        const COIN: u64 = 100_000_000;
        let hub = SessionHub::new(DashNetwork::Regtest, Arc::new(NoEvents));
        hub.update_wallet_state(W, |s| {
            s.balance = WalletCoreBalance::new(3 * COIN, COIN / 2 + COIN / 4, 0, 0);
            s.restore_held = crate::restore_gate::RestoreHeld {
                confirmed: 2 * COIN,
                unconfirmed: COIN / 4,
            };
        });
        let b = hub.wallet_state(&W).unwrap().balances();
        assert_eq!(b.confirmed, COIN);
        assert_eq!(b.unconfirmed, 2 * COIN + COIN / 2 + COIN / 4);
        assert_eq!(b.restore_held, 2 * COIN + COIN / 4);
        assert_eq!(b.unconfirmed - b.restore_held, COIN / 2);
    }

    #[test]
    fn restore_held_in_includes_held_utxos_already_in_unconfirmed_bucket() {
        use dashcore::{ScriptBuf, TxOut};
        use key_wallet::Utxo;
        use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;

        const COIN: u64 = 100_000_000;
        let wallet = key_wallet::Wallet::new_random(
            dashcore::Network::Regtest,
            key_wallet::wallet::initialization::WalletAccountCreationOptions::Default,
        )
        .unwrap();
        let mut core = ManagedWalletInfo::from_wallet(&wallet, 0);
        let addr = core
            .first_bip44_managed_account_mut()
            .unwrap()
            .next_receive_address(None)
            .unwrap();
        let held_tx = Txid::from_byte_array([7; 32]);
        let plain_tx = Txid::from_byte_array([8; 32]);
        let make = |txid: Txid, vout: u32, value: u64, confirmed: bool| {
            let outpoint = OutPoint::new(txid, vout);
            let mut u = Utxo::new(
                outpoint,
                TxOut {
                    value,
                    script_pubkey: ScriptBuf::new(),
                },
                addr.clone(),
                if confirmed { 10 } else { 0 },
                false,
            );
            u.is_confirmed = confirmed;
            (outpoint, u)
        };
        let (o_held_conf, u_held_conf) = make(held_tx, 0, 2 * COIN, true);
        let (o_held_unconf, u_held_unconf) = make(held_tx, 1, COIN / 4, false);
        let (o_plain_unconf, u_plain_unconf) = make(plain_tx, 0, COIN / 2, false);
        let acct = core.accounts.standard_bip44_accounts.get_mut(&0).unwrap();
        acct.utxos.insert(o_held_conf, u_held_conf);
        acct.utxos.insert(o_held_unconf, u_held_unconf);
        acct.utxos.insert(o_plain_unconf, u_plain_unconf);
        core.update_balance();

        let hub = SessionHub::new(DashNetwork::Regtest, Arc::new(NoEvents));
        hub.history.with_wallet(W, |h| {
            h.load_incomplete = true;
            h.restore_holds.insert(held_tx, BTreeSet::new());
        });
        hub.apply_balance_read(W, &core);

        let b = hub.wallet_state(&W).unwrap().balances();
        assert_eq!(b.confirmed, 0, "{b:?}");
        assert_eq!(b.unconfirmed, 2 * COIN + COIN / 4 + COIN / 2, "{b:?}");
        assert_eq!(b.restore_held, 2 * COIN + COIN / 4, "{b:?}");
        assert_eq!(b.unconfirmed - b.restore_held, COIN / 2, "{b:?}");
    }

    /// A lock proved unused counts on its way only until the balance it goes
    /// to moved: a pass that found a Shielded note, or Platform addresses
    /// that hold something else, drops the answer, and a pass that brought
    /// nothing keeps it.
    #[test]
    fn a_balance_that_moved_drops_what_was_proved_unused() {
        use crate::platform::unfinished_locks::SpentRead;
        use platform_wallet::manager::platform_address_sync::{
            PlatformAddressSyncSummary, WalletSyncOutcome,
        };
        let hub = SessionHub::new(DashNetwork::Regtest, Arc::new(NoEvents));
        let (shielded, address) = (LockKindId::Shielded, LockKindId::PlatformAddress);
        let at = OutPoint::new(Txid::from_byte_array([6; 32]), 0);
        let unused = |kind| hub.auto_checks.of(W, kind).unspent().contains(&at);
        for kind in [shielded, address] {
            hub.auto_checks.of(W, kind).note(at, SpentRead::Unspent);
        }

        hub.on_shielded_sync_completed(&shielded_pass([(W, found_nothing())]));
        assert!(unused(shielded));
        let mut found = found_nothing();
        if let WalletShieldedOutcome::Ok(pass) = &mut found {
            pass.notes_result.new_notes_per_account.insert(0, 1);
        }
        hub.on_shielded_sync_completed(&shielded_pass([(W, found)]));
        assert!(!unused(shielded));
        assert!(unused(address), "the other balance did not move");

        let holds = |credits: Option<u64>| {
            let mut found = dash_sdk::platform::address_sync::AddressSyncResult::default();
            if let Some(balance) = credits {
                found.found.insert(
                    ((W.0, 0, 0), key_wallet::PlatformP2PKHAddress::new([1; 20])),
                    dash_sdk::platform::address_sync::AddressFunds {
                        nonce: 1,
                        balance,
                        as_of_height: 1,
                    },
                );
            }
            hub.on_platform_address_sync_completed(&PlatformAddressSyncSummary {
                wallet_results: [(W.0, WalletSyncOutcome::Ok(found))].into(),
                sync_unix_seconds: 1_700_000_000,
            });
        };
        holds(Some(5));
        hub.auto_checks.of(W, address).note(at, SpentRead::Unspent);
        holds(Some(5));
        assert!(unused(address));
        holds(Some(9));
        assert!(!unused(address));

        hub.auto_checks.of(W, address).note(at, SpentRead::Unspent);
        hub.forget_shielded_passes(&W);
        assert!(!unused(address), "a wallet closed or loaded again");
    }

    /// A wallet's Platform addresses are synced once its own pass succeeded
    /// this session, not after any pass of the network: pending until a
    /// pass ran for it, failed until one succeeds, and its hosts re-read its
    /// sync status at each change.
    #[test]
    fn a_wallet_platform_addresses_are_synced_by_its_own_pass() {
        use crate::platform::AddressSync;
        use platform_wallet::manager::platform_address_sync::{
            PlatformAddressSyncSummary, WalletSyncOutcome,
        };
        let hub = SessionHub::new(DashNetwork::Regtest, Arc::new(NoEvents));
        *hub.pump.platform_marks.lock().unwrap() = Some(Vec::new());
        let pass = |outcomes: Vec<(WalletId, bool)>| PlatformAddressSyncSummary {
            wallet_results: (outcomes.into_iter())
                .map(|(w, ok)| {
                    let outcome = match ok {
                        true => WalletSyncOutcome::Ok(Default::default()),
                        false => WalletSyncOutcome::Err("unreachable".into()),
                    };
                    (w.0, outcome)
                })
                .collect(),
            sync_unix_seconds: 1_700_000_000,
        };
        let other = WalletId([8; 32]);
        assert_eq!(hub.platform_addresses(W), AddressSync::Pending);
        hub.on_platform_address_sync_completed(&pass(vec![(other, true)]));
        assert_eq!(hub.platform_addresses(W), AddressSync::Pending);
        assert_eq!(startup_marks(&hub), [other]);
        hub.on_platform_address_sync_completed(&pass(vec![(W, false)]));
        assert_eq!(hub.platform_addresses(W), AddressSync::Failed);
        assert_eq!(startup_marks(&hub), [W]);
        hub.on_platform_address_sync_completed(&pass(vec![(W, false)]));
        assert_eq!(startup_marks(&hub), []);
        hub.on_platform_address_sync_completed(&pass(vec![(W, true)]));
        assert_eq!(hub.platform_addresses(W), AddressSync::Done);
        assert_eq!(startup_marks(&hub), [W]);
        // A skipped pass (another in flight) names no wallet.
        hub.on_platform_address_sync_completed(&PlatformAddressSyncSummary::default());
        assert_eq!(hub.platform_addresses(W), AddressSync::Done);
        // A wallet loaded again waits for its own pass again.
        hub.forget_shielded_passes(&W);
        assert_eq!(hub.platform_addresses(W), AddressSync::Pending);
    }

    /// A pass's first batch tells the established wallets' hosts a pass
    /// runs, once per pass; a wallet not established reads its status until
    /// it is.
    #[test]
    fn a_running_pass_tells_the_established_wallets_hosts() {
        let hub = SessionHub::new(DashNetwork::Regtest, Arc::new(NoEvents));
        *hub.pump.platform_marks.lock().unwrap() = Some(Vec::new());
        let (ready, fresh) = (WalletId([8; 32]), WalletId([9; 32]));
        hub.on_shielded_sync_completed(&shielded_pass([(W, found_nothing())]));
        hub.note_shielded_ready(ready);
        assert!(hub.shielded_established(W) && hub.shielded_established(ready));
        assert!(!hub.shielded_established(fresh));
        shielded_marks(&hub);
        hub.on_shielded_tree_progress(10, 100);
        let mut marked = shielded_marks(&hub);
        marked.sort();
        assert_eq!(marked, [W, ready]);
        hub.on_shielded_tree_progress(50, 100);
        assert_eq!(shielded_marks(&hub), []);
        hub.on_shielded_sync_completed(&shielded_pass([(W, found_nothing())]));
        shielded_marks(&hub);
        hub.on_shielded_tree_progress(10, 100);
        assert_eq!(shielded_marks(&hub).len(), 2);
    }

    /// The wallet's first shielded pass of the session establishes its
    /// account (`ready`) even when it finds nothing, so hosts hear of it;
    /// later passes that find nothing stay quiet.
    #[test]
    fn a_first_shielded_pass_that_finds_nothing_tells_the_hosts() {
        let hub = SessionHub::new(DashNetwork::Regtest, Arc::new(NoEvents));
        *hub.pump.platform_marks.lock().unwrap() = Some(Vec::new());
        hub.on_shielded_sync_completed(&shielded_pass([(W, found_nothing())]));
        assert_eq!(shielded_marks(&hub), [W]);
        for _ in 0..3 {
            hub.on_shielded_sync_completed(&shielded_pass([(W, found_nothing())]));
        }
        assert_eq!(shielded_marks(&hub), []);
        // A skipped wallet (not bound) has had no pass.
        let other = WalletId([8; 32]);
        hub.on_shielded_sync_completed(&shielded_pass([(other, WalletShieldedOutcome::Skipped)]));
        assert_eq!(shielded_marks(&hub), []);
        hub.on_shielded_sync_completed(&shielded_pass([(other, found_nothing())]));
        assert_eq!(shielded_marks(&hub), [other]);
    }

    /// A failed pass is the wallet's state until a pass succeeds, before
    /// the account is established or after; hosts hear each change.
    #[test]
    fn a_failed_shielded_pass_holds_until_one_succeeds() {
        let hub = SessionHub::new(DashNetwork::Regtest, Arc::new(NoEvents));
        *hub.pump.platform_marks.lock().unwrap() = Some(Vec::new());
        let failed = || WalletShieldedOutcome::Err("unreachable".into());
        hub.on_shielded_sync_completed(&shielded_pass([(W, failed())]));
        assert!(hub.shielded_pass_failed(W));
        assert_eq!(shielded_marks(&hub), [W]);
        hub.on_shielded_sync_completed(&shielded_pass([(W, failed())]));
        assert!(hub.shielded_pass_failed(W));
        assert_eq!(shielded_marks(&hub), []);
        hub.on_shielded_sync_completed(&shielded_pass([(W, found_nothing())]));
        assert!(!hub.shielded_pass_failed(W));
        assert_eq!(shielded_marks(&hub), [W]);
        // After the account is established: fails, then recovers.
        hub.on_shielded_sync_completed(&shielded_pass([(W, failed())]));
        assert!(hub.shielded_pass_failed(W));
        assert_eq!(shielded_marks(&hub), [W]);
        hub.on_shielded_sync_completed(&shielded_pass([(W, found_nothing())]));
        assert!(!hub.shielded_pass_failed(W));
        assert_eq!(shielded_marks(&hub), [W]);
        // A skipped pass changes nothing.
        hub.on_shielded_sync_completed(&shielded_pass([(W, failed())]));
        hub.on_shielded_sync_completed(&shielded_pass([(W, WalletShieldedOutcome::Skipped)]));
        assert!(hub.shielded_pass_failed(W));
    }

    /// A cooldown skip ran no pass: a wallet bound just before it is still
    /// told of its real first pass, and a failed one stays failed.
    #[test]
    fn a_cooldown_skip_is_neither_a_first_pass_nor_a_recovery() {
        let hub = SessionHub::new(DashNetwork::Regtest, Arc::new(NoEvents));
        *hub.pump.platform_marks.lock().unwrap() = Some(Vec::new());
        let skip = || {
            WalletShieldedOutcome::Ok(platform_wallet::wallet::shielded::ShieldedSyncSummary {
                is_cooldown_skip: true,
                ..Default::default()
            })
        };
        hub.on_shielded_sync_completed(&shielded_pass([(W, skip())]));
        assert_eq!(shielded_marks(&hub), []);
        hub.on_shielded_sync_completed(&shielded_pass([(W, found_nothing())]));
        assert_eq!(shielded_marks(&hub), [W], "the real first pass");
        hub.on_shielded_sync_completed(&shielded_pass([(
            W,
            WalletShieldedOutcome::Err("x".into()),
        )]));
        assert_eq!(shielded_marks(&hub), [W]);
        hub.on_shielded_sync_completed(&shielded_pass([(W, skip())]));
        assert!(hub.shielded_pass_failed(W), "a skip is no recovery");
        assert_eq!(shielded_marks(&hub), []);
    }

    /// A wallet closed and opened again in the session is told of its
    /// first pass again, and an earlier failure is forgotten.
    #[test]
    fn an_unloaded_wallet_starts_its_shielded_passes_afresh() {
        let hub = SessionHub::new(DashNetwork::Regtest, Arc::new(NoEvents));
        *hub.pump.platform_marks.lock().unwrap() = Some(Vec::new());
        hub.on_shielded_sync_completed(&shielded_pass([(W, found_nothing())]));
        hub.on_shielded_sync_completed(&shielded_pass([(
            W,
            WalletShieldedOutcome::Err("x".into()),
        )]));
        assert_eq!(shielded_marks(&hub), [W, W]);
        hub.unload_wallet(&W);
        assert!(!hub.shielded_pass_failed(W));
        hub.admit(W);
        hub.on_shielded_sync_completed(&shielded_pass([(W, found_nothing())]));
        assert_eq!(shielded_marks(&hub), [W], "its first pass again");
    }

    /// The tree progress reads once a batch proved the pool's size, never
    /// past it, and clears when the pass ends.
    #[test]
    fn the_shielded_scan_progress_lasts_the_pass() {
        let hub = SessionHub::new(DashNetwork::Regtest, Arc::new(NoEvents));
        assert_eq!(hub.shielded_scan(), None);
        hub.on_shielded_tree_progress(500, 0);
        assert_eq!(hub.shielded_scan(), None);
        hub.on_shielded_tree_progress(4_000, 10_000);
        let scan = hub.shielded_scan().unwrap();
        assert_eq!((scan.checked, scan.total), (4_000, 10_000));
        hub.on_shielded_tree_progress(10_200, 10_000);
        let scan = hub.shielded_scan().unwrap();
        assert_eq!((scan.checked, scan.total), (10_000, 10_000));
        hub.on_shielded_sync_completed(&shielded_pass([(W, found_nothing())]));
        assert_eq!(hub.shielded_scan(), None);
    }

    /// A checkpoint advance outside a rescan tells whoever reads the
    /// wallet's scan height: the last advance can come after the last
    /// progress report, and nothing else would announce it.
    #[test]
    fn a_checkpoint_advance_marks_sync_without_a_rescan() {
        let hub = SessionHub::new(DashNetwork::Regtest, Arc::new(NoEvents));
        assert!(!hub.pump.sync_marked());
        hub.apply_wallet_event(&WalletEvent::SyncHeightAdvanced {
            wallet_id: W.0,
            height: 100,
        });
        assert!(hub.pump.sync_marked());
    }

    /// A block event of a wallet is sync progress, through the handler
    /// dash-spv calls.
    #[test]
    fn a_wallets_block_event_is_sync_progress() {
        let hub = SessionHub::new(DashNetwork::Regtest, Arc::new(NoEvents));
        hub.tracker().set_headers_syncing(100, 200);
        assert!(!hub.pump.take_sync_mark());
        hub.on_wallet_event(&WalletEvent::BlockProcessed {
            locked_outpoints: Vec::new(),
            wallet_id: W.0,
            height: 60,
            chain_lock: None,
            inserted: Vec::new(),
            updated: Vec::new(),
            matured: Vec::new(),
            balance: WalletCoreBalance::new(1_000, 0, 0, 0),
            account_balances: BTreeMap::new(),
            addresses_derived: Vec::new(),
        });
        assert!(hub.pump.take_sync_mark());
        assert_eq!(hub.tracker().blocks_read(), 1);
    }

    /// A wallet's block events start its duplicate-coin reconcile (`restore`)
    /// once per run: while one is started and not yet running, more events
    /// start nothing; once it runs, the next event starts another.
    #[test]
    fn block_events_start_one_reconcile_at_a_time() {
        let hub = SessionHub::new(DashNetwork::Regtest, Arc::new(NoEvents));
        let started = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&started);
        hub.attach_reconcile(Box::new(move |id| seen.lock().unwrap().push(id)));
        let block = |height| WalletEvent::BlockProcessed {
            locked_outpoints: Vec::new(),
            wallet_id: W.0,
            height,
            chain_lock: None,
            inserted: Vec::new(),
            updated: Vec::new(),
            matured: Vec::new(),
            balance: WalletCoreBalance::new(1_000, 0, 0, 0),
            account_balances: BTreeMap::new(),
            addresses_derived: Vec::new(),
        };
        let advanced = |height| WalletEvent::SyncHeightAdvanced {
            wallet_id: W.0,
            height,
        };
        let other = WalletId([8; 32]);

        hub.apply_wallet_event(&block(100));
        hub.apply_wallet_event(&advanced(100));
        hub.apply_wallet_event(&WalletEvent::SyncHeightAdvanced {
            wallet_id: other.0,
            height: 100,
        });
        assert_eq!(*started.lock().unwrap(), [W, other]);

        hub.reconcile_running(W);
        hub.apply_wallet_event(&advanced(101));
        assert_eq!(*started.lock().unwrap(), [W, other, W]);
    }

    /// Only the wallet's own records are marked for the history view: a
    /// block event carrying an own record and a contact's ProRegTx marks
    /// the own one alone, and a transaction event carrying a contact's
    /// ProRegTx marks nothing. Both ProRegTxs are kept out of sight.
    #[test]
    fn only_the_wallets_own_records_are_marked_for_the_history_view() {
        use crate::masternodes::provider_fixtures::{coins, null, registration};
        let hub = SessionHub::new(DashNetwork::Regtest, Arc::new(NoEvents));
        scanned_to(&hub, 110);
        let own = tx(1);
        let amount = dw_protx::params::collateral_amount(false);
        let [mined, seen] = [1, 2].map(|n| registration(null(0), false, n, coins(&[amount])));
        let contact = |t: &Transaction, context| {
            TransactionRecord::new(
                t.clone(),
                AccountType::DashpayExternalAccount {
                    index: 0,
                    user_identity_id: [0xaa; 32],
                    friend_identity_id: [0xbb; 32],
                },
                context,
                TransactionType::Standard,
                TransactionDirection::Internal,
                Vec::new(),
                Vec::new(),
                0,
            )
        };
        hub.apply_wallet_event(&WalletEvent::BlockProcessed {
            locked_outpoints: Vec::new(),
            wallet_id: W.0,
            height: 100,
            chain_lock: None,
            inserted: vec![
                in_block(&own, 100),
                contact(
                    &mined,
                    TransactionContext::InBlock(BlockInfo::new(100, BlockHash::all_zeros(), 0)),
                ),
            ],
            updated: Vec::new(),
            matured: Vec::new(),
            balance: WalletCoreBalance::new(1_000, 0, 0, 0),
            account_balances: BTreeMap::new(),
            addresses_derived: Vec::new(),
        });
        let block_marks = (hub.pump.take_wallet_marks().1, hub.pump.take_new_txs());
        hub.apply_wallet_event(&WalletEvent::TransactionDetected {
            locked_outpoints: Vec::new(),
            wallet_id: W.0,
            record: Box::new(contact(&seen, TransactionContext::Mempool)),
            balance: WalletCoreBalance::new(1_000, 0, 0, 0),
            account_balances: BTreeMap::new(),
            addresses_derived: Vec::new(),
        });
        let tx_marks = (hub.pump.take_wallet_marks().1, hub.pump.take_new_txs());
        let hidden: std::collections::HashSet<Txid> =
            (hub.history).read_wallet(&W, |h| h.hidden().map(|(t, _)| *t).collect());
        assert_eq!(
            block_marks,
            (
                BTreeMap::from([(W, crate::pump::TxidSet::Some([own.txid()].into()))]),
                BTreeMap::from([(
                    W,
                    NewTxs {
                        txids: vec![own.txid()],
                        live: BTreeSet::new(),
                    }
                )]),
            ),
            "the block event marks its own record alone"
        );
        assert_eq!(
            tx_marks,
            (BTreeMap::new(), BTreeMap::new()),
            "a contact's record marks nothing"
        );
        assert_eq!(hidden, [mined.txid(), seen.txid()].into());
    }

    fn detected(record: TransactionRecord) -> WalletEvent {
        WalletEvent::TransactionDetected {
            locked_outpoints: Vec::new(),
            wallet_id: W.0,
            record: Box::new(record),
            balance: WalletCoreBalance::new(1_000, 0, 0, 0),
            account_balances: BTreeMap::new(),
            addresses_derived: Vec::new(),
        }
    }

    fn block_of(
        height: u32,
        inserted: Vec<TransactionRecord>,
        updated: Vec<TransactionRecord>,
    ) -> WalletEvent {
        WalletEvent::BlockProcessed {
            locked_outpoints: Vec::new(),
            wallet_id: W.0,
            height,
            chain_lock: None,
            inserted,
            updated,
            matured: Vec::new(),
            balance: WalletCoreBalance::new(1_000, 0, 0, 0),
            account_balances: BTreeMap::new(),
            addresses_derived: Vec::new(),
        }
    }

    /// A hub whose headers are at `current` of the peers' `target`.
    fn headers_at(current: u32, target: u32) -> SessionHub {
        let hub = SessionHub::new(DashNetwork::Regtest, Arc::new(NoEvents));
        hub.tracker().set_headers_syncing(current, target);
        hub
    }

    fn new_txs(hub: &SessionHub) -> NewTxs {
        hub.pump.take_new_txs().remove(&W).unwrap_or_default()
    }

    fn advanced(height: u32) -> WalletEvent {
        WalletEvent::SyncHeightAdvanced {
            wallet_id: W.0,
            height,
        }
    }

    /// Headers at `tip`, and wallet `W`'s scan there: what it finds in an
    /// older block from now on is named.
    fn scanned_to(hub: &SessionHub, tip: u32) {
        hub.tracker().set_headers_syncing(tip, tip);
        hub.apply_wallet_event(&advanced(tip));
        hub.pump.take_wallet_marks();
    }

    /// Issue #141: a payment relayed from the mempool, or with its
    /// InstantSend lock, while SPV is still catching up is live.
    #[test]
    fn a_mempool_or_instantsend_payment_during_catch_up_is_live() {
        let hub = headers_at(600, 1000);
        let (mempool, locked) = (tx(1), tx(2));
        let lock = dashcore::InstantLock {
            txid: locked.txid(),
            ..dashcore::InstantLock::default()
        };
        hub.apply_wallet_event(&detected(seen(&mempool, TransactionContext::Mempool)));
        hub.apply_wallet_event(&detected(seen(
            &locked,
            TransactionContext::InstantSend(lock),
        )));
        let batch = new_txs(&hub);
        assert!(!hub.tracker().caught_up());
        assert_eq!(batch.txids, [mempool.txid(), locked.txid()]);
        assert_eq!(batch.live_in_order(), batch.txids);
    }

    /// A block's transactions are live when the block is at most
    /// `LIVE_DEPTH` below the peers' best height; an older block's are not,
    /// and neither are those of a block above that height, which the
    /// reading has not reached. The wallet's scan is at the tip, so every
    /// one is named.
    #[test]
    fn a_blocks_transactions_are_live_only_near_the_network_tip() {
        let hub = headers_at(600, 1000);
        hub.apply_wallet_event(&advanced(1000));
        let [old, behind, near, tip, above] = [1, 2, 3, 4, 5].map(tx);
        hub.apply_wallet_event(&block_of(600, vec![in_block(&old, 600)], vec![]));
        hub.apply_wallet_event(&block_of(997, vec![in_block(&behind, 997)], vec![]));
        hub.apply_wallet_event(&block_of(998, vec![in_block(&near, 998)], vec![]));
        let locked_tip = seen(
            &tip,
            TransactionContext::InChainLockedBlock(BlockInfo::new(1000, BlockHash::all_zeros(), 0)),
        );
        hub.apply_wallet_event(&block_of(1000, vec![locked_tip], vec![]));
        hub.apply_wallet_event(&block_of(1001, vec![in_block(&above, 1001)], vec![]));
        let batch = new_txs(&hub);
        assert_eq!(
            batch.txids,
            [&old, &behind, &near, &tip, &above].map(|t| t.txid())
        );
        assert_eq!(batch.live_in_order(), [near.txid(), tip.txid()]);
    }

    /// Before dash-spv reports a best height, no block's transaction is
    /// live; a mempool one still is.
    #[test]
    fn without_a_best_height_only_off_chain_payments_are_live() {
        let hub = SessionHub::new(DashNetwork::Regtest, Arc::new(NoEvents));
        let (mined, relayed) = (tx(1), tx(2));
        hub.apply_wallet_event(&block_of(5, vec![in_block(&mined, 5)], vec![]));
        hub.apply_wallet_event(&detected(seen(&relayed, TransactionContext::Mempool)));
        let batch = new_txs(&hub);
        assert_eq!(batch.txids, [relayed.txid()]);
        assert_eq!(batch.live_in_order(), [relayed.txid()]);
    }

    /// A payment seen in the mempool and then in its block is named once,
    /// live, in the batch of its mempool sighting.
    #[test]
    fn a_payment_seen_then_mined_is_named_once() {
        let hub = headers_at(600, 1000);
        let t = tx(1);
        hub.apply_wallet_event(&detected(seen(&t, TransactionContext::Mempool)));
        assert_eq!(new_txs(&hub).live_in_order(), [t.txid()]);
        hub.apply_wallet_event(&block_of(1000, vec![], vec![in_block(&t, 1000)]));
        assert_eq!(new_txs(&hub), NewTxs::default());
    }

    /// A wallet restored from its phrase scans years of blocks: none of its
    /// old payments is named, and a payment relayed meanwhile is, live.
    #[test]
    fn a_restore_scanning_years_of_history_names_only_the_live_payment() {
        let hub = headers_at(2_400_000, 2_400_000);
        for (n, height) in (1..=40u8).zip((1_000_000..).step_by(35_000)) {
            let t = tx(n);
            hub.apply_wallet_event(&block_of(height, vec![in_block(&t, height)], vec![]));
            hub.apply_wallet_event(&advanced(height));
        }
        let relayed = tx(100);
        hub.apply_wallet_event(&detected(seen(&relayed, TransactionContext::Mempool)));
        let batch = new_txs(&hub);
        assert_eq!(batch.txids, [relayed.txid()]);
        assert_eq!(batch.live_in_order(), [relayed.txid()]);
    }

    /// #1668: a wallet restored into a session already at the tip finds
    /// payments a few blocks old. They are history, however caught up SPV
    /// is when the batch goes out. Once its scan reaches the tip, a payment
    /// in a new block is named live, and one in an older block (a block
    /// processed late) is named as before.
    #[test]
    fn a_restore_into_a_caught_up_session_names_its_old_payments_in_no_batch() {
        let hub = headers_at(1000, 1000);
        hub.apply_wallet_event(&advanced(900));
        let [first, second, detected_old, relayed] = [1, 2, 3, 4].map(tx);
        hub.apply_wallet_event(&block_of(994, vec![in_block(&first, 994)], vec![]));
        hub.apply_wallet_event(&block_of(994, vec![in_block(&second, 994)], vec![]));
        hub.apply_wallet_event(&detected(in_block(&detected_old, 995)));
        hub.apply_wallet_event(&detected(seen(&relayed, TransactionContext::Mempool)));
        hub.apply_wallet_event(&advanced(997));
        assert!(!hub.wallet_state(&W).unwrap().scanned_to_tip());
        let batch = new_txs(&hub);
        assert_eq!(batch.txids, [relayed.txid()], "only the relayed payment");
        assert_eq!(batch.live_in_order(), [relayed.txid()]);

        hub.apply_wallet_event(&advanced(998));
        assert!(hub.wallet_state(&W).unwrap().scanned_to_tip());
        let (fresh, late) = (tx(5), tx(6));
        hub.tracker().set_headers_syncing(1001, 1001);
        hub.apply_wallet_event(&block_of(1001, vec![in_block(&fresh, 1001)], vec![]));
        hub.apply_wallet_event(&advanced(1001));
        hub.tracker().set_headers_syncing(1005, 1005);
        hub.apply_wallet_event(&block_of(1002, vec![in_block(&late, 1002)], vec![]));
        let batch = new_txs(&hub);
        assert_eq!(batch.txids, [fresh.txid(), late.txid()]);
        assert_eq!(batch.live_in_order(), [fresh.txid()]);
    }

    /// A rewind (a rescan, a fork, a reread checkpoint) puts the scan
    /// behind again: what it finds in older blocks is history until its
    /// checkpoint is back where it was at the tip.
    #[test]
    fn a_rewound_scan_finds_history_until_it_is_back_at_the_tip() {
        let hub = SessionHub::new(DashNetwork::Regtest, Arc::new(NoEvents));
        scanned_to(&hub, 1000);
        hub.update_wallet_state(W, |s| s.synced_height = 500);
        let (found, missed) = (tx(1), tx(2));
        hub.apply_wallet_event(&block_of(700, vec![in_block(&found, 700)], vec![]));
        hub.apply_wallet_event(&advanced(800));
        assert!(!hub.wallet_state(&W).unwrap().scanned_to_tip());
        assert_eq!(new_txs(&hub), NewTxs::default());

        let read = WalletState {
            synced_height: 1000,
            ..WalletState::default()
        };
        hub.update_wallet_state(W, |s| s.take_core(read));
        assert!(hub.wallet_state(&W).unwrap().scanned_to_tip());
        hub.apply_wallet_event(&block_of(990, vec![in_block(&missed, 990)], vec![]));
        assert_eq!(new_txs(&hub).txids, [missed.txid()]);
    }

    /// A checkpoint advance far below the tip does not reach it, and none
    /// does before a best height is known.
    #[test]
    fn only_an_advance_near_a_known_tip_reaches_it() {
        let hub = SessionHub::new(DashNetwork::Regtest, Arc::new(NoEvents));
        hub.apply_wallet_event(&advanced(1000));
        assert_eq!(hub.wallet_state(&W).unwrap().tip_checkpoint, None);
        hub.tracker().set_headers_syncing(1000, 1003);
        hub.apply_wallet_event(&advanced(1000));
        assert_eq!(hub.wallet_state(&W).unwrap().tip_checkpoint, None);
        hub.apply_wallet_event(&advanced(1001));
        assert_eq!(hub.wallet_state(&W).unwrap().tip_checkpoint, Some(1001));
    }

    /// The reconcile's balance replaces an event's doubled one, and is
    /// announced.
    #[test]
    fn the_reconciled_balance_replaces_an_events() {
        let hub = SessionHub::new(DashNetwork::Regtest, Arc::new(NoEvents));
        hub.apply_wallet_event(&WalletEvent::SyncHeightAdvanced {
            wallet_id: W.0,
            height: 100,
        });
        hub.apply_wallet_event(&WalletEvent::BlockProcessed {
            locked_outpoints: Vec::new(),
            wallet_id: W.0,
            height: 100,
            chain_lock: None,
            inserted: Vec::new(),
            updated: Vec::new(),
            matured: Vec::new(),
            balance: WalletCoreBalance::new(2_000, 0, 0, 0),
            account_balances: BTreeMap::new(),
            addresses_derived: Vec::new(),
        });
        hub.pump.take_wallet_marks();

        hub.publish_balances(
            W,
            &WalletCoreBalance::new(1_000, 0, 0, 0),
            &BTreeMap::new(),
            None,
            None,
        );
        assert_eq!(hub.wallet_state(&W).unwrap().balances().confirmed, 1_000);
        assert!(hub.pump.take_wallet_marks().0.contains(&W));
        hub.publish_balances(
            W,
            &WalletCoreBalance::new(1_000, 0, 0, 0),
            &BTreeMap::new(),
            None,
            None,
        );
        assert!(
            !hub.pump.take_wallet_marks().0.contains(&W),
            "unchanged: not announced"
        );
    }

    /// A fork that lowers the checkpoint outside a rescan tells whoever
    /// read the wallet's scan height; one that leaves it where it was does
    /// not.
    #[test]
    fn a_truncation_that_lowers_the_checkpoint_marks_sync() {
        let hub = SessionHub::new(DashNetwork::Regtest, Arc::new(NoEvents));
        hub.apply_wallet_event(&WalletEvent::SyncHeightAdvanced {
            wallet_id: W.0,
            height: 110,
        });
        assert!(hub.pump.take_sync_mark());
        hub.apply_wallet_event(&truncated(120, Vec::new(), Vec::new(), 0));
        assert_eq!(hub.wallet_state(&W).unwrap().synced_height, 110);
        assert!(!hub.pump.sync_marked());
        hub.apply_wallet_event(&truncated(105, Vec::new(), Vec::new(), 0));
        assert_eq!(hub.wallet_state(&W).unwrap().synced_height, 105);
        assert!(hub.pump.sync_marked());
    }

    /// #818: a coin's hold going marks the abandoned payment that spent it,
    /// so its details stop saying the coin is being checked.
    #[test]
    fn a_released_hold_marks_the_abandoned_payment_that_spent_its_coin() {
        let hub = SessionHub::new(DashNetwork::Regtest, Arc::new(NoEvents));
        hub.apply_wallet_event(&WalletEvent::SyncHeightAdvanced {
            wallet_id: W.0,
            height: 110,
        });
        let (spender, other) = (tx(1), tx(2));
        let coin = spender.input[0].previous_output;
        hub.history.with_wallet(W, |h| {
            h.mark_abandoned(&[
                (spender.txid(), spender.clone()),
                (other.txid(), other.clone()),
            ]);
            h.rescan_holds.insert(
                coin,
                crate::rescan_hold::RescanHold {
                    checkpoint: 100,
                    target: 110,
                    armed: true,
                },
            );
        });
        hub.pump.take_wallet_marks();

        assert_eq!(
            hub.settle_rescan_holds(W, Some(110)),
            BTreeSet::from([coin])
        );
        let mut history = hub.pump.take_wallet_marks().1;
        let Some(TxidSet::Some(changed)) = history.remove(&W) else {
            panic!("history marks: {history:?}");
        };
        assert_eq!(changed, BTreeSet::from([spender.txid()]));
    }

    #[test]
    fn a_block_that_updates_funding_rechecks_the_pending_claims() {
        let hub = SessionHub::new(DashNetwork::Regtest, Arc::new(NoEvents));
        let funding = tx(1);
        let mut payment = tx(2);
        payment.input[0].previous_output = OutPoint::new(funding.txid(), 0);
        hub.history.with_wallet(W, |h| {
            h.mark_abandoned(&[(payment.txid(), payment.clone())]);
            h.txs.get_mut(&payment.txid()).unwrap().abandoned = false;
        });
        let checked = Arc::new(Mutex::new(Vec::new()));
        let reported = Arc::clone(&checked);
        hub.attach_funded(Box::new(move |id, funded| {
            reported.lock().unwrap().push((id, funded))
        }));
        hub.apply_wallet_event(&WalletEvent::BlockProcessed {
            locked_outpoints: Vec::new(),
            wallet_id: W.0,
            height: 110,
            chain_lock: None,
            inserted: Vec::new(),
            updated: vec![in_block(&funding, 110)],
            matured: Vec::new(),
            balance: WalletCoreBalance::default(),
            account_balances: BTreeMap::new(),
            addresses_derived: Vec::new(),
        });
        assert_eq!(
            *checked.lock().unwrap(),
            [(W, BTreeSet::from([funding.txid()]))]
        );
    }

    #[test]
    fn unloading_a_wallet_forgets_its_queued_sweep_children() {
        let hub = SessionHub::new(DashNetwork::Regtest, Arc::new(NoEvents));
        let parent = tx(1);
        let mut child = tx(2);
        child.input[0].previous_output = OutPoint::new(parent.txid(), 0);
        hub.history.with_wallet(W, |h| {
            for t in [parent.clone(), child] {
                let txid = t.txid();
                h.mark_abandoned(&[(txid, t)]);
                h.txs.get_mut(&txid).unwrap().abandoned = false;
            }
        });
        hub.apply_wallet_event(&WalletEvent::TransactionsSwept {
            wallet_id: W.0,
            txids: vec![parent.txid()],
            superseded_by: tx(3).txid(),
            winner_block: None,
            released_outpoints: Vec::new(),
            balance: WalletCoreBalance::default(),
            account_balances: BTreeMap::new(),
        });
        assert_eq!(lock(&hub.dead_children).len(), 1);
        hub.unload_wallet(&W);
        hub.admit(W);
        assert!(
            hub.take_dead_children(W, hub.drop_registration(W).unwrap())
                .is_empty()
        );
    }

    /// dash-spv truncated the wallet at a fork: the hub's history, heights and balance
    /// follow it, and hosts hear of each.
    #[test]
    fn a_fork_truncation_lowers_the_wallet_and_its_history() {
        let hub = SessionHub::new(DashNetwork::Regtest, Arc::new(NoEvents));
        let (kept, removed, locked) = (tx(1), tx(2), tx(3));
        hub.apply_wallet_event(&WalletEvent::BlockProcessed {
            locked_outpoints: Vec::new(),
            wallet_id: W.0,
            height: 110,
            chain_lock: None,
            inserted: vec![
                in_block(&kept, 100),
                in_block(&removed, 108),
                in_block(&locked, 109),
            ],
            updated: Vec::new(),
            matured: Vec::new(),
            balance: WalletCoreBalance::new(3_000, 0, 0, 0),
            account_balances: BTreeMap::new(),
            addresses_derived: Vec::new(),
        });
        hub.apply_wallet_event(&WalletEvent::SyncHeightAdvanced {
            wallet_id: W.0,
            height: 110,
        });
        hub.pump.take_wallet_marks();

        hub.apply_wallet_event(&truncated(
            105,
            vec![removed.txid()],
            vec![locked.txid()],
            2_000,
        ));

        let state = hub.wallet_state(&W).unwrap();
        assert_eq!((state.synced_height, state.processed_height), (105, 105));
        assert_eq!(state.balances().confirmed, 2_000);
        assert!(hub.history.get(&W, &removed.txid()).is_none());
        let entry = hub.history.get(&W, &locked.txid()).unwrap();
        assert_eq!(entry.context, TransactionContext::Mempool);
        assert!(entry.instant_locked);
        assert!(hub.history.get(&W, &kept.txid()).is_some());
        let (balances, history) = hub.pump.take_wallet_marks();
        assert!(balances.contains(&W));
        let Some(TxidSet::Some(changed)) = history.get(&W) else {
            panic!("history marks: {history:?}");
        };
        assert!(changed.contains(&removed.txid()) && changed.contains(&locked.txid()));

        // Truncated below the first scanned block: the wallet is catching up again,
        // so hosts hear of it although the amount didn't change.
        hub.apply_wallet_event(&truncated(0, Vec::new(), Vec::new(), 2_000));
        assert!(hub.wallet_state(&W).unwrap().balances().catching_up);
        assert!(hub.pump.take_wallet_marks().0.contains(&W));
    }

    /// 0.1.x-bal §1: a replay's target is the highest filter checkpoint the
    /// hub saw. A replay (lower `SyncHeightAdvanced` heights) keeps it, a
    /// fork lowers it, and a cancelled replay holds spends until a rewind
    /// to where it stopped.
    #[test]
    fn the_replay_target_is_the_highest_checkpoint_seen() {
        let hub = SessionHub::new(DashNetwork::Regtest, Arc::new(NoEvents));
        let advanced = |height| WalletEvent::SyncHeightAdvanced {
            wallet_id: W.0,
            height,
        };
        let state = || hub.wallet_state(&W).unwrap();
        let replaying = || state().replaying_at(state().synced_height);
        hub.apply_wallet_event(&advanced(110));
        assert_eq!(state().scan_target, 110);
        assert!(!replaying());
        hub.apply_wallet_event(&advanced(50));
        assert_eq!(state().scan_target, 110);
        assert!(replaying());
        assert!(state().replaying_at(109) && !state().replaying_at(110));
        hub.apply_wallet_event(&truncated(105, Vec::new(), Vec::new(), 0));
        assert_eq!(state().scan_target, 105);
        hub.apply_wallet_event(&advanced(105));
        assert!(!replaying());

        hub.update_wallet_state(W, |s| s.replay_cancelled = Some(80));
        assert!(replaying());
        hub.apply_wallet_event(&advanced(106));
        assert!(replaying(), "no rewind since the cancel");
        hub.update_wallet_state(W, |s| s.note_rewind(81));
        assert!(replaying(), "block 81 stays unreplayed");
        hub.update_wallet_state(W, |s| s.note_rewind(80));
        assert!(!replaying());
    }

    /// 0.1.x-bal §1 (Sol r1 M2): `refresh_wallet_state` reads key-wallet,
    /// then merges the read into the hub under one lock. An advance or a
    /// fork truncation the hub applies between the read and the merge
    /// stands: the merge never writes back a target from before them.
    #[test]
    fn a_refresh_keeps_an_advance_or_a_fork_applied_after_its_read() {
        let hub = SessionHub::new(DashNetwork::Regtest, Arc::new(NoEvents));
        let advanced = |height| WalletEvent::SyncHeightAdvanced {
            wallet_id: W.0,
            height,
        };
        let read = |synced_height| WalletState {
            synced_height,
            ..WalletState::default()
        };
        let target = || hub.wallet_state(&W).unwrap().scan_target;
        hub.apply_wallet_event(&advanced(1_000));
        // Read during a replay (500); an advance to 1200 from before the
        // rewind lands, then the merge.
        let r = read(500);
        hub.apply_wallet_event(&advanced(1_200));
        hub.update_wallet_state(W, |s| s.take_core(r));
        assert_eq!(target(), 1_200);
        assert!(hub.wallet_state(&W).unwrap().replaying_at(500));
        // Read after a fork truncated the checkpoint to 900; its event lands,
        // then the merge.
        let r = read(900);
        hub.apply_wallet_event(&truncated(900, Vec::new(), Vec::new(), 0));
        hub.update_wallet_state(W, |s| s.take_core(r));
        assert_eq!(target(), 900);
        assert!(!hub.wallet_state(&W).unwrap().replaying_at(900));
    }

    /// A block at or below the processed height came again (a cold start's
    /// scan): neither its snapshot nor a later event's is applied until the
    /// balances are read again, which may find coins a pruned spender spent.
    #[test]
    fn a_block_delivered_again_holds_every_snapshot_until_a_read() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        const COIN: u64 = 100_000_000;
        let hub = SessionHub::new(DashNetwork::Regtest, Arc::new(NoEvents));
        let rereads = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&rereads);
        hub.attach_balance_reread(Box::new(move |_| {
            counted.fetch_add(1, SeqCst);
        }));
        hub.update_wallet_state(W, |s| {
            s.processed_height = 503;
            s.balance = WalletCoreBalance::new(2 * COIN, 0, 0, 0);
        });
        let block = |height, confirmed| WalletEvent::BlockProcessed {
            locked_outpoints: Vec::new(),
            wallet_id: W.0,
            height,
            chain_lock: None,
            inserted: Vec::new(),
            updated: Vec::new(),
            matured: Vec::new(),
            balance: WalletCoreBalance::new(confirmed, 0, 0, 0),
            account_balances: BTreeMap::new(),
            addresses_derived: Vec::new(),
        };
        let shown = || hub.wallet_state(&W).unwrap().balances();
        hub.apply_wallet_event(&block(501, 4 * COIN));
        assert_eq!(shown().confirmed, 2 * COIN);
        assert_eq!(rereads.load(SeqCst), 1);
        hub.apply_wallet_event(&WalletEvent::TransactionDetected {
            locked_outpoints: Vec::new(),
            wallet_id: W.0,
            record: Box::new(seen(&tx(1), TransactionContext::Mempool)),
            balance: WalletCoreBalance::new(4 * COIN, COIN, 0, 0),
            account_balances: BTreeMap::new(),
            addresses_derived: Vec::new(),
        });
        assert_eq!((shown().confirmed, shown().unconfirmed), (2 * COIN, 0));
        assert_eq!(rereads.load(SeqCst), 2);
        hub.write_balances(
            W,
            &WalletCoreBalance::new(2 * COIN, COIN, 0, 0),
            &BTreeMap::new(),
            Some(crate::withhold::Excluded::default()),
            Some(crate::restore_gate::RestoreHeld::default()),
        );
        assert!(!hub.wallet_state(&W).unwrap().reread_due);
        hub.apply_wallet_event(&block(504, 3 * COIN));
        assert_eq!(shown().confirmed, 3 * COIN);
        assert_eq!(rereads.load(SeqCst), 2);
    }

    /// A wallet's held balance takes no event, and no other wallet waits for it.
    #[test]
    fn a_held_balance_holds_no_other_wallets() {
        const COIN: u64 = 100_000_000;
        const OTHER: WalletId = WalletId([0x77; 32]);
        let hub = SessionHub::new(DashNetwork::Regtest, Arc::new(NoEvents));
        let heard = |id: WalletId| {
            hub.apply_wallet_event(&WalletEvent::TransactionDetected {
                locked_outpoints: Vec::new(),
                wallet_id: id.0,
                record: Box::new(seen(&tx(1), TransactionContext::Mempool)),
                balance: WalletCoreBalance::new(0, COIN, 0, 0),
                account_balances: BTreeMap::new(),
                addresses_derived: Vec::new(),
            });
            hub.wallet_state(&id).map(|s| s.balances().unconfirmed)
        };
        hub.update_wallet_state(W, |_| {});
        hub.update_wallet_state(OTHER, |_| {});
        hub.hold_balance(W);
        assert_eq!(heard(W), Some(0));
        assert_eq!(heard(OTHER), Some(COIN));
        hub.let_go_of_balance(&W);
        assert_eq!(heard(W), Some(COIN));
    }

    /// Coins a transaction in a block spends leave the displayed balance and
    /// their account's share of the CoinJoin figure.
    #[test]
    fn coins_spent_in_a_block_leave_the_balance_and_their_account() {
        const COIN: u64 = 100_000_000;
        let hub = SessionHub::new(DashNetwork::Regtest, Arc::new(NoEvents));
        let coinjoin = AccountType::CoinJoin { index: 0 };
        hub.update_wallet_state(W, |s| {
            s.balance = WalletCoreBalance::new(5 * COIN, 0, 0, 0);
            (s.accounts).insert(coinjoin, WalletCoreBalance::new(2 * COIN, 0, 0, 0));
            s.excluded.spent_in_block.insert(
                OutPoint::new(Txid::from_byte_array([3; 32]), 0),
                (coinjoin, WalletCoreBalance::new(COIN, 0, 0, 0)),
            );
        });
        let b = hub.wallet_state(&W).unwrap().balances();
        assert_eq!(
            (b.confirmed, b.total, b.coinjoin),
            (4 * COIN, 4 * COIN, COIN)
        );
    }

    /// A coin a restore hold keeps back that a transaction in a block also
    /// spends is counted out of Home's Dash figure once, not twice.
    #[test]
    fn the_restore_gate_counts_a_coin_spent_in_a_block_out_once() {
        use dashcore::{ScriptBuf, TxOut};
        use key_wallet::Utxo;
        use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;

        const COIN: u64 = 100_000_000;
        let wallet = key_wallet::Wallet::new_random(
            dashcore::Network::Regtest,
            key_wallet::wallet::initialization::WalletAccountCreationOptions::Default,
        )
        .unwrap();
        let mut core = ManagedWalletInfo::from_wallet(&wallet, 0);
        let addr = core
            .first_bip44_managed_account_mut()
            .unwrap()
            .next_receive_address(None)
            .unwrap();
        let held_tx = Txid::from_byte_array([7; 32]);
        let make = |outpoint: OutPoint, value: u64| {
            let mut u = Utxo::new(
                outpoint,
                TxOut {
                    value,
                    script_pubkey: ScriptBuf::new(),
                },
                addr.clone(),
                10,
                false,
            );
            u.is_confirmed = true;
            u
        };
        let (held, plain) = (
            OutPoint::new(held_tx, 0),
            OutPoint::new(Txid::from_byte_array([8; 32]), 0),
        );
        let acct = core.accounts.standard_bip44_accounts.get_mut(&0).unwrap();
        acct.utxos.insert(held, make(held, 2 * COIN));
        acct.utxos.insert(plain, make(plain, COIN / 2));
        core.update_balance();

        let hub = SessionHub::new(DashNetwork::Regtest, Arc::new(NoEvents));
        let spender = tx(7);
        hub.history.with_wallet(W, |h| {
            h.load_incomplete = true;
            h.restore_holds.insert(held_tx, BTreeSet::new());
            h.txs.insert(
                spender.txid(),
                crate::history::TxEntry {
                    tx: spender.clone(),
                    context: TransactionContext::InBlock(BlockInfo::new(
                        20,
                        BlockHash::all_zeros(),
                        0,
                    )),
                    instant_locked: false,
                    first_seen: None,
                    own_inputs: BTreeMap::new(),
                    abandoned: false,
                },
            );
        });
        hub.apply_balance_read(W, &core);

        let state = hub.wallet_state(&W).unwrap();
        assert!(state.excluded.spent_in_block.contains_key(&held));
        let b = state.balances();
        assert_eq!(
            b.confirmed + b.unconfirmed - b.restore_held,
            COIN / 2,
            "{b:?}"
        );
    }

    /// After a read that kept coins spent in a block out, an event's snapshot
    /// (which has them) is not applied: the balances are read again.
    #[test]
    fn an_event_withholds_its_snapshot_after_a_read_with_coins_spent_in_a_block() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        const COIN: u64 = 100_000_000;
        let hub = SessionHub::new(DashNetwork::Regtest, Arc::new(NoEvents));
        let rereads = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&rereads);
        hub.attach_balance_reread(Box::new(move |_| {
            counted.fetch_add(1, SeqCst);
        }));
        let account = AccountType::Standard {
            index: 0,
            standard_account_type: StandardAccountType::BIP44Account,
        };
        hub.update_wallet_state(W, |s| {
            s.balance = WalletCoreBalance::new(3 * COIN, 0, 0, 0);
            s.excluded.spent_in_block.insert(
                OutPoint::new(Txid::from_byte_array([3; 32]), 0),
                (account, WalletCoreBalance::new(2 * COIN, 0, 0, 0)),
            );
        });
        hub.apply_wallet_event(&WalletEvent::TransactionDetected {
            locked_outpoints: Vec::new(),
            wallet_id: W.0,
            record: Box::new(seen(&tx(1), TransactionContext::Mempool)),
            balance: WalletCoreBalance::new(3 * COIN, COIN, 0, 0),
            account_balances: BTreeMap::new(),
            addresses_derived: Vec::new(),
        });
        assert_eq!(rereads.load(SeqCst), 1);
        let b = hub.wallet_state(&W).unwrap().balances();
        assert_eq!((b.confirmed, b.unconfirmed), (COIN, 0));
    }
}
