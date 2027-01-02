//! Two-step payments from the Shielded or Platform balance to a Dash
//! address: step 1 moves the funds to one of the wallet's own fresh Core
//! receiving addresses, step 2 pays the recipient from the Dash wallet as an
//! ordinary Core payment.
//!
//! The route is a durable record in the wallet's settings scope
//! (`send-route:<id>`, JSON), written before step 1 is handed off. Step 1 is
//! the existing move (`DashPay::move_to_core`) or unshield
//! (`DashPay::unshield_to_core`), each with its own journal; the record notes
//! its outcome. Step 2 is a draft sent with [`TxDraft::broadcast_invoice`]
//! under the route's key: the binding is written in the same durable write as
//! the payment's sent mark, before the network hand-off, and a second
//! transaction for the same key can never be marked sent. So the recipient is
//! paid at most once, across any restart.
//!
//! The state is derived on every read:
//! - a binding for the route's key: what is known of the bound payment, and
//!   never a second one: [`RouteState::Sent`] once the network took it, or
//!   has it in a block or locked; [`RouteState::Sending`] while it is handed
//!   over; [`RouteState::Unknown`] when that ended without an answer, also
//!   with the app; [`RouteState::Cancelled`] with the funds moved when it was
//!   abandoned or can never confirm (below). The answer is kept beside the
//!   record ([`super::route_more`]);
//! - cancelled: [`RouteState::Cancelled`] (step 2 never runs);
//! - step 1 refused, failed at its source, or recorded with no evidence of
//!   it at the source and no funds at the address while no call runs:
//!   [`RouteState::NotMoved`];
//! - funds spendable at the route's address and trusted (confirmed or
//!   InstantSend-locked, not reserved, not locked by the user), now or at an
//!   earlier read: [`RouteState::Ready`];
//! - step 1's payout seen at the address before a block mines it, carrying
//!   a Platform quorum's signature ([`super::payout`]) and covering the
//!   payment and its fee on its own: [`RouteState::Ready`] too, so step 2
//!   does not wait for a block;
//! - otherwise [`RouteState::Moving`].
//!
//! Step 2 spends the coins at the route's address whole when they cover the
//! payment: the recipient gets exactly the amount and the rest, at most the
//! fee step 1 moved for it, is the network fee. No change comes back, so the
//! route leaves no small coin behind.
//!
//! A step 2 that spent a payout in no block can lose it: a version 1
//! payout a block did not mine within its window is signed again by Platform
//! under another txid, and the funds reach the route's address with that
//! one. The route reads its step 2 in the wallet's history at every read.
//! Once the payout it spends is in no block and past its window, the
//! recipient was not paid and never will be by this route, which says so
//! and is noted `unpaid`. A dismissed route whose step 2 is in no block yet
//! is kept, out of the views (`left`), so that this can still be told: its
//! record goes once step 2 is in a block or InstantSend-locked.
//!
//! Facts that must hold whatever happens later are noted on the record:
//! - the funds arrived, at the first read that sees them trusted (spending
//!   them from the Dash wallet does not take the route back to Moving). A
//!   payout in no block is never noted: its signature is checked at every
//!   read, so a restart or a quorum SPV no longer verifies takes the route
//!   back to Moving until the block;
//! - step 2 can never confirm, at the first read that sees it (taken back
//!   if the wallet later sees that it can);
//! - step 1 moved nothing, at the first read where its source says the move
//!   failed for good, and when a new route starts beside a route that reads
//!   as not moved: funds that reach the old route's address later never
//!   ready it, so a route given up for a new one can never pay too.
//!
//! Step 2 runs on its own once the route is ready (one click: the user's
//! Start is the consent), through [`NetworkSession::route_finish`], the same
//! call Finish makes. A route is armed for it when Start records it, and
//! every open route is armed again when the vault is fully unlocked; after a
//! restart nothing is armed until that unlock. [`NetworkSession::
//! route_auto_finish`] runs one pass: it signs only while the vault is fully
//! unlocked (or unencrypted) and the wallet does not ask for the passphrase
//! for every payment, under a credential-free `Payment` grant the vault issues
//! by its own rules. Each armed route gets one attempt per arming; a refused
//! one is kept for the card, which offers Finish.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use dashcore::hashes::sha256;
use serde::{Deserialize, Serialize};

use super::payout::PayoutSignature;
use super::route_more::{self, Answer, By, RouteMore};
use super::{Asks, FeeMode, Recipient, SendFailure, TxDraft, validate_recipients};
use crate::coins::{CoinFilter, CoinInfo};
use crate::hand_over::Again;
use crate::platform::abandoned_payment::{self, To};
use crate::platform::{
    BudgetPurpose, ContactError, FlowKind, ShieldedError, Waiting, lease::Lease,
};
use crate::session::NetworkSession;
use crate::{EngineError, PlatformChange, WalletId};
use dashcore::sml::llmq_type::network::NetworkLLMQExt;
use dashcore::{OutPoint, Txid};
use dw_vault::{Credential, GrantPurpose, LockState, VaultError};

/// Settings key prefix of a route record in its wallet's scope.
pub(crate) const ROUTE_PREFIX: &str = "send-route:";

/// What step 2's fee is quoted at before its coins exist: a payment of two
/// inputs, where step 1 pays one coin.
pub const ROUTE_STEP2_FEE_BYTES: u64 = 400;

/// Step 2's quoted fee: [`ROUTE_STEP2_FEE_BYTES`] at the recommended rate.
/// Step 1 moves it on top of the amount, and step 2 pays all of it when it
/// spends step 1's coin whole.
pub fn route_step2_fee() -> u64 {
    super::RECOMMENDED_FEE_PER_KB * ROUTE_STEP2_FEE_BYTES / 1000
}

/// Which balance step 1 moves from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RouteSource {
    Shielded,
    Platform,
}

/// What the record knows of step 1.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum RouteStep1 {
    /// The route was recorded before step 1 was handed off; its outcome was
    /// not noted (it is running, or the app stopped meanwhile).
    Recorded,
    /// Step 1 went out (done or pending at its source); `reference` is the
    /// source's id of it when it gave one.
    Sent { reference: Option<String> },
    /// Step 1 was refused before anything was signed: nothing moved.
    Refused { code: String },
}

/// The durable record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteRecord {
    pub id: String,
    pub source: RouteSource,
    /// The Dash address step 2 pays.
    pub recipient: String,
    /// What step 2 pays the recipient, exactly.
    pub amount_duffs: u64,
    /// Step 2's fee rate, duffs per 1000 bytes.
    pub fee_per_kb: u64,
    /// The wallet's own fresh receiving address step 1 pays.
    pub own_address: String,
    /// What step 1 takes from the source, and its fee (credits).
    pub step1_credits: String,
    pub step1_fee_credits: String,
    /// What step 1's quote said reaches the Dash wallet.
    pub step1_expected_duffs: u64,
    /// Step 2's quoted fee, paid from the Dash wallet out of what step 1 moved.
    pub step2_fee_duffs: u64,
    pub created_at: u64,
    pub step1: RouteStep1,
    pub cancelled: bool,
    /// A read saw step 1's funds spendable at the address.
    #[serde(default)]
    pub arrived: bool,
    /// Start told the user step 2 runs on its own. Records from before
    /// the automatic step 2, or started while it was off, wait for Finish.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto: bool,
    /// A read saw that step 2 can never confirm ([`Step2::Dead`]): the
    /// recipient was not paid, and what step 1 moved stays in the Dash
    /// wallet. Noted: an Abandon may take the transactions out of sight.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unpaid: bool,
    /// Dismissed while step 2 was in no block yet: kept out of the views
    /// until step 2 is final, when the record goes, or can never confirm,
    /// when the route shows again as not paid.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub left: bool,
}

/// A route as the caller plans it from step 1's quote.
#[derive(Clone, PartialEq, Eq)]
pub struct RoutePlan {
    pub spend_grant: Option<String>,
    pub source: RouteSource,
    pub recipient: String,
    pub amount_duffs: u64,
    pub own_address: String,
    pub step1_credits: String,
    pub step1_fee_credits: String,
    pub step1_expected_duffs: u64,
    /// The confirm sheet the user started from said step 2 runs on its
    /// own. Start records consent only when this is set and the wallet's
    /// settings agree; a note that said Finish sends it is never upgraded.
    pub auto: bool,
    /// The abandoned payments to the recipient that the user was warned of,
    /// by txid.
    pub accept_earlier: Vec<String>,
}

/// Whether step 1's source holds a record of a move to the route's address:
/// the sources record a move before they sign it, so `NotSeen` means it
/// was never signed. `Failed`: every such record failed and can no longer
/// land. `Unknown`: the source could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step1Evidence {
    Seen,
    NotSeen,
    Failed,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RouteState {
    /// Step 1 is, or may be, on its way to the Dash wallet.
    Moving,
    /// Step 1's funds are spendable in the Dash wallet: step 2 may run.
    Ready,
    /// The network took step 2, or has it in a block or InstantSend-locked:
    /// never again.
    Sent { txid: String },
    /// Step 2 is being handed over, or an earlier version sent it and too few
    /// blocks were read since to say anything of it.
    Sending { txid: String },
    /// Step 2 was marked sent, and no answer says that the network took it.
    /// It stays the only transaction this route pays with. `held`: the wallet
    /// still has it and its coins, so it can be handed over again.
    Unknown { txid: String, held: bool },
    /// Step 1 was refused or never signed: nothing moved.
    NotMoved,
    /// Cancelled: step 2 never runs. `moved`: step 1 went out, or may have,
    /// so its funds are (or will be) in the Dash wallet.
    Cancelled { moved: bool },
}

impl RouteState {
    /// Still to finish or cancel.
    pub fn open(&self) -> bool {
        matches!(self, RouteState::Moving | RouteState::Ready)
    }

    fn reason(&self) -> &'static str {
        match self {
            RouteState::Moving => "moving",
            RouteState::Ready => "ready",
            RouteState::Sent { .. } | RouteState::Sending { .. } => "sent",
            RouteState::Unknown { .. } => "unsure",
            RouteState::NotMoved => "notMoved",
            RouteState::Cancelled { .. } => "cancelled",
        }
    }
}

/// Why the automatic step 2 of a route did not pay: the refusal Finish
/// would have met.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RouteAutoRefusal {
    Send(SendFailure),
    Contact(ContactError),
    Vault(VaultError),
    Other(String),
}

impl RouteAutoRefusal {
    fn of(e: &EngineError) -> Self {
        match e {
            EngineError::Send(f) => Self::Send(f.clone()),
            EngineError::Contact(e) => Self::Contact(e.clone()),
            EngineError::Vault(v) => Self::Vault(v.clone()),
            other => Self::Other(other.to_string()),
        }
    }

    /// The refusal as the error Finish returns.
    pub fn error(&self) -> EngineError {
        match self {
            Self::Send(f) => EngineError::Send(f.clone()),
            Self::Contact(e) => EngineError::Contact(e.clone()),
            Self::Vault(v) => EngineError::Vault(v.clone()),
            Self::Other(s) => EngineError::Internal(s.clone()),
        }
    }
}

/// Whether step 2 runs on its own when the route is ready.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RouteAuto {
    /// It does not: the route was not armed in this session (a restart
    /// before the next full unlock), or the wallet asks for the passphrase
    /// for every payment. Finish sends it.
    Off,
    /// It does, once the funds are ready and the vault is fully unlocked, or
    /// it is being sent now, by itself or by Finish.
    Armed,
    AwaitingPassphrase,
    /// Its attempt was refused; Finish may still send it.
    Refused(RouteAutoRefusal),
}

/// Tests: whether the quorum of a public key signed a payout.
#[cfg(test)]
pub(crate) type PayoutCheck = fn(&PayoutSignature, [u8; 48]) -> bool;

/// A route's key in the session's automatic step 2 state.
type AutoKey = (WalletId, String);

/// The session's automatic step 2 (one click), in memory only: a restart
/// arms nothing until the vault is fully unlocked.
#[derive(Default)]
pub(crate) struct RouteAutoRuntime {
    /// Each route's approved payment: its recipient, amount, lease and the
    /// vault grant that lease was redeemed from.
    payments: Mutex<HashMap<AutoKey, (String, u64, Lease, String)>>,
    /// Routes whose ready funds step 2 sends without Finish.
    armed: Mutex<HashSet<AutoKey>>,
    /// The refusal of a route's last automatic attempt.
    refused: Mutex<HashMap<AutoKey, RouteAutoRefusal>>,
    /// The vault was fully unlocked since the last pass: the next one arms
    /// every open route.
    unlocked: AtomicBool,
    /// A pass is arming every open route after a full unlock.
    rearming: AtomicBool,
    /// One pass at a time; `again`: a pass was asked for while one ran.
    pass: tokio::sync::Mutex<()>,
    again: AtomicBool,
    /// The routes whose automatic attempt ended for want of a peer.
    rests: Mutex<HashMap<AutoKey, Rest>>,
    /// Since when a route's automatic step 2 waits for the answer of another
    /// payment to its recipient ([`NetworkSession::route_awaits_answer`]).
    awaits: Mutex<HashMap<AutoKey, Instant>>,
    /// A pass runs: [`Passing`] holds it.
    passing: AtomicBool,
    /// The attempts at a step 2 that run now.
    pub(super) attempts: Mutex<Vec<Arc<Attempt>>>,
    /// Routes whose step 2 is being handed over now.
    handing: Mutex<HashSet<AutoKey>>,
    /// How many Cancels of a route wait until another payment is sent.
    cancelling: Mutex<HashMap<AutoKey, usize>>,
    /// The step 2 transactions handed over since this session opened. Locked inside
    /// [`crate::platform::abandoned_payment::Answers::unless_ended`] or alone, and never
    /// through a write.
    handed: Mutex<HashMap<Txid, Handed>>,
    /// Tests: stands in for the quorum signature check of a payout (the
    /// wallet holds no BLS secret to sign a test payout with).
    #[cfg(test)]
    pub(crate) payout_check: Mutex<Option<PayoutCheck>>,
    /// Tests: the broadcaster of the automatic step 2's draft.
    #[cfg(test)]
    pub(crate) broadcaster: Mutex<Option<Arc<dyn super::TestBroadcaster>>>,
    /// Tests: holds the next automatic step 2 after its grant, before
    /// Finish's call (reached, release).
    #[cfg(test)]
    #[allow(clippy::type_complexity)]
    pub(crate) before_finish: Mutex<
        Option<(
            std::sync::mpsc::Sender<()>,
            tokio::sync::oneshot::Receiver<()>,
        )>,
    >,
    /// Tests: holds the next [`NetworkSession::route_finish`] after its
    /// draft, before `route_send` takes the route lock (reached, release).
    #[cfg(test)]
    #[allow(clippy::type_complexity)]
    pub(crate) before_send: Mutex<
        Option<(
            std::sync::mpsc::Sender<()>,
            tokio::sync::oneshot::Receiver<()>,
        )>,
    >,
    /// Tests: holds the next route that the user is asked about before it stops
    /// (reached, release).
    #[cfg(test)]
    #[allow(clippy::type_complexity)]
    pub(crate) before_stop: Mutex<
        Option<(
            std::sync::mpsc::Sender<()>,
            tokio::sync::oneshot::Receiver<()>,
        )>,
    >,
    /// Tests: how long a payment that was handed over is being sent at most.
    #[cfg(test)]
    pub(crate) answers: Mutex<Option<Duration>>,
    /// Tests: holds the next Cancel of a payment without an answer between its
    /// first look and its wait (reached, release).
    #[cfg(test)]
    #[allow(clippy::type_complexity)]
    pub(crate) cancel_looked: Mutex<
        Option<(
            std::sync::mpsc::Sender<()>,
            tokio::sync::oneshot::Receiver<()>,
        )>,
    >,
    /// Tests: holds the next Resume between its look and what it notes (reached,
    /// release).
    #[cfg(test)]
    #[allow(clippy::type_complexity)]
    pub(crate) resume_looked: Mutex<
        Option<(
            std::sync::mpsc::Sender<()>,
            tokio::sync::oneshot::Receiver<()>,
        )>,
    >,
    /// Tests: how many of the network's answers the app is through with.
    #[cfg(test)]
    pub(crate) through: std::sync::atomic::AtomicUsize,
    /// Tests: how many reads and sends were in line for the route lock.
    #[cfg(test)]
    pub(crate) in_line: std::sync::atomic::AtomicUsize,
    /// Tests: told when the next Cancel waits for the route lock.
    #[cfg(test)]
    pub(crate) cancel_waits: Mutex<Option<std::sync::mpsc::Sender<()>>>,
}

impl RouteAutoRuntime {
    pub(super) fn payment(&self, wallet: WalletId, record: &RouteRecord) -> Option<Lease> {
        let mut payments = self.payments.lock().unwrap();
        let key = (wallet, record.id.clone());
        let (recipient, amount, lease, _) = payments.get(&key)?;
        if *recipient == record.recipient && *amount == record.amount_duffs && lease.can_sign() {
            return Some(lease.clone());
        }
        payments.remove(&key);
        None
    }

    /// How long a payment that was handed over is being sent at most.
    fn answers(&self) -> Duration {
        #[cfg(test)]
        let wait = self.answers.lock().unwrap().unwrap_or(ANSWERS);
        #[cfg(not(test))]
        let wait = ANSWERS;
        wait
    }

    /// A wallet is removed: nobody waits for its payments any more.
    pub(crate) fn forget_wallet(&self, wallet: WalletId) {
        self.handed.lock().unwrap().retain(|_, handed| {
            let stays = handed.of.0 != wallet;
            if !stays {
                handed.heard.notify_one();
            }
            stays
        });
    }

    /// Whether Resume of `txid` waits for its answer.
    #[cfg(test)]
    pub(crate) fn resume_waits(&self, txid: &Txid) -> bool {
        let handed = self.handed.lock().unwrap();
        (handed.get(txid)).is_some_and(|handed| Arc::strong_count(&handed.heard) > 1)
    }

    /// Whether an answer of the network's is kept for the hand-over of `txid`.
    #[cfg(test)]
    pub(crate) fn is_accepted(&self, txid: &Txid) -> bool {
        let handed = self.handed.lock().unwrap();
        (handed.get(txid)).is_some_and(|handed| handed.accepted.is_some())
    }

    fn arm(&self, key: AutoKey) {
        self.refused.lock().unwrap().remove(&key);
        self.rests.lock().unwrap().remove(&key);
        self.armed.lock().unwrap().insert(key);
    }

    /// Ends the route's automatic step 2: it was sent, cancelled or ended.
    fn forget(&self, key: &AutoKey) {
        self.payments.lock().unwrap().remove(key);
        self.armed.lock().unwrap().remove(key);
        self.refused.lock().unwrap().remove(key);
        self.rests.lock().unwrap().remove(key);
        self.awaits.lock().unwrap().remove(key);
    }

    /// Whether the route's last attempt ended for want of a peer just now and
    /// nothing changed since it began: what the attempt itself changed says
    /// nothing of a peer.
    fn rests(&self, key: &AutoKey, seen: &Seen) -> bool {
        let rests = self.rests.lock().unwrap();
        (rests.get(key)).is_some_and(|rest| rest.seen == *seen && Instant::now() < rest.until)
    }

    /// Notes what came of an attempt that began when `seen` was so.
    fn note_rest(&self, key: &AutoKey, seen: Seen, outcome: &Result<RouteView, EngineError>) {
        let mut rests = self.rests.lock().unwrap();
        match outcome {
            Err(EngineError::Send(SendFailure::NoPeers)) => {
                let until = Instant::now() + ROUTE_REST;
                rests.insert(key.clone(), Rest { seen, until });
            }
            _ => drop(rests.remove(key)),
        }
    }

    /// A full unlock was noted and the pass that arms open routes has not
    /// armed them yet. That pass may still forget a route it reads short of
    /// its amount, or keep a refusal for it.
    fn rearm_pending(&self) -> bool {
        self.unlocked.load(Ordering::SeqCst) || self.rearming.load(Ordering::SeqCst)
    }

    fn state(&self, key: &AutoKey) -> RouteAuto {
        if let Some(r) = self.refused.lock().unwrap().get(key) {
            return RouteAuto::Refused(r.clone());
        }
        match self.armed.lock().unwrap().contains(key) {
            true => RouteAuto::Armed,
            false => RouteAuto::Off,
        }
    }
}

/// A step 2 handed to the network.
struct Handed {
    of: AutoKey,
    /// When the hand-off began ([`crate::platform::abandoned_payment::Answers::now`]).
    since: u64,
    /// When the network's answer came that it took it, also one after the hand-off ended
    /// without.
    accepted: Option<u64>,
    heard: Arc<tokio::sync::Notify>,
}

/// How long a route rests after an automatic attempt that found no peer, unless
/// something changes. A read wakes no pass either so soon after the last.
pub const ROUTE_REST: Duration = Duration::from_secs(5);

/// What can have a payment sent that no peer took: a peer that came since, a
/// block, a coin.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Seen {
    peer_arrivals: u64,
    height: Option<u32>,
    /// Each coin with its block and whether it is InstantSend-locked.
    coins: Vec<(OutPoint, Option<u32>, bool)>,
}

/// An automatic attempt that ended for want of a peer.
struct Rest {
    /// From before it began.
    seen: Seen,
    until: Instant,
}

/// An attempt at a route's step 2.
pub(super) struct Attempt {
    of: AutoKey,
    /// The vault's when it began: once another, its approval is gone.
    epoch: u64,
}

/// Holds an [`Attempt`] as running until dropped. The host reads the routes
/// again at both ends: not by a history change, which would start the next
/// automatic pass.
struct Attempting(std::sync::Weak<NetworkSession>, Arc<Attempt>);

impl Attempting {
    fn of(session: &Arc<NetworkSession>, of: AutoKey, epoch: u64) -> Self {
        let wallet = of.0;
        let attempt = Arc::new(Attempt { of, epoch });
        (session.route_auto.attempts.lock().unwrap()).push(Arc::clone(&attempt));
        (session.hub.pump).mark_platform(wallet, [PlatformChange::PlatformAddresses]);
        Self(Arc::downgrade(session), attempt)
    }
}

impl Drop for Attempting {
    fn drop(&mut self) {
        if let Some(session) = self.0.upgrade() {
            let mut attempts = session.route_auto.attempts.lock().unwrap();
            attempts.retain(|attempt| !Arc::ptr_eq(attempt, &self.1));
            drop(attempts);
            (session.hub.pump).mark_platform(self.1.of.0, [PlatformChange::PlatformAddresses]);
        }
    }
}

/// Holds an automatic pass as running until dropped.
struct Passing<'a>(&'a AtomicBool);

impl<'a> Passing<'a> {
    fn of(passing: &'a AtomicBool) -> Self {
        passing.store(true, Ordering::SeqCst);
        Self(passing)
    }
}

impl Drop for Passing<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// Holds a route's step 2 as being handed over until dropped. The host reads the
/// routes again at both ends, as for an [`Attempting`].
struct Handing(std::sync::Weak<NetworkSession>, AutoKey);

impl Handing {
    fn of(session: &Arc<NetworkSession>, key: AutoKey) -> Self {
        (session.route_auto.handing.lock().unwrap()).insert(key.clone());
        (session.hub.pump).mark_platform(key.0, [PlatformChange::PlatformAddresses]);
        Self(Arc::downgrade(session), key)
    }
}

/// Holds a route's Cancel as waiting for another payment until dropped. The host
/// reads the routes again at both ends.
struct CancelWaits(std::sync::Weak<NetworkSession>, AutoKey);

impl CancelWaits {
    fn of(session: &Arc<NetworkSession>, key: AutoKey) -> Self {
        *(session.route_auto.cancelling.lock().unwrap())
            .entry(key.clone())
            .or_default() += 1;
        (session.hub.pump).mark_platform(key.0, [PlatformChange::PlatformAddresses]);
        Self(Arc::downgrade(session), key)
    }
}

impl Drop for CancelWaits {
    fn drop(&mut self) {
        if let Some(session) = self.0.upgrade() {
            let mut waiting = session.route_auto.cancelling.lock().unwrap();
            if let Some(waits) = waiting.get_mut(&self.1) {
                *waits -= 1;
            }
            waiting.retain(|_, waits| *waits > 0);
            drop(waiting);
            (session.hub.pump).mark_platform(self.1.0, [PlatformChange::PlatformAddresses]);
        }
    }
}

impl Drop for Handing {
    fn drop(&mut self) {
        if let Some(session) = self.0.upgrade() {
            session.route_auto.handing.lock().unwrap().remove(&self.1);
            (session.hub.pump).mark_platform(self.1.0, [PlatformChange::PlatformAddresses]);
        }
    }
}

/// An automatic step 2 refusal that a later pass may get past without the
/// user: no peers yet, or the vault locked or its window closed meanwhile.
fn waits(e: &EngineError) -> bool {
    matches!(
        e,
        EngineError::Send(SendFailure::NoPeers)
            | EngineError::Vault(
                VaultError::Locked | VaultError::MixingOnly | VaultError::CredentialRequired
            )
    )
}

/// Another payment to the recipient stands before it, which the user is asked about.
fn asks_about_another(e: &EngineError) -> bool {
    matches!(
        e,
        EngineError::Contact(ContactError::Shielded(ShieldedError::EarlierOpen { .. }))
    )
}

/// Why an automatic step 2 ended that only the user may send now.
const LEFT_TO_USER: &str = "leftToUser";

/// How often a route that waits for another payment's answer looks whether there is
/// still a peer.
const AWAITS_LOOK: Duration = Duration::from_secs(1);

/// How long the library goes on with a transaction that was handed over: a minute,
/// and its own 5 s for the word to get around. Tests say how long
/// ([`RouteAutoRuntime::answers`]).
const ANSWERS: Duration = Duration::from_secs(if cfg!(test) { 0 } else { 65 });

/// The `Payment` cap of step 2: the route's amount and room for its network
/// fee (the renderer's Finish asks for the same).
pub fn route_finish_cap(record: &RouteRecord) -> u64 {
    record.amount_duffs + (record.step2_fee_duffs * 10).max(FINISH_FEE_ROOM)
}

/// The least room step 2's grant leaves for its fee.
const FINISH_FEE_ROOM: u64 = 10_000;

/// How old the best header may be for the chain's height to count as
/// current: about a dozen blocks, half of the margin a payout in no block
/// keeps before its window ends.
const FRESH_TIP_SECS: u64 = 30 * 60;

/// Where a route's step 2 stands in the wallet's history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step2 {
    /// InstantSend-locked, or finalized by a ChainLock: the recipient is paid.
    Final,
    /// In this block: the recipient is paid, unless the block is replaced.
    Mined {
        height: u32,
        block: dashcore::BlockHash,
    },
    /// In no block yet, and everything it spends is in a block: it can
    /// confirm.
    Funded,
    /// In no block yet, and neither is a payout it spends, whose window is
    /// not known to be over.
    Pending,
    /// It is not in the wallet's history now: it could not be read, or was
    /// handed over just before and shows with the next start.
    Unread,
    /// Neither the wallet, its history read, nor its sent mark holds a copy of
    /// it.
    Gone,
    /// Another transaction spent one of its coins, in a block or
    /// InstantSend-locked: it can't be sent any more, whatever the network said
    /// of it before.
    Beaten,
    /// It was abandoned, and neither a block nor a lock has it. Or it spends
    /// a payout of Platform's that no block can mine any more:
    /// the payout's window ended in no block, on a chain a ChainLock has
    /// made final, so Platform signs the withdrawal again under another
    /// txid and this payment never confirms.
    Dead,
}

impl Step2 {
    fn paid(self) -> bool {
        matches!(self, Step2::Final | Step2::Mined { .. })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteView {
    pub record: RouteRecord,
    pub state: RouteState,
    /// Whether step 2 runs on its own.
    pub auto: RouteAuto,
    /// Spendable at the route's address now.
    pub arrived_duffs: u64,
    /// The earlier payments to the recipient that the user was warned of at
    /// Start (txids).
    pub accept_earlier: Vec<String>,
    /// Whether what the state says of step 1 (moved or not) rests on
    /// something seen: funds at the address, step 1's noted outcome, or the
    /// source's own answer. `false` while the source cannot be read, and
    /// for a route given up for a new one while its source held no record
    /// of it: a read can miss one.
    pub step1_known: bool,
    /// Cancel was chosen and waits until another payment is sent.
    pub cancel_waits: bool,
}

/// The coins at a route's address.
#[derive(Debug, Default)]
struct RouteCoins {
    /// Spendable and trusted: confirmed or InstantSend-locked.
    trusted: Vec<CoinInfo>,
    /// Spendable and in no block yet: outputs of payouts a Platform quorum
    /// signed ([`super::payout`]).
    signed: Vec<CoinInfo>,
    /// Any coin is there at all, trusted or not.
    any: bool,
}

fn sum(coins: &[CoinInfo]) -> u64 {
    coins.iter().map(|coin| coin.amount).sum()
}

impl RouteCoins {
    /// The coins step 2 spends on their own, with what they hold: every
    /// trusted and signed coin, when together they cover `needed`.
    fn own(&self, needed: impl Fn(usize) -> Option<u64>) -> Option<(Vec<&CoinInfo>, u64)> {
        let all: Vec<&CoinInfo> = self.trusted.iter().chain(&self.signed).collect();
        let total = sum(&self.trusted).checked_add(sum(&self.signed))?;
        (!all.is_empty() && total >= needed(all.len())?).then_some((all, total))
    }

    /// What counts as arrived: the coins step 2 spends on their own, else
    /// the trusted ones (a coin in no block is spent only by name, never
    /// together with the wallet's other coins).
    fn arrived(&self, needed: impl Fn(usize) -> Option<u64>) -> u64 {
        self.own(needed)
            .map_or_else(|| sum(&self.trusted), |(_, total)| total)
    }
}

/// Routes whose step 1 runs in this process: the source may not have
/// recorded it yet, so the lack of evidence says nothing.
static IN_FLIGHT: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);

/// One route write at a time: step 2's prepare and hand-off, cancel and
/// begin never interleave.
static ROUTE_LOCK: LazyLock<tokio::sync::Mutex<()>> = LazyLock::new(Default::default);

#[cfg(test)]
pub(crate) async fn hold_routes() -> tokio::sync::MutexGuard<'static, ()> {
    ROUTE_LOCK.lock().await
}

/// The payment without an answer that Cancel abandons: only the one the user was
/// `told` of. `None`: it has none to abandon.
fn to_abandon(state: &RouteState, told: Option<Txid>) -> Result<Option<Txid>, EngineError> {
    match state {
        RouteState::Sent { .. } | RouteState::Sending { .. } => Err(refused("sent")),
        RouteState::Unknown { txid, held } => match told == Some(parse_txid(txid)?) && *held {
            true => Ok(told),
            false => Err(refused("unsure")),
        },
        _ => Ok(None),
    }
}

/// Holds a route's step 1 as running until dropped.
#[derive(Debug)]
pub struct Step1Running(String);

impl Drop for Step1Running {
    fn drop(&mut self) {
        IN_FLIGHT.lock().unwrap().remove(&self.0);
    }
}

/// What step 2 needs at the route's address before it may run: nine tenths
/// of what step 1's quote said arrives (a fee taken on the way may differ a
/// little from the quote's).
fn ready_threshold(record: &RouteRecord) -> u64 {
    (record.step1_expected_duffs.saturating_mul(9) / 10).max(1)
}

/// How many more blocks the synced wallet reads before a step 2 an earlier
/// version sent, in none of them and not locked, reads as unknown.
const EARLIER_BLOCKS: u32 = 6;

/// The route's state from its record, its source's evidence, what is
/// spendable at its address and what is known of the transaction bound to its
/// key (`bound`), which decides alone.
pub(crate) fn derive(
    record: &RouteRecord,
    evidence: Step1Evidence,
    in_flight: bool,
    arrived: u64,
    bound: Option<RouteState>,
) -> RouteState {
    if let Some(bound) = bound {
        return bound;
    }
    let moved = record.arrived
        || match &record.step1 {
            RouteStep1::Refused { .. } => false,
            RouteStep1::Sent { .. } => arrived > 0 || evidence != Step1Evidence::Failed,
            RouteStep1::Recorded => {
                in_flight
                    || arrived > 0
                    || matches!(evidence, Step1Evidence::Seen | Step1Evidence::Unknown)
            }
        };
    if record.cancelled {
        return RouteState::Cancelled { moved };
    }
    if !moved {
        return RouteState::NotMoved;
    }
    if record.arrived || arrived >= ready_threshold(record) {
        RouteState::Ready
    } else {
        RouteState::Moving
    }
}

/// The code noted when step 1's source said the move failed for good.
const STEP1_FAILED: &str = "failed";

/// The code noted when a new route gave this one up while its source held
/// no record of step 1: likely never signed, but a read can miss a record.
const STEP1_GIVEN_UP: &str = "givenUp";

/// The code an earlier build noted for either of the two above.
const STEP1_NOT_MOVED: &str = "notMoved";

/// The record with step 1 noted as having moved nothing, for `code`.
fn noted_not_moved(record: &RouteRecord, code: &str) -> RouteRecord {
    RouteRecord {
        step1: RouteStep1::Refused { code: code.into() },
        ..record.clone()
    }
}

/// Whether what the route's state says of step 1 rests on something seen
/// ([`RouteView::step1_known`]).
fn step1_known(
    record: &RouteRecord,
    evidence: Step1Evidence,
    in_flight: bool,
    arrived: u64,
) -> bool {
    if record.arrived || arrived > 0 {
        return true;
    }
    match &record.step1 {
        RouteStep1::Sent { .. } => true,
        RouteStep1::Refused { code } => code != STEP1_GIVEN_UP && code != STEP1_NOT_MOVED,
        RouteStep1::Recorded => {
            !in_flight && matches!(evidence, Step1Evidence::Seen | Step1Evidence::Failed)
        }
    }
}

/// The record with the fact a read shows and it does not note yet: the
/// funds arrived (`settled`: trusted funds alone ready the route; a payout
/// in no block readies it only while a read can check its signature, so it
/// is never noted), or step 1's source says the move failed for good (an
/// absent record at the source is not noted: a read can miss one).
/// Cancelled routes keep their record as it is.
fn noted_fact(
    record: &RouteRecord,
    state: &RouteState,
    evidence: Step1Evidence,
    settled: bool,
    step2: Option<Step2>,
) -> Option<RouteRecord> {
    if let Some(step2) = step2 {
        // A step 2 that can never confirm is noted and shown, whether or
        // not the route was dismissed. The note goes only on what shows it
        // can confirm after all: its own block or lock, or its payout's
        // block. A scan that steps back (a restart, a fork being followed)
        // shows nothing either way, and keeps the note. Nothing else is
        // noted of a bound route: a binding can still be taken back, when
        // the first hand-off is refused.
        let unpaid = match step2 {
            Step2::Dead => true,
            Step2::Final | Step2::Mined { .. } | Step2::Funded => false,
            Step2::Pending | Step2::Unread | Step2::Gone | Step2::Beaten => record.unpaid,
        };
        let left = record.left && !unpaid;
        let noted = RouteRecord {
            unpaid,
            left,
            ..record.clone()
        };
        return (noted != *record).then_some(noted);
    }
    match state {
        RouteState::Ready if !record.arrived && settled => Some(RouteRecord {
            arrived: true,
            ..record.clone()
        }),
        RouteState::NotMoved
            if evidence == Step1Evidence::Failed
                && !matches!(record.step1, RouteStep1::Refused { .. }) =>
        {
            Some(noted_not_moved(record, STEP1_FAILED))
        }
        _ => None,
    }
}

/// Whether the route's step 1 runs in this process now. A source's lack of
/// a record of it says nothing while it does.
pub fn route_in_flight(id: &str) -> bool {
    IN_FLIGHT.lock().unwrap().contains(id)
}

/// The key step 2's transaction is bound to.
pub(crate) fn route_key(wallet: WalletId, id: &str) -> [u8; 32] {
    let preimage = format!("dw-send-route\0{wallet}\0{id}");
    sha256::Hash::hash(preimage.as_bytes()).to_byte_array()
}

fn parse_txid(txid: &str) -> Result<Txid, EngineError> {
    txid.parse()
        .map_err(|_| EngineError::Internal("a two-step payment's transaction id".into()))
}

/// Something else is being sent, for longer than this waits.
pub(crate) fn busy() -> EngineError {
    refused("busy")
}

fn refused(reason: &str) -> EngineError {
    SendFailure::RouteRefused {
        reason: reason.into(),
    }
    .into()
}

impl NetworkSession {
    /// The wallet's route records, oldest first.
    pub async fn route_records(&self, wallet: WalletId) -> Result<Vec<RouteRecord>, EngineError> {
        let scope = wallet.to_string();
        self.appdb_op(move |db| route_more::records(db, &scope))
            .await
    }

    async fn route_record(&self, wallet: WalletId, id: &str) -> Result<RouteRecord, EngineError> {
        (self.route_records(wallet).await?.into_iter())
            .find(|record| record.id == id)
            .ok_or_else(|| refused("unknown"))
    }

    /// Replaces the record, only if it still reads as `before`.
    pub(super) async fn route_replace(
        &self,
        wallet: WalletId,
        before: &RouteRecord,
        after: Option<&RouteRecord>,
    ) -> Result<(), EngineError> {
        let scope = wallet.to_string();
        let key = format!("{ROUTE_PREFIX}{}", before.id);
        let beside = route_more::more_key(&before.id);
        let invoice = hex::encode(route_key(wallet, &before.id));
        let old =
            serde_json::to_string(before).map_err(|e| EngineError::Internal(e.to_string()))?;
        let new = after
            .map(serde_json::to_string)
            .transpose()
            .map_err(|e| EngineError::Internal(e.to_string()))?;
        let written = self
            .appdb_op(move |db| {
                let mut writes = vec![(scope.as_str(), key.as_str(), new.as_deref())];
                // Its transaction may still need the question about it.
                let was_step = match new {
                    None => route_more::sent_step(db, wallet, &invoice)?,
                    Some(_) => None,
                };
                let (mark, sent) = match was_step {
                    Some((txid, sent)) => (Some(abandoned_payment::step_key(txid)), sent),
                    None => (None, Vec::new()),
                };
                if new.is_none() {
                    writes.push((&scope, &beside, None));
                }
                if let Some(mark) = &mark {
                    writes.push((&scope, mark, Some("1")));
                }
                // The mark goes with the sent mark: not once that went meanwhile.
                let mut guards = vec![(scope.as_str(), key.as_str(), Some(old.as_str()))];
                guards.extend(
                    (sent.iter())
                        .map(|(key, value)| (scope.as_str(), key.as_str(), value.as_deref())),
                );
                db.set_scoped_settings_guarded_durable(&guards, &writes)
            })
            .await?;
        if !written {
            return Err(refused("changed"));
        }
        Ok(())
    }

    /// The coins at `address` in the wallet now. An unconfirmed coin without
    /// an InstantSend lock is trusted by no coin selection; it counts as
    /// signed only when it is the output of a payout a Platform quorum
    /// signed.
    async fn route_coins(
        self: &Arc<Self>,
        wallet: WalletId,
        address: &str,
    ) -> Result<RouteCoins, EngineError> {
        let coins = self
            .utxos(
                wallet,
                CoinFilter {
                    include_locked: true,
                    ..Default::default()
                },
            )
            .await?;
        let mut found = RouteCoins::default();
        for coin in coins.into_iter().filter(|coin| coin.address == address) {
            found.any = true;
            if !coin.spendable {
                continue;
            }
            if coin.block_height.is_some() || coin.instant_locked {
                found.trusted.push(coin);
            } else if self.route_payout_signed(wallet, coin.outpoint.txid).await {
                found.signed.push(coin);
            }
        }
        Ok(found)
    }

    /// Whether `txid`, a transaction of the wallet in no block, is a payout
    /// of Platform's that a block mines as it is: an asset unlock with a
    /// txid that lasts ([`PayoutSignature::lasts`]) and the signature of a
    /// Platform quorum SPV verified. Checked at every read, with nothing
    /// kept: anything unread or unverified is not.
    async fn route_payout_signed(self: &Arc<Self>, wallet: WalletId, txid: Txid) -> bool {
        // On the engine's runtime: the quorum lookup waits under a timer.
        let this = Arc::clone(self);
        let checked = self
            .on_runtime(async move {
                let (tx, tip) = {
                    let _op = this.enter().await?;
                    let live = this.live()?;
                    this.with_view(&live.manager, wallet, |view| {
                        (view.history.get(&txid).map(|e| e.tx.clone()), view.tip)
                    })
                    .await?
                };
                Ok(match tx {
                    Some(tx) => this.route_payout_check(txid, &tx, tip).await,
                    None => false,
                })
            })
            .await;
        checked.unwrap_or_else(|e| {
            tracing::debug!(%txid, error = %e, "a two-step payment's payout in no block could not be read");
            false
        })
    }

    async fn route_payout_check(&self, txid: Txid, tx: &dashcore::Transaction, tip: u32) -> bool {
        let quorum_type = self.network.core_network().platform_type();
        let Some(payout) = PayoutSignature::of(tx, quorum_type) else {
            return false;
        };
        // The chain's height as the peers have it on this connection: a
        // wallet still catching up, one that has not heard from them yet,
        // or one whose best header is old (back from a pause, before the
        // new headers came) must not take an old payout for a fresh one.
        let network = {
            let tracker = self.hub.tracker();
            let recent = tracker.current_tip_time().is_some_and(|mined| {
                crate::events::unix_now().saturating_sub(mined) <= FRESH_TIP_SECS
            });
            tracker.network_tip().filter(|_| recent)
        }
        .map(|best| best.max(tip));
        if !payout.lasts(network) {
            tracing::debug!(%txid, peers_height = ?network, "a two-step payment's payout in no block waits for its block");
            return false;
        }
        // SPV's newest list at or before that height holds a quorum that
        // signs now.
        let key = (self.trust)
            .spv_verified_key(
                u32::from(quorum_type.index()),
                payout.quorum_display(),
                network.unwrap_or(tip).max(payout.request_height),
            )
            .await;
        let signed = key.is_some_and(|key| self.route_payout_by(&payout, key));
        tracing::debug!(%txid, peers_height = ?network, verified_quorum = key.is_some(), signed, "a two-step payment's payout in no block was checked");
        signed
    }

    fn route_payout_by(&self, payout: &PayoutSignature, key: [u8; 48]) -> bool {
        #[cfg(test)]
        if let Some(check) = *self.route_auto.payout_check.lock().unwrap() {
            return check(payout, key);
        }
        payout.by(key)
    }

    /// What the coins at the route's address must hold for step 2 to spend
    /// `inputs` of them on their own: the amount and the fee of that
    /// payment with no change output.
    fn route_needed(&self, record: &RouteRecord, inputs: usize) -> Option<u64> {
        let recipient = super::l1_address(&record.recipient, self.network.core_network()).ok()?;
        let fee = super::plan::whole_fee(
            FeeMode::PerKb(record.fee_per_kb).rate().ok()?,
            &[recipient.script_pubkey().len()],
            inputs,
        )?;
        record.amount_duffs.checked_add(fee)
    }

    /// The route's view. A fact the record does not note yet (the funds
    /// arrived, or step 1 moved nothing) is noted when this call holds the
    /// route lock (`locked`), or can take it now; the returned record is the
    /// one stored.
    async fn route_view(
        self: &Arc<Self>,
        wallet: WalletId,
        record: RouteRecord,
        evidence: Step1Evidence,
        locked: bool,
    ) -> Result<RouteView, EngineError> {
        let (view, _) = self
            .route_view_step2(wallet, record, evidence, locked)
            .await?;
        Ok(view)
    }

    /// [`Self::route_view`], with where step 2 stands once it is bound.
    async fn route_view_step2(
        self: &Arc<Self>,
        wallet: WalletId,
        mut record: RouteRecord,
        evidence: Step1Evidence,
        locked: bool,
    ) -> Result<(RouteView, Option<Step2>), EngineError> {
        // Before what is stored is read, too: a hand-off that ends meanwhile
        // stores its answer first, and has the routes read again.
        let handed = self.route_handed(wallet, &record.id);
        let bound = self.invoice_payment(route_key(wallet, &record.id)).await?;
        // After the binding, whose write puts the hand-off beside it.
        let more = self.route_more(wallet, &record.id).await?;
        let step2 = match &bound {
            Some(txid) => Some(self.route_step2(wallet, txid).await),
            None => None,
        };
        let (arrived, settled, any_coin) = match bound {
            Some(_) => (0, false, false),
            None => {
                let coins = self.route_coins(wallet, &record.own_address).await?;
                let needed = |inputs| self.route_needed(&record, inputs);
                let settled = sum(&coins.trusted) >= ready_threshold(&record);
                (coins.arrived(needed), settled, coins.any)
            }
        };
        // A coin at the route's own fresh address, trusted or not, is step 1's.
        let evidence = match any_coin {
            true => Step1Evidence::Seen,
            false => evidence,
        };
        let in_flight = IN_FLIGHT.lock().unwrap().contains(&record.id);
        let bound = match (bound, step2) {
            (Some(txid), Some(step2)) => {
                let state = self.route_bound(wallet, &record, &more, txid, step2).await;
                Some(match state {
                    RouteState::Unknown { txid, .. }
                        if handed || self.route_handed(wallet, &record.id) =>
                    {
                        RouteState::Sending { txid }
                    }
                    state => state,
                })
            }
            _ => None,
        };
        // Step 2 spent the funds: step 1 moved them, whatever was noted.
        let known = bound.is_some() || step1_known(&record, evidence, in_flight, arrived);
        let state = derive(&record, evidence, in_flight, arrived, bound);
        if let Some(noted) = noted_fact(&record, &state, evidence, settled, step2) {
            let _guard = match locked {
                true => None,
                false => Some(self.route_turn().await),
            };
            match self.route_replace(wallet, &record, Some(&noted)).await {
                Ok(()) => record = noted,
                Err(e) => {
                    tracing::debug!(error = %e, "a two-step payment's fact is noted at a later read")
                }
            }
        }
        // Not one that reads as sent: its hand-off ends that, and may fail yet.
        if matches!(state, RouteState::NotMoved | RouteState::Cancelled { .. }) {
            self.payment_waits_no_more(Waiting::route(wallet, &record.id));
        }
        let connected = self.hub.tracker().snapshot().connected_peers > 0;
        let auto = match self.route_auto.state(&(wallet, record.id.clone())) {
            // Resume found no peer; there is one again.
            RouteAuto::Refused(RouteAutoRefusal::Send(SendFailure::NoPeers))
                if connected && matches!(state, RouteState::Unknown { .. }) =>
            {
                RouteAuto::Off
            }
            RouteAuto::Off if record.auto && state.open() && self.route_auto.rearm_pending() => {
                RouteAuto::Armed
            }
            auto => auto,
        };
        let view = RouteView {
            accept_earlier: more.accept_earlier,
            step1_known: known,
            cancel_waits: (self.route_auto.cancelling.lock().unwrap())
                .contains_key(&(wallet, record.id.clone())),
            auto,
            record,
            state,
            arrived_duffs: arrived,
        };
        Ok((view, step2))
    }

    /// The route lock.
    #[cfg(not(test))]
    async fn route_turn(&self) -> tokio::sync::MutexGuard<'static, ()> {
        ROUTE_LOCK.lock().await
    }

    /// The route lock; counts who is in line for it.
    #[cfg(test)]
    async fn route_turn(&self) -> tokio::sync::MutexGuard<'static, ()> {
        use std::task::Poll;
        let mut turn = Box::pin(ROUTE_LOCK.lock());
        let now = std::future::poll_fn(|cx| Poll::Ready(turn.as_mut().poll(cx))).await;
        if let Poll::Ready(guard) = now {
            return guard;
        }
        self.route_auto.in_line.fetch_add(1, Ordering::SeqCst);
        turn.await
    }

    /// Whether an automatic pass runs now: one asked for meanwhile would try the
    /// same payments again at its end.
    pub fn route_auto_runs(&self) -> bool {
        self.route_auto.passing.load(Ordering::SeqCst)
    }

    /// The routes with an attempt at their step 2 that may still send it: not one
    /// whose approval is gone.
    fn route_attempts(&self) -> Vec<AutoKey> {
        let epoch = self.vault().epoch();
        let attempts = self.route_auto.attempts.lock().unwrap();
        (attempts.iter())
            .filter(|attempt| attempt.epoch == epoch)
            .map(|attempt| attempt.of.clone())
            .collect()
    }

    /// Whether the route's step 2 is being handed over now.
    fn route_handed(&self, wallet: WalletId, id: &str) -> bool {
        let handing = self.route_auto.handing.lock().unwrap();
        handing.contains(&(wallet, id.to_owned()))
    }

    /// What is known of the transaction bound to a route. A block or a lock
    /// outranks every answer and note, and so does the block of a payout it
    /// spends an earlier note that it could never confirm. Once it can never
    /// confirm nothing reaches the recipient, and still no second payment is
    /// sent for the route.
    async fn route_bound(
        &self,
        wallet: WalletId,
        record: &RouteRecord,
        more: &RouteMore,
        txid: String,
        step2: Step2,
    ) -> RouteState {
        let unpaid = RouteState::Cancelled { moved: true };
        let noted = more.out.as_ref().filter(|out| out.txid == txid);
        let mut answer = noted.map(|out| out.answer);
        match step2 {
            Step2::Final | Step2::Mined { .. } => {
                // Stored: the next start may not know it before the sync has the
                // chain, or never hear of the lock again. From a block on that
                // block says it.
                let now = match step2 {
                    Step2::Mined { height, block } => Answer::Mined { height, block },
                    _ => Answer::Taken,
                };
                if answer != Some(now) {
                    self.route_store_answer(wallet, &record.id, &txid, now, By::Chain)
                        .await;
                }
                if step2 == Step2::Final {
                    return RouteState::Sent { txid };
                }
                answer = Some(now);
            }
            Step2::Dead => return unpaid,
            _ if record.unpaid && step2 != Step2::Funded => return unpaid,
            Step2::Beaten => return RouteState::Unknown { txid, held: false },
            Step2::Pending | Step2::Unread | Step2::Gone | Step2::Funded => {}
        }
        let read_to = match answer {
            Some(Answer::Taken) => return RouteState::Sent { txid },
            Some(Answer::Earlier { read_to }) => Some(read_to),
            Some(Answer::Mined { height, block }) => {
                let there = self.hub.header_hash(height).await;
                if there.is_none_or(|there| there == block) {
                    return RouteState::Sent { txid };
                }
                // Another block replaced it, which the headers know before the
                // wallet does: nobody can tell again, also at the next start.
                if !step2.paid() {
                    self.route_store_answer(wallet, &record.id, &txid, Answer::Unknown, By::Chain)
                        .await;
                }
                None
            }
            Some(Answer::Asked | Answer::Unknown) => None,
            None => {
                let Some(state) = self.hub.wallet_state(&wallet) else {
                    return RouteState::Sending { txid };
                };
                self.route_note_earlier(wallet, &record.id, &txid, state.synced_height)
                    .await;
                Some(state.synced_height)
            }
        };
        if let Some(read_to) = read_to {
            let due = read_to.saturating_add(EARLIER_BLOCKS);
            if !self.hub.has_read_to(wallet, due) {
                self.hub.look_again_at(wallet, due);
                return RouteState::Sending { txid };
            }
            // Stored: a sync that falls behind again takes nothing back.
            self.route_store_answer(wallet, &record.id, &txid, Answer::Unknown, By::HandOff)
                .await;
        }
        RouteState::Unknown {
            txid,
            held: step2 != Step2::Gone,
        }
    }

    /// Whether `answer`, kept of a route's step 2, says that the network took it: from
    /// a block on that block does, while it is in the chain.
    pub(crate) async fn step_is_answered(&self, answer: Option<Answer>) -> bool {
        match answer {
            Some(Answer::Taken) => true,
            Some(Answer::Mined { height, block }) => {
                (self.hub.header_hash(height).await).is_none_or(|there| there == block)
            }
            _ => false,
        }
    }

    async fn route_store_answer(
        &self,
        wallet: WalletId,
        id: &str,
        txid: &str,
        answer: Answer,
        by: By,
    ) {
        if let Err(e) = (self.route_note_answer(wallet, id, txid, answer, by)).await {
            tracing::warn!(%txid, error = %e, "a two-step payment's answer was not stored");
        }
    }

    /// Where the transaction bound to a route stands in the wallet.
    async fn route_step2(self: &Arc<Self>, wallet: WalletId, txid: &str) -> Step2 {
        let Ok(txid) = txid.parse::<Txid>() else {
            return Step2::Unread;
        };
        let this = Arc::clone(self);
        let read = self
            .on_runtime(async move {
                let _op = this.enter().await?;
                let live = this.live()?;
                let wm = live.manager.wallet_manager_arc();
                let wm = wm.read().await;
                let info = wm
                    .get_wallet_info(&wallet.0)
                    .ok_or_else(|| EngineError::WalletNotFound(wallet.to_string()))?;
                Ok(this.route_step2_in(wallet, txid, &info.core_wallet))
            })
            .await;
        let step2 = read.unwrap_or_else(|e| {
            tracing::debug!(%txid, error = %e, "a two-step payment's step 2 could not be read");
            Step2::Unread
        });
        if step2 != Step2::Gone {
            return step2;
        }
        let (scope, key) = (
            wallet.to_string(),
            format!("{}{txid}", crate::tx_actions::SENT_TX_PREFIX),
        );
        let marked = self.appdb_op(move |db| Ok(db.setting(&scope, &key)?.is_some()));
        match marked.await {
            Ok(false) => Step2::Gone,
            _ => Step2::Unread,
        }
    }

    /// [`Self::route_step2`] under the wallet manager's lock `core` is held
    /// under. A transaction is in a block, or locked, when key-wallet's
    /// record or the history's entry says so. "Past its window" is read at
    /// the height the wallet has scanned and stored every block to
    /// (key-wallet's `synced_height`) and a ChainLock covers, whichever is
    /// lower. A header alone says nothing of what its block mined, and
    /// headers run ahead of the blocks while the wallet catches up; nor does
    /// `last_processed_height`, which after a failed store and a restart
    /// can stand past blocks whose transactions the wallet no longer holds.
    /// And a block no ChainLock covers can still give way to another that
    /// mines the payout in time.
    fn route_step2_in(
        &self,
        wallet: WalletId,
        txid: Txid,
        core: &key_wallet::wallet::managed_wallet_info::ManagedWalletInfo,
    ) -> Step2 {
        use dashcore::blockdata::transaction::special_transaction::TransactionType;
        use key_wallet::transaction_checking::TransactionContext;
        let closed = (core.metadata.synced_height).min(self.chainlock_height(core).unwrap_or(0));
        let accounts = core.accounts.all_accounts();
        let instant =
            |context: &TransactionContext| matches!(context, TransactionContext::InstantSend(_));
        // The transaction when the wallet holds a copy, whether it is in a
        // block, and whether it is locked. Key-wallet keeps the txid alone
        // of a transaction a ChainLock finalized, and the history hears of
        // a block after key-wallet does: any one of them saying so decides.
        let known = |txid: &Txid| {
            let records: Vec<_> = (accounts.iter())
                .filter_map(|a| a.transactions().get(txid).cloned())
                .collect();
            let in_block = |context: &TransactionContext| {
                context.block_info().map(|b| (b.height(), b.block_hash()))
            };
            let entry = (self.hub.history).read_wallet(&wallet, |h| {
                h.txs.get(txid).map(|e| {
                    let locked = h.lock_refuses_abandon(txid, e);
                    (e.tx.clone(), in_block(&e.context), locked, e.is_abandoned())
                })
            });
            let block = (records.iter())
                .find_map(|r| in_block(&r.context))
                .or_else(|| entry.as_ref().and_then(|e| e.1));
            let mined =
                block.is_some() || accounts.iter().any(|a| a.transaction_is_finalized(txid));
            let locked = core.instant_send_locks().contains(txid)
                || records.iter().any(|r| instant(&r.context))
                || entry.as_ref().is_some_and(|e| e.2);
            let abandoned = entry.as_ref().is_some_and(|e| e.3);
            let tx =
                (entry.map(|e| e.0)).or_else(|| records.into_iter().next().map(|r| r.transaction));
            (tx, mined, locked, abandoned, block)
        };
        let (tx, mined, locked, abandoned, block) = known(&txid);
        // A lock outlives the block, which can still be replaced.
        if locked {
            return Step2::Final;
        }
        if let Some((height, block)) = block {
            return Step2::Mined { height, block };
        }
        // Key-wallet keeps the txid alone of one a ChainLock finalized.
        if mined {
            return Step2::Final;
        }
        if abandoned {
            return Step2::Dead;
        }
        let Some(tx) = tx else {
            let read = (self.hub.history).read_wallet(&wallet, |h| h.loaded);
            return if read { Step2::Gone } else { Step2::Unread };
        };
        let beaten = (self.hub.history).read_wallet(&wallet, |h| h.spent_by_another(&txid));
        if beaten {
            return Step2::Beaten;
        }
        let parents: Vec<_> = (tx.input.iter())
            .map(|input| known(&input.previous_output.txid))
            .collect();
        let dead = parents.iter().any(|(parent, mined, ..)| {
            parent.as_ref().is_some_and(|parent| {
                parent.tx_type() == TransactionType::AssetUnlock
                    && !mined
                    && !crate::tx_actions::unlock_minable(parent, *mined, closed)
            })
        });
        if dead {
            return Step2::Dead;
        }
        match parents.iter().all(|(_, mined, ..)| *mined) {
            true => Step2::Funded,
            false => Step2::Pending,
        }
    }

    /// The wallet's routes with their state; `evidence` is the source's
    /// answer for each route whose step 1 outcome was not noted (missing:
    /// unknown).
    pub async fn route_views(
        self: &Arc<Self>,
        wallet: WalletId,
        evidence: &HashMap<String, Step1Evidence>,
    ) -> Result<Vec<RouteView>, EngineError> {
        // Before and after what is read, too: one may begin or end meanwhile.
        let mut attempted = self.route_attempts();
        let mut views = self.route_views_as(wallet, evidence, false).await?;
        attempted.append(&mut self.route_attempts());
        let (_, device_unlocked) = self.vault().lock_state_with_origin();
        for v in &mut views {
            if device_unlocked
                && v.record.auto
                && v.state.open()
                && matches!(v.auto, RouteAuto::Off | RouteAuto::Armed)
            {
                v.auto = RouteAuto::AwaitingPassphrase;
            }
            if matches!(v.auto, RouteAuto::Armed | RouteAuto::AwaitingPassphrase)
                && self.route_auto.payment(wallet, &v.record).is_none()
                && (!v.record.auto || !self.route_auto_usable(&v.record).await.unwrap_or(false))
            {
                v.auto = RouteAuto::Off;
            }
            let key = (wallet, v.record.id.clone());
            if v.state == RouteState::Ready
                && (attempted.contains(&key)
                    || self.route_handed(wallet, &v.record.id)
                    // Handed over since it was read.
                    || (self.invoice_payment(route_key(wallet, &v.record.id)).await?).is_some())
            {
                v.auto = RouteAuto::Armed;
                // Its coins are the attempt's, and none counts as there meanwhile.
                v.arrived_duffs = v.arrived_duffs.max(v.record.amount_duffs);
            }
            self.route_before_it_asks(wallet, v).await;
        }
        Ok(views)
    }

    /// Whether the wallet's settings let `record`'s step 2 sign on its own:
    /// an unencrypted vault; or an encrypted one that does not ask for the
    /// passphrase for every payment and whose signing window's spend limit
    /// covers step 2's cap (a window opens at each full unlock).
    async fn route_auto_usable(
        self: &Arc<Self>,
        record: &RouteRecord,
    ) -> Result<bool, EngineError> {
        let vault = self.vault();
        if !vault.status().encrypted {
            return Ok(true);
        }
        let fits = route_finish_cap(record) <= vault.quick_unlock_policy().spend_limit_duffs;
        Ok(fits && !self.payment_authentication().await?.on)
    }

    async fn route_views_as(
        self: &Arc<Self>,
        wallet: WalletId,
        evidence: &HashMap<String, Step1Evidence>,
        locked: bool,
    ) -> Result<Vec<RouteView>, EngineError> {
        let mut views = Vec::new();
        for record in self.route_records(wallet).await? {
            let e = evidence
                .get(&record.id)
                .copied()
                .unwrap_or(Step1Evidence::Unknown);
            let (view, step2) = self.route_view_step2(wallet, record, e, locked).await?;
            // A paid route the user dismissed before its payment was final
            // stays out of sight, and goes once the payment is final. One
            // whose payment can never confirm is no longer `left` here: the
            // read above noted that, and it shows as not paid.
            let quiet = matches!(
                view.state,
                RouteState::Sent { .. } | RouteState::Sending { .. }
            );
            if view.record.left && quiet {
                if step2.is_some_and(Step2::paid) {
                    let _guard = match locked {
                        true => None,
                        false => Some(ROUTE_LOCK.lock().await),
                    };
                    if let Err(e) = self.route_replace(wallet, &view.record, None).await {
                        tracing::debug!(error = %e, "a dismissed two-step payment is forgotten at a later read");
                    }
                }
                continue;
            }
            views.push(view);
        }
        Ok(views)
    }

    /// Refuses a two-step payment before anything is recorded where its
    /// step 1 could not run: Platform funds off in this session, or the
    /// wallet's Platform funds held after a restore.
    pub fn route_refuse_off(&self, wallet: WalletId) -> Result<(), crate::platform::PlatformError> {
        self.refuse_platform_funds(wallet)
    }

    /// Whether `recipient` and `amount_duffs` make a valid step 2: a Dash
    /// address of this network and an amount above dust, as a draft checks
    /// them. A quote checks them before anything moves.
    pub fn route_check_recipient(
        &self,
        recipient: &str,
        amount_duffs: u64,
    ) -> Result<(), EngineError> {
        validate_recipients(
            vec![Recipient {
                address: recipient.to_owned(),
                amount: amount_duffs,
                subtract_fee_from_amount: false,
                label: None,
                message: None,
            }],
            self.network.core_network(),
        )?;
        Ok(())
    }

    /// The terms of a route's step 2, whose approval its Start and its
    /// Finish take.
    pub(crate) fn route_terms(
        &self,
        wallet: WalletId,
        recipient: &str,
        amount_duffs: u64,
    ) -> Result<super::PaymentTerms, EngineError> {
        self.address_terms(wallet, recipient.trim(), amount_duffs, None)
    }

    /// Records a new route before step 1 is handed off; refused while
    /// another route of the wallet is open, for an invalid recipient or
    /// amount, and unless `own_address` is one of the wallet's own
    /// receiving addresses. Refused too while an abandoned payment to the
    /// recipient asks (`platform/abandoned_payment.rs`).
    /// The returned guard marks step 1 as running.
    pub async fn route_begin(
        self: &Arc<Self>,
        wallet: WalletId,
        plan: RoutePlan,
        evidence: &HashMap<String, Step1Evidence>,
    ) -> Result<(RouteRecord, Step1Running), EngineError> {
        let network = self.network.core_network();
        self.route_check_recipient(&plan.recipient, plan.amount_duffs)?;
        let own =
            super::l1_address(plan.own_address.trim(), network).map_err(|_| refused("notOwn"))?;
        if !self.is_receiving_address(wallet, &own).await? {
            return Err(refused("notOwn"));
        }
        if plan.step1_expected_duffs == 0 {
            return Err(refused("notReady"));
        }
        let accepted =
            abandoned_payment::accepted(&plan.accept_earlier).map_err(ContactError::from)?;
        let recipient = super::l1_address(plan.recipient.trim(), network);
        let asks = Asks {
            to: To {
                addresses: recipient.into_iter().collect(),
                ..To::default()
            },
            accepted,
        };
        crate::platform::after_sends(self, wallet, &asks.to)
            .await
            .map_err(ContactError::from)?;
        // Before `paying`, as step 2 takes them.
        let _write = ROUTE_LOCK.lock().await;
        let _paying = self.paying(wallet).await;
        self.past_abandoned(wallet, &asks, HashSet::new()).await?;
        let fee_per_kb = super::RECOMMENDED_FEE_PER_KB;
        let payment = if let Some(grant) = plan.spend_grant {
            let terms = self.route_terms(wallet, &plan.recipient, plan.amount_duffs)?;
            // The lease takes the grant: one for another payment is left unused.
            self.require_named(&wallet, &grant)?;
            if (self.named_payment(&wallet, &grant)).is_some_and(|named| named != terms.id) {
                return Err(SendFailure::GrantInvalid.into());
            }
            let lease = self
                .begin_lease(
                    wallet,
                    FlowKind::ContactPayment,
                    std::slice::from_ref(&grant),
                )
                .await
                .map_err(|error| super::lease_failure(error, 0))?;
            if lease.payment() != Some(terms.id)
                || lease
                    .available(BudgetPurpose::Spend)
                    .map_err(|error| super::lease_failure(error, 0))?
                    != plan.amount_duffs.saturating_add(route_step2_fee())
            {
                return Err(SendFailure::GrantInvalid.into());
            }
            Some((lease, grant))
        } else {
            None
        };
        let shown_auto = plan.auto;
        let views = self.route_views_as(wallet, evidence, true).await?;
        if views.iter().any(|v| v.state.open()) {
            return Err(refused("open"));
        }
        for view in views {
            let unnoted = !matches!(view.record.step1, RouteStep1::Refused { .. });
            if view.state == RouteState::NotMoved && unnoted {
                let failed = evidence.get(&view.record.id) == Some(&Step1Evidence::Failed);
                let code = if failed { STEP1_FAILED } else { STEP1_GIVEN_UP };
                let noted = noted_not_moved(&view.record, code);
                self.route_replace(wallet, &view.record, Some(&noted))
                    .await?;
            }
        }
        let record = RouteRecord {
            id: hex::encode(rand::random::<[u8; 16]>()),
            source: plan.source,
            recipient: plan.recipient.trim().to_owned(),
            amount_duffs: plan.amount_duffs,
            fee_per_kb,
            own_address: own.to_string(),
            step1_credits: plan.step1_credits,
            step1_fee_credits: plan.step1_fee_credits,
            step1_expected_duffs: plan.step1_expected_duffs,
            step2_fee_duffs: route_step2_fee(),
            created_at: crate::coins::now_secs(),
            step1: RouteStep1::Recorded,
            cancelled: false,
            arrived: false,
            auto: false,
            unpaid: false,
            left: false,
        };
        let record = RouteRecord {
            auto: shown_auto && payment.is_none() && self.route_auto_usable(&record).await?,
            ..record
        };
        IN_FLIGHT.lock().unwrap().insert(record.id.clone());
        let running = Step1Running(record.id.clone());
        let scope = wallet.to_string();
        let accepted = asks.accepted.iter().map(ToString::to_string).collect();
        let writes = route_more::begin_writes(&record, accepted)?;
        self.appdb_op(move |db| {
            let writes: Vec<_> = (writes.iter())
                .map(|(key, value)| (key.as_str(), Some(value.as_str())))
                .collect();
            db.set_settings_durable(&scope, &writes)
        })
        .await?;
        if let Some((lease, grant)) = payment {
            self.route_auto.payments.lock().unwrap().insert(
                (wallet, record.id.clone()),
                (record.recipient.clone(), record.amount_duffs, lease, grant),
            );
            self.route_auto.arm((wallet, record.id.clone()));
        } else if record.auto {
            self.route_auto.arm((wallet, record.id.clone()));
        }
        Ok((record, running))
    }

    /// Notes step 1's outcome on a route still recorded as unnoted. Refused, the
    /// route's payment is not due either: its approval ends, and what that was
    /// charged to the signing window comes back.
    pub async fn route_note_step1(
        &self,
        wallet: WalletId,
        id: &str,
        step1: RouteStep1,
    ) -> Result<RouteRecord, EngineError> {
        let _write = ROUTE_LOCK.lock().await;
        let before = self.route_record(wallet, id).await?;
        if before.step1 != RouteStep1::Recorded {
            return Ok(before);
        }
        if matches!(step1, RouteStep1::Refused { .. }) {
            let key = (wallet, id.to_owned());
            let payment = self.route_auto.payments.lock().unwrap().remove(&key);
            if let Some((_, _, lease, grant)) = payment {
                self.give_back_unused(&lease, &grant);
            }
            self.route_auto.forget(&key);
        }
        let after = RouteRecord {
            step1,
            ..before.clone()
        };
        self.route_replace(wallet, &before, Some(&after)).await?;
        Ok(after)
    }

    /// Cancels an unfinished route: step 2 never runs, and whatever step 1
    /// moved stays in the Dash wallet. One whose step 2 has no answer is
    /// abandoned, as Activity's Abandon does, only when the user was asked
    /// about just that: `unanswered` is the transaction they were told of.
    /// Refused once step 2 was sent.
    pub async fn route_cancel(
        self: &Arc<Self>,
        wallet: WalletId,
        id: &str,
        evidence: Step1Evidence,
        unanswered: Option<Txid>,
    ) -> Result<RouteView, EngineError> {
        // Another payment that is being sent can hold the route lock for its answer.
        let key = (wallet, id.to_owned());
        let held = || ROUTE_LOCK.try_lock().is_err() || self.hand_over.one.try_lock().is_err();
        let others = || self.something_is_being_sent() || held();
        let asked = unanswered.is_some() && !self.route_handed(wallet, id);
        let mut waits = (asked && others()).then(|| CancelWaits::of(self, key.clone()));
        let mut _write = self.route_cancel_lock().await?;
        let record = self.route_record(wallet, id).await?;
        let mut view = self.route_view(wallet, record, evidence, true).await?;
        if let Some(txid) = to_abandon(&view.state, unanswered)? {
            // An abandon has the SPV client run anew, as Resume does: after that
            // one, and after what is being sent, which can take minutes. The other
            // routes go on meanwhile.
            let had = self.hand_over.run_of(&txid);
            drop(_write);
            #[cfg(test)]
            {
                let held = self.route_auto.cancel_looked.lock().unwrap().take();
                if let Some((reached, release)) = held {
                    let _ = reached.send(());
                    let _ = release.await;
                }
            }
            if waits.is_none() && others() {
                waits = Some(CancelWaits::of(self, key.clone()));
            }
            let _turn = self.hand_over_turn().await?;
            let limit = self.send_limit();
            let mut busy;
            loop {
                if waits.is_none() && self.something_is_being_sent() {
                    waits = Some(CancelWaits::of(self, key.clone()));
                }
                let sent = self.others_are_sent(limit).await;
                _write = self.route_cancel_lock().await?;
                busy = self.something_is_being_sent();
                if !busy || !sent || tokio::time::Instant::now() >= limit {
                    break;
                }
                drop(_write);
            }
            drop(waits.take());
            let record = self.route_record(wallet, id).await?;
            view = self.route_view(wallet, record, evidence, true).await?;
            if to_abandon(&view.state, unanswered)?.is_some() {
                if busy {
                    return Err(refused("busy"));
                }
                // It was sent once more since.
                if self.hand_over.run_of(&txid) != had {
                    return Err(refused("unsure"));
                }
                self.abandon_transaction(wallet, txid).await?;
                return self.route_view(wallet, view.record, evidence, true).await;
            }
        }
        drop(waits);
        if view.record.cancelled {
            return Ok(RouteView {
                cancel_waits: false,
                ..view
            });
        }
        let before = view.record;
        let after = RouteRecord {
            cancelled: true,
            ..before.clone()
        };
        self.route_replace(wallet, &before, Some(&after)).await?;
        self.route_auto.forget(&(wallet, id.to_owned()));
        self.payment_waits_no_more(Waiting::route(wallet, id));
        self.route_view(wallet, after, evidence, true).await
    }

    /// Forgets a route that ended (sent, not moved or cancelled). A sent
    /// route whose payment is in no block yet is kept out of the views
    /// instead ([`RouteRecord::left`]) until the payment is final, and one
    /// this very read finds can never confirm is kept and shown.
    pub async fn route_dismiss(
        self: &Arc<Self>,
        wallet: WalletId,
        id: &str,
        evidence: Step1Evidence,
    ) -> Result<(), EngineError> {
        let _write = ROUTE_LOCK.lock().await;
        let record = self.route_record(wallet, id).await?;
        let told_unpaid = record.unpaid;
        let (view, step2) = (self.route_view_step2(wallet, record, evidence, true)).await?;
        if view.state.open() {
            return Err(refused(view.state.reason()));
        }
        // This read is the first to see that the payment can never confirm:
        // the user dismissed a route that said sent, and is shown this one.
        if step2 == Some(Step2::Dead) && !told_unpaid {
            self.route_auto.forget(&(wallet, id.to_owned()));
            return Ok(());
        }
        // Nothing is known of the payment: it stays in sight until it is,
        // unless it can't be handed over again and never will be known.
        if let RouteState::Unknown { held: true, .. } = view.state {
            return Ok(());
        }
        // A payment in no block yet is not forgotten: the route goes out of
        // sight, and comes back if its payment can never confirm, or if it
        // ends without an answer.
        let sent = matches!(
            view.state,
            RouteState::Sent { .. } | RouteState::Sending { .. }
        );
        let pending = sent && !step2.is_some_and(Step2::paid);
        let kept = pending.then(|| RouteRecord {
            left: true,
            ..view.record.clone()
        });
        if kept.as_ref() != Some(&view.record) {
            (self.route_replace(wallet, &view.record, kept.as_ref())).await?;
        }
        self.route_auto.forget(&(wallet, id.to_owned()));
        Ok(())
    }

    /// The route lock as Cancel takes it, waiting out a step 2 that holds it,
    /// while the session is open.
    async fn route_cancel_lock(&self) -> Result<tokio::sync::MutexGuard<'static, ()>, EngineError> {
        if let Ok(write) = ROUTE_LOCK.try_lock() {
            return Ok(write);
        }
        #[cfg(test)]
        if let Some(waits) = self.route_auto.cancel_waits.lock().unwrap().take() {
            let _ = waits.send(());
        }
        self.while_open(ROUTE_LOCK.lock()).await
    }

    /// Step 2's draft: the recipient and exactly the route's amount at the
    /// route's fee policy. It spends the coins at the route's address alone
    /// when they cover the payment, whole (no change) when what they hold
    /// beyond the amount is within the fee step 1 moved for it; else the
    /// trusted ones there under the Start's own authorization, or any coins
    /// of the wallet. Refused unless the route is ready.
    pub async fn route_draft(
        self: &Arc<Self>,
        wallet: WalletId,
        id: &str,
    ) -> Result<Arc<TxDraft>, EngineError> {
        let record = self.route_record(wallet, id).await?;
        let view = self
            .route_view(wallet, record, Step1Evidence::Unknown, false)
            .await?;
        if view.state != RouteState::Ready {
            return Err(refused(view.state.reason()));
        }
        let draft = self.new_tx_draft(wallet)?;
        let record = &view.record;
        let coins = self.route_coins(wallet, &record.own_address).await?;
        let outpoints = |coins: &[&CoinInfo]| {
            super::CoinSource::Outpoints(coins.iter().map(|coin| coin.outpoint).collect())
        };
        if let Some((own, total)) = coins.own(|inputs| self.route_needed(record, inputs)) {
            draft.set_source(outpoints(&own))?;
            if total - record.amount_duffs <= record.step2_fee_duffs {
                draft.spend_whole();
            }
        } else if self.route_auto.payment(wallet, record).is_some() {
            if coins.trusted.is_empty() {
                return Err(refused("notReady"));
            }
            draft.set_source(outpoints(&coins.trusted.iter().collect::<Vec<_>>()))?;
        }
        draft.set_recipients(vec![Recipient {
            address: view.record.recipient.clone(),
            amount: view.record.amount_duffs,
            subtract_fee_from_amount: false,
            label: None,
            message: None,
        }])?;
        draft.set_payee(None, view.accept_earlier.clone())?;
        // The rate step 1 moved the fee for: a route begun before an update
        // finishes at its own.
        draft.set_fee(FeeMode::PerKb(record.fee_per_kb))?;
        Ok(draft)
    }

    /// Step 2: prepares `draft` (from [`Self::route_draft`]) under `grant`
    /// and hands it off bound to the route's key. The route is read again
    /// under the route lock: cancelled, already sent or no longer ready is
    /// refused before anything is signed.
    pub async fn route_send(
        self: &Arc<Self>,
        wallet: WalletId,
        id: &str,
        draft: Arc<TxDraft>,
        grant: String,
    ) -> Result<RouteView, EngineError> {
        self.route_send_by(true, wallet, id, draft, grant).await
    }

    /// [`Self::route_send`]; the automatic step 2 (`by_hand`: false) ends here where the
    /// route was left to the user since it began: neither the record nor an approval
    /// lets it go by itself any more.
    async fn route_send_by(
        self: &Arc<Self>,
        by_hand: bool,
        wallet: WalletId,
        id: &str,
        draft: Arc<TxDraft>,
        grant: String,
    ) -> Result<RouteView, EngineError> {
        let _write = self.route_turn().await;
        let record = self.route_record(wallet, id).await?;
        let view = self
            .route_view(wallet, record, Step1Evidence::Unknown, true)
            .await?;
        if view.state != RouteState::Ready {
            return Err(refused(view.state.reason()));
        }
        let record = view.record;
        if !by_hand && !record.auto && self.route_auto.payment(wallet, &record).is_none() {
            return Err(refused(LEFT_TO_USER));
        }
        let prepared = match draft.prepare_approved(grant, None).await {
            Ok(prepared) => prepared,
            Err(e) => {
                if !waits(&e) {
                    self.payment_waits_no_more(Waiting::route(wallet, id));
                }
                return Err(e);
            }
        };
        let paid: u64 = (prepared.summary().outputs.iter())
            .filter(|o| o.address.as_deref() == Some(record.recipient.as_str()))
            .map(|o| o.amount)
            .sum();
        if paid != record.amount_duffs {
            let _ = draft.abandon(prepared).await;
            self.payment_waits_no_more(Waiting::route(wallet, id));
            return Err(EngineError::Internal(
                "step 2 does not pay the route's amount".into(),
            ));
        }
        let txid = parse_txid(&prepared.summary().txid)?;
        let handing = self.route_hands(wallet, id, txid);
        let sending = [self.hand_over.again(), self.hand_over.answer()];
        let sent = draft
            .broadcast_invoice(prepared, route_key(wallet, id))
            .await;
        // Any other refusal took the mark back, and with it what was noted, or
        // left both: no answer either.
        let answer = match &sent {
            Ok(_) => Some(Answer::Taken),
            Err(EngineError::Send(SendFailure::BroadcastUnknown { .. })) => Some(Answer::Unknown),
            Err(_) => None,
        };
        // The library goes on with it: it is still being sent.
        let goes_on = *draft.goes_on.lock().unwrap();
        let left = goes_on.map_or(Duration::ZERO, |since| {
            self.route_auto.answers().saturating_sub(since.elapsed())
        });
        if answer == Some(Answer::Unknown) && !left.is_zero() {
            self.route_hears_on(wallet, id, txid, left, (handing, sending));
            self.route_auto.forget(&(wallet, id.to_owned()));
            return self
                .route_view(wallet, record, Step1Evidence::Unknown, true)
                .await;
        }
        self.route_answered(wallet, id, txid, answer, handing).await;
        // Not after an answer that a later pass tries again.
        if !sent.as_ref().is_err_and(waits) {
            self.payment_waits_no_more(Waiting::route(wallet, id));
        }
        sent?;
        let key = (wallet, id.to_owned());
        self.route_auto.forget(&key);
        self.route_view(wallet, record, Step1Evidence::Unknown, true)
            .await
    }

    /// The route's step 2 is handed over from here on, to the SPV client as
    /// it runs now.
    fn route_hands(self: &Arc<Self>, wallet: WalletId, id: &str, txid: Txid) -> Handing {
        let key = (wallet, id.to_owned());
        // What was said of an earlier hand-off is not this one's answer.
        self.route_auto.refused.lock().unwrap().remove(&key);
        let handed = Handed {
            of: key.clone(),
            since: self.hub.answers.now(),
            accepted: None,
            heard: Arc::default(),
        };
        self.route_auto.handed.lock().unwrap().insert(txid, handed);
        Handing::of(self, key)
    }

    /// Reads `txid`, which was handed over, as being sent until its answer, for
    /// `left` at most and while the SPV client that got it runs. Holds no close and
    /// no lock back.
    fn route_hears_on(
        self: &Arc<Self>,
        wallet: WalletId,
        id: &str,
        txid: Txid,
        left: Duration,
        (handing, sending): (Handing, [Again; 2]),
    ) {
        let heard = (self.route_auto.handed.lock().unwrap().get(&txid))
            .map(|handed| Arc::clone(&handed.heard));
        let run = heard.as_ref().and_then(|_| self.hand_over.run_of(&txid));
        let heard = heard.unwrap_or_default();
        let (session, id) = (Arc::downgrade(self), id.to_owned());
        let of = session.clone();
        let runs = move || {
            of.upgrade().is_some_and(|session| {
                let now = session.manager().map(|m| m.spv().run_session()).ok();
                session.hub.tracker().running() && now == run
            })
        };
        self.rt.spawn(async move {
            let client_ends = async {
                while runs() {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            };
            tokio::select! {
                () = heard.notified() => {}
                () = client_ends => {}
                () = tokio::time::sleep(left) => {}
            }
            drop(sending);
            let Some(session) = session.upgrade() else {
                return;
            };
            (session.route_answered(wallet, &id, txid, Some(Answer::Unknown), handing)).await;
            session.payment_waits_no_more(Waiting::route(wallet, &id));
        });
    }

    /// Stores the answer of a hand-off that ended, and has the routes read
    /// again.
    async fn route_answered(
        &self,
        wallet: WalletId,
        id: &str,
        txid: Txid,
        answer: Option<Answer>,
        handing: Handing,
    ) {
        let handed = |came: fn(&Handed) -> Option<u64>| {
            let handed = self.route_auto.handed.lock().unwrap();
            handed.get(&txid).and_then(came)
        };
        // Its own answer came after it began; else the one that the network gave meanwhile.
        let came = match answer {
            Some(Answer::Taken) => Some(handed(|h| Some(h.since)).unwrap_or(0)),
            Some(Answer::Unknown) => handed(|h| h.accepted),
            // A hand-over ends with no other answer.
            other => {
                debug_assert_eq!(other, None);
                None
            }
        };
        let mut took = false;
        if let Some(came) = came {
            took = self.route_took(wallet, id, txid, came).await;
            self.note_answered(txid, vec![wallet], came).await;
        }
        let unanswered = matches!(answer, Some(Answer::Taken | Answer::Unknown)) && !took;
        if unanswered {
            let id_of = txid.to_string();
            self.route_store_answer(wallet, id, &id_of, Answer::Unknown, By::HandOff)
                .await;
        }
        // Accepted while that was stored; from the drop on, a late acceptance
        // stores itself.
        drop(handing);
        if unanswered && let Some(came) = handed(|h| h.accepted) {
            self.route_took(wallet, id, txid, came).await;
        }
        self.hub.pump.mark_history(wallet, None);
    }

    /// Stores that the network took `txid`, the step 2 of the route `id`, unless that answer,
    /// which came at `came`, ended since. Returns whether it counts.
    async fn route_took(&self, wallet: WalletId, id: &str, txid: Txid, came: u64) -> bool {
        let (answers, id) = (Arc::clone(&self.hub.answers), id.to_owned());
        let stored = self.appdb_op(move |db| {
            let of = (wallet, id.as_str(), txid.to_string());
            let store = || route_more::store_answer(db, of, Answer::Taken, By::HandOff);
            Ok(answers
                .unless_ended(txid, came, store)
                .transpose()?
                .is_some())
        });
        stored.await.unwrap_or_else(|e| {
            tracing::warn!(%txid, error = %e, "a two-step payment's answer was not stored");
            false
        })
    }

    /// The network took `txid`: told of every transaction, whoever handed it
    /// over and however late. `came`: when it said so. Says nothing where that answer ended
    /// since.
    pub(crate) async fn route_accepted(&self, txid: Txid, came: u64) {
        let marked = self.hub.answers.unless_ended(txid, came, || {
            let mut handed = self.route_auto.handed.lock().unwrap();
            let handed = handed.get_mut(&txid)?;
            handed.accepted = handed.accepted.max(Some(came));
            handed.heard.notify_one();
            Some(handed.of.clone())
        });
        let Some(of) = marked.flatten() else {
            return;
        };
        // One still being handed over stores its answer itself.
        if self.route_handed(of.0, &of.1) {
            return;
        }
        self.route_took(of.0, &of.1, txid, came).await;
        self.hub.pump.mark_history(of.0, None);
    }

    pub(crate) fn attach_accepted(self: &Arc<Self>) {
        let (weak, rt) = (Arc::downgrade(self), self.rt.clone());
        self.hub.attach_accepted(Box::new(move |txid, came| {
            let weak = weak.clone();
            rt.spawn(async move {
                if let Some(session) = weak.upgrade() {
                    if let Ok(manager) = session.manager() {
                        let wallets = manager.wallet_ids().await.into_iter();
                        let wallets = wallets.map(WalletId).collect();
                        session.note_answered(txid, wallets, came).await;
                    }
                    session.route_accepted(txid, came).await;
                    #[cfg(test)]
                    (session.route_auto.through).fetch_add(1, Ordering::SeqCst);
                }
            });
        }));
    }

    /// Hands the transaction of a step 2 without an answer to the network
    /// again, the very one it was marked sent with. Refused where Activity's
    /// Resend would refuse. The route reads as sending until the answer.
    pub async fn route_resume(
        self: &Arc<Self>,
        wallet: WalletId,
        id: &str,
    ) -> Result<RouteView, EngineError> {
        let _write = ROUTE_LOCK.lock().await;
        let record = self.route_record(wallet, id).await?;
        let view = self
            .route_view(wallet, record, Step1Evidence::Unknown, true)
            .await?;
        let RouteState::Unknown { txid, held: true } = &view.state else {
            return Err(refused(view.state.reason()));
        };
        let txid = parse_txid(txid)?;
        let resuming = Arc::clone(&self.hand_over.one);
        let mine = Arc::clone(&resuming).try_lock_owned().ok();
        // Without a peer because another Resume has the client run anew: this
        // one goes after it.
        if mine.is_some() && self.hub.tracker().snapshot().connected_peers == 0 {
            return Err(SendFailure::NoPeers.into());
        }
        let run = self.manager()?.spv().run_session();
        // The client that got it before, if this session handed it over.
        let had = self.hand_over.run_of(&txid);
        let handing = self.route_hands(wallet, id, txid);
        #[cfg(test)]
        {
            let held = self.route_auto.resume_looked.lock().unwrap().take();
            if let Some((reached, release)) = held {
                let _ = reached.send(());
                let _ = release.await;
            }
        }
        (self.route_store_answer(wallet, id, &txid.to_string(), Answer::Asked, By::HandOff)).await;
        // What refuses it at once is told here; one that waits for another
        // Resume, or for an SPV client that runs anew, takes a while.
        let at_once = had != Some(run) && mine.is_some();
        let (begun, begins) = tokio::sync::oneshot::channel();
        let (session, of, key) = (Arc::clone(self), id.to_owned(), route_key(wallet, id));
        self.rt.spawn(async move {
            let _mine = match mine {
                Some(mine) => mine,
                None => resuming.lock_owned().await,
            };
            let anew = session.client_runs_anew(had).await;
            let waits = session.hand_over.answer();
            let (answer, told) = tokio::sync::oneshot::channel();
            let handed = match anew {
                Ok(()) => (session.resend_invoice_answered(wallet, txid, key, answer)).await,
                Err(e) => Err(e),
            };
            let refused = handed.as_ref().err().map(RouteAutoRefusal::of);
            let _ = begun.send(handed);
            let heard = (session.route_auto.handed.lock().unwrap().get(&txid))
                .map(|handed| Arc::clone(&handed.heard))
                .unwrap_or_default();
            // The answer may take a minute, and must hold no close back.
            let session = {
                let weak = Arc::downgrade(&session);
                drop(session);
                weak
            };
            // What ends the wait besides the library's own word is noted there, if it
            // was the network's.
            let took = match refused {
                Some(_) => false,
                None => tokio::select! {
                    told = told => told == Ok(true),
                    () = heard.notified() => false,
                },
            };
            drop(waits);
            let Some(session) = session.upgrade() else {
                return;
            };
            let handed_over = match &refused {
                Some(RouteAutoRefusal::Send(SendFailure::BroadcastUnknown { .. })) | None => true,
                Some(_) => false,
            };
            if !handed_over && had.is_none() {
                // No client got it in this session.
                session.route_auto.handed.lock().unwrap().remove(&txid);
            }
            if let Some(refused) = refused.filter(|_| !at_once) {
                let refused_of = (wallet, of.clone());
                (session.route_auto.refused.lock().unwrap()).insert(refused_of, refused);
            }
            let answer = if took { Answer::Taken } else { Answer::Unknown };
            (session.route_answered(wallet, &of, txid, Some(answer), handing)).await;
        });
        self.hub.pump.mark_history(wallet, None);
        if at_once && let Ok(Err(e)) = begins.await {
            let silent = matches!(e, EngineError::Send(SendFailure::BroadcastUnknown { .. }));
            return if silent { Ok(view) } else { Err(e) };
        }
        self.route_view(wallet, view.record, Step1Evidence::Unknown, true)
            .await
    }

    /// Finish: step 2 of a ready route under `grant` (a `Payment` grant for
    /// [`Self::route_terms`] of at least [`route_finish_cap`]), as [`Self::route_draft`] then
    /// [`Self::route_send`]. The user's Finish and the automatic step 2 both
    /// go through here. `accept_earlier`: the earlier payments to the recipient
    /// that the user was warned of since Start (txids).
    pub async fn route_finish(
        self: &Arc<Self>,
        wallet: WalletId,
        id: &str,
        grant: String,
        accept_earlier: Vec<String>,
    ) -> Result<RouteView, EngineError> {
        self.route_finish_by(true, wallet, id, grant, accept_earlier)
            .await
    }

    /// [`Self::route_finish`]; the automatic step 2 (`by_hand`: false) holds its
    /// attempt itself.
    async fn route_finish_by(
        self: &Arc<Self>,
        by_hand: bool,
        wallet: WalletId,
        id: &str,
        grant: String,
        accept_earlier: Vec<String>,
    ) -> Result<RouteView, EngineError> {
        // From before the draft is read: a lock meanwhile takes the approval.
        let epoch = self.vault().epoch();
        let draft = self.route_draft(wallet, id).await?;
        let _attempt = by_hand.then(|| Attempting::of(self, (wallet, id.to_owned()), epoch));
        if !accept_earlier.is_empty() {
            let mut accepted = self.route_more(wallet, id).await?.accept_earlier;
            accepted.extend(accept_earlier);
            draft.set_payee(None, accepted)?;
        }
        #[cfg(test)]
        if let Some(b) = self.route_auto.broadcaster.lock().unwrap().clone() {
            *draft.broadcaster.lock().unwrap() = Some(b);
        }
        #[cfg(test)]
        {
            let held = self.route_auto.before_send.lock().unwrap().take();
            if let Some((reached, release)) = held {
                let _ = reached.send(());
                let _ = release.await;
            }
        }
        self.route_send_by(by_hand, wallet, id, draft, grant).await
    }

    /// Notes a full unlock of the vault: the next automatic pass arms every
    /// open route (a restart arms none before it).
    pub(crate) fn route_note_unlock(&self) {
        self.route_auto.unlocked.store(true, Ordering::SeqCst);
    }

    /// One automatic pass: step 2 of every armed route that is ready, while
    /// the vault is fully unlocked (or unencrypted) and the wallet does not
    /// ask for the passphrase for every payment. Each ready route gets one
    /// attempt per arming, through [`Self::route_finish`] under a
    /// credential-free `Payment` grant the vault issues by its own rules
    /// (never while locked or unlocked for mixing only). A route still
    /// moving stays armed. Returns each attempt's outcome. A pass asked for
    /// while one runs makes that one run again.
    pub async fn route_auto_finish(
        self: &Arc<Self>,
    ) -> Vec<(WalletId, String, Result<RouteView, EngineError>)> {
        let auto = &self.route_auto;
        let mut outcomes = Vec::new();
        loop {
            auto.again.store(true, Ordering::SeqCst);
            let Ok(pass) = auto.pass.try_lock() else {
                return outcomes;
            };
            let passing = Passing::of(&auto.passing);
            while auto.again.swap(false, Ordering::SeqCst) {
                match self.route_auto_pass().await {
                    Ok(mut done) => outcomes.append(&mut done),
                    Err(e) => {
                        tracing::debug!(error = %e, "the automatic step 2 waits for a later pass")
                    }
                }
            }
            drop(passing);
            drop(pass);
            // A pass asked for after the last check and before the drop.
            if !auto.again.load(Ordering::SeqCst) {
                return outcomes;
            }
        }
    }

    async fn route_auto_pass(
        self: &Arc<Self>,
    ) -> Result<Vec<(WalletId, String, Result<RouteView, EngineError>)>, EngineError> {
        let auto = &self.route_auto;
        // Pending until the routes are armed, so a card read meanwhile says so.
        auto.rearming.store(true, Ordering::SeqCst);
        let rearm = match auto.unlocked.swap(false, Ordering::SeqCst) {
            true => self.route_auto_rearm().await,
            false => Ok(()),
        };
        if rearm.is_err() {
            auto.unlocked.store(true, Ordering::SeqCst);
        }
        auto.rearming.store(false, Ordering::SeqCst);
        rearm?;
        let armed: Vec<AutoKey> = auto.armed.lock().unwrap().iter().cloned().collect();
        if armed.is_empty() {
            return Ok(Vec::new());
        }
        if !matches!(
            self.vault().status().state,
            LockState::Unlocked | LockState::Unencrypted
        ) || self.route_auto_offline()
        {
            return Ok(Vec::new());
        }
        // An encrypted vault's window closed: nothing can sign before the
        // next full unlock, so no route is read.
        let vault = self.vault();
        if vault.status().encrypted
            && !vault.signing_window_open()
            && auto.payments.lock().unwrap().is_empty()
        {
            // Only the user sends them now, maybe in days.
            for (wallet, id) in &armed {
                self.payment_waits_no_more(Waiting::route(*wallet, id));
            }
            return Ok(Vec::new());
        }
        let mut outcomes = Vec::new();
        for key in armed {
            if let Some(outcome) = self.route_auto_attempt(&key).await {
                outcomes.push((key.0, key.1, outcome));
            }
        }
        Ok(outcomes)
    }

    /// No peer to hand step 2 to: armed routes wait for a later pass.
    fn route_auto_offline(&self) -> bool {
        #[cfg(test)]
        if self.route_auto.broadcaster.lock().unwrap().is_some() {
            return false;
        }
        self.hub.tracker().snapshot().connected_peers == 0
    }

    /// An encrypted vault whose open signing window can't issue `cap` now.
    fn route_auto_window_short(&self, cap: u64) -> bool {
        let vault = self.vault();
        vault.status().encrypted && vault.signing_window_remaining().is_none_or(|r| r < cap)
    }

    /// After a full unlock: arms every open route whose Start consented.
    async fn route_auto_rearm(self: &Arc<Self>) -> Result<(), EngineError> {
        let this = Arc::clone(self);
        let infos = self
            .rt
            .spawn_blocking(move || this.wallet_infos())
            .await
            .map_err(|e| EngineError::Internal(e.to_string()))??;
        self.route_auto.awaits.lock().unwrap().clear();
        for wallet in infos.into_iter().map(|i| i.wallet_id) {
            for record in self.route_records(wallet).await? {
                let given_up = matches!(record.step1, RouteStep1::Refused { .. });
                if record.auto && !record.cancelled && !given_up {
                    self.route_auto.arm((wallet, record.id));
                }
            }
        }
        Ok(())
    }

    /// Whether the ready step 2 of `view` waits: another payment to its recipient
    /// has no answer from the network yet, which most get within seconds. For as
    /// long as one takes at most, with a peer all the while: then it goes on, and
    /// the user is asked. The answer, a lock or a block starts a pass, and so does
    /// the end of that time. Nothing is signed or stored meanwhile.
    async fn route_awaits_answer(self: &Arc<Self>, key: &AutoKey, view: &RouteView) -> bool {
        let wallet = key.0;
        let (to, accepted) = (&view.record.recipient, &view.accept_earlier);
        let awaited = self.route_unanswered(wallet, to, accepted).await;
        let mut awaits = self.route_auto.awaits.lock().unwrap();
        // One that can't be read: the attempt says so.
        if !awaited.unwrap_or(false) {
            awaits.remove(key);
            return false;
        }
        let left = self.route_auto.answers();
        if let Some(since) = awaits.get(key) {
            if since.elapsed() < left {
                return true;
            }
            awaits.remove(key);
            return false;
        }
        let since = Instant::now();
        awaits.insert(key.clone(), since);
        drop(awaits);
        if left.is_zero() {
            return false;
        }
        let (session, key) = (Arc::downgrade(self), key.clone());
        self.rt.spawn(async move {
            loop {
                let rest = left.saturating_sub(since.elapsed());
                tokio::time::sleep(rest.min(AWAITS_LOOK)).await;
                let Some(session) = session.upgrade() else {
                    return;
                };
                let mut awaits = session.route_auto.awaits.lock().unwrap();
                if awaits.get(&key) != Some(&since) {
                    return;
                }
                // It waits anew with the next peer.
                if session.route_auto_offline() {
                    awaits.remove(&key);
                    return;
                }
                if since.elapsed() >= left {
                    drop(awaits);
                    session.hub.pump.mark_history(wallet, None);
                    return;
                }
            }
        });
        true
    }

    /// Whether all that stands before a payment to `to` is that others have no
    /// answer, of which the user was not warned (`accepted`).
    async fn route_unanswered(
        &self,
        wallet: WalletId,
        to: &str,
        accepted: &[String],
    ) -> Result<bool, EngineError> {
        let accepted = abandoned_payment::accepted(accepted).map_err(ContactError::from)?;
        let Ok(to) = super::l1_address(to, self.network.core_network()) else {
            return Ok(false);
        };
        abandoned_payment::awaits_answer(self, wallet, to, &accepted).await
    }

    /// Whether a route may read as stopped after an attempt that ended with `outcome`.
    /// Where that is the question about another payment, only the user sends the route
    /// from then on: no answer, unlock or start does it for them. That is stored first,
    /// and a route for which it can't be goes on waiting.
    async fn route_stops(&self, key: &AutoKey, outcome: &Result<RouteView, EngineError>) -> bool {
        if !outcome.as_ref().is_err_and(asks_about_another) {
            return true;
        }
        #[cfg(test)]
        {
            let held = self.route_auto.before_stop.lock().unwrap().take();
            if let Some((reached, release)) = held {
                let _ = reached.send(());
                let _ = release.await;
            }
        }
        self.route_left_to_user(key.0, &key.1).await
    }

    /// Stores that only the user sends the route's step 2 from now on. Whether it is so.
    pub(super) async fn route_left_to_user(&self, wallet: WalletId, id: &str) -> bool {
        let _write = self.route_turn().await;
        let stored = match self.route_record(wallet, id).await {
            Ok(before) if before.auto => {
                let after = RouteRecord {
                    auto: false,
                    ..before.clone()
                };
                self.route_replace(wallet, &before, Some(&after)).await
            }
            Ok(_) | Err(EngineError::Send(SendFailure::RouteRefused { .. })) => Ok(()),
            Err(e) => Err(e),
        };
        if let Err(error) = &stored {
            tracing::warn!(%wallet, %id, %error, "that only the user sends a two-step payment from now on could not be stored");
            return false;
        }
        let key = (wallet, id.to_owned());
        self.route_auto.armed.lock().unwrap().remove(&key);
        self.route_auto.payments.lock().unwrap().remove(&key);
        self.payment_waits_no_more(Waiting::route(wallet, id));
        true
    }

    /// What the card of a ready route may offer the user where another payment stands
    /// before it: it asks them only once that leaves the route to them, and says nothing
    /// more of the other one once that got its answer. Where that can't be read, one that
    /// may go by itself reads as on its way, and nothing is stored.
    async fn route_before_it_asks(&self, wallet: WalletId, v: &mut RouteView) {
        let refused = matches!(&v.auto, RouteAuto::Refused(r) if asks_about_another(&r.error()));
        let offers = v.auto != RouteAuto::Armed && self.vault().status().state != LockState::Locked;
        if v.state != RouteState::Ready || !(refused || v.record.auto && offers) {
            return;
        }
        let asks = match self.route_still_asks(wallet, v).await {
            Ok(asks) => asks,
            Err(error) => {
                tracing::debug!(%wallet, %error, "what stands before a two-step payment is looked at again at a later read");
                if v.record.auto && offers && !matches!(v.auto, RouteAuto::Refused(_)) {
                    v.auto = RouteAuto::Armed;
                }
                return;
            }
        };
        if !asks {
            if refused {
                v.auto = RouteAuto::Off;
            }
        } else if v.record.auto && offers {
            if !self.route_left_to_user(wallet, &v.record.id).await {
                v.auto = RouteAuto::Armed;
                return;
            }
            v.record.auto = false;
            if v.auto == RouteAuto::AwaitingPassphrase {
                v.auto = RouteAuto::Off;
            }
        }
    }

    /// Whether the user would still be asked about another payment before the step 2
    /// of `view`.
    async fn route_still_asks(
        &self,
        wallet: WalletId,
        view: &RouteView,
    ) -> Result<bool, EngineError> {
        let Ok(to) = super::l1_address(&view.record.recipient, self.network.core_network()) else {
            return Ok(true);
        };
        let to = To {
            addresses: vec![to],
            ..To::default()
        };
        let earlier = abandoned_payment::standing(self, wallet, &to, &HashSet::new()).await?;
        Ok((earlier.iter()).any(|a| !a.arrived && !view.accept_earlier.contains(&a.txid)))
    }

    /// What a route that rests waits for, as it is now.
    async fn route_seen(self: &Arc<Self>, wallet: WalletId) -> Result<Seen, EngineError> {
        let filter = CoinFilter {
            include_locked: true,
            ..Default::default()
        };
        let mut coins: Vec<_> = (self.utxos(wallet, filter).await?.iter())
            .map(|coin| (coin.outpoint, coin.block_height, coin.instant_locked))
            .collect();
        coins.sort_unstable();
        let sync = self.hub.tracker().snapshot();
        Ok(Seen {
            peer_arrivals: sync.peer_arrivals,
            height: sync.tip_height,
            coins,
        })
    }

    /// The automatic step 2 of one armed route: `None` while it waits
    /// (still moving, a failed read, or the signing window does not cover
    /// it: it stays armed) or ended (it is forgotten).
    async fn route_auto_attempt(
        self: &Arc<Self>,
        key: &AutoKey,
    ) -> Option<Result<RouteView, EngineError>> {
        let (wallet, id) = (key.0, key.1.as_str());
        let view = match self.route_record(wallet, id).await {
            // The window can't cover it: no wallet read until it can.
            Ok(record)
                if self.route_auto_window_short(route_finish_cap(&record))
                    && self.route_auto.payment(wallet, &record).is_none() =>
            {
                self.payment_waits_no_more(Waiting::route(wallet, id));
                return None;
            }
            Ok(record) => {
                self.route_view(wallet, record, Step1Evidence::Unknown, false)
                    .await
            }
            Err(e) => Err(e),
        };
        let view = match view {
            Ok(v) => v,
            Err(e) => {
                tracing::debug!(error = %e, "the automatic step 2 reads the route again at a later pass");
                return None;
            }
        };
        match view.state {
            RouteState::Moving => return None,
            // Less than the amount left at the route's address: paying it
            // would draw on other coins, so Finish asks first.
            RouteState::Ready if view.arrived_duffs < view.record.amount_duffs => {
                self.route_auto.forget(key);
                self.payment_waits_no_more(Waiting::route(wallet, id));
                return None;
            }
            RouteState::Ready => {}
            _ => {
                self.route_auto.forget(key);
                self.payment_waits_no_more(Waiting::route(wallet, id));
                return None;
            }
        }
        if self.route_awaits_answer(key, &view).await {
            return None;
        }
        let seen = match self.route_seen(wallet).await {
            Ok(seen) => seen,
            Err(e) => {
                tracing::debug!(error = %e, "the automatic step 2 reads the coins again at a later pass");
                return None;
            }
        };
        if self.route_auto.rests(key, &seen) {
            return None;
        }
        if let Some(lease) = self.route_auto.payment(wallet, &view.record) {
            let _attempt = Attempting::of(self, key.clone(), self.vault().epoch());
            let outcome = self
                .route_finish_by(false, wallet, id, lease.id_string(), Vec::new())
                .await;
            self.route_auto.note_rest(key, seen, &outcome);
            if outcome.as_ref().is_err_and(waits) || !self.route_stops(key, &outcome).await {
                return Some(outcome);
            }
            let goes_on = |v: &RouteView| matches!(v.state, RouteState::Sending { .. });
            if !outcome.as_ref().is_ok_and(goes_on) {
                self.payment_waits_no_more(Waiting::route(wallet, id));
            }
            self.route_auto.armed.lock().unwrap().remove(key);
            self.route_auto.payments.lock().unwrap().remove(key);
            if let Err(error) = outcome.as_ref()
                && !matches!(error, EngineError::Send(SendFailure::RouteRefused { reason }) if reason == LEFT_TO_USER)
            {
                self.route_auto
                    .refused
                    .lock()
                    .unwrap()
                    .insert(key.clone(), RouteAutoRefusal::of(error));
            }
            return Some(outcome);
        }
        if !view.record.auto {
            self.route_auto.forget(key);
            self.payment_waits_no_more(Waiting::route(wallet, id));
            return None;
        }
        let cap = route_finish_cap(&view.record);
        match self.route_auto_usable(&view.record).await {
            Ok(true) => {}
            Ok(false) => {
                self.route_auto.forget(key);
                self.payment_waits_no_more(Waiting::route(wallet, id));
                return None;
            }
            Err(_) => return None,
        }
        // The signing window must cover step 2 now; otherwise the next full
        // unlock opens a fresh one. Checked first so nothing is charged.
        if self.route_auto_window_short(cap) {
            return None;
        }
        let _attempt = Attempting::of(self, key.clone(), self.vault().epoch());
        // One attempt per arming: a refusal waits for Finish or the next unlock.
        self.route_auto.armed.lock().unwrap().remove(key);
        let wallet_key = wallet.0;
        let terms = self.route_terms(wallet, &view.record.recipient, view.record.amount_duffs);
        let grant = match terms {
            Ok(terms) => {
                self.vault_op(move |v| {
                    v.authorize(
                        GrantPurpose::Payment {
                            max_duffs: cap,
                            payment: terms.id,
                        },
                        Some(&wallet_key),
                        Credential::None,
                    )
                })
                .await
            }
            Err(e) => Err(e),
        };
        let outcome = match grant {
            Ok(grant) => {
                #[cfg(test)]
                let held = self.route_auto.before_finish.lock().unwrap().take();
                #[cfg(test)]
                if let Some((reached, release)) = held {
                    let _ = reached.send(());
                    let _ = release.await;
                }
                let id_of_grant = grant.id.clone();
                let out = self
                    .route_finish_by(false, wallet, id, grant.id, Vec::new())
                    .await;
                if out.is_err() {
                    self.vault().revoke_grant(&id_of_grant);
                }
                out
            }
            Err(e) => Err(e),
        };
        self.route_auto.note_rest(key, seen, &outcome);
        let stops = self.route_stops(key, &outcome).await;
        if let Err(e) = &outcome {
            // Cancelled, sent or no longer ready meanwhile: that answer is the card's.
            let route_answer = matches!(e, EngineError::Send(SendFailure::RouteRefused { .. }));
            if waits(e) || !stops {
                tracing::debug!(error = %e, "the automatic step 2 waits for a later pass");
                self.route_auto.armed.lock().unwrap().insert(key.clone());
            } else if !route_answer {
                self.payment_waits_no_more(Waiting::route(wallet, id));
                tracing::info!(error = %e, "the automatic step 2 was refused; Finish is offered");
                (self.route_auto.refused.lock().unwrap())
                    .insert(key.clone(), RouteAutoRefusal::of(e));
            }
        }
        Some(outcome)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(step1: RouteStep1, cancelled: bool) -> RouteRecord {
        RouteRecord {
            id: "r".into(),
            source: RouteSource::Platform,
            recipient: "y".into(),
            amount_duffs: 1_000,
            fee_per_kb: 1_000,
            own_address: "x".into(),
            step1_credits: "2000000".into(),
            step1_fee_credits: "1000".into(),
            step1_expected_duffs: 2_000,
            step2_fee_duffs: 1_000,
            created_at: 0,
            step1,
            cancelled,
            arrived: false,
            auto: false,
            unpaid: false,
            left: false,
        }
    }

    const SENT: RouteStep1 = RouteStep1::Sent { reference: None };

    #[test]
    fn a_binding_is_sent_whatever_else_holds() {
        for r in [record(RouteStep1::Recorded, true), record(SENT, false)] {
            assert_eq!(
                derive(
                    &r,
                    Step1Evidence::NotSeen,
                    false,
                    0,
                    Some(RouteState::Sent { txid: "t".into() })
                ),
                RouteState::Sent { txid: "t".into() }
            );
        }
    }

    #[test]
    fn an_unnoted_step1_with_no_evidence_moved_nothing_unless_it_runs_or_funds_came() {
        let r = record(RouteStep1::Recorded, false);
        assert_eq!(
            derive(&r, Step1Evidence::NotSeen, false, 0, None),
            RouteState::NotMoved
        );
        assert_eq!(
            derive(&r, Step1Evidence::NotSeen, true, 0, None),
            RouteState::Moving
        );
        assert_eq!(
            derive(&r, Step1Evidence::Unknown, false, 0, None),
            RouteState::Moving
        );
        assert_eq!(
            derive(&r, Step1Evidence::Seen, false, 0, None),
            RouteState::Moving
        );
        assert_eq!(
            derive(&r, Step1Evidence::NotSeen, false, 2_000, None),
            RouteState::Ready
        );
    }

    #[test]
    fn ready_needs_the_quoted_arrival_and_a_refusal_never_readies() {
        let r = record(SENT, false);
        assert_eq!(
            derive(&r, Step1Evidence::Unknown, false, 1_799, None),
            RouteState::Moving
        );
        assert_eq!(
            derive(&r, Step1Evidence::Unknown, false, 1_800, None),
            RouteState::Ready
        );
        let refused = record(RouteStep1::Refused { code: "x".into() }, false);
        assert_eq!(
            derive(&refused, Step1Evidence::Seen, false, 5_000, None),
            RouteState::NotMoved
        );
    }

    #[test]
    fn a_step1_that_failed_at_its_source_moved_nothing_unless_funds_came() {
        for step1 in [RouteStep1::Recorded, SENT] {
            let r = record(step1, false);
            assert_eq!(
                derive(&r, Step1Evidence::Failed, false, 0, None),
                RouteState::NotMoved
            );
            assert_eq!(
                derive(&r, Step1Evidence::Failed, false, 2_000, None),
                RouteState::Ready
            );
        }
        // A noted step 1 the source cannot be read for, or no longer lists,
        // went out.
        for e in [Step1Evidence::Unknown, Step1Evidence::NotSeen] {
            assert_eq!(
                derive(&record(SENT, false), e, false, 0, None),
                RouteState::Moving
            );
        }
    }

    #[test]
    fn arrived_funds_keep_the_route_ready_after_they_are_spent() {
        let r = RouteRecord {
            arrived: true,
            ..record(SENT, false)
        };
        assert_eq!(
            derive(&r, Step1Evidence::Failed, false, 0, None),
            RouteState::Ready
        );
        assert_eq!(
            derive(
                &RouteRecord {
                    cancelled: true,
                    ..r
                },
                Step1Evidence::Failed,
                false,
                0,
                None
            ),
            RouteState::Cancelled { moved: true }
        );
    }

    #[test]
    fn a_read_notes_arrival_and_a_failed_move_once_but_never_a_missing_record() {
        use Step1Evidence::{Failed, NotSeen, Seen, Unknown};
        let r = record(SENT, false);
        let ready = noted_fact(&r, &RouteState::Ready, Unknown, true, None).unwrap();
        assert!(ready.arrived);
        assert_eq!(
            noted_fact(&ready, &RouteState::Ready, Unknown, true, None),
            None
        );
        // Ready on a payout in no block: nothing a later read could rely on.
        assert_eq!(
            noted_fact(&r, &RouteState::Ready, Unknown, false, None),
            None
        );
        let gone = noted_fact(&r, &RouteState::NotMoved, Failed, false, None).unwrap();
        assert!(matches!(gone.step1, RouteStep1::Refused { .. }));
        assert_eq!(
            noted_fact(&gone, &RouteState::NotMoved, Failed, false, None),
            None
        );
        // No record at the source is not proof: a read can miss one.
        for e in [NotSeen, Seen, Unknown] {
            assert_eq!(
                noted_fact(
                    &record(RouteStep1::Recorded, false),
                    &RouteState::NotMoved,
                    e,
                    false,
                    None
                ),
                None
            );
        }
        for s in [
            RouteState::Moving,
            RouteState::Sent { txid: "t".into() },
            RouteState::Cancelled { moved: false },
        ] {
            assert_eq!(noted_fact(&r, &s, Failed, true, None), None);
        }
    }

    #[test]
    fn a_bound_route_that_can_never_confirm_reads_as_not_paid_with_the_funds_moved() {
        let r = record(SENT, false);
        assert_eq!(
            derive(
                &r,
                Step1Evidence::Unknown,
                false,
                0,
                Some(RouteState::Cancelled { moved: true })
            ),
            RouteState::Cancelled { moved: true }
        );
        // Nothing is bound: the note alone says nothing.
        assert_eq!(
            derive(&r, Step1Evidence::Unknown, false, 2_000, None),
            RouteState::Ready
        );
    }

    #[test]
    fn a_read_notes_what_step2_shows_and_brings_back_a_dismissed_route_never_paid() {
        let sent = RouteState::Sent { txid: "t".into() };
        let unpaid = RouteState::Cancelled { moved: true };
        let note = |r: &RouteRecord, s: &RouteState, step2| {
            noted_fact(r, s, Step1Evidence::Unknown, false, Some(step2))
        };
        let r = RouteRecord {
            left: true,
            ..record(SENT, false)
        };
        // Nothing is noted of a payment that can still confirm, final or
        // unread: a binding the first hand-off takes back leaves no trace.
        for step2 in [Step2::Pending, Step2::Funded, Step2::Final, Step2::Unread] {
            assert_eq!(note(&r, &sent, step2), None, "{step2:?}");
        }
        // One that can never confirm is noted, and shows again.
        let noted = note(&r, &unpaid, Step2::Dead).unwrap();
        assert!(noted.unpaid && !noted.left && !noted.arrived);
        assert_eq!(note(&noted, &unpaid, Step2::Dead), None);
        // The note stays while nothing shows the payment can confirm: the
        // wallet holds no copy of it, or the scan stepped back.
        for step2 in [Step2::Unread, Step2::Pending] {
            assert_eq!(note(&noted, &unpaid, step2), None, "{step2:?}");
        }
        // A block mined the payment after all, or its payout: the note goes.
        for step2 in [Step2::Final, Step2::Funded] {
            let paid = note(&noted, &sent, step2).unwrap();
            assert!(!paid.unpaid && !paid.left, "{step2:?}");
        }
    }

    #[test]
    fn a_cancel_says_whether_funds_moved() {
        assert_eq!(
            derive(
                &record(SENT, true),
                Step1Evidence::Unknown,
                false,
                2_000,
                None
            ),
            RouteState::Cancelled { moved: true }
        );
        assert_eq!(
            derive(
                &record(RouteStep1::Recorded, true),
                Step1Evidence::NotSeen,
                false,
                0,
                None
            ),
            RouteState::Cancelled { moved: false }
        );
    }

    #[test]
    fn step1_is_known_only_from_what_was_seen() {
        use Step1Evidence::{Failed, NotSeen, Seen, Unknown};
        let unnoted = record(RouteStep1::Recorded, true);
        // The source can't be read, or step 1 still runs: a cancel reads as
        // moved, but that is not known.
        assert!(!step1_known(&unnoted, Unknown, false, 0));
        assert!(!step1_known(&unnoted, Seen, true, 0));
        // No record at the source is not proof either.
        assert!(!step1_known(&unnoted, NotSeen, false, 0));
        assert!(step1_known(&unnoted, Seen, false, 0));
        assert!(step1_known(&unnoted, Failed, false, 0));
        assert!(step1_known(&unnoted, Unknown, false, 1));
        assert!(step1_known(&record(SENT, true), Unknown, false, 0));
        let given_up = noted_not_moved(&unnoted, STEP1_GIVEN_UP);
        assert!(!step1_known(&given_up, Seen, false, 0));
        assert!(!step1_known(
            &noted_not_moved(&unnoted, STEP1_NOT_MOVED),
            Seen,
            false,
            0
        ));
        assert!(step1_known(
            &noted_not_moved(&unnoted, STEP1_FAILED),
            Unknown,
            false,
            0
        ));
        assert!(step1_known(
            &RouteRecord {
                arrived: true,
                ..given_up
            },
            Unknown,
            false,
            0
        ));
    }

    #[test]
    fn route_keys_differ_by_wallet_and_id() {
        let (a, b) = (WalletId([1; 32]), WalletId([2; 32]));
        assert_ne!(route_key(a, "r"), route_key(b, "r"));
        assert_ne!(route_key(a, "r"), route_key(a, "s"));
        assert_eq!(route_key(a, "r"), route_key(a, "r"));
    }
}
