//! Sending: transaction drafts, coin selection, prepare (sign and reserve,
//! never broadcast), broadcast and abandon (docs/contracts/m1-engine.md §2.7).
//!
//! Flow: [`NetworkSession::new_tx_draft`] → setters (offline validation) →
//! [`TxDraft::estimate`] (plan only) → [`TxDraft::prepare`] (plan, redeem the
//! `Payment` or `Spend` grant, build and sign through the vault's `VaultSigner`, reserve
//! the inputs) → [`TxDraft::broadcast`] or [`TxDraft::abandon`].
//!
//! Funds and reservations go through platform-wallet's
//! `CoreWallet::finalize_transaction_with_chosen_inputs` with the planned inputs
//! seeded and funding in reservation-only mode, so key-wallet reserves
//! exactly the planned coins and the build can be released owner-guarded.
//!
//! Spend cap (review H-3/H-4, fix-review L4): a `Spend{max_duffs}` grant caps
//! [`PreparedSummary::total_debit`], what leaves the wallet: the value paid
//! to scripts it does not own (recipients and a foreign change address)
//! plus the fee. `sign_psbt` caps the same outflow, so a quick-unlock
//! spending limit means the same in both. The fee alone is also bounded by
//! [`MAX_TX_FEE`] (`send.absurd_fee`).

mod approval;
pub(crate) mod chain;
mod contact;
#[cfg(test)]
mod contact_tests;
#[cfg(test)]
pub(crate) mod flow_tests;
pub(crate) mod payout;
pub(crate) mod plan;
pub(crate) mod psbt;
pub mod route;
mod route_more;
#[cfg(test)]
pub(crate) mod test_support;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use dashcore::address::Payload;
use dashcore::script::PushBytesBuf;
use dashcore::{Address, OutPoint, PubkeyHash, ScriptBuf, ScriptHash, Transaction, TxOut};
use dw_uri::keyio::{AddressKind, Destination, classify_address};
use dw_vault::{GrantKind, VaultError};
use key_wallet::Utxo;
use key_wallet::wallet::managed_wallet_info::coin_selection::SelectionStrategy;
use key_wallet::wallet::managed_wallet_info::fee::FeeRate;
use key_wallet::wallet::managed_wallet_info::transaction_builder::TransactionBuilder;
use platform_wallet::PlatformWalletError;
use platform_wallet::wallet::core::{SEND_FUNDING_SOURCES, SignedCoreTransaction};
use platform_wallet::wallet::platform_wallet::PlatformWallet;

use self::plan::{ChangeRule, InputChoice, MAX_MONEY, Plan, PlanError, PlanOutput, dust_threshold};
use crate::coins::{CoinFence, CoinSnapshot, now_secs};
use crate::platform::abandoned_payment::{self, Past, To};
use crate::platform::lease::fence::HandOff;
use crate::platform::lease::{
    AdmitRequest, ArtifactId, ArtifactKind, DispatchScope, Lease, LeaseError, Outcome, Settlement,
    Verdict,
};
use crate::platform::payment_locks::Pair;
use crate::platform::{AbandonedPayment, ContactError, Waiting};
use crate::{EngineError, NetworkSession, WalletId};

pub use self::approval::{PaymentPayee, PaymentTerms};
pub use self::contact::ContactRecipient;
pub(crate) use self::contact::check_payee;
pub(crate) use self::route_more::{Answer as StepAnswer, step_answer, step_handed_over, step_keys};

/// dash-qt `-maxtxfee` default: a fee above 0.1 DASH is absurd (QT-058).
pub const MAX_TX_FEE: u64 = 10_000_000;
/// Minimum relay fee rate and the floor of a custom rate, duffs per kB.
pub const MIN_FEE_PER_KB: u64 = 1_000;
/// The recommended rate, duffs per kB: 100 duffs a byte, as the official
/// mobile apps pay. A node whose mempool is full raises its own minimum above
/// [`MIN_FEE_PER_KB`] and drops a payment below it without a word, so the
/// payment stayed unconfirmed with its coins held (mainnet, 2026-12-03;
/// dash-wallet f9d693fc7).
pub const RECOMMENDED_FEE_PER_KB: u64 = 100_000;
/// Highest custom fee rate accepted, duffs per kB (0.1 DASH/kB, Dash Core's
/// maximum broadcast fee rate).
pub const MAX_FEE_PER_KB: u64 = 10_000_000;
/// Longest confirmation target dash-qt offers (QT-057).
pub const MAX_CONF_TARGET: u32 = 1008;
/// The most change, in duffs, [`TxDraft::small_change_to_fee`] gives to the
/// fee: a coin worth less than what spending it later would reveal.
pub const SMALL_CHANGE: u64 = 200_000;

/// Which coins a draft may spend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoinSource {
    /// Automatic selection ([`NetworkSession::payment_coins`]): the
    /// standard accounts' coins (BIP44, BIP32, DashPay receiving), trusted
    /// first, then unconfirmed ones ("Spend unconfirmed funds"), then CoinJoin
    /// denominations, fully mixed ones last; a CoinJoin-account one only
    /// while no session of the wallet runs. Never a held, immature or
    /// collateral coin.
    Any,
    /// Only fully mixed CoinJoin coins, confirmed or InstantSend-locked
    /// (QT-051, the CoinJoin send page). The transaction has no change
    /// output: what the inputs hold beyond the recipients goes to the fee,
    /// as dash-qt's CoinJoin page does (still capped by `absurd_fee`). Only
    /// `ChangePolicy::Auto` is accepted with this source.
    FullyMixedOnly,
    /// Exactly these coins, all of them (coin control, QT-068).
    Outpoints(Vec<OutPoint>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeeMode {
    /// On SPV every target pays [`RECOMMENDED_FEE_PER_KB`].
    Recommended { target_blocks: u32 },
    /// Custom rate, duffs per 1000 bytes.
    PerKb(u64),
}

impl FeeMode {
    /// The rate this mode pays, or `InvalidArgument`.
    pub fn rate(self) -> Result<FeeRate, EngineError> {
        match self {
            FeeMode::Recommended { target_blocks } => {
                if target_blocks == 0 || target_blocks > MAX_CONF_TARGET {
                    return Err(EngineError::InvalidArgument(format!(
                        "confirmation target {target_blocks} is outside 1..={MAX_CONF_TARGET}"
                    )));
                }
                Ok(FeeRate::new(RECOMMENDED_FEE_PER_KB))
            }
            FeeMode::PerKb(rate) => {
                if !(MIN_FEE_PER_KB..=MAX_FEE_PER_KB).contains(&rate) {
                    return Err(EngineError::InvalidArgument(format!(
                        "fee rate {rate} duff/kB is outside {MIN_FEE_PER_KB}..={MAX_FEE_PER_KB}"
                    )));
                }
                Ok(FeeRate::new(rate))
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangePolicy {
    /// A fresh address on the BIP44 internal chain.
    Auto,
    /// Custom change address (QT-073); may be foreign, which counts against
    /// the spend cap.
    Address(String),
}

/// One payment line as the host enters it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recipient {
    pub address: String,
    pub amount: u64,
    pub subtract_fee_from_amount: bool,
    /// Saved to the address book after a broadcast (QT-063).
    pub label: Option<String>,
    /// `message` of a payment URI, stored with the transaction (QT-054).
    pub message: Option<String>,
}

/// Why a payment cannot be drafted, prepared or sent. One variant per
/// `send.*` code of the contract.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SendFailure {
    #[error("no recipients")]
    NoRecipients,
    #[error("recipient {index}: invalid address")]
    InvalidAddress { index: u32 },
    #[error("recipient {index}: platform address")]
    PlatformAddress { index: u32 },
    #[error("recipient {index}: invalid amount")]
    InvalidAmount { index: u32 },
    #[error("recipient {index}: dust amount")]
    DustAmount { index: u32 },
    #[error("recipient {index}: duplicate address")]
    DuplicateAddress { index: u32 },
    #[error("amount exceeds the available {available}")]
    AmountExceedsBalance { available: u64 },
    #[error("amount with fee {fee} exceeds the available {available}")]
    AmountWithFeeExceedsBalance { fee: u64, available: u64 },
    #[error("recipient {index} is too small to pay its share of the fee")]
    AmountTooSmallAfterFee { index: u32 },
    #[error("insufficient mixed funds, {available} available")]
    InsufficientMixedFunds { available: u64 },
    #[error("outpoint {0} is unavailable")]
    OutpointUnavailable(OutPoint),
    #[error("absurd fee {fee}")]
    AbsurdFee { fee: u64 },
    #[error("transaction too large")]
    TxTooLarge,
    /// The payment spends unconfirmed coins whose unconfirmed ancestors or
    /// descendants would pass the mempool's chain limits ([`chain`]): the
    /// network would refuse it. Dash Core's "Transaction has too long of a
    /// mempool chain".
    #[error("transaction has too long of a mempool chain")]
    TooLongMempoolChain,
    #[error("invalid change address")]
    InvalidChangeAddress,
    #[error("watch-only wallet")]
    WatchOnly,
    /// The network's data was restored from its backup: sends wait for its
    /// first full sync (the money gate, `restore_gate`).
    #[error("sends wait for the first sync after a restore")]
    Restored,
    #[error("vault locked")]
    VaultLocked,
    #[error("grant invalid")]
    GrantInvalid,
    /// `outflow` = `external_sent + fee`, what the payment takes from the
    /// wallet.
    #[error("outflow of {outflow} exceeds the grant's {max_duffs}")]
    GrantExceeded { max_duffs: u64, outflow: u64 },
    #[error("prepared transaction is no longer pending")]
    PreparedTxSpent,
    #[error("no peers")]
    NoPeers,
    #[error("broadcast rejected: {reason}")]
    BroadcastRejected { reason: String },
    #[error("broadcast outcome unknown: {reason}")]
    BroadcastUnknown { reason: String },
    /// A payment under a lease that Lock (or another revocation) ended
    /// before it was handed off: nothing was sent (E0-04 §4.6, DP3-01
    /// `send.cancelled`).
    #[error("cancelled before anything was sent")]
    Cancelled,
    /// The saved copy could not be removed. A payment already holds its
    /// coins. A rejected PSBT only holds them from the next start.
    #[error(
        "not sent. After restart, abandon the pending transaction in Activity to release its coins."
    )]
    HeldUntilRestart,
    /// A stored payment's record could not be read, or the sent marks could
    /// not. Its coins stay set aside until DashPay Desktop is opened again (#1221).
    #[error(
        "Quit DashPay Desktop and open it again. A payment's record could not be read, so its coins stay set aside."
    )]
    RecordUnreadable,
    /// A two-step payment refused this call ([`route`]): `reason` is the
    /// route's state (`moving`, `notMoved`, `sent`, `cancelled`), `open`
    /// (another route is unfinished), `notOwn`, `unknown` or `changed`.
    #[error("the two-step payment cannot do this now: {reason}")]
    RouteRefused { reason: String },
}

impl From<SendFailure> for EngineError {
    fn from(f: SendFailure) -> Self {
        EngineError::Send(f)
    }
}

impl From<PlanError> for SendFailure {
    fn from(e: PlanError) -> Self {
        match e {
            PlanError::AmountExceedsBalance { available } => {
                SendFailure::AmountExceedsBalance { available }
            }
            PlanError::AmountWithFeeExceedsBalance { fee, available } => {
                SendFailure::AmountWithFeeExceedsBalance { fee, available }
            }
            PlanError::AmountTooSmallAfterFee { index } => SendFailure::AmountTooSmallAfterFee {
                index: index as u32,
            },
            PlanError::TooManyInputs { .. } => SendFailure::TxTooLarge,
            // A sum beyond u64 is far beyond MAX_MONEY.
            PlanError::Overflow => SendFailure::TxTooLarge,
        }
    }
}

/// Maps a lease's refusal at `prepare` (E0-04 §4.6, §16.4).
pub(crate) fn lease_failure(e: LeaseError, outflow: u64) -> EngineError {
    match e {
        // Mode B call steps only; a `TxDraft` never takes one.
        LeaseError::JournalUnavailable => return EngineError::Storage(e.to_string()),
        LeaseError::StepKeyMismatch
        | LeaseError::FundingBlocked(_)
        | LeaseError::PlatformUnavailable => {
            return EngineError::Internal(e.to_string());
        }
        LeaseError::Revoked(_) | LeaseError::Locked => SendFailure::Cancelled,
        LeaseError::Restored => SendFailure::Restored,
        LeaseError::Ended | LeaseError::Invalid => SendFailure::GrantInvalid,
        // A coin send names no identity keys, so `KeysNotHeld` cannot arise.
        LeaseError::Parked(_)
        | LeaseError::NeedsGrant(_)
        | LeaseError::Vault(_)
        | LeaseError::KeysNotHeld => SendFailure::VaultLocked,
        LeaseError::Exceeded { remaining, .. } => SendFailure::GrantExceeded {
            max_duffs: remaining,
            outflow,
        },
    }
    .into()
}

/// A lease's charge made before signing (E0-04 §4.2), to its Spend or
/// Masternode budget (MG-05 §2): refunded on drop unless bound to the
/// signed txid.
pub(crate) struct SpendCharge {
    lease: Lease,
    purpose: crate::platform::BudgetPurpose,
    charge: Option<crate::platform::lease::budget::Charge>,
}

impl SpendCharge {
    /// `charge`, made from `lease`'s `purpose` budget.
    pub(crate) fn new(
        lease: Lease,
        purpose: crate::platform::BudgetPurpose,
        charge: crate::platform::lease::budget::Charge,
    ) -> Self {
        Self {
            lease,
            purpose,
            charge: Some(charge),
        }
    }

    fn bind(mut self, txid: ArtifactId) {
        if let Some(charge) = self.charge.take() {
            self.lease.table.bind_spend(
                self.lease.id(),
                self.lease.wallet(),
                txid,
                self.purpose,
                charge,
            );
        }
    }
}

impl Drop for SpendCharge {
    fn drop(&mut self) {
        if let Some(charge) = self.charge.take() {
            self.lease.refund(self.purpose, charge);
        }
    }
}

/// Maps a vault refusal while redeeming the grant or opening the signer.
fn vault_failure(e: VaultError) -> EngineError {
    match e {
        VaultError::NoVault | VaultError::Locked | VaultError::MixingOnly => {
            SendFailure::VaultLocked.into()
        }
        VaultError::GrantInvalid | VaultError::GrantPurposeMismatch => {
            SendFailure::GrantInvalid.into()
        }
        VaultError::NoSecret => SendFailure::WatchOnly.into(),
        other => EngineError::Vault(other),
    }
}

/// Fee and size preview; nothing signed or reserved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TxEstimate {
    pub fee: u64,
    /// key-wallet's size estimate (148 bytes per input).
    pub size_bytes: u32,
    pub input_count: u32,
    pub change: Option<u64>,
    /// What the recipients receive, after any subtract-fee share.
    pub total_sent: u64,
    /// The part of `fee` beyond the draft's rate for `size_bytes`: a
    /// CoinJoin payment's change and a dust remainder (U-06b).
    pub left_over: u64,
    /// As [`PreparedSummary::waits_for_incoming`], for the review before
    /// the user authorises the payment.
    pub waits_for_incoming: bool,
    /// As [`PreparedSummary::spends_fully_mixed`], for the review.
    pub spends_fully_mixed: bool,
    /// The abandoned payments to its recipients that may still go through
    /// beside it, or arrived and are to be told (`TxDraft::set_payee`).
    pub earlier: Vec<AbandonedPayment>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedInput {
    pub outpoint: OutPoint,
    pub address: Option<String>,
    pub amount: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedOutput {
    /// `None` for a script with no address form.
    pub address: Option<String>,
    pub amount: u64,
    pub is_change: bool,
    /// Pays one of this wallet's addresses.
    pub is_mine: bool,
    /// The recipient's label, for recipient outputs.
    pub label: Option<String>,
}

/// The refusal of a payment that has to be InstantSend-locked inside a
/// provider's window (a gift card, a swap) when a coin it would spend waits
/// for the payment that sent it.
pub const WAITS_FOR_INCOMING: &str = "This payment has to arrive within minutes. Choose coins that are not waiting for an incoming payment to confirm.";

/// What the confirm dialog shows (QT-059, IOS-046), read from the signed
/// transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedSummary {
    pub txid: String,
    pub fee: u64,
    pub fee_rate_per_kb: u64,
    /// Serialized size of the signed transaction.
    pub size_bytes: u32,
    pub inputs: Vec<PreparedInput>,
    /// Transaction order (BIP69).
    pub outputs: Vec<PreparedOutput>,
    /// What the recipients receive.
    pub total_sent: u64,
    /// Paid to scripts the wallet does not own.
    pub external_sent: u64,
    /// `external_sent + fee`: inputs minus outputs back to the wallet; the
    /// figure the grant caps.
    pub total_debit: u64,
    /// It spends a coin someone else sent that is neither locked nor
    /// confirmed (coin control's choice): it waits for that payment to
    /// confirm, and may never confirm if its sender replaces it.
    pub waits_for_incoming: bool,
    /// It spends a fully mixed CoinJoin denomination (the rounds walk of
    /// [`crate::coinjoin`]).
    pub spends_fully_mixed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BroadcastOutcome {
    pub txid: String,
}

/// Who holds a spend reservation (DEC-179). Every reserve and release names
/// its owner; a release removes only that owner's claim, and a coin stays
/// reserved while any owner holds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum SpendOwner {
    /// A transaction the engine signed: a [`PreparedTx`], a CoinJoin
    /// funding transaction or a sweep chunk. Abandoning the txid releases
    /// its claim (`tx_actions`).
    Tx(dashcore::Txid),
    /// A CoinJoin mixing session ([`SpendOwner::mixing_session`]): its
    /// collateral input and the inputs it locks, held after a success until
    /// the final transaction is seen or the observation timeout passes.
    Mixing(u64),
    /// A claim from a fork store whose repair failed. Held until close.
    LegacyRepair,
    /// A payment a hardware wallet signed, by its unsigned txid
    /// ([`dw_psbt::unsigned_txid`]): held from the signature until the
    /// wallet sees the coin spent (this payment broadcast, here or
    /// elsewhere, or a rival), it is stopped before it has a sent mark (an
    /// earlier payment, a failed read or write), or the session closes. Signing or
    /// broadcasting the same payment again is not held back by it.
    Device(dashcore::Txid),
}

static NEXT_MIXING_SESSION: AtomicU64 = AtomicU64::new(1);

impl SpendOwner {
    /// A fresh token for one mixing session (unique for the process).
    pub(crate) fn mixing_session() -> Self {
        Self::Mixing(NEXT_MIXING_SESSION.fetch_add(1, Ordering::Relaxed))
    }
}

/// Spend reservations the engine holds, per wallet and per session (in
/// memory): each outpoint with the owners that claim it (DEC-179). Coin
/// listings mark a claimed coin `reserved` and selection skips it
/// (key-wallet keeps its own reservations private).
///
/// A claim goes when its owner releases it: a [`PreparedTx`] accepted,
/// abandoned, dropped while pending or never sent; a CoinJoin session's
/// end or timeout. Except for a failed legacy repair, claims go when the wallet no longer
/// holds the coin unspent: every coin read ([`NetworkSession::coin_snapshot`])
/// drops coins the wallet has seen spent, by the transaction itself (SPV
/// injects a broadcast into the wallet's own mempool view, so that is
/// immediate) or by a conflicting one. Nothing that merely elapses
/// releases the inputs of a transaction whose outcome is unknown, matching
/// platform-wallet's pending-spend fence: re-selecting them could sign a
/// second spend of coins the first transaction may still take. A session
/// close drops them all.
#[derive(Debug, Default)]
pub(crate) struct PendingSpends {
    inner: Mutex<WalletClaims>,
    generation: AtomicU64,
    /// Per wallet, the dropped payments whose release still runs
    /// ([`ReleaseClaim::running`]), and the signal that one ended.
    releasing: Mutex<HashMap<WalletId, usize>>,
    released: tokio::sync::Notify,
    /// Tests: the coin reads that found a release running.
    #[cfg(test)]
    pub(crate) release_waits: AtomicU64,
    /// Tests: how long a coin read waits for them, instead of
    /// [`RELEASE_WAIT`].
    #[cfg(test)]
    pub(crate) release_wait: Mutex<Option<std::time::Duration>>,
}

/// How long a coin read waits for the releases of the wallet's dropped
/// payments ([`PendingSpends::releases_settled`]): one task hop and a
/// key-wallet write normally; past it the coins read as still held. Under a
/// network switch's drain (2 s), and not waited while a switch pauses the
/// gate ([`NetworkSession::coin_snapshot`]): a release waits for a paused
/// gate, and the read it holds up must not make the switch refuse as busy.
const RELEASE_WAIT: std::time::Duration = std::time::Duration::from_secs(1);

type WalletClaims = HashMap<WalletId, HashMap<OutPoint, HashMap<SpendOwner, u64>>>;

impl PendingSpends {
    fn map(&self) -> std::sync::MutexGuard<'_, WalletClaims> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn releasing(&self) -> std::sync::MutexGuard<'_, HashMap<WalletId, usize>> {
        self.releasing.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn release_started(&self, wallet: WalletId) {
        *self.releasing().entry(wallet).or_default() += 1;
    }

    fn release_ended(&self, wallet: &WalletId) {
        {
            let mut releasing = self.releasing();
            if let Some(n) = releasing.get_mut(wallet) {
                *n -= 1;
                if *n == 0 {
                    releasing.remove(wallet);
                }
            }
        }
        self.released.notify_waiters();
    }

    /// Waits up to [`RELEASE_WAIT`] for the releases of `wallet`'s dropped
    /// payments that still run (#2329): a dropped payment keeps its coins
    /// claimed until key-wallet abandons its signed copy on a spawned task,
    /// so a read in between saw a funded wallet's coins held, and Max or a
    /// payment prepared right after read a balance of 0.
    pub(crate) async fn releases_settled(&self, wallet: &WalletId) {
        #[cfg(test)]
        let bound =
            (*self.release_wait.lock().unwrap_or_else(|p| p.into_inner())).unwrap_or(RELEASE_WAIT);
        #[cfg(not(test))]
        let bound = RELEASE_WAIT;
        let settled = async {
            loop {
                let notified = self.released.notified();
                let mut notified = std::pin::pin!(notified);
                notified.as_mut().enable();
                if !self.releasing().contains_key(wallet) {
                    return;
                }
                #[cfg(test)]
                self.release_waits.fetch_add(1, Ordering::SeqCst);
                notified.await;
            }
        };
        let _ = tokio::time::timeout(bound, settled).await;
    }

    /// The coins any owner holds.
    pub(crate) fn snapshot(&self, wallet: &WalletId) -> HashSet<OutPoint> {
        self.map()
            .get(wallet)
            .map(|claims| claims.keys().copied().collect())
            .unwrap_or_default()
    }

    /// The coins any owner but `exempt` holds, and the subset held only by CoinJoin mixing sessions.
    pub(crate) fn snapshot_by_kind(
        &self,
        wallet: &WalletId,
        exempt: Option<SpendOwner>,
    ) -> (HashSet<OutPoint>, HashSet<OutPoint>) {
        let map = self.map();
        let Some(claims) = map.get(wallet) else {
            return (HashSet::new(), HashSet::new());
        };
        let mut all = HashSet::with_capacity(claims.len());
        let mut mixing_only = HashSet::new();
        for (o, owners) in claims {
            if owners.keys().all(|w| Some(*w) == exempt) {
                continue;
            }
            all.insert(*o);
            if !owners.is_empty() && owners.keys().all(|w| matches!(w, SpendOwner::Mixing(_))) {
                mixing_only.insert(*o);
            }
        }
        (all, mixing_only)
    }

    /// The coins an owner other than `owner` holds (a ProTx resend's
    /// check, MG-04 D7).
    pub(crate) fn held_by_others(&self, wallet: &WalletId, owner: SpendOwner) -> HashSet<OutPoint> {
        self.held_besides(wallet, &[owner])
    }

    /// The coins an owner that is none of `owners` holds.
    pub(crate) fn held_besides(
        &self,
        wallet: &WalletId,
        owners: &[SpendOwner],
    ) -> HashSet<OutPoint> {
        self.map()
            .get(wallet)
            .map(|claims| {
                claims
                    .iter()
                    .filter(|(_, held)| held.keys().any(|o| !owners.contains(o)))
                    .map(|(o, _)| *o)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The coins a hardware wallet's payment other than `owner` holds
    /// ([`SpendOwner::Device`]).
    pub(crate) fn held_by_other_devices(
        &self,
        wallet: &WalletId,
        owner: SpendOwner,
    ) -> HashSet<OutPoint> {
        self.map()
            .get(wallet)
            .map(|claims| {
                claims
                    .iter()
                    .filter(|(_, owners)| {
                        owners
                            .keys()
                            .any(|o| *o != owner && matches!(o, SpendOwner::Device(_)))
                    })
                    .map(|(o, _)| *o)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The coins `owner` holds.
    pub(crate) fn held_by(&self, wallet: &WalletId, owner: SpendOwner) -> HashSet<OutPoint> {
        self.map()
            .get(wallet)
            .map(|claims| {
                claims
                    .iter()
                    .filter(|(_, owners)| owners.contains_key(&owner))
                    .map(|(o, _)| *o)
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(crate) fn reserve(
        &self,
        wallet: WalletId,
        owner: SpendOwner,
        outpoints: impl IntoIterator<Item = OutPoint>,
    ) -> u64 {
        self.reserve_locked(&mut self.map(), wallet, owner, outpoints)
    }

    fn reserve_locked(
        &self,
        map: &mut WalletClaims,
        wallet: WalletId,
        owner: SpendOwner,
        outpoints: impl IntoIterator<Item = OutPoint>,
    ) -> u64 {
        let generation = self.generation.fetch_add(1, Ordering::Relaxed);
        let claims = map.entry(wallet).or_default();
        for o in outpoints {
            claims.entry(o).or_default().insert(owner, generation);
        }
        generation
    }

    /// [`Self::reserve`] unless another owner holds one of `outpoints`:
    /// then nothing is reserved, and the first such coin is the error.
    pub(crate) fn reserve_unless_held(
        &self,
        wallet: WalletId,
        owner: SpendOwner,
        outpoints: &[OutPoint],
    ) -> Result<(), OutPoint> {
        let mut map = self.map();
        if let Some(claims) = map.get(&wallet) {
            let held = outpoints.iter().find(|o| {
                claims
                    .get(*o)
                    .is_some_and(|owners| owners.keys().any(|w| *w != owner))
            });
            if let Some(o) = held {
                return Err(*o);
            }
        }
        self.reserve_locked(&mut map, wallet, owner, outpoints.iter().copied());
        Ok(())
    }

    /// Whether an owner other than `owner` claims one of `outpoints`.
    pub(crate) fn held_by_other(
        &self,
        wallet: &WalletId,
        owner: SpendOwner,
        outpoints: &[OutPoint],
    ) -> bool {
        let map = self.map();
        map.get(wallet).is_some_and(|claims| {
            outpoints.iter().any(|o| {
                claims
                    .get(o)
                    .is_some_and(|owners| owners.keys().any(|w| *w != owner))
            })
        })
    }

    /// Removes every claim of `owner`.
    pub(crate) fn release(&self, wallet: &WalletId, owner: SpendOwner) {
        self.release_where(wallet, owner, |_, _| true);
    }

    fn release_instance(&self, wallet: &WalletId, owner: SpendOwner, generation: u64) -> bool {
        self.release_where(wallet, owner, |_, current| generation == current)
    }

    /// Removes `owner`'s claims on `outpoints`; other owners keep theirs.
    pub(crate) fn release_some(
        &self,
        wallet: &WalletId,
        owner: SpendOwner,
        outpoints: impl IntoIterator<Item = OutPoint>,
    ) {
        let outpoints: HashSet<OutPoint> = outpoints.into_iter().collect();
        self.release_where(wallet, owner, |o, _| outpoints.contains(o));
    }

    fn release_where(
        &self,
        wallet: &WalletId,
        owner: SpendOwner,
        pick: impl Fn(&OutPoint, u64) -> bool,
    ) -> bool {
        let mut released = false;
        let mut map = self.map();
        if let Some(claims) = map.get_mut(wallet) {
            claims.retain(|o, owners| {
                if owners
                    .get(&owner)
                    .is_some_and(|&generation| pick(o, generation))
                {
                    owners.remove(&owner);
                    released = true;
                }
                !owners.is_empty()
            });
            if claims.is_empty() {
                map.remove(wallet);
            }
        }
        released
    }

    /// Drops regular reservations of an unloaded wallet.
    pub(crate) fn forget_wallet(&self, wallet: &WalletId) {
        self.retain_unspent(wallet, &HashSet::new());
    }

    /// Drops regular claims on a coin that is no longer unspent (a broadcast
    /// whose outcome was unknown has since been seen spent).
    pub(crate) fn retain_unspent(&self, wallet: &WalletId, unspent: &HashSet<OutPoint>) {
        let mut map = self.map();
        if let Some(claims) = map.get_mut(wallet) {
            claims.retain(|o, owners| {
                if !unspent.contains(o) {
                    owners.retain(|owner, _| *owner == SpendOwner::LegacyRepair);
                }
                !owners.is_empty()
            });
            if claims.is_empty() {
                map.remove(wallet);
            }
        }
    }
}

/// An L1 address of `network`, or why `text` is not one.
pub(crate) fn l1_address(text: &str, network: dashcore::Network) -> Result<Address, AddressKind> {
    match classify_address(text, network) {
        AddressKind::Core(Destination::PubKeyHash(h)) => Ok(Address::new(
            network,
            Payload::PubkeyHash(PubkeyHash::from_byte_array(h)),
        )),
        AddressKind::Core(Destination::ScriptHash(h)) => Ok(Address::new(
            network,
            Payload::ScriptHash(ScriptHash::from_byte_array(h)),
        )),
        other => Err(other),
    }
}

/// A recipient that passed offline validation.
#[derive(Debug, Clone)]
struct ValidRecipient {
    address: Address,
    amount: u64,
    subtract_fee: bool,
    label: Option<String>,
    message: Option<String>,
}

/// Validates a recipient list for `network` (QT-055, QT-060, QT-067).
fn validate_recipients(
    recipients: Vec<Recipient>,
    network: dashcore::Network,
) -> Result<Vec<ValidRecipient>, SendFailure> {
    if recipients.is_empty() {
        return Err(SendFailure::NoRecipients);
    }
    let mut out = Vec::with_capacity(recipients.len());
    for (i, r) in recipients.into_iter().enumerate() {
        let index = i as u32;
        let address = match l1_address(&r.address, network) {
            Ok(a) => a,
            Err(AddressKind::Platform(_)) => return Err(SendFailure::PlatformAddress { index }),
            Err(_) => return Err(SendFailure::InvalidAddress { index }),
        };
        if r.amount == 0 || r.amount > MAX_MONEY {
            return Err(SendFailure::InvalidAmount { index });
        }
        let script = address.script_pubkey();
        if r.amount < dust_threshold(script.len()) {
            return Err(SendFailure::DustAmount { index });
        }
        out.push(ValidRecipient {
            address,
            amount: r.amount,
            subtract_fee: r.subtract_fee_from_amount,
            label: r.label.filter(|l| !l.is_empty()),
            message: r.message.filter(|m| !m.is_empty()),
        });
    }
    let total = out
        .iter()
        .try_fold(0u64, |acc, r| acc.checked_add(r.amount))
        .filter(|t| *t <= MAX_MONEY);
    if total.is_none() {
        return Err(SendFailure::InvalidAmount {
            index: out.len() as u32 - 1,
        });
    }
    Ok(out)
}

#[derive(Debug, Clone)]
enum ChangeTarget {
    Auto,
    Address(Address),
}

#[derive(Debug, Clone)]
struct DraftState {
    recipients: Vec<ValidRecipient>,
    source: CoinSource,
    fee: FeeRate,
    change: ChangeTarget,
    /// Set by `set_contact_recipient`: the one recipient is this contact,
    /// its address a placeholder until `prepare` (DP3-01).
    contact: Option<Pair>,
    /// Set by `set_payee`, and by `set_contact_recipient`: whom it pays, where
    /// that is known. An earlier payment to them can stand in its way
    /// (`earlier_payment.rs`).
    payee: Option<crate::platform::KnownPayee>,
    /// Set by `set_payee`, and by `set_contact_recipient`: earlier payments to
    /// its recipient can stand in its way. `None`: an order's own address.
    asks: Option<Asks>,
    /// Set by `set_data_output`: an `OP_RETURN` output with a value, after
    /// the recipients (a proposal's fee, MG-06 D1).
    data: Option<TxOut>,
    /// Set by `set_swap_memo`: a zero-value `OP_RETURN` memo for a Maya-style
    /// cross-chain swap deposit (`VOUT0 vault / VOUT1 OP_RETURN / VOUT2 change→VIN0`,
    /// preserving output order with no BIP-69 sorting).
    swap_memo: Option<Vec<u8>>,
    /// Set by `require_instant_send`: the payment has to be
    /// InstantSend-locked inside a merchant's window (a BIP70 payment
    /// request), so it spends no coin that waits for an incoming payment.
    instant_send: bool,
    /// Cleared by `keep_out_of_address_book`: a broadcast adds no
    /// address-book entry for its recipients.
    address_book: bool,
    /// Set by `spend_whole`: the chosen coins are spent whole. The
    /// transaction has no change output, and what the coins hold beyond the
    /// recipients is its fee.
    whole: bool,
    /// Set by `small_change_to_fee`: automatic change of at most
    /// [`SMALL_CHANGE`] is fee.
    small_change_to_fee: bool,
}

/// Whom a payment is to, for the abandoned payments that stand in its way
/// (`platform/abandoned_payment.rs`), and the earlier ones of either kind that
/// the user was warned of.
#[derive(Debug, Clone, Default)]
struct Asks {
    to: To,
    accepted: Vec<dashcore::Txid>,
}

impl NetworkSession {
    /// Refuses a payment that spends `coins` while an abandoned one to its
    /// recipients asks; else what it goes past.
    async fn past_abandoned(
        &self,
        wallet: WalletId,
        asks: &Asks,
        coins: HashSet<OutPoint>,
    ) -> Result<Past, EngineError> {
        (abandoned_payment::admit(self, wallet, &asks.to, &asks.accepted, &coins).await)
            .map_err(|e| ContactError::from(e).into())
    }

    /// Keeps the contact or username that the payment `txid` pays, about to be
    /// sent: the first of its recipients, `records`. An error: not to be sent.
    async fn keep_recipient(
        &self,
        wallet: WalletId,
        txid: dashcore::Txid,
        asks: &Asks,
        records: &[RecipientRecord],
    ) -> Result<(), EngineError> {
        if let (Some(identity), Some((address, ..))) = (&asks.to.identity, records.first()) {
            abandoned_payment::keep_recipient(self, wallet, txid, identity, address).await?;
        }
        Ok(())
    }
}

static NEXT_DRAFT_ID: AtomicU64 = AtomicU64::new(1);

/// An editable payment for one wallet. Setters validate offline; `estimate`
/// and `prepare` read the wallet. A draft keeps its session alive but works
/// only while the session is open (`NetworkNotOpen` after close) and the
/// wallet is registered (`WalletNotFound` after removal).
pub struct TxDraft {
    session: Arc<NetworkSession>,
    wallet_id: WalletId,
    /// Binds the drafts's `PreparedTx`s to it.
    id: u64,
    state: Mutex<DraftState>,
    psbt_payment: Mutex<Option<psbt::DraftPayment>>,
    /// Coins coin control may spend although a tracked asset lock reserves
    /// them: only Repair's self-spend sets any (E0-04 §6.5,
    /// [`crate::coins::WalletCoin::self_spend_selectable`]).
    exempt: HashSet<OutPoint>,
    /// The exempt coins are CoinJoin coins, the inputs of a lock that
    /// drained the CoinJoin account: coin control takes those alone, never
    /// pooled with other coins, signed as a CoinJoin payment is.
    coinjoin_exempt: bool,
    check_dispatch_exclusions: bool,
    /// When the library got it, where it goes on with it on its own.
    pub(crate) goes_on: Mutex<Option<std::time::Instant>>,
    /// Stands in for the library's broadcast, so the leased hand-off runs
    /// end to end without SPV (E0-04 L5, review P2a r1 F3).
    #[cfg(any(test, all(debug_assertions, feature = "test-support")))]
    pub(crate) broadcaster: Mutex<Option<Arc<dyn TestBroadcaster>>>,
}

/// The library's broadcast, faked (tests, and other crates' tests through
/// `test_support` in a debug build).
#[cfg(any(test, all(debug_assertions, feature = "test-support")))]
pub(crate) trait TestBroadcaster: Send + Sync {
    /// A wait before the library is entered (the manager guard, the SPV
    /// configuration); the permit's deadline bounds it.
    fn before_entry(&self) -> std::pin::Pin<Box<dyn Future<Output = ()> + Send>>;
    /// A wait after a contact payment's lock row (if any) is stored, before
    /// the sent mark is written.
    fn after_record(&self) -> std::pin::Pin<Box<dyn Future<Output = ()> + Send>> {
        Box::pin(async {})
    }
    /// The library's hand-off of `tx`, entered: its result.
    fn broadcast(
        &self,
        tx: &Transaction,
        first: bool,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<dashcore::Txid, PlatformWalletError>> + Send>>;
}

impl std::fmt::Debug for TxDraft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TxDraft")
            .field("wallet_id", &self.wallet_id)
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl Drop for TxDraft {
    fn drop(&mut self) {
        self.waits_no_more();
    }
}

/// What a draft resolved to against the current wallet state.
struct Resolved {
    plan: Plan,
    recipients: Vec<ValidRecipient>,
    change: ChangeTarget,
    fee_rate: FeeRate,
    /// The wallet's processed height the plan was made at (coinbase
    /// maturity in key-wallet's selector).
    height: u32,
    /// No change output: funded by fully mixed CoinJoin coins, chosen
    /// coins spent whole, or small change given to the fee. Signed by the engine, not key-wallet's builder,
    /// which would add change.
    no_change: bool,
    /// An ordinary payment spending a denomination of the CoinJoin account
    /// ([`Denominations`]): key-wallet's builder funds from the funding
    /// accounts only, so the engine assembles and signs it, its change to
    /// a fresh BIP44 internal address (or the custom change address).
    pooled: bool,
    /// An input is a coin someone else sent that is neither locked nor
    /// confirmed, or descends from one (coin control's choice alone): the
    /// payment can be neither InstantSend-locked nor mined before it.
    waits_for_incoming: bool,
    /// An input is a fully mixed CoinJoin denomination.
    spends_fully_mixed: bool,
    fully_mixed_only: bool,
    /// A contact payment's pair (DP3-01): `recipients[0]` pays it.
    contact: Option<Pair>,
    /// The draft's `OP_RETURN` output with a value (MG-06 D1): the
    /// transaction is assembled and signed by the engine, as a CoinJoin
    /// payment is, since key-wallet's builder gives data outputs no value
    /// (MG-06 D2).
    data: Option<TxOut>,
    /// Zero-value `OP_RETURN` swap memo (<= 80 bytes): assembled by the engine
    /// in strict Maya order (`VOUT0 vault / VOUT1 OP_RETURN / VOUT2 change→VIN0`).
    swap_memo: Option<Vec<u8>>,
    address_book: bool,
    asks: Option<Asks>,
}

type RecipientRecord = (String, Option<String>, Option<String>);

struct MetadataPolicy {
    address_book: bool,
    coinjoin_send: bool,
}

impl Resolved {
    fn recipient_records(&self) -> Vec<RecipientRecord> {
        self.recipients
            .iter()
            .map(|rc| (rc.address.to_string(), rc.label.clone(), rc.message.clone()))
            .collect()
    }

    fn check_invoice(
        &self,
        invoice: Option<&(String, u64, tokio::time::Instant)>,
    ) -> Result<(), EngineError> {
        let Some((address, amount, deadline)) = invoice else {
            return Ok(());
        };
        if tokio::time::Instant::now() >= *deadline
            || self.contact.is_some()
            || self.data.is_some()
            || self.swap_memo.is_some()
            || !matches!(self.change, ChangeTarget::Auto)
            || !matches!(self.recipients.as_slice(), [r] if !r.subtract_fee && r.address.to_string() == *address && r.amount == *amount)
        {
            return Err(EngineError::InvalidArgument(
                "Refresh the gift card quote and confirm the payment again.".into(),
            ));
        }
        // An invoice is paid when InstantSend locks the payment inside its
        // window, which a coin not locked yet prevents.
        if self.waits_for_incoming {
            return Err(EngineError::InvalidArgument(WAITS_FOR_INCOMING.into()));
        }
        Ok(())
    }

    /// key-wallet's builder for exactly this plan: the planned inputs, the
    /// recipient outputs and the change as an explicit output paying
    /// `change`. The builder always budgets a change output; without change
    /// any P2PKH address keeps its estimate equal to the plan's. Its selector
    /// stops once the inputs pay for themselves. Smallest first, it keeps a
    /// coin worth less than its own input fee (Max, coin control); it can
    /// stop before the last one when each barely pays for itself, which
    /// [`Self::dry_run`] refuses. The inputs are sorted afterwards.
    fn builder(&self, change: &Address) -> TransactionBuilder {
        let mut builder = TransactionBuilder::new()
            .set_fee_rate(self.fee_rate)
            .set_current_height(self.height)
            .set_selection_strategy(SelectionStrategy::SmallestFirst)
            .set_change_address(change.clone())
            .add_inputs(self.plan.inputs.clone());
        for (rc, amount) in self.recipients.iter().zip(&self.plan.amounts) {
            builder = builder.add_output(&rc.address, *amount);
        }
        if let Some(value) = self.plan.change {
            builder = builder.add_output(change, value);
        }
        builder
    }

    /// Builds the plan unsigned with no reservation set attached (nothing is
    /// reserved) and checks that key-wallet keeps it. Runs before a grant is
    /// redeemed, so a plan it does not keep fails without consuming the
    /// grant. The change script is the custom
    /// change address, or for `Auto` the first input's P2PKH address, which
    /// has the length of the fresh change address `prepare` derives.
    fn dry_run(&self) -> Result<(), EngineError> {
        if self.no_change || self.pooled || self.data.is_some() || self.swap_memo.is_some() {
            return Ok(());
        }
        let change = match (&self.change, self.plan.inputs.first()) {
            (ChangeTarget::Address(a), _) => a.clone(),
            (ChangeTarget::Auto, Some(first)) => first.address.clone(),
            (ChangeTarget::Auto, None) => return Ok(()),
        };
        let (tx, _, _) = self
            .builder(&change)
            .build_unsigned_reserved()
            .map_err(|e| EngineError::Internal(format!("key-wallet cannot build the plan: {e}")))?;
        check_against_plan(&tx, &self.plan, &change).map_err(Mismatch::into_error)
    }
}

pub(crate) const INVOICE_SCOPE: &str = "payment-invoices";

#[derive(Clone, Copy)]
struct InvoiceDispatch {
    key: [u8; 32],
    deadline: Option<tokio::time::Instant>,
}

impl NetworkSession {
    /// A new draft for `wallet_id`: no recipients, source `Any`, fee
    /// `Recommended{6}`, change `Auto`.
    pub fn new_tx_draft(
        self: &Arc<Self>,
        wallet_id: WalletId,
    ) -> Result<Arc<TxDraft>, EngineError> {
        self.new_draft(wallet_id, HashSet::new(), false)
    }

    /// The transaction durably recorded for a payment invoice, if any: its
    /// global row, or for a wallet restored from a backup, the reverse row
    /// in the wallet's scope. For an invoice paid from Shielded, the hash of
    /// the send's Platform transition, until it is proved not executed.
    pub async fn invoice_payment(&self, invoice: [u8; 32]) -> Result<Option<String>, EngineError> {
        let _op = self.enter().await?;
        self.invoice_payment_of(invoice).await
    }

    /// [`Self::invoice_payment`] for a caller already inside the session.
    pub(crate) async fn invoice_payment_of(
        &self,
        invoice: [u8; 32],
    ) -> Result<Option<String>, EngineError> {
        let key = hex::encode(invoice);
        let wallets = self.invoice_wallets()?;
        let scopes: Vec<String> = wallets.iter().map(WalletId::to_string).collect();
        let bound = self
            .appdb_op(move |db| {
                if let Some(bound) = db.setting(INVOICE_SCOPE, &key)? {
                    return Ok(Some(bound));
                }
                for scope in &scopes {
                    if let Some(bound) =
                        crate::tx_actions::restored_invoice_binding(db, scope, &key)?
                    {
                        return Ok(Some(bound));
                    }
                }
                Ok(None)
            })
            .await?;
        let bound = bound.map(|b| (invoice, b)).into_iter().collect();
        Ok(
            crate::platform::shielded_invoice::payments(self, &wallets, bound)
                .await
                .remove(&invoice),
        )
    }

    fn invoice_wallets(&self) -> Result<Vec<WalletId>, EngineError> {
        Ok((self.manager()?.list_wallet_ids_blocking().into_iter())
            .map(WalletId)
            .collect())
    }

    /// Batched [`invoice_payment`](Self::invoice_payment) lookup for multiple
    /// invoices in one database pass so each wallet's reverse-binding scope is
    /// scanned at most once.
    pub async fn invoice_payments(
        &self,
        invoices: &[[u8; 32]],
    ) -> Result<HashMap<[u8; 32], String>, EngineError> {
        if invoices.is_empty() {
            return Ok(HashMap::new());
        }
        let _op = self.enter().await?;
        let keys: Vec<([u8; 32], String)> = invoices.iter().map(|i| (*i, hex::encode(i))).collect();
        let wallets = self.invoice_wallets()?;
        let scopes: Vec<String> = wallets.iter().map(WalletId::to_string).collect();
        let bound = self
            .appdb_op(move |db| {
                let mut found = HashMap::new();
                let mut missing: HashMap<String, Vec<[u8; 32]>> = HashMap::new();
                for (invoice, key) in keys {
                    if let Some(txid) = db.setting(INVOICE_SCOPE, &key)? {
                        found.insert(invoice, txid);
                    } else {
                        missing.entry(key).or_default().push(invoice);
                    }
                }
                if !missing.is_empty() {
                    for scope in &scopes {
                        if missing.is_empty() {
                            break;
                        }
                        for (entry_key, value) in
                            db.settings_with_prefix(scope, crate::tx_actions::INVOICE_TX_PREFIX)?
                        {
                            if let Some(matched) = missing.remove(&value) {
                                let txid = entry_key[crate::tx_actions::INVOICE_TX_PREFIX.len()..]
                                    .to_owned();
                                for invoice in matched {
                                    found.insert(invoice, txid.clone());
                                }
                            }
                        }
                    }
                }
                Ok(found)
            })
            .await?;
        Ok(crate::platform::shielded_invoice::payments(self, &wallets, bound).await)
    }

    /// A new draft whose coin control may spend `exempt` although tracked
    /// asset locks reserve them (Repair's self-spend, E0-04 §6.5): CoinJoin
    /// coins alone with `coinjoin_exempt`, else the funding accounts'.
    pub(crate) fn new_draft(
        self: &Arc<Self>,
        wallet_id: WalletId,
        exempt: HashSet<OutPoint>,
        coinjoin_exempt: bool,
    ) -> Result<Arc<TxDraft>, EngineError> {
        self.draft_with_dispatch_policy(wallet_id, exempt, coinjoin_exempt, false)
    }

    pub(crate) fn new_shared_abandon_draft(
        self: &Arc<Self>,
        wallet_id: WalletId,
    ) -> Result<Arc<TxDraft>, EngineError> {
        self.draft_with_dispatch_policy(wallet_id, HashSet::new(), false, true)
    }

    fn draft_with_dispatch_policy(
        self: &Arc<Self>,
        wallet_id: WalletId,
        exempt: HashSet<OutPoint>,
        coinjoin_exempt: bool,
        check_dispatch_exclusions: bool,
    ) -> Result<Arc<TxDraft>, EngineError> {
        let _op = self.try_enter()?;
        let manager = self.manager()?;
        if manager.get_wallet_blocking(&wallet_id.0).is_none() {
            return Err(EngineError::WalletNotFound(wallet_id.to_string()));
        }
        Ok(Arc::new(TxDraft {
            session: Arc::clone(self),
            wallet_id,
            id: NEXT_DRAFT_ID.fetch_add(1, Ordering::Relaxed),
            psbt_payment: Mutex::new(None),
            state: Mutex::new(DraftState {
                recipients: Vec::new(),
                source: CoinSource::Any,
                fee: FeeRate::new(RECOMMENDED_FEE_PER_KB),
                change: ChangeTarget::Auto,
                contact: None,
                payee: None,
                asks: None,
                data: None,
                swap_memo: None,
                instant_send: false,
                address_book: true,
                whole: false,
                small_change_to_fee: false,
            }),
            exempt,
            coinjoin_exempt,
            check_dispatch_exclusions,
            goes_on: Mutex::new(None),
            #[cfg(any(test, all(debug_assertions, feature = "test-support")))]
            broadcaster: Mutex::new(None),
        }))
    }

    /// The spendable amount of `source`: the sum dash-qt's "Use available
    /// balance" starts from (review M-4). Hosts set a recipient to this
    /// minus the other recipients' amounts with `subtract_fee_from_amount`,
    /// so the fee comes out of it whatever the rate. `fee` is validated.
    /// Excludes user-locked, reserved and immature coins, and every coin
    /// a payment's automatic selection may not reach for
    /// ([`crate::coins::WalletCoin::auto_round`]: with "Spend unconfirmed
    /// funds" on, unconfirmed coins count; off, only trusted ones).
    pub async fn max_spendable(
        self: &Arc<Self>,
        wallet_id: WalletId,
        source: CoinSource,
        fee: FeeMode,
    ) -> Result<u64, EngineError> {
        fee.rate()?;
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            let fence = this.coin_fence(wallet_id).await?;
            let offered = (this.payment_coins(&fence, &source, &HashSet::new(), false)).await?;
            Ok(offered.rounds.iter().flatten().map(Utxo::value).sum())
        })
        .await
    }

    /// The coins `source` offers and the wallet height they were read at,
    /// under the fenced wallet's coin fence; coin control may also take the
    /// `exempt` ones a tracked asset lock reserves (only those, CoinJoin
    /// coins, with `coinjoin_exempt`). `CoinSource::Any` offers trusted
    /// coins only ([`crate::coins::AutoRound::Trusted`]): what a ProTx
    /// funds from. An ordinary payment reads [`Self::payment_coins`]. Like
    /// it, this leaves out a coin past the mempool chain limits or built on
    /// an asset unlock no block can mine ([`Offered`]).
    pub(crate) async fn source_coins(
        &self,
        fence: &CoinFence,
        source: &CoinSource,
        exempt: &HashSet<OutPoint>,
        coinjoin_exempt: bool,
    ) -> Result<(Vec<Utxo>, u32), EngineError> {
        let mut offered = self
            .offered_coins(fence, source, exempt, coinjoin_exempt, false)
            .await?;
        offered.rounds.truncate(1);
        Ok((
            offered.rounds.into_iter().flatten().collect(),
            offered.height,
        ))
    }

    /// [`Self::source_coins`] for an ordinary payment, round by round
    /// ([`crate::coins::AutoRound`], owner ruling 2026-12-12): automatic
    /// selection takes the first round's coins, then adds each next
    /// round's while the earlier ones cannot pay. With "Spend unconfirmed
    /// funds" off there is one round, of trusted coins. Coin control and
    /// the CoinJoin source have one round.
    pub(crate) async fn payment_coins(
        &self,
        fence: &CoinFence,
        source: &CoinSource,
        exempt: &HashSet<OutPoint>,
        coinjoin_exempt: bool,
    ) -> Result<Offered, EngineError> {
        self.offered_coins(fence, source, exempt, coinjoin_exempt, true)
            .await
    }

    async fn offered_coins(
        &self,
        fence: &CoinFence,
        source: &CoinSource,
        exempt: &HashSet<OutPoint>,
        coinjoin_exempt: bool,
        unconfirmed: bool,
    ) -> Result<Offered, EngineError> {
        if *source == CoinSource::FullyMixedOnly {
            let view = self.mix_view(fence).await?;
            let round = crate::coinjoin::fully_mixed_candidates(&view);
            let fully_mixed = round.iter().map(|c| c.outpoint).collect();
            return Ok(Offered {
                rounds: vec![round],
                too_long: Vec::new(),
                height: view.height,
                coinjoin_coins: HashSet::new(),
                received: HashSet::new(),
                fully_mixed,
            });
        }
        let wallet_id = fence.wallet_id();
        let (marks_unread, held) = self
            .hub
            .history
            .read_wallet(&wallet_id, |h| (h.marks_unread, h.unread_holds.clone()));
        if marks_unread {
            return Err(SendFailure::RecordUnreadable.into());
        }
        if let CoinSource::Outpoints(outpoints) = source
            && outpoints.iter().any(|o| held.contains(o))
        {
            return Err(SendFailure::RecordUnreadable.into());
        }
        let wallet = self.wallet(&wallet_id).await?;
        let snapshot = self.coin_snapshot(fence, &wallet).await?;
        let reach = unconfirmed && snapshot.spend_unconfirmed;
        // An ordinary payment spends denominations after every other coin
        // (Dash Core's `KnapsackSolver`); a ProTx never does.
        let denominations = if unconfirmed && matches!(source, CoinSource::Any) {
            let mixing_idle = !self.mixing(wallet_id);
            let candidate = |c: &crate::coins::WalletCoin| {
                c.denomination_round(snapshot.height, reach, mixing_idle, false)
                    .is_some()
            };
            let fully_mixed = if snapshot.coins.iter().any(candidate) {
                let view = self.mix_view(fence).await?;
                (view.coins.iter())
                    .filter(|m| m.denominated() && m.fully_mixed)
                    .map(|m| m.coin.utxo.outpoint)
                    .collect()
            } else {
                HashSet::new()
            };
            Some(Denominations {
                mixing_idle,
                fully_mixed,
            })
        } else {
            None
        };
        let mut rounds = candidates(
            &snapshot,
            source,
            exempt,
            coinjoin_exempt,
            reach,
            denominations.as_ref(),
        )?;
        let received: HashSet<OutPoint> = (snapshot.coins.iter())
            .filter(|c| c.received_unconfirmed())
            .map(|c| c.utxo.outpoint)
            .collect();
        // Coin control may pick a denomination too: the rounds walk runs
        // only when an offered coin is one.
        let fully_mixed = match denominations {
            Some(d) => d.fully_mixed,
            None => {
                let offered: HashSet<OutPoint> =
                    rounds.iter().flatten().map(|c| c.outpoint).collect();
                let denomination = (snapshot.coins.iter())
                    .any(|c| c.counted_denomination && offered.contains(&c.utxo.outpoint));
                // Only what the review says rides on it: a payment the
                // estimate did not name as fully mixed is refused after
                // signing if it then is (the renderer's `keepsPromise`).
                let read = if denomination {
                    Some(self.mix_view(fence).await)
                } else {
                    None
                };
                match read {
                    Some(Ok(view)) => (view.coins.iter())
                        .filter(|m| m.denominated() && m.fully_mixed)
                        .map(|m| m.coin.utxo.outpoint)
                        .collect(),
                    None => HashSet::new(),
                    Some(Err(e)) => {
                        tracing::warn!(wallet_id = %wallet_id, error = %e, "the mixing rounds could not be read: no chosen coin is named fully mixed");
                        HashSet::new()
                    }
                }
            }
        };
        let coinjoin_coins: HashSet<OutPoint> = (snapshot.coins.iter())
            .filter(|c| c.coinjoin_account)
            .map(|c| c.utxo.outpoint)
            .collect();
        // A coin whose unconfirmed ancestors already fill the mempool's
        // chain limits would only make a payment the network refuses; one
        // that descends from an asset unlock no block can mine any more,
        // one that can never confirm.
        let height = snapshot.height;
        let unmined = (matches!(source, CoinSource::Any)
            && rounds.iter().flatten().any(|c| !c.is_confirmed))
        .then(|| {
            (self.hub.history).read_wallet(&wallet_id, |h| {
                let unmined = chain::Unmined::of(&h.txs);
                let never = unmined.never_minable(&h.txs, height);
                (unmined, never)
            })
        });
        let fits = |c: &Utxo| {
            c.is_confirmed
                || unmined
                    .as_ref()
                    .is_none_or(|(u, _)| u.fits([c.outpoint.txid], chain::SMALLEST_SPEND))
        };
        let never = |c: &Utxo| {
            (unmined.as_ref()).is_some_and(|(_, never)| never.contains(&c.outpoint.txid))
        };
        let mut too_long = Vec::new();
        for round in &mut rounds {
            round.retain(|c| !held.contains(&c.outpoint) && !never(c));
            too_long.extend(round.extract_if(.., |c| !fits(c)));
        }
        Ok(Offered {
            rounds,
            too_long,
            height,
            coinjoin_coins,
            received,
            fully_mixed,
        })
    }

    /// Refuses a payment spending `inputs` whose unconfirmed ancestors or
    /// their descendants would pass the mempool's chain limits ([`chain`]).
    fn check_mempool_chain(
        &self,
        wallet_id: &WalletId,
        inputs: &[Utxo],
        size: usize,
    ) -> Result<(), SendFailure> {
        let parents: Vec<dashcore::Txid> = (inputs.iter())
            .filter(|u| !u.is_confirmed)
            .map(|u| u.outpoint.txid)
            .collect();
        if parents.is_empty() {
            return Ok(());
        }
        let fits = self.hub.history.read_wallet(wallet_id, |h| {
            chain::Unmined::of(&h.txs).fits(parents, size)
        });
        if fits {
            Ok(())
        } else {
            Err(SendFailure::TooLongMempoolChain)
        }
    }

    pub(crate) async fn wallet(
        &self,
        wallet_id: &WalletId,
    ) -> Result<Arc<PlatformWallet>, EngineError> {
        self.manager()?
            .get_wallet(&wallet_id.0)
            .await
            .ok_or_else(|| EngineError::WalletNotFound(wallet_id.to_string()))
    }
}

/// The CoinJoin source's rule, then the fee cap. dash-qt's CoinJoin page
/// makes no change output, so the rest is fee (`CoinType::ONLY_FULLY_MIXED`,
/// Dash Core v24.0.0-rc.6 8d195f18 wallet/spend.cpp:995-999). Coins spent
/// whole (`no_change`) follow the same rule.
fn finish(mut plan: Plan, no_change: bool, change_len: usize) -> Result<Plan, SendFailure> {
    if no_change && let Some(change) = plan.change.take() {
        plan.fee += change;
        plan.estimated_size -= plan::output_size(change_len);
    }
    if plan.fee > MAX_TX_FEE {
        return Err(SendFailure::AbsurdFee { fee: plan.fee });
    }
    Ok(plan)
}

/// The coins a payment may spend ([`NetworkSession::payment_coins`]).
pub(crate) struct Offered {
    /// By round: automatic selection adds each to the earlier ones while
    /// they cannot pay. One round for coin control and CoinJoin.
    pub rounds: Vec<Vec<Utxo>>,
    /// Coins automatic selection would offer but whose unconfirmed
    /// ancestors already fill the mempool's chain limits ([`chain`]): in
    /// no round, nor in Max. A payment only they could fund is refused
    /// as [`SendFailure::TooLongMempoolChain`] (Dash Core's "Unconfirmed
    /// UTXOs are available, but spending them creates a chain of
    /// transactions that will be rejected by the mempool").
    pub too_long: Vec<Utxo>,
    pub height: u32,
    /// The offered coins of the CoinJoin account: a payment spending one is
    /// assembled and signed by the engine ([`Resolved::pooled`]).
    pub coinjoin_coins: HashSet<OutPoint>,
    /// The coins someone else sent that are neither locked nor confirmed,
    /// or descend from one ([`crate::coins::WalletCoin::received_unconfirmed`]):
    /// only coin control offers them.
    pub received: HashSet<OutPoint>,
    /// The offered coins that are fully mixed CoinJoin denominations (the
    /// rounds walk of [`crate::coinjoin`]).
    pub fully_mixed: HashSet<OutPoint>,
}

/// What an ordinary payment may spend of the wallet's CoinJoin
/// denominations ([`crate::coins::WalletCoin::denomination_round`]).
pub(crate) struct Denominations {
    /// No mixing session of the wallet runs or is starting: the CoinJoin
    /// account's denominations are ordinary money.
    pub mixing_idle: bool,
    /// The fully mixed ones (the rounds walk of [`crate::coinjoin`]).
    pub fully_mixed: HashSet<OutPoint>,
}

/// The coins `source` offers to a build, by round
/// ([`NetworkSession::payment_coins`]). Coin control may also take an
/// `exempt` coin that only a tracked asset lock reserves; automatic
/// selection never does. With `coinjoin_exempt` it takes exempt CoinJoin
/// coins only. Automatic selection offers unconfirmed coins only with
/// `unconfirmed` ([`crate::coins::WalletCoin::auto_round`]).
fn candidates(
    snapshot: &CoinSnapshot,
    source: &CoinSource,
    exempt: &HashSet<OutPoint>,
    coinjoin_exempt: bool,
    unconfirmed: bool,
    denominations: Option<&Denominations>,
) -> Result<Vec<Vec<Utxo>>, EngineError> {
    use crate::coins::AutoRound;
    match source {
        CoinSource::Any => {
            let mut rounds: BTreeMap<AutoRound, Vec<Utxo>> = BTreeMap::new();
            for c in &snapshot.coins {
                let round = if c.counted_denomination {
                    denominations.and_then(|d| {
                        let fully_mixed = d.fully_mixed.contains(&c.utxo.outpoint);
                        c.denomination_round(
                            snapshot.height,
                            unconfirmed,
                            d.mixing_idle,
                            fully_mixed,
                        )
                    })
                } else if c.send_account {
                    c.auto_round(snapshot.height, unconfirmed)
                } else {
                    None
                };
                if let Some(round) = round {
                    rounds.entry(round).or_default().push(c.utxo.clone());
                }
            }
            let mut out: Vec<Vec<Utxo>> = rounds.into_values().collect();
            if out.is_empty() {
                out.push(Vec::new());
            }
            Ok(out)
        }
        // Read from the mixing view by `NetworkSession::source_coins`.
        CoinSource::FullyMixedOnly => Ok(vec![Vec::new()]),
        CoinSource::Outpoints(outpoints) => outpoints
            .iter()
            .map(|o| {
                snapshot
                    .coins
                    .iter()
                    .find(|c| c.utxo.outpoint == *o)
                    .filter(|c| {
                        let lock_input =
                            exempt.contains(o) && c.self_spend_selectable(snapshot.height);
                        if coinjoin_exempt {
                            c.coinjoin_account && lock_input
                        } else {
                            c.payment_may_choose(snapshot.height) || c.send_account && lock_input
                        }
                    })
                    .map(|c| c.utxo.clone())
                    .ok_or_else(|| SendFailure::OutpointUnavailable(*o).into())
            })
            .collect::<Result<Vec<_>, EngineError>>()
            .map(|coins| vec![coins]),
    }
}

impl TxDraft {
    pub fn wallet_id(&self) -> WalletId {
        self.wallet_id
    }

    /// Its payment waits from here on for Dash on its way to the Dash wallet
    /// ([`NetworkSession::payment_waits`]).
    pub async fn waits(&self) -> Result<(), crate::platform::PlatformError> {
        let what = Waiting::Draft(self.id);
        self.session.payment_waits(self.wallet_id, what).await
    }

    /// It is sent, or is not going to be.
    pub fn waits_no_more(&self) {
        (self.session).payment_waits_no_more(Waiting::Draft(self.id));
    }

    /// Whether the draft spends CoinJoin coins a lock's record names
    /// (Repair's self-spend of a drain, [`NetworkSession::new_draft`]).
    pub(crate) fn spends_coinjoin(&self) -> bool {
        self.coinjoin_exempt
    }

    fn state(&self) -> std::sync::MutexGuard<'_, DraftState> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    #[cfg(all(feature = "test-support", debug_assertions))]
    pub(crate) fn recipients_for_test(&self) -> Vec<(String, u64, bool)> {
        (self.state().recipients.iter())
            .map(|r| (r.address.to_string(), r.amount, r.subtract_fee))
            .collect()
    }

    fn network(&self) -> dashcore::Network {
        self.session.network.core_network()
    }

    /// Replaces the recipients after validating addresses (network, Platform
    /// rejection), amounts (non-zero, ≤ 21M DASH, not dust) and duplicates.
    pub fn set_recipients(&self, recipients: Vec<Recipient>) -> Result<(), EngineError> {
        let valid = validate_recipients(recipients, self.network())?;
        let mut state = self.state();
        state.recipients = valid;
        state.contact = None;
        state.payee = None;
        state.asks = None;
        Ok(())
    }

    /// Whom the draft pays, where the host knows it: a username's Dash address
    /// is only an address to the draft, a contact is known without. And the
    /// earlier payments to its recipients that the user was warned of, by txid.
    /// Of several recipients the payee is the first.
    /// To call after the recipients are set, which forgets both. Not for an
    /// order's own address.
    pub fn set_payee(
        &self,
        payee: Option<crate::platform::KnownPayee>,
        accept_earlier: Vec<String>,
    ) -> Result<(), EngineError> {
        let accepted = abandoned_payment::accepted(&accept_earlier).map_err(ContactError::from)?;
        let to = match &payee {
            Some(payee) => {
                let payee = payee.parse(&self.session, &[]);
                payee.map_err(ContactError::from)?.to().clone()
            }
            None => To::default(),
        };
        let mut state = self.state();
        let named = payee.as_ref().map(|p| &p.identity);
        if state.contact.is_some() && named != state.payee.as_ref().map(|p| &p.identity) {
            return Err(EngineError::InvalidArgument(
                "the draft pays another contact".into(),
            ));
        }
        state.payee = payee;
        state.asks = Some(Asks { to, accepted });
        Ok(())
    }

    /// Refuses the draft while an earlier payment to whom it pays stands in its
    /// way, but for an abandoned one ([`Self::past_abandoned`]); else what is
    /// held until it is prepared.
    async fn admit_payee(&self) -> Result<crate::platform::Admitted, EngineError> {
        use crate::platform::admit_payee_past_locks;
        let (payee, asks, paid) = {
            let state = self.state();
            let paid = state.recipients.iter().map(|r| r.address.clone()).collect();
            (state.payee.clone(), state.asks.clone(), paid)
        };
        let payee = (payee
            .map(|payee| payee.parse(&self.session, &[]))
            .transpose())
        .map_err(ContactError::from)?;
        if asks.is_some() || payee.is_some() {
            let mut to = (payee.as_ref()).map_or_else(To::default, |payee| payee.to().clone());
            to.addresses.extend::<Vec<_>>(paid);
            crate::platform::after_sends(&self.session, self.wallet_id, &to)
                .await
                .map_err(ContactError::from)?;
        }
        let Some(payee) = payee else {
            return Ok(Default::default());
        };
        let payee = payee.past(asks.map_or_else(Vec::new, |a| a.accepted));
        let admitted = admit_payee_past_locks(&self.session, self.wallet_id, payee).await;
        Ok(admitted.map_err(ContactError::from)?)
    }

    /// Refuses `r` while an abandoned payment to its recipients asks, before
    /// the grant is used. The broadcast asks again.
    async fn past_abandoned(&self, r: &Resolved) -> Result<(), EngineError> {
        let Some(asks) = &r.asks else { return Ok(()) };
        (self.session)
            .past_abandoned(self.wallet_id, asks, r.plan.coins())
            .await
            .map(drop)
    }

    /// Sets the coin source. Outpoints must be distinct; whether they are
    /// spendable is checked by `estimate` and `prepare`.
    pub fn set_source(&self, source: CoinSource) -> Result<(), EngineError> {
        match &source {
            CoinSource::FullyMixedOnly => {}
            CoinSource::Outpoints(list) => {
                if list.is_empty() {
                    return Err(EngineError::InvalidArgument("no outpoints selected".into()));
                }
                let mut seen = HashSet::new();
                if let Some(dup) = list.iter().find(|o| !seen.insert(**o)) {
                    return Err(EngineError::InvalidArgument(format!(
                        "outpoint {dup} listed twice"
                    )));
                }
            }
            CoinSource::Any => {}
        }
        self.state().source = source;
        Ok(())
    }

    /// Whether the draft spends exactly the coins chosen for it
    /// ([`CoinSource::Outpoints`]).
    pub fn spends_chosen_coins(&self) -> bool {
        matches!(self.state().source, CoinSource::Outpoints(_))
    }

    /// Spends the chosen coins whole: no change output, and what they hold
    /// beyond the recipients is the fee (still capped by `absurd_fee`). For
    /// a payment whose coins were moved in for it, where change would be a
    /// leftover too small to be worth a coin. Only with chosen coins
    /// ([`CoinSource::Outpoints`]), automatic change and recipients that pay
    /// no fee.
    pub(crate) fn spend_whole(&self) {
        self.state().whole = true;
    }

    /// Gives change of at most [`SMALL_CHANGE`] to the fee instead of making
    /// a coin of it. For a payment whose Dash may have been moved in for it:
    /// what the move brought beyond the payment and its fee would be a
    /// leftover worth nothing, which a later payment links to this one.
    /// Change to a custom address is made as ever.
    pub fn small_change_to_fee(&self) {
        self.state().small_change_to_fee = true;
    }

    /// Adds `output`, an `OP_RETURN` script with a value, after the
    /// recipients: a governance proposal's fee (MG-06 D1). Its change can
    /// only be automatic, so every other output is P2PKH.
    pub(crate) fn set_data_output(&self, output: TxOut) -> Result<(), EngineError> {
        if !output.script_pubkey.is_op_return() || output.value == 0 {
            return Err(EngineError::Internal(
                "a data output is an OP_RETURN with a value".into(),
            ));
        }
        self.state().data = Some(output);
        Ok(())
    }

    /// Sets or clears a zero-value `OP_RETURN` swap memo (at most 80 bytes)
    /// for a Maya-style swap deposit. When set, the transaction is assembled
    /// in strict order (`VOUT0 vault`, `VOUT1 OP_RETURN`, optional
    /// `VOUT2 change→VIN0`) without BIP-69 sorting.
    pub fn set_swap_memo(&self, memo: Option<Vec<u8>>) -> Result<(), EngineError> {
        const MAX_SWAP_MEMO_BYTES: usize = 80;
        if let Some(bytes) = &memo {
            if bytes.is_empty() {
                return Err(EngineError::InvalidArgument(
                    "swap memo must not be empty".into(),
                ));
            }
            if bytes.len() > MAX_SWAP_MEMO_BYTES {
                return Err(EngineError::InvalidArgument(format!(
                    "swap memo exceeds {MAX_SWAP_MEMO_BYTES} bytes ({})",
                    bytes.len()
                )));
            }
            PushBytesBuf::try_from(bytes.clone()).map_err(|_| {
                EngineError::InvalidArgument("swap memo cannot be encoded as OP_RETURN".into())
            })?;
        }
        self.state().swap_memo = memo;
        Ok(())
    }

    /// The payment has to be InstantSend-locked inside a merchant's window
    /// (a BIP70 payment request): `estimate` and `prepare` refuse a coin
    /// that waits for an incoming payment to confirm, as for a gift card
    /// or a swap deposit ([`WAITS_FOR_INCOMING`]).
    pub fn require_instant_send(&self) {
        self.state().instant_send = true;
    }

    /// A one-time payment address, such as a swap deposit: a broadcast of
    /// this draft adds no address-book entry for its recipients.
    pub fn keep_out_of_address_book(&self) {
        self.state().address_book = false;
    }

    pub fn set_fee(&self, fee: FeeMode) -> Result<(), EngineError> {
        let rate = fee.rate()?;
        self.state().fee = rate;
        Ok(())
    }

    pub fn set_change(&self, change: ChangePolicy) -> Result<(), EngineError> {
        let target = match change {
            ChangePolicy::Auto => ChangeTarget::Auto,
            ChangePolicy::Address(text) => ChangeTarget::Address(
                l1_address(&text, self.network()).map_err(|_| SendFailure::InvalidChangeAddress)?,
            ),
        };
        self.state().change = target;
        Ok(())
    }

    /// Plans the draft against the wallet's current coins, read under
    /// `fence` (the draft's wallet's).
    async fn resolve(&self, fence: &CoinFence) -> Result<Resolved, EngineError> {
        let state = self.state().clone();
        self.resolve_state(state, fence).await
    }

    /// [`Self::resolve`] of the draft as `state` read it.
    async fn resolve_state(
        &self,
        state: DraftState,
        fence: &CoinFence,
    ) -> Result<Resolved, EngineError> {
        if state.recipients.is_empty() && state.data.is_none() {
            return Err(SendFailure::NoRecipients.into());
        }
        // A proposal's fee keeps every other output P2PKH (MG-06 D1): its
        // change is automatic, and it is not a CoinJoin payment.
        if state.data.is_some()
            && (!matches!(state.change, ChangeTarget::Auto)
                || state.source == CoinSource::FullyMixedOnly)
        {
            return Err(EngineError::InvalidArgument(
                "a proposal fee takes automatic change and no CoinJoin source".into(),
            ));
        }
        if state.swap_memo.is_some()
            && (state.recipients.len() != 1
                || state.data.is_some()
                || state.contact.is_some()
                || !matches!(state.change, ChangeTarget::Auto)
                || state.source == CoinSource::FullyMixedOnly)
        {
            return Err(EngineError::InvalidArgument(
                "a swap deposit requires one recipient, automatic change, and no CoinJoin source"
                    .into(),
            ));
        }
        if let Some(pair) = &state.contact {
            self.session
                .check_payment_lock(self.wallet_id, pair, None)?;
        }
        let fully_mixed_only = state.source == CoinSource::FullyMixedOnly;
        let coinjoin = fully_mixed_only || self.coinjoin_exempt;
        if coinjoin && !matches!(state.change, ChangeTarget::Auto) {
            return Err(EngineError::InvalidArgument(
                "the CoinJoin source pays its change as fee; only the automatic change policy applies"
                    .into(),
            ));
        }
        if state.whole
            && (!matches!(state.source, CoinSource::Outpoints(_))
                || !matches!(state.change, ChangeTarget::Auto)
                || state.contact.is_some()
                || state.data.is_some()
                || state.swap_memo.is_some()
                || state.recipients.iter().any(|r| r.subtract_fee))
        {
            return Err(EngineError::InvalidArgument(
                "coins are spent whole only when chosen, with automatic change and no recipient paying the fee"
                    .into(),
            ));
        }
        let no_change = coinjoin || state.whole;
        let small_change = match state.change {
            ChangeTarget::Auto if state.small_change_to_fee => SMALL_CHANGE,
            _ => 0,
        };
        let change_rule = if no_change {
            ChangeRule::Never
        } else {
            ChangeRule::Above(small_change)
        };
        let Offered {
            mut rounds,
            mut too_long,
            height,
            coinjoin_coins,
            received,
            fully_mixed,
        } = self
            .session
            .payment_coins(fence, &state.source, &self.exempt, self.coinjoin_exempt)
            .await?;
        // A swap deposit's change and the provider's refund go to its first
        // input's address: never one of the CoinJoin account.
        if state.swap_memo.is_some() {
            for round in &mut rounds {
                round.retain(|u| !coinjoin_coins.contains(&u.outpoint));
            }
            too_long.retain(|u| !coinjoin_coins.contains(&u.outpoint));
        }
        let swap_op_return = state
            .swap_memo
            .as_ref()
            .map(|memo| {
                PushBytesBuf::try_from(memo.clone())
                    .map(|push| TxOut {
                        value: 0,
                        script_pubkey: ScriptBuf::new_op_return(&push),
                    })
                    .map_err(|_| {
                        EngineError::InvalidArgument(
                            "swap memo cannot be encoded as OP_RETURN".into(),
                        )
                    })
            })
            .transpose()?;
        let outputs: Vec<PlanOutput> = (state.recipients.iter())
            .map(|r| PlanOutput {
                script: r.address.script_pubkey(),
                amount: r.amount,
                subtract_fee: r.subtract_fee,
            })
            .chain(state.data.iter().map(|d| PlanOutput {
                script: d.script_pubkey.clone(),
                amount: d.value,
                subtract_fee: false,
            }))
            .chain(swap_op_return.iter().map(|d| PlanOutput {
                script: d.script_pubkey.clone(),
                amount: 0,
                subtract_fee: false,
            }))
            .collect();
        let change_len = match &state.change {
            // BIP44 change addresses are P2PKH.
            ChangeTarget::Auto => 25,
            ChangeTarget::Address(a) => a.script_pubkey().len(),
        };
        let use_all = matches!(state.source, CoinSource::Outpoints(_));
        // Each round's coins join the earlier rounds' while those cannot pay
        // ([`NetworkSession::payment_coins`]): short of the amount, or only
        // with more inputs than a transaction may carry, which a larger coin
        // of a later round may avoid. Any other refusal ends the search.
        let short = |p: &Result<plan::Plan, PlanError>| {
            matches!(
                p,
                Err(PlanError::AmountExceedsBalance { .. }
                    | PlanError::AmountWithFeeExceedsBalance { .. }
                    | PlanError::TooManyInputs { .. })
            )
        };
        let plan_from = |coins: &[Utxo]| {
            let choice = if use_all {
                InputChoice::UseAll(coins)
            } else {
                InputChoice::Select(coins)
            };
            plan::plan_with(choice, &outputs, state.fee, change_len, height, change_rule)
        };
        let mut coins: Vec<Utxo> = Vec::new();
        let mut planned = Err(PlanError::AmountExceedsBalance { available: 0 });
        for round in rounds {
            coins.extend(round);
            planned = plan_from(&coins);
            if !short(&planned) {
                break;
            }
        }
        if short(&planned) && !too_long.is_empty() {
            coins.extend(too_long);
            if plan_from(&coins).is_ok() {
                return Err(SendFailure::TooLongMempoolChain.into());
            }
        }
        let plan = planned.map_err(|e| match e {
            // The CoinJoin page's own message (dash-qt "Insufficient
            // mixed funds").
            PlanError::AmountExceedsBalance { available }
            | PlanError::AmountWithFeeExceedsBalance { available, .. }
                if coinjoin =>
            {
                SendFailure::InsufficientMixedFunds { available }
            }
            e => SendFailure::from(e),
        })?;
        let plan = finish(plan, no_change, change_len)?;
        // key-wallet's builder would make the small change an output again.
        let no_change = no_change || (small_change > 0 && plan.change.is_none());
        (self.session).check_mempool_chain(&self.wallet_id, &plan.inputs, plan.estimated_size)?;
        let pooled =
            !coinjoin && (plan.inputs.iter()).any(|u| coinjoin_coins.contains(&u.outpoint));
        let waits_for_incoming = (plan.inputs.iter()).any(|u| received.contains(&u.outpoint));
        // A swap deposit or a payment request has to be InstantSend-locked
        // inside the provider's window: never one on a payment that is not
        // locked yet.
        if waits_for_incoming && (state.swap_memo.is_some() || state.instant_send) {
            return Err(EngineError::InvalidArgument(WAITS_FOR_INCOMING.into()));
        }
        let spends_fully_mixed = (plan.inputs.iter()).any(|u| fully_mixed.contains(&u.outpoint));
        let asks = state.asks.map(|mut asks| {
            // A contact's address is taken only when the payment is signed.
            if state.contact.is_none() {
                let paid = state.recipients.iter().map(|r| r.address.clone());
                asks.to.addresses.splice(0..0, paid);
            }
            asks
        });
        let resolved = Resolved {
            pooled,
            waits_for_incoming,
            spends_fully_mixed,
            plan,
            recipients: state.recipients,
            change: state.change,
            fee_rate: state.fee,
            height,
            no_change,
            fully_mixed_only,
            contact: state.contact,
            data: state.data,
            swap_memo: state.swap_memo,
            address_book: state.address_book,
            asks,
        };
        resolved.dry_run()?;
        Ok(resolved)
    }

    /// Coin selection and fee for the current draft. Nothing is signed or
    /// reserved.
    pub async fn estimate(self: &Arc<Self>) -> Result<TxEstimate, EngineError> {
        let r = self.planned(None).await?;
        let earlier = match r.asks.clone() {
            Some(asks) => {
                let (session, wallet) = (Arc::clone(&self.session), self.wallet_id);
                let coins = r.plan.coins();
                (self.session)
                    .on_runtime(async move {
                        let _op = session.enter().await?;
                        abandoned_payment::standing(&session, wallet, &asks.to, &coins).await
                    })
                    .await?
            }
            None => Vec::new(),
        };
        Ok(TxEstimate {
            earlier,
            fee: r.plan.fee,
            size_bytes: r.plan.estimated_size as u32,
            input_count: r.plan.inputs.len() as u32,
            change: r.plan.change,
            total_sent: r.plan.total_sent(),
            left_over: r.plan.left_over(r.fee_rate),
            waits_for_incoming: r.waits_for_incoming,
            spends_fully_mixed: r.spends_fully_mixed,
        })
    }

    /// The plan of the draft as `state` read it; `None`: as it stands once
    /// the plan is made.
    async fn planned(self: &Arc<Self>, state: Option<DraftState>) -> Result<Resolved, EngineError> {
        let this = Arc::clone(self);
        self.session
            .on_runtime(async move {
                let _op = this.session.enter().await?;
                let fence = this.session.coin_fence(this.wallet_id).await?;
                let state = state.unwrap_or_else(|| this.state().clone());
                this.resolve_state(state, &fence).await
            })
            .await
    }

    /// Plans, signs through the vault with a `Payment` or `Spend` grant and reserves the
    /// inputs. Never broadcasts. The grant is redeemed only after the plan
    /// and an unsigned dry-run build of it succeeded, so a balance error or
    /// an unbuildable coin-control choice does not consume it.
    ///
    /// `grant_id` may also name a lease (E0-04 §16.1, "Accept and pay"):
    /// the payment is then charged to the lease's Spend budget before it is
    /// signed, the charge is bound to its txid, and `broadcast` hands it
    /// off through the dispatch fence, so a lock before the hand-off
    /// cancels it (`send.cancelled`).
    ///
    /// One coin fence of the wallet is held from the coin read through the
    /// signing and the reservation of the inputs (`coins.rs`): a coin
    /// locked meanwhile waits for the reservation, and is never signed.
    pub async fn prepare(
        self: &Arc<Self>,
        grant_id: String,
    ) -> Result<Arc<PreparedTx>, EngineError> {
        self.prepare_checked(grant_id, None).await
    }

    /// Builds the normal Pay transaction and verifies the resolved recipient before authorizing it.
    pub async fn prepare_checked(
        self: &Arc<Self>,
        grant_id: String,
        invoice: Option<(String, u64, tokio::time::Instant)>,
    ) -> Result<Arc<PreparedTx>, EngineError> {
        let this = Arc::clone(self);
        self.session
            .on_runtime(async move {
                let _op = this.session.enter().await?;
                let prepared = match this.admit_payee().await {
                    Ok(_admitted) => this.prepare_inner(grant_id, invoice).await,
                    Err(e) => Err(e),
                };
                if prepared.is_err() {
                    this.waits_no_more();
                }
                prepared
            })
            .await
    }

    async fn prepare_inner(
        self: &Arc<Self>,
        grant_id: String,
        invoice: Option<(String, u64, tokio::time::Instant)>,
    ) -> Result<Arc<PreparedTx>, EngineError> {
        if self.session.hub.restore.is_restored() {
            return Err(SendFailure::Restored.into());
        }
        let contact = self.state().contact;
        if let Some(pair) = contact {
            if invoice.is_some() {
                return Err(EngineError::InvalidArgument(
                    "Gift card orders require an invoice address.".into(),
                ));
            }
            return self.prepare_contact(grant_id, pair).await;
        }
        let session = &self.session;
        let wallet_id = self.wallet_id;
        if !session.vault.has_wallet_secret(&wallet_id.0) {
            return Err(SendFailure::WatchOnly.into());
        }
        let fence = session.coin_fence(wallet_id).await?;
        let guarded = session.replay_guard(wallet_id, 0).await?;
        let lease = session
            .lease_for(&wallet_id, &grant_id)
            .transpose()
            .map_err(|e| lease_failure(e, 0))?;
        if let Some(lease) = &lease {
            // A lease that carries neither a Spend nor a Masternode budget
            // (a voting lease) holds no transaction signer (MG-05 §3).
            let purpose = lease.tx_purpose().ok_or(SendFailure::GrantInvalid)?;
            lease
                .check_tx_signer(purpose)
                .map_err(|e| lease_failure(e, 0))?;
            return (self.prepare_leased(lease.clone(), purpose, fence, guarded, invoice.as_ref()))
                .await;
        }
        // No key to sign with (locked or mixing-only vault, and the grant
        // does not carry its own key) fails before the plan. A grant that is
        // unknown, expired, of another purpose or for another wallet fails
        // after it, when it is redeemed, so plan errors are reported first.
        let named = session.named_payment(&wallet_id, &grant_id);
        let kind = if named.is_some() {
            GrantKind::Payment
        } else {
            GrantKind::Spend
        };
        if let Err(e @ (VaultError::NoVault | VaultError::Locked | VaultError::MixingOnly)) =
            session
                .vault
                .check_grant(&grant_id, kind, Some(&wallet_id.0))
        {
            return Err(vault_failure(e));
        }
        let r = self.resolve(&fence).await?;
        r.check_address()?;
        self.check_named(named, &r)?;
        self.past_abandoned(&r).await?;
        let wallet = session.wallet(&wallet_id).await?;
        let (recipient_mine, change_mine, external_sent) = self.outflow_of(&r, &wallet).await?;

        // What the grant caps: everything that leaves the wallet, fee
        // included (the same outflow `sign_psbt` caps).
        let outflow = external_sent.saturating_add(r.plan.fee);
        r.check_invoice(invoice.as_ref())?;
        let deadline = invoice.as_ref().map(|(_, _, d)| *d);
        let vault = session.vault.clone();
        let signer = tokio::task::spawn_blocking(move || {
            if invoice.is_some_and(|(_, _, deadline)| tokio::time::Instant::now() >= deadline) {
                return Ok(Err(SendFailure::Cancelled));
            }
            let token = vault.redeem_grant(&grant_id, kind, Some(&wallet_id.0))?;
            let max_duffs = token.max_duffs().unwrap_or(0);
            if outflow > max_duffs {
                return Ok(Err(SendFailure::GrantExceeded { max_duffs, outflow }));
            }
            vault.signer(&wallet_id.0, &token).map(Ok)
        })
        .await?
        .map_err(vault_failure)??;
        self.sign_and_reserve(
            r,
            wallet,
            recipient_mine,
            change_mine,
            external_sent,
            signer,
            None,
            fence,
            guarded,
            deadline,
        )
        .await
    }

    /// `prepare` under a lease: the plan, then the charge to `purpose`'s
    /// budget before signing (E0-04 §4.2: "a lease cannot sign a spend
    /// above its cap"). Under a `MasternodeOp` lease that is the net debit
    /// plus the fee: an output paying the wallet, a `FundNew` collateral
    /// included, is not charged (MG-05 §2, D4).
    async fn prepare_leased(
        self: &Arc<Self>,
        lease: Lease,
        purpose: crate::platform::BudgetPurpose,
        fence: CoinFence,
        guarded: u32,
        invoice: Option<&(String, u64, tokio::time::Instant)>,
    ) -> Result<Arc<PreparedTx>, EngineError> {
        let r = self.resolve(&fence).await?;
        r.check_address()?;
        self.check_named(lease.payment(), &r)?;
        self.past_abandoned(&r).await?;
        let wallet = self.session.wallet(&self.wallet_id).await?;
        let (recipient_mine, change_mine, external_sent) = self.outflow_of(&r, &wallet).await?;
        let outflow = external_sent.saturating_add(r.plan.fee);
        // One J step: a payment exactly at the cap is charged and signs.
        r.check_invoice(invoice)?;
        let (charge, signer) = lease
            .charge_tx_signer(purpose, outflow)
            .map_err(|e| lease_failure(e, outflow))?;
        let charge = SpendCharge {
            lease: lease.clone(),
            purpose,
            charge: Some(charge),
        };
        self.sign_and_reserve(
            r,
            wallet,
            recipient_mine,
            change_mine,
            external_sent,
            signer,
            Some(charge),
            fence,
            guarded,
            invoice.map(|(_, _, d)| *d),
        )
        .await
    }

    /// Which recipients and change stay in the wallet's funds, and what
    /// leaves it: the outputs to any other script, a provider key's
    /// address of the wallet's included (MG-04 D55).
    async fn outflow_of(
        &self,
        r: &Resolved,
        wallet: &PlatformWallet,
    ) -> Result<(Vec<bool>, bool, u64), EngineError> {
        let (recipient_mine, change_mine) = {
            let state = crate::wallet_read::info_of(wallet).await?;
            let owns = |a: &Address| crate::coins::wallet_funds_address(&state.core_wallet, a);
            let recipients: Vec<bool> = r.recipients.iter().map(|rc| owns(&rc.address)).collect();
            let change = match &r.change {
                ChangeTarget::Auto => true,
                ChangeTarget::Address(a) => owns(a),
            };
            (recipients, change)
        };
        let external_sent = r
            .plan
            .amounts
            .iter()
            .zip(&recipient_mine)
            .filter(|(_, mine)| !**mine)
            .map(|(a, _)| *a)
            .sum::<u64>()
            + if change_mine {
                0
            } else {
                r.plan.change.unwrap_or(0)
            }
            // A data output's value leaves the wallet (MG-06 D10).
            + r.data.as_ref().map_or(0, |d| d.value);
        Ok((recipient_mine, change_mine, external_sent))
    }

    /// Signs the plan with `signer`, checks it and reserves its inputs,
    /// then releases `fence`, the coin fence `r` was planned under. A
    /// lease's `charge` is bound to the txid once signed.
    #[expect(
        clippy::too_many_arguments,
        reason = "the two prepare paths' shared tail"
    )]
    async fn sign_and_reserve(
        self: &Arc<Self>,
        r: Resolved,
        wallet: Arc<PlatformWallet>,
        recipient_mine: Vec<bool>,
        change_mine: bool,
        external_sent: u64,
        signer: dw_vault::VaultSigner,
        charge: Option<SpendCharge>,
        fence: CoinFence,
        guarded: u32,
        deadline: Option<tokio::time::Instant>,
    ) -> Result<Arc<PreparedTx>, EngineError> {
        self.session.coin_fences.prepare_pause_point().await;
        // The coins are read: a rewind since the guard refuses them.
        (self.session).replay_guard(self.wallet_id, guarded).await?;
        // A gift card quote's window is checked again right before each
        // signature, after every wait above and below.
        let expired = || {
            deadline
                .is_some_and(|d| tokio::time::Instant::now() >= d)
                .then_some(EngineError::Send(SendFailure::Cancelled))
        };
        let session = &self.session;
        let wallet_id = self.wallet_id;
        let network = self.network();
        let lease = charge.as_ref().map(|c| c.lease.clone());
        let contact = r
            .contact
            .map(|pair| (pair, r.recipients[0].address.clone()));

        // Assembled and signed by the engine, input by input: a proposal's
        // fee (MG-06 D1, D2), checked first so its data output is never
        // dropped, or a payment with no change output (CoinJoin, or coins
        // spent whole).
        let assembled = if let Some(data) = &r.data {
            // The data output and the change to a fresh BIP44 internal
            // address, at a random position.
            let change = match r.plan.change {
                Some(value) => Some(TxOut {
                    value,
                    script_pubkey: (wallet.core().next_change_address_for_account(0).await?)
                        .script_pubkey(),
                }),
                None => None,
            };
            let change_script = change.as_ref().map(|c| c.script_pubkey.clone());
            if let Some(e) = expired() {
                return Err(e);
            }
            let mut outputs = vec![data.clone()];
            if let Some(change) = change {
                // Core's `RANDOM_CHANGE_POSITION` (wallet/spend.cpp:1307).
                outputs.insert(usize::from(rand::random::<bool>()), change);
            }
            let tx = session
                .sign_coinjoin_payment(wallet_id, &r.plan.inputs, outputs, &signer)
                .await?;
            check_fee_outputs(&tx)?;
            Some((tx, change_script.unwrap_or_default(), Vec::new()))
        } else if let Some(memo) = &r.swap_memo {
            // Strict Maya UTXO deposit shape:
            //   VOUT0: vault output
            //   VOUT1: zero-value OP_RETURN memo (<= 80 bytes)
            //   VOUT2: optional change forced back to VIN0's scriptPubKey
            // Output order is preserved verbatim (no BIP-69 sorting).
            let vault_script = r.recipients[0].address.script_pubkey();
            let vault_value = r.plan.amounts[0];
            let push = PushBytesBuf::try_from(memo.clone()).map_err(|_| {
                EngineError::InvalidArgument("swap memo cannot be encoded as OP_RETURN".into())
            })?;
            let op_return = ScriptBuf::new_op_return(&push);
            let vin0_script = r.plan.inputs[0].address.script_pubkey();
            let mut outputs = vec![
                TxOut {
                    value: vault_value,
                    script_pubkey: vault_script.clone(),
                },
                TxOut {
                    value: 0,
                    script_pubkey: op_return.clone(),
                },
            ];
            let change_script = if let Some(change_value) = r.plan.change {
                outputs.push(TxOut {
                    value: change_value,
                    script_pubkey: vin0_script.clone(),
                });
                vin0_script.clone()
            } else {
                ScriptBuf::new()
            };
            if let Some(e) = expired() {
                return Err(e);
            }
            let tx = session
                .sign_coinjoin_payment(wallet_id, &r.plan.inputs, outputs, &signer)
                .await?;
            check_swap_deposit_outputs(&tx, &vault_script, vault_value, &op_return, &vin0_script)?;
            let records = r.recipient_records();
            Some((tx, change_script, records))
        } else if r.no_change {
            let outputs: Vec<TxOut> = r
                .recipients
                .iter()
                .zip(&r.plan.amounts)
                .map(|(rc, amount)| TxOut {
                    value: *amount,
                    script_pubkey: rc.address.script_pubkey(),
                })
                .collect();
            if let Some(e) = expired() {
                return Err(e);
            }
            let tx = session
                .sign_coinjoin_payment(wallet_id, &r.plan.inputs, outputs, &signer)
                .await?;
            let records = r.recipient_records();
            Some((tx, r.plan.inputs[0].address.script_pubkey(), records))
        } else if r.pooled {
            let mut outputs: Vec<TxOut> = (r.recipients.iter().zip(&r.plan.amounts))
                .map(|(rc, amount)| TxOut {
                    value: *amount,
                    script_pubkey: rc.address.script_pubkey(),
                })
                .collect();
            let change_script = match (r.plan.change, &r.change) {
                (None, _) => ScriptBuf::new(),
                (Some(_), ChangeTarget::Address(a)) => a.script_pubkey(),
                (Some(_), ChangeTarget::Auto) => (wallet.core())
                    .next_change_address_for_account(0)
                    .await?
                    .script_pubkey(),
            };
            if let Some(value) = r.plan.change {
                // Core's `RANDOM_CHANGE_POSITION` (wallet/spend.cpp:1307).
                let at = rand::Rng::gen_range(&mut rand::thread_rng(), 0..=outputs.len());
                outputs.insert(
                    at,
                    TxOut {
                        value,
                        script_pubkey: change_script.clone(),
                    },
                );
            }
            if let Some(e) = expired() {
                return Err(e);
            }
            let tx = session
                .sign_coinjoin_payment(wallet_id, &r.plan.inputs, outputs, &signer)
                .await?;
            let records = (r.recipients.iter())
                .map(|rc| (rc.address.to_string(), rc.label.clone(), rc.message.clone()))
                .collect();
            Some((tx, change_script, records))
        } else {
            None
        };
        if let Some((tx, change_script, records)) = assembled {
            let summary = summarize(
                &tx,
                &r,
                &recipient_mine,
                change_mine,
                change_script,
                external_sent,
                network,
            );
            let owner = SpendOwner::Tx(tx.txid());
            let generation = session.spends.reserve(
                wallet_id,
                owner,
                tx.input.iter().map(|i| i.previous_output),
            );
            drop(fence);
            let artifact = ArtifactId::from_txid(&tx.txid());
            if let Some(charge) = charge {
                charge.bind(artifact);
            }
            return Ok(Arc::new(PreparedTx {
                asks: r.asks.clone(),
                past: Mutex::default(),
                session: Arc::clone(session),
                wallet_id,
                draft_id: self.id,
                summary,
                records,
                owner,
                generation,
                signed: Mutex::new(None),
                mixed: Some(tx),
                coinjoin_send: r.fully_mixed_only && r.data.is_none(),
                address_book: r.address_book,
                phase: Mutex::new(Phase::Pending),
                attempts: tokio::sync::Mutex::new(()),
                lease: lease.map(|l| (l, artifact)),
                contact,
                own_inputs: None,
                held: Default::default(),
                again: Default::default(),
            }));
        }

        // The change address: fresh only when the plan has change. The
        // builder always budgets one; without change any P2PKH of the same
        // length (the first input's) keeps its estimate equal to the plan's.
        let change_address = match (&r.change, r.plan.change) {
            (ChangeTarget::Address(a), _) => a.clone(),
            (ChangeTarget::Auto, Some(_)) => {
                wallet.core().next_change_address_for_account(0).await?
            }
            (ChangeTarget::Auto, None) => r.plan.inputs[0].address.clone(),
        };
        if let Some(e) = expired() {
            return Err(e);
        }
        let signed = wallet
            .core()
            .finalize_transaction_with_chosen_inputs(
                r.builder(&change_address),
                &SEND_FUNDING_SOURCES,
                0,
                &signer,
            )
            .await
            .map_err(finalize_failure)?;

        if let Err(detail) = check_against_plan(signed.transaction(), &r.plan, &change_address) {
            wallet.core().abandon_transaction(&signed).await;
            return Err(detail.into_error());
        }

        let summary = summarize(
            signed.transaction(),
            &r,
            &recipient_mine,
            change_mine,
            change_address.script_pubkey(),
            external_sent,
            network,
        );
        let tx = signed.transaction();
        let owner = SpendOwner::Tx(tx.txid());
        let generation =
            session
                .spends
                .reserve(wallet_id, owner, tx.input.iter().map(|i| i.previous_output));
        drop(fence);
        let artifact = ArtifactId::from_txid(&signed.transaction().txid());
        if let Some(charge) = charge {
            charge.bind(artifact);
        }
        Ok(Arc::new(PreparedTx {
            asks: r.asks.clone(),
            past: Mutex::default(),
            session: Arc::clone(session),
            wallet_id,
            draft_id: self.id,
            summary,
            records: r.recipient_records(),
            owner,
            generation,
            signed: Mutex::new(Some(Arc::new(signed))),
            mixed: None,
            coinjoin_send: false,
            address_book: r.address_book,
            phase: Mutex::new(Phase::Pending),
            attempts: tokio::sync::Mutex::new(()),
            lease: lease.map(|l| (l, artifact)),
            contact,
            own_inputs: None,
            held: Default::default(),
            again: Default::default(),
        }))
    }

    /// A transaction the engine assembled and signed itself (a ProTx,
    /// MG-04 §2) as this draft's prepared transaction, made as the CoinJoin
    /// branch of `sign_and_reserve` makes one: its inputs reserved under
    /// `SpendOwner::Tx(txid)`, then the fence released and the charge bound
    /// to the txid. `maybe_out`: saved bytes that may already be on the
    /// network (MG-04 D7), handled as after a `BroadcastUnknown`: every
    /// outcome but acceptance is `BroadcastUnknown`, and nothing releases
    /// the inputs. `own_inputs`: see [`PreparedTx`]'s field.
    pub(crate) fn assembled(
        self: &Arc<Self>,
        tx: Transaction,
        summary: PreparedSummary,
        charge: SpendCharge,
        fence: CoinFence,
        maybe_out: bool,
        own_inputs: Option<Vec<OutPoint>>,
    ) -> Arc<PreparedTx> {
        let owner = SpendOwner::Tx(tx.txid());
        let generation = self.session.spends.reserve(
            self.wallet_id,
            owner,
            tx.input.iter().map(|i| i.previous_output),
        );
        drop(fence);
        let artifact = ArtifactId::from_txid(&tx.txid());
        let lease = charge.lease.clone();
        charge.bind(artifact);
        Arc::new(PreparedTx {
            asks: None,
            past: Mutex::default(),
            session: Arc::clone(&self.session),
            wallet_id: self.wallet_id,
            draft_id: self.id,
            summary,
            records: Vec::new(),
            owner,
            generation,
            signed: Mutex::new(None),
            mixed: Some(tx),
            coinjoin_send: false,
            address_book: true,
            phase: Mutex::new(if maybe_out {
                Phase::Unknown
            } else {
                Phase::Pending
            }),
            attempts: tokio::sync::Mutex::new(()),
            lease: Some((lease, artifact)),
            contact: None,
            own_inputs,
            held: Default::default(),
            again: Default::default(),
        })
    }

    fn check_mine(&self, prepared: &PreparedTx) -> Result<(), EngineError> {
        if prepared.draft_id != self.id {
            return Err(EngineError::InvalidArgument(
                "the prepared transaction belongs to another draft".into(),
            ));
        }
        Ok(())
    }

    /// Announces `prepared` and waits for dash-spv's acceptance verdict.
    ///
    /// First broadcast of a pending transaction:
    /// - accepted: `Ok`, the transaction is done;
    /// - never sent (SPV stopped, no peers, rejected before dispatch):
    ///   `NoPeers` / `BroadcastRejected`; the inputs are released (as
    ///   platform-wallet releases key-wallet's reservation on such a
    ///   rejection, for an immediate rebuild) and the prepared transaction is
    ///   spent, so the host prepares again with a new grant;
    /// - outcome unknown: `BroadcastUnknown`; the inputs stay reserved.
    ///
    /// Once a broadcast ended `BroadcastUnknown` the transaction may be on
    /// the network, so it is never released again (review M3): `broadcast`
    /// may be called again with the same handle (same transaction, same
    /// txid), and every outcome of such a repeat other than acceptance is
    /// `BroadcastUnknown`, its reason saying what this attempt saw (no
    /// peers, rejected before dispatch, no verdict). `abandon` is refused.
    /// The inputs stay reserved until the wallet sees them spent, by this
    /// transaction or a conflicting one (see [`PendingSpends`]), or the
    /// session closes.
    ///
    /// The payment's message and address-book entries are written once the
    /// broadcast was accepted or its outcome is unknown, never for a payment
    /// that was not sent (review M7).
    pub async fn broadcast(
        self: &Arc<Self>,
        prepared: Arc<PreparedTx>,
    ) -> Result<BroadcastOutcome, EngineError> {
        self.broadcast_candidate(prepared, None).await
    }

    /// Broadcasts through the normal send path and records the order's transaction
    /// in the same durable write as its send record, before the network hand-off.
    pub async fn broadcast_invoice(
        self: &Arc<Self>,
        prepared: Arc<PreparedTx>,
        key: [u8; 32],
    ) -> Result<BroadcastOutcome, EngineError> {
        self.broadcast_candidate(
            prepared,
            Some(InvoiceDispatch {
                key,
                deadline: None,
            }),
        )
        .await
    }

    /// Broadcasts an invoice-bound transaction only if it enters the network
    /// hand-off before `deadline`. A first attempt past `deadline` returns
    /// `SendFailure::Cancelled` without handing off; a repeat past `deadline`
    /// preserves `Phase::Unknown` and the invoice binding.
    pub async fn broadcast_invoice_before(
        self: &Arc<Self>,
        prepared: Arc<PreparedTx>,
        key: [u8; 32],
        deadline: tokio::time::Instant,
    ) -> Result<BroadcastOutcome, EngineError> {
        self.broadcast_candidate(
            prepared,
            Some(InvoiceDispatch {
                key,
                deadline: Some(deadline),
            }),
        )
        .await
    }

    async fn broadcast_candidate(
        self: &Arc<Self>,
        prepared: Arc<PreparedTx>,
        invoice: Option<InvoiceDispatch>,
    ) -> Result<BroadcastOutcome, EngineError> {
        self.check_mine(&prepared)?;
        let this = Arc::clone(self);
        self.session
            .on_runtime(async move {
                let _op = this.session.enter().await?;
                let _sending = this.session.payment_broadcasts();
                let answer = this.broadcast_inner_with_invoice(prepared, invoice).await;
                this.waits_no_more();
                answer
            })
            .await
    }

    /// The same payment, abandoned before, waits again, unless its marks were put back.
    async fn ends_abandon(&self, prepared: &PreparedTx) {
        let again = prepared.again.lock().unwrap().take();
        let Some(again) = again else { return };
        // Not sent, but its marks could not be put back.
        let held = prepared.held.lock().unwrap().is_some();
        match held {
            true => (self.session.hold_until_a_start(self.wallet_id, again, true)).await,
            false => self.session.waits_again(self.wallet_id, again).await,
        }
    }

    /// Records `prepared` as held this session, by txid, for the ProTx
    /// Discard (`WalletHistory::held_here`).
    fn note_held(&self, prepared: &PreparedTx) {
        if let Ok(txid) = prepared.summary.txid.parse::<dashcore::Txid>() {
            (self.session.hub.history).with_wallet(self.wallet_id, |h| h.held_here.insert(txid));
        }
    }

    pub(crate) async fn broadcast_inner(
        &self,
        prepared: Arc<PreparedTx>,
    ) -> Result<BroadcastOutcome, EngineError> {
        self.broadcast_inner_with_invoice(prepared, None).await
    }

    async fn broadcast_inner_with_invoice(
        &self,
        prepared: Arc<PreparedTx>,
        invoice: Option<InvoiceDispatch>,
    ) -> Result<BroadcastOutcome, EngineError> {
        // A contact payment's repeat waits for the attempt before it to
        // settle the contact; any other overlap is refused below.
        let _attempt = match prepared.contact {
            Some(_) => Some(prepared.attempts.lock().await),
            None => None,
        };
        // After an Abandon since it was prepared it is asked again: nothing is
        // sent, and it is released. Held until its sent mark is stored.
        let asks = (prepared.asks.as_ref()).filter(|_| *prepared.phase() == Phase::Pending);
        #[cfg(test)]
        crate::coins::pause_at(&self.session.hub.pause_hand_over).await;
        // One from the Shielded balance that is being sent is on no record yet:
        // it is waited for while nothing is held.
        if let Some(asks) = asks
            && let Err(e) =
                crate::platform::after_sends(&self.session, self.wallet_id, &asks.to).await
        {
            let _ = prepared.give_up().await;
            return Err(ContactError::from(e).into());
        }
        // One that waits for the contact is refused for that, and can be tried again.
        if asks.is_some()
            && let Some((pair, _)) = &prepared.contact
        {
            let own = Some(prepared.summary.txid.as_str());
            (self.session).check_payment_lock(self.wallet_id, pair, own)?;
        }
        let paying = match asks {
            Some(asks) => {
                let paying = self.session.paying(self.wallet_id).await;
                let coins = (prepared.summary.inputs.iter())
                    .map(|i| i.outpoint)
                    .collect();
                let past = (self.session).past_abandoned(self.wallet_id, asks, coins);
                match past.await {
                    Ok(past) => *prepared.past.lock().unwrap() = past,
                    Err(refused) => {
                        let _ = prepared.give_up().await;
                        return Err(refused);
                    }
                }
                if let Ok(txid) = prepared.summary.txid.parse() {
                    (self.session)
                        .keep_recipient(self.wallet_id, txid, asks, &prepared.records)
                        .await?;
                }
                Some(paying)
            }
            None => None,
        };
        // A contact payment's first broadcast is under way until its
        // outcome settled the contact (`settle_contact`). Taken before the
        // mark is written, so an abandon of the draft meanwhile is refused.
        // Read under the phase guard: `held` is set before the phase leaves
        // `Broadcasting`, so a repeat that sees `Unknown` sees it too.
        let invoice_deadline = invoice.and_then(|i| i.deadline);
        let (first, _in_flight) = {
            let mut phase = prepared.phase();
            if let Some(e) = prepared.held_error() {
                return Err(e);
            }
            let first = match *phase {
                Phase::Pending => true,
                Phase::Unknown => false,
                Phase::Broadcasting | Phase::Sent | Phase::Released => {
                    return Err(SendFailure::PreparedTxSpent.into());
                }
            };
            if invoice_deadline.is_some_and(|d| tokio::time::Instant::now() >= d) {
                return Err(if first {
                    SendFailure::Cancelled
                } else {
                    SendFailure::BroadcastUnknown {
                        reason: "the quote expired before this retry was sent".into(),
                    }
                }
                .into());
            }
            let in_flight = if first {
                self.claim_contact(&prepared)?
            } else {
                None
            };
            *phase = Phase::Broadcasting;
            (first, in_flight)
        };
        if first {
            self.record_contact(&prepared).await?;
        }
        #[cfg(any(test, all(debug_assertions, feature = "test-support")))]
        {
            let seam = self.broadcaster.lock().unwrap().clone();
            if let Some(seam) = seam {
                seam.after_record().await;
            }
        }
        // The evidence a later process restores this payment's spend
        // claims from (#88), stored before it can leave; again for a send
        // recovered with its outcome unknown, which may be its first.
        let invoice_key = invoice.map(|i| i.key);
        if let Err(e) = self.mark_sent(&prepared, true, invoice_key).await {
            let next = match first && self.drop_mark(&prepared, invoice_key).await {
                true => Phase::Pending,
                false => Phase::Unknown,
            };
            if first && next == Phase::Unknown {
                let message = match &e {
                    EngineError::Storage(m) => m.clone(),
                    other => other.to_string(),
                };
                *prepared.held.lock().unwrap() = Some(Held::Storage(message));
                self.note_held(&prepared);
            }
            self.settle_contact(&prepared, first, next).await;
            *prepared.phase() = next;
            let again = prepared.again.lock().unwrap().take();
            if let Some(again) = again {
                let hold = self
                    .session
                    .hold_until_a_start(self.wallet_id, again, false);
                hold.await;
            }
            return Err(e);
        }
        drop(paying);
        let came = self.session.hub.answers.now();
        let (mut outcome, mut next) = match &prepared.lease {
            Some((lease, artifact)) => {
                self.fenced(
                    &prepared,
                    lease,
                    *artifact,
                    first,
                    invoice.is_some(),
                    invoice_deadline,
                )
                .await
            }
            None => {
                let mut outcome = self
                    .dispatch(&prepared, first, invoice_deadline, invoice.is_some())
                    .await;
                if !first && matches!(&outcome, Err(EngineError::Send(SendFailure::Cancelled))) {
                    outcome = Err(SendFailure::BroadcastUnknown {
                        reason: "the quote expired before this retry was sent".into(),
                    }
                    .into());
                }
                let next = settle(first, &outcome);
                (outcome, next)
            }
        };
        // Never handed off: no copy may stay to be resent. One that cannot
        // be dropped keeps the payment held as maybe sent.
        let unsent = next == Phase::Released
            || (first && next == Phase::Pending && attempt_outcome(&outcome) == Outcome::NotSent);
        if unsent && !self.drop_mark(&prepared, invoice_key).await {
            next = Phase::Unknown;
            *prepared.held.lock().unwrap() = Some(Held::UntilRestart);
            self.note_held(&prepared);
            outcome = Err(SendFailure::HeldUntilRestart.into());
        }
        // The contact settles before the phase leaves `Broadcasting`.
        self.settle_contact(&prepared, first, next).await;
        *prepared.phase() = next;
        if next == Phase::Sent
            && let Ok(txid) = prepared.summary.txid.parse()
        {
            let payers = vec![self.wallet_id];
            self.session.note_answered(txid, payers, came).await;
        }
        if next == Phase::Sent
            && let Some(asks) = &prepared.asks
        {
            let past = std::mem::take(&mut *prepared.past.lock().unwrap());
            let (session, wallet) = (&self.session, self.wallet_id);
            crate::platform::payee_paid(session, wallet, &asks.to, &asks.accepted, &past).await;
        }
        match next {
            Phase::Sent => drop(prepared.release_claim()),
            // Never sent: release key-wallet's reservation (owner-guarded, a
            // no-op where platform-wallet already did) and the engine's.
            Phase::Released => prepared.release().await,
            Phase::Pending | Phase::Unknown | Phase::Broadcasting => {}
        }
        let dispatched = matches!(
            outcome,
            Ok(_) | Err(EngineError::Send(SendFailure::BroadcastUnknown { .. }))
        );
        self.ends_abandon(&prepared).await;
        if dispatched {
            if let Ok(txid) = prepared.summary.txid.parse::<dashcore::Txid>() {
                self.session.hub.note_announced(txid);
            }
            if let Err(e) = self
                .session
                .record_send_metadata(self.wallet_id, &prepared)
                .await
            {
                // The payment went out; losing its message or address-book
                // entries must not turn that into an error.
                tracing::warn!(error = %e, txid = %prepared.summary.txid,
                    "storing the payment's message and address-book entries failed");
            }
            // The spent coins and the new transaction change what the
            // wallet shows: re-read its state and let the pump announce it.
            if let Ok(manager) = self.session.manager() {
                self.session
                    .refresh_wallet_state(&manager, self.wallet_id)
                    .await;
            }
            self.session.hub.pump.mark_balances(self.wallet_id);
            self.session.hub.pump.mark_history(self.wallet_id, None);
        }
        outcome
    }

    /// A leased payment's hand-off through the dispatch fence (E0-04 §5.4,
    /// §5.5): the fence decides First, Resend or refusal, and the release
    /// follows the artifact's settlement, never this attempt alone. A lock
    /// before the hand-off is `send.cancelled`.
    async fn fenced(
        &self,
        prepared: &PreparedTx,
        lease: &Lease,
        artifact: ArtifactId,
        first: bool,
        invoice: bool,
        invoice_deadline: Option<tokio::time::Instant>,
    ) -> (Result<BroadcastOutcome, EngineError>, Phase) {
        let table = std::sync::Arc::clone(&lease.table);
        let wallet = self.wallet_id;
        let verdict = lease
            .scope(async move {
                table
                    .admit(AdmitRequest {
                        wallet,
                        artifact,
                        kind: ArtifactKind::CoreTx { asset_lock: false },
                        tracked_row: false,
                        scope: DispatchScope::current(),
                    })
                    .await
            })
            .await;
        let unknown = |reason: String| -> (Result<BroadcastOutcome, EngineError>, Phase) {
            (
                Err(SendFailure::BroadcastUnknown { reason }.into()),
                Phase::Unknown,
            )
        };
        let (result, settlement) = match verdict {
            Verdict::First(permit) => {
                // L5: the transport only before the permit's deadline, and
                // under it (`dispatch`).
                let deadline = match invoice_deadline {
                    Some(d) => permit.deadline().min(d),
                    None => permit.deadline(),
                };
                let result = self
                    .dispatch(prepared, first, Some(deadline), invoice)
                    .await;
                let s = permit.finish(attempt_outcome(&result));
                (result, s)
            }
            Verdict::Resend(guard) | Verdict::FirstUnleased(guard) => {
                let result = self
                    .dispatch(prepared, false, invoice_deadline, invoice)
                    .await;
                let s = guard.finish(attempt_outcome(&result));
                (result, s)
            }
            Verdict::Refused { .. } => {
                return (Err(SendFailure::Cancelled.into()), Phase::Released);
            }
            Verdict::Deferred => return unknown("the hand-off was deferred".into()),
        };
        if !first
            && matches!(
                &result,
                Err(EngineError::Send(SendFailure::OutpointUnavailable(_)))
            )
        {
            // Preserve uncertainty from the earlier attempt when refusing its replay.
            let phase = if settlement == Settlement::Sent {
                Phase::Sent
            } else {
                Phase::Unknown
            };
            return (result, phase);
        }
        match settlement {
            Settlement::Sent => (
                result.or_else(|_| {
                    Ok(BroadcastOutcome {
                        txid: artifact.to_string(),
                    })
                }),
                Phase::Sent,
            ),
            Settlement::DefinitelyUnsent => (result, Phase::Released),
            Settlement::MaybeOut => match result {
                Err(EngineError::Send(SendFailure::BroadcastUnknown { .. })) => {
                    (result, Phase::Unknown)
                }
                Err(e) => unknown(format!("another attempt may have sent it: {e}")),
                Ok(_) => unknown("accepted, but recorded as unknown".into()),
            },
        }
    }

    /// One broadcast attempt. `first`: the transaction was never handed to
    /// the network before. A repeat goes through platform-wallet's plain
    /// broadcast: its inputs are already held by the first dispatch's
    /// pending-spend fence, and re-sending the same transaction cannot spend
    /// them twice, so the finalized handle's reservation-age guard (which
    /// would refuse a repeat hours later) does not apply.
    ///
    /// `deadline`: a leased First's permit deadline (E0-04 L5). Every wait
    /// before the library is entered is bounded by it, and the library is
    /// entered only before it: a First past its deadline never dispatches
    /// (`Cancelled`, definitely unsent). The library call itself is
    /// bounded by it, checked before each poll (`LeaseTable::hand_off`);
    /// a cut is MaybeSent, and the
    /// library keeps the inputs fenced on that cancellation
    /// (`dispatch_unexpired`'s in-broadcast pin). The pinned library has
    /// no enqueue/acceptance split (L10), so a verdict later than the
    /// deadline arrives as `note_seen` instead.
    async fn dispatch(
        &self,
        prepared: &PreparedTx,
        first: bool,
        deadline: Option<tokio::time::Instant>,
        invoice: bool,
    ) -> Result<BroadcastOutcome, EngineError> {
        let signed = prepared.signed().clone();
        let signed = signed.as_ref();
        let tx = prepared
            .mixed
            .as_ref()
            .or_else(|| signed.map(|s| s.transaction()));
        let ready = async {
            let wallet = self.session.wallet(&self.wallet_id).await?;
            #[cfg(any(test, all(debug_assertions, feature = "test-support")))]
            let seam = self.broadcaster.lock().unwrap().clone();
            #[cfg(not(any(test, all(debug_assertions, feature = "test-support"))))]
            let seam = None::<()>;
            #[cfg(any(test, all(debug_assertions, feature = "test-support")))]
            if let Some(seam) = &seam {
                seam.before_entry().await;
            }
            if seam.is_none()
                && (!self.session.manager()?.spv().is_started()
                    || (invoice && self.session.hub.tracker().snapshot().connected_peers == 0))
            {
                // Nothing to send to; handled like dash-spv's never-sent
                // rejection.
                return Err(if first {
                    SendFailure::NoPeers
                } else {
                    SendFailure::BroadcastUnknown {
                        reason: "SPV is not running".into(),
                    }
                }
                .into());
            }
            if first && let Some(tx) = tx {
                let state = crate::wallet_read::info_of(&wallet).await?;
                let hub = &self.session.hub;
                let gone = hub.inputs_gone(self.wallet_id, &state.core_wallet, tx);
                if let Some(coin) = gone.first().copied() {
                    tracing::warn!(wallet = %self.wallet_id, %coin, "not sent: a coin of the payment is not there any more");
                    return Err(SendFailure::PreparedTxSpent.into());
                }
            }
            #[cfg(test)]
            crate::coins::pause_at(&self.session.hub.pause_hand_off).await;
            if self.check_dispatch_exclusions
                && let Some(tx) = tx
            {
                let state = crate::wallet_read::info_of(&wallet).await?;
                let (hub, core) = (&self.session.hub, &state.core_wallet);
                let again = crate::withhold::SentAgain { tx, origins: true };
                let excluded = match first {
                    true => hub.recovery_exclusions(self.wallet_id, core),
                    false => hub.recovery_exclusions_again(self.wallet_id, core, again),
                };
                if let Some(input) = tx
                    .input
                    .iter()
                    .find(|i| excluded.contains_key(&i.previous_output))
                {
                    return Err(SendFailure::OutpointUnavailable(input.previous_output).into());
                }
            }
            Ok::<_, EngineError>((wallet, seam))
        };
        let entered = &std::sync::OnceLock::new();
        // `Phase::Broadcasting` keeps abandon and drop away while the
        // broadcast awaits the network (up to about a minute).
        let handed = self
            .session
            .leases
            .hand_off(deadline, ready, |(wallet, seam)| async move {
                let _ = entered.set(std::time::Instant::now());
                let tx = tx?;
                #[cfg(any(test, all(debug_assertions, feature = "test-support")))]
                if let Some(seam) = seam {
                    return Some(seam.broadcast(tx, first).await);
                }
                #[cfg(not(any(test, all(debug_assertions, feature = "test-support"))))]
                let _: Option<()> = seam;
                let txid = tx.txid();
                let sent = self.session.handing(txid, async {
                    match (&prepared.mixed, signed) {
                        (None, Some(signed)) if first => {
                            wallet.core().broadcast_finalized_transaction(signed).await
                        }
                        _ => wallet.core().broadcast_transaction(tx).await,
                    }
                });
                Some(sent.await)
            })
            .await?;
        let sent = match handed {
            HandOff::Done(sent) => sent,
            // Never entered at or past the deadline.
            HandOff::NotEntered => return Err(SendFailure::Cancelled.into()),
            HandOff::Cut => {
                *self.goes_on.lock().unwrap() = entered.get().copied();
                return Err(SendFailure::BroadcastUnknown {
                    reason: "the lease's deadline passed during the hand-off".into(),
                }
                .into());
            }
        };
        let Some(sent) = sent else {
            return Err(SendFailure::PreparedTxSpent.into());
        };
        if first && invoice && matches!(sent, Err(PlatformWalletError::StaleReservation)) {
            return Err(SendFailure::PreparedTxSpent.into());
        }
        broadcast_result(sent, first)
    }

    /// Releases the inputs of `prepared`. Idempotent for a pending or
    /// released transaction; `PreparedTxSpent` once it was handed to the
    /// network (sent or outcome unknown).
    pub async fn abandon(self: &Arc<Self>, prepared: Arc<PreparedTx>) -> Result<(), EngineError> {
        self.check_mine(&prepared)?;
        self.waits_no_more();
        let session = Arc::clone(&self.session);
        self.session
            .on_runtime(async move {
                let _op = session.enter().await?;
                prepared.give_up().await
            })
            .await
    }
}

impl PreparedTx {
    /// Releases the inputs of one that was never handed to the network.
    async fn give_up(&self) -> Result<(), EngineError> {
        {
            let mut phase = self.phase();
            if let Some(e) = self.held_error() {
                return Err(e);
            }
            match *phase {
                Phase::Pending => *phase = Phase::Released,
                Phase::Released => return Ok(()),
                Phase::Broadcasting | Phase::Sent | Phase::Unknown => {
                    return Err(SendFailure::PreparedTxSpent.into());
                }
            }
        }
        self.release().await;
        Ok(())
    }
}

/// One library broadcast's result as the engine reports it. `first`: the
/// bytes had never been handed to the network before this attempt; after
/// that, whatever a repeat ran into, an earlier one may have reached it.
pub(crate) fn broadcast_result(
    sent: Result<dashcore::Txid, PlatformWalletError>,
    first: bool,
) -> Result<BroadcastOutcome, EngineError> {
    match sent {
        Ok(txid) => Ok(BroadcastOutcome {
            txid: txid.to_string(),
        }),
        Err(PlatformWalletError::TransactionBroadcastUnconfirmed(reason)) => {
            Err(SendFailure::BroadcastUnknown { reason }.into())
        }
        // It may have left before the wallet saw the lock that beat it.
        Err(e @ PlatformWalletError::TransactionSuperseded { .. }) => {
            Err(SendFailure::BroadcastUnknown {
                reason: e.to_string(),
            }
            .into())
        }
        Err(other) if !first => Err(SendFailure::BroadcastUnknown {
            reason: format!("not sent this time: {other}"),
        }
        .into()),
        Err(PlatformWalletError::TransactionBroadcast(reason)) => {
            Err(if reason_means_no_peers(&reason) {
                SendFailure::NoPeers
            } else {
                SendFailure::BroadcastRejected { reason }
            }
            .into())
        }
        Err(PlatformWalletError::StaleReservation) => Err(SendFailure::PreparedTxSpent.into()),
        Err(other) => Err(other.into()),
    }
}

/// The phase one broadcast attempt leaves a transaction in. `first`: it had
/// never been handed to the network before this attempt. A transaction that
/// may be on the network (a previous outcome was unknown) is never released.
fn settle(first: bool, outcome: &Result<BroadcastOutcome, EngineError>) -> Phase {
    match outcome {
        Ok(_) => Phase::Sent,
        Err(EngineError::Send(SendFailure::BroadcastUnknown { .. })) => Phase::Unknown,
        Err(EngineError::Send(
            SendFailure::NoPeers
            | SendFailure::BroadcastRejected { .. }
            | SendFailure::PreparedTxSpent,
        )) if first => Phase::Released,
        // Not dispatched (session closed, wallet gone): as before.
        Err(_) if first => Phase::Pending,
        Err(_) => Phase::Unknown,
    }
}

/// What one attempt says about its own bytes (E0-04 §5.5): only a
/// rejection before the network took them is a definite `NotSent`.
pub(crate) fn attempt_outcome(result: &Result<BroadcastOutcome, EngineError>) -> Outcome {
    match result {
        Ok(_) => Outcome::Sent,
        // `Cancelled`: a First past its deadline, never dispatched (L5).
        // `HeldUntilRestart`: one of these whose sent mark could not be
        // dropped.
        Err(EngineError::Send(
            SendFailure::NoPeers
            | SendFailure::BroadcastRejected { .. }
            | SendFailure::OutpointUnavailable(_)
            | SendFailure::PreparedTxSpent
            | SendFailure::Cancelled
            | SendFailure::HeldUntilRestart
            | SendFailure::RecordUnreadable,
        ))
        | Err(EngineError::NetworkNotOpen(_) | EngineError::WalletNotFound(_)) => Outcome::NotSent,
        Err(_) => Outcome::MaybeSent,
    }
}

/// How a stored hand-off code reads (MG-10 §4.4 rule 3): `Refused` exactly
/// for the codes of the errors [`attempt_outcome`] calls `NotSent`
/// (dw-appdb `INHERITED_REFUSED_CODES`, and [`REFUSED_SINCE_INHERITED`]); anything else, the
/// resend marker included, may have left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HandoffOutcome {
    Refused,
    Unknown,
}

/// Refusal codes newer than the migration that rewrote the inherited ones.
pub(crate) const REFUSED_SINCE_INHERITED: &[&str] = &[
    "send.held_until_restart",
    "send.outpoint_unavailable",
    "send.record_unreadable",
];

pub(crate) fn outcome_of_code(code: &str) -> HandoffOutcome {
    if dw_appdb::INHERITED_REFUSED_CODES.contains(&code) || REFUSED_SINCE_INHERITED.contains(&code)
    {
        HandoffOutcome::Refused
    } else {
        HandoffOutcome::Unknown
    }
}

/// dash-spv's never-sent rejections: client not started, no connected peer.
pub(crate) fn reason_means_no_peers(reason: &str) -> bool {
    let r = reason.to_ascii_lowercase();
    r.contains("not started")
        || r.contains("not connected")
        || r.contains("notconnected")
        || r.contains("no peer")
        || r.contains("no connected peer")
}

fn finalize_failure(e: PlatformWalletError) -> EngineError {
    match e {
        PlatformWalletError::InputMidBroadcast { outpoint } => {
            SendFailure::OutpointUnavailable(outpoint).into()
        }
        PlatformWalletError::CoreInsufficientFunds { available, .. }
        | PlatformWalletError::CorePooledInsufficientFunds { available, .. } => {
            SendFailure::AmountExceedsBalance {
                available: available.unwrap_or(0),
            }
            .into()
        }
        other => other.into(),
    }
}

enum Mismatch {
    MissingInput(OutPoint),
    Other(String),
}

impl Mismatch {
    fn into_error(self) -> EngineError {
        match self {
            Mismatch::MissingInput(o) => SendFailure::OutpointUnavailable(o).into(),
            Mismatch::Other(d) => {
                EngineError::Internal(format!("built transaction differs from the plan: {d}"))
            }
        }
    }
}

/// Core's collateral rule for a proposal fee (`IsCollateralValid`,
/// governance/object.cpp:833-844): every output P2PKH or unspendable. A
/// P2SH change output would burn the fee (MG-06 D1).
fn check_fee_outputs(tx: &Transaction) -> Result<(), EngineError> {
    match (tx.output.iter())
        .find(|o| !o.script_pubkey.is_p2pkh() && !o.script_pubkey.is_op_return())
    {
        Some(o) => Err(EngineError::Internal(format!(
            "a proposal fee output is neither P2PKH nor OP_RETURN: {}",
            o.script_pubkey
        ))),
        None => Ok(()),
    }
}

/// Verifies Maya's strict UTXO swap deposit layout before returning a signed tx:
/// `VOUT0` pays the vault, `VOUT1` is the zero-value `OP_RETURN` memo, and an
/// optional `VOUT2` returns change to `VIN0`'s scriptPubKey.
fn check_swap_deposit_outputs(
    tx: &Transaction,
    vault_script: &ScriptBuf,
    vault_value: u64,
    op_return: &ScriptBuf,
    vin0_script: &ScriptBuf,
) -> Result<(), EngineError> {
    let valid_count = tx.output.len() == 2 || tx.output.len() == 3;
    if !valid_count {
        return Err(EngineError::Internal(format!(
            "swap deposit must have 2 or 3 outputs, got {}",
            tx.output.len()
        )));
    }
    if tx.output[0].script_pubkey != *vault_script || tx.output[0].value != vault_value {
        return Err(EngineError::Internal(
            "swap deposit VOUT0 does not match vault output".into(),
        ));
    }
    if tx.output[1].script_pubkey != *op_return || tx.output[1].value != 0 {
        return Err(EngineError::Internal(
            "swap deposit VOUT1 does not match zero-value OP_RETURN memo".into(),
        ));
    }
    if let Some(change) = tx.output.get(2)
        && change.script_pubkey != *vin0_script
    {
        return Err(EngineError::Internal(
            "swap deposit VOUT2 change does not match VIN0 scriptPubKey".into(),
        ));
    }
    Ok(())
}

/// Checks that key-wallet built exactly the planned transaction.
fn check_against_plan(tx: &Transaction, plan: &Plan, change: &Address) -> Result<(), Mismatch> {
    let spent: HashSet<OutPoint> = tx.input.iter().map(|i| i.previous_output).collect();
    if let Some(missing) = plan.inputs.iter().find(|u| !spent.contains(&u.outpoint)) {
        return Err(Mismatch::MissingInput(missing.outpoint));
    }
    if tx.input.len() != plan.inputs.len() {
        return Err(Mismatch::Other(format!(
            "{} inputs instead of {}",
            tx.input.len(),
            plan.inputs.len()
        )));
    }
    let mut got: Vec<u64> = tx.output.iter().map(|o| o.value).collect();
    let mut want: Vec<u64> = plan.amounts.iter().copied().chain(plan.change).collect();
    got.sort_unstable();
    want.sort_unstable();
    if got != want {
        return Err(Mismatch::Other(format!(
            "outputs {got:?} instead of {want:?}"
        )));
    }
    let fee = plan.total_in() - tx.output.iter().map(|o| o.value).sum::<u64>();
    if fee != plan.fee {
        return Err(Mismatch::Other(format!(
            "fee {fee} instead of {}",
            plan.fee
        )));
    }
    if let Some(value) = plan.change {
        let script = change.script_pubkey();
        if !tx
            .output
            .iter()
            .any(|o| o.value == value && o.script_pubkey == script)
        {
            return Err(Mismatch::Other("change output missing".into()));
        }
    }
    Ok(())
}

fn summarize(
    tx: &Transaction,
    r: &Resolved,
    recipient_mine: &[bool],
    change_mine: bool,
    change_script: ScriptBuf,
    external_sent: u64,
    network: dashcore::Network,
) -> PreparedSummary {
    let size = dashcore::consensus::serialize(tx).len();
    let by_outpoint: HashMap<OutPoint, &Utxo> =
        r.plan.inputs.iter().map(|u| (u.outpoint, u)).collect();
    let inputs = tx
        .input
        .iter()
        .map(|i| {
            let utxo = by_outpoint.get(&i.previous_output);
            PreparedInput {
                outpoint: i.previous_output,
                address: utxo.map(|u| u.address.to_string()),
                amount: utxo.map(|u| u.value()).unwrap_or(0),
            }
        })
        .collect();
    // Match outputs to recipients by (script, amount); the rest is change.
    let mut unmatched: Vec<Option<usize>> = (0..r.recipients.len()).map(Some).collect();
    let mut owned_out = 0u64;
    let outputs = tx
        .output
        .iter()
        .map(|o| {
            let recipient = unmatched.iter_mut().find_map(|slot| {
                let i = (*slot)?;
                (r.recipients[i].address.script_pubkey() == o.script_pubkey
                    && r.plan.amounts[i] == o.value)
                    .then(|| slot.take())
                    .flatten()
            });
            let (is_change, is_mine, label) = match recipient {
                Some(i) => (false, recipient_mine[i], r.recipients[i].label.clone()),
                // A data output is neither change nor the wallet's.
                None => {
                    let is_change = o.script_pubkey == change_script;
                    (is_change, is_change && change_mine, None)
                }
            };
            if is_mine {
                owned_out += o.value;
            }
            PreparedOutput {
                address: Address::from_script(&o.script_pubkey, network)
                    .ok()
                    .map(|a| a.to_string()),
                amount: o.value,
                is_change,
                is_mine,
                label,
            }
        })
        .collect();
    let fee = r.plan.fee;
    PreparedSummary {
        txid: tx.txid().to_string(),
        fee,
        fee_rate_per_kb: fee.saturating_mul(1000) / size.max(1) as u64,
        size_bytes: size as u32,
        inputs,
        outputs,
        total_sent: r.plan.total_sent(),
        external_sent,
        total_debit: r.plan.total_in().saturating_sub(owned_out),
        waits_for_incoming: r.waits_for_incoming,
        spends_fully_mixed: r.spends_fully_mixed,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// Signed, inputs reserved, not handed to the network.
    Pending,
    /// A broadcast is running.
    Broadcasting,
    /// Accepted by the network.
    Sent,
    /// Handed to the network without an acceptance verdict.
    Unknown,
    /// Abandoned or never sent; inputs released.
    Released,
}

pub(crate) const COINJOIN_SEND_PREFIX: &str = "coinjoin.send.";

/// A signed transaction with its inputs reserved. Only
/// [`TxDraft::broadcast`] sends it; [`TxDraft::abandon`] or dropping it
/// while pending releases the inputs.
pub struct PreparedTx {
    session: Arc<NetworkSession>,
    wallet_id: WalletId,
    draft_id: u64,
    summary: PreparedSummary,
    /// (address, label, message) per recipient, written at broadcast.
    records: Vec<RecipientRecord>,
    /// Its claim on its inputs in the engine's reservations: released by
    /// this owner only, never by outpoint (DEC-179).
    owner: SpendOwner,
    generation: u64,
    signed: Mutex<Option<Arc<SignedCoreTransaction>>>,
    /// A payment signed by the engine (a CoinJoin-page payment, QT-051; a
    /// proposal fee; a swap deposit; an ordinary payment spending a
    /// CoinJoin-account denomination): no key-wallet reservation, only the
    /// engine's pending spends.
    mixed: Option<Transaction>,
    coinjoin_send: bool,
    /// False for a draft kept out of the address book.
    address_book: bool,
    phase: Mutex<Phase>,
    /// A contact payment's broadcasts, one at a time through the contact's
    /// settlement: a repeat waits for the attempt before it (DP3-01 D24).
    attempts: tokio::sync::Mutex<()>,
    /// Prepared under a lease: its hand-offs go through the dispatch
    /// fence, scoped to the lease, as this artifact (E0-04 §5.4).
    lease: Option<(Lease, ArtifactId)>,
    /// A contact payment: its pair and the reserved address it pays.
    contact: Option<(Pair, Address)>,
    /// The draft's, as it was planned.
    asks: Option<Asks>,
    /// What its first hand-off went past: kept while its outcome is unknown, for
    /// the try that sends it.
    past: Mutex<Past>,
    /// The wallet's inputs where the transaction spends other parties' too
    /// (a shared registration): the only coins its sent mark names, since a
    /// mark restores a claim on each coin it names at load (#170 case 17).
    /// `None`: every input is the wallet's.
    own_inputs: Option<Vec<OutPoint>>,
    /// Never handed off, but its sent mark may stand: neither sent again
    /// nor released until a restart.
    held: Mutex<Option<Held>>,
    /// The same payment, abandoned before this one was sent.
    again: Arc<Mutex<Option<crate::tx_actions::SentAgain>>>,
}

/// Why a [`PreparedTx`] is held: its sent mark could not be dropped after
/// a definite non-send, or the mark's first write and its drop both failed
/// (the mark is most likely not stored, so no Activity row is promised).
#[derive(Debug, Clone)]
enum Held {
    UntilRestart,
    Storage(String),
}

impl std::fmt::Debug for PreparedTx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreparedTx")
            .field("txid", &self.summary.txid)
            .field("phase", &*self.phase())
            .finish_non_exhaustive()
    }
}

impl PreparedTx {
    fn held_error(&self) -> Option<EngineError> {
        (self.held.lock().unwrap().clone()).map(|h| match h {
            Held::UntilRestart => SendFailure::HeldUntilRestart.into(),
            Held::Storage(m) => EngineError::Storage(m),
        })
    }

    pub fn summary(&self) -> &PreparedSummary {
        &self.summary
    }

    /// The signed transaction, consensus-encoded (hex in tests and dwcli).
    pub fn raw(&self) -> Option<Vec<u8>> {
        self.signed()
            .as_ref()
            .map(|s| dashcore::consensus::serialize(s.transaction()))
            .or_else(|| self.mixed.as_ref().map(dashcore::consensus::serialize))
    }

    /// The signed transaction.
    fn transaction(&self) -> Option<Transaction> {
        self.signed()
            .as_ref()
            .map(|s| s.transaction().clone())
            .or_else(|| self.mixed.clone())
    }

    fn phase(&self) -> std::sync::MutexGuard<'_, Phase> {
        self.phase.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Definitely not sent, its inputs and charge released (abandoned, or
    /// a first broadcast that never left).
    pub(crate) fn released(&self) -> bool {
        *self.phase() == Phase::Released
    }

    /// Not handed off yet. Means nothing left only for a leased hand-off:
    /// an unleased first broadcast can end `Pending` after a library error.
    pub(crate) fn pending(&self) -> bool {
        *self.phase() == Phase::Pending
    }

    /// Refunds a charge no admission took (a resend the fence ran as
    /// `Resend`, MG-04 D7); a no-op once one did.
    pub(crate) fn refund_unadmitted(&self) {
        if let Some((lease, artifact)) = &self.lease {
            lease
                .table
                .unbind_spend(lease.id(), lease.wallet(), *artifact);
        }
    }

    fn signed(&self) -> std::sync::MutexGuard<'_, Option<Arc<SignedCoreTransaction>>> {
        self.signed.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn release_claim(&self) -> ReleaseClaim {
        ReleaseClaim {
            session: Arc::clone(&self.session),
            wallet_id: self.wallet_id,
            owner: self.owner,
            generation: self.generation,
            running: false,
        }
    }

    async fn release(&self) {
        let claim = self.release_claim();
        self.refund_unadmitted();
        let signed = self.signed().take();
        if let Some(signed) = signed {
            claim.abandon(signed).await;
        }
    }
}

/// Dropping a pending transaction releases its inputs. Dropping one whose
/// outcome is unknown releases nothing: it may be on the network, so its
/// inputs stay reserved until the wallet sees them spent or the session
/// closes (platform-wallet's pending-spend fence holds them the same way).
impl Drop for PreparedTx {
    fn drop(&mut self) {
        if *self.phase() != Phase::Pending {
            return;
        }
        let mut claim = self.release_claim();
        self.refund_unadmitted();
        let Some(signed) = self.signed().take() else {
            return;
        };
        self.session.spends.release_started(self.wallet_id);
        claim.running = true;
        let session = Arc::clone(&self.session);
        self.session.rt.spawn(async move {
            if let Ok(_op) = session.enter().await {
                claim.abandon(signed).await;
            }
        });
    }
}

struct ReleaseClaim {
    session: Arc<NetworkSession>,
    wallet_id: WalletId,
    owner: SpendOwner,
    generation: u64,
    /// A dropped payment's release ([`PendingSpends::releases_settled`]):
    /// counted as running until the claim is gone.
    running: bool,
}

impl ReleaseClaim {
    async fn abandon(self, signed: Arc<SignedCoreTransaction>) {
        if let Ok(wallet) = self.session.wallet(&self.wallet_id).await {
            #[cfg(test)]
            let pause = self.session.hub.pause_release.lock().unwrap().take();
            #[cfg(test)]
            if let Some(pause) = &pause {
                pause.mark_reached();
                pause.release.notified().await;
            }
            // Keep the engine's claim until key-wallet frees its reservation.
            wallet.core().abandon_transaction(&signed).await;
            drop(self);
            #[cfg(test)]
            if let Some(pause) = pause {
                pause.done.store(true, Ordering::SeqCst);
            }
        }
    }
}

impl Drop for ReleaseClaim {
    fn drop(&mut self) {
        if self
            .session
            .spends
            .release_instance(&self.wallet_id, self.owner, self.generation)
        {
            self.session.hub.pump.mark_balances(self.wallet_id);
        }
        if self.running {
            self.session.spends.release_ended(&self.wallet_id);
        }
    }
}

impl TxDraft {
    /// Drops `prepared`'s sent mark; whether it went (a failure is logged),
    /// or stays on purpose: a load claimed its coins from it.
    async fn drop_mark(&self, prepared: &PreparedTx, invoice: Option<[u8; 32]>) -> bool {
        // A load this session claimed the payment's coins from its marks:
        // they're all that holds those coins, so they stay, and the payment
        // stays pending (Abandon frees the coins in History, after a restart
        // when the load couldn't read the payment).
        let claimed = (prepared.summary.txid.parse::<dashcore::Txid>()).is_ok_and(|t| {
            (self.session.hub.history)
                .read_wallet(&self.wallet_id, |h| h.claimed_at_load.contains(&t))
        });
        if claimed && prepared.again.lock().unwrap().is_none() {
            return true;
        }
        let dropped = self.mark_sent(prepared, false, invoice).await;
        if let Err(e) = &dropped {
            tracing::warn!(error = %e, "could not drop a payment's sent mark: it stays held as maybe sent");
        }
        dropped.is_ok()
    }

    /// Marks `prepared` as a payment this app sent, naming the wallet's
    /// coins it signed (`sent`), or removes the mark
    /// ([`crate::tx_actions::SENT_PREFIX`]). The same payment, abandoned before,
    /// no longer is, in the same write; removed, it is again.
    async fn mark_sent(
        &self,
        prepared: &PreparedTx,
        sent: bool,
        invoice: Option<[u8; 32]>,
    ) -> Result<(), EngineError> {
        let id = prepared.summary.txid.clone();
        let wallet = self.wallet_id;
        let scope = wallet.to_string();
        let is_own =
            |o: &OutPoint| (prepared.own_inputs.as_ref()).is_none_or(|own| own.contains(o));
        let mut own: Vec<_> = (prepared.summary.inputs.iter())
            .filter(|i| is_own(&i.outpoint))
            .map(|i| (i.outpoint, i.address.clone().map(|a| (i.amount, a))))
            .collect();
        let listed: HashSet<OutPoint> = own.iter().map(|(coin, _)| *coin).collect();
        // A repeat's summary can lack some of the wallet's own.
        own.extend(
            (prepared.own_inputs.iter().flatten())
                .filter(|coin| !listed.contains(*coin))
                .map(|coin| (*coin, None)),
        );
        let tx = prepared.transaction();
        // The coins an earlier write may have saved that stay: this wallet's
        // inputs of the transaction (a shared registration's recorded
        // contribution, not a co-party's).
        let ours: HashSet<OutPoint> = match &prepared.own_inputs {
            Some(own) => own.iter().copied().collect(),
            None => (tx.iter())
                .flat_map(|tx| tx.input.iter().map(|i| i.previous_output))
                .collect(),
        };
        let again = Arc::clone(&prepared.again);
        let listed = self.session.lists_abandoned(self.wallet_id, &id);
        self.session
            .appdb_op(move |db| {
                #[cfg(all(test, debug_assertions))]
                db.fault_point(SENT_MARK_FAULT, dw_appdb::fault::Stage::Before)?;
                let writes = if sent {
                    let txid = dashcore::Txid::from_str(&id)
                        .map_err(|e| dw_appdb::AppDbError::Invalid(e.to_string()))?;
                    let sent = crate::tx_actions::sent_writes(
                        db,
                        &scope,
                        (txid, tx.as_ref()),
                        &own,
                        &ours,
                        listed,
                    )?;
                    // Kept before the write, which can be stored and still fail.
                    if sent.again.is_some() {
                        *again.lock().unwrap() = sent.again;
                    }
                    sent.writes
                } else {
                    match &*again.lock().unwrap() {
                        Some(again) => again.before.clone(),
                        None => crate::tx_actions::unsent_writes(&id),
                    }
                };
                let writes = crate::tx_actions::as_settings(&writes);
                let txid = id;
                let Some(invoice) = invoice else {
                    db.set_settings_durable(&scope, &writes)?;
                    #[cfg(all(test, debug_assertions))]
                    db.fault_point(SENT_MARK_FAULT, dw_appdb::fault::Stage::After)?;
                    return Ok(());
                };
                let key = hex::encode(invoice);
                let existing = db.setting(INVOICE_SCOPE, &key)?;
                let bound = match &existing {
                    Some(id) => Some(id.clone()),
                    None => crate::tx_actions::restored_invoice_binding(db, &scope, &key)?,
                };
                if bound.as_deref().is_some_and(|id| id != txid) {
                    return if sent {
                        Err(dw_appdb::AppDbError::Invalid(
                            "the invoice already has a different transaction".into(),
                        ))
                    } else {
                        db.set_settings_durable(&scope, &writes)
                    };
                }
                let mut scoped: Vec<_> = writes
                    .iter()
                    .map(|(key, value)| (scope.as_str(), *key, *value))
                    .collect();
                let reverse = crate::tx_actions::invoice_tx_key(&txid);
                scoped.push((INVOICE_SCOPE, key.as_str(), sent.then_some(txid.as_str())));
                scoped.push((&scope, &reverse, sent.then_some(key.as_str())));
                let beside = route_more::mark_write(db, wallet, &invoice, &txid, sent)?;
                if let Some((key, value)) = &beside {
                    scoped.push((&scope, key, value.as_deref()));
                }
                if !db.set_scoped_settings_if_durable(
                    Some((INVOICE_SCOPE, &key, existing.as_deref())),
                    &scoped,
                )? {
                    return Err(dw_appdb::AppDbError::Invalid(
                        "the invoice payment changed".into(),
                    ));
                }
                Ok(())
            })
            .await?;
        if !sent {
            *prepared.again.lock().unwrap() = None;
        }
        Ok(())
    }
}

/// A test's fault point on the sent mark's write, failing it before the
/// hand-off.
#[cfg(all(test, debug_assertions))]
pub(crate) const SENT_MARK_FAULT: &str = "send.sent_mark";

impl NetworkSession {
    /// Stores the payment's messages and adds its recipients to the address
    /// book, as dash-qt's `WalletModel::sendCoins` does after a send, with
    /// one difference (review M7, dash-qt quirk #6): a label is never
    /// replaced. A recipient not yet listed is added (Send, or Receive for
    /// one of the wallet's own addresses) with its label, or unlabelled; a
    /// listed entry without a label gets the recipient's label; a listed
    /// entry with a label, of either purpose, is left as it is. Called once
    /// a broadcast was accepted or its outcome is unknown.
    async fn record_send_metadata(
        &self,
        wallet_id: WalletId,
        prepared: &PreparedTx,
    ) -> Result<(), EngineError> {
        self.save_send_metadata(
            wallet_id,
            prepared.summary.txid.clone(),
            &prepared.records,
            MetadataPolicy {
                address_book: prepared.contact.is_none() && prepared.address_book,
                coinjoin_send: prepared.coinjoin_send,
            },
        )
        .await
    }

    async fn save_send_metadata(
        &self,
        wallet_id: WalletId,
        txid: String,
        records: &[RecipientRecord],
        policy: MetadataPolicy,
    ) -> Result<(), EngineError> {
        let messages: Vec<&str> = records
            .iter()
            .filter_map(|(_, _, m)| m.as_deref())
            .collect();
        let message = (!messages.is_empty()).then(|| messages.join("\n"));
        // A contact payment's address changes with every payment: the
        // contacts list names its payee, the address book does not (D10).
        // Nor does it name a one-time address such as a swap deposit.
        let records = if policy.address_book { records } else { &[] };
        // After the hand-off: a wallet closed meanwhile keeps the payment
        // sent and skips what only it would show.
        let skipped = || {
            tracing::warn!(wallet = %wallet_id, "the wallet closed: a payment's message and address-book entries were not stored");
            Ok(())
        };
        let Ok(wallet) = self.wallet(&wallet_id).await else {
            return skipped();
        };
        #[cfg(test)]
        crate::coins::pause_at(&self.hub.pause_metadata).await;
        let parsed_addrs: Vec<Option<Address>> = records
            .iter()
            .map(|(a, _, _)| Address::from_str(a).ok().map(|a| a.assume_checked()))
            .collect();
        let owned: Vec<bool> = {
            let Ok(state) = crate::wallet_read::info_of(&wallet).await else {
                return skipped();
            };
            parsed_addrs
                .iter()
                .map(|a| {
                    a.as_ref()
                        .is_some_and(|a| crate::coins::wallet_funds_address(&state.core_wallet, a))
                })
                .collect()
        };
        // Sending directly to another open wallet rotates its receive address on every payment,
        // so an unlabelled send to one of our own wallets adds no blank address-book entry.
        let other_wallet_owned: Vec<bool> = if let Ok(manager) = self.manager() {
            let wm = manager.wallet_manager_arc();
            let wm = wm.read().await;
            parsed_addrs
                .iter()
                .map(|addr| {
                    addr.as_ref().is_some_and(|a| {
                        wm.list_wallets().iter().any(|other_id| {
                            **other_id != wallet_id.0
                                && wm.get_wallet_info(other_id).is_some_and(|info| {
                                    crate::coins::wallet_funds_address(&info.core_wallet, a)
                                })
                        })
                    })
                })
                .collect()
        } else {
            vec![false; records.len()]
        };
        let entries: Vec<(String, Option<String>, bool, bool)> = records
            .iter()
            .zip(owned)
            .zip(other_wallet_owned)
            .map(|(((a, l, _), mine), other)| (a.clone(), l.clone(), mine, other))
            .collect();
        let id = wallet_id.to_string();
        self.appdb_op(move |db| {
            let now = now_secs();
            if policy.coinjoin_send {
                db.set_setting(&id, &format!("{COINJOIN_SEND_PREFIX}{txid}"), Some("1"))?;
            }
            if let Some(m) = &message {
                db.set_tx_message(&id, &txid, Some(m), now)?;
            }
            for (address, label, mine, other_wallet) in &entries {
                // The address's current label, whether or not it is listed.
                let current = db
                    .label(&id, dw_appdb::LabelKind::Address, address)?
                    .filter(|l| !l.is_empty());
                match db.book_entry(&id, address)? {
                    Some(entry) => {
                        if let (None, Some(label)) = (&current, label) {
                            db.upsert_book_entry(&id, address, entry.purpose, label, now)?;
                        }
                    }
                    None => {
                        if *other_wallet && label.is_none() && current.is_none() {
                            continue;
                        }
                        let purpose = if *mine {
                            dw_appdb::BookPurpose::Receive
                        } else {
                            dw_appdb::BookPurpose::Send
                        };
                        let label = current.as_deref().or(label.as_deref()).unwrap_or("");
                        db.upsert_book_entry(&id, address, purpose, label, now)?;
                    }
                }
            }
            Ok(())
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ADDR: &str = "yQWsoTNJq59DqBg4Z2Qup3k3qchPaWz29n";

    fn rc(address: &str, amount: u64) -> Recipient {
        Recipient {
            address: address.into(),
            amount,
            subtract_fee_from_amount: false,
            label: None,
            message: None,
        }
    }

    /// MG-06 D1: Core's collateral rule, every output P2PKH or `OP_RETURN`.
    #[test]
    fn a_fee_with_a_p2sh_output_is_refused() {
        let out = |script_pubkey| TxOut {
            value: 1,
            script_pubkey,
        };
        let data = out(ScriptBuf::new_op_return(&[7u8; 32]));
        let p2pkh = out(ScriptBuf::new_p2pkh(&dashcore::PubkeyHash::all_zeros()));
        let p2sh = out(ScriptBuf::new_p2sh(&dashcore::ScriptHash::all_zeros()));
        let tx = |output| Transaction {
            version: 3,
            lock_time: 0,
            input: Vec::new(),
            output,
            special_transaction_payload: None,
        };
        assert!(check_fee_outputs(&tx(vec![data.clone(), p2pkh])).is_ok());
        assert!(check_fee_outputs(&tx(vec![data, p2sh])).is_err());
    }

    #[test]
    fn recipients_are_validated_with_indices() {
        let net = dashcore::Network::Regtest;
        assert_eq!(
            validate_recipients(vec![], net).unwrap_err(),
            SendFailure::NoRecipients
        );
        let e = validate_recipients(vec![rc(ADDR, 1000), rc("nonsense", 1000)], net).unwrap_err();
        assert_eq!(e, SendFailure::InvalidAddress { index: 1 });
        let e = validate_recipients(vec![rc(ADDR, 0)], net).unwrap_err();
        assert_eq!(e, SendFailure::InvalidAmount { index: 0 });
        let e = validate_recipients(vec![rc(ADDR, MAX_MONEY + 1)], net).unwrap_err();
        assert_eq!(e, SendFailure::InvalidAmount { index: 0 });
        let e = validate_recipients(vec![rc(ADDR, 545)], net).unwrap_err();
        assert_eq!(e, SendFailure::DustAmount { index: 0 });
        validate_recipients(vec![rc(ADDR, 546)], net).unwrap();
        validate_recipients(vec![rc(ADDR, 1000), rc(ADDR, 2000)], net).unwrap();
        // A mainnet address on regtest.
        let e = validate_recipients(vec![rc("XwnLY9Tf7Zsef8gMGL2fhWA9ZmMjt4KPwg", 1000)], net)
            .unwrap_err();
        assert_eq!(e, SendFailure::InvalidAddress { index: 0 });
        let other = Address::new(
            net,
            Payload::PubkeyHash(PubkeyHash::from_byte_array([5; 20])),
        );
        let e = validate_recipients(vec![rc(ADDR, MAX_MONEY), rc(&other.to_string(), 1000)], net)
            .unwrap_err();
        assert_eq!(e, SendFailure::InvalidAmount { index: 1 });
        // A Platform (DIP-18) address is rejected with its own code
        // (testdata/address_cases.json).
        let platform = "tdash1kpauhq3lu52qdjqzxtx34wr4zsxangwrg5ddkfkq";
        let e = validate_recipients(vec![rc(ADDR, 1000), rc(platform, 1000)], net).unwrap_err();
        assert_eq!(e, SendFailure::PlatformAddress { index: 1 });
    }

    #[test]
    fn fee_modes_are_bounded() {
        assert_eq!(
            FeeMode::Recommended { target_blocks: 6 }.rate().unwrap(),
            FeeRate::new(100_000)
        );
        assert!(FeeMode::Recommended { target_blocks: 0 }.rate().is_err());
        assert!(
            FeeMode::Recommended {
                target_blocks: 1009
            }
            .rate()
            .is_err()
        );
        assert!(FeeMode::PerKb(999).rate().is_err());
        assert_eq!(FeeMode::PerKb(1000).rate().unwrap(), FeeRate::new(1000));
        assert!(FeeMode::PerKb(MAX_FEE_PER_KB + 1).rate().is_err());
    }

    #[test]
    fn the_libraries_no_peers_rejection_is_reported_as_no_peers() {
        let library = "SPV broadcast not sent: no connected peers";
        assert!(reason_means_no_peers(library));
        let sent = broadcast_result(
            Err(PlatformWalletError::TransactionBroadcast(library.into())),
            true,
        );
        assert!(matches!(sent, Err(EngineError::Send(SendFailure::NoPeers))));
        for old in ["not started", "NotConnected", "not connected", "no peers"] {
            assert!(reason_means_no_peers(old), "{old}");
        }
        assert!(!reason_means_no_peers("bad-txns-inputs-missingorspent"));
    }

    /// The wallet can learn of the lock that beat a payment after its first
    /// send left.
    #[test]
    fn a_payment_the_library_calls_beaten_has_an_unknown_outcome() {
        for first in [true, false] {
            let sent = broadcast_result(
                Err(PlatformWalletError::TransactionSuperseded {
                    txid: dashcore::Txid::from_byte_array([1; 32]),
                    by: dashcore::Txid::from_byte_array([2; 32]),
                }),
                first,
            );
            assert_eq!(attempt_outcome(&sent), Outcome::MaybeSent);
            assert_eq!(settle(first, &sent), Phase::Unknown);
        }
    }

    #[test]
    fn a_transaction_that_may_be_on_the_network_is_never_released() {
        let accepted: Result<BroadcastOutcome, EngineError> = Ok(BroadcastOutcome {
            txid: "ab".repeat(32),
        });
        let unknown = || {
            Err(SendFailure::BroadcastUnknown {
                reason: "no verdict".into(),
            }
            .into())
        };
        let never_sent = [
            SendFailure::NoPeers,
            SendFailure::BroadcastRejected {
                reason: "not connected".into(),
            },
            SendFailure::PreparedTxSpent,
        ];
        let closed = || Err(EngineError::NetworkNotOpen("regtest".into()));

        // First broadcast of a pending transaction.
        assert_eq!(settle(true, &accepted), Phase::Sent);
        assert_eq!(settle(true, &unknown()), Phase::Unknown);
        for f in &never_sent {
            assert_eq!(settle(true, &Err(f.clone().into())), Phase::Released);
        }
        assert_eq!(settle(true, &closed()), Phase::Pending);
        // Review L5: errors raised before dispatch leave a first broadcast
        // pending (not dispatched); hosts report them as definite failures.
        let pre_dispatch: [fn() -> EngineError; 6] = [
            || EngineError::WalletNotFound("w".into()),
            || EngineError::InvalidArgument("other draft".into()),
            || EngineError::Wallet("w".into()),
            || EngineError::Storage("s".into()),
            || EngineError::Spv("s".into()),
            || EngineError::Io("i".into()),
        ];
        for e in pre_dispatch {
            assert_eq!(settle(true, &Err(e())), Phase::Pending, "{:?}", e());
            assert_eq!(settle(false, &Err(e())), Phase::Unknown, "{:?}", e());
        }

        // A repeat after an unknown outcome.
        assert_eq!(settle(false, &accepted), Phase::Sent);
        assert_eq!(settle(false, &unknown()), Phase::Unknown);
        for f in &never_sent {
            assert_eq!(settle(false, &Err(f.clone().into())), Phase::Unknown);
        }
        assert_eq!(settle(false, &closed()), Phase::Unknown);
    }

    #[test]
    fn pending_spends_track_per_wallet() {
        let p = PendingSpends::default();
        let w = WalletId([1; 32]);
        let o = OutPoint::new(dashcore::Txid::from_byte_array([2; 32]), 0);
        let owner = SpendOwner::Tx(dashcore::Txid::from_byte_array([3; 32]));
        p.reserve(w, owner, [o]);
        assert!(p.snapshot(&w).contains(&o));
        assert!(p.snapshot(&WalletId([9; 32])).is_empty());
        p.retain_unspent(&w, &HashSet::new());
        assert!(p.snapshot(&w).is_empty());
        p.reserve(w, owner, [o]);
        p.release(&w, owner);
        assert!(p.snapshot(&w).is_empty());
    }

    /// DEC-179: a release removes only its owner's claim; the coin stays
    /// reserved while another owner holds it.
    #[test]
    fn a_release_frees_only_its_owners_claim() {
        let p = PendingSpends::default();
        let w = WalletId([1; 32]);
        let shared = OutPoint::new(dashcore::Txid::from_byte_array([2; 32]), 0);
        let own = OutPoint::new(dashcore::Txid::from_byte_array([2; 32]), 1);
        let tx = SpendOwner::Tx(dashcore::Txid::from_byte_array([3; 32]));
        let mixing = SpendOwner::mixing_session();
        assert_ne!(mixing, SpendOwner::mixing_session());
        p.reserve(w, tx, [shared, own]);
        p.reserve(w, mixing, [shared]);

        p.release(&w, tx);
        assert_eq!(p.snapshot(&w), HashSet::from([shared]));
        assert!(p.held_by(&w, tx).is_empty());

        // Releasing a coin the owner never claimed changes nothing.
        p.release_some(&w, tx, [shared]);
        assert_eq!(p.held_by(&w, mixing), HashSet::from([shared]));
        p.release_some(&w, mixing, [own]);
        assert_eq!(p.snapshot(&w), HashSet::from([shared]));
        p.release_some(&w, mixing, [shared]);
        assert!(p.snapshot(&w).is_empty());
    }
}
