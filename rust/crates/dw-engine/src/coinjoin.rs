//! CoinJoin in the engine (M3, owner R1; docs/contracts/m3-engine.md §2.1):
//! per-wallet mixing over `dw-coinjoin`, the network's CoinJoin options,
//! the per-wallet salt, the `CoinJoin` event, the IOS-057 recovery scan and
//! "move mixed coins".
//!
//! Mixing follows Dash Core's client (`src/coinjoin/client.cpp`):
//! - a per-wallet loop ticks every second (`DoMaintenance`, client.cpp:2439)
//!   and runs the automatic denominating step every 5–15 ticks
//!   (`COINJOIN_AUTO_TIMEOUT_MIN/MAX`, coinjoin.h:45-46);
//! - the step creates denominations and collateral inputs from the
//!   wallet's own coins when needed, then joins a known queue or starts a
//!   new one with a random unused masternode (`DoAutomaticDenominating`,
//!   client.cpp:962-1212); once V24 is seen active it also promotes ten
//!   fully mixed coins into one of the next larger denomination, or demotes
//!   one into ten of the next smaller, when Core would;
//! - each session runs [`dw_coinjoin::client::run_session`] against the
//!   masternode; this module implements its [`MixingWallet`].
//!
//! Outputs: denominations, collaterals and mixing outputs go to the DIP9
//! CoinJoin account `m/9'/coin'/4'/0'` (DESIGN.md R2). Mixing inputs and
//! collaterals are signed with the vault's mixing signer (CoinJoin account
//! only); denomination and collateral transactions made from BIP44 coins
//! with its funding signer (the same wallet's BIP44 and CoinJoin keys,
//! outputs only to the wallet).
//!
//! SPV approximations (DESIGN-opus §1.14, m3-engine.md §7): the
//! masternode-payment "skip winners" check (client.cpp:1414-1418) needs
//! `nLastPaidHeight`, which the simplified list does not carry, so it is
//! not applied; our collateral counts as valid when it is confirmed or
//! InstantSend-locked, unspent in our view and of the right amount; foreign
//! inputs of a final transaction are counted and their amounts inferred
//! from the outputs (`dw_coinjoin::client::final_tx_composition`), not
//! checked against a UTXO set. V24 counts as active once a version-3
//! provider transaction is in the verified masternode list; until then no
//! promotion or demotion is tried.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock, Weak};
use std::time::Duration;

use dashcore::blockdata::transaction::outpoint::OutPoint;
use dashcore::sighash::SighashCache;
use dashcore::{Address, BlockHash, ScriptBuf, Transaction, TxIn, TxOut, Txid};
use dw_appdb::{AppDb, AppDbError, GLOBAL_SCOPE};
use dw_coinjoin::client::{
    MixCoin, MixingWallet, RebalanceEntry, SessionOutcome, SessionParams, SessionProgress,
    WalletError, choose_session_denom, run_session, select_by_denomination,
    select_denominated_amounts,
};
use dw_coinjoin::denoms::{
    COLLATERAL_AMOUNT, DENOMINATIONS, SMALLEST_DENOMINATION, is_denominated,
};
use dw_coinjoin::messages::{Queue, denomination_to_amount};
use dw_coinjoin::planner::{self, Tally, TxPlan};
use dw_coinjoin::progress::{self, ProgressInputs};
use dw_coinjoin::queue::{QueueManager, QueueMasternode};
use dw_coinjoin::rebalance::{self, DenomCounts, Rebalance};
use dw_coinjoin::rounds::{self, RoundsCalculator, WalletTx, is_collateral_amount};
pub use dw_coinjoin::settings::CoinJoinSettings;
pub use dw_coinjoin::status::{PoolMessage, PoolState, StatusCode};
use dw_p2p::{PeerEntry, PeerPicker, Session, SessionConfig};
use dw_vault::{LockState, VaultError, VaultSigner, is_bip44_path, is_coinjoin_path};
use key_wallet::DerivationPath;
use key_wallet::managed_account::address_pool::KeySource;
use key_wallet::managed_account::managed_account_trait::ManagedAccountTrait;
use key_wallet::managed_account::managed_account_type::ManagedAccountType;
use key_wallet::transaction_checking::TransactionContext;
use key_wallet::wallet::managed_wallet_info::ManagedWalletInfo;
use key_wallet::{Signer, Utxo};
use rand::seq::SliceRandom;
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::coins::{CoinFence, WalletCoin, now_secs};
use crate::events::CoinMark;
use crate::history::TxEntry;
use crate::send::SpendOwner;
use crate::{EngineError, EngineEvent, NetworkSession, WalletId};

/// Why a CoinJoin call failed (`coinjoin.*` codes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoinJoinFailure {
    /// CoinJoin features are turned off (`enablecoinjoin` false).
    Disabled,
    /// The network's data was restored from its backup: mixing waits for
    /// its first full sync (the money gate, `restore_gate`).
    Restored,
    /// The wallet has no private keys.
    WatchOnly,
    /// The balance is below the mixing minimum (0.00162601 DASH);
    /// `min_duffs` is that minimum ("CoinJoin requires at least %2 to use").
    InsufficientFunds {
        min_duffs: u64,
    },
    /// The vault is locked: unlock it for mixing only (or fully) first.
    VaultLocked,
    /// The grant is unknown, expired or of another purpose.
    GrantInvalid,
    /// "Move mixed coins": nothing above the 1000-duff threshold to move.
    NothingToMove,
    /// The coins a move or consolidation would spend are not those of the
    /// plan the user confirmed (another set, or a higher fee): plan again.
    PlanChanged,
    /// The recovery scan needs a running SPV client; mixing does not start
    /// while chain data is reset.
    SpvNotRunning,
    NoPeers,
    /// A peer rejected a sweep transaction; the reason is Core's.
    BroadcastRejected(String),
    /// "Move mixed coins" and its consolidation wait for mixing to stop:
    /// the wallet mixes, or a session of it is still open. A mix-an-amount
    /// target change waits for every other wallet's mixing to stop.
    MixingActive,
    /// Mixing, or another move, waits for a running move of the wallet's
    /// mixed coins to end.
    MoveRunning,
    /// A reset of chain data waits for the inputs of a signed mixing round,
    /// held until the wallet sees its transaction or the observation
    /// timeout passes.
    InputsHeld,
}

impl std::fmt::Display for CoinJoinFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Disabled => f.write_str("coinjoin is disabled"),
            Self::Restored => f.write_str("mixing waits for the first sync after a restore"),
            Self::WatchOnly => f.write_str("watch-only wallet"),
            Self::InsufficientFunds { min_duffs } => {
                write!(f, "balance below the mixing minimum of {min_duffs} duffs")
            }
            Self::VaultLocked => f.write_str("vault locked"),
            Self::GrantInvalid => f.write_str("grant invalid"),
            Self::NothingToMove => f.write_str("no mixed coins to move"),
            Self::PlanChanged => f.write_str("the coins to move changed since the plan"),
            Self::SpvNotRunning => f.write_str("spv is not running"),
            Self::NoPeers => f.write_str("no connected peers"),
            Self::BroadcastRejected(r) => write!(f, "broadcast rejected: {r}"),
            Self::MixingActive => f.write_str("stop mixing first"),
            Self::MoveRunning => f.write_str("a move of the mixed coins is running"),
            Self::InputsHeld => f.write_str("a signed mixing round still holds its inputs"),
        }
    }
}

impl From<CoinJoinFailure> for EngineError {
    fn from(f: CoinJoinFailure) -> Self {
        EngineError::CoinJoin(f)
    }
}

// ---------------------------------------------------------------------------
// Public status types (mapped one to one by dw-ffi `coinjoin.rs`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MixingState {
    Idle,
    Mixing,
    Stopping,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StopReason {
    UserRequested,
    VaultLocked,
    WalletUnloaded,
    SessionClosed,
    Disabled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Unavailable {
    Disabled,
    WatchOnly,
    InsufficientFunds { min_duffs: u64 },
}

/// Core's balance names, duffs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CoinJoinBalances {
    pub anonymizable: u64,
    pub denominated: u64,
    pub normalized_anonymized: u64,
    pub fully_mixed: u64,
    /// The share of the confirmed balance belonging to CoinJoin accounts
    /// or denominations on ordinary accounts.
    pub pool_balance: u64,
    /// Of `pool_balance`, the fully mixed denominations: what Home and
    /// the source pickers show as Mixed. A coin counts here only once
    /// it is fully mixed, never before.
    pub mixed_balance: u64,
    /// What Home and the source pickers show as Mixing: the pool's
    /// not-yet-fully-mixed part (`pool_balance - mixed_balance`), plus,
    /// while the mixer runs, the plain funds earmarked for mixing up
    /// to the target that are not denominations yet. When mixing
    /// stops the earmarked plain part falls out of this figure and
    /// counts as Core again; denominations already created stay in
    /// it, so stopping never marks them Mixed or Core. Set for the
    /// status in `status_from_view`; `compute_balances` leaves the
    /// stopped (pool-only) value.
    pub mixing_balance: u64,
    /// The wallet has received funds into CoinJoin or holds denominations.
    pub used: bool,
    /// Denominated, not fully mixed, and on the CoinJoin account: mixing
    /// here can still finish them. A restored BIP44 denomination is not.
    pub mixable_unfinished: u64,
    /// Every free confirmed coin of the CoinJoin account above [`SHOWN_MIN_COIN`],
    /// mixed or not (collaterals, change, a consolidated output).
    pub coinjoin_account: u64,
    /// Of `coinjoin_account`, the coins "Move mixed coins" takes, so what it is
    /// offered for: none where too little would arrive.
    pub coinjoin_movable: u64,
    /// Confirmed, unlocked CoinJoin-account coins above [`SHOWN_MIN_COIN`]
    /// held by a coordinator hand-off (`Legacy`, `FinalInputs`, `Collateral`).
    pub held_from_mixing: u64,
    /// Of `held_from_mixing`, the coins "Return to Core" (`return_from_mixing`)
    /// takes, likewise.
    pub held_returnable: u64,
    /// What a payment from the Dash wallet gains once all Dash in the CoinJoin account
    /// is back there, a locked, held or unconfirmed coin as if it were free: what its
    /// return pays out, less what a lock pays to take each output.
    pub coinjoin_arrives: u64,
    /// What mixing could still use of the confirmed or InstantSend-locked,
    /// unlocked plain coins (not on the CoinJoin account, not denominated):
    /// the funds a target raise can earmark and denominate. Dust,
    /// collateral-sized coins and coins off the BIP44 account are not in it.
    pub plain_mixable: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ProgressInfo {
    pub overall_percent: f64,
    pub denominated_percent: f64,
    pub partially_mixed_percent: f64,
    pub mixed_percent: f64,
    pub average_rounds: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AmountAndRounds {
    pub amount: u64,
    pub rounds: u32,
    pub insufficient_inputs: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionInfo {
    /// proTxHash in display order.
    pub pro_tx_hash: Option<String>,
    pub service: Option<String>,
    pub denomination: Option<u64>,
    pub state: PoolState,
    pub entries: u32,
    pub last_message: Option<PoolMessage>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CoinJoinStatus {
    pub wallet_id: WalletId,
    pub state: MixingState,
    pub stop_reason: Option<StopReason>,
    pub unavailable: Option<Unavailable>,
    pub balances: CoinJoinBalances,
    pub progress: ProgressInfo,
    pub amount_and_rounds: AmountAndRounds,
    pub submitted_denominations: Vec<u64>,
    pub sessions: Vec<SessionInfo>,
    pub status: StatusCode,
    pub queue_size: u32,
    /// HD wallets have no keypool: always `None`.
    pub keys_left: Option<u32>,
}

/// IOS-057 recovery scan result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryReport {
    pub coinjoin_addresses_scanned: u32,
    pub bip44_addresses_scanned: u32,
    /// Every coin of the CoinJoin account, mixed or not.
    pub coinjoin_balance: u64,
    /// The fully mixed amount, as the CoinJoin status reports it.
    pub fully_mixed: u64,
    pub new_transactions: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SweepDestination {
    Wallet,
    Shielded,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SweepChunkInfo {
    pub inputs: u32,
    pub amount: u64,
    pub fee: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SweepPlan {
    pub destination: SweepDestination,
    pub total: u64,
    pub chunks: Vec<SweepChunkInfo>,
    /// Of `total`, the value of the coins with the wallet's rounds.
    pub fully_mixed: u64,
    /// Of `total`, the value of the CoinJoin account's other coins
    /// (denominations short of the rounds, collaterals, change): the move
    /// takes the whole account.
    pub not_fully_mixed: u64,
    /// The CoinJoin account's coins that wait for a confirmation, which
    /// the move leaves (an InstantSend-locked coin among them).
    pub unconfirmed: u32,
    /// What [`NetworkSession::move_mixed_coins`] takes to run this plan.
    pub quote_id: String,
}

/// The consolidation round before a move to Shielded (iOS #1221).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsolidationPlan {
    /// What leaves the coins swept: the outputs plus the fees. The outputs
    /// stay in the wallet's CoinJoin account.
    pub total: u64,
    /// One transaction each, to one fresh CoinJoin-account address.
    pub chunks: Vec<SweepChunkInfo>,
    pub fully_mixed: u64,
    pub not_fully_mixed: u64,
    /// The CoinJoin account's coins once the round confirms: its outputs
    /// and every coin it leaves (not final yet, held, dust).
    pub coins_after: u32,
    /// The account's coins that wait for a confirmation, which the round
    /// leaves (an InstantSend-locked coin among them).
    pub unconfirmed: u32,
    /// What [`NetworkSession::consolidate_mixed_coins`] takes to run this
    /// plan.
    pub quote_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SweepResult {
    pub txids: Vec<String>,
    /// What left the CoinJoin account in the chunks the network took:
    /// `received + fee`.
    pub moved: u64,
    /// Of `moved`, what their outputs pay.
    pub received: u64,
    /// Of `moved`, their fees.
    pub fee: u64,
    pub remaining: u64,
    pub failure_code: Option<String>,
    /// With `coinjoin.broadcast_unknown`: the chunk that may be on the
    /// network (display txid), its coins reserved until a block or an
    /// InstantSend lock shows it, or a block spends one of them otherwise.
    pub unknown_txid: Option<String>,
}

// ---------------------------------------------------------------------------
// Settings and salt persistence (app.sqlite)
// ---------------------------------------------------------------------------

/// Network-wide options (`GLOBAL_SCOPE`).
const SETTINGS_KEY: &str = "coinjoin.settings";
/// Per-wallet salt, display hex (`coinjoinsalt get`).
const SALT_KEY: &str = "coinjoin.salt";
const HANDOFF_PREFIX: &str = "coinjoin.handoff.";
pub(crate) const TRACKED_WALLET_KEY: &str = "coinjoin.handoff_tracked";
const TRACKED_ORIGIN_PREFIX: &str = "coinjoin.handoff_origin.";
pub(crate) const RETURN_PREFIX: &str = "coinjoin.return.";
/// The rate of every transaction mixing makes by itself and of every move of
/// mixed coins. A mixing transaction pays no fee and a session's collateral a
/// fixed one: Dash Core lets both in below its minimum relay fee.
pub(crate) const FEE_PER_KB: u64 = crate::send::RECOMMENDED_FEE_PER_KB;
/// Coins a move of mixed coins leaves behind.
pub(crate) const SWEEP_MIN_COIN: u64 = dw_coinjoin::recovery::sweep_min_coin(FEE_PER_KB);
/// Coins that no figure of the CoinJoin account counts.
const SHOWN_MIN_COIN: u64 = 1_000;
/// Balance needed to start mixing.
pub const MIN_MIXING_BALANCE: u64 = dw_coinjoin::planner::min_mixing_balance(FEE_PER_KB);

fn handoff_key(outpoint: OutPoint) -> String {
    format!("{HANDOFF_PREFIX}{outpoint}")
}

#[derive(Debug, Clone)]
pub(crate) enum CoinJoinHandoff {
    FinalInputs,
    Collateral(Box<Transaction>),
    Legacy,
}

pub(crate) fn read_handoffs(
    db: &AppDb,
    scope: &str,
    coins: &[(OutPoint, Option<Txid>, bool)],
) -> Result<HashMap<OutPoint, CoinJoinHandoff>, AppDbError> {
    let mut handoffs = HashMap::new();
    let tracked_wallet = db.setting(scope, TRACKED_WALLET_KEY)?.as_deref() == Some("1");
    for &(outpoint, origin, eligible_for_legacy_hold) in coins {
        let handoff = if let Some(value) = db.setting(scope, &handoff_key(outpoint))? {
            (hex::decode(value).ok())
                .and_then(|bytes| dashcore::consensus::deserialize::<Transaction>(&bytes).ok())
                .filter(|tx| tx.input.len() == 1 && tx.input[0].previous_output == outpoint)
                .map_or(CoinJoinHandoff::FinalInputs, |tx| {
                    CoinJoinHandoff::Collateral(Box::new(tx))
                })
        } else if eligible_for_legacy_hold && !tracked_wallet {
            if let Some(origin) = origin
                && db.setting(scope, &tracked_origin_key(origin))?.as_deref() == Some("1")
            {
                continue;
            }
            CoinJoinHandoff::Legacy
        } else {
            continue;
        };
        handoffs.insert(outpoint, handoff);
    }
    Ok(handoffs)
}

/// Of `coins`, those this wallet signed into a mixing round's final
/// transaction: a stored handoff record that is no collateral's
/// ([`CoinJoinHandoff::FinalInputs`], as [`read_handoffs`] reads it).
pub(crate) fn signed_into_round(
    db: &AppDb,
    scope: &str,
    coins: impl IntoIterator<Item = OutPoint>,
) -> Result<BTreeSet<OutPoint>, AppDbError> {
    let coins: Vec<_> = coins.into_iter().map(|o| (o, None, false)).collect();
    Ok(read_handoffs(db, scope, &coins)?
        .into_iter()
        .filter(|(_, h)| matches!(h, CoinJoinHandoff::FinalInputs))
        .map(|(o, _)| o)
        .collect())
}

fn tracked_origin_key(template: Txid) -> String {
    format!("{TRACKED_ORIGIN_PREFIX}{template}")
}

pub(crate) fn coinjoin_template(tx: &Transaction) -> Txid {
    let mut template = tx.clone();
    for input in &mut template.input {
        input.script_sig = ScriptBuf::new();
    }
    template.txid()
}

impl NetworkSession {
    pub(crate) async fn mark_coinjoin_handoffs_tracked(
        &self,
        wallet_id: WalletId,
    ) -> Result<(), EngineError> {
        let scope = dw_appdb::local_scope(&wallet_id.to_string());
        self.appdb_op(move |db| db.set_setting_durable(&scope, TRACKED_WALLET_KEY, Some("1")))
            .await
    }

    async fn record_coinjoin_handoff(
        &self,
        wallet_id: WalletId,
        inputs: Vec<OutPoint>,
        collateral: Option<&Transaction>,
        origins: Vec<Txid>,
    ) -> Result<(), EngineError> {
        let scope = dw_appdb::local_scope(&wallet_id.to_string());
        let value = collateral.map_or_else(
            || "final".into(),
            dashcore::consensus::encode::serialize_hex,
        );
        self.appdb_op(move |db| {
            let keys: Vec<String> = inputs.into_iter().map(handoff_key).collect();
            let origins: Vec<String> = origins.into_iter().map(tracked_origin_key).collect();
            let updates: Vec<(&str, Option<&str>)> = keys
                .iter()
                .map(|key| (key.as_str(), Some(value.as_str())))
                .chain(origins.iter().map(|key| (key.as_str(), Some("1"))))
                .collect();
            db.set_settings_durable(&scope, &updates)
        })
        .await
    }
}

/// The setting that stores `salt`, read from a Dash Core wallet
/// (`cj_salt`) at import.
pub(crate) fn salt_setting(salt: &[u8; 32]) -> (&'static str, String) {
    (SALT_KEY, rounds::salt_to_display_hex(salt))
}

/// The restore lookahead a recovery scan raises the accounts to.
pub const RECOVERY_LOOKAHEAD: u32 = 1_000;

/// Tests: data dirs whose next recovery scan stops right after its write,
/// as a quit there would.
#[cfg(test)]
pub(crate) static QUIT_AFTER_RECOVERY_WRITE_IN: std::sync::Mutex<Vec<std::path::PathBuf>> =
    std::sync::Mutex::new(Vec::new());
/// How long inputs of a successful session stay locked waiting for the
/// final transaction (`COINJOIN_PENDING_OBSERVATION_TIMEOUT`, coinjoin.h:56).
const PENDING_OBSERVATION_SECS: u64 = 60 * 60;
/// dash-qt's 1 s panel timer: status refresh and event rate.
const TICK: Duration = Duration::from_secs(1);

/// The queue listener's stream holds at most this many frames, and bytes; a
/// `dsq` is about 170 bytes with its header.
const LISTENER_FRAMES: usize = 64;
const LISTENER_BYTES: usize = 64 << 10;

fn encode_settings(s: &CoinJoinSettings) -> String {
    format!(
        "enabled={};multi={};sessions={};rounds={};amount={};goal={};cap={}",
        u8::from(s.enabled),
        u8::from(s.multi_session),
        s.max_sessions,
        s.rounds,
        s.target_amount_dash,
        s.denoms_goal,
        s.denoms_hard_cap
    )
}

fn decode_settings(text: &str) -> Option<CoinJoinSettings> {
    let mut s = CoinJoinSettings::default();
    for part in text.split(';') {
        let (k, v) = part.split_once('=')?;
        let n: u32 = v.parse().ok()?;
        match k {
            "enabled" => s.enabled = n != 0,
            "multi" => s.multi_session = n != 0,
            "sessions" => s.max_sessions = n,
            "rounds" => s.rounds = n,
            "amount" => s.target_amount_dash = n,
            "goal" => s.denoms_goal = n,
            "cap" => s.denoms_hard_cap = n,
            _ => {}
        }
    }
    s.validate().ok()?;
    Some(s)
}

/// Reads the stored options (defaults when none or unreadable).
pub(crate) fn load_settings(db: &AppDb) -> CoinJoinSettings {
    match db.setting(GLOBAL_SCOPE, SETTINGS_KEY) {
        Ok(Some(text)) => decode_settings(&text).unwrap_or_else(|| {
            tracing::warn!(%text, "ignoring unreadable CoinJoin settings");
            CoinJoinSettings::default()
        }),
        Ok(None) => CoinJoinSettings::default(),
        Err(e) => {
            tracing::warn!(error = %e, "could not read CoinJoin settings; using defaults");
            CoinJoinSettings::default()
        }
    }
}

fn random_salt() -> [u8; 32] {
    rand::random()
}

// ---------------------------------------------------------------------------
// Runtime state
// ---------------------------------------------------------------------------

/// One running session of a wallet.
struct SessionSlot {
    masternode: PeerEntry,
    progress: SessionProgress,
    stop: watch::Sender<bool>,
}

/// Mixing state of one wallet.
#[derive(Default)]
struct Mixer {
    mixing: bool,
    stopping: bool,
    stop_reason: Option<StopReason>,
    /// `strAutoDenomResult`.
    status: Option<StatusCode>,
    sessions: BTreeMap<u64, SessionSlot>,
    next_session: u64,
    /// Wallet height of the last successful step (`nCachedLastSuccessBlock`).
    last_success_height: u32,
    stop: Option<watch::Sender<bool>>,
    task: Option<JoinHandle<()>>,
    /// Inputs of successful sessions waiting for the final transaction, per
    /// holding session (two sessions may have locked the same coin), with
    /// the time they were added.
    held: HashMap<(OutPoint, SpendOwner), u64>,
    /// Collateral inputs locked for open sessions, with each session's owner.
    collateral_inputs: HashMap<u64, (SpendOwner, Vec<OutPoint>)>,
    /// A move of the account's coins runs ([`CoinJoinRuntime::claim_sweep`]):
    /// mixing does not start until it ends.
    sweeping: bool,
    /// Recorded sweep chunks are being sent again
    /// ([`CoinJoinRuntime::claim_resend`]): no move starts until it ends.
    resending: bool,
}

/// A wallet's claim on its CoinJoin account for a move: while it lives no
/// mixing starts and no other move runs ([`CoinJoinRuntime::claim_sweep`]).
pub(crate) struct SweepClaim<'a> {
    runtime: &'a CoinJoinRuntime,
    wallet: WalletId,
    /// A resend's claim ([`CoinJoinRuntime::claim_resend`]).
    resend: bool,
}

impl Drop for SweepClaim<'_> {
    fn drop(&mut self) {
        if let Some(m) = self.runtime.mixers().get_mut(&self.wallet) {
            if self.resend {
                m.resending = false;
            } else {
                m.sweeping = false;
            }
            self.runtime.sweep_finished.notify_waiters();
        }
    }
}

/// A reset of chain data's claim on CoinJoin: while it lives no mixing
/// starts ([`CoinJoinRuntime::claim_reset`]).
pub(crate) struct ResetClaim<'a>(&'a CoinJoinRuntime);

impl Drop for ResetClaim<'_> {
    fn drop(&mut self) {
        let _mixers = self.0.mixers();
        self.0.resetting.store(false, Ordering::SeqCst);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct CachedRoundsHistoryKey {
    mark: Option<CoinMark>,
    history_revision: u64,
    owned_revision: u64,
}

struct CachedRoundsHistory {
    key: CachedRoundsHistoryKey,
    txs: Arc<HashMap<Txid, WalletTx>>,
    used: bool,
}

fn owned_revision(owned: &HashMap<ScriptBuf, crate::history::Owned>) -> u64 {
    owned.iter().fold(0, |revision, (script, address)| {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        script.hash(&mut hasher);
        address.coinjoin.hash(&mut hasher);
        revision ^ hasher.finish()
    })
}

fn compact_rounds_history(
    history: &HashMap<Txid, TxEntry>,
    owned: &HashMap<ScriptBuf, crate::history::Owned>,
) -> (HashMap<Txid, WalletTx>, bool) {
    let txs = history
        .iter()
        .map(|(txid, e)| {
            (
                *txid,
                WalletTx {
                    outputs: e.tx.output.iter().map(|o| o.value).collect(),
                    outputs_mine: e
                        .tx
                        .output
                        .iter()
                        .map(|o| owned.contains_key(&o.script_pubkey))
                        .collect(),
                    inputs: e
                        .tx
                        .input
                        .iter()
                        .enumerate()
                        .map(|(i, input)| {
                            let value = crate::history::resolve_own_input(
                                e.own_inputs.get(&(i as u32)),
                                Some(&input.previous_output),
                                history,
                                owned,
                            )
                            .map(|(v, _)| v);
                            (input.previous_output, value)
                        })
                        .collect(),
                },
            )
        })
        .collect();
    let used = history.values().any(|entry| {
        entry.tx.output.iter().any(|o| {
            owned
                .get(&o.script_pubkey)
                .is_some_and(|address| address.coinjoin)
        })
    });
    (txs, used)
}

/// Per-session CoinJoin state (one per [`NetworkSession`]).
pub(crate) struct CoinJoinRuntime {
    settings: RwLock<CoinJoinSettings>,
    /// Held across a settings write's store and its in-memory change, so
    /// what is stored is what is applied.
    settings_write: tokio::sync::Mutex<()>,
    /// Invalidates pending starts even if CoinJoin is enabled again before they finish.
    disable_epoch: AtomicU64,
    mixers: Mutex<HashMap<WalletId, Mixer>>,
    status: RwLock<HashMap<WalletId, CoinJoinStatus>>,
    /// The wallet's coin mark (`EventHub::coin_mark`) each cached status
    /// was computed at.
    computed_at: Mutex<HashMap<WalletId, Option<CoinMark>>>,
    /// Compact transaction views for CoinJoin rounds, reused while the
    /// wallet's history revision and owned scripts match.
    rounds_history: Mutex<HashMap<WalletId, CachedRoundsHistory>>,
    /// Eviction generations prevent an in-flight projection from being
    /// republished after a wallet closes or is removed.
    rounds_history_epoch: Mutex<HashMap<WalletId, u64>>,
    queues: Mutex<QueueManager>,
    picker: Mutex<PeerPicker>,
    /// Wallets whose status a host asked for recently (UNIX seconds).
    watched: Mutex<HashMap<WalletId, u64>>,
    refresher: Mutex<Option<JoinHandle<()>>>,
    listener: Mutex<Option<JoinHandle<()>>>,
    /// Each wallet's last plan per sweep target ([`SweepQuote`]).
    quotes: Mutex<HashMap<(WalletId, SweepTarget), SweepQuote>>,
    /// V24 was seen active on this network; it never deactivates.
    v24_seen: AtomicBool,
    /// Chain data is being reset; set and read under the mixers lock.
    resetting: AtomicBool,
    sweep_finished: tokio::sync::Notify,
    /// Tests: stand-ins for a sweep's broadcast and chunk size.
    #[cfg(test)]
    pub(crate) sweep_hooks: Mutex<sweep_test_hooks::Hooks>,
    /// Tests: what became of each queue the listener received.
    #[cfg(test)]
    queue_verdicts: Mutex<Vec<dw_coinjoin::queue::QueueVerdict>>,
    /// Tests: held, the listener stops at the queue it took.
    #[cfg(test)]
    listener_gate: tokio::sync::Mutex<()>,
}

impl CoinJoinRuntime {
    pub(crate) fn new(settings: CoinJoinSettings) -> Self {
        Self {
            settings: RwLock::new(settings),
            settings_write: tokio::sync::Mutex::new(()),
            disable_epoch: AtomicU64::new(0),
            mixers: Mutex::new(HashMap::new()),
            status: RwLock::new(HashMap::new()),
            computed_at: Mutex::new(HashMap::new()),
            rounds_history: Mutex::new(HashMap::new()),
            rounds_history_epoch: Mutex::new(HashMap::new()),
            queues: Mutex::new(QueueManager::default()),
            picker: Mutex::new(PeerPicker::default()),
            watched: Mutex::new(HashMap::new()),
            refresher: Mutex::new(None),
            listener: Mutex::new(None),
            quotes: Mutex::new(HashMap::new()),
            v24_seen: AtomicBool::new(false),
            resetting: AtomicBool::new(false),
            sweep_finished: tokio::sync::Notify::new(),
            #[cfg(test)]
            sweep_hooks: Mutex::default(),
            #[cfg(test)]
            queue_verdicts: Mutex::default(),
            #[cfg(test)]
            listener_gate: tokio::sync::Mutex::default(),
        }
    }

    fn mixers(&self) -> std::sync::MutexGuard<'_, HashMap<WalletId, Mixer>> {
        self.mixers.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn quotes(&self) -> std::sync::MutexGuard<'_, HashMap<(WalletId, SweepTarget), SweepQuote>> {
        self.quotes.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Issues the quote of `picked`, `wallet`'s plan to `target`, in place
    /// of the last one; returns its id.
    fn issue_quote(&self, wallet: WalletId, target: SweepTarget, picked: &SweepCoins) -> String {
        let quote = SweepQuote::of(picked);
        let id = quote.id.clone();
        self.quotes().insert((wallet, target), quote);
        id
    }

    /// Takes `wallet`'s quote `id` for `target`: `PlanChanged` unless it is
    /// the wallet's last one and covers `picked` ([`SweepQuote::covers`]).
    /// A matching id is used once, whatever the outcome; another id leaves
    /// the last quote as it is.
    fn redeem_quote(
        &self,
        wallet: WalletId,
        target: SweepTarget,
        id: &str,
        picked: &SweepCoins,
    ) -> Result<(), CoinJoinFailure> {
        let mut quotes = self.quotes();
        let key = (wallet, target);
        if !matches!(quotes.get(&key), Some(q) if q.id == id) {
            return Err(CoinJoinFailure::PlanChanged);
        }
        match quotes.remove(&key) {
            Some(q) if q.covers(picked) => Ok(()),
            _ => Err(CoinJoinFailure::PlanChanged),
        }
    }

    pub(crate) fn settings(&self) -> CoinJoinSettings {
        *self.settings.read().unwrap_or_else(|p| p.into_inner())
    }

    /// Masternodes a session of any wallet mixes with: no second session
    /// goes to one (`IsMasternodeOrDisconnectRequested`, client.cpp:1430,
    /// 1510).
    fn session_masternodes(&self) -> HashSet<[u8; 32]> {
        self.mixers()
            .values()
            .flat_map(|m| m.sessions.values().map(|s| s.masternode.pro_tx_hash))
            .collect()
    }

    fn is_mixing(&self, id: &WalletId) -> bool {
        self.mixers().get(id).is_some_and(|m| m.mixing)
    }

    /// The wallet mixes, or a session of it is still open.
    fn busy(&self, id: &WalletId) -> bool {
        (self.mixers().get(id)).is_some_and(|m| m.mixing || !m.sessions.is_empty())
    }

    /// Claims `id`'s CoinJoin account for a move, through its last
    /// broadcast: refused while the wallet mixes or a session of it is open
    /// (`MixingActive`), or another move runs (`MoveRunning`). Checked and
    /// taken under the lock `start_mixing` sets the mixing flag under, so
    /// exactly one of the two wins.
    pub(crate) fn claim_sweep(&self, id: WalletId) -> Result<SweepClaim<'_>, CoinJoinFailure> {
        let mut mixers = self.mixers();
        let m = mixers.entry(id).or_default();
        if m.mixing || !m.sessions.is_empty() {
            return Err(CoinJoinFailure::MixingActive);
        }
        if m.sweeping || m.resending {
            return Err(CoinJoinFailure::MoveRunning);
        }
        m.sweeping = true;
        Ok(SweepClaim {
            runtime: self,
            wallet: id,
            resend: false,
        })
    }

    /// Claims `id`'s recorded sweep chunks for a send again: refused while
    /// a move of the wallet runs or another resend does (`MoveRunning`),
    /// whose chunks are its own to send. Mixing may run: the chunks'
    /// inputs read reserved to it.
    pub(crate) fn claim_resend(&self, id: WalletId) -> Result<SweepClaim<'_>, CoinJoinFailure> {
        let mut mixers = self.mixers();
        let m = mixers.entry(id).or_default();
        if m.sweeping || m.resending {
            #[cfg(test)]
            if let Some(replay) = self.sweep_hooks.lock().unwrap().resend_contended.as_ref() {
                replay.mark_reached();
            }
            return Err(CoinJoinFailure::MoveRunning);
        }
        m.resending = true;
        Ok(SweepClaim {
            runtime: self,
            wallet: id,
            resend: true,
        })
    }

    /// Claims CoinJoin for a reset of chain data: refused while a wallet
    /// mixes or a session of one is open (`MixingActive`), or a signed
    /// round's inputs are held (`InputsHeld`). Checked and taken under the
    /// lock `start_mixing` sets the mixing flag under, so exactly one of the
    /// two wins.
    pub(crate) fn claim_reset(&self) -> Result<ResetClaim<'_>, CoinJoinFailure> {
        let mixers = self.mixers();
        if mixers.values().any(|m| m.mixing || !m.sessions.is_empty()) {
            return Err(CoinJoinFailure::MixingActive);
        }
        if mixers.values().any(|m| !m.held.is_empty()) {
            return Err(CoinJoinFailure::InputsHeld);
        }
        self.resetting.store(true, Ordering::SeqCst);
        Ok(ResetClaim(self))
    }

    fn sweeping(&self, id: &WalletId) -> bool {
        self.mixers().get(id).is_some_and(|m| m.sweeping)
    }

    /// Tests: marks `id` mixing (or not) without starting its loop.
    #[cfg(any(test, all(debug_assertions, feature = "test-support")))]
    pub(crate) fn set_mixing_for_test(&self, id: WalletId, mixing: bool) {
        self.mixers().entry(id).or_default().mixing = mixing;
    }

    /// Tests: replaces the cached status of `id`.
    #[cfg(test)]
    pub(crate) fn set_status_for_test(&self, id: WalletId, status: CoinJoinStatus) {
        (self.status.write())
            .unwrap_or_else(|p| p.into_inner())
            .insert(id, status);
    }

    /// Tests: opens one mixing session of `id` with no masternode behind it,
    /// or (`open` false) drops every open session of `id`.
    #[cfg(any(test, all(debug_assertions, feature = "test-support")))]
    pub(crate) fn set_open_session_for_test(&self, id: WalletId, open: bool) {
        let mut mixers = self.mixers();
        let m = mixers.entry(id).or_default();
        if !open {
            m.sessions.clear();
            return;
        }
        let key = m.next_session;
        m.next_session += 1;
        m.sessions.insert(
            key,
            SessionSlot {
                masternode: PeerEntry {
                    pro_tx_hash: [0; 32],
                    service: None,
                    operator_public_key: [0; 48],
                    is_valid: true,
                    is_evonode: false,
                },
                progress: SessionProgress {
                    state: PoolState::Queue,
                    session_id: 0,
                    denom: 0,
                    entries: 0,
                    last_message: None,
                    status: StatusCode::TryingToConnect,
                },
                stop: watch::channel(false).0,
            },
        );
    }

    /// Tests: `input` held by `owner` since now, as a session that signed
    /// and ended leaves it.
    #[cfg(all(debug_assertions, feature = "test-support"))]
    pub(crate) fn hold_for_test(&self, id: WalletId, input: OutPoint, owner: SpendOwner) {
        let mut mixers = self.mixers();
        let held = &mut mixers.entry(id).or_default().held;
        held.insert((input, owner), now_secs());
    }

    fn any_mixing(&self) -> bool {
        self.mixers().values().any(|m| m.mixing)
    }

    /// A wallet mixes, or a mixing session of one is still open.
    fn any_busy(&self) -> bool {
        self.mixers()
            .values()
            .any(|m| m.mixing || !m.sessions.is_empty())
    }

    /// Stops every task (session close).
    pub(crate) fn shutdown(&self) {
        for m in self.mixers().values_mut() {
            if let Some(stop) = m.stop.take() {
                let _ = stop.send(true);
            }
            for s in m.sessions.values() {
                let _ = s.stop.send(true);
            }
            if let Some(t) = m.task.take() {
                t.abort();
            }
            m.mixing = false;
        }
        for slot in [&self.refresher, &self.listener] {
            if let Some(t) = slot.lock().unwrap_or_else(|p| p.into_inner()).take() {
                t.abort();
            }
        }
    }
}

// ---------------------------------------------------------------------------
// The wallet's coins as mixing sees them
// ---------------------------------------------------------------------------

/// One unspent coin with its CoinJoin facts.
#[derive(Debug, Clone)]
pub(crate) struct MixViewCoin {
    pub coin: WalletCoin,
    pub path: Option<DerivationPath>,
    /// Rounds by the input-chain walk (negative: Core's special values).
    pub rounds: i32,
    pub fully_mixed: bool,
}

impl MixViewCoin {
    fn value(&self) -> u64 {
        self.coin.utxo.value()
    }

    fn trusted(&self) -> bool {
        let u = &self.coin.utxo;
        u.is_confirmed || u.is_instantlocked || u.is_trusted
    }

    /// Confirmed or InstantSend-locked (what Core's mixing needs of its
    /// inputs and collateral).
    fn final_enough(&self) -> bool {
        self.coin.utxo.is_confirmed || self.coin.utxo.is_instantlocked
    }

    fn free(&self) -> bool {
        !self.coin.user_locked && !self.coin.reserved
    }

    /// A denomination Dash Core would count: the CoinJoin account, or a
    /// BIP44 receive or change address, which is where dash-qt mixes.
    pub(crate) fn denominated(&self) -> bool {
        self.coin.counted_denomination
    }

    /// A denomination this wallet's mixing session can spend. The session
    /// signer covers the CoinJoin account only.
    fn mixable(&self) -> bool {
        self.denominated() && self.coin.coinjoin_account
    }

    fn completed(&self) -> bool {
        self.denominated() && self.fully_mixed && self.trusted()
    }

    /// A denomination with rounds left that a session can take now.
    fn to_mix(&self) -> bool {
        let usable = self.final_enough() && self.free();
        self.mixable() && self.rounds >= 0 && !self.fully_mixed && usable
    }

    /// A coin of the CoinJoin account a sweep of it takes, or one of those `held`
    /// after mixing that Return to wallet does.
    fn for_sweep(&self, network: dashcore::Network, held: bool) -> bool {
        let released = match held {
            true => self.coin.coinjoin_handoff.is_some() && !self.coin.user_locked,
            false => self.free(),
        };
        let path = self.path.as_ref();
        self.coin.coinjoin_account && released && path.is_some_and(|p| is_coinjoin_path(p, network))
    }

    fn collateral(&self) -> bool {
        self.coin.coinjoin_account && is_collateral_amount(self.value())
    }

    fn collateral_available(&self) -> bool {
        self.free()
            || (!self.coin.user_locked
                && matches!(
                    self.coin.coinjoin_handoff,
                    Some(CoinJoinHandoff::Collateral(_))
                ))
    }

    fn bip44(&self, network: dashcore::Network) -> bool {
        self.path
            .as_ref()
            .is_some_and(|p| is_bip44_path(p, network))
    }
}

/// What a pass of mixing does ([`MixView::pass_plan`]).
struct PassPlan<'a> {
    /// What is still to be mixed.
    needs: i64,
    rebalances: Vec<(Rebalance, Vec<MixCoin>)>,
    step: PassStep<'a>,
}

enum PassStep<'a> {
    /// Everything is mixed.
    Done,
    /// Too little is free, or a collateral would pay for nothing.
    NotEnough,
    /// No coin has rounds left that what is still to be mixed has room for.
    NoCoins,
    /// A collateral that is made already is not final yet.
    Wait,
    /// Denominations, made of these coins.
    Denominate(Vec<&'a MixViewCoin>, TxPlan),
    /// A collateral, made of these coins.
    Collateral(Vec<&'a MixViewCoin>, TxPlan),
    /// A queue for a denomination or a conversion.
    Mix,
}

/// Every coin of a wallet with rounds and balances.
#[derive(Debug, Clone)]
pub(crate) struct MixView {
    pub height: u32,
    pub coins: Vec<MixViewCoin>,
    pub balances: CoinJoinBalances,
    pub total: u64,
    pub average_rounds: f32,
    /// The coins held for a masternode ([`crate::coins::CoinSnapshot`]).
    pub masternode_held: HashSet<OutPoint>,
}

impl MixView {
    pub(crate) fn fully_mixed_spendable(&self) -> impl Iterator<Item = &MixViewCoin> {
        self.coins
            .iter()
            .filter(|c| c.denominated() && c.fully_mixed && c.final_enough() && c.free())
    }

    fn has_collateral_inputs(&self, only_confirmed: bool) -> bool {
        self.coins.iter().any(|c| {
            c.collateral()
                && c.collateral_available()
                && if only_confirmed {
                    c.final_enough()
                } else {
                    c.trusted()
                }
        })
    }

    /// Denominated coins per denomination (`CountInputsWithAmount`).
    fn denom_counts(&self) -> [u32; 5] {
        let mut counts = [0u32; 5];
        for c in (self.coins.iter()).filter(|c| c.mixable() || c.completed()) {
            if let Some(i) = DENOMINATIONS.iter().position(|d| *d == c.value()) {
                counts[i] += 1;
            }
        }
        counts
    }

    /// The address whose coins pay for the collateral mixing makes, the coins and
    /// the transaction (`MakeCollateralAmounts`, client.cpp:2022-2060).
    fn collateral_plan(
        &self,
        network: dashcore::Network,
    ) -> Option<(Address, Vec<&MixViewCoin>, TxPlan)> {
        let mut tallies = self.tallies(network, false, false);
        tallies.sort_by_key(|(_, coins)| coins.iter().map(|c| c.value()).sum::<u64>());
        let (at, mut plan) = [false, true].into_iter().find_map(|try_denominated| {
            (tallies.iter().enumerate()).find_map(|(at, (_, coins))| {
                let plan = planner::plan_collaterals(&tally_of(coins), try_denominated, FEE_PER_KB);
                Some((at, plan?))
            })
        })?;
        // Case 1's remainder (the last output) is not a collateral:
        // it goes back as change.
        if plan.outputs.len() == 2 && !is_collateral_amount(plan.outputs[1]) {
            plan.change = plan.outputs.pop();
        }
        let (address, coins) = tallies.swap_remove(at);
        Some((address, coins, plan))
    }

    /// The first transaction mixing would make denominations with
    /// (`CreateDenominated`, client.cpp:2194-2224), the largest address first: one
    /// that makes something a queue takes, or its fee would buy nothing.
    fn denominate_plan(
        &self,
        network: dashcore::Network,
        settings: &CoinJoinSettings,
        to_denominate: i64,
    ) -> Option<(Vec<&MixViewCoin>, TxPlan)> {
        let mut tallies = self.tallies(network, true, true);
        let least = planner::min_value_to_mix(self.has_collateral_inputs(true));
        let sum = |coins: &[&MixViewCoin]| tally_of(coins).amount;
        let worth: u64 = (tallies.iter().map(|(_, coins)| sum(coins)))
            .filter(|amount| *amount >= SMALLEST_DENOMINATION + COLLATERAL_AMOUNT)
            .sum();
        // Core asks for another collateral here: the plan itself refuses a tally too small.
        if worth < least || to_denominate <= 0 {
            return None;
        }
        tallies.sort_by_key(|(_, coins)| std::cmp::Reverse(sum(coins)));
        let create_collateral = !self.has_collateral_inputs(false);
        let stock = self.denom_counts();
        tallies.into_iter().find_map(|(_, coins)| {
            let plan = planner::plan_denominations(
                &tally_of(&coins),
                to_denominate,
                create_collateral,
                stock,
                settings.denoms_goal,
                settings.denoms_hard_cap,
                FEE_PER_KB,
            )?;
            // What is being mixed already, or is locked, can be done first.
            let made = (plan.outputs.iter().copied()).filter(|v| is_denominated(*v));
            let made: Vec<u64> = made.collect();
            let mut then = self.after(network, &coins, &plan).balances;
            let unfinished = std::mem::replace(&mut then.mixable_unfinished, made.iter().sum());
            then.fully_mixed += unfinished.saturating_sub(then.mixable_unfinished);
            let (needs, _) = mixing_amounts(then, target_duffs(settings));
            queue_amounts(&made, needs).map(|_| (coins, plan))
        })
    }

    /// The denominations of this wallet a queue could be started for.
    fn amounts_to_mix(&self, needs: i64) -> Option<BTreeSet<u64>> {
        let values = self.coins.iter().filter(|c| c.to_mix());
        queue_amounts(&values.map(MixViewCoin::value).collect::<Vec<_>>(), needs)
    }

    /// What a pass of mixing does with these coins. `conversions`: V24 is active, where
    /// the wallet may convert denominations at all.
    fn pass_plan(
        &self,
        network: dashcore::Network,
        settings: &CoinJoinSettings,
        conversions: Option<bool>,
    ) -> PassPlan<'_> {
        let (needs, to_denominate) = mixing_amounts(self.balances, target_duffs(settings));
        // Post-V24 conversions are looked for before the "nothing to do"
        // exits (client.cpp:1035-1062): they matter once everything is
        // mixed.
        let rebalances = self.rebalance_plan_allowed(
            conversions.is_some(),
            settings.denoms_goal,
            conversions == Some(true),
        );
        let value_min = planner::min_value_to_mix(self.has_collateral_inputs(true));
        let free = anonymizable_balance(&self.coins, network, false);
        let step = if needs < 0 && rebalances.is_empty() {
            PassStep::Done
        } else if free < value_min && rebalances.is_empty() {
            PassStep::NotEnough
        } else if let Some((coins, plan)) = self.denominate_plan(network, settings, to_denominate) {
            PassStep::Denominate(coins, plan)
        } else if !self.has_collateral_inputs(true) {
            match self.has_collateral_inputs(false) {
                true => PassStep::Wait,
                false => self.collateral_step(network, settings, conversions),
            }
        } else if rebalances.is_empty() && self.amounts_to_mix(needs).is_none() {
            PassStep::NoCoins
        } else {
            PassStep::Mix
        };
        PassPlan {
            needs,
            rebalances,
            step,
        }
    }

    /// The collateral a wallet without one makes: it costs a fee, so only where the
    /// next pass, in the wallet it leaves, makes denominations or mixes.
    fn collateral_step(
        &self,
        network: dashcore::Network,
        settings: &CoinJoinSettings,
        conversions: Option<bool>,
    ) -> PassStep<'_> {
        let Some((_, coins, plan)) = self.collateral_plan(network) else {
            return PassStep::NotEnough;
        };
        let after = self.after(network, &coins, &plan);
        match after.pass_plan(network, settings, conversions).step {
            PassStep::Denominate(..) | PassStep::Mix => PassStep::Collateral(coins, plan),
            _ => PassStep::NotEnough,
        }
    }

    /// The wallet once the funding transaction that spends `spent` as `plan` says is in
    /// a block ([`NetworkSession::commit_funding_tx`]).
    fn after(&self, network: dashcore::Network, spent: &[&MixViewCoin], plan: &TxPlan) -> MixView {
        let outpoints: HashSet<OutPoint> = spent.iter().map(|c| c.coin.utxo.outpoint).collect();
        let mut after = self.clone();
        (after.coins).retain(|c| !outpoints.contains(&c.coin.utxo.outpoint));
        for c in spent {
            let (balances, value) = (&mut after.balances, c.value());
            if c.completed() {
                balances.fully_mixed = balances.fully_mixed.saturating_sub(value);
            } else if c.mixable() {
                balances.mixable_unfinished = balances.mixable_unfinished.saturating_sub(value);
            }
        }
        let to_wallet = spent.iter().all(|c| c.bip44(network));
        let outputs = (plan.outputs.iter()).map(|value| (*value, true));
        let change = plan.change.map(|value| (value, !to_wallet));
        for (n, (value, coinjoin)) in (0..).zip(outputs.chain(change)) {
            let made = made_coin(spent[0], network, n, value, coinjoin);
            if made.mixable() {
                after.balances.mixable_unfinished += value;
            }
            after.coins.push(made);
        }
        after
    }

    /// Unconfirmed denominations (`denominated_untrusted_pending`).
    fn unconfirmed_denominated(&self) -> u64 {
        self.coins
            .iter()
            .filter(|c| c.mixable() && !c.final_enough())
            .map(MixViewCoin::value)
            .sum()
    }

    /// Mixing inputs of `amount`: denominated on the CoinJoin account, not
    /// fully mixed, final, free, shuffled (`ONLY_READY_TO_MIX`).
    fn ready_to_mix(&self, amount: u64) -> Vec<MixCoin> {
        let mut coins: Vec<MixCoin> = self
            .coins
            .iter()
            .filter(|c| c.value() == amount && c.to_mix())
            .map(|c| MixCoin {
                outpoint: c.coin.utxo.outpoint,
                value: c.value(),
                script_pubkey: c.coin.utxo.txout.script_pubkey.clone(),
                rounds: c.rounds,
            })
            .collect();
        coins.shuffle(&mut rand::thread_rng());
        coins
    }

    /// `GetDenominationCounts` (wallet/coinjoin.cpp:428-455): confirmed,
    /// unlocked denominations and how many of each are fully mixed.
    pub(crate) fn rebalance_counts(&self) -> DenomCounts {
        let mut counts = DenomCounts::default();
        for c in self
            .coins
            .iter()
            .filter(|c| c.denominated() && c.free() && c.coin.utxo.is_confirmed)
        {
            if let Some(i) = DENOMINATIONS.iter().position(|d| *d == c.value()) {
                counts.total[i] += 1;
                if c.fully_mixed {
                    counts.fully_mixed[i] += 1;
                }
            }
        }
        counts
    }

    /// The conversions `DoAutomaticDenominating` would try, each with the
    /// inputs it spends: fully mixed coins on the CoinJoin account (the
    /// session signer's), final, free, shuffled (`SelectRebalanceInputs`,
    /// client.cpp:1308-1365). Those without enough inputs are left out.
    #[cfg(test)]
    pub(crate) fn rebalance_plan(
        &self,
        network: &crate::DashNetwork,
        goal: u32,
        v24_active: bool,
    ) -> Vec<(Rebalance, Vec<MixCoin>)> {
        self.rebalance_plan_allowed(conversions_allowed(network), goal, v24_active)
    }

    pub(crate) fn rebalance_plan_allowed(
        &self,
        allowed: bool,
        goal: u32,
        v24_active: bool,
    ) -> Vec<(Rebalance, Vec<MixCoin>)> {
        if !allowed {
            return Vec::new();
        }
        let mut coins: Vec<MixCoin> = self
            .coins
            .iter()
            .filter(|c| c.mixable() && c.fully_mixed && c.final_enough() && c.free())
            .map(|c| MixCoin {
                outpoint: c.coin.utxo.outpoint,
                value: c.value(),
                script_pubkey: c.coin.utxo.txout.script_pubkey.clone(),
                rounds: c.rounds,
            })
            .collect();
        coins.shuffle(&mut rand::thread_rng());
        rebalance::opportunities(&self.rebalance_counts(), goal, v24_active)
            .into_iter()
            .filter_map(|r| rebalance::select_inputs(&r, &coins).map(|inputs| (r, inputs)))
            .collect()
    }

    /// The coins `CreateDenominated` (`denominations`) or
    /// `MakeCollateralAmounts` may fund from: every tally's (tests).
    #[cfg(test)]
    pub(crate) fn funding_inputs(
        &self,
        network: dashcore::Network,
        denominations: bool,
    ) -> Vec<OutPoint> {
        (self
            .tallies(network, denominations, denominations)
            .into_iter())
        .flat_map(|(_, coins)| coins.into_iter().map(|c| c.coin.utxo.outpoint))
        .collect()
    }

    /// Coins grouped by address for funding transactions
    /// (`SelectCoinsGroupedByAddresses`, wallet/coinjoin.cpp:124-230):
    /// spendable BIP44 coins and CoinJoin-account coins that are not
    /// denominations, trusted, free; `anonymizable` additionally skips
    /// collaterals, coins at most a tenth of the smallest denomination and
    /// fully mixed coins, and groups below the smallest denomination.
    fn tallies(
        &self,
        network: dashcore::Network,
        skip_denominated: bool,
        anonymizable: bool,
    ) -> Vec<(Address, Vec<&MixViewCoin>)> {
        let mut map: BTreeMap<String, (Address, Vec<&MixViewCoin>)> = BTreeMap::new();
        for c in &self.coins {
            let usable_account = c.bip44(network) || c.coin.coinjoin_account;
            // Funding transactions must not consume our own unconfirmed
            // change. If its parent is later abandoned, a sibling input
            // recorded in the sweep journal could otherwise stay held with
            // no valid transaction to resolve it. InstantSend-locked
            // outputs are final enough for the coordinator.
            if !usable_account || !c.final_enough() || !c.free() {
                continue;
            }
            if !c.coin.utxo.is_spendable(self.height) {
                continue;
            }
            if c.denominated() && (skip_denominated || !c.mixable()) {
                continue;
            }
            if anonymizable
                && (is_collateral_amount(c.value())
                    || c.value() <= SMALLEST_DENOMINATION / 10
                    || c.fully_mixed)
            {
                continue;
            }
            let entry = map
                .entry(c.coin.utxo.address.to_string())
                .or_insert_with(|| (c.coin.utxo.address.clone(), Vec::new()));
            if entry.1.len() < planner::MAX_INPUTS_PER_ADDRESS {
                entry.1.push(c);
            }
        }
        map.into_values()
            .filter(|(_, coins)| {
                !anonymizable
                    || coins.iter().map(|c| c.value()).sum::<u64>() >= SMALLEST_DENOMINATION
            })
            .collect()
    }
}

fn anonymizable_balance<'a>(
    coins: impl IntoIterator<Item = &'a MixViewCoin>,
    network: dashcore::Network,
    include_mixing_held: bool,
) -> u64 {
    let mut anonymizable = 0u64;
    let mut by_address: BTreeMap<String, (u64, bool)> = BTreeMap::new();
    for c in coins {
        let usable = c.bip44(network) || c.coin.coinjoin_account;
        let held = c.coin.reserved && !(include_mixing_held && c.coin.mixing_held);
        if c.coin.excluded.is_some() || !usable || c.coin.user_locked || held {
            continue;
        }
        if is_collateral_amount(c.value())
            || c.value() <= SMALLEST_DENOMINATION / 10
            || c.fully_mixed
        {
            continue;
        }
        let e = by_address
            .entry(c.coin.utxo.address.to_string())
            .or_insert((0, false));
        e.0 += c.value();
        e.1 |= c.denominated();
    }
    for (amount, denominated) in by_address.into_values() {
        if amount < SMALLEST_DENOMINATION {
            continue;
        }
        let is_denom = denominated && is_denominated(amount);
        if amount >= SMALLEST_DENOMINATION + if is_denom { 0 } else { COLLATERAL_AMOUNT } {
            anonymizable += amount;
        }
    }
    anonymizable
}

/// Core's balances over `coins` (wallet/coinjoin.cpp:500-580). An
/// excluded coin (`crate::withhold`) counts in none.
fn compute_balances<'a>(
    coins: impl IntoIterator<Item = &'a MixViewCoin>,
    network: dashcore::Network,
    rounds_target: u32,
    height: u32,
) -> (CoinJoinBalances, f32) {
    let view = MixView {
        height,
        coins: (coins.into_iter())
            .filter(|c| c.coin.excluded.is_none())
            .cloned()
            .collect(),
        balances: CoinJoinBalances::default(),
        total: 0,
        average_rounds: 0.0,
        masternode_held: HashSet::new(),
    };
    let anonymizable = anonymizable_balance(&view.coins, network, true);
    let denoms: Vec<&MixViewCoin> = view.coins.iter().filter(|c| c.denominated()).collect();
    let denominated = denoms.iter().map(|c| c.value()).sum();
    let capped: Vec<(u64, i32)> = denoms
        .iter()
        .map(|c| {
            (
                c.value(),
                rounds::capped_rounds(c.rounds.max(0), rounds_target),
            )
        })
        .collect();
    let normalized_anonymized = progress::normalized_anonymized(&capped, rounds_target);
    let fully_mixed = denoms
        .iter()
        .filter(|c| c.completed())
        .map(|c| c.value())
        .sum();
    let pool_coins: Vec<&MixViewCoin> = view
        .coins
        .iter()
        .filter(|c| {
            (c.coin.coinjoin_account || c.denominated())
                && c.trusted()
                && !c.coin.utxo.is_locked
                && c.coin.utxo.is_mature(height)
        })
        .collect();
    let pool_balance = pool_coins.iter().map(|c| c.value()).sum();
    let mixed_balance = pool_coins
        .iter()
        .filter(|c| c.denominated() && c.fully_mixed)
        .map(|c| c.value())
        .sum::<u64>();
    let mixable_unfinished = denoms
        .iter()
        .filter(|c| c.mixable() && !c.completed())
        .map(|c| c.value())
        .sum();
    let average = progress::average_rounds(&capped.iter().map(|(_, r)| *r).collect::<Vec<_>>());
    let plain = view.coins.iter().filter(|c| {
        let u = &c.coin.utxo;
        !c.coin.coinjoin_account
            && !c.denominated()
            && c.final_enough()
            && !u.is_locked
            && u.is_mature(height)
    });
    let plain_mixable = anonymizable_balance(plain, network, true);
    let shown_and_moved = |held: bool| -> (u64, u64) {
        let account =
            (view.coins.iter()).filter(|c| c.coin.utxo.is_confirmed && c.for_sweep(network, held));
        let shown = (account.clone().map(MixViewCoin::value)).filter(|v| *v > SHOWN_MIN_COIN);
        let values: Vec<u64> = account
            .filter(|c| c.coin.utxo.is_spendable(height))
            .map(MixViewCoin::value)
            .collect();
        let chunks = dw_coinjoin::recovery::plan_sweep(&values, FEE_PER_KB);
        let moved = chunks.iter().flat_map(|c| &c.coins).map(|i| values[*i]);
        (shown.sum(), moved.sum())
    };
    let (coinjoin_account, coinjoin_movable) = shown_and_moved(false);
    let (held_from_mixing, held_returnable) = shown_and_moved(true);
    // The coins held after mixing go back in a transaction of their own.
    let coinjoin_arrives = [false, true]
        .into_iter()
        .flat_map(|held| {
            let values: Vec<u64> = (view.coins.iter())
                .filter(|c| c.coin.coinjoin_account && !c.coin.dust_locked)
                .filter(|c| c.coin.coinjoin_handoff.is_some() == held)
                .map(MixViewCoin::value)
                .collect();
            dw_coinjoin::recovery::plan_sweep(&values, FEE_PER_KB)
        })
        .map(|c| c.amount.saturating_sub(crate::fees::LOCK_INPUT_FEE))
        .sum();
    (
        CoinJoinBalances {
            anonymizable,
            denominated,
            normalized_anonymized,
            fully_mixed,
            pool_balance,
            mixed_balance,
            mixing_balance: pool_balance - mixed_balance,
            used: view
                .coins
                .iter()
                .any(|c| c.coin.coinjoin_account || c.denominated()),
            mixable_unfinished,
            coinjoin_account,
            coinjoin_movable,
            held_from_mixing,
            held_returnable,
            coinjoin_arrives,
            plain_mixable,
        },
        average,
    )
}

/// The Mixing figure for a status: the pool's not-fully-mixed part,
/// plus, while the mixer runs, the confirmed or InstantSend-locked plain
/// coins it will take up to the target. The target's room above the fully mixed balance
/// goes first to unfinished denominations the mixer can use. The rest
/// goes to confirmed or InstantSend-locked, unlocked plain coins.
/// Stopping mixing returns the earmarked plain coins to Core.
fn mixing_balance(b: &CoinJoinBalances, target_duffs: u64, running: bool) -> u64 {
    let pool_rest = b.pool_balance.saturating_sub(b.mixed_balance);
    if !running {
        return pool_rest;
    }
    let room = target_duffs
        .saturating_sub(b.fully_mixed)
        .saturating_sub(b.mixable_unfinished);
    pool_rest + b.plain_mixable.min(room)
}

/// The full derivation path of `address` in the wallet; a DashPay
/// contact's address is not the wallet's (MG-05 D19).
fn path_of(info: &ManagedWalletInfo, address: &Address) -> Option<DerivationPath> {
    crate::coins::own_address_info(info, address).map(|i| i.path)
}

fn target_duffs(settings: &CoinJoinSettings) -> i64 {
    i64::from(settings.target_amount_dash) * 100_000_000
}

/// Output `n`, of `value`, of a transaction that spends `from`, once it is in a block:
/// to an address of its own, in the CoinJoin account or as change in the Dash wallet.
fn made_coin(
    from: &MixViewCoin,
    network: dashcore::Network,
    n: u32,
    value: u64,
    coinjoin: bool,
) -> MixViewCoin {
    let mut hash = [0u8; 20];
    hash[..4].copy_from_slice(&n.to_le_bytes());
    let script = ScriptBuf::new_p2pkh(&dashcore::PubkeyHash::from_byte_array(hash));
    let address = Address::from_script(&script, network).expect("a P2PKH script");
    let outpoint = OutPoint::new(Txid::from_byte_array([0xff; 32]), n);
    let output = TxOut {
        value,
        script_pubkey: script,
    };
    let mut utxo = key_wallet::Utxo::new(outpoint, output, address, 0, false);
    utxo.is_confirmed = true;
    let counted_denomination = coinjoin && is_denominated(value);
    MixViewCoin {
        coin: WalletCoin {
            utxo,
            send_account: !coinjoin,
            coinjoin_account: coinjoin,
            counted_denomination,
            is_change: !coinjoin,
            foreign_incoming: false,
            own_unconfirmed: false,
            user_locked: false,
            dust_locked: false,
            reserved: false,
            mixing_held: false,
            coinjoin_handoff: None,
            lock_input: false,
            unresolved_lock: false,
            awaiting_history: false,
            excluded: None,
            ..from.coin.clone()
        },
        path: from.path.clone().filter(|_| !coinjoin),
        rounds: match counted_denomination {
            true => 0,
            false => rounds::ROUNDS_NOT_DENOMINATED,
        },
        fully_mixed: false,
    }
}

fn tally_of(coins: &[&MixViewCoin]) -> Tally {
    Tally {
        amount: coins.iter().map(|c| c.value()).sum(),
        inputs: coins.len(),
    }
}

/// `scriptSig` of a P2PKH input: `<DER signature ‖ sighash type> <pubkey>`.
pub(crate) fn p2pkh_script_sig(
    sig: &dashcore::ecdsa::EcdsaSignature,
    sighash_type: u32,
    pubkey: &dashcore::ecdsa::EcdsaPublicKey,
) -> ScriptBuf {
    let mut der = sig.with_der(<[u8]>::to_vec);
    der.push(sighash_type as u8);
    let pk = pubkey.to_compressed();
    let mut out = Vec::with_capacity(der.len() + pk.len() + 2);
    out.push(der.len() as u8);
    out.extend_from_slice(&der);
    out.push(pk.len() as u8);
    out.extend_from_slice(&pk);
    ScriptBuf::from_bytes(out)
}

/// Signs inputs of `tx` with `signer`: `(input index, previous script,
/// derivation path)`.
pub(crate) async fn sign_p2pkh_inputs(
    signer: &VaultSigner,
    tx: &mut Transaction,
    inputs: &[(usize, ScriptBuf, DerivationPath)],
    sighash_type: u32,
) -> Result<(), EngineError> {
    for (index, script, path) in inputs {
        let hash = SighashCache::new(&*tx)
            .legacy_signature_hash(*index, script, sighash_type)
            .map_err(|e| EngineError::Internal(format!("sighash: {e}")))?;
        let (sig, pubkey) = signer
            .sign_ecdsa(path, hash.to_byte_array())
            .await
            .map_err(|e| EngineError::Internal(format!("signing: {e}")))?;
        tx.input[*index].script_sig = p2pkh_script_sig(&sig, sighash_type, &pubkey);
    }
    Ok(())
}

fn unsigned_input(outpoint: OutPoint) -> TxIn {
    TxIn {
        previous_output: outpoint,
        script_sig: ScriptBuf::new(),
        sequence: 0xffff_ffff,
        witness: Default::default(),
    }
}

fn display_hex(hash: &[u8; 32]) -> String {
    hash.iter().rev().map(|b| format!("{b:02x}")).collect()
}

/// `SIGHASH_ALL`.
pub(crate) const SIGHASH_ALL: u32 = 1;

// ---------------------------------------------------------------------------
// Session-level operations
// ---------------------------------------------------------------------------

impl NetworkSession {
    /// The network's CoinJoin options. In-memory read.
    pub fn coinjoin_settings(&self) -> Result<CoinJoinSettings, EngineError> {
        let _op = self.try_enter()?;
        Ok(self.coinjoin.settings())
    }

    /// Applies and stores the options. Turning CoinJoin off stops every
    /// wallet (`stop_reason = Disabled`).
    pub async fn set_coinjoin_settings(
        self: &Arc<Self>,
        settings: CoinJoinSettings,
    ) -> Result<(), EngineError> {
        settings
            .validate()
            .map_err(|e| EngineError::InvalidArgument(e.to_string()))?;
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            let _write = this.coinjoin.settings_write.lock().await;
            this.refuse_while_locked_for_mixing()?;
            let text = encode_settings(&settings);
            this.appdb_op(move |db| db.set_setting(GLOBAL_SCOPE, SETTINGS_KEY, Some(&text)))
                .await?;
            *this
                .coinjoin
                .settings
                .write()
                .unwrap_or_else(|p| p.into_inner()) = settings;
            if !settings.enabled {
                this.coinjoin.disable_epoch.fetch_add(1, Ordering::SeqCst);
                let mixing: Vec<WalletId> = this
                    .coinjoin
                    .mixers()
                    .iter()
                    .filter(|(_, m)| m.mixing)
                    .map(|(id, _)| *id)
                    .collect();
                for id in mixing {
                    this.halt_mixing(id, StopReason::Disabled);
                }
            }
            this.refresh_all_coinjoin_status().await;
            Ok(())
        })
        .await
    }

    /// "Mix an amount": sets the network's target for `wallet_id`'s move.
    /// The target is one setting for every wallet, so a change is refused
    /// (`MixingActive`) while another wallet mixes or is stopping (a
    /// session of it still open). The check and the change are made under
    /// the lock `start_mixing` takes, so another wallet's start comes
    /// before both or after both. A failed store puts the target back.
    pub async fn set_mixing_target(
        self: &Arc<Self>,
        wallet_id: WalletId,
        target_amount_dash: u32,
    ) -> Result<(), EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            this.wallet(&wallet_id).await?;
            let _write = this.coinjoin.settings_write.lock().await;
            this.refuse_while_locked_for_mixing()?;
            let (before, settings) = {
                let mixers = this.coinjoin.mixers();
                let mut current =
                    (this.coinjoin.settings.write()).unwrap_or_else(|p| p.into_inner());
                let before = *current;
                if before.target_amount_dash == target_amount_dash {
                    return Ok(());
                }
                let settings = CoinJoinSettings {
                    target_amount_dash,
                    ..before
                };
                settings
                    .validate()
                    .map_err(|e| EngineError::InvalidArgument(e.to_string()))?;
                let busy = |m: &Mixer| m.mixing || m.stopping || !m.sessions.is_empty();
                if (mixers.iter()).any(|(id, m)| *id != wallet_id && busy(m)) {
                    return Err(CoinJoinFailure::MixingActive.into());
                }
                *current = settings;
                (before, settings)
            };
            let text = encode_settings(&settings);
            if let Err(e) = this
                .appdb_op(move |db| db.set_setting(GLOBAL_SCOPE, SETTINGS_KEY, Some(&text)))
                .await
            {
                *(this.coinjoin.settings.write()).unwrap_or_else(|p| p.into_inner()) = before;
                return Err(e);
            }
            this.refresh_all_coinjoin_status().await;
            Ok(())
        })
        .await
    }

    /// The key a vault locked for mixing keeps serves the mixing that runs
    /// as it was set; changing what or how it mixes needs an unlock.
    fn refuse_while_locked_for_mixing(&self) -> Result<(), EngineError> {
        if self.vault.mixing_continues() {
            return Err(CoinJoinFailure::VaultLocked.into());
        }
        Ok(())
    }

    /// The wallet's salt in display hex, created on first use.
    pub async fn coinjoin_salt(
        self: &Arc<Self>,
        wallet_id: WalletId,
    ) -> Result<String, EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            this.wallet(&wallet_id).await?;
            Ok(rounds::salt_to_display_hex(&this.salt_of(wallet_id).await?))
        })
        .await
    }

    /// `coinjoinsalt set`. Refused while the wallet mixes.
    pub async fn set_coinjoin_salt(
        self: &Arc<Self>,
        wallet_id: WalletId,
        salt_hex: String,
    ) -> Result<(), EngineError> {
        let salt = rounds::salt_from_display_hex(&salt_hex).ok_or_else(|| {
            EngineError::InvalidArgument("salt must be 64 lowercase hex characters".into())
        })?;
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            this.wallet(&wallet_id).await?;
            if this.coinjoin.is_mixing(&wallet_id) {
                return Err(EngineError::InvalidArgument(
                    "the salt cannot change while the wallet mixes".into(),
                ));
            }
            this.store_salt(wallet_id, &salt).await?;
            this.refresh_coinjoin_status(wallet_id).await;
            Ok(())
        })
        .await
    }

    /// `coinjoinsalt generate`: a new random salt. Refused while mixing.
    pub async fn generate_coinjoin_salt(
        self: &Arc<Self>,
        wallet_id: WalletId,
    ) -> Result<String, EngineError> {
        let salt = random_salt();
        let hex = rounds::salt_to_display_hex(&salt);
        self.set_coinjoin_salt(wallet_id, hex.clone()).await?;
        Ok(hex)
    }

    async fn store_salt(&self, wallet_id: WalletId, salt: &[u8; 32]) -> Result<(), EngineError> {
        let hex = rounds::salt_to_display_hex(salt);
        let scope = wallet_id.to_string();
        self.appdb_op(move |db| db.set_setting(&scope, SALT_KEY, Some(&hex)))
            .await
    }

    /// The wallet's salt (internal byte order), generated and stored on
    /// first use.
    pub(crate) async fn salt_of(&self, wallet_id: WalletId) -> Result<[u8; 32], EngineError> {
        let scope = wallet_id.to_string();
        let stored = self
            .appdb_op(move |db| db.setting(&scope, SALT_KEY))
            .await?;
        if let Some(hex) = stored {
            return rounds::salt_from_display_hex(&hex).ok_or_else(|| {
                EngineError::from(AppDbError::Corrupt(format!("{SALT_KEY} {hex:?}")))
            });
        }
        let salt = random_salt();
        self.store_salt(wallet_id, &salt).await?;
        Ok(salt)
    }

    /// The fenced wallet's coins with rounds, the fully-mixed rule and
    /// Core's balances, read under `fence` (`coins.rs`).
    pub(crate) async fn mix_view(&self, fence: &CoinFence) -> Result<MixView, EngineError> {
        let wallet_id = fence.wallet_id();
        let history_revision = self.hub.history.revision(&wallet_id);
        let history_epoch = self
            .coinjoin
            .rounds_history_epoch
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&wallet_id)
            .copied()
            .unwrap_or_default();
        let wallet = self.wallet(&wallet_id).await?;
        let snapshot = self.coin_snapshot(fence, &wallet).await?;
        let salt = self.salt_of(wallet_id).await?;
        let settings = self.coinjoin.settings();
        let network = self.network.core_network();
        let (owned, paths) = {
            let state = crate::wallet_read::info_of(&wallet).await?;
            let owned = crate::history_ops::owned_scripts(&state);
            let paths: HashMap<Address, DerivationPath> = snapshot
                .coins
                .iter()
                .filter_map(|c| {
                    path_of(&state.core_wallet, &c.utxo.address)
                        .map(|p| (c.utxo.address.clone(), p))
                })
                .collect();
            (owned, paths)
        };
        let mark = self.hub.coin_mark(&wallet_id);
        let key = CachedRoundsHistoryKey {
            mark,
            history_revision,
            owned_revision: owned_revision(&owned),
        };
        let cache_is_current = self.hub.history.revision(&wallet_id) == history_revision
            && self
                .coinjoin
                .rounds_history_epoch
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get(&wallet_id)
                .copied()
                .unwrap_or_default()
                == history_epoch;
        let cached = cache_is_current
            .then(|| {
                self.coinjoin
                    .rounds_history
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .get(&wallet_id)
                    .filter(|history| history.key == key)
                    .map(|history| (Arc::clone(&history.txs), history.used))
            })
            .flatten();
        let (txs, history_used) = if let Some(cached) = cached {
            cached
        } else {
            let ((txs, used), projected_revision) =
                self.hub.history.read_with_revision(&wallet_id, |history| {
                    compact_rounds_history(history, &owned)
                });
            let txs = Arc::new(txs);
            let still_current = projected_revision == history_revision
                && projected_revision == self.hub.history.revision(&wallet_id);
            let epochs = self
                .coinjoin
                .rounds_history_epoch
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            if still_current && epochs.get(&wallet_id).copied().unwrap_or_default() == history_epoch
            {
                let mut cached = self
                    .coinjoin
                    .rounds_history
                    .lock()
                    .unwrap_or_else(|p| p.into_inner());
                let publish = cached
                    .get(&wallet_id)
                    .is_none_or(|history| history.key.history_revision <= projected_revision);
                if publish {
                    cached.insert(
                        wallet_id,
                        CachedRoundsHistory {
                            key,
                            txs: Arc::clone(&txs),
                            used,
                        },
                    );
                }
            }
            (txs, used)
        };
        let masternode_held = snapshot.masternode_held;
        let mut calc = RoundsCalculator::new(txs.as_ref());
        let mut view_coin = |coin: WalletCoin| {
            let path = paths.get(&coin.utxo.address).cloned();
            let denominated = coin.counted_denomination;
            let rounds = if denominated {
                calc.rounds(&coin.utxo.outpoint)
            } else if is_collateral_amount(coin.utxo.value()) {
                rounds::ROUNDS_COLLATERAL
            } else {
                rounds::ROUNDS_NOT_DENOMINATED
            };
            let fully_mixed = denominated
                && rounds::is_fully_mixed(rounds, settings.rounds, &coin.utxo.outpoint, &salt);
            MixViewCoin {
                path,
                coin,
                rounds,
                fully_mixed,
            }
        };
        let coins: Vec<MixViewCoin> = snapshot.coins.into_iter().map(&mut view_coin).collect();
        // Coins signed into a round the network locked before the wallet
        // saw it count in the balances, never among the coins to spend.
        let in_round: Vec<MixViewCoin> = snapshot.in_round.into_iter().map(view_coin).collect();
        let (mut balances, average_rounds) = compute_balances(
            coins.iter().chain(&in_round),
            network,
            settings.rounds,
            snapshot.height,
        );
        balances.used |= history_used;
        let total = (coins.iter())
            .filter(|c| c.coin.excluded.is_none())
            .map(MixViewCoin::value)
            .sum();
        Ok(MixView {
            height: snapshot.height,
            coins,
            balances,
            total,
            average_rounds,
            masternode_held,
        })
    }

    /// [`Self::mix_view`] for an unattended spender (the automatic pass, a
    /// mixing session's inputs): `None` while the dispatch journal is not
    /// read, whose signed locks' inputs (O-2) would read free (review Opus
    /// closure C-1), or while a replay runs (0.1.x-bal §1).
    pub(crate) async fn pass_view(
        &self,
        fence: &CoinFence,
    ) -> Result<Option<MixView>, EngineError> {
        if !self.leases.journal_ready() || self.hub.restore.is_restored() {
            return Ok(None);
        }
        let view = (self.replay_guarded(fence.wallet_id(), self.mix_view(fence))).await;
        if let Err(EngineError::RescanInProgress | EngineError::RescanInterrupted) = view {
            self.set_mix_status(fence.wallet_id(), StatusCode::SyncInProgress);
            return Ok(None);
        }
        #[cfg(test)]
        if let Some(coins) = sweep_hooks(self).pass_coins {
            let mut view = view?;
            let (network, rounds) = (self.network.core_network(), self.coinjoin.settings().rounds);
            (view.balances, _) = compute_balances(&coins, network, rounds, view.height);
            view.coins = coins;
            return Ok(Some(view));
        }
        view.map(Some)
    }

    /// [`Self::mix_view`] under a fence taken for the read only: for
    /// callers that spend nothing of what they read.
    pub(crate) async fn read_mix_view(&self, wallet_id: WalletId) -> Result<MixView, EngineError> {
        let fence = self.coin_fence(wallet_id).await?;
        self.mix_view(&fence).await
    }

    // ---- status ----------------------------------------------------------

    /// A wallet of this session mixes, or a mixing session of one is still
    /// open: closing the network would cut it (a network switch refuses).
    pub fn mixing_busy(&self) -> bool {
        self.coinjoin.any_busy()
    }

    /// The wallet's mixing status. In-memory read of the status the
    /// refresher keeps (once a second); the first call for a wallet computes
    /// it on a helper thread.
    pub fn coinjoin_status(
        self: &Arc<Self>,
        wallet_id: WalletId,
    ) -> Result<CoinJoinStatus, EngineError> {
        let _op = self.try_enter()?;
        let manager = self.manager()?;
        if manager.get_wallet_blocking(&wallet_id.0).is_none() {
            return Err(EngineError::WalletNotFound(wallet_id.to_string()));
        }
        self.coinjoin
            .watched
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(wallet_id, now_secs());
        self.ensure_coinjoin_refresher();
        let cached = self
            .coinjoin
            .status
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .get(&wallet_id)
            .cloned();
        if let Some(s) = cached {
            return Ok(s);
        }
        let this = Arc::clone(self);
        let rt = self.rt.clone();
        std::thread::scope(|scope| {
            scope
                .spawn(move || {
                    rt.block_on(async {
                        let fence = this.coin_fence(wallet_id).await?;
                        this.compute_coinjoin_status(&fence).await
                    })
                })
                .join()
                .map_err(|_| EngineError::Internal("CoinJoin status computation panicked".into()))?
        })
    }

    /// The fenced wallet's status, computed and cached.
    async fn compute_coinjoin_status(
        &self,
        fence: &CoinFence,
    ) -> Result<CoinJoinStatus, EngineError> {
        let wallet_id = fence.wallet_id();
        let mark = self.hub.coin_mark(&wallet_id);
        let view = self.mix_view(fence).await?;
        self.hub.set_fully_mixed(
            wallet_id,
            view.fully_mixed_spendable().map(MixViewCoin::value).sum(),
        );
        let status = self.status_from_view(wallet_id, &view);
        self.coinjoin
            .status
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .insert(wallet_id, status.clone());
        (self.coinjoin.computed_at.lock())
            .unwrap_or_else(|p| p.into_inner())
            .insert(wallet_id, mark);
        Ok(status)
    }

    /// Wallets whose cached status a block or lock has moved past since:
    /// one that confirms coins changes no balance total, so no host reads
    /// the status again (#1753).
    fn coinjoin_status_behind(&self) -> Vec<WalletId> {
        let computed = (self.coinjoin.computed_at.lock())
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        (computed.into_iter())
            .filter(|(id, mark)| self.hub.coin_mark(id) != *mark)
            .map(|(id, _)| id)
            .collect()
    }

    fn status_from_view(&self, wallet_id: WalletId, view: &MixView) -> CoinJoinStatus {
        let settings = self.coinjoin.settings();
        let mut b = view.balances;
        let target = u64::from(settings.target_amount_dash) * 100_000_000;
        let p = progress::progress(&ProgressInputs {
            balance: view.total,
            anonymizable: b.anonymizable,
            anonymized: b.fully_mixed,
            denominated: b.denominated,
            normalized_anonymized: b.normalized_anonymized,
            rounds: settings.rounds,
            target_dash: settings.target_amount_dash,
        });
        let max =
            progress::max_to_anonymize(b.anonymizable, b.fully_mixed, settings.target_amount_dash);
        let unavailable = if !self.vault.has_wallet_secret(&wallet_id.0) {
            Some(Unavailable::WatchOnly)
        } else if !settings.enabled {
            Some(Unavailable::Disabled)
        } else if view.total < MIN_MIXING_BALANCE {
            Some(Unavailable::InsufficientFunds {
                min_duffs: MIN_MIXING_BALANCE,
            })
        } else {
            None
        };
        let mixers = self.coinjoin.mixers();
        let m = mixers.get(&wallet_id);
        let state = match m {
            Some(m) if m.stopping => MixingState::Stopping,
            Some(m) if m.mixing => MixingState::Mixing,
            _ => MixingState::Idle,
        };
        b.mixing_balance = mixing_balance(&b, target, state != MixingState::Idle);
        let sessions: Vec<SessionInfo> = m
            .map(|m| {
                m.sessions
                    .values()
                    .map(|s| SessionInfo {
                        pro_tx_hash: Some(display_hex(&s.masternode.pro_tx_hash)),
                        service: s.masternode.service.map(|a| a.to_string()),
                        denomination: denomination_to_amount(s.progress.denom),
                        state: s.progress.state,
                        entries: s.progress.entries,
                        last_message: s.progress.last_message,
                    })
                    .collect()
            })
            .unwrap_or_default();
        let status = m
            .and_then(|m| {
                m.sessions
                    .values()
                    .last()
                    .map(|s| s.progress.status)
                    .or(m.status)
            })
            .unwrap_or(StatusCode::Idle);
        CoinJoinStatus {
            wallet_id,
            state,
            stop_reason: if state == MixingState::Idle {
                m.and_then(|m| m.stop_reason)
            } else {
                None
            },
            unavailable,
            balances: b,
            progress: ProgressInfo {
                overall_percent: f64::from(p.overall),
                denominated_percent: f64::from(p.denominated),
                partially_mixed_percent: f64::from(p.partially_mixed),
                mixed_percent: f64::from(p.mixed),
                average_rounds: f64::from(view.average_rounds),
            },
            amount_and_rounds: AmountAndRounds {
                amount: if max == 0 { target } else { max },
                rounds: settings.rounds,
                insufficient_inputs: view.total > 0 && max < target,
            },
            submitted_denominations: sessions.iter().filter_map(|s| s.denomination).collect(),
            sessions,
            status,
            queue_size: self
                .coinjoin
                .queues
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .len() as u32,
            keys_left: None,
        }
    }

    /// Recomputes one wallet's status and emits `CoinJoin` when it changed.
    /// Skipped while the wallet's coin fence is held (a build, a funding
    /// call, "Move mixed coins"): the cached status and its coin mark stay,
    /// and the refresher's next tick reads it again, so a held fence stalls
    /// no other wallet's status and no caller (`coins.rs`).
    pub(crate) async fn refresh_coinjoin_status(&self, wallet_id: WalletId) {
        let fence = match self.try_coin_fence(wallet_id).await {
            Ok(Some(fence)) => fence,
            Ok(None) => return,
            Err(e) => {
                (self.coinjoin.computed_at.lock())
                    .unwrap_or_else(|p| p.into_inner())
                    .remove(&wallet_id);
                tracing::debug!(%wallet_id, error = %e, "CoinJoin status refresh failed");
                return;
            }
        };
        let before = self
            .coinjoin
            .status
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .get(&wallet_id)
            .cloned();
        match self.compute_coinjoin_status(&fence).await {
            Ok(after) if before.as_ref() != Some(&after) => self.sink.emit(EngineEvent::CoinJoin {
                network: self.network.clone(),
                wallet_id,
            }),
            Ok(_) => {}
            Err(e) => tracing::debug!(%wallet_id, error = %e, "CoinJoin status refresh failed"),
        }
    }

    async fn refresh_all_coinjoin_status(&self) {
        let ids: Vec<WalletId> = self
            .coinjoin
            .status
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .keys()
            .copied()
            .collect();
        for id in ids {
            self.refresh_coinjoin_status(id).await;
        }
    }

    /// Starts the once-a-second status refresher: wallets that mix, whose
    /// status was asked for in the last minute, or whose cached status a
    /// block or lock has moved past.
    fn ensure_coinjoin_refresher(self: &Arc<Self>) {
        let mut slot = self
            .coinjoin
            .refresher
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if slot.as_ref().is_some_and(|t| !t.is_finished()) {
            return;
        }
        let weak = Arc::downgrade(self);
        *slot = Some(self.rt.spawn(async move {
            loop {
                tokio::time::sleep(TICK).await;
                let Some(this) = weak.upgrade() else { return };
                let Ok(_op) = this.try_enter() else {
                    if this.gate.is_closed() {
                        return;
                    }
                    continue;
                };
                let now = now_secs();
                let mut ids: HashSet<WalletId> = {
                    let mut watched = this
                        .coinjoin
                        .watched
                        .lock()
                        .unwrap_or_else(|p| p.into_inner());
                    watched.retain(|_, at| now.saturating_sub(*at) < 60);
                    let mut ids: HashSet<WalletId> = watched.keys().copied().collect();
                    ids.extend(
                        this.coinjoin
                            .mixers()
                            .iter()
                            .filter(|(_, m)| m.mixing)
                            .map(|(id, _)| *id),
                    );
                    ids
                };
                ids.extend(this.coinjoin_status_behind());
                for id in ids {
                    this.refresh_coinjoin_status(id).await;
                }
            }
        }));
    }

    // ---- start / stop ------------------------------------------------------

    /// "Start CoinJoin" for a wallet (QT-044, QT-112). Idempotent.
    pub async fn start_mixing(self: &Arc<Self>, wallet_id: WalletId) -> Result<(), EngineError> {
        let disable_epoch = self.coinjoin.disable_epoch.load(Ordering::SeqCst);
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            this.wallet(&wallet_id).await?;
            if this.hub.restore.is_restored() {
                return Err(CoinJoinFailure::Restored.into());
            }
            let settings = this.coinjoin.settings();
            if !settings.enabled {
                return Err(CoinJoinFailure::Disabled.into());
            }
            if !this.vault.has_wallet_secret(&wallet_id.0) {
                return Err(CoinJoinFailure::WatchOnly.into());
            }
            // The key a vault locked for mixing keeps serves the mixing
            // that runs; starting more needs an unlock.
            if this.vault.mixing_continues() {
                return Err(CoinJoinFailure::VaultLocked.into());
            }
            match this.vault.mixing_signer(&wallet_id.0) {
                Ok(_) => {}
                Err(VaultError::NoSecret) => return Err(CoinJoinFailure::WatchOnly.into()),
                Err(_) => return Err(CoinJoinFailure::VaultLocked.into()),
            }
            if this.coinjoin.is_mixing(&wallet_id) {
                return Ok(());
            }
            if this.coinjoin.sweeping(&wallet_id) {
                return Err(CoinJoinFailure::MoveRunning.into());
            }
            let view = this.read_mix_view(wallet_id).await?;
            #[cfg(test)]
            test_pause(sweep_hooks(&this).start_after_read).await;
            if view.total < MIN_MIXING_BALANCE {
                return Err(CoinJoinFailure::InsufficientFunds {
                    min_duffs: MIN_MIXING_BALANCE,
                }
                .into());
            }
            let (stop, stop_rx) = watch::channel(false);
            let weak = Arc::downgrade(&this);
            {
                let mut mixers = this.coinjoin.mixers();
                if this.coinjoin.disable_epoch.load(Ordering::SeqCst) != disable_epoch {
                    return Err(CoinJoinFailure::Disabled.into());
                }
                let m = mixers.entry(wallet_id).or_default();
                // A move claimed the account since the check above.
                if m.sweeping {
                    return Err(CoinJoinFailure::MoveRunning.into());
                }
                if this.coinjoin.resetting.load(Ordering::SeqCst) {
                    return Err(CoinJoinFailure::SpvNotRunning.into());
                }
                m.mixing = true;
                m.stopping = false;
                m.stop_reason = None;
                m.status = None;
                m.stop = Some(stop);
                m.task = Some(tokio::spawn(mixing_loop(weak, wallet_id, stop_rx)));
            }
            this.ensure_coinjoin_refresher();
            this.ensure_queue_listener();
            this.refresh_coinjoin_status(wallet_id).await;
            Ok(())
        })
        .await
    }

    /// A wallet mixes and has not reached its target: what keeps an
    /// auto-locked vault's key for mixing ([`dw_vault::Vault::lock_for_mixing`]).
    /// A wallet whose status was not read yet counts as short of it.
    pub(crate) fn mixing_toward_target(&self) -> bool {
        let mixing: Vec<WalletId> = (self.coinjoin.mixers().iter())
            .filter(|(_, m)| m.mixing)
            .map(|(id, _)| *id)
            .collect();
        let status = self
            .coinjoin
            .status
            .read()
            .unwrap_or_else(|p| p.into_inner());
        mixing
            .iter()
            .any(|id| !status.get(id).is_some_and(reached_target))
    }

    /// "Stop CoinJoin": `resetPool` (open sessions abandoned, their coins
    /// released, except those of a session whose signatures are out, held
    /// until the wallet sees them or the observation timeout) then stop.
    /// Idempotent.
    pub async fn stop_mixing(self: &Arc<Self>, wallet_id: WalletId) -> Result<(), EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            this.wallet(&wallet_id).await?;
            this.halt_mixing(wallet_id, StopReason::UserRequested);
            this.refresh_coinjoin_status(wallet_id).await;
            Ok(())
        })
        .await
    }

    /// [`Self::stop_mixing`] for every wallet of a vault that locks for good.
    pub(crate) async fn stop_all_mixing(self: &Arc<Self>) -> Result<(), EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let wallets: Vec<WalletId> = this.coinjoin.mixers().keys().copied().collect();
            for wallet_id in wallets {
                this.halt_mixing(wallet_id, StopReason::VaultLocked);
                this.refresh_coinjoin_status(wallet_id).await;
            }
            Ok(())
        })
        .await
    }

    /// Stops a wallet's loop and sessions and records why.
    pub(crate) fn halt_mixing(&self, wallet_id: WalletId, reason: StopReason) {
        let collateral: Vec<(SpendOwner, Vec<OutPoint>)>;
        {
            let mut mixers = self.coinjoin.mixers();
            let Some(m) = mixers.get_mut(&wallet_id) else {
                return;
            };
            if !m.mixing && m.sessions.is_empty() {
                return;
            }
            m.mixing = false;
            m.stopping = false;
            m.stop_reason = Some(reason);
            m.status = Some(StatusCode::Idle);
            if let Some(stop) = m.stop.take() {
                let _ = stop.send(true);
            }
            for s in m.sessions.values() {
                let _ = s.stop.send(true);
            }
            collateral = m.collateral_inputs.drain().map(|(_, v)| v).collect();
        }
        // Sessions release their own inputs and outputs as they end; the
        // collateral inputs are released here.
        for (owner, inputs) in collateral {
            self.spends.release_some(&wallet_id, owner, inputs);
        }
        if !self.coinjoin.any_mixing()
            && let Some(t) = self
                .coinjoin
                .listener
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .take()
        {
            t.abort();
        }
    }

    /// Stops mixing when a wallet is unloaded or removed.
    pub(crate) fn coinjoin_wallet_gone(&self, wallet_id: WalletId) {
        self.halt_mixing(wallet_id, StopReason::WalletUnloaded);
        self.coinjoin
            .status
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&wallet_id);
        (self.coinjoin.computed_at.lock())
            .unwrap_or_else(|p| p.into_inner())
            .remove(&wallet_id);
        self.clear_coinjoin_rounds_history(wallet_id);
    }

    /// Evicts a wallet's compact CoinJoin history projection. The epoch also
    /// invalidates a build that was already reading the wallet when eviction
    /// began.
    pub(crate) fn clear_coinjoin_rounds_history(&self, wallet_id: WalletId) {
        let mut epochs = self
            .coinjoin
            .rounds_history_epoch
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let epoch = epochs.entry(wallet_id).or_default();
        *epoch = epoch.wrapping_add(1);
        self.coinjoin
            .rounds_history
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&wallet_id);
    }

    // ---- queue listener and masternode list --------------------------------

    /// Refreshes the masternode picker from the SPV list; `false` when the
    /// list is not available yet.
    async fn refresh_picker(&self) -> bool {
        let Ok(manager) = self.manager() else {
            return false;
        };
        let Some(list) = manager.spv().masternode_list_summaries().await else {
            return false;
        };
        let entries: Vec<PeerEntry> = list
            .into_iter()
            .map(|s| PeerEntry {
                pro_tx_hash: s.pro_tx_hash,
                service: s.service_address,
                operator_public_key: s.operator_public_key,
                is_valid: s.is_valid,
                is_evonode: s.is_evonode,
            })
            .collect();
        let empty = entries.is_empty();
        self.coinjoin
            .picker
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .update(entries);
        !empty
    }

    /// Keeps one connection to a random masternode with `senddsq` open
    /// while any wallet mixes, feeding announced queues into the queue
    /// manager (Core clients learn queues from every peer; an SPV wallet
    /// has no Core peers of its own). A peer that sends queues faster than
    /// they are checked waits; one that sends a frame past
    /// [`LISTENER_BYTES`] is dropped for another masternode.
    fn ensure_queue_listener(self: &Arc<Self>) {
        let mut slot = self
            .coinjoin
            .listener
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if slot.as_ref().is_some_and(|t| !t.is_finished()) {
            return;
        }
        let weak = Arc::downgrade(self);
        *slot = Some(self.rt.spawn(async move {
            loop {
                let Some(this) = weak.upgrade() else { return };
                if !this.coinjoin.any_mixing() {
                    return;
                }
                this.refresh_picker().await;
                let target = {
                    let picker = this
                        .coinjoin
                        .picker
                        .lock()
                        .unwrap_or_else(|p| p.into_inner());
                    let mut all: Vec<PeerEntry> = picker.masternodes().cloned().collect();
                    all.shuffle(&mut rand::thread_rng());
                    all.into_iter().next()
                };
                let network = this.network.core_network();
                drop(this);
                let Some(mn) = target else {
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    continue;
                };
                let Some(addr) = mn.service else { continue };
                let config = SessionConfig {
                    want_dsq: true,
                    ..SessionConfig::default()
                };
                let session = match Session::connect(addr, network, config).await {
                    Ok(s) => s,
                    Err(e) => {
                        tracing::debug!(error = %e, "CoinJoin queue listener could not connect");
                        tokio::time::sleep(Duration::from_secs(5)).await;
                        continue;
                    }
                };
                let mut rx = session.subscribe_bounded(
                    &[dw_p2p::commands::DSQUEUE],
                    LISTENER_FRAMES,
                    LISTENER_BYTES,
                );
                while let Some(delivery) = rx.recv().await {
                    let Some(this) = weak.upgrade() else { return };
                    if !this.coinjoin.any_mixing() {
                        return;
                    }
                    #[cfg(test)]
                    let _gate = this.coinjoin.listener_gate.lock().await;
                    if let Ok(dsq) = Queue::decode(&delivery.message.payload) {
                        this.receive_queue(dsq);
                    }
                }
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }));
    }

    fn receive_queue(&self, dsq: Queue) {
        let (mn, enabled) = {
            let picker = self
                .coinjoin
                .picker
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            (
                picker
                    .by_pro_tx_hash(&dsq.pro_tx_hash)
                    .map(|e| QueueMasternode {
                        operator_public_key: e.operator_public_key,
                        is_valid: e.is_valid,
                    }),
                picker.enabled_count(),
            )
        };
        let verdict = self
            .coinjoin
            .queues
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .receive(dsq, mn.as_ref(), now_secs() as i64, enabled);
        tracing::trace!(?verdict, "dsq");
        #[cfg(test)]
        (self.coinjoin.queue_verdicts.lock().unwrap()).push(verdict);
    }

    // ---- funding transactions ----------------------------------------------

    /// Reserves `count` addresses of the CoinJoin account's external
    /// (`internal = false`) or internal chain.
    pub(crate) async fn reserve_coinjoin_addresses(
        &self,
        wallet_id: WalletId,
        count: usize,
        internal: bool,
    ) -> Result<Vec<Address>, EngineError> {
        let manager = self.manager()?;
        let wm = manager.wallet_manager_arc();
        let mut wm = wm.write().await;
        let (wallet, info) = wm
            .get_wallet_and_info_mut(&wallet_id.0)
            .ok_or_else(|| EngineError::WalletNotFound(wallet_id.to_string()))?;
        let xpub = wallet
            .accounts
            .coinjoin_accounts
            .get(&key_wallet::ChildIndex::ZERO)
            .map(|a| a.account_xpub)
            .ok_or_else(|| EngineError::Internal("the wallet has no CoinJoin account".into()))?;
        let account = info
            .core_wallet
            .accounts
            .coinjoin_accounts
            .get_mut(&key_wallet::ChildIndex::ZERO)
            .ok_or_else(|| EngineError::Internal("the wallet has no CoinJoin account".into()))?;
        let now = now_secs();
        let mut out = Vec::with_capacity(count);
        {
            let pool = match account.managed_account_type_mut() {
                ManagedAccountType::CoinJoin {
                    external_addresses,
                    internal_addresses,
                    ..
                } => {
                    if internal {
                        internal_addresses
                    } else {
                        external_addresses
                    }
                }
                _ => return Err(EngineError::Internal("not a CoinJoin account".into())),
            };
            for _ in 0..count {
                let address = (pool.next_unused(&KeySource::Public(xpub)))
                    .map_err(|e| EngineError::Internal(format!("CoinJoin address: {e}")))?;
                if !pool.reserve(&address, now) {
                    return Err(EngineError::Internal(format!(
                        "CoinJoin address: {address} not reservable"
                    )));
                }
                out.push(address);
            }
        }
        Ok(out)
    }

    /// Returns reserved CoinJoin-account addresses to the pool.
    pub(crate) async fn release_coinjoin_addresses(
        &self,
        wallet_id: WalletId,
        addresses: &[Address],
    ) {
        let Ok(manager) = self.manager() else { return };
        let wm = manager.wallet_manager_arc();
        let mut wm = wm.write().await;
        let Some(info) = wm.get_wallet_info_mut(&wallet_id.0) else {
            return;
        };
        let Some(account) = info
            .core_wallet
            .accounts
            .coinjoin_accounts
            .get_mut(&key_wallet::ChildIndex::ZERO)
        else {
            return;
        };
        if let ManagedAccountType::CoinJoin {
            external_addresses,
            internal_addresses,
            ..
        } = account.managed_account_type_mut()
        {
            for a in addresses {
                for pool in [&mut *external_addresses, &mut *internal_addresses] {
                    if let Some(i) = pool.address_index(a) {
                        pool.release_reservation(i);
                    }
                }
            }
        }
    }

    /// Builds, signs with the funding signer and broadcasts a transaction
    /// spending `coins` into `plan`'s outputs (fresh CoinJoin-account
    /// addresses) and change (BIP44 change for BIP44 coins, the CoinJoin
    /// internal chain otherwise). Returns the txid. `fence`, the coin fence
    /// `coins` were read under, is released once the inputs are reserved
    /// and signed, before the broadcast (`coins.rs`).
    async fn commit_funding_tx(
        &self,
        fence: &mut Option<CoinFence>,
        wallet_id: WalletId,
        coins: &[&MixViewCoin],
        plan: &TxPlan,
    ) -> Result<Txid, EngineError> {
        let _dispatch = self.coinjoin.claim_resend(wallet_id)?;
        let network = self.network.core_network();
        let signer = self
            .vault
            .mixing_funding_signer(&wallet_id.0)
            .map_err(|_| CoinJoinFailure::VaultLocked)?;
        let wallet = self.wallet(&wallet_id).await?;
        let mut reserved = self
            .reserve_coinjoin_addresses(wallet_id, plan.outputs.len(), false)
            .await?;
        let change = match plan.change {
            Some(_) if coins.iter().all(|c| c.bip44(network)) => {
                Some(wallet.core().next_change_address_for_account(0).await?)
            }
            Some(_) => {
                let mut a = self.reserve_coinjoin_addresses(wallet_id, 1, true).await?;
                reserved.extend(a.iter().cloned());
                a.pop()
            }
            None => None,
        };
        let mut output: Vec<TxOut> = plan
            .outputs
            .iter()
            .zip(&reserved)
            .map(|(value, addr)| TxOut {
                value: *value,
                script_pubkey: addr.script_pubkey(),
            })
            .collect();
        if let (Some(value), Some(addr)) = (plan.change, &change) {
            output.push(TxOut {
                value,
                script_pubkey: addr.script_pubkey(),
            });
        }
        output.shuffle(&mut rand::thread_rng());
        let mut tx = Transaction {
            version: 2,
            lock_time: 0,
            input: coins
                .iter()
                .map(|c| unsigned_input(c.coin.utxo.outpoint))
                .collect(),
            output,
            special_transaction_payload: None,
        };
        let to_sign: Vec<(usize, ScriptBuf, DerivationPath)> = coins
            .iter()
            .enumerate()
            .map(|(i, c)| {
                c.path
                    .clone()
                    .map(|p| (i, c.coin.utxo.txout.script_pubkey.clone(), p))
                    .ok_or_else(|| EngineError::Internal("input without a derivation path".into()))
            })
            .collect::<Result<_, _>>()?;
        if let Err(e) = sign_p2pkh_inputs(&signer, &mut tx, &to_sign, SIGHASH_ALL).await {
            self.release_coinjoin_addresses(wallet_id, &reserved).await;
            return Err(e);
        }
        if let Err(e) = self
            .record_coinjoin_handoff(wallet_id, Vec::new(), None, vec![coinjoin_template(&tx)])
            .await
        {
            self.release_coinjoin_addresses(wallet_id, &reserved).await;
            return Err(e);
        }
        if let Err(e) = self.write_sweep_outs(wallet_id, &[&tx], true, false).await {
            self.release_coinjoin_addresses(wallet_id, &reserved).await;
            return Err(e);
        }
        // Reserved under the fence, as the signed transaction's own claim.
        let owner = SpendOwner::Tx(tx.txid());
        self.spends
            .reserve(wallet_id, owner, coins.iter().map(|c| c.coin.utxo.outpoint));
        drop(fence.take());
        let _sending = self.hand_over.again();
        let sent = self.handing(tx.txid(), wallet.core().broadcast_transaction(&tx));
        match sent.await {
            Ok(txid) => {
                self.hub.note_announced(txid);
                if let Ok(manager) = self.manager() {
                    self.refresh_wallet_state(&manager, wallet_id).await;
                }
                self.hub.pump.mark_balances(wallet_id);
                self.hub.pump.mark_history(wallet_id, None);
                Ok(txid)
            }
            Err(e @ platform_wallet::PlatformWalletError::TransactionBroadcast(_)) => {
                let cleanup = self.write_sweep_outs(wallet_id, &[&tx], false, false).await;
                self.spends.release(&wallet_id, owner);
                self.release_coinjoin_addresses(wallet_id, &reserved).await;
                if let Err(cleanup) = cleanup {
                    tracing::warn!(%wallet_id, error = %cleanup, "rejected CoinJoin funding row was not cleaned up");
                }
                Err(CoinJoinFailure::BroadcastRejected(e.to_string()).into())
            }
            Err(e) => {
                tracing::warn!(reason = %e, "CoinJoin funding transaction outcome unknown");
                Ok(tx.txid())
            }
        }
    }

    /// Tests: makes collaterals of the wallet's coins, as mixing does.
    #[cfg(test)]
    pub(crate) async fn makes_collaterals(&self, wallet_id: WalletId) -> Result<bool, EngineError> {
        let mut fence = Some(self.coin_fence(wallet_id).await?);
        let Some(view) = self.pass_view(fence.as_ref().unwrap()).await? else {
            return Ok(false);
        };
        let Some((_, coins, plan)) = view.collateral_plan(self.network.core_network()) else {
            return Ok(false);
        };
        (self.commit_funding_tx(&mut fence, wallet_id, &coins, &plan)).await?;
        Ok(true)
    }

    /// `CreateCollateralTransaction` (client.cpp:2149-2191): one random
    /// collateral coin, change back when it holds two collaterals, else an
    /// `OP_RETURN` output and all of it as fee.
    async fn collateral_tx(
        &self,
        wallet_id: WalletId,
        view: &MixView,
    ) -> Result<Option<(Transaction, OutPoint, Vec<Address>)>, EngineError> {
        let mut candidates: Vec<&MixViewCoin> = view
            .coins
            .iter()
            .filter(|c| c.collateral() && c.final_enough() && c.collateral_available())
            .collect();
        candidates.shuffle(&mut rand::thread_rng());
        let Some(coin) = candidates.first() else {
            return Ok(None);
        };
        if let Some(CoinJoinHandoff::Collateral(tx)) = &coin.coin.coinjoin_handoff {
            return Ok(Some(((**tx).clone(), coin.coin.utxo.outpoint, Vec::new())));
        }
        let Some(path) = coin.path.clone() else {
            return Ok(None);
        };
        let signer = self
            .vault
            .mixing_signer(&wallet_id.0)
            .map_err(|_| CoinJoinFailure::VaultLocked)?;
        let (output, reserved) = match planner::collateral_change(coin.value()) {
            Some(change) => {
                let addrs = self.reserve_coinjoin_addresses(wallet_id, 1, true).await?;
                (
                    TxOut {
                        value: change,
                        script_pubkey: addrs[0].script_pubkey(),
                    },
                    addrs,
                )
            }
            None => (
                TxOut {
                    value: 0,
                    script_pubkey: ScriptBuf::from_bytes(vec![0x6a]),
                },
                Vec::new(),
            ),
        };
        let mut tx = Transaction {
            version: 2,
            lock_time: 0,
            input: vec![unsigned_input(coin.coin.utxo.outpoint)],
            output: vec![output],
            special_transaction_payload: None,
        };
        let script = coin.coin.utxo.txout.script_pubkey.clone();
        if let Err(e) = sign_p2pkh_inputs(&signer, &mut tx, &[(0, script, path)], SIGHASH_ALL).await
        {
            self.release_coinjoin_addresses(wallet_id, &reserved).await;
            return Err(e);
        }
        Ok(Some((tx, coin.coin.utxo.outpoint, reserved)))
    }

    // ---- automatic denominating ------------------------------------------

    fn set_mix_status(&self, wallet_id: WalletId, status: StatusCode) {
        tracing::debug!(%wallet_id, ?status, "CoinJoin step");
        if let Some(m) = self.coinjoin.mixers().get_mut(&wallet_id) {
            m.status = Some(status);
        }
    }

    /// One `DoAutomaticDenominating` pass (client.cpp:962-1262).
    async fn auto_denominate(self: &Arc<Self>, wallet_id: WalletId) -> Result<(), EngineError> {
        let settings = self.coinjoin.settings();
        let synced = self.hub.tracker().caught_up();
        #[cfg(test)]
        let synced = synced || sweep_hooks(self).pass_runs;
        if !synced {
            self.set_mix_status(wallet_id, StatusCode::SyncInProgress);
            return Ok(());
        }
        if self.vault.mixing_signer(&wallet_id.0).is_err() {
            self.set_mix_status(wallet_id, StatusCode::WalletLocked);
            return Ok(());
        }
        let has_list = self.refresh_picker().await;
        #[cfg(test)]
        let has_list = has_list || sweep_hooks(self).pass_runs;
        {
            let mut picker = self
                .coinjoin
                .picker
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            picker.trim_used();
        }
        // One fence over the pass, from its coin read through the signing
        // and reservation of what it spends: denomination and collateral
        // funding spend funding-account (BIP44) coins. A funding
        // transaction releases it before its broadcast; a session's own
        // denominations are reserved outside it (`coins.rs`).
        let fence = self.coin_fence(wallet_id).await?;
        let Some(view) = self.pass_view(&fence).await? else {
            return Ok(());
        };
        let mut fence = Some(fence);
        let (active, last_success) = {
            let mixers = self.coinjoin.mixers();
            let m = mixers.get(&wallet_id);
            (
                m.map(|m| m.sessions.len()).unwrap_or(0),
                m.map(|m| m.last_success_height).unwrap_or(0),
            )
        };
        let max_sessions = if settings.multi_session {
            settings.max_sessions as usize
        } else {
            1
        };
        // WaitForAnotherBlock (client.cpp:885-892).
        if !settings.multi_session && last_success != 0 && view.height <= last_success {
            return Ok(());
        }
        if !has_list {
            self.set_mix_status(wallet_id, StatusCode::NoMasternodes);
            return Ok(());
        }
        let network = self.network.core_network();
        let allowed = self.feature_enabled(crate::ExperimentalFeature::CoinJoinConversions);
        let wanted = allowed
            && (!view.has_collateral_inputs(true)
                || !rebalance::opportunities(&view.rebalance_counts(), settings.denoms_goal, true)
                    .is_empty());
        let v24_active = wanted && self.v24_known_active().await;
        let conversions = allowed.then_some(v24_active);
        let PassPlan {
            needs,
            rebalances,
            step,
        } = view.pass_plan(network, &settings, conversions);
        match step {
            PassStep::Done => {
                self.set_mix_status(wallet_id, StatusCode::Idle);
                return Ok(());
            }
            PassStep::NotEnough => {
                // What a session holds, or isn't final yet, may be mixed further.
                let status = if active > 0 {
                    StatusCode::MixingInProgress
                } else if view.unconfirmed_denominated() > 0 {
                    StatusCode::UnconfirmedDenominated
                } else {
                    StatusCode::NotEnoughFunds
                };
                self.set_mix_status(wallet_id, status);
                return Ok(());
            }
            PassStep::Wait => return Ok(()),
            PassStep::Denominate(coins, plan) => {
                let txid = (self.commit_funding_tx(&mut fence, wallet_id, &coins, &plan)).await?;
                tracing::info!(%wallet_id, %txid, outputs = plan.outputs.len(), "CoinJoin denominations created");
                self.note_success_height(wallet_id, view.height);
                return Ok(());
            }
            PassStep::Collateral(coins, plan) => {
                let txid = (self.commit_funding_tx(&mut fence, wallet_id, &coins, &plan)).await?;
                tracing::info!(%wallet_id, %txid, "CoinJoin collateral inputs created");
                self.note_success_height(wallet_id, view.height);
                return Ok(());
            }
            PassStep::NoCoins | PassStep::Mix => {}
        }
        if active >= max_sessions {
            self.set_mix_status(wallet_id, StatusCode::MixingInProgress);
            return Ok(());
        }
        if !settings.multi_session && view.unconfirmed_denominated() > 0 {
            self.set_mix_status(wallet_id, StatusCode::UnconfirmedDenominated);
            return Ok(());
        }
        if needs <= 0 && rebalances.is_empty() {
            return Ok(());
        }
        let Some((collateral, collateral_input, collateral_addrs)) =
            self.collateral_tx(wallet_id, &view).await?
        else {
            return Ok(());
        };
        let busy = self.coinjoin.session_masternodes();
        // An existing queue for a conversion first, then 1:1 mixing, and a
        // new conversion queue only when neither found one: a lone
        // conversion queue may wait for participants that never come
        // (client.cpp:1186-1209).
        let mut chosen = rebalances.iter().find_map(|(r, inputs)| {
            self.join_existing_queue(r.denom, &busy)
                .map(|mn| (mn, r.denom, Some((r, inputs))))
        });
        if chosen.is_none() && needs > 0 {
            chosen = self
                .join_existing_queue_for(&view, needs as u64, &busy)
                .or_else(|| self.start_new_queue(&view, needs as u64, wallet_id, &busy))
                .map(|(mn, denom)| (mn, denom, None));
        }
        if chosen.is_none() {
            chosen = rebalances.iter().find_map(|(r, inputs)| {
                self.pick_new_masternode(wallet_id, &busy)
                    .map(|mn| (mn, r.denom, Some((r, inputs))))
            });
        }
        let Some((mn, denom, rebalance)) = chosen else {
            self.release_coinjoin_addresses(wallet_id, &collateral_addrs)
                .await;
            return Ok(());
        };
        let rebalance = rebalance.map(|(r, inputs)| RebalanceEntry {
            kind: r.kind,
            inputs: inputs.clone(),
        });
        if let Err(addrs) = self.spawn_session(
            wallet_id,
            mn,
            denom,
            collateral,
            collateral_input,
            collateral_addrs,
            rebalance,
        ) {
            self.release_coinjoin_addresses(wallet_id, &addrs).await;
        }
        Ok(())
    }

    /// V24 is active as far as the engine can tell: a version-3 provider
    /// transaction, valid only once V24 is active (Core
    /// `ProTxVersion::GetMax`, evo/specialtxman.cpp), was seen in the
    /// verified masternode list ([`NetworkSession::v24_active`]). Unknown
    /// reads as not active.
    async fn v24_known_active(&self) -> bool {
        if self.coinjoin.v24_seen.load(Ordering::Relaxed) {
            return true;
        }
        let active = self.v24_active().await.unwrap_or(false);
        if active {
            self.coinjoin.v24_seen.store(true, Ordering::Relaxed);
        }
        active
    }

    /// `JoinExistingQueue` for a conversion (client.cpp:1384-1471): the
    /// first untried queue at `denom` of a valid masternode no session of
    /// ours mixes with.
    fn join_existing_queue(&self, denom: u32, busy: &HashSet<[u8; 32]>) -> Option<PeerEntry> {
        loop {
            let dsq = self
                .coinjoin
                .queues
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .next_untried(denom, now_secs() as i64)?;
            let mut picker = self
                .coinjoin
                .picker
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let Some(mn) = picker
                .by_pro_tx_hash(&dsq.pro_tx_hash)
                .filter(|e| e.is_valid && e.service.is_some() && !busy.contains(&e.pro_tx_hash))
                .cloned()
            else {
                continue;
            };
            picker.mark_used(mn.pro_tx_hash);
            return Some(mn);
        }
    }

    /// `JoinExistingQueue` for 1:1 mixing (client.cpp:1384-1471): the first
    /// untried queue whose denomination we hold coins of.
    fn join_existing_queue_for(
        &self,
        view: &MixView,
        needs: u64,
        busy: &HashSet<[u8; 32]>,
    ) -> Option<(PeerEntry, u32)> {
        loop {
            let dsq = self
                .coinjoin
                .queues
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .next_untried(0, now_secs() as i64)?;
            let mn = {
                let picker = self
                    .coinjoin
                    .picker
                    .lock()
                    .unwrap_or_else(|p| p.into_inner());
                picker
                    .by_pro_tx_hash(&dsq.pro_tx_hash)
                    .filter(|e| e.is_valid && e.service.is_some() && !busy.contains(&e.pro_tx_hash))
                    .cloned()
            };
            let Some(mn) = mn else { continue };
            let Some(amount) = denomination_to_amount(dsq.denom) else {
                continue;
            };
            if select_by_denomination(&view.ready_to_mix(amount), amount, needs).is_empty() {
                continue;
            }
            self.coinjoin
                .picker
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .mark_used(mn.pro_tx_hash);
            return Some((mn, dsq.denom));
        }
    }

    /// `StartNewQueue` (client.cpp:1473-1555): a random unused masternode
    /// that did not queue too recently, a random denomination we hold.
    fn start_new_queue(
        &self,
        view: &MixView,
        needs: u64,
        wallet_id: WalletId,
        busy: &HashSet<[u8; 32]>,
    ) -> Option<(PeerEntry, u32)> {
        let Some(amounts) = view.amounts_to_mix(needs as i64) else {
            self.set_mix_status(wallet_id, StatusCode::NoCompatibleInputs);
            return None;
        };
        let mn = self.pick_new_masternode(wallet_id, busy)?;
        let denom = choose_session_denom(&amounts, &mut rand::thread_rng())?;
        Some((mn, denom))
    }

    /// `StartNewQueue`'s masternode (client.cpp:1490-1527, 1576-1612): up to
    /// ten random unused ones, skipping those that queued too recently and
    /// those a session of ours mixes with.
    fn pick_new_masternode(
        &self,
        wallet_id: WalletId,
        busy: &HashSet<[u8; 32]>,
    ) -> Option<PeerEntry> {
        let mut picker = self
            .coinjoin
            .picker
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let enabled = picker.enabled_count();
        for _ in 0..10 {
            let Some(mn) = picker.random_unused_masternode().cloned() else {
                drop(picker);
                self.set_mix_status(wallet_id, StatusCode::NoRandomMasternode);
                return None;
            };
            picker.mark_used(mn.pro_tx_hash);
            if busy.contains(&mn.pro_tx_hash)
                || self
                    .coinjoin
                    .queues
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .threshold_exceeded(&mn.pro_tx_hash, enabled)
            {
                continue;
            }
            return Some(mn);
        }
        drop(picker);
        self.set_mix_status(wallet_id, StatusCode::FailedToStartQueue);
        None
    }

    fn note_success_height(&self, wallet_id: WalletId, height: u32) {
        if let Some(m) = self.coinjoin.mixers().get_mut(&wallet_id) {
            m.last_success_height = height.max(1);
        }
    }

    /// Starts one session task. A conversion whose input another owner
    /// holds, or a wallet no longer mixing, starts none: the collateral
    /// addresses come back for the caller to release.
    #[expect(clippy::too_many_arguments, reason = "one session's parts")]
    fn spawn_session(
        self: &Arc<Self>,
        wallet_id: WalletId,
        mn: PeerEntry,
        denom: u32,
        collateral: Transaction,
        collateral_input: OutPoint,
        collateral_addrs: Vec<Address>,
        rebalance: Option<RebalanceEntry>,
    ) -> Result<(), Vec<Address>> {
        let settings = self.coinjoin.settings();
        let (stop, stop_rx) = watch::channel(false);
        let owner = SpendOwner::mixing_session();
        let mut claimed: Vec<OutPoint> = (rebalance.iter())
            .flat_map(|e| e.inputs.iter().map(|c| c.outpoint))
            .collect();
        claimed.push(collateral_input);
        if self
            .spends
            .reserve_unless_held(wallet_id, owner, &claimed)
            .is_err()
        {
            return Err(collateral_addrs);
        }
        let key = {
            let mut mixers = self.coinjoin.mixers();
            let Some(m) = mixers.get_mut(&wallet_id).filter(|m| m.mixing) else {
                self.spends.release_some(&wallet_id, owner, claimed);
                return Err(collateral_addrs);
            };
            let key = m.next_session;
            m.next_session += 1;
            m.sessions.insert(
                key,
                SessionSlot {
                    masternode: mn.clone(),
                    progress: SessionProgress {
                        state: PoolState::Queue,
                        session_id: 0,
                        denom,
                        entries: 0,
                        last_message: None,
                        status: StatusCode::TryingToConnect,
                    },
                    stop,
                },
            );
            m.collateral_inputs
                .insert(key, (owner, vec![collateral_input]));
            m.status = Some(StatusCode::TryingToConnect);
            key
        };
        let network = self.network.core_network();
        let params = match rebalance {
            Some(entry) => {
                SessionParams::rebalancing(network, mn, denom, collateral, settings.rounds, entry)
            }
            None => SessionParams::new(network, mn, denom, collateral, settings.rounds),
        };
        let adapter = EngineMixingWallet {
            session: Arc::downgrade(self),
            wallet_id,
            owner,
            reserved: Mutex::new(Vec::new()),
            collateral_handed_off: AtomicBool::new(false),
        };
        let weak = Arc::downgrade(self);
        self.rt.spawn(async move {
            let observe = |p: &SessionProgress| {
                if let Some(this) = weak.upgrade()
                    && let Some(m) = this.coinjoin.mixers().get_mut(&wallet_id)
                    && let Some(slot) = m.sessions.get_mut(&key)
                {
                    slot.progress = p.clone();
                }
            };
            let outcome = run_session(&adapter, params, observe, stop_rx).await;
            let Some(this) = weak.upgrade() else { return };
            if !adapter.collateral_handed_off.load(Ordering::Relaxed) {
                this.release_coinjoin_addresses(wallet_id, &collateral_addrs)
                    .await;
            }
            this.spends
                .release_some(&wallet_id, owner, [collateral_input]);
            let height = this
                .hub
                .wallet_state(&wallet_id)
                .map(|s| s.tip())
                .unwrap_or(0);
            {
                let mut mixers = this.coinjoin.mixers();
                if let Some(m) = mixers.get_mut(&wallet_id) {
                    let slot = m.sessions.remove(&key);
                    m.collateral_inputs.remove(&key);
                    match &outcome {
                        SessionOutcome::Success { inputs } => {
                            let now = now_secs();
                            for i in inputs {
                                m.held.insert((*i, owner), now);
                            }
                            m.last_success_height = height.max(1);
                            m.status = Some(StatusCode::Masternode(PoolMessage::Success));
                        }
                        // Stopped, timed out or cut off with our signatures
                        // out: held as a success's until the wallet sees
                        // the mixing transaction or the observation timeout.
                        SessionOutcome::SignedUnknown { inputs, failure } => {
                            tracing::info!(%wallet_id, %failure, "CoinJoin session ended after signing");
                            let now = now_secs();
                            for i in inputs {
                                m.held.insert((*i, owner), now);
                            }
                            m.status = Some(StatusCode::Masternode(PoolMessage::Session));
                        }
                        SessionOutcome::Failed(f) => {
                            tracing::info!(%wallet_id, failure = %f, "CoinJoin session ended");
                            m.status = Some(match f {
                                dw_coinjoin::client::SessionFailure::Rejected(msg)
                                | dw_coinjoin::client::SessionFailure::Completed(msg) => {
                                    StatusCode::Masternode(*msg)
                                }
                                dw_coinjoin::client::SessionFailure::NoInputs => {
                                    StatusCode::NoCompatibleInputs
                                }
                                dw_coinjoin::client::SessionFailure::Timeout(_) => {
                                    StatusCode::Masternode(PoolMessage::Session)
                                }
                                _ => slot.map(|s| s.progress.status).unwrap_or(StatusCode::Idle),
                            });
                        }
                    }
                }
            }
            if matches!(outcome, SessionOutcome::Success { .. }) {
                tracing::info!(%wallet_id, "CoinJoin session succeeded");
            }
            this.refresh_coinjoin_status(wallet_id).await;
        });
        Ok(())
    }

    /// [`Self::expire_held`] for every wallet with mixing state.
    pub(crate) fn expire_all_held(&self) {
        let wallets: Vec<WalletId> = self.coinjoin.mixers().keys().copied().collect();
        for wallet in wallets {
            self.expire_held(wallet);
        }
    }

    /// Releases held inputs older than the observation timeout and drops
    /// those the wallet saw spent.
    fn expire_held(&self, wallet_id: WalletId) {
        let now = now_secs();
        let reserved = self.spends.snapshot(&wallet_id);
        let expired: Vec<(OutPoint, SpendOwner)> = {
            let mut mixers = self.coinjoin.mixers();
            let Some(m) = mixers.get_mut(&wallet_id) else {
                return;
            };
            // Gone from the reserved set: the wallet saw them spent.
            m.held.retain(|(o, _), _| reserved.contains(o));
            let expired: Vec<(OutPoint, SpendOwner)> = m
                .held
                .iter()
                .filter(|(_, at)| now.saturating_sub(**at) >= PENDING_OBSERVATION_SECS)
                .map(|(held, _)| *held)
                .collect();
            for held in &expired {
                m.held.remove(held);
            }
            expired
        };
        for (o, owner) in expired {
            self.spends.release_some(&wallet_id, owner, [o]);
        }
    }

    // ---- recovery and moving mixed coins ---------------------------------

    /// The recovery scan's raise: wallet `wallet_id`'s lookahead to
    /// [`RECOVERY_LOOKAHEAD`], re-placing the coins the load left outside
    /// their account (the rescan with the larger gap would credit them
    /// again), then the hub reads the wallet, even on an error: a partial
    /// raise may already have moved coins. The scan stores the lookahead
    /// before it, with the replay it owes: when the raise fails, both stay,
    /// and the next open replays with the wider range.
    pub(crate) async fn raise_for_recovery(
        &self,
        manager: &crate::session::Manager,
        wallet_id: WalletId,
    ) -> Result<(), EngineError> {
        let raised = (self.raise_lookahead(manager, wallet_id, RECOVERY_LOOKAHEAD)).await;
        self.refresh_wallet_state(manager, wallet_id).await;
        if let Err(e) = &raised {
            tracing::warn!(%wallet_id, error = %e, "the recovery scan could not raise the lookahead");
        }
        raised
    }

    /// IOS-057 recovery scan: raises the CoinJoin account's and the BIP44
    /// chains' lookahead to 1000 and rescans from the wallet's birth.
    pub async fn coinjoin_recovery_scan(
        self: &Arc<Self>,
        wallet_id: WalletId,
    ) -> Result<RecoveryReport, EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let (known_before, birth, marked) = {
                let _op = this.enter().await?;
                let manager = this.manager()?;
                if !manager.spv().is_started() {
                    return Err(CoinJoinFailure::SpvNotRunning.into());
                }
                // Loaded, its birth read and its replay stored under the
                // lifecycle lock: nothing is stored for a wallet not open.
                let _lifecycle = this.wallet_lifecycle.hold().await;
                // A rescan that finished with nobody reading its progress
                // is no rescan running.
                if this.rescan_running() {
                    return Err(EngineError::InvalidArgument(
                        "another rescan is running".into(),
                    ));
                }
                let birth = {
                    use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;
                    let wm = manager.wallet_manager_arc();
                    let wm = wm.read().await;
                    (wm.get_wallet_info(&wallet_id.0)).map(|info| info.core_wallet.birth_height())
                };
                let birth = birth.ok_or_else(|| EngineError::WalletNotFound(wallet_id.to_string()))?;
                // The replay from the birth and the larger lookahead are
                // stored in one durable write, before the range is raised in
                // memory: a quit after it replays with that lookahead at the
                // next open, one before it leaves nothing owed.
                let marked = this.wide_scan(wallet_id).await?;
                let owed = (this.replay_owed(&manager, wallet_id, Some(birth.saturating_sub(1))))
                    .await?;
                (this.mark_pending_with_lookahead(wallet_id, owed, RECOVERY_LOOKAHEAD)).await?;
                #[cfg(test)]
                if crate::keys::take_test_failure(&QUIT_AFTER_RECOVERY_WRITE_IN, this.data_dir()) {
                    return Err(EngineError::Internal("test: quit after the write".into()));
                }
                this.raise_for_recovery(&manager, wallet_id).await?;
                (this.hub.history.snapshot(&wallet_id).len(), birth, marked)
            };
            // A cancel from here on is of this rescan, or of one after it.
            let cancels = || (this.hub.rescan_cancels).load(std::sync::atomic::Ordering::SeqCst);
            let cancels_before = cancels();
            this.rescan(crate::sync::RescanFrom::Height(birth)).await?;
            // The rescan's replay record holds the obligation now; done again
            // only with every range applied and the pools wide.
            if marked == Some(crate::keys::WideScan::Done) {
                let manager = this.manager()?;
                let (_, ranges) = this.apply_stored_ranges(&manager, wallet_id, true).await;
                let widened = this.ensure_coinjoin_scan_gap(&manager, wallet_id).await;
                if ranges.is_ok() && widened.is_ok() {
                    this.set_wide_scan(wallet_id, marked).await;
                }
            }
            // Waits until the wallet's replay has ended as sends see it: a
            // cancel still setting its hold reads as in progress. A
            // cancelled replay (sends held until a rescan from the birth),
            // a stopped SPV client and a closed session end it unfinished,
            // with nothing to report, as does a cancel that a rescan started
            // since has replaced.
            loop {
                tokio::time::sleep(Duration::from_secs(1)).await;
                if !this.rescan_running() {
                    match this.replay_wait(wallet_id, 0).await {
                        Ok(_) if cancels() != cancels_before => {
                            return Err(EngineError::RescanInterrupted);
                        }
                        Ok(_) => break,
                        Err(EngineError::RescanInProgress) => {}
                        Err(e) => return Err(e),
                    }
                }
                let running = this.manager().is_ok_and(|m| m.spv().is_started());
                if !running {
                    return Err(CoinJoinFailure::SpvNotRunning.into());
                }
            }
            let known_after = this.hub.history.snapshot(&wallet_id).len();
            let found = known_after.saturating_sub(known_before) as u32;
            this.recovery_report(wallet_id, found).await
        })
        .await
    }

    /// CoinJoin Recovery's report on wallet `wallet_id`, read from the mix
    /// view the CoinJoin status reads.
    pub(crate) async fn recovery_report(
        &self,
        wallet_id: WalletId,
        new_transactions: u32,
    ) -> Result<RecoveryReport, EngineError> {
        let view = self.read_mix_view(wallet_id).await?;
        let coinjoin_balance = (view.coins.iter())
            .filter(|c| c.coin.coinjoin_account)
            .map(MixViewCoin::value)
            .sum();
        Ok(RecoveryReport {
            coinjoin_addresses_scanned: RECOVERY_LOOKAHEAD * 2,
            bip44_addresses_scanned: RECOVERY_LOOKAHEAD * 2,
            coinjoin_balance,
            fully_mixed: view.balances.fully_mixed,
            new_transactions,
        })
    }

    /// The CoinJoin account's coins a sweep to `target` takes, in its
    /// chunks: free (an input of a sweep chunk that may be on the network,
    /// [`SweepOut`], reads reserved), confirmed, spendable at the tip, on a
    /// CoinJoin path, above the threshold. Confirmed only, for a move and a
    /// consolidation alike: a chunk of up to 500 inputs with unconfirmed
    /// parents can exceed Core's ancestor limits (`-limitancestorcount` 25,
    /// `-limitancestorsize` 101 kvB, policy.h), and the wallet cannot count
    /// them: a mixing transaction's other inputs are foreign, their parents
    /// unknown to SPV. An InstantSend lock does not help (the parents stay
    /// in the mempool), and an unconfirmed input that never locks would
    /// hold every coin swept with it (iOS #1221). The rest wait for a
    /// confirmation (`unconfirmed`). With `prune`
    /// (a sweep, under the replay guard), the records that resolved are
    /// dropped first; a plan only reads.
    async fn sweep_coins(
        &self,
        wallet_id: WalletId,
        fence: &CoinFence,
        target: SweepTarget,
        prune: bool,
    ) -> Result<SweepCoins, EngineError> {
        // A stopped wallet's loop no longer expires its sessions' held
        // inputs: a session whose outcome stayed unknown frees them here.
        self.expire_held(wallet_id);
        let view = self.mix_view(fence).await?;
        if prune {
            self.prune_sweep_outs(wallet_id).await?;
        }
        let network = self.network.core_network();
        let account: Vec<&MixViewCoin> = view
            .coins
            .iter()
            .filter(|c| c.coin.coinjoin_account)
            .collect();
        let takes = |c: &MixViewCoin| {
            // What the lock after a consolidation leaves out stays as it is.
            c.for_sweep(network, target == SweepTarget::ReturnToCore)
                && !(target == SweepTarget::CoinJoin && c.coin.costs_a_lock())
        };
        let unconfirmed = (account.iter())
            .filter(|c| takes(c) && !c.coin.utxo.is_confirmed && c.value() > SWEEP_MIN_COIN)
            .count() as u32;
        let coins: Vec<MixViewCoin> = account
            .iter()
            .filter(|c| {
                takes(c) && c.coin.utxo.is_confirmed && c.coin.utxo.is_spendable(view.height)
            })
            .map(|c| (*c).clone())
            .collect();
        let values: Vec<u64> = coins.iter().map(MixViewCoin::value).collect();
        let max_inputs = sweep_max_inputs(self);
        let chunks = match target {
            SweepTarget::Bip44 | SweepTarget::ReturnToCore => {
                dw_coinjoin::recovery::plan_sweep_chunked(&values, FEE_PER_KB, max_inputs)
            }
            SweepTarget::CoinJoin => {
                dw_coinjoin::recovery::plan_consolidation(&values, FEE_PER_KB, max_inputs)
            }
        };
        // A consolidation pays for itself only when the drain needs it: more
        // coins than one shield lock takes, and fewer coins after it (m4).
        let taken: usize = chunks.iter().map(|c| c.coins.len()).sum();
        // Nor does one whose coins could not pay for their move in the end.
        let pointless = target == SweepTarget::CoinJoin
            && (taken <= shield_lock_inputs(self)
                || chunks.len() >= taken
                || !crate::platform::core_max::mixed_move_pays(self, &values));
        let chunks = if pointless { Vec::new() } else { chunks };
        let swept: usize = chunks.iter().map(|c| c.coins.len()).sum();
        Ok(SweepCoins {
            coins_after: (account.len() - swept + chunks.len()) as u32,
            unconfirmed,
            coins,
            chunks,
        })
    }

    /// Drops `wallet_id`'s sweep rows whose resolution is final or that do
    /// not decode ([`sweep_out_states`]).
    async fn prune_sweep_outs(&self, wallet_id: WalletId) -> Result<(), EngineError> {
        let (_, gone) = self.sweep_out_states(wallet_id).await?;
        self.drop_sweep_outs(wallet_id, gone).await
    }

    pub(crate) async fn pending_sweep_chunk(
        &self,
        wallet: WalletId,
        txid: Txid,
    ) -> Result<Option<Transaction>, EngineError> {
        let (chunks, _) = self.sweep_out_states(wallet).await?;
        Ok(chunks
            .into_iter()
            .find(|(chunk, state)| chunk.txid() == txid && *state == SweepOutState::Pending)
            .map(|(chunk, _)| chunk.tx))
    }

    /// Activity's explicit recovery of an abandoned move. The sweep row and
    /// reservation stay until the wallet has evidence of the chunk or a rival.
    pub(crate) async fn restart_abandoned_sweep(
        &self,
        wallet: WalletId,
        txid: Txid,
    ) -> Result<(), EngineError> {
        let _claim = self.coinjoin.claim_resend(wallet)?;
        let gate = self.abandon_gate(wallet).write_owned().await;
        let chunk = self
            .pending_sweep_chunk(wallet, txid)
            .await?
            .ok_or_else(|| EngineError::TxNotFound(txid.to_string()))?;
        if !self.manager()?.spv().is_started() {
            return Err(EngineError::SpvNotRunning);
        }
        if self.hub.tracker().snapshot().connected_peers == 0 {
            return Err(EngineError::NoPeers);
        }
        let handle = self.wallet(&wallet).await?;
        self.clear_sweep_abandon(wallet, txid).await?;
        let _gate = tokio::sync::OwnedRwLockWriteGuard::downgrade(gate);
        match broadcast_sweep(self, &handle, &chunk).await {
            Ok(sent) => {
                self.hub.note_announced(sent);
                Ok(())
            }
            Err(e) => Err(crate::send::SendFailure::BroadcastUnknown {
                reason: e.to_string(),
            }
            .into()),
        }
    }

    /// [`sweep_out_states`] of `wallet_id`'s sweep rows.
    async fn sweep_out_states(
        &self,
        wallet_id: WalletId,
    ) -> Result<(Vec<(SweepOut, SweepOutState)>, Vec<String>), EngineError> {
        let scope = dw_appdb::local_scope(&wallet_id.to_string());
        let rows = self.appdb_op(move |db| SweepRows::read(db, &scope)).await?;
        Ok(self.sweep_view(wallet_id, rows).await)
    }

    /// [`sweep_out_states`] of `rows` against `wallet_id`'s history and the
    /// SPV header chain at every height its evidence names.
    pub(crate) async fn sweep_view(
        &self,
        wallet_id: WalletId,
        rows: SweepRows,
    ) -> (Vec<(SweepOut, SweepOutState)>, Vec<String>) {
        if rows.records.is_empty() && rows.beaten.is_empty() {
            return (Vec::new(), Vec::new());
        }
        let heights = (self.hub.history).read(&wallet_id, |txs| sweep_heights(&rows, txs));
        let chain = SweepChain {
            chainlock: self.hub.best_chainlock().map(|(h, _)| h),
            active: self.hub.header_hashes(heights).await,
        };
        (self.hub.history).read(&wallet_id, |txs| sweep_out_states(rows, txs, &chain))
    }

    /// Records the news of `wallet_id`'s event stream in its sweep rows,
    /// from the event handler. A winner is recorded with the block the
    /// event names (`TransactionsSwept::winner_block`), so a row that
    /// outlives a fork names the replaced block and is no evidence
    /// ([`sweep_out_state`]); a truncation deletes the rows above it
    /// ([`delete_beaten_above`]), which is cleanup only. The hub outlives
    /// the close, so the hook holds no app database (issue #190).
    pub(crate) fn attach_sweep_news(self: &Arc<Self>) {
        let Ok(live) = self.live() else {
            return;
        };
        let appdb = Arc::downgrade(&live.appdb);
        let hub = Arc::downgrade(&self.hub);
        self.hub.attach_sweep_news(Box::new(move |wallet_id, news| {
            // Closed: there is nothing to write and nothing to try again.
            let Some(appdb) = appdb.upgrade() else {
                return Some(false);
            };
            let scope = dw_appdb::local_scope(&wallet_id.to_string());
            let written = match news {
                SweepNews::Truncated { height } => delete_beaten_above(&appdb, &scope, height),
                SweepNews::Beaten { txids, winner, at } => {
                    write_beaten(&appdb, &scope, txids, winner, at)
                }
                SweepNews::Dropped { dead, released } => {
                    retire_dropped(&appdb, wallet_id, dead, released).map(|retired| {
                        if let Some(hub) = hub.upgrade() {
                            hub.forget_restore_holds(wallet_id, &retired);
                        }
                        !retired.is_empty()
                    })
                }
            };
            written
                .inspect_err(
                    |e| tracing::warn!(%wallet_id, error = %e, ?news, "sweep records not updated"),
                )
                .ok()
        }));
        let weak = Arc::downgrade(self);
        let rt = self.rt.clone();
        self.hub.attach_sweep_retry(Box::new(move |wallet_id| {
            let task = weak.clone();
            let check = rt.spawn(async move {
                let Some(session) = task.upgrade() else {
                    return;
                };
                match session.prune_sweep_outs(wallet_id).await {
                    Ok(()) => tracing::info!(%wallet_id, "sweep rows a failed truncation left checked again"),
                    Err(e) => {
                        tracing::warn!(%wallet_id, error = %e, "sweep rows a failed truncation left not checked");
                        session.hub.retry_sweep_rows(wallet_id);
                    }
                }
            });
            #[cfg(test)]
            if let Some(session) = weak.upgrade() {
                session.hub.sweep_checks.lock().unwrap_or_else(|p| p.into_inner()).push(check);
            }
            #[cfg(not(test))]
            drop(check);
        }));
    }

    /// Deletes the sweep records `keys` of `wallet_id`, durably.
    async fn drop_sweep_outs(
        &self,
        wallet_id: WalletId,
        gone: Vec<String>,
    ) -> Result<(), EngineError> {
        if gone.is_empty() {
            return Ok(());
        }
        let scope = dw_appdb::local_scope(&wallet_id.to_string());
        self.appdb_op(move |db| {
            let writes: Vec<(&str, Option<&str>)> =
                gone.iter().map(|k| (k.as_str(), None)).collect();
            db.set_settings_durable(&scope, &writes)
        })
        .await
    }

    /// Records (`keep`) or drops the sweep chunks `txs`, with their signed
    /// bytes, durably, in one write.
    async fn write_sweep_outs(
        &self,
        wallet_id: WalletId,
        txs: &[&Transaction],
        keep: bool,
        returning: bool,
    ) -> Result<(), EngineError> {
        if txs.is_empty() {
            return Ok(());
        }
        let scope = dw_appdb::local_scope(&wallet_id.to_string());
        let mut rows = Vec::new();
        for tx in txs {
            let o = SweepOut { tx: (*tx).clone() };
            rows.push((o.key(), keep.then(|| o.value())));
            if returning {
                rows.push((
                    format!("{RETURN_PREFIX}{}", o.txid()),
                    keep.then(|| "1".into()),
                ));
            }
        }
        self.appdb_op(move |db| {
            let writes: Vec<(&str, Option<&str>)> = rows
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_deref()))
                .collect();
            db.set_settings_durable(&scope, &writes)
        })
        .await
    }

    /// Whether `wallet_id` mixes or a session of it is open: a move of its
    /// CoinJoin coins (a sweep, the drain to Shielded, Repair's self-spend
    /// of a drain) refuses.
    pub(crate) fn mixing(&self, wallet_id: WalletId) -> bool {
        self.coinjoin.busy(&wallet_id)
    }

    /// Refuses a sweep's plan while `wallet_id` mixes: a session's coins
    /// may be in a masternode's hands, and the account the sweep reads is
    /// the one mixing writes. The sweep itself takes the wallet's claim
    /// ([`CoinJoinRuntime::claim_sweep`]).
    fn refuse_while_mixing(&self, wallet_id: WalletId) -> Result<(), EngineError> {
        if self.mixing(wallet_id) {
            return Err(CoinJoinFailure::MixingActive.into());
        }
        Ok(())
    }

    /// The plan of a sweep to `target`: its chunks, how much of it is
    /// fully mixed, and the id of its quote, which replaces the wallet's
    /// last one for `target`. Reads coins only.
    async fn sweep_plan(
        self: &Arc<Self>,
        wallet_id: WalletId,
        target: SweepTarget,
    ) -> Result<(SweepCoins, MixedAmounts, String), EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            this.refuse_while_mixing(wallet_id)?;
            if target == SweepTarget::ReturnToCore {
                this.refuse_while_restored()?;
            }
            let picked = {
                let fence = this.coin_fence(wallet_id).await?;
                this.sweep_coins(wallet_id, &fence, target, false).await?
            };
            if picked.chunks.is_empty() {
                return Err(CoinJoinFailure::NothingToMove.into());
            }
            let amounts = picked.amounts();
            let quote = this.coinjoin.issue_quote(wallet_id, target, &picked);
            Ok((picked, amounts, quote))
        })
        .await
    }

    /// What "Move mixed coins" would broadcast. Reads coins only. Refused
    /// while the wallet mixes (`coinjoin.mixing_active`).
    pub async fn mixed_coins_sweep_plan(
        self: &Arc<Self>,
        wallet_id: WalletId,
        destination: SweepDestination,
    ) -> Result<SweepPlan, EngineError> {
        if destination == SweepDestination::Shielded {
            return Err(EngineError::NotImplemented(
                "NetworkSession.mixed_coins_sweep_plan.shielded".into(),
            ));
        }
        self.sweep_to_core_plan(wallet_id, SweepTarget::Bip44).await
    }

    /// Quotes an explicit self-payment of confirmed inputs held after mixing.
    pub async fn return_from_mixing_plan(
        self: &Arc<Self>,
        wallet_id: WalletId,
    ) -> Result<SweepPlan, EngineError> {
        self.sweep_to_core_plan(wallet_id, SweepTarget::ReturnToCore)
            .await
    }

    async fn sweep_to_core_plan(
        self: &Arc<Self>,
        wallet_id: WalletId,
        target: SweepTarget,
    ) -> Result<SweepPlan, EngineError> {
        let (picked, amounts, quote_id) = self.sweep_plan(wallet_id, target).await?;
        Ok(SweepPlan {
            destination: SweepDestination::Wallet,
            total: picked.total(),
            chunks: picked.chunk_infos(),
            fully_mixed: amounts.fully_mixed,
            not_fully_mixed: amounts.not_fully_mixed,
            unconfirmed: picked.unconfirmed,
            quote_id,
        })
    }

    /// The consolidation round before a move to Shielded (iOS #1221): the
    /// CoinJoin account's confirmed coins in the fewest chunks of at most 500
    /// inputs, each to one fresh address of the same CoinJoin account.
    /// Reads coins only. Refused while the wallet mixes, and as pointless
    /// (`NothingToMove`) when the coins fit one shield lock or the chunks
    /// would not leave fewer coins.
    pub async fn mixed_coins_consolidation_plan(
        self: &Arc<Self>,
        wallet_id: WalletId,
    ) -> Result<ConsolidationPlan, EngineError> {
        let (picked, amounts, quote_id) = self.sweep_plan(wallet_id, SweepTarget::CoinJoin).await?;
        Ok(ConsolidationPlan {
            total: picked.total(),
            chunks: picked.chunk_infos(),
            fully_mixed: amounts.fully_mixed,
            not_fully_mixed: amounts.not_fully_mixed,
            coins_after: picked.coins_after,
            unconfirmed: picked.unconfirmed,
            quote_id,
        })
    }

    /// "Move mixed coins" (IOS-057): broadcasts the sweep chunks to fresh
    /// BIP44 receive addresses of the same wallet. `quote_id`: the plan the
    /// user confirmed ([`SweepPlan::quote_id`]); `grant_id`: a `Spend` grant
    /// of at least the total. Stops at the first failing chunk. Refused
    /// while the wallet mixes.
    pub async fn move_mixed_coins(
        self: &Arc<Self>,
        wallet_id: WalletId,
        destination: SweepDestination,
        quote_id: String,
        grant_id: String,
    ) -> Result<SweepResult, EngineError> {
        if destination == SweepDestination::Shielded {
            return Err(EngineError::NotImplemented(
                "NetworkSession.move_mixed_coins.shielded".into(),
            ));
        }
        self.sweep(wallet_id, SweepTarget::Bip44, quote_id, grant_id)
            .await
    }

    /// Sends the confirmed plan to new addresses of this same wallet.
    pub async fn return_from_mixing(
        self: &Arc<Self>,
        wallet_id: WalletId,
        quote_id: String,
        grant_id: String,
    ) -> Result<SweepResult, EngineError> {
        self.sweep(wallet_id, SweepTarget::ReturnToCore, quote_id, grant_id)
            .await
    }

    /// Runs the consolidation round of [`Self::mixed_coins_consolidation_plan`]:
    /// every chunk pays one fresh address of the wallet's own CoinJoin
    /// account, never BIP44. `quote_id`: the plan the user confirmed
    /// ([`ConsolidationPlan::quote_id`]); `grant_id`: a `Spend` grant of at
    /// least the plan's total. Stops at the first failing chunk, as a move
    /// does.
    pub async fn consolidate_mixed_coins(
        self: &Arc<Self>,
        wallet_id: WalletId,
        quote_id: String,
        grant_id: String,
    ) -> Result<SweepResult, EngineError> {
        self.sweep(wallet_id, SweepTarget::CoinJoin, quote_id, grant_id)
            .await
    }

    /// Sends `wallet_id`'s recorded sweep chunks again: the bytes signed for
    /// the move, never signed again ("Try again" on a chunk of unknown
    /// outcome; every SPV peers 0 -> >0 transition, so at startup and on
    /// each reconnect, [`Self::attach_sweep_resend`]). `txid`: that chunk
    /// alone; one the wallet no longer records resolved earlier and reads
    /// `Resolved`. Records that resolved are not sent and read `Resolved`,
    /// and are dropped once their resolution is final; any broadcast error
    /// keeps a record (`Unknown`), since an earlier send may have reached
    /// the network. A chunk marked abandoned is kept for evidence of the
    /// chunk or a rival, and is omitted from replay. An explicit retry of
    /// an abandoned pending chunk returns `AlreadyAbandoned`. Refused
    /// while a move of the wallet runs (`coinjoin.move_running`).
    pub async fn resend_mixed_coins(
        self: &Arc<Self>,
        wallet_id: WalletId,
        txid: Option<Txid>,
    ) -> Result<Vec<SweepResend>, EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            this.refuse_while_restored()?;
            let wallet = this.wallet(&wallet_id).await?;
            let _claim = this.coinjoin.claim_resend(wallet_id)?;
            let (records, gone) = this.sweep_out_states(wallet_id).await?;
            let mut out = Vec::new();
            for (o, state) in records {
                if txid.is_some_and(|t| t != o.txid()) {
                    continue;
                }
                let state = if state != SweepOutState::Pending {
                    SweepResendState::Resolved
                } else {
                    let _gate = this.abandon_gate(wallet_id).read_owned().await;
                    if this.abandon_marked(wallet_id, o.txid()).await {
                        // The record still accounts for its inputs until
                        // the chunk or a rival resolves them.
                        if txid.is_some() {
                            return Err(EngineError::TxActionRefused(crate::TxActionRefusal::AlreadyAbandoned));
                        }
                        continue;
                    }
                    match broadcast_sweep(&this, &wallet, &o.tx).await {
                        Ok(sent) => {
                            this.hub.note_announced(sent);
                            SweepResendState::Sent
                        }
                        Err(e) => {
                            tracing::info!(txid = %o.txid(), error = %e, "sweep chunk sent again: no verdict");
                            SweepResendState::Unknown
                        }
                    }
                };
                out.push(SweepResend {
                    txid: o.txid(),
                    state,
                });
            }
            if let Some(t) = txid
                && out.is_empty()
            {
                out.push(SweepResend {
                    txid: t,
                    state: SweepResendState::Resolved,
                });
            }
            // The chunks went out: a delete that fails now is checked again
            // on the wallet's next event, and every read re-derives it.
            let dropped = !gone.is_empty();
            match this.drop_sweep_outs(wallet_id, gone).await {
                Ok(()) if dropped => this.hub.pump.mark_balances(wallet_id),
                Ok(()) => {}
                Err(e) => {
                    tracing::warn!(%wallet_id, error = %e, "resolved sweep rows not deleted");
                    this.hub.retry_sweep_rows(wallet_id);
                }
            }
            Ok(out)
        })
        .await
    }

    /// Sends every wallet's recorded sweep chunks again on each SPV peers
    /// 0 -> >0 transition: at startup and on every reconnect.
    pub(crate) fn attach_sweep_resend(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        let rt = self.rt.clone();
        self.hub.attach_peers_up(Box::new(move || {
            let weak = weak.clone();
            rt.spawn(async move {
                let Some(session) = weak.upgrade() else {
                    return;
                };
                let Ok(manager) = session.manager() else {
                    return;
                };
                let replay = Arc::clone(&session);
                tokio::spawn(async move { replay.resume_rebroadcasts().await });
                for id in manager.list_wallet_ids_blocking() {
                    loop {
                        let finished = session.coinjoin.sweep_finished.notified();
                        tokio::pin!(finished);
                        finished.as_mut().enable();
                        match session.resend_mixed_coins(WalletId(id), None).await {
                            Err(EngineError::CoinJoin(CoinJoinFailure::MoveRunning)) => {
                                finished.await
                            }
                            Err(e) => {
                                tracing::debug!(error = %e, "sweep chunks not sent again");
                                break;
                            }
                            Ok(_) => break,
                        }
                    }
                }
            });
        }));
    }

    /// The sweep of [`Self::move_mixed_coins`] and
    /// [`Self::consolidate_mixed_coins`] to `target`.
    ///
    /// Every chunk is signed and its inputs reserved under the coin fence;
    /// the chunks are recorded with their bytes in `app.sqlite`
    /// ([`SweepOut`]) before the first is handed to the network, so a
    /// restart, which forgets the reservations, still keeps their inputs
    /// out of every spend (the coin snapshot reads the records) until each
    /// resolves, and can send them again. The broadcasts run in order and
    /// the first failure stops the sweep ([`settle_sweep_failure`]); the
    /// records of the chunks it never handed off are dropped.
    async fn sweep(
        self: &Arc<Self>,
        wallet_id: WalletId,
        target: SweepTarget,
        quote_id: String,
        grant_id: String,
    ) -> Result<SweepResult, EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            if !this.vault.has_wallet_secret(&wallet_id.0) {
                return Err(CoinJoinFailure::WatchOnly.into());
            }
            // Through the last broadcast: no mixing starts meanwhile, and
            // none runs now.
            let _claim = this.coinjoin.claim_sweep(wallet_id)?;
            if target == SweepTarget::ReturnToCore {
                this.refuse_while_restored()?;
            }
            // A sweep takes every mixed coin: none while the dispatch
            // journal, which holds signed locks' inputs, is not read
            // (review Opus closure C-1).
            if !this.leases.journal_ready() {
                return Err(EngineError::Storage(
                    "the dispatch journal is not read".into(),
                ));
            }
            // Held from the coin read through every chunk's signing and
            // reservation; released before the broadcasts (`coins.rs`).
            let fence = this.coin_fence(wallet_id).await?;
            let picked = (this
                .replay_guarded(wallet_id, this.sweep_coins(wallet_id, &fence, target, true)))
            .await?;
            #[cfg(test)]
            test_pause(sweep_hooks(&this).after_read).await;
            if picked.chunks.is_empty() {
                return Err(CoinJoinFailure::NothingToMove.into());
            }
            // Under the fence: exactly the confirmed plan's coins, at no
            // higher fee, or nothing is signed.
            (this.coinjoin).redeem_quote(wallet_id, target, &quote_id, &picked)?;
            let total = picked.total();
            let vault = this.vault.clone();
            let signer = tokio::task::spawn_blocking(move || {
                let token = vault.redeem_grant(
                    &grant_id,
                    dw_vault::GrantKind::Spend,
                    Some(&wallet_id.0),
                )?;
                if token.max_duffs().unwrap_or(0) < total {
                    return Err(VaultError::GrantInvalid);
                }
                vault.signer(&wallet_id.0, &token)
            })
            .await?
            .map_err(|e| match e {
                VaultError::NoVault | VaultError::Locked | VaultError::MixingOnly => {
                    EngineError::from(CoinJoinFailure::VaultLocked)
                }
                _ => CoinJoinFailure::GrantInvalid.into(),
            })?;
            let wallet = this.wallet(&wallet_id).await?;
            let mut result = SweepResult {
                txids: Vec::new(),
                moved: 0,
                received: 0,
                fee: 0,
                remaining: total,
                failure_code: None,
                unknown_txid: None,
            };
            // Every chunk is signed and reserved under the fence, then
            // broadcast in order; the first failure stops the sweep.
            let mut signed: Vec<(Transaction, u64)> = Vec::with_capacity(picked.chunks.len());
            // Each signed chunk's fee, by index.
            let mut fees: Vec<u64> = Vec::with_capacity(picked.chunks.len());
            // A consolidation's reserved CoinJoin address, per signed chunk.
            let mut addresses: Vec<Address> = Vec::new();
            let mut wallet_addresses = BTreeSet::new();
            // Return to Core receive addresses already picked in this sweep.
            let mut return_addresses: HashSet<Address> = HashSet::new();
            let mut sign_failure = None;
            let release_all = |signed: &[(Transaction, u64)]| {
                for (unsent, _) in signed {
                    this.spends
                        .release(&wallet_id, SpendOwner::Tx(unsent.txid()));
                }
            };
            for chunk in &picked.chunks {
                let dest = match target {
                    SweepTarget::Bip44 => {
                        let addr = this
                            .current_receiving_address(wallet_id, &wallet_addresses)
                            .await;
                        if let Ok(ref a) = addr {
                            wallet_addresses.insert(a.to_string());
                        }
                        addr
                    }
                    SweepTarget::ReturnToCore => {
                        let addr = this
                            .return_receive_address(wallet_id, &return_addresses)
                            .await;
                        if let Ok(ref a) = addr {
                            return_addresses.insert(a.clone());
                        }
                        addr
                    }
                    SweepTarget::CoinJoin => this
                        .reserve_coinjoin_addresses(wallet_id, 1, false)
                        .await
                        .and_then(|a| {
                            a.into_iter()
                                .next()
                                .ok_or_else(|| EngineError::Internal("no CoinJoin address".into()))
                        }),
                };
                let dest = match dest {
                    Ok(dest) => dest,
                    Err(e) => {
                        // Nothing was broadcast: give back every reservation.
                        release_all(&signed);
                        this.release_coinjoin_addresses(wallet_id, &addresses).await;
                        return Err(e);
                    }
                };
                let picked_coins: Vec<&MixViewCoin> =
                    chunk.coins.iter().map(|i| &picked.coins[*i]).collect();
                let mut tx = Transaction {
                    version: 2,
                    lock_time: 0,
                    input: picked_coins
                        .iter()
                        .map(|c| unsigned_input(c.coin.utxo.outpoint))
                        .collect(),
                    output: vec![TxOut {
                        value: chunk.amount,
                        script_pubkey: dest.script_pubkey(),
                    }],
                    special_transaction_payload: None,
                };
                let to_sign: Vec<(usize, ScriptBuf, DerivationPath)> = picked_coins
                    .iter()
                    .enumerate()
                    .filter_map(|(i, c)| {
                        c.path
                            .clone()
                            .map(|p| (i, c.coin.utxo.txout.script_pubkey.clone(), p))
                    })
                    .collect();
                if let Err(e) = sign_p2pkh_inputs(&signer, &mut tx, &to_sign, SIGHASH_ALL).await {
                    sign_failure = Some(e.code().to_string());
                    if target == SweepTarget::CoinJoin {
                        this.release_coinjoin_addresses(wallet_id, &[dest]).await;
                    }
                    break;
                }
                this.spends.reserve(
                    wallet_id,
                    SpendOwner::Tx(tx.txid()),
                    tx.input.iter().map(|i| i.previous_output),
                );
                signed.push((tx, chunk.amount + chunk.fee));
                fees.push(chunk.fee);
                if target == SweepTarget::CoinJoin {
                    addresses.push(dest);
                }
            }
            let txs: Vec<&Transaction> = signed.iter().map(|(tx, _)| tx).collect();
            let returning = target == SweepTarget::ReturnToCore;
            if let Err(e) = (this.write_sweep_outs(wallet_id, &txs, true, returning)).await {
                release_all(&signed);
                this.release_coinjoin_addresses(wallet_id, &addresses).await;
                return Err(e);
            }
            drop(fence);
            for (n, (tx, value)) in signed.iter().enumerate() {
                #[cfg(test)]
                if let Some((at, pause)) = sweep_hooks(&this).before_broadcast
                    && at == n
                {
                    test_pause(Some(pause)).await;
                }
                match broadcast_sweep(&this, &wallet, tx).await {
                    Ok(txid) => {
                        this.hub.note_announced(txid);
                        result.txids.push(txid.to_string());
                        result.moved += value;
                        result.fee += fees[n];
                        result.received += value - fees[n];
                        result.remaining -= value;
                    }
                    Err(e) => {
                        let settled = settle_sweep_failure(&this.spends, wallet_id, &signed, n, &e);
                        let unsent: Vec<&Transaction> =
                            signed[settled.unsent..].iter().map(|(tx, _)| tx).collect();
                        if let Err(e) = this
                            .write_sweep_outs(wallet_id, &unsent, false, returning)
                            .await
                        {
                            // Kept: the inputs stay held, and a resend sends
                            // the never-sent chunks then.
                            tracing::warn!(error = %e, "could not drop unsent sweep chunks");
                        }
                        if target == SweepTarget::CoinJoin {
                            let unused = addresses.get(settled.unsent..).unwrap_or_default();
                            this.release_coinjoin_addresses(wallet_id, unused).await;
                        }
                        result.failure_code = Some(settled.code);
                        result.unknown_txid = settled.unknown.map(|t| t.to_string());
                        break;
                    }
                }
            }
            if result.failure_code.is_none() {
                result.failure_code = sign_failure;
            }
            if let Ok(manager) = this.manager() {
                this.refresh_wallet_state(&manager, wallet_id).await;
            }
            this.hub.pump.mark_balances(wallet_id);
            this.hub.pump.mark_history(wallet_id, None);
            Ok(result)
        })
        .await
    }
}

/// What sending a recorded sweep chunk again came to
/// ([`NetworkSession::resend_mixed_coins`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SweepResendState {
    /// The network took it (peer echo, InstantSend lock or a block).
    Sent,
    /// No verdict, or refused this time: the record stays, its inputs held,
    /// and it is sent again on the next reconnect.
    Unknown,
    /// A block or an InstantSend lock shows it, or a block spent one of
    /// its inputs in another transaction (or the wallet records no such
    /// chunk any more): the record is dropped.
    Resolved,
}

/// One recorded sweep chunk sent again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SweepResend {
    pub txid: Txid,
    pub state: SweepResendState,
}

/// Where a sweep pays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum SweepTarget {
    /// A fresh BIP44 receive address per chunk ("Move mixed coins").
    Bip44,
    ReturnToCore,
    /// A fresh address of the same CoinJoin account per chunk (the
    /// consolidation before a move to Shielded).
    CoinJoin,
}

/// A sweep's coins and chunks ([`NetworkSession::sweep_coins`]).
#[derive(Clone)]
struct SweepCoins {
    coins: Vec<MixViewCoin>,
    chunks: Vec<dw_coinjoin::recovery::SweepChunk>,
    /// The CoinJoin account's coins once the chunks confirm: each chunk's
    /// output and every coin the sweep leaves.
    coins_after: u32,
    /// The CoinJoin account's coins that wait for a confirmation.
    unconfirmed: u32,
}

/// A plan as the user confirms it: its chunks' inputs, and their
/// fee as a ceiling. The sweep it confirms runs only on the same chunks at
/// no higher fee, compared under the coin fence; the coins may change in
/// between (a payment arrives, another spend takes one, a fee rule moves).
#[derive(Debug, Clone, PartialEq, Eq)]
struct SweepQuote {
    id: String,
    chunks: Vec<Vec<OutPoint>>,
    fee: u64,
}

impl SweepQuote {
    fn of(picked: &SweepCoins) -> Self {
        SweepQuote {
            id: hex::encode(rand::random::<[u8; 16]>()),
            chunks: picked.chunk_inputs(),
            fee: picked.fee(),
        }
    }

    /// Whether `picked`, read for the sweep, is the quoted plan: the same
    /// chunks of the same inputs, at no higher fee.
    fn covers(&self, picked: &SweepCoins) -> bool {
        picked.chunk_inputs() == self.chunks && picked.fee() <= self.fee
    }
}

/// What a sweep moves, by how mixed it is.
struct MixedAmounts {
    fully_mixed: u64,
    not_fully_mixed: u64,
}

impl SweepCoins {
    fn total(&self) -> u64 {
        self.chunks.iter().map(|c| c.amount + c.fee).sum()
    }

    fn fee(&self) -> u64 {
        self.chunks.iter().map(|c| c.fee).sum()
    }

    /// Each chunk's inputs, in order.
    fn chunk_inputs(&self) -> Vec<Vec<OutPoint>> {
        (self.chunks.iter())
            .map(|c| {
                (c.coins.iter())
                    .map(|&i| self.coins[i].coin.utxo.outpoint)
                    .collect()
            })
            .collect()
    }

    fn chunk_infos(&self) -> Vec<SweepChunkInfo> {
        self.chunks
            .iter()
            .map(|c| SweepChunkInfo {
                inputs: c.coins.len() as u32,
                amount: c.amount,
                fee: c.fee,
            })
            .collect()
    }

    fn amounts(&self) -> MixedAmounts {
        let mut out = MixedAmounts {
            fully_mixed: 0,
            not_fully_mixed: 0,
        };
        for coin in self
            .chunks
            .iter()
            .flat_map(|c| &c.coins)
            .map(|i| &self.coins[*i])
        {
            if coin.fully_mixed {
                out.fully_mixed += coin.value();
            } else {
                out.not_fully_mixed += coin.value();
            }
        }
        out
    }
}

/// The key prefix, in a wallet's local scope of `app.sqlite`, of its sweep
/// chunks that may be on the network ([`SweepOut`]).
pub(crate) const SWEEP_OUT_PREFIX: &str = "coinjoin.sweep_out.";

/// The key prefix, beside [`SWEEP_OUT_PREFIX`], of the chunks a
/// transaction the wallet may not record beat to an input
/// (`WalletEvent::TransactionsSwept`): the value is `is <winner txid>` for
/// an InstantSend-locked winner, or `<height> <block hash> <winner txid>`,
/// the hash the SPV header chain held at the winner's height when the
/// event came ([`BeatenAt`]).
pub(crate) const SWEEP_BEATEN_PREFIX: &str = "coinjoin.sweep_beaten.";

/// A sweep chunk that may be on the network, with its signed bytes:
/// recorded before its first broadcast, so a restart neither forgets its
/// inputs nor what to send again. Its inputs are in no spend (a sweep, a
/// send, mixing, a drain of the account) while it is pending
/// ([`sweep_out_state`]). Elapsed time resolves nothing: a signed
/// transaction stays valid until a conflict confirms, and v24 keeps one in
/// its mempool for 336 hours (`DEFAULT_MEMPOOL_EXPIRY_HOURS`,
/// mempool_options.h:29) and any peer may relay it later. The bytes are
/// sent again, never signed again ([`NetworkSession::resend_mixed_coins`]).
/// The record stays until its resolution is final, so a reorg that undoes
/// the resolution finds it pending again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SweepOut {
    pub(crate) tx: Transaction,
}

impl SweepOut {
    pub(crate) fn txid(&self) -> Txid {
        self.tx.txid()
    }

    pub(crate) fn inputs(&self) -> impl Iterator<Item = OutPoint> + '_ {
        self.tx.input.iter().map(|i| i.previous_output)
    }

    pub(crate) fn key(&self) -> String {
        format!("{SWEEP_OUT_PREFIX}{}", self.txid())
    }

    /// The transaction, consensus-encoded, in hex.
    pub(crate) fn value(&self) -> String {
        dashcore::consensus::encode::serialize_hex(&self.tx)
    }

    /// The record of a row; `None` unless its bytes are a transaction with
    /// inputs whose txid the key names.
    pub(crate) fn decode(key: &str, value: &str) -> Option<Self> {
        let txid: Txid = key.strip_prefix(SWEEP_OUT_PREFIX)?.parse().ok()?;
        let bytes = hex::decode(value).ok()?;
        let tx: Transaction = dashcore::consensus::deserialize(&bytes).ok()?;
        (tx.txid() == txid && !tx.input.is_empty()).then_some(Self { tx })
    }
}

/// What beat a chunk, as its [`SWEEP_BEATEN_PREFIX`] row says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BeatenAt {
    /// An InstantSend-locked winner: no reorg undoes it.
    Is,
    /// A winner in the block `hash` at `height`: evidence only while the
    /// active chain holds that block there.
    Mined { height: u32, hash: BlockHash },
}

impl BeatenAt {
    fn value(&self, winner: Txid) -> String {
        match self {
            Self::Is => format!("is {winner}"),
            Self::Mined { height, hash } => format!("{height} {hash} {winner}"),
        }
    }

    /// The row's value read back; `None` for one that does not parse.
    fn parse(value: &str) -> Option<Self> {
        let mut parts = value.split_whitespace();
        match parts.next()? {
            "is" => Some(Self::Is),
            h => Some(Self::Mined {
                height: h.parse().ok()?,
                hash: parts.next()?.parse().ok()?,
            }),
        }
    }
}

/// What the wallet's event stream tells the sweep records.
#[derive(Debug, Clone, Copy)]
pub(crate) enum SweepNews<'a> {
    /// `winner`, in the block `at` names or InstantSend-locked, beat
    /// `txids` to an input (`TransactionsSwept`).
    Beaten {
        txids: &'a [Txid],
        winner: Txid,
        at: BeatenAt,
    },
    /// A fork replaced the blocks above `height` (`ChainTruncated`).
    Truncated { height: u32 },
    /// key-wallet dropped `dead`, a peer's unsigned claims on a new
    /// transaction's outputs and what is built on them, and gave back
    /// `released` (`TransactionsSwept`, rust-dashcore#1523). Nothing beat
    /// them.
    Dropped {
        dead: &'a BTreeSet<Txid>,
        released: &'a [OutPoint],
    },
}

/// Gives each of `txids` that has a sweep record in `scope` a beaten row
/// saying `at`, durably. Whether any row was written.
pub(crate) fn write_beaten(
    db: &AppDb,
    scope: &str,
    txids: &[Txid],
    winner: Txid,
    at: BeatenAt,
) -> Result<bool, AppDbError> {
    let mut writes = Vec::new();
    for t in txids {
        if db
            .setting(scope, &format!("{SWEEP_OUT_PREFIX}{t}"))?
            .is_some()
        {
            writes.push((format!("{SWEEP_BEATEN_PREFIX}{t}"), at.value(winner)));
        }
    }
    if writes.is_empty() {
        return Ok(false);
    }
    let writes: Vec<(&str, Option<&str>)> = (writes.iter())
        .map(|(k, v)| (k.as_str(), Some(v.as_str())))
        .collect();
    db.set_settings_durable(scope, &writes)?;
    Ok(true)
}

/// Deletes the sweep record of each of `dead` whose every input is an
/// output of one of `dead` or in `released`, with its beaten row and its
/// restore hold (in the wallet scope), in one durable write: it can never
/// confirm, and key-wallet gave back what it spent. One with any other
/// input keeps holding them all, and is sent again until a rival of that
/// input settles it. The txids retired.
pub(crate) fn retire_dropped(
    db: &AppDb,
    wallet: WalletId,
    dead: &BTreeSet<Txid>,
    released: &[OutPoint],
) -> Result<Vec<Txid>, AppDbError> {
    let scope = dw_appdb::local_scope(&wallet.to_string());
    let mut retired = Vec::new();
    for t in dead {
        let key = format!("{SWEEP_OUT_PREFIX}{t}");
        let Some(o) = (db.setting(&scope, &key)?).and_then(|v| SweepOut::decode(&key, &v)) else {
            continue;
        };
        if o.inputs()
            .all(|i| dead.contains(&i.txid) || released.contains(&i))
        {
            retired.push(*t);
        }
    }
    if retired.is_empty() {
        return Ok(retired);
    }
    let sweep_keys: Vec<String> = (retired.iter())
        .flat_map(|t| [SWEEP_OUT_PREFIX, SWEEP_BEATEN_PREFIX].map(|p| format!("{p}{t}")))
        .collect();
    let hold_keys = crate::restore_gate::hold_keys(&retired);
    let wallet_scope = wallet.to_string();
    let writes: Vec<(&str, &str, Option<&str>)> = (sweep_keys.iter())
        .map(|k| (scope.as_str(), k.as_str(), None))
        .chain((hold_keys.iter()).map(|k| (wallet_scope.as_str(), k.as_str(), None)))
        .collect();
    db.set_scoped_settings_durable(&writes)?;
    Ok(retired)
}

/// Deletes the beaten rows of `scope` whose winner's block a fork above
/// `height` replaced, and those that do not parse, durably. Whether any
/// was deleted. One a failed delete leaves is no evidence: its block hash
/// no longer matches the chain ([`sweep_out_state`]).
pub(crate) fn delete_beaten_above(
    db: &AppDb,
    scope: &str,
    height: u32,
) -> Result<bool, AppDbError> {
    let gone: Vec<String> = (db.settings_with_prefix(scope, SWEEP_BEATEN_PREFIX)?)
        .into_iter()
        .filter(|(_, v)| match BeatenAt::parse(v) {
            Some(BeatenAt::Mined { height: h, .. }) => h > height,
            Some(BeatenAt::Is) => false,
            None => true,
        })
        .map(|(k, _)| k)
        .collect();
    if gone.is_empty() {
        return Ok(false);
    }
    let writes: Vec<(&str, Option<&str>)> = gone.iter().map(|k| (k.as_str(), None)).collect();
    db.set_settings_durable(scope, &writes)?;
    Ok(true)
}

/// A wallet's sweep rows in `app.sqlite`: its records ([`SweepOut`]) and
/// what beat them ([`SWEEP_BEATEN_PREFIX`]).
#[derive(Debug, Clone, Default)]
pub(crate) struct SweepRows {
    pub(crate) records: Vec<(String, String)>,
    pub(crate) beaten: Vec<(String, String)>,
}

impl SweepRows {
    pub(crate) fn read(db: &AppDb, scope: &str) -> Result<Self, AppDbError> {
        Ok(Self {
            records: db.settings_with_prefix(scope, SWEEP_OUT_PREFIX)?,
            beaten: db.settings_with_prefix(scope, SWEEP_BEATEN_PREFIX)?,
        })
    }
}

/// Where a recorded sweep chunk stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SweepOutState {
    /// Neither seen nor beaten: its inputs stay held. The wallet's own
    /// mempool record of it is no evidence: dash-spv hands a broadcast to
    /// the wallet before any peer has it (BL-76).
    Pending,
    /// A block that is not final holds it, or holds a transaction that beat
    /// it to an input. It holds nothing, and the record stays: a reorg out
    /// of that block makes it pending again.
    Resolved,
    /// It, or a transaction that beat it to an input, is in a ChainLocked
    /// block or InstantSend-locked: no reorg undoes that, and the record
    /// can go.
    Final,
}

/// What a sweep record's evidence is checked against: the best
/// ChainLock's height and the block hash the SPV header chain holds at
/// each height the evidence names (only headers the store has).
#[derive(Debug, Clone, Default)]
pub(crate) struct SweepChain {
    pub(crate) chainlock: Option<u32>,
    pub(crate) active: HashMap<u32, BlockHash>,
}

impl SweepChain {
    /// Whether the active chain holds block `hash` at `height`.
    fn holds(&self, height: u32, hash: &BlockHash) -> bool {
        self.active.get(&height) == Some(hash)
    }

    /// Whether the active chain holds another block than `hash` at
    /// `height`: a fork replaced it.
    fn replaced(&self, height: u32, hash: &BlockHash) -> bool {
        self.active.get(&height).is_some_and(|h| h != hash)
    }

    fn chainlocked(&self, height: u32) -> bool {
        self.chainlock.is_some_and(|cl| height <= cl)
    }
}

/// Whether `e`'s block is on the active chain. A record of a block a fork
/// replaced comes back from wallet.sqlite after a restart (the pinned
/// persister does not mirror a truncation): no evidence.
fn on_chain(e: &TxEntry, chain: &SweepChain) -> bool {
    (e.context.block_info()).is_some_and(|b| chain.holds(b.height(), &b.block_hash()))
}

/// Whether `e` can no longer leave the chain: InstantSend-locked, or in a
/// ChainLocked block of the active chain (promoted, or at or below the
/// best ChainLock). key-wallet promotes by height, so a stale record can
/// read ChainLocked: its block is checked as any other.
fn is_final(e: &TxEntry, chain: &SweepChain) -> bool {
    e.instant_locked
        || matches!(e.context, TransactionContext::InstantSend(_))
        || (on_chain(e, chain)
            && (matches!(e.context, TransactionContext::InChainLockedBlock(_))
                || (e.context.block_info()).is_some_and(|b| chain.chainlocked(b.height()))))
}

/// [`SweepOutState`] of `o` against the wallet's history `txs`, `chain`,
/// and what beat it if the wallet may not record the winner
/// ([`SWEEP_BEATEN_PREFIX`]). Evidence in a block counts only while the
/// active chain holds that block.
pub(crate) fn sweep_out_state(
    o: &SweepOut,
    txs: &HashMap<Txid, TxEntry>,
    chain: &SweepChain,
    beaten: Option<BeatenAt>,
) -> SweepOutState {
    let mut resolved = false;
    for e in own_and_rivals(o, txs) {
        if is_final(e, chain) {
            return SweepOutState::Final;
        }
        resolved |= on_chain(e, chain);
    }
    match beaten {
        Some(BeatenAt::Is) => return SweepOutState::Final,
        Some(BeatenAt::Mined { height, hash }) if chain.holds(height, &hash) => {
            if chain.chainlocked(height) {
                return SweepOutState::Final;
            }
            resolved = true;
        }
        Some(BeatenAt::Mined { .. }) | None => {}
    }
    if resolved {
        SweepOutState::Resolved
    } else {
        SweepOutState::Pending
    }
}

/// `o`'s own entry in `txs` and every other transaction there spending one
/// of its inputs.
fn own_and_rivals<'a>(
    o: &'a SweepOut,
    txs: &'a HashMap<Txid, TxEntry>,
) -> impl Iterator<Item = &'a TxEntry> + 'a {
    let txid = o.txid();
    let inputs: HashSet<OutPoint> = o.inputs().collect();
    let rivals = txs.iter().filter_map(move |(t, e)| {
        (*t != txid
            && e.tx
                .input
                .iter()
                .any(|i| inputs.contains(&i.previous_output)))
        .then_some(e)
    });
    txs.get(&txid).into_iter().chain(rivals)
}

/// The heights whose block the evidence of `rows` names: each record's own
/// transaction and its rivals in `txs`, and the winners of its beaten rows.
pub(crate) fn sweep_heights(rows: &SweepRows, txs: &HashMap<Txid, TxEntry>) -> BTreeSet<u32> {
    let mut heights = BTreeSet::new();
    for o in (rows.records.iter()).filter_map(|(k, v)| SweepOut::decode(k, v)) {
        heights.extend(
            own_and_rivals(&o, txs).filter_map(|e| e.context.block_info().map(|b| b.height())),
        );
    }
    for (_, v) in &rows.beaten {
        if let Some(BeatenAt::Mined { height, .. }) = BeatenAt::parse(v) {
            heights.insert(height);
        }
    }
    heights
}

/// The state of each record in `rows` that decodes, and the keys to drop:
/// records that are final or do not decode (no inputs to hold, nothing to
/// send) with their beaten rows, and beaten rows of no record, that do not
/// parse, or whose block the active chain replaced.
pub(crate) fn sweep_out_states(
    rows: SweepRows,
    txs: &HashMap<Txid, TxEntry>,
    chain: &SweepChain,
) -> (Vec<(SweepOut, SweepOutState)>, Vec<String>) {
    let (mut states, mut gone) = (Vec::new(), Vec::new());
    let mut beaten: HashMap<Txid, (String, BeatenAt)> = HashMap::new();
    for (key, value) in rows.beaten {
        let txid: Option<Txid> =
            (key.strip_prefix(SWEEP_BEATEN_PREFIX)).and_then(|t| t.parse().ok());
        match (txid, BeatenAt::parse(&value)) {
            (Some(_), Some(BeatenAt::Mined { height, hash })) if chain.replaced(height, &hash) => {
                gone.push(key);
            }
            (Some(txid), Some(at)) => {
                beaten.insert(txid, (key, at));
            }
            _ => gone.push(key),
        }
    }
    for (key, value) in rows.records {
        let Some(o) = SweepOut::decode(&key, &value) else {
            gone.push(key);
            continue;
        };
        let row = beaten.remove(&o.txid());
        let state = sweep_out_state(&o, txs, chain, row.as_ref().map(|r| r.1));
        if state == SweepOutState::Final {
            gone.push(key);
            gone.extend(row.map(|r| r.0));
        }
        states.push((o, state));
    }
    gone.extend(beaten.into_values().map(|r| r.0));
    (states, gone)
}

/// Splits a wallet's sweep rows into the pending records, whose inputs stay
/// held, and the keys to drop ([`sweep_out_states`]).
#[cfg(test)]
pub(crate) fn split_sweep_outs(
    rows: SweepRows,
    txs: &HashMap<Txid, TxEntry>,
    chain: &SweepChain,
) -> (Vec<SweepOut>, Vec<String>) {
    let (states, gone) = sweep_out_states(rows, txs, chain);
    let pending = (states.into_iter())
        .filter(|(_, s)| *s == SweepOutState::Pending)
        .map(|(o, _)| o)
        .collect();
    (pending, gone)
}

/// The inputs the pending records hold.
pub(crate) fn held_inputs(pending: &[SweepOut]) -> HashSet<OutPoint> {
    pending.iter().flat_map(SweepOut::inputs).collect()
}

/// Tests: a session's stand-ins for a sweep's broadcast and its chunk
/// size ([`CoinJoinRuntime::sweep_hooks`]).
#[cfg(test)]
pub(crate) mod sweep_test_hooks {
    use std::sync::Arc;

    use dashcore::{Transaction, Txid};

    pub(crate) type Broadcast = Arc<
        dyn Fn(&Transaction) -> Result<Txid, Box<platform_wallet::PlatformWalletError>>
            + Send
            + Sync,
    >;

    #[derive(Clone, Default)]
    pub(crate) struct Hooks {
        pub(crate) broadcast: Option<Broadcast>,
        pub(crate) resend_contended: Option<Arc<crate::coins::TestPause>>,
        pub(crate) max_inputs: Option<usize>,
        /// The shield lock's input cap a consolidation must exceed.
        pub(crate) lock_inputs: Option<usize>,
        /// A sweep waits here once it read its coins, under the fence.
        pub(crate) after_read: Option<Arc<crate::coins::TestPause>>,
        /// A sweep waits here before broadcasting chunk `n`.
        pub(crate) before_broadcast: Option<(usize, Arc<crate::coins::TestPause>)>,
        /// A mixing pass runs as if the client had synced and knew masternodes.
        pub(crate) pass_runs: bool,
        /// The coins a mixing pass reads.
        pub(crate) pass_coins: Option<Vec<super::MixViewCoin>>,
        /// `start_mixing` waits here once it read the mix view.
        pub(crate) start_after_read: Option<Arc<crate::coins::TestPause>>,
        /// `begin_flow` waits here once admitted.
        pub(crate) flow_admitted: Option<Arc<crate::coins::TestPause>>,
    }
}

/// Tests: marks `pause` reached and waits for its release.
#[cfg(test)]
pub(crate) async fn test_pause(pause: Option<Arc<crate::coins::TestPause>>) {
    if let Some(p) = pause {
        p.mark_reached();
        p.release.notified().await;
    }
}

#[cfg(test)]
impl NetworkSession {
    /// Tests: the wallet's status was last asked for over a minute ago.
    pub(crate) fn unwatch_coinjoin_status(&self, wallet_id: WalletId) {
        (self.coinjoin.watched.lock())
            .unwrap_or_else(|p| p.into_inner())
            .remove(&wallet_id);
    }

    /// Tests: the cached status, read without asking for it.
    pub(crate) fn cached_coinjoin_status(&self, wallet_id: WalletId) -> Option<CoinJoinStatus> {
        (self.coinjoin.status.read())
            .unwrap_or_else(|p| p.into_inner())
            .get(&wallet_id)
            .cloned()
    }
}

#[cfg(test)]
pub(crate) fn sweep_hooks(session: &NetworkSession) -> sweep_test_hooks::Hooks {
    (session.coinjoin.sweep_hooks.lock())
        .unwrap_or_else(|p| p.into_inner())
        .clone()
}

/// The inputs one shield asset lock takes: a consolidation of fewer coins
/// buys the drain nothing.
fn shield_lock_inputs(_session: &NetworkSession) -> usize {
    #[cfg(test)]
    if let Some(max) = sweep_hooks(_session).lock_inputs {
        return max;
    }
    crate::platform::shielded_pool::MAX_LOCK_INPUTS
}

/// Inputs per sweep chunk.
fn sweep_max_inputs(_session: &NetworkSession) -> usize {
    #[cfg(test)]
    if let Some(max) = sweep_hooks(_session).max_inputs {
        return max;
    }
    dw_coinjoin::recovery::SWEEP_MAX_INPUTS
}

/// Hands a signed sweep chunk to the network.
async fn broadcast_sweep(
    session: &NetworkSession,
    wallet: &platform_wallet::PlatformWallet,
    tx: &Transaction,
) -> Result<Txid, Box<platform_wallet::PlatformWalletError>> {
    #[cfg(test)]
    if let Some(hook) = sweep_hooks(session).broadcast {
        return hook(tx);
    }
    let _sending = session.hand_over.again();
    let sent = session.handing(tx.txid(), wallet.core().broadcast_transaction(tx));
    sent.await.map_err(Box::new)
}

/// How a sweep that stopped at a chunk's broadcast ends.
struct SweepSettled {
    code: String,
    /// The chunk that may be on the network.
    unknown: Option<Txid>,
    /// The first chunk never handed to the network: it and every later
    /// one were released.
    unsent: usize,
}

/// "Move mixed coins" stopped at chunk `n` of `signed` with `e`: releases
/// the claims of the chunks never handed to the network and returns the
/// sweep's failure code. Only dash-spv's rejection before the network took
/// the bytes (`TransactionBroadcast`) leaves chunk `n` definitely unsent;
/// any other error (`TransactionBroadcastUnconfirmed` among them) may have
/// put it on the network, so its claim stays until the wallet sees its
/// coins spent (`coinjoin.broadcast_unknown`), as the funding transaction's
/// does, and its txid is returned for the host to check on (review E0-04
/// P2b F5); its record ([`SweepOut`]) holds the coins past that, until a
/// block or an InstantSend lock shows the chunk. The chunks after `n` were
/// never handed off.
fn settle_sweep_failure(
    spends: &crate::send::PendingSpends,
    wallet_id: WalletId,
    signed: &[(Transaction, u64)],
    n: usize,
    e: &platform_wallet::PlatformWalletError,
) -> SweepSettled {
    let (unsent, code, unknown) = match e {
        platform_wallet::PlatformWalletError::TransactionBroadcast(reason) => (
            n,
            if crate::send::reason_means_no_peers(reason) {
                "coinjoin.no_peers"
            } else {
                "coinjoin.broadcast_rejected"
            },
            None,
        ),
        _ => (
            n + 1,
            "coinjoin.broadcast_unknown",
            signed.get(n).map(|(tx, _)| tx.txid()),
        ),
    };
    let unsent = unsent.min(signed.len());
    for (tx, _) in &signed[unsent..] {
        spends.release(&wallet_id, SpendOwner::Tx(tx.txid()));
    }
    SweepSettled {
        code: code.to_owned(),
        unknown,
        unsent,
    }
}

/// The fully mixed amount reached the run's target, as the status reports
/// both (the renderer's "Fully mixed").
pub(crate) fn reached_target(status: &CoinJoinStatus) -> bool {
    let target = status.amount_and_rounds.amount;
    target > 0 && status.balances.fully_mixed >= target
}

// ---------------------------------------------------------------------------
// The mixing loop
// ---------------------------------------------------------------------------

/// Ticks once a second until stopped; runs the denominating step every
/// 5–15 ticks (client.cpp:2439-2455).
async fn mixing_loop(
    session: Weak<NetworkSession>,
    wallet_id: WalletId,
    mut stop: watch::Receiver<bool>,
) {
    use dw_coinjoin::denoms::{AUTO_TIMEOUT_MAX, AUTO_TIMEOUT_MIN};
    let mut failed = None;
    let mut next_run = AUTO_TIMEOUT_MIN;
    let mut tick = 0u64;
    loop {
        tokio::select! {
            _ = tokio::time::sleep(TICK) => {}
            _ = stop.wait_for(|s| *s) => return,
        }
        tick += 1;
        let Some(this) = session.upgrade() else {
            return;
        };
        let Ok(_op) = this.try_enter() else { return };
        if !this.coinjoin.settings().enabled {
            this.halt_mixing(wallet_id, StopReason::Disabled);
            this.refresh_coinjoin_status(wallet_id).await;
            return;
        }
        // A vault that locks stops mixing (QT-112, m3-engine.md §5), unless
        // auto-lock kept its key for mixing (`Vault::lock_for_mixing`).
        if matches!(
            this.vault.lock_state(),
            LockState::Locked | LockState::NoVault
        ) && !this.vault.mixing_continues()
        {
            this.halt_mixing(wallet_id, StopReason::VaultLocked);
            this.refresh_coinjoin_status(wallet_id).await;
            return;
        }
        if this
            .manager()
            .ok()
            .and_then(|m| m.get_wallet_blocking(&wallet_id.0))
            .is_none()
        {
            this.coinjoin_wallet_gone(wallet_id);
            return;
        }
        this.expire_held(wallet_id);
        this.coinjoin
            .queues
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .expire(now_secs() as i64);
        if tick >= next_run {
            let step = this.auto_denominate(wallet_id).await;
            // Tried again every few seconds: a reason that goes on is told once.
            let told = std::mem::replace(&mut failed, step.as_ref().err().map(|e| e.to_string()));
            if let Err(e) = step {
                if told != failed {
                    tracing::warn!(%wallet_id, error = %e, "CoinJoin step failed");
                }
                if matches!(e, EngineError::CoinJoin(CoinJoinFailure::VaultLocked)) {
                    this.halt_mixing(wallet_id, StopReason::VaultLocked);
                    this.refresh_coinjoin_status(wallet_id).await;
                    return;
                }
            }
            next_run = tick
                + AUTO_TIMEOUT_MIN
                + rand::random::<u64>() % (AUTO_TIMEOUT_MAX - AUTO_TIMEOUT_MIN + 1);
        }
    }
}

// ---------------------------------------------------------------------------
// The wallet side of a session
// ---------------------------------------------------------------------------

struct EngineMixingWallet {
    session: Weak<NetworkSession>,
    wallet_id: WalletId,
    /// The session's claim on the coins it locks (DEC-179).
    owner: SpendOwner,
    /// Addresses reserved for this session's outputs.
    reserved: Mutex<Vec<Address>>,
    collateral_handed_off: AtomicBool,
}

impl EngineMixingWallet {
    /// Whether any of `outpoints` was locked by the user, left the wallet,
    /// or is claimed by another owner, read under `fence`. This session's
    /// own reservation is not a claim against it.
    async fn withdrawn_under(
        &self,
        s: &Arc<NetworkSession>,
        fence: &CoinFence,
        outpoints: &[OutPoint],
    ) -> Result<bool, WalletError> {
        let view = (s.pass_view(fence).await)
            .map_err(|e| WalletError(e.to_string()))?
            .ok_or_else(|| WalletError("the wallet's coins are not readable".into()))?;
        // Another owner's claim (a payment, a move) is a spend in progress.
        Ok(s.spends
            .held_by_other(&self.wallet_id, self.owner, outpoints)
            || outpoints.iter().any(|o| {
                !(view.coins.iter()).any(|c| {
                    c.coin.utxo.outpoint == *o
                        && !c.coin.user_locked
                        && (!c.coin.reserved || c.coin.mixing_held)
                        && c.coin.utxo.is_spendable(view.height)
                })
            }))
    }

    fn session(&self) -> Result<Arc<NetworkSession>, WalletError> {
        self.session
            .upgrade()
            .ok_or_else(|| WalletError("session closed".into()))
    }
}

/// Tests (#377): a session's wallet side, as `spawn_session` hands it to
/// `run_session`, and what that task records when a session ends with our
/// signatures out.
#[cfg(test)]
impl NetworkSession {
    pub(crate) fn mixing_wallet_for_test(
        self: &Arc<Self>,
        wallet_id: WalletId,
    ) -> (impl MixingWallet + use<>, SpendOwner) {
        let owner = SpendOwner::mixing_session();
        let wallet = EngineMixingWallet {
            session: Arc::downgrade(self),
            wallet_id,
            owner,
            reserved: Mutex::new(Vec::new()),
            collateral_handed_off: AtomicBool::new(false),
        };
        (wallet, owner)
    }

    /// `spawn_session`'s `Success` and `SignedUnknown` arms: `inputs` held
    /// by `owner` since `at` (Unix seconds).
    pub(crate) fn hold_signed_for_test(
        &self,
        wallet_id: WalletId,
        owner: SpendOwner,
        inputs: &[OutPoint],
        at: u64,
    ) {
        let mut mixers = self.coinjoin.mixers();
        let m = mixers.entry(wallet_id).or_default();
        for i in inputs {
            m.held.insert((*i, owner), at);
        }
    }

    /// The mixing loop's tick: held inputs past the observation timeout,
    /// or seen spent, are released.
    pub(crate) fn expire_held_for_test(&self, wallet_id: WalletId) {
        self.expire_held(wallet_id);
    }
}

/// [`PENDING_OBSERVATION_SECS`], for tests.
#[cfg(test)]
pub(crate) const PENDING_OBSERVATION_FOR_TEST: u64 = PENDING_OBSERVATION_SECS;

impl MixingWallet for EngineMixingWallet {
    async fn ready_to_mix(&self, amount: u64) -> Result<Vec<MixCoin>, WalletError> {
        let s = self.session()?;
        // Read under a fence released at once: a session's denominations
        // are reserved outside it (`coins.rs`).
        let fence = (s.coin_fence(self.wallet_id).await).map_err(|e| WalletError(e.to_string()))?;
        let view = (s.pass_view(&fence).await).map_err(|e| WalletError(e.to_string()))?;
        Ok(view.map(|v| v.ready_to_mix(amount)).unwrap_or_default())
    }

    async fn unspent_outpoints(&self) -> Result<HashSet<OutPoint>, WalletError> {
        let s = self.session()?;
        let fence = (s.coin_fence(self.wallet_id).await).map_err(|e| WalletError(e.to_string()))?;
        let view = (s.pass_view(&fence).await)
            .map_err(|e| WalletError(e.to_string()))?
            .ok_or_else(|| WalletError("the wallet's coins are not readable".into()))?;
        Ok(view.coins.iter().map(|c| c.coin.utxo.outpoint).collect())
    }

    async fn any_withdrawn(&self, outpoints: &[OutPoint]) -> Result<bool, WalletError> {
        let s = self.session()?;
        let fence = (s.coin_fence(self.wallet_id).await).map_err(|e| WalletError(e.to_string()))?;
        self.withdrawn_under(&s, &fence, outpoints).await
    }

    async fn reserve_scripts(&self, count: usize) -> Result<Vec<ScriptBuf>, WalletError> {
        let s = self.session()?;
        let addrs = s
            .reserve_coinjoin_addresses(self.wallet_id, count, false)
            .await
            .map_err(|e| WalletError(e.to_string()))?;
        let scripts = addrs.iter().map(Address::script_pubkey).collect();
        self.reserved
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .extend(addrs);
        Ok(scripts)
    }

    async fn release_scripts(&self, scripts: &[ScriptBuf]) {
        let Ok(s) = self.session() else { return };
        let addrs: Vec<Address> = {
            let mut reserved = self.reserved.lock().unwrap_or_else(|p| p.into_inner());
            let (release, keep): (Vec<Address>, Vec<Address>) = reserved
                .drain(..)
                .partition(|a| scripts.contains(&a.script_pubkey()));
            *reserved = keep;
            release
        };
        s.release_coinjoin_addresses(self.wallet_id, &addrs).await;
    }

    async fn keep_scripts(&self, scripts: &[ScriptBuf]) {
        // They stay reserved until the mixing transaction pays them.
        self.reserved
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .retain(|a| !scripts.contains(&a.script_pubkey()));
    }

    fn lock_coins(&self, outpoints: &[OutPoint]) {
        if let Ok(s) = self.session() {
            s.spends
                .reserve(self.wallet_id, self.owner, outpoints.iter().copied());
        }
    }

    fn unlock_coins(&self, outpoints: &[OutPoint]) {
        if let Ok(s) = self.session() {
            s.spends
                .release_some(&self.wallet_id, self.owner, outpoints.iter().copied());
        }
    }

    fn hold_until_spent(&self, _outpoints: &[OutPoint]) {
        // The in-memory claim and the durable handoff record already hold them.
    }

    async fn handoff_collateral(&self, collateral: &Transaction) -> Result<(), WalletError> {
        let s = self.session()?;
        let [input] = collateral.input.as_slice() else {
            return Err(WalletError("invalid collateral input count".into()));
        };
        let o = input.previous_output;
        let fence = s
            .coin_fence(self.wallet_id)
            .await
            .map_err(|e| WalletError(e.to_string()))?;
        let view = s
            .pass_view(&fence)
            .await
            .map_err(|e| WalletError(e.to_string()))?
            .ok_or_else(|| WalletError("the wallet's coins are not readable".into()))?;
        let available = view.coins.iter().any(|c| {
            c.coin.utxo.outpoint == o
                && c.collateral()
                && c.final_enough()
                && c.coin.utxo.is_spendable(view.height)
                && !c.coin.user_locked
                && match &c.coin.coinjoin_handoff {
                    Some(CoinJoinHandoff::Collateral(prior)) => prior.as_ref() == collateral,
                    Some(CoinJoinHandoff::FinalInputs | CoinJoinHandoff::Legacy) => false,
                    None => c.coin.mixing_held,
                }
        });
        if !available || s.spends.held_by_other(&self.wallet_id, self.owner, &[o]) {
            return Err(WalletError("the collateral input is unavailable".into()));
        }
        s.record_coinjoin_handoff(
            self.wallet_id,
            vec![o],
            Some(collateral),
            vec![coinjoin_template(collateral)],
        )
        .await
        .map_err(|e| WalletError(e.to_string()))?;
        self.collateral_handed_off.store(true, Ordering::Relaxed);
        drop(fence);
        Ok(())
    }

    async fn sign_inputs(
        &self,
        tx: &Transaction,
        inputs: &[(usize, ScriptBuf)],
    ) -> Result<Vec<TxIn>, WalletError> {
        let s = self.session()?;
        // An input of an asset lock a funding call signed, its step
        // unresolved, is not signed (review P2b r7 O-2): read under the
        // coin fence, which a funding call keeps until its lock is
        // recorded, and kept through the signing.
        let fence = s
            .coin_fence(self.wallet_id)
            .await
            .map_err(|e| WalletError(e.to_string()))?;
        if !s.leases.journal_ready() {
            return Err(WalletError("the dispatch journal is not read".into()));
        }
        // A coin the user locked, or another owner claimed, since the
        // session's last check is not signed: checked under this fence,
        // which a "Lock unspent" waiting on it cannot pass.
        let ours: Vec<OutPoint> = (inputs.iter())
            .map(|(i, _)| tx.input[*i].previous_output)
            .collect();
        let held = s.leases.unresolved_lock_inputs(self.wallet_id);
        if let Some(o) = ours.iter().find(|o| held.contains(o)) {
            return Err(WalletError(format!(
                "input {o} is held: an asset lock spends it, unresolved (Resolve stuck funding)"
            )));
        }
        if self.withdrawn_under(&s, &fence, &ours).await? {
            return Err(WalletError(
                "an input was locked, left the wallet or is claimed by another payment".into(),
            ));
        }
        let signer = s
            .vault
            .mixing_signer(&self.wallet_id.0)
            .map_err(|e| WalletError(e.to_string()))?;
        let wallet = s
            .wallet(&self.wallet_id)
            .await
            .map_err(|e| WalletError(e.to_string()))?;
        let network = s.network.core_network();
        let to_sign: Vec<(usize, ScriptBuf, DerivationPath)> = {
            let state = crate::wallet_read::info_of(&wallet)
                .await
                .map_err(|e| WalletError(e.to_string()))?;
            inputs
                .iter()
                .map(|(i, script)| {
                    let addr = Address::from_script(script, network)
                        .map_err(|e| WalletError(e.to_string()))?;
                    let path = path_of(&state.core_wallet, &addr)
                        .ok_or_else(|| WalletError(format!("no key for {addr}")))?;
                    Ok((*i, script.clone(), path))
                })
                .collect::<Result<_, WalletError>>()?
        };
        let mut signed = tx.clone();
        sign_p2pkh_inputs(
            &signer,
            &mut signed,
            &to_sign,
            dw_coinjoin::client::MIXING_SIGHASH,
        )
        .await
        .map_err(|e| WalletError(e.to_string()))?;
        s.record_coinjoin_handoff(self.wallet_id, ours, None, vec![coinjoin_template(tx)])
            .await
            .map_err(|e| WalletError(e.to_string()))?;
        Ok(inputs
            .iter()
            .map(|(i, _)| signed.input[*i].clone())
            .collect())
    }
}

impl NetworkSession {
    /// A mixing session's final-input signing of `wallet_id`'s `inputs` of
    /// `tx` (tests).
    #[cfg(test)]
    pub(crate) async fn sign_mixing_inputs(
        self: &Arc<Self>,
        wallet_id: WalletId,
        tx: &Transaction,
        inputs: &[(usize, ScriptBuf)],
    ) -> Result<Vec<TxIn>, WalletError> {
        let adapter = EngineMixingWallet {
            session: Arc::downgrade(self),
            wallet_id,
            owner: SpendOwner::mixing_session(),
            reserved: Mutex::new(Vec::new()),
            collateral_handed_off: AtomicBool::new(false),
        };
        adapter.sign_inputs(tx, inputs).await
    }

    /// Signs a CoinJoin-page payment (QT-051): `inputs` (fully mixed
    /// denominations, in random order) to `outputs`, no change,
    /// `SIGHASH_ALL`, with a signer the caller's `Spend` grant issued.
    pub(crate) async fn sign_coinjoin_payment(
        &self,
        wallet_id: WalletId,
        inputs: &[Utxo],
        outputs: Vec<TxOut>,
        signer: &VaultSigner,
    ) -> Result<Transaction, EngineError> {
        let wallet = self.wallet(&wallet_id).await?;
        let mut inputs = inputs.to_vec();
        inputs.shuffle(&mut rand::thread_rng());
        let to_sign: Vec<(usize, ScriptBuf, DerivationPath)> = {
            let state = crate::wallet_read::info_of(&wallet).await?;
            inputs
                .iter()
                .enumerate()
                .map(|(i, u)| {
                    path_of(&state.core_wallet, &u.address)
                        .map(|p| (i, u.txout.script_pubkey.clone(), p))
                        .ok_or_else(|| EngineError::Internal(format!("no key for {}", u.address)))
                })
                .collect::<Result<_, _>>()?
        };
        let mut tx = Transaction {
            version: 2,
            lock_time: 0,
            input: inputs.iter().map(|u| unsigned_input(u.outpoint)).collect(),
            output: outputs,
            special_transaction_payload: None,
        };
        sign_p2pkh_inputs(signer, &mut tx, &to_sign, SIGHASH_ALL).await?;
        Ok(tx)
    }
}

/// The denominations among `values` a queue could be started for while `needs` is to be
/// mixed.
fn queue_amounts(values: &[u64], needs: i64) -> Option<BTreeSet<u64>> {
    select_denominated_amounts(values, u64::try_from(needs).ok()?)
}

fn mixing_amounts(b: CoinJoinBalances, target: i64) -> (i64, i64) {
    let mut needs = target - b.fully_mixed as i64;
    if needs < 0 {
        return (needs, 0);
    }
    let stock = b.fully_mixed.saturating_add(b.mixable_unfinished);
    let to_denominate = target - stock as i64;
    if b.mixable_unfinished as i64 > needs {
        let extra = DENOMINATIONS
            .iter()
            .rev()
            .copied()
            .find(|d| needs < *d as i64)
            .unwrap_or(0);
        needs += extra as i64;
    }
    (needs, to_denominate)
}

/// Candidates of the CoinJoin send page (QT-051): fully mixed, final, free
/// denominations on the CoinJoin account or a BIP44 receive or change chain.
pub(crate) fn fully_mixed_candidates(view: &MixView) -> Vec<Utxo> {
    view.fully_mixed_spendable()
        .map(|c| c.coin.utxo.clone())
        .collect()
}

/// Promotion and demotion default to test networks only for now (Settings can
/// override this per network via
/// [`crate::ExperimentalFeature::CoinJoinConversions`]). On mainnet mixing
/// stays 1:1 by default: a promotion's check that other participants' inputs
/// cover ours reads their values from the denominations, not from their
/// previous outputs, so a coordinator could make our ten inputs the only
/// ones at their denomination and link them.
#[cfg(test)]
pub(crate) fn conversions_allowed(network: &crate::DashNetwork) -> bool {
    *network != crate::DashNetwork::Mainnet
}

#[cfg(test)]
impl crate::platform::lease::session_tests::Fixture {
    fn enable_coinjoin(&self) {
        let settings = CoinJoinSettings {
            enabled: true,
            ..self.session.coinjoin_settings().unwrap()
        };
        self.engine
            .block_on(self.session.set_coinjoin_settings(settings))
            .unwrap();
    }
}

#[cfg(test)]
#[path = "coinjoin_sweep_tests.rs"]
mod sweep_tests;

#[cfg(test)]
#[path = "coinjoin_denominated_spend_tests.rs"]
mod denominated_spend_tests;

#[cfg(test)]
#[path = "coinjoin_listener_tests.rs"]
mod listener_tests;

#[cfg(test)]
#[path = "coinjoin_lock_tests.rs"]
mod lock_tests;

#[cfg(test)]
#[path = "close_pause_tests.rs"]
mod close_pause_tests;

#[cfg(test)]
#[path = "unload_during_read_tests.rs"]
mod unload_during_read_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rolling_back_a_registered_wallet_evicts_its_rounds_history() {
        let f = crate::platform::lease::session_tests::fixture(false);
        let session = &f.session;
        let cached = || {
            session
                .coinjoin
                .rounds_history
                .lock()
                .unwrap()
                .contains_key(&f.wallet)
        };
        session.coinjoin_status(f.wallet).unwrap();
        assert!(cached());
        f.engine
            .block_on(session.remove_registered(f.wallet))
            .unwrap();
        assert!(!cached());
    }

    #[test]
    fn a_forked_out_coinjoin_keeps_its_rounds() {
        use crate::history::ForkRestorations;
        use key_wallet::transaction_checking::BlockInfo;

        let f = crate::platform::lease::session_tests::fixture(false);
        let value = DENOMINATIONS[4];
        let fixture_coin = f.credit_coinjoin(1, value);
        let previous = OutPoint::new(Txid::from_byte_array([2; 32]), 0);
        let session = &f.session;
        f.engine.block_on(async {
            let wallet = session.wallet(&f.wallet).await.unwrap();
            let (coin, entry) = {
                let mut state = wallet.state_mut().await;
                let account = state
                    .core_wallet
                    .accounts
                    .coinjoin_accounts
                    .get_mut(&key_wallet::ChildIndex::ZERO)
                    .unwrap();
                let mut utxo = account.utxos.remove(&fixture_coin).unwrap();
                let tx = Transaction {
                    version: 2,
                    lock_time: 0,
                    input: vec![unsigned_input(previous)],
                    output: vec![utxo.txout.clone()],
                    special_transaction_payload: None,
                };
                let coin = OutPoint::new(tx.txid(), 0);
                let own_inputs = BTreeMap::from([(0, (value, utxo.address.clone()))]);
                utxo.outpoint = coin;
                account.utxos.insert(coin, utxo);
                let entry = TxEntry {
                    tx,
                    context: TransactionContext::InBlock(BlockInfo::new(2, f.chain.hash(2), 0)),
                    instant_locked: false,
                    first_seen: None,
                    own_inputs,
                    abandoned: false,
                };
                (coin, entry)
            };
            let history = &session.hub.history;
            history.with_wallet(f.wallet, |h| h.txs.insert(coin.txid, entry));
            assert_eq!(
                history.truncate(
                    f.wallet,
                    1,
                    &[coin.txid],
                    &[],
                    &[],
                    ForkRestorations::Reported(&[])
                ),
                vec![coin.txid],
            );
            let rounds_of = |view: MixView| {
                view.coins
                    .into_iter()
                    .find(|c| c.coin.utxo.outpoint == coin)
                    .unwrap()
                    .rounds
            };
            let mark = session.hub.coin_mark(&f.wallet);
            assert_eq!(rounds_of(session.read_mix_view(f.wallet).await.unwrap()), 0);
            let (restored, _) =
                history.note_instant_lock(&coin.txid, Some(&[previous]), |_| false, |_| false);
            assert_eq!(restored, vec![f.wallet]);
            assert_eq!(session.hub.coin_mark(&f.wallet), mark);
            assert_eq!(rounds_of(session.read_mix_view(f.wallet).await.unwrap()), 0);
        });
    }

    /// Repeated status ticks reuse the compact rounds view. This keeps the
    /// once-a-second refresher from cloning every `TxEntry` in a long wallet
    /// history, so independent fee, stop and quit operations can proceed.
    #[test]
    fn status_refresh_reuses_round_history_without_copying_full_history() {
        let f = crate::platform::lease::session_tests::fixture(false);
        f.credit(1, 100_000_000);
        let session = &f.session;

        f.engine.block_on(async {
            session.refresh_coinjoin_status(f.wallet).await;
            let first = session
                .coinjoin
                .rounds_history
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get(&f.wallet)
                .expect("status refresh caches the rounds view")
                .txs
                .clone();

            session.refresh_coinjoin_status(f.wallet).await;
            let second = session
                .coinjoin
                .rounds_history
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get(&f.wallet)
                .expect("status refresh keeps the rounds view")
                .txs
                .clone();

            assert!(Arc::ptr_eq(&first, &second));
            let new_txid = Txid::from_byte_array([9; 32]);
            session.hub.history.hold_funding(f.wallet, new_txid);
            session.refresh_coinjoin_status(f.wallet).await;
            let changed = session
                .coinjoin
                .rounds_history
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get(&f.wallet)
                .expect("changed history refresh caches a new rounds view")
                .txs
                .clone();
            assert!(!Arc::ptr_eq(&first, &changed));
            assert!(changed.contains_key(&new_txid));
            tokio::time::timeout(
                Duration::from_secs(1),
                session.max_spendable(
                    f.wallet,
                    crate::CoinSource::Any,
                    crate::FeeMode::Recommended { target_blocks: 6 },
                ),
            )
            .await
            .expect("fee quote is not stalled by status refresh")
            .expect("fee quote succeeds");
            tokio::time::timeout(Duration::from_secs(1), session.stop_mixing(f.wallet))
                .await
                .expect("Stop mixing is not stalled by status refresh")
                .expect("Stop mixing succeeds");
            tokio::time::timeout(Duration::from_secs(5), session.unload_wallet(f.wallet))
                .await
                .expect("unload is not stalled by status refresh")
                .expect("wallet unloads");
            assert!(
                session
                    .coinjoin
                    .rounds_history
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .get(&f.wallet)
                    .is_none()
            );
            tokio::time::timeout(
                Duration::from_secs(5),
                f.engine.close_network(crate::DashNetwork::Regtest),
            )
            .await
            .expect("quit is not stalled by status refresh")
            .expect("network closes");
        });
    }

    /// Promotion and demotion stay off on mainnet until a promotion's
    /// cover is read from the other inputs' previous outputs.
    #[test]
    fn conversions_run_on_test_networks_only() {
        assert!(!conversions_allowed(&crate::DashNetwork::Mainnet));
        assert!(conversions_allowed(&crate::DashNetwork::Testnet));
        assert!(conversions_allowed(&crate::DashNetwork::Regtest));
        // The mixing loop's plan: ten free fully mixed coins and V24 active
        // give a promotion on testnet and nothing on mainnet.
        let small = DENOMINATIONS[3];
        let mut coins: Vec<MixViewCoin> =
            (1..=10).map(|n| coin(n, small, true, 4, true, C)).collect();
        coins.extend((11..=20).map(|n| coin(n, DENOMINATIONS[4], true, 1, false, C)));
        let view = view_of(coins);
        assert_eq!(
            view.rebalance_plan(&crate::DashNetwork::Testnet, 10, true)
                .len(),
            1
        );
        assert!(
            view.rebalance_plan(&crate::DashNetwork::Mainnet, 10, true)
                .is_empty()
        );
    }

    /// A conversion never enters a coin another owner holds: the session
    /// does not start, its collateral addresses come back, and a session
    /// that cannot start (the wallet stopped mixing) keeps none of its
    /// conversion inputs.
    #[test]
    fn a_conversion_whose_input_another_owner_holds_starts_no_session() {
        let f = crate::platform::lease::session_tests::fixture(false);
        let s = &f.session;
        let coin = |vout| MixCoin {
            outpoint: OutPoint::new(Txid::from_byte_array([7; 32]), vout),
            value: 100_001,
            script_pubkey: ScriptBuf::new(),
            rounds: 4,
        };
        let entry = || RebalanceEntry {
            kind: rebalance::RebalanceKind::Demotion,
            inputs: vec![coin(0)],
        };
        let mn = PeerEntry {
            pro_tx_hash: [1; 32],
            service: None,
            operator_public_key: [2; 48],
            is_valid: true,
            is_evonode: false,
        };
        let collateral = Transaction {
            version: 2,
            lock_time: 0,
            input: vec![],
            output: vec![],
            special_transaction_payload: None,
        };
        let collateral_input = coin(9).outpoint;
        let addr: Address = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf"
            .parse::<Address<dashcore::address::NetworkUnchecked>>()
            .unwrap()
            .assume_checked();
        s.coinjoin.mixers().entry(f.wallet).or_default().mixing = true;

        let other = SpendOwner::mixing_session();
        s.spends.reserve(f.wallet, other, [coin(0).outpoint]);
        let refused = s.spawn_session(
            f.wallet,
            mn.clone(),
            1,
            collateral.clone(),
            collateral_input,
            vec![addr.clone()],
            Some(entry()),
        );
        assert_eq!(refused, Err(vec![addr.clone()]));
        // What a session asks before it submits or signs a coin: another
        // owner's claim counts, its own does not.
        let mine = SpendOwner::mixing_session();
        s.spends.reserve(f.wallet, mine, [coin(1).outpoint]);
        assert!(s.spends.held_by_other(&f.wallet, mine, &[coin(0).outpoint]));
        assert!(!s.spends.held_by_other(&f.wallet, mine, &[coin(1).outpoint]));
        s.spends.release_some(&f.wallet, mine, [coin(1).outpoint]);
        assert!(s.coinjoin.mixers()[&f.wallet].sessions.is_empty());
        let third = SpendOwner::mixing_session();
        assert!(
            s.spends
                .reserve_unless_held(f.wallet, third, &[collateral_input])
                .is_ok(),
            "the collateral was not reserved"
        );
        s.spends.release_some(&f.wallet, third, [collateral_input]);
        s.spends.release_some(&f.wallet, other, [coin(0).outpoint]);

        s.coinjoin.mixers().get_mut(&f.wallet).unwrap().mixing = false;
        let stopped = s.spawn_session(
            f.wallet,
            mn,
            1,
            collateral,
            collateral_input,
            vec![addr.clone()],
            Some(entry()),
        );
        assert_eq!(stopped, Err(vec![addr]));
        assert!(
            s.spends
                .reserve_unless_held(f.wallet, third, &[coin(0).outpoint])
                .is_ok(),
            "a session that did not start keeps its conversion inputs"
        );
    }

    /// Review P2b r1 item 4: a sweep chunk whose broadcast outcome is
    /// unknown keeps its claim; only the chunks never handed off are
    /// released. A rejection before the network took it releases it too.
    #[test]
    fn a_sweep_keeps_the_claim_of_a_chunk_that_may_be_out() {
        use platform_wallet::PlatformWalletError as E;
        let wallet = WalletId([1; 32]);
        let chunk = |i: u8| {
            let tx = Transaction {
                version: 2,
                lock_time: 0,
                input: vec![unsigned_input(OutPoint::new(
                    dashcore::Txid::from_byte_array([i; 32]),
                    0,
                ))],
                output: Vec::new(),
                special_transaction_payload: None,
            };
            (tx, 1_000)
        };
        let signed: Vec<(Transaction, u64)> = (1..=3).map(chunk).collect();
        let outpoint = |n: usize| signed[n].0.input[0].previous_output;
        let reserve = |spends: &crate::send::PendingSpends| {
            for (tx, _) in &signed {
                spends.reserve(
                    wallet,
                    SpendOwner::Tx(tx.txid()),
                    tx.input.iter().map(|i| i.previous_output),
                );
            }
        };

        let spends = crate::send::PendingSpends::default();
        reserve(&spends);
        let SweepSettled { code, unknown, .. } = settle_sweep_failure(
            &spends,
            wallet,
            &signed,
            1,
            &E::TransactionBroadcastUnconfirmed("no verdict".into()),
        );
        assert_eq!(code, "coinjoin.broadcast_unknown");
        assert_eq!(unknown, Some(signed[1].0.txid()), "the chunk to check on");
        assert_eq!(
            spends.snapshot(&wallet),
            HashSet::from([outpoint(0), outpoint(1)])
        );

        let spends = crate::send::PendingSpends::default();
        reserve(&spends);
        let SweepSettled { code, unknown, .. } = settle_sweep_failure(
            &spends,
            wallet,
            &signed,
            1,
            &E::TransactionBroadcast("rejected: bad-txns".into()),
        );
        assert_eq!(code, "coinjoin.broadcast_rejected");
        assert_eq!(unknown, None, "definitely unsent");
        assert_eq!(spends.snapshot(&wallet), HashSet::from([outpoint(0)]));

        let spends = crate::send::PendingSpends::default();
        reserve(&spends);
        let SweepSettled { code, unknown, .. } = settle_sweep_failure(
            &spends,
            wallet,
            &signed,
            2,
            &E::TransactionBroadcast("SPV broadcast not sent: no connected peers".into()),
        );
        assert_eq!(code, "coinjoin.no_peers");
        assert_eq!(unknown, None);
        assert_eq!(
            spends.snapshot(&wallet),
            HashSet::from([outpoint(0), outpoint(1)])
        );
    }

    #[test]
    fn watch_only_status_takes_precedence_over_the_network_setting() {
        let f = crate::platform::lease::session_tests::fixture(false);
        assert!(f.session.vault().delete_wallet_secret(&f.wallet.0).unwrap());
        let reason = || f.session.coinjoin_status(f.wallet).unwrap().unavailable;
        assert_eq!(reason(), Some(Unavailable::WatchOnly));
        f.enable_coinjoin();
        assert_eq!(reason(), Some(Unavailable::WatchOnly));
    }

    #[test]
    fn coinjoin_requires_opt_in_and_remembers_it_on_reopen() {
        let mut f = crate::platform::lease::session_tests::fixture(false);
        assert!(!f.session.coinjoin_settings().unwrap().enabled);
        assert!(matches!(
            f.engine.block_on(f.session.start_mixing(f.wallet)),
            Err(EngineError::CoinJoin(CoinJoinFailure::Disabled))
        ));
        f.enable_coinjoin();
        f.reopen();
        assert!(f.session.coinjoin_settings().unwrap().enabled);
    }

    #[test]
    fn test_qt_046_settings_round_trip_and_validation() {
        let s = CoinJoinSettings {
            enabled: false,
            multi_session: true,
            max_sessions: 7,
            rounds: 8,
            target_amount_dash: 250,
            denoms_goal: 60,
            denoms_hard_cap: 400,
        };
        assert_eq!(decode_settings(&encode_settings(&s)), Some(s));
        assert_eq!(decode_settings("rounds=99"), None);
        assert_eq!(decode_settings("garbage"), None);
        assert_eq!(
            decode_settings("rounds=6"),
            Some(CoinJoinSettings {
                rounds: 6,
                ..CoinJoinSettings::default()
            })
        );
    }

    fn coin(
        n: u8,
        value: u64,
        coinjoin: bool,
        rounds: i32,
        fully_mixed: bool,
        address: &str,
    ) -> MixViewCoin {
        use std::str::FromStr;
        let address = Address::from_str(address).unwrap().assume_checked();
        let mut utxo = Utxo::new(
            OutPoint::new(Txid::from_byte_array([n; 32]), 0),
            TxOut {
                value,
                script_pubkey: address.script_pubkey(),
            },
            address,
            100,
            false,
        );
        utxo.is_confirmed = true;
        let path = if coinjoin {
            "m/9'/1'/4'/0'/0/1"
        } else {
            "m/44'/1'/0'/0/1"
        };
        MixViewCoin {
            coin: WalletCoin {
                utxo,
                send_account: !coinjoin,
                coinjoin_account: coinjoin,
                counted_denomination: coinjoin && is_denominated(value),
                is_change: false,
                block_time: None,
                chain_locked: false,
                foreign_incoming: true,
                own_unconfirmed: false,
                user_locked: false,
                dust_locked: false,
                reserved: false,
                mixing_held: false,
                coinjoin_handoff: None,
                lock_input: false,
                unresolved_lock: false,
                awaiting_history: false,
                excluded: None,
            },
            path: Some(path.parse().unwrap()),
            rounds,
            fully_mixed,
        }
    }

    const A: &str = "yQWsoTNJq59DqBg4Z2Qup3k3qchPaWz29n";
    const B: &str = "yfGodgKENPQ1ePSRfbEHfuz1BBPD48vsDk";
    const C: &str = "yTcx2EJ24TUobNtGfN8UKEQZ5fUziT8yRE";

    #[test]
    fn funding_does_not_pair_a_confirmed_coin_with_unsecured_change() {
        let rounds = rounds::ROUNDS_NOT_DENOMINATED;
        let confirmed = coin(1, 50_000_000, false, rounds, false, A);
        let mut change = coin(2, 25_000_000, false, rounds, false, A);
        change.coin.is_change = true;
        change.coin.utxo.is_confirmed = false;
        change.coin.utxo.is_trusted = true;
        let mut instant_locked = change.clone();
        instant_locked.coin.utxo.outpoint = OutPoint::new(Txid::from_byte_array([3; 32]), 0);
        instant_locked.coin.utxo.is_instantlocked = true;
        let expected = [
            confirmed.coin.utxo.outpoint,
            instant_locked.coin.utxo.outpoint,
        ];
        let view = MixView {
            height: 200,
            coins: vec![confirmed, change, instant_locked],
            balances: CoinJoinBalances::default(),
            total: 0,
            average_rounds: 0.0,
            masternode_held: HashSet::new(),
        };
        let network = dashcore::Network::Testnet;
        assert_eq!(view.funding_inputs(network, true), expected);
        assert_eq!(view.funding_inputs(network, false), expected);
    }

    #[test]
    fn test_qt_041_balances_follow_core_definitions() {
        let d = DENOMINATIONS[2]; // 0.100001
        let coins = vec![
            // Ordinary coin: anonymizable (one address above the minimum).
            coin(
                1,
                50_000_000,
                false,
                rounds::ROUNDS_NOT_DENOMINATED,
                false,
                A,
            ),
            // Denominations: 0, 2 and 4 rounds; the last is fully mixed.
            coin(2, d, true, 0, false, B),
            coin(3, d, true, 2, false, C),
            coin(4, d, true, 4, true, C),
            // A collateral is neither anonymizable nor denominated.
            coin(5, 40_000, true, rounds::ROUNDS_COLLATERAL, false, B),
        ];
        let (b, average) = compute_balances(&coins, dashcore::Network::Testnet, 4, 200);
        assert_eq!(b.denominated, 3 * d);
        assert_eq!(b.fully_mixed, d);
        // value · min(rounds, 4) / 4: 0 + d/2 + d.
        assert_eq!(b.normalized_anonymized, d * 2 / 4 + d);
        // A's coin plus the not-fully-mixed denominations (B and C groups).
        assert_eq!(b.anonymizable, 50_000_000 + d + d);
        assert_eq!(average, 2.0);
        // Every free coin of the CoinJoin account, the collateral too.
        assert_eq!(b.coinjoin_account, 3 * d + 40_000);
        assert_eq!(b.pool_balance, 3 * d + 40_000);
        assert!(b.used);
        // The pool split: only the 4-round denomination is Mixed; the
        // unfinished denominations and the collateral are Mixing.
        assert_eq!(b.mixed_balance, d);
        assert_eq!(b.mixing_balance, 2 * d + 40_000);
        assert_eq!(b.mixed_balance + b.mixing_balance, b.pool_balance);
    }

    /// The coins a move takes are the ones it is offered for: none where less than a
    /// spend would arrive, and the figure of the account falls for none of them.
    #[test]
    fn what_a_move_can_take_is_what_it_is_offered_for() {
        let read = |values: &[u64]| {
            let coins: Vec<_> = (values.iter().zip(1..))
                .map(|(v, n)| coin(n, *v, true, rounds::ROUNDS_COLLATERAL, false, B))
                .collect();
            let (b, _) = compute_balances(&coins, dashcore::Network::Testnet, 4, 200);
            (b.coinjoin_account, b.coinjoin_movable)
        };
        assert_eq!(read(&[20_000]), (20_000, 0));
        assert_eq!(read(&[34_000]), (34_000, 0));
        assert_eq!(read(&[34_001]), (34_001, 34_001));
        // Two together pay one fee; the one below a spend stays.
        assert_eq!(read(&[40_000, 20_000, 14_800]), (74_800, 60_000));
        assert_eq!(read(&[1_000]), (0, 0));
    }

    #[test]
    fn mixing_split_earmarks_plain_funds_while_running_and_stop_returns_them() {
        let d = DENOMINATIONS[2]; // 0.100001
        let coins = vec![
            coin(
                1,
                500_000_000,
                false,
                rounds::ROUNDS_NOT_DENOMINATED,
                false,
                A,
            ),
            coin(2, d, true, 0, false, B),
            coin(3, d, true, 2, false, C),
            coin(4, d, true, 4, true, C),
            coin(5, 40_000, true, rounds::ROUNDS_COLLATERAL, false, B),
        ];
        let (b, _) = compute_balances(&coins, dashcore::Network::Testnet, 4, 200);
        // Running with a target above everything anonymizable: the
        // plain coin is earmarked on top of the pool's unfinished part.
        let running = split(&coins, 1000, true);
        assert_eq!(running, 500_000_000 + 2 * d + 40_000);
        assert_eq!(b.mixed_balance + running, 500_000_000 + 3 * d + 40_000);
        // A 2 DASH target caps the earmark: Mixed plus Mixing is the
        // target plus the collateral the formula leaves out.
        assert_eq!(split(&coins, 2, true), 200_000_000 - d + 40_000);
        // Stopped: the earmarked plain coin is Core again; the
        // unfinished denominations stay Mixing, never Mixed.
        assert_eq!(split(&coins, 1000, false), 2 * d + 40_000);
        assert_eq!(b.mixed_balance, d);
    }

    #[test]
    fn mixing_split_is_all_mixed_once_fully_mixed() {
        let d = DENOMINATIONS[2];
        let coins = vec![coin(1, d, true, 4, true, A), coin(2, d, true, 7, true, B)];
        let (b, _) = compute_balances(&coins, dashcore::Network::Testnet, 4, 200);
        assert_eq!((b.mixed_balance, b.mixing_balance), (2 * d, 0));
        assert_eq!(split(&coins, 1000, true), 0);
    }

    const DASH: u64 = 100_000_000;

    /// The status's Mixing figure over `coins` at a `target_dash` target.
    fn split(coins: &[MixViewCoin], target_dash: u64, running: bool) -> u64 {
        let net = dashcore::Network::Testnet;
        let (balances, _) = compute_balances(coins, net, 4, 200);
        mixing_balance(&balances, target_dash * DASH, running)
    }

    fn running_mixing(coins: &[MixViewCoin], target_dash: u64) -> u64 {
        split(coins, target_dash, true)
    }

    #[test]
    fn mixing_split_counts_coinjoin_account_change_once() {
        let coins = vec![
            coin(1, 5 * DASH, false, rounds::ROUNDS_NOT_DENOMINATED, false, A),
            coin(2, DASH / 2, true, rounds::ROUNDS_NOT_DENOMINATED, false, B),
        ];
        assert_eq!(running_mixing(&coins, 1000), 5 * DASH + DASH / 2);
        assert_eq!(running_mixing(&coins, 3), 3 * DASH + DASH / 2);
    }

    #[test]
    fn plain_mixable_leaves_out_what_the_mixer_cannot_fund_from() {
        let not_denominated = rounds::ROUNDS_NOT_DENOMINATED;
        let collateral_sized = coin(2, 20_000, false, not_denominated, false, A);
        assert!(is_collateral_amount(collateral_sized.value()));
        let mut off_bip44 = coin(4, 2 * DASH, false, not_denominated, false, C);
        off_bip44.path = Some("m/9'/1'/16'/0'/1".parse().unwrap());
        let coins = vec![
            coin(1, 5 * DASH, false, not_denominated, false, A),
            collateral_sized,
            coin(3, 5_000, false, not_denominated, false, A),
            off_bip44,
            coin(5, DASH, true, not_denominated, false, B),
        ];
        let (b, _) = compute_balances(&coins, dashcore::Network::Testnet, 4, 200);
        assert_eq!(b.plain_mixable, 5 * DASH);
        assert_eq!(running_mixing(&coins, 1000), DASH + 5 * DASH);
    }

    #[test]
    fn mixing_split_leaves_unconfirmed_plain_coins_out() {
        let mut unconfirmed = coin(2, DASH, false, rounds::ROUNDS_NOT_DENOMINATED, false, B);
        unconfirmed.coin.utxo.is_confirmed = false;
        let coins = vec![
            coin(1, 5 * DASH, false, rounds::ROUNDS_NOT_DENOMINATED, false, A),
            unconfirmed,
        ];
        assert_eq!(running_mixing(&coins, 1000), 5 * DASH);
    }

    #[test]
    fn instant_locked_plain_coins_are_mixable_before_they_are_mined() {
        let not_denominated = rounds::ROUNDS_NOT_DENOMINATED;
        let mut instant_locked = coin(1, 3 * DASH, false, not_denominated, false, A);
        instant_locked.coin.utxo.is_confirmed = false;
        instant_locked.coin.utxo.is_instantlocked = true;
        let mut unconfirmed = coin(2, DASH, false, not_denominated, false, B);
        unconfirmed.coin.utxo.is_confirmed = false;
        let mut trusted_change = coin(3, DASH, false, not_denominated, false, C);
        trusted_change.coin.is_change = true;
        trusted_change.coin.utxo.is_confirmed = false;
        trusted_change.coin.utxo.is_trusted = true;
        let coins = vec![instant_locked, unconfirmed, trusted_change];
        let (b, _) = compute_balances(&coins, dashcore::Network::Testnet, 4, 200);
        assert_eq!(b.plain_mixable, 3 * DASH);
        assert_eq!(running_mixing(&coins, 1000), 3 * DASH);
    }

    #[test]
    fn mixing_held_coins_stay_in_anonymizable_display_only() {
        let d = DENOMINATIONS[1];
        let free = coin(1, d, true, 1, false, A);
        let mut session_held = coin(2, d, true, 1, false, B);
        session_held.coin.reserved = true;
        session_held.coin.mixing_held = true;
        let mut payment_held = coin(3, d, true, 1, false, C);
        payment_held.coin.reserved = true;
        let mut user_locked = coin(4, d, true, 1, false, C);
        user_locked.coin.user_locked = true;
        let mixed = coin(5, d, true, 4, true, A);
        let coins = vec![free, session_held, payment_held, user_locked, mixed];

        let (b, _) = compute_balances(&coins, dashcore::Network::Testnet, 4, 200);
        assert_eq!(b.anonymizable, 2 * d);
        assert_eq!(b.fully_mixed, d);
        assert_eq!(
            progress::max_to_anonymize(b.anonymizable, b.fully_mixed, 1000),
            3 * d
        );
        assert_eq!(b.coinjoin_account, 2 * d);
        assert_eq!(b.pool_balance, 5 * d);
        assert_eq!(
            anonymizable_balance(&coins, dashcore::Network::Testnet, false),
            d
        );
    }

    #[test]
    fn a_bip44_denomination_is_not_mixing_stock() {
        let d = DENOMINATIONS[2];
        let mut restored_partial = coin(1, d, false, 2, false, A);
        restored_partial.coin.counted_denomination = true;
        restored_partial.coin.utxo.is_confirmed = false;
        let mut restored_mixed = coin(2, d, false, 4, true, A);
        restored_mixed.coin.counted_denomination = true;
        let ours = coin(3, d, true, 1, false, B);
        let mut ours_pending_final = coin(4, d, true, 4, true, C);
        ours_pending_final.coin.utxo.is_confirmed = false;
        let view = MixView {
            height: 200,
            coins: vec![
                restored_partial,
                restored_mixed,
                ours.clone(),
                ours_pending_final,
            ],
            balances: CoinJoinBalances::default(),
            total: 0,
            average_rounds: 0.0,
            masternode_held: HashSet::new(),
        };
        assert_eq!(view.denom_counts()[2], 3);
        assert_eq!(view.unconfirmed_denominated(), d);
        let (b, _) = compute_balances(&view.coins, dashcore::Network::Testnet, 4, 200);
        assert_eq!(b.denominated, 4 * d);
        assert_eq!(b.fully_mixed, d);
        assert_eq!(b.mixable_unfinished, 2 * d);
        assert!(
            view.ready_to_mix(d)
                .iter()
                .all(|c| c.outpoint == ours.coin.utxo.outpoint)
        );

        let mut bip44_only = coin(5, d, false, 0, false, A);
        bip44_only.coin.counted_denomination = true;
        let (b_stalled, _) = compute_balances(&[bip44_only], dashcore::Network::Testnet, 4, 200);
        assert_eq!(b_stalled.pool_balance, d);
        let target = d as i64 - 1_000;
        let (needs, to_denominate) = mixing_amounts(b_stalled, target);
        assert_eq!(to_denominate, target);
        assert_eq!(needs, target);
    }

    #[test]
    fn mixing_split_keeps_unfinished_bip44_denominations_out_of_target_stock() {
        let d = DENOMINATIONS[2];
        let mut restored = coin(1, d, false, 2, false, A);
        restored.coin.counted_denomination = true;
        let plain = coin(2, 5 * DASH, false, rounds::ROUNDS_NOT_DENOMINATED, false, B);
        let coins = [restored, plain];
        assert_eq!(split(&coins, 3, false), d);
        assert_eq!(running_mixing(&coins, 3), d + 3 * DASH);
    }

    /// The move card's balance counts what the plan
    /// moves even when no denomination is left: a collateral alone, or a
    /// consolidated output. A held or unconfirmed coin is not counted.
    #[test]
    fn the_account_balance_counts_collaterals_and_consolidated_coins() {
        let collateral = coin(1, 40_000, true, rounds::ROUNDS_COLLATERAL, false, B);
        let (b, _) = compute_balances(&[collateral], dashcore::Network::Testnet, 4, 200);
        assert_eq!(
            (b.denominated, b.fully_mixed, b.coinjoin_account),
            (0, 0, 40_000)
        );
        let consolidated = coin(2, 3_000_000_000, true, 0, false, C);
        let (b, _) = compute_balances(
            std::slice::from_ref(&consolidated),
            dashcore::Network::Testnet,
            4,
            200,
        );
        assert_eq!(
            (b.denominated, b.fully_mixed, b.coinjoin_account),
            (0, 0, 3_000_000_000)
        );
        let mut waiting = consolidated.clone();
        waiting.coin.utxo.is_confirmed = false;
        let (b, _) = compute_balances(&[waiting], dashcore::Network::Testnet, 4, 200);
        assert_eq!(b.coinjoin_account, 0, "a move takes confirmed coins only");
        let mut held = consolidated;
        held.coin.reserved = true;
        let (b, _) = compute_balances(&[held], dashcore::Network::Testnet, 4, 200);
        assert_eq!(b.coinjoin_account, 0);
    }

    /// Q4: the plan names how much of the move is fully mixed; the rest of
    /// the account goes with it.
    #[test]
    fn a_sweep_splits_its_value_by_how_mixed_it_is() {
        let coins = vec![
            coin(1, 5_000, true, 4, true, A),
            coin(2, 7_000, true, 1, false, B),
            coin(3, 9_000, true, 4, true, C),
        ];
        let picked = SweepCoins {
            chunks: vec![dw_coinjoin::recovery::SweepChunk {
                coins: vec![0, 1, 2],
                amount: 20_000,
                fee: 1_000,
            }],
            coins,
            coins_after: 1,
            unconfirmed: 0,
        };
        let a = picked.amounts();
        assert_eq!((a.fully_mixed, a.not_fully_mixed), (14_000, 7_000));
        assert_eq!(a.fully_mixed + a.not_fully_mixed, picked.total());

        // A quote covers its own chunks at the same or a lower fee
        // only: a higher fee, or the same total from other coins, is
        // another plan.
        let quote = SweepQuote::of(&picked);
        assert!(quote.covers(&picked));
        let mut cheaper = picked.clone();
        cheaper.chunks[0].fee -= 1;
        assert!(quote.covers(&cheaper));
        let mut dearer = picked.clone();
        dearer.chunks[0].fee += 1;
        assert!(!quote.covers(&dearer));
        let mut other = picked.clone();
        other.chunks[0].coins = vec![0, 1];
        assert!(!quote.covers(&other));
        assert_ne!(SweepQuote::of(&picked).id, quote.id, "fresh ids");
    }

    #[test]
    fn test_qt_051_fully_mixed_candidates_need_final_free_coins() {
        let d = DENOMINATIONS[3];
        let mut pending = coin(1, d, true, 4, true, B);
        pending.coin.utxo.is_confirmed = false;
        let mut locked = coin(2, d, true, 4, true, B);
        locked.coin.reserved = true;
        let view = MixView {
            height: 200,
            coins: vec![
                coin(3, d, true, 4, true, C),
                coin(4, d, true, 2, false, C),
                pending,
                locked,
                coin(
                    5,
                    50_000_000,
                    false,
                    rounds::ROUNDS_NOT_DENOMINATED,
                    false,
                    A,
                ),
            ],
            balances: CoinJoinBalances::default(),
            total: 0,
            average_rounds: 0.0,
            masternode_held: HashSet::new(),
        };
        let got = fully_mixed_candidates(&view);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].outpoint.txid, Txid::from_byte_array([3; 32]));
        // Ready to mix: the 2-round coin only (not fully mixed, final, free).
        let ready = view.ready_to_mix(d);
        assert_eq!(ready.len(), 1);
        assert_eq!(ready[0].rounds, 2);
    }

    /// Each coin pays its own script, as a wallet's coins do: a conversion
    /// takes one coin per script (Dash Core refuses repeats).
    fn view_of(mut coins: Vec<MixViewCoin>) -> MixView {
        for c in &mut coins {
            let n = c.coin.utxo.outpoint.txid.to_byte_array()[0];
            let mut script = vec![0x76, 0xa9, 0x14];
            script.extend_from_slice(&[n; 20]);
            script.extend_from_slice(&[0x88, 0xac]);
            c.coin.utxo.txout.script_pubkey = ScriptBuf::from_bytes(script);
        }
        let rounds = CoinJoinSettings::default().rounds;
        let (balances, _) = compute_balances(&coins, dashcore::Network::Testnet, rounds, 200);
        MixView {
            height: 200,
            coins,
            balances,
            total: 0,
            average_rounds: 0.0,
            masternode_held: HashSet::new(),
        }
    }

    /// The collateral of a pass costs a fee, so it has to lead somewhere.
    #[test]
    fn collateral_is_paid_for_only_where_mixing_goes_on() {
        let none = rounds::ROUNDS_NOT_DENOMINATED;
        let settings = CoinJoinSettings {
            denoms_goal: 10,
            denoms_hard_cap: 10,
            target_amount_dash: 2,
            ..CoinJoinSettings::default()
        };
        let plain = |n, value, address| coin(n, value, false, none, false, address);
        let small = |n, mixed| coin(n, SMALLEST_DENOMINATION, true, 1, mixed, C);
        let locked = |n| {
            let mut c = small(n, false);
            c.coin.user_locked = true;
            c
        };
        let in_a_session = |n| {
            let mut c = small(n, false);
            (c.coin.reserved, c.coin.mixing_held) = (true, true);
            c
        };
        let pays = |coins: Vec<MixViewCoin>, conversions: bool| {
            let view = view_of(coins);
            let network = dashcore::Network::Testnet;
            let step = view.pass_plan(network, &settings, Some(conversions)).step;
            match step {
                PassStep::Collateral(..) => true,
                PassStep::NotEnough | PassStep::Done => false,
                _ => panic!("a wallet without collateral"),
            }
        };
        let one = || plain(1, 150_000, A);
        let two = || vec![plain(1, 45_000, A), plain(2, 150_000, B)];
        let and = |mut coins: Vec<MixViewCoin>, more: Vec<MixViewCoin>| {
            coins.extend(more);
            coins
        };
        assert!(!pays(vec![one()], false));
        assert!(pays(vec![one(), small(3, false)], false));
        assert!(!pays(vec![one(), in_a_session(3)], false), "it ends first");
        assert!(!pays(vec![one(), locked(3)], false));
        assert!(!pays(vec![one(), small(3, true)], false));

        assert!(pays(two(), false));
        assert!(pays(and(two(), (3..12).map(locked).collect()), false));
        assert!(!pays(and(two(), (3..13).map(locked).collect()), false));

        // 0.5 of 2 DASH is still to be mixed: a coin of 0.1 fits, one of 10 doesn't.
        let mixed = |n: u8| (n..n + 15).map(|n| coin(n, DENOMINATIONS[2], true, 4, true, C));
        let unfinished = |value| coin(3, value, true, 1, false, C);
        let some = |more| and(and(vec![one()], mixed(20).collect()), vec![more]);
        assert!(pays(some(unfinished(DENOMINATIONS[2])), false));
        assert!(!pays(some(unfinished(DENOMINATIONS[0])), false));
        // Everything is mixed.
        let all: Vec<MixViewCoin> = (20..)
            .zip([DENOMINATIONS[1]; 2])
            .map(|(n, v)| coin(n, v, true, 4, true, C))
            .collect();
        assert!(!pays(and(vec![one()], all), false));
    }

    /// Ten of 20 coins of 0.001 wait for a conversion at a goal of 40; where the
    /// collateral has to take one of them, the 19 that are left wait for none.
    #[test]
    fn a_collateral_that_ends_its_conversion_is_not_paid_for() {
        let settings = CoinJoinSettings {
            denoms_goal: 40,
            denoms_hard_cap: 40,
            ..CoinJoinSettings::default()
        };
        let pays = |mixed: u8, plain: Option<u64>, v24: bool| {
            let mut coins: Vec<MixViewCoin> = (1..=mixed)
                .map(|n| {
                    let mut c = coin(n, SMALLEST_DENOMINATION, true, 4, true, C);
                    let script =
                        ScriptBuf::new_p2pkh(&dashcore::PubkeyHash::from_byte_array([n; 20]));
                    c.coin.utxo.address =
                        Address::from_script(&script, dashcore::Network::Testnet).unwrap();
                    c
                })
                .collect();
            let none = rounds::ROUNDS_NOT_DENOMINATED;
            coins.extend(plain.map(|value| coin(99, value, false, none, false, A)));
            let view = view_of(coins);
            let step = view
                .pass_plan(dashcore::Network::Testnet, &settings, Some(v24))
                .step;
            matches!(step, PassStep::Collateral(..))
        };
        assert!(!pays(20, None, true));
        assert!(pays(21, None, true));
        assert!(pays(20, Some(50_000), true));
        assert!(!pays(19, Some(50_000), true));
        assert!(!pays(21, None, false));
    }

    /// The wallet has as many of the four small denominations as it may, all mixed, and
    /// 0.89 of 12 DASH to go: the only one it could still make, of 10 DASH, is more than
    /// any queue would take, so its fee is not paid. With room for a smaller one it is.
    #[test]
    fn denominations_are_made_only_where_one_can_be_mixed() {
        let settings = CoinJoinSettings {
            denoms_goal: 10,
            denoms_hard_cap: 10,
            target_amount_dash: 12,
            ..CoinJoinSettings::default()
        };
        let made = |stock: [usize; 4], unfinished: bool| {
            let none = rounds::ROUNDS_NOT_DENOMINATED;
            let mut coins = vec![coin(99, 11 * DASH, false, none, false, A)];
            if unfinished {
                coins.push(coin(97, SMALLEST_DENOMINATION, true, 1, false, C));
                coins.push(coin(98, 40_000, true, none, false, C));
            }
            let values = (DENOMINATIONS[1..].iter().zip(stock))
                .flat_map(|(value, n)| std::iter::repeat_n(*value, n));
            coins.extend((1..).zip(values).map(|(n, v)| coin(n, v, true, 4, true, C)));
            let view = view_of(coins);
            let plan = view.pass_plan(dashcore::Network::Testnet, &settings, None);
            match plan.step {
                PassStep::Denominate(_, plan) => Some(plan.outputs),
                PassStep::NotEnough => {
                    assert!(!unfinished);
                    None
                }
                PassStep::Mix => {
                    assert!(unfinished, "nothing else to mix");
                    None
                }
                _ => panic!("neither"),
            }
        };
        let full = [10; 4];
        assert_eq!(made(full, false), None);
        assert!(
            made([10, 10, 10, 9], false)
                .unwrap()
                .contains(&SMALLEST_DENOMINATION)
        );
        assert_eq!(made(full, true), None, "only the old coin can be mixed");
        let another = made([10, 10, 9, 10], true).unwrap();
        assert!(another.contains(&DENOMINATIONS[3]), "{another:?}");
    }

    /// For random wallets with few coins of each denomination allowed: denominations are
    /// made only where one of them can be mixed after everything that was there is, and
    /// wherever that is so.
    #[test]
    fn a_denomination_that_is_paid_for_can_be_mixed_in_the_end() {
        let network = dashcore::Network::Testnet;
        let none = rounds::ROUNDS_NOT_DENOMINATED;
        let mut seed = 5u64;
        let mut next = |below: u64| {
            seed = (seed.wrapping_mul(6_364_136_223_846_793_005)).wrapping_add(1);
            (seed >> 33) % below
        };
        let mut met = [0; 4];
        let mut walked = [0; 3];
        for wallet in 0..6_000 {
            // Half of them have all they may of the smaller ones, and little to go.
            let full = next(2) == 0;
            let goal = 1 + next(4) as u32;
            let cap = goal + next(3) as u32;
            let settings = CoinJoinSettings {
                denoms_goal: goal,
                denoms_hard_cap: cap,
                target_amount_dash: if full {
                    cap * 10 / 9 + 1
                } else {
                    2 + next(12) as u32
                },
                ..CoinJoinSettings::default()
            };
            let all_mixed = next(3) == 0;
            let dash = if full {
                11
            } else {
                [0, 1, 1, 10, 20][next(5) as usize]
            } * DASH;
            let plain = 200_000 + dash + next(DASH);
            let mut coins = vec![
                coin(200, plain, false, none, false, A),
                coin(201, 40_000, true, none, false, C),
            ];
            let mut n = 1;
            for value in DENOMINATIONS {
                let count = match full {
                    true if value == DENOMINATIONS[0] => 0,
                    true => u64::from(cap) - next(8) / 7,
                    false => next(6),
                };
                for _ in 0..count {
                    let mixed = all_mixed || next(4) > 0;
                    let rounds = if mixed { 4 } else { 1 };
                    coins.push(coin(n, value, true, rounds, mixed, C));
                    n += 1;
                }
            }
            let view = view_of(coins);
            let (_, to_denominate) = mixing_amounts(view.balances, target_duffs(&settings));
            if to_denominate <= 0 {
                continue;
            }
            // Whether a queue takes one of `plan`'s coins once all others are mixed.
            let in_the_end = |plan: &TxPlan| {
                let mut coins: Vec<MixViewCoin> = (view.coins[1..].iter().cloned())
                    .map(|mut c| {
                        if c.to_mix() {
                            (c.rounds, c.fully_mixed) = (4, true);
                        }
                        c
                    })
                    .collect();
                let new = plan.outputs.iter().filter(|v| is_denominated(**v));
                coins.extend(
                    (100..)
                        .zip(new)
                        .map(|(n, v)| coin(n, *v, true, 0, false, C)),
                );
                let then = view_of(coins);
                let (needs, _) = mixing_amounts(then.balances, target_duffs(&settings));
                let ready = DENOMINATIONS.iter().flat_map(|d| then.ready_to_mix(*d));
                let values: Vec<u64> = ready.map(|c| c.value).collect();
                needs > 0 && select_denominated_amounts(&values, needs as u64).is_some()
            };
            let could = planner::plan_denominations(
                &tally_of(&[&view.coins[0]]),
                to_denominate,
                false,
                view.denom_counts(),
                settings.denoms_goal,
                settings.denoms_hard_cap,
                FEE_PER_KB,
            );
            let old = view.coins.iter().any(MixViewCoin::to_mix);
            match view.pass_plan(network, &settings, None).step {
                PassStep::Denominate(_, plan) => {
                    assert!(in_the_end(&plan), "paid for nothing: {plan:?}");
                    met[usize::from(old)] += 1;
                }
                _ => {
                    let Some(could) = could else { continue };
                    assert!(!in_the_end(&could), "it could have gone on: {could:?}");
                    met[2 + usize::from(old)] += 1;
                }
            }
            if wallet % 10 > 0 {
                continue;
            }
            // Its passes, each queue finishing a coin and some taking the collateral,
            // come to an end that isn't "mixing".
            let (mut view, mut steps) = (view, 0u32);
            let end = loop {
                steps += 1;
                assert!(steps < 500, "it goes on for ever");
                let (needs, _) = mixing_amounts(view.balances, target_duffs(&settings));
                let mut coins = match view.pass_plan(network, &settings, None).step {
                    PassStep::Denominate(spent, plan) | PassStep::Collateral(spent, plan) => {
                        view.after(network, &spent, &plan).coins
                    }
                    PassStep::Mix => {
                        let amounts = view.amounts_to_mix(needs).expect("something to mix");
                        let amount = amounts.iter().nth(next(amounts.len() as u64) as usize);
                        let mut coins = view.coins.clone();
                        let mixed = |c: &&mut MixViewCoin| c.to_mix() && Some(&c.value()) == amount;
                        let mixed = coins.iter_mut().find(mixed).unwrap();
                        (mixed.rounds, mixed.fully_mixed) = (4, true);
                        if next(8) == 0 {
                            coins.retain(|c| !c.collateral());
                        }
                        coins
                    }
                    PassStep::Wait => panic!("nothing is on its way"),
                    PassStep::Done => break 0,
                    PassStep::NotEnough => break 1,
                    PassStep::NoCoins => break 2,
                };
                for (at, c) in coins.iter_mut().enumerate() {
                    let id = Txid::from_byte_array([(at % 250) as u8; 32]);
                    c.coin.utxo.outpoint = OutPoint::new(id, at as u32);
                }
                view = view_of(coins);
            };
            walked[end] += 1;
        }
        assert!(met.iter().all(|n| *n > 20), "each is met: {met:?}");
        assert!(walked.iter().all(|n| *n > 5), "each end is met: {walked:?}");
    }

    /// The coins held after mixing and the others go back to the wallet in a transaction
    /// each, which each have a fee.
    #[test]
    fn what_arrives_from_coinjoin_has_the_fees_of_both_returns() {
        let free = coin(1, SMALLEST_DENOMINATION, true, 1, false, C);
        let mut held = coin(2, 40_000, true, rounds::ROUNDS_NOT_DENOMINATED, false, C);
        let arrives = |coins: &[&MixViewCoin]| {
            view_of(coins.iter().map(|c| (*c).clone()).collect())
                .balances
                .coinjoin_arrives
        };
        let together = arrives(&[&free, &held]);
        held.coin.reserved = true;
        held.coin.coinjoin_handoff = Some(CoinJoinHandoff::Legacy);
        assert_eq!(
            arrives(&[&free, &held]),
            arrives(&[&free]) + arrives(&[&held])
        );
        assert_eq!(arrives(&[&free, &held]), 71_801);
        assert_eq!(together, 91_101);
    }

    /// Goal 10 (gap 5): ten fully mixed 0.01 coins and no 0.1 promote (ten
    /// 0.001 coins keep them from being demoted); one locked, nine are left
    /// and nothing does. Without V24 nothing does either.
    #[test]
    fn a_promotion_needs_v24_and_ten_free_fully_mixed_coins() {
        let small = DENOMINATIONS[3];
        let mut coins: Vec<MixViewCoin> =
            (1..=10).map(|n| coin(n, small, true, 4, true, C)).collect();
        coins.extend((11..=20).map(|n| coin(n, DENOMINATIONS[4], true, 1, false, C)));
        let view = view_of(coins);
        assert!(
            view.rebalance_plan(&crate::DashNetwork::Testnet, 10, false)
                .is_empty()
        );
        let plan = view.rebalance_plan(&crate::DashNetwork::Testnet, 10, true);
        assert_eq!(plan.len(), 1);
        let (r, inputs) = &plan[0];
        assert_eq!(
            *r,
            Rebalance {
                denom: 8,
                kind: rebalance::RebalanceKind::Promotion
            }
        );
        let mut picked: Vec<OutPoint> = inputs.iter().map(|c| c.outpoint).collect();
        picked.sort();
        let mut all: Vec<OutPoint> = view.coins[..10]
            .iter()
            .map(|c| c.coin.utxo.outpoint)
            .collect();
        all.sort();
        assert_eq!(picked, all);

        let mut locked = view.clone();
        locked.coins[0].coin.reserved = true;
        assert!(
            locked
                .rebalance_plan(&crate::DashNetwork::Testnet, 10, true)
                .is_empty()
        );
        let mut one_short = view.clone();
        one_short.coins[0].fully_mixed = false;
        assert!(
            one_short
                .rebalance_plan(&crate::DashNetwork::Testnet, 10, true)
                .is_empty()
        );
    }

    /// Six 1 DASH coins (deficit 4) and no 0.1 (deficit 10 > 4 + 5): the
    /// fully mixed one is split, the others are not spent.
    #[test]
    fn a_demotion_spends_one_fully_mixed_coin() {
        let large = DENOMINATIONS[1];
        let mut coins: Vec<MixViewCoin> =
            (1..=5).map(|n| coin(n, large, true, 1, false, C)).collect();
        coins.push(coin(6, large, true, 4, true, C));
        let view = view_of(coins);
        assert!(
            view.rebalance_plan(&crate::DashNetwork::Testnet, 10, false)
                .is_empty()
        );
        let plan = view.rebalance_plan(&crate::DashNetwork::Testnet, 10, true);
        assert_eq!(plan.len(), 1);
        let (r, inputs) = &plan[0];
        assert_eq!(r.kind, rebalance::RebalanceKind::Demotion);
        assert_eq!(r.denom, 4);
        assert_eq!(inputs.len(), 1);
        assert_eq!(inputs[0].outpoint, view.coins[5].coin.utxo.outpoint);

        let mut unconfirmed = view.clone();
        unconfirmed.coins[5].coin.utxo.is_confirmed = false;
        assert!(
            unconfirmed
                .rebalance_plan(&crate::DashNetwork::Testnet, 10, true)
                .is_empty()
        );
    }

    /// Ten free, confirmed, fully mixed 0.01 coins on the CoinJoin account,
    /// beside ten 0.01 coins each that are not fully mixed, locked,
    /// unconfirmed, or a BIP44 denomination: only the ten are counted as
    /// fully mixed spendable, and only they are ever a conversion's input.
    #[test]
    fn rebalance_inputs_are_only_free_final_fully_mixed_coinjoin_coins() {
        let small = DENOMINATIONS[3];
        let mut coins: Vec<MixViewCoin> =
            (1..=10).map(|n| coin(n, small, true, 4, true, C)).collect();
        coins.extend((11..=20).map(|n| coin(n, small, true, 1, false, C)));
        coins.extend((21..=30).map(|n| {
            let mut c = coin(n, small, true, 4, true, C);
            c.coin.user_locked = true;
            c
        }));
        coins.extend((31..=40).map(|n| {
            let mut c = coin(n, small, true, 4, true, C);
            c.coin.utxo.is_confirmed = false;
            c
        }));
        coins.extend((41..=50).map(|n| {
            let mut c = coin(n, small, false, 4, true, C);
            c.coin.counted_denomination = true;
            c
        }));
        let view = view_of(coins);
        let good: HashSet<OutPoint> = view.coins[..10]
            .iter()
            .map(|c| c.coin.utxo.outpoint)
            .collect();

        let counts = view.rebalance_counts();
        assert_eq!(counts.total[3], 30);
        assert_eq!(counts.fully_mixed[3], 20);

        let plan = view.rebalance_plan(&crate::DashNetwork::Testnet, 10, true);
        assert!(plan.iter().any(|(r, inputs)| r.denom == 8
            && r.kind == rebalance::RebalanceKind::Promotion
            && inputs.len() == 10));
        for (r, inputs) in &plan {
            for c in inputs {
                assert!(good.contains(&c.outpoint), "{r:?} spends {:?}", c.outpoint);
            }
        }
    }
}
