//! Shielded funds (0.1 lane E1, RELEASE-PLAN §1 "Shielded"; m4-dashpay-engine
//! §2.13): the wallet's Orchard account in Platform's shielded pool, over
//! platform-wallet's `wallet::shielded` (its coordinator's sync and balance,
//! `fund_from_asset_lock.rs` for Core → Shielded, `operations.rs` for the
//! transfer and the withdrawal).
//!
//! Every call that reads or moves shielded funds first checks the network's
//! protocol version, as the SDK proved it: below
//! [`SHIELDED_ACTIVATION_VERSION`] it refuses `shielded.not_active` and the UI
//! shows "Shielded is not active on this network yet".
//!
//! Amounts: what leaves Core is in duffs (`shield_from_core`, its quote);
//! what the pool holds and spends is in credits, as Platform counts it
//! (1 duff = [`dpp::balances::credits::CREDITS_PER_DUFF`] credits).

use serde::{Deserialize, Serialize};

use super::abandoned_payment::AbandonedPayment;
use super::credits::{CoreMax, FundAmount};
use super::dashpay::DashPay;
use super::earlier_payment::KnownPayee;
use super::errors::ShieldedError;
use super::flows::{DispatchState, GrantRequest, PendingDispatch};
use super::grant_terms::PlatformPayment;
use super::payments::Counterparty;
use super::platform_addresses::TopUpIntent;
use super::shielded_pool::{
    self as pool, on_pool, on_pool_keyset, on_pool_notes, on_pool_signing, on_pool_signing_keyset,
};
use crate::EngineError;
use zeroize::Zeroizing;

pub(super) mod move_progress;

/// The protocol version from which Platform takes shielded-pool
/// transitions (`SHIELDED_POOL_INITIAL_PROTOCOL_VERSION`).
pub const SHIELDED_ACTIVATION_VERSION: u32 =
    dpp::version::feature_initial_protocol_versions::SHIELDED_POOL_INITIAL_PROTOCOL_VERSION;

/// Where the wallet's shielded account stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShieldedStatus {
    /// The network takes shielded transitions: `protocol_version` is at
    /// least `activation_version`. When false, every other field is empty
    /// and the shielded calls refuse `shielded.not_active`.
    pub active: bool,
    /// The network's protocol version, as the SDK last proved it.
    pub protocol_version: u32,
    pub activation_version: u32,
    /// The account's ledger is established: its keys are bound and its
    /// notes were restored from storage or scanned this session. Until then
    /// `balance` is not a reading (it is 0) and spends refuse
    /// `shielded.not_synced`.
    pub ready: bool,
    /// Spendable credits: unspent notes less those a pending spend holds.
    pub balance: u64,
    /// Credits the wallet's own operations, those from before the app's last
    /// start included, left or brought it whose notes no pass has found yet:
    /// a spend's change, a shield's note. Not in `balance`. Worked out from the
    /// notes and the activity at each read, so a pass that failed or found
    /// nothing leaves it as it is, until the wallet has scanned an hour of
    /// blocks past the operation. `None` while that can't be worked out; `0`
    /// while not `ready`.
    pub unseen: Option<u64>,
    /// Credits of the account's activity still pending (sent, not yet seen
    /// confirmed), in either direction.
    pub pending: u64,
    /// Core → Shielded asset locks out but not applied to the pool yet
    /// (`resume_shield` applies one). Empty until the dispatch journal is
    /// read (the shield calls answer `platform.unavailable` meanwhile).
    pub pending_shields: Vec<PendingShield>,
    /// Spends whose broadcast the library could not confirm
    /// ([`ShieldedSpendState::Pending`]), until a sync pass resolves each.
    pub unresolved_spends: Vec<UnresolvedSpend>,
    /// Spends the library resolved with no proof of either outcome (a
    /// broadcast Platform refused, or re-sends that proved nothing): each
    /// may still go through, so its notes stay held, out of `balance`,
    /// until the network shows it can no longer go through. Read only.
    pub held_spends: Vec<HeldSpend>,
    /// Credits of the unspent notes `held_spends` hold, each note once:
    /// what `balance` leaves out for them. 0 when nothing is held.
    pub held: u64,
    /// Spends whose result is not known and whose record the library lost
    /// (DEC-1057): one may still go through, and its notes read unspent.
    /// Each stays until a proved scan shows all its notes spent, or the
    /// wallet is removed; while one does, Close Wallet and a network close
    /// or switch are refused (`shielded_spend_unresolved`), and a send or
    /// unshield needs `confirm_unrecorded` (`shielded.unrecorded_spend`).
    pub unrecorded_spends: Vec<UnrecordedSpend>,
    /// Position in the pool's note tree the account is scanned up to
    /// (exclusive); `None` before a completed scan.
    pub synced_index: Option<u64>,
    /// When the pool was last scanned, or last proved unchanged with nothing
    /// to scan. Unix seconds, this session.
    pub last_sync_at: Option<u64>,
    /// A sync pass is running now.
    pub syncing: bool,
    /// The Orchard prover's key is built, so a spend proves at once (the
    /// engine builds it in the background when the session's Platform side
    /// starts on an active network).
    pub prover_ready: bool,
    /// The library can spend from the pool's key set: send, unshield to Core
    /// or Platform, and pay a contact from Shielded. While false those, and a
    /// new move into the pool, refuse `platform.unavailable` before anything
    /// else; finishing a shield already sent, receive, sync and the balance
    /// keep working. Read on an inactive network too.
    pub spends_available: bool,
    /// Whether the account's viewing key is bound, or what holds its first
    /// bind; `None` while the network is not active. Once bound the receive
    /// address reads before any scan ([`ShieldedAddress`]).
    pub account: Option<ShieldedAccount>,
    /// How far the running pass has scanned the pool's note tree; `None`
    /// while no pass runs or before its first batch proves the pool's size.
    pub scan: Option<ShieldedScanProgress>,
    /// The wallet's last sync pass this session failed; cleared by the next
    /// one that succeeds (passes run again by themselves).
    pub last_pass_failed: bool,
    /// Reason a local safety hold stopped the last pass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_pass_failure_reason: Option<String>,
}

/// Where the account's viewing key stands. Its first bind reads the key
/// from the vault; a restart binds it again from the stored key, locked or
/// not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShieldedAccount {
    /// The key is bound: the address reads, and passes scan for it.
    Bound,
    /// Not bound yet, for no reason the user can act on: a pass held the
    /// bind back. A later read binds it.
    Binding,
    /// The first bind needs the vault unlocked.
    Locked,
    /// The first bind needs the vault unlocked fully, not for mixing only.
    MixingOnly,
    /// A watch-only wallet: the vault holds no secret to derive the key.
    WatchOnly,
}

impl ShieldedAccount {
    pub fn is_bound(self) -> bool {
        self == Self::Bound
    }
}

/// The running pass's progress through the pool's note tree, network-wide:
/// one pass scans for every bound wallet of the network.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShieldedScanProgress {
    /// Tree positions scanned, the ones before the pass included.
    pub checked: u64,
    /// The pool's notes, as the pass's latest batch proved them.
    pub total: u64,
}

/// Where the wallet's Shielded sync stands, for the status bar, Sync
/// progress and Receive: read from the engine's own state, with no read of
/// the note store and no bind, so it answers while a pass holds the store
/// (a first scan holds it to the end).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShieldedSyncInfo {
    /// As [`ShieldedStatus::active`], and the session runs with Platform:
    /// without it no pass runs.
    pub active: bool,
    /// As [`ShieldedStatus::account`]; `Binding` for a key a read of the
    /// status binds next. `None` while not active.
    pub account: Option<ShieldedAccount>,
    /// The account's ledger is established: a pass scanned it this session,
    /// or a status read found it ready.
    pub established: bool,
    /// This device found Dash in the wallet's Shielded balance, or recorded
    /// an operation of it that didn't fail, in this session or an earlier
    /// one: before the account is established, its balance is worth waiting
    /// for. `None` while the records can't be read.
    pub used: Option<bool>,
    /// A pass scanned all of the account on this device, in this session or
    /// an earlier one: with nothing `used`, it found nothing. `None` while
    /// the mark can't be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub looked_before: Option<bool>,
    /// A pass is running.
    pub syncing: bool,
    pub scan: Option<ShieldedScanProgress>,
    /// The wallet's last pass this session failed, until one succeeds.
    pub last_pass_failed: bool,
    /// Reason a local safety hold stopped the last pass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_pass_failure_reason: Option<String>,
    /// As [`ShieldedStatus::spends_available`], read on an inactive network
    /// too, so Receive holds the address without waiting for a status read.
    pub spends_available: bool,
}

/// A shielded payment address of the wallet, for "Receive" and its QR.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShieldedAddress {
    /// Bech32m (`dash1z…` on mainnet, `tdash1z…` elsewhere;
    /// dpp `OrchardAddress::to_bech32m_string`).
    pub address: String,
    /// The Orchard account (ZIP-32 `account'`), 0.
    pub account: u32,
}

/// The Shielded balance's fundraising address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShieldedFundraising {
    /// Bech32m, as [`ShieldedAddress::address`].
    pub address: String,
    /// The Orchard account, 0.
    pub account: u32,
    /// The address's diversifier index, 1 (`shielded_fundraising::FUNDRAISING_INDEX`).
    pub diversifier_index: u32,
    /// The notes the account has received so far, spent ones included:
    /// what the viewing key would show today. Each is a payment into the
    /// Shielded balance (from someone else, or moved in from the wallet's
    /// other balances) or the change of one of its own spends, which goes to
    /// the default address and which the store cannot tell from a payment
    /// to it. `None` until a pass completed this session: the store holds
    /// no note before it.
    pub received_notes: Option<u32>,
}

/// The account's incoming viewing key, encoded. Secret: not in `Debug`, and
/// not serialized.
pub struct ShieldedViewingKey {
    pub key: Zeroizing<String>,
}

impl std::fmt::Debug for ShieldedViewingKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ShieldedViewingKey(<redacted>)")
    }
}

/// What moving `duffs` of the Core balance into the pool costs and buys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShieldQuote {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payment_plan: Option<[u8; 32]>,
    /// The asset lock's value.
    pub duffs: u64,
    /// The asset lock transaction's fee bound.
    pub fee_duffs: u64,
    /// `duffs + fee_duffs`: what leaves the Core balance at most.
    pub total_duffs: u64,
    /// Platform's flat fee for the shield, out of the lock's credits.
    pub pool_fee_credits: u64,
    /// What the shielded balance gains: the lock's credits less
    /// `pool_fee_credits`.
    pub credits: u64,
    /// `max_duffs` = `total_duffs`, `max_credits` 0.
    pub grant: GrantRequest,
    /// A Core Max's (`FundAmount::All`): `total_duffs` is then the coins'
    /// sum and `duffs` the lock's value at least, the fee out of it.
    pub max: Option<CoreMax>,
}

/// What moving CoinJoin account 0's mixed coins into the pool ("Move mixed
/// coins" to Shielded) takes and buys: one asset lock
/// spending every coin of the account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MixedShieldQuote {
    /// The coins the lock spends.
    pub inputs: u32,
    /// Their sum: what leaves the CoinJoin account, and the `Spend`
    /// grant's `max_duffs`.
    pub total_duffs: u64,
    /// The lock transaction's fee bound, out of `total_duffs`.
    pub fee_duffs: u64,
    /// The lock's value, at least: `total_duffs - fee_duffs`.
    pub duffs: u64,
    /// Platform's flat fee for the shield, out of the lock's credits.
    pub pool_fee_credits: u64,
    /// What the shielded balance gains, at least.
    pub credits: u64,
    /// Of `total_duffs`, the fully mixed coins' and the others'.
    pub fully_mixed_duffs: u64,
    pub not_fully_mixed_duffs: u64,
}

/// Where a Core → Shielded move stands when the call returns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ShieldState {
    /// Platform took the lock: the credits are in the pool. `balance` is
    /// the shielded balance after.
    Applied { balance: u64 },
    /// The lock is out with no proof yet; `resume_shield` applies it.
    ProofWaiting,
    /// The lock has its proof and this apply was refused before its
    /// transition was signed, with `error` (a code): nothing of this
    /// attempt reached Platform (an earlier one of a `consumption_unknown`
    /// lock may have; the lock keeps that mark). `resume_shield` tries
    /// again.
    NotApplied { error: String },
    /// The apply may have executed, unproved: Platform answered that the
    /// lock is already consumed (any node can say it), or the apply failed
    /// after its transition was signed. The lock stays pending
    /// (`consumption_unknown`, "Checking") until Platform's proof
    /// (`resume_shield`, "Check again"); it blocks no new shield.
    ConsumptionUnknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShieldOutcome {
    /// The asset lock's txid (hex, display order).
    pub txid: String,
    pub state: ShieldState,
    /// Broadcast evidence while the transfer is pending.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_dispatch: Option<PendingDispatch>,
    /// Nothing was sent, and no approval used: Platform had proved its Dash
    /// used before, in whole or in part (`state` says what that showed).
    #[serde(default)]
    pub used_before: bool,
}

/// A shield's, a drain's or a Platform address fund's funding whose outcome
/// is unknown: its step reads `MaybeSent` or `WillBeSent`, so it refuses
/// every later one of its kind (`platform.broadcast_unknown`, `platform.will_be_sent`) until it
/// settles or Repair resolves it (`resolve_stuck_funding` with `step`).
#[derive(Debug)]
pub struct StuckShieldFunding {
    /// The funding step, `shield/<k>/funding` or `paddr/<k>/funding`.
    pub step: String,
    /// `MaybeSent` or `WillBeSent`.
    pub state: DispatchState,
    /// What Repair's self-spend for the step would spend now, priced
    /// without signing or reserving anything; or why Repair refuses the
    /// step now (its `resolve_stuck_funding` refusal).
    pub repair: Result<ShieldRepairCost, EngineError>,
}

/// Repair's self-spend of a stuck shield funding: the coins it would send
/// back to the wallet and its fee, as `resolve_stuck_funding` would build it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShieldRepairCost {
    /// The lock drained the CoinJoin account: the self-spend takes only
    /// the CoinJoin coins its records name, never the Core balance.
    pub mixed: bool,
    pub inputs: u32,
    /// The inputs' sum; the wallet gets it back less `fee_duffs`.
    pub total_duffs: u64,
    pub fee_duffs: u64,
}

/// A Core → Shielded asset lock not applied to the pool yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingShield {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payment_plan: Option<[u8; 32]>,
    #[serde(default)]
    pub recipient_unavailable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipient: Option<String>,
    /// The username `recipient` was paid as, when Send paid a username's
    /// published address ([`ShieldPayee`]); `None` for a payment to an
    /// address alone and for one made before the payee was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipient_user: Option<Counterparty>,
    /// The asset lock's txid (hex, display order).
    pub txid: String,
    /// The lock's value.
    pub duffs: u64,
    /// What it delivers: that less the pool's fee, so what the recipient of a
    /// payment gets. `None` where the fee is not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivers: Option<u64>,
    /// The lock has its proof: `resume_shield` applies it at once.
    pub proved: bool,
    #[serde(default)]
    pub pending_dispatch: PendingDispatch,
    /// The lock may already be applied ("Checking"): Platform said so
    /// without proof, an apply failed after signing, or a restore read it
    /// back from the chain. Its amount may already be in the shielded
    /// balance, unconfirmed. `resume_shield` checks again; only
    /// Platform's proof clears it. It blocks no new shield.
    pub consumption_unknown: bool,
    /// A payment to `recipient` whose lock Platform proved used, a whole scan
    /// showing nothing of its arrival (`shield_used.rs`). Not a sign that it
    /// failed: only the recipient can say.
    #[serde(default)]
    pub used: bool,
    /// What the user last said of a `used` one ([`PaymentAnswer`]). It frees
    /// its recipient for a new payment and settles nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub said: Option<PaymentAnswer>,
    /// The recipient was paid again after it, or may have been. To finish it
    /// takes an approval of its own, whose plan (`payment_plan`) covers those
    /// payments too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paid_since: Option<PaidSince>,
}

/// What this install paid a payment's recipient after it, from either balance
/// and whatever became of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaidSince {
    /// When the first payment was made (UNIX seconds).
    pub made_at: u64,
    pub count: u64,
    pub last: Option<LaterPayment>,
    /// The details of another payment are missing. It may have gone to them
    /// too.
    pub unnamed: bool,
}

/// What the user is to approve before the payment by lock `txid` is finished,
/// as a refused Finish read it.
#[derive(Clone, PartialEq, Eq)]
pub struct FinishReview {
    pub txid: String,
    /// What its recipient gets; `None` where that is not known.
    pub delivers: Option<u64>,
    /// `None`: they were not paid again, as far as the wallet knows now.
    pub paid_since: Option<PaidSince>,
    /// What the approval has to be of.
    pub payment_plan: [u8; 32],
}

/// The payment alone: an error's text may reach a log.
impl std::fmt::Debug for FinishReview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "FinishReview({})", self.txid)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaterPayment {
    /// `None` where the wallet has no record of its amount.
    pub duffs: Option<u64>,
    /// UNIX seconds.
    pub at: u64,
}

/// Who a payment to a Shielded address paid, as Send named them: the DashPay
/// identity whose published address it is, and its username. Kept beside the
/// payment, display only: the address alone is what is paid.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShieldPayee {
    /// Base58 identity id.
    pub identity: String,
    pub username: Option<String>,
    /// The Dash address they publish, where it was read: not kept.
    #[serde(skip)]
    pub dash: Option<String>,
}

/// `invalid_argument` for a payee that names no identity or username.
fn valid_payee(payee: Option<&ShieldPayee>) -> Result<(), super::PlatformError> {
    if payee.is_some_and(|p| !p.valid()) {
        return Err(super::PlatformError::InvalidArgument {
            detail: "payee is not a valid identity and username".into(),
        });
    }
    Ok(())
}

impl ShieldPayee {
    /// A base58 identity id and, when given, a valid DPNS username.
    pub(crate) fn valid(&self) -> bool {
        use dpp::platform_value::string_encoding::Encoding;
        dpp::prelude::Identifier::from_string(&self.identity, Encoding::Base58).is_ok()
            && (self.username.as_deref()).is_none_or(super::users::dpns_may_hold)
    }

    pub(crate) fn counterparty(self) -> Counterparty {
        Counterparty {
            identity: self.identity,
            username: self.username,
            display_name: None,
            avatar_url: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShieldedSendOptions {
    pub confirm_unrecorded: bool,
    /// Who the payment is to, when `to` is the Shielded address a username
    /// publishes: held while an earlier spend may still go through, and named
    /// in the history.
    pub tip: Option<ShieldPayee>,
    /// The invoice the send pays, once: refused while it has a payment that
    /// went out or may have.
    pub invoice: Option<ShieldedInvoice>,
    /// The earlier payments to the same person, by txid, the user was warned
    /// may still go through ([`EarlierState::Warn`]).
    pub accept_earlier: Vec<String>,
}

/// An earlier payment to the person a new one is to, which stands between them
/// (`earlier_payment.rs`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EarlierPayment {
    /// Its asset lock's txid (hex, display order), or the activity id of one
    /// from the Shielded balance, written as a txid is.
    pub txid: String,
    /// What its recipient gets ([`PendingShield::delivers`]); `None` where the
    /// wallet has no record of it, or the fee is not known.
    pub duffs: Option<u64>,
    pub state: EarlierState,
    pub from: PaidFrom,
    /// The wallet's records don't say that it was to them: it may have been to
    /// somebody else.
    pub unsure: bool,
    /// One of `abandoned_payments`, which says what became of it since.
    pub abandoned: bool,
}

/// The balance that an earlier payment was made from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PaidFrom {
    Dash,
    Shielded,
}

/// What an earlier payment asks before a new one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EarlierState {
    /// Platform proves its Dash unused, so it may still go through: the new
    /// one waits until the user finishes it (`resume_shield`).
    Finish,
    /// The same, but the new one waits until the wallet has synced: its
    /// record may come.
    Syncing,
    /// The same, but the new one goes once the user was warned
    /// (`accept_earlier`).
    Warn,
    /// Platform proves its Dash used, and nothing shows that it arrived: the
    /// user says whether it did (`answer_earlier_payment`).
    Unconfirmed,
    /// Platform or the pool gave no proved answer in time.
    Unchecked,
    /// It arrived, and the user was told that it hadn't, or might not have:
    /// the next payment to its Shielded address, or to its username's, is
    /// refused and says so, until they saw that (`answer_earlier_payment`).
    Arrived,
}

/// What the user said of a payment, and when (UNIX seconds).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaymentAnswer {
    pub arrived: bool,
    pub at: u64,
}

/// What `answer_earlier_payment` came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PaymentArrival {
    /// The payment is shown to have arrived, whatever was answered.
    Shown,
    /// The user's answer was kept.
    Said,
}

/// An invoice a shielded send pays ([`crate::NetworkSession::invoice_payment`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShieldedInvoice {
    pub key: [u8; 32],
    /// The latest the payment may be handed to the network.
    pub deadline: tokio::time::Instant,
}

/// What a spend of `credits` from the pool costs: a shielded send or an
/// unshield to Core.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShieldedSpendQuote {
    /// What the recipient gets, in credits.
    pub credits: u64,
    /// Platform's fee for the transition, out of the spent notes besides.
    pub fee_credits: u64,
    /// `credits + fee_credits`: what the shielded balance loses.
    pub total_credits: u64,
    /// For an unshield, what reaches the Core address, in duffs.
    pub expected_duffs: Option<u64>,
    /// `max_credits` = `total_credits`, `max_duffs` 0.
    pub grant: GrantRequest,
    /// How many transitions it takes: 1, or a move's plan
    /// (`shielded_move_quote`), each run one after another.
    pub transitions: u32,
}

/// Where a shielded spend stands when the call returns (E0-04 Q15, ruling
/// (c) for 0.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShieldedSpendState {
    /// Platform executed it.
    Done,
    /// It went out and the library could not confirm its result. It stays
    /// pending, never failed, until a sync pass resolves it: its history row
    /// (`activity_id`) turns `confirmed` when the scan sees its notes spent
    /// (done), or `failed` when the library's prune backstop releases them
    /// (not executed). Meanwhile the library re-sends the same signed
    /// transition (`transition`) during sync passes, at most 3 times. The
    /// facade offers no resend and the host offers no retry. A spend the
    /// library resolves without attributing its notes' spend to it
    /// (`Unattributable`) while its history row reads `confirmed` is done
    /// too: never failed, and never retried, rebuilt or re-sent.
    Pending,
}

/// A spend the library could not confirm, with the signed transition it
/// holds to re-send.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnresolvedSpend {
    /// The spend's history row ([`ShieldedActivity::id`]).
    pub activity_id: String,
    /// Platform's hash of the signed state transition (SHA-256 of its
    /// bytes, hex): what each re-send carries, byte for byte.
    pub transition: String,
    /// Re-sends so far.
    pub attempts: u32,
}

/// Why the shielded store stays closed ([`ShieldedError::StoreClosed`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShieldedStoreClosed {
    /// No copy of the store from this upgrade: neither a verified
    /// before-upgrade snapshot nor this upgrade's part-upgraded copy.
    NoUpgradeCopy,
    /// Another app holds the store.
    InUse,
    /// A stored record could not be read: the store is damaged.
    Damaged,
    /// The drain could not read or write a store, or the dispatch journal
    /// did not open, this start.
    Failed,
}

impl ShieldedStoreClosed {
    /// The serialized name, as the error's data carries it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NoUpgradeCopy => "no_upgrade_copy",
            Self::InUse => "in_use",
            Self::Damaged => "damaged",
            Self::Failed => "failed",
        }
    }
}

impl std::fmt::Display for ShieldedStoreClosed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NoUpgradeCopy => "no copy of it from the upgrade",
            Self::InUse => "in use",
            Self::Damaged => "damaged",
            Self::Failed => "the drain did not finish",
        })
    }
}

impl From<&dw_shielded_drain::ShieldedDrainError> for ShieldedStoreClosed {
    fn from(e: &dw_shielded_drain::ShieldedDrainError) -> Self {
        use dw_shielded_drain::ShieldedDrainError as E;
        match e {
            E::Precondition => Self::NoUpgradeCopy,
            E::StoreInUse => Self::InUse,
            E::Corrupt { .. } => Self::Damaged,
            _ => Self::Failed,
        }
    }
}

/// A spend whose notes the library holds because it may still go through
/// ([`ShieldedStatus::held_spends`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldSpend {
    /// The spend's history row ([`ShieldedActivity::id`]).
    pub activity_id: String,
    /// Platform's hash of the signed state transition (hex).
    pub transition: String,
    /// Credits of the unspent notes it holds; 0 once a scan saw them all
    /// spent. Two spends that hold one note both count it.
    pub credits: u64,
}

/// What a `shielded.not_synced` waits for (DEC-1058 #4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShieldedSyncWait {
    /// The account is not established: its viewing key is not bound (a
    /// first bind needs the vault unlocked) or its notes are neither
    /// restored nor scanned (`ShieldedStatus::ready` false). For now also a
    /// first bind the vault cannot serve (locked, mixing-only, watch-only),
    /// which does not clear by itself: the user unlocks, or (watch-only) it
    /// is not supported. Its own refusal comes in 0.1.x.
    Account,
    /// The note tree is not on an anchor Platform recorded yet
    /// (platform-wallet's `ShieldedNoRecordedAnchor`, "wait for the next
    /// shielded sync"): the next sync pass moves it.
    Tree,
    /// The dispatch journal, where the shield and spend records are kept,
    /// is not read. A session reads it before it opens, so a host sees this
    /// only from a closing one; fail-closed, never "Platform did not answer".
    Journal,
    /// SPV runs and is not caught up, or Platform writes wait for
    /// masternode sync: a shield's asset lock waits (as a top-up's does).
    Core,
    /// The wallet's DashPay bring-up is running: a shield's funding waits
    /// for it (as a top-up's does).
    Startup,
}

impl ShieldedSyncWait {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Account => "account",
            Self::Tree => "tree",
            Self::Journal => "journal",
            Self::Core => "core",
            Self::Startup => "startup",
        }
    }
}

impl std::fmt::Display for ShieldedSyncWait {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A spend of unknown result whose record the library lost (DEC-1057),
/// as the engine's marker keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnrecordedSpend {
    /// The spend's history row ([`ShieldedActivity::id`]), hex.
    pub activity_id: String,
    /// Unix seconds of the spend.
    pub since: u64,
}

/// Why a pending shielded spend was refused at broadcast while its signed
/// transition or notes stay held until verified reads settle it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ShieldedPendingReason {
    /// Platform refused the outgoing spend because the shielded pool holds
    /// fewer than `required` notes (`InsufficientPoolNotesError`). The signed
    /// spend and note hold stay in place until proof settles them.
    PoolTooSmall { notes: u64, required: u64 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShieldedSpendOutcome {
    pub credits: u64,
    /// The shielded balance after. While `pending`, the balance before
    /// less `credits` and the fee: the change is not a note until a pass
    /// finds it.
    pub balance: u64,
    /// For an unshield, the Core address paid.
    pub to: String,
    pub state: ShieldedSpendState,
    /// For a `pending` spend, the library's record of it, when it kept one.
    pub unresolved: Option<UnresolvedSpend>,
    /// For a `pending` spend, why Platform refused it at broadcast while the
    /// hold stays in place, when known.
    pub pending_reason: Option<ShieldedPendingReason>,
}

/// What `unshield_to_platform` did: the spend's outcome, and the Platform
/// activity row of its `FromShielded` record when the dispatch hook armed
/// one (C-routes C1-9). That row is `done` only once the spend's artifact
/// reads executed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnshieldToPlatformOutcome {
    pub credits: u64,
    /// The shielded balance after.
    pub balance: u64,
    /// The Platform address paid.
    pub to: String,
    pub state: ShieldedSpendState,
    pub unresolved: Option<UnresolvedSpend>,
    /// For a `pending` spend, why Platform refused it at broadcast while the
    /// hold stays in place, when known.
    pub pending_reason: Option<ShieldedPendingReason>,
    /// The `id` of the record's `PlatformActivity` row (`platform_activity`).
    pub record: Option<String>,
}

/// The kind of a shielded activity row (platform-wallet's
/// `ShieldedActivityKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShieldedActivityKind {
    /// From Platform addresses into the pool.
    Shield,
    /// From Core into the pool (an asset lock).
    ShieldFromCore,
    /// Notes received from someone else (or a restored shield: the scan
    /// cannot tell them apart).
    Received,
    /// To another shielded address.
    Sent,
    /// To a Platform address.
    Unshield,
    /// To a Core address.
    Withdrawal,
    /// Funding a new identity.
    IdentityCreate,
    /// Topping up an identity.
    IdentityTopUp,
    /// A spend whose kind a restore could not tell.
    Spend,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShieldedDirection {
    In,
    Out,
    /// Between the wallet's own notes, or a withdrawal to one of the
    /// wallet's own Dash addresses (`mark_withdrawals_by_owner`).
    SelfTransfer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShieldedActivityStatus {
    Pending,
    Confirmed,
    Failed,
    /// Recovery stopped without proof either way; a later scan may still
    /// confirm it.
    Unknown,
}

/// One row of the wallet's shielded history, for Activity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShieldedActivity {
    /// The row's id (hex), stable across rescans.
    pub id: String,
    pub kind: ShieldedActivityKind,
    pub direction: ShieldedDirection,
    /// The principal in credits: what the counterparty got, or what the
    /// wallet received; change is not counted.
    pub credits: u64,
    pub fee_credits: Option<u64>,
    /// The other side when the wallet knows it: a shielded address for a
    /// send, a Platform address for an unshield, a Core address for a
    /// withdrawal.
    pub counterparty: Option<String>,
    /// The memo's text, when it has one that reads as UTF-8.
    pub memo: Option<String>,
    /// Platform block height it confirmed at; `None` while pending and for
    /// rows a scan restored (the pool's proofs carry no note height).
    pub block_height: Option<u64>,
    pub status: ShieldedActivityStatus,
    /// Unix seconds when this device recorded it, or for a row a scan
    /// derived (another wallet's payment), when the engine first saw its
    /// notes after the wallet's first scan, or for a spent note the earlier
    /// time a note after it in the commitment tree was first seen (a note
    /// of a row this device recorded does not count); `None` for a row of
    /// that first scan (restored) or before it, and for one a scan derived
    /// that is not incoming.
    pub created_at: Option<u64>,
    /// The DashPay contact a withdrawal paid (C-funding P10): from the
    /// contact payout's row, else by the destination address. On a send, the
    /// username it paid ([`ShieldPayee`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contact: Option<Counterparty>,
    /// A spend whose outcome the wallet holds open (#444): held while it
    /// cannot rule out that the spend executes (a refusal at its broadcast,
    /// a sent spend whose outcome the journal does not hold yet, or one it
    /// cannot read; status pending), released once a refusal is proved
    /// never to go through (status failed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refusal: Option<ShieldedRefusal>,
    /// The Core transaction of a move between the pool and Core that a scan
    /// rebuilt (a restore or a restart): a shield's lock or a withdrawal's
    /// unlock, when the row's notes match one; `None` on every other row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub core_txid: Option<String>,
    /// Earliest possible time (UNIX seconds) for an undated scan-derived
    /// row, from the dated notes it spent or sits after in the commitment
    /// tree; `None` when `created_at` is known or no earlier anchor exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_before: Option<u64>,
    /// Latest possible time (UNIX seconds) for an undated scan-derived
    /// row, from a dated row that spent its output or sits after it in the
    /// commitment tree; `None` when `created_at` is known or no later
    /// anchor exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_after: Option<u64>,
    /// A payment the Dash wallet made to someone else's shielded address,
    /// paid by its Core asset lock, not the pool: set when this install kept
    /// the payment's link as it made it (its dispatch mark). A payment whose
    /// mark this install never wrote reads as an ordinary send. Display only.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub paid_from_core: bool,
}

/// Whether a spend's outcome is held open (`Held`: the wallet cannot rule
/// out that it executes) or a refusal was released (`Released`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShieldedRefusal {
    /// The wallet cannot rule out that it executes (not necessarily a
    /// refusal Platform answered): its notes stay held, and nothing invites
    /// sending it again.
    Held,
    /// Proved never to go through: the wallet stops holding its notes,
    /// and those no other spend has spent are spendable again.
    Released,
}

impl DashPay {
    /// The account's status (`ShieldedStatus`). Reads local state and the
    /// SDK's proved protocol version; an inactive network is a status
    /// (`active` false), not an error.
    pub async fn shielded_status(&self) -> Result<ShieldedStatus, ShieldedError> {
        let wallet = self.wallet_id;
        on_pool(&self.session, wallet, move |session, lib| async move {
            let status = pool::status(&lib).await?;
            if status.ready {
                session.hub.note_shielded_ready(wallet);
            }
            if status.pending_shields.iter().any(|p| p.proved) {
                super::shield_used::start(&session, wallet);
            }
            pool::marked_status(&session, wallet, &lib, status).await
        })
        .await
    }

    /// Runs a sync pass of the wallet's shielded notes now and returns the
    /// status after.
    pub async fn shielded_sync(&self) -> Result<ShieldedStatus, ShieldedError> {
        let wallet = self.wallet_id;
        on_pool(&self.session, wallet, move |session, lib| async move {
            let status = pool::sync(&session, &lib).await?;
            pool::marked_status(&session, wallet, &lib, status).await
        })
        .await
    }

    /// Where the wallet's Shielded sync stands ([`ShieldedSyncInfo`]), with
    /// no read of the note store.
    pub async fn shielded_sync_info(&self) -> Result<ShieldedSyncInfo, ShieldedError> {
        let wallet = self.wallet_id;
        pool::on_wallet(&self.session, wallet, |_, pw| async move {
            Ok(pool::sync_info(&pw).await)
        })
        .await
    }

    /// The wallet's shielded receive address. A bound key's address reads
    /// with no read of the note store, so it answers during a pass; the
    /// first bind goes through the pool. While the library cannot spend from
    /// the key set (`spends_available`) no address is issued:
    /// `platform.unavailable` first.
    pub async fn shielded_receive_address(&self) -> Result<ShieldedAddress, ShieldedError> {
        let wallet = self.wallet_id;
        let bound = pool::on_wallet(&self.session, wallet, |_, pw| async move {
            if !pool::keyset_spends(&pw) {
                return Err(super::PlatformError::Unavailable.into());
            }
            Ok(pool::bound_address(&pw).await)
        })
        .await?;
        if let Some(address) = bound {
            return Ok(address);
        }
        on_pool(&self.session, wallet, |_, lib| async move {
            pool::receive_address(&lib).await
        })
        .await
    }

    /// The Shielded balance's fundraising address: the account's external
    /// address at diversifier index 1, with the notes the account has
    /// received so far. The refusals of [`Self::shielded_receive_address`].
    pub async fn shielded_fundraising(&self) -> Result<ShieldedFundraising, ShieldedError> {
        on_pool(&self.session, self.wallet_id, |_, lib| async move {
            super::shielded_fundraising::fundraising(&lib).await
        })
        .await
    }

    /// The account's incoming viewing key (bech32m, `dashivk1…` on mainnet,
    /// `tdashivk1…` elsewhere), derived from the seed under `grant`: a
    /// `revealSecret` grant for this wallet, which the call consumes.
    pub async fn reveal_shielded_viewing_key(
        &self,
        grant: String,
    ) -> Result<ShieldedViewingKey, ShieldedError> {
        let (session, wallet) = (std::sync::Arc::clone(&self.session), self.wallet_id);
        let key = self
            .session
            .on_runtime(async move {
                let _op = session.enter().await?;
                session.require_wallet(&wallet)?;
                let vault = session.vault.clone();
                tokio::task::spawn_blocking(move || {
                    super::shielded_fundraising::reveal_viewing_key(&vault, &wallet.0, &grant)
                })
                .await
                .map_err(EngineError::from)
            })
            .await
            .map_err(super::PlatformError::from)??;
        Ok(ShieldedViewingKey { key })
    }

    /// Another address of the same shielded account, new on every call, for
    /// a payer who should not see the last one. A scan finds what is paid to
    /// it as it does the default address, a restore's from the phrase alone
    /// included, so nothing is stored. The refusals of
    /// [`Self::shielded_receive_address`]. As
    /// `platform_wallet_manager_shielded_fresh_address`
    /// (`rs-platform-wallet-ffi/src/shielded_sync.rs`).
    pub async fn shielded_new_address(&self) -> Result<ShieldedAddress, ShieldedError> {
        self.shielded_receive_address().await?;
        pool::on_wallet(&self.session, self.wallet_id, |_, pw| async move {
            pool::new_address(&pw).await
        })
        .await
    }

    /// What moving `amount` of the Core balance into the pool costs and
    /// buys, with the refusals of [`Self::shield_from_core`].
    pub async fn shield_quote(&self, amount: FundAmount) -> Result<ShieldQuote, ShieldedError> {
        let wallet = self.wallet_id;
        on_pool_keyset(&self.session, wallet, move |session, lib| async move {
            session.settle_unsent_fundings(wallet).await;
            let quote = match amount {
                FundAmount::Duffs { duffs } => {
                    pool::shield_quote(&session, wallet, &lib, duffs).await
                }
                FundAmount::All | FundAmount::QuotedAll { .. } => {
                    pool::shield_max_quote(&session, wallet, &lib, false).await
                }
                FundAmount::AllWithMixed => {
                    pool::shield_max_quote(&session, wallet, &lib, true).await
                }
            };
            match quote {
                Err(refused) => Err(pool::or_stuck(&session, wallet, refused).await),
                quote => quote,
            }
        })
        .await
    }

    /// What paying `amount_duffs` to the Shielded address `to` from the
    /// Core balance costs. With `coins` (coin control), from those coins
    /// alone: the quote is bound to them, and refused when one cannot fund
    /// an asset lock (`coins_locked`) or they do not cover it.
    pub async fn shield_payment_quote(
        &self,
        to: String,
        amount_duffs: u64,
        coins: Option<Vec<dashcore::OutPoint>>,
    ) -> Result<ShieldQuote, ShieldedError> {
        let wallet = self.wallet_id;
        on_pool_keyset(&self.session, wallet, move |session, lib| async move {
            session.settle_unsent_fundings(wallet).await;
            match coins {
                None => {
                    pool::checked_payment_quote(&session, wallet, &lib, &to, amount_duffs).await
                }
                Some(coins) => {
                    pool::chosen_payment_quote(&session, wallet, &lib, &to, amount_duffs, &coins)
                        .await
                }
            }
        })
        .await
    }

    /// Pays `amount_duffs` to the Shielded address `to` under `grant`, with
    /// `coins` from those coins alone, as quoted. `payee`: the username whose
    /// published address `to` is, kept with the payment so its pending lock
    /// and its history name them (an invalid one is `invalid_argument`).
    pub async fn shield_payment(
        &self,
        to: String,
        amount_duffs: u64,
        grant: String,
        coins: Option<Vec<dashcore::OutPoint>>,
        payee: Option<ShieldPayee>,
        accept_earlier: Vec<String>,
    ) -> Result<ShieldOutcome, ShieldedError> {
        valid_payee(payee.as_ref())?;
        let accepted = super::abandoned_payment::accepted(&accept_earlier)?;
        let wallet = self.wallet_id;
        on_pool_signing_keyset(&self.session, wallet, move |session, lib| async move {
            pool::shield_from(
                &session,
                wallet,
                &lib,
                FundAmount::Duffs {
                    duffs: amount_duffs,
                },
                &grant,
                Some(&to),
                coins.as_deref(),
                payee.as_ref(),
                &accepted,
            )
            .await
        })
        .await
    }

    /// The earlier payments of the Dash wallet to the person `to` and `payee`
    /// name that stand between them and a new payment, oldest first; empty
    /// where nothing does. Only for one whose result is not known it asks
    /// Platform and scans the pool. That takes 30 seconds at most, once
    /// another Shielded payment of the wallet that runs has ended. One it
    /// finds arrived is settled.
    pub async fn earlier_payments(
        &self,
        to: Option<String>,
        payee: Option<ShieldPayee>,
    ) -> Result<Vec<EarlierPayment>, ShieldedError> {
        valid_payee(payee.as_ref())?;
        let (session, wallet) = (std::sync::Arc::clone(&self.session), self.wallet_id);
        self.session
            .on_runtime(async move {
                let _op = session.enter().await?;
                session.wallet(&wallet).await?;
                Ok(super::earlier_payment::listed(&session, wallet, to, payee).await)
            })
            .await
            .map_err(super::PlatformError::from)?
    }

    /// Whether a payment to `payee` may go now, whichever of their addresses it
    /// is to: every call that pays them refuses the same (`shielded.earlier_*`).
    /// For a payment of several steps, before the first. A payment to a person
    /// without an earlier one that is open or to be told of asks no network.
    /// `accept_earlier`: the `Warn` payments the user was warned of.
    pub async fn check_payee(
        &self,
        payee: KnownPayee,
        accept_earlier: Vec<String>,
    ) -> Result<(), ShieldedError> {
        let (session, wallet) = (std::sync::Arc::clone(&self.session), self.wallet_id);
        let payee = payee.parse(&session, &accept_earlier)?;
        self.session
            .on_runtime(async move {
                let _op = session.enter().await?;
                Ok(super::admit_payee(&session, wallet, payee).await.map(drop))
            })
            .await
            .map_err(super::PlatformError::from)?
    }

    /// The abandoned payments that stand between the user and a new one to the
    /// Dash addresses `to`, or to `payee` at any of theirs
    /// (`abandoned_payment.rs`), whichever balance pays. The Dash wallet's own
    /// estimate names them for the coins it picks (`TxEstimate::earlier`). It
    /// asks no network.
    pub async fn abandoned_payments(
        &self,
        to: Vec<String>,
        payee: Option<KnownPayee>,
    ) -> Result<Vec<AbandonedPayment>, ShieldedError> {
        let (session, wallet) = (std::sync::Arc::clone(&self.session), self.wallet_id);
        let mut asked = match payee {
            Some(payee) => payee.parse(&session, &[])?.to().clone(),
            None => Default::default(),
        };
        for address in to {
            let address =
                crate::send::l1_address(address.trim(), session.network.core_network())
                    .map_err(|_| pool::invalid("to holds an address that is not a Dash one"))?;
            asked.addresses.push(address);
        }
        let listed = self.session.on_runtime(async move {
            let _op = session.enter().await?;
            super::abandoned_payment::standing(&session, wallet, &asked, &Default::default()).await
        });
        Ok(listed.await.map_err(super::PlatformError::from)?)
    }

    /// Notes that Send warned the user of the payments by locks `txids` to the
    /// person `to` and `payee` name (`EarlierState::Warn`), whatever they choose
    /// then: one of them that arrives is told before the next payment to them
    /// (`shielded.earlier_arrived`). Not of one that was refused or has an
    /// answer; it asks no network.
    pub async fn earlier_warned(
        &self,
        to: Option<String>,
        payee: Option<ShieldPayee>,
        txids: Vec<String>,
    ) -> Result<(), ShieldedError> {
        valid_payee(payee.as_ref())?;
        let wallet = self.wallet_id;
        on_pool(&self.session, wallet, move |session, lib| async move {
            let payee = payee.as_ref();
            super::earlier_payment::warned(&session, wallet, &lib, to.as_deref(), payee, &txids)
                .await
        })
        .await
    }

    /// Keeps whether the user says that the payment by lock `txid` `arrived`,
    /// after a look that proves its Dash used and finds no sign that it did;
    /// else no answer. It signs and sends nothing, and settles nothing. A later
    /// answer corrects it. One that did, after the app said that it is open or
    /// not confirmed or the user that it did not, is told before the next
    /// payment to its recipient (`shielded.earlier_arrived`), until `arrived`
    /// says that they saw it.
    pub async fn answer_earlier_payment(
        &self,
        txid: String,
        arrived: bool,
    ) -> Result<PaymentArrival, ShieldedError> {
        let wallet = self.wallet_id;
        if arrived && let Ok(txid) = txid.trim().parse() {
            let session = std::sync::Arc::clone(&self.session);
            let seen = self.session.on_runtime(async move {
                let _op = session.enter().await?;
                super::abandoned_payment::seen(&session, wallet, txid).await
            });
            if seen.await.map_err(super::PlatformError::from)? {
                return Ok(PaymentArrival::Shown);
            }
        }
        on_pool(&self.session, wallet, move |session, lib| async move {
            let kept =
                super::earlier_payment::answer(&session, wallet, &lib, &txid, arrived).await?;
            (session.hub.pump).mark_platform(wallet, [crate::PlatformChange::Shielded]);
            Ok(kept)
        })
        .await
    }

    /// Core → Shielded: an asset lock of `amount` from the Core balance
    /// under a `Shield` lease begun from `grant`, then Platform's
    /// ShieldFromAssetLock of it to the wallet's own shielded address.
    /// `QuotedAll` locks the final coins of the funding accounts.
    pub async fn shield_from_core(
        &self,
        amount: FundAmount,
        grant: String,
        progress_id: Option<u32>,
    ) -> Result<ShieldOutcome, ShieldedError> {
        let wallet = self.wallet_id;
        let call = on_pool_signing_keyset(&self.session, wallet, move |session, lib| async move {
            pool::shield(&session, wallet, &lib, amount, &grant).await
        });
        move_progress::report(
            &self.session,
            wallet,
            progress_id,
            move_progress::limited(&self.session, call),
            move_progress::shield_outcome,
        )
        .await
    }

    /// What "Move mixed coins" to Shielded would move: CoinJoin account
    /// 0's coins in one asset lock. Reads coins only.
    pub async fn shield_mixed_quote(&self) -> Result<MixedShieldQuote, ShieldedError> {
        let wallet = self.wallet_id;
        on_pool_keyset(&self.session, wallet, move |session, lib| async move {
            session.settle_unsent_fundings(wallet).await;
            super::shield_drain::quote(&session, wallet, &lib).await
        })
        .await
    }

    /// The wallet's fundings into Shielded (shields and drains), then into
    /// its Platform address, whose outcome is unknown, each in step order
    /// with what Repair would spend for it. Reads the
    /// dispatch journal and the wallet's coins only: no pool, no network.
    /// `platform.unavailable` until the journal and the tracked rows are
    /// read.
    pub async fn stuck_shield_fundings(&self) -> Result<Vec<StuckShieldFunding>, ShieldedError> {
        let (session, wallet) = (std::sync::Arc::clone(&self.session), self.wallet_id);
        let read = std::sync::Arc::clone(&session);
        let steps = session
            .on_runtime(async move {
                read.wallet(&wallet).await?;
                let ready =
                    read.leases.journal_ready() && read.leases.refresh_funding(wallet).await;
                if !ready {
                    return Ok(None);
                }
                read.settle_unsent_fundings(wallet).await;
                let shields = read.leases.stuck_shield_steps(wallet).ok();
                Ok(shields.zip(read.leases.stuck_fund_steps(wallet).ok()))
            })
            .await
            .map_err(super::PlatformError::from)?
            .ok_or(super::PlatformError::Unavailable)?;
        let mut out = Vec::with_capacity(steps.0.len() + steps.1.len());
        for (step, state) in steps.0.into_iter().chain(steps.1) {
            let repair = repair_cost(&session, wallet, &step).await;
            out.push(StuckShieldFunding {
                step,
                state,
                repair,
            });
        }
        Ok(out)
    }

    /// "Move mixed coins" to Shielded: one asset lock spending every coin
    /// of CoinJoin account 0 under a `ShieldDrain` lease begun from
    /// `grant` (a `Spend` grant of at least the quote's `total_duffs`),
    /// then Platform's ShieldFromAssetLock of it to the wallet's own
    /// shielded address. The lock is a shield's: `pending_shields` lists
    /// it and `resume_shield` applies it.
    pub async fn shield_mixed_coins(&self, grant: String) -> Result<ShieldOutcome, ShieldedError> {
        let wallet = self.wallet_id;
        on_pool_signing_keyset(&self.session, wallet, move |session, lib| async move {
            super::shield_drain::drain(&session, wallet, &lib, &grant).await
        })
        .await
    }

    /// Applies the pending Core → Shielded lock `txid` (`pending_shields`)
    /// again, its consumption known or not ("Check again"): the same
    /// outpoint, with any proof the library derives for it, never a new
    /// lock, new funding or other coins; only Platform's proof settles it
    /// (`shield_used.rs`).
    pub async fn resume_shield(
        &self,
        txid: String,
        grant: String,
    ) -> Result<ShieldOutcome, ShieldedError> {
        let wallet = self.wallet_id;
        on_pool_signing(&self.session, wallet, move |session, lib| async move {
            pool::resume(&session, wallet, &lib, &txid, &grant).await
        })
        .await
    }

    /// What sending `credits` to `to` costs, with the refusals of
    /// [`Self::shielded_send`].
    pub async fn shielded_send_quote(
        &self,
        to: String,
        credits: u64,
    ) -> Result<ShieldedSpendQuote, ShieldedError> {
        on_pool_notes(&self.session, self.wallet_id, move |_, lib| async move {
            pool::send_quote(&lib, &to, credits).await
        })
        .await
    }

    /// Shielded → Shielded: sends `credits` from the wallet's notes to the
    /// shielded address `to`, with an optional memo of at most 32 bytes,
    /// under a `ShieldedSpend` lease begun from `grant`. While the wallet
    /// has an [`UnrecordedSpend`] it runs only with `confirm_unrecorded`
    /// (the user confirmed that payment may still go through), else
    /// `shielded.unrecorded_spend` before anything is selected or signed.
    pub async fn shielded_send(
        &self,
        to: String,
        credits: u64,
        memo: Option<String>,
        grant: String,
        options: ShieldedSendOptions,
        progress_id: Option<u32>,
    ) -> Result<ShieldedSpendOutcome, ShieldedError> {
        valid_payee(options.tip.as_ref())?;
        let wallet = self.wallet_id;
        let invoice = options.invoice;
        let call = on_pool_signing_keyset(&self.session, wallet, move |session, lib| async move {
            let payment = PlatformPayment::shielded(&to, credits);
            session.grant_pays(wallet, &grant, Some(&payment))?;
            let sent = pool::send(
                &session,
                wallet,
                &lib,
                (&to, credits),
                memo.as_deref(),
                &grant,
                options,
            )
            .await;
            if let (Err(_), Some(invoice)) = (&sent, invoice) {
                super::shielded_invoice::settle_failed(&session, wallet, invoice.key).await;
            }
            sent
        });
        move_progress::report(&self.session, wallet, progress_id, call, |outcome| {
            move_progress::spend_outcome(outcome.state)
        })
        .await
    }

    /// What moving `credits` back to Core costs, with the refusals of
    /// [`Self::unshield_to_core`].
    pub async fn unshield_quote(
        &self,
        credits: u64,
        to: Option<String>,
    ) -> Result<ShieldedSpendQuote, ShieldedError> {
        on_pool_notes(&self.session, self.wallet_id, move |_, lib| async move {
            pool::unshield_quote(&lib, credits, to.as_deref()).await
        })
        .await
    }

    /// Shielded → Core: withdraws `credits` from the wallet's notes to the
    /// Core address `to`, or to the wallet's next receive address when
    /// `None`, under a `ShieldedSpend` lease begun from `grant`, for a `to` not
    /// the wallet's own only the one issued for this payment
    /// ([`PlatformPayment::core`]);
    /// `confirm_unrecorded` as for [`Self::shielded_send`].
    pub async fn unshield_to_core(
        &self,
        credits: u64,
        to: Option<String>,
        grant: String,
        confirm_unrecorded: bool,
        purpose: super::MovePurpose,
        progress_id: Option<u32>,
    ) -> Result<ShieldedSpendOutcome, ShieldedError> {
        let (wallet, asked) = (self.wallet_id, std::time::Instant::now());
        let call = on_pool_signing_keyset(&self.session, wallet, move |session, lib| async move {
            let (to, confirmed) = (to.as_deref(), confirm_unrecorded);
            let payment = to.map(|to| PlatformPayment::core(to, credits));
            let stays = match to {
                Some(to) => pool::pays_itself(&lib, to).await?,
                None => true,
            };
            if !stays || session.grant_pays(wallet, &grant, None).is_err() {
                session.grant_pays(wallet, &grant, payment.as_ref())?;
            }
            pool::unshield(
                &session,
                wallet,
                &lib,
                credits,
                to,
                &grant,
                (confirmed, purpose),
            )
            .await
        });
        let moved = move_progress::report(&self.session, wallet, progress_id, call, |outcome| {
            move_progress::spend_outcome(outcome.state)
        })
        .await?;
        self.session.payment_moved(wallet, purpose, asked);
        Ok(moved)
    }

    /// What moving `credits` from Shielded to the wallet's own Platform
    /// address `to` costs (its receive address when `None`), with the
    /// refusals of [`Self::unshield_to_platform`].
    pub async fn unshield_to_platform_quote(
        &self,
        credits: u64,
        to: Option<String>,
    ) -> Result<ShieldedSpendQuote, ShieldedError> {
        on_pool_keyset(&self.session, self.wallet_id, move |_, lib| async move {
            pool::unshield_to_platform_quote(&lib, credits, to.as_deref()).await
        })
        .await
    }

    /// Shielded → Platform: unshields `credits` from the wallet's notes to
    /// `to`, one of the wallet's own Platform addresses (its receive address
    /// when `None`; any other is `shielded.invalid_address` before the grant
    /// is redeemed), under a `ShieldedSpend` lease begun from `grant`;
    /// `confirm_unrecorded` as for [`Self::shielded_send`]. `top_up` is the
    /// identity top-up the move is the first step of: the move's
    /// `FromShielded` activity row names it from before it is sent, so a
    /// restart between the steps finds it.
    pub async fn unshield_to_platform(
        &self,
        credits: u64,
        to: Option<String>,
        grant: String,
        confirm_unrecorded: bool,
        progress_id: Option<u32>,
        top_up: Option<TopUpIntent>,
    ) -> Result<UnshieldToPlatformOutcome, ShieldedError> {
        let wallet = self.wallet_id;
        let call = on_pool_signing_keyset(&self.session, wallet, move |session, lib| async move {
            let (to, confirmed) = ((to.as_deref(), top_up), confirm_unrecorded);
            session.grant_pays(wallet, &grant, None)?;
            let credits = (credits, None);
            let sent = pool::unshield_to_platform_fee(
                &session, wallet, &lib, credits, to, &grant, confirmed,
            );
            Ok(sent.await?.0)
        });
        move_progress::report(&self.session, wallet, progress_id, call, |outcome| {
            move_progress::spend_outcome(outcome.state)
        })
        .await
    }

    /// What moving `credits` from Shielded to the wallet's own Dash wallet
    /// or Platform address costs, in as many transitions as it takes (up to
    /// [`super::MAX_TRANSITIONS`], or [`super::MAX_TRANSITIONS_OWN_KEY`] while
    /// a payment would be authorised by a lease's own key): the amount, the
    /// sum of their fees, and
    /// what reaches Core ([`super::shielded_move`]).
    pub async fn shielded_move_quote(
        &self,
        to: super::ShieldedMoveTo,
        credits: u64,
    ) -> Result<ShieldedSpendQuote, ShieldedError> {
        on_pool_notes(
            &self.session,
            self.wallet_id,
            move |session, lib| async move {
                let ceiling = super::shielded_move::ceiling(&session);
                super::shielded_move::move_quote(&lib, to, credits, ceiling).await
            },
        )
        .await
    }

    /// The most a spend of `kind` moves out of Shielded now, in one
    /// transition and (to Core or Platform) in a move of several.
    pub async fn shielded_most(
        &self,
        kind: super::ShieldedSpendKind,
    ) -> Result<super::ShieldedMost, ShieldedError> {
        on_pool_keyset(
            &self.session,
            self.wallet_id,
            move |session, lib| async move {
                let ceiling = super::shielded_move::ceiling(&session);
                super::shielded_move::most(&lib, kind, ceiling).await
            },
        )
        .await
    }

    /// Shielded → the wallet's own Dash wallet or Platform address: moves
    /// `credits` in the transitions [`Self::shielded_move_quote`] quoted,
    /// under one `ShieldedSpend` lease begun from `grant`;
    /// `confirm_unrecorded` as for [`Self::shielded_send`]. `what` a move to
    /// Core is for: a payment's starts only while the sync runs and no rescan
    /// does ([`PlatformError::SyncNotReady`], nothing moved), and a gift card's is
    /// kept with its order before it is sent, so a restart finds it
    /// ([`Self::purchase_moves`]). An order without a seller, an id or an
    /// amount, or of a move to Platform, is `invalid_argument`. The user's own
    /// is refused `shielded.coins_changed`, its grant kept, when it no longer
    /// takes and brings what its review showed ([`super::ReviewedMove`]).
    pub async fn shielded_move(
        &self,
        to: super::ShieldedMoveTo,
        credits: u64,
        grant: String,
        confirm_unrecorded: bool,
        progress_id: Option<u32>,
        what: super::MoveFor,
    ) -> Result<super::ShieldedMoveOutcome, ShieldedError> {
        let (wallet, asked) = (self.wallet_id, std::time::Instant::now());
        let (purpose, purchase, reviewed) = what.split();
        if let Some(purchase) = &purchase {
            purchase.check(to)?;
        }
        let to = (to, purchase.map(Into::into));
        let call = on_pool_signing_keyset(&self.session, wallet, move |session, lib| async move {
            session.grant_pays(wallet, &grant, None)?;
            super::shielded_move::start(
                &session,
                wallet,
                &lib,
                to,
                (credits, reviewed),
                &grant,
                (confirm_unrecorded, purpose),
            )
            .await
        });
        let call = async {
            match purpose {
                super::MovePurpose::Own => move_progress::limited(&self.session, call).await,
                super::MovePurpose::Payment => call.await,
            }
        };
        let moved = move_progress::report_move(
            &self.session,
            wallet,
            progress_id,
            call,
            move_progress::move_outcome,
        )
        .await?;
        self.session.payment_moved(wallet, purpose, asked);
        Ok(moved)
    }

    /// Runs the rest of the unfinished move `id` under `grant`, which covers
    /// what is left of its reviewed total.
    pub async fn shielded_move_finish(
        &self,
        id: String,
        grant: String,
        progress_id: Option<u32>,
    ) -> Result<super::ShieldedMoveOutcome, ShieldedError> {
        let wallet = self.wallet_id;
        let call = on_pool_signing_keyset(&self.session, wallet, move |session, lib| async move {
            session.grant_pays(wallet, &grant, None)?;
            super::shielded_move::finish(&session, wallet, &lib, &id, &grant).await
        });
        move_progress::report_move(
            &self.session,
            wallet,
            progress_id,
            call,
            move_progress::move_outcome,
        )
        .await
    }

    /// Ends the move between the wallet's balances that `progress_id` names
    /// while it is still checked against the wallet as it is now (the stage
    /// `checkTransfer`): `true` when nothing of it was signed, and nothing
    /// will be; its own call then ends `platform.cancelled`, the grant kept.
    /// `false` once its grant is spent, and where no such move runs. The check
    /// of a move the user has just approved for the wallet's own balances ends
    /// the same way by itself after a minute.
    pub fn cancel_move_check(&self, progress_id: u32) -> Result<bool, ShieldedError> {
        let _op = self
            .session
            .try_enter()
            .map_err(super::PlatformError::from)?;
        self.session
            .require_wallet(&self.wallet_id)
            .map_err(super::PlatformError::from)?;
        let checks = &self.session.platform.move_checks;
        Ok(checks.cancel(self.wallet_id, progress_id))
    }

    /// Gives up the rest of the move `id`.
    pub async fn shielded_move_dismiss(
        &self,
        id: String,
    ) -> Result<super::ShieldedMoveView, ShieldedError> {
        let wallet = self.wallet_id;
        on_pool(&self.session, wallet, move |session, lib| async move {
            super::shielded_move::dismiss(&session, wallet, &lib, &id).await
        })
        .await
    }

    /// Gives up the rest of the moves made for the gift card order `order`
    /// of `provider` that were cut off part way, as
    /// [`Self::shielded_move_dismiss`] does for one: before a payment of the
    /// order moves that rest itself.
    pub async fn stop_purchase_moves(
        &self,
        provider: String,
        order: String,
    ) -> Result<(), ShieldedError> {
        let wallet = self.wallet_id;
        on_pool(&self.session, wallet, move |session, _| async move {
            super::shielded_move::stop_for_purchase(&session, wallet, &provider, &order).await
        })
        .await
    }

    /// The wallet's moves of several transitions, oldest first.
    pub async fn shielded_moves(&self) -> Result<Vec<super::ShieldedMoveView>, ShieldedError> {
        let wallet = self.wallet_id;
        on_pool(&self.session, wallet, move |session, lib| async move {
            super::shielded_move::views(&session, wallet, &lib).await
        })
        .await
    }

    /// The wallet's shielded history for Activity, pending rows first, then
    /// newest first; `limit` at most 500.
    pub async fn shielded_history(
        &self,
        offset: u32,
        limit: u32,
    ) -> Result<Vec<ShieldedActivity>, ShieldedError> {
        let wallet = self.wallet_id;
        on_pool(&self.session, wallet, move |session, lib| async move {
            super::shielded_metadata::migrate_best_effort(&session).await;
            lib.keep_history().await;
            let mut rows = pool::history(&lib, offset, limit).await?;
            lib.show_refusals(&mut rows).await?;
            super::registration_shielded::show_released_creates(&session, wallet, &lib, &mut rows)
                .await;
            session.name_shielded_payouts(wallet, &mut rows).await;
            session.mark_own_withdrawals(wallet, &mut rows).await;
            session.mark_core_payments(wallet, &mut rows).await;
            pool::name_sends(&session, wallet, &mut rows).await;
            if !super::shielded_metadata::can_show(session.vault()) {
                for row in &mut rows {
                    if row.kind != ShieldedActivityKind::Withdrawal {
                        row.counterparty = None;
                    }
                    if row.kind == ShieldedActivityKind::Sent && !row.paid_from_core {
                        row.contact = None;
                    }
                    row.memo = None;
                }
            }
            Ok(rows)
        })
        .await
    }
}

/// [`ShieldRepairCost`] of `step`: Repair's own draft, estimated.
async fn repair_cost(
    session: &std::sync::Arc<crate::NetworkSession>,
    wallet: crate::WalletId,
    step: &str,
) -> Result<ShieldRepairCost, EngineError> {
    let draft = session.stuck_funding_draft(wallet, step).await?;
    let estimate = draft.estimate().await?;
    Ok(ShieldRepairCost {
        mixed: draft.spends_coinjoin(),
        inputs: estimate.input_count,
        total_duffs: estimate.total_sent + estimate.fee,
        fee_duffs: estimate.fee,
    })
}
