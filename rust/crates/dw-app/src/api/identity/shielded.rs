//! Shielded funds (m4 §2.13): the wallet's account in Platform's shielded
//! pool. What leaves Core is in duffs (numbers); what the pool holds and
//! spends is in credits (decimal strings).

use dw_engine::platform as engine;
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use zeroize::Zeroizing;

use super::flows::GrantRequest;
use super::platform_addresses::PurchaseIntent;
use crate::dto::mirror_enum;
use crate::dto::platform::{DispatchStateName, PendingDispatch};
use crate::error::{AppError, EngineCode};

/// A credit amount the renderer sends as a decimal string.
pub(super) fn parse_credits(credits: &str) -> Result<u64, AppError> {
    credits.parse().map_err(|_| {
        AppError::new(
            EngineCode::InvalidArgument,
            "credits must be a decimal string",
        )
    })
}

/// Where the wallet's shielded account stands. When `active` is false the
/// network does not take shielded transitions yet ("Shielded is not active
/// on this network yet") and the other fields are empty.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ShieldedStatus {
    pub active: bool,
    pub protocol_version: u32,
    pub activation_version: u32,
    /// The ledger is established (keys bound, notes restored or scanned);
    /// until then `balance` is not a reading and spends are refused.
    pub ready: bool,
    /// Spendable credits.
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub balance: u64,
    /// Credits the wallet's own operations left or brought it that no pass
    /// has found yet (a payment's change); not in `balance`, and no figure to
    /// show. `null` while that is not known.
    #[ts(type = "string | null")]
    #[serde(with = "crate::dto::credits::option")]
    pub unseen: Option<u64>,
    /// Credits of activity still pending, either direction.
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub pending: u64,
    /// Core → Shielded locks not applied yet (`resumeShield`); empty until
    /// the dispatch journal is read.
    pub pending_shields: Vec<PendingShield>,
    /// Spends whose result is not confirmed yet (`pending`), until a sync
    /// pass resolves each. Offer no retry.
    pub unresolved_spends: Vec<UnresolvedSpend>,
    /// Spends that may still go through, whose notes stay held (out of
    /// `balance`) until the network shows they can no longer go through.
    /// Offer no retry.
    pub held_spends: Vec<HeldSpend>,
    /// Credits the `heldSpends` hold; "0" when nothing is held.
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub held: u64,
    /// Spends from before a restart whose result is not known and whose
    /// record was lost: one may still go through, so every send and
    /// unshield needs `confirmUnrecorded` until a sync shows all its notes
    /// spent (`shielded.unrecorded_spend`).
    pub unrecorded_spends: Vec<UnrecordedSpend>,
    /// The note-tree position scanned to; `null` before a completed scan.
    pub synced_index: Option<u64>,
    /// When the pool was last scanned, or last proved unchanged with nothing
    /// to scan. Unix seconds, this session.
    pub last_sync_at: Option<u64>,
    pub syncing: bool,
    /// The prover is ready, so a spend proves at once.
    pub prover_ready: bool,
    /// This build can send, unshield and pay a contact from Shielded. When
    /// false those calls, and a new shield into the pool, refuse
    /// `platform.unavailable`; finishing a shield already sent, receive,
    /// sync and balance still work.
    pub spends_available: bool,
    /// Whether the viewing key is bound, or what holds its first bind;
    /// `null` while the network is not active. Once bound the receive
    /// address reads before any scan.
    pub account: Option<ShieldedAccount>,
    /// The running pass's progress through the pool's note tree
    /// (network-wide); `null` while no pass runs or before it knows the
    /// pool's size.
    pub scan: Option<ShieldedScanProgress>,
    /// The last sync pass failed; cleared by the next one that succeeds.
    pub last_pass_failed: bool,
    /// Reason a local safety hold stopped the last pass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub last_pass_failure_reason: Option<String>,
}

/// Where the shielded account's viewing key stands. `locked` and
/// `mixingOnly` clear with a full unlock; `watchOnly` does not clear.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ShieldedAccount {
    Bound,
    Binding,
    Locked,
    MixingOnly,
    WatchOnly,
}

mirror_enum!(engine::ShieldedAccount => ShieldedAccount {
    Bound, Binding, Locked, MixingOnly, WatchOnly
});

/// Tree positions a pass scanned of the pool's notes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ShieldedScanProgress {
    pub checked: u64,
    pub total: u64,
}

impl From<engine::ShieldedScanProgress> for ShieldedScanProgress {
    fn from(p: engine::ShieldedScanProgress) -> Self {
        let engine::ShieldedScanProgress { checked, total } = p;
        ShieldedScanProgress { checked, total }
    }
}

/// Where the wallet's Shielded sync stands, for the status bar, Sync
/// progress and Receive; read with no read of the note store, so it answers
/// while a pass runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ShieldedSyncInfo {
    /// The network takes shielded transitions and the session runs Platform.
    pub active: bool,
    /// `binding` for a key a status read binds next; `null` while not active.
    pub account: Option<ShieldedAccount>,
    /// A pass scanned the account this session, or a status read found its
    /// ledger ready.
    pub established: bool,
    /// This device found Dash in the wallet's Shielded balance, or recorded
    /// an operation of it: before it is `established`, that balance is worth
    /// waiting for. `null` while the records can't be read.
    pub used: Option<bool>,
    /// A pass scanned all of the account on this device, in this session or
    /// an earlier one. Absent while that can't be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub looked_before: Option<bool>,
    /// A pass is running.
    pub syncing: bool,
    pub scan: Option<ShieldedScanProgress>,
    /// The wallet's last pass this session failed, until one succeeds.
    pub last_pass_failed: bool,
    /// Reason a local safety hold stopped the last pass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub last_pass_failure_reason: Option<String>,
    /// As `ShieldedStatus.spendsAvailable`, and read on an inactive network
    /// too.
    pub spends_available: bool,
}

impl From<engine::ShieldedSyncInfo> for ShieldedSyncInfo {
    fn from(s: engine::ShieldedSyncInfo) -> Self {
        let engine::ShieldedSyncInfo {
            active,
            account,
            established,
            used,
            looked_before,
            syncing,
            scan,
            last_pass_failed,
            last_pass_failure_reason,
            spends_available,
        } = s;
        ShieldedSyncInfo {
            active,
            account: account.map(Into::into),
            established,
            used,
            looked_before,
            syncing,
            scan: scan.map(Into::into),
            last_pass_failed,
            last_pass_failure_reason,
            spends_available,
        }
    }
}

impl From<engine::ShieldedStatus> for ShieldedStatus {
    fn from(s: engine::ShieldedStatus) -> Self {
        let engine::ShieldedStatus {
            active,
            protocol_version,
            activation_version,
            ready,
            balance,
            unseen,
            pending,
            pending_shields,
            unresolved_spends,
            held_spends,
            held,
            unrecorded_spends,
            synced_index,
            last_sync_at,
            syncing,
            prover_ready,
            spends_available,
            account,
            scan,
            last_pass_failed,
            last_pass_failure_reason,
        } = s;
        ShieldedStatus {
            active,
            protocol_version,
            activation_version,
            ready,
            balance,
            unseen,
            pending,
            pending_shields: pending_shields.into_iter().map(Into::into).collect(),
            unresolved_spends: unresolved_spends.into_iter().map(Into::into).collect(),
            held_spends: held_spends.into_iter().map(Into::into).collect(),
            held,
            unrecorded_spends: unrecorded_spends.into_iter().map(Into::into).collect(),
            synced_index,
            last_sync_at,
            syncing,
            prover_ready,
            spends_available,
            account: account.map(Into::into),
            scan: scan.map(Into::into),
            last_pass_failed,
            last_pass_failure_reason,
        }
    }
}

/// A shielded receive address (bech32m, `dash1z…` / `tdash1z…`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ShieldedAddress {
    pub address: String,
    pub account: u32,
}

impl From<engine::ShieldedAddress> for ShieldedAddress {
    fn from(a: engine::ShieldedAddress) -> Self {
        let engine::ShieldedAddress { address, account } = a;
        ShieldedAddress { address, account }
    }
}

/// The Shielded balance's fundraising address: the account's external
/// address at diversifier index 1, never its default address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ShieldedFundraising {
    pub address: String,
    pub account: u32,
    pub diversifier_index: u32,
    /// The notes the Shielded balance has received so far, spent ones
    /// included: payments into it and the change of its own spends, which
    /// the wallet cannot tell apart. What the viewing key would show today.
    /// `null` while the wallet is still checking (no scan completed since
    /// launch).
    pub received_notes: Option<u32>,
}

impl From<engine::ShieldedFundraising> for ShieldedFundraising {
    fn from(f: engine::ShieldedFundraising) -> Self {
        let engine::ShieldedFundraising {
            address,
            account,
            diversifier_index,
            received_notes,
        } = f;
        ShieldedFundraising {
            address,
            account,
            diversifier_index,
            received_notes,
        }
    }
}

/// The Shielded balance's incoming viewing key (`dashivk1…` /
/// `tdashivk1…`). Secret: it shows every payment the balance receives.
#[derive(PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ShieldedViewingKey {
    #[ts(type = "string")]
    pub key: Zeroizing<String>,
}

impl std::fmt::Debug for ShieldedViewingKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ShieldedViewingKey(<redacted>)")
    }
}

impl From<engine::ShieldedViewingKey> for ShieldedViewingKey {
    fn from(k: engine::ShieldedViewingKey) -> Self {
        ShieldedViewingKey { key: k.key }
    }
}

/// How much of the Core balance a shield or an "Add from Dash wallet"
/// moves: `duffs`, its fee on top, or everything the Dash wallet can fund
/// a lock from, payments from contacts included (Max), the fee out of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum FundAmount {
    Duffs { duffs: u64 },
    All,
    AllWithMixed,
    QuotedAll { coin_set: String },
}

impl From<FundAmount> for engine::FundAmount {
    fn from(a: FundAmount) -> Self {
        match a {
            FundAmount::Duffs { duffs } => Self::Duffs { duffs },
            FundAmount::All => Self::All,
            FundAmount::AllWithMixed => Self::AllWithMixed,
            FundAmount::QuotedAll { coin_set } => {
                let mut decoded = [0; 32];
                match hex::decode_to_slice(coin_set, &mut decoded) {
                    Ok(()) => Self::QuotedAll { coin_set: decoded },
                    Err(_) => Self::All,
                }
            }
        }
    }
}

/// What a Max quote adds: the coins it spends, and what stays in the Dash
/// wallet (CoinJoin coins, coins still arriving, locked and held ones).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CoreMax {
    pub inputs: u32,
    pub left_duffs: u64,
    pub arriving_duffs: u64,
    pub held_duffs: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub held_reason: Option<String>,
    pub coin_set: String,
    pub mixed_duffs: u64,
}

impl From<engine::CoreMax> for CoreMax {
    fn from(m: engine::CoreMax) -> Self {
        let engine::CoreMax {
            inputs,
            left_duffs,
            arriving_duffs,
            held_duffs,
            held_reason,
            coin_set,
            mixed_duffs,
        } = m;
        CoreMax {
            inputs,
            left_duffs,
            arriving_duffs,
            held_duffs,
            held_reason: held_reason.map(|r| r.as_str().to_owned()),
            coin_set: hex::encode(coin_set),
            mixed_duffs,
        }
    }
}

/// What moving duffs of the Core balance into the pool costs and buys.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ShieldQuote {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub payment_plan: Option<String>,
    pub duffs: u64,
    pub fee_duffs: u64,
    pub total_duffs: u64,
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub pool_fee_credits: u64,
    /// What the shielded balance gains.
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub credits: u64,
    pub grant: GrantRequest,
    /// A Max's (`all`): `totalDuffs` is the coins' sum, `duffs` the lock.
    pub max: Option<CoreMax>,
}

impl From<engine::ShieldQuote> for ShieldQuote {
    fn from(q: engine::ShieldQuote) -> Self {
        let engine::ShieldQuote {
            payment_plan,
            duffs,
            fee_duffs,
            total_duffs,
            pool_fee_credits,
            credits,
            grant,
            max,
        } = q;
        ShieldQuote {
            payment_plan: payment_plan.map(hex::encode),
            duffs,
            fee_duffs,
            total_duffs,
            pool_fee_credits,
            credits,
            grant: grant.into(),
            max: max.map(Into::into),
        }
    }
}

/// What "Move mixed coins" to Shielded takes and buys: one asset lock
/// spending every coin of the CoinJoin account. Its grant is a `Spend`
/// grant of `totalDuffs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct MixedShieldQuote {
    pub inputs: u32,
    pub total_duffs: u64,
    pub fee_duffs: u64,
    pub duffs: u64,
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub pool_fee_credits: u64,
    /// What the shielded balance gains, at least.
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub credits: u64,
    pub fully_mixed_duffs: u64,
    pub not_fully_mixed_duffs: u64,
}

impl From<engine::MixedShieldQuote> for MixedShieldQuote {
    fn from(q: engine::MixedShieldQuote) -> Self {
        let engine::MixedShieldQuote {
            inputs,
            total_duffs,
            fee_duffs,
            duffs,
            pool_fee_credits,
            credits,
            fully_mixed_duffs,
            not_fully_mixed_duffs,
        } = q;
        MixedShieldQuote {
            inputs,
            total_duffs,
            fee_duffs,
            duffs,
            pool_fee_credits,
            credits,
            fully_mixed_duffs,
            not_fully_mixed_duffs,
        }
    }
}

/// Where a Core → Shielded move stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ShieldState {
    /// The credits are in the pool; `balance` is the shielded balance after.
    Applied {
        #[ts(type = "string")]
        #[serde(with = "crate::dto::credits")]
        balance: u64,
    },
    /// The lock waits for its proof (`resumeShield`).
    ProofWaiting,
    /// The apply was refused before its transition was signed, with `error`
    /// (a code): nothing reached Platform. `resumeShield` tries again.
    NotApplied { error: String },
    /// The apply may have executed, unproved (Platform said the lock is
    /// already consumed, or the apply failed after signing): it stays
    /// pending (`consumptionUnknown`, "Checking") until Platform's proof
    /// (`resumeShield`, "Check again"); it blocks no new shield.
    ConsumptionUnknown,
}

impl From<engine::ShieldState> for ShieldState {
    fn from(s: engine::ShieldState) -> Self {
        use engine::ShieldState as S;
        match s {
            S::Applied { balance } => ShieldState::Applied { balance },
            S::ProofWaiting => ShieldState::ProofWaiting,
            S::NotApplied { error } => ShieldState::NotApplied { error },
            S::ConsumptionUnknown => ShieldState::ConsumptionUnknown,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ShieldOutcome {
    /// The asset lock's txid (hex).
    pub txid: String,
    pub state: ShieldState,
    /// Broadcast evidence while the transfer is pending.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub pending_dispatch: Option<PendingDispatch>,
    /// Nothing was sent, and the approval was not used: its Dash had been used
    /// before (`state` says what that showed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub used_before: Option<bool>,
}

impl From<engine::ShieldOutcome> for ShieldOutcome {
    fn from(o: engine::ShieldOutcome) -> Self {
        let engine::ShieldOutcome {
            txid,
            state,
            pending_dispatch,
            used_before,
        } = o;
        ShieldOutcome {
            txid,
            state: state.into(),
            pending_dispatch: pending_dispatch.map(Into::into),
            used_before: used_before.then_some(true),
        }
    }
}

/// A move into Shielded (a shield or a move of mixed coins) or an "Add
/// from Dash wallet" whose payment may have been sent: it refuses every
/// later one of its kind until it settles or Tools ▸ Repair resolves it
/// (`resolveStuckFunding` with `step`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct StuckShieldFunding {
    /// `shield/<k>/funding` or `paddr/<k>/funding`.
    pub step: String,
    /// `maybeSent` or `willBeSent`.
    pub state: DispatchStateName,
    /// What Repair would spend for it now, or `null` with `blocked`.
    pub repair: Option<ShieldRepairCost>,
    /// Why Repair refuses it now, naming no transaction, coin or address
    /// (`resolveStuckFunding` answers the details); `null` with `repair`.
    pub blocked: Option<ShieldRepairBlocked>,
}

/// Why Repair refuses a listed move into Shielded now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ShieldRepairBlocked {
    pub reason: ShieldRepairBlockedReason,
    /// The same Repair may succeed later with nothing done by the user.
    pub retry_later: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ShieldRepairBlockedReason {
    /// The wallet's records of the move are not read yet, or a call of it
    /// still runs.
    NotReady,
    /// A spend of the wallet's coins is not ChainLocked yet.
    SpendUnsettled,
    /// The same of one that is in no block, and whose Abandon Activity offers.
    SpendAbandonable,
    OwnLockUnfinalized,
    /// The move's own payment is recorded and in no block yet: Repair's
    /// resolve stops it, with nothing paid, and its coins come back.
    OwnLockUnconfirmed,
    /// Its payment was stopped: Repair waits until its coins are found
    /// unspent by the rescan.
    CoinsChecked,
    /// The coins the move's payment spends are already spent.
    LockInputsSpent,
    /// Nothing shows that they are spent, and the wallet does not count them
    /// yet: it does after a restart.
    CoinsUncounted,
    /// A payment of the wallet may be the move's and is not matched yet.
    UnattributedLock,
    /// No payment the move signed is known, so nothing shows which coins
    /// to send back.
    NoKnownLock,
    /// A coin Repair would send back is locked or held by another action.
    CoinsHeld,
    /// The wallet is mixing.
    Mixing,
    /// No coin is left to send back.
    NoCoins,
    Other,
}

impl From<&dw_engine::EngineError> for ShieldRepairBlocked {
    fn from(e: &dw_engine::EngineError) -> Self {
        use ShieldRepairBlockedReason as B;
        use dw_engine::platform::lease::StuckFundingRefusal as R;
        use dw_engine::{CoinJoinFailure, EngineError as E, SendFailure};
        let reason = match e {
            E::StuckFunding(r) => match r {
                R::RowsUnknown | R::CallRunning | R::JournalUnavailable => B::NotReady,
                R::LockAbandoned(_) => B::CoinsChecked,
                R::SpendUnsettled(_) => B::SpendUnsettled,
                R::SpendAbandonable(_) => B::SpendAbandonable,
                R::OwnLockUnfinalized(_) => B::OwnLockUnfinalized,
                R::OwnLockUnconfirmed(_) => B::OwnLockUnconfirmed,
                R::LockInputsSpent(_) | R::MissesSignedLock(_) => B::LockInputsSpent,
                R::LockCoinsUncounted(_) => B::CoinsUncounted,
                R::UnattributedLock(_) => B::UnattributedLock,
                R::NoKnownLock | R::NoMarker => B::NoKnownLock,
                R::NotStuck(_) => B::Other,
            },
            E::Send(SendFailure::OutpointUnavailable(_)) => B::CoinsHeld,
            E::CoinJoin(CoinJoinFailure::MixingActive) => B::Mixing,
            E::CoinJoin(CoinJoinFailure::MoveRunning) => B::CoinsHeld,
            E::InvalidArgument(_) => B::NoCoins,
            _ => B::Other,
        };
        let retry_later = match e {
            // The engine passes such a step itself: an hour after it, once
            // the app started again.
            E::StuckFunding(R::NoKnownLock) => true,
            E::StuckFunding(r) => r.retry_later(),
            E::CoinJoin(CoinJoinFailure::MoveRunning) => true,
            _ => false,
        };
        ShieldRepairBlocked {
            reason,
            retry_later,
        }
    }
}

/// Repair's payment of a stuck move's coins back to the wallet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ShieldRepairCost {
    /// A move of mixed coins: Repair spends only those coins, never the
    /// Core balance.
    pub mixed: bool,
    pub inputs: u32,
    /// The coins' sum; the wallet gets it back less `feeDuffs`.
    pub total_duffs: u64,
    pub fee_duffs: u64,
}

impl From<engine::StuckShieldFunding> for StuckShieldFunding {
    fn from(s: engine::StuckShieldFunding) -> Self {
        let engine::StuckShieldFunding {
            step,
            state,
            repair,
        } = s;
        let (repair, blocked) = match repair {
            Ok(engine::ShieldRepairCost {
                mixed,
                inputs,
                total_duffs,
                fee_duffs,
            }) => (
                Some(ShieldRepairCost {
                    mixed,
                    inputs,
                    total_duffs,
                    fee_duffs,
                }),
                None,
            ),
            Err(e) => (None, Some(ShieldRepairBlocked::from(&e))),
        };
        StuckShieldFunding {
            step,
            state: state.into(),
            repair,
            blocked,
        }
    }
}

/// Who a payment to a Shielded address pays, as Send
/// names them: the identity whose published address it is, and its
/// username. Display only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ShieldPayee {
    /// Base58 identity id.
    pub identity: String,
    pub username: Option<String>,
    /// The Dash address they publish, where it was read.
    #[serde(default)]
    pub dash: Option<String>,
}

impl From<ShieldPayee> for engine::ShieldPayee {
    fn from(p: ShieldPayee) -> Self {
        let ShieldPayee {
            identity,
            username,
            dash,
        } = p;
        engine::ShieldPayee {
            identity,
            username,
            dash,
        }
    }
}

/// Whom a payment to a Dash or Platform address is to, where the page knows
/// it: a username's identity or a contact's. An earlier payment to their
/// Shielded address can stand in its way, as before one to that address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct KnownPayee {
    /// Base58 identity id.
    pub identity: String,
    /// The Shielded address they publish, where it was read.
    pub shielded: Option<String>,
    /// The Dash address they publish, where it was read.
    pub dash: Option<String>,
}

impl From<KnownPayee> for engine::KnownPayee {
    fn from(p: KnownPayee) -> Self {
        let KnownPayee {
            identity,
            shielded,
            dash,
        } = p;
        engine::KnownPayee {
            identity,
            shielded,
            dash,
        }
    }
}

/// An earlier payment of the Dash wallet to the person a new one is to, which
/// stands between them (`earlierPayments`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct EarlierPayment {
    pub txid: String,
    /// What its recipient gets, `null` where that is not known.
    pub duffs: Option<u64>,
    pub state: EarlierState,
    pub from: PaidFrom,
    /// The wallet's records don't say that it was to them: it may have been to
    /// somebody else.
    pub unsure: bool,
    /// One of `abandonedPayments`, which says what became of it since.
    pub abandoned: bool,
}

/// The balance that an earlier payment was made from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum PaidFrom {
    Dash,
    Shielded,
}

impl From<engine::PaidFrom> for PaidFrom {
    fn from(from: engine::PaidFrom) -> Self {
        match from {
            engine::PaidFrom::Dash => PaidFrom::Dash,
            engine::PaidFrom::Shielded => PaidFrom::Shielded,
        }
    }
}

/// What an earlier payment asks before a new one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum EarlierState {
    /// It may still go through, and the user can finish it (`resumeShield`):
    /// the new one waits until then.
    Finish,
    /// It may still go through, and the wallet is still syncing: the new one
    /// waits until then.
    Syncing,
    /// It may still go through: the new one goes once the user was warned
    /// (`acceptEarlier`).
    Warn,
    /// Its Dash was used and nothing shows that it arrived: the user says
    /// whether it did (`answerEarlierPayment`).
    Unconfirmed,
    /// No proved answer in time: try again.
    Unchecked,
    /// It arrived, and the user is still to be told: the next payment to the
    /// same Shielded address or username says so (`shielded.earlier_arrived`).
    Arrived,
}

impl From<engine::EarlierPayment> for EarlierPayment {
    fn from(p: engine::EarlierPayment) -> Self {
        use engine::EarlierState as State;
        let engine::EarlierPayment {
            txid,
            duffs,
            state,
            from,
            unsure,
            abandoned,
        } = p;
        EarlierPayment {
            txid,
            duffs,
            from: from.into(),
            unsure,
            abandoned,
            state: match state {
                State::Finish => EarlierState::Finish,
                State::Syncing => EarlierState::Syncing,
                State::Warn => EarlierState::Warn,
                State::Unconfirmed => EarlierState::Unconfirmed,
                State::Unchecked => EarlierState::Unchecked,
                State::Arrived => EarlierState::Arrived,
            },
        }
    }
}

/// What the user said of a payment, and when (UNIX seconds).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PaymentAnswer {
    pub arrived: bool,
    pub at: u64,
}

/// What `answerEarlierPayment` came to: `shown`, the payment is shown to have
/// arrived, whatever was answered; `said`, the answer was kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum PaymentArrival {
    Shown,
    Said,
}

impl From<engine::PaymentArrival> for PaymentArrival {
    fn from(a: engine::PaymentArrival) -> Self {
        match a {
            engine::PaymentArrival::Shown => Self::Shown,
            engine::PaymentArrival::Said => Self::Said,
        }
    }
}

/// A Core → Shielded lock not applied yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PendingShield {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub payment_plan: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub recipient_unavailable: Option<bool>,
    pub txid: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub recipient: Option<String>,
    /// The username `recipient` was paid as, when Send paid a username's
    /// published address: the payment names them, never the address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub recipient_user: Option<crate::dto::history::TxCounterparty>,
    /// The lock's value.
    pub duffs: u64,
    /// What it delivers, so what a payment's recipient gets: `duffs` less the
    /// pool's fee. Unset where the fee is not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub delivers: Option<u64>,
    pub proved: bool,
    /// Broadcast evidence for this asset lock.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub pending_dispatch: Option<PendingDispatch>,
    /// The lock may already be applied ("Checking": Platform said so
    /// unproved, an apply failed after signing, or a restore read it back);
    /// its amount may already be in the shielded balance. `resumeShield`
    /// checks again; only Platform's proof clears it. It blocks no new
    /// shield.
    pub consumption_unknown: bool,
    /// A payment to `recipient` whose Dash was used on Platform, with nothing
    /// that shows the recipient was paid: only they can say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub used: Option<bool>,
    /// What the user last said of a `used` one: its recipient can be paid
    /// again. It settles nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub said: Option<PaymentAnswer>,
    /// `recipient` was paid again after it, or may have been: its Finish shows
    /// that first and always needs an approval, which `paymentPlan` ties to
    /// those payments.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub paid_since: Option<PaidSince>,
}

/// What this device paid a payment's recipient after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PaidSince {
    /// When the first payment was made (UNIX seconds).
    pub made_at: u64,
    pub count: u64,
    /// The last of them; `null` where none is known.
    pub last: Option<LaterPayment>,
    /// The details of another payment are missing. It may have gone to them
    /// too.
    pub unnamed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct LaterPayment {
    /// `null` where the wallet has no record of its amount.
    pub duffs: Option<u64>,
    /// UNIX seconds.
    pub at: u64,
}

/// What the user is to approve before a payment is finished, as the refused
/// Finish read it: its status may not have come to it in time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct FinishReviewData {
    pub txid: String,
    /// [`PendingShield::delivers`].
    pub delivers: Option<u64>,
    /// `null`: `recipient` was not paid again, as far as the wallet knows now.
    pub paid_since: Option<PaidSince>,
    /// What the next approval has to be of.
    pub payment_plan: String,
}

impl From<engine::FinishReview> for FinishReviewData {
    fn from(r: engine::FinishReview) -> Self {
        FinishReviewData {
            txid: r.txid,
            delivers: r.delivers,
            paid_since: r.paid_since.map(Into::into),
            payment_plan: hex::encode(r.payment_plan),
        }
    }
}

impl From<engine::PaidSince> for PaidSince {
    fn from(p: engine::PaidSince) -> Self {
        let engine::PaidSince {
            made_at,
            count,
            last,
            unnamed,
        } = p;
        PaidSince {
            made_at,
            count,
            last: last.map(|l| LaterPayment {
                duffs: l.duffs,
                at: l.at,
            }),
            unnamed,
        }
    }
}

impl From<engine::PendingShield> for PendingShield {
    fn from(p: engine::PendingShield) -> Self {
        let engine::PendingShield {
            payment_plan,
            recipient_unavailable,
            txid,
            recipient,
            recipient_user,
            duffs,
            delivers,
            proved,
            pending_dispatch,
            consumption_unknown,
            used,
            said,
            paid_since,
        } = p;
        PendingShield {
            payment_plan: payment_plan.map(hex::encode),
            recipient_unavailable: recipient_unavailable.then_some(true),
            txid,
            recipient,
            recipient_user: recipient_user.map(Into::into),
            duffs,
            delivers,
            proved,
            pending_dispatch: Some(pending_dispatch.into()),
            consumption_unknown,
            used: used.then_some(true),
            said: said.map(|s| PaymentAnswer {
                arrived: s.arrived,
                at: s.at,
            }),
            paid_since: paid_since.map(Into::into),
        }
    }
}

/// What a shielded send or an unshield costs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ShieldedSpendQuote {
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub credits: u64,
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub fee_credits: u64,
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub total_credits: u64,
    /// For an unshield, what reaches the Core address.
    pub expected_duffs: Option<u64>,
    pub grant: GrantRequest,
    /// How many transitions it takes, one after another: 1, or a move's
    /// plan (`shieldedMoveQuote`).
    pub transitions: u32,
}

impl From<engine::ShieldedSpendQuote> for ShieldedSpendQuote {
    fn from(q: engine::ShieldedSpendQuote) -> Self {
        let engine::ShieldedSpendQuote {
            credits,
            fee_credits,
            total_credits,
            expected_duffs,
            grant,
            transitions,
        } = q;
        ShieldedSpendQuote {
            credits,
            fee_credits,
            total_credits,
            expected_duffs,
            grant: grant.into(),
            transitions,
        }
    }
}

/// Why a pending shielded spend was refused at broadcast while its signed
/// transition or notes stay held until verified reads settle it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ShieldedPendingReason {
    PoolTooSmall { notes: u64, required: u64 },
}

impl From<engine::ShieldedPendingReason> for ShieldedPendingReason {
    fn from(r: engine::ShieldedPendingReason) -> Self {
        match r {
            engine::ShieldedPendingReason::PoolTooSmall { notes, required } => {
                Self::PoolTooSmall { notes, required }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ShieldedSpendOutcome {
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub credits: u64,
    /// The shielded balance after.
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub balance: u64,
    /// The address paid.
    pub to: String,
    pub state: ShieldedSpendState,
    /// Broadcast evidence while the transfer is pending.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub pending_dispatch: Option<PendingDispatch>,
    /// For a `pending` spend, the library's record of it, when it kept one.
    pub unresolved: Option<UnresolvedSpend>,
    /// For a `pending` spend, why Platform refused it at broadcast while the
    /// hold stays in place, when known.
    pub pending_reason: Option<ShieldedPendingReason>,
}

impl From<engine::ShieldedSpendOutcome> for ShieldedSpendOutcome {
    fn from(o: engine::ShieldedSpendOutcome) -> Self {
        let engine::ShieldedSpendOutcome {
            credits,
            balance,
            to,
            state,
            unresolved,
            pending_reason,
        } = o;
        ShieldedSpendOutcome {
            credits,
            balance,
            to,
            state: state.into(),
            pending_dispatch: (state == engine::ShieldedSpendState::Pending)
                .then_some(PendingDispatch::Queued),
            unresolved: unresolved.map(Into::into),
            pending_reason: pending_reason.map(Into::into),
        }
    }
}

/// What an unshield to the wallet's own Platform address did: as
/// `ShieldedSpendOutcome`, plus `record`, the `id` of its `fromShielded`
/// Platform activity row when the wallet recorded one. That row turns
/// `done` only once Platform executed the unshield.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct UnshieldToPlatformOutcome {
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub credits: u64,
    /// The shielded balance after.
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub balance: u64,
    /// The Platform address paid.
    pub to: String,
    pub state: ShieldedSpendState,
    /// Broadcast evidence while the transfer is pending.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub pending_dispatch: Option<PendingDispatch>,
    pub unresolved: Option<UnresolvedSpend>,
    /// For a `pending` spend, why Platform refused it at broadcast while the
    /// hold stays in place, when known.
    pub pending_reason: Option<ShieldedPendingReason>,
    pub record: Option<String>,
}

impl From<engine::UnshieldToPlatformOutcome> for UnshieldToPlatformOutcome {
    fn from(o: engine::UnshieldToPlatformOutcome) -> Self {
        let engine::UnshieldToPlatformOutcome {
            credits,
            balance,
            to,
            state,
            unresolved,
            pending_reason,
            record,
        } = o;
        UnshieldToPlatformOutcome {
            credits,
            balance,
            to,
            state: state.into(),
            pending_dispatch: (state == engine::ShieldedSpendState::Pending)
                .then_some(PendingDispatch::Queued),
            unresolved: unresolved.map(Into::into),
            pending_reason: pending_reason.map(Into::into),
            record,
        }
    }
}

/// Where a spend stands when the call returns. `pending`: the wallet
/// holds the spend and its result is unknown. Its history
/// row (`unresolved.activityId`) turns `confirmed` when a scan sees it
/// executed, or `failed` when the notes come back (not executed). The
/// wallet re-sends the same signed transition itself; offer no retry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ShieldedSpendState {
    Done,
    Pending,
}

mirror_enum!(engine::ShieldedSpendState => ShieldedSpendState { Done, Pending });

/// A spend whose result is not confirmed yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct UnresolvedSpend {
    /// Its history row's id.
    pub activity_id: String,
    /// Platform's hash of its signed state transition (hex).
    pub transition: String,
    /// Re-sends so far.
    pub attempts: u32,
}

impl From<engine::UnresolvedSpend> for UnresolvedSpend {
    fn from(u: engine::UnresolvedSpend) -> Self {
        let engine::UnresolvedSpend {
            activity_id,
            transition,
            attempts,
        } = u;
        UnresolvedSpend {
            activity_id,
            transition,
            attempts,
        }
    }
}

/// A spend that may still go through, whose notes are held.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct HeldSpend {
    /// Its history row's id.
    pub activity_id: String,
    /// Platform's hash of its signed state transition (hex).
    pub transition: String,
    /// Credits of the unspent notes it holds; "0" once all are spent. Two
    /// spends that hold one note both count it.
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub credits: u64,
}

impl From<engine::HeldSpend> for HeldSpend {
    fn from(h: engine::HeldSpend) -> Self {
        let engine::HeldSpend {
            activity_id,
            transition,
            credits,
        } = h;
        HeldSpend {
            activity_id,
            transition,
            credits,
        }
    }
}

/// A spend of unknown result whose record was lost (DEC-1057).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct UnrecordedSpend {
    /// Its history row's id.
    pub activity_id: String,
    /// Unix seconds of the spend.
    pub since: u64,
}

impl From<engine::UnrecordedSpend> for UnrecordedSpend {
    fn from(u: engine::UnrecordedSpend) -> Self {
        let engine::UnrecordedSpend { activity_id, since } = u;
        UnrecordedSpend { activity_id, since }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ShieldedActivityKind {
    Shield,
    ShieldFromCore,
    Received,
    Sent,
    Unshield,
    Withdrawal,
    IdentityCreate,
    IdentityTopUp,
    Spend,
}

mirror_enum!(engine::ShieldedActivityKind => ShieldedActivityKind {
    Shield, ShieldFromCore, Received, Sent, Unshield, Withdrawal, IdentityCreate, IdentityTopUp,
    Spend
});

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ShieldedDirection {
    In,
    Out,
    SelfTransfer,
}

mirror_enum!(engine::ShieldedDirection => ShieldedDirection { In, Out, SelfTransfer });

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ShieldedActivityStatus {
    Pending,
    Confirmed,
    Failed,
    Unknown,
}

mirror_enum!(engine::ShieldedActivityStatus => ShieldedActivityStatus {
    Pending, Confirmed, Failed, Unknown
});

/// Whether a spend's outcome is held open: `held` while the wallet cannot
/// rule out that it executes (a refusal at its broadcast, or an outcome not
/// recorded or not readable yet; its row reads pending), `released` once a
/// refusal is proved never to go through (its row reads failed).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ShieldedRefusal {
    Held,
    Released,
}

mirror_enum!(engine::ShieldedRefusal => ShieldedRefusal { Held, Released });

/// One row of the wallet's shielded history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ShieldedActivity {
    pub id: String,
    pub kind: ShieldedActivityKind,
    pub direction: ShieldedDirection,
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub credits: u64,
    #[ts(type = "string | null")]
    #[serde(with = "crate::dto::credits::option")]
    pub fee_credits: Option<u64>,
    pub counterparty: Option<String>,
    pub memo: Option<String>,
    pub block_height: Option<u64>,
    pub status: ShieldedActivityStatus,
    /// Broadcast evidence while the transfer is pending.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub pending_dispatch: Option<PendingDispatch>,
    pub created_at: Option<u64>,
    /// The DashPay contact a withdrawal paid, when it was a contact
    /// payment; for a send, the username it paid.
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contact: Option<crate::dto::history::TxCounterparty>,
    /// Set on a spend whose outcome is held open, or a refusal released.
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refusal: Option<ShieldedRefusal>,
    /// The Core transaction (txid) of a shield or a withdrawal a scan
    /// rebuilt after a restore or a restart, when its notes match one.
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub core_txid: Option<String>,
    /// Earliest possible time (UNIX seconds) for an undated scan-derived row.
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_before: Option<u64>,
    /// Latest possible time (UNIX seconds) for an undated scan-derived row.
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_after: Option<u64>,
    /// A payment the Dash wallet made to someone else's shielded address:
    /// its Core asset lock paid it, not the pool.
    #[ts(optional, as = "Option<bool>")]
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub paid_from_core: bool,
}

impl From<engine::ShieldedActivity> for ShieldedActivity {
    fn from(a: engine::ShieldedActivity) -> Self {
        let engine::ShieldedActivity {
            id,
            kind,
            direction,
            credits,
            fee_credits,
            counterparty,
            memo,
            block_height,
            status,
            created_at,
            contact,
            refusal,
            core_txid,
            not_before,
            not_after,
            paid_from_core,
        } = a;
        ShieldedActivity {
            id,
            kind: kind.into(),
            direction: direction.into(),
            credits,
            fee_credits,
            counterparty,
            memo,
            block_height,
            status: status.into(),
            pending_dispatch: (status == engine::ShieldedActivityStatus::Pending)
                .then_some(PendingDispatch::Queued),
            created_at,
            contact: contact.map(Into::into),
            refusal: refusal.map(Into::into),
            core_txid,
            not_before,
            not_after,
            paid_from_core,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use dashcore::{OutPoint, Txid};
    use dw_engine::platform::lease::StuckFundingRefusal as R;
    use dw_engine::{EngineError, SendFailure};
    use serde_json::json;

    use super::*;

    #[test]
    fn a_purchase_or_nothing_said_is_a_payment() {
        let order = || PurchaseIntent {
            provider: "piggy".into(),
            order: "7".into(),
            duffs: 1,
        };
        for said in [
            None,
            Some(MovePurposeName::Payment),
            Some(MovePurposeName::Own),
        ] {
            let what = MovePurposeName::what(said, Some(order()), None).unwrap();
            assert_eq!(what, engine::MoveFor::Purchase(order().into()));
        }
        let reviewed = ReviewedMove {
            total_credits: 3,
            expected_duffs: Some(2),
            transitions: 1,
        };
        let own = |reviewed| MovePurposeName::what(Some(MovePurposeName::Own), None, reviewed);
        assert_eq!(
            own(Some(reviewed)).unwrap(),
            engine::MoveFor::Own(reviewed.into())
        );
        assert_eq!(
            serde_json::to_value(own(None).unwrap_err()).unwrap()["code"],
            "invalid_argument"
        );
        for reviewed in [None, Some(reviewed)] {
            let payment = MovePurposeName::what(None, None, reviewed).unwrap();
            assert_eq!(payment, engine::MoveFor::Payment);
        }
    }

    #[test]
    fn unconfirmed_shielded_spends_cross_as_queued() {
        let engine = engine::ShieldedSpendOutcome {
            credits: 1,
            balance: 2,
            to: "fixture".into(),
            state: engine::ShieldedSpendState::Pending,
            unresolved: None,
            pending_reason: None,
        };
        let shielded = serde_json::to_value(ShieldedSpendOutcome::from(engine.clone())).unwrap();
        assert_eq!(shielded["pendingDispatch"], "queued");
        let platform = serde_json::to_value(UnshieldToPlatformOutcome::from(
            engine::UnshieldToPlatformOutcome {
                credits: engine.credits,
                balance: engine.balance,
                to: engine.to,
                state: engine.state,
                unresolved: engine.unresolved,
                pending_reason: None,
                record: Some("from-shielded-fixture".into()),
            },
        ))
        .unwrap();
        assert_eq!(platform["pendingDispatch"], "queued");
    }

    #[test]
    fn core_max_coin_set_round_trips_through_the_app_contract() {
        let coin_set = [0xba; 32];
        let quote = CoreMax::from(engine::CoreMax {
            inputs: 2,
            left_duffs: 0,
            arriving_duffs: 0,
            held_duffs: 0,
            held_reason: None,
            coin_set,
            mixed_duffs: 0,
        });
        let wire = json!({ "kind": "quotedAll", "coinSet": quote.coin_set });
        let amount: FundAmount = serde_json::from_value(wire).unwrap();
        assert_eq!(
            engine::FundAmount::from(amount),
            engine::FundAmount::QuotedAll { coin_set }
        );
    }

    /// Repair's listing says why it refuses a move without naming a
    /// transaction, a coin or an address; `resolveStuckFunding` answers
    /// those.
    #[test]
    fn a_listed_refusal_names_no_transaction_coin_or_address() {
        let txid = Txid::from_str(&"5a".repeat(32)).unwrap();
        let outpoint = OutPoint::new(txid, 7);
        for (error, reason, retry_later) in [
            (
                EngineError::StuckFunding(R::SpendUnsettled(txid)),
                "spendUnsettled",
                true,
            ),
            (
                EngineError::StuckFunding(R::OwnLockUnfinalized(txid)),
                "ownLockUnfinalized",
                true,
            ),
            (
                EngineError::StuckFunding(R::OwnLockUnconfirmed(txid)),
                "ownLockUnconfirmed",
                true,
            ),
            (
                EngineError::StuckFunding(R::LockAbandoned(txid)),
                "coinsChecked",
                true,
            ),
            (
                EngineError::StuckFunding(R::LockInputsSpent(txid)),
                "lockInputsSpent",
                false,
            ),
            (
                EngineError::StuckFunding(R::LockCoinsUncounted(txid)),
                "coinsUncounted",
                true,
            ),
            (
                EngineError::StuckFunding(R::MissesSignedLock(txid)),
                "lockInputsSpent",
                false,
            ),
            (
                EngineError::Send(SendFailure::OutpointUnavailable(outpoint)),
                "coinsHeld",
                false,
            ),
        ] {
            let listed = StuckShieldFunding::from(engine::StuckShieldFunding {
                step: "shield/0/funding".into(),
                state: engine::DispatchState::MaybeSent,
                repair: Err(error),
            });
            let value = serde_json::to_value(&listed).unwrap();
            assert_eq!(
                value,
                json!({
                    "step": "shield/0/funding",
                    "state": "maybeSent",
                    "repair": null,
                    "blocked": { "reason": reason, "retryLater": retry_later },
                })
            );
            let text = value.to_string();
            assert!(!text.contains("5a5a"), "{text}");
            assert!(!text.contains(&outpoint.to_string()), "{text}");
        }
    }
}

/// Where a move out of Shielded goes: the wallet's own Dash wallet or its
/// own Platform address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ShieldedMoveTo {
    Core,
    Platform,
}

impl From<ShieldedMoveTo> for engine::ShieldedMoveTo {
    fn from(to: ShieldedMoveTo) -> Self {
        match to {
            ShieldedMoveTo::Core => Self::Core,
            ShieldedMoveTo::Platform => Self::Platform,
        }
    }
}
mirror_enum!(engine::ShieldedMoveTo => ShieldedMoveTo { Core, Platform });

/// What a move to the wallet's own Dash wallet is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum MovePurposeName {
    /// A payment waits for this Dash.
    Payment,
    /// The user's own move, or a payment that is done with it.
    Own,
}

impl MovePurposeName {
    /// `said`, or a payment: the purpose that is checked.
    pub(super) fn of(said: Option<Self>) -> engine::MovePurpose {
        match said {
            Some(Self::Own) => engine::MovePurpose::Own,
            Some(Self::Payment) | None => engine::MovePurpose::Payment,
        }
    }

    /// As [`Self::of`]; a purchase wins over what was said. `reviewed` is the
    /// user's own move's, which is refused without it.
    pub(super) fn what(
        said: Option<Self>,
        purchase: Option<PurchaseIntent>,
        reviewed: Option<ReviewedMove>,
    ) -> Result<engine::MoveFor, AppError> {
        match (purchase, Self::of(said), reviewed) {
            (Some(order), ..) => Ok(engine::MoveFor::Purchase(order.into())),
            (None, engine::MovePurpose::Payment, _) => Ok(engine::MoveFor::Payment),
            (None, engine::MovePurpose::Own, Some(reviewed)) => {
                Ok(engine::MoveFor::Own(reviewed.into()))
            }
            (None, engine::MovePurpose::Own, None) => Err(AppError::new(
                EngineCode::InvalidArgument,
                "an own move needs what its review showed",
            )),
        }
    }
}

/// What the review of the user's own move out of Shielded showed: the quote's
/// `totalCredits`, `expectedDuffs` and `transitions`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ReviewedMove {
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub total_credits: u64,
    #[ts(type = "number | null")]
    pub expected_duffs: Option<u64>,
    pub transitions: u32,
}

impl From<ReviewedMove> for engine::ReviewedMove {
    fn from(r: ReviewedMove) -> Self {
        let ReviewedMove {
            total_credits,
            expected_duffs,
            transitions,
        } = r;
        Self {
            total_credits,
            expected_duffs,
            transitions,
        }
    }
}

/// Which spend `shieldedMost` reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ShieldedSpendKind {
    Send,
    Core,
    Platform,
}

impl From<ShieldedSpendKind> for engine::ShieldedSpendKind {
    fn from(kind: ShieldedSpendKind) -> Self {
        match kind {
            ShieldedSpendKind::Send => Self::Send,
            ShieldedSpendKind::Core => Self::Core,
            ShieldedSpendKind::Platform => Self::Platform,
        }
    }
}

/// The most a spend moves out of the Shielded balance now, fee out:
/// `one` in one transition, `whole` in a move of several (to the wallet's
/// own Dash wallet or Platform address); each `…Every` says it takes every
/// spendable note.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ShieldedMost {
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub one: u64,
    pub one_every: bool,
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub whole: u64,
    pub whole_every: bool,
    /// What later moves would move after `whole`: 0 when `whole` takes
    /// every note that moves.
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub rest: u64,
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub spendable: u64,
}

impl From<engine::ShieldedMost> for ShieldedMost {
    fn from(m: engine::ShieldedMost) -> Self {
        let engine::ShieldedMost {
            one,
            one_every,
            whole,
            whole_every,
            rest,
            spendable,
        } = m;
        ShieldedMost {
            one,
            one_every,
            whole,
            whole_every,
            rest,
            spendable,
        }
    }
}

/// Where a move out of Shielded stands. `pending`: a transition's result
/// is not known yet and the wallet finishes it; `unfinished`: transitions
/// are left that the wallet runs (`shieldedMoveFinish`); `stopped`: no more
/// will run, and what did not move stays in Shielded; `unreadable`: a
/// record another version of the app wrote, which this one never runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ShieldedMoveState {
    Done,
    Pending,
    Unfinished,
    Stopped,
    Unreadable,
}

mirror_enum!(engine::ShieldedMoveState => ShieldedMoveState { Done, Pending, Unfinished, Stopped, Unreadable });

/// A move out of Shielded, as one transfer however many transitions it
/// takes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ShieldedMoveView {
    /// `null` for a move of one transition.
    pub id: Option<String>,
    pub to: ShieldedMoveTo,
    /// The address every transition pays.
    pub address: String,
    /// What arrives once every transition is done.
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub credits: u64,
    /// The sum of every transition's fee.
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub fee_credits: u64,
    /// What the done transitions moved.
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub moved_credits: u64,
    /// What of the notes of the transitions not done is still in Shielded
    /// now, read from the notes.
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub left_credits: u64,
    /// What is left to sign (amounts and fees) while `unfinished`; else 0.
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub remaining_credits: u64,
    /// For a move to the Dash wallet, what reaches it in all.
    pub expected_duffs: Option<u64>,
    pub transitions: u32,
    pub done_transitions: u32,
    pub state: ShieldedMoveState,
    pub created_at: u64,
    /// Each transition's amount, in order.
    #[ts(type = "string[]")]
    pub steps: Vec<String>,
    /// The ids of the activity rows of the transitions handed off: the rows
    /// that are this move's.
    pub activities: Vec<String>,
    /// An unfinished move's next transition would sign now as reviewed; while
    /// it would not (a note received since takes its notes' place), Finish
    /// would only refuse.
    pub can_finish: bool,
    /// An unfinished move waits for its address to be the wallet's again: a
    /// sync resolves it.
    pub resolving: bool,
}

impl From<engine::ShieldedMoveView> for ShieldedMoveView {
    fn from(v: engine::ShieldedMoveView) -> Self {
        let engine::ShieldedMoveView {
            id,
            to,
            address,
            credits,
            fee_credits,
            moved_credits,
            left_credits,
            remaining_credits,
            expected_duffs,
            transitions,
            done_transitions,
            state,
            created_at,
            steps,
            activities,
            can_finish,
            resolving,
        } = v;
        ShieldedMoveView {
            id,
            to: to.into(),
            address,
            credits,
            fee_credits,
            moved_credits,
            left_credits,
            remaining_credits,
            expected_duffs,
            transitions,
            done_transitions,
            state: state.into(),
            created_at,
            steps: steps.iter().map(u64::to_string).collect(),
            activities,
            can_finish,
            resolving,
        }
    }
}

/// What a move call did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ShieldedMoveOutcome {
    pub view: ShieldedMoveView,
    /// The shielded balance after.
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub balance: u64,
    /// The code of the refusal that stopped the move, when one did.
    pub stopped: Option<String>,
    /// Broadcast evidence while a transition is pending.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub pending_dispatch: Option<PendingDispatch>,
    pub unresolved: Option<UnresolvedSpend>,
    pub pending_reason: Option<ShieldedPendingReason>,
    /// A move of one transition to Platform: its `fromShielded` row.
    pub record: Option<String>,
}

impl From<engine::ShieldedMoveOutcome> for ShieldedMoveOutcome {
    fn from(o: engine::ShieldedMoveOutcome) -> Self {
        let engine::ShieldedMoveOutcome {
            view,
            balance,
            stopped,
            unresolved,
            pending_reason,
            record,
        } = o;
        ShieldedMoveOutcome {
            pending_dispatch: (view.state == engine::ShieldedMoveState::Pending)
                .then_some(PendingDispatch::Queued),
            view: view.into(),
            balance,
            stopped,
            unresolved: unresolved.map(Into::into),
            pending_reason: pending_reason.map(Into::into),
            record,
        }
    }
}
