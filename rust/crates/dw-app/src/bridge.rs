//! The event bridge: every engine event reaches the renderer as one Tauri
//! event, `engine://event`, with a typed payload ([`AppEvent`]).
//!
//! Semantics (E0-13 D-row "events"):
//!
//! - **The engine never waits.** [`TauriSink::emit`] maps the event to its
//!   bounded DTO (the mapping reads the whole engine input, e.g. sorts a
//!   lock report's flows, before it cuts), offers it to a bounded
//!   queue ([`QUEUE`] events) and returns; it does no serialising or IPC. A
//!   forwarder thread emits each queued event.
//! - **Order.** One queue, one consumer, one Tauri event name: the renderer
//!   sees events in the order the engine sent them, across all kinds.
//! - **Bounded memory; an overflow is one signal.** When the webview falls
//!   [`QUEUE`] events behind, further events are dropped and the forwarder
//!   then sends `eventsOverflowed`, coalesced (one for a run of drops it has
//!   not reported yet): the renderer re-reads everything. Queued events are
//!   DTOs with bounded payloads, so the queue's memory is bounded too.
//!   The rate is bounded upstream (the engine debounces `sync`, `balances`,
//!   `historyChanged` and `platform` to 4 Hz per domain and `coinJoin` to
//!   1 Hz), so the queue fills only when the webview stalls.
//! - **One-shot news stays readable.** Every event's news is also state a
//!   command reads (D3 lists them). Notices and lock reports, which have no
//!   other home, are kept in an [`EventMemory`] before the queue
//!   (`recentNotices`, `lastLockReport`).
//! - **Bounded payloads.** `historyChanged` sends at most [`MAX_TXIDS`]
//!   txids; a larger batch is sent empty, which the engine already defines
//!   as "reload the whole history". `newTransactions` sends the first
//!   [`MAX_TXIDS`] with the full `count`; `dashPayNews` the engine's first
//!   `MAX_NEWS` events, the rest counted. A notice's detail is cut to
//!   [`MAX_DETAIL_BYTES`], a lock report's lists to `dto::platform`'s
//!   caps (the rest counted), and every engine id to `MAX_ID_BYTES`: no
//!   event encodes to more than [`MAX_EVENT_BYTES`]. The copies
//!   [`EventMemory`] keeps are the same bounded DTOs.
//! - **Hints, not rows.** Payloads say what changed; the renderer re-queries
//!   (DESIGN-opus §1.5 rule 4). Lease, lock and dispatch events carry their
//!   data because that data is the news.
//! - **Engine-side variants are forwarded.** dw-ffi withholds `platform`,
//!   `leaseChanged`, `lockProgress`, `dispatchResolved` and the E0-04/E0-05
//!   notices because the Swift shells are frozen; E0-04 §13, §16.7 and §16.8
//!   leave them engine-side "until E0-13", which is this binding.
//! - Events sent before the page listens are lost; the renderer queries
//!   everything when it starts.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, TrySendError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dw_engine::{
    DashNetwork, EngineEvent, EventSink, NoticeCode, PlatformChange, SyncPhase, SyncPhaseProgress,
    SyncSnapshot,
};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Runtime};
use ts_rs::TS;

use dw_engine::platform::MAX_NEWS;

use crate::api::social::DashPayEventInfo;
use crate::dto::platform::{DispatchSettled, Lease, LockOutcome, LockProgress, MAX_ID_BYTES};
use crate::dto::{Balances, LockStateName, SyncStatus, cap_text, mirror_enum};
use crate::error::{AppError, EngineCode};

/// The Tauri event every engine event is sent on.
pub const EVENT: &str = "engine://event";

/// Txids per `historyChanged` or `newTransactions` payload.
pub const MAX_TXIDS: usize = 256;

/// Events waiting for the webview at most. Each is at most
/// [`MAX_EVENT_BYTES`], so a full queue holds at most 32 MB, and a few
/// hundred KB in practice.
pub const QUEUE: usize = 1024;

/// The encoded size of an [`AppEvent`] at most, whatever the engine sends:
/// every text and list in one is capped (`dto::cap_text`, [`MAX_TXIDS`],
/// [`MAX_DETAIL_BYTES`], `dto::platform::MAX_*`, `dto::MAX_SYNC_PHASES`;
/// `tests::every_event_fits_its_byte_bound`). The largest is a full lock
/// report.
pub const MAX_EVENT_BYTES: usize = 32 * 1024;

/// Notices [`EventMemory`] keeps.
pub const NOTICES: usize = 64;

/// Bytes of a notice's detail the app passes on and keeps.
pub const MAX_DETAIL_BYTES: usize = 1024;

/// How long the forwarder waits for an event before it looks at the
/// overflow flag anyway: a drop recorded after the forwarder emptied the
/// queue is reported within this, even if the engine then goes quiet.
const OVERFLOW_CHECK: Duration = Duration::from_millis(250);

/// An engine event as the renderer receives it. `network` is the network's
/// directory name (`mainnet`, `testnet`, `regtest`, `devnet-<name>`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum AppEvent {
    SessionOpened {
        network: String,
    },
    SessionClosed {
        network: String,
    },
    /// A wallet was registered, or keys were attached to one: reload the list.
    WalletCreated {
        network: String,
        wallet_id: String,
    },
    WalletRemoved {
        network: String,
        wallet_id: String,
    },
    SpvStateChanged {
        network: String,
        running: bool,
    },
    /// ≤ 4 Hz, trailing edge kept.
    Sync {
        network: String,
        status: SyncStatus,
    },
    /// The balance known so far (`catchingUp` while the scan has not reached
    /// the wallet's birth height); `null` before the wallet's state was read.
    Balances {
        network: String,
        wallet_id: String,
        balances: Option<Balances>,
    },
    /// Transactions added or changed status. Empty `txids`: reload the
    /// whole history.
    HistoryChanged {
        network: String,
        wallet_id: String,
        txids: Vec<String>,
    },
    /// Also kept for `recentNotices`, with its `seq`.
    Notice {
        network: Option<String>,
        code: NoticeCodeName,
        detail: String,
    },
    /// Not an engine event: the webview fell [`QUEUE`] events behind and
    /// later events were dropped. Re-read every query; read
    /// `recentNotices` for notices. Coalesced: one for the drops since the
    /// last one, sent after the event the forwarder was sending when they
    /// happened (or within 250 ms when it was idle); events queued before
    /// the drops may still follow it.
    EventsOverflowed,
    VaultLockState {
        network: String,
        state: LockStateName,
    },
    /// Transactions seen for the first time, batched over 100 ms (QT-031…033).
    /// `catchUp`: SPV was not caught up (dash-qt shows no popups then).
    NewTransactions {
        network: String,
        wallet_id: String,
        /// The first [`MAX_TXIDS`] of the batch.
        txids: Vec<String>,
        /// One per `txids`: whether the engine learned of it live (the
        /// mempool, an InstantSend lock or a block near the network tip)
        /// rather than by the catch-up scan.
        live: Vec<bool>,
        /// The batch's size.
        count: u32,
        catch_up: bool,
    },
    WalletLoadChanged {
        network: String,
        wallet_id: String,
        loaded: bool,
    },
    /// Mixing status, CoinJoin balances or progress changed (≤ 1 Hz).
    CoinJoin {
        network: String,
        wallet_id: String,
    },
    /// DashPay data changed (DASHPAY §3.5, ≤ 4 Hz): re-query `change`'s domain.
    Platform {
        network: String,
        wallet_id: String,
        change: PlatformChangeName,
    },
    /// A masternode of interest or a track, label or key changed (MG-03,
    /// ≤ 1 Hz): re-read what is shown.
    Masternodes {
        network: String,
    },
    LeaseChanged {
        network: String,
        lease: Lease,
    },
    LockProgress {
        network: String,
        progress: LockProgress,
    },
    MoveProgress {
        network: String,
        wallet_id: String,
        progress_id: u32,
        stage: MoveStage,
        status: MoveProgressStatus,
        /// Whether `cancelMoveCheck` may still end it: nothing of it is
        /// signed yet.
        can_cancel: bool,
    },
    AppConnectProgress {
        network: String,
        wallet_id: String,
        request: String,
        step: ConnectStep,
        status: ConnectStepStatus,
    },
    DispatchResolved {
        network: String,
        settled: DispatchSettled,
    },
    /// DashPay news for the OS notifier (DP2-05): unread events of the
    /// identity that notify, at most [`MAX_NEWS`] (the engine's), `more`
    /// counting the rest. Public data only. Show one notification per event
    /// for up to 3, else one summary; the bell (`dashpayEvents`) holds them.
    DashPayNews {
        network: String,
        wallet_id: String,
        identity: String,
        events: Vec<DashPayEventInfo>,
        more: u32,
    },
    /// Governance data or sync state changed (MG-02, ≤ 1 Hz): re-read what
    /// is shown.
    Governance {
        network: String,
    },
    /// Prices changed (MP-01: a fetch, a setting, a price turning stale or
    /// expiring, mainnet opened or closed): re-read `ratesStatus`. Prices
    /// are the app's, not a network's.
    Rates,
    /// An automatic backup was written: re-read the automatic backups and
    /// their failures.
    Backups {
        network: String,
    },
    ReceiveAddressChanged {
        network: String,
    },
    LockReconcileChanged {
        network: String,
    },
    HeldTransactionsReady {
        network: String,
    },
    WalletsChanged {
        network: String,
    },
}

/// The domain of a `platform` event. Identities are Base58.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(
    tag = "domain",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum PlatformChangeName {
    /// Identities, their keys, profiles or names (contact views too).
    Identities,
    /// The identity's contacts, requests, contact accounts or ignored senders.
    Contacts {
        identity: String,
    },
    /// A tracked asset lock; `draft` is `null` for one no registration names (a top-up).
    Registration {
        draft: Option<String>,
    },
    Payments {
        identity: String,
    },
    /// The DPNS name states.
    Names,
    /// The identity's notifications feed or unread count.
    Events {
        identity: String,
    },
    /// The wallet's DashPay bring-up outcome (`dashpay_startup`, and with it
    /// `dashpay_status`).
    Startup,
    /// The wallet's Platform-address balances or their activity.
    PlatformAddresses,
    /// The wallet's shielded account (`shielded_status`, `shielded_sync_info`,
    /// `shielded_history`).
    Shielded,
}

impl From<PlatformChange> for PlatformChangeName {
    fn from(c: PlatformChange) -> Self {
        match c {
            PlatformChange::Identities => Self::Identities,
            PlatformChange::Contacts { identity } => Self::Contacts {
                identity: cap_text(identity, MAX_ID_BYTES),
            },
            PlatformChange::Registration { draft } => Self::Registration {
                draft: draft.map(|d| cap_text(d, MAX_ID_BYTES)),
            },
            PlatformChange::Payments { identity } => Self::Payments {
                identity: cap_text(identity, MAX_ID_BYTES),
            },
            PlatformChange::Names => Self::Names,
            PlatformChange::Events { identity } => Self::Events {
                identity: cap_text(identity, MAX_ID_BYTES),
            },
            PlatformChange::Startup => Self::Startup,
            PlatformChange::PlatformAddresses => Self::PlatformAddresses,
            PlatformChange::Shielded => Self::Shielded,
        }
    }
}

/// Non-fatal conditions the UI may surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum NoticeCodeName {
    /// The trusted quorum service is unreachable; proof checks retry lazily.
    PlatformContextUnavailable,
    /// dash-spv reported a fatal sync error.
    SpvError,
    /// Shutdown left a worker running (see the detail).
    UncleanShutdown,
    /// No SPV progress for 45 s while not caught up; offer `rotatePeers`.
    SyncStalled,
    /// An automatic wallet backup failed; the detail names the wallet and cause.
    BackupFailed,
    /// No longer sent (E0-04 DEC-134); kept as the engine keeps it.
    WalletSecretNotDeleted,
    /// A wallet's DashPay bring-up ended short of settled; read `dashpayStartup`.
    DashPayStartupIncomplete,
    /// A tracked asset lock has no dispatch record; it is kept and not sent.
    DispatchRecordMissing,
    /// A hand-off ran outside any dispatch scope (an engine bug); it was not sent.
    UnscopedDispatch,
    /// The dispatch journal cannot be opened or is newer than this build;
    /// leased hand-offs are refused.
    DispatchJournalUnavailable,
    /// SPV and the trusted quorum service disagree on a quorum key: every
    /// proof citing it is refused with `platform.trust_mismatch`. Once per
    /// quorum and session; the detail names the quorum.
    PlatformTrustMismatch,
    /// A Dash Core export that did not end had left its unencrypted staging
    /// file; the session's open deleted it. The detail is its path.
    ExportStagingDeleted,
    /// As `exportStagingDeleted`, but it could not be deleted: the detail is
    /// its path, for the user to delete. Again at each open until deleted.
    ExportStagingNotDeleted,
    /// The stored chain data had empty places that wallets had been scanned
    /// past: they are scanned again from there.
    BlocksMissed,
}

mirror_enum!(NoticeCode => NoticeCodeName {
    PlatformContextUnavailable, SpvError, UncleanShutdown, SyncStalled, BackupFailed,
    WalletSecretNotDeleted, DashPayStartupIncomplete, DispatchRecordMissing, UnscopedDispatch,
    DispatchJournalUnavailable, PlatformTrustMismatch, ExportStagingDeleted, ExportStagingNotDeleted, BlocksMissed
});

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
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

mirror_enum!(dw_engine::MoveStage => MoveStage {
    CheckTransfer, CoreAssetLock, ConfirmCoreLock, ShieldedProof, BuildPlatformWithdrawal,
    PlatformSubmission, ConfirmPlatformWithdrawal, CreditPlatform, RefreshShielded
});

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum MoveProgressStatus {
    Running,
    Done,
    Pending,
    Failed { code: String },
}

impl From<dw_engine::MoveProgressStatus> for MoveProgressStatus {
    fn from(status: dw_engine::MoveProgressStatus) -> Self {
        use dw_engine::MoveProgressStatus as Status;
        match status {
            Status::Running => Self::Running,
            Status::Done => Self::Done,
            Status::Pending => Self::Pending,
            Status::Failed { code } => Self::Failed {
                code: cap_text(code, MAX_ID_BYTES),
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ConnectStep {
    Keys,
    Confirm,
    Send,
}

mirror_enum!(dw_engine::ConnectStep => ConnectStep {
    Keys, Confirm, Send
});

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ConnectStepStatus {
    Active,
    Done,
}

mirror_enum!(dw_engine::ConnectStepStatus => ConnectStepStatus {
    Active, Done
});

impl From<EngineEvent> for AppEvent {
    fn from(event: EngineEvent) -> Self {
        let net = |n: DashNetwork| n.dir_name();
        let hex = |txids: Vec<dashcore::Txid>| -> Vec<String> {
            txids
                .iter()
                .take(MAX_TXIDS)
                .map(ToString::to_string)
                .collect()
        };
        match event {
            EngineEvent::SessionOpened { network } => AppEvent::SessionOpened {
                network: net(network),
            },
            EngineEvent::SessionClosed { network } => AppEvent::SessionClosed {
                network: net(network),
            },
            EngineEvent::MoveProgress {
                network,
                wallet_id,
                progress_id,
                stage,
                status,
                can_cancel,
            } => AppEvent::MoveProgress {
                network: net(network),
                wallet_id: wallet_id.to_string(),
                progress_id,
                stage: stage.into(),
                status: status.into(),
                can_cancel,
            },
            EngineEvent::AppConnectProgress {
                network,
                wallet_id,
                request,
                step,
                status,
            } => AppEvent::AppConnectProgress {
                network: net(network),
                wallet_id: wallet_id.to_string(),
                request: cap_text(request, MAX_ID_BYTES),
                step: step.into(),
                status: status.into(),
            },
            EngineEvent::WalletCreated { network, wallet_id } => AppEvent::WalletCreated {
                network: net(network),
                wallet_id: wallet_id.to_string(),
            },
            EngineEvent::WalletRemoved { network, wallet_id } => AppEvent::WalletRemoved {
                network: net(network),
                wallet_id: wallet_id.to_string(),
            },
            EngineEvent::SpvStateChanged { network, running } => AppEvent::SpvStateChanged {
                network: net(network),
                running,
            },
            EngineEvent::Sync { network, snapshot } => AppEvent::Sync {
                network: net(network),
                status: snapshot.into(),
            },
            EngineEvent::Balances {
                network,
                wallet_id,
                balances,
            } => AppEvent::Balances {
                network: net(network),
                wallet_id: wallet_id.to_string(),
                balances: balances.map(Into::into),
            },
            EngineEvent::HistoryChanged {
                network,
                wallet_id,
                txids,
            } => AppEvent::HistoryChanged {
                network: net(network),
                wallet_id: wallet_id.to_string(),
                // Too many to name: the engine's "reload the whole history".
                txids: if txids.len() > MAX_TXIDS {
                    Vec::new()
                } else {
                    hex(txids)
                },
            },
            EngineEvent::Notice {
                network,
                code,
                detail,
            } => AppEvent::Notice {
                network: network.map(net),
                code: code.into(),
                detail: cap_text(detail, MAX_DETAIL_BYTES),
            },
            EngineEvent::VaultLockState { network, state } => AppEvent::VaultLockState {
                network: net(network),
                state: state.into(),
            },
            EngineEvent::NewTransactions {
                network,
                wallet_id,
                txids,
                live,
                catch_up,
            } => AppEvent::NewTransactions {
                network: net(network),
                wallet_id: wallet_id.to_string(),
                count: u32::try_from(txids.len()).unwrap_or(u32::MAX),
                live: (txids.iter().take(MAX_TXIDS))
                    .map(|t| live.contains(t))
                    .collect(),
                txids: hex(txids),
                catch_up,
            },
            EngineEvent::WalletLoadChanged {
                network,
                wallet_id,
                loaded,
            } => AppEvent::WalletLoadChanged {
                network: net(network),
                wallet_id: wallet_id.to_string(),
                loaded,
            },
            EngineEvent::CoinJoin { network, wallet_id } => AppEvent::CoinJoin {
                network: net(network),
                wallet_id: wallet_id.to_string(),
            },
            EngineEvent::Platform {
                network,
                wallet_id,
                change,
            } => AppEvent::Platform {
                network: net(network),
                wallet_id: wallet_id.to_string(),
                change: change.into(),
            },
            EngineEvent::Masternodes { network } => AppEvent::Masternodes {
                network: net(network),
            },
            EngineEvent::LeaseChanged { network, lease } => AppEvent::LeaseChanged {
                network: net(network),
                lease: lease.into(),
            },
            EngineEvent::LockProgress { network, phase } => AppEvent::LockProgress {
                network: net(network),
                progress: phase.into(),
            },
            EngineEvent::DispatchResolved { network, resolved } => AppEvent::DispatchResolved {
                network: net(network),
                settled: resolved.into(),
            },
            EngineEvent::Governance { network } => AppEvent::Governance {
                network: net(network),
            },
            EngineEvent::Rates => AppEvent::Rates,
            EngineEvent::Backups { network } => AppEvent::Backups {
                network: net(network),
            },
            EngineEvent::DashPayNews {
                network,
                wallet_id,
                identity,
                events,
                more,
            } => {
                let dropped =
                    u32::try_from(events.len().saturating_sub(MAX_NEWS)).unwrap_or(u32::MAX);
                AppEvent::DashPayNews {
                    network: net(network),
                    wallet_id: wallet_id.to_string(),
                    identity: cap_text(identity, MAX_ID_BYTES),
                    events: (events.into_iter().take(MAX_NEWS))
                        .map(|e| DashPayEventInfo::from(e).capped())
                        .collect(),
                    more: more.saturating_add(dropped),
                }
            }
        }
    }
}

/// A notice as `recentNotices` returns it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct RecentNotice {
    /// Increases by one per notice, from 1, for the life of the process.
    pub seq: u64,
    pub network: Option<String>,
    pub code: NoticeCodeName,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct HeldTransaction {
    pub wallet_id: String,
    pub txid: String,
}

const HELD_TRANSACTIONS: usize = 100;
const HELD_PER_WALLET: usize = 50;

struct HeldPayment {
    seq: u64,
    network: String,
    transaction: HeldTransaction,
}

enum QueuedPayment {
    Held,
    Pending(u64),
}

#[derive(Default)]
struct PaymentInbox {
    seq: u64,
    pending: HashMap<u64, (String, String)>,
    held: Vec<HeldPayment>,
}

impl PaymentInbox {
    fn enqueue(&mut self, event: &AppEvent, defer: bool) -> Option<QueuedPayment> {
        let AppEvent::NewTransactions {
            network, wallet_id, ..
        } = event
        else {
            return None;
        };
        self.seq += 1;
        let seq = self.seq;
        if defer {
            self.hold(seq, event);
            Some(QueuedPayment::Held)
        } else {
            self.pending
                .insert(seq, (network.clone(), wallet_id.clone()));
            Some(QueuedPayment::Pending(seq))
        }
    }

    fn hold(&mut self, seq: u64, event: &AppEvent) {
        let AppEvent::NewTransactions {
            network,
            wallet_id,
            txids,
            live,
            catch_up,
            ..
        } = event
        else {
            return;
        };
        let eligible = txids
            .iter()
            .enumerate()
            .filter(|(i, _)| !catch_up || live.get(*i) == Some(&true));
        let newest = eligible
            .rev()
            .take(HELD_PER_WALLET)
            .map(|(_, id)| HeldPayment {
                seq,
                network: network.clone(),
                transaction: HeldTransaction {
                    wallet_id: wallet_id.clone(),
                    txid: id.clone(),
                },
            });
        self.held.extend(newest);
        self.held.sort_by_key(|p| std::cmp::Reverse(p.seq));
        let mut counts = HashMap::new();
        let mut seen = std::collections::HashSet::new();
        let mut total = 0;
        self.held.retain(|p| {
            let wallet = (p.network.clone(), p.transaction.wallet_id.clone());
            let count = counts.entry(wallet.clone()).or_insert(0);
            if total == HELD_TRANSACTIONS
                || *count == HELD_PER_WALLET
                || !seen.insert((wallet, p.transaction.txid.clone()))
            {
                return false;
            }
            total += 1;
            *count += 1;
            true
        });
    }

    fn clear(&mut self, network: &str, wallet: Option<&str>) {
        let keep = |n: &str, w: &str| network != n || wallet.is_some_and(|wallet| wallet != w);
        self.pending.retain(|_, (n, w)| keep(n, w));
        self.held
            .retain(|p| keep(&p.network, &p.transaction.wallet_id));
    }

    fn take(&mut self, network: &str) -> Vec<HeldTransaction> {
        let mut transactions = Vec::new();
        self.held.retain(|p| {
            if p.network == network {
                transactions.push(p.transaction.clone());
                return false;
            }
            true
        });
        transactions.reverse();
        transactions
    }
}

/// What the renderer can read again after an overflow dropped the event
/// that said it (D3): the last [`NOTICES`] notices (`recentNotices`) and
/// each network's last lock report (`lastLockReport`). Recorded from the
/// mapped, bounded event before it is queued. A network's lock report is
/// forgotten when its session closes (the engine's last event for it) or
/// opens, so the memory holds at most one report per open network.
#[derive(Default)]
pub struct EventMemory {
    notices: Mutex<(u64, VecDeque<RecentNotice>)>,
    lock_reports: Mutex<HashMap<String, LockOutcome>>,
    payments: Mutex<PaymentInbox>,
}

impl EventMemory {
    pub(crate) fn record(&self, event: &AppEvent) {
        match event {
            AppEvent::Notice {
                network,
                code,
                detail,
            } => {
                let mut log = self.notices.lock().unwrap_or_else(|e| e.into_inner());
                let (seq, notices) = &mut *log;
                *seq += 1;
                if notices.len() == NOTICES {
                    notices.pop_front();
                }
                notices.push_back(RecentNotice {
                    seq: *seq,
                    network: network.clone(),
                    code: *code,
                    detail: detail.clone(),
                });
            }
            AppEvent::LockProgress {
                network,
                progress: LockProgress::Done { report },
            } => {
                self.reports().insert(network.clone(), report.clone());
            }
            AppEvent::SessionOpened { network } | AppEvent::SessionClosed { network } => {
                self.reports().remove(network);
                self.payments().clear(network, None);
            }
            AppEvent::WalletRemoved { network, wallet_id } => {
                self.payments().clear(network, Some(wallet_id));
            }
            AppEvent::VaultLockState {
                network,
                state: LockStateName::NoVault,
            } => {
                self.payments().clear(network, None);
            }
            _ => {}
        }
    }

    fn payments(&self) -> std::sync::MutexGuard<'_, PaymentInbox> {
        self.payments.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn take_held_transactions(&self, network: &str) -> Vec<HeldTransaction> {
        self.payments().take(network)
    }

    fn reports(&self) -> std::sync::MutexGuard<'_, HashMap<String, LockOutcome>> {
        self.lock_reports.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Oldest first.
    pub fn recent_notices(&self) -> Vec<RecentNotice> {
        let log = self.notices.lock().unwrap_or_else(|e| e.into_inner());
        log.1.iter().cloned().collect()
    }

    /// The report of the last revocation of every lease on `network` (its
    /// directory name) since its session opened: the last `lockProgress`
    /// `done`, from a lock or any other full revocation.
    pub fn last_lock_report(&self, network: &str) -> Option<LockOutcome> {
        self.reports().get(network).cloned()
    }
}

type EventObserver = Arc<dyn Fn(&AppEvent) + Send + Sync>;

/// What the log says of a network's sync. A line is logged when one of
/// these changes and again after a while ([`SYNC_LOG_EVERY`],
/// [`SCAN_LOG_EVERY`]) while reports arrive, not at every
/// height, so a report shows when the wallet stopped being caught up, in
/// which phase, whether it had peers, and where the tip was. Not at a new
/// block ([`settling`]): how long that takes tells whether a payment is in it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct SyncMark {
    running: bool,
    caught_up: bool,
    active_phase: Option<SyncPhase>,
    has_peers: bool,
}

/// Blocks a wallet that was caught up may be behind while it takes in the
/// newest ones.
const NEWEST: u32 = 6;

/// The most blocks a phase of `snapshot` has left.
fn blocks_left(snapshot: &SyncSnapshot) -> u32 {
    let left = |p: &SyncPhaseProgress| Some(p.target_height?.saturating_sub(p.current_height?));
    snapshot.phases.iter().filter_map(left).max().unwrap_or(0)
}

/// Whether `snapshot`, not caught up, is a caught-up wallet at a new block. One
/// that stalls there is not.
fn settling(snapshot: &SyncSnapshot) -> bool {
    let stall = dw_engine::sync::STALL_AFTER.as_secs();
    snapshot.running
        && snapshot.seconds_since_progress.is_none_or(|s| s < stall)
        && blocks_left(snapshot) <= NEWEST
}

/// An unchanged sync is logged again after this long.
const SYNC_LOG_EVERY: Duration = Duration::from_secs(3600);
/// And one that is not caught up after this long: a scan that stands still,
/// and one that takes hours, show.
const SCAN_LOG_EVERY: Duration = Duration::from_secs(600);

/// How long a sync with fewer blocks left than this takes can tell of a payment
/// in one of them, so its phases are not logged, and its end only
/// [`SHORT_QUIET`] after it came.
const SHORT: u32 = 5_000;
const SHORT_QUIET: Duration = Duration::from_secs(60);

/// A network's sync, as last logged.
struct Logged {
    mark: SyncMark,
    at: Instant,
    /// The most blocks it had left since it is not caught up.
    left: u32,
    /// Since when it is caught up with no line saying so yet.
    reached: Option<Instant>,
}

/// The sync line of each network.
#[derive(Default)]
struct SyncLog(Mutex<HashMap<String, Logged>>);

impl SyncLog {
    /// Logs `snapshot` when its [`SyncMark`] differs from the last logged
    /// one of `network`, or a while after it. Returns whether
    /// it did.
    fn note(&self, network: &DashNetwork, snapshot: &SyncSnapshot) -> bool {
        self.note_at(network, snapshot, Instant::now())
    }

    fn note_at(&self, network: &DashNetwork, snapshot: &SyncSnapshot, now: Instant) -> bool {
        let network = network.dir_name();
        let left = blocks_left(snapshot);
        let (caught_up, phase);
        {
            let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
            let last = all.get_mut(&network);
            let held = |l: &&mut Logged| l.mark.caught_up || l.reached.is_some();
            caught_up =
                snapshot.caught_up || (last.as_ref().is_some_and(held) && settling(snapshot));
            let most = match &last {
                Some(l) if !l.mark.caught_up && l.mark.running == snapshot.running => {
                    l.left.max(left)
                }
                _ => left,
            };
            phase = snapshot
                .active_phase
                .filter(|_| !caught_up && most >= SHORT);
            let mark = SyncMark {
                running: snapshot.running,
                caught_up,
                active_phase: phase,
                has_peers: snapshot.connected_peers > 0,
            };
            if let Some(last) = last {
                last.left = most;
                if caught_up && !last.mark.caught_up && most < SHORT {
                    let reached = *last.reached.get_or_insert(now);
                    if now.duration_since(reached) < SHORT_QUIET {
                        return false;
                    }
                } else if !caught_up {
                    last.reached = None;
                }
                let every = if caught_up {
                    SYNC_LOG_EVERY
                } else {
                    SCAN_LOG_EVERY
                };
                if last.mark == mark && now.duration_since(last.at) < every {
                    return false;
                }
            }
            let logged = Logged {
                mark,
                at: now,
                left: most,
                reached: None,
            };
            all.insert(network.clone(), logged);
        }
        tracing::info!(
            network = %network,
            running = snapshot.running,
            caught_up,
            ?phase,
            peers = snapshot.connected_peers,
            tip = ?snapshot.tip_height,
            secs_since_progress = ?snapshot.seconds_since_progress.filter(|_| !caught_up),
            phases = %if caught_up { String::new() } else { sync_phases(snapshot) },
            "sync"
        );
        true
    }
}

/// Each phase as `Filters 101/103`, with `done` after a finished one.
fn sync_phases(snapshot: &SyncSnapshot) -> String {
    let height = |h: Option<u32>| h.map_or_else(|| "-".to_owned(), |h| h.to_string());
    snapshot
        .phases
        .iter()
        .map(|p| {
            format!(
                "{:?} {}/{}{}",
                p.phase,
                height(p.current_height),
                height(p.target_height),
                if p.done { " done" } else { "" }
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The engine's sink: hands each event to the forwarder thread.
struct QueuedEvent {
    event: AppEvent,
    payment: Option<QueuedPayment>,
}

type DeferPayment = Box<dyn Fn(&str) -> bool + Send + Sync>;

pub struct TauriSink {
    tx: mpsc::SyncSender<QueuedEvent>,
    /// Set when an event was dropped; the forwarder clears it and sends
    /// `eventsOverflowed`.
    overflowed: Arc<AtomicBool>,
    memory: Arc<EventMemory>,
    /// Optional non-blocking host observer notified before the bounded UI queue
    /// (e.g. so WalletConnect drops in-memory keys even on auto-lock).
    observer: Option<EventObserver>,
    defer_payment: Option<DeferPayment>,
    sync_log: SyncLog,
}

impl TauriSink {
    /// Starts the forwarder thread. It runs for the life of the process:
    /// it holds an `AppHandle`, which owns the engine and so this sink, so
    /// the queue never closes before exit; events still queued at exit
    /// are not sent (the window is gone).
    pub fn new<R: Runtime>(app: AppHandle<R>, memory: Arc<EventMemory>) -> Result<Self, AppError> {
        Self::new_with_observer(app, memory, None)
    }

    /// Same as [`Self::new`], with a non-blocking host observer called on each
    /// engine event before queueing for the renderer.
    pub fn new_with_observer<R: Runtime>(
        app: AppHandle<R>,
        memory: Arc<EventMemory>,
        observer: Option<EventObserver>,
    ) -> Result<Self, AppError> {
        let window = app.clone();
        Self::delivering(app, memory, observer, move |event| {
            if let Err(e) = window.emit(EVENT, event) {
                eprintln!("dw-app: could not forward an engine event: {e}");
            }
        })
    }

    /// [`Self::new_with_observer`], whose forwarder thread hands `deliver` each event for the
    /// window.
    pub(crate) fn delivering<R: Runtime>(
        app: AppHandle<R>,
        memory: Arc<EventMemory>,
        observer: Option<EventObserver>,
        mut deliver: impl FnMut(AppEvent) + Send + 'static,
    ) -> Result<Self, AppError> {
        let enqueue_app = app.clone();
        let pending = Arc::clone(&memory);
        let mut sink = Self::with_event_forwarder(QUEUE, memory, move |queued| {
            let event = if let (Some(payment), AppEvent::NewTransactions { network, .. }) =
                (queued.payment, &queued.event)
            {
                let open = crate::locked::wallet_events_open(&app, network);
                match payment {
                    QueuedPayment::Pending(seq) => {
                        let mut payments = pending.payments();
                        if payments.pending.remove(&seq).is_none() {
                            return;
                        }
                        if open {
                            Some(queued.event)
                        } else {
                            payments.hold(seq, &queued.event);
                            drop(payments);
                            // An unlock's read may already have crossed this batch.
                            crate::locked::wallet_events_open(&app, network).then(|| {
                                AppEvent::HeldTransactionsReady {
                                    network: network.clone(),
                                }
                            })
                        }
                    }
                    QueuedPayment::Held => open.then(|| AppEvent::HeldTransactionsReady {
                        network: network.clone(),
                    }),
                }
            } else {
                crate::locked::event(&app, queued.event)
            };
            if let Some(event) = event {
                deliver(event);
            }
        })?;
        sink.observer = observer;
        sink.defer_payment = Some(Box::new(move |network| {
            !crate::locked::wallet_events_open(&enqueue_app, network)
        }));
        Ok(sink)
    }

    /// The sink over a queue of `capacity` and a forwarder calling `emit`.
    fn with_event_forwarder(
        capacity: usize,
        memory: Arc<EventMemory>,
        mut emit: impl FnMut(QueuedEvent) + Send + 'static,
    ) -> Result<Self, AppError> {
        let (tx, rx) = mpsc::sync_channel::<QueuedEvent>(capacity);
        let overflowed = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&overflowed);
        std::thread::Builder::new()
            .name("dw-app-events".into())
            .spawn(move || {
                loop {
                    match rx.recv_timeout(OVERFLOW_CHECK) {
                        Ok(event) => emit(event),
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                    // A drop can be recorded after the queue drained (the
                    // engine thread paused between `Full` and the store):
                    // the timeout still brings the loop back here.
                    if flag.swap(false, Ordering::AcqRel) {
                        emit(QueuedEvent {
                            event: AppEvent::EventsOverflowed,
                            payment: None,
                        });
                    }
                }
            })
            .map_err(|e| AppError::new(EngineCode::Io, format!("event thread: {e}")))?;
        Ok(TauriSink {
            tx,
            overflowed,
            memory,
            observer: None,
            defer_payment: None,
            sync_log: SyncLog::default(),
        })
    }

    #[cfg(test)]
    fn with_forwarder(
        capacity: usize,
        memory: Arc<EventMemory>,
        mut emit: impl FnMut(AppEvent) + Send + 'static,
    ) -> Result<Self, AppError> {
        Self::with_event_forwarder(capacity, memory, move |queued| emit(queued.event))
    }
}

impl EventSink for TauriSink {
    fn emit(&self, event: EngineEvent) {
        // For the log file: the sync's turns and every notice.
        match &event {
            EngineEvent::Sync { network, snapshot } => {
                self.sync_log.note(network, snapshot);
            }
            EngineEvent::Notice { code, detail, .. } => {
                tracing::info!(code = ?code, detail = %detail, "notice");
            }
            _ => {}
        }
        let event = AppEvent::from(event);
        self.memory.record(&event);
        if let Some(observer) = &self.observer {
            observer(&event);
        }
        let payment = self.defer_payment.as_ref().and_then(|defer| {
            let AppEvent::NewTransactions { network, .. } = &event else {
                return None;
            };
            let held = defer(network);
            self.memory.payments().enqueue(&event, held)
        });
        match self.tx.try_send(QueuedEvent { event, payment }) {
            Ok(()) => {}
            Err(error) => {
                let (queued, full) = match error {
                    TrySendError::Full(queued) => (queued, true),
                    TrySendError::Disconnected(queued) => (queued, false),
                };
                if let Some(QueuedPayment::Pending(seq)) = queued.payment {
                    self.memory.payments().pending.remove(&seq);
                }
                if full {
                    self.overflowed.store(true, Ordering::Release);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use dw_engine::WalletId;
    use dw_engine::platform::{
        DispatchResolution, DispatchResolved, FlowKind, LeaseStateView, LeaseView, LockPhase,
        LockReport,
    };
    use tauri::Listener;

    use super::*;

    fn json(e: EngineEvent) -> serde_json::Value {
        serde_json::to_value(AppEvent::from(e)).unwrap()
    }

    /// A sync with 103 blocks, its filters at `filters`.
    fn snapshot(caught_up: bool, peers: u32, filters: u32) -> SyncSnapshot {
        SyncSnapshot {
            running: true,
            checking: None,
            phases: vec![
                SyncPhaseProgress {
                    phase: SyncPhase::Headers,
                    current_height: Some(101),
                    target_height: Some(101),
                    done: true,
                },
                SyncPhaseProgress {
                    phase: SyncPhase::Filters,
                    current_height: Some(filters),
                    target_height: Some(103),
                    done: false,
                },
                SyncPhaseProgress {
                    phase: SyncPhase::Masternodes,
                    current_height: None,
                    target_height: None,
                    done: false,
                },
            ],
            scan: None,
            active_phase: (!caught_up).then_some(SyncPhase::Filters),
            tip_height: Some(101),
            tip_time: None,
            chainlock_height: None,
            connected_peers: peers,
            peer_arrivals: peers.into(),
            caught_up,
            seconds_since_progress: None,
            stuck: false,
        }
    }

    /// The log gets a sync line when the wallet starts or stops being
    /// caught up, changes phase or loses its peers, and none for a height.
    #[test]
    fn held_payments_are_bounded_and_cleared_with_their_wallet_or_session() {
        let memory = EventMemory::default();
        let batch = |network: &str, wallet_id: &str, count: usize| AppEvent::NewTransactions {
            network: network.into(),
            wallet_id: wallet_id.into(),
            txids: (0..count).map(|i| i.to_string()).collect(),
            live: vec![true; count],
            count: count as u32,
            catch_up: false,
        };
        memory
            .payments()
            .enqueue(&batch("testnet", "first", 75), true);
        let held = memory.take_held_transactions("testnet");
        assert_eq!(held.len(), HELD_PER_WALLET);
        assert_eq!(held[0].txid, "25");

        memory
            .payments()
            .enqueue(&batch("testnet", "first", 50), true);
        memory
            .payments()
            .enqueue(&batch("testnet", "second", 50), true);
        memory
            .payments()
            .enqueue(&batch("mainnet", "first", 1), true);
        assert_eq!(
            memory.take_held_transactions("testnet").len(),
            HELD_TRANSACTIONS - 1
        );
        assert_eq!(memory.take_held_transactions("mainnet").len(), 1);

        let QueuedPayment::Pending(seq) = memory
            .payments()
            .enqueue(&batch("testnet", "first", 1), false)
            .unwrap()
        else {
            panic!("expected a queued payment");
        };
        memory
            .payments()
            .enqueue(&batch("mainnet", "first", 1), true);
        memory
            .payments()
            .enqueue(&batch("testnet", "second", 1), true);
        memory.record(&AppEvent::WalletRemoved {
            network: "testnet".into(),
            wallet_id: "first".into(),
        });
        assert!(memory.payments().pending.remove(&seq).is_none());
        assert_eq!(
            memory.take_held_transactions("testnet")[0].wallet_id,
            "second"
        );
        memory.record(&AppEvent::SessionClosed {
            network: "mainnet".into(),
        });
        assert!(memory.take_held_transactions("mainnet").is_empty());
    }

    #[test]
    fn the_sync_log_notes_turns_not_heights() {
        let log = SyncLog::default();
        let testnet = DashNetwork::Testnet;
        let now = Instant::now();
        assert!(log.note(&testnet, &snapshot(true, 8, 103)));
        assert!(!log.note(&testnet, &snapshot(true, 7, 103)), "peers remain");
        assert!(log.note(&testnet, &snapshot(false, 8, 50)), "not caught up");
        assert!(!log.note(&testnet, &snapshot(false, 8, 51)), "a height");
        assert!(log.note(&testnet, &snapshot(false, 0, 51)), "no peers");
        assert!(!log.note_at(&testnet, &snapshot(true, 8, 103), now));
        let now = now + SHORT_QUIET;
        assert!(
            log.note_at(&testnet, &snapshot(true, 8, 103), now),
            "caught up again, a minute ago"
        );
        assert!(
            log.note(&DashNetwork::Mainnet, &snapshot(true, 8, 103)),
            "each network has its own line"
        );
        assert!(!log.note_at(&testnet, &snapshot(true, 8, 103), now));
        assert!(
            log.note_at(&testnet, &snapshot(true, 8, 103), now + SYNC_LOG_EVERY),
            "an unchanged sync is logged again each hour, with its tip"
        );
        assert_eq!(
            sync_phases(&snapshot(false, 8, 101)),
            "Headers 101/101 done, Filters 101/103, Masternodes -/-"
        );
    }

    /// The snapshots of one new block, without a payment and with one, whose
    /// block is fetched and read before the wallet is caught up again: no line.
    /// A stall there has one.
    #[test]
    fn a_new_block_leaves_no_sync_line_whatever_is_in_it() {
        use crate::log_line::tests::{Block, a_block};
        let testnet = DashNetwork::Testnet;
        let log = SyncLog::default();
        assert!(log.note(&testnet, &snapshot(true, 8, 103)));
        // Within all that is logged of a block.
        let block = |of| {
            a_block(of, |of| {
                for one in taking_in(102, of != Block::Without) {
                    assert!(!log.note(&testnet, &one), "{one:?}");
                }
            })
        };
        assert_eq!(block(Block::Received), block(Block::Without));
        assert_eq!(block(Block::Sent), block(Block::Without));
        let now = Instant::now() + SHORT_QUIET;
        assert!(log.note_at(&testnet, &fetching(45), now), "a stall");
        assert!(!log.note_at(&testnet, &snapshot(true, 8, 103), now));
        let now = now + SHORT_QUIET;
        assert!(
            log.note_at(&testnet, &snapshot(true, 8, 103), now),
            "its end"
        );
    }

    /// A block's snapshot while a payment's block is fetched.
    fn fetching(secs: u64) -> SyncSnapshot {
        SyncSnapshot {
            active_phase: None,
            seconds_since_progress: Some(secs),
            ..snapshot(false, 8, 103)
        }
    }

    /// The snapshots of a sync that starts with its filters at `filters`.
    fn taking_in(filters: u32, with_a_payment: bool) -> Vec<SyncSnapshot> {
        let mut all = vec![snapshot(false, 8, filters)];
        if with_a_payment {
            all.extend([fetching(0), fetching(2)]);
        }
        all.push(snapshot(true, 8, 103));
        all
    }

    /// What the log says of a sync with a few blocks to catch up with, does not
    /// say how long they took: at a start, a slow one, and after its peers were
    /// gone. `slow`: the seconds until the filters are done.
    #[test]
    fn a_short_sync_does_not_say_how_long_it_took() {
        let testnet = DashNetwork::Testnet;
        let lines = |offline: bool, slow: u64, with_a_payment: bool| {
            let log = SyncLog::default();
            let now = Instant::now();
            let mut lines = Vec::new();
            let mut note = |sec: u64, one: &SyncSnapshot| {
                if log.note_at(&testnet, one, now + Duration::from_secs(sec)) {
                    lines.push((sec, one.caught_up, one.connected_peers > 0));
                }
            };
            let mut sec = 0;
            if offline {
                note(sec, &snapshot(true, 8, 103));
                note(sec + 5, &snapshot(true, 0, 103));
                sec += 900;
            }
            note(sec, &snapshot(false, 8, 60));
            sec += slow;
            let mut took = 0;
            if with_a_payment {
                note(sec, &fetching(0));
                note(sec + 2, &fetching(2));
                took = 3;
            }
            note(
                sec + took,
                &SyncSnapshot {
                    active_phase: Some(SyncPhase::Masternodes),
                    ..snapshot(false, 8, 103)
                },
            );
            note(sec + took + 1, &snapshot(true, 8, 103));
            // The next block, and its own snapshots.
            for (n, one) in taking_in(102, with_a_payment).iter().enumerate() {
                note(sec + 150 + n as u64, one);
            }
            lines
        };
        for (offline, slow) in [(false, 1), (false, 90), (true, 1), (true, 90)] {
            let without = lines(offline, slow, false);
            assert_eq!(lines(offline, slow, true), without, "{offline} {slow}");
            // Its start, and its end with the next block.
            let ends: Vec<_> = without.iter().rev().take(2).map(|l| l.0).collect();
            let start = if offline { 900 } else { 0 };
            assert_eq!(ends, [start + slow + 150, start]);
        }
    }

    /// A first scan says its phases and its end at once.
    #[test]
    fn a_long_sync_says_its_phases_and_its_end() {
        let testnet = DashNetwork::Testnet;
        let log = SyncLog::default();
        let long = |caught_up, phase| {
            let mut one = snapshot(caught_up, 8, 103);
            one.phases[1].target_height = Some(if caught_up { 103 } else { 103 + SHORT });
            SyncSnapshot {
                active_phase: phase,
                ..one
            }
        };
        assert!(log.note(&testnet, &long(false, Some(SyncPhase::Filters))));
        assert!(log.note(&testnet, &long(false, Some(SyncPhase::Masternodes))));
        assert!(log.note(&testnet, &long(true, None)));
    }

    /// The field report "stuck for 34 minutes": a scan that stands still is
    /// logged every ten minutes, with where it is.
    #[test]
    fn a_scan_that_stands_still_shows_in_the_log() {
        let log = SyncLog::default();
        let now = Instant::now();
        let at = |minute: u64| now + Duration::from_secs(60 * minute);
        let lines = (0..=34)
            .filter(|m| log.note_at(&DashNetwork::Mainnet, &snapshot(false, 8, 50), at(*m)));
        assert_eq!(lines.collect::<Vec<_>>(), [0, 10, 20, 30]);
    }

    #[test]
    fn payloads_are_typed_and_camel_case() {
        let wallet_id = WalletId([7; 32]);
        assert_eq!(
            json(EngineEvent::Platform {
                network: DashNetwork::Testnet,
                wallet_id,
                change: PlatformChange::Contacts {
                    identity: "Bob".into()
                },
            }),
            serde_json::json!({
                "kind": "platform",
                "network": "testnet",
                "walletId": wallet_id.to_string(),
                "change": { "domain": "contacts", "identity": "Bob" }
            })
        );
        let news = |id| dw_engine::platform::DashPayEvent {
            id,
            kind: dw_engine::platform::EventKind::RequestReceived,
            contact: Some("Bob".into()),
            reference: Some("1700000000000".into()),
            at: 5,
            read_at: None,
        };
        let sent = json(EngineEvent::DashPayNews {
            network: DashNetwork::Testnet,
            wallet_id,
            identity: "Me".into(),
            events: (1..=MAX_NEWS as u64 + 2).map(news).collect(),
            more: 3,
        });
        assert_eq!(sent["kind"], "dashPayNews");
        assert_eq!(sent["identity"], "Me");
        assert_eq!(sent["more"], 5, "the cut events are counted");
        assert_eq!(sent["events"].as_array().unwrap().len(), MAX_NEWS);
        assert_eq!(
            sent["events"][0],
            serde_json::json!({
                "id": 1, "kind": "requestReceived", "contact": "Bob",
                "reference": "1700000000000", "at": 5, "readAt": null
            })
        );
        assert_eq!(
            json(EngineEvent::Platform {
                network: DashNetwork::Testnet,
                wallet_id,
                change: PlatformChange::Events {
                    identity: "Me".into()
                },
            })["change"],
            serde_json::json!({ "domain": "events", "identity": "Me" })
        );
        assert_eq!(
            json(EngineEvent::Notice {
                network: None,
                code: NoticeCode::DispatchJournalUnavailable,
                detail: "newer schema".into(),
            })["code"],
            "dispatchJournalUnavailable"
        );
        let lease = json(EngineEvent::LeaseChanged {
            network: DashNetwork::Regtest,
            lease: LeaseView {
                id: "0badcafe".into(),
                wallet_id: wallet_id.to_string(),
                flow: FlowKind::AcceptAndPay,
                state: LeaseStateView::Revoked {
                    cause: dw_engine::platform::RevokeCause::Lock,
                },
                own_key: true,
                key_expires_in_secs: Some(30),
                funds_committed: false,
                budgets: vec![dw_engine::platform::BudgetView {
                    purpose: dw_engine::platform::BudgetPurpose::Credits,
                    ceiling: 10_000_000_000_000_000,
                    spent: 0,
                }],
                in_flight: 0,
                call_running: false,
            },
        });
        assert_eq!(lease["lease"]["flow"], "acceptAndPay");
        assert_eq!(
            lease["lease"]["state"],
            serde_json::json!({"kind": "revoked", "cause": "lock"})
        );
        assert_eq!(lease["lease"]["budgets"][0]["ceiling"], "10000000000000000");
        let done = json(EngineEvent::LockProgress {
            network: DashNetwork::Regtest,
            phase: LockPhase::Done(LockReport {
                status: dw_vault::VaultStatus {
                    state: dw_vault::LockState::Locked,
                    encrypted: true,
                    quick_unlock_enrolled: false,
                    legacy_quick_unlock: false,
                    device_unlocked: false,
                    failed_attempts: 0,
                    retry_after_secs: None,
                    wallets_with_secrets: vec![],
                    unsealed_links: false,
                    mixing_continues: false,
                    os_key_retirement_pending: false,
                    replaced_vault_copies: 0,
                    backup_key: false,
                },
                flows: vec![],
            }),
        });
        assert_eq!(done["progress"]["kind"], "done");
        assert_eq!(done["progress"]["report"]["status"]["state"], "locked");
        assert_eq!(
            json(EngineEvent::MoveProgress {
                network: DashNetwork::Regtest,
                wallet_id,
                progress_id: 42,
                stage: dw_engine::MoveStage::ShieldedProof,
                status: dw_engine::MoveProgressStatus::Failed {
                    code: "platform.unavailable".into(),
                },
                can_cancel: false,
            }),
            serde_json::json!({
                "kind": "moveProgress", "network": "regtest", "walletId": wallet_id.to_string(),
                "progressId": 42, "stage": "shieldedProof",
                "status": { "kind": "failed", "code": "platform.unavailable" },
                "canCancel": false
            })
        );
        assert_eq!(
            json(EngineEvent::AppConnectProgress {
                network: DashNetwork::Testnet,
                wallet_id,
                request: "5e2d".repeat(10),
                step: dw_engine::ConnectStep::Confirm,
                status: dw_engine::ConnectStepStatus::Active,
            }),
            serde_json::json!({
                "kind": "appConnectProgress", "network": "testnet", "walletId": wallet_id.to_string(),
                "request": "5e2d".repeat(10), "step": "confirm", "status": "active"
            })
        );
        let settled = json(EngineEvent::DispatchResolved {
            network: DashNetwork::Mainnet,
            resolved: DispatchResolved {
                wallet_id: wallet_id.to_string(),
                artifact: "registration/d1/funding".into(),
                resolution: DispatchResolution::NotSent,
            },
        });
        assert_eq!(settled["settled"]["resolution"], "notSent");
    }

    /// Every event at its largest (Sol r3 F3a): each list longer than its
    /// cap, each number at its maximum, the network a devnet with the
    /// longest name `DashNetwork::validate` allows, and each text the engine
    /// controls built twice: encoding to exactly its cap (so it is kept
    /// whole: the true worst case) and far over it, in control characters
    /// (six bytes each in JSON; so a text left uncut shows).
    #[test]
    fn every_event_fits_its_byte_bound() {
        use dw_engine::platform::{
            BudgetPurpose, BudgetView, FlowOutcome, FlowReport, RevokeCause,
        };
        use dw_engine::{SyncPhase, SyncPhaseProgress, SyncSnapshot, WalletBalances};
        let worst = |text: &dyn Fn(usize) -> String| -> Vec<AppEvent> {
            let network = || DashNetwork::Devnet {
                name: "a".repeat(64),
            };
            let wallet_id = WalletId([0xff; 32]);
            let txids = (0..2 * MAX_TXIDS)
                .map(|i| dashcore::Txid::from_byte_array([i as u8; 32]))
                .collect::<Vec<_>>();
            let lease = |budgets: usize| LeaseView {
                id: text(MAX_ID_BYTES),
                wallet_id: text(MAX_ID_BYTES),
                flow: FlowKind::EnableDashPayKeys,
                state: LeaseStateView::Revoked {
                    cause: RevokeCause::PassphraseChange,
                },
                own_key: true,
                key_expires_in_secs: Some(u64::MAX),
                funds_committed: true,
                budgets: (0..budgets)
                    .map(|_| BudgetView {
                        purpose: BudgetPurpose::Funding,
                        ceiling: u64::MAX,
                        spent: u64::MAX,
                    })
                    .collect(),
                in_flight: u32::MAX,
                call_running: true,
            };
            // Lists over their caps (16 flows of 8 artifacts, 16 wallets), with
            // texts long enough that every kept one is cut.
            let report = LockReport {
                status: dw_vault::VaultStatus {
                    state: dw_vault::LockState::UnlockedMixingOnly,
                    encrypted: true,
                    quick_unlock_enrolled: true,
                    legacy_quick_unlock: false,
                    device_unlocked: false,
                    failed_attempts: u32::MAX,
                    retry_after_secs: Some(u64::MAX),
                    wallets_with_secrets: (0..40).map(|i| [i; 32]).collect(),
                    unsealed_links: false,
                    mixing_continues: false,
                    os_key_retirement_pending: false,
                    replaced_vault_copies: 0,
                    backup_key: false,
                },
                flows: (0..20)
                    .map(|_| FlowReport {
                        lease: text(MAX_ID_BYTES),
                        wallet_id: text(MAX_ID_BYTES),
                        flow: FlowKind::EnableDashPayKeys,
                        outcome: FlowOutcome::WillBeSent,
                        artifacts: (0..20)
                            .map(|_| (text(MAX_ID_BYTES), FlowOutcome::WillBeSent))
                            .collect(),
                    })
                    .collect(),
            };
            let phase = SyncPhaseProgress {
                phase: SyncPhase::FilterHeaders,
                current_height: Some(u32::MAX),
                target_height: Some(u32::MAX),
                done: true,
            };
            let mut events: Vec<AppEvent> = [
                EngineEvent::SessionOpened { network: network() },
                EngineEvent::SessionClosed { network: network() },
                EngineEvent::WalletCreated {
                    network: network(),
                    wallet_id,
                },
                EngineEvent::WalletRemoved {
                    network: network(),
                    wallet_id,
                },
                EngineEvent::SpvStateChanged {
                    network: network(),
                    running: true,
                },
                EngineEvent::Sync {
                    network: network(),
                    snapshot: SyncSnapshot {
                        running: true,
                        checking: None,
                        phases: vec![phase; 40],
                        scan: None,
                        active_phase: Some(SyncPhase::FilterHeaders),
                        tip_height: Some(u32::MAX),
                        tip_time: Some(u64::MAX),
                        chainlock_height: Some(u32::MAX),
                        connected_peers: u32::MAX,
                        peer_arrivals: u64::MAX,
                        caught_up: true,
                        seconds_since_progress: Some(u64::MAX),
                        stuck: true,
                    },
                },
                EngineEvent::Balances {
                    network: network(),
                    wallet_id,
                    balances: Some(WalletBalances {
                        confirmed: u64::MAX,
                        unconfirmed: u64::MAX,
                        restore_held: u64::MAX,
                        immature: u64::MAX,
                        locked: u64::MAX,
                        total: u64::MAX,
                        coinjoin: u64::MAX,
                        withheld: u64::MAX,
                        catching_up: true,
                        held_unfinished: u64::MAX,
                        held_unvalued: u32::MAX,
                        held_awaiting: true,
                    }),
                },
                EngineEvent::HistoryChanged {
                    network: network(),
                    wallet_id,
                    txids: txids[..MAX_TXIDS].to_vec(),
                },
                EngineEvent::Notice {
                    network: Some(network()),
                    code: NoticeCode::PlatformContextUnavailable,
                    detail: text(MAX_DETAIL_BYTES),
                },
                EngineEvent::VaultLockState {
                    network: network(),
                    state: dw_vault::LockState::UnlockedMixingOnly,
                },
                EngineEvent::NewTransactions {
                    network: network(),
                    wallet_id,
                    live: txids.clone(),
                    txids: txids.clone(),
                    catch_up: true,
                },
                EngineEvent::WalletLoadChanged {
                    network: network(),
                    wallet_id,
                    loaded: true,
                },
                EngineEvent::CoinJoin {
                    network: network(),
                    wallet_id,
                },
                EngineEvent::Platform {
                    network: network(),
                    wallet_id,
                    change: PlatformChange::Contacts {
                        identity: text(MAX_ID_BYTES),
                    },
                },
                EngineEvent::Platform {
                    network: network(),
                    wallet_id,
                    change: PlatformChange::Registration {
                        draft: Some(text(MAX_ID_BYTES)),
                    },
                },
                EngineEvent::Platform {
                    network: network(),
                    wallet_id,
                    change: PlatformChange::Payments {
                        identity: text(MAX_ID_BYTES),
                    },
                },
                EngineEvent::LeaseChanged {
                    network: network(),
                    lease: lease(40),
                },
                EngineEvent::LockProgress {
                    network: network(),
                    phase: LockPhase::Draining {
                        in_flight: u32::MAX,
                        deadline_in_ms: u64::MAX,
                    },
                },
                EngineEvent::LockProgress {
                    network: network(),
                    phase: LockPhase::Done(report),
                },
                EngineEvent::DispatchResolved {
                    network: network(),
                    resolved: DispatchResolved {
                        wallet_id: text(MAX_ID_BYTES),
                        artifact: text(MAX_ID_BYTES),
                        resolution: DispatchResolution::NotSent,
                    },
                },
                EngineEvent::Platform {
                    network: network(),
                    wallet_id,
                    change: PlatformChange::Events {
                        identity: text(MAX_ID_BYTES),
                    },
                },
                EngineEvent::Masternodes { network: network() },
                EngineEvent::Governance { network: network() },
                EngineEvent::Rates,
                EngineEvent::Backups { network: network() },
                EngineEvent::MoveProgress {
                    network: network(),
                    wallet_id,
                    progress_id: u32::MAX,
                    stage: dw_engine::MoveStage::PlatformSubmission,
                    status: dw_engine::MoveProgressStatus::Failed {
                        code: text(MAX_ID_BYTES),
                    },
                    can_cancel: false,
                },
                EngineEvent::AppConnectProgress {
                    network: network(),
                    wallet_id,
                    request: text(MAX_ID_BYTES),
                    step: dw_engine::ConnectStep::Confirm,
                    status: dw_engine::ConnectStepStatus::Active,
                },
                // More than the engine sends: the bridge cuts too.
                EngineEvent::DashPayNews {
                    network: network(),
                    wallet_id,
                    identity: text(MAX_ID_BYTES),
                    events: (0..2 * MAX_NEWS as u64)
                        .map(|id| dw_engine::platform::DashPayEvent {
                            id: u64::MAX - id,
                            kind: dw_engine::platform::EventKind::ContactEstablished,
                            contact: Some(text(MAX_ID_BYTES)),
                            reference: Some(text(MAX_ID_BYTES)),
                            at: u64::MAX,
                            read_at: Some(u64::MAX),
                        })
                        .collect(),
                    more: u32::MAX,
                },
            ]
            .into_iter()
            .map(AppEvent::from)
            .collect();
            events.push(AppEvent::EventsOverflowed);
            events.push(AppEvent::ReceiveAddressChanged {
                network: network().dir_name(),
            });
            events.push(AppEvent::LockReconcileChanged {
                network: network().dir_name(),
            });
            events.push(AppEvent::HeldTransactionsReady {
                network: network().dir_name(),
            });
            events.push(AppEvent::WalletsChanged {
                network: network().dir_name(),
            });
            events
        };
        let at_caps = |cap: usize| "\u{1}".repeat(cap / 6) + &"x".repeat(cap % 6);
        let over_caps = |_: usize| "\u{1}".repeat(1 << 16);
        for (whole, events) in [(true, worst(&at_caps)), (false, worst(&over_caps))] {
            // Every variant is here: adding one breaks this match.
            let variant = |e: &AppEvent| match e {
                AppEvent::SessionOpened { .. } => 0,
                AppEvent::SessionClosed { .. } => 1,
                AppEvent::WalletCreated { .. } => 2,
                AppEvent::WalletRemoved { .. } => 3,
                AppEvent::SpvStateChanged { .. } => 4,
                AppEvent::Sync { .. } => 5,
                AppEvent::Balances { .. } => 6,
                AppEvent::HistoryChanged { .. } => 7,
                AppEvent::Notice { .. } => 8,
                AppEvent::EventsOverflowed => 9,
                AppEvent::VaultLockState { .. } => 10,
                AppEvent::NewTransactions { .. } => 11,
                AppEvent::WalletLoadChanged { .. } => 12,
                AppEvent::CoinJoin { .. } => 13,
                AppEvent::Platform { .. } => 14,
                AppEvent::LeaseChanged { .. } => 15,
                AppEvent::LockProgress { .. } => 16,
                AppEvent::DispatchResolved { .. } => 17,
                AppEvent::DashPayNews { .. } => 18,
                AppEvent::Masternodes { .. } => 19,
                AppEvent::Governance { .. } => 20,
                AppEvent::Rates => 21,
                AppEvent::Backups { .. } => 22,
                AppEvent::MoveProgress { .. } => 23,
                AppEvent::AppConnectProgress { .. } => 24,
                AppEvent::ReceiveAddressChanged { .. } => 25,
                AppEvent::LockReconcileChanged { .. } => 26,
                AppEvent::HeldTransactionsReady { .. } => 27,
                AppEvent::WalletsChanged { .. } => 28,
            };
            let seen: std::collections::BTreeSet<_> = events.iter().map(variant).collect();
            assert_eq!(seen, (0..29).collect());

            let mut largest = (0, None);
            for event in &events {
                let bytes = serde_json::to_vec(event).unwrap().len();
                assert!(bytes <= MAX_EVENT_BYTES, "{bytes} bytes: {event:?}");
                if bytes > largest.0 {
                    largest = (bytes, Some(variant(event)));
                }
            }
            // The full lock report is the largest; whole, it is near the bound
            // (about 28.9 KB): the caps, not slack, keep it under.
            assert_eq!(largest.1, Some(16));
            if whole {
                assert!(largest.0 > 28_000, "{} bytes", largest.0);
            }

            let done = events
                .iter()
                .find_map(|e| match e {
                    AppEvent::LockProgress {
                        progress: LockProgress::Done { report },
                        ..
                    } => Some(report),
                    _ => None,
                })
                .unwrap();
            assert_eq!(done.status.wallets_with_secrets.len(), 16);
            assert_eq!(done.wallets_with_secrets_omitted, 40 - 16);
            assert_eq!(done.flows_omitted, 20 - 16);
            let lease = events
                .iter()
                .find_map(|e| match e {
                    AppEvent::LeaseChanged { lease, .. } => Some(lease),
                    _ => None,
                })
                .unwrap();
            assert_eq!(lease.budgets.len(), crate::dto::platform::MAX_LEASE_BUDGETS);
            let sync = events
                .iter()
                .find_map(|e| match e {
                    AppEvent::Sync { status, .. } => Some(status),
                    _ => None,
                })
                .unwrap();
            assert_eq!(sync.phases.len(), 4);
        }
    }

    /// Sol r3 (optional): past the cap a report keeps the outcomes nobody
    /// knows (`maybeSent`) and those still going out before known `sent`
    /// ones.
    #[test]
    fn a_cut_report_keeps_unresolved_outcomes_first() {
        use crate::dto::platform::{FlowOutcomeName, MAX_LOCK_FLOWS};
        use dw_engine::platform::{FlowOutcome, FlowReport};
        let mut outcomes = vec![FlowOutcome::Sent; 20];
        outcomes.extend([
            FlowOutcome::Cancelled,
            FlowOutcome::WillBeSent,
            FlowOutcome::MaybeSent,
        ]);
        let report = LockOutcome::from(LockReport {
            status: dw_vault::VaultStatus {
                state: dw_vault::LockState::Locked,
                encrypted: true,
                quick_unlock_enrolled: false,
                legacy_quick_unlock: false,
                device_unlocked: false,
                failed_attempts: 0,
                retry_after_secs: None,
                wallets_with_secrets: vec![],
                unsealed_links: false,
                mixing_continues: false,
                os_key_retirement_pending: false,
                replaced_vault_copies: 0,
                backup_key: false,
            },
            flows: outcomes
                .iter()
                .map(|o| FlowReport {
                    lease: "l".into(),
                    wallet_id: "w".into(),
                    flow: FlowKind::TopUp,
                    outcome: *o,
                    artifacts: vec![("a".into(), FlowOutcome::Sent), ("b".into(), *o)],
                })
                .collect(),
        });
        let kept: Vec<_> = report.flows.iter().map(|f| f.outcome).collect();
        assert_eq!(
            kept[..2],
            [FlowOutcomeName::MaybeSent, FlowOutcomeName::WillBeSent]
        );
        assert!(kept[2..].iter().all(|o| *o == FlowOutcomeName::Sent));
        assert_eq!(kept.len(), MAX_LOCK_FLOWS);
        assert_eq!(report.flows_omitted, 23 - MAX_LOCK_FLOWS as u32);
        assert_eq!(
            report.flows[0].artifacts[0].outcome,
            FlowOutcomeName::MaybeSent
        );
    }

    #[test]
    fn large_txid_batches_are_bounded() {
        let wallet_id = WalletId([1; 32]);
        let txids = |n: usize| -> Vec<dashcore::Txid> {
            (0..n)
                .map(|i| {
                    let mut b = [0u8; 32];
                    b[..8].copy_from_slice(&(i as u64).to_le_bytes());
                    dashcore::Txid::from_byte_array(b)
                })
                .collect()
        };
        let history = |n| {
            json(EngineEvent::HistoryChanged {
                network: DashNetwork::Regtest,
                wallet_id,
                txids: txids(n),
            })
        };
        assert_eq!(
            history(MAX_TXIDS)["txids"].as_array().unwrap().len(),
            MAX_TXIDS
        );
        assert_eq!(history(MAX_TXIDS + 1)["txids"], serde_json::json!([]));
        let all = txids(1000);
        let new = json(EngineEvent::NewTransactions {
            network: DashNetwork::Regtest,
            wallet_id,
            live: vec![all[MAX_TXIDS + 1], all[1]],
            txids: all,
            catch_up: true,
        });
        assert_eq!(new["count"], 1000);
        assert_eq!(new["txids"].as_array().unwrap().len(), MAX_TXIDS);
        let live = new["live"].as_array().unwrap();
        assert_eq!(live.len(), MAX_TXIDS);
        let flagged: Vec<usize> = (0..MAX_TXIDS)
            .filter(|&i| live[i].as_bool() == Some(true))
            .collect();
        assert_eq!(flagged, [1], "one flag per forwarded txid, in its place");
    }

    #[test]
    fn forwards_in_order_without_blocking_the_engine() {
        let app = tauri::test::mock_app();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink_seen = Arc::clone(&seen);
        app.listen(EVENT, move |e| {
            let v: serde_json::Value = serde_json::from_str(e.payload()).unwrap();
            sink_seen.lock().unwrap().push(v["running"].clone());
        });
        let sink = TauriSink::new(app.handle().clone(), Arc::default()).unwrap();
        for i in 0..200 {
            sink.emit(EngineEvent::SpvStateChanged {
                network: DashNetwork::Regtest,
                running: i % 2 == 0,
            });
        }
        let deadline = Instant::now() + Duration::from_secs(20);
        while seen.lock().unwrap().len() < 200 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 200);
        for (i, running) in seen.iter().enumerate() {
            assert_eq!(
                *running,
                serde_json::Value::Bool(i % 2 == 0),
                "event {i} out of order"
            );
        }
    }

    /// A sink over a queue of `cap` whose forwarder stalls in its first
    /// event until `release` is sent; `stalled` fires once it does.
    struct Stalled {
        sink: TauriSink,
        memory: Arc<EventMemory>,
        seen: Arc<Mutex<Vec<AppEvent>>>,
        stalled: std::sync::mpsc::Receiver<()>,
        release: std::sync::mpsc::Sender<()>,
    }

    impl Stalled {
        fn new(cap: usize) -> Self {
            let seen = Arc::new(Mutex::new(Vec::new()));
            let (release, gate) = std::sync::mpsc::channel::<()>();
            let (stalled_tx, stalled) = std::sync::mpsc::channel::<()>();
            let record = Arc::clone(&seen);
            let memory = Arc::new(EventMemory::default());
            let sink = TauriSink::with_forwarder(cap, Arc::clone(&memory), move |e| {
                if record.lock().unwrap().is_empty() {
                    stalled_tx.send(()).unwrap();
                    gate.recv().unwrap();
                }
                record.lock().unwrap().push(e);
            })
            .unwrap();
            Stalled {
                sink,
                memory,
                seen,
                stalled,
                release,
            }
        }

        /// Lets the forwarder go and returns the `n` events it sends.
        fn drain(&self, n: usize) -> Vec<AppEvent> {
            self.release.send(()).unwrap();
            let deadline = Instant::now() + Duration::from_secs(20);
            while self.seen.lock().unwrap().len() < n {
                assert!(Instant::now() < deadline, "the forwarder did not drain");
                std::thread::sleep(Duration::from_millis(5));
            }
            std::thread::sleep(Duration::from_millis(100));
            let seen = self.seen.lock().unwrap().clone();
            assert_eq!(seen.len(), n, "{seen:?}");
            seen
        }
    }

    fn spv(running: bool) -> EngineEvent {
        EngineEvent::SpvStateChanged {
            network: DashNetwork::Regtest,
            running,
        }
    }

    /// Sol r1 F3: a stalled webview fills the bounded queue; the engine
    /// keeps going, later events are dropped, and the renderer gets exactly
    /// one `eventsOverflowed`. Notices survive in the memory; queued events
    /// are DTOs, their txids already cut.
    #[test]
    fn a_stalled_forwarder_overflows_once_and_stays_bounded() {
        const CAP: usize = 8;
        let st = Stalled::new(CAP);
        let started = Instant::now();
        st.sink.emit(spv(true));
        st.stalled.recv().unwrap();
        while st
            .sink
            .tx
            .try_send(QueuedEvent {
                event: AppEvent::from(spv(true)),
                payment: None,
            })
            .is_ok()
        {}
        // The queue is full: CAP events wait, the first is in flight. Every
        // further emit returns at once and is dropped, notices included.
        for i in 0..10_000 {
            st.sink.emit(EngineEvent::Notice {
                network: None,
                code: NoticeCode::BackupFailed,
                detail: format!("n{i}"),
            });
        }
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "the engine waited"
        );
        // Bounded: the in-flight event, the one signal, then the CAP queued
        // events; none of the 10 000 notices got through.
        let seen = st.drain(CAP + 2);
        assert_eq!(seen[1], AppEvent::EventsOverflowed);
        let spv_events = seen.iter().filter(|e| **e == AppEvent::from(spv(true)));
        assert_eq!(spv_events.count(), CAP + 1, "{seen:?}");
        // The notices are readable in the memory, the last NOTICES of them.
        let recent = st.memory.recent_notices();
        assert_eq!(recent.len(), NOTICES);
        assert_eq!(recent.last().unwrap().detail, "n9999");
        assert_eq!(recent.last().unwrap().seq, 10_000);
    }

    /// Sol r2 F3a and F3b: oversized notices and lock reports behind a
    /// stalled forwarder are queued and kept cut to their bounds, so the
    /// bytes held stay bounded whatever the engine sends; and the `done`
    /// an overflow dropped is still read from the memory, every flow's
    /// outcome with it.
    #[test]
    fn oversized_payloads_stay_bounded_and_a_dropped_lock_report_is_kept() {
        use crate::dto::platform::{
            FlowOutcomeName, MAX_FLOW_ARTIFACTS, MAX_ID_BYTES, MAX_LOCK_FLOWS,
        };
        use dw_engine::platform::{FlowOutcome, FlowReport};
        const CAP: usize = 8;
        let big = |n: usize| "x".repeat(n);
        let notice = || EngineEvent::Notice {
            network: Some(DashNetwork::Regtest),
            code: NoticeCode::BackupFailed,
            detail: big(1 << 20),
        };
        let done = |outcomes: &[FlowOutcome], artifacts: usize| EngineEvent::LockProgress {
            network: DashNetwork::Regtest,
            phase: LockPhase::Done(LockReport {
                status: dw_vault::VaultStatus {
                    state: dw_vault::LockState::Locked,
                    encrypted: true,
                    quick_unlock_enrolled: false,
                    legacy_quick_unlock: false,
                    device_unlocked: false,
                    failed_attempts: 0,
                    retry_after_secs: None,
                    wallets_with_secrets: vec![],
                    unsealed_links: false,
                    mixing_continues: false,
                    os_key_retirement_pending: false,
                    replaced_vault_copies: 0,
                    backup_key: false,
                },
                flows: outcomes
                    .iter()
                    .map(|o| FlowReport {
                        lease: big(300),
                        wallet_id: big(300),
                        flow: FlowKind::ContactRequest,
                        outcome: *o,
                        artifacts: (0..artifacts)
                            .map(|a| {
                                let o = if a == artifacts - 1 {
                                    *o
                                } else {
                                    FlowOutcome::Cancelled
                                };
                                (big(300), o)
                            })
                            .collect(),
                    })
                    .collect(),
            }),
        };
        let st = Stalled::new(CAP);
        st.sink.emit(spv(true));
        st.stalled.recv().unwrap();
        // CAP oversized events fill the queue.
        let mut flows = vec![FlowOutcome::Cancelled; 20];
        flows[19] = FlowOutcome::MaybeSent;
        for i in 0..CAP {
            if i % 2 == 0 {
                st.sink.emit(notice());
            } else {
                st.sink.emit(done(&flows, 20));
            }
        }
        // The queue is full: this lock's `done` is dropped.
        let dropped = [
            FlowOutcome::Cancelled,
            FlowOutcome::MaybeSent,
            FlowOutcome::WillBeSent,
        ];
        st.sink.emit(done(&dropped, 2));

        let seen = st.drain(CAP + 2);
        assert_eq!(seen[1], AppEvent::EventsOverflowed);
        let mut held = 0;
        for event in &seen {
            let bytes = serde_json::to_vec(event).unwrap().len();
            assert!(bytes <= MAX_EVENT_BYTES, "{bytes} bytes");
            held += bytes;
        }
        assert!(held <= (CAP + 2) * MAX_EVENT_BYTES);
        let cut = seen
            .iter()
            .find_map(|e| match e {
                AppEvent::LockProgress {
                    progress: LockProgress::Done { report },
                    ..
                } => Some(report),
                _ => None,
            })
            .expect("a queued lock report");
        assert_eq!(cut.flows.len(), MAX_LOCK_FLOWS);
        assert_eq!(cut.flows_omitted, 20 - MAX_LOCK_FLOWS as u32);
        // The one flow that may have sent something is kept, and in it the
        // one artifact that may have.
        assert_eq!(cut.flows[0].outcome, FlowOutcomeName::MaybeSent);
        assert_eq!(
            cut.flows[0].artifacts[0].outcome,
            FlowOutcomeName::MaybeSent
        );
        assert_eq!(cut.flows[0].artifacts.len(), MAX_FLOW_ARTIFACTS);
        assert_eq!(
            cut.flows[0].artifacts_omitted,
            20 - MAX_FLOW_ARTIFACTS as u32
        );
        assert!(cut.flows[0].lease.len() <= MAX_ID_BYTES);
        assert!(cut.flows[0].artifacts[0].artifact.len() <= MAX_ID_BYTES);

        // The memory keeps bounded copies: notices cut, the dropped report
        // whole (it was small) with each flow's outcome.
        let notices = st.memory.recent_notices();
        assert_eq!(notices.len(), CAP / 2);
        for n in &notices {
            assert!(n.detail.len() <= MAX_DETAIL_BYTES);
            assert!(
                n.detail.ends_with("bytes]"),
                "{}",
                &n.detail[n.detail.len() - 40..]
            );
        }
        let kept = st.memory.last_lock_report("regtest").expect("kept");
        let outcomes: Vec<_> = kept.flows.iter().map(|f| f.outcome).collect();
        assert_eq!(
            outcomes,
            [
                FlowOutcomeName::MaybeSent,
                FlowOutcomeName::WillBeSent,
                FlowOutcomeName::Cancelled
            ]
        );
        assert_eq!(kept.flows_omitted, 0);
        assert!(serde_json::to_vec(&kept).unwrap().len() <= MAX_EVENT_BYTES);
        // A new session of the network forgets it, and so does its close
        // (Sol r3 F3a): reports of closed networks are not kept.
        st.sink.emit(EngineEvent::SessionOpened {
            network: DashNetwork::Regtest,
        });
        assert_eq!(st.memory.last_lock_report("regtest"), None);
        st.sink.emit(done(&dropped, 2));
        assert!(st.memory.last_lock_report("regtest").is_some());
        st.sink.emit(EngineEvent::SessionClosed {
            network: DashNetwork::Regtest,
        });
        assert_eq!(st.memory.last_lock_report("regtest"), None);
    }

    /// A drop recorded after the forwarder emptied the queue (the engine
    /// thread paused between `Full` and the flag) is still reported, though
    /// no event follows it.
    #[test]
    fn a_late_overflow_is_reported_by_an_idle_forwarder() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let record = Arc::clone(&seen);
        let sink = TauriSink::with_forwarder(8, Arc::default(), move |e| {
            record.lock().unwrap().push(e);
        })
        .unwrap();
        sink.overflowed.store(true, Ordering::Release);
        let deadline = Instant::now() + Duration::from_secs(20);
        while seen.lock().unwrap().is_empty() {
            assert!(Instant::now() < deadline, "the overflow was not reported");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(*seen.lock().unwrap(), [AppEvent::EventsOverflowed]);
    }
}
