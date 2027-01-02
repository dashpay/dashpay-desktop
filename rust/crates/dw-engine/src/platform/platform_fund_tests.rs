//! Tests of platform_fund.rs (0.2 X1b R2, "Add from Dash wallet") and of
//! its locks as the recovery's type-4 kind ([`FundLocks`]), on
//! requests_tests.rs's fixture over a scripted library ([`FakeFund`]), with
//! the real dispatch journal, lease and `app.sqlite`: the quote's fee,
//! minimum and refusals; a fund's lock held at most once by its step; the
//! apply of the step's own lock to the receive address through the
//! recovery's runner, and how it ends; "Check again" on the same outpoint,
//! never a new lock; only this install's locks listed by the fund, every
//! one by the recovery; the conformance run; the lease's signers.

use std::collections::{HashMap, HashSet, VecDeque};
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use dashcore::{Network, OutPoint, ScriptBuf, Txid};
use dpp::address_funds::PlatformAddress;
use dpp::state_transition::address_funding_from_asset_lock_transition::calculate_address_funding_from_asset_lock_min_required_fee;
use dw_appdb::dispatch::TopUpSettled;
use key_wallet::bip32::DerivationPath;
use platform_wallet::{
    AssetLockFundingType, AssetLockStatus, PlatformWalletError, TrackedAssetLock,
};

use super::StartupStatus;
use super::credits::FundAmount;
use super::errors::{CreditsError, PlatformError};
use super::flows::{BudgetPurpose, FlowKind, RevokeCause};
use super::lease::{CallPermit, FlowOutcome, FundingKey, Lease, StoredLock};
use super::platform_addresses::{PlatformActivity, PlatformActivityKind, PlatformActivityState};
use super::platform_addresses::{PlatformFundOutcome, PlatformFundQuote, PlatformFundState};
use super::platform_fund::{self as fund, FundLib};
use super::platform_moves::{
    self,
    tests::{World, no_p2pkh_receivers, running},
};
use super::registration::RegistrationWait;
use super::registration_flow::{FundError, Spendable, fund_error};
use super::registration_tests::PartialBringUp;
use super::requests::tests::Fixture;
use super::runtime::{TestPause, guard};
use super::shielded_pool::MAX_LOCK_INPUTS;
use super::unfinished;
use super::unfinished_conformance::{self as conformance, End, Rig};
use super::unfinished_funds::FundLocks;
use super::unfinished_locks::{
    self as locks, KindLock, LockFinish, LockKind, LockKindId, LockOrigin, Mark, Marks, Minimum,
    SpentRead, UnfinishedLock, UnfinishedState,
};
use crate::{NetworkSession, WalletId};

/// The credit key a fund's lock pays (the library's address top-up key,
/// account 0, index 0), on testnet.
pub(super) const LOCK_KEY: &str = "m/9'/1'/5'/4'/0";

/// The P2PKH script of [`LOCK_KEY`] as the vault's `PlatformAddressFund`
/// lease derives it.
fn lock_script(fx: &Fixture) -> ScriptBuf {
    lock_script_of(&fx.engine, &fx.s, fx.wallet, grant(fx, 1, 0))
}

/// [`lock_script`] on `s` under `grant`.
fn lock_script_of(
    engine: &crate::Engine,
    s: &Arc<NetworkSession>,
    wallet: WalletId,
    grant: String,
) -> ScriptBuf {
    let s = Arc::clone(s);
    engine.block_on(async move {
        let lease = (s.begin_lease(wallet, FlowKind::PlatformAddressFund, &[grant]))
            .await
            .unwrap();
        let funding = lease.uncounted_funding_signer().unwrap();
        let path = DerivationPath::from_str(LOCK_KEY).unwrap();
        let key = key_wallet::Signer::public_key(&funding, &path)
            .await
            .unwrap();
        ScriptBuf::new_p2pkh(&dashcore::PublicKey::new(key).pubkey_hash())
    })
}

/// What the next funding does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Script {
    Short,
    /// A lock out with its InstantSend proof.
    Proved,
    /// A lock out, its proof not seen yet.
    Unproved,
    /// Signed and tracked unproved, but the funding call returned an error
    /// (uncertain delivery: no broadcast evidence yet).
    UnprovedErr,
    /// Signed, nothing tracked: the outcome is unknown.
    LostUntracked,
    /// The input cap refused the build.
    TooMany,
    /// Signed, then platform-wallet's `WalletRemovedBeforeSend` before
    /// the tracking write, mapped by the engine's `fund_error`.
    RemovedBeforeSend,
    /// Signed, then platform-wallet's `AssetLockTooManyInputs`, likewise.
    OverInputCap,
    /// The vault refuses a key after the call's first signature, as when it
    /// locks partway: its second input, or the lock's credit key.
    RefusedMidway {
        input: bool,
    },
    /// Signed and recorded as the step's, then lost: nothing tracked, the
    /// outcome unknown.
    LostRecorded,
    /// Signed and recorded, then refused by the library for want of a peer
    /// (`TransactionBroadcast`): the lock is no longer tracked.
    NoPeers,
    /// The same refusal, the wallet still holding the lock's row: in memory
    /// and on disk, or on disk only.
    NoPeersKept {
        on_disk_only: bool,
    },
}

/// How the next apply ends, as platform-wallet would answer it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answer {
    /// Proved, the address gaining this much (`None`: the library does not
    /// say).
    Done(Option<u64>),
    /// `AssetLockAlreadyConsumed` naming `of` (`None`: the applied
    /// outpoint).
    Consumed { of: Option<OutPoint> },
    /// Platform's "already consumed" for the applied outpoint, which the
    /// library cannot record at the session's real persister.
    Unrecorded,
    /// Another persistence failure.
    PersistFailed,
    /// A broadcast failure.
    Failed,
    /// The apply panics.
    Panics,
    /// A first attempt signs and fails; the library's retry in the same
    /// call (the CL-height or IS→CL resubmit) signs nothing more and hears
    /// Platform's "already consumed" for the applied outpoint.
    RetriedConsumed,
}

/// platform-wallet's side of a fund, scripted; the journal, the lease and
/// `app.sqlite` are the fixture's real ones.
pub(super) struct FakeFund {
    session: Arc<NetworkSession>,
    wallet: WalletId,
    pub(super) version: u32,
    /// Platform does not answer.
    pub(super) silent: std::sync::atomic::AtomicBool,
    /// The version the network rose to meanwhile; 0: it did not.
    pub(super) risen: AtomicU32,
    /// Platform runs rules newer than this build knows; the version held is
    /// the last it knows.
    newer: AtomicBool,
    /// Why the next proof wait does not start.
    held: Mutex<Option<CreditsError>>,
    pub(super) network: Network,
    /// Platform reads made: the version refreshed, a spent read.
    pub(super) platform_reads: AtomicU32,
    /// The library's tracked locks, every funding type (the kind's rows are
    /// [`fund::fund_rows`] of them).
    tracked: Mutex<Vec<TrackedAssetLock>>,
    /// The credit script a fund's lock pays.
    script: ScriptBuf,
    funding: Mutex<Script>,
    pub(super) funds: AtomicU32,
    /// The next applies: whether each signs with `key` first, and how it
    /// ends.
    answers: Mutex<VecDeque<(bool, Answer)>>,
    /// The key an apply signs with.
    key: Mutex<DerivationPath>,
    /// Every apply: the outpoint and the address it paid.
    applied: Mutex<Vec<(OutPoint, PlatformAddress)>>,
    /// Whether each signature an apply asked for was given.
    signed: Mutex<Vec<bool>>,
    syncs: AtomicU32,
    spendable: Spendable,
    coins: Vec<u64>,
    hold: Option<RegistrationWait>,
    /// The wallet syncs: a hold that comes and goes.
    syncing: AtomicBool,
    no_peers: AtomicBool,
    /// Held as the library holds a funding on the session's bring-up of
    /// the wallet ([`super::registration_flow::startup_hold`]).
    startup_held: AtomicBool,
    receive: PlatformAddress,
    /// A fund is in [`FundLib::fund`] (under the fund lock).
    in_fund: AtomicBool,
    /// The next funding waits for this once it is in.
    fund_gate: Mutex<Option<Arc<tokio::sync::Notify>>>,
    /// The next proof wait holds here, as the library's does until its
    /// proof or its bound.
    proof_hold: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// The next apply, its funding call over, waits before its call
    /// permit: `(in, release)`, the first notified once it waits there.
    apply_gate: Mutex<Option<ApplyGate>>,
    /// Where the next apply waits once it has signed.
    signed_gate: Mutex<Option<ApplyGate>>,
    /// The next apply locks the vault before it signs.
    lock_vault_in_apply: AtomicBool,
    /// BIP44 account 0 as a Core Max reads it; the coins its build spends
    /// (the plan's when unset); each Core Max lock's inputs; whether each
    /// Core Max build ran with the wallet's coin fence held.
    core: Mutex<super::core_max::CoreCoins>,
    core_built: Mutex<Option<Vec<super::shield_drain::DrainCoin>>>,
    core_drained: Mutex<Vec<Vec<OutPoint>>>,
    core_fenced: Mutex<Vec<bool>>,
    /// The locks the network has: a resume sends none of them.
    landed: Mutex<HashSet<OutPoint>>,
    /// The proof waits begun, each of which may send its lock.
    waits: AtomicU32,
    /// Platform's proved spent read of each outpoint; unread when unset.
    spent: Mutex<HashMap<OutPoint, SpentRead>>,
    /// Every recover (`apply_remainder`): the outpoint and the address it
    /// paid.
    pub(super) recovered: Mutex<Vec<(OutPoint, PlatformAddress)>>,
}

impl FakeFund {
    pub(super) fn new(fx: &Fixture) -> Self {
        Self::of(&fx.s, fx.wallet, lock_script(fx))
    }

    /// The scripted library of `wallet` on `session`, its locks paying
    /// `script`.
    pub(super) fn of(session: &Arc<NetworkSession>, wallet: WalletId, script: ScriptBuf) -> Self {
        Self {
            session: Arc::clone(session),
            wallet,
            version: running().protocol_version,
            silent: Default::default(),
            risen: AtomicU32::new(0),
            newer: AtomicBool::new(false),
            held: Mutex::new(None),
            network: Network::Testnet,
            platform_reads: AtomicU32::new(0),
            tracked: Mutex::default(),
            script,
            funding: Mutex::new(Script::Proved),
            funds: AtomicU32::new(0),
            answers: Mutex::default(),
            key: Mutex::new(DerivationPath::from_str(LOCK_KEY).unwrap()),
            applied: Mutex::default(),
            signed: Mutex::default(),
            syncs: AtomicU32::new(0),
            spendable: Spendable {
                duffs: 10_000_000_000,
                inputs: 1,
                protected: 0,
                held_duffs: 0,
                held_reason: None,
            },
            coins: vec![10_000_000_000],
            hold: None,
            syncing: AtomicBool::new(false),
            no_peers: AtomicBool::new(false),
            startup_held: AtomicBool::new(false),
            receive: PlatformAddress::P2pkh([0x42; 20]),
            in_fund: AtomicBool::new(false),
            fund_gate: Mutex::default(),
            proof_hold: Mutex::default(),
            apply_gate: Mutex::default(),
            signed_gate: Mutex::default(),
            lock_vault_in_apply: AtomicBool::new(false),
            core: Mutex::default(),
            core_built: Mutex::default(),
            core_drained: Mutex::default(),
            core_fenced: Mutex::default(),
            landed: Mutex::default(),
            waits: AtomicU32::new(0),
            spent: Mutex::default(),
            recovered: Mutex::default(),
        }
    }

    /// Platform's proved state reads `read` for the lock at `at`.
    fn proves(&self, at: OutPoint, read: SpentRead) {
        self.spent.lock().unwrap().insert(at, read);
    }

    /// The next apply signs with the lock's key, then ends as `answer`.
    fn answer(&self, answer: Answer) {
        self.answers.lock().unwrap().push_back((true, answer));
    }

    /// The next apply ends as `answer` before any signature.
    fn refuse(&self, answer: Answer) {
        self.answers.lock().unwrap().push_back((false, answer));
    }

    fn applied(&self) -> Vec<OutPoint> {
        (self.applied.lock().unwrap().iter())
            .map(|(o, _)| *o)
            .collect()
    }

    /// The tracked lock `n`, of one credit output of `duffs` paying the
    /// lock key, of the fund's type.
    fn lock(&self, n: u8, duffs: u64, status: AssetLockStatus, proof: bool) -> TrackedAssetLock {
        let tx = conformance::transaction(n, 1, duffs, &self.script);
        conformance::tracked(
            &tx,
            0,
            AssetLockFundingType::AssetLockAddressTopUp,
            status,
            proof,
        )
    }

    fn track(&self, row: TrackedAssetLock) {
        self.tracked.lock().unwrap().push(row);
    }

    fn outpoint(&self, i: usize) -> OutPoint {
        self.tracked.lock().unwrap()[i].out_point
    }

    /// The next scripted apply: signs with `key` first when scripted to,
    /// then ends as its answer.
    #[allow(clippy::result_large_err)]
    async fn scripted<S>(
        &self,
        outpoint: OutPoint,
        signer: &S,
    ) -> Result<Option<u64>, PlatformWalletError>
    where
        S: key_wallet::Signer<Error = dw_vault::SignerError> + Send + Sync,
    {
        let (sign, answer) = (self.answers.lock().unwrap().pop_front()).expect("a scripted apply");
        if sign {
            if self.lock_vault_in_apply.swap(false, Ordering::SeqCst) {
                self.session.vault.lock();
            }
            let path = self.key.lock().unwrap().clone();
            let signed = key_wallet::Signer::sign_ecdsa(signer, &path, [7; 32]).await;
            self.signed.lock().unwrap().push(signed.is_ok());
            let gate = self.signed_gate.lock().unwrap().take();
            if let Some((waiting, release)) = gate {
                waiting.notify_one();
                release.notified().await;
            }
        }
        match answer {
            Answer::Done(gained) => Ok(gained),
            Answer::Consumed { of } => Err(PlatformWalletError::AssetLockAlreadyConsumed(
                of.unwrap_or(outpoint),
            )),
            Answer::Unrecorded => Err(conformance::unrecorded_consumed()),
            Answer::PersistFailed => Err(PlatformWalletError::Persistence(
                "database is locked".into(),
            )),
            Answer::Failed => Err(PlatformWalletError::TransactionBroadcast(
                "broadcast failed".into(),
            )),
            Answer::Panics => panic!("the apply panics"),
            Answer::RetriedConsumed => Err(PlatformWalletError::AssetLockAlreadyConsumed(outpoint)),
        }
    }

    /// The tracked lock at `outpoint` ChainLocked, with its proof.
    fn prove(&self, outpoint: OutPoint) {
        let mut tracked = self.tracked.lock().unwrap();
        let row = tracked
            .iter_mut()
            .find(|l| l.out_point == outpoint)
            .unwrap();
        *row = conformance::tracked(
            &row.transaction,
            outpoint.vout,
            row.funding_type,
            AssetLockStatus::ChainLocked,
            true,
        );
    }
}

impl FundLib for FakeFund {
    fn network(&self) -> Network {
        self.network
    }

    async fn refresh_protocol_version(&self) -> u32 {
        self.platform_reads.fetch_add(1, Ordering::SeqCst);
        self.protocol_version()
    }

    async fn answered_protocol_version(&self) -> Result<u32, PlatformError> {
        if self.silent.load(Ordering::SeqCst) {
            return Err(PlatformError::Unavailable);
        }
        if self.newer.load(Ordering::SeqCst) {
            return Err(PlatformError::RulesUnsupported);
        }
        Ok(self.refresh_protocol_version().await)
    }

    fn protocol_version(&self) -> u32 {
        self.version.max(self.risen.load(Ordering::SeqCst))
    }

    async fn fund_lock_rows(&self) -> Vec<KindLock> {
        fund::fund_rows(&*self.tracked.lock().unwrap())
    }

    async fn spent(&self, outpoint: OutPoint) -> SpentRead {
        self.platform_reads.fetch_add(1, Ordering::SeqCst);
        (self.spent.lock().unwrap().get(&outpoint)).map_or(SpentRead::Unread, |r| *r)
    }

    async fn credit_script(&self, outpoint: OutPoint) -> Option<ScriptBuf> {
        let gate = self.apply_gate.lock().unwrap().take();
        if let Some((waiting, release)) = gate {
            waiting.notify_one();
            release.notified().await;
        }
        fund::credit_script_of(&*self.tracked.lock().unwrap(), outpoint)
    }

    async fn coin_values(&self) -> Result<Vec<u64>, PlatformError> {
        Ok(self.coins.clone())
    }

    async fn spendable(&self) -> Result<Spendable, PlatformError> {
        Ok(self.spendable)
    }

    async fn fee_bound(&self) -> Result<u64, PlatformError> {
        self.session.fee_bound_worst(self.wallet).await
    }

    fn no_peers(&self) -> bool {
        self.no_peers.load(Ordering::SeqCst)
    }

    fn funding_hold(&self) -> Option<RegistrationWait> {
        if self.startup_held.load(Ordering::SeqCst) {
            // As the library's: a closed session holds.
            let Ok(startup) = self.session.dashpay_startup(&self.wallet) else {
                return Some(RegistrationWait::Sync);
            };
            if let Some(wait) = super::registration_flow::startup_hold(startup.startup) {
                return Some(wait);
            }
        }
        if self.syncing.load(Ordering::SeqCst) {
            return Some(RegistrationWait::Sync);
        }
        self.hold
    }

    async fn funding_permit(
        &self,
        lease: &Lease,
        step: String,
        key: FundingKey,
        duffs: u64,
    ) -> Result<CallPermit, FundError> {
        let fence = (self.session.coin_fence(lease.wallet).await)
            .map_err(|e| FundError::Refused(e.into()))?;
        (self.session)
            .funding_call_permit(lease, step.clone(), duffs, step, key, fence)
            .await
            .map_err(FundError::Refused)
    }

    /// A new lock (transaction `0x70 + n`) signed by the permit's funding
    /// signer and recorded as the step's own, as the script says.
    async fn fund(&self, duffs: u64, permit: &CallPermit) -> Result<OutPoint, FundError> {
        permit
            .funding_signer()
            .map_err(|e| FundError::Refused(e.into()))?;
        self.in_fund.store(true, Ordering::SeqCst);
        let gate = self.fund_gate.lock().unwrap().take();
        if let Some(gate) = gate {
            gate.notified().await;
        }
        let n = self.funds.fetch_add(1, Ordering::SeqCst) as u8 + 0x70;
        let script = *self.funding.lock().unwrap();
        let (status, proof) = match script {
            Script::LostUntracked => {
                permit.note_signed([0xfe; 32]);
                return Err(FundError::Failed(PlatformError::Unavailable));
            }
            Script::RefusedMidway { input } => {
                let signer = permit.funding_signer().unwrap();
                let path = self.key.lock().unwrap().clone();
                let other = DerivationPath::from_str("m/9'/1'/3'/0'/0").unwrap();
                let lock = self.lock(n, duffs, AssetLockStatus::Built, false);
                let sighash = lock.out_point.txid.to_byte_array();
                (key_wallet::Signer::sign_ecdsa(&signer, &path, sighash).await).unwrap();
                assert!(match input {
                    true =>
                        (key_wallet::Signer::sign_ecdsa(&signer, &other, [2; 32]).await).is_err(),
                    false => (key_wallet::Signer::public_key(&signer, &other).await).is_err(),
                });
                let again = key_wallet::Signer::sign_ecdsa(&signer, &path, sighash).await;
                assert!(again.is_err(), "the call signs nothing more");
                return Err(fund_error(PlatformWalletError::AssetLockTransaction(
                    "Asset lock builder failed: refused".into(),
                )));
            }
            Script::Short => {
                return Err(FundError::Insufficient {
                    needed: permit.funding_charge(),
                    available: 0,
                });
            }
            Script::TooMany => {
                return Err(FundError::TooManyInputs {
                    max: MAX_LOCK_INPUTS as u64,
                });
            }
            Script::RemovedBeforeSend => {
                permit.note_signed([0xfe; 32]);
                return Err(fund_error(PlatformWalletError::WalletRemovedBeforeSend(
                    "w".into(),
                )));
            }
            Script::OverInputCap => {
                permit.note_signed([0xfe; 32]);
                return Err(fund_error(PlatformWalletError::AssetLockTooManyInputs {
                    resumed: false,
                    count: 101,
                    max: 100,
                }));
            }
            Script::Proved => (AssetLockStatus::InstantSendLocked, true),
            _ => (AssetLockStatus::Broadcast, false),
        };
        let row = self.lock(n, duffs, status, proof);
        let outpoint = row.out_point;
        let sighash = outpoint.txid.to_byte_array();
        permit.note_signed(sighash);
        self.session.leases.record_signed_locks(
            self.wallet,
            &[StoredLock {
                txid: outpoint.txid,
                inputs: (row.transaction.input.iter())
                    .map(|i| i.previous_output)
                    .collect(),
                sighashes: Some(vec![sighash]),
                built: true,
            }],
        );
        let refused = || PlatformWalletError::TransactionBroadcast("no connected peers".to_owned());
        match script {
            Script::LostRecorded => return Err(FundError::Failed(PlatformError::Unavailable)),
            Script::NoPeers => return Err(fund_error(refused())),
            Script::NoPeersKept { on_disk_only } => {
                match on_disk_only {
                    true => on_disk(&self.session, self.wallet, row).await,
                    false => track_in_wallet(&self.session, self.wallet, row).await,
                }
                return Err(fund_error(refused()));
            }
            _ => {}
        }
        self.track(row);
        if script == Script::UnprovedErr {
            return Err(FundError::Refused(PlatformError::Unavailable));
        }
        Ok(outpoint)
    }

    async fn may_send(&self, outpoint: OutPoint) -> Result<(), CreditsError> {
        if self.landed.lock().unwrap().contains(&outpoint) {
            return Ok(());
        }
        let version = self.answered_protocol_version().await?;
        let rules = super::protocol::platform_version(version)?;
        super::own_address_end::for_credits(rules)
    }

    async fn wait_proof(&self, _: OutPoint, _: Duration) -> Result<(), FundError> {
        self.waits.fetch_add(1, Ordering::SeqCst);
        if let Some(why) = self.held.lock().unwrap().take() {
            return Err(FundError::Held(Box::new(why)));
        }
        crate::coins::pause_at(&self.proof_hold).await;
        Err(FundError::Refused(PlatformError::Unavailable))
    }

    async fn receive_address(&self) -> Result<PlatformAddress, PlatformError> {
        Ok(self.receive)
    }

    /// Signs with `key` through the signer it is handed, as the library's
    /// transition does, then answers as scripted.
    async fn apply<S>(
        &self,
        outpoint: OutPoint,
        to: PlatformAddress,
        signer: &S,
    ) -> Result<Option<u64>, PlatformWalletError>
    where
        S: key_wallet::ExtendedPubKeySigner
            + key_wallet::Signer<Error = dw_vault::SignerError>
            + Send
            + Sync,
    {
        self.applied.lock().unwrap().push((outpoint, to));
        self.scripted(outpoint, signer).await
    }

    async fn shield_lock_rows(&self) -> Vec<KindLock> {
        (self.tracked.lock().unwrap().iter())
            .filter(|l| l.funding_type == AssetLockFundingType::AssetLockShieldedAddressTopUp)
            .map(KindLock::of_row)
            .collect()
    }

    /// As the library's: a proved apply records the tracked lock
    /// `Consumed`.
    async fn apply_remainder<S>(
        &self,
        outpoint: OutPoint,
        to: PlatformAddress,
        signer: &S,
    ) -> Result<Option<u64>, PlatformWalletError>
    where
        S: key_wallet::ExtendedPubKeySigner
            + key_wallet::Signer<Error = dw_vault::SignerError>
            + Send
            + Sync,
    {
        self.recovered.lock().unwrap().push((outpoint, to));
        let applied = self.scripted(outpoint, signer).await;
        if applied.is_ok() {
            let mut tracked = self.tracked.lock().unwrap();
            if let Some(row) = tracked.iter_mut().find(|l| l.out_point == outpoint) {
                row.status = AssetLockStatus::Consumed;
            }
        }
        applied
    }

    async fn sync_now(&self) {
        self.syncs.fetch_add(1, Ordering::SeqCst);
    }

    async fn core_coins(
        &self,
        _: &crate::coins::CoinFence,
        include_mixed: bool,
    ) -> Result<super::core_max::CoreCoins, PlatformError> {
        let mut read = self.core.lock().unwrap().clone();
        if !include_mixed {
            let (mixed, core): (Vec<_>, Vec<_>) =
                read.coins.into_iter().partition(|c| c.fully_mixed);
            read.left_duffs += mixed.iter().map(|c| c.value).sum::<u64>();
            read.coins = core;
        }
        Ok(read)
    }

    /// The library's drain build (`core_built`'s coins, else the plan's)
    /// shown to and signed by the call's drain signer, then tracked as a
    /// proved lock of its credit and recorded as the step's own.
    async fn fund_core_max(
        &self,
        coins: &[super::shield_drain::DrainCoin],
        total_duffs: u64,
        minimum_lock_duffs: u64,
        permit: &CallPermit,
    ) -> Result<OutPoint, FundError> {
        use super::shielded_tests::{fake_credit_script, sign_fake_drain};
        let free = self.session.try_coin_fence(self.wallet).await.unwrap();
        self.core_fenced.lock().unwrap().push(free.is_none());
        drop(free);
        let signer = super::shield_drain::drain_signer(
            permit,
            coins,
            total_duffs,
            minimum_lock_duffs,
            fake_credit_script(),
            true,
        )?;
        let built = (self.core_built.lock().unwrap().clone()).unwrap_or_else(|| coins.to_vec());
        let (tx, sighashes) = sign_fake_drain(&signer, permit, &built).await?;
        let n = self.funds.fetch_add(1, Ordering::SeqCst) as u8 + 0x70;
        let row = self.lock(
            n,
            tx.output[0].value,
            AssetLockStatus::InstantSendLocked,
            true,
        );
        let outpoint = row.out_point;
        let inputs: Vec<OutPoint> = built.iter().map(|c| c.outpoint).collect();
        self.session.leases.record_signed_locks(
            self.wallet,
            &[StoredLock {
                txid: outpoint.txid,
                inputs: inputs.clone(),
                sighashes: Some(sighashes),
                built: true,
            }],
        );
        self.core_drained.lock().unwrap().push(inputs);
        self.track(row);
        Ok(outpoint)
    }
}

type ApplyGate = (Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>);

fn run<T: Send + 'static, Fut>(
    fx: &Fixture,
    lib: &Arc<FakeFund>,
    body: impl FnOnce(Arc<NetworkSession>, Arc<FakeFund>) -> Fut,
) -> T
where
    Fut: std::future::Future<Output = T> + Send + 'static,
{
    let fut = body(Arc::clone(&fx.s), Arc::clone(lib));
    fx.engine.block_on(fut)
}

fn code<T: std::fmt::Debug>(r: Result<T, CreditsError>) -> &'static str {
    r.unwrap_err().code()
}

/// A `PlatformOp` grant of `max_duffs` (and `max_credits`).
fn grant(fx: &Fixture, max_duffs: u64, max_credits: u64) -> String {
    let purpose = dw_vault::GrantPurpose::PlatformOp {
        max_duffs,
        max_credits,
    };
    let granted =
        fx.s.vault
            .authorize(purpose, Some(&fx.wallet.0), dw_vault::Credential::None);
    granted.unwrap().id
}

pub(super) fn quote_of(
    fx: &Fixture,
    lib: &Arc<FakeFund>,
    duffs: u64,
) -> Result<PlatformFundQuote, CreditsError> {
    let wallet = fx.wallet;
    run(fx, lib, move |s, lib| async move {
        fund::quote(&s, wallet, &*lib, FundAmount::Duffs { duffs }).await
    })
}

/// What a quote of `duffs` asks for: the amount and the wallet's
/// `fee_bound_worst`, exactly what the funding call's permit charges.
fn exact_grant(fx: &Fixture, duffs: u64) -> u64 {
    let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
    duffs
        + fx.engine
            .block_on(async move { s.fee_bound_worst(wallet).await })
            .unwrap()
}

/// A fund of 1,000,000 duffs under exactly its quote's grant, its apply
/// (if any) answered as scripted.
pub(super) fn fund_of(
    fx: &Fixture,
    lib: &Arc<FakeFund>,
) -> Result<PlatformFundOutcome, CreditsError> {
    let (wallet, grant) = (fx.wallet, grant(fx, exact_grant(fx, 1_000_000), 0));
    run(fx, lib, move |s, lib| async move {
        fund::fund(
            &s,
            wallet,
            &*lib,
            FundAmount::Duffs { duffs: 1_000_000 },
            &grant,
        )
        .await
    })
}

/// "Check again" on the pending fund of `outpoint`.
fn resume_of(
    fx: &Fixture,
    lib: &Arc<FakeFund>,
    outpoint: OutPoint,
) -> Result<PlatformFundState, CreditsError> {
    let (wallet, grant) = (fx.wallet, grant(fx, 1, 0));
    let txid = outpoint.txid.to_string();
    run(fx, lib, move |s, lib| async move {
        fund::resume(&s, wallet, &*lib, &txid, &grant).await
    })
    .map(|o| o.state)
}

/// The pending funds: `(txid, proved, consumption_unknown)`.
fn pending_of(fx: &Fixture, lib: &Arc<FakeFund>) -> Vec<(String, bool, bool)> {
    let wallet = fx.wallet;
    let pending = run(fx, lib, move |s, lib| async move {
        fund::pending(&s, wallet, &*lib).await.unwrap()
    });
    (pending.into_iter())
        .map(|p| (p.txid, p.proved, p.consumption_unknown))
        .collect()
}

fn fee() -> u64 {
    calculate_address_funding_from_asset_lock_min_required_fee(0, 1, running())
}

/// What Drive charges to apply a zero-input, one-output address funding from
/// an asset lock, at each protocol version since address funds: at most the
/// quote's Platform fee, so the review's "at least" holds. The first funding
/// of an address also pays to store it.
#[cfg(feature = "fee-meter")]
#[test]
fn single_output_asset_lock_funding_fee() {
    use dpp::asset_lock::reduced_asset_lock_value::AssetLockValue;
    use dpp::block::block_info::BlockInfo;
    use dpp::identity::KeyType;
    use dpp::platform_value::Bytes36;
    use dpp::version::PlatformVersion;
    use drive::util::batch::drive_op_batch::AddressFundsOperationType;
    use drive::util::batch::{DriveOperation, SystemOperationType};
    use drive::util::test_helpers::setup::setup_drive_with_initial_state_structure;

    let lock_value = 5_000_000_000;
    let address = PlatformAddress::P2pkh([0x42; 20]);
    let block = BlockInfo::default();
    for protocol in 11..=PlatformVersion::latest().protocol_version {
        let version = PlatformVersion::get(protocol).unwrap();
        let drive = setup_drive_with_initial_state_structure(Some(version));
        for n in 1..=2 {
            let operations = vec![
                DriveOperation::SystemOperation(SystemOperationType::AddToSystemCredits {
                    amount: lock_value,
                }),
                DriveOperation::SystemOperation(SystemOperationType::AddUsedAssetLock {
                    asset_lock_outpoint: Bytes36([n; 36]),
                    asset_lock_value: AssetLockValue::new(
                        lock_value,
                        vec![0; 25],
                        0,
                        vec![],
                        version,
                    )
                    .unwrap(),
                }),
                DriveOperation::AddressFundsOperation(
                    AddressFundsOperationType::AddBalanceToAddress {
                        address,
                        balance_to_add: lock_value,
                    },
                ),
            ];
            let mut fee = drive
                .apply_drive_operations(operations, true, &block, None, version)
                .unwrap();
            let hashing = &version.fee_version.hashing;
            let blocks = version.system_limits.max_state_transition_size.div_ceil(64);
            fee.processing_fee += hashing.single_sha256_base
                + blocks * hashing.sha256_per_block
                + KeyType::ECDSA_HASH160
                    .signature_verify_cost(version)
                    .unwrap();
            // The SDK raises the fee by one percent a retry, fourteen at most.
            fee.apply_user_fee_increase(14);
            let charged = fee.total_base_fee();
            let quoted = fund::fee_credits(version);
            assert!(
                charged <= quoted,
                "protocol {protocol}, funding {n}: charged {charged}, quoted {quoted}"
            );
        }
    }
}

fn settled(fx: &Fixture) -> std::collections::HashSet<Txid> {
    (fx.engine.block_on(fx.s.leases.top_ups_settled(fx.wallet))).unwrap()
}

/// [`locks::finish`] of `outpoint` over the kind, its lease of a new
/// grant; whether that lease was asked for; and the outcomes of the calls
/// it recorded.
fn finish_with_outcomes(
    fx: &Fixture,
    lib: &Arc<FakeFund>,
    outpoint: OutPoint,
) -> (Result<LockFinish, PlatformError>, bool, Vec<FlowOutcome>) {
    let (wallet, grant) = (fx.wallet, grant(fx, 1, 0));
    let (kept, begun) = (Arc::new(Mutex::new(None)), Arc::new(AtomicBool::new(false)));
    let (keep, asked) = (Arc::clone(&kept), Arc::clone(&begun));
    let finished = run(fx, lib, move |s, lib| async move {
        let kind = FundLocks::new(&s, wallet, &*lib);
        let leases = Arc::clone(&s);
        let lease_of = || async move {
            asked.store(true, Ordering::SeqCst);
            let lease =
                (leases.begin_lease(wallet, FlowKind::PlatformAddressFund, &[grant])).await?;
            *keep.lock().unwrap() = Some(lease.clone());
            Ok::<_, PlatformError>(lease)
        };
        locks::finish(&kind, outpoint, lease_of).await
    });
    let kept: Option<Lease> = kept.lock().unwrap().take();
    let outcomes = (kept.as_ref()).map_or_else(Vec::new, conformance::call_outcomes);
    (finished, begun.load(Ordering::SeqCst), outcomes)
}

fn finish(
    fx: &Fixture,
    lib: &Arc<FakeFund>,
    outpoint: OutPoint,
) -> (Result<LockFinish, PlatformError>, bool) {
    let (finished, asked, _) = finish_with_outcomes(fx, lib, outpoint);
    (finished, asked)
}

/// [`locks::detect`] over the kind, nothing reported used.
fn listed(fx: &Fixture, lib: &Arc<FakeFund>) -> Result<Vec<UnfinishedLock>, PlatformError> {
    let wallet = fx.wallet;
    run(fx, lib, move |s, lib| async move {
        locks::detect(&FundLocks::new(&s, wallet, &*lib)).await
    })
}

fn state_of(fx: &Fixture, lib: &Arc<FakeFund>) -> Vec<(OutPoint, UnfinishedState)> {
    (listed(fx, lib).unwrap().into_iter())
        .map(|l| (OutPoint::new(l.txid.parse().unwrap(), l.vout), l.state))
        .collect()
}

/// The kind's settled and unknown records, as a finish reads them.
fn marks(fx: &Fixture, lib: &Arc<FakeFund>) -> (Marks, Marks) {
    let wallet = fx.wallet;
    run(fx, lib, move |s, lib| async move {
        let kind = FundLocks::new(&s, wallet, &*lib);
        (kind.settled_locks().await, kind.unknown_locks().await)
    })
}

/// The kind's locks Platform reported used, as a read finds them.
fn reported(fx: &Fixture, lib: &Arc<FakeFund>) -> HashSet<OutPoint> {
    let wallet = fx.wallet;
    run(fx, lib, move |s, lib| async move {
        FundLocks::new(&s, wallet, &*lib).reported_locks().await
    })
}

/// The quote: the lock, its Core fee bound, Platform's fee estimate (dpp's
/// minimum for one output, 56,000 duffs' worth at the pin) out of the
/// lock's credits, the receive address, and a grant of duffs only. The
/// least fund is one duff above that fee.
#[test]
fn a_fund_quote_names_the_fee_the_minimum_and_the_address() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    assert_eq!(fee(), 56_000_000);
    let q = quote_of(&fx, &lib, 1_000_000).unwrap();
    let total = exact_grant(&fx, 1_000_000);
    assert_eq!(
        (q.duffs, q.fee_duffs, q.total_duffs),
        (1_000_000, total - 1_000_000, total)
    );
    assert_eq!((q.fee_credits, q.credits), (fee(), 1_000_000_000 - fee()));
    assert_eq!(q.to, lib.receive.to_bech32m_string(Network::Testnet));
    assert_eq!((q.grant.max_duffs, q.grant.max_credits), (total, 0));
    let min = fee() / 1_000 + 1;
    assert_eq!(quote_of(&fx, &lib, min).unwrap().credits, 1_000);
    assert_eq!(
        quote_of(&fx, &lib, min - 1).unwrap_err(),
        CreditsError::BelowMinimum { min, max: None }
    );
}

/// Core falling short, a blocking hold and a lock of more than 50 coins are
/// refused before anything is signed; below address funds the feature is
/// off.
#[test]
fn a_fund_quote_refuses_what_core_cannot_fund() {
    let fx = Fixture::new(0);
    let with = |f: fn(&mut FakeFund)| {
        let mut lib = FakeFund::new(&fx);
        f(&mut lib);
        quote_of(&fx, &Arc::new(lib), 1_000_000)
    };
    assert_eq!(
        with(|l| l.spendable.duffs = 1_000_500).unwrap_err(),
        CreditsError::FundingInsufficient {
            needed: exact_grant(&fx, 1_000_000),
            available: 1_000_500,
            held: Some(0),
            held_reason: None,
        }
    );
    assert_eq!(
        code(with(|l| l.spendable.protected = 1)),
        "credits.coins_locked"
    );
    assert_eq!(
        with(|l| l.coins = vec![20_700; 60]).unwrap_err(),
        CreditsError::TooManyInputs {
            inputs: 51,
            max: 50
        }
    );
    assert_eq!(code(with(|l| l.version = 10)), "platform.feature_off");
}

/// A fund locks the Core coins under its own step and applies that lock,
/// proved, to the receive address: the lock settles in the journal, pends
/// no more, and its activity row is done with the credits the proof shows
/// (at most the lock's).
#[test]
fn a_fund_applies_its_own_lock_to_the_receive_address() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    lib.answer(Answer::Done(Some(944_000_000)));
    let out = fund_of(&fx, &lib).unwrap();
    let outpoint = lib.outpoint(0);
    assert_eq!(out.txid, outpoint.txid.to_string());
    assert_eq!(
        out.state,
        PlatformFundState::Applied {
            credits: 944_000_000
        }
    );
    assert_eq!(*lib.applied.lock().unwrap(), [(outpoint, lib.receive)]);
    assert!(settled(&fx).contains(&outpoint.txid));
    assert!(marks(&fx, &lib).0.outpoints.contains(&outpoint));
    assert!(pending_of(&fx, &lib).is_empty());
    assert_eq!(*lib.signed.lock().unwrap(), [true]);
    assert_eq!(lib.syncs.load(Ordering::SeqCst), 1, "the settle syncs");
    let (s, wallet, txid) = (Arc::clone(&fx.s), fx.wallet, out.txid.clone());
    let recorded = (fx.engine)
        .block_on(async move { platform_moves::fund_address(&s, wallet, &txid).await })
        .unwrap();
    assert_eq!(
        recorded,
        Some(lib.receive.to_bech32m_string(Network::Testnet))
    );

    // A rise beyond the lock's credits is not the fund's.
    lib.answer(Answer::Done(Some(5_000_000_000)));
    let out = fund_of(&fx, &lib).unwrap();
    assert_eq!(
        out.state,
        PlatformFundState::Applied {
            credits: 1_000_000_000
        }
    );
}

#[test]
fn platform_fund_move_progress_follows_the_lock_and_apply() {
    use super::shielded::move_progress;
    use crate::{EngineEvent, MoveProgressStatus as Status, MoveStage as Stage};

    for (funding, apply) in [
        (Script::Proved, Some(true)),
        (Script::Proved, Some(false)),
        (Script::Unproved, None),
        (Script::LostUntracked, None),
    ] {
        let fx = Fixture::new(0);
        let lib = Arc::new(FakeFund::new(&fx));
        *lib.funding.lock().unwrap() = funding;
        match apply {
            Some(true) => lib.answer(Answer::Done(Some(944_000_000))),
            Some(false) => lib.refuse(Answer::Failed),
            None => {}
        }
        let wallet = fx.wallet;
        let grant = grant(&fx, exact_grant(&fx, 1_000_000), 0);
        let out = run(&fx, &lib, move |s, lib| async move {
            move_progress::report_credits(
                &s,
                wallet,
                Some(1505),
                fund::fund(
                    &s,
                    wallet,
                    &*lib,
                    FundAmount::Duffs { duffs: 1_000_000 },
                    &grant,
                ),
                fund::progress_outcome,
            )
            .await
        });
        let mut expected = vec![
            (Stage::CheckTransfer, Status::Running),
            (Stage::CoreAssetLock, Status::Running),
        ];
        match apply {
            Some(true) => {
                assert!(matches!(
                    out.unwrap().state,
                    PlatformFundState::Applied { .. }
                ));
                expected.extend([
                    (Stage::PlatformSubmission, Status::Running),
                    (Stage::CreditPlatform, Status::Running),
                    (Stage::CreditPlatform, Status::Done),
                ]);
            }
            Some(false) => {
                let PlatformFundState::NotApplied { error } = out.unwrap().state else {
                    panic!("an unsigned apply must be refused");
                };
                expected.extend([
                    (Stage::PlatformSubmission, Status::Running),
                    (Stage::PlatformSubmission, Status::Failed { code: error }),
                ]);
            }
            None => {
                if funding == Script::Unproved {
                    assert_eq!(out.unwrap().state, PlatformFundState::ProofWaiting);
                } else {
                    assert_eq!(code(out), "platform.broadcast_unknown");
                }
                expected.push((Stage::CoreAssetLock, Status::Pending));
            }
        }
        let events = (fx.events.0.lock().unwrap().iter())
            .filter_map(|event| match event {
                EngineEvent::MoveProgress {
                    network,
                    wallet_id,
                    progress_id,
                    stage,
                    status,
                } => {
                    assert_eq!(network, fx.s.network());
                    assert_eq!((*wallet_id, *progress_id), (wallet, 1505));
                    Some((*stage, status.clone()))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(events, expected);
    }
}

#[test]
fn a_late_shortfall_reports_the_held_coin_on_a_platform_fund() {
    let fx = Fixture::new(0);
    let mut lib = FakeFund::new(&fx);
    lib.spendable.held_duffs = 100_000_000;
    lib.spendable.held_reason = Some(super::MaxHeldReason::UserLocked);
    *lib.funding.lock().unwrap() = Script::Short;
    assert_eq!(
        fund_of(&fx, &Arc::new(lib)).unwrap_err(),
        CreditsError::FundingInsufficient {
            needed: exact_grant(&fx, 1_000_000),
            available: 0,
            held: Some(100_000_000),
            held_reason: Some(super::MaxHeldReason::UserLocked)
        }
    );
}

#[test]
fn a_platform_quote_names_an_unresolved_step_despite_free_coins() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    quote_of(&fx, &lib, 1_000_000).unwrap();
    *lib.funding.lock().unwrap() = Script::LostRecorded;
    let refused = fund_of(&fx, &lib).unwrap_err();
    assert_eq!(refused.code(), "platform.broadcast_unknown");
    assert_eq!(quote_of(&fx, &lib, 1_000_000).unwrap_err(), refused);
    let shield = super::shielded_tests::FakeShielded::default();
    fx.engine
        .block_on(super::shielded_pool::shield_quote(
            &fx.s, fx.wallet, &shield, 1_000_000,
        ))
        .unwrap();
}

/// The step holds a fund's lock at most once: a funding whose outcome is
/// unknown (signed, nothing tracked) is never funded again, and every later
/// fund is refused on it.
#[test]
fn the_fund_step_is_held_once() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    *lib.funding.lock().unwrap() = Script::LostUntracked;
    let unknown = |r: Result<PlatformFundOutcome, CreditsError>| match r {
        Err(CreditsError::Platform(PlatformError::BroadcastUnknown { artifact })) => artifact,
        other => panic!("not broadcast_unknown: {other:?}"),
    };
    assert_eq!(unknown(fund_of(&fx, &lib)), "paddr/0/funding");
    *lib.funding.lock().unwrap() = Script::Proved;
    assert_eq!(unknown(fund_of(&fx, &lib)), "paddr/0/funding");
    assert_eq!(lib.funds.load(Ordering::SeqCst), 1, "funded once");
}

/// The input cap's refusal leaves nothing out: the next fund is not held.
#[test]
fn a_fund_of_more_than_50_coins_leaves_its_step_free() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    *lib.funding.lock().unwrap() = Script::TooMany;
    assert_eq!(
        fund_of(&fx, &lib).unwrap_err(),
        CreditsError::TooManyInputs {
            inputs: 51,
            max: 50
        }
    );
    assert!(fund::next_step(&fx.s, fx.wallet).is_ok());
}

/// A fund whose wallet was removed or re-created after its lock was
/// signed, before the library tracked it: the released signature leaves
/// the step `MaybeSent`, so the call reads `broadcast_unknown` for it, not
/// the library's error, and the next fund is refused on the step.
#[test]
fn a_fund_whose_wallet_left_after_its_signature_reads_broadcast_unknown() {
    refused_after_the_signature(Script::RemovedBeforeSend);
}

/// A fund the library refuses over the asset lock's input cap after
/// signing it reads the same.
#[test]
fn a_fund_over_the_asset_lock_input_cap_reads_broadcast_unknown() {
    refused_after_the_signature(Script::OverInputCap);
}

fn refused_after_the_signature(script: Script) {
    const STEP: &str = "paddr/0/funding";
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    *lib.funding.lock().unwrap() = script;
    let unknown = |r: Result<PlatformFundOutcome, CreditsError>| match r {
        Err(CreditsError::Platform(PlatformError::BroadcastUnknown { artifact })) => artifact,
        other => panic!("not broadcast_unknown: {other:?}"),
    };
    assert_eq!(unknown(fund_of(&fx, &lib)), STEP);
    assert_eq!(
        fx.s.leases.funding_status(fx.wallet, STEP),
        Some(super::flows::DispatchState::MaybeSent)
    );
    *lib.funding.lock().unwrap() = Script::Proved;
    assert_eq!(unknown(fund_of(&fx, &lib)), STEP);
    assert_eq!(lib.funds.load(Ordering::SeqCst), 1, "funded once");
    assert!(pending_of(&fx, &lib).is_empty());
    assert!(settled(&fx).is_empty());
}

/// A lock out without its proof waits ("Pending — finish"): it is listed,
/// refuses the next fund, and "Check again" without a proof applies
/// nothing.
#[test]
fn a_lock_waiting_for_its_proof_pends_and_blocks_the_next_fund() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    *lib.funding.lock().unwrap() = Script::Unproved;
    let out = fund_of(&fx, &lib).unwrap();
    assert_eq!(out.state, PlatformFundState::ProofWaiting);
    assert_eq!(
        serde_json::to_value(&out).unwrap()["pending_dispatch"],
        "broadcast"
    );
    assert_eq!(pending_of(&fx, &lib), [(out.txid.clone(), false, false)]);
    assert_eq!(
        quote_of(&fx, &lib, 1_000_000).unwrap_err(),
        CreditsError::FundPending { txid: out.txid }
    );
    let outpoint = lib.outpoint(0);
    assert_eq!(
        resume_of(&fx, &lib, outpoint).unwrap(),
        PlatformFundState::ProofWaiting
    );
    assert!(lib.applied().is_empty());
}

/// A fund interrupted after its lock (no apply yet) resumes the same
/// outpoint once the proof is in, to the address it was recorded for,
/// never a new lock.
#[test]
fn an_interrupted_fund_resumes_the_same_outpoint_never_a_new_lock() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    *lib.funding.lock().unwrap() = Script::Unproved;
    fund_of(&fx, &lib).unwrap();
    let outpoint = lib.outpoint(0);
    lib.prove(outpoint);
    // The receive address moved on meanwhile.
    let mut moved = FakeFund::new(&fx);
    moved.receive = PlatformAddress::P2pkh([0x43; 20]);
    *moved.tracked.lock().unwrap() = lib.tracked.lock().unwrap().clone();
    let lib = Arc::new(moved);
    lib.answer(Answer::Done(None));
    let state = resume_of(&fx, &lib, outpoint).unwrap();
    assert_eq!(
        state,
        PlatformFundState::Applied {
            credits: 1_000_000_000 - fee()
        }
    );
    assert_eq!(
        *lib.applied.lock().unwrap(),
        [(outpoint, PlatformAddress::P2pkh([0x42; 20]))]
    );
    assert_eq!(lib.funds.load(Ordering::SeqCst), 0, "no new lock");
    assert!(pending_of(&fx, &lib).is_empty());
}

/// A failure after signing is no settle evidence: the lock pends
/// "Checking" however often a resume hears it, blocks no new fund, and
/// each resume applies the same outpoint. Platform's "already consumed"
/// for that outpoint, its proved state saying the same, is kept as
/// reported, not settled: the lock leaves the pending list (finished
/// elsewhere) and is not applied again.
#[test]
fn already_consumed_finishes_the_lock_elsewhere_and_a_failure_reads_checking() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    lib.answer(Answer::Failed);
    let out = fund_of(&fx, &lib).unwrap();
    assert_eq!(out.state, PlatformFundState::ConsumptionUnknown);
    let outpoint = lib.outpoint(0);
    assert_eq!(pending_of(&fx, &lib), [(out.txid.clone(), true, true)]);
    quote_of(&fx, &lib, 1_000_000).unwrap();
    lib.answer(Answer::Failed);
    assert_eq!(
        resume_of(&fx, &lib, outpoint).unwrap(),
        PlatformFundState::ConsumptionUnknown
    );
    assert!(marks(&fx, &lib).1.outpoints.contains(&outpoint));
    assert!(reported(&fx, &lib).is_empty());
    lib.proves(outpoint, SpentRead::Consumed);
    lib.answer(Answer::Consumed { of: None });
    assert_eq!(
        resume_of(&fx, &lib, outpoint).unwrap(),
        PlatformFundState::AlreadyAdded
    );
    assert_eq!(reported(&fx, &lib), HashSet::from([outpoint]));
    assert!(!settled(&fx).contains(&outpoint.txid));
    assert!(marks(&fx, &lib).0.outpoints.is_empty());
    assert!(pending_of(&fx, &lib).is_empty());
    quote_of(&fx, &lib, 1_000_000).unwrap();
    assert_eq!(code(resume_of(&fx, &lib, outpoint)), "invalid_argument");
    assert_eq!(lib.applied(), [outpoint; 3]);
}

/// A refusal before the lock's key signed anything is `NotApplied`: the
/// lock pends, not of unknown consumption, and blocks the next fund.
#[test]
fn a_refused_apply_is_not_applied_and_the_lock_pends() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    lib.refuse(Answer::Failed);
    let out = fund_of(&fx, &lib).unwrap();
    let refused = PlatformError::from(PlatformWalletError::TransactionBroadcast(String::new()));
    assert_eq!(
        out.state,
        PlatformFundState::NotApplied {
            error: refused.code().into()
        }
    );
    assert!(lib.signed.lock().unwrap().is_empty());
    assert_eq!(pending_of(&fx, &lib), [(out.txid.clone(), true, false)]);
    assert_eq!(code(quote_of(&fx, &lib, 1_000_000)), "credits.fund_pending");
}

/// Only this install's fund locks are listed: one no `paddr/` step signed
/// (a restore, another app on the seed) is not, blocks nothing, and is not
/// resumed.
#[test]
fn a_lock_no_fund_step_signed_is_not_listed() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    for status in [
        AssetLockStatus::InstantSendLocked,
        AssetLockStatus::RecoveredFromChain,
    ] {
        let row = lib.lock(9, 1_000_000, status, true);
        let foreign = row.out_point;
        *lib.tracked.lock().unwrap() = vec![row];
        assert!(pending_of(&fx, &lib).is_empty());
        quote_of(&fx, &lib, 1_000_000).unwrap();
        assert_eq!(code(resume_of(&fx, &lib, foreign)), "invalid_argument");
    }
    assert!(lib.applied().is_empty());
}

/// The recovery lists an address-fund lock no step of this install signed
/// (a restore's) and finishes it through the same kind, under its own
/// lease: it pays the receive address, records the lock's fund row there,
/// and settles it on the proved apply; the fund's own list still ignores
/// it.
#[test]
fn the_recovery_finishes_a_lock_no_fund_step_signed() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    lib.track(lib.lock(9, 1_000_000, AssetLockStatus::RecoveredFromChain, true));
    let foreign = lib.outpoint(0);
    assert_eq!(
        listed(&fx, &lib).unwrap(),
        [UnfinishedLock {
            txid: foreign.txid.to_string(),
            vout: 0,
            kind: LockKindId::PlatformAddress,
            duffs: 1_000_000,
            origin: LockOrigin::Restored,
            state: UnfinishedState::Checking,
            remaining_credits: None,
        }]
    );
    assert!(pending_of(&fx, &lib).is_empty());
    lib.answer(Answer::Done(Some(900_000_000)));
    let (finished, asked) = finish(&fx, &lib, foreign);
    assert_eq!(finished.unwrap(), LockFinish::Applied);
    assert!(asked);
    assert_eq!(*lib.applied.lock().unwrap(), [(foreign, lib.receive)]);
    assert!(settled(&fx).contains(&foreign.txid));
    assert!(listed(&fx, &lib).unwrap().is_empty());
    let (s, wallet, txid) = (Arc::clone(&fx.s), fx.wallet, foreign.txid.to_string());
    let recorded = (fx.engine)
        .block_on(async move { platform_moves::fund_address(&s, wallet, &txid).await })
        .unwrap();
    assert_eq!(
        recorded,
        Some(lib.receive.to_bech32m_string(Network::Testnet))
    );
}

/// Only Platform's "already consumed" naming the applied outpoint is the
/// kind's unproved answer, signed or not (the lock reported used, finished
/// elsewhere): one naming another outpoint is a failure like any other,
/// unknown after the lock key's signature (Checking) and the refusal
/// before it (the lock stays Ready, its call `Cancelled`).
#[test]
fn already_consumed_counts_only_for_the_applied_outpoint() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    let other = OutPoint::new(Txid::from_byte_array([0x99; 32]), 0);
    for n in 1..=3 {
        lib.track(lib.lock(n, 1_000_000, AssetLockStatus::ChainLocked, true));
    }
    let (own, signed, unsigned) = (lib.outpoint(0), lib.outpoint(1), lib.outpoint(2));

    lib.refuse(Answer::Consumed { of: None });
    assert_eq!(finish(&fx, &lib, own).0.unwrap(), LockFinish::ReportedUsed);
    lib.answer(Answer::Consumed { of: Some(other) });
    assert_eq!(finish(&fx, &lib, signed).0.unwrap(), LockFinish::Checking);
    lib.refuse(Answer::Consumed { of: Some(other) });
    let refused = finish(&fx, &lib, unsigned).0.unwrap();
    assert!(
        matches!(refused, LockFinish::NotApplied { .. }),
        "{refused:?}"
    );

    assert_eq!(
        state_of(&fx, &lib),
        [
            (signed, UnfinishedState::Checking),
            (unsigned, UnfinishedState::Ready),
        ]
    );
    let (settled, unknown) = marks(&fx, &lib);
    assert!(settled.outpoints.is_empty());
    assert_eq!(unknown.outpoints, HashSet::from([signed]));
    assert_eq!(reported(&fx, &lib), HashSet::from([own]));
}

/// The apply's signer gives the lock's own credit key only: another credit
/// key the funding scope signs with (a shield's, an identity top-up's) is
/// refused, so a failure after it is no signature of the lock and leaves
/// it Ready, not Checking.
#[test]
fn the_apply_signs_with_the_locks_credit_key_only() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    lib.track(lib.lock(1, 1_000_000, AssetLockStatus::ChainLocked, true));
    let at = lib.outpoint(0);
    for other in ["m/9'/1'/5'/5'/0", "m/9'/1'/5'/2'/0", "m/9'/1'/5'/4'/1"] {
        *lib.key.lock().unwrap() = DerivationPath::from_str(other).unwrap();
        lib.answer(Answer::Failed);
        let refused = finish(&fx, &lib, at).0.unwrap();
        assert!(
            matches!(refused, LockFinish::NotApplied { .. }),
            "{other}: {refused:?}"
        );
        assert_eq!(
            state_of(&fx, &lib),
            [(at, UnfinishedState::Ready)],
            "{other}"
        );
    }
    assert_eq!(*lib.signed.lock().unwrap(), [false; 3]);
    assert!(
        fund_record(&fx, at.txid).is_none(),
        "the record arming made is removed when nothing was signed"
    );
    *lib.key.lock().unwrap() = DerivationPath::from_str(LOCK_KEY).unwrap();
    lib.answer(Answer::Failed);
    assert_eq!(finish(&fx, &lib, at).0.unwrap(), LockFinish::Checking);
    assert_eq!(lib.signed.lock().unwrap().last(), Some(&true));
}

/// While Core catches up, or the vault is locked, a fund is refused
/// before anything is signed.
#[test]
fn a_fund_waits_for_core_and_the_vault() {
    let fx = Fixture::new(0);
    for (hold, expected) in [
        (RegistrationWait::Sync, "platform.context_unavailable"),
        (RegistrationWait::Unlock, "platform.signer_unavailable"),
    ] {
        let mut lib = FakeFund::new(&fx);
        lib.hold = Some(hold);
        let lib = Arc::new(lib);
        assert_eq!(code(fund_of(&fx, &lib)), expected);
        assert_eq!(lib.funds.load(Ordering::SeqCst), 0);
    }
}

/// A `PlatformAddressFund` lease holds the asset-lock credit keys alone:
/// no Credits budget, no identity key, whatever its grant allows.
#[test]
fn a_fund_lease_issues_the_funding_signer_only() {
    let fx = Fixture::new(0);
    let token = grant(&fx, 2_000_000, 5_000_000);
    let s = Arc::clone(&fx.s);
    let wallet = fx.wallet;
    let lease = (fx.engine)
        .block_on(async move {
            s.begin_lease(wallet, FlowKind::PlatformAddressFund, &[token])
                .await
        })
        .unwrap();
    assert!(lease.uncounted_funding_signer().is_ok());
    assert_eq!(lease.available(BudgetPurpose::Funding).unwrap(), 2_000_000);
    assert_eq!(lease.available(BudgetPurpose::Credits).unwrap(), 0);
    assert!(lease.identity_signer(&[0]).is_err());
    assert!(lease.call_platform_address_signer().is_err());
}

/// [`FundLocks`] over [`FakeFund`]'s tracked rows, its apply scripted, its
/// records the session's own `app.sqlite` and journal.
struct FundRig {
    fx: Fixture,
    lib: Arc<FakeFund>,
    outcomes: Mutex<Vec<FlowOutcome>>,
}

impl Rig for FundRig {
    fn funding_type(&self) -> AssetLockFundingType {
        AssetLockFundingType::AssetLockAddressTopUp
    }

    fn credit_script(&self) -> ScriptBuf {
        self.lib.script.clone()
    }

    fn track(&self, rows: Vec<TrackedAssetLock>) {
        for row in rows {
            self.lib.track(row);
        }
    }

    /// The fund's records by txid are the journal's `top_up_settled`; it
    /// keeps none of unknown consumption.
    fn record_txid(&self, mark: Mark, txid: Txid) {
        if mark == Mark::Settled {
            let (s, wallet) = (Arc::clone(&self.fx.s), self.fx.wallet);
            (self.fx.engine)
                .block_on(async move {
                    (s.leases)
                        .settle_top_up(wallet, txid, TopUpSettled::Applied)
                        .await
                })
                .unwrap();
        }
    }

    fn next(&self, end: End) {
        match end {
            End::Done => self.lib.answer(Answer::Done(None)),
            End::AlreadyConsumed => self.lib.answer(Answer::Consumed { of: None }),
            End::Unknown => {
                let other = OutPoint::new(Txid::from_byte_array([0x98; 32]), 0);
                self.lib.answer(Answer::Consumed { of: Some(other) });
            }
            End::RefusedUnsigned => self.lib.refuse(Answer::Failed),
            End::SignedThenFailed => self.lib.answer(Answer::Failed),
        }
    }

    fn applies(&self) -> usize {
        self.lib.applied.lock().unwrap().len()
    }

    fn list(&self) -> Result<Vec<UnfinishedLock>, PlatformError> {
        listed(&self.fx, &self.lib)
    }

    fn finish(&self, outpoint: OutPoint) -> (Result<LockFinish, PlatformError>, bool) {
        let (finished, asked, outcomes) = finish_with_outcomes(&self.fx, &self.lib, outpoint);
        *self.outcomes.lock().unwrap() = outcomes;
        (finished, asked)
    }

    fn outcomes(&self) -> Vec<FlowOutcome> {
        self.outcomes.lock().unwrap().clone()
    }

    fn marks(&self) -> (Marks, Marks) {
        marks(&self.fx, &self.lib)
    }

    fn minimum(&self) -> Option<Minimum> {
        let wallet = self.fx.wallet;
        run(&self.fx, &self.lib, move |s, lib| async move {
            FundLocks::new(&s, wallet, &*lib).minimum()
        })
    }

    fn reports_used(&self) -> bool {
        true
    }

    fn prove_spent(&self, outpoint: OutPoint, read: SpentRead) {
        self.lib.proves(outpoint, read);
    }
}

/// Type 4 holds the contract every kind does (`unfinished_conformance`),
/// and every signature its applies asked for was the lock key's.
#[test]
fn fund_locks_conform() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    let rig = FundRig {
        fx,
        lib,
        outcomes: Mutex::default(),
    };
    conformance::conformance(&rig);
    let signed = rig.lib.signed.lock().unwrap().clone();
    assert!(
        !signed.is_empty() && signed.iter().all(|s| *s),
        "{signed:?}"
    );
}

// MARK: the recovery's type 4, the activity, concurrency

/// The pending funds' states.
fn states_of(fx: &Fixture, lib: &Arc<FakeFund>) -> Vec<(String, UnfinishedState)> {
    let wallet = fx.wallet;
    let pending = run(fx, lib, move |s, lib| async move {
        fund::pending(&s, wallet, &*lib).await.unwrap()
    });
    (pending.into_iter()).map(|p| (p.txid, p.state)).collect()
}

/// An own fund's lock out with its proof, not applied yet.
fn own_open_fund(fx: &Fixture, lib: &Arc<FakeFund>) -> OutPoint {
    *lib.funding.lock().unwrap() = Script::Unproved;
    fund_of(fx, lib).unwrap();
    let n = lib.tracked.lock().unwrap().len();
    let outpoint = lib.outpoint(n - 1);
    lib.prove(outpoint);
    *lib.funding.lock().unwrap() = Script::Proved;
    outpoint
}

/// The address fund of 1,000,000 duffs adds about this much.
fn estimate() -> u64 {
    1_000_000_000 - fee()
}

/// Tracks `row` in the wallet as the library does: its state and, through
/// the session's store, `wallet.sqlite`.
async fn track_in_wallet(s: &Arc<NetworkSession>, wallet: WalletId, row: TrackedAssetLock) {
    let w = s.wallet(&wallet).await.unwrap();
    w.state_mut()
        .await
        .tracked_asset_locks
        .insert(row.out_point, row.clone());
    on_disk(s, wallet, row).await;
}

/// `row` in `wallet.sqlite`, through the session's store.
async fn on_disk(s: &Arc<NetworkSession>, wallet: WalletId, row: TrackedAssetLock) {
    use platform_wallet::changeset::{
        AssetLockChangeSet, AssetLockEntry, PlatformWalletChangeSet, PlatformWalletPersistence,
    };
    let (outpoint, entry) = (row.out_point, AssetLockEntry::from(&row));
    let changes = PlatformWalletChangeSet {
        asset_locks: Some(AssetLockChangeSet {
            asset_locks: [(outpoint, entry)].into(),
            removed: Default::default(),
        }),
        ..Default::default()
    };
    (s.live().unwrap().store).store(wallet.0, changes).unwrap();
}

/// A wipe of the wallet, then the same seed imported again.
fn remove_and_reimport(fx: &Fixture) {
    let s = Arc::clone(&fx.s);
    let wipe = (fx.s.vault)
        .authorize(
            dw_vault::GrantPurpose::Wipe,
            Some(&fx.wallet.0),
            dw_vault::Credential::None,
        )
        .unwrap()
        .id;
    fx.engine
        .block_on(s.remove_wallet(fx.wallet, wipe))
        .unwrap();
    let again = fx.engine.block_on(s.import_wallet(
        zeroize::Zeroizing::new(super::journal_tests::ABANDON_12.to_vec()),
        zeroize::Zeroizing::new(Vec::new()),
        crate::ImportOptions::default(),
    ));
    assert_eq!(again.unwrap(), fx.wallet);
}

/// Repair's "Finish transfers" over the kind alone, under a Registration
/// lease, as `unfinished::finish_all` runs it.
fn finish_transfers(fx: &Fixture, lib: &Arc<FakeFund>) -> super::FinishReport {
    let (wallet, grant) = (fx.wallet, grant(fx, 1, 0));
    run(fx, lib, move |s, lib| async move {
        let lease = (s.begin_lease(wallet, FlowKind::Registration, &[grant]))
            .await
            .unwrap();
        let mut report = super::FinishReport::default();
        locks::finish_kind(&FundLocks::new(&s, wallet, &*lib), &lease, &mut report).await;
        report
    })
}

/// A wallet removed and imported again keeps the journal's `paddr/` steps:
/// its open lock is still this install's, listed and resumed by the fund.
/// The same seed on a new install has no such step: its lock is the
/// recovery's, listed as restored, finished by `finish_transfer`'s body on
/// the same outpoint and by Finish transfers, and it blocks no fund.
#[test]
fn a_fund_lock_without_this_installs_step_is_listed_and_finished_by_the_recovery() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    let first = own_open_fund(&fx, &lib);
    remove_and_reimport(&fx);
    assert_eq!(
        states_of(&fx, &lib),
        [(first.txid.to_string(), UnfinishedState::Ready)]
    );
    assert_eq!(code(quote_of(&fx, &lib, 1_000_000)), "credits.fund_pending");

    // The seed restored on a new install: the library's locks, no steps.
    let fresh = Fixture::new(0);
    let mut other = FakeFund::new(&fresh);
    *other.tracked.get_mut().unwrap() = lib.tracked.lock().unwrap().clone();
    let lib = Arc::new(other);
    let second = lib.lock(9, 2_000_000, AssetLockStatus::RecoveredFromChain, true);
    let second = {
        let at = second.out_point;
        lib.track(second);
        at
    };
    let fx = fresh;
    assert!(states_of(&fx, &lib).is_empty());
    quote_of(&fx, &lib, 1_000_000).unwrap();
    let restored = listed(&fx, &lib).unwrap();
    assert_eq!(restored.len(), 2);
    let state_at = |at: OutPoint| {
        (restored.iter())
            .find(|l| l.txid == at.txid.to_string())
            .map(|l| (l.kind, l.origin, l.state))
    };
    assert_eq!(
        state_at(first),
        Some((
            LockKindId::PlatformAddress,
            LockOrigin::Restored,
            UnfinishedState::Ready
        ))
    );
    assert_eq!(
        state_at(second),
        Some((
            LockKindId::PlatformAddress,
            LockOrigin::Restored,
            UnfinishedState::Checking
        )),
        "read back from the chain"
    );

    lib.answer(Answer::Done(Some(900_000_000)));
    let (wallet, grant) = (fx.wallet, grant(&fx, 1, 0));
    let finished = run(&fx, &lib, move |s, lib| async move {
        super::unfinished::finish_fund(&s, wallet, &*lib, first, &grant).await
    });
    assert_eq!(finished.unwrap(), LockFinish::Applied);
    assert_eq!(lib.applied(), [first]);

    lib.answer(Answer::Done(None));
    let report = finish_transfers(&fx, &lib);
    assert_eq!(
        report.by_kind,
        [locks::TransfersReport {
            kind: LockKindId::PlatformAddress,
            resumed: 1,
            completed: 1,
            still_pending: 0,
        }]
    );
    assert_eq!(lib.applied(), [first, second]);
    assert!(listed(&fx, &lib).unwrap().is_empty());
    assert_eq!(lib.funds.load(Ordering::SeqCst), 0, "no new lock");
}

/// A restored lock of `kind` (no step of this install signed it) in a
/// real session's wallet, with the other kind's side failing to open:
/// `DashPay::unfinished_transfers` lists it and names the other kind
/// unread; `DashPay::finish_transfer` reaches it through `kind`'s path
/// alone. Offline the apply itself cannot
/// run, so nothing is applied or settled and the lock stays listed. The
/// single Finish's answer is returned.
fn facade_with_the_other_side_down(kind: LockKindId) -> Result<LockFinish, PlatformError> {
    let (other, key, flow, funding) = match kind {
        LockKindId::PlatformAddress => (
            LockKindId::Shielded,
            LOCK_KEY,
            FlowKind::PlatformAddressFund,
            AssetLockFundingType::AssetLockAddressTopUp,
        ),
        LockKindId::Shielded => (
            LockKindId::PlatformAddress,
            "m/9'/1'/5'/5'/0",
            FlowKind::Shield,
            AssetLockFundingType::AssetLockShieldedAddressTopUp,
        ),
    };
    let dir = dw_testutil::private_tempdir();
    let events = Arc::new(super::journal_tests::Recorder::default());
    let engine = super::journal_tests::engine(dir.path(), events as Arc<dyn crate::EventSink>);
    let (s, wallet) = super::journal_tests::session(&engine, false);
    let grant = |max_duffs| {
        (s.vault)
            .authorize(
                dw_vault::GrantPurpose::PlatformOp {
                    max_duffs,
                    max_credits: 0,
                },
                Some(&wallet.0),
                dw_vault::Credential::None,
            )
            .unwrap()
            .id
    };
    let at = restored_lock(&engine, &s, wallet, (key, flow, funding), grant(1));
    let dp = s.dashpay(wallet);
    super::unfinished::open_fails::set(&s, other, true);

    let listed = engine.block_on(dp.unfinished_transfers()).unwrap();
    assert_eq!(listed.unread, [other]);
    let [lock] = listed.locks.as_slice() else {
        panic!("{listed:?}");
    };
    assert_eq!(lock.txid, at.txid.to_string());
    assert_eq!(lock.vout, at.vout);
    assert_eq!(lock.kind, kind);
    assert_eq!(lock.origin, LockOrigin::Restored);
    assert_eq!(lock.duffs, 1_000_000);

    let approval = match kind {
        LockKindId::Shielded => {
            super::shielded_tests::payment_grant(&s, wallet, 1, lock.shield_recovery_plan())
        }
        LockKindId::PlatformAddress => grant(1),
    };
    let one = engine.block_on(dp.finish_transfer(kind, at.txid.to_string(), at.vout, approval));
    let report = engine.block_on(dp.finish_asset_locks(grant(1))).unwrap();
    assert_eq!(report.unread, [other], "{report:?}");
    match kind {
        LockKindId::Shielded => assert!(report.by_kind.is_empty(), "{report:?}"),
        LockKindId::PlatformAddress => assert_eq!(
            (report.by_kind.iter()).map(|k| k.kind).collect::<Vec<_>>(),
            [kind],
            "{report:?}"
        ),
    }
    assert_eq!(report.completed, 0);
    super::unfinished::open_fails::set(&s, other, false);
    let listed = engine.block_on(dp.unfinished_transfers()).unwrap();
    assert!(
        (listed.locks.iter()).any(|l| l.txid == at.txid.to_string()),
        "still unfinished"
    );
    engine
        .block_on(engine.close_network(crate::DashNetwork::Regtest))
        .unwrap();
    one
}

/// A proved lock of 1,000,000 duffs recovered from the chain, paying `key`
/// as `flow`'s lease derives it under `grant`, tracked in the session's
/// wallet as the library does.
pub(super) fn restored_lock(
    engine: &crate::Engine,
    s: &Arc<NetworkSession>,
    wallet: WalletId,
    (key, flow, funding): (&str, FlowKind, AssetLockFundingType),
    grant: String,
) -> OutPoint {
    let script = {
        let (s, key) = (Arc::clone(s), key.to_owned());
        engine.block_on(async move {
            let lease = (s.begin_lease(wallet, flow, &[grant])).await.unwrap();
            let funding = lease.uncounted_funding_signer().unwrap();
            let path = DerivationPath::from_str(&key).unwrap();
            let key = key_wallet::Signer::public_key(&funding, &path)
                .await
                .unwrap();
            ScriptBuf::new_p2pkh(&dashcore::PublicKey::new(key).pubkey_hash())
        })
    };
    let tx = conformance::transaction(0x51, 1, 1_000_000, &script);
    let row = conformance::tracked(&tx, 0, funding, AssetLockStatus::RecoveredFromChain, true);
    let at = row.out_point;
    engine.block_on(track_in_wallet(s, wallet, row));
    at
}

/// The type-4 side lists and finishes with the shielded side down: offline
/// the single Finish signs nothing, and a lock read back from the chain may
/// be used already, so it answers `Checking` as the shield path does.
#[test]
fn the_facade_lists_and_finishes_a_restored_fund_lock_without_the_shielded_side() {
    let one = facade_with_the_other_side_down(LockKindId::PlatformAddress);
    assert_eq!(one.unwrap(), LockFinish::Checking);
}

/// The reverse: the shielded side lists and finishes a restored shield
/// lock with the type-4 side down. Offline its apply fails after its
/// signature: `Checking`.
#[test]
fn the_facade_lists_and_finishes_a_restored_shield_lock_without_the_fund_side() {
    let one = facade_with_the_other_side_down(LockKindId::Shielded);
    assert_eq!(one.unwrap(), LockFinish::Checking);
}

/// A lock whose minimum rose above it (TooSmall) is listed with its state,
/// offers no Finish and blocks no fund: the next fund builds its own lock.
#[test]
fn a_too_small_own_lock_blocks_no_fund() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    let small = own_open_fund(&fx, &lib);
    assert_eq!(code(quote_of(&fx, &lib, 1_000_000)), "credits.fund_pending");
    lib.tracked.lock().unwrap()[0].amount = 1_000;
    assert_eq!(
        states_of(&fx, &lib),
        [(small.txid.to_string(), UnfinishedState::TooSmall)]
    );
    quote_of(&fx, &lib, 1_000_000).unwrap();
    lib.answer(Answer::Done(None));
    let out = fund_of(&fx, &lib).unwrap();
    assert!(matches!(out.state, PlatformFundState::Applied { .. }));
    assert_eq!(lib.funds.load(Ordering::SeqCst), 2);
    assert_eq!(lib.applied(), [lib.outpoint(1)]);
}

/// A fund that gets the fund lock between another fund's lock and that
/// fund's apply (the lock dropped, the runner not in yet) finds the open
/// lock and is refused, never building a second one.
#[test]
fn a_fund_in_the_handoff_to_the_apply_refuses_the_next() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    let release = Arc::new(tokio::sync::Notify::new());
    *lib.fund_gate.lock().unwrap() = Some(Arc::clone(&release));
    lib.answer(Answer::Done(None));
    let exact = exact_grant(&fx, 1_000_000);
    let (wallet, ga, gb) = (fx.wallet, grant(&fx, exact, 0), grant(&fx, exact, 0));
    let (a, b) = run(&fx, &lib, move |s, lib| async move {
        let first = fund::fund(
            &s,
            wallet,
            &*lib,
            FundAmount::Duffs { duffs: 1_000_000 },
            &ga,
        );
        let in_fund = || lib.in_fund.load(Ordering::SeqCst);
        let second = async {
            while !in_fund() {
                tokio::task::yield_now().await;
            }
            // Queued on the fund lock while the first holds it: the lock is
            // fair, so this one has it before the first's runner.
            fund::fund(
                &s,
                wallet,
                &*lib,
                FundAmount::Duffs { duffs: 1_000_000 },
                &gb,
            )
            .await
        };
        let open = async {
            while !in_fund() {
                tokio::task::yield_now().await;
            }
            for _ in 0..100 {
                tokio::task::yield_now().await;
            }
            release.notify_one();
        };
        let (a, b, ()) = tokio::join!(first, second, open);
        (a, b)
    });
    assert!(matches!(
        a.unwrap().state,
        PlatformFundState::Applied { .. }
    ));
    assert_eq!(code(b), "credits.fund_pending");
    assert_eq!(lib.funds.load(Ordering::SeqCst), 1);
}

/// The apply's hold on its address ends with the apply whatever it
/// answered: unknown, a panic, proved (after the settle), or already
/// consumed.
#[test]
fn every_apply_releases_its_hold() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    let held = || platform_moves::fund_holds(&fx.s, fx.wallet);
    lib.answer(Answer::Failed);
    let out = fund_of(&fx, &lib).unwrap();
    assert_eq!(out.state, PlatformFundState::ConsumptionUnknown);
    assert!(held().is_empty(), "unknown");
    let outpoint = lib.outpoint(0);

    lib.answer(Answer::Panics);
    let (wallet, grant_id, txid) = (fx.wallet, grant(&fx, 1, 0), outpoint.txid.to_string());
    let joined = run(&fx, &lib, move |s, lib| async move {
        tokio::spawn(async move {
            fund::resume(&s, wallet, &*lib, &txid, &grant_id)
                .await
                .map(drop)
        })
        .await
    });
    assert!(joined.unwrap_err().is_panic());
    assert!(held().is_empty(), "a panic");

    lib.answer(Answer::Done(None));
    assert!(matches!(
        resume_of(&fx, &lib, outpoint).unwrap(),
        PlatformFundState::Applied { .. }
    ));
    assert!(held().is_empty(), "proved");

    lib.answer(Answer::Consumed { of: None });
    let out = fund_of(&fx, &lib).unwrap();
    assert_eq!(out.state, PlatformFundState::ConsumptionUnknown);
    assert!(held().is_empty(), "already consumed");
}

/// Two "Check again"s of one lock at once apply it once.
#[test]
fn two_resumes_at_once_apply_the_lock_once() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    let outpoint = own_open_fund(&fx, &lib);
    lib.answer(Answer::Done(None));
    let (wallet, ga, gb, txid) = (
        fx.wallet,
        grant(&fx, 1, 0),
        grant(&fx, 1, 0),
        outpoint.txid.to_string(),
    );
    let (a, b) = run(&fx, &lib, move |s, lib| async move {
        tokio::join!(
            fund::resume(&s, wallet, &*lib, &txid, &ga),
            fund::resume(&s, wallet, &*lib, &txid, &gb),
        )
    });
    for r in [a, b] {
        match r {
            Ok(o) => assert!(
                matches!(o.state, PlatformFundState::Applied { .. }),
                "{o:?}"
            ),
            Err(e) => assert_eq!(e.code(), "invalid_argument", "finished meanwhile"),
        }
    }
    assert_eq!(lib.applied(), [outpoint]);
    assert_eq!(lib.funds.load(Ordering::SeqCst), 1);
}

/// A fund over `World`'s wallet (its activity read through `FakeMoves`),
/// paying the wallet's first Platform address; one read already taken.
fn fund_world() -> (World, Arc<FakeFund>) {
    let w = World::new();
    let mut lib = FakeFund::new(&w.f);
    lib.receive = w.address(0);
    w.activity();
    (w, Arc::new(lib))
}

/// The activity counts the fund once, as `credits` (`estimated` or
/// proved), no rise of its address as incoming, and then an external
/// payment to the address in full.
fn counted_once(w: &World, credits: u64, estimated: bool) {
    let done = [(PlatformActivityState::Done, credits, estimated)];
    let rows = w.activity();
    assert_eq!(fund_rows(&rows), done, "{rows:?}");
    assert!(incoming(&rows).is_empty(), "{rows:?}");
    w.net.fund(w.address(0), 7 * 100_000_000_000);
    let rows = w.activity();
    assert_eq!(fund_rows(&rows), done, "{rows:?}");
    assert_eq!(incoming(&rows), [7 * 100_000_000_000], "{rows:?}");
}

/// Restarted after the library marked the lock consumed (the apply
/// executed) and before the settle: the next read completes the fund with
/// its estimate.
#[test]
fn a_fund_consumed_before_its_settle_completes_on_the_next_read() {
    let (w, lib) = fund_world();
    let outpoint = own_open_fund(&w.f, &lib);
    w.net.fund(w.address(0), estimate());
    let mut row = lib.tracked.lock().unwrap()[0].clone();
    row.status = AssetLockStatus::Consumed;
    assert_eq!(row.out_point, outpoint);
    let (s, wallet) = (Arc::clone(&w.f.s), w.f.wallet);
    w.f.engine.block_on(track_in_wallet(&s, wallet, row));
    counted_once(&w, estimate(), true);
    assert!(lib.applied().is_empty(), "no apply again");
}

/// Reopened after the library stored the lock consumed and before the
/// settle: the reopened wallet no longer loads the lock, and its stored
/// `Consumed` row completes the fund with its estimate, never applying it
/// again.
#[test]
fn a_fund_whose_stored_lock_is_consumed_completes_after_a_reopen() {
    let (mut w, lib) = fund_world();
    let outpoint = own_checking_fund(&w.f, &lib);
    w.net.fund(w.address(0), estimate());
    let mut row = lib.tracked.lock().unwrap()[0].clone();
    row.status = AssetLockStatus::Consumed;
    let (s, wallet) = (Arc::clone(&w.f.s), w.f.wallet);
    w.f.engine.block_on(track_in_wallet(&s, wallet, row));
    let applied = lib.applied().len();
    drop((s, lib));
    w.reopen();
    let (s, wallet) = (Arc::clone(&w.f.s), w.f.wallet);
    let loaded = (w.f.engine).block_on(async move {
        let pw = s.wallet(&wallet).await.unwrap();
        (pw.asset_locks().list_tracked_locks().await)
            .iter()
            .any(|l| l.out_point == outpoint)
    });
    assert!(!loaded, "a consumed lock is not loaded again");
    let record = fund_record(&w.f, outpoint.txid).unwrap();
    assert_eq!(record.state, PlatformActivityState::Pending);
    counted_once(&w, estimate(), true);
    assert_eq!(applied, 1, "applied once, before the reopen");
}

/// Restarted after the settled record and before the activity's: the
/// next read completes the fund with its estimate.
#[test]
fn a_fund_settled_before_its_activity_record_completes_on_the_next_read() {
    let (w, lib) = fund_world();
    let outpoint = own_open_fund(&w.f, &lib);
    w.net.fund(w.address(0), estimate());
    let (s, wallet) = (Arc::clone(&w.f.s), w.f.wallet);
    w.f.engine.block_on(async move {
        locks::record(
            &s,
            wallet,
            LockKindId::PlatformAddress,
            Mark::Settled,
            outpoint,
        )
        .await
    });
    counted_once(&w, estimate(), true);
    assert!(lib.applied().is_empty(), "no apply again");
}

/// The proved apply's activity record failed to write: the next read
/// completes it from the settled record, never by applying again.
#[test]
fn a_failed_fund_record_write_completes_on_the_next_read() {
    let (w, lib) = fund_world();
    w.net.fund(w.address(0), estimate());
    w.fail_next_outcome_write();
    lib.answer(Answer::Done(Some(estimate())));
    let out = fund_of(&w.f, &lib).unwrap();
    assert_eq!(
        out.state,
        PlatformFundState::Applied {
            credits: estimate()
        }
    );
    counted_once(&w, estimate(), true);
    assert_eq!(lib.applied().len(), 1);
    assert_eq!(lib.funds.load(Ordering::SeqCst), 1);
}

/// A lost reply reads Checking; the rise while it checks is the fund's,
/// and Platform's later "already consumed" completes the fund with its
/// estimate.
#[test]
fn a_checking_fund_completes_when_platform_says_its_lock_is_used() {
    let (w, lib) = fund_world();
    lib.answer(Answer::Failed);
    let out = fund_of(&w.f, &lib).unwrap();
    assert_eq!(out.state, PlatformFundState::ConsumptionUnknown);
    w.net.fund(w.address(0), estimate());
    let rows = w.activity();
    assert!(
        !(rows.iter()).any(|r| r.kind == PlatformActivityKind::Incoming),
        "{rows:?}"
    );
    let fund = (rows.iter())
        .find(|r| r.kind == PlatformActivityKind::FromCore)
        .unwrap();
    assert_eq!(fund.state, PlatformActivityState::Pending);
    lib.proves(lib.outpoint(0), SpentRead::Consumed);
    lib.answer(Answer::Consumed { of: None });
    assert_eq!(
        resume_of(&w.f, &lib, lib.outpoint(0)).unwrap(),
        PlatformFundState::AlreadyAdded
    );
    counted_once(&w, estimate(), true);
}

/// An activity read that took its view of the holds before an apply holds
/// the address keeps the apply out until it is done: the apply waits for
/// it, so the read never sees the apply's rise as unheld. The fund is
/// counted once and a later payment in full.
#[test]
fn an_activity_read_in_flight_keeps_the_apply_out() {
    let (w, lib) = fund_world();
    let outpoint = own_open_fund(&w.f, &lib);
    lib.answer(Answer::Done(Some(estimate())));
    w.net.block_next_read();
    let (grant_id, txid, to) = (grant(&w.f, 1, 0), outpoint.txid.to_string(), w.address(0));
    let fake = Arc::clone(&lib);
    let (read, (resumed, applied_during)) = w
        .call(move |net, s, wallet, id| async move {
            let read = platform_moves::activity(&*net, &s, &wallet, id);
            let apply = async {
                net.read_entered.notified().await;
                let resume = fund::resume(&s, id, &*fake, &txid, &grant_id);
                tokio::pin!(resume);
                let early = tokio::time::timeout(Duration::from_secs(2), &mut resume).await;
                assert!(early.is_err(), "the resume ran past the read");
                let during = fake.applied().len();
                net.read_release.notify_one();
                let resumed = resume.await;
                net.fund(to, estimate());
                (resumed, during)
            };
            let (read, apply) = tokio::join!(read, apply);
            Ok((read, apply))
        })
        .unwrap();
    read.unwrap();
    assert_eq!(applied_during, 0, "the apply waited for the read");
    assert!(matches!(
        resumed.unwrap().state,
        PlatformFundState::Applied { .. }
    ));
    counted_once(&w, estimate(), false);
}

/// A close does not cut the activity read short while a fund is pending
/// (#3242).
#[test]
fn a_pending_fund_is_unsettled_until_it_is_done() {
    let (w, lib) = fund_world();
    let outpoint = own_open_fund(&w.f, &lib);
    let unsettled = || {
        let fund = fund_record(&w.f, outpoint.txid).unwrap();
        platform_moves::unsettled(&[], &[fund], &[])
    };
    assert!(unsettled());
    lib.answer(Answer::Done(Some(estimate())));
    resume_of(&w.f, &lib, outpoint).unwrap();
    assert!(!unsettled());
}

/// The list joins the kinds read and names the ones that were not; only
/// with none read is it refused.
#[test]
fn a_kind_that_cannot_be_read_does_not_hide_the_others() {
    let lock = |kind, n: u8| UnfinishedLock {
        txid: format!("{n:02x}").repeat(32),
        vout: 0,
        kind,
        duffs: 1_000_000,
        origin: LockOrigin::Restored,
        state: UnfinishedState::Ready,
        remaining_credits: None,
    };
    let fund = lock(LockKindId::PlatformAddress, 2);
    let shield = lock(LockKindId::Shielded, 1);
    let read = super::unfinished::transfers([
        (LockKindId::Shielded, Err(PlatformError::Unavailable)),
        (LockKindId::PlatformAddress, Ok((vec![fund.clone()], true))),
    ])
    .unwrap();
    assert_eq!(
        (read.locks, read.complete, read.unread),
        (vec![fund.clone()], true, vec![LockKindId::Shielded])
    );
    let both = super::unfinished::transfers([
        (LockKindId::Shielded, Ok((vec![shield.clone()], false))),
        (LockKindId::PlatformAddress, Ok((vec![fund.clone()], true))),
    ])
    .unwrap();
    assert_eq!(
        (both.locks, both.complete, both.unread),
        (vec![shield, fund], false, vec![])
    );
    let none = super::unfinished::transfers([
        (LockKindId::Shielded, Err(PlatformError::WalletNotFound)),
        (LockKindId::PlatformAddress, Err(PlatformError::Unavailable)),
    ]);
    assert_eq!(none.unwrap_err().code(), "wallet_not_found");
}

/// "Check again" needs a grant with a funding budget (the lock's key is a
/// funding key): one without is refused before it is redeemed, and stays
/// usable.
#[test]
fn a_resume_refuses_a_grant_with_no_funding_budget_unredeemed() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    let outpoint = own_open_fund(&fx, &lib);
    let (wallet, empty, txid) = (fx.wallet, grant(&fx, 0, 0), outpoint.txid.to_string());
    let held = empty.clone();
    let refused = run(&fx, &lib, move |s, lib| async move {
        fund::resume(&s, wallet, &*lib, &txid, &held).await
    });
    assert_eq!(code(refused), "platform.needs_grant");
    assert!(fx.unused(&empty));
    assert!(lib.applied().is_empty());
}

/// SPV's reading caught up, as the hub records it.
fn caught_up(fx: &Fixture) {
    use dash_spv::{BlockHeadersProgress, SyncProgress, SyncState};
    let mut headers = BlockHeadersProgress::default();
    headers.update_target_height(1000);
    headers.update_tip_height(1000);
    headers.set_state(SyncState::Synced);
    let mut progress = SyncProgress::default();
    progress.update_headers(headers);
    let mut tracker = fx.s.hub.tracker.lock().unwrap();
    tracker.set_running(true);
    tracker.on_progress(&progress);
    assert!(tracker.caught_up());
}

fn fund_rows(rows: &[PlatformActivity]) -> Vec<(PlatformActivityState, u64, bool)> {
    (rows.iter())
        .filter(|r| r.kind == PlatformActivityKind::FromCore)
        .map(|r| (r.state, r.credits, r.estimated))
        .collect()
}

fn incoming(rows: &[PlatformActivity]) -> Vec<u64> {
    (rows.iter())
        .filter(|r| r.kind == PlatformActivityKind::Incoming)
        .map(|r| r.credits)
        .collect()
}

fn record_mark(fx: &Fixture, mark: Mark, outpoint: OutPoint) {
    let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
    fx.engine.block_on(async move {
        locks::record(&s, wallet, LockKindId::PlatformAddress, mark, outpoint).await;
    });
}

fn fund_record(fx: &Fixture, txid: Txid) -> Option<platform_moves::FundRecord> {
    let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
    (fx.engine)
        .block_on(async move { platform_moves::fund_record(&s, wallet, &txid.to_string()).await })
        .unwrap()
}

/// An own fund whose apply released a signature and failed: Checking, its
/// record armed.
fn own_checking_fund(fx: &Fixture, lib: &Arc<FakeFund>) -> OutPoint {
    let outpoint = own_open_fund(fx, lib);
    lib.answer(Answer::Failed);
    assert_eq!(
        resume_of(fx, lib, outpoint).unwrap(),
        PlatformFundState::ConsumptionUnknown
    );
    assert!(fund_record(fx, outpoint.txid).unwrap().armed);
    outpoint
}

/// Finish of a restored lock Platform answers is already used (applied
/// from another install), signed or not, single or by Finish transfers:
/// no activity row and no allowance; the lock leaves the recovery (and is
/// on no card), and a later payment to the address is incoming in full.
#[test]
fn a_restored_lock_used_elsewhere_leaves_no_activity_and_no_allowance() {
    for (bulk, signs) in [(false, true), (true, true), (false, false), (true, false)] {
        let (w, lib) = fund_world();
        lib.track(lib.lock(1, 1_000_000, AssetLockStatus::RecoveredFromChain, true));
        let at = lib.outpoint(0);
        let answer = Answer::Consumed { of: None };
        if signs {
            lib.proves(at, SpentRead::Consumed);
            lib.answer(answer);
        } else {
            lib.refuse(answer);
        }
        if bulk {
            let report = finish_transfers(&w.f, &lib);
            assert_eq!(report.already_used, 1, "{report:?}");
            assert_eq!(report.completed, 0, "{report:?}");
        } else {
            assert_eq!(finish(&w.f, &lib, at).0.unwrap(), LockFinish::ReportedUsed);
        }
        assert_eq!(lib.applied(), [at]);
        assert_eq!(
            *lib.signed.lock().unwrap(),
            [signs].repeat(usize::from(signs))
        );
        assert!(state_of(&w.f, &lib).is_empty(), "bulk {bulk}");
        assert!(pending_of(&w.f, &lib).is_empty(), "bulk {bulk}");
        assert!(fund_record(&w.f, at.txid).is_none(), "bulk {bulk}");
        let rows = w.activity();
        assert!(fund_rows(&rows).is_empty(), "{rows:?}");
        w.net.fund(w.address(0), 7 * 100_000_000_000);
        assert_eq!(incoming(&w.activity()), [7 * 100_000_000_000]);
        assert!(!settled(&w.f).contains(&at.txid));
    }
}

/// The same restored lock applied here, proved: its fund is recorded once
/// with what the proof showed added.
#[test]
fn a_restored_lock_applied_here_records_its_proved_done() {
    let (w, lib) = fund_world();
    lib.track(lib.lock(1, 1_000_000, AssetLockStatus::RecoveredFromChain, true));
    let at = lib.outpoint(0);
    w.net.fund(w.address(0), estimate());
    lib.answer(Answer::Done(Some(estimate())));
    assert_eq!(finish(&w.f, &lib, at).0.unwrap(), LockFinish::Applied);
    counted_once(&w, estimate(), false);
}

/// A fund waiting for its proof, or refused before any signature, is not
/// armed: a payment to its address meanwhile is incoming in full.
#[test]
fn a_fund_that_never_signed_absorbs_no_payment() {
    let (w, lib) = fund_world();
    *lib.funding.lock().unwrap() = Script::Unproved;
    let out = fund_of(&w.f, &lib).unwrap();
    assert_eq!(out.state, PlatformFundState::ProofWaiting);
    w.net.fund(w.address(0), estimate());
    let rows = w.activity();
    assert_eq!(incoming(&rows), [estimate()], "{rows:?}");
    assert_eq!(
        fund_rows(&rows),
        [(PlatformActivityState::Pending, estimate(), false)]
    );

    let outpoint = lib.outpoint(0);
    lib.prove(outpoint);
    lib.refuse(Answer::Failed);
    assert!(matches!(
        resume_of(&w.f, &lib, outpoint).unwrap(),
        PlatformFundState::NotApplied { .. }
    ));
    assert!(!fund_record(&w.f, outpoint.txid).unwrap().armed);
    w.net.fund(w.address(0), 3 * 100_000_000_000);
    let rows = w.activity();
    assert_eq!(
        incoming(&rows),
        [3 * 100_000_000_000, estimate()],
        "{rows:?}"
    );
}

/// A lock swept by a conflicting transaction leaves the library's tracked
/// set (platform-wallet `sync/reconstruction.rs`); once SPV caught up, its
/// fund that never signed closes (`failed`). Still tracked, or not caught
/// up, it pends.
#[test]
fn a_swept_lock_closes_its_unsigned_fund() {
    let (w, lib) = fund_world();
    *lib.funding.lock().unwrap() = Script::Unproved;
    fund_of(&w.f, &lib).unwrap();
    let row = lib.tracked.lock().unwrap()[0].clone();
    let outpoint = row.out_point;
    let pending = [(PlatformActivityState::Pending, estimate(), false)];
    assert_eq!(fund_rows(&w.activity()), pending, "not caught up");

    let (s, wallet) = (Arc::clone(&w.f.s), w.f.wallet);
    w.f.engine.block_on(track_in_wallet(&s, wallet, row));
    caught_up(&w.f);
    assert_eq!(fund_rows(&w.activity()), pending, "tracked");

    w.f.engine.block_on(async move {
        let w = s.wallet(&wallet).await.unwrap();
        w.state_mut().await.tracked_asset_locks.remove(&outpoint);
    });
    let rows = w.activity();
    assert_eq!(
        fund_rows(&rows),
        [(PlatformActivityState::Failed, estimate(), false)],
        "{rows:?}"
    );
    w.net.fund(w.address(0), estimate());
    assert_eq!(incoming(&w.activity()), [estimate()]);
}

/// Platform's "already consumed" is kept for the outpoint before the
/// fund's record is written: with that write failed, a read after a
/// restart completes the armed fund from it, never applying again.
#[test]
fn a_reported_fund_whose_record_write_failed_completes_after_a_restart() {
    let (mut w, lib) = fund_world();
    let outpoint = own_checking_fund(&w.f, &lib);
    w.net.fund(w.address(0), estimate());
    w.fail_next_outcome_write();
    lib.proves(outpoint, SpentRead::Consumed);
    lib.answer(Answer::Consumed { of: None });
    assert_eq!(
        resume_of(&w.f, &lib, outpoint).unwrap(),
        PlatformFundState::AlreadyAdded
    );
    let record = fund_record(&w.f, outpoint.txid).unwrap();
    assert_eq!(
        record.state,
        PlatformActivityState::Pending,
        "the write failed"
    );
    assert_eq!(lib.applied(), [outpoint; 2]);
    drop(lib);
    w.reopen();
    counted_once(&w, estimate(), true);
}

/// Evidence is by the fund's own output: a sibling output of its
/// transaction settled or reported used leaves the fund pending; its own
/// output settled completes it.
#[test]
fn a_fund_ends_on_its_own_outputs_evidence_only() {
    let (w, lib) = fund_world();
    let outpoint = own_checking_fund(&w.f, &lib);
    w.net.fund(w.address(0), estimate());
    let sibling = OutPoint::new(outpoint.txid, outpoint.vout + 1);
    record_mark(&w.f, Mark::Settled, sibling);
    record_mark(&w.f, Mark::Used, sibling);
    let rows = w.activity();
    assert_eq!(
        fund_rows(&rows),
        [(PlatformActivityState::Pending, estimate(), false)],
        "{rows:?}"
    );
    assert!(incoming(&rows).is_empty(), "{rows:?}");
    record_mark(&w.f, Mark::Settled, outpoint);
    counted_once(&w, estimate(), true);
}

/// A read while the fund's apply still holds its address (its settle not
/// run yet) leaves the fund to that settle, whatever the lock's evidence
/// says; the first read after completes it.
#[test]
fn a_read_leaves_a_fund_whose_apply_holds_its_address_to_its_settle() {
    let (w, lib) = fund_world();
    let outpoint = own_checking_fund(&w.f, &lib);
    w.net.fund(w.address(0), estimate());
    let address = fund_record(&w.f, outpoint.txid).unwrap().address;
    let (s, wallet) = (Arc::clone(&w.f.s), w.f.wallet);
    let hold = (w.f.engine).block_on(platform_moves::hold_fund(&s, wallet, address, None));
    record_mark(&w.f, Mark::Settled, outpoint);
    let rows = w.activity();
    assert_eq!(
        fund_rows(&rows),
        [(PlatformActivityState::Pending, estimate(), false)],
        "{rows:?}"
    );
    drop(hold);
    counted_once(&w, estimate(), true);
}

/// The fund completed with its estimate takes what of the address's rise
/// it absorbed: a rise below the estimate leaves the rest as an allowance
/// a later payment fills first (at most the estimate's excess over the
/// rise); a rise above it, up to the lock's credits, is all the fund's.
#[test]
fn a_completed_funds_rise_below_or_above_its_estimate() {
    const SHORT: u64 = 1_000;
    for rise in [estimate() - SHORT, estimate() + SHORT] {
        let (w, lib) = fund_world();
        let outpoint = own_checking_fund(&w.f, &lib);
        w.net.fund(w.address(0), rise);
        let rows = w.activity();
        assert!(incoming(&rows).is_empty(), "{rows:?}");
        record_mark(&w.f, Mark::Settled, outpoint);
        let rows = w.activity();
        assert_eq!(
            fund_rows(&rows),
            [(PlatformActivityState::Done, estimate(), true)],
            "{rows:?}"
        );
        w.net.fund(w.address(0), 7 * 100_000_000_000);
        let left = estimate().saturating_sub(rise);
        assert_eq!(
            incoming(&w.activity()),
            [7 * 100_000_000_000 - left],
            "rise {rise}"
        );
    }
}

/// How a later apply gets no signature: it asks for another credit key
/// (refused by the lock-key signer), or for the lock's own key with the
/// vault locked meanwhile (refused by the vault).
#[derive(Debug, Clone, Copy)]
enum NoSignature {
    OtherKey,
    VaultLocked,
}

impl NoSignature {
    fn set(self, lib: &FakeFund) {
        match self {
            Self::OtherKey => {
                *lib.key.lock().unwrap() = DerivationPath::from_str("m/9'/1'/5'/5'/0").unwrap();
            }
            Self::VaultLocked => lib.lock_vault_in_apply.store(true, Ordering::SeqCst),
        }
    }
}

#[test]
fn a_press_that_signs_nothing_leaves_an_earlier_signed_apply_open() {
    let hows = [NoSignature::OtherKey, NoSignature::VaultLocked];
    let reads = [SpentRead::Unspent, SpentRead::Unread];
    for (how, read) in (hows.into_iter()).flat_map(|how| reads.map(|read| (how, read))) {
        let (w, lib) = fund_world();
        let outpoint = own_checking_fund(&w.f, &lib);
        how.set(&lib);
        lib.proves(outpoint, read);
        lib.answer(Answer::Failed);
        let state = resume_of(&w.f, &lib, outpoint).unwrap();
        let told = match read {
            SpentRead::Unread => state == PlatformFundState::ConsumptionUnknown,
            _ => matches!(state, PlatformFundState::NotApplied { .. }),
        };
        assert!(told, "{how:?} {read:?}: {state:?}");
        assert_eq!(lib.signed.lock().unwrap().last(), Some(&false), "{how:?}");
        assert!(fund_record(&w.f, outpoint.txid).unwrap().armed, "{how:?}");
        w.net.fund(w.address(0), estimate());
        let rows = w.activity();
        assert!(incoming(&rows).is_empty(), "{how:?}: {rows:?}");
        assert_eq!(
            fund_rows(&rows),
            [(PlatformActivityState::Pending, estimate(), false)]
        );
    }
}

/// A lock Platform reported used is finished elsewhere for every later
/// Finish too: never `Applied`, and never applied again.
#[test]
fn a_reported_lock_finishes_as_reported_every_time() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    lib.track(lib.lock(1, 1_000_000, AssetLockStatus::RecoveredFromChain, true));
    let at = lib.outpoint(0);
    lib.proves(at, SpentRead::Consumed);
    lib.answer(Answer::Consumed { of: None });
    assert_eq!(finish(&fx, &lib, at).0.unwrap(), LockFinish::ReportedUsed);
    assert_eq!(finish(&fx, &lib, at).0.unwrap(), LockFinish::ReportedUsed);
    assert_eq!(lib.applied(), [at]);
}

/// What a restored lock's armed record absorbed of a payment is the
/// payment's again when the record is removed on Platform's "already
/// consumed": incoming in full, nothing lost.
#[test]
fn a_removed_restored_record_gives_back_what_it_absorbed() {
    let (w, lib) = fund_world();
    lib.track(lib.lock(1, 1_000_000, AssetLockStatus::RecoveredFromChain, true));
    let at = lib.outpoint(0);
    lib.answer(Answer::Failed);
    assert_eq!(finish(&w.f, &lib, at).0.unwrap(), LockFinish::Checking);
    assert!(fund_record(&w.f, at.txid).unwrap().armed);
    let paid = 3 * 100_000_000_000;
    w.net.fund(w.address(0), paid);
    let rows = w.activity();
    assert_eq!(
        incoming(&rows).iter().sum::<u64>(),
        paid - 1_000_000_000,
        "{rows:?}"
    );
    lib.proves(at, SpentRead::Consumed);
    lib.answer(Answer::Consumed { of: None });
    assert_eq!(finish(&w.f, &lib, at).0.unwrap(), LockFinish::ReportedUsed);
    let rows = w.activity();
    assert!(fund_rows(&rows).is_empty(), "{rows:?}");
    assert_eq!(incoming(&rows).iter().sum::<u64>(), paid, "{rows:?}");
}

/// The journal's settled record of a lock alone in its transaction is
/// the fund's evidence too (its outpoint mark unwritten).
#[test]
fn a_fund_settled_by_txid_alone_completes_on_the_next_read() {
    let (w, lib) = fund_world();
    let outpoint = own_checking_fund(&w.f, &lib);
    w.net.fund(w.address(0), estimate());
    let row = lib.tracked.lock().unwrap()[0].clone();
    let (s, wallet) = (Arc::clone(&w.f.s), w.f.wallet);
    w.f.engine.block_on(track_in_wallet(&s, wallet, row));
    let rows = w.activity();
    assert_eq!(
        fund_rows(&rows),
        [(PlatformActivityState::Pending, estimate(), false)],
        "tracked, not settled: {rows:?}"
    );
    (w.f.engine)
        .block_on(async move {
            (s.leases)
                .settle_top_up(wallet, outpoint.txid, TopUpSettled::Applied)
                .await
        })
        .unwrap();
    counted_once(&w, estimate(), true);
}

/// The journal's settled record by txid is no evidence for a lock whose
/// transaction has another credit output: the fund stays pending until its
/// own output is settled.
#[test]
fn a_txid_settled_record_leaves_a_fund_sharing_its_transaction_pending() {
    let (w, lib) = fund_world();
    let tx = conformance::transaction(1, 2, 1_000_000, &lib.script);
    let row = conformance::tracked(
        &tx,
        0,
        AssetLockFundingType::AssetLockAddressTopUp,
        AssetLockStatus::RecoveredFromChain,
        true,
    );
    let at = row.out_point;
    lib.track(row.clone());
    lib.answer(Answer::Failed);
    assert_eq!(finish(&w.f, &lib, at).0.unwrap(), LockFinish::Checking);
    assert!(fund_record(&w.f, at.txid).unwrap().armed);
    w.net.fund(w.address(0), estimate());
    let (s, wallet) = (Arc::clone(&w.f.s), w.f.wallet);
    w.f.engine.block_on(track_in_wallet(&s, wallet, row));
    (w.f.engine)
        .block_on(async move {
            (s.leases)
                .settle_top_up(wallet, at.txid, TopUpSettled::Applied)
                .await
        })
        .unwrap();
    let rows = w.activity();
    assert_eq!(
        fund_rows(&rows),
        [(PlatformActivityState::Pending, estimate(), false)],
        "{rows:?}"
    );
    assert!(incoming(&rows).is_empty(), "{rows:?}");
    record_mark(&w.f, Mark::Settled, at);
    counted_once(&w, estimate(), true);
}

/// A fund closed as its lock left the library is armed again (pending)
/// by a later apply that signs: the lock came back, and that signature
/// may execute.
#[test]
fn a_closed_fund_is_armed_again_by_a_later_signature() {
    let (w, lib) = fund_world();
    *lib.funding.lock().unwrap() = Script::Unproved;
    fund_of(&w.f, &lib).unwrap();
    let row = lib.tracked.lock().unwrap()[0].clone();
    let outpoint = row.out_point;
    let (s, wallet) = (Arc::clone(&w.f.s), w.f.wallet);
    caught_up(&w.f);
    let failed = [(PlatformActivityState::Failed, estimate(), false)];
    assert_eq!(fund_rows(&w.activity()), failed, "untracked");
    w.f.engine.block_on(track_in_wallet(&s, wallet, row));
    lib.prove(outpoint);
    lib.answer(Answer::Failed);
    assert_eq!(
        resume_of(&w.f, &lib, outpoint).unwrap(),
        PlatformFundState::ConsumptionUnknown
    );
    assert!(fund_record(&w.f, outpoint.txid).unwrap().armed);
    w.net.fund(w.address(0), estimate());
    let rows = w.activity();
    assert!(incoming(&rows).is_empty(), "{rows:?}");
    assert_eq!(
        fund_rows(&rows),
        [(PlatformActivityState::Pending, estimate(), false)]
    );
}

/// Platform's "already consumed" after an apply asked for a signature and
/// got none: the fund never signed, so it closes rather than completing.
#[test]
fn already_consumed_with_no_signature_closes_the_fund() {
    for how in [NoSignature::OtherKey, NoSignature::VaultLocked] {
        let (w, lib) = fund_world();
        let outpoint = own_open_fund(&w.f, &lib);
        how.set(&lib);
        lib.answer(Answer::Consumed { of: None });
        assert_eq!(
            resume_of(&w.f, &lib, outpoint).unwrap(),
            PlatformFundState::AlreadyAdded,
            "{how:?}"
        );
        assert_eq!(lib.signed.lock().unwrap().last(), Some(&false), "{how:?}");
        assert_eq!(
            fund_rows(&w.activity()),
            [(PlatformActivityState::Failed, estimate(), false)],
            "{how:?}"
        );
    }
}

/// Arming says what it did, and undoing touches only that: a second
/// arming changes nothing and undoing it leaves the first's; a restored
/// lock's record is made, and undoing that removes it.
#[test]
fn arming_names_what_it_did_and_undoing_touches_only_that() {
    use platform_moves::{Arming, arm_fund, disarm_fund};
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    let own = own_open_fund(&fx, &lib);
    lib.track(lib.lock(1, 1_000_000, AssetLockStatus::RecoveredFromChain, true));
    let restored = lib.outpoint(1);
    let wallet = fx.wallet;
    let arm = |at: OutPoint| {
        let s = Arc::clone(&fx.s);
        (fx.engine)
            .block_on(
                async move { arm_fund(&s, wallet, (at, 1_000_000), "a".into(), 1, None).await },
            )
            .unwrap()
    };
    let disarm = |at: OutPoint, arming| {
        let s = Arc::clone(&fx.s);
        (fx.engine)
            .block_on(async move { disarm_fund(&s, wallet, &at.txid.to_string(), arming).await })
            .unwrap();
    };
    assert_eq!(arm(own), Arming::Armed);
    assert_eq!(arm(own), Arming::Unchanged);
    disarm(own, Arming::Unchanged);
    assert!(fund_record(&fx, own.txid).unwrap().armed);
    disarm(own, Arming::Armed);
    assert!(!fund_record(&fx, own.txid).unwrap().armed);
    assert_eq!(arm(restored), Arming::Made);
    assert!(fund_record(&fx, restored.txid).unwrap().restored);
    disarm(restored, Arming::Made);
    assert!(fund_record(&fx, restored.txid).is_none());
}

/// 0.2 fund needs_grant: the funding call charges its whole quote, so a
/// grant of exactly the quote leaves no Funding budget, and the apply of
/// the lock that call made still runs, on the signer taken before it. One
/// Core lock, applied once, nothing pending.
#[test]
fn a_fund_under_exactly_its_quote_grant_applies_its_lock() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    let quote = quote_of(&fx, &lib, 1_000_000).unwrap();
    assert_eq!(quote.grant.max_duffs, exact_grant(&fx, 1_000_000));
    lib.answer(Answer::Done(Some(944_000_000)));
    let (wallet, grant) = (fx.wallet, grant(&fx, quote.grant.max_duffs, 0));
    let out = run(&fx, &lib, move |s, lib| async move {
        fund::fund(
            &s,
            wallet,
            &*lib,
            FundAmount::Duffs { duffs: 1_000_000 },
            &grant,
        )
        .await
    })
    .unwrap();
    assert_eq!(
        out.state,
        PlatformFundState::Applied {
            credits: 944_000_000
        }
    );
    let outpoint = lib.outpoint(0);
    assert_eq!(lib.funds.load(Ordering::SeqCst), 1, "one Core lock");
    assert_eq!(lib.applied(), [outpoint], "applied once");
    assert_eq!(*lib.signed.lock().unwrap(), [true]);
    assert!(settled(&fx).contains(&outpoint.txid));
    assert!(pending_of(&fx, &lib).is_empty());
}

/// Applies the proved fund lock `outpoint` on a lease whose funding call
/// first spent its whole Funding budget, holding the signer that lease
/// issued before that call (`keep_signer`) or asking the lease for it.
fn apply_after_spent_funding(
    fx: &Fixture,
    lib: &Arc<FakeFund>,
    outpoint: OutPoint,
    keep_signer: bool,
) -> Result<LockFinish, PlatformError> {
    let (wallet, grant) = (fx.wallet, grant(fx, exact_grant(fx, 1_000_000), 0));
    run(fx, lib, move |s, lib| async move {
        let lease = (s.begin_lease(wallet, FlowKind::PlatformAddressFund, &[grant])).await?;
        let held = locks::FundedLease::before_funding(lease.clone()).unwrap();
        let key = FundingKey {
            funding_type: AssetLockFundingType::AssetLockAddressTopUp,
            identity_index: 0,
            account: 0,
        };
        let step = format!("paddr/spent-{keep_signer}/funding");
        let permit = (lib.funding_permit(&lease, step, key, 1_000_000))
            .await
            .unwrap();
        permit.finish(true);
        assert_eq!(lease.available(BudgetPurpose::Funding).unwrap(), 0);
        let kind = FundLocks::new(&s, wallet, &*lib);
        match keep_signer {
            true => locks::finish(&kind, outpoint, || async { Ok(held) }).await,
            false => locks::finish(&kind, outpoint, || async { Ok(lease) }).await,
        }
    })
}

/// A proved fund lock not applied yet, its funding call's lease gone.
fn proved_unapplied_fund(fx: &Fixture, lib: &Arc<FakeFund>) -> OutPoint {
    *lib.funding.lock().unwrap() = Script::Unproved;
    fund_of(fx, lib).unwrap();
    let outpoint = lib.outpoint(0);
    lib.prove(outpoint);
    lib.answer(Answer::Done(None));
    outpoint
}

/// The kept signer is the fund's own call only: once a funding call spent
/// a lease's whole Funding budget, an apply that asks the lease for its
/// signer (as a resume, Finish and the recovery do) is still refused
/// `needs_grant`, while one holding the signer the lease issued before
/// that call applies the lock.
#[test]
fn a_spent_funding_budget_refuses_an_apply_that_did_not_take_its_signer_first() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    let outpoint = proved_unapplied_fund(&fx, &lib);
    assert_eq!(
        apply_after_spent_funding(&fx, &lib, outpoint, false).unwrap_err(),
        PlatformError::from(super::lease::LeaseError::NeedsGrant(BudgetPurpose::Funding))
    );
    assert!(lib.applied().is_empty(), "nothing applied on a spent lease");
    assert_eq!(
        apply_after_spent_funding(&fx, &lib, outpoint, true).unwrap(),
        LockFinish::Applied
    );
    assert_eq!(lib.applied(), [outpoint]);
    assert_eq!(lib.funds.load(Ordering::SeqCst), 1, "no new lock");
}

/// The lock an apply refused `needs_grant` leaves behind (as a fund did
/// before its signer was kept) is listed proved and blocks a new fund; its
/// Finish, a resume under a one-duff grant, applies that same lock.
#[test]
fn a_lock_a_refused_apply_left_finishes_under_one_duff_with_no_new_lock() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    let outpoint = proved_unapplied_fund(&fx, &lib);
    apply_after_spent_funding(&fx, &lib, outpoint, false).unwrap_err();
    let txid = outpoint.txid.to_string();
    assert_eq!(pending_of(&fx, &lib), [(txid.clone(), true, false)]);
    assert_eq!(
        quote_of(&fx, &lib, 1_000_000).unwrap_err(),
        CreditsError::FundPending { txid }
    );
    lib.answer(Answer::Done(Some(944_000_000)));
    assert_eq!(
        resume_of(&fx, &lib, outpoint).unwrap(),
        PlatformFundState::Applied {
            credits: 944_000_000
        }
    );
    assert_eq!(lib.applied(), [outpoint]);
    assert_eq!(lib.funds.load(Ordering::SeqCst), 1, "no second Core lock");
    assert!(pending_of(&fx, &lib).is_empty());
}

/// A grant funds one lock: the exact grant a fund redeemed is refused
/// `grant_invalid` for a second (a redeemed grant begins no other lease),
/// whatever the first fund's apply did.
#[test]
fn an_exact_grant_funds_one_lock() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    lib.answer(Answer::Done(None));
    let (wallet, grant) = (fx.wallet, grant(&fx, exact_grant(&fx, 1_000_000), 0));
    let again = grant.clone();
    run(&fx, &lib, move |s, lib| async move {
        fund::fund(
            &s,
            wallet,
            &*lib,
            FundAmount::Duffs { duffs: 1_000_000 },
            &grant,
        )
        .await
    })
    .unwrap();
    let second = run(&fx, &lib, move |s, lib| async move {
        fund::fund(
            &s,
            wallet,
            &*lib,
            FundAmount::Duffs { duffs: 1_000_000 },
            &again,
        )
        .await
    });
    assert_eq!(code(second), "platform.grant_invalid");
    assert_eq!(lib.funds.load(Ordering::SeqCst), 1, "one Core lock");
}

/// The recovery's Finish (`finish_transfer`) of the lock a refused apply
/// left applies that same lock under a one-duff grant, with no new lock.
#[test]
fn the_recovery_finish_applies_the_lock_a_refused_apply_left() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    let outpoint = proved_unapplied_fund(&fx, &lib);
    apply_after_spent_funding(&fx, &lib, outpoint, false).unwrap_err();
    lib.answer(Answer::Done(Some(944_000_000)));
    let (wallet, grant) = (fx.wallet, grant(&fx, 1, 0));
    let finished = run(&fx, &lib, move |s, lib| async move {
        unfinished::finish_fund(&s, wallet, &*lib, outpoint, &grant).await
    });
    assert_eq!(finished.unwrap(), LockFinish::Applied);
    assert_eq!(lib.applied(), [outpoint]);
    assert_eq!(lib.funds.load(Ordering::SeqCst), 1, "no new lock");
    assert!(pending_of(&fx, &lib).is_empty());
}

/// An exact-grant fund's lock not applied before a restart is listed
/// again after it, and a resume under a fresh lease applies that lock,
/// with no new one.
#[test]
fn an_unapplied_exact_grant_lock_finishes_on_a_fresh_lease_after_a_reopen() {
    let (mut w, lib) = fund_world();
    let outpoint = own_open_fund(&w.f, &lib);
    let row = (lib.tracked.lock().unwrap().iter())
        .find(|l| l.out_point == outpoint)
        .cloned()
        .unwrap();
    assert_eq!(lib.funds.load(Ordering::SeqCst), 1);
    drop(lib);
    w.reopen();
    let mut again = FakeFund::new(&w.f);
    again.receive = w.address(0);
    let again = Arc::new(again);
    again.track(row);
    let txid = outpoint.txid.to_string();
    assert_eq!(pending_of(&w.f, &again), [(txid, true, false)]);
    again.answer(Answer::Done(Some(944_000_000)));
    assert_eq!(
        resume_of(&w.f, &again, outpoint).unwrap(),
        PlatformFundState::Applied {
            credits: 944_000_000
        }
    );
    assert_eq!(again.applied(), [outpoint]);
    assert_eq!(again.funds.load(Ordering::SeqCst), 0, "no new lock");
    assert!(pending_of(&w.f, &again).is_empty());
}

/// The fund's lease revoked between its funding call and its apply: the
/// kept signer applies nothing (the apply's call permit is refused), the
/// fund ends `NotApplied`, the lock stays pending, and a later Finish
/// applies it once. A permit asked while the revoking call still holds the
/// barrier is refused as `platform.cancelled`; once the barrier is clear,
/// as `platform.lease_revoked`. The fund's copy reads both as the approval
/// ending with the lock pending.
#[test]
fn a_lease_revoked_between_the_funding_and_the_apply_leaves_the_lock_for_finish() {
    for (during_the_revocation, error) in [
        (false, "platform.lease_revoked"),
        (true, "platform.cancelled"),
    ] {
        let (fx, lib, out) = revoked_before_the_apply(during_the_revocation);
        assert_eq!(
            out.state,
            PlatformFundState::NotApplied {
                error: error.into()
            },
            "{error}"
        );
        let outpoint = lib.outpoint(0);
        assert!(
            lib.applied().is_empty(),
            "nothing applied on the revoked lease"
        );
        assert!(lib.signed.lock().unwrap().is_empty());
        assert_eq!(
            pending_of(&fx, &lib),
            [(outpoint.txid.to_string(), true, false)]
        );
        assert_eq!(
            resume_of(&fx, &lib, outpoint).unwrap(),
            PlatformFundState::Applied {
                credits: 944_000_000
            }
        );
        assert_eq!(lib.applied(), [outpoint], "applied once");
        assert_eq!(*lib.signed.lock().unwrap(), [true], "Finish signed it");
        assert_eq!(lib.funds.load(Ordering::SeqCst), 1, "no new lock");
    }
}

/// Only guards against a hang: a correct run ends in well under a second.
const HANDSHAKE_GUARD: Duration = Duration::from_secs(300);

/// A fund whose lease a passphrase change revokes once its funding call is
/// over and before its apply's call permit: with the apply asked while the
/// revoking call is still running (`during_the_revocation`), or after it.
fn revoked_before_the_apply(
    during_the_revocation: bool,
) -> (Fixture, Arc<FakeFund>, PlatformFundOutcome) {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    let (waiting, release) = (Arc::default(), Arc::default());
    *lib.apply_gate.lock().unwrap() = Some((Arc::clone(&waiting), Arc::clone(&release)));
    lib.answer(Answer::Done(Some(944_000_000)));
    let (wallet, grant) = (fx.wallet, grant(&fx, exact_grant(&fx, 1_000_000), 0));
    let out = run(&fx, &lib, move |s, lib| async move {
        let (in_gate, gate_open) = (tokio::sync::oneshot::channel(), std::sync::mpsc::channel());
        let (in_gate_tx, in_gate_rx) = in_gate;
        let (open_tx, open_rx) = gate_open;
        let fund = async {
            let amount = FundAmount::Duffs { duffs: 1_000_000 };
            let out = fund::fund(&s, wallet, &*lib, amount, &grant).await;
            let _ = open_tx.send(());
            out
        };
        tokio::pin!(fund);
        let handshake = async {
            tokio::select! {
                early = &mut fund => panic!("the fund ended before its apply: {early:?}"),
                () = waiting.notified() => {}
            }
            let revoking = s.revoking_vault_op(RevokeCause::PassphraseChange, move |_| {
                if during_the_revocation {
                    in_gate_tx.send(()).unwrap();
                    open_rx.recv_timeout(HANDSHAKE_GUARD).unwrap();
                }
                Ok(())
            });
            let revoke = async {
                if during_the_revocation {
                    let apply = async {
                        in_gate_rx.await.unwrap();
                        release.notify_one();
                    };
                    let (revoked, ()) = tokio::join!(revoking, apply);
                    revoked.unwrap();
                } else {
                    revoking.await.unwrap();
                    release.notify_one();
                }
            };
            let (out, ()) = tokio::join!(&mut fund, revoke);
            out
        };
        tokio::time::timeout(HANDSHAKE_GUARD, handshake)
            .await
            .expect("hang guard: the fund's apply checkpoint, the revocation and the fund's end")
    })
    .unwrap();
    (fx, lib, out)
}

/// Closes the fixture's session and opens it again over the same
/// `app.sqlite`, `wallet.sqlite` and journal (a restart).
pub(super) fn reopen(fx: &mut Fixture) {
    (fx.engine)
        .block_on(fx.engine.close_network(crate::DashNetwork::Regtest))
        .unwrap();
    let options = crate::SessionOptions {
        dapi_addresses: vec!["http://127.0.0.1:1".into()],
        quorum_url: Some("http://127.0.0.1:1".into()),
        spv_peers: vec!["127.0.0.1:1".into()],
        no_platform: true,
        ..Default::default()
    };
    fx.s = (fx.engine)
        .block_on(fx.engine.open_network(crate::DashNetwork::Regtest, options))
        .unwrap();
    assert!(fx.engine.block_on(fx.s.leases.refresh_funding(fx.wallet)));
}

/// F2 on type 4: a restored lock, `RecoveredFromChain` with its proof,
/// that Platform answers "already consumed" for, the library unable to
/// record the answer at the real persister, and Platform's proved state
/// says consumed: reported used, off the list and the card, settled
/// nowhere, and so after a restart, with no second apply.
#[test]
fn a_restored_lock_platform_reports_used_leaves_the_card_across_a_restart() {
    let mut fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    let row = lib.lock(9, 1_000_000, AssetLockStatus::RecoveredFromChain, true);
    let at = row.out_point;
    lib.track(row.clone());
    lib.answer(Answer::Unrecorded);
    lib.proves(at, SpentRead::Consumed);
    let (finished, asked) = finish(&fx, &lib, at);
    assert!(asked);
    assert_eq!(finished.unwrap(), LockFinish::ReportedUsed);
    assert_eq!(reported(&fx, &lib), HashSet::from([at]));
    assert!(listed(&fx, &lib).unwrap().is_empty(), "off the card");
    assert!(!settled(&fx).contains(&at.txid), "settled nowhere");

    drop(lib);
    reopen(&mut fx);
    let lib = Arc::new(FakeFund::new(&fx));
    lib.track(row);
    assert!(listed(&fx, &lib).unwrap().is_empty(), "after a restart");
    let (again, asked) = finish(&fx, &lib, at);
    assert_eq!(again.unwrap(), LockFinish::ReportedUsed);
    assert!(!asked, "no lease, so no passphrase");
    assert!(lib.applied().is_empty());
}

/// F2's "Finish all" on type 4: both restored locks answered "already
/// consumed", unrecorded by the library and proved consumed, count as
/// already used.
#[test]
fn finish_transfers_counts_restored_fund_locks_platform_reports_used() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    for n in 1..=2 {
        let row = lib.lock(n, 1_000_000, AssetLockStatus::RecoveredFromChain, true);
        lib.proves(row.out_point, SpentRead::Consumed);
        lib.track(row);
        lib.answer(Answer::Unrecorded);
    }
    let report = finish_transfers(&fx, &lib);
    assert_eq!((report.resumed, report.completed), (2, 0));
    assert_eq!((report.still_pending, report.already_used), (0, 2));
    assert!(listed(&fx, &lib).unwrap().is_empty());
    assert_eq!(
        reported(&fx, &lib),
        HashSet::from([lib.outpoint(0), lib.outpoint(1)])
    );
}

/// Another persistence failure after the signature is no answer: the
/// restored lock reads Checking, an untried one stays Ready, and neither
/// is reported used.
#[test]
fn a_persistence_failure_leaves_a_restored_fund_lock_unfinished() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    for n in 1..=2 {
        lib.track(lib.lock(n, 1_000_000, AssetLockStatus::ChainLocked, true));
    }
    let (failed, untried) = (lib.outpoint(0), lib.outpoint(1));
    lib.answer(Answer::PersistFailed);
    assert_eq!(finish(&fx, &lib, failed).0.unwrap(), LockFinish::Checking);
    assert_eq!(
        state_of(&fx, &lib),
        [
            (failed, UnfinishedState::Checking),
            (untried, UnfinishedState::Ready),
        ]
    );
    assert!(reported(&fx, &lib).is_empty());
}

#[path = "core_max_fund_tests.rs"]
mod core_max_fund_tests;

#[path = "unfinished_remainder_tests.rs"]
pub(super) mod unfinished_remainder_tests;

/// BL-921: Platform's "already consumed" for a restored fund lock is not
/// taken without Platform's proof. With no proved answer (an error, no
/// proof, a timeout) or a proof that it is unspent, the lock reads
/// Checking, stays on the card and is reported used nowhere.
#[test]
fn an_unproved_already_consumed_leaves_a_restored_fund_lock_checking() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    for (n, read) in [
        (1, None),
        (2, Some(SpentRead::Unread)),
        (3, Some(SpentRead::Unspent)),
    ] {
        let row = lib.lock(n, 1_000_000, AssetLockStatus::RecoveredFromChain, true);
        let at = row.out_point;
        lib.track(row);
        if let Some(read) = read {
            lib.proves(at, read);
        }
        lib.answer(Answer::Unrecorded);
        let (finished, asked) = finish(&fx, &lib, at);
        assert!(asked, "{read:?}");
        assert_eq!(finished.unwrap(), LockFinish::Checking, "{read:?}");
        assert!(
            state_of(&fx, &lib).contains(&(at, UnfinishedState::Checking)),
            "{read:?} stays on the card"
        );
        assert!(!reported(&fx, &lib).contains(&at), "{read:?}");
    }
    assert!(reported(&fx, &lib).is_empty());
}

/// BL-921: a restored fund lock Platform's proof shows partly used (a
/// remaining value) is not used: it reads Checking, and "Check again"
/// applies it again (here the library's apply is proved).
#[test]
fn a_proved_remaining_fund_lock_stays_checking_and_check_again_applies_it() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    let row = lib.lock(4, 1_000_000, AssetLockStatus::RecoveredFromChain, true);
    let at = row.out_point;
    lib.track(row);
    lib.proves(at, SpentRead::Remaining { credits: 1 });
    lib.answer(Answer::Unrecorded);
    assert_eq!(finish(&fx, &lib, at).0.unwrap(), LockFinish::Checking);
    assert_eq!(state_of(&fx, &lib), [(at, UnfinishedState::Checking)]);
    assert!(reported(&fx, &lib).is_empty());

    lib.answer(Answer::Done(None));
    let (again, asked) = finish(&fx, &lib, at);
    assert!(asked);
    assert_eq!(again.unwrap(), LockFinish::Applied);
    assert_eq!(lib.applied.lock().unwrap().len(), 2, "applied again");
    assert!(state_of(&fx, &lib).is_empty());
}

/// BL-921: an earlier version kept Platform's unproved "already consumed"
/// as `recovery.address_fund.reported.<outpoint>`. That record no longer
/// hides the lock: it lists again as Checking (a restored lock), and leaves
/// the card only once Platform's proof says it is consumed.
#[test]
fn an_earlier_versions_unproved_report_no_longer_hides_a_fund_lock() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    let row = lib.lock(5, 1_000_000, AssetLockStatus::RecoveredFromChain, true);
    let at = row.out_point;
    lib.track(row);
    let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
    let appdb = s.live().unwrap().appdb;
    let scope = dw_appdb::local_scope(&wallet.to_string());
    let key = format!("recovery.address_fund.reported.{at}");
    appdb.set_setting_durable(&scope, &key, Some("1")).unwrap();

    assert!(reported(&fx, &lib).is_empty(), "not read");
    assert_eq!(
        state_of(&fx, &lib),
        [(at, UnfinishedState::Checking)],
        "listed again, Checking"
    );

    lib.proves(at, SpentRead::Consumed);
    lib.answer(Answer::Unrecorded);
    assert_eq!(finish(&fx, &lib, at).0.unwrap(), LockFinish::ReportedUsed);
    assert!(state_of(&fx, &lib).is_empty(), "off the card once proved");
    assert_eq!(reported(&fx, &lib), HashSet::from([at]));
}

/// BL-921 (funds review): the lock key counts as signed when it signed on
/// any attempt of the apply call, a library retry's included. An "already
/// consumed" a retry heard, with no signature of its own, is Platform's
/// answer, unproved: Checking without the proof, used only with it.
#[test]
fn an_already_consumed_after_a_signed_attempt_and_a_retry_needs_the_proof() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    let (unread, proved) = (
        lib.lock(6, 1_000_000, AssetLockStatus::RecoveredFromChain, true),
        lib.lock(7, 1_000_000, AssetLockStatus::RecoveredFromChain, true),
    );
    let (a, b) = (unread.out_point, proved.out_point);
    lib.track(unread);
    lib.track(proved);
    lib.answer(Answer::RetriedConsumed);
    let (finished, asked, outcomes) = finish_with_outcomes(&fx, &lib, a);
    assert!(asked);
    assert_eq!(finished.unwrap(), LockFinish::Checking);
    assert_eq!(outcomes, [FlowOutcome::MaybeSent], "the call signed");
    assert!(marks(&fx, &lib).1.outpoints.contains(&a));
    assert!(!reported(&fx, &lib).contains(&a));

    lib.proves(b, SpentRead::Consumed);
    lib.answer(Answer::RetriedConsumed);
    assert_eq!(finish(&fx, &lib, b).0.unwrap(), LockFinish::ReportedUsed);
    assert_eq!(reported(&fx, &lib), HashSet::from([b]));
    assert_eq!(
        *lib.signed.lock().unwrap(),
        [true, true],
        "one signature per call"
    );
}

/// #465: one unauthenticated "already consumed" answer is never final. A
/// restored fund lock Platform answers that for, with no proved read,
/// reads Checking, and after a restart it is listed again with Check
/// again. Check again applies it once the proved read says unspent, and
/// a later proved "consumed" takes another such lock off the card.
#[test]
fn an_unauthenticated_already_consumed_is_never_final_across_a_restart() {
    let mut fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    let (live, used) = (
        lib.lock(11, 1_000_000, AssetLockStatus::RecoveredFromChain, true),
        lib.lock(12, 1_000_000, AssetLockStatus::RecoveredFromChain, true),
    );
    let (a, b) = (live.out_point, used.out_point);
    lib.track(live.clone());
    lib.track(used.clone());
    for at in [a, b] {
        lib.answer(Answer::Unrecorded);
        assert_eq!(finish(&fx, &lib, at).0.unwrap(), LockFinish::Checking);
    }
    assert!(reported(&fx, &lib).is_empty(), "nothing taken as used");

    drop(lib);
    reopen(&mut fx);
    let lib = Arc::new(FakeFund::new(&fx));
    lib.track(live);
    lib.track(used);
    let listed = state_of(&fx, &lib);
    assert_eq!(listed.len(), 2, "{listed:?}");
    for at in [a, b] {
        assert!(
            listed.contains(&(at, UnfinishedState::Checking)),
            "listed again after a restart, with Check again: {listed:?}"
        );
    }

    lib.proves(a, SpentRead::Unspent);
    lib.answer(Answer::Done(None));
    let (applied, asked) = finish(&fx, &lib, a);
    assert!(asked);
    assert_eq!(applied.unwrap(), LockFinish::Applied, "unspent: applied");

    lib.proves(b, SpentRead::Consumed);
    lib.answer(Answer::Unrecorded);
    assert_eq!(finish(&fx, &lib, b).0.unwrap(), LockFinish::ReportedUsed);
    assert!(
        state_of(&fx, &lib).is_empty(),
        "the proved read settles both"
    );
}

/// On on mainnet since its funds ruling: at a protocol with address funds
/// "Add from Dash wallet" quotes, locks once and applies that lock once to
/// the receive address there, as on a test network; a lock out before
/// the ruling still finishes ("Check again", the recovery's Finish).
#[test]
fn a_fund_runs_on_mainnet_and_an_earlier_lock_still_finishes() {
    let fx = Fixture::new(0);
    let mut mainnet = FakeFund::new(&fx);
    mainnet.network = Network::Mainnet;
    let mainnet = Arc::new(mainnet);
    let quote = quote_of(&fx, &mainnet, 1_000_000).unwrap();
    assert_eq!(quote.duffs, 1_000_000);
    assert_eq!(quote.credits, 1_000_000_000 - fee());
    mainnet.answer(Answer::Done(None));
    let out = fund_of(&fx, &mainnet).unwrap();
    let outpoint = mainnet.outpoint(0);
    assert_eq!(out.txid, outpoint.txid.to_string());
    assert!(
        matches!(out.state, PlatformFundState::Applied { .. }),
        "{out:?}"
    );
    assert_eq!(mainnet.funds.load(Ordering::SeqCst), 1, "one lock");
    assert_eq!(
        *mainnet.applied.lock().unwrap(),
        [(outpoint, mainnet.receive)]
    );
    assert!(settled(&fx).contains(&outpoint.txid));
    assert!(pending_of(&fx, &mainnet).is_empty());
    assert!(mainnet.answers.lock().unwrap().is_empty());
    assert_eq!(
        code(resume_of(&fx, &mainnet, outpoint)),
        "invalid_argument",
        "a settled lock is not applied again"
    );
    assert_eq!(mainnet.applied().len(), 1, "applied once");

    // A lock out before the ruling, its proof in since, in another data folder.
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    *lib.funding.lock().unwrap() = Script::Unproved;
    fund_of(&fx, &lib).unwrap();
    let outpoint = lib.outpoint(0);
    lib.prove(outpoint);
    let mut later = FakeFund::new(&fx);
    later.network = Network::Mainnet;
    *later.tracked.lock().unwrap() = lib.tracked.lock().unwrap().clone();
    let later = Arc::new(later);
    later.answer(Answer::Done(None));
    assert_eq!(
        resume_of(&fx, &later, outpoint).unwrap(),
        PlatformFundState::Applied {
            credits: 1_000_000_000 - fee()
        }
    );
    assert_eq!(later.applied().len(), 1);

    // The recovery's Finish of a lock found on chain, on mainnet.
    let mut found = FakeFund::new(&fx);
    found.network = Network::Mainnet;
    let found = Arc::new(found);
    found.track(found.lock(9, 1_000_000, AssetLockStatus::RecoveredFromChain, true));
    let at = found.outpoint(0);
    found.answer(Answer::Done(Some(900_000_000)));
    let (finished, asked) = finish(&fx, &found, at);
    assert_eq!(finished.unwrap(), LockFinish::Applied);
    assert!(asked);
}

// ---- #585: a fund held on the wallet's bring-up ----

/// SPV started on `fx`'s session over `platform`, whose first bring-up
/// ends `PartialNoIdentity`, as a restart's can: from then `lib` is held
/// at `Startup` until a rerun answers.
fn held_on_the_bring_up(fx: &Fixture, lib: &FakeFund, platform: &Arc<PartialBringUp>) {
    *guard(&fx.s.platform.recovery.mock) = Some(Arc::clone(platform) as _);
    fx.engine.block_on(fx.s.start_spv()).unwrap();
    let startup = || fx.s.dashpay_startup(&fx.wallet).map(|s| s.startup).ok();
    wait_for("the partial bring-up, then SPV", || {
        startup() == Some(StartupStatus::PartialNoIdentity)
            && fx.s.spv_state().ok() == Some(super::SpvState::Running)
    });
    lib.startup_held.store(true, Ordering::SeqCst);
    assert_eq!(lib.funding_hold(), Some(RegistrationWait::Startup));
}

fn wait_for(what: &str, done: impl Fn() -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// "Check again" on `outpoint` under `grant`, admitted as
/// `DashPay::resume_platform_fund` admits it (`fund::on_lib`, signing):
/// the session's close preflight and an operation guard held throughout.
async fn admitted_resume(
    s: Arc<NetworkSession>,
    wallet: WalletId,
    lib: Arc<FakeFund>,
    outpoint: OutPoint,
    grant: String,
) -> Result<PlatformFundState, CreditsError> {
    let _admitted = (s.signing_preflight(true).await).map_err(PlatformError::from)?;
    let _op = s.enter().await.map_err(PlatformError::from)?;
    let txid = outpoint.txid.to_string();
    let resumed = fund::resume(&s, wallet, &*lib, &txid, &grant).await;
    resumed.map(|o| o.state)
}

/// #585 (Q63c): after a restart, the first "Check again" on a pending fund
/// of a wallet whose bring-up ended unanswered was refused as held (it
/// only asked for the rerun), and a second press went through. Now it
/// waits for the rerun it asks for and applies.
#[test]
fn a_first_resume_after_a_held_bring_up_waits_for_its_rerun() {
    let fx = Fixture::with_platform();
    let lib = Arc::new(FakeFund::new(&fx));
    let outpoint = own_open_fund(&fx, &lib);
    let platform = Arc::new(PartialBringUp::default());
    held_on_the_bring_up(&fx, &lib, &platform);
    lib.answer(Answer::Done(None));
    let press = admitted_resume(
        Arc::clone(&fx.s),
        fx.wallet,
        Arc::clone(&lib),
        outpoint,
        grant(&fx, 1, 0),
    );
    let (lib2, platform2) = (Arc::clone(&lib), Arc::clone(&platform));
    let answer = async move {
        while platform2.calls.load(Ordering::SeqCst) < 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        let waited = lib2.applied().is_empty();
        platform2.rerun.notify_one();
        waited
    };
    let (resumed, waited) = fx
        .engine
        .block_on(async move {
            tokio::time::timeout(Duration::from_secs(60), async {
                tokio::join!(press, answer)
            })
            .await
        })
        .expect("the press and the rerun end");
    assert!(waited, "nothing applied while the rerun ran");
    assert!(
        matches!(resumed, Ok(PlatformFundState::Applied { .. })),
        "{resumed:?}"
    );
    assert_eq!(lib.applied(), [outpoint]);
    assert_eq!(platform.calls.load(Ordering::SeqCst), 2, "one rerun");
}

/// #585 (Q63c): a "Check again" waiting on the rerun holds the session's
/// close preflight and gate, as a Finish does: an in-app close meanwhile is
/// refused as preparing and the grant stays unused. The session's own close ends the
/// wait at once, and the press is refused before it takes a lease.
#[test]
fn a_resume_waiting_on_the_rerun_refuses_a_close_and_ends_with_the_session() {
    let fx = Fixture::with_platform();
    let lib = Arc::new(FakeFund::new(&fx));
    let outpoint = own_open_fund(&fx, &lib);
    let platform = Arc::new(PartialBringUp::default());
    held_on_the_bring_up(&fx, &lib, &platform);
    lib.answer(Answer::Done(None));
    let g = grant(&fx, 1, 0);
    let press = fx.s.rt.spawn(admitted_resume(
        Arc::clone(&fx.s),
        fx.wallet,
        Arc::clone(&lib),
        outpoint,
        g.clone(),
    ));
    wait_for("the rerun the press asked for", || {
        platform.calls.load(Ordering::SeqCst) == 2
    });
    std::thread::sleep(Duration::from_millis(200));
    let closed = fx.engine.block_on(fx.engine.close_network_unless_busy(
        crate::DashNetwork::Regtest,
        Duration::from_millis(500),
        |_| None::<()>,
    ));
    assert!(
        matches!(closed, Err(crate::CloseRefused::Preparing)),
        "{closed:?}"
    );
    assert!(fx.unused(&g), "the grant is unused");
    assert!(!press.is_finished(), "it still waits");

    // The press ends within 10 s of the close's start. The close itself
    // can take longer: SPV's teardown waits for the Platform syncs in
    // flight against the offline address, each up to its request deadline.
    let s = Arc::clone(&fx.s);
    let closing = fx.s.rt.spawn(async move { s.close().await });
    let resumed = fx
        .engine
        .block_on(async { tokio::time::timeout(Duration::from_secs(10), press).await })
        .expect("the press ends with the session")
        .unwrap();
    fx.engine
        .block_on(async { tokio::time::timeout(Duration::from_secs(60), closing).await })
        .expect("the close ends")
        .unwrap();
    // A press reading its hold after the close is still held.
    assert_eq!(lib.funding_hold(), Some(RegistrationWait::Sync));
    assert!(
        matches!(&resumed, Ok(PlatformFundState::NotApplied { .. }) | Err(_)),
        "{resumed:?}"
    );
    assert!(lib.applied().is_empty(), "no apply");
    assert!(lib.signed.lock().unwrap().is_empty(), "no signature");
    platform.rerun.notify_one();
}

/// #585 (Q63c): Finish all waited on the bring-up's rerun whenever the
/// fund side opened, before its shielded pass and with no fund lock to
/// apply. Only a fund lock's apply reads the funding hold: with a shielded
/// lock alone, nothing waits and no rerun is asked for.
#[test]
fn finish_all_with_only_a_shielded_lock_does_not_wait_on_the_bring_up() {
    let dir = dw_testutil::private_tempdir();
    let events = Arc::new(super::journal_tests::Recorder::default());
    let engine = super::journal_tests::engine(dir.path(), events as Arc<dyn crate::EventSink>);
    let (s, wallet) = super::journal_tests::session(&engine, false);
    let grant = |max_duffs| {
        (s.vault)
            .authorize(
                dw_vault::GrantPurpose::PlatformOp {
                    max_duffs,
                    max_credits: 0,
                },
                Some(&wallet.0),
                dw_vault::Credential::None,
            )
            .unwrap()
            .id
    };
    let shielded = (
        "m/9'/1'/5'/5'/0",
        FlowKind::Shield,
        AssetLockFundingType::AssetLockShieldedAddressTopUp,
    );
    let at = restored_lock(&engine, &s, wallet, shielded, grant(1));
    engine.block_on(async {
        let lease = s
            .begin_lease(wallet, FlowKind::Shield, &[grant(1_100_000)])
            .await
            .unwrap();
        super::shielded_tests::record_deposit(&s, wallet, &lease, at).await;
    });
    let platform = Arc::new(PartialBringUp::default());
    *guard(&s.platform.recovery.mock) = Some(Arc::clone(&platform) as _);
    *guard(&s.platform.bring_up_waits) = Some((Duration::from_secs(120), Duration::from_secs(120)));
    engine.block_on(s.start_spv()).unwrap();
    let startup = || s.dashpay_startup(&wallet).map(|s| s.startup).ok();
    wait_for("the partial bring-up, then SPV", || {
        startup() == Some(StartupStatus::PartialNoIdentity)
            && s.spv_state().ok() == Some(super::SpvState::Running)
    });
    super::recovery_tests::caught_up(&s, wallet);
    let hold = || {
        engine.block_on(async {
            let lib = fund::PwFund::open(&s, wallet).await.unwrap();
            lib.funding_hold()
        })
    };
    assert_eq!(hold(), Some(RegistrationWait::Startup), "a fund would wait");

    let waited = Arc::new(TestPause::default());
    *guard(&s.platform.pause_bring_up_wait) = Some(Arc::clone(&waited));
    let finished = Arc::new(AtomicBool::new(false));
    let watchdog = {
        let (waited, finished, platform) = (
            Arc::clone(&waited),
            Arc::clone(&finished),
            Arc::clone(&platform),
        );
        std::thread::spawn(move || {
            while !finished.load(Ordering::SeqCst) {
                if waited.reached.load(Ordering::SeqCst) {
                    platform.rerun.notify_one();
                    waited.release.notify_one();
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        })
    };
    let started = std::time::Instant::now();
    let report = engine
        .block_on(s.dashpay(wallet).finish_asset_locks(grant(1)))
        .unwrap();
    let elapsed = started.elapsed();
    finished.store(true, Ordering::SeqCst);
    watchdog.join().unwrap();
    assert!(
        !waited.reached.load(Ordering::SeqCst),
        "Finish all waited on the bring-up"
    );
    guard(&s.platform.pause_bring_up_wait).take();
    assert_eq!(
        (report.by_kind.iter()).map(|k| k.kind).collect::<Vec<_>>(),
        [LockKindId::Shielded],
        "{report:?}"
    );
    assert!(elapsed < Duration::from_secs(60), "{elapsed:?}");
    assert!(report.unread.is_empty(), "{report:?}");
    assert_eq!(platform.calls.load(Ordering::SeqCst), 1, "no rerun asked");
    assert_eq!(startup(), Some(StartupStatus::PartialNoIdentity));
    assert_eq!(hold(), Some(RegistrationWait::Startup), "still held");
    let listed = engine
        .block_on(s.dashpay(wallet).unfinished_transfers())
        .unwrap();
    assert!(
        (listed.locks.iter()).any(|l| l.txid == at.txid.to_string()),
        "still unfinished offline"
    );
    platform.rerun.notify_one();
    engine
        .block_on(engine.close_network(crate::DashNetwork::Regtest))
        .unwrap();
}

/// #879: a close that starts while "Check again" waits for its lock's
/// proof (up to 30 s) does not wait for it: the wait ends unproved, so the
/// press is "waiting for proof", with nothing applied or signed.
#[test]
fn a_close_ends_a_resume_proof_wait_as_waiting_for_proof() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    *lib.funding.lock().unwrap() = Script::Unproved;
    fund_of(&fx, &lib).unwrap();
    let outpoint = lib.outpoint(0);
    let hold = Arc::new(crate::coins::TestPause::default());
    *lib.proof_hold.lock().unwrap() = Some(Arc::clone(&hold));
    let g = grant(&fx, 1, 0);
    let press = fx.s.rt.spawn(admitted_resume(
        Arc::clone(&fx.s),
        fx.wallet,
        Arc::clone(&lib),
        outpoint,
        g,
    ));
    wait_for("the proof wait", || hold.reached.load(Ordering::SeqCst));
    let s = Arc::clone(&fx.s);
    let closing = fx.s.rt.spawn(async move { s.close().await });
    let resumed = fx
        .engine
        .block_on(async { tokio::time::timeout(Duration::from_secs(10), press).await });
    hold.release.notify_one();
    let resumed = resumed.expect("the close ended the proof wait").unwrap();
    fx.engine
        .block_on(async { tokio::time::timeout(Duration::from_secs(60), closing).await })
        .expect("the close ends")
        .unwrap();
    assert_eq!(resumed, Ok(PlatformFundState::ProofWaiting));
    assert!(lib.applied().is_empty(), "no apply");
    assert!(lib.signed.lock().unwrap().is_empty(), "no signature");
}

/// The background check of restored transfers over type 4: each restored
/// lock is read once, with no lease and no apply. Proved used up leaves the
/// list for good (kept used); proved unused reads Ready; no proved answer
/// stays Checking, Check again its way out.
#[test]
fn the_background_check_reads_each_restored_fund_lock_once_and_applies_none() {
    use super::unfinished_auto as auto;
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    for n in 1..=3 {
        lib.track(lib.lock(n, 1_000_000, AssetLockStatus::RecoveredFromChain, true));
    }
    let (used, unused, unread) = (lib.outpoint(0), lib.outpoint(1), lib.outpoint(2));
    lib.proves(used, SpentRead::Consumed);
    lib.proves(unused, SpentRead::Unspent);
    lib.proves(unread, SpentRead::Unread);
    let wallet = fx.wallet;
    let read = run(&fx, &lib, move |s, lib| async move {
        let checks = s
            .platform
            .auto_checks
            .of(wallet, LockKindId::PlatformAddress);
        auto::check_all(&FundLocks::new(&s, wallet, &*lib), &checks).await
    });
    assert_eq!(read.len(), 3, "each lock read once: {read:?}");
    assert_eq!(lib.platform_reads.load(Ordering::SeqCst), 3);
    assert!(lib.applied().is_empty(), "nothing applied");
    assert_eq!(reported(&fx, &lib), HashSet::from([used]));
    let mut states = state_of(&fx, &lib);
    states.sort_by_key(|(at, _)| *at);
    let mut want = vec![
        (unused, UnfinishedState::Ready),
        (unread, UnfinishedState::Checking),
    ];
    want.sort_by_key(|(at, _)| *at);
    assert_eq!(states, want);
    let again = run(&fx, &lib, move |s, lib| async move {
        let checks = s
            .platform
            .auto_checks
            .of(wallet, LockKindId::PlatformAddress);
        auto::check_all(&FundLocks::new(&s, wallet, &*lib), &checks).await
    });
    assert!(again.is_empty(), "nothing due again yet: {again:?}");
}

#[test]
fn the_background_check_prunes_recheck_entries_for_resolved_locks() {
    use super::unfinished_auto as auto;
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    for n in 1..=3 {
        lib.track(lib.lock(n, 1_000_000, AssetLockStatus::RecoveredFromChain, true));
    }
    let (used, unused, unread) = (lib.outpoint(0), lib.outpoint(1), lib.outpoint(2));
    lib.proves(used, SpentRead::Consumed);
    lib.proves(unused, SpentRead::Unspent);
    lib.proves(unread, SpentRead::Unread);
    let wallet = fx.wallet;
    let after_first = run(&fx, &lib, move |s, lib| async move {
        let checks = s
            .platform
            .auto_checks
            .of(wallet, LockKindId::PlatformAddress);
        auto::check_all(&FundLocks::new(&s, wallet, &*lib), &checks).await;
        checks.remembered()
    });
    assert_eq!(after_first, 2, "resolved used lock entry must be pruned");

    lib.proves(unused, SpentRead::Consumed);
    lib.proves(unread, SpentRead::Consumed);
    let after_second = run(&fx, &lib, move |s, lib| async move {
        let checks = s
            .platform
            .auto_checks
            .of(wallet, LockKindId::PlatformAddress);
        checks.age(auto::RECHECK_AFTER);
        auto::check_all(&FundLocks::new(&s, wallet, &*lib), &checks).await;
        checks.remembered()
    });
    assert_eq!(after_second, 0, "all resolved lock entries must be pruned");
}

/// A restored fund lock Platform proves partly used is no lock the kind
/// keeps: it stays Checking with Check again, and the background check
/// still ends, reading it once, not again and again.
#[test]
fn the_background_check_ends_on_a_partly_used_fund_lock() {
    use super::unfinished_auto as auto;
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    lib.track(lib.lock(1, 1_000_000, AssetLockStatus::RecoveredFromChain, true));
    let at = lib.outpoint(0);
    lib.proves(at, SpentRead::Remaining { credits: 5_000 });
    let wallet = fx.wallet;
    let check = move |s: Arc<NetworkSession>, lib: Arc<FakeFund>| async move {
        let checks = s
            .platform
            .auto_checks
            .of(wallet, LockKindId::PlatformAddress);
        auto::check_all(&FundLocks::new(&s, wallet, &*lib), &checks).await
    };
    assert_eq!(
        run(&fx, &lib, check),
        [(at, SpentRead::Remaining { credits: 5_000 })]
    );
    assert!(run(&fx, &lib, check).is_empty(), "not read again");
    assert_eq!(lib.platform_reads.load(Ordering::SeqCst), 1);
    assert_eq!(state_of(&fx, &lib), [(at, UnfinishedState::Checking)]);
    assert!(reported(&fx, &lib).is_empty());
    assert!(lib.applied().is_empty());
}

/// A restored fund lock with an armed record (an earlier finish here may have
/// signed) is never listed Ready, and the background does not read it: it
/// stays Checking with Check again.
#[test]
fn the_background_check_keeps_an_unused_fund_lock_with_a_record_checking() {
    use super::unfinished_auto as auto;
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    lib.track(lib.lock(1, 1_000_000, AssetLockStatus::RecoveredFromChain, true));
    let at = lib.outpoint(0);
    lib.proves(at, SpentRead::Unspent);
    let wallet = fx.wallet;
    let s = Arc::clone(&fx.s);
    (fx.engine)
        .block_on(async move {
            platform_moves::arm_fund(&s, wallet, (at, 1_000_000), "a".into(), 1, None).await
        })
        .unwrap();
    let read = run(&fx, &lib, move |s, lib| async move {
        let checks = s
            .platform
            .auto_checks
            .of(wallet, LockKindId::PlatformAddress);
        auto::check_all(&FundLocks::new(&s, wallet, &*lib), &checks).await
    });
    assert!(read.is_empty(), "{read:?}");
    assert_eq!(lib.platform_reads.load(Ordering::SeqCst), 0);
    assert_eq!(state_of(&fx, &lib), [(at, UnfinishedState::Checking)]);
    assert!(reported(&fx, &lib).is_empty());
    assert!(lib.applied().is_empty());
}

#[test]
fn fund_and_resume_report_queued_and_activity_upgrades_with_sent_evidence() {
    use super::flows::PendingDispatch;
    let w = World::new();
    let lib = Arc::new(FakeFund::new(&w.f));
    *lib.funding.lock().unwrap() = Script::UnprovedErr;

    let out = fund_of(&w.f, &lib).unwrap();
    assert_eq!(out.state, PlatformFundState::ProofWaiting);
    assert_eq!(out.pending_dispatch, Some(PendingDispatch::Queued));

    let row = lib.tracked.lock().unwrap()[0].clone();
    let outpoint = row.out_point;
    let (s, wallet) = (Arc::clone(&w.f.s), w.f.wallet);
    w.f.engine.block_on(track_in_wallet(&s, wallet, row));

    // Resume on an unproved confirming lock stays Queued when wait_proof does not prove it.
    let g = grant(&w.f, 1, 0);
    let txid = outpoint.txid.to_string();
    let resumed = run(&w.f, &lib, move |s, lib| async move {
        fund::resume(&s, wallet, &*lib, &txid, &g).await
    })
    .unwrap();
    assert_eq!(resumed.state, PlatformFundState::ProofWaiting);
    assert_eq!(resumed.pending_dispatch, Some(PendingDispatch::Queued));

    // Activity shows Queued before Core lock proof is seen in ev.sent.
    let before = w.activity();
    let before_fund = before
        .iter()
        .find(|r| r.kind == PlatformActivityKind::FromCore)
        .unwrap();
    assert_eq!(before_fund.pending_dispatch, Some(PendingDispatch::Queued));

    // Once the wallet tracks a proved lock for that exact outpoint, ev.sent upgrades it to Broadcast.
    lib.prove(outpoint);
    let proved_row = lib.tracked.lock().unwrap()[0].clone();
    w.f.engine.block_on(track_in_wallet(&s, wallet, proved_row));
    let after = w.activity();
    let after_fund = after
        .iter()
        .find(|r| r.kind == PlatformActivityKind::FromCore)
        .unwrap();
    assert_eq!(
        after_fund.pending_dispatch,
        Some(PendingDispatch::Broadcast)
    );
}

#[cfg(unix)]
mod kill9;

pub(in crate::platform) mod unsent;

/// "Add from Dash wallet" pays an own P2PKH address: where Platform credits
/// none, an amount and a Max are refused at the quote and at the fund, before
/// a coin is locked or a grant redeemed.
#[test]
fn no_fund_locks_a_coin_for_an_address_platform_does_not_credit() {
    let fx = Fixture::new(0);
    let mut lib = FakeFund::new(&fx);
    lib.version = no_p2pkh_receivers().protocol_version;
    let lib = Arc::new(lib);
    let wallet = fx.wallet;
    for max in [false, true] {
        let amount = move |fund: bool| match (max, fund) {
            (false, _) => FundAmount::Duffs { duffs: 1_000_000 },
            (true, false) => FundAmount::All,
            (true, true) => FundAmount::QuotedAll { coin_set: [0; 32] },
        };
        let quoted = run(&fx, &lib, move |s, lib| async move {
            fund::quote(&s, wallet, &*lib, amount(false)).await
        });
        assert_eq!(quoted.unwrap_err(), CreditsError::PreflightRefused);
        let grant = grant(&fx, 10_000_000_000, 0);
        let g = grant.clone();
        let funded = run(&fx, &lib, move |s, lib| async move {
            fund::fund(&s, wallet, &*lib, amount(true), &g).await
        });
        assert_eq!(funded.unwrap_err(), CreditsError::PreflightRefused);
        assert!(fx.unused(&grant), "max {max}");
    }
    assert_eq!(lib.funds.load(Ordering::SeqCst), 0, "no lock built");
    assert!(lib.tracked.lock().unwrap().is_empty());
}

/// Dash locked for an Add before Platform stopped crediting P2PKH addresses:
/// "Finish" is refused before the lock's key signs or the grant is redeemed,
/// and the lock waits as it was: where Platform pays its address, the same
/// lock is applied.
#[test]
fn no_finish_pays_an_address_platform_does_not_credit() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    let outpoint = own_open_fund(&fx, &lib);
    let applied = lib.applied().len();
    lib.risen
        .store(no_p2pkh_receivers().protocol_version, Ordering::SeqCst);
    let (wallet, txid) = (fx.wallet, outpoint.txid.to_string());
    let grant = grant(&fx, 1, 0);
    let g = grant.clone();
    let finished = run(&fx, &lib, move |s, lib| async move {
        fund::resume(&s, wallet, &*lib, &txid, &g).await
    });
    assert_eq!(
        finished.unwrap().state,
        PlatformFundState::NotApplied {
            error: CreditsError::PreflightRefused.code().into()
        }
    );
    assert_eq!(lib.applied().len(), applied, "nothing signed");
    assert!(fx.unused(&grant));
    assert_eq!(states_of(&fx, &lib)[0].1, UnfinishedState::Ready);
    let report = finish_transfers(&fx, &lib);
    assert_eq!(
        lib.applied().len(),
        applied,
        "nor by Finish all: {report:?}"
    );

    lib.risen.store(0, Ordering::SeqCst);
    lib.answer(Answer::Done(Some(estimate())));
    assert!(matches!(
        resume_of(&fx, &lib, outpoint).unwrap(),
        PlatformFundState::Applied { .. }
    ));
}

/// A typed amount, as a Max, locks nothing while Platform does not answer,
/// whatever version it last had: at the quote, and at a Confirm shown before.
#[test]
fn an_amount_locks_nothing_while_platform_is_silent() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    quote_of(&fx, &lib, 1_000_000).unwrap();
    for risen in [0, no_p2pkh_receivers().protocol_version] {
        lib.risen.store(risen, Ordering::SeqCst);
        lib.silent.store(true, Ordering::SeqCst);
        assert_eq!(
            quote_of(&fx, &lib, 1_000_000).unwrap_err(),
            CreditsError::Platform(PlatformError::Unavailable)
        );
        let (wallet, grant) = (fx.wallet, grant(&fx, exact_grant(&fx, 1_000_000), 0));
        let g = grant.clone();
        let funded = run(&fx, &lib, move |s, lib| async move {
            let amount = FundAmount::Duffs { duffs: 1_000_000 };
            fund::fund(&s, wallet, &*lib, amount, &g).await
        });
        assert_eq!(
            funded.unwrap_err(),
            CreditsError::Platform(PlatformError::Unavailable)
        );
        assert!(fx.unused(&grant), "risen {risen}");
    }
    assert_eq!(lib.funds.load(Ordering::SeqCst), 0, "no lock built");
    assert!(lib.tracked.lock().unwrap().is_empty());

    lib.silent.store(false, Ordering::SeqCst);
    lib.risen.store(0, Ordering::SeqCst);
    lib.answer(Answer::Done(None));
    fund_of(&fx, &lib).unwrap();
}

/// An Add whose lock waits for its proof when Platform stops crediting P2PKH
/// addresses: one the network doesn't have is not sent again, and the press
/// says why, its grant unused. Nor is it while Platform does not answer. One
/// the network has is read, as before.
#[test]
fn a_waiting_add_is_not_sent_again_for_an_address_platform_does_not_credit() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    *lib.funding.lock().unwrap() = Script::Unproved;
    fund_of(&fx, &lib).unwrap();
    let outpoint = lib.outpoint(0);
    assert_eq!(states_of(&fx, &lib)[0].1, UnfinishedState::Confirming);
    let press = || {
        let (wallet, txid) = (fx.wallet, outpoint.txid.to_string());
        let grant = grant(&fx, 1, 0);
        let g = grant.clone();
        let out = run(&fx, &lib, move |s, lib| async move {
            fund::resume(&s, wallet, &*lib, &txid, &g).await
        });
        assert!(fx.unused(&grant));
        out.map(|o| o.state)
    };
    assert_eq!(press().unwrap(), PlatformFundState::ProofWaiting);
    let waits = || lib.waits.load(Ordering::SeqCst);
    assert_eq!(waits(), 1);

    lib.silent.store(true, Ordering::SeqCst);
    let silent = CreditsError::Platform(PlatformError::Unavailable);
    assert_eq!(press().unwrap_err(), silent);
    lib.silent.store(false, Ordering::SeqCst);
    lib.risen
        .store(no_p2pkh_receivers().protocol_version, Ordering::SeqCst);
    assert_eq!(press().unwrap_err(), CreditsError::PreflightRefused);
    assert_eq!(waits(), 1, "nothing that could send it ran");
    assert!(lib.applied().is_empty());

    lib.landed.lock().unwrap().insert(outpoint);
    assert_eq!(press().unwrap(), PlatformFundState::ProofWaiting);
    assert_eq!(waits(), 2);
}

/// The app ended after the apply of the fund lock at `outpoint` released its
/// signature, with no outcome recorded.
fn stopped_after_its_signature(fx: &Fixture, outpoint: OutPoint) {
    let to = fund_record(fx, outpoint.txid).unwrap().address;
    let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
    (fx.engine)
        .block_on(async move {
            let lock = (outpoint, 1_000_000);
            platform_moves::arm_fund(&s, wallet, lock, to, estimate(), None).await
        })
        .unwrap();
}

/// An Add cut off after its signature that Platform proves unused can still be
/// added: Check again tries it once more, however often it did not work.
#[test]
fn an_add_cut_off_after_its_signature_and_not_used_is_added_by_check_again() {
    let (mut w, lib) = fund_world();
    let outpoint = own_open_fund(&w.f, &lib);
    stopped_after_its_signature(&w.f, outpoint);
    let rows = lib.tracked.lock().unwrap().clone();
    drop(lib);
    w.reopen();
    let lib = Arc::new(FakeFund::new(&w.f));
    *lib.tracked.lock().unwrap() = rows;
    let listed = || {
        states_of(&w.f, &lib)
            .into_iter()
            .map(|l| l.1)
            .collect::<Vec<_>>()
    };
    assert_eq!(listed(), [UnfinishedState::Checking]);
    lib.proves(outpoint, SpentRead::Unspent);
    let key = lib.key.lock().unwrap().clone();
    NoSignature::OtherKey.set(&lib);
    lib.answer(Answer::Failed);
    let state = resume_of(&w.f, &lib, outpoint).unwrap();
    assert!(
        matches!(state, PlatformFundState::NotApplied { .. }),
        "{state:?}"
    );
    assert_eq!(listed(), [UnfinishedState::Checking]);
    *lib.key.lock().unwrap() = key;
    lib.answer(Answer::Done(Some(estimate())));
    assert_eq!(
        resume_of(&w.f, &lib, outpoint).unwrap(),
        PlatformFundState::Applied {
            credits: estimate()
        }
    );
    assert!(listed().is_empty());
    assert_eq!(lib.applied(), [outpoint; 2], "the same lock");
    w.net.fund(w.address(0), estimate());
    counted_once(&w, estimate(), false);
}

/// An Add whose first apply runs is not listed as one that may have been
/// taken. One cut off before that is, also while another to the same address
/// runs and while it is tried again itself.
#[test]
fn only_the_first_apply_of_an_add_keeps_it_from_reading_checking() {
    use UnfinishedState::{Checking, Ready};
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    let state = |at: OutPoint| {
        let listed: HashMap<_, _> = states_of(&fx, &lib).into_iter().collect();
        listed[&at.txid.to_string()]
    };
    let cut_off = own_open_fund(&fx, &lib);
    stopped_after_its_signature(&fx, cut_off);
    assert_eq!(state(cut_off), Checking);
    let second = own_open_fund(&fx, &lib);
    let to = |at: OutPoint| fund_record(&fx, at.txid).unwrap().address;
    assert_eq!(to(cut_off), to(second));
    assert_eq!([cut_off, second].map(state), [Checking, Ready]);
    let while_it_runs = |at: OutPoint| {
        let (signed, go) = (
            Arc::new(tokio::sync::Notify::new()),
            Arc::new(tokio::sync::Notify::new()),
        );
        *lib.signed_gate.lock().unwrap() = Some((Arc::clone(&signed), Arc::clone(&go)));
        lib.answer(Answer::Failed);
        std::thread::scope(|t| {
            let pressed = t.spawn(|| resume_of(&fx, &lib, at).unwrap());
            fx.engine.block_on(async move { signed.notified().await });
            let states = [cut_off, second].map(state);
            go.notify_one();
            assert_eq!(
                pressed.join().unwrap(),
                PlatformFundState::ConsumptionUnknown
            );
            states
        })
    };
    assert_eq!(while_it_runs(second), [Checking, Ready], "another runs");
    assert_eq!([cut_off, second].map(state), [Checking; 2]);
    assert_eq!(while_it_runs(cut_off), [Checking; 2], "it runs again");
}

/// An Add whose record can't be read may have been taken: Check again does not
/// say that it was not without an answer of Platform. One with no record was
/// never tried, and another one's record says nothing of it.
#[test]
fn an_add_whose_record_cannot_be_read_reads_checking() {
    use UnfinishedState::{Checking, Ready};
    #[derive(Debug)]
    enum Stored {
        NotARecord,
        AnothersRecord,
        None,
    }
    for stored in [Stored::NotARecord, Stored::AnothersRecord, Stored::None] {
        let fx = Fixture::new(0);
        let lib = Arc::new(FakeFund::new(&fx));
        let outpoint = own_open_fund(&fx, &lib);
        lib.track(lib.lock(9, 1_000_000, AssetLockStatus::ChainLocked, true));
        let other = lib.outpoint(1);
        let scope = dw_appdb::local_scope(&fx.wallet.to_string());
        let txid = outpoint.txid.to_string();
        let key = format!("platform_address/fund/{txid}");
        let appdb = fx.s.live().unwrap().appdb;
        let value = match stored {
            Stored::NotARecord => Some("x".to_owned()),
            Stored::AnothersRecord => {
                let own = appdb.setting(&scope, &key).unwrap().unwrap();
                assert!(own.contains(&txid));
                Some(own.replace(&txid, &other.txid.to_string()))
            }
            Stored::None => None,
        };
        appdb
            .set_setting_durable(&scope, &key, value.as_deref())
            .unwrap();
        let stands = match stored {
            Stored::None => Ready,
            _ => Checking,
        };
        let blocks = quote_of(&fx, &lib, 1_000_000).is_err();
        assert_eq!(blocks, stands == Ready, "a new one, {stored:?}");
        lib.silent.store(true, Ordering::SeqCst);
        let listed: HashMap<_, _> = state_of(&fx, &lib).into_iter().collect();
        assert_eq!(listed[&outpoint], stands, "{stored:?}");
        assert_eq!(listed[&other], Ready, "{stored:?}");
        let told = match stands {
            Checking => PlatformFundState::ConsumptionUnknown,
            _ => PlatformFundState::NotApplied {
                error: "platform.unavailable".into(),
            },
        };
        assert_eq!(resume_of(&fx, &lib, outpoint).unwrap(), told, "{stored:?}");
        assert!(lib.applied().is_empty());
    }
}

/// While none of the records can be read and an Add is open, a new one is
/// refused at the quote and at a Confirm shown before, the approval unused:
/// the open one may be one that can still be finished. Once they are read
/// again the next try goes through, beside an Add that may have been taken.
#[cfg(debug_assertions)]
#[test]
fn a_new_add_waits_until_the_records_can_be_read() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    let open = own_open_fund(&fx, &lib);
    stopped_after_its_signature(&fx, open);
    let path = fx.s.data_dir().join(dw_appdb::APP_DB_FILE);
    let unreadable = || {
        let point = "settings.read_platform_address/fund/";
        dw_appdb::fault::arm(&path, point, dw_appdb::fault::Stage::Before);
    };
    let pending = CreditsError::FundPending {
        txid: open.txid.to_string(),
    };
    quote_of(&fx, &lib, 1_000_000).unwrap();
    let grant = grant(&fx, exact_grant(&fx, 1_000_000), 0);
    let wallet = fx.wallet;
    let confirm = || {
        let g = grant.clone();
        run(&fx, &lib, move |s, lib| async move {
            let amount = FundAmount::Duffs { duffs: 1_000_000 };
            fund::fund(&s, wallet, &*lib, amount, &g).await
        })
    };
    unreadable();
    assert_eq!(quote_of(&fx, &lib, 1_000_000).unwrap_err(), pending);
    unreadable();
    assert_eq!(confirm().unwrap_err(), pending);
    assert!(fx.unused(&grant));
    assert_eq!(lib.funds.load(Ordering::SeqCst), 1, "no coin is locked");

    quote_of(&fx, &lib, 1_000_000).unwrap();
    lib.answer(Answer::Done(Some(estimate())));
    let added = confirm().unwrap();
    assert!(
        matches!(added.state, PlatformFundState::Applied { .. }),
        "{added:?}"
    );
    assert_ne!(added.txid, open.txid.to_string());
    assert_eq!(states_of(&fx, &lib)[0].1, UnfinishedState::Checking);
}

/// Every open Add reads Checking while none of the records can be read.
#[cfg(debug_assertions)]
#[test]
fn an_add_reads_checking_while_the_records_cannot_be_read() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    own_open_fund(&fx, &lib);
    assert_eq!(states_of(&fx, &lib)[0].1, UnfinishedState::Ready);
    let path = fx.s.data_dir().join(dw_appdb::APP_DB_FILE);
    let point = "settings.read_platform_address/fund/";
    dw_appdb::fault::arm(&path, point, dw_appdb::fault::Stage::Before);
    assert_eq!(states_of(&fx, &lib)[0].1, UnfinishedState::Checking);
    dw_appdb::fault::disarm(&path);
    assert_eq!(states_of(&fx, &lib)[0].1, UnfinishedState::Ready);
}

/// Check again on an Add that may have been taken before Platform stopped
/// crediting P2PKH addresses, or before it took up rules this build does not
/// know, whose answer was lost: no grant is redeemed and nothing signed. One
/// that Platform took is settled, and the press says that it is there. One it
/// did not take waits, and the press says why it is not applied. Without an
/// answer the press says neither, whether this session knows of the change or
/// not, also where the app ended before any outcome was recorded; an Add that
/// was never applied is not applied then either.
#[test]
fn check_again_after_the_change_says_what_platform_proves() {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Now {
        Ended,
        /// Known from before, and Platform answers nothing now.
        EndedSilent,
        /// Since a start, and Platform has answered nothing.
        Silent,
        /// As [`Self::Silent`], with the wallet still syncing.
        SilentSyncing,
        /// Platform answers, the wallet is still syncing.
        Syncing,
        Newer,
        /// As [`Self::Newer`], proved by a session that knew of the change.
        EndedThenNewer,
    }
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Before {
        Untried,
        Unanswered,
        /// The app ended after the signature.
        Stopped,
    }
    let reads = [SpentRead::Consumed, SpentRead::Unspent, SpentRead::Unread];
    let cases = [
        Now::Ended,
        Now::EndedSilent,
        Now::Silent,
        Now::SilentSyncing,
        Now::Syncing,
        Now::Newer,
        Now::EndedThenNewer,
    ]
    .into_iter()
    .flat_map(|now| reads.map(|read| (now, read)))
    .flat_map(|(now, read)| {
        [Before::Untried, Before::Unanswered, Before::Stopped].map(|b| (now, read, b))
    });
    for (now, read, before) in cases {
        let fx = Fixture::new(0);
        let lib = Arc::new(FakeFund::new(&fx));
        let outpoint = own_open_fund(&fx, &lib);
        match before {
            Before::Untried => {}
            Before::Unanswered => {
                lib.answer(Answer::Failed);
                resume_of(&fx, &lib, outpoint).unwrap();
            }
            Before::Stopped => stopped_after_its_signature(&fx, outpoint),
        }
        let tried = before != Before::Untried;
        let stands = match tried {
            true => UnfinishedState::Checking,
            false => UnfinishedState::Ready,
        };
        assert_eq!(states_of(&fx, &lib)[0].1, stands);
        let applied = lib.applied().len();
        let ended = no_p2pkh_receivers().protocol_version;
        match now {
            Now::Ended | Now::EndedSilent => lib.risen.store(ended, Ordering::SeqCst),
            Now::Silent | Now::SilentSyncing | Now::Syncing => {}
            Now::Newer => lib.newer.store(true, Ordering::SeqCst),
            Now::EndedThenNewer => {
                lib.risen.store(ended, Ordering::SeqCst);
                lib.newer.store(true, Ordering::SeqCst);
                let latest = dpp::version::PlatformVersion::latest().protocol_version;
                fx.s.platform.protocol.record(latest + 1, true);
            }
        }
        let silent = matches!(now, Now::EndedSilent | Now::Silent | Now::SilentSyncing);
        lib.silent.store(silent, Ordering::SeqCst);
        let syncing = matches!(now, Now::SilentSyncing | Now::Syncing);
        lib.syncing.store(syncing, Ordering::SeqCst);
        lib.proves(outpoint, read);
        let (wallet, txid) = (fx.wallet, outpoint.txid.to_string());
        let grant = grant(&fx, 1, 0);
        let g = grant.clone();
        let out = run(&fx, &lib, move |s, lib| async move {
            fund::resume(&s, wallet, &*lib, &txid, &g).await
        });
        let refused = match now {
            Now::Ended | Now::EndedSilent => "credits.preflight_refused",
            Now::Silent => "platform.unavailable",
            Now::SilentSyncing | Now::Syncing => "platform.context_unavailable",
            Now::Newer | Now::EndedThenNewer => "credits.rules_unsupported",
        };
        let read = match now {
            Now::Silent | Now::SilentSyncing | Now::Syncing => SpentRead::Unread,
            _ => read,
        };
        let case = format!("{now:?} {read:?} {before:?}");
        assert_eq!(
            out.unwrap().state,
            match read {
                SpentRead::Consumed => PlatformFundState::AlreadyAdded,
                SpentRead::Unread if tried => PlatformFundState::ConsumptionUnknown,
                _ => PlatformFundState::NotApplied {
                    error: refused.into()
                },
            },
            "{case}"
        );
        let used = read == SpentRead::Consumed;
        assert_eq!(reported(&fx, &lib).contains(&outpoint), used, "{case}");
        let left = states_of(&fx, &lib);
        assert_eq!(left.is_empty(), used, "{case}");
        assert!(left.iter().all(|l| l.1 == stands), "{case}");
        assert!(fx.unused(&grant), "{case}");
        assert_eq!(lib.applied().len(), applied, "{case}: nothing signed");
    }
}

/// Under rules this build does not know a new Add locks nothing, at the quote
/// and at a Confirm shown before, and one that waits to be sent is not sent:
/// what Platform credits then can't be told from the last version known.
#[test]
fn an_add_under_rules_this_build_does_not_know_is_refused() {
    let newer = CreditsError::Platform(PlatformError::RulesUnsupported);
    for waits in [false, true] {
        let fx = Fixture::new(0);
        let lib = Arc::new(FakeFund::new(&fx));
        let wallet = fx.wallet;
        let (grant, refused) = match waits {
            false => {
                quote_of(&fx, &lib, 1_000_000).unwrap();
                let grant = grant(&fx, exact_grant(&fx, 1_000_000), 0);
                lib.newer.store(true, Ordering::SeqCst);
                assert_eq!(quote_of(&fx, &lib, 1_000_000).unwrap_err(), newer);
                let g = grant.clone();
                let funded = run(&fx, &lib, move |s, lib| async move {
                    let amount = FundAmount::Duffs { duffs: 1_000_000 };
                    fund::fund(&s, wallet, &*lib, amount, &g).await
                });
                (grant, funded)
            }
            true => {
                *lib.funding.lock().unwrap() = Script::Unproved;
                fund_of(&fx, &lib).unwrap();
                let grant = grant(&fx, 1, 0);
                lib.newer.store(true, Ordering::SeqCst);
                let (txid, g) = (lib.outpoint(0).txid.to_string(), grant.clone());
                let finished = run(&fx, &lib, move |s, lib| async move {
                    fund::resume(&s, wallet, &*lib, &txid, &g).await
                });
                (grant, finished)
            }
        };
        assert_eq!(refused.unwrap_err(), newer, "waits {waits}");
        assert!(fx.unused(&grant), "waits {waits}");
        assert_eq!(lib.funds.load(Ordering::SeqCst), u32::from(waits));
        assert_eq!(lib.waits.load(Ordering::SeqCst), 0, "no lock sent");
        assert!(lib.applied().is_empty());
    }
}

/// Finish asks again right before the lock would be sent. What refuses it
/// then is what the person is told, not that the network's proof is awaited.
#[test]
fn finish_says_what_refused_the_lock_right_before_it_was_sent() {
    for why in [
        CreditsError::PreflightRefused,
        CreditsError::Platform(PlatformError::Unavailable),
        CreditsError::Platform(PlatformError::RulesUnsupported),
    ] {
        let fx = Fixture::new(0);
        let lib = Arc::new(FakeFund::new(&fx));
        *lib.funding.lock().unwrap() = Script::Unproved;
        fund_of(&fx, &lib).unwrap();
        *lib.held.lock().unwrap() = Some(why.clone());
        let (wallet, txid) = (fx.wallet, lib.outpoint(0).txid.to_string());
        let grant = grant(&fx, 1, 0);
        let g = grant.clone();
        let out = run(&fx, &lib, move |s, lib| async move {
            fund::resume(&s, wallet, &*lib, &txid, &g).await
        });
        assert_eq!(out.unwrap_err(), why);
        assert!(fx.unused(&grant));
        assert!(lib.applied().is_empty());

        // So does the recovery's finish of one read back without its proof.
        *lib.held.lock().unwrap() = Some(why.clone());
        let at = lib.outpoint(0);
        let finish = run(&fx, &lib, move |s, lib| async move {
            Ok::<_, PlatformError>(FundLocks::new(&s, wallet, &*lib).wait_proof(at).await)
        });
        let error = why.code().into();
        assert_eq!(finish.unwrap(), Some(LockFinish::NotApplied { error }));
    }
}
