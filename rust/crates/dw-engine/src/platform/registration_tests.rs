//! DP1-02's state machine against a real session, vault and app.sqlite,
//! with the library scripted ([`Fake`]): the kill matrix, the funding gate
//! and cap, restore adoption, the funding failures (H12), discard and
//! "Finish transfers".

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::task::Poll;
use std::time::{Duration, Instant};

use dashcore::{OutPoint, Txid};
use dpp::prelude::Identifier;
use dpp::version::PlatformVersion;
use dpp::version::v13::PROTOCOL_VERSION_13;
use dpp::version::v14::PROTOCOL_VERSION_14;
use dw_appdb::{AppDb, NewRegistration, RegistrationChange, RegistrationRow};
use dw_vault::{
    Credential, GrantPurpose, KdfParams, KdfPolicy, LockState, MemoryOsStore, VaultConfig,
};
use zeroize::Zeroizing;

use super::errors::{NameError, PlatformError, RegistrationError};
use super::flows::{BudgetPurpose, FlowKind};
use super::lease::mode_b::{LockFee, TrackedRow, TrackedStatus, index_trusted};
use super::lease::{CallPermit, FundingKey, Lease, StoredLock};
use super::names::{self, Lookup, NameAvailability, NameOutcome, UsernameCheck};
use super::recovery::{BoxedFuture, MockPlatform};
use super::registration::{
    self, InitialProfile, RegistrationFunding, RegistrationPhase, RegistrationRequest,
    RegistrationWait,
};
use super::registration_flow::{
    self as flow, Driver, FundError, LockInfo, LockStatus, RegistrationLib, Spendable,
};
use super::registration_rows::{Funding, Phase, ProfileRecord};
use super::runtime::guard;
use super::{SpvState, StartupStatus};
use crate::send::SpendOwner;
use crate::session::Manager;
use crate::{
    DashNetwork, Engine, EngineConfig, EngineError, ImportOptions, NetworkSession, WalletId,
};

const PHRASE: &str =
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
const PASS: &[u8] = b"pass phrase";
const COIN: u64 = 100_000_000;
/// Not contested (it has a digit 2–9).
const PLAIN: &str = "alice2";
const CONTESTED: &str = "alice";
const NAME_CREDITS: u64 = 50_000_000;
/// The Platform address a Shielded-funded row's create refunds to.
const FALLBACK: &str = "fallback-address";

/// The identity a Shielded funding record names.
fn identity_of(funding: &str) -> String {
    match super::registration_rows::Funding::decode(funding) {
        super::registration_rows::Decoded::Known(super::registration_rows::Funding::Shielded {
            identity: Some(identity),
            ..
        }) => identity,
        _ => panic!("no identity named"),
    }
}

struct NullSink;
impl crate::EventSink for NullSink {
    fn emit(&self, _: crate::EngineEvent) {}
}

struct Fixture {
    _dir: tempfile::TempDir,
    engine: Engine,
    session: Arc<NetworkSession>,
    wallet: WalletId,
}

/// An engine over a new data folder, its regtest session open and its vault
/// made, with no wallet; `before_sync`: before masternode sync.
fn new_folder(
    encrypted: bool,
    before_sync: bool,
) -> (tempfile::TempDir, Engine, Arc<NetworkSession>) {
    let dir = dw_testutil::private_tempdir();
    let engine = Engine::new(
        EngineConfig {
            data_root: dir.path().join("data"),
            worker_threads: Some(2),
            vault: VaultConfig {
                kdf: KdfPolicy::Fixed(KdfParams::TEST),
                os_store: Arc::new(MemoryOsStore::new()),
                ..VaultConfig::default()
            },
        },
        Arc::new(NullSink),
    )
    .unwrap();
    let session = engine
        .block_on(engine.open_network(
            DashNetwork::Regtest,
            crate::SessionOptions {
                dapi_addresses: vec!["http://127.0.0.1:1".into()],
                quorum_url: Some("http://127.0.0.1:1".into()),
                spv_peers: vec!["127.0.0.1:1".into()],
                before_masternode_sync: before_sync,
                ..Default::default()
            },
        ))
        .unwrap();
    let pass: Option<&'static [u8]> = encrypted.then_some(PASS);
    engine
        .block_on(session.vault_op(move |v| v.create(pass)))
        .unwrap();
    (dir, engine, session)
}

fn fixture(encrypted: bool) -> Fixture {
    fixture_at(encrypted, false)
}

/// [`fixture`]; `before_sync`: before masternode sync.
fn fixture_at(encrypted: bool, before_sync: bool) -> Fixture {
    let (dir, engine, session) = new_folder(encrypted, before_sync);
    let wallet = engine
        .block_on(session.import_wallet(
            Zeroizing::new(PHRASE.as_bytes().to_vec()),
            Zeroizing::new(Vec::new()),
            ImportOptions {
                birth_height: Some(0),
                core_compat: false,
                ..Default::default()
            },
        ))
        .unwrap();
    let f = Fixture {
        _dir: dir,
        engine,
        session,
        wallet,
    };
    // What the fake library's `fallback_address` gives.
    f.gave(FALLBACK);
    f
}

impl Fixture {
    /// The wallet backed up now and restored into another data folder.
    fn restored_elsewhere(&self) -> Self {
        let (dir, engine, session) = new_folder(false, false);
        let path = dir.path().join("wallet.dwbackup");
        let pass = || Some(Zeroizing::new(b"bk".to_vec()));
        self.engine
            .block_on(
                self.session
                    .backup_wallet(self.wallet, path.clone(), pass()),
            )
            .unwrap();
        let restored = engine
            .block_on(session.restore_backup(path, pass()))
            .unwrap();
        assert_eq!(restored, [self.wallet]);
        let f = Self {
            _dir: dir,
            engine,
            session,
            wallet: self.wallet,
        };
        f.gave(FALLBACK);
        f
    }

    fn appdb(&self) -> Arc<AppDb> {
        self.session.live().unwrap().appdb
    }

    fn grant(&self, max_duffs: u64, max_credits: u64, credential: Credential<'_>) -> String {
        self.session
            .vault()
            .authorize(
                GrantPurpose::PlatformOp {
                    max_duffs,
                    max_credits,
                },
                Some(&self.wallet.0),
                credential,
            )
            .unwrap()
            .id
    }

    /// The passphrase on an encrypted vault (these grants are over the
    /// signing window's limit), else no credential.
    fn credential(&self) -> Credential<'static> {
        if self.session.vault().status().encrypted {
            Credential::Passphrase(PASS)
        } else {
            Credential::None
        }
    }

    fn lease(&self) -> Lease {
        let g = self.grant(COIN, 10 * COIN * 1000, self.credential());
        self.engine
            .block_on(
                self.session
                    .begin_lease(self.wallet, FlowKind::Registration, &[g]),
            )
            .unwrap()
    }

    fn fake(&self) -> Arc<Fake> {
        Arc::new(Fake::new(
            self.appdb(),
            self.wallet,
            Arc::clone(&self.session.platform.registrations),
            Arc::downgrade(&self.session),
        ))
    }

    /// A confirmed coin of 1 DASH on the wallet's BIP44 account 0 (no
    /// transaction behind it: the asset-lock builds stay offline).
    fn coin(&self) -> (Arc<platform_wallet::PlatformWallet>, OutPoint) {
        self.coin_at(0)
    }

    /// A confirmed 1 DASH BIP44 coin at output `vout` of txid 0xee….
    fn coin_at(&self, vout: u32) -> (Arc<platform_wallet::PlatformWallet>, OutPoint) {
        let wallet = self
            .engine
            .block_on(self.session.wallet(&self.wallet))
            .unwrap();
        let outpoint = OutPoint::new(Txid::from_byte_array([0xee; 32]), vout);
        self.engine.block_on(async {
            let address = wallet
                .core()
                .next_receive_address_for_account(0)
                .await
                .unwrap();
            let mut utxo = key_wallet::Utxo::new(
                outpoint,
                dashcore::TxOut {
                    value: COIN,
                    script_pubkey: address.script_pubkey(),
                },
                address,
                1,
                false,
            );
            utxo.is_confirmed = true;
            wallet
                .state_mut()
                .await
                .core_wallet
                .accounts
                .standard_bip44_accounts
                .get_mut(&key_wallet::ChildIndex::ZERO)
                .unwrap()
                .utxos
                .insert(outpoint, utxo);
        });
        (wallet, outpoint)
    }

    fn pw_lib(&self, wallet: &Arc<platform_wallet::PlatformWallet>) -> flow::PwLib {
        flow::PwLib {
            session: Arc::clone(&self.session),
            wallet_id: self.wallet,
            wallet: Arc::clone(wallet),
            sdk: self.session.manager().unwrap().sdk_arc(),
        }
    }

    fn insert(&self, row: NewRegistration) -> i64 {
        if let super::registration_rows::Decoded::Known(Funding::Shielded { fallback, .. }) =
            Funding::decode(&row.funding)
        {
            self.gave(&fallback);
        }
        self.insert_restored(row)
    }

    /// This install gave `fallback`, as `fallback_address` records it.
    fn gave(&self, fallback: &str) {
        let scope = dw_appdb::local_scope(&self.wallet.to_string());
        let key = dw_appdb::dp_registration_fallback(fallback);
        self.appdb().set_setting(&scope, &key, Some("1")).unwrap();
    }

    /// `row` as a backup brings it back: with none of this install's records.
    fn insert_restored(&self, row: NewRegistration) -> i64 {
        self.appdb()
            .insert_registration(&self.wallet.to_string(), &row, 1)
            .unwrap()
    }

    fn row(&self, draft: i64) -> RegistrationRow {
        self.appdb()
            .registration_row(&self.wallet.to_string(), draft)
            .unwrap()
            .unwrap()
    }

    fn rows(&self) -> Vec<RegistrationRow> {
        self.appdb()
            .registration_rows(&self.wallet.to_string())
            .unwrap()
    }

    /// One run inline, under its own claim; `waits`: a task's run (see
    /// `Driver::waits`).
    fn drive(&self, lib: &Fake, draft: i64, lease: Option<Lease>, waits: bool) {
        self.engine
            .block_on(async {
                let claim = self
                    .session
                    .platform
                    .registrations
                    .claim(&self.session, (self.wallet, draft))
                    .await?
                    .expect("the flow is free");
                Driver::new(&self.session, lib, &claim, lease, waits)
                    .run()
                    .await
            })
            .unwrap();
    }

    fn claim(&self, draft: i64) -> flow::Claim {
        self.engine
            .block_on(
                self.session
                    .platform
                    .registrations
                    .claim(&self.session, (self.wallet, draft)),
            )
            .unwrap()
            .expect("the flow is free")
    }

    /// `claim`'s run inline, which must end.
    fn run_claim(&self, lib: &Fake, claim: &flow::Claim) {
        let lease = self.lease();
        let run = self.engine.block_on(async {
            let driver = Driver::new(&self.session, lib, claim, Some(lease), false);
            tokio::time::timeout(Duration::from_secs(30), driver.run()).await
        });
        assert!(matches!(run, Ok(Ok(()))), "the run did not end: {run:?}");
    }

    fn spawn(&self, lib: &Arc<Fake>, draft: i64, lease: Option<Lease>) {
        self.engine
            .block_on(flow::start_run(
                &self.session,
                self.wallet,
                Arc::clone(lib),
                draft,
                lease,
            ))
            .unwrap();
    }

    fn discard(&self, lib: &Arc<Fake>, draft: i64) -> Result<(), RegistrationError> {
        self.engine.block_on(registration::discard(
            &self.session,
            self.wallet,
            Arc::clone(lib),
            &draft.to_string(),
        ))
    }

    fn running(&self, draft: i64) -> bool {
        self.session
            .platform
            .registrations
            .get((self.wallet, draft))
            .running()
    }

    fn settle(&self, draft: i64) {
        eventually("the flow stops", || !self.running(draft));
    }

    /// A process restart as the rows see it: the flow's task and every
    /// in-memory state of it are gone; app.sqlite stays.
    fn kill(&self, draft: i64) {
        let registrations = &self.session.platform.registrations;
        let task = registrations.get((self.wallet, draft)).task;
        registrations.forget((self.wallet, draft));
        eventually("the killed flow is gone", || !self.running(draft));
        // A restart ends its library calls too: their permits end as they
        // would with the process (the aborted task drops them).
        eventually("the killed flow's calls ended", || {
            task.as_ref().is_none_or(|t| t.is_finished())
        });
    }

    fn statuses(&self, lib: &Fake) -> Vec<registration::RegistrationStatus> {
        self.engine
            .block_on(registration::statuses(&self.session, self.wallet, lib))
            .unwrap()
    }

    fn status(&self, lib: &Fake, draft: i64) -> registration::RegistrationStatus {
        self.statuses(lib)
            .into_iter()
            .find(|s| s.draft == draft.to_string())
            .unwrap()
    }
}

fn eventually(what: &str, ok: impl FnMut() -> bool) {
    eventually_or(|| what.to_string(), ok);
}

/// [`eventually`] whose failure says `what` as it is then.
fn eventually_or(what: impl Fn() -> String, mut ok: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !ok() {
        assert!(Instant::now() < deadline, "timed out: {}", what());
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// [`eventually`] for async code: waits up to 30 s, leaving the check to the
/// caller.
async fn until(mut ok: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !ok() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn core_row(label: &str) -> NewRegistration {
    NewRegistration {
        identity_index: None,
        identity: None,
        label: label.into(),
        temp_label: None,
        funding: Funding::CoreBalance {
            lock_duffs: flow::LOCK_DUFFS,
        }
        .encode(),
        initial_profile: Some(
            ProfileRecord::without_avatar(&InitialProfile {
                display_name: Some("Alice".into()),
                public_message: None,
                avatar_candidate: None,
            })
            .encode(),
        ),
        phase: Phase::Draft.as_str().into(),
    }
}

fn request(label: &str) -> RegistrationRequest {
    RegistrationRequest {
        identity_only: false,
        label: label.into(),
        temporary_label: None,
        funding: RegistrationFunding::CoreBalance,
        initial_profile: None,
    }
}

fn phase(row: &RegistrationRow) -> Phase {
    Phase::parse(&row.phase).unwrap()
}

/// A library call of the flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Call {
    Fund,
    WaitProof,
    RegisterIdentity,
    RegisterName,
    FallbackAddress,
    CreateProfile,
    /// DP5-02: the invitation's claim and the request to the inviter.
    Claim,
    Request,
}

/// Where a scripted call hangs, as a kill -9 would leave it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum When {
    /// Before the library acted.
    Before,
    /// `Fund` only: the lock is tracked (the tap wrote the row), not yet
    /// broadcast.
    Tracked,
    /// The library acted; the row was not written.
    After,
}

/// How the scripted funding call ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FundScript {
    Short,
    /// Locked by InstantSend in time.
    Ok,
    /// Broadcast; no InstantSend lock in the window.
    IsTimeout,
    /// Failed after tracking (the broadcaster's outcome unknown).
    FailTracked,
    /// Tracked, then definitively rejected and untracked.
    Rejected,
    /// Failed before anything was tracked (coin selection).
    FailUntracked,
    /// An input signed, then the vault locked: no lock was built.
    LockedMidway,
    /// Tracked, then untracked as swept, with an unknown outcome.
    Swept,
    /// Failed with an unknown outcome and no tracked row (the wallet
    /// closing under the call).
    LostUntracked,
    /// Signed, then platform-wallet's `WalletRemovedBeforeSend` before
    /// the tracking write, mapped by the engine's `fund_error`.
    RemovedBeforeSend,
    /// Signed, then platform-wallet's `AssetLockTooManyInputs`, likewise.
    OverInputCap,
}

/// How a scripted Platform funding pass ends.
type PlatformFundEnd = Result<super::platform_moves::RegisterOutcome, super::errors::CreditsError>;

/// The plan a scripted pass writes: one input at nonce 1 claiming the
/// row's funding, and the identity [`platform_identity`].
fn platform_plan_of(funding: u64) -> super::registration_rows::PlatformPlan {
    super::registration_rows::PlatformPlan {
        inputs: vec![(
            super::platform_moves::bech32m(
                &dpp::address_funds::PlatformAddress::P2pkh([0x50; 20]),
                dpp::dashcore::Network::Testnet,
            ),
            1,
            funding,
        )],
        identity: platform_identity(),
    }
}

/// The identity a scripted Platform plan creates.
fn platform_identity() -> String {
    flow::b58(&dpp::prelude::Identifier::from([0x51u8; 32]))
}

/// An identity index that no search reaches.
const FAR: u32 = 25;

#[derive(Default)]
struct World {
    /// The seed's identities on Platform that the wallet does not know; a
    /// search reaches those below its gap.
    elsewhere: Vec<(u32, String)>,
    /// What asking Platform for an identity, and the search, fail with.
    unreachable: Option<PlatformError>,
    unsearchable: Option<PlatformError>,
    /// What the search fails with once it has stored what it reached.
    search_ends: Option<PlatformError>,
    searches: u32,
    /// What a Shielded-funded registration reads.
    shielded: super::registration::ShieldedFacts,
    /// The proved balances of the Platform addresses (stored nonce: the
    /// address's first byte), and a move that holds them.
    platform: BTreeMap<dpp::address_funds::PlatformAddress, u64>,
    platform_held: Option<String>,
    /// How each funding pass of a Platform-funded row ends: whether it
    /// writes a plan first (one with none), then its outcome; an empty
    /// script is `Unknown`.
    platform_fund: std::collections::VecDeque<(bool, PlatformFundEnd)>,
    /// Each pass's ask, and the plan it found the row with.
    platform_asks: Vec<super::platform_moves::RegisterAsk>,
    /// How each funding pass of a Shielded-funded row ends, and with which
    /// identity it names the row first, if any; an empty script is
    /// `Unknown`.
    shielded_fund: std::collections::VecDeque<(
        Option<String>,
        Result<super::registration_shielded::ShieldedOutcome, PlatformError>,
    )>,
    /// Each Shielded pass's ask.
    shielded_asks: Vec<super::registration_shielded::ShieldedAsk>,
    /// The fallbacks the starts took.
    fallbacks_taken: usize,
    /// A naming pass also records the identity it named at the row's
    /// index, as the library does on an `Ok` whatever Platform proved.
    shielded_records_named: bool,
    shielded_identity_key_index: Option<u32>,
    /// The session's network reads as mainnet.
    mainnet: bool,
    /// Settings turned the registration from the Shielded balance off.
    shielded_registration_off: bool,
    /// What Platform says of a contested name; `None`: free, with no vote.
    lookup: Option<Result<Lookup, PlatformError>>,
    /// How often a registration asked, apart from its name step.
    lookups: u32,
    /// Name lookups fail as DAPI unreachable would.
    names_offline: bool,
    /// Each write charges the run's lease what it costs, as the library's
    /// calls do: a Platform- or Shielded-funded create its debit or
    /// denomination, a name `NAME_CREDITS`, a profile `PROFILE_CREDITS`.
    charges: bool,
    locks: Vec<LockInfo>,
    identities: Vec<(u32, String)>,
    names: Vec<(String, String)>,
    identity_balance: u64,
    /// Platform's profile documents, one per identity.
    profiles: BTreeMap<String, ProfileRecord>,
    /// `register_name` fails with this (MJ-1).
    name_error: Option<NameError>,
    temporary_name_error: Option<NameError>,
    /// A replay's refusal (0.1.x-bal §1), `funding_permit`'s as
    /// `PwLib::fence`'s.
    replay: Option<PlatformError>,
    /// Publishing a profile fails with this (MJ-1).
    profile_error: Option<PlatformError>,
    /// With `profile_error`: the put landed all the same (an earlier put
    /// in flight, or an outcome the error hid).
    profile_lands: bool,
    /// The tap does not record the funding's lock: the library's store, or
    /// the tap's own write, failed (MN-1).
    skip_tap: bool,
    /// P2b keeps no record of the lock the funding call signed: its write
    /// failed and the process restarted, or the journal was not ready
    /// (E0-04 §2a.6).
    skip_signed: bool,
    /// The input the funding's lock spends: a real coin of the wallet, for
    /// Repair's self-spend to take (else a made-up one).
    lock_input: Option<OutPoint>,
    profile_updates: u32,
    spendable: Spendable,
    /// The coins a lock needs, when those are too many.
    too_many: Option<usize>,
    /// The quoted fee, when not that of `spendable.inputs`.
    fee: Option<u64>,
    funds: u32,
    identity_creates: u32,
    fund_script: Option<FundScript>,
    hang: Option<(Call, When)>,
    contested: BTreeSet<String>,
    /// The network's protocol version `platform_version` answers; `None`:
    /// 13, mainnet's and testnet's floor at the pin.
    protocol_version: Option<u32>,
    /// The proof `wait_proof` delivers (`None`: it times out).
    proof_arrives: bool,
    /// Every `wait_proof` bound asked for.
    waits: Vec<Duration>,
    /// SPV is behind the network (DEC-197).
    unsynced: bool,
    /// What each `register_identity` call meets, in order; none left, it
    /// creates the identity at once.
    identity_script: VecDeque<IdentityAttempt>,
    /// What `invitation` reports (DP5-02); `None`: [`invitation::valid`].
    invitation: Option<super::invitations::InvitationStatus>,
    /// How each `claim_invitation` call ends, in order; none left, it
    /// creates the identity.
    claim_script: VecDeque<invitation::ClaimScript>,
    claims: u32,
    /// Whether each claim's lease held a funding signer.
    claim_funders: Vec<bool>,
    /// What the claim hold says.
    claim_wait: Option<RegistrationWait>,
    /// Contact requests on Platform: (from, to).
    requests: Vec<(String, String)>,
    request_error: Option<super::errors::ContactError>,
}

/// One `register_identity` call as step 2's retries play out inside it
/// (E0-04 §2a.3, F10, F16): Platform refuses a ChainLock proof whose height
/// it has not reached, and the library signs the transition again.
#[derive(Debug, Clone, Copy)]
enum IdentityAttempt {
    /// The first attempt's signature was released and submitted; the
    /// re-sign met a locked signer. `executes`: the first attempt lands on
    /// Platform all the same.
    ReleasedThenLocked { executes: bool },
    /// The identity keys signed and were released; the proof's signer met
    /// the vault locked under the call.
    ReleasedThenVaultLocked,
    /// Every re-sign was released and refused on the height until the
    /// library gave up: nothing landed.
    ReleasedThenUnavailable,
    /// The height caught up at the second attempt: created.
    RetriedThenCreated,
    /// The transition was released and submitted, and the library's wait
    /// ended unconfirmed (`StateTransitionResultUnconfirmed`); `retried`:
    /// under the SDK's retry envelope. Nothing landed.
    ReleasedThenUnconfirmed { retried: bool },
}

/// The SDK's unconfirmed outcome, as a wait that gave up returns it,
/// under its retry envelope when `retried`.
fn unconfirmed(retried: bool) -> dash_sdk::Error {
    let e = dash_sdk::Error::StateTransitionResultUnconfirmed(Box::new(
        dash_sdk::Error::TimeoutReached(Duration::from_secs(1), "wait".into()),
    ));
    if retried {
        dash_sdk::Error::NoAvailableAddressesToRetry(Box::new(e))
    } else {
        e
    }
}

/// The tap's report of the lock `outpoint`, as the journal builds it: its
/// index known (`Built`), or lost (index 0, past `Built`).
fn tapped(outpoint: OutPoint, index: Option<u32>) -> LockInfo {
    LockInfo {
        outpoint,
        registration: true,
        identity_index: index.unwrap_or(0),
        account: 0,
        amount: flow::LOCK_DUFFS,
        status: match index {
            Some(_) => LockStatus::Built,
            None => LockStatus::Broadcast,
        },
    }
}

/// platform-wallet as the flow sees it, scripted.
struct Fake {
    appdb: Arc<AppDb>,
    wallet: WalletId,
    flows: Arc<flow::Flows>,
    /// For the tap's `on_funded`, as the session wires it.
    session: std::sync::Weak<NetworkSession>,
    ready: AtomicBool,
    no_peers: AtomicBool,
    /// The hold is the session's real bring-up outcome's, SPV counted as
    /// synced ([`flow::startup_hold`]).
    startup_hold: AtomicBool,
    hung: AtomicBool,
    /// `funding_permit` waits while set, before P2b marks the step: the
    /// window between `enter_funding` and the marker (OD-05). Sets `hung`.
    permit_hold: AtomicBool,
    /// `spendable` waits while set: the window between the funding step's
    /// ledger read (the row `Unfunded` at a free index) and `enter_funding`.
    /// Sets `hung`.
    spendable_hold: AtomicBool,
    /// `search_identities` waits while set. Sets `hung`.
    search_hold: AtomicBool,
    w: Mutex<World>,
}

impl Fake {
    /// With `World::charges`, charges `credits` to `lease`'s credits
    /// budget as a write call's permit does.
    fn charge(&self, lease: &Lease, credits: u64) -> Result<(), PlatformError> {
        if !self.w().charges {
            return Ok(());
        }
        let quote = super::lease::CallQuote {
            purpose: super::flows::BudgetPurpose::Credits,
            amount: credits,
        };
        lease
            .call_permit("charged write", Some(quote))?
            .finish(true);
        Ok(())
    }

    fn new(
        appdb: Arc<AppDb>,
        wallet: WalletId,
        flows: Arc<flow::Flows>,
        session: std::sync::Weak<NetworkSession>,
    ) -> Self {
        Self {
            appdb,
            wallet,
            flows,
            session,
            ready: AtomicBool::new(true),
            startup_hold: AtomicBool::new(false),
            no_peers: AtomicBool::new(false),
            hung: AtomicBool::new(false),
            permit_hold: AtomicBool::new(false),
            spendable_hold: AtomicBool::new(false),
            search_hold: AtomicBool::new(false),
            w: Mutex::new(World {
                spendable: Spendable {
                    duffs: COIN,
                    inputs: 2,
                    protected: 0,
                    held_duffs: 0,
                    held_reason: None,
                },
                proof_arrives: true,
                contested: [CONTESTED.to_string()].into(),
                ..Default::default()
            }),
        }
    }

    fn w(&self) -> std::sync::MutexGuard<'_, World> {
        self.w.lock().unwrap()
    }

    /// `PwLib::record_claimed`: our identity the engine's lookup found at a
    /// consumed lock, in the wallet at `index` unless another one is there.
    fn record_claimed(
        &self,
        index: u32,
        found: Result<String, flow::ClaimError>,
    ) -> Result<String, flow::ClaimError> {
        if let Ok(id) = &found {
            let mut w = self.w();
            if !w.identities.iter().any(|(i, _)| *i == index) {
                w.identities.push((index, id.clone()));
            }
        }
        found
    }

    /// The library's check of a lock before it registers from it
    /// (`asset_lock/orchestration.rs` `refuse_a_lock_another_registration_holds`):
    /// tracked, not consumed, a registration's, and at `index`.
    /// `the_double_refuses_what_the_library_refuses` holds it to that.
    fn library_takes(&self, outpoint: OutPoint, index: u32) -> Result<(), PlatformError> {
        use platform_wallet::{AssetLockFundingType as Type, PlatformWalletError as E};
        let w = self.w();
        let Some(lock) = w.locks.iter().find(|l| l.outpoint == outpoint) else {
            return Err(E::AssetLockNotTracked(outpoint).into());
        };
        if lock.status == LockStatus::Consumed {
            return Err(E::AssetLockAlreadyConsumed(outpoint).into());
        }
        if lock.registration && lock.identity_index == index {
            return Ok(());
        }
        if lock.registration {
            return Err(E::AssetLockRegistrationSlotMismatch {
                out_point: outpoint,
                recorded_identity_index: lock.identity_index,
                requested_identity_index: index,
            }
            .into());
        }
        Err(E::AssetLockFundingMismatch {
            out_point: outpoint,
            expected_funding_type: Type::IdentityRegistration,
            expected_identity_index: index,
            actual_funding_type: Type::IdentityTopUp,
            actual_identity_index: lock.identity_index,
        }
        .into())
    }

    /// Platform's IdentityCreate from the lock at `outpoint`: the identity
    /// at `index`, the lock consumed. Never twice for one lock.
    fn create_identity(&self, outpoint: OutPoint, index: u32) -> String {
        let id = flow::b58(&flow::identity_for(outpoint));
        {
            let mut w = self.w();
            assert!(
                !w.identities.iter().any(|(_, i)| *i == id),
                "the lock is consumed twice"
            );
            w.identities.push((index, id.clone()));
            w.identity_creates += 1;
        }
        self.set_status(outpoint, LockStatus::Consumed);
        id
    }

    /// Fundings and identity creations so far.
    fn counts(&self) -> (u32, u32) {
        let w = self.w();
        (w.funds, w.identity_creates)
    }

    fn hang_at(&self, call: Call, when: When) {
        self.w().hang = Some((call, when));
    }

    async fn maybe_hang(&self, call: Call, when: When) {
        if self.w().hang == Some((call, when)) {
            self.hung.store(true, Ordering::SeqCst);
            std::future::pending::<()>().await;
        }
    }

    fn lock_at(&self, index: u32, status: LockStatus) -> OutPoint {
        let mut w = self.w();
        let outpoint = OutPoint::new(Txid::from_byte_array([index as u8 + 1; 32]), 0);
        w.locks.push(LockInfo {
            outpoint,
            registration: true,
            identity_index: index,
            account: 0,
            amount: flow::LOCK_DUFFS,
            status,
        });
        outpoint
    }

    fn set_status(&self, outpoint: OutPoint, status: LockStatus) {
        let mut w = self.w();
        if let Some(l) = w.locks.iter_mut().find(|l| l.outpoint == outpoint) {
            l.status = status;
        }
    }
}

/// What Platform keeps of a published profile.
fn published(profile: &ProfileRecord) -> ProfileRecord {
    ProfileRecord {
        display_name: profile.display_name.clone(),
        public_message: profile.public_message.clone(),
        avatar_url: profile.avatar_url.clone(),
        ..ProfileRecord::default()
    }
}

impl RegistrationLib for Fake {
    async fn tracked_locks(&self) -> Vec<LockInfo> {
        // As `PwLib` reads a lock no identity can be made from.
        let keys = super::keys_policy::registration_specs().len();
        let version = PlatformVersion::latest();
        let least = super::credit_costs::registration_floor_duffs(version, keys).unwrap();
        let mut locks = self.w().locks.clone();
        for lock in locks.iter_mut().filter(|l| l.registration) {
            if lock.amount < least || lock.outpoint.vout != 0 {
                lock.status = lock.status.unfit();
            }
        }
        locks
    }

    async fn identities(&self) -> Result<Vec<(u32, String)>, PlatformError> {
        Ok(self.w().identities.clone())
    }

    async fn spendable(&self) -> Result<Spendable, PlatformError> {
        if self.spendable_hold.load(Ordering::SeqCst) {
            self.hung.store(true, Ordering::SeqCst);
            while self.spendable_hold.load(Ordering::SeqCst) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
        Ok(self.w().spendable)
    }

    /// Of a lock that takes every coin.
    async fn fee_bound(&self, _duffs: u64) -> Result<LockFee, PlatformError> {
        let w = self.w();
        Ok(LockFee {
            duffs: (w.fee).unwrap_or_else(|| crate::fees::asset_lock_fee_bound(w.spendable.inputs)),
            too_many: w.too_many,
        })
    }

    async fn replay_refusal(&self) -> Option<PlatformError> {
        self.w().replay.clone()
    }

    fn no_peers(&self) -> bool {
        self.no_peers.load(Ordering::SeqCst)
    }

    fn funding_hold(&self) -> Option<RegistrationWait> {
        if self.startup_hold.load(Ordering::SeqCst) {
            let session = self.session.upgrade().expect("the fixture's session");
            return match session.dashpay_startup(&self.wallet) {
                Ok(s) => flow::startup_hold(s.startup),
                Err(_) => Some(RegistrationWait::Sync),
            };
        }
        (!self.ready.load(Ordering::SeqCst)).then_some(RegistrationWait::Sync)
    }

    async fn funding_permit(
        &self,
        lease: &Lease,
        step: String,
        key: FundingKey,
        lock_duffs: u64,
    ) -> Result<CallPermit, FundError> {
        if let Some(e) = self.w().replay.clone() {
            return Err(FundError::Refused(e));
        }
        if self.permit_hold.load(Ordering::SeqCst) {
            self.hung.store(true, Ordering::SeqCst);
            while self.permit_hold.load(Ordering::SeqCst) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
        let session = self.session.upgrade().expect("the fixture's session");
        let fence = session
            .coin_fence(self.wallet)
            .await
            .map_err(|e| FundError::Refused(e.into()))?;
        session
            .funding_call_permit(lease, step.clone(), lock_duffs, step, key, fence)
            .await
            .map_err(FundError::Refused)
    }

    async fn fund(&self, _: u64, index: u32, permit: &CallPermit) -> Result<OutPoint, FundError> {
        permit
            .funding_signer()
            .map_err(|e| FundError::Refused(e.into()))?;
        self.maybe_hang(Call::Fund, When::Before).await;
        let script = self.w().fund_script.unwrap_or(FundScript::Ok);
        self.w().funds += 1;
        match script {
            FundScript::Short => {
                self.w().spendable = Spendable {
                    inputs: 1,
                    held_duffs: 100_000_000,
                    held_reason: Some(super::MaxHeldReason::UserLocked),
                    ..Default::default()
                };
                return Err(FundError::Insufficient {
                    needed: permit.funding_charge(),
                    available: 0,
                });
            }
            FundScript::FailUntracked => {
                return Err(FundError::NotSent(PlatformError::Internal {
                    detail: "no coins".into(),
                }));
            }
            FundScript::LockedMidway => {
                permit.note_signed([0xfe; 32]);
                permit.signatures().note_refused();
                return Err(FundError::NotSent(PlatformError::SignerUnavailable));
            }
            FundScript::LostUntracked => {
                // Signed, then lost with the wallet closing under the call.
                permit.note_signed([0xfe; 32]);
                return Err(FundError::Failed(PlatformError::Unavailable));
            }
            FundScript::RemovedBeforeSend => {
                permit.note_signed([0xfe; 32]);
                return Err(super::registration_flow::fund_error(
                    platform_wallet::PlatformWalletError::WalletRemovedBeforeSend("w".into()),
                ));
            }
            FundScript::OverInputCap => {
                permit.note_signed([0xfe; 32]);
                return Err(super::registration_flow::fund_error(
                    platform_wallet::PlatformWalletError::AssetLockTooManyInputs {
                        resumed: false,
                        count: 101,
                        max: 100,
                    },
                ));
            }
            _ => {}
        }
        // Signed by the permit's funding signer, then tracked as Built and
        // stored: P2b's provenance check records it as the step's own before
        // the persister takes it, then the tap reports it.
        let outpoint = self.lock_at(index, LockStatus::Built);
        let sighash = outpoint.txid.to_byte_array();
        permit.note_signed(sighash);
        if !self.w().skip_signed {
            let session = self.session.upgrade().expect("the fixture's session");
            session.leases.record_signed_locks(
                self.wallet,
                &[StoredLock {
                    txid: outpoint.txid,
                    inputs: vec![
                        self.w()
                            .lock_input
                            .unwrap_or(OutPoint::new(Txid::from_byte_array([0x77; 32]), index)),
                    ],
                    sighashes: Some(vec![sighash]),
                    built: true,
                }],
            );
        }
        if !self.w().skip_tap {
            let session = self.session.upgrade().expect("the fixture's session");
            let funded = flow::lock_tracked(
                &self.flows,
                &self.appdb,
                &session.leases,
                self.wallet,
                tapped(outpoint, Some(index)),
            )
            .unwrap();
            // The tap's `on_funded`, as the session wires it.
            if let Some(draft) = funded {
                flow::backup_once(&session, self.wallet, draft);
            }
        }
        self.maybe_hang(Call::Fund, When::Tracked).await;
        let result = match script {
            FundScript::Ok => {
                self.set_status(outpoint, LockStatus::InstantSendLocked);
                Ok(outpoint)
            }
            FundScript::IsTimeout => {
                self.set_status(outpoint, LockStatus::Broadcast);
                Err(FundError::IsTimeout)
            }
            FundScript::FailTracked => {
                self.set_status(outpoint, LockStatus::Broadcast);
                Err(FundError::Failed(PlatformError::Unavailable))
            }
            FundScript::Rejected => {
                self.w().locks.retain(|l| l.outpoint != outpoint);
                Err(super::registration_flow::fund_error(
                    platform_wallet::PlatformWalletError::TransactionBroadcast("no peers".into()),
                ))
            }
            FundScript::Swept => {
                self.w().locks.retain(|l| l.outpoint != outpoint);
                Err(FundError::Failed(PlatformError::Unavailable))
            }
            FundScript::FailUntracked
            | FundScript::LockedMidway
            | FundScript::LostUntracked
            | FundScript::RemovedBeforeSend
            | FundScript::Short
            | FundScript::OverInputCap => unreachable!(),
        };
        self.maybe_hang(Call::Fund, When::After).await;
        result
    }

    async fn spv_synced(&self) -> bool {
        !self.w().unsynced
    }

    async fn tracked_row(&self, outpoint: OutPoint) -> Option<TrackedRow> {
        let lock = self
            .w()
            .locks
            .iter()
            .find(|l| l.outpoint == outpoint)?
            .clone();
        let key = FundingKey {
            funding_type: if lock.registration {
                platform_wallet::AssetLockFundingType::IdentityRegistration
            } else {
                platform_wallet::AssetLockFundingType::IdentityTopUp
            },
            identity_index: lock.identity_index,
            account: lock.account,
        };
        let status = match lock.status {
            LockStatus::Built => TrackedStatus::Built,
            LockStatus::Broadcast => TrackedStatus::Broadcast,
            LockStatus::InstantSendLocked => TrackedStatus::InstantSendLocked,
            LockStatus::ChainLocked => TrackedStatus::ChainLocked,
            LockStatus::Consumed => TrackedStatus::Consumed,
            LockStatus::RecoveredFromChain => TrackedStatus::RecoveredFromChain,
            LockStatus::Unfit { .. } => unreachable!("read, never tracked"),
        };
        // As `fund` signs it: one input, its sighash the txid's bytes.
        Some(TrackedRow {
            txid: outpoint.txid,
            key,
            status,
            inputs: vec![self.w().lock_input.unwrap_or(OutPoint::new(
                Txid::from_byte_array([0x77; 32]),
                lock.identity_index,
            ))],
            trusted: index_trusted(&key, status),
            sighashes: status
                .pending()
                .then(|| vec![outpoint.txid.to_byte_array()]),
        })
    }

    async fn wait_proof(&self, outpoint: OutPoint, timeout: Duration) -> Result<(), FundError> {
        self.w().waits.push(timeout);
        self.maybe_hang(Call::WaitProof, When::Before).await;
        if !self.w().proof_arrives {
            // The bound elapsing, compressed.
            tokio::time::sleep(Duration::from_millis(5)).await;
            return Err(FundError::IsTimeout);
        }
        self.set_status(outpoint, LockStatus::ChainLocked);
        self.maybe_hang(Call::WaitProof, When::After).await;
        Ok(())
    }

    async fn find_identity(&self, outpoint: OutPoint) -> Result<Option<String>, PlatformError> {
        let id = flow::b58(&flow::identity_for(outpoint));
        let w = self.w();
        if let Some(e) = w.unreachable.clone() {
            return Err(e);
        }
        let on_platform = w.identities.iter().chain(&w.elsewhere);
        Ok(on_platform.map(|(_, i)| i).any(|i| *i == id).then_some(id))
    }

    async fn search_identities(&self, gap: u32) -> Result<(), PlatformError> {
        while self.search_hold.load(Ordering::SeqCst) {
            self.hung.store(true, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let mut w = self.w();
        w.searches += 1;
        if let Some(e) = w.unsearchable.clone() {
            return Err(e);
        }
        let found = std::mem::take(&mut w.elsewhere);
        let (near, far) = found.into_iter().partition(|(index, _)| *index < gap);
        w.identities.extend::<Vec<_>>(near);
        w.elsewhere = far;
        w.search_ends.clone().map_or(Ok(()), Err)
    }

    async fn take_index(&self, outpoint: OutPoint, index: u32) -> Result<(), PlatformError> {
        let mut w = self.w();
        let lock = (w.locks.iter_mut()).find(|l| l.outpoint == outpoint && l.registration);
        if let Some(lock) = lock.filter(|l| l.status.has_proof()) {
            lock.identity_index = index;
        }
        Ok(())
    }

    async fn register_identity(
        &self,
        outpoint: OutPoint,
        index: u32,
        permit: &CallPermit,
    ) -> Result<String, PlatformError> {
        self.library_takes(outpoint, index)?;
        // The proof is signed with the lock's one-time key: the funding
        // signer, as `PwLib` asks.
        permit.identity_signer(&[index])?;
        permit.lease().uncounted_funding_signer()?;
        self.maybe_hang(Call::RegisterIdentity, When::Before).await;
        let attempt = self.w().identity_script.pop_front();
        match attempt {
            Some(IdentityAttempt::ReleasedThenLocked { executes }) => {
                permit.note_released();
                if executes {
                    self.create_identity(outpoint, index);
                }
                permit.signatures().note_locked();
                // As the library reports a signer's refusal: its own
                // error, not the lease's.
                return Err(PlatformError::Internal {
                    detail: "the identity signer refused: locked".into(),
                });
            }
            Some(IdentityAttempt::ReleasedThenVaultLocked) => {
                permit.note_released();
                // The proof's signer, which no permit counts, meets the
                // lock: only the vault's state shows it.
                (self.session.upgrade().unwrap()).lock_vault_sync().unwrap();
                return Err(PlatformError::Internal {
                    detail: "the proof signer refused: locked".into(),
                });
            }
            Some(IdentityAttempt::ReleasedThenUnavailable) => {
                permit.note_released();
                permit.note_released();
                return Err(PlatformError::Unavailable);
            }
            Some(IdentityAttempt::RetriedThenCreated) => {
                permit.note_released();
                permit.note_released();
            }
            Some(IdentityAttempt::ReleasedThenUnconfirmed { retried }) => {
                permit.note_released();
                return Err(PlatformError::from(unconfirmed(retried)));
            }
            None => permit.note_released(),
        }
        let id = self.create_identity(outpoint, index);
        self.maybe_hang(Call::RegisterIdentity, When::After).await;
        Ok(id)
    }

    async fn register_name(
        &self,
        identity: &str,
        label: &str,
        lease: &Lease,
    ) -> Result<NameOutcome, NameError> {
        lease
            .available(super::flows::BudgetPurpose::Credits)
            .map_err(PlatformError::from)?;
        self.charge(lease, NAME_CREDITS)
            .map_err(NameError::Platform)?;
        self.maybe_hang(Call::RegisterName, When::Before).await;
        let failure = {
            let w = self.w();
            w.name_error.clone().or_else(|| {
                (label == PLAIN)
                    .then(|| w.temporary_name_error.clone())
                    .flatten()
            })
        };
        if let Some(e) = failure {
            return Err(e);
        }
        let contested = self.w().contested.contains(label);
        let found = self.w().lookup.clone().filter(|_| contested);
        if let Some(found) = found {
            // As the engine's own: the contest's deadline itself, no margin.
            let found = found?;
            let version = self.platform_version().await;
            let until = names::join_until(&found, &self.network(), version);
            let me = flow::parse_identity(identity).ok();
            names::registration_step(&found, me.as_ref(), until, found.read_at)?;
        }
        {
            let mut w = self.w();
            let name = (identity.to_owned(), label.to_owned());
            if !w.names.contains(&name) {
                w.names.push(name);
            }
        }
        self.maybe_hang(Call::RegisterName, When::After).await;
        Ok(if contested {
            NameOutcome::ContestStarted { ends_at: None }
        } else {
            NameOutcome::Registered
        })
    }

    async fn platform_profile(
        &self,
        identity: &str,
    ) -> Result<Option<ProfileRecord>, PlatformError> {
        Ok(self.w().profiles.get(identity).cloned())
    }

    async fn create_profile(
        &self,
        identity: &str,
        _: u32,
        profile: &ProfileRecord,
        lease: &Lease,
    ) -> Result<(), PlatformError> {
        lease.available(super::flows::BudgetPurpose::Credits)?;
        self.charge(lease, flow::PROFILE_CREDITS)?;
        self.maybe_hang(Call::CreateProfile, When::Before).await;
        {
            let mut w = self.w();
            if let Some(e) = w.profile_error.clone() {
                if w.profile_lands {
                    w.profiles.insert(identity.to_owned(), published(profile));
                }
                return Err(e);
            }
            // Platform's unique `$ownerId` index: one profile document.
            if w.profiles.contains_key(identity) {
                return Err(PlatformError::Internal {
                    detail: "duplicate unique index $ownerId".into(),
                });
            }
            w.profiles.insert(identity.to_owned(), published(profile));
        }
        self.maybe_hang(Call::CreateProfile, When::After).await;
        Ok(())
    }

    async fn update_profile(
        &self,
        identity: &str,
        _: u32,
        profile: &ProfileRecord,
        lease: &Lease,
    ) -> Result<(), PlatformError> {
        lease.available(super::flows::BudgetPurpose::Credits)?;
        let mut w = self.w();
        if let Some(e) = w.profile_error.clone() {
            return Err(e);
        }
        let Some(current) = w.profiles.get_mut(identity) else {
            return Err(PlatformError::Internal {
                detail: "no profile to update".into(),
            });
        };
        // The library's merge: the fields given replace, the others stay.
        let new = published(profile);
        for (field, value) in [
            (&mut current.display_name, new.display_name),
            (&mut current.public_message, new.public_message),
            (&mut current.avatar_url, new.avatar_url),
        ] {
            if value.is_some() {
                *field = value;
            }
        }
        w.profile_updates += 1;
        Ok(())
    }

    async fn name_lookup(&self, check: &UsernameCheck) -> Result<Lookup, PlatformError> {
        let mut w = self.w();
        w.lookups += 1;
        w.lookup.clone().unwrap_or_else(|| {
            Ok(Lookup {
                availability: NameAvailability::Available {
                    contested: check.contested,
                    vote_poll_ms: None,
                },
                contenders: Vec::new(),
                read_at: 0,
            })
        })
    }

    async fn name_credits(&self, _: &str) -> Result<u64, NameError> {
        if self.w().names_offline {
            return Err(NameError::Platform(PlatformError::Unavailable));
        }
        Ok(NAME_CREDITS)
    }

    async fn platform_version(&self) -> &'static PlatformVersion {
        let version = self.w().protocol_version.unwrap_or(PROTOCOL_VERSION_13);
        PlatformVersion::get(version).unwrap()
    }

    async fn credit_balance(&self, _: &str) -> Result<Option<u64>, PlatformError> {
        Ok(Some(self.w().identity_balance))
    }

    fn feature_enabled(&self, feature: crate::ExperimentalFeature) -> bool {
        let off = feature == crate::ExperimentalFeature::ShieldedRegistration
            && self.w().shielded_registration_off;
        !off && feature.default_for(&self.network())
    }

    fn network(&self) -> DashNetwork {
        if self.w().mainnet {
            DashNetwork::Mainnet
        } else {
            DashNetwork::Regtest
        }
    }

    fn claim_hold(&self) -> Option<RegistrationWait> {
        if self.startup_hold.load(Ordering::SeqCst) {
            let session = self.session.upgrade().expect("the fixture's session");
            return match session.dashpay_startup(&self.wallet) {
                Ok(s) => flow::startup_hold(s.startup),
                Err(_) => Some(RegistrationWait::Sync),
            };
        }
        self.w().claim_wait
    }

    async fn invitation(
        &self,
        _: &str,
    ) -> Result<
        (super::invitations::InvitationStatus, Option<String>),
        super::errors::InvitationError,
    > {
        use super::invitations::InvitationStatus;
        let status = (self.w().invitation.clone()).unwrap_or_else(invitation::valid);
        let identity = matches!(status, InvitationStatus::Valid { .. })
            .then(|| flow::b58(&flow::identity_for(invitation::outpoint())));
        Ok((status, identity))
    }

    async fn claim_invitation(
        &self,
        link: &str,
        index: u32,
        permit: &CallPermit,
    ) -> Result<String, flow::ClaimError> {
        use flow::ClaimError;
        use invitation::ClaimScript;
        assert_eq!(link, invitation::LINK, "the stash's link");
        permit
            .identity_signer(&[index])
            .map_err(|e| ClaimError::Failed(e.into()))?;
        let funder = permit.lease().uncounted_funding_signer().is_ok();
        self.w().claim_funders.push(funder);
        self.maybe_hang(Call::Claim, When::Before).await;
        self.w().claims += 1;
        let id = flow::b58(&flow::identity_for(invitation::outpoint()));
        // The library adopts an identity it made with these keys.
        if self
            .w()
            .identities
            .iter()
            .any(|(i, own)| *i == index && *own == id)
        {
            return Ok(id);
        }
        let script = self.w().claim_script.pop_front();
        match script {
            // Platform's refusal answers a broadcast: the signatures went.
            Some(ClaimScript::Claimed) => {
                permit.note_released();
                return Err(ClaimError::Claimed);
            }
            Some(ClaimScript::Invalid) => return Err(ClaimError::Invalid),
            Some(ClaimScript::NotChainLocked) => return Err(ClaimError::NotChainLocked),
            Some(ClaimScript::Unavailable) => {
                return Err(ClaimError::Failed(PlatformError::Unavailable));
            }
            Some(ClaimScript::LandsThenUnavailable) => {
                permit.note_released();
                self.create_identity(invitation::outpoint(), index);
                return Err(ClaimError::Failed(PlatformError::Unavailable));
            }
            Some(ClaimScript::OtherId) => {
                permit.note_released();
                return Ok(invitation::OTHER.into());
            }
            Some(ClaimScript::ReleasedThenUnavailable) => {
                permit.note_released();
                return Err(ClaimError::Failed(PlatformError::Unavailable));
            }
            Some(ClaimScript::DuplicateKeys) => {
                permit.note_released();
                return Err(ClaimError::DuplicateKeys);
            }
            Some(ClaimScript::ReleasedThenUnconfirmed { retried }) => {
                permit.note_released();
                return Err(ClaimError::Failed(PlatformError::from(unconfirmed(
                    retried,
                ))));
            }
            Some(ClaimScript::OtherAppearsThenUnavailable) => {
                self.w().identities.push((index, invitation::OTHER.into()));
                return Err(ClaimError::Failed(PlatformError::Unavailable));
            }
            Some(ClaimScript::ConsumedOurs) => {
                // Platform holds our identity; the library's own lookup
                // failed, so it refused the claim as consumed and recorded
                // nothing. The engine's lookup reads the verdict.
                permit.note_released();
                self.w().identity_creates += 1;
                let keys = invitation::our_keys();
                let landed = invitation::landed(&keys);
                let found =
                    flow::consumed_lookup(|| async { Ok(landed.clone()) }, &keys, false).await;
                return self.record_claimed(index, found);
            }
            Some(ClaimScript::Refused(refusal)) => {
                use dpp::identity::accessors::IdentityGettersV0 as _;
                if refusal.broadcast() {
                    permit.note_released();
                }
                let (error, at_lock) = refusal.error();
                let keys = invitation::our_keys();
                if at_lock.as_ref().is_some_and(|i| i.public_keys() == &keys) {
                    self.w().identity_creates += 1;
                }
                return match flow::claim_refusal(error, &invitation::outpoint()) {
                    flow::ClaimRefusal::Consumed { seen } => {
                        let found =
                            flow::consumed_lookup(|| async { Ok(at_lock.clone()) }, &keys, seen)
                                .await;
                        self.record_claimed(index, found)
                    }
                    flow::ClaimRefusal::Error(e) => Err(e),
                };
            }
            None => {}
        }
        permit.note_released();
        let id = self.create_identity(invitation::outpoint(), index);
        self.maybe_hang(Call::Claim, When::After).await;
        Ok(id)
    }

    async fn shielded_facts(&self) -> Result<super::registration::ShieldedFacts, PlatformError> {
        Ok(self.w().shielded.clone())
    }

    async fn platform_plan(
        &self,
        funding: u64,
    ) -> Result<super::registration_platform::RegisterPlan, super::errors::CreditsError> {
        use dpp::address_funds::PlatformAddress;
        let version = self.platform_version().await;
        let (balances, held) = {
            let w = self.w();
            (w.platform.clone(), w.platform_held.clone())
        };
        if let Some(id) = held {
            return Err(super::errors::CreditsError::MovePending { id });
        }
        let nonces = (balances.keys())
            .map(|a| match a {
                PlatformAddress::P2pkh(h) | PlatformAddress::P2sh(h) => (*a, h[0] as u32),
                PlatformAddress::P2pqkh(_) | PlatformAddress::P2pqsh(_) => {
                    unreachable!("the wallet has no post-quantum address")
                }
            })
            .collect();
        let keys = super::keys_policy::registration_specs().len();
        Ok(super::registration_platform::register_plan(
            (&balances, &nonces),
            funding,
            keys,
            version,
        )?)
    }

    fn platform_fund<'a>(
        &'a self,
        ask: super::platform_moves::RegisterAsk,
        lease: Option<&'a Lease>,
        write_plan: super::platform_moves::PlanWriter<'a>,
    ) -> super::platform_moves::PlanFund<'a> {
        Box::pin(async move {
            let (writes, end) = {
                let mut w = self.w();
                w.platform_asks.push(ask.clone());
                w.platform_fund
                    .pop_front()
                    .unwrap_or((false, Ok(super::platform_moves::RegisterOutcome::Unknown)))
            };
            if writes && ask.plan.is_none() {
                write_plan(platform_plan_of(ask.funding_credits)).await?;
            }
            if let (Ok(super::platform_moves::RegisterOutcome::Registered(_)), Some(lease)) =
                (&end, lease)
            {
                self.charge(lease, ask.funding_credits + ask.fee_reserve_credits)?;
            }
            end
        })
    }

    async fn fallback_address(&self) -> Result<String, PlatformError> {
        self.w().fallbacks_taken += 1;
        self.maybe_hang(Call::FallbackAddress, When::After).await;
        Ok(FALLBACK.to_owned())
    }

    async fn shielded_identity_matches_index(
        &self,
        (_, identity): (i64, &str),
        expected_index: u32,
        _lease: Option<&Lease>,
    ) -> Result<bool, PlatformError> {
        let world = self.w();
        Ok(world
            .shielded_identity_key_index
            .or_else(|| {
                world
                    .identities
                    .iter()
                    .find_map(|(index, id)| (id == identity).then_some(*index))
            })
            .is_none_or(|index| index == expected_index))
    }

    async fn shielded_fund(
        &self,
        ask: super::registration_shielded::ShieldedAsk,
        lease: Option<&Lease>,
    ) -> Result<super::registration_shielded::ShieldedOutcome, PlatformError> {
        use super::registration_shielded::ShieldedOutcome;

        let (names, end) = {
            let mut w = self.w();
            w.shielded_asks.push(ask.clone());
            (w.shielded_fund.pop_front()).unwrap_or((
                None,
                Ok(super::registration_shielded::ShieldedOutcome::Unknown),
            ))
        };
        if let Some(identity) = names {
            let funding = super::registration_rows::Funding::Shielded {
                denomination: ask.denomination,
                fallback: ask.fallback.clone(),
                identity: Some(identity),
            }
            .encode();
            let expected = super::registration_rows::Funding::Shielded {
                denomination: ask.denomination,
                fallback: ask.fallback,
                identity: None,
            }
            .encode();
            let marker = dw_appdb::dp_registration_named(&identity_of(&funding));
            let written = self
                .appdb
                .set_registration_funding_durable(
                    (&self.wallet.to_string(), ask.draft, ask.owner),
                    (&expected, &funding),
                    &[(&marker, "0")],
                    0,
                )
                .unwrap();
            assert!(written, "the fake names the row as the hook does");
            let mut w = self.w();
            if w.shielded_records_named {
                w.identities.push((ask.index, identity_of(&funding)));
            }
        }
        if let Ok(ShieldedOutcome::Registered(identity)) = &end
            && !self
                .shielded_identity_matches_index((ask.draft, identity), ask.index, lease)
                .await?
        {
            return Ok(ShieldedOutcome::Unknown);
        }
        if let (Ok(ShieldedOutcome::Registered(_)), Some(lease)) = (&end, lease) {
            self.charge(lease, ask.denomination)?;
        }
        end
    }

    async fn request_inviter(
        &self,
        identity: &str,
        inviter: &str,
        lease: &Lease,
    ) -> Result<(), super::errors::ContactError> {
        use super::contacts::Eligibility;
        use super::errors::ContactError;
        lease
            .available(super::flows::BudgetPurpose::Credits)
            .map_err(PlatformError::from)?;
        self.maybe_hang(Call::Request, When::Before).await;
        if let Some(e) = self.w().request_error.clone() {
            return Err(e);
        }
        let pair = (identity.to_owned(), inviter.to_owned());
        if self.w().requests.contains(&pair) {
            return Err(ContactError::Ineligible {
                reason: Eligibility::PendingOutgoing,
            });
        }
        self.w().requests.push(pair);
        self.maybe_hang(Call::Request, When::After).await;
        Ok(())
    }
}

/// A kill inside the funding call before its signature: the step's marker
/// stands and P2b has no `NotSent` row for it (the in-process resolution
/// did not land), so the step is `Unknown` (DP1-02 §3.1) and the row waits,
/// funding nothing, until PA-2 resolves it (§8: without PA-2 a wedge).
/// A restart: the session closes and opens again, and P2b derives its
/// funding statuses from what is durable. With `journal`, the dispatch
/// journal is that copy, as a crash left it.
fn reopen_with(f: &mut Fixture, journal: Option<&std::path::Path>) {
    reopen_on(f, journal);
    assert!(
        f.engine
            .block_on(f.session.leases.refresh_funding(f.wallet))
    );
}

/// [`reopen_with`], whatever becomes of a journal that cannot be read.
fn reopen_on(f: &mut Fixture, journal: Option<&std::path::Path>) {
    f.engine
        .block_on(f.engine.close_network(DashNetwork::Regtest))
        .unwrap();
    if let Some(journal) = journal {
        let path = f.session.data_dir().join("dispatch.sqlite");
        for suffix in ["-wal", "-shm"] {
            let mut side = path.clone().into_os_string();
            side.push(suffix);
            let _ = std::fs::remove_file(side);
        }
        std::fs::copy(journal, &path).unwrap();
    }
    f.session = f
        .engine
        .block_on(f.engine.open_network(
            DashNetwork::Regtest,
            crate::SessionOptions {
                dapi_addresses: vec!["http://127.0.0.1:1".into()],
                quorum_url: Some("http://127.0.0.1:1".into()),
                spv_peers: vec!["127.0.0.1:1".into()],
                ..Default::default()
            },
        ))
        .unwrap();
}

/// A copy of the dispatch journal as it is now.
fn journal_now(f: &Fixture) -> std::path::PathBuf {
    let copy = f._dir.path().join("kept-dispatch.sqlite");
    rusqlite::Connection::open(f.session.data_dir().join("dispatch.sqlite"))
        .unwrap()
        .execute("VACUUM INTO ?1", [copy.to_str().unwrap()])
        .unwrap();
    copy
}

/// The process dies while the run's funding call waits before its
/// signature: its marker is durable, and no permit's end runs. Returns the
/// library of the new session and the row, after one run.
fn crash_before_the_funding_signature(f: &mut Fixture) -> (Arc<Fake>, i64) {
    let lib = f.fake();
    lib.hang_at(Call::Fund, When::Before);
    let draft = f.insert(core_row(PLAIN));
    f.spawn(&lib, draft, Some(f.lease()));
    eventually("the funding call runs", || lib.hung.load(Ordering::SeqCst));
    let crashed = journal_now(f);
    f.kill(draft);
    reopen_with(f, Some(&crashed));
    let lib = f.fake();
    f.drive(&lib, draft, Some(f.lease()), true);
    (lib, draft)
}

/// A flow aborted in a live process before its funding signature: the
/// permit's end resolves the unsigned step `NotSent` and drops its marker
/// (H12), so the run calls the same step again and completes.
#[test]
fn a_flow_aborted_before_the_funding_signature_retries_its_step() {
    let f = fixture(false);
    let lib = f.fake();
    lib.hang_at(Call::Fund, When::Before);
    let draft = f.insert(core_row(PLAIN));
    f.spawn(&lib, draft, Some(f.lease()));
    eventually("the funding call runs", || lib.hung.load(Ordering::SeqCst));
    f.kill(draft);
    lib.w().hang = None;
    f.drive(&lib, draft, Some(f.lease()), true);
    let row = f.row(draft);
    assert_eq!((phase(&row), row.error), (Phase::Done, None));
    assert_eq!(lib.counts().0, 1);
}

/// DP1-02 §11.2 item 12, C5 (§8.1, Q14): under PA-2 and OD-02 the flagged
/// marker with no durable record and no running call reads `NotSent` but
/// stands, so its step is cancelled: the row closes
/// `Cancelled(funding_cancelled)`, nothing is committed, a new start is
/// allowed, and the step is never called again.
#[test]
fn a_crash_before_the_funding_signature_closes_its_row() {
    let mut f = fixture(false);
    let (lib, draft) = crash_before_the_funding_signature(&mut f);
    let steps = f
        .session
        .leases
        .registration_funding_steps(f.wallet)
        .unwrap();
    assert_eq!(
        steps
            .iter()
            .map(|s| (s.draft, s.status, s.durable_record))
            .collect::<Vec<_>>(),
        [(draft, Some(crate::platform::DispatchState::NotSent), true)]
    );
    let row = f.row(draft);
    assert_eq!(
        (row.error.as_deref(), row.retryable),
        (Some("registration.funding_cancelled"), false)
    );
    let status = f.status(&lib, draft);
    assert!(!status.funds_committed);
    assert_eq!(lib.counts(), (0, 0), "the cancelled step was called again");
    f.engine
        .block_on(registration::start(
            &f.session,
            f.wallet,
            Arc::clone(&lib),
            request("afterc5"),
            f.grant(COIN, 10 * COIN * 1000, Credential::None),
        ))
        .unwrap();
}

/// Every transition, killed before the library acted, mid-funding and
/// after it acted: the restarted flow ends registered, with one lock, one
/// identity, one name and one profile.
#[test]
fn a_kill_at_any_transition_resumes_to_one_registration() {
    let f = fixture(false);
    // (Fund, Before): `a_crash_before_the_funding_signature_closes_its_row`
    // and `a_flow_aborted_before_the_funding_signature_retries_its_step`.
    let points = [
        (Call::Fund, When::Tracked),
        (Call::Fund, When::After),
        (Call::WaitProof, When::Before),
        (Call::WaitProof, When::After),
        (Call::RegisterIdentity, When::Before),
        (Call::RegisterIdentity, When::After),
        (Call::RegisterName, When::Before),
        (Call::RegisterName, When::After),
        (Call::CreateProfile, When::Before),
        (Call::CreateProfile, When::After),
    ];
    for (call, when) in points {
        let lib = f.fake();
        if call == Call::WaitProof {
            // The proof comes after the window.
            lib.w().fund_script = Some(FundScript::IsTimeout);
        }
        lib.hang_at(call, when);
        let draft = f.insert(core_row(PLAIN));
        f.spawn(&lib, draft, Some(f.lease()));
        eventually("the scripted call is reached", || {
            lib.hung.load(Ordering::SeqCst)
        });
        f.kill(draft);
        let killed = f.row(draft);
        if call == Call::Fund && when != When::Before {
            // Restore rule 3: the outpoint went to the row before the
            // broadcast.
            assert!(killed.asset_lock_outpoint.is_some(), "{call:?} {when:?}");
            assert_eq!(phase(&killed), Phase::FundingSent, "{call:?} {when:?}");
        }
        lib.w().hang = None;
        f.drive(&lib, draft, Some(f.lease()), true);
        let row = f.row(draft);
        assert_eq!(
            (phase(&row), row.error.as_deref()),
            (Phase::Done, None),
            "{call:?} {when:?}"
        );
        // Platform's profile is not created twice (MN-3).
        assert_eq!(
            (row.name_error.as_deref(), row.profile_error.as_deref()),
            (None, None),
            "{call:?} {when:?}"
        );
        let w = lib.w();
        assert_eq!((w.funds, w.identity_creates), (1, 1), "{call:?} {when:?}");
        assert_eq!(w.names.len(), 1, "{call:?} {when:?}");
        assert_eq!(w.profiles.len(), 1, "{call:?} {when:?}");
        assert_eq!(row.identity.as_deref(), Some(w.identities[0].1.as_str()));
        assert_eq!(row.initial_profile, None, "consumed at ProfileCreated");
    }
}

/// D29/D30: a grant of exactly what the quote asks for funds and finishes,
/// never `grant_exceeded`: the quote counts the permit's inputs (the fake
/// counts the wallet's real coins, none) with the permit's own fee bound,
/// and asks one duff more for the identity step's proof signer. Without that
/// duff nothing starts.
#[test]
fn a_grant_of_the_quote_runs_to_done() {
    for (headroom, done) in [(flow::PROOF_AUTHORITY_DUFFS, true), (0, false)] {
        let f = fixture(false);
        let lib = f.fake();
        lib.w().spendable.inputs = 0;
        let real = (f.session).fee_bound_worst(f.wallet, flow::LOCK_DUFFS);
        assert_eq!(
            f.engine.block_on(real).unwrap(),
            crate::fees::asset_lock_fee_bound(0),
            "the permit counts the fixture wallet's real coins"
        );
        let quote = f
            .engine
            .block_on(registration::quote(&*lib, &request(PLAIN)))
            .unwrap();
        assert_eq!(
            (quote.total_duffs, quote.grant.max_duffs),
            (
                quote.lock_duffs + crate::fees::asset_lock_fee_bound(0),
                quote.total_duffs + flow::PROOF_AUTHORITY_DUFFS
            )
        );
        let grant = f.grant(
            quote.total_duffs + headroom,
            quote.grant.max_credits,
            Credential::None,
        );
        let started = f.engine.block_on(registration::start(
            &f.session,
            f.wallet,
            Arc::clone(&lib),
            request(PLAIN),
            grant,
        ));
        if !done {
            assert_eq!(started.unwrap_err().code(), "platform.grant_exceeded");
            assert!(f.rows().is_empty());
            continue;
        }
        let draft = started.unwrap();
        let draft: i64 = draft.parse().unwrap();
        f.settle(draft);
        let status = f.status(&lib, draft);
        let got = (status.phase, status.waiting, status.failure.map(|x| x.code));
        // The funding charged the total and never the extra duff.
        let funding: Vec<_> = f
            .session
            .leases()
            .unwrap()
            .into_iter()
            .filter(|l| l.flow == FlowKind::Registration)
            .flat_map(|l| l.budgets)
            .filter(|b| b.purpose == super::flows::BudgetPurpose::Funding)
            .map(|b| (b.ceiling, b.spent))
            .collect();
        assert_eq!(funding, [(quote.total_duffs + headroom, quote.total_duffs)]);
        assert_eq!(got, (RegistrationPhase::Done, None, None));
    }
}

fn identity_only() -> RegistrationRequest {
    RegistrationRequest {
        identity_only: true,
        ..request("")
    }
}

#[test]
fn identity_only_requires_explicit_wallet_funding_without_names_or_profile() {
    let f = fixture(false);
    let lib = f.fake();
    for req in [
        request(""),
        RegistrationRequest {
            label: PLAIN.into(),
            ..identity_only()
        },
        RegistrationRequest {
            temporary_label: Some(PLAIN.into()),
            ..identity_only()
        },
        RegistrationRequest {
            funding: RegistrationFunding::ExistingIdentity {
                identity: platform_identity(),
            },
            ..identity_only()
        },
        RegistrationRequest {
            funding: RegistrationFunding::Invitation {
                link_id: "link".into(),
                request_inviter: false,
            },
            ..identity_only()
        },
        RegistrationRequest {
            initial_profile: Some(InitialProfile {
                display_name: Some("Name".into()),
                public_message: None,
                avatar_candidate: None,
            }),
            ..identity_only()
        },
    ] {
        assert!(f.engine.block_on(registration::quote(&*lib, &req)).is_err());
    }
}

#[test]
fn identity_only_stops_before_funding_when_sync_discovers_an_identity() {
    let fixture = fixture(false);
    let lib = fixture.fake();
    lib.ready.store(false, Ordering::SeqCst);
    let grant = fixture.grant(COIN, 10 * COIN * 1000, Credential::None);
    let draft = fixture
        .engine
        .block_on(registration::start(
            &fixture.session,
            fixture.wallet,
            Arc::clone(&lib),
            identity_only(),
            grant,
        ))
        .unwrap()
        .parse()
        .unwrap();
    eventually("the registration waits for sync", || {
        fixture.status(&lib, draft).waiting == Some(RegistrationWait::Sync)
    });
    lib.w().identities.push((0, "restored-identity".into()));
    lib.ready.store(true, Ordering::SeqCst);
    fixture.settle(draft);

    let row = fixture.row(draft);
    assert_eq!(phase(&row), Phase::Draft);
    assert_eq!(
        row.error.as_deref(),
        Some("invitation.already_has_identity")
    );
    assert!(!row.retryable);
    assert_eq!(row.identity_index, None);
    assert!(!fixture.status(&lib, draft).funds_committed);
    assert_eq!(lib.counts(), (0, 0));
}

#[test]
fn identity_only_resumes_after_creation_without_a_second_payment_or_name() {
    let f = fixture(false);
    let lib = f.fake();
    lib.w().names_offline = true;
    lib.hang_at(Call::RegisterIdentity, When::After);
    let quote = f
        .engine
        .block_on(registration::quote(&*lib, &identity_only()))
        .unwrap();
    assert!(!quote.contested);
    assert_eq!(quote.grant.max_credits, flow::IDENTITY_CREATE_CREDITS);
    let grant = f.grant(
        quote.grant.max_duffs,
        quote.grant.max_credits,
        f.credential(),
    );
    let draft = f
        .engine
        .block_on(registration::start(
            &f.session,
            f.wallet,
            Arc::clone(&lib),
            identity_only(),
            grant,
        ))
        .unwrap()
        .parse()
        .unwrap();
    eventually("identity created", || lib.hung.load(Ordering::SeqCst));
    f.kill(draft);
    assert!(f.status(&lib, draft).identity_only);
    lib.w().hang = None;
    f.drive(&lib, draft, Some(f.lease()), true);
    let status = f.status(&lib, draft);
    assert_eq!(status.phase, RegistrationPhase::Done);
    assert!(status.identity.is_some());
    assert_eq!(lib.counts(), (1, 1));
    assert!(lib.w().names.is_empty());
    assert!(lib.w().profiles.is_empty());
    let again = f.engine.block_on(registration::start(
        &f.session,
        f.wallet,
        Arc::clone(&lib),
        identity_only(),
        "unused".into(),
    ));
    assert_eq!(again.unwrap_err().code(), "invalid_argument");
    assert_eq!(f.rows().len(), 1);
}

#[test]
fn start_runs_to_done_and_reports_the_flow() {
    let f = fixture(false);
    let lib = f.fake();
    let grant = f.grant(COIN, 10 * COIN * 1000, Credential::None);
    let draft = f
        .engine
        .block_on(registration::start(
            &f.session,
            f.wallet,
            Arc::clone(&lib),
            request(PLAIN),
            grant,
        ))
        .unwrap();
    let draft: i64 = draft.parse().unwrap();
    f.settle(draft);
    let status = f.status(&lib, draft);
    assert_eq!(status.phase, RegistrationPhase::Done);
    assert_eq!((status.waiting, status.failure), (None, None));
    assert!(status.funds_committed, "the lock was consumed");
    assert!(status.txid.is_some());
    assert!(
        f.session
            .platform
            .registrations
            .get((f.wallet, draft))
            .backed_up,
        "Restore rule 4"
    );
    // Done does not count as in progress.
    let lib2 = f.fake();
    let g = f.grant(COIN, 10 * COIN * 1000, Credential::None);
    let second = f.engine.block_on(registration::start(
        &f.session,
        f.wallet,
        lib2,
        request("bob2"),
        g,
    ));
    assert!(second.is_ok(), "{second:?}");
}

#[test]
fn a_second_registration_waits_for_the_first() {
    let f = fixture(false);
    let lib = f.fake();
    lib.ready.store(false, Ordering::SeqCst);
    let start = |label: &str| {
        let g = f.grant(COIN, 10 * COIN * 1000, Credential::None);
        f.engine.block_on(registration::start(
            &f.session,
            f.wallet,
            Arc::clone(&lib),
            request(label),
            g,
        ))
    };
    let draft: i64 = start(PLAIN).unwrap().parse().unwrap();
    eventually("the sync hold", || {
        f.status(&lib, draft).waiting == Some(RegistrationWait::Sync)
    });
    assert!(matches!(
        start("bob2"),
        Err(RegistrationError::InProgress { draft: d }) if d == draft.to_string()
    ));
    // Parked before funding: the sync hold (Restore rule 1).
    let status = f.status(&lib, draft);
    assert_eq!(status.phase, RegistrationPhase::Draft);
    assert_eq!(status.waiting, Some(RegistrationWait::Sync));
    assert!(!status.funds_committed);
    assert_eq!(lib.w().funds, 0);
}

#[test]
fn the_funding_cap_and_balance_are_checked_before_a_row_exists() {
    let f = fixture(false);
    let lib = f.fake();
    let quote = f
        .engine
        .block_on(registration::quote(&*lib, &request(PLAIN)))
        .unwrap();
    assert!(!quote.contested);
    assert_eq!(quote.lock_duffs, flow::LOCK_DUFFS);
    assert_eq!(quote.fee_duffs, crate::fees::asset_lock_fee_bound(2));
    assert_eq!(quote.total_duffs, quote.lock_duffs + quote.fee_duffs);
    assert_eq!(
        quote.grant.max_duffs,
        quote.total_duffs + flow::PROOF_AUTHORITY_DUFFS
    );
    assert_eq!(
        quote.grant.max_credits,
        flow::IDENTITY_CREATE_CREDITS + NAME_CREDITS
    );
    let contested = f
        .engine
        .block_on(registration::quote(&*lib, &request(CONTESTED)))
        .unwrap();
    assert!(contested.contested);
    // 0.25 DASH before protocol version 14 (iOS's figure)...
    assert_eq!(contested.lock_duffs, 25_000_000);
    // ...0.15 DASH from it, where the contest fund fell to 0.1 DASH.
    lib.w().protocol_version = Some(PROTOCOL_VERSION_14);
    let cheaper = f
        .engine
        .block_on(registration::quote(&*lib, &request(CONTESTED)))
        .unwrap();
    assert_eq!(cheaper.lock_duffs, 15_000_000);
    assert_eq!(cheaper.fee_duffs, contested.fee_duffs);
    lib.w().protocol_version = None;

    // One duff short of the cap: the total leaves the identity step none.
    let g = f.grant(quote.total_duffs, quote.grant.max_credits, Credential::None);
    let err = f
        .engine
        .block_on(registration::start(
            &f.session,
            f.wallet,
            Arc::clone(&lib),
            request(PLAIN),
            g,
        ))
        .unwrap_err();
    assert_eq!(err.code(), "platform.grant_exceeded");
    lib.w().spendable.duffs = quote.total_duffs - 1;
    let super::flows::GrantRequest {
        max_duffs,
        max_credits,
    } = quote.grant;
    let g = f.grant(max_duffs, max_credits, Credential::None);
    let err = f
        .engine
        .block_on(registration::start(
            &f.session,
            f.wallet,
            Arc::clone(&lib),
            request(PLAIN),
            g,
        ))
        .unwrap_err();
    assert_eq!(err.code(), "registration.funding_insufficient");
    assert!(f.rows().is_empty());
    // The quote reports the same spendable set the start checks (DP1-09 D5).
    let short = f
        .engine
        .block_on(registration::quote(&*lib, &request(PLAIN)))
        .unwrap();
    assert_eq!(short.available_duffs, quote.total_duffs - 1);
    assert!(short.available_duffs < short.total_duffs);
    // An avatar candidate waits for DP4-02.
    let mut req = request(PLAIN);
    req.initial_profile = Some(InitialProfile {
        display_name: None,
        public_message: None,
        avatar_candidate: Some("c1".into()),
    });
    let err = f
        .engine
        .block_on(registration::quote(&*lib, &req))
        .unwrap_err();
    assert_eq!(err.code(), "invalid_argument");
    // The faucet is off (invitations: `registration_tests/invitation.rs`).
    let mut req = request(PLAIN);
    req.funding = RegistrationFunding::FaucetAssetLock {
        key: "k".into(),
        proof: "00".into(),
    };
    let err = f
        .engine
        .block_on(registration::quote(&*lib, &req))
        .unwrap_err();
    assert_eq!(err.code(), "platform.feature_off");
}

/// A coin one duff larger than the reviewed one arrives before the payment: the
/// lock would leave no change and cost that duff more, which is the one the
/// identity step needs. Refused with nothing signed or marked, by the step's
/// own check or, when it read the coins before, by the permit; a new approval
/// pays.
#[test]
fn a_fee_one_duff_past_the_review_pays_nothing() {
    for seen_by_the_step in [true, false] {
        let f = fixture(false);
        let lib = f.fake();
        a_coin(&f, 1, flow::LOCK_DUFFS + 30_000);
        lib.w().fee = Some(30_000);
        let quote = || {
            f.engine
                .block_on(registration::quote(&*lib, &request(PLAIN)))
                .unwrap()
        };
        let approve = |grant: &super::flows::GrantRequest| {
            f.grant(grant.max_duffs, grant.max_credits, Credential::None)
        };
        let reviewed = quote();
        assert_eq!(reviewed.total_duffs, flow::LOCK_DUFFS + 30_000);

        a_coin(&f, 2, flow::LOCK_DUFFS + 30_001);
        if seen_by_the_step {
            lib.w().fee = Some(30_001);
        }
        let draft = f.insert(core_row(PLAIN));
        resume(&f, &lib, draft, Some(approve(&reviewed.grant)));
        f.settle(draft);
        let row = f.row(draft);
        assert_eq!(
            (phase(&row), row.error.as_deref(), row.retryable),
            (Phase::KeysPrepared, Some("platform.grant_exceeded"), true)
        );
        assert_eq!(lib.w().funds, 0);
        let step = flow::funding_step(draft);
        let leases = &f.session.leases;
        assert!(f.engine.block_on(leases.refresh_funding(f.wallet)));
        assert_eq!(leases.funding_status(f.wallet, &step), None);

        lib.w().fee = Some(30_001);
        resume(&f, &lib, draft, Some(approve(&quote().grant)));
        f.settle(draft);
        assert_eq!((phase(&f.row(draft)), lib.w().funds), (Phase::Done, 1));
    }
}

#[test]
fn the_funding_step_refuses_a_lock_past_the_lease_cap() {
    let f = fixture(false);
    let lib = f.fake();
    let draft = f.insert(core_row(PLAIN));
    let g = f.grant(flow::LOCK_DUFFS, 10 * COIN * 1000, Credential::None);
    let lease = f
        .engine
        .block_on(
            f.session
                .begin_lease(f.wallet, FlowKind::Registration, &[g]),
        )
        .unwrap();
    f.drive(&lib, draft, Some(lease), true);
    let row = f.row(draft);
    assert_eq!(phase(&row), Phase::KeysPrepared);
    assert_eq!(
        (row.error.as_deref(), row.retryable),
        (Some("platform.grant_exceeded"), true)
    );
    assert_eq!(lib.w().funds, 0);
    // A new grant resumes it.
    let g = f.grant(COIN, 10 * COIN * 1000, Credential::None);
    f.engine
        .block_on(registration::resume(
            &f.session,
            f.wallet,
            Arc::clone(&lib),
            &draft.to_string(),
            Some(g),
        ))
        .unwrap();
    f.settle(draft);
    assert_eq!(phase(&f.row(draft)), Phase::Done);
}

/// 0.1.x-bal §1: a funding refused because a replay runs (`PwLib::fence`)
/// waits for sync, as `funding_hold` does, not for the network, also when
/// the replay's re-credits read as held coins (no `CoinsLocked`); it funds
/// once the replay is done.
#[test]
fn a_funding_refused_during_a_replay_waits_for_sync() {
    for protected in [0, 1] {
        let f = fixture(false);
        let lib = f.fake();
        let draft = f.insert(core_row(PLAIN));
        lib.w().replay = Some(PlatformError::ContextUnavailable);
        lib.w().spendable.protected = protected;
        let g = f.grant(COIN, 10 * COIN * 1000, Credential::None);
        let lease = f
            .engine
            .block_on(
                f.session
                    .begin_lease(f.wallet, FlowKind::Registration, &[g]),
            )
            .unwrap();
        f.spawn(&lib, draft, Some(lease));
        // The call sets `InstantSend` before the refused permit.
        eventually("the funding waits for sync", || {
            f.status(&lib, draft).waiting == Some(RegistrationWait::Sync)
        });
        assert_eq!((f.row(draft).error, lib.w().funds), (None, 0));
        (lib.w().replay, lib.w().spendable.protected) = (None, 0);
        f.settle(draft);
        assert_eq!(phase(&f.row(draft)), Phase::Done);
    }
}

#[test]
fn a_late_shortfall_reports_the_held_coin_on_the_registration() {
    let f = fixture(false);
    let lib = f.fake();
    lib.w().fund_script = Some(FundScript::Short);
    let draft = f.insert(core_row(PLAIN));
    f.drive(&lib, draft, Some(f.lease()), false);
    let status = f.status(&lib, draft);
    assert!(!status.funds_committed);
    let failure = status.failure.unwrap();
    assert!(failure.retryable);
    assert_eq!(failure.code, "registration.funding_insufficient");
    assert_eq!(
        failure.needed,
        Some(flow::LOCK_DUFFS + crate::fees::asset_lock_fee_bound(1))
    );
    assert_eq!(failure.available, Some(0));
    assert_eq!(failure.held, Some(COIN));
    assert_eq!(failure.held_reason, Some(super::MaxHeldReason::UserLocked));
}

#[test]
fn a_draft_waits_for_replay_before_reporting_too_little_free_dash() {
    let f = fixture(false);
    let lib = f.fake();
    let draft = f.insert(core_row(PLAIN));
    {
        let mut w = lib.w();
        w.replay = Some(PlatformError::ContextUnavailable);
        w.spendable = Spendable {
            held_duffs: COIN,
            held_reason: Some(super::MaxHeldReason::Reserved),
            ..Default::default()
        };
    }
    f.spawn(&lib, draft, Some(f.lease()));
    eventually("the draft waits or fails", || {
        let status = f.status(&lib, draft);
        status.waiting == Some(RegistrationWait::Sync) || status.failure.is_some()
    });
    let status = f.status(&lib, draft);
    assert_eq!(
        status.waiting,
        Some(RegistrationWait::Sync),
        "{:?}",
        status.failure
    );
    assert_eq!(lib.w().funds, 0);
    {
        let mut w = lib.w();
        w.replay = None;
        w.spendable = Spendable {
            duffs: COIN,
            inputs: 1,
            ..Default::default()
        };
    }
    f.settle(draft);
    assert_eq!(phase(&f.row(draft)), Phase::Done);
}

/// 0.1.x-bal §1: a rescan the user stopped part way holds the funding
/// until a rescan runs again, which nothing waits for: the step fails
/// `rescan_interrupted` (retryable), also with held coins, and funds once
/// the rescan has run. So it does with `storage` while a repair of the wallet is
/// not stored.
#[test]
fn a_funding_after_a_cancelled_rescan_fails_until_it_runs_again() {
    let not_stored = PlatformError::Storage {
        detail: "test".into(),
    };
    let refusals = [PlatformError::RescanInterrupted, not_stored];
    for (refusal, protected) in refusals.iter().flat_map(|r| [(r, 0), (r, 1)]) {
        let f = fixture(false);
        let lib = f.fake();
        let draft = f.insert(core_row(PLAIN));
        lib.w().replay = Some(refusal.clone());
        lib.w().spendable.protected = protected;
        let g = f.grant(COIN, 10 * COIN * 1000, Credential::None);
        let lease = (f.engine)
            .block_on(
                f.session
                    .begin_lease(f.wallet, FlowKind::Registration, &[g]),
            )
            .unwrap();
        f.drive(&lib, draft, Some(lease), false);
        let status = f.status(&lib, draft);
        assert_eq!(status.waiting, None);
        assert_eq!(status.failure.unwrap().code, refusal.code());
        assert_eq!(lib.w().funds, 0);
        (lib.w().replay, lib.w().spendable.protected) = (None, 0);
        let g = f.grant(COIN, 10 * COIN * 1000, Credential::None);
        resume(&f, &lib, draft, Some(g));
        f.settle(draft);
        assert_eq!(phase(&f.row(draft)), Phase::Done);
    }
}

/// Restore rule 2: a restored row behind reality adopts the lock the other
/// machine funded for its index, and the identity that lock made; an
/// identity at its index is the row's only by its lock (DEC-171 (2)).
#[test]
fn a_restored_row_adopts_what_the_seed_already_did() {
    let f = fixture(false);
    let lib = f.fake();
    // A lock the library tracked live for index 3 (its index is known).
    let mut row = core_row(PLAIN);
    row.identity_index = Some(3);
    row.phase = Phase::KeysPrepared.as_str().into();
    let draft = f.insert(row);
    let outpoint = lib.lock_at(3, LockStatus::ChainLocked);
    f.drive(&lib, draft, Some(f.lease()), true);
    let row = f.row(draft);
    assert_eq!(phase(&row), Phase::Done);
    assert_eq!(flow::outpoint_of(&row), Some(outpoint));
    assert_eq!(lib.counts(), (0, 1));

    // The identity the other machine made at the index, its lock rebuilt
    // from the chain (index unknown): adopted through the lock.
    let lib = f.fake();
    let mut row = core_row("carol2");
    row.identity_index = Some(7);
    row.phase = Phase::KeysPrepared.as_str().into();
    let draft = f.insert(row);
    let lock = lib.lock_at(0, LockStatus::RecoveredFromChain);
    let id = flow::b58(&flow::identity_for(lock));
    lib.w().identities.push((7, id.clone()));
    f.drive(&lib, draft, Some(f.lease()), true);
    let row = f.row(draft);
    assert_eq!(phase(&row), Phase::Done);
    assert_eq!(row.identity.as_deref(), Some(id.as_str()));
    assert_eq!(flow::outpoint_of(&row), Some(lock));
    assert_eq!(lib.counts(), (0, 0));

    // An identity at the index with no lock to prove it the row's: the row
    // waits, funding nothing and adopting nothing.
    let lib = f.fake();
    let mut row = core_row("dora2");
    row.identity_index = Some(9);
    row.phase = Phase::KeysPrepared.as_str().into();
    let draft = f.insert(row);
    lib.w().identities.push((9, "made-elsewhere".into()));
    f.drive(&lib, draft, Some(f.lease()), false);
    let row = f.row(draft);
    assert_eq!((phase(&row), row.identity), (Phase::KeysPrepared, None));
    assert_eq!(lib.counts(), (0, 0));
    assert_eq!(
        f.status(&lib, draft).waiting,
        Some(RegistrationWait::ChainLock)
    );
}

#[test]
fn identity_indexes_skip_every_used_one() {
    let f = fixture(false);
    let lib = f.fake();
    lib.w().identities.push((2, "x".into()));
    lib.lock_at(4, LockStatus::Consumed);
    let mut other = core_row("dave2");
    other.identity_index = Some(3);
    f.insert(other);
    let draft = f.insert(core_row(PLAIN));
    lib.ready.store(true, Ordering::SeqCst);
    lib.hang_at(Call::Fund, When::Before);
    f.spawn(&lib, draft, Some(f.lease()));
    eventually("funding starts", || lib.hung.load(Ordering::SeqCst));
    f.kill(draft);
    assert_eq!(f.row(draft).identity_index, Some(5));
}

/// The InstantSend window ends: an own key is dropped, the flow waits
/// keyless for the ChainLock, then asks for an authority once (H12 never
/// fires: the lock is tracked).
#[test]
fn an_islock_timeout_parks_keyless_until_the_chainlock() {
    let f = fixture(true);
    f.session.lock_vault_sync().unwrap();
    let lib = f.fake();
    lib.w().fund_script = Some(FundScript::IsTimeout);
    lib.w().proof_arrives = false;
    let draft = f.insert(core_row(PLAIN));
    let g = f.grant(COIN, 10 * COIN * 1000, Credential::Passphrase(PASS));
    let lease = f
        .engine
        .block_on(
            f.session
                .begin_lease(f.wallet, FlowKind::Registration, &[g]),
        )
        .unwrap();
    assert!(lease.view().unwrap().own_key);
    f.drive(&lib, draft, Some(lease.clone()), false);
    let row = f.row(draft);
    assert_eq!(
        (phase(&row), row.error.as_deref()),
        (Phase::ProofWaiting, None)
    );
    let view = lease.view().unwrap();
    assert!(
        !matches!(view.state, super::flows::LeaseStateView::Active),
        "the own key is dropped: {view:?}"
    );
    let status = f.status(&lib, draft);
    assert_eq!(status.waiting, Some(RegistrationWait::ChainLock));
    assert!(status.funds_committed && !status.holds_key);
    // The drive's claim is gone: nothing runs the row (DP1-09 D26).
    assert!(!status.running);
    // Discard is refused: the funds are committed.
    let err = f.discard(&lib, draft).unwrap_err();
    assert_eq!(err.code(), "invalid_argument");
    drop(lease);

    // The ChainLock arrives; a keyless resume takes the flow to the
    // identity step, where it asks once.
    lib.w().proof_arrives = true;
    f.engine
        .block_on(registration::resume(
            &f.session,
            f.wallet,
            Arc::clone(&lib),
            &draft.to_string(),
            None,
        ))
        .unwrap();
    f.settle(draft);
    let status = f.status(&lib, draft);
    assert_eq!(status.phase, RegistrationPhase::ProofWaiting);
    assert_eq!(status.waiting, Some(RegistrationWait::Unlock));
    let g = f.grant(COIN, 10 * COIN * 1000, Credential::Passphrase(PASS));
    f.engine
        .block_on(registration::resume(
            &f.session,
            f.wallet,
            Arc::clone(&lib),
            &draft.to_string(),
            Some(g),
        ))
        .unwrap();
    f.settle(draft);
    assert_eq!(phase(&f.row(draft)), Phase::Done);
    assert_eq!(lib.counts(), (1, 1));
    assert_eq!(f.session.vault().lock_state(), LockState::Locked);
}

/// H12: a funding failure is retryable exactly when nothing can be on the
/// wire; a tracked lock is adopted, and a lock untracked with an unknown
/// outcome keeps its row funded.
#[test]
fn funding_failures_follow_the_tracked_row() {
    let f = fixture(false);
    for script in [
        FundScript::FailUntracked,
        FundScript::Rejected,
        FundScript::FailTracked,
        FundScript::Swept,
    ] {
        let lib = f.fake();
        lib.w().fund_script = Some(script);
        lib.w().proof_arrives = false;
        let draft = f.insert(core_row(PLAIN));
        f.drive(&lib, draft, Some(f.lease()), false);
        let row = f.row(draft);
        let status = f.status(&lib, draft);
        match script {
            FundScript::FailUntracked => {
                assert_eq!(phase(&row), Phase::KeysPrepared, "{script:?}");
                assert_eq!(row.asset_lock_outpoint, None, "{script:?}");
                assert!(row.retryable && row.error.is_some(), "{script:?}");
                assert!(!status.funds_committed, "{script:?}");
                // NotSent: discard is allowed.
                f.discard(&lib, draft).unwrap();
            }
            FundScript::FailTracked => {
                assert_eq!(
                    (phase(&row), row.error.as_deref()),
                    (Phase::ProofWaiting, None),
                    "{script:?}"
                );
                assert!(status.funds_committed);
                // Finish it so the next one can start.
                lib.w().proof_arrives = true;
                f.drive(&lib, draft, Some(f.lease()), true);
                assert_eq!(phase(&f.row(draft)), Phase::Done);
            }
            // The library refused to send the lock and dropped it: the row
            // is unfunded, and waits for the network to fund again.
            FundScript::Rejected => {
                assert_eq!(
                    (phase(&row), row.error.as_deref()),
                    (Phase::KeysPrepared, None),
                    "{script:?}"
                );
                assert_eq!(row.asset_lock_outpoint, None, "{script:?}");
                assert_eq!(funding_state(&f, draft), None, "{script:?}");
                assert!(!status.funds_committed, "{script:?}");
                assert!(f.session.leases.unresolved_lock_inputs(f.wallet).is_empty());
                f.discard(&lib, draft).unwrap();
            }
            // A lock signed, then untracked with no refusal.
            FundScript::Swept => {
                // The outpoint reached the row; no tracked row is evidence
                // of nothing: MaybeSent, waiting for the chain.
                assert_eq!(
                    (phase(&row), row.error.as_deref()),
                    (Phase::FundingSent, None),
                    "{script:?}"
                );
                assert!(row.asset_lock_outpoint.is_some(), "{script:?}");
                assert!(status.funds_committed, "{script:?}");
                assert_eq!(status.waiting, Some(RegistrationWait::ChainLock));
                let discard = f.discard(&lib, draft);
                assert_eq!(discard.unwrap_err().code(), "invalid_argument");
            }
            _ => unreachable!(),
        }
    }
}

/// A funding whose wallet was removed or re-created after its lock was
/// signed, before the library tracked it: the released signature leaves
/// the step `MaybeSent`, so the row fails `broadcast_unknown`, not
/// retryable, its funds committed, and discard and the step's next call
/// are refused.
#[test]
fn a_funding_whose_wallet_left_after_its_signature_reads_broadcast_unknown() {
    refused_after_the_signature(FundScript::RemovedBeforeSend);
}

/// A funding the library refuses over the asset lock's input cap after
/// signing it reads the same.
#[test]
fn a_funding_over_the_asset_lock_input_cap_reads_broadcast_unknown() {
    refused_after_the_signature(FundScript::OverInputCap);
}

fn refused_after_the_signature(script: FundScript) {
    let f = fixture(false);
    let lib = f.fake();
    lib.w().fund_script = Some(script);
    let draft = f.insert(core_row(PLAIN));
    f.drive(&lib, draft, Some(f.lease()), true);
    let row = f.row(draft);
    assert_eq!(row.asset_lock_outpoint, None);
    assert_eq!(row.error.as_deref(), Some(flow::broadcast_unknown()));
    assert!(!row.retryable);
    assert_eq!(
        funding_state(&f, draft),
        Some(crate::platform::DispatchState::MaybeSent)
    );
    let status = f.status(&lib, draft);
    assert!(status.funds_committed);
    assert_eq!(status.waiting, Some(RegistrationWait::FundingUnknown));
    assert_eq!(
        f.discard(&lib, draft).unwrap_err().code(),
        "invalid_argument"
    );
    f.drive(&lib, draft, Some(f.lease()), true);
    assert_eq!(lib.counts(), (1, 0), "the step was called again");
}

/// Both refusals the library raises after signing map to `Failed`, so no
/// caller reads them as not sent, refused, or a timeout to wait out.
#[test]
fn fund_error_maps_the_refusals_after_a_signature_to_failed() {
    use platform_wallet::PlatformWalletError as E;
    for e in [
        E::WalletRemovedBeforeSend("w".into()),
        E::AssetLockTooManyInputs {
            resumed: false,
            count: 101,
            max: 100,
        },
    ] {
        match flow::fund_error(e) {
            FundError::Failed(_) => {}
            other => panic!("not Failed: {other:?}"),
        }
    }
}

/// A refusal the library gives before it builds a lock is not sent, with the
/// code of its cause; a lock it signed and dropped because its row could not
/// be stored is one the broadcaster refused.
#[test]
fn fund_error_maps_the_librarys_refusals_before_a_send() {
    use platform_wallet::PlatformWalletError as E;
    let offline = || {
        E::Sdk(dash_sdk::Error::StaleNode(
            dash_sdk::error::StaleNodeError::Time {
                expected_timestamp_ms: 2,
                received_timestamp_ms: 1,
                tolerance_ms: 0,
            },
        ))
    };
    let refused = E::RefusedBeforeDispatch {
        source: Box::new(offline()),
    };
    assert_eq!(
        flow::fund_error(refused),
        FundError::NotSent(PlatformError::Unavailable)
    );
    let waiting = E::AssetLockFundsAwaitingFinality { waiting: 1 };
    assert!(matches!(flow::fund_error(waiting), FundError::NotSent(_)));
    let unstored = E::AssetLockAbandonedBeforeSend {
        out_point: OutPoint::null(),
        reason: "disk full".into(),
        retryable: false,
    };
    let detail = "disk full".into();
    assert_eq!(
        flow::fund_error(unstored),
        FundError::Rejected(PlatformError::Storage { detail })
    );
}

/// The dispatch state of `draft`'s funding step, if it has one.
fn funding_state(f: &Fixture, draft: i64) -> Option<crate::platform::DispatchState> {
    let steps = f
        .session
        .leases
        .registration_funding_steps(f.wallet)
        .unwrap();
    steps
        .iter()
        .find(|s| s.draft == draft)
        .and_then(|s| s.status)
}

/// A funding call that signed and failed before the library stored its
/// lock (the wallet closing under the call): its funding signature was
/// released, so P2b's `funding_release` row stands and, with no lock
/// recorded, the step reads `MaybeSent` (E0-04 §2a.7, P2b r6 R6-01): a lock
/// may have reached a broadcaster no store of it passed. The row waits
/// `FundingUnknown`, its funds committed: discard and a new registration
/// are refused, and the step is never called again. A lock at its index
/// later is no row's (`Contested`): only the wedged step contests it, with
/// its release known, so Finish recovers it into a recovery row (DEC-198
/// am.1), which makes the lock's one identity; the row stays waiting.
#[test]
fn a_signature_lost_before_its_store_leaves_the_step_maybe_sent() {
    let f = fixture(false);
    let lib = f.fake();
    lib.w().fund_script = Some(FundScript::LostUntracked);
    // An earlier identity: the flow takes index 1, which a lock rebuilt
    // from the chain keeps (only index 0 is the library's stand-in).
    lib.w().identities.push((0, "earlier".into()));
    let draft = f.insert(core_row(PLAIN));
    f.drive(&lib, draft, Some(f.lease()), true);
    let steps = f
        .session
        .leases
        .registration_funding_steps(f.wallet)
        .unwrap();
    assert_eq!(
        steps
            .iter()
            .map(|s| (s.draft, s.status, s.signed.len(), s.durable_record))
            .collect::<Vec<_>>(),
        vec![(
            draft,
            Some(crate::platform::DispatchState::MaybeSent),
            0,
            true
        )]
    );
    let row = f.row(draft);
    assert_eq!(phase(&row), Phase::KeysPrepared);
    let index = row.identity_index.unwrap();
    assert_eq!(index, 1);
    let status = f.status(&lib, draft);
    assert!(status.funds_committed);
    assert_eq!(status.waiting, Some(RegistrationWait::FundingUnknown));
    assert_eq!(lib.counts(), (1, 0), "the step was called again");

    // A lock shows up at the index (a restore's reconstruction): it may be
    // the call's or another device's, so the row takes none.
    let lock = lib.lock_at(index, LockStatus::ChainLocked);
    let moved = flow::lock_tracked(
        &f.session.platform.registrations,
        &f.appdb(),
        &f.session.leases,
        f.wallet,
        tapped(lock, Some(index)),
    )
    .unwrap();
    assert_ne!(moved, Some(draft));
    let report = f
        .engine
        .block_on(registration::finish(
            &f.session,
            f.wallet,
            &*lib,
            f.grant(COIN, 10 * COIN * 1000, Credential::None),
        ))
        .unwrap();
    assert!(report.still_pending > 0, "{report:?}");
    assert_eq!(flow::outpoint_of(&f.row(draft)), None);
    let recovery: Vec<_> = (f.rows().into_iter())
        .filter(|r| flow::outpoint_of(r) == Some(lock))
        .collect();
    assert_eq!(recovery.len(), 1, "{report:?}");
    assert_ne!(recovery[0].id, draft);
    assert_eq!(lib.counts(), (1, 1), "funded once; the lock's one identity");
    assert_eq!(
        f.status(&lib, draft).waiting,
        Some(RegistrationWait::FundingUnknown)
    );
    assert_eq!(
        f.discard(&lib, draft).unwrap_err().code(),
        "invalid_argument"
    );
    let started = f.engine.block_on(registration::start(
        &f.session,
        f.wallet,
        Arc::clone(&lib),
        request("erin2"),
        f.grant(COIN, 10 * COIN * 1000, Credential::None),
    ));
    assert!(
        matches!(started, Err(RegistrationError::InProgress { draft: ref d }) if *d == draft.to_string()),
        "{started:?}"
    );
}

#[test]
fn rows_this_build_cannot_run_fail_and_free_the_slot() {
    let f = fixture(false);
    let lib = f.fake();
    let mut faucet = core_row(PLAIN);
    faucet.funding = Funding::FaucetAssetLock {
        key: "k1".into(),
        proof: "00".into(),
    }
    .encode();
    let faucet = f.insert(faucet);
    let mut newer = core_row("frank2");
    newer.funding = r#"{"v":2,"kind":"core_balance","lock_duffs":1}"#.into();
    let newer = f.insert(newer);
    let mut odd_phase = core_row("gina2");
    odd_phase.phase = "verified_on_mars".into();
    let odd_phase = f.insert(odd_phase);
    // None of them blocks a new registration, before any status read
    // swept them.
    let started = f.engine.block_on(registration::start(
        &f.session,
        f.wallet,
        Arc::clone(&lib),
        request("hank2"),
        f.grant(COIN, 10 * COIN * 1000, Credential::None),
    ));
    f.settle(started.unwrap().parse().unwrap());
    let statuses = f.statuses(&lib);
    for (draft, code) in [
        (faucet, "platform.feature_off"),
        (newer, "registration.unsupported"),
        (odd_phase, "registration.unsupported"),
    ] {
        let s = statuses
            .iter()
            .find(|s| s.draft == draft.to_string())
            .unwrap();
        assert_eq!(s.phase, RegistrationPhase::Failed, "{code}");
        let failure = s.failure.as_ref().unwrap();
        assert_eq!((failure.code.as_str(), failure.retryable), (code, false));
        assert!(!s.funds_committed);
    }
    // DEC-171 (3): what this build cannot read stays as it is, never
    // advanced and never deleted; a faucet row it reads is deleted.
    for draft in [newer, odd_phase] {
        assert_eq!(
            f.discard(&lib, draft).unwrap_err().code(),
            "invalid_argument"
        );
        f.drive(&lib, draft, Some(f.lease()), true);
        assert_eq!(f.row(draft).error, None, "nothing written");
    }
    f.discard(&lib, faucet).unwrap();
    assert_eq!(lib.counts(), (1, 1), "only the new registration funded");
}

#[test]
fn a_contested_registration_reports_its_temporary_name_failure() {
    let f = fixture(false);
    let lib = f.fake();
    lib.w().temporary_name_error = Some(NameError::Taken);
    lib.w().profile_error = Some(PlatformError::Unavailable);
    let mut row = core_row(CONTESTED);
    row.temp_label = Some(PLAIN.into());
    let draft = f.insert(row);

    f.drive(&lib, draft, Some(f.lease()), false);

    assert_eq!(phase(&f.row(draft)), Phase::Contested);
    let status = serde_json::to_value(f.status(&lib, draft)).unwrap();
    assert_eq!(status["temporary_name_outcome"], "name.taken");

    let identity = f.row(draft).identity.unwrap();
    lib.w().temporary_name_error = None;
    let lease = f.lease();
    assert_eq!(
        f.engine
            .block_on(lib.register_name(&identity, PLAIN, &lease)),
        Ok(NameOutcome::Registered)
    );
    f.engine
        .block_on(super::names::record_temporary_name_registered(
            &f.session, f.wallet, &identity, PLAIN,
        ))
        .unwrap();
    assert_eq!(
        f.status(&lib, draft).temporary_name_outcome.as_deref(),
        Some("registered")
    );
}

#[test]
fn a_contested_name_registers_the_temporary_one_too() {
    let f = fixture(false);
    let lib = f.fake();
    let mut row = core_row(CONTESTED);
    row.temp_label = Some("alice9".into());
    let draft = f.insert(row);
    f.drive(&lib, draft, Some(f.lease()), true);
    let row = f.row(draft);
    assert_eq!(phase(&row), Phase::Done);
    let names: Vec<String> = lib.w().names.iter().map(|(_, l)| l.clone()).collect();
    assert_eq!(names, [CONTESTED, "alice9"]);
}

#[test]
fn finish_adopts_a_stranded_lock_and_builds_none() {
    let f = fixture(false);
    let lib = f.fake();
    let outpoint = lib.lock_at(5, LockStatus::InstantSendLocked);
    // A consumed lock and another kind are left alone.
    lib.lock_at(6, LockStatus::Consumed);
    lib.w().locks.push(LockInfo {
        outpoint: OutPoint::new(Txid::from_byte_array([0xee; 32]), 0),
        registration: false,
        identity_index: 0,
        account: 0,
        amount: 1,
        status: LockStatus::ChainLocked,
    });
    let report = f
        .engine
        .block_on(registration::finish(
            &f.session,
            f.wallet,
            &*lib,
            f.grant(COIN, 10 * COIN * 1000, Credential::None),
        ))
        .unwrap();
    assert_eq!(
        (report.resumed, report.completed, report.still_pending),
        (1, 1, 0)
    );
    let rows = f.rows();
    assert_eq!(rows.len(), 1);
    assert_eq!(flow::outpoint_of(&rows[0]), Some(outpoint));
    assert_eq!((phase(&rows[0]), rows[0].label.as_str()), (Phase::Done, ""));
    assert_eq!(lib.counts(), (0, 1));
    assert!(lib.w().names.is_empty(), "no name to register");
    // Run again: nothing to do.
    let report = f
        .engine
        .block_on(registration::finish(
            &f.session,
            f.wallet,
            &*lib,
            f.grant(0, 10 * COIN * 1000, Credential::None),
        ))
        .unwrap();
    assert_eq!((report.resumed, report.still_pending), (0, 0));
}

#[test]
fn discard_stops_an_unfunded_flow() {
    let f = fixture(false);
    let lib = f.fake();
    lib.ready.store(false, Ordering::SeqCst);
    let draft = f.insert(core_row(PLAIN));
    f.spawn(&lib, draft, Some(f.lease()));
    // The run waits for the sync, in its task.
    eventually("the sync hold", || {
        f.status(&lib, draft).waiting == Some(RegistrationWait::Sync)
    });
    f.discard(&lib, draft).unwrap();
    assert!(f.rows().is_empty());
    f.settle(draft);
    let err = f.discard(&lib, draft).unwrap_err();
    assert_eq!(err.code(), "invalid_argument", "unknown draft");
}

#[test]
fn an_existing_identity_registers_only_its_name() {
    let f = fixture(false);
    let lib = f.fake();
    let id = flow::b58(&dpp::prelude::Identifier::from([7u8; 32]));
    lib.w().identities.push((3, id.clone()));
    let mut req = request(PLAIN);
    req.funding = RegistrationFunding::ExistingIdentity {
        identity: id.clone(),
    };
    let quote = f.engine.block_on(registration::quote(&*lib, &req)).unwrap();
    assert_eq!(
        (quote.lock_duffs, quote.fee_duffs, quote.grant.max_duffs),
        (0, 0, 0)
    );
    let draft: i64 = f
        .engine
        .block_on(registration::start(
            &f.session,
            f.wallet,
            Arc::clone(&lib),
            req,
            f.grant(0, 10 * COIN * 1000, Credential::None),
        ))
        .unwrap()
        .parse()
        .unwrap();
    f.settle(draft);
    let row = f.row(draft);
    assert_eq!((phase(&row), row.identity_index), (Phase::Done, Some(3)));
    assert_eq!(lib.w().funds, 0);
    assert_eq!(lib.w().names, [(id, PLAIN.to_string())]);
}

#[test]
fn an_existing_identity_registration_budgets_both_names_before_writing() {
    let f = fixture(false);
    let lib = f.fake();
    let id = flow::b58(&dpp::prelude::Identifier::from([7u8; 32]));
    lib.w().identities.push((3, id.clone()));
    let mut req = request(CONTESTED);
    req.funding = RegistrationFunding::ExistingIdentity {
        identity: id.clone(),
    };
    req.temporary_label = Some(PLAIN.into());
    lib.w().identity_balance = NAME_CREDITS;
    assert_eq!(
        f.engine
            .block_on(registration::quote(&*lib, &req))
            .unwrap_err()
            .code(),
        "platform.insufficient_credits"
    );
    lib.w().identity_balance = 2 * NAME_CREDITS;
    let quote = f.engine.block_on(registration::quote(&*lib, &req)).unwrap();
    assert_eq!(
        (quote.grant.max_duffs, quote.grant.max_credits),
        (0, 2 * NAME_CREDITS)
    );
    let start = |max_duffs, max_credits| {
        f.engine.block_on(registration::start(
            &f.session,
            f.wallet,
            Arc::clone(&lib),
            req.clone(),
            f.grant(max_duffs, max_credits, Credential::None),
        ))
    };
    assert_eq!(
        start(1, 2 * NAME_CREDITS).unwrap_err().code(),
        "platform.grant_invalid"
    );
    assert_eq!(
        start(0, NAME_CREDITS).unwrap_err().code(),
        "platform.grant_exceeded"
    );
    assert!(f.rows().is_empty());

    let draft = start(0, quote.grant.max_credits).unwrap();
    f.settle(draft.parse().unwrap());
    let row = f.row(draft.parse().unwrap());
    assert_eq!(row.temporary_name_outcome.as_deref(), Some("registered"));
    let resume = f
        .engine
        .block_on(registration::resume_grant(
            &f.session, f.wallet, &*lib, &draft,
        ))
        .unwrap();
    assert_eq!((resume.max_duffs, resume.max_credits), (0, 0));
    assert_eq!(lib.counts(), (0, 0));
    assert_eq!(
        lib.w().names,
        [(id.clone(), CONTESTED.to_owned()), (id, PLAIN.to_owned())]
    );
}

/// A `KeysPrepared` row at `index` whose lock the library tracks already:
/// the run adopts it and goes on to the proof.
fn adopted_lock_row(f: &Fixture, lib: &Fake, index: u32, status: LockStatus) -> i64 {
    lib.lock_at(index, status);
    let mut row = core_row(PLAIN);
    row.identity_index = Some(index);
    row.phase = Phase::KeysPrepared.as_str().into();
    f.insert(row)
}

fn resume(f: &Fixture, lib: &Arc<Fake>, draft: i64, grant: Option<String>) {
    f.engine
        .block_on(registration::resume(
            &f.session,
            f.wallet,
            Arc::clone(lib),
            &draft.to_string(),
            grant,
        ))
        .unwrap();
}

/// The ChainLock wait has no limit, in bounded waits (the library's own
/// unbounded wait gives up after 180 s): a run keeps waiting, and a
/// refused discard leaves it running.
#[test]
fn the_chainlock_wait_is_bounded_and_survives_a_refused_discard() {
    let f = fixture(false);
    let lib = f.fake();
    lib.w().proof_arrives = false;
    let draft = adopted_lock_row(&f, &lib, 1, LockStatus::Broadcast);
    f.spawn(&lib, draft, Some(f.lease()));
    eventually("several bounded waits", || lib.w().waits.len() >= 3);
    assert!(lib.w().waits.iter().all(|w| *w == flow::CHAINLOCK_POLL));
    let status = f.status(&lib, draft);
    assert_eq!(status.waiting, Some(RegistrationWait::ChainLock));
    // A run on an unlocked vault holds no key of its own, yet runs (DP1-09
    // D26): `holds_key` never tells a running row from an idle one.
    assert!(status.running && !status.holds_key);
    let discard = f.discard(&lib, draft);
    assert_eq!(discard.unwrap_err().code(), "invalid_argument");
    assert!(f.running(draft), "the refused discard stopped the flow");
    lib.w().proof_arrives = true;
    f.settle(draft);
    assert_eq!(phase(&f.row(draft)), Phase::Done);
    assert_eq!(lib.counts(), (0, 1));
}

/// P2b's resume gate (E0-04 §2a.7): the proof wait never broadcasts again
/// a `Built` lock whose signature a funding call of this process released
/// before its record is durable. Once the record lands, it does.
#[test]
fn the_proof_wait_resends_no_lock_before_its_record_is_durable() {
    let f = fixture(false);
    let lib = f.fake();
    let draft = adopted_lock_row(&f, &lib, 1, LockStatus::Built);
    let lock = lib.w().locks[0].outpoint;
    let other = prepared(&f, 2);
    let key = super::lease::DraftKey::registration(other, 2).key;
    let call = f
        .engine
        .block_on(lib.funding_permit(&f.lease(), flow::funding_step(other), key, flow::LOCK_DUFFS))
        .unwrap();
    // As `Fake::fund` signs: the lock's sighash is its txid's bytes.
    let sighash = lock.txid.to_byte_array();
    call.note_signed(sighash);
    f.drive(&lib, draft, None, false);
    assert!(lib.w().waits.is_empty(), "sent again before its record");
    f.session.leases.record_signed_locks(
        f.wallet,
        &[StoredLock {
            txid: lock.txid,
            inputs: vec![OutPoint::new(Txid::from_byte_array([0x77; 32]), 1)],
            sighashes: Some(vec![sighash]),
            built: true,
        }],
    );
    f.drive(&lib, draft, None, false);
    assert_eq!(lib.w().waits, vec![flow::REBROADCAST_WAIT]);
    call.finish(false);
}

/// A grant given to a flow that waits keyless reaches its run: it signs
/// when the proof arrives, without parking for a second prompt.
#[test]
fn a_grant_reaches_a_flow_that_waits_keyless() {
    let f = fixture(false);
    let lib = f.fake();
    lib.w().proof_arrives = false;
    let draft = adopted_lock_row(&f, &lib, 1, LockStatus::Broadcast);
    f.spawn(&lib, draft, None);
    eventually("the proof wait", || !lib.w().waits.is_empty());
    resume(
        &f,
        &lib,
        draft,
        Some(f.grant(COIN, 10 * COIN * 1000, Credential::None)),
    );
    lib.w().proof_arrives = true;
    f.settle(draft);
    let row = f.row(draft);
    assert_eq!((phase(&row), row.error), (Phase::Done, None));
    assert_eq!(lib.counts(), (0, 1));
}

/// A run held for the sync keeps its lease and goes on when the sync
/// ends: one prompt (§2.6).
#[test]
fn a_run_waits_for_the_sync_with_its_lease() {
    let f = fixture(false);
    let lib = f.fake();
    lib.ready.store(false, Ordering::SeqCst);
    let draft: i64 = f
        .engine
        .block_on(registration::start(
            &f.session,
            f.wallet,
            Arc::clone(&lib),
            request(PLAIN),
            f.grant(COIN, 10 * COIN * 1000, Credential::None),
        ))
        .unwrap()
        .parse()
        .unwrap();
    eventually("the sync hold", || {
        f.status(&lib, draft).waiting == Some(RegistrationWait::Sync)
    });
    assert!(f.running(draft));
    lib.ready.store(true, Ordering::SeqCst);
    f.settle(draft);
    assert_eq!(phase(&f.row(draft)), Phase::Done);
    assert_eq!(lib.counts(), (1, 1));
}

/// The bring-up as a slow DAPI node or a loaded machine leaves it
/// (dw-tdash B2): the first ends `PartialNoIdentity`; the next, once
/// `rerun` lets it, proves the seed has no identity.
#[derive(Default)]
pub(super) struct PartialBringUp {
    pub(super) calls: AtomicU32,
    pub(super) rerun: Arc<tokio::sync::Notify>,
}

impl MockPlatform for PartialBringUp {
    fn bring_up(
        &self,
        _: Arc<Manager>,
        _: WalletId,
    ) -> BoxedFuture<Result<platform_wallet::manager::startup::WalletStartupOutcome, EngineError>>
    {
        use platform_wallet::manager::startup::{WalletStartupOutcome, WalletStartupStatus};
        let first = self.calls.fetch_add(1, Ordering::SeqCst) == 0;
        let rerun = (!first).then(|| Arc::clone(&self.rerun));
        Box::pin(async move {
            if let Some(rerun) = rerun {
                rerun.notified().await;
            }
            Ok(WalletStartupOutcome {
                status: if first {
                    WalletStartupStatus::PartialNoIdentity
                } else {
                    WalletStartupStatus::NoIdentity
                },
                identity_id: None,
                discovery_attempts: 1,
                dashpay_sync_ran: !first,
                seed_binding_unverified: false,
                identity_scan_incomplete: false,
                contact_accounts_drained: 0,
                contact_accounts_pending: 0,
                elapsed: Duration::ZERO,
            })
        })
    }

    fn names_pass(&self, _: Arc<Manager>, _: WalletId) -> BoxedFuture<()> {
        Box::pin(async {})
    }

    fn discover(&self, _: Arc<Manager>, _: WalletId) -> BoxedFuture<Result<usize, PlatformError>> {
        Box::pin(async { Ok(0) })
    }
}

/// dw-tdash B2: a bring-up that left the seed's identity indexes unanswered
/// holds the funding at `Startup`, not `Network`. The run waits with its
/// lease instead of parking, has the bring-up run again, and registers
/// once that answers, without a restart.
#[test]
fn a_run_held_on_a_partial_bring_up_has_it_run_again_and_registers() {
    let f = fixture(false);
    let platform = Arc::new(PartialBringUp::default());
    *guard(&f.session.platform.recovery.mock) = Some(Arc::clone(&platform) as _);
    f.engine.block_on(f.session.start_spv()).unwrap();
    eventually("SPV", || {
        f.session.spv_state().unwrap() == SpvState::Running
    });
    let startup = || f.session.dashpay_startup(&f.wallet).unwrap().startup;
    eventually("the partial bring-up", || {
        startup() == StartupStatus::PartialNoIdentity
    });
    let lib = f.fake();
    lib.startup_hold.store(true, Ordering::SeqCst);
    let draft: i64 = f
        .engine
        .block_on(registration::start(
            &f.session,
            f.wallet,
            Arc::clone(&lib),
            request(PLAIN),
            f.grant(COIN, 10 * COIN * 1000, Credential::None),
        ))
        .unwrap()
        .parse()
        .unwrap();
    eventually("the rerun the run asked for", || {
        platform.calls.load(Ordering::SeqCst) == 2
    });
    assert_eq!(
        f.status(&lib, draft).waiting,
        Some(RegistrationWait::Startup)
    );
    assert!(f.running(draft), "it waits with its lease");
    assert_eq!(lib.counts(), (0, 0));

    platform.rerun.notify_one();
    f.settle(draft);
    assert_eq!(phase(&f.row(draft)), Phase::Done);
    assert_eq!(startup(), StartupStatus::NoIdentity);
    assert_eq!(lib.counts(), (1, 1));
    assert_eq!(platform.calls.load(Ordering::SeqCst), 2);
    f.engine.block_on(f.engine.shutdown()).unwrap();
}

/// A failed row behind reality whose index another flow funded (Finish
/// transfers adopted the lock) takes a new index; it neither adopts the
/// other flow's lock nor sticks.
#[test]
fn a_lock_another_flow_holds_moves_this_one_to_a_new_index() {
    let f = fixture(false);
    let lib = f.fake();
    let lock = lib.lock_at(0, LockStatus::ChainLocked);
    let w = f.wallet.to_string();
    let mut held = core_row("");
    held.identity_index = Some(0);
    held.initial_profile = None;
    held.phase = Phase::ProofWaiting.as_str().into();
    let dw_appdb::Adoption::Inserted(holder) = f
        .appdb()
        .adopt_registration_lock(&w, &flow::canonical(lock), &held, 1)
        .unwrap()
    else {
        panic!("a new row for the lock");
    };
    let mut behind = core_row(PLAIN);
    behind.identity_index = Some(0);
    behind.phase = Phase::KeysPrepared.as_str().into();
    let draft = f.insert(behind);
    f.appdb()
        .update_registration(
            &w,
            draft,
            0,
            Phase::KeysPrepared.as_str(),
            false,
            &RegistrationChange {
                failure: Some(Some(("registration.funding_insufficient".into(), true))),
                ..Default::default()
            },
            2,
        )
        .unwrap();
    assert!(!f.status(&lib, draft).funds_committed);
    resume(
        &f,
        &lib,
        draft,
        Some(f.grant(COIN, 10 * COIN * 1000, Credential::None)),
    );
    f.settle(draft);
    let row = f.row(draft);
    assert_eq!((phase(&row), row.error.as_deref()), (Phase::Done, None));
    assert_eq!(row.identity_index, Some(1));
    assert_ne!(flow::outpoint_of(&row), Some(lock));
    let holder = f.row(holder);
    assert_eq!(flow::outpoint_of(&holder), Some(lock));
    assert_eq!(phase(&holder), Phase::ProofWaiting);
    assert_eq!(lib.counts(), (1, 1));
}

/// Two flows that choose their index at once never take one index.
#[test]
fn two_flows_never_take_one_identity_index() {
    let f = fixture(false);
    let lib = f.fake();
    let drafts = [f.insert(core_row(PLAIN)), f.insert(core_row("bob2"))];
    for draft in drafts {
        f.spawn(&lib, draft, Some(f.lease()));
    }
    for draft in drafts {
        f.settle(draft);
    }
    let indexes: BTreeSet<_> = drafts
        .iter()
        .map(|d| f.row(*d).identity_index.unwrap())
        .collect();
    assert_eq!(indexes.len(), 2, "{indexes:?}");
}

/// "Finish transfers" runs every row under one lease: a row without its
/// proof parks itself, not that lease, so an own-key grant still signs
/// the rows that have theirs.
#[test]
fn finish_keeps_an_own_key_past_a_proofless_row() {
    let f = fixture(true);
    f.session.lock_vault_sync().unwrap();
    let lib = f.fake();
    lib.w().proof_arrives = false;
    lib.lock_at(0, LockStatus::Broadcast);
    lib.lock_at(1, LockStatus::ChainLocked);
    let report = f
        .engine
        .block_on(registration::finish(
            &f.session,
            f.wallet,
            &*lib,
            f.grant(COIN, 10 * COIN * 1000, Credential::Passphrase(PASS)),
        ))
        .unwrap();
    assert_eq!(
        (report.resumed, report.completed, report.still_pending),
        (2, 1, 1)
    );
    assert_eq!(lib.counts(), (0, 1));
    let waiting: Vec<_> = f.statuses(&lib).into_iter().map(|s| s.waiting).collect();
    assert!(
        waiting.contains(&Some(RegistrationWait::ChainLock)),
        "{waiting:?}"
    );
}

/// A lease is offered only to a running driver; one offered too late
/// comes back to `resume_registration`, which runs the flow with it.
#[test]
fn a_lease_is_offered_only_to_a_running_flow() {
    let f = fixture(false);
    let flows = &f.session.platform.registrations;
    assert!(flows.offer((f.wallet, 99), f.lease()).is_err());
    let lib = f.fake();
    lib.w().proof_arrives = false;
    let draft = adopted_lock_row(&f, &lib, 1, LockStatus::Broadcast);
    f.spawn(&lib, draft, None);
    eventually("the proof wait", || !lib.w().waits.is_empty());
    assert!(flows.offer((f.wallet, draft), f.lease()).is_ok());
    f.kill(draft);
    assert!(flows.offer((f.wallet, draft), f.lease()).is_err());
}

// Sol r1's probes (/work/scratch/dp1-02-r1-sol/review-probes.patch), as
// regression tests: each failed on 02ae788.

/// R1-01: a lock the library rebuilt from the chain carries index 0
/// whatever index funded it, so a restored row at index 7 cannot tell it
/// from its own: it waits instead of funding a second lock.
#[test]
fn reconstructed_nonzero_index_does_not_fund_twice() {
    let f = fixture(false);
    let lib = f.fake();
    let mut row = core_row(PLAIN);
    row.identity_index = Some(7);
    row.phase = Phase::KeysPrepared.as_str().into();
    let draft = f.insert(row);
    lib.w().identities.push((0, "earlier-identity".into()));
    let lock = lib.lock_at(0, LockStatus::RecoveredFromChain);
    f.drive(&lib, draft, Some(f.lease()), false);
    assert_eq!(lib.counts(), (0, 0), "no second lock");
    let row = f.row(draft);
    assert_eq!(
        (phase(&row), row.asset_lock_outpoint),
        (Phase::KeysPrepared, None)
    );
    assert_eq!(
        f.status(&lib, draft).waiting,
        Some(RegistrationWait::ChainLock)
    );

    // "Finish transfers" gives the lock to the row waiting for one, not to
    // a new row beside it (which would leave this row to fund again).
    let report = f
        .engine
        .block_on(registration::finish(
            &f.session,
            f.wallet,
            &*lib,
            f.grant(COIN, 10 * COIN * 1000, Credential::None),
        ))
        .unwrap();
    assert_eq!((report.resumed, report.completed), (1, 1), "{report:?}");
    assert_eq!(f.rows().len(), 1);
    let row = f.row(draft);
    assert_eq!(phase(&row), Phase::Done);
    assert_eq!(flow::outpoint_of(&row), Some(lock));
    assert_eq!(row.identity_index, Some(7));
    assert_eq!(lib.counts(), (0, 1));
}

/// "Finish transfers" chooses no index for a lock while the funding hold
/// lasts: discovery has not answered which indexes the seed uses.
#[test]
fn finish_adopts_no_lock_before_the_seeds_indexes_are_known() {
    let f = fixture(false);
    let lib = f.fake();
    lib.lock_at(0, LockStatus::RecoveredFromChain);
    lib.ready.store(false, Ordering::SeqCst);
    let finish = |lib: &Fake| {
        f.engine
            .block_on(registration::finish(
                &f.session,
                f.wallet,
                lib,
                f.grant(COIN, 10 * COIN * 1000, Credential::None),
            ))
            .unwrap()
    };
    let report = finish(&lib);
    assert_eq!((report.resumed, report.still_pending), (0, 1));
    assert!(f.rows().is_empty());
    lib.ready.store(true, Ordering::SeqCst);
    let report = finish(&lib);
    assert_eq!((report.resumed, report.completed), (1, 1));
    assert_eq!(lib.counts(), (0, 1));
}

/// DEC-171 (3): the lock built for the index of a row this build cannot
/// read is that row's; "Finish transfers" never gives it to another row.
#[test]
fn finish_leaves_the_lock_of_a_row_this_build_cannot_read() {
    let f = fixture(false);
    let lib = f.fake();
    let mut row = core_row(PLAIN);
    row.identity_index = Some(1);
    row.funding = r#"{"v":2,"kind":"core_balance","lock_duffs":3000000}"#.into();
    row.phase = Phase::KeysPrepared.as_str().into();
    let draft = f.insert(row);
    lib.lock_at(1, LockStatus::ChainLocked);
    let report = f
        .engine
        .block_on(registration::finish(
            &f.session,
            f.wallet,
            &*lib,
            f.grant(COIN, 10 * COIN * 1000, Credential::None),
        ))
        .unwrap();
    assert_eq!(report.resumed, 0, "{report:?}");
    assert_eq!(f.rows().len(), 1);
    assert_eq!(lib.counts(), (0, 0));
    assert!(f.status(&lib, draft).funds_committed);
}

/// R1-04/R1-06: a profile this build cannot read stops the row before
/// anything is funded, and the row is kept for the build that can.
#[test]
fn newer_profile_is_refused_before_funding() {
    let f = fixture(false);
    let lib = f.fake();
    let mut row = core_row(PLAIN);
    row.initial_profile = Some(r#"{"v":2,"display_name":"Alice"}"#.into());
    let draft = f.insert(row);
    f.drive(&lib, draft, Some(f.lease()), false);
    assert_eq!(lib.counts(), (0, 0));
    let status = f.status(&lib, draft);
    assert_eq!(status.phase, RegistrationPhase::Failed);
    let failure = status.failure.unwrap();
    assert_eq!(
        (failure.code.as_str(), failure.retryable),
        ("registration.unsupported", false)
    );
    assert!(!status.funds_committed);
    assert_eq!(f.row(draft).phase, Phase::Draft.as_str(), "nothing written");
    assert!(f.discard(&lib, draft).is_err());
    assert_eq!(f.rows().len(), 1);
}

/// R1-03: a `KeysPrepared` row whose own lock the tap recorded is funded;
/// resume takes it to the end, and so does "Finish transfers" once it
/// failed with the broadcast unknown.
#[test]
fn keys_prepared_row_with_own_outpoint_is_recovered() {
    let f = fixture(false);
    let w = f.wallet.to_string();
    let lib = f.fake();
    let outpoint = lib.lock_at(1, LockStatus::ChainLocked);
    let mut row = core_row(PLAIN);
    row.identity_index = Some(1);
    row.phase = Phase::KeysPrepared.as_str().into();
    let draft = f.insert(row);
    let change = RegistrationChange {
        outpoint: Some(flow::canonical(outpoint)),
        ..Default::default()
    };
    f.appdb()
        .update_registration(
            &w,
            draft,
            0,
            Phase::KeysPrepared.as_str(),
            false,
            &change,
            2,
        )
        .unwrap();
    resume(
        &f,
        &lib,
        draft,
        Some(f.grant(COIN, 10 * COIN * 1000, Credential::None)),
    );
    f.settle(draft);
    assert_eq!(phase(&f.row(draft)), Phase::Done);
    assert_eq!(lib.counts(), (0, 1));

    // The same row failed `broadcast_unknown`: Finish completes it.
    let f = fixture(false);
    let w = f.wallet.to_string();
    let lib = f.fake();
    let outpoint = lib.lock_at(1, LockStatus::ChainLocked);
    let mut row = core_row(PLAIN);
    row.identity_index = Some(1);
    row.phase = Phase::KeysPrepared.as_str().into();
    let draft = f.insert(row);
    let change = RegistrationChange {
        outpoint: Some(flow::canonical(outpoint)),
        failure: Some(Some((flow::broadcast_unknown().into(), false))),
        ..Default::default()
    };
    f.appdb()
        .update_registration(
            &w,
            draft,
            0,
            Phase::KeysPrepared.as_str(),
            false,
            &change,
            2,
        )
        .unwrap();
    let report = f
        .engine
        .block_on(registration::finish(
            &f.session,
            f.wallet,
            &*lib,
            f.grant(COIN, 10 * COIN * 1000, Credential::None),
        ))
        .unwrap();
    assert_eq!((report.resumed, report.completed), (1, 1), "{report:?}");
    assert_eq!(phase(&f.row(draft)), Phase::Done);
    assert_eq!(f.rows().len(), 1, "no row imported for its own lock");
    assert_eq!(lib.counts(), (0, 1));
}

/// R1-05: an identity at the row's index is the row's only through its own
/// lock; one a finished row holds sends the restored row to a new index.
#[test]
fn completed_holder_does_not_steal_restored_flow_identity() {
    let f = fixture(false);
    let lib = f.fake();
    let lock = lib.lock_at(0, LockStatus::Consumed);
    let id = flow::b58(&flow::identity_for(lock));
    lib.w().identities.push((0, id.clone()));
    let mut holder = core_row("");
    holder.identity_index = Some(0);
    holder.identity = Some(id.clone());
    holder.initial_profile = None;
    holder.phase = Phase::Done.as_str().into();
    f.appdb()
        .adopt_registration_lock(&f.wallet.to_string(), &flow::canonical(lock), &holder, 1)
        .unwrap();
    let mut behind = core_row(PLAIN);
    behind.identity_index = Some(0);
    behind.phase = Phase::KeysPrepared.as_str().into();
    let draft = f.insert(behind);
    f.drive(&lib, draft, Some(f.lease()), false);
    let row = f.row(draft);
    assert_eq!(phase(&row), Phase::Done);
    assert_eq!(row.identity_index, Some(1));
    assert_ne!(row.identity, Some(id));
    assert_eq!(lib.counts(), (1, 1));
}

/// R1-01: "Finish transfers" gives a lock rebuilt from the chain a fresh
/// index, never the 0 the rebuild stands in with.
#[test]
fn finish_does_not_reuse_synthetic_recovery_index_zero() {
    let f = fixture(false);
    let lib = f.fake();
    lib.w().identities.push((0, "earlier-identity".into()));
    let lock = lib.lock_at(0, LockStatus::RecoveredFromChain);
    let report = f
        .engine
        .block_on(registration::finish(
            &f.session,
            f.wallet,
            &*lib,
            f.grant(COIN, 10 * COIN * 1000, Credential::None),
        ))
        .unwrap();
    assert_eq!((report.resumed, report.completed), (1, 1), "{report:?}");
    let indexes: BTreeSet<_> = lib.w().identities.iter().map(|(i, _)| *i).collect();
    assert_eq!(indexes, BTreeSet::from([0, 1]));
    let rows = f.rows();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].identity_index, Some(1));
    assert_eq!(flow::outpoint_of(&rows[0]), Some(lock));
}

impl Fixture {
    /// The locks the background check asks Platform about, and the import
    /// of those it proved unused.
    fn import(&self, lib: &Fake, unused: &[OutPoint]) -> Vec<OutPoint> {
        let unused = unused.iter().copied().collect();
        self.engine.block_on(async {
            let free = registration::restored_free(&self.session, self.wallet, lib)
                .await
                .proved;
            registration::import_restored(&self.session, self.wallet, lib, &unused).await;
            free
        })
    }
}

/// A registration an earlier install left unfinished: once Platform's proved
/// state shows its lock unused, the wallet lists a registration to continue,
/// and continuing it creates the identity from that lock, paying nothing.
#[test]
fn a_restored_registration_platform_never_took_is_listed_and_continued() {
    let f = fixture(false);
    let lib = f.fake();
    let unused = lib.lock_at(0, LockStatus::RecoveredFromChain);
    // The catch-up fetched this one's proof.
    let unknown = lib.lock_at(1, LockStatus::ChainLocked);
    // Another device is registering with this one.
    lib.lock_at(2, LockStatus::Broadcast);
    assert_eq!(f.import(&lib, &[]), [unused, unknown]);
    assert!(f.rows().is_empty(), "not known to be unused");

    f.import(&lib, &[unused]);
    let rows = f.rows();
    assert_eq!(rows.len(), 1);
    assert_eq!(flow::outpoint_of(&rows[0]), Some(unused));
    let status = f.status(&lib, rows[0].id);
    assert!(status.identity_only && status.funds_committed && !status.running);
    assert_eq!(status.waiting, Some(RegistrationWait::Authorize));
    assert_eq!(lib.counts(), (0, 0), "nothing signed or sent");
    // Listed: neither asked about nor imported again.
    assert_eq!(f.import(&lib, &[unused]), [unknown]);
    assert_eq!(f.rows().len(), 1);

    let grant = f.grant(COIN, 10 * COIN * 1000, Credential::None);
    resume(&f, &lib, rows[0].id, Some(grant));
    f.settle(rows[0].id);
    assert_eq!(phase(&f.row(rows[0].id)), Phase::Done);
    assert_eq!(lib.counts(), (0, 1), "created from the lock it had");
}

/// A lock too small to pay for an identity gets no row: the row could never
/// finish, and no other registration could start.
#[test]
fn a_restored_registration_too_small_for_an_identity_is_not_listed() {
    let f = fixture(false);
    let lib = f.fake();
    let version = PlatformVersion::latest();
    let keys = super::keys_policy::registration_specs().len();
    let least = super::credit_costs::registration_floor_duffs(version, keys).unwrap();
    assert!((200_000..flow::LOCK_DUFFS).contains(&least), "{least}");
    let small = lib.lock_at(0, LockStatus::RecoveredFromChain);
    let enough = lib.lock_at(1, LockStatus::RecoveredFromChain);
    for (at, amount) in [(small, 200_000 - 1), (enough, least)] {
        let mut w = lib.w();
        (w.locks.iter_mut().find(|l| l.outpoint == at).unwrap()).amount = amount;
    }
    assert_eq!(f.import(&lib, &[small, enough]), [enough]);
    let rows = f.rows();
    assert_eq!(rows.len(), 1);
    assert_eq!(flow::outpoint_of(&rows[0]), Some(enough));
}

/// A registration whose lock has no proof yet, one the scan saw before its
/// ChainLock or another device's under way, is waited for, not listed.
#[test]
fn a_restored_registration_waits_for_its_proof() {
    let f = fixture(false);
    let lib = f.fake();
    let lock = lib.lock_at(0, LockStatus::Broadcast);
    let restored = || (f.engine).block_on(registration::restored_free(&f.session, f.wallet, &*lib));
    assert!(restored().waiting && restored().proved.is_empty());
    f.import(&lib, &[lock]);
    assert!(f.rows().is_empty());
    lib.set_status(lock, LockStatus::RecoveredFromChain);
    assert!(!restored().waiting);
    assert_eq!(restored().proved, [lock]);
}

/// A wallet with an identity gets no registration it did not ask for: the
/// lock stays with "Finish transfers".
#[test]
fn a_restored_registration_waits_for_finish_transfers_beside_an_identity() {
    let f = fixture(false);
    let lib = f.fake();
    lib.w().identities.push((0, "earlier-identity".into()));
    let lock = lib.lock_at(0, LockStatus::RecoveredFromChain);
    assert_eq!(f.import(&lib, &[lock]), [lock]);
    assert!(f.rows().is_empty());
}

/// R1-04: a row this build cannot read with a lock behind it has its funds
/// committed, and is never deleted.
#[test]
fn unknown_funding_with_tracked_lock_still_refuses_discard() {
    let f = fixture(false);
    let lib = f.fake();
    let lock = lib.lock_at(1, LockStatus::ChainLocked);
    let mut row = core_row(PLAIN);
    row.identity_index = Some(1);
    row.funding = r#"{"v":2,"kind":"core_balance","lock_duffs":3000000}"#.into();
    row.phase = Phase::FundingSent.as_str().into();
    let draft = f.insert(row);
    let change = RegistrationChange {
        outpoint: Some(flow::canonical(lock)),
        ..Default::default()
    };
    f.appdb()
        .update_registration(
            &f.wallet.to_string(),
            draft,
            0,
            Phase::FundingSent.as_str(),
            false,
            &change,
            2,
        )
        .unwrap();
    let status = f.status(&lib, draft);
    assert!(status.funds_committed);
    assert_eq!(status.failure.unwrap().code, "registration.unsupported");
    assert!(f.discard(&lib, draft).is_err());
    assert_eq!(f.rows().len(), 1);
}

/// 0.1.x-bal §1: while a replay runs (here one no event announced) a held
/// coin is no `CoinsLocked`: `PwLib::fence` refuses for the replay first.
#[test]
fn a_replay_outranks_a_held_coin() {
    let f = fixture(false);
    let (wallet, outpoint) = f.coin();
    f.engine
        .block_on(f.session.lock_outpoints(f.wallet, vec![outpoint]))
        .unwrap();
    let lib = f.pw_lib(&wallet);
    let checkpoint = |height| {
        (f.engine).block_on(async {
            crate::events::set_checkpoint(&mut lib.wallet.state_mut().await.core_wallet, height)
        })
    };
    checkpoint(1_000);
    (f.session.hub).apply_wallet_event(&platform_wallet::events::WalletEvent::SyncHeightAdvanced {
        wallet_id: f.wallet.0,
        height: 1_000,
    });
    let fence = || f.engine.block_on(lib.fence()).map(drop);
    assert_eq!(fence(), Ok(()));
    checkpoint(500);
    assert_eq!(
        f.engine.block_on(lib.replay_refusal()),
        Some(PlatformError::ContextUnavailable)
    );
    assert_eq!(
        fence(),
        Err(FundError::Refused(PlatformError::ContextUnavailable))
    );
    // A cancelled rescan's hold: refused, not a wait.
    checkpoint(1_000);
    (f.session.hub).update_wallet_state(f.wallet, |s| s.replay_cancelled = Some(500));
    assert_eq!(
        fence(),
        Err(FundError::Refused(PlatformError::RescanInterrupted))
    );
    // A wallet whose repair is not stored: the same, whatever its scan says.
    (f.session.hub).update_wallet_state(f.wallet, |s| s.replay_cancelled = None);
    let live = f.session.live().unwrap();
    (live.store.forks.followed).set_not_taken_back(f.wallet, true);
    assert!(matches!(
        fence(),
        Err(FundError::Refused(PlatformError::Storage { .. }))
    ));
    (live.store.forks.followed).set_not_taken_back(f.wallet, false);
    assert_eq!(fence(), Ok(()));
}

/// A manual lock leaves the coin out of the funding balance.
#[test]
fn real_spendable_excludes_a_manually_locked_coin() {
    let f = fixture(false);
    let (wallet, outpoint) = f.coin();
    f.engine
        .block_on(f.session.lock_outpoints(f.wallet, vec![outpoint]))
        .unwrap();
    let lib = Arc::new(f.pw_lib(&wallet));
    let spendable = f.engine.block_on(lib.spendable()).unwrap();
    assert_eq!((spendable.duffs, spendable.protected), (0, 0));

    // No Platform here: the search before a first identity was just done.
    f.session.platform.identity_checks.note_search(f.wallet);
    let started = f.engine.block_on(registration::start(
        &f.session,
        f.wallet,
        Arc::clone(&lib),
        request(PLAIN),
        f.grant(COIN, 10 * COIN * 1000, Credential::None),
    ));
    assert_eq!(
        started.unwrap_err().code(),
        "registration.funding_insufficient"
    );
    assert!(f.rows().is_empty());

    // Without the fence, the offline builder selects the coin.
    let lease = f.lease();
    let signer = lease.uncounted_funding_signer().unwrap();
    let (tx, _) = f
        .engine
        .block_on(wallet.asset_locks().build_asset_lock_transaction(
            flow::LOCK_DUFFS,
            0,
            platform_wallet::AssetLockFundingType::IdentityRegistration,
            0,
            &signer,
        ))
        .unwrap();
    assert!(tx.input.iter().any(|i| i.previous_output == outpoint));
}

/// Sol r2 R2-02 (DEC-173 (2)): a lock whose index the library lost, which a
/// row this build cannot read and with no outpoint may own, is no other
/// row's. "Finish transfers" imports none and runs none, and the unreadable
/// row's funds count as committed until positive evidence settles it.
#[test]
fn an_unreadable_row_parks_a_lock_whose_index_was_lost() {
    let f = fixture(false);
    let lib = f.fake();
    let mut row = core_row(PLAIN);
    row.identity_index = Some(7);
    row.phase = Phase::KeysPrepared.as_str().into();
    row.funding = r#"{"v":2,"kind":"core_balance","lock_duffs":3000000}"#.into();
    let draft = f.insert(row);
    lib.lock_at(0, LockStatus::RecoveredFromChain);
    let report = f
        .engine
        .block_on(registration::finish(
            &f.session,
            f.wallet,
            &*lib,
            f.grant(COIN, 10 * COIN * 1000, Credential::None),
        ))
        .unwrap();
    assert_eq!(
        lib.counts(),
        (0, 0),
        "Finish took the possibly unread row's lock"
    );
    assert_eq!((f.rows().len(), report.completed), (1, 0));
    assert!(f.status(&lib, draft).funds_committed);
}

/// Polls `fut` once: a claim sends its job to the actor on its first poll.
async fn send_once<F: Future + Unpin>(fut: &mut F) {
    std::future::poll_fn(|cx| {
        assert!(Pin::new(&mut *fut).poll(cx).is_pending());
        Poll::Ready(())
    })
    .await;
}

/// Sol r2 R2-01 (DEC-173 (1)): claims run on the wallet's actor in the
/// order they were sent, so a claim sent before its wallet was unloaded
/// and still queued behind it cannot raise the row past the claim sent
/// after: the retired claim's run stops at once, writing nothing, and the
/// reopened one runs to the end.
#[test]
fn a_retired_claim_cannot_invalidate_the_reopened_owner() {
    let f = fixture(false);
    let lib = f.fake();
    let draft = f.insert(core_row(PLAIN));
    let key = (f.wallet, draft);
    let (retired, reopened) = f.engine.block_on(async {
        let flows = &f.session.platform.registrations;
        // Hold the actor so both claims queue behind the unload.
        let (open, gate) = std::sync::mpsc::channel::<()>();
        let mut held = Box::pin(flow::rows_op(&f.session, f.wallet, move |_, _| {
            let _ = gate.recv();
            Ok(())
        }));
        send_once(&mut held).await;
        let mut retired = Box::pin(flows.claim(&f.session, key));
        send_once(&mut retired).await;
        flows.forget_wallet(f.wallet);
        let mut reopened = Box::pin(flows.claim(&f.session, key));
        send_once(&mut reopened).await;
        open.send(()).unwrap();
        held.await.unwrap();
        (retired.await, reopened.await)
    });
    let (retired, reopened) = (retired.unwrap().unwrap(), reopened.unwrap().unwrap());
    assert!(reopened.owner() > retired.owner());
    assert_eq!(f.row(draft).owner, reopened.owner());
    f.run_claim(&lib, &retired);
    let row = f.row(draft);
    assert_eq!((phase(&row), row.owner), (Phase::Draft, reopened.owner()));
    f.run_claim(&lib, &reopened);
    assert_eq!(phase(&f.row(draft)), Phase::Done);
}

/// DEC-173 (1): a run whose generation was lost (the row claimed again)
/// stops at the funding gate instead of stepping again: it funds nothing
/// and the row keeps its phase.
#[test]
fn a_run_that_lost_its_generation_stops_before_funding() {
    let f = fixture(false);
    let lib = f.fake();
    let mut row = core_row(PLAIN);
    row.identity_index = Some(1);
    row.phase = Phase::KeysPrepared.as_str().into();
    let draft = f.insert(row);
    let claim = f.claim(draft);
    let raised = f
        .appdb()
        .claim_registration(&f.wallet.to_string(), draft)
        .unwrap();
    assert!(raised > Some(claim.owner()));
    f.run_claim(&lib, &claim);
    assert_eq!(lib.counts(), (0, 0));
    assert_eq!(phase(&f.row(draft)), Phase::KeysPrepared);
}

/// Sol r2 R2-03 (DEC-173 (1)): the tap's evidence is read and written in
/// one job of the actor, under the owner it read, so an index reassignment
/// sent while it runs waits for it, and then finds the row moved: the row
/// never carries one index with the lock funded for another.
#[test]
fn tap_evidence_cannot_land_inside_an_index_reassignment() {
    let f = fixture(false);
    let mut row = core_row(PLAIN);
    row.identity_index = Some(7);
    row.phase = Phase::KeysPrepared.as_str().into();
    let draft = f.insert(row);
    let flows = Arc::clone(&f.session.platform.registrations);
    let claim = f.claim(draft);
    let lock = OutPoint::new(Txid::from_byte_array([0xab; 32]), 0);
    let (paused, on_pause) = std::sync::mpsc::channel();
    let (go, on_go) = std::sync::mpsc::channel();
    *flow::NOTE_PAUSE.lock().unwrap() = Some((lock, paused, on_go));
    let tap = {
        let (flows, appdb, leases, wallet) = (
            Arc::clone(&flows),
            f.appdb(),
            Arc::clone(&f.session.leases),
            f.wallet,
        );
        std::thread::spawn(move || {
            flow::lock_tracked(&flows, &appdb, &leases, wallet, tapped(lock, Some(7)))
        })
    };
    on_pause.recv().unwrap();
    // The claim's reassignment (`assign_index`), from its read of the row.
    let (session, wallet, owner) = (Arc::clone(&f.session), f.wallet, claim.owner());
    let reassign = f.session.rt.spawn(async move {
        flow::rows_op(&session, wallet, move |db, _| {
            let change = RegistrationChange {
                identity_index: Some(8),
                ..Default::default()
            };
            let w = wallet.to_string();
            db.update_registration(
                &w,
                draft,
                owner,
                Phase::KeysPrepared.as_str(),
                false,
                &change,
                3,
            )
        })
        .await
    });
    std::thread::sleep(Duration::from_millis(300));
    assert!(!reassign.is_finished(), "a write ran inside the tap's job");
    go.send(()).unwrap();
    assert_eq!(tap.join().unwrap().unwrap(), Some(draft));
    let written = f.engine.block_on(reassign).unwrap().unwrap();
    assert_eq!(written, dw_appdb::RegistrationUpdate::Stale);
    let row = f.row(draft);
    assert_eq!(
        (
            row.identity_index,
            row.asset_lock_outpoint.clone(),
            phase(&row)
        ),
        (
            Some(7),
            Some(flow::canonical(lock).as_str().to_owned()),
            Phase::FundingSent
        )
    );
}

/// Builds the registration lock of `index` offline (nothing is sent),
/// signed by `permit`'s funding signer, tracks it as built in the wallet's
/// state and reports it through the session's tap (P2b's provenance check,
/// then the record), as the library does; returns the lock and its inputs.
async fn build_and_track(
    f: &Fixture,
    wallet: &platform_wallet::PlatformWallet,
    index: u32,
    permit: &CallPermit,
) -> (OutPoint, Vec<OutPoint>) {
    let signer = permit.funding_signer().unwrap();
    let (tx, _) = wallet
        .asset_locks()
        .build_asset_lock_transaction(
            flow::LOCK_DUFFS,
            0,
            platform_wallet::AssetLockFundingType::IdentityRegistration,
            index,
            &signer,
        )
        .await
        .unwrap();
    let inputs: Vec<OutPoint> = tx.input.iter().map(|i| i.previous_output).collect();
    let lock = OutPoint::new(tx.txid(), 0);
    let tracked = platform_wallet::TrackedAssetLock {
        operation_id: None,
        shielded_recipient: None,
        identity_recipient: None,
        minimum_recipient_credits: None,
        platform_address_recipients: None,
        out_point: lock,
        transaction: tx,
        account_index: 0,
        funding_type: platform_wallet::AssetLockFundingType::IdentityRegistration,
        identity_index: index,
        amount: flow::LOCK_DUFFS,
        status: platform_wallet::AssetLockStatus::Built,
        proof: None,
    };
    let classified = lock_changes(&tracked);
    wallet
        .state_mut()
        .await
        .tracked_asset_locks
        .insert(lock, tracked);
    let tap = &f.session.live().unwrap().tap;
    tap.note_signed(f.wallet, &classified);
    tap.record(f.wallet, tap.epoch(f.wallet), classified, &NoTimes);
    (lock, inputs)
}

/// The tap's classification of a changeset that stores `tracked`.
fn lock_changes(tracked: &platform_wallet::TrackedAssetLock) -> super::journal::Classified {
    let entry = platform_wallet::changeset::AssetLockEntry::from(tracked);
    let changes = platform_wallet::changeset::PlatformWalletChangeSet {
        asset_locks: Some(platform_wallet::changeset::AssetLockChangeSet {
            asset_locks: [(tracked.out_point, entry)].into(),
            removed: Default::default(),
        }),
        ..Default::default()
    };
    super::journal::classify(&changes).unwrap()
}

/// A `KeysPrepared` registration row at `index`, whose funding step P2b's
/// permit names (its draft key).
fn prepared(f: &Fixture, index: u32) -> i64 {
    let mut row = core_row(PLAIN);
    row.identity_index = Some(index);
    row.phase = Phase::KeysPrepared.as_str().into();
    f.insert(row)
}

/// The funding permit of `draft` at `index` that the funding step takes
/// through `lib` (`PwLib`): the coin check, and the fence it keeps.
async fn permit(
    lib: &flow::PwLib,
    lease: &Lease,
    draft: i64,
    index: u32,
) -> Result<CallPermit, FundError> {
    let key = super::lease::DraftKey::registration(draft, index).key;
    lib.funding_permit(lease, flow::funding_step(draft), key, flow::LOCK_DUFFS)
        .await
}

/// Whether `coin` reads reserved in the wallet's coin view.
fn reads_reserved(f: &Fixture, coin: OutPoint) -> bool {
    f.engine.block_on(async {
        let fence = f.session.coin_fence(f.wallet).await.unwrap();
        let coins = f.session.fenced_coins(&fence).await.unwrap();
        coins
            .coins
            .iter()
            .any(|c| c.utxo.outpoint == coin && c.reserved)
    })
}

/// Sol r2 R2-04 (DEC-173 (3)): a funding's coin check and the library's
/// selection and signing run under the wallet's coin fence, so "Lock
/// unspent" completes before the check (and the coin is left out) or
/// after the lock is built, never between them. The fence comes down when
/// the built lock is tracked, its inputs then reading reserved.
#[test]
fn a_coin_lock_waits_for_the_funding_it_did_not_precede() {
    let f = fixture(false);
    let (wallet, coin) = f.coin();
    let lib = f.pw_lib(&wallet);
    let lease = f.lease();
    let draft = prepared(&f, 1);
    let locked = Arc::new(AtomicBool::new(false));
    let (inputs, locked_inside, locked_after_tracking) = f.engine.block_on(async {
        let locker = {
            let (session, locked, w) = (Arc::clone(&f.session), Arc::clone(&locked), f.wallet);
            async move {
                session.lock_outpoints(w, vec![coin]).await.unwrap();
                locked.store(true, Ordering::SeqCst);
            }
        };
        let call = permit(&lib, &lease, draft, 1).await.unwrap();
        // "Lock unspent" after the check, while the coins are selected and
        // signed.
        let locking = tokio::spawn(locker);
        // The locker waits for the fence the call's permit holds.
        until(|| f.session.coin_fences.users(f.wallet) >= 2).await;
        assert_eq!(f.session.coin_fences.users(f.wallet), 2);
        tokio::time::sleep(Duration::from_millis(100)).await;
        let inside = locked.load(Ordering::SeqCst);
        let (_, inputs) = build_and_track(&f, &wallet, 1, &call).await;
        // The broadcast and the proof wait run unfenced.
        until(|| locked.load(Ordering::SeqCst)).await;
        let after = locked.load(Ordering::SeqCst);
        call.finish(true);
        locking.await.unwrap();
        (inputs, inside, after)
    });
    assert!(
        !locked_inside,
        "lock_outpoints completed inside the funding's fence"
    );
    assert!(
        locked_after_tracking,
        "the fence outlived the built lock's tracking"
    );
    // Selected before the lock, and reserved from the build on.
    assert!(inputs.contains(&coin));
    assert!(reads_reserved(&f, coin));
    // The next funding can proceed with this input reserved.
    let refused = f.engine.block_on(lib.fence()).map(drop);
    assert_eq!(refused, Ok(()));
}

/// How a funding's fence ends.
#[derive(Debug, Clone, Copy, PartialEq)]
enum FenceEnd {
    /// The lock is signed and tracked, its call still running.
    Signed,
    BuildFails,
    /// The call is dropped before it built anything.
    Dropped,
    /// The app locks during the build.
    AppLocked,
}

/// A lock keeps the coins it doesn't take locked while it is built. The shown
/// balance stays whole meanwhile; what arrived counts as soon as the fence
/// ends, however it does, with no further event.
#[test]
fn a_payment_heard_during_a_build_counts_once_the_fence_ends() {
    use FenceEnd::{AppLocked, BuildFails, Dropped, Signed};
    for end in [Signed, BuildFails, Dropped, AppLocked] {
        heard_during_a_build(end);
    }
}

fn heard_during_a_build(end: FenceEnd) {
    use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;
    use platform_wallet::key_wallet_manager::WalletInterface;
    const ARRIVES: u64 = 10_000_000;
    const KIND: platform_wallet::AssetLockFundingType =
        platform_wallet::AssetLockFundingType::IdentityRegistration;
    let f = fixture(true);
    let (wallet, _) = f.coin();
    f.coin_at(1);
    f.coin_at(2);
    let lib = f.pw_lib(&wallet);
    let lease = f.lease();
    let draft = prepared(&f, 1);
    let shown = || {
        let b = f.session.hub.wallet_state(&f.wallet).unwrap().balances();
        (b.confirmed, b.unconfirmed, b.locked)
    };
    f.engine.block_on(async {
        let wm = f.session.manager().unwrap().wallet_manager_arc();
        (wm.write().await.get_wallet_info_mut(&f.wallet.0).unwrap())
            .core_wallet
            .update_balance();
        f.session.reread_balances(f.wallet).await;
        assert_eq!(shown(), (3 * COIN, 0, 0));
        let to = (wallet.core().next_receive_address_for_account(0).await).unwrap();
        let arrival = dashcore::Transaction {
            version: 2,
            lock_time: 0,
            input: vec![dashcore::TxIn {
                previous_output: OutPoint::new(Txid::from_byte_array([0xed; 32]), 0),
                ..Default::default()
            }],
            output: vec![dashcore::TxOut {
                value: ARRIVES,
                script_pubkey: to.script_pubkey(),
            }],
            special_transaction_payload: None,
        };
        let mut events = wm.read().await.subscribe_events();

        let call = permit(&lib, &lease, draft, 1).await.unwrap();
        (wm.write().await)
            .process_mempool_transaction(&arrival, None)
            .await;
        {
            let wm = wm.read().await;
            let core = &wm.get_wallet_info(&f.wallet.0).unwrap().core_wallet;
            assert_eq!(core.balance().locked(), 2 * COIN, "{end:?}");
        }
        (f.session.hub).apply_wallet_event(&events.try_recv().unwrap());
        f.session.reread_balances(f.wallet).await;
        assert_eq!(shown(), (3 * COIN, 0, 0), "{end:?}: held");

        let mut running = None;
        match end {
            FenceEnd::Signed => {
                build_and_track(&f, &wallet, 1, &call).await;
                running = Some(call);
            }
            FenceEnd::BuildFails => {
                let refused = lib.fund_lock(KIND, 2 * COIN, 1, &call).await;
                let insufficient = matches!(refused, Err(FundError::Insufficient { .. }));
                assert!(insufficient, "{refused:?}");
                call.finish(false);
            }
            FenceEnd::Dropped => drop(call),
            FenceEnd::AppLocked => {
                f.session.vault().lock();
                let refused = lib.fund_lock(KIND, flow::LOCK_DUFFS, 1, &call).await;
                assert!(refused.is_err());
                assert_eq!(call.signatures().released(), 0);
                call.finish(false);
            }
        }
        until(|| shown().1 == ARRIVES).await;
        assert_eq!(shown(), (3 * COIN, ARRIVES, 0), "{end:?}");
        drop(running);
    });
}

/// DEC-173 (3) on E0-04 §2a.6's coin view: a built lock's inputs read
/// reserved while the library tracks the lock, so no engine build spends
/// them. The funding fence leaves these inputs out of selection.
/// Once the library untracks the lock (positively not sent) they are free,
/// with no reservation of the engine's to clean up.
#[test]
fn a_built_lock_keeps_its_inputs_from_other_spends() {
    let f = fixture(false);
    let (wallet, coin) = f.coin();
    let lib = f.pw_lib(&wallet);
    let lease = f.lease();
    let draft = prepared(&f, 1);
    let (lock, inputs) = f.engine.block_on(async {
        let call = permit(&lib, &lease, draft, 1).await.unwrap();
        let built = build_and_track(&f, &wallet, 1, &call).await;
        call.finish(true);
        built
    });
    assert!(inputs.contains(&coin));
    assert!(reads_reserved(&f, coin));
    assert!(f.session.spends.snapshot(&f.wallet).is_empty());
    assert_eq!(f.engine.block_on(lib.fence()).map(drop), Ok(()));
    f.engine.block_on(async {
        wallet.state_mut().await.tracked_asset_locks.remove(&lock);
    });
    assert!(!reads_reserved(&f, coin));
}

/// `lock`, tracked as built, spending `coin`.
fn built_lock(lock: OutPoint, coin: OutPoint) -> platform_wallet::TrackedAssetLock {
    let transaction = dashcore::Transaction {
        version: 3,
        lock_time: 0,
        input: vec![dashcore::TxIn {
            previous_output: coin,
            ..Default::default()
        }],
        output: Vec::new(),
        special_transaction_payload: None,
    };
    platform_wallet::TrackedAssetLock {
        operation_id: None,
        shielded_recipient: None,
        identity_recipient: None,
        minimum_recipient_credits: None,
        platform_address_recipients: None,
        out_point: lock,
        transaction,
        account_index: 0,
        funding_type: platform_wallet::AssetLockFundingType::IdentityRegistration,
        identity_index: 1,
        amount: flow::LOCK_DUFFS,
        status: platform_wallet::AssetLockStatus::Built,
        proof: None,
    }
}

/// Funds `lock` from `coin` as the library does up to the tap, offline: the
/// lock tracked as built in the wallet, then reported by the tap.
fn track_built(
    f: &Fixture,
    wallet: &Arc<platform_wallet::PlatformWallet>,
    lock: OutPoint,
    coin: OutPoint,
) {
    f.engine.block_on(async {
        // As the library tracks the lock it built, before the tap.
        wallet
            .state_mut()
            .await
            .tracked_asset_locks
            .insert(lock, built_lock(lock, coin));
        let flows = &f.session.platform.registrations;
        flow::lock_tracked(
            flows,
            &f.appdb(),
            &f.session.leases,
            f.wallet,
            tapped(lock, Some(1)),
        )
        .unwrap();
    });
}

/// The tap reports no block or name times.
struct NoTimes;

impl super::journal::Times for NoTimes {
    fn block_time(&self, _: WalletId, _: &Txid) -> Option<u32> {
        None
    }
    fn name_time(&self, _: WalletId, _: &dpp::prelude::Identifier, _: &str) -> Option<u64> {
        None
    }
}

/// Inside a funding call: the library tracks `tracked` as it does before
/// the tap, a coin reader queues behind the call's fence, and the session's
/// own tap then classifies and records the lock's changeset. Returns the
/// queued reader.
async fn track_and_tap(
    f: &Fixture,
    wallet: &Arc<platform_wallet::PlatformWallet>,
    tracked: platform_wallet::TrackedAssetLock,
) -> tokio::task::JoinHandle<Result<crate::coins::CoinSnapshot, crate::EngineError>> {
    let lock = tracked.out_point;
    let classified = lock_changes(&tracked);
    wallet
        .state_mut()
        .await
        .tracked_asset_locks
        .insert(lock, tracked);
    let (session, id) = (Arc::clone(&f.session), f.wallet);
    let reader = tokio::spawn(async move {
        let fence = session.coin_fence(id).await?;
        session.fenced_coins(&fence).await
    });
    until(|| f.session.coin_fences.users(f.wallet) >= 2).await;
    assert!(!reader.is_finished());
    let tap = f.session.live().unwrap().tap;
    tap.record(f.wallet, tap.epoch(f.wallet), classified, &NoTimes);
    reader
}

/// Sol r5 N1, the whole path on P2b's permit: a lock the funding call
/// signed, reported through the session's tap (classify, record, P2b's
/// `note_tracked`, `lock_tracked`), releases the call's fence while the call
/// still runs, so a queued coin reader completes and reads the lock's input
/// reserved by the library, not by a stored claim; the row is claimed and
/// funding-sent with the lock.
#[test]
fn a_tapped_built_lock_frees_the_fence_before_its_call_returns() {
    let f = fixture(false);
    let (wallet, coin) = f.coin();
    let lib = f.pw_lib(&wallet);
    let lease = f.lease();
    let draft = prepared(&f, 0);
    let claim = f.claim(draft);
    let lock = OutPoint::new(Txid::from_byte_array([0xe3; 32]), 0);
    f.engine.block_on(async {
        let call = permit(&lib, &lease, draft, 0).await.unwrap();
        // The call's funding signer released a signature.
        call.note_signed([0xe3; 32]);
        // The persister's `note_signed` records it as the step's own
        // before the store (§2a.6): the tap gives a calling row only its
        // own lock (DP1-02 §3.4).
        f.session.leases.record_signed_locks(
            f.wallet,
            &[StoredLock {
                txid: lock.txid,
                inputs: vec![coin],
                sighashes: Some(vec![[0xe3; 32]]),
                built: true,
            }],
        );
        let mut tracked = built_lock(lock, coin);
        tracked.identity_index = 0;
        let reader = track_and_tap(&f, &wallet, tracked).await;
        // Still inside the call: only the tap can have let it through.
        let read = tokio::time::timeout(Duration::from_secs(30), reader)
            .await
            .expect("the tap released the fence")
            .unwrap()
            .unwrap();
        assert!(read.coins[0].reserved && read.coins[0].lock_input);
        assert!(f.session.spends.snapshot(&f.wallet).is_empty());
        let row = f.row(draft);
        assert_eq!(row.owner, claim.owner());
        assert_eq!(phase(&row), Phase::FundingSent);
        assert_eq!(
            row.asset_lock_outpoint.as_deref(),
            Some(flow::canonical(lock).as_str())
        );
        call.finish(true);
    });
}

/// Sol r5 N1, the control: a lock tapped before the call released any
/// signature is not the call's (P2b's `note_tracked`), so it does not
/// release the fence, and the queued reader waits for the call to return.
#[test]
fn an_unsigned_calls_tapped_lock_keeps_the_fence_until_it_returns() {
    let f = fixture(false);
    let (wallet, coin) = f.coin();
    let lib = f.pw_lib(&wallet);
    let lease = f.lease();
    let draft = prepared(&f, 1);
    let lock = OutPoint::new(Txid::from_byte_array([0xe5; 32]), 0);
    f.engine.block_on(async {
        let call = permit(&lib, &lease, draft, 1).await.unwrap();
        let mut reader = track_and_tap(&f, &wallet, built_lock(lock, coin)).await;
        let early = tokio::time::timeout(Duration::from_millis(200), &mut reader).await;
        assert!(early.is_err(), "the fence came down before a signature");
        call.finish(false);
        let read = tokio::time::timeout(Duration::from_secs(30), reader)
            .await
            .expect("the call's return released the fence")
            .unwrap()
            .unwrap();
        assert!(read.coins[0].reserved && read.coins[0].lock_input);
    });
}

/// Sol r3 R3-01: a built lock's inputs read reserved only while the library
/// tracks it (the coin view derives them, E0-04 §2a.6), and hold no funding
/// back; once it stops (a later rejection, a sweep) nothing stale is left,
/// so the ordinary `start` gate does not refuse on its own funding's lock.
#[test]
fn an_untracked_locks_reservation_does_not_block_the_next_start() {
    let f = fixture(false);
    let (wallet, coin) = f.coin();
    let lib = f.pw_lib(&wallet);
    let lock = OutPoint::new(Txid::from_byte_array([0xda; 32]), 0);
    track_built(&f, &wallet, lock, coin);
    // Tracked: the coin reads reserved, the library's own reservation.
    let held = f.engine.block_on(lib.spendable()).unwrap();
    assert_eq!(held.protected, 0);
    assert!(reads_reserved(&f, coin));
    // The library drops the lock, as a later definite rejection does.
    untrack(&f, &wallet, lock);
    assert!(!reads_reserved(&f, coin));
    // No Platform here: the search before a first identity was just done.
    f.session.platform.identity_checks.note_search(f.wallet);
    let grant = f.grant(COIN, 10 * COIN * 1000, Credential::None);
    let started = f.engine.block_on(registration::start(
        &f.session,
        f.wallet,
        Arc::new(f.pw_lib(&wallet)),
        request(PLAIN),
        grant,
    ));
    assert!(
        !matches!(started, Err(RegistrationError::CoinsLocked)),
        "the stale reservation refused the next start: {started:?}"
    );
    assert_eq!(f.rows().len(), 1);
}

/// R3-01, DEC-179: the lock's untracking frees its inputs and no other
/// operation's reservation, of another coin or of the same one.
#[test]
fn an_untracked_lock_frees_its_inputs_and_no_other_reservation() {
    let f = fixture(false);
    let (wallet, coin) = f.coin();
    let (_, other) = f.coin_at(1);
    let lock = OutPoint::new(Txid::from_byte_array([0xdb; 32]), 0);
    track_built(&f, &wallet, lock, coin);
    let mixing = SpendOwner::mixing_session();
    f.session.spends.reserve(f.wallet, mixing, [other]);
    // A CoinJoin session that chose the lock's coin before the fence (it
    // reserves outside the fence) claims it too.
    f.session.spends.reserve(f.wallet, mixing, [coin]);
    untrack(&f, &wallet, lock);
    assert!(
        reads_reserved(&f, coin),
        "the session's claim went with the lock"
    );
    assert!(reads_reserved(&f, other));
    f.session.spends.release(&f.wallet, mixing);
    assert!(!reads_reserved(&f, coin) && !reads_reserved(&f, other));
}

/// The library drops `lock` (a later definite rejection).
fn untrack(f: &Fixture, wallet: &Arc<platform_wallet::PlatformWallet>, lock: OutPoint) {
    f.engine.block_on(async {
        wallet.state_mut().await.tracked_asset_locks.remove(&lock);
    });
}

/// Sol r4 R4-01, DEC-179: a prepared send holding the same coin as a built
/// lock the library later drops keeps its reservation through the lock's
/// untracking, until the send itself releases it. (Sol's probe reaches the
/// two by pausing the send's selection before the funding's fence; here the
/// send is prepared first and the library then tracks a lock of its coin.)
#[test]
fn a_prepared_send_keeps_its_coin_through_a_locks_untracking() {
    let f = fixture(false);
    let (wallet, coin) = f.coin();
    let draft = f.session.new_tx_draft(f.wallet).unwrap();
    draft
        .set_source(crate::send::CoinSource::Outpoints(vec![coin]))
        .unwrap();
    draft
        .set_recipients(vec![crate::send::Recipient {
            address: "yQWsoTNJq59DqBg4Z2Qup3k3qchPaWz29n".into(),
            amount: 10_000_000,
            subtract_fee_from_amount: false,
            label: None,
            message: None,
        }])
        .unwrap();
    let grant = f
        .session
        .vault()
        .authorize(
            GrantPurpose::Spend { max_duffs: COIN },
            Some(&f.wallet.0),
            Credential::None,
        )
        .unwrap()
        .id;
    let prepared = f.engine.block_on(draft.prepare(grant)).unwrap();
    let raw = prepared.raw().unwrap();
    let tx: dashcore::Transaction = dashcore::consensus::deserialize(&raw).unwrap();
    assert!(tx.input.iter().any(|i| i.previous_output == coin));
    let lock = OutPoint::new(Txid::from_byte_array([0xd6; 32]), 0);
    f.engine.block_on(async {
        wallet
            .state_mut()
            .await
            .tracked_asset_locks
            .insert(lock, built_lock(lock, coin));
    });
    untrack(&f, &wallet, lock);
    assert!(
        reads_reserved(&f, coin),
        "the lock's untracking freed the prepared send's coin"
    );
    // The send's own release frees it, in the task its drop spawned.
    drop(prepared);
    eventually("the send's release frees the coin", || {
        !reads_reserved(&f, coin)
    });
}

/// DEC-173 (2), DEC-171 (2): a lock is a row's by its index, so a known
/// index's lock is not parked for a row this build cannot read that has no
/// index: "Finish transfers" imports it, and that row's funds stay
/// uncommitted.
#[test]
fn an_unreadable_row_without_an_index_parks_no_indexed_lock() {
    let f = fixture(false);
    let lib = f.fake();
    let mut row = core_row(PLAIN);
    row.phase = Phase::KeysPrepared.as_str().into();
    row.funding = r#"{"v":2,"kind":"core_balance","lock_duffs":3000000}"#.into();
    let draft = f.insert(row);
    let lock = lib.lock_at(4, LockStatus::ChainLocked);
    f.engine
        .block_on(registration::finish(
            &f.session,
            f.wallet,
            &*lib,
            f.grant(COIN, 10 * COIN * 1000, Credential::None),
        ))
        .unwrap();
    let held = f
        .rows()
        .into_iter()
        .filter(|r| r.id != draft)
        .any(|r| r.asset_lock_outpoint.as_deref() == Some(flow::canonical(lock).as_str()));
    assert!(held, "the indexed lock stayed parked: {:?}", f.rows());
    assert!(!f.status(&lib, draft).funds_committed);
}

/// MJ-1: once the identity exists, a name step that fails for good
/// settles the row: `Done`, the name's failure recorded for the names flow,
/// the profile still published, and no later registration blocked.
#[test]
fn a_failed_name_after_the_identity_settles_the_row() {
    let cases = [
        NameError::Taken,
        NameError::ContestOpen,
        NameError::Locked,
        NameError::Invalid { rules: vec![] },
    ];
    for error in cases {
        let f = fixture(false);
        let lib = f.fake();
        // The name is taken while the flow waits for its proof.
        lib.w().fund_script = Some(FundScript::IsTimeout);
        lib.w().proof_arrives = false;
        let draft = f.insert(core_row(PLAIN));
        f.drive(&lib, draft, Some(f.lease()), false);
        assert_eq!(phase(&f.row(draft)), Phase::ProofWaiting, "{error:?}");
        let code = error.code();
        lib.w().name_error = Some(error);
        lib.w().proof_arrives = true;
        f.drive(&lib, draft, Some(f.lease()), true);
        let row = f.row(draft);
        assert_eq!(
            (phase(&row), row.error.as_deref()),
            (Phase::Done, None),
            "{code}"
        );
        assert_eq!(row.name_error.as_deref(), Some(code));
        assert!(row.identity.is_some());
        assert!(lib.w().names.is_empty());
        assert_eq!(
            lib.w().profiles.len(),
            1,
            "{code}: the profile is published"
        );
        let status = f.status(&lib, draft);
        assert_eq!(status.phase, RegistrationPhase::Done, "{code}");
        assert_eq!(
            (
                status.name_failure.as_deref(),
                status.profile_failure.as_deref()
            ),
            (Some(code), None)
        );
        let start = f.engine.block_on(registration::start(
            &f.session,
            f.wallet,
            Arc::clone(&lib),
            request("erin2"),
            f.grant(COIN, 10 * COIN * 1000, Credential::None),
        ));
        assert!(start.is_ok(), "{code}: {start:?}");
    }
}

/// MJ-1: a profile Platform refuses for good after the identity settles
/// the row too, with the name registered.
#[test]
fn a_failed_profile_after_the_identity_settles_the_row() {
    let f = fixture(false);
    let lib = f.fake();
    lib.w().profile_error = Some(PlatformError::InvalidArgument {
        detail: "display name too long".into(),
    });
    let draft = f.insert(core_row(PLAIN));
    f.drive(&lib, draft, Some(f.lease()), true);
    let row = f.row(draft);
    assert_eq!((phase(&row), row.error.as_deref()), (Phase::Done, None));
    assert_eq!(
        (row.name_error.as_deref(), row.profile_error.as_deref()),
        (None, Some("invalid_argument"))
    );
    assert_eq!(lib.w().names.len(), 1);
    assert!(lib.w().profiles.is_empty());
    let status = f.status(&lib, draft);
    assert_eq!(status.profile_failure.as_deref(), Some("invalid_argument"));
    let start = f.engine.block_on(registration::start(
        &f.session,
        f.wallet,
        Arc::clone(&lib),
        request("erin2"),
        f.grant(COIN, 10 * COIN * 1000, Credential::None),
    ));
    assert!(start.is_ok(), "{start:?}");
}

/// MJ-1: a row an earlier build failed for good after its identity (the
/// wedge) no longer counts as in progress.
#[test]
fn a_failed_row_with_an_identity_is_not_in_progress() {
    let f = fixture(false);
    let lib = f.fake();
    lib.w().identities.push((0, "earlier".into()));
    let mut row = core_row(PLAIN);
    row.identity_index = Some(0);
    row.identity = Some("earlier".into());
    row.phase = Phase::NameRequested.as_str().into();
    let draft = f.insert(row);
    f.appdb()
        .update_registration(
            &f.wallet.to_string(),
            draft,
            0,
            Phase::NameRequested.as_str(),
            false,
            &RegistrationChange {
                failure: Some(Some(("name.taken".into(), false))),
                ..Default::default()
            },
            2,
        )
        .unwrap();
    assert_eq!(f.status(&lib, draft).phase, RegistrationPhase::Failed);
    let start = f.engine.block_on(registration::start(
        &f.session,
        f.wallet,
        Arc::clone(&lib),
        request("erin2"),
        f.grant(COIN, 10 * COIN * 1000, Credential::None),
    ));
    assert!(start.is_ok(), "{start:?}");
    // It holds nothing: discard removes it.
    f.discard(&lib, draft).unwrap();
    assert!(f.rows().iter().all(|r| r.id != draft));
}

/// MN-1: the funding call's own lock reaches its row though its outpoint
/// never did (the tap's write failed), at index 0 too, where the index
/// alone cannot say whose a `Broadcast` lock is; then Finish has nothing
/// left to adopt.
#[test]
fn an_untapped_index_zero_lock_is_its_calls_own() {
    let f = fixture(false);
    let lib = f.fake();
    lib.w().fund_script = Some(FundScript::IsTimeout);
    lib.w().skip_tap = true;
    lib.w().proof_arrives = false;
    let draft = f.insert(core_row(PLAIN));
    f.drive(&lib, draft, Some(f.lease()), false);
    let row = f.row(draft);
    assert_eq!(row.identity_index, Some(0));
    assert_eq!(
        (phase(&row), row.error.as_deref()),
        (Phase::ProofWaiting, None)
    );
    let lock = lib.w().locks[0].outpoint;
    assert_eq!(flow::outpoint_of(&row), Some(lock));
    let report = f
        .engine
        .block_on(registration::finish(
            &f.session,
            f.wallet,
            &*lib,
            f.grant(COIN, 10 * COIN * 1000, Credential::None),
        ))
        .unwrap();
    // The row's own run resumes, still waiting for the ChainLock; no row is
    // made for its lock.
    assert_eq!((report.resumed, report.still_pending), (1, 1), "{report:?}");
    let rows = f.rows();
    assert_eq!(rows.len(), 1);
    assert_eq!(flow::outpoint_of(&rows[0]), Some(lock));
}

/// MN-1 control: at index 1 the index says it as well.
#[test]
fn an_untapped_index_one_lock_is_its_calls_own() {
    let f = fixture(false);
    let lib = f.fake();
    lib.w().fund_script = Some(FundScript::IsTimeout);
    lib.w().skip_tap = true;
    lib.w().proof_arrives = false;
    lib.w().identities.push((0, "earlier".into()));
    let draft = f.insert(core_row(PLAIN));
    f.drive(&lib, draft, Some(f.lease()), false);
    let row = f.row(draft);
    assert_eq!(row.identity_index, Some(1));
    assert_eq!(
        (phase(&row), row.error.as_deref()),
        (Phase::ProofWaiting, None)
    );
    assert_eq!(flow::outpoint_of(&row), Some(lib.w().locks[0].outpoint));
}

/// MN-1: the lock's record is retried; one that never lands ends the run
/// as a storage error with the row still bound to its index, unfailed. It
/// reads committed (no discard, no second registration). After a restart,
/// its next run, or "Finish transfers", gives it the lock its call signed,
/// by P2b's record (exact provenance, durable). Never a second row.
#[test]
fn a_lock_record_that_fails_is_retried_then_left_to_its_row() {
    let f = fixture(false);
    let flows = &f.session.platform.registrations;
    // Two faults: the third try lands.
    let lib = f.fake();
    lib.w().fund_script = Some(FundScript::IsTimeout);
    lib.w().skip_tap = true;
    lib.w().proof_arrives = false;
    let draft = f.insert(core_row(PLAIN));
    flows.fail_lock_writes((f.wallet, draft), 2);
    f.drive(&lib, draft, Some(f.lease()), false);
    let row = f.row(draft);
    assert_eq!(
        (phase(&row), row.error.as_deref()),
        (Phase::ProofWaiting, None)
    );
    assert_eq!(flow::outpoint_of(&row), Some(lib.w().locks[0].outpoint));

    // Three: the run fails as storage.
    for via_finish in [false, true] {
        let f = fixture(false);
        let (lib, draft, lock) = lock_record_failed(&f);
        let status = f.status(&lib, draft);
        assert!(status.funds_committed, "{via_finish}");
        let discard = f.discard(&lib, draft);
        assert_eq!(discard.unwrap_err().code(), "invalid_argument");
        let start = f.engine.block_on(registration::start(
            &f.session,
            f.wallet,
            Arc::clone(&lib),
            request("erin2"),
            f.grant(COIN, 10 * COIN * 1000, Credential::None),
        ));
        assert!(matches!(start, Err(RegistrationError::InProgress { .. })));
        // A restart: the flow's memory is gone, P2b's record is not.
        f.kill(draft);
        if via_finish {
            f.engine
                .block_on(registration::finish(
                    &f.session,
                    f.wallet,
                    &*lib,
                    f.grant(COIN, 10 * COIN * 1000, Credential::None),
                ))
                .unwrap();
        } else {
            f.drive(&lib, draft, Some(f.lease()), false);
        }
        let rows = f.rows();
        assert_eq!(rows.len(), 1, "{via_finish}: {rows:?}");
        assert_eq!(rows[0].id, draft);
        assert_eq!(flow::outpoint_of(&rows[0]), Some(lock), "{via_finish}");
        assert_eq!(lib.counts(), (1, 0), "{via_finish}: funded again");
        lib.w().proof_arrives = true;
        resume(
            &f,
            &lib,
            draft,
            Some(f.grant(COIN, 10 * COIN * 1000, Credential::None)),
        );
        f.settle(draft);
        assert_eq!(phase(&f.row(draft)), Phase::Done);
        assert_eq!(f.rows().len(), 1);
        assert_eq!(lib.counts(), (1, 1));
    }
}

/// A run at index 0 whose lock (untapped, `Broadcast`, its index lost)
/// could not be recorded: the run failed as storage, the row at
/// `KeysPrepared` without an outpoint. Returns the lock.
fn lock_record_failed(f: &Fixture) -> (Arc<Fake>, i64, OutPoint) {
    let flows = &f.session.platform.registrations;
    let lib = f.fake();
    lib.w().fund_script = Some(FundScript::IsTimeout);
    lib.w().skip_tap = true;
    lib.w().proof_arrives = false;
    let draft = f.insert(core_row(PLAIN));
    flows.fail_lock_writes((f.wallet, draft), 3);
    let lease = f.lease();
    let run = f.engine.block_on(async {
        let claim = flows
            .claim(&f.session, (f.wallet, draft))
            .await
            .unwrap()
            .expect("the flow is free");
        Driver::new(&f.session, &*lib, &claim, Some(lease), false)
            .run()
            .await
    });
    assert_eq!(run.unwrap_err().code(), "storage");
    let row = f.row(draft);
    assert_eq!(
        (phase(&row), row.error.as_deref(), row.identity_index),
        (Phase::KeysPrepared, None, Some(0))
    );
    assert_eq!(row.asset_lock_outpoint, None);
    let lock = lib.w().locks[0].outpoint;
    (lib, draft, lock)
}

/// The tap retries its record too; one that keeps failing is an error
/// (the funding call then attributes the lock: MN-1).
#[test]
fn the_taps_lock_record_is_retried() {
    for (faults, recorded) in [(2, true), (3, false)] {
        let f = fixture(false);
        let lib = f.fake();
        let mut row = core_row(PLAIN);
        row.identity_index = Some(1);
        row.phase = Phase::KeysPrepared.as_str().into();
        let draft = f.insert(row);
        let lock = lib.lock_at(1, LockStatus::Built);
        let flows = &f.session.platform.registrations;
        flows.fail_tap_writes(faults);
        let tracked = flow::lock_tracked(
            flows,
            &f.appdb(),
            &f.session.leases,
            f.wallet,
            tapped(lock, Some(1)),
        );
        match recorded {
            true => {
                assert_eq!(tracked.unwrap(), Some(draft));
                assert_eq!(flow::outpoint_of(&f.row(draft)), Some(lock));
            }
            false => {
                assert!(tracked.is_err());
                assert_eq!(f.row(draft).asset_lock_outpoint, None);
            }
        }
    }
}

/// N-7: one row's storage error in "Finish transfers" leaves it pending
/// and the other rows run.
#[test]
fn finish_runs_the_other_rows_past_a_failed_one() {
    let f = fixture(false);
    let lib = f.fake();
    let failing = adopted_lock_row(&f, &lib, 1, LockStatus::InstantSendLocked);
    let other = adopted_lock_row(&f, &lib, 2, LockStatus::InstantSendLocked);
    let flows = &f.session.platform.registrations;
    flows.fail_writes((f.wallet, failing), 1);
    let report = f
        .engine
        .block_on(registration::finish(
            &f.session,
            f.wallet,
            &*lib,
            f.grant(COIN, 10 * COIN * 1000, Credential::None),
        ))
        .unwrap();
    assert_eq!(
        (report.resumed, report.completed, report.still_pending),
        (2, 1, 1),
        "{report:?}"
    );
    assert_eq!(phase(&f.row(other)), Phase::Done);
    let row = f.row(failing);
    assert_ne!(phase(&row), Phase::Done);
    assert_eq!(row.error, None);
}

/// Sol r6 R6-03: a row owns a lock whose index the library lost only by
/// its funding call's signed record (P2b's `signed_lock`), whatever the
/// lock's status: one no call of the row signed is not its own, rebuilt
/// from the chain or still on its way, and one its call signed is, a proof
/// notwithstanding (R6-01). A `Built` lock's index is known, so it is the
/// row's by its index either way.
#[test]
fn only_a_signed_lock_whose_index_is_lost_is_the_rows() {
    let f = fixture(false);
    let draft = prepared(&f, 0);
    let row = f.row(draft);
    let lock = |status| LockInfo {
        outpoint: OutPoint::new(Txid::from_byte_array([9; 32]), 0),
        registration: true,
        identity_index: 0,
        account: 0,
        amount: flow::LOCK_DUFFS,
        status,
    };
    let ledger = |status, steps| {
        crate::platform::registration_ledger::Ledger::new(
            vec![lock(status)],
            vec![],
            vec![row.clone()],
            steps,
            vec![],
        )
    };
    let step = |draft, index| crate::platform::lease::mode_b::FundingStepView {
        draft,
        key: FundingKey {
            funding_type: platform_wallet::AssetLockFundingType::IdentityRegistration,
            identity_index: index,
            account: 0,
        },
        status: Some(crate::platform::DispatchState::WillBeSent),
        signed: vec![Txid::from_byte_array([9; 32])],
        dead: vec![],
        durable_record: false,
        recording: false,
        released_at: None,
    };
    use crate::platform::registration_ledger::IndexOwner;
    for status in [
        LockStatus::Broadcast,
        LockStatus::InstantSendLocked,
        LockStatus::ChainLocked,
        LockStatus::RecoveredFromChain,
    ] {
        let unsigned = ledger(status, vec![]);
        assert_eq!(unsigned.own_lock(&row), None, "{status:?}");
        assert_ne!(
            unsigned.index_owner(&row, 0),
            IndexOwner::Lock(lock(status).outpoint),
            "{status:?}"
        );
        let signed = ledger(status, vec![step(draft, 0)]);
        assert_eq!(
            signed.own_lock(&row).map(|l| l.outpoint),
            Some(lock(status).outpoint),
            "{status:?}"
        );
        // Another row's signed lock is never this one's (its key is not
        // this row's, so the row is not its heir).
        let other = ledger(status, vec![step(draft + 1, 5)]);
        assert_eq!(other.own_lock(&row), None, "{status:?}");
    }
    let built = ledger(LockStatus::Built, vec![]);
    assert_eq!(
        built.index_owner(&row, 0),
        IndexOwner::Lock(lock(LockStatus::Built).outpoint)
    );
}

/// MN-2: a lock the library refused to send leaves the row unfunded, and
/// re-arms the backup taken for it. The next run funds a new lock, and
/// schedules that one's backup.
#[test]
fn a_refused_lock_funds_again_with_a_new_backup() {
    let f = fixture(false);
    let lib = f.fake();
    lib.w().fund_script = Some(FundScript::Rejected);
    let draft = f.insert(core_row(PLAIN));
    f.drive(&lib, draft, Some(f.lease()), false);
    let flows = &f.session.platform.registrations;
    let state = flows.get((f.wallet, draft));
    assert_eq!((state.backups, state.backed_up), (1, false));
    lib.w().fund_script = Some(FundScript::Ok);
    // No peer yet: nothing is signed.
    lib.no_peers.store(true, Ordering::SeqCst);
    f.drive(&lib, draft, Some(f.lease()), false);
    assert_eq!(lib.counts(), (1, 0));
    lib.no_peers.store(false, Ordering::SeqCst);
    f.drive(&lib, draft, Some(f.lease()), true);
    assert_eq!(phase(&f.row(draft)), Phase::Done);
    assert_eq!(lib.counts(), (2, 1));
    assert_eq!(flows.get((f.wallet, draft)).backups, 2);
}

/// MN-2 on P2b: a lock lost after the call signed it may be out, so the row
/// keeps it, waiting for the chain, and the backup taken for it still holds
/// the funding: nothing re-arms it, and no retry funds again.
#[test]
fn a_lock_lost_after_signing_keeps_the_row_and_its_backup() {
    let f = fixture(false);
    let lib = f.fake();
    lib.w().fund_script = Some(FundScript::Swept);
    lib.w().proof_arrives = false;
    let draft = f.insert(core_row(PLAIN));
    f.drive(&lib, draft, Some(f.lease()), false);
    let flows = &f.session.platform.registrations;
    let state = flows.get((f.wallet, draft));
    assert_eq!((state.backups, state.backed_up), (1, true));
    let row = f.row(draft);
    assert_eq!(
        (phase(&row), row.error.as_deref()),
        (Phase::FundingSent, None)
    );
    lib.w().fund_script = Some(FundScript::Ok);
    f.drive(&lib, draft, Some(f.lease()), false);
    assert_eq!(lib.counts(), (1, 0), "funded again");
    assert_eq!(flows.get((f.wallet, draft)).backups, 1);
}

/// MN-3: the profile step reads Platform first. A profile that says what
/// the row's does is published; a different one is updated, keeping the
/// fields the row leaves out.
#[test]
fn the_profile_step_reads_platform_first() {
    // The identity index 0's lock builds.
    let lock = OutPoint::new(Txid::from_byte_array([1; 32]), 0);
    let id = flow::b58(&flow::identity_for(lock));
    let alice = ProfileRecord {
        display_name: Some("Alice".into()),
        ..ProfileRecord::default()
    };
    let older = ProfileRecord {
        display_name: Some("Old".into()),
        public_message: Some("hi".into()),
        ..ProfileRecord::default()
    };
    // The fields the row leaves out are not compared.
    let alice_hi = ProfileRecord {
        public_message: Some("hi".into()),
        ..alice.clone()
    };
    for (on_platform, updates) in [(alice.clone(), 0), (alice_hi, 0), (older, 1)] {
        let f = fixture(false);
        let lib = f.fake();
        lib.w().profiles.insert(id.clone(), on_platform.clone());
        let draft = f.insert(core_row(PLAIN));
        f.drive(&lib, draft, Some(f.lease()), true);
        let row = f.row(draft);
        assert_eq!(row.identity.as_deref(), Some(id.as_str()));
        assert_eq!(
            (
                phase(&row),
                row.error.as_deref(),
                row.profile_error.as_deref()
            ),
            (Phase::Done, None, None),
            "{on_platform:?}"
        );
        let w = lib.w();
        assert_eq!(w.profile_updates, updates, "{on_platform:?}");
        let published = &w.profiles[&id];
        assert_eq!(published.display_name.as_deref(), Some("Alice"));
        assert_eq!(published.public_message, on_platform.public_message);
    }
}

/// MJ-1: a name or profile step whose outcome is unknown, or that met the
/// network, waits rather than settles: the next try reads Platform.
#[test]
fn an_unknown_outcome_after_the_identity_does_not_settle() {
    let unknown = PlatformError::BroadcastUnknown {
        artifact: "st".into(),
    };
    let sdk_unconfirmed = PlatformError::from(unconfirmed(false));
    for error in [PlatformError::Timeout, unknown.clone(), sdk_unconfirmed] {
        let f = fixture(false);
        let lib = f.fake();
        lib.w().name_error = Some(NameError::Platform(error.clone()));
        let draft = f.insert(core_row(PLAIN));
        f.drive(&lib, draft, Some(f.lease()), false);
        let row = f.row(draft);
        assert_eq!(
            (phase(&row), row.error.as_deref(), row.name_error.as_deref()),
            (Phase::NameRequested, None, None),
            "{error:?}"
        );
        lib.w().name_error = None;
        f.drive(&lib, draft, Some(f.lease()), false);
        let row = f.row(draft);
        assert_eq!(
            (phase(&row), row.name_error),
            (Phase::Done, None),
            "{error:?}"
        );
        assert_eq!(lib.w().names.len(), 1);
    }
    // The profile's put: unknown, then found published.
    let f = fixture(false);
    let lib = f.fake();
    lib.w().profile_error = Some(unknown);
    let draft = f.insert(core_row(PLAIN));
    f.drive(&lib, draft, Some(f.lease()), false);
    assert_eq!(phase(&f.row(draft)), Phase::NameRegistered);
    lib.w().profile_error = None;
    f.drive(&lib, draft, Some(f.lease()), false);
    let row = f.row(draft);
    assert_eq!((phase(&row), row.profile_error), (Phase::Done, None));
}

/// MN-3: a put Platform refuses because an earlier one landed (a duplicate
/// of the same profile) is published.
#[test]
fn a_refused_put_whose_profile_landed_is_published() {
    let f = fixture(false);
    let lib = f.fake();
    lib.w().profile_error = Some(PlatformError::Internal {
        detail: "duplicate unique index $ownerId".into(),
    });
    lib.w().profile_lands = true;
    let draft = f.insert(core_row(PLAIN));
    f.drive(&lib, draft, Some(f.lease()), true);
    let row = f.row(draft);
    assert_eq!(
        (
            phase(&row),
            row.error.as_deref(),
            row.profile_error.as_deref()
        ),
        (Phase::Done, None, None)
    );
    assert_eq!(lib.w().profiles.len(), 1);
}

/// MN-1, OD-05 (DP1-02 rev2 §5.1): "Finish transfers" gives the lock a
/// running funding call signed (untapped) to that call's row, calling or
/// not, never to `Recovery`; the row's run after a restart goes on with it.
/// Never a second row.
#[test]
fn finish_gives_a_running_calls_lock_to_its_row() {
    let f = fixture(false);
    let lib = f.fake();
    lib.w().fund_script = Some(FundScript::IsTimeout);
    lib.w().skip_tap = true;
    lib.hang_at(Call::Fund, When::After);
    let draft = f.insert(core_row(PLAIN));
    f.spawn(&lib, draft, Some(f.lease()));
    eventually("the funding call is out", || {
        lib.hung.load(Ordering::SeqCst)
    });
    let report = f
        .engine
        .block_on(registration::finish(
            &f.session,
            f.wallet,
            &*lib,
            f.grant(COIN, 10 * COIN * 1000, Credential::None),
        ))
        .unwrap();
    let lock = lib.w().locks[0].outpoint;
    // The import leaves nothing pending; the row's run is held by its call.
    assert_eq!((report.resumed, report.still_pending), (0, 1), "{report:?}");
    assert_eq!(f.rows().len(), 1, "Finish made a row for the call's lock");
    assert_eq!(flow::outpoint_of(&f.row(draft)), Some(lock));
    // The process dies in the call: the row's run goes on with its lock.
    f.kill(draft);
    lib.w().hang = None;
    f.drive(&lib, draft, Some(f.lease()), true);
    let rows = f.rows();
    assert_eq!(rows.len(), 1);
    assert_eq!(flow::outpoint_of(&rows[0]), Some(lock));
    assert_eq!(phase(&rows[0]), Phase::Done);
    assert_eq!(lib.counts(), (1, 1));
}

/// A lock whose index is lost and that no funding call of the row signed
/// (one the library rebuilt, another device's on the seed) is not adopted
/// by the row's run, whatever its index and amount: only "Finish transfers"
/// gives it (ownership needs exact provenance, Sol r6 R6-03). Neither a
/// restored row with no call, nor one whose call failed before it signed.
#[test]
fn an_unsigned_lock_waits_for_finish() {
    for called in [false, true] {
        let f = fixture(false);
        let lib = f.fake();
        let draft = match called {
            false => {
                let mut row = core_row(PLAIN);
                row.identity_index = Some(0);
                row.phase = Phase::KeysPrepared.as_str().into();
                f.insert(row)
            }
            true => {
                lib.w().fund_script = Some(FundScript::FailUntracked);
                let draft = f.insert(core_row(PLAIN));
                f.drive(&lib, draft, Some(f.lease()), false);
                assert!(f.row(draft).retryable);
                draft
            }
        };
        let lock = lib.lock_at(0, LockStatus::Broadcast);
        lib.w().fund_script = Some(FundScript::Ok);
        resume(
            &f,
            &lib,
            draft,
            Some(f.grant(COIN, 10 * COIN * 1000, Credential::None)),
        );
        // Its run waits at ChainLock, in its task, taking nothing.
        eventually("the run waits for the lock's owner", || {
            f.status(&lib, draft).waiting == Some(RegistrationWait::ChainLock)
        });
        f.kill(draft);
        let row = f.row(draft);
        assert_eq!(row.asset_lock_outpoint, None, "called {called}");
        assert_eq!(phase(&row), Phase::KeysPrepared, "called {called}");
        let funds = if called { 1 } else { 0 };
        assert_eq!(lib.counts(), (funds, 0), "called {called}: funded again");
        f.engine
            .block_on(registration::finish(
                &f.session,
                f.wallet,
                &*lib,
                f.grant(COIN, 10 * COIN * 1000, Credential::None),
            ))
            .unwrap();
        assert_eq!(f.rows().len(), 1, "called {called}");
        assert_eq!(
            flow::outpoint_of(&f.row(draft)),
            Some(lock),
            "called {called}"
        );
    }
}

/// P2b's gate refuses a funding build while a tracked `Built` lock the
/// catch-up has not resent stands (E0-04 §2a.3, `FundingBlock::Row`), and
/// names that lock, not the step: the row waits with nothing signed and no
/// failure (its step is no `broadcast_unknown`), and funds once the
/// catch-up has resent the lock.
#[test]
fn another_lock_awaiting_its_resend_holds_the_funding_without_failing_the_row() {
    let f = fixture(false);
    let lib = f.fake();
    let wallet = f.engine.block_on(f.session.wallet(&f.wallet)).unwrap();
    let pending = f.engine.block_on(async {
        let transaction = dashcore::Transaction {
            version: 3,
            lock_time: 0,
            input: Vec::new(),
            output: Vec::new(),
            special_transaction_payload: None,
        };
        let lock = OutPoint::new(transaction.txid(), 0);
        wallet.state_mut().await.tracked_asset_locks.insert(
            lock,
            platform_wallet::TrackedAssetLock {
                operation_id: None,
                shielded_recipient: None,
                identity_recipient: None,
                minimum_recipient_credits: None,
                platform_address_recipients: None,
                out_point: lock,
                transaction,
                account_index: 0,
                funding_type: platform_wallet::AssetLockFundingType::IdentityTopUp,
                identity_index: 40,
                amount: flow::LOCK_DUFFS,
                status: platform_wallet::AssetLockStatus::Built,
                proof: None,
            },
        );
        lock
    });
    let draft = prepared(&f, 1);
    f.drive(&lib, draft, Some(f.lease()), false);
    let row = f.row(draft);
    assert_eq!(
        (phase(&row), row.error.as_deref()),
        (Phase::KeysPrepared, None)
    );
    assert_eq!(lib.counts(), (0, 0));
    f.session.leases.note_resumed(f.wallet, pending.txid);
    f.drive(&lib, draft, Some(f.lease()), true);
    assert_eq!(phase(&f.row(draft)), Phase::Done);
    assert_eq!(lib.counts(), (1, 1));
}

mod funding_coins;
mod invitation;
#[cfg(unix)]
mod kill9;
mod ledger;
mod platform;
mod rules;
mod shielded;
mod step2;
mod vote_closed;

/// Review r2 R2-m3: the funding of a registration or top-up (one
/// `PwLib::fund_lock`, `topup.rs`'s `fund` too) spends at most 50 coins. A
/// lock only 51 of the wallet's coins reach is refused before anything is
/// selected or signed: no signature released, no coin reserved.
#[test]
fn a_lock_needing_more_than_fifty_coins_is_refused_before_signing() {
    let f = fixture(false);
    let wallet = f.engine.block_on(f.session.wallet(&f.wallet)).unwrap();
    // 50 of them fall short of the lock; all 51 cover it and the fee.
    let value = flow::LOCK_DUFFS / 51 + 1_000;
    let coins: Vec<OutPoint> = f.engine.block_on(async {
        let address = wallet
            .core()
            .next_receive_address_for_account(0)
            .await
            .unwrap();
        let mut state = wallet.state_mut().await;
        let account = (state.core_wallet.accounts.standard_bip44_accounts)
            .get_mut(&key_wallet::ChildIndex::ZERO)
            .unwrap();
        (0..51)
            .map(|vout| {
                let outpoint = OutPoint::new(Txid::from_byte_array([0xed; 32]), vout);
                let mut utxo = key_wallet::Utxo::new(
                    outpoint,
                    dashcore::TxOut {
                        value,
                        script_pubkey: address.script_pubkey(),
                    },
                    address.clone(),
                    1,
                    false,
                );
                utxo.is_confirmed = true;
                account.utxos.insert(outpoint, utxo);
                outpoint
            })
            .collect()
    });
    let lib = f.pw_lib(&wallet);
    let lease = f.lease();
    let draft = prepared(&f, 1);
    let (funded, released) = f.engine.block_on(async {
        let call = permit(&lib, &lease, draft, 1).await.unwrap();
        let funded = lib
            .fund_lock(
                platform_wallet::AssetLockFundingType::IdentityRegistration,
                flow::LOCK_DUFFS,
                1,
                &call,
            )
            .await;
        let released = call.signatures().released();
        call.finish(false);
        (funded, released)
    });
    let Err(FundError::Refused(PlatformError::InvalidArgument { detail })) = funded else {
        panic!("{funded:?}")
    };
    assert!(detail.contains("would use 51 coins"), "{detail}");
    assert_eq!(released, 0, "nothing signed");
    assert!(
        coins.iter().all(|c| !reads_reserved(&f, *c)),
        "nothing selected"
    );
}

/// A confirmed coin of `value` in the fixture wallet's main account.
fn a_coin(f: &Fixture, n: u8, value: u64) {
    f.engine.block_on(async {
        let wallet = f.session.wallet(&f.wallet).await.unwrap();
        let address = (wallet.core().next_receive_address_for_account(0).await).unwrap();
        let txout = dashcore::TxOut {
            value,
            script_pubkey: address.script_pubkey(),
        };
        let outpoint = OutPoint::new(Txid::from_byte_array([n; 32]), 0);
        let mut utxo = key_wallet::Utxo::new(outpoint, txout, address, 1, false);
        utxo.is_confirmed = true;
        let mut state = wallet.state_mut().await;
        let accounts = &mut state.core_wallet.accounts.standard_bip44_accounts;
        (accounts
            .get_mut(&key_wallet::ChildIndex::ZERO)
            .unwrap()
            .utxos)
            .insert(outpoint, utxo);
    });
}

/// 51 confirmed coins of `value` at txid 0xec…, on the wallet's BIP44 account.
fn small_coins(f: &Fixture, wallet: &platform_wallet::PlatformWallet, value: u64) -> Vec<OutPoint> {
    f.engine.block_on(async {
        let address = wallet
            .core()
            .next_receive_address_for_account(0)
            .await
            .unwrap();
        let mut state = wallet.state_mut().await;
        let account = (state.core_wallet.accounts.standard_bip44_accounts)
            .get_mut(&key_wallet::ChildIndex::ZERO)
            .unwrap();
        (0..51)
            .map(|vout| {
                let outpoint = OutPoint::new(Txid::from_byte_array([0xec; 32]), vout);
                let mut utxo = key_wallet::Utxo::new(
                    outpoint,
                    dashcore::TxOut {
                        value,
                        script_pubkey: address.script_pubkey(),
                    },
                    address.clone(),
                    1,
                    false,
                );
                utxo.is_confirmed = true;
                account.utxos.insert(outpoint, utxo);
                outpoint
            })
            .collect()
    })
}

/// A registration that needs more coins than a lock may spend says so at its
/// quote. The quote still has its grant, which finishes one already paid.
#[test]
fn a_quote_says_that_a_registration_needs_51_coins() {
    let f = fixture(false);
    let wallet = f.engine.block_on(f.session.wallet(&f.wallet)).unwrap();
    let quote = || {
        let lib = f.pw_lib(&wallet);
        (f.engine
            .block_on(registration::quote(&lib, &request(PLAIN))))
        .unwrap()
    };
    small_coins(&f, &wallet, 74_000);
    let many = quote();
    assert!(many.too_many_coins);
    assert!(many.grant.max_credits > 0);
    assert!(many.available_duffs >= many.total_duffs);
    f.coin();
    assert!(!quote().too_many_coins, "one coin pays it");
}

/// Its start is refused with the way to combine them, and pays nothing.
#[test]
fn a_start_of_too_many_coins_is_refused() {
    let f = fixture(false);
    let lib = f.fake();
    lib.w().too_many = Some(51);
    let grant = f.grant(COIN, 10 * COIN * 1000, f.credential());
    let refused = f.engine.block_on(registration::start(
        &f.session,
        f.wallet,
        Arc::clone(&lib),
        request(PLAIN),
        grant.clone(),
    ));
    match refused {
        Err(RegistrationError::Platform(PlatformError::InvalidArgument { detail })) => {
            assert!(
                detail.contains("51 coins") && detail.contains("combine them"),
                "{detail}"
            );
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(lib.w().funds, 0);
}

/// A registration that waits unpaid while the wallet's coins change is
/// refused at its funding step too, and its Continue pays once they are
/// combined.
#[test]
fn a_funding_step_of_too_many_coins_pays_nothing() {
    let f = fixture(false);
    let lib = f.fake();
    lib.w().too_many = Some(51);
    let draft = f.insert(core_row(PLAIN));
    f.drive(&lib, draft, Some(f.lease()), false);
    let status = f.status(&lib, draft);
    assert!(!status.funds_committed);
    let failure = status.failure.unwrap();
    assert_eq!(
        (failure.code.as_str(), failure.retryable),
        ("invalid_argument", true)
    );
    assert_eq!(lib.w().funds, 0);
    lib.w().too_many = None;
    let grant = f.grant(COIN, 10 * COIN * 1000, Credential::None);
    resume(&f, &lib, draft, Some(grant));
    f.settle(draft);
    assert_eq!((phase(&f.row(draft)), lib.w().funds), (Phase::Done, 1));
}

/// 0.1.x row 62: 51 coins of 74,000 duffs. 41 reach the 3,000,000-duff lock,
/// so the early check passes; with its fee it needs the 51st. Through the real
/// build, the capped signer refuses the selection when the builder shows it,
/// before any signature: nothing is released, so the call ends `Cancelled`
/// with its Funding charge refunded, the fence keeps no ended call of it, no lock is tracked, no
/// coin stays reserved, the step reads `NotSent` with no release (nothing
/// for Repair), and once the coins are consolidated the same draft funds
/// again at once.
#[test]
fn a_lock_of_51_needed_coins_is_refused_before_its_first_signature() {
    use super::flows::DispatchState;
    use super::lease::FlowOutcome;
    let f = fixture(false);
    let wallet = f.engine.block_on(f.session.wallet(&f.wallet)).unwrap();
    let coins = small_coins(&f, &wallet, 74_000);
    let lib = f.pw_lib(&wallet);
    let lease = f.lease();
    let draft = prepared(&f, 1);
    let step = flow::funding_step(draft);
    let before = lease.available(BudgetPurpose::Funding).unwrap();
    let (funded, released, outcome) = f.engine.block_on(async {
        let call = permit(&lib, &lease, draft, 1).await.unwrap();
        let funded = lib
            .fund_lock(
                platform_wallet::AssetLockFundingType::IdentityRegistration,
                flow::LOCK_DUFFS,
                1,
                &call,
            )
            .await;
        let released = call.signatures().released();
        (funded, released, call.finish(false))
    });
    let Err(FundError::NotSent(PlatformError::InvalidArgument { detail })) = funded else {
        panic!("{funded:?}")
    };
    assert_eq!(released, 0, "refused before any signature");
    assert_eq!(outcome, FlowOutcome::Cancelled);
    assert_eq!(
        lease.available(BudgetPurpose::Funding).unwrap(),
        before,
        "its Funding charge refunded"
    );
    assert_eq!(
        f.session.leases.ended_funding_steps(f.wallet),
        Vec::<String>::new(),
        "the fence keeps no ended call of it"
    );
    assert!(!f.session.leases.funding_signatures_out(f.wallet));
    assert!(
        f.engine
            .block_on(f.session.leases.refresh_funding(f.wallet))
    );
    assert_eq!(
        f.session.leases.funding_status(f.wallet, &step),
        Some(DispatchState::NotSent)
    );
    let views = f.session.leases.registration_funding_steps(f.wallet);
    assert!(
        (views.unwrap().iter())
            .filter(|v| v.draft == draft)
            .all(|v| v.released_at.is_none() && v.signed.is_empty()),
        "no release and no lock: nothing for Repair"
    );
    assert!(
        f.engine
            .block_on(wallet.asset_locks().list_tracked_locks())
            .is_empty(),
        "no lock tracked, so none sent"
    );
    assert!(
        coins.iter().all(|c| !reads_reserved(&f, *c)),
        "selection released"
    );
    assert!(detail.contains("would use 51 coins"), "{detail}");
    // Consolidated: one coin instead of the 51. The draft funds at once.
    f.engine.block_on(async {
        let mut state = wallet.state_mut().await;
        let account = (state.core_wallet.accounts.standard_bip44_accounts)
            .get_mut(&key_wallet::ChildIndex::ZERO)
            .unwrap();
        for c in &coins {
            account.utxos.remove(c);
        }
    });
    let (_, coin) = f.coin();
    let inputs = f.engine.block_on(async {
        let call = permit(&lib, &lease, draft, 1).await.unwrap();
        let (_, inputs) = build_and_track(&f, &wallet, 1, &call).await;
        call.finish(true);
        inputs
    });
    assert_eq!(inputs, vec![coin]);
}

/// Credits `value` to the wallet's next BIP44 receive address, a coin of its
/// own each time: put straight in the account, or through key-wallet's own
/// processing of a ChainLocked block (which keeps only the txid of its
/// record). No event reaches the history.
async fn credit_unseen(
    f: &Fixture,
    wallet: &platform_wallet::PlatformWallet,
    value: u64,
    chain_locked: bool,
) -> OutPoint {
    use key_wallet::transaction_checking::{
        BlockInfo, TransactionContext, WalletTransactionChecker,
    };
    let address = wallet
        .core()
        .next_receive_address_for_account(0)
        .await
        .unwrap();
    let output = dashcore::TxOut {
        value,
        script_pubkey: address.script_pubkey(),
    };
    if !chain_locked {
        let mut state = wallet.state_mut().await;
        let utxos = &mut (state.core_wallet.accounts.standard_bip44_accounts)
            .get_mut(&key_wallet::ChildIndex::ZERO)
            .unwrap()
            .utxos;
        let txid = Txid::from_byte_array([0xea; 32]);
        let vout = utxos.keys().filter(|o| o.txid == txid).count();
        let outpoint = OutPoint::new(txid, vout as u32);
        let mut utxo = key_wallet::Utxo::new(outpoint, output, address, 1, false);
        utxo.is_confirmed = true;
        utxos.insert(outpoint, utxo);
        return outpoint;
    }
    let tx = dashcore::Transaction {
        version: 1,
        lock_time: 0,
        input: vec![dashcore::TxIn {
            previous_output: OutPoint::new(Txid::from_byte_array([0xe9; 32]), 0),
            ..Default::default()
        }],
        output: vec![output],
        special_transaction_payload: None,
    };
    let manager = f.session.manager().unwrap();
    let wm = manager.wallet_manager_arc();
    let mut wm = wm.write().await;
    let (w, info) = wm.get_wallet_and_info_mut(&f.wallet.0).unwrap();
    let mut w = w.clone();
    let block = BlockInfo::new(
        1,
        dashcore::BlockHash::from_byte_array([1; 32]),
        1_793_598_712,
    );
    info.core_wallet
        .check_core_transaction(
            &tx,
            TransactionContext::InChainLockedBlock(block),
            &mut w,
            true,
            true,
        )
        .await;
    OutPoint::new(tx.txid(), 0)
}

/// A coin of a masternode collateral amount (1000 and 4000 DASH, placed or
/// ChainLocked) credited after the funding's coin check and before the
/// library's selection, the wallet's only coin: the builder takes it, and
/// the funding signer refuses it before any signature, as no coin the check
/// read free. The funding reads `CoinsChanged` with nothing signed, so none
/// sent, and no lock tracked; the call ends `Cancelled` with its Funding
/// charge refunded and the step `NotSent`, nothing for Repair. The next
/// attempt's check reads the coin and refuses before the library; once
/// the coin's transaction reaches the history, the same draft funds from
/// it.
#[test]
fn a_collateral_sized_coin_credited_after_the_coin_check_funds_no_lock() {
    use super::flows::DispatchState;
    use super::lease::FlowOutcome;
    for (value, chain_locked) in [
        (dw_protx::params::collateral_amount(false), false),
        (dw_protx::params::collateral_amount(true), false),
        (dw_protx::params::collateral_amount(false), true),
        (dw_protx::params::collateral_amount(true), true),
    ] {
        let case = format!("{value} duffs, chain_locked {chain_locked}");
        let f = fixture(false);
        let wallet = f.engine.block_on(f.session.wallet(&f.wallet)).unwrap();
        let lib = f.pw_lib(&wallet);
        let lease = f.lease();
        let draft = prepared(&f, 1);
        let before = lease.available(BudgetPurpose::Funding).unwrap();
        let (coin, funded, released, outcome) = f.engine.block_on(async {
            let call = permit(&lib, &lease, draft, 1).await.unwrap();
            let coin = credit_unseen(&f, &wallet, value, chain_locked).await;
            let funded = lib
                .fund_lock(
                    platform_wallet::AssetLockFundingType::IdentityRegistration,
                    flow::LOCK_DUFFS,
                    1,
                    &call,
                )
                .await;
            let released = call.signatures().released();
            (coin, funded, released, call.finish(false))
        });
        let snapshot = f.engine.block_on(async {
            let fence = f.session.coin_fence(f.wallet).await.unwrap();
            f.session.fenced_coins(&fence).await.unwrap()
        });
        let read = (snapshot.coins.iter()).find(|c| c.utxo.outpoint == coin);
        assert_eq!(
            read.map(|c| (c.chain_locked, c.awaiting_history)),
            Some((chain_locked, true)),
            "{case}"
        );
        assert_eq!(funded, Err(FundError::CoinsChanged), "{case}");
        assert_eq!(released, 0, "{case}: refused before any signature");
        assert_eq!(outcome, FlowOutcome::Cancelled, "{case}");
        assert!(!f.session.leases.funding_signatures_out(f.wallet), "{case}");
        assert!(
            f.engine
                .block_on(wallet.asset_locks().list_tracked_locks())
                .is_empty(),
            "{case}: no lock tracked, so none sent"
        );
        assert_eq!(
            lease.available(BudgetPurpose::Funding).unwrap(),
            before,
            "{case}: its Funding charge refunded"
        );
        assert!(
            f.engine
                .block_on(f.session.leases.refresh_funding(f.wallet))
        );
        assert_eq!(
            (f.session.leases).funding_status(f.wallet, &flow::funding_step(draft)),
            Some(DispatchState::NotSent),
            "{case}"
        );
        let views = f.session.leases.registration_funding_steps(f.wallet);
        assert!(
            (views.unwrap().iter())
                .filter(|v| v.draft == draft)
                .all(|v| v.released_at.is_none() && v.signed.is_empty()),
            "{case}: nothing for Repair"
        );
        assert_eq!(
            f.engine.block_on(lib.fence()).map(drop),
            Err(FundError::CoinsLocked),
            "{case}"
        );
        // Its transaction's event: a plain payment.
        (f.session.hub.history).hold_funding(f.wallet, coin.txid);
        let inputs = f.engine.block_on(async {
            let call = permit(&lib, &lease, draft, 1).await.unwrap();
            let (_, inputs) = build_and_track(&f, &wallet, 1, &call).await;
            call.finish(true);
            inputs
        });
        assert_eq!(inputs, vec![coin], "{case}");
    }
}

/// The positive control of the coin check's set: a coin present at the
/// check funds the lock, signed through the same checked signer.
#[test]
fn a_coin_present_at_the_coin_check_funds_its_lock() {
    let f = fixture(false);
    let (wallet, coin) = f.coin();
    let lib = f.pw_lib(&wallet);
    let lease = f.lease();
    let draft = prepared(&f, 1);
    let (inputs, released) = f.engine.block_on(async {
        let call = permit(&lib, &lease, draft, 1).await.unwrap();
        let (_, inputs) = build_and_track(&f, &wallet, 1, &call).await;
        let released = call.signatures().released();
        call.finish(true);
        (inputs, released)
    });
    assert_eq!(inputs, vec![coin]);
    assert!(released > 0);
}

/// 0.2 MIX-SHIELD: a "Move mixed coins" drain's lease funds no
/// registration: refused `grant_invalid` before a row exists, its budget
/// untouched.
#[test]
fn a_drain_lease_starts_no_registration() {
    let f = fixture(false);
    let lib = f.fake();
    let g = f
        .session
        .vault()
        .authorize(
            GrantPurpose::Spend {
                max_duffs: 10 * COIN,
            },
            Some(&f.wallet.0),
            Credential::None,
        )
        .unwrap()
        .id;
    let lease = f
        .engine
        .block_on(f.session.begin_lease(f.wallet, FlowKind::ShieldDrain, &[g]))
        .unwrap();
    let err = f
        .engine
        .block_on(registration::start(
            &f.session,
            f.wallet,
            Arc::clone(&lib),
            request(PLAIN),
            lease.id_string(),
        ))
        .unwrap_err();
    assert_eq!(err.code(), "platform.grant_invalid");
    // Nor does "Finish transfers" take it (`authority`, past `grant_cap`).
    let err = f
        .engine
        .block_on(registration::finish(
            &f.session,
            f.wallet,
            &*lib,
            lease.id_string(),
        ))
        .unwrap_err();
    assert_eq!(err.code(), "platform.grant_invalid");
    assert!(f.rows().is_empty());
    assert_eq!(lease.available(BudgetPurpose::Funding).unwrap(), 10 * COIN);
}

/// A contact payout's lease, from either source, starts or resumes no
/// registration: refused `grant_invalid`, nothing funded or signed, the
/// lease unchanged, its signers included.
#[test]
fn a_payout_lease_starts_or_resumes_no_registration() {
    use crate::platform::PaymentSource;
    for source in [PaymentSource::Shielded, PaymentSource::Platform] {
        let f = fixture(false);
        let lib = f.fake();
        let g = f.grant(0, 1_000, Credential::None);
        let pair = (Identifier::from([1; 32]), Identifier::from([2; 32]));
        let payment = crate::platform::PlatformPayment::to_contact(pair, 1_000, source);
        f.session.bind_platform_grant(f.wallet, &g, payment);
        let s = Arc::clone(&f.session);
        let flow = FlowKind::ContactPayFromBalance;
        let id = (f.engine)
            .block_on(async move { s.begin_flow(f.wallet, flow, vec![g], Some(source)).await })
            .unwrap();
        let lease = f.session.lease_for(&f.wallet, &id).unwrap().unwrap();
        let held = |l: &Lease| {
            let signers = (
                l.call_platform_address_signer().is_ok(),
                l.call_shielded_spend_key().is_ok(),
            );
            (l.state(), l.available(BudgetPurpose::Credits), signers)
        };
        let before = held(&lease);
        assert_eq!(
            before.2,
            (
                source == PaymentSource::Platform,
                source == PaymentSource::Shielded
            )
        );
        let started = f.engine.block_on(registration::start(
            &f.session,
            f.wallet,
            Arc::clone(&lib),
            request(PLAIN),
            id.clone(),
        ));
        assert_eq!(
            started.unwrap_err().code(),
            "platform.grant_invalid",
            "{source:?}"
        );
        assert!(f.rows().is_empty());
        let draft = f.insert(core_row(PLAIN));
        let resumed = f.engine.block_on(registration::resume(
            &f.session,
            f.wallet,
            Arc::clone(&lib),
            &draft.to_string(),
            Some(id.clone()),
        ));
        assert_eq!(
            resumed.unwrap_err().code(),
            "platform.grant_invalid",
            "{source:?}"
        );
        assert!(!f.running(draft));
        assert_eq!(lib.counts(), (0, 0), "nothing funded or created");
        assert_eq!(held(&lease), before, "{source:?}");
    }
}

/// A contact payout's lease a registration run holds (its grant named it)
/// is never rebound by a resume: the resume is refused `grant_invalid`, the
/// fresh grant stays unredeemed and the lease never gets a Platform address
/// signer, so a later Platform-balance payout with it signs nothing.
#[test]
fn a_resume_never_rebinds_a_payout_lease_a_run_holds() {
    let f = fixture(false);
    let lib = f.fake();
    lib.w().proof_arrives = false;
    let draft = adopted_lock_row(&f, &lib, 1, LockStatus::Broadcast);
    let g = f.grant(0, 1_000, Credential::None);
    let payout = (f.engine)
        .block_on(
            f.session
                .begin_lease(f.wallet, FlowKind::ContactPayFromBalance, &[g]),
        )
        .unwrap();
    f.spawn(&lib, draft, Some(payout.clone()));
    eventually("the proof wait", || {
        f.status(&lib, draft).waiting == Some(RegistrationWait::ChainLock)
    });
    payout.park();
    let fresh = f.grant(COIN, 10 * COIN * 1000, Credential::None);
    let err = f
        .engine
        .block_on(registration::resume(
            &f.session,
            f.wallet,
            Arc::clone(&lib),
            &draft.to_string(),
            Some(fresh.clone()),
        ))
        .unwrap_err();
    assert_eq!(err.code(), "platform.grant_invalid");
    let unused =
        (f.session.vault()).check_grant(&fresh, dw_vault::GrantKind::PlatformOp, Some(&f.wallet.0));
    assert!(unused.is_ok(), "the fresh grant is not redeemed");
    assert!(payout.call_platform_address_signer().is_err());
    lib.w().proof_arrives = true;
    f.settle(draft);
}

/// #263: the library's identities, for a wallet gone from the manager, fail
/// (a registration reconciles on them; an empty list would mislead it); no
/// panic.
#[test]
fn the_identities_of_a_wallet_gone_from_the_manager_fail() {
    let f = fixture(false);
    let wallet = crate::wallet_read::gone_tests::detach(&f.engine, &f.session, f.wallet);
    let r = f
        .engine
        .block_on(RegistrationLib::identities(&f.pw_lib(&wallet)));
    assert!(matches!(r, Err(PlatformError::WalletNotFound)), "{r:?}");
}

/// #263: a drain's credit script, for a wallet gone from the manager, is
/// refused; no panic.
#[test]
fn a_credit_script_of_a_wallet_gone_from_the_manager_is_refused() {
    let f = fixture(false);
    let wallet = crate::wallet_read::gone_tests::detach(&f.engine, &f.session, f.wallet);
    let r = f.engine.block_on(super::core_max::credit_script(
        &f.pw_lib(&wallet),
        platform_wallet::AssetLockFundingType::AssetLockAddressTopUp,
    ));
    assert!(
        matches!(r, Err(FundError::Refused(PlatformError::WalletNotFound))),
        "{r:?}"
    );
}
