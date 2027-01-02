//! An identity top-up cut off between its Core payment and its Platform
//! step, on an install restored from the recovery phrase: the restore's
//! bring-up finds the identity, its scan finds the lock transaction, and
//! the lock must be tracked as that identity's top-up.

use std::sync::{Arc, Barrier, Mutex, mpsc};
use std::time::{Duration, Instant};

use dashcore::blockdata::transaction::special_transaction::TransactionPayload;
use dashcore::bls_sig_utils::BLSSignature;
use dashcore::ephemerealdata::chain_lock::ChainLock;
use dashcore::transaction::special_transaction::asset_lock::AssetLockPayload;
use dashcore::{Address, BlockHash, OutPoint, ScriptBuf, Transaction, TxIn, TxOut, Txid};
use dpp::identity::Identity;
use dpp::identity::v0::IdentityV0;
use dw_vault::VaultSigner;
use key_wallet::account::AccountType;
use key_wallet::managed_account::managed_account_trait::ManagedAccountTrait;
use key_wallet::wallet::ManagedWalletInfo;
use key_wallet::wallet::initialization::WalletAccountCreationOptions;
use key_wallet::{Mnemonic, Network, Wallet};
use platform_wallet::changeset::{
    AssetLockChangeSet, PlatformWalletChangeSet, PlatformWalletPersistence,
};
use platform_wallet::key_wallet_manager::WalletInterface;
use platform_wallet::manager::startup::{WalletStartupOutcome, WalletStartupStatus};
use platform_wallet::{
    AssetLockFundingType, AssetLockStatus, PlatformWalletInfo, TrackedAssetLock,
    UNKNOWN_REGISTRATION_SLOT,
};

use super::credits::{TopUpOutcome, TopUpState};
use super::errors::{CreditsError, PlatformError};
use super::flows::{DispatchState, FlowKind};
use super::lease::table::LeaseTable;
use super::lease::{FundingKey, Lease};
use super::recovery::{BoxedFuture, MockPlatform};
use super::registration_flow::{FundError, LockStatus, PwLib, RegistrationLib};
use super::restored_locks;
use super::runtime::guard;
use super::startup::StartupStatus;
use super::topup::{self, TopUpLib, top_up_step};
use super::topup_tests::{Fixture, PASS, PHRASE, fixture, fixture_with, options};
use crate::mempool_sync_tests::stuck_lock_repair_tests::{never_sent::Peer, registration_step};
use crate::mempool_sync_tests::{deliver, mined};
use crate::session::Manager;
use crate::{EngineError, WalletId};

const DUFFS: u64 = 5_000_000;
const COIN: u64 = 100_000_000;
const COIN_AT: u32 = 10;
const IDENTITY: [u8; 32] = [7; 32];

/// Platform finds one identity of the seed at `index`, as a restore's
/// discovery does.
struct Finds {
    index: u32,
}

impl MockPlatform for Finds {
    fn bring_up(
        &self,
        manager: Arc<Manager>,
        id: WalletId,
    ) -> BoxedFuture<Result<WalletStartupOutcome, EngineError>> {
        let index = self.index;
        Box::pin(async move {
            hold_identity(&manager, id, index).await;
            Ok(WalletStartupOutcome {
                status: WalletStartupStatus::Ready,
                identity_id: Some(IDENTITY.into()),
                discovery_attempts: 1,
                dashpay_sync_ran: true,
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

async fn hold_identity(manager: &Manager, id: WalletId, index: u32) {
    hold_identity_as(manager, id, IDENTITY, index).await;
}

pub(super) async fn hold_identity_as(manager: &Manager, id: WalletId, raw: [u8; 32], index: u32) {
    let wallet = manager.get_wallet(&id.0).await.expect("wallet");
    let wm = manager.wallet_manager_arc();
    let mut wm = wm.write().await;
    let info = wm.get_wallet_info_mut(&id.0).expect("wallet info");
    if (info.identity_manager)
        .managed_identity(&raw.into())
        .is_some()
    {
        return;
    }
    let identity = Identity::V0(IdentityV0 {
        id: raw.into(),
        public_keys: Default::default(),
        balance: 1_000,
        revision: 0,
    });
    (info.identity_manager)
        .add_identity(identity, index, id.0, wallet.persister())
        .unwrap();
}

/// The credit address `account`'s key `at` pays, derived from the phrase as
/// the install that built the lock did, apart from the wallet under test.
fn credit_address(account: AccountType, at: u32) -> Address {
    let phrase = Mnemonic::from_phrase(PHRASE).unwrap();
    let mut wallet = Wallet::from_mnemonic(
        phrase,
        Network::Regtest,
        WalletAccountCreationOptions::Default,
    )
    .unwrap();
    if !wallet.accounts.contains_account_type(&account) {
        wallet.add_account(account, None).unwrap();
    }
    let info = ManagedWalletInfo::from_wallet(&wallet, 0);
    let found = (info.accounts.all_accounts().into_iter())
        .find(|a| a.managed_account_type().to_account_type() == account)
        .expect("the funding account");
    let mut pool = found.managed_account_type().address_pools()[0].clone();
    pool.generate_addresses(at + 1, &wallet.key_source_for_account(account))
        .unwrap();
    pool.address_at_index(at).unwrap()
}

fn top_up_account(index: u32) -> AccountType {
    AccountType::IdentityTopUp {
        registration_index: key_wallet::ChildIndex::new_const(index),
    }
}

/// Coin `n` paid to the wallet.
fn pays(to: ScriptBuf, n: u32) -> Transaction {
    Transaction {
        version: 2,
        lock_time: 0,
        input: vec![TxIn {
            previous_output: OutPoint::new(Txid::from_byte_array([9; 32]), n),
            ..Default::default()
        }],
        output: vec![TxOut {
            value: COIN,
            script_pubkey: to,
        }],
        special_transaction_payload: None,
    }
}

/// The lock transaction an earlier install sent: it spends `coin` and
/// credits `credit`.
fn lock(coin: &Transaction, credit: &Address) -> Transaction {
    Transaction {
        version: 3,
        lock_time: 0,
        input: vec![TxIn {
            previous_output: OutPoint::new(coin.txid(), 0),
            ..Default::default()
        }],
        output: vec![TxOut {
            value: DUFFS,
            script_pubkey: ScriptBuf::new_op_return(&[]),
        }],
        special_transaction_payload: Some(TransactionPayload::AssetLockPayloadType(
            AssetLockPayload {
                version: 1,
                credit_outputs: vec![TxOut {
                    value: DUFFS,
                    script_pubkey: credit.script_pubkey(),
                }],
            },
        )),
    }
}

fn eventually(what: &str, mut done: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done() {
        if Instant::now() >= deadline {
            eprintln!("timed out: {what}");
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    true
}

impl Fixture {
    fn has_account(&self, index: u32) -> bool {
        self.engine.block_on(async {
            let wallet = self.session.wallet(&self.wallet).await.unwrap();
            let state = wallet.state().await;
            (state.core_wallet.accounts.identity_topup)
                .contains_key(&key_wallet::ChildIndex::new_const(index))
        })
    }

    /// The restore's bring-up, which finds the identity at `index`.
    fn bring_up(&self, index: u32) {
        self.bring_up_to(index, &[StartupStatus::Ready]);
    }

    fn bring_up_to(&self, index: u32, ends: &[StartupStatus]) {
        let s = &self.session;
        *guard(&s.platform.recovery.mock) = Some(Arc::new(Finds { index }));
        self.engine.block_on(s.start_spv()).unwrap();
        assert!(eventually("the bring-up", || {
            s.dashpay_startup(&self.wallet)
                .is_ok_and(|s| ends.contains(&s.startup))
        }));
    }

    /// SPV's start is over.
    fn sync_started(&self) {
        let leases = &self.session.leases;
        assert!(eventually("the start's pass", || leases.passes_ended()));
    }

    /// The scan finds a coin of the wallet, then the lock transaction that
    /// spent it to credit `credit`, in a block the next ChainLock covers.
    fn scan(&self, credit: &Address) -> Transaction {
        self.scan_at(COIN_AT, credit)
    }

    fn scan_at(&self, height: u32, credit: &Address) -> Transaction {
        let coin = pays(self.receive_script(), height);
        let lock = lock(&coin, credit);
        let (engine, s, id) = (&self.engine, &self.session, self.wallet);
        mined(engine, s, id, height, vec![coin]);
        mined(engine, s, id, height + 1, vec![lock.clone()]);
        self.chain_lock(height + 1);
        lock
    }

    fn receive_script(&self) -> ScriptBuf {
        let to = (self.engine)
            .block_on(self.session.current_receive_address(self.wallet))
            .unwrap();
        (to.address)
            .parse::<Address<dashcore::address::NetworkUnchecked>>()
            .unwrap()
            .assume_checked()
            .script_pubkey()
    }

    fn chain_lock(&self, block_height: u32) {
        let (engine, s, id) = (&self.engine, &self.session, self.wallet);
        deliver(engine, s, id, move |wm| {
            Box::pin(async move {
                wm.apply_chain_lock(ChainLock {
                    block_height,
                    block_hash: BlockHash::all_zeros(),
                    signature: BLSSignature::from([0; 96]),
                });
            })
        });
    }

    /// The wallet's filter checkpoint.
    fn synced_height(&self) -> u32 {
        self.engine.block_on(async {
            let wallet = self.session.wallet(&self.wallet).await.unwrap();
            let state = wallet.state().await;
            state.core_wallet.metadata.synced_height
        })
    }

    fn tracked(&self) -> Vec<TrackedAssetLock> {
        self.engine.block_on(async {
            let manager = self.session.manager().unwrap();
            let wallet = manager.get_wallet(&self.wallet.0).await.unwrap();
            wallet.asset_locks().list_tracked_locks().await
        })
    }

    fn finds(&self, lock: &Transaction, funding: AssetLockFundingType, index: u32) -> bool {
        eventually("the lock is tracked", || {
            self.tracked().iter().any(|l| {
                l.out_point == OutPoint::new(lock.txid(), 0)
                    && l.funding_type == funding
                    && l.identity_index == index
                    && l.amount == DUFFS
            })
        })
    }

    /// Whether the lock is tracked final, with its proof.
    fn final_lock(&self, lock: &Transaction) -> bool {
        eventually("the lock is final", || {
            self.tracked().iter().any(|l| {
                l.out_point.txid == lock.txid()
                    && l.status == AssetLockStatus::RecoveredFromChain
                    && l.proof.is_some()
            })
        })
    }

    fn stopped(self) {
        let _ = self.engine.block_on(self.session.stop_spv());
        self.engine.block_on(self.engine.shutdown()).unwrap();
    }
}

/// A registration's lock, whose account every wallet has, comes back from
/// the same scan: what a top-up's is measured against.
#[test]
fn a_restore_finds_a_registration_cut_off_before_platform() {
    let f = fixture(false);
    f.bring_up(0);
    let sent = f.scan(&credit_address(AccountType::IdentityRegistration, 0));
    assert!(f.finds(
        &sent,
        AssetLockFundingType::IdentityRegistration,
        UNKNOWN_REGISTRATION_SLOT
    ));
    let (known, next) = f.engine.block_on(async {
        let (_, lib) = PwLib::open(&f.session, f.wallet).await.unwrap();
        let ledger = super::registration::ledger(&f.session, f.wallet, &lib).await;
        let ledger = ledger.unwrap();
        (ledger.locks()[0].known_index(), ledger.next_index().ok())
    });
    assert_eq!(known, None, "nothing on the chain tells its index");
    assert_eq!(next, Some(1), "a new registration still has an index");
    f.stopped();
}

/// Registrations no block shows used keys too: a lock further on than the
/// account's first keys is found and stored, and its key stays used.
#[test]
fn a_cut_off_registration_after_unseen_ones_is_found() {
    let mut f = fixture(false);
    let locks = [5, 30].map(|k| {
        let to = credit_address(AccountType::IdentityRegistration, k);
        f.scan_at(COIN_AT + 10 * k, &to)
    });
    let found = |f: &Fixture| {
        locks.iter().all(|lock| {
            f.finds(
                lock,
                AssetLockFundingType::IdentityRegistration,
                UNKNOWN_REGISTRATION_SLOT,
            ) && f.final_lock(lock)
        })
    };
    f.bring_up(0);
    assert!(found(&f));
    let _ = f.engine.block_on(f.session.stop_spv());
    f.reopen(None);
    assert!(found(&f));
    let used: Vec<usize> = (f.registration_keys().into_iter().enumerate())
        .filter_map(|(k, used)| used.then_some(k))
        .collect();
    assert_eq!(used, [5, 30]);
    f.stopped();
}

/// A lock in a block pays a key no look has found yet: a new registration takes
/// the one after it.
#[test]
fn a_registration_leaves_the_keys_of_earlier_ones_alone() {
    let f = fixture(false);
    for (height, k) in [(COIN_AT, 5), (COIN_AT + 10, 30)] {
        f.scan_at(
            height,
            &credit_address(AccountType::IdentityRegistration, k),
        );
    }
    let (engine, s, id) = (&f.engine, &f.session, f.wallet);
    for first in [0, 6] {
        engine.block_on(async {
            let wallet = s.wallet(&id).await.unwrap();
            let mut state = wallet.state_mut().await;
            let accounts = &mut state.core_wallet.accounts;
            let account = accounts.identity_registration.as_mut().unwrap();
            for _ in 0..5 {
                let address = account.next_address(None).unwrap();
                account.mark_address_used(&address);
            }
        });
        let registration = AssetLockFundingType::IdentityRegistration;
        (engine.block_on(restored_locks::add_keys(s, id, registration, 0))).unwrap();
        let keys = f.registration_keys();
        assert!(keys[first..first + 5].iter().all(|used| *used), "{keys:?}");
        let next = keys.iter().position(|used| !used);
        assert_eq!(next, Some(first + 5 + usize::from(first == 0)), "{keys:?}");
        assert!(keys[30]);
    }
    f.stopped();
}

/// The library starts the registration account with five keys: after as many
/// locks the wallet saw in no mempool and no block, the next registration
/// still has one.
#[test]
fn a_registration_after_five_unseen_ones_finds_a_key() {
    let f = fixture(false);
    let coin = pays(f.receive_script(), 1);
    mined(&f.engine, &f.session, f.wallet, COIN_AT, vec![coin]);
    f.bring_up(3);
    f.sync_started();
    let step = registration_step(&f.engine, &f.session, f.wallet);
    let funded = f.engine.block_on(async {
        let wallet = f.session.wallet(&f.wallet).await.unwrap();
        {
            let mut state = wallet.state_mut().await;
            let accounts = &mut state.core_wallet.accounts;
            let account = accounts.identity_registration.as_mut().unwrap();
            while let Ok(address) = account.next_address(None) {
                account.mark_address_used(&address);
            }
        }
        let grant = f.grant(DUFFS + COIN);
        let lease = (f.session)
            .begin_lease(f.wallet, FlowKind::Registration, &[grant])
            .await
            .unwrap();
        let (_, lib) = PwLib::open(&f.session, f.wallet).await.unwrap();
        let key = FundingKey {
            funding_type: AssetLockFundingType::IdentityRegistration,
            identity_index: 0,
            account: 0,
        };
        let permit = RegistrationLib::funding_permit(&lib, &lease, step, key, DUFFS)
            .await
            .unwrap();
        let funded = RegistrationLib::fund(&lib, DUFFS, 0, &permit).await;
        permit.finish_funded(&funded).await;
        funded
    });
    assert!(not_sent(&funded), "{funded:?}");
    f.stopped();
}

#[test]
fn a_restore_that_finds_the_identity_first_finds_its_cut_off_top_up() {
    let f = fixture(false);
    f.bring_up(3);
    let sent = f.scan(&credit_address(top_up_account(3), 0));
    assert!(f.finds(&sent, AssetLockFundingType::IdentityTopUp, 3));
    assert!(f.final_lock(&sent));
    f.stopped();
}

/// The scan passed the lock before the identity was known: it is found among
/// the transactions already stored, and the scan does not start over.
#[test]
fn a_restore_that_scans_first_finds_the_identitys_cut_off_top_up() {
    let f = fixture(false);
    let sent = f.scan(&credit_address(top_up_account(3), 0));
    let synced = f.synced_height();
    f.bring_up(3);
    assert!(f.finds(&sent, AssetLockFundingType::IdentityTopUp, 3));
    assert!(f.final_lock(&sent));
    assert_eq!(f.synced_height(), synced, "no second scan");
    f.stopped();
}

/// The dashwallet-ios v9.1.6 and dash-wallet v12.1.1 apps top identity `i`
/// up with key `k` of `m/9'/coin'/5'/2'/i'` (`IdentityTopUp` in the SDKs they
/// pin). These addresses are [`PHRASE`]'s at that path, computed apart from
/// this code: a top-up one of those apps left unfinished is found here.
#[test]
fn a_top_up_an_official_app_left_unfinished_is_found() {
    // m/9'/1'/5'/2'/3'/0 and m/9'/1'/5'/2'/3'/1
    let theirs = [
        "yZGa5nEcQbebnEvpMMjBLvkBwNXANgveYc",
        "yWeZCM8yAPp5d5CG86wdjDpbXUtEv1T2os",
    ];
    let f = fixture(false);
    let sent = [0, 1].map(|k| {
        let to = (theirs[k].parse::<Address<dashcore::address::NetworkUnchecked>>())
            .unwrap()
            .assume_checked();
        f.scan_at(COIN_AT + 10 * k as u32, &to)
    });
    f.bring_up(3);
    for lock in &sent {
        assert!(f.finds(lock, AssetLockFundingType::IdentityTopUp, 3));
        assert!(f.final_lock(lock));
    }
    f.stopped();
}

/// An identity topped up more often than the window of keys the account
/// starts with: each lock found moves the window on.
#[test]
fn a_cut_off_top_up_past_the_first_keys_is_found() {
    let f = fixture(false);
    let account = top_up_account(3);
    let locks: Vec<_> = (0..12)
        .map(|k| f.scan_at(COIN_AT + 10 * k, &credit_address(account, k)))
        .collect();
    f.bring_up(3);
    for lock in &locks {
        assert!(f.finds(lock, AssetLockFundingType::IdentityTopUp, 3));
    }
    f.stopped();
}

/// Top-ups whose sends no block shows used keys too: a lock further on than
/// the window is found, and the next top-up still takes the first free key.
#[test]
fn a_cut_off_top_up_after_unsent_ones_is_found() {
    let mut f = fixture(false);
    let coin = pays(f.receive_script(), 1);
    mined(&f.engine, &f.session, f.wallet, COIN_AT - 1, vec![coin]);
    let account = top_up_account(3);
    let far = [2, 20, 45];
    let locks = far.map(|k| f.scan_at(COIN_AT + 10 * k, &credit_address(account, k)));
    f.bring_up(3);
    for lock in &locks {
        assert!(f.finds(lock, AssetLockFundingType::IdentityTopUp, 3));
    }
    let used = |f: &Fixture| -> Vec<usize> {
        let keys = f.keys(3).into_iter().enumerate();
        keys.filter_map(|(k, used)| used.then_some(k)).collect()
    };
    let _ = f.engine.block_on(f.session.stop_spv());
    f.reopen(None);
    assert_eq!(used(&f), [2, 20, 45], "stored");
    f.sends(3, false);
    assert_eq!(used(&f), [0, 2, 20, 45]);
    f.stopped();
}

/// Which keys of the top-up account at `index` are used.
fn used_keys(info: &PlatformWalletInfo, index: u32) -> Vec<bool> {
    let account =
        &info.core_wallet.accounts.identity_topup[&key_wallet::ChildIndex::new_const(index)];
    let pools = account.managed_account_type().address_pools();
    let keys = pools[0].addresses().values();
    keys.map(|k| k.is_used()).collect()
}

impl Fixture {
    /// [`Self::keys`] of the registration account.
    fn registration_keys(&self) -> Vec<bool> {
        self.engine.block_on(async {
            let wallet = self.session.wallet(&self.wallet).await.unwrap();
            let state = wallet.state().await;
            let account = state.core_wallet.accounts.identity_registration.as_ref();
            let pools = account.unwrap().managed_account_type().address_pools();
            let keys = pools[0].addresses().values();
            keys.map(|k| k.is_used()).collect()
        })
    }

    /// The keys of identity `index`'s top-up account in order: whether each
    /// is used.
    fn keys(&self, index: u32) -> Vec<bool> {
        self.engine.block_on(async {
            let wallet = self.session.wallet(&self.wallet).await.unwrap();
            used_keys(&*wallet.state().await, index)
        })
    }

    /// [`Self::keys`] without waiting: `None` while another has the wallet.
    fn keys_now(&self, index: u32) -> Option<Vec<bool>> {
        let wallets = self.session.manager().unwrap().wallet_manager_arc();
        let wallets = wallets.try_read().ok()?;
        let info = wallets.get_wallet_info(&self.wallet.0).unwrap();
        Some(used_keys(info, index))
    }

    /// Lets no DashPay pass start by itself, once the first one ended: that
    /// one starts a while after the bring-up.
    fn no_dashpay_passes(&self) {
        let manager = self.session.manager().unwrap();
        let passes = manager.dashpay_sync();
        let ended = || passes.last_sync_unix_seconds().is_some();
        assert!(eventually("the first DashPay pass", ended));
        assert!(self.engine.block_on(passes.quiesce()));
    }

    /// The store of the next refused top-up's end waits: at the first
    /// barrier it is reached, at the second it goes on.
    fn hold_next_end(&self) -> Arc<(Barrier, Barrier)> {
        let ends = |c: &PlatformWalletChangeSet| {
            (c.asset_locks.as_ref()).is_some_and(|locks| !locks.removed.is_empty())
        };
        let held = Arc::new((Barrier::new(2), Barrier::new(2)));
        let store = self.session.live().unwrap().store;
        *store.hold_store.lock().unwrap() = Some((Box::new(ends), Arc::clone(&held)));
        held
    }

    /// A top-up as the library runs it, without a permit; whether it was
    /// refused, as no peer is there to take it.
    fn refused(&self, lib: &PwLib, signer: &VaultSigner, index: u32) -> bool {
        self.engine.block_on(async {
            (restored_locks::add_keys(
                &self.session,
                self.wallet,
                AssetLockFundingType::IdentityTopUp,
                index,
            )
            .await)
                .unwrap();
            let top_up = AssetLockFundingType::IdentityTopUp;
            (lib.wallet.asset_locks())
                .create_funded_asset_lock_proof(DUFFS, 0, top_up, index, signer)
                .await
                .is_err()
        })
    }

    /// A lease for `duffs` of top-ups, and the real library.
    async fn top_up_lease(&self, duffs: u64) -> (Lease, PwLib) {
        let grant = self.grant(duffs + COIN);
        let lease = (self.session)
            .begin_lease(self.wallet, FlowKind::TopUp, &[grant])
            .await
            .unwrap();
        let (_, lib) = PwLib::open(&self.session, self.wallet).await.unwrap();
        (lease, lib)
    }

    /// The real library funds a top-up of identity `index`, as an `earlier`
    /// version of the app did or as this one. No peer is there: one that is
    /// built is refused at its broadcast.
    fn fund(&self, index: u32, earlier: bool) -> Result<OutPoint, FundError> {
        self.engine.block_on(async {
            let (lease, lib) = self.top_up_lease(DUFFS).await;
            let key = FundingKey {
                funding_type: AssetLockFundingType::IdentityTopUp,
                identity_index: index,
                account: 0,
            };
            let step = top_up_step(index, 0);
            let permit = TopUpLib::funding_permit(&lib, &lease, step, key, DUFFS)
                .await
                .unwrap();
            let funded = match earlier {
                true => lib.fund_lock(key.funding_type, DUFFS, index, &permit).await,
                false => TopUpLib::fund(&lib, DUFFS, index, &permit).await,
            };
            permit.finish_funded(&funded).await;
            funded
        })
    }
}

impl Fixture {
    /// A top-up of identity `index` that reaches the network: built by the
    /// library, which with no peer drops it and hands its key back, then its
    /// key stored as used, as one that was sent leaves it.
    fn sends(&self, index: u32, earlier: bool) {
        let before = self.keys(index);
        let funded = self.fund(index, earlier);
        assert!(not_sent(&funded), "{funded:?}");
        let after = self.keys(index);
        assert_eq!(after[..before.len()], before, "its key is free again");
        self.engine.block_on(async {
            let wallet = self.session.wallet(&self.wallet).await.unwrap();
            let mut state = wallet.state_mut().await;
            let at = key_wallet::ChildIndex::new_const(index);
            let accounts = &mut state.core_wallet.accounts.identity_topup;
            let account = accounts.get_mut(&at).unwrap();
            let (_, address) = account.peek_next_path().unwrap();
            account.mark_address_used(&address);
            let changes = PlatformWalletChangeSet {
                account_address_pools: restored_locks::pool_entries(account),
                ..Default::default()
            };
            let store = self.session.live().unwrap().store;
            store.store(self.wallet.0, changes).unwrap();
        });
    }
}

/// Built, and refused at the broadcast for want of a peer.
fn not_sent(funded: &Result<OutPoint, FundError>) -> bool {
    matches!(
        funded,
        Err(FundError::Rejected(PlatformError::ContextUnavailable))
    )
}

/// The library starts a top-up account with five keys and adds none for the
/// top-ups it sent, so the app does before each, also for a wallet an
/// earlier version left without a key.
#[test]
fn a_seventh_top_up_of_an_identity_finds_a_key() {
    for earlier in [false, true] {
        let mut f = fixture(false);
        let coin = pays(f.receive_script(), 1);
        mined(&f.engine, &f.session, f.wallet, COIN_AT, vec![coin]);
        f.bring_up(3);
        assert!(eventually("the account", || f.has_account(3)));
        f.sync_started();
        for _ in 1..=5 {
            f.sends(3, earlier);
        }
        if earlier {
            let stuck = f.fund(3, earlier);
            assert!(matches!(stuck, Err(FundError::NotSent(_))), "{stuck:?}");
        }
        let _ = f.engine.block_on(f.session.stop_spv());
        f.reopen(None);

        let store = f.session.live().unwrap().store;
        *store.fail_store.lock().unwrap() = Some(Box::new(|c| {
            !c.account_address_pools.is_empty() && c.asset_locks.is_none()
        }));
        let before = f.keys(3);
        let refused = f.fund(3, false);
        assert!(
            matches!(
                refused,
                Err(FundError::Refused(PlatformError::Storage { .. }))
            ),
            "{refused:?}"
        );
        assert_eq!(f.keys(3), before, "a failed store adds no key");
        *store.fail_store.lock().unwrap() = None;
        drop(store);
        for used in 6..=7 {
            f.sends(3, false);
            let keys = f.keys(3);
            assert!(keys[..used].iter().all(|used| *used), "the next key each");
            assert!(!keys[used..].contains(&true), "{keys:?}");
        }
        let _ = f.engine.block_on(f.session.stop_spv());
        f.reopen(None);
        let used = f.keys(3).iter().filter(|used| **used).count();
        assert_eq!(used, 7, "the added keys were stored");
        f.stopped();
    }
}

/// The library picks a key and marks it under one lock, so two top-ups at
/// once that both need a new key pay one each: the second is built while the
/// first, refused at its broadcast, still has its key. In the app the second
/// waits for the first one's permit already; here they run without one.
#[test]
fn two_top_ups_at_once_take_two_keys() {
    let f = fixture(false);
    let coins = (1..=2).map(|n| pays(f.receive_script(), n)).collect();
    mined(&f.engine, &f.session, f.wallet, COIN_AT, coins);
    f.bring_up(3);
    assert!(eventually("the account", || f.has_account(3)));
    f.sync_started();
    f.no_dashpay_passes();
    for _ in 0..5 {
        f.sends(3, true);
    }
    assert_eq!(f.keys(3), [true; 5]);
    let (lease, lib) = f.engine.block_on(f.top_up_lease(2 * DUFFS));
    let signer = lease.uncounted_funding_signer().unwrap();
    let store = f.session.live().unwrap().store;
    let paid = Arc::new(Mutex::new(Vec::new()));
    let pays = Arc::clone(&paid);
    *store.fail_store.lock().unwrap() = Some(Box::new(move |c| {
        let locks = c.asset_locks.iter().flat_map(|l| l.asset_locks.values());
        for lock in locks {
            let outputs = match &lock.transaction.special_transaction_payload {
                Some(TransactionPayload::AssetLockPayloadType(p)) => &p.credit_outputs,
                other => panic!("{other:?}"),
            };
            pays.lock().unwrap().push(outputs[0].script_pubkey.clone());
        }
        false
    }));
    let held = f.hold_next_end();
    let top_up = || f.refused(&lib, &signer, 3);
    let (a, b) = std::thread::scope(|t| {
        let first = t.spawn(top_up);
        held.0.wait();
        let second = t.spawn(top_up);
        // Without waiting, as the store is held until this ends.
        let taken = eventually("a key each", || {
            (f.keys_now(3)).is_some_and(|keys| keys.iter().filter(|used| **used).count() == 7)
        });
        held.1.wait();
        assert!(taken);
        (first.join().unwrap(), second.join().unwrap())
    });
    assert!(a && b, "no peer");
    drop(lib);
    let paid = paid.lock().unwrap().clone();
    assert_eq!(paid.len(), 2);
    assert_ne!(paid[0], paid[1], "a key each");
    assert_eq!(f.keys(3)[..5], [true; 5]);
    f.stopped();
}

/// A store write that takes long holds up a read of the wallet only until it
/// ends, also with another write waiting its turn behind it. The balance the
/// app shows waits for neither.
#[test]
fn a_slow_store_holds_up_the_wallet_only_while_it_writes() {
    let f = fixture(false);
    let coin = pays(f.receive_script(), 1);
    mined(&f.engine, &f.session, f.wallet, COIN_AT, vec![coin]);
    f.bring_up(3);
    assert!(eventually("the account", || f.has_account(3)));
    f.sync_started();
    f.no_dashpay_passes();
    let before = f.keys(3);
    let (lease, lib) = f.engine.block_on(f.top_up_lease(DUFFS));
    let signer = lease.uncounted_funding_signer().unwrap();
    let manager = f.session.manager().unwrap();
    let held = f.hold_next_end();
    let (balance_read, balance) = mpsc::channel();
    let (keys_read, keys) = mpsc::channel();
    std::thread::scope(|t| {
        t.spawn(|| assert!(f.refused(&lib, &signer, 3), "no peer"));
        held.0.wait();
        t.spawn(|| f.engine.block_on(manager.dashpay_sync().sync_now()));
        let has_wallet = eventually("the pass has the wallet", || {
            (0..20).all(|_| {
                std::thread::sleep(Duration::from_millis(10));
                f.keys_now(3).is_none()
            })
        });
        t.spawn(|| balance_read.send(f.session.balances(&f.wallet).unwrap()));
        t.spawn(|| keys_read.send(f.keys(3)));
        let shown = balance.recv_timeout(Duration::from_secs(10));
        let early = keys.recv_timeout(Duration::from_millis(500));
        held.1.wait();
        let read = early.or_else(|_| keys.recv_timeout(Duration::from_secs(20)));
        assert!(has_wallet);
        assert!(shown.expect("no wait").is_some());
        assert_eq!(read.expect("the write ended").len(), before.len());
    });
    assert_eq!(f.keys(3), before);
    drop(lib);
    f.stopped();
}

/// A top-up that no peer was there for has its key free again
/// ([`Fixture::sends`]). One whose lock a peer was given without an answer
/// keeps its key used, for no later top-up to pay it: while the answer is
/// awaited, when the app stops then, when none came, and after a start.
#[test]
fn an_unanswered_top_up_keeps_its_key_used() {
    let peer = Peer::new();
    let opts = crate::SessionOptions {
        spv_peers: vec![peer.at.to_string()],
        ..options()
    };
    let mut f = fixture_with(false, opts);
    let coin = pays(f.receive_script(), 1);
    mined(&f.engine, &f.session, f.wallet, COIN_AT, vec![coin]);
    f.bring_up(3);
    assert!(eventually("the account", || f.has_account(3)));
    f.sync_started();
    let connected = || f.session.sync_snapshot().unwrap().connected_peers == 1;
    assert!(eventually("the peer", connected));
    let unused = f.keys(3).len();
    assert_eq!(f.keys(3), vec![false; unused]);
    let used = |f: &Fixture| {
        let keys = f.keys(3);
        assert!(keys[0], "{keys:?}");
        assert!(keys[1..].iter().all(|used| !used), "{keys:?}");
        assert_eq!(f.tracked().len(), 1, "its lock is known");
    };
    let (out, stopped) = std::thread::scope(|t| {
        let funded = t.spawn(|| f.fund(3, true));
        let out = eventually("the lock is out", || !peer.got().is_empty());
        let stopped = out.then(|| f.crashed());
        (funded.join().unwrap(), stopped)
    });
    let stopped = stopped.expect("the peer has the lock");
    used(&stopped);
    stopped.stopped();
    assert!(out.is_err() && !not_sent(&out), "no answer: {out:?}");
    used(&f);
    let _ = f.engine.block_on(f.session.stop_spv());
    f.reopen(None);
    used(&f);
    f.stopped();
}

/// What a restore found is stored: a restart has the account and the lock
/// with no look at the chain, and no key.
#[test]
fn a_found_top_up_is_still_there_after_a_restart() {
    let mut f = fixture(false);
    let sent = f.scan(&credit_address(top_up_account(3), 0));
    f.bring_up(3);
    assert!(f.final_lock(&sent));
    let _ = f.engine.block_on(f.session.stop_spv());
    f.reopen(None);
    assert!(f.finds(&sent, AssetLockFundingType::IdentityTopUp, 3));
    f.stopped();
}

/// A lock applied before the last start is out of the library's list but
/// not of the store: it is not taken for one a restore found.
#[test]
fn an_applied_top_up_is_not_found_again_after_a_restart() {
    let mut f = fixture(false);
    let sent = f.scan(&credit_address(top_up_account(3), 0));
    f.bring_up(3);
    assert!(f.final_lock(&sent));
    let mut applied = f.tracked().remove(0);
    applied.status = AssetLockStatus::Consumed;
    let changes = PlatformWalletChangeSet {
        asset_locks: Some(AssetLockChangeSet {
            asset_locks: [(applied.out_point, (&applied).into())].into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    (f.session.live().unwrap().store)
        .store(f.wallet.0, changes)
        .unwrap();
    let _ = f.engine.block_on(f.session.stop_spv());
    f.reopen(None);
    assert!(f.tracked().is_empty(), "the library lists it no more");
    let found = (f.engine).block_on(restored_locks::track_found(&f.session, f.wallet));
    assert!(!found.tracked && f.tracked().is_empty());
    f.stopped();
}

/// The account needs the seed: a restore behind a lock finds nothing yet,
/// and the unlock finds it.
#[test]
fn a_locked_wallet_finds_its_cut_off_top_up_at_the_unlock() {
    let f = fixture(true);
    let sent = f.scan(&credit_address(top_up_account(3), 0));
    f.session.lock_vault_sync().unwrap();
    f.bring_up(3);
    let look = || {
        f.engine.block_on(async {
            restored_locks::adopt_accounts(&f.session, f.wallet).await;
            restored_locks::track_found(&f.session, f.wallet).await
        })
    };
    assert_eq!(look(), restored_locks::Found::default());
    assert!(f.tracked().is_empty());

    (f.engine)
        .block_on((f.session).vault_op(|v| v.unlock(PASS, dw_vault::UnlockScope::Full)))
        .unwrap();
    assert!(f.finds(&sent, AssetLockFundingType::IdentityTopUp, 3));
    f.stopped();
}

/// A lock whose block has no ChainLock yet is waited for, then found.
#[test]
fn a_cut_off_top_up_is_found_once_its_block_is_final() {
    let f = fixture(false);
    let coin = pays(f.receive_script(), 1);
    let sent = lock(&coin, &credit_address(top_up_account(3), 0));
    let (engine, s, id) = (&f.engine, &f.session, f.wallet);
    mined(engine, s, id, COIN_AT, vec![coin]);
    mined(engine, s, id, COIN_AT + 1, vec![sent.clone()]);
    let manager = s.manager().unwrap();
    engine.block_on(hold_identity(&manager, id, 3));
    let look = || {
        engine.block_on(async {
            restored_locks::adopt_accounts(s, id).await;
            let found = restored_locks::track_found(s, id).await;
            (found.tracked, found.waiting)
        })
    };
    assert_eq!(look(), (false, true));
    f.chain_lock(COIN_AT + 1);
    assert_eq!(look(), (true, false));
    assert_eq!(look(), (false, false));
    assert!(f.finds(&sent, AssetLockFundingType::IdentityTopUp, 3));
    f.stopped();
}

/// The store refuses the account, then the lock: neither is half added, and
/// the next look adds it.
#[test]
fn a_store_that_fails_leaves_nothing_half_added() {
    let f = fixture(false);
    let sent = f.scan(&credit_address(top_up_account(3), 0));
    let (engine, s, id) = (&f.engine, &f.session, f.wallet);
    let manager = s.manager().unwrap();
    engine.block_on(hold_identity(&manager, id, 3));
    let store = s.live().unwrap().store;
    let fails = |on: fn(&PlatformWalletChangeSet) -> bool| {
        *store.fail_store.lock().unwrap() = Some(Box::new(on));
    };
    let works = || *store.fail_store.lock().unwrap() = None;
    let adopt = || engine.block_on(restored_locks::adopt_accounts(s, id));
    let look = || engine.block_on(restored_locks::track_found(s, id));

    fails(|c| !c.account_registrations.is_empty());
    adopt();
    works();
    assert!(!look().tracked, "no account");
    adopt();
    fails(|c| c.asset_locks.is_some());
    let before = f.keys(3);
    let failed = look();
    assert!(!failed.tracked && failed.waiting, "it is looked at again");
    assert!(f.tracked().is_empty());
    assert_eq!(f.keys(3), before);
    works();
    assert!(look().tracked);
    assert!(f.finds(&sent, AssetLockFundingType::IdentityTopUp, 3));
    f.stopped();
}

/// What the registration ledger reads of a restore's lock: one the scan filed
/// InstantSend-locked with no proof has nothing to apply yet, and one
/// Platform proved used holds nothing up.
#[test]
fn a_restored_registration_lock_reads_as_what_is_known_of_it() {
    let f = fixture(false);
    let to = credit_address(AccountType::IdentityRegistration, 0).script_pubkey();
    let sent = super::unfinished_conformance::transaction(1, 1, DUFFS, &to);
    let row = super::unfinished_conformance::tracked(
        &sent,
        0,
        AssetLockFundingType::IdentityRegistration,
        AssetLockStatus::InstantSendLocked,
        false,
    );
    let read = |row: TrackedAssetLock| {
        f.engine.block_on(async {
            let (_, lib) = PwLib::open(&f.session, f.wallet).await.unwrap();
            let at = row.out_point;
            (lib.wallet.state_mut().await.tracked_asset_locks).insert(at, row);
            RegistrationLib::tracked_locks(&lib).await[0].status
        })
    };
    assert_eq!(read(row.clone()), LockStatus::Broadcast);
    let done = TrackedAssetLock {
        status: AssetLockStatus::RecoveredFromChain,
        ..row
    };
    assert_eq!(read(done.clone()), LockStatus::RecoveredFromChain);
    f.engine.block_on(restored_locks::record_used(
        &f.session,
        f.wallet,
        done.out_point,
    ));
    assert_eq!(read(done), LockStatus::Consumed);
}

/// A lock paying the key family older mobile apps used, which names no
/// identity, tops up the wallet's only one; with two, it is left alone.
#[test]
fn a_top_up_no_identity_owns_is_the_only_identitys() {
    // m/9'/1'/5'/2'/0
    let theirs = "ydcrLJm6LHF31Y9sM3MSzF772XgL795RQj";
    let f = fixture(false);
    let to = (theirs.parse::<Address<dashcore::address::NetworkUnchecked>>())
        .unwrap()
        .assume_checked();
    let sent = f.scan(&to);
    assert!(f.final_lock(&sent));
    let top_ups = || {
        f.engine.block_on(async {
            let (_, lib) = PwLib::open(&f.session, f.wallet).await.unwrap();
            let locks = TopUpLib::top_up_locks(&lib).await;
            locks.iter().map(|l| l.identity_index).collect::<Vec<_>>()
        })
    };
    let manager = f.session.manager().unwrap();
    f.engine.block_on(hold_identity(&manager, f.wallet, 3));
    assert!(top_ups().is_empty(), "discovery has not answered");
    f.bring_up(3);
    assert_eq!(top_ups(), [3]);
    f.engine
        .block_on(hold_identity_as(&manager, f.wallet, [8; 32], 4));
    assert!(top_ups().is_empty());
    f.stopped();
}

impl Fixture {
    /// The wallet removed and imported again with 30 addresses ahead, as an
    /// earlier build imported it.
    fn import_as_an_older_build(&self) {
        let wipe = (self.session.vault())
            .authorize(
                dw_vault::GrantPurpose::Wipe,
                Some(&self.wallet.0),
                dw_vault::Credential::None,
            )
            .unwrap()
            .id;
        self.engine.block_on(async {
            let s = &self.session;
            s.remove_wallet(self.wallet, wipe).await.unwrap();
            let options = crate::ImportOptions {
                birth_height: Some(0),
                lookahead: Some(30),
                ..Default::default()
            };
            let phrase = zeroize::Zeroizing::new(PHRASE.as_bytes().to_vec());
            let again = s.import_wallet(phrase, Default::default(), options).await;
            assert_eq!(again.unwrap(), self.wallet);
        });
    }

    /// Whether the wallet scans for what pays `script`.
    fn watches(&self, script: &ScriptBuf) -> bool {
        use key_wallet::managed_account::managed_account_trait::ManagedAccountTrait;
        self.engine.block_on(async {
            let wallet = self.session.wallet(&self.wallet).await.unwrap();
            let state = wallet.state().await;
            let accounts = &state.core_wallet.accounts;
            (accounts.standard_bip44_accounts[&key_wallet::ChildIndex::ZERO].all_script_pubkeys())
                .contains(script)
        })
    }

    /// Makes the stored wallet one an earlier build scanned to `height` with
    /// 30 addresses ahead, and opens it again: it replays from its birth.
    fn reopen_as_an_older_builds(&mut self, height: u32) {
        let (engine, s, id) = (&self.engine, Arc::clone(&self.session), self.wallet);
        mined(engine, &s, id, height, vec![pays(ScriptBuf::new(), 99)]);
        let scope = dw_appdb::local_scope(&id.to_string());
        engine
            .block_on(s.appdb_op(move |db| {
                db.set_setting(&scope, crate::keys::WIDE_SCAN_SETTING, Some("2:done"))
            }))
            .unwrap();
        engine.block_on(s.set_lookahead_row(id, None)).unwrap();
        let _ = engine.block_on(s.stop_spv());
        drop(s);
        self.reopen(None);
        assert_eq!(self.synced_height(), 0, "it replays from its birth");
    }
}

/// The first open after the update replays a wallet scanned 30 addresses
/// ahead: a top-up paid with a coin past them is found by that replay, with
/// no further restart.
#[test]
fn the_replay_of_an_older_wallet_finds_its_cut_off_top_up() {
    let mut f = fixture(false);
    let bip44 = AccountType::Standard {
        index: key_wallet::ChildIndex::ZERO,
        standard_account_type: key_wallet::account::StandardAccountType::BIP44Account,
    };
    let past = credit_address(bip44, 200).script_pubkey();
    f.import_as_an_older_build();
    assert!(!f.watches(&past), "the earlier build did not scan for it");
    let coin = pays(past.clone(), 1);
    let sent = lock(&coin, &credit_address(top_up_account(3), 0));
    let manager = f.session.manager().unwrap();
    f.engine.block_on(hold_identity(&manager, f.wallet, 3));
    drop(manager);
    f.reopen_as_an_older_builds(1_000);

    assert!(f.watches(&past));

    // A stored extended key reads back as Testnet's here on Regtest, so the
    // seed check after the bring-up does not match a reopened wallet.
    let ends = [StartupStatus::Ready, StartupStatus::SeedBindingUnverified];
    f.bring_up_to(3, &ends);
    assert!(f.tracked().is_empty(), "nothing is scanned yet");
    let (engine, s, id) = (&f.engine, &f.session, f.wallet);
    mined(engine, s, id, COIN_AT, vec![coin]);
    mined(engine, s, id, COIN_AT + 1, vec![sent.clone()]);
    f.chain_lock(1_000);
    mined(engine, s, id, 1_000, vec![pays(ScriptBuf::new(), 99)]);
    assert!(f.finds(&sent, AssetLockFundingType::IdentityTopUp, 3));
    assert!(f.final_lock(&sent));
    f.stopped();
}

/// The same replay over a finished registration and a finished top-up: the
/// library tracks both locks again, and neither is listed or in the way.
/// The identity tells that the registration worked; Platform is asked about
/// the top-up, which no journal of this install knows, once.
#[test]
fn the_replay_of_an_older_wallet_leaves_finished_locks_alone() {
    let mut f = fixture(false);
    let to = f.receive_script();
    let coins = [pays(to.clone(), 1), pays(to, 2)];
    let registration = lock(
        &coins[0],
        &credit_address(AccountType::IdentityRegistration, 0),
    );
    let top_up = lock(&coins[1], &credit_address(top_up_account(3), 0));
    let scan = |f: &Fixture| {
        let (engine, s, id) = (&f.engine, &f.session, f.wallet);
        mined(engine, s, id, COIN_AT, coins.to_vec());
        let locks = vec![registration.clone(), top_up.clone()];
        mined(engine, s, id, COIN_AT + 1, locks);
        f.chain_lock(1_000);
    };
    scan(&f);
    let at = OutPoint::new(registration.txid(), 0);
    let free = |f: &Fixture| {
        f.engine.block_on(async {
            let (_, lib) = PwLib::open(&f.session, f.wallet).await.unwrap();
            super::registration::restored_free(&f.session, f.wallet, &lib).await
        })
    };
    assert!(f.final_lock(&registration));
    assert_eq!(
        free(&f).proved,
        [at],
        "unfinished while its identity is not known"
    );
    // The identity that registration made.
    let identity = super::registration_flow::identity_for(at).to_buffer();
    let manager = f.session.manager().unwrap();
    (f.engine).block_on(hold_identity_as(&manager, f.wallet, identity, 3));
    drop(manager);
    f.engine.block_on(async {
        restored_locks::adopt_accounts(&f.session, f.wallet).await;
        restored_locks::track_found(&f.session, f.wallet).await;
    });
    assert!(f.finds(
        &registration,
        AssetLockFundingType::IdentityRegistration,
        UNKNOWN_REGISTRATION_SLOT
    ));
    assert!(f.finds(&top_up, AssetLockFundingType::IdentityTopUp, 3));
    for mut done in f.tracked() {
        done.status = AssetLockStatus::Consumed;
        let changes = PlatformWalletChangeSet {
            asset_locks: Some(AssetLockChangeSet {
                asset_locks: [(done.out_point, (&done).into())].into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        (f.session.live().unwrap().store)
            .store(f.wallet.0, changes)
            .unwrap();
    }
    f.reopen_as_an_older_builds(1_000);
    assert!(f.tracked().is_empty());

    scan(&f);
    assert!(f.finds(
        &registration,
        AssetLockFundingType::IdentityRegistration,
        UNKNOWN_REGISTRATION_SLOT
    ));
    f.engine.block_on(async {
        let (s, id) = (&f.session, f.wallet);
        restored_locks::adopt_accounts(s, id).await;
        let found = restored_locks::track_found(s, id).await;
        assert_eq!(found, restored_locks::Found::default());
        let (_, lib) = PwLib::open(s, id).await.unwrap();
        let top_ups = super::topup::to_check(s, id, &lib).await;
        let lock = OutPoint::new(top_up.txid(), 0);
        assert_eq!(top_ups.proved, [lock]);
        assert!(!top_ups.waiting);
        assert!(super::topup::pending(s, id, &lib).await.unwrap().is_empty());
        restored_locks::record_used(s, id, lock).await;
        let top_ups = super::topup::to_check(s, id, &lib).await;
        assert_eq!(top_ups, restored_locks::Restored::default());
        assert!(super::topup::pending(s, id, &lib).await.unwrap().is_empty());
    });
    assert_eq!(free(&f), restored_locks::Restored::default());
    f.stopped();
}

/// A wallet with one coin, whose identity is found and whose sync runs with no
/// peer: a lock that is handed over is refused.
fn ready_to_top_up(opts: crate::SessionOptions) -> Fixture {
    let f = fixture_with(false, opts);
    let coin = pays(f.receive_script(), 0);
    mined(&f.engine, &f.session, f.wallet, COIN_AT, vec![coin]);
    f.chain_lock(COIN_AT);
    f.bring_up(3);
    assert!(eventually("the account", || f.has_account(3)));
    f.sync_started();
    f
}

impl Fixture {
    /// The user's top-up. The peer it sees at its own look is gone before its
    /// lock is handed over.
    fn tops_up(&self) -> Result<TopUpOutcome, CreditsError> {
        use dash_spv::EventHandler as _;
        let mut headers = dash_spv::BlockHeadersProgress::default();
        headers.update_target_height(COIN_AT);
        headers.update_tip_height(COIN_AT);
        headers.set_state(dash_spv::SyncState::Synced);
        let mut progress = dash_spv::SyncProgress::default();
        progress.update_headers(headers);
        self.session.hub.pin_progress(&progress);
        self.session.trust.note_masternodes_synced();
        let peer = "127.0.0.1:9".parse().unwrap();
        (self.session.hub).on_network_event(&dash_spv::network::NetworkEvent::PeerConnected(peer));
        let grant = self.grant(DUFFS + COIN);
        let identity = dpp::prelude::Identifier::new(IDENTITY)
            .to_string(dpp::platform_value::string_encoding::Encoding::Base58);
        self.engine.block_on(async {
            let (_, lib) = PwLib::open(&self.session, self.wallet).await.unwrap();
            assert_eq!(TopUpLib::funding_hold(&lib), None);
            assert!(!TopUpLib::no_peers(&lib));
            topup::top_up(&self.session, self.wallet, &lib, &identity, DUFFS, &grant).await
        })
    }

    /// The top-ups that wait for their proof, as the page lists them.
    fn waiting(&self) -> Vec<String> {
        self.engine.block_on(async {
            let (_, lib) = PwLib::open(&self.session, self.wallet).await.unwrap();
            let listed = topup::pending(&self.session, self.wallet, &lib).await;
            listed.unwrap().into_iter().map(|t| t.txid).collect()
        })
    }

    /// Whether a top-up is listed as one that may have been sent.
    fn may_be_sent(&self) -> bool {
        self.engine.block_on(async {
            let (_, lib) = PwLib::open(&self.session, self.wallet).await.unwrap();
            let listed = topup::stuck(&self.session, self.wallet, &lib).await;
            (listed.unwrap().iter()).any(|t| t.state == DispatchState::MaybeSent)
        })
    }

    /// The Dash a new top-up can use.
    fn free(&self) -> u64 {
        self.engine.block_on(async {
            let (_, lib) = PwLib::open(&self.session, self.wallet).await.unwrap();
            TopUpLib::spendable(&lib).await.unwrap().duffs
        })
    }
}

/// One more pass over `wallet`'s locks, from its beginning to its end, or until
/// `done`.
fn a_whole_pass(leases: &Arc<LeaseTable>, wallet: WalletId, done: impl Fn() -> bool) {
    let before = leases.passes_begun();
    assert!(eventually("another pass", || {
        leases.request_resume(Some(wallet));
        leases.passes_begun() > before
    }));
    assert!(eventually("its end", || leases.passes_ended() || done()));
}

/// Runs `stop` when the library has listed a lock of a wallet of `leases` and is
/// about to hand it over. It lists one only once its record is on disk.
fn stop_at_the_hand_over(
    leases: &Arc<LeaseTable>,
    wallet: WalletId,
    stop: impl Fn() + Send + 'static,
) {
    use std::sync::{LazyLock, Mutex};
    use tracing::field::{Field, Visit};
    use tracing::span::{Attributes, Id, Record};

    type Stop = (std::sync::Weak<LeaseTable>, WalletId, Box<dyn Fn() + Send>);
    static STOPS: LazyLock<Mutex<Vec<Stop>>> = LazyLock::new(|| {
        tracing::subscriber::set_global_default(Said).unwrap();
        Mutex::default()
    });
    struct Said;
    #[derive(Default)]
    struct Message(String);
    impl Visit for Message {
        fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
            if field.name() == "message" {
                self.0 = format!("{value:?}");
            }
        }
    }
    impl tracing::Subscriber for Said {
        fn enabled(&self, at: &tracing::Metadata<'_>) -> bool {
            at.target() == "platform_wallet::wallet::asset_lock::build"
        }
        fn new_span(&self, _: &Attributes<'_>) -> Id {
            Id::from_u64(1)
        }
        fn record(&self, _: &Id, _: &Record<'_>) {}
        fn record_follows_from(&self, _: &Id, _: &Id) {}
        fn event(&self, event: &tracing::Event<'_>) {
            let mut said = Message::default();
            event.record(&mut said);
            if !said.0.starts_with("Asset lock tracked as Built") {
                return;
            }
            let signed = |(leases, wallet, _): &mut Stop| {
                (leases.upgrade()).is_some_and(|l| !l.unresolved_lock_inputs(*wallet).is_empty())
            };
            let due: Vec<Stop> = guard(&STOPS).extract_if(.., signed).collect();
            tokio::task::block_in_place(|| due.iter().for_each(|(_, _, stop)| stop()));
        }
        fn enter(&self, _: &Id) {}
        fn exit(&self, _: &Id) {}
    }
    guard(&STOPS).push((Arc::downgrade(leases), wallet, Box::new(stop)));
}

/// The signature of a top-up's lock is not on disk yet: a pass that runs then
/// does not see the lock. Refused for want of a peer, the top-up reads not sent,
/// and its coin is free.
#[test]
fn a_pass_leaves_a_top_up_alone_before_its_record_is_on_disk() {
    use std::sync::{Mutex, mpsc};
    let f = ready_to_top_up(options());
    let (leases, stops) = (&f.session.leases, &f.session.leases.stops);
    let ((at, reached), (go, goes)) = (mpsc::channel(), mpsc::channel::<()>());
    let goes = Mutex::new(goes);
    stops.stop_at_record(move |durable| {
        if !durable {
            at.send(()).unwrap();
            goes.lock().unwrap().recv().unwrap();
        }
    });
    let taken = || stops.taken.lock().unwrap().clone();
    let ended = std::thread::scope(|t| {
        // Dropped where this ends early, so the top-up ends too.
        let go = go;
        let top_up = t.spawn(|| f.tops_up());
        reached.recv_timeout(Duration::from_secs(120)).unwrap();
        assert!(f.tracked().is_empty(), "listed before its record");
        a_whole_pass(leases, f.wallet, || !taken().is_empty());
        let (seen, may_be_sent) = (taken(), f.may_be_sent());
        // Whatever pass runs from here on comes after the top-up.
        let passes = stops.hold_passes();
        go.send(()).unwrap();
        let ended = top_up.join().unwrap();
        passes.send(true).unwrap();
        assert_eq!(seen, [], "taken up before its record");
        assert!(!may_be_sent, "while it runs");
        ended
    });
    assert!(eventually("the passes are over", || leases.passes_ended()));
    assert!(
        matches!(&ended, Err(e) if e.code() == "platform.context_unavailable"),
        "{ended:?}"
    );
    assert_eq!(taken(), []);
    assert!(f.tracked().is_empty());
    assert_eq!((f.waiting(), f.free()), (Vec::new(), COIN));
    assert!(!f.may_be_sent());
    f.stopped();
}

/// The record is on disk, and a pass takes the lock up before the top-up hands it
/// over with no peer left: the top-up waits, with one lock and its coin kept, and
/// the next pass with a peer sends that lock, once.
#[test]
fn a_top_up_whose_lock_a_pass_takes_up_waits_and_is_sent_once() {
    use crate::send::flow_tests::route_tests::answer::Peer;
    let peers = [(); 2].map(|()| Peer::shut());
    let f = ready_to_top_up(crate::SessionOptions {
        spv_peers: peers.iter().map(|p| p.at.to_string()).collect(),
        ..options()
    });
    let stops = Arc::clone(&f.session.leases.stops);
    let (table, wallet) = (Arc::downgrade(&f.session.leases), f.wallet);
    stop_at_the_hand_over(&f.session.leases, wallet, move || {
        let leases = table.upgrade().unwrap();
        leases.request_resume(Some(wallet));
        let held = || !leases.stops.held.lock().unwrap().is_empty();
        assert!(eventually("a pass holds the lock", held));
    });
    let ended = f.tops_up().unwrap();
    assert_eq!(ended.state, TopUpState::ProofWaiting);
    let txid: Txid = ended.txid.parse().unwrap();
    assert_eq!(*stops.taken.lock().unwrap(), [txid]);
    let locks = |f: &Fixture| -> Vec<_> {
        let locks = f.tracked().into_iter();
        locks.map(|l| (l.out_point.txid, l.status)).collect()
    };
    assert_eq!(locks(&f), [(txid, AssetLockStatus::Built)]);
    assert!(!f.may_be_sent());
    assert_eq!((f.waiting(), f.free()), (vec![ended.txid.clone()], 0));
    let again = f.tops_up();
    assert!(
        matches!(&again, Err(CreditsError::TopUpPending { txid }) if *txid == ended.txid),
        "{again:?}"
    );

    peers.iter().for_each(Peer::opens);
    f.engine.block_on(f.session.rotate_peers()).unwrap();
    let got = |peer: &Peer| peer.got.lock().unwrap().clone();
    let deadline = Instant::now() + Duration::from_secs(180);
    while locks(&f) != [(txid, AssetLockStatus::Broadcast)] {
        assert!(Instant::now() < deadline, "{:?}", locks(&f));
        // The one that was not asked says that it has it from the other.
        for (peer, other) in [(0, 1), (1, 0)] {
            if !got(&peers[peer]).is_empty() {
                peers[other].says(txid);
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    // `Broadcast` alone doesn't say so: it stands for an unknown answer too.
    assert!(eventually("a peer has the lock", || {
        peers.iter().any(|peer| !got(peer).is_empty())
    }));
    assert_eq!(locks(&f), [(txid, AssetLockStatus::Broadcast)]);
    assert_eq!((f.waiting(), f.free()), (vec![ended.txid], 0));
    f.stopped();
    // The other may get the same lock later, but neither gets it twice.
    let sent = peers.each_ref().map(got);
    assert!(sent.iter().all(|got| got.len() <= 1), "{sent:?}");
    assert!(sent.concat().iter().all(|sent| *sent == txid), "{sent:?}");
}

impl Fixture {
    /// The locks the app still works on, of the top-ups whose outcome is open.
    fn worked_on(&self) -> Vec<Option<String>> {
        self.engine.block_on(async {
            let (_, lib) = PwLib::open(&self.session, self.wallet).await.unwrap();
            let listed = topup::stuck(&self.session, self.wallet, &lib).await;
            listed.unwrap().into_iter().map(|t| t.worked_on).collect()
        })
    }
}

/// A top-up is worked on while its call runs, and no longer once it ended:
/// neither when its lock was refused, nor when a pass handed it over since, nor
/// after a new start of the app.
#[test]
fn a_top_up_is_worked_on_only_while_it_runs() {
    use crate::send::flow_tests::route_tests::answer::Peer;
    use std::sync::{Mutex, mpsc};
    let peers = [(); 2].map(|()| Peer::shut());
    let mut f = ready_to_top_up(crate::SessionOptions {
        spv_peers: peers.iter().map(|p| p.at.to_string()).collect(),
        ..options()
    });
    let stops = Arc::clone(&f.session.leases.stops);
    let ((there, reached), (go, goes)) = (mpsc::channel(), mpsc::channel::<()>());
    let goes = Mutex::new(goes);
    stop_at_the_hand_over(&f.session.leases, f.wallet, move || {
        there.send(()).unwrap();
        goes.lock().unwrap().recv().unwrap();
    });
    let ended = std::thread::scope(|t| {
        let go = go;
        let top_up = t.spawn(|| f.tops_up());
        reached.recv_timeout(Duration::from_secs(120)).unwrap();
        // A pass holds the lock, so it is kept without a peer.
        f.session.leases.request_resume(Some(f.wallet));
        let held = || !stops.held.lock().unwrap().is_empty();
        assert!(eventually("a pass holds the lock", held));
        let running: Vec<_> = f.waiting().into_iter().map(Some).collect();
        assert_eq!((running.len(), f.worked_on()), (1, running));
        go.send(()).unwrap();
        top_up.join().unwrap().unwrap()
    });
    assert_eq!(f.waiting(), [ended.txid.as_str()]);
    assert_eq!(f.worked_on(), [None], "its hand-over was refused");

    peers.iter().for_each(Peer::opens);
    f.engine.block_on(f.session.rotate_peers()).unwrap();
    let txid: Txid = ended.txid.parse().unwrap();
    assert!(eventually("it is handed over", || {
        for (peer, other) in [(0, 1), (1, 0)] {
            if !peers[peer].got.lock().unwrap().is_empty() {
                peers[other].says(txid);
            }
        }
        (f.tracked().iter()).all(|l| l.status == AssetLockStatus::Broadcast)
    }));
    assert_eq!(f.waiting(), [ended.txid.as_str()]);
    assert_eq!(f.worked_on(), [None], "a pass handed it over");

    f.engine.block_on(f.session.stop_spv()).unwrap();
    f.reopen(None);
    assert_eq!(f.waiting(), [ended.txid]);
    assert_eq!(f.worked_on(), [None], "a new start");
}
