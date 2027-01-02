//! An asset lock the app signed, stored and recorded in its journal, and was
//! closed before it could send: what the next start shows while offline, that
//! it sends the lock once connected, and that Repair can give it up.

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use dashcore::Network;
use dashcore::network::address::Address as NetAddress;
use dashcore::network::constants::ServiceFlags;
use dashcore::network::message::{NetworkMessage, RawNetworkMessage, RawNetworkMessageCodec};
use dashcore::network::message_network::VersionMessage;
use futures_util::{FutureExt, SinkExt, StreamExt};
use key_wallet::managed_account::managed_account_trait::ManagedAccountTrait;
use platform_wallet::{AssetLockFundingType, AssetLockStatus};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::codec::Framed;

use super::super::own_spend_disk_tests::{coins, eventually_within, start_offline_spv};
use super::super::sent_again_tests::lock_heard;
use super::super::{balances, instant_lock, rows};
use super::*;
use crate::DashNetwork;
use crate::history::TxStatusKind;
use crate::platform::errors::{CreditsError, PlatformError};
use crate::platform::lease::mode_b::{ResumedOnce, SessionTracked};
use crate::platform::lease::resume::{Resumed, Resumer};
use crate::platform::lease::session_tests::{
    learn_the_version, sdk_knowing_the_version, sdk_not_knowing_the_version,
};
use crate::platform::platform_fund::{FundLib, PwFund};
use crate::platform::registration_flow::FundError;
use crate::platform::{LockOrigin, UnfinishedState};
use crate::tx_actions::{ActivityRefusal, TxActionRefusal};

/// A peer that takes whatever is sent to it, on every connection.
pub(crate) struct Peer {
    pub(crate) at: std::net::SocketAddr,
    got: Arc<Mutex<Vec<Txid>>>,
    connections: Arc<AtomicUsize>,
}

impl Peer {
    pub(crate) fn new() -> Self {
        let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        socket.set_nonblocking(true).unwrap();
        let at = socket.local_addr().unwrap();
        let got = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&got);
        let connections = Arc::new(AtomicUsize::new(0));
        let made = Arc::clone(&connections);
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async move {
                let socket = TcpListener::from_std(socket).unwrap();
                while let Ok((stream, _)) = socket.accept().await {
                    made.fetch_add(1, Ordering::SeqCst);
                    tokio::spawn(answer(stream, at, Arc::clone(&seen)));
                }
            });
        });
        Self {
            at,
            got,
            connections,
        }
    }

    fn connections(&self) -> usize {
        self.connections.load(Ordering::SeqCst)
    }

    pub(crate) fn got(&self) -> Vec<Txid> {
        self.got.lock().unwrap().clone()
    }
}

async fn answer(mut stream: TcpStream, at: std::net::SocketAddr, got: Arc<Mutex<Vec<Txid>>>) {
    let magic = Network::Regtest.magic();
    let mut first = [0; 4];
    // The encrypted handshake starts with something else: refused, so the
    // client comes back with the plain one.
    if stream.peek(&mut first).await.is_err() || first != magic.to_le_bytes() {
        let _ = stream.read_exact(&mut [0]).await;
        let _ = stream.shutdown().await;
        return;
    }
    let mut stream = Framed::new(stream, RawNetworkMessageCodec);
    let wrap = |payload| RawNetworkMessage { magic, payload };
    while let Some(Ok(message)) = stream.next().await {
        let answers = match message.payload {
            NetworkMessage::Version(_) => {
                let services =
                    ServiceFlags::NETWORK | ServiceFlags::COMPACT_FILTERS | ServiceFlags::BLOOM;
                let address = NetAddress::new(&at, services);
                let version = VersionMessage::new(
                    services,
                    0,
                    address.clone(),
                    address,
                    7,
                    "/proof-fixture/".into(),
                    TIP as i32,
                    true,
                    [0; 32],
                );
                vec![NetworkMessage::Version(version), NetworkMessage::Verack]
            }
            NetworkMessage::Ping(nonce) => vec![NetworkMessage::Pong(nonce)],
            NetworkMessage::Tx(tx) => {
                got.lock().unwrap().push(tx.txid());
                vec![]
            }
            _ => vec![],
        };
        for payload in answers {
            if stream.send(wrap(payload)).await.is_err() {
                return;
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Shield,
    PlatformAddress,
    TopUp,
    Registration,
}

impl Kind {
    fn funding(self) -> (AssetLockFundingType, FlowKind) {
        match self {
            Self::Shield => (
                AssetLockFundingType::AssetLockShieldedAddressTopUp,
                FlowKind::Shield,
            ),
            Self::PlatformAddress => (
                AssetLockFundingType::AssetLockAddressTopUp,
                FlowKind::PlatformAddressFund,
            ),
            Self::TopUp => (AssetLockFundingType::IdentityTopUp, FlowKind::TopUp),
            Self::Registration => (
                AssetLockFundingType::IdentityRegistration,
                FlowKind::Registration,
            ),
        }
    }
}

/// An SDK whose Platform has proved that it credits no P2PKH address.
fn sdk_refusing_old_addresses() -> dash_sdk::Sdk {
    let version = crate::platform::platform_moves::tests::no_p2pkh_receivers();
    let sdk = dash_sdk::SdkBuilder::new_mock()
        .with_network(Network::Regtest)
        .with_version(version)
        .build()
        .unwrap();
    sdk.mock_verified_protocol_version(version.protocol_version)
        .unwrap();
    sdk
}

/// What the credit of the locks below holds, and their coin's change.
const LOCKED: u64 = COIN / 2;

struct Fx {
    _dir: tempfile::TempDir,
    engine: Engine,
    session: Arc<NetworkSession>,
    id: WalletId,
    kind: Kind,
    step: String,
    lock: Transaction,
    coin: OutPoint,
    paid: Transaction,
    peer: Peer,
    sdk: dash_sdk::Sdk,
}

impl Fx {
    /// The wallet at its next start, offline, with a Platform that answers
    /// once connected.
    fn new(kind: Kind) -> Self {
        Self::with(kind, sdk_knowing_the_version())
    }

    fn with(kind: Kind, sdk: dash_sdk::Sdk) -> Self {
        let (_dir, engine, session, id, paid) = wallet_funded_unmined();
        let (funded, _) = final_at_tip(&engine, &session, id, vec![paid]);
        let paid = funded[0].clone();
        let coin = OutPoint::new(paid.txid(), 0);
        let peer = Peer::new();
        let (funding_type, flow) = kind.funding();
        let step = match kind {
            Kind::Shield => "shield/0/funding".to_owned(),
            Kind::PlatformAddress => "paddr/0/funding".to_owned(),
            Kind::TopUp => "topup/0-0/funding".to_owned(),
            Kind::Registration => registration_step(&engine, &session, id),
        };
        if kind == Kind::TopUp {
            add_top_up_account(&engine, &session, id);
        }
        let credit = credit_script(&engine, &session, id, kind);
        let lock = asset_lock_to(&engine, &session, id, &[coin], (funding_type, credit));
        signed_by(&engine, &session, id, &lock, (&step, flow, funding_type));
        let built = (funding_type, AssetLockStatus::Built);
        track_at(&engine, &session, id, &lock, built);
        let mut fx = Self {
            _dir,
            engine,
            session,
            id,
            kind,
            step,
            lock,
            coin,
            paid,
            peer,
            sdk,
        };
        fx.restart();
        fx
    }

    fn restart(&mut self) {
        let mut options = super::super::offline();
        options.spv_peers = vec![self.peer.at.to_string()];
        options.sdk = Some(self.sdk.clone());
        let closed = self.engine.close_network(DashNetwork::Regtest);
        assert!(self.engine.block_on(closed).unwrap());
        let open = self.engine.open_network(DashNetwork::Regtest, options);
        self.session = self.engine.block_on(open).unwrap();
        *self.session.platform.resume_wait.lock().unwrap() =
            Some(std::time::Duration::from_secs(10));
        let sdk = self.sdk.clone();
        *self.session.platform.protocol.test_fetch.lock().unwrap() = Some(Arc::new(move || {
            (sdk.network_protocol_version_now().now_or_never())
                .and_then(Result::ok)
                .ok_or(PlatformError::Unavailable)
        }));
        refresh(&self.engine, &self.session, self.id);
    }

    /// Wakes what waits in the library for a lock of the network, as dash-spv's
    /// event of one does: the tests give a lock to the wallets alone.
    fn wake(&self) {
        let phrase = b"zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo wrong";
        let other = self.session.import_wallet(
            zeroize::Zeroizing::new(phrase.to_vec()),
            zeroize::Zeroizing::new(Vec::new()),
            crate::ImportOptions::default(),
        );
        let other = self.engine.block_on(other).unwrap();
        let gone = self.session.unload_wallet(other);
        self.engine.block_on(gone).unwrap();
    }

    /// The lock is in a block.
    fn mine_lock(&self) {
        let txs = vec![self.lock.clone()];
        mined(&self.engine, &self.session, self.id, TIP + 1, txs);
    }

    /// That block has its ChainLock.
    fn chain_lock_it(&self) {
        let hash = block_with(vec![self.lock.clone()]).block_hash();
        chain_lock(&self.engine, &self.session, self.id, TIP + 1, hash);
    }

    /// What holds the lock back now.
    fn held(&self) -> Result<(), CreditsError> {
        let (s, id, txid) = (Arc::clone(&self.session), self.id, self.txid());
        let asked = self.session.on_runtime(async move {
            let wallet = s.wallet(&id).await?;
            Ok(crate::platform::own_address_end::for_sending(&s, &wallet, txid).await)
        });
        self.engine.block_on(asked).unwrap()
    }

    fn connect(&self) {
        start_offline_spv(&self.engine, &self.session);
        self.wait_connected();
    }

    fn wait_connected(&self) {
        eventually("the peer connected", || {
            self.session.sync_snapshot().unwrap().connected_peers == 1
        });
    }

    fn txid(&self) -> Txid {
        self.lock.txid()
    }

    /// The network locks the lock, as dash-spv and key-wallet hear it, and the
    /// app has stored that.
    fn instant_locked(&self) {
        lock_heard(&self.session, &self.lock);
        instant_lock(&self.engine, &self.session, self.id, &self.lock);
        let reruns = self.session.hub.take_lock_reruns();
        self.engine.block_on(async {
            for run in reruns {
                run.await.unwrap();
            }
        });
        self.session.hub.settle_rereads();
    }

    /// Activity's rows of the lock: their state and amount.
    fn listed(&self) -> Vec<(TxStatusKind, i64)> {
        let txid = self.txid().to_string();
        (rows(&self.engine, &self.session, self.id).into_iter())
            .filter(|r| r.0 == txid)
            .map(|r| (r.1, r.3))
            .collect()
    }

    /// What the wallet lists as unfinished for the lock, by its kind.
    fn unfinished(&self) -> Vec<String> {
        let (dp, txid) = (self.session.dashpay(self.id), self.txid().to_string());
        match self.kind {
            Kind::Shield | Kind::PlatformAddress => {
                let all = self.engine.block_on(dp.unfinished_transfers()).unwrap();
                (all.locks.into_iter())
                    .inspect(|l| assert_eq!(l.origin, LockOrigin::ThisDevice, "{l:?}"))
                    .map(|l| l.txid)
                    .collect()
            }
            Kind::TopUp => {
                let all = self.engine.block_on(dp.pending_top_ups()).unwrap();
                all.into_iter().map(|l| l.txid).collect()
            }
            Kind::Registration => {
                let all = self.engine.block_on(dp.registrations()).unwrap();
                (all.into_iter())
                    .filter(|r| r.funds_committed)
                    .map(|_| txid.clone())
                    .collect()
            }
        }
    }

    /// The steps Repair lists as stuck.
    fn stuck(&self) -> Vec<String> {
        let dp = self.session.dashpay(self.id);
        match self.kind {
            Kind::Shield | Kind::PlatformAddress => {
                let all = self.engine.block_on(dp.stuck_shield_fundings()).unwrap();
                (all.into_iter()).map(|s| s.step).collect()
            }
            Kind::TopUp => {
                let all = self.engine.block_on(dp.stuck_top_up_fundings()).unwrap();
                (all.into_iter()).map(|s| s.step).collect()
            }
            Kind::Registration => vec![],
        }
    }

    fn assert_reads_sent(&self) {
        // A resume can wait a minute for the peer, which says nothing.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(100);
        loop {
            refresh(&self.engine, &self.session, self.id);
            let now = status(&self.session, self.id, &self.step);
            if now == Some(DispatchState::Sent) {
                return;
            }
            if std::time::Instant::now() > deadline {
                let (s, id) = (Arc::clone(&self.session), self.id);
                let rows = self.session.on_runtime(async move {
                    let wallet = s.wallet(&id).await?;
                    let state = wallet.state().await;
                    Ok(format!("{:?}", state.tracked_asset_locks))
                });
                let marked = self.session.abandon_marked(self.id, self.txid());
                panic!(
                    "not sent: {now:?}, stuck {:?}, listed {:?}, marked {}, rows {:?}",
                    self.stuck(),
                    self.listed(),
                    self.engine.block_on(marked),
                    self.engine.block_on(rows)
                );
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }

    /// What a press of Resend is refused with.
    fn resend(&self) -> EngineError {
        let pressed = self.session.resend_transaction(self.id, self.txid());
        self.engine.block_on(pressed).unwrap_err()
    }

    /// One pending row, one unfinished entry, the coin spent and the total
    /// lower by the amount and the fee; Resend offered and no Abandon.
    fn assert_pending_once(&self, when: &str) {
        let (kind, txid) = (self.kind, self.txid());
        let change = change(&self.engine, &self.session, self.id, &self.lock);
        let spent = COIN - change;
        assert!(spent > LOCKED, "{kind:?} {when}: no fee");
        let row = (TxStatusKind::Unconfirmed, -i64::try_from(spent).unwrap());
        assert_eq!(self.listed(), [row], "{kind:?} {when}");
        assert_eq!(self.unfinished(), [txid.to_string()], "{kind:?} {when}");
        let held = coins(&self.engine, &self.session, self.id);
        assert!(
            held.iter().all(|(c, _)| *c != self.coin),
            "{kind:?} {when}: its coin is offered"
        );
        let whole: u64 = COIN * u64::try_from(self.paid.output.len()).unwrap();
        assert_eq!(
            balances(&self.session, self.id).total,
            whole - spent,
            "{kind:?} {when}"
        );
        let exits = self.session.activity_exits(self.id, txid, true, 1);
        let exits = self.engine.block_on(exits).unwrap().unwrap();
        let funding = ActivityRefusal::Tx(TxActionRefusal::PlatformFunding);
        assert_eq!(exits.abandon, Some(funding), "{kind:?} {when}");
        assert_eq!(exits.resend, None, "{kind:?} {when}: Resend is offered");
    }
}

/// The account identity 0's top-ups are paid to, as its first top-up adds it.
fn add_top_up_account(engine: &Engine, session: &Arc<NetworkSession>, id: WalletId) {
    let index = key_wallet::ChildIndex::ZERO;
    let phrase = std::str::from_utf8(super::super::PHRASE).unwrap();
    let mut keys = key_wallet::Wallet::from_mnemonic(
        key_wallet::Mnemonic::from_phrase(phrase).unwrap(),
        Network::Regtest,
        key_wallet::wallet::initialization::WalletAccountCreationOptions::Default,
    )
    .unwrap();
    let account = key_wallet::AccountType::IdentityTopUp {
        registration_index: index,
    };
    keys.add_account(account, None).unwrap();
    let xpub = keys.accounts.identity_topup[&index].account_xpub;
    let s = Arc::clone(session);
    let added = session.on_runtime(async move {
        let manager = s.manager()?;
        let store = Arc::clone(&s.live()?.store);
        let wm = manager.wallet_manager_arc();
        let mut wm = wm.write().await;
        let (wallet, info) = wm.get_wallet_mut_and_info_mut(&id.0).unwrap();
        crate::platform::add_top_up_account(wallet, info, index, xpub, |changes| {
            use platform_wallet::changeset::PlatformWalletPersistence;
            store.store(id.0, changes).map_err(|e| e.to_string())
        })
        .map_err(EngineError::Storage)
    });
    engine.block_on(added).unwrap();
}

/// A script of the wallet's that the lock's credit goes to.
fn credit_script(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    kind: Kind,
) -> dashcore::ScriptBuf {
    let s = Arc::clone(session);
    let script = session.on_runtime(async move {
        let w = s.wallet(&id).await?;
        let state = w.state().await;
        let accounts = &state.core_wallet.accounts;
        let account = match kind {
            Kind::Shield => accounts.asset_lock_shielded_address_topup.as_ref(),
            Kind::PlatformAddress => accounts.asset_lock_address_topup.as_ref(),
            Kind::TopUp => accounts.identity_topup.values().next(),
            Kind::Registration => accounts.identity_registration.as_ref(),
        };
        let account = account.expect("the kind's funding account");
        Ok(account.managed_account_type().all_addresses()[0].script_pubkey())
    });
    engine.block_on(script).unwrap()
}

/// With its record in the app's journal it is listed once while offline, sent
/// once connected, and still listed once, sent and confirmed.
fn listed_once_and_sent_at_the_next_connection(kind: Kind) {
    let fx = Fx::new(kind);
    fx.assert_pending_once("offline");
    assert_eq!(fx.peer.got(), []);
    fx.connect();
    eventually("the lock is sent", || !fx.peer.got().is_empty());
    std::thread::sleep(std::time::Duration::from_secs(2));
    let got = fx.peer.got();
    assert!(got.iter().all(|t| *t == fx.txid()), "{got:?}");
    fx.assert_pending_once("sent");

    let block = block_with(vec![fx.lock.clone()]);
    mined(
        &fx.engine,
        &fx.session,
        fx.id,
        TIP + 1,
        vec![fx.lock.clone()],
    );
    chain_lock(&fx.engine, &fx.session, fx.id, TIP + 1, block.block_hash());
    // The peer never told of the lock, so the attempt that sent it waits for
    // that and ends without a proof. The next one finds the block.
    fx.session.leases.request_resume(Some(fx.id));
    let limit = std::time::Duration::from_secs(200);
    eventually_within("the step reads sent", limit, || {
        refresh(&fx.engine, &fx.session, fx.id);
        status(&fx.session, fx.id, &fx.step) == Some(DispatchState::Sent)
    });
    let listed = fx.listed();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_ne!(listed[0].0, TxStatusKind::Unconfirmed);
    assert_eq!(fx.stuck(), [""; 0], "Repair lists it");
}

#[test]
fn a_transfer_to_shielded_never_sent_is_sent_at_the_next_connection() {
    listed_once_and_sent_at_the_next_connection(Kind::Shield);
}

#[test]
fn a_transfer_to_platform_never_sent_is_sent_at_the_next_connection() {
    listed_once_and_sent_at_the_next_connection(Kind::PlatformAddress);
}

#[test]
fn a_top_up_never_sent_is_sent_at_the_next_connection() {
    listed_once_and_sent_at_the_next_connection(Kind::TopUp);
}

#[test]
fn a_registration_never_sent_is_sent_at_the_next_connection() {
    listed_once_and_sent_at_the_next_connection(Kind::Registration);
}

/// A transfer to Shielded or to Platform is sent only once Platform has said
/// which version it runs: until then it stays listed once, unsent, and then it
/// goes with no new connection.
#[test]
fn a_transfer_to_shielded_never_sent_waits_for_platform() {
    sent_once_platform_answers(Kind::Shield);
}

#[test]
fn a_transfer_to_platform_never_sent_waits_for_platform() {
    sent_once_platform_answers(Kind::PlatformAddress);
}

fn sent_once_platform_answers(kind: Kind) {
    let fx = Fx::with(kind, sdk_not_knowing_the_version());
    fx.assert_pending_once("offline");
    fx.connect();
    std::thread::sleep(std::time::Duration::from_secs(3));
    assert_eq!(fx.peer.got(), []);
    fx.assert_pending_once("connected");
    if kind == Kind::PlatformAddress {
        let refused = fx.resend();
        assert!(matches!(refused, EngineError::NoPeers), "{refused:?}");
        assert_eq!(fx.peer.got(), []);
    }
    let connections = fx.peer.connections();
    learn_the_version(&fx.sdk);
    eventually("the lock is sent", || !fx.peer.got().is_empty());
    assert_eq!(fx.peer.got(), [fx.txid()]);
    assert_eq!(fx.peer.connections(), connections);
}

/// The network has an Add's lock when Platform goes to a version that credits
/// none of the wallet's addresses: it is still read, so the step reads sent,
/// whether that was known before the next start or came after that start held
/// it back.
fn read_where_platform_credits_none(known_first: bool) {
    let mut fx = Fx::new(Kind::PlatformAddress);
    fx.connect();
    eventually("the lock is sent", || !fx.peer.got().is_empty());
    if known_first {
        fx.instant_locked();
    }
    fx.sdk = sdk_refusing_old_addresses();
    fx.restart();
    fx.connect();
    std::thread::sleep(std::time::Duration::from_secs(3));
    let held = fx.held();
    if known_first {
        assert_eq!(held, Ok(()));
        fx.mine_lock();
        fx.chain_lock_it();
    } else {
        assert_eq!(held, Err(CreditsError::PreflightRefused));
        assert_eq!(fx.stuck(), [fx.step.as_str()]);
        fx.instant_locked();
    }
    fx.assert_reads_sent();
    if !known_first {
        assert_eq!(fx.peer.got(), [fx.txid()]);
    }
    let dp = fx.session.dashpay(fx.id);
    let pending = fx.engine.block_on(dp.unfinished_transfers()).unwrap();
    assert_eq!(pending.locks.len(), 1, "{pending:?}");
    assert_ne!(pending.locks[0].state, UnfinishedState::Confirming);
}

#[test]
fn a_transfer_to_platform_the_network_has_is_read_where_platform_credits_none() {
    read_where_platform_credits_none(true);
}

#[test]
fn a_transfer_to_platform_held_back_at_the_start_is_read_once_the_network_has_it() {
    read_where_platform_credits_none(false);
}

/// A backup from before the send, restored: nothing of it is sent, over two
/// starts, until the restore's own rule lets the wallet's funds go.
fn sent_only_after_the_restore_clears(kind: Kind) {
    let mut fx = Fx::new(kind);
    let marks = (fx.session.data_dir()).join(dw_store_upgrade::UPGRADE_BACKUPS_DIR);
    std::fs::create_dir_all(&marks).unwrap();
    std::fs::write(marks.join("RESTORED"), "restored\nformat 1\n").unwrap();
    for start in 1..=2 {
        fx.restart();
        assert!(fx.session.restored(), "start {start}");
        fx.connect();
        std::thread::sleep(std::time::Duration::from_secs(3));
        assert_eq!(fx.peer.got(), [], "start {start}: sent while restored");
    }
    *fx.session.hub.restore.all_synced.lock().unwrap() = Some(true);
    fx.session.hub.restore.wake.notify_one();
    eventually("the restore clears", || !fx.session.restored());
    eventually("the lock is sent", || !fx.peer.got().is_empty());
    assert!(fx.peer.got().iter().all(|t| *t == fx.txid()));
}

#[test]
fn a_restored_transfer_to_shielded_is_sent_only_after_the_restore_clears() {
    sent_only_after_the_restore_clears(Kind::Shield);
}

#[test]
fn a_restored_registration_is_sent_only_after_the_restore_clears() {
    sent_only_after_the_restore_clears(Kind::Registration);
}

/// Repair gives it up once connected: its coin comes back to the wallet, and
/// the app sends the lock no more, not after two restarts either. Offline, Repair
/// lists it and changes nothing.
fn given_up_under_repair_and_sent_no_more(kind: Kind) {
    given_up_under_repair(Fx::new(kind), true);
}

/// Platform goes to a version that credits none of the wallet's addresses
/// while an Add's lock waits to be sent. Nothing sends it then: no start, no
/// connection, no Finish and no Resend. Repair brings its coin back.
#[test]
fn a_transfer_to_platform_never_sent_stays_unsent_where_platform_credits_none() {
    let mut fx = Fx::new(Kind::PlatformAddress);
    fx.sdk = sdk_refusing_old_addresses();
    fx.restart();
    given_up_under_repair(fx, false);
}

/// Every press that would send the lock of `fx` is refused, the approval
/// unused.
fn assert_nothing_sends(fx: &Fx) {
    std::thread::sleep(std::time::Duration::from_secs(3));
    assert_eq!(fx.peer.got(), [], "sent by the connection");
    let held = TxActionRefusal::PlatformFunding;
    let exits = fx.session.activity_exits(fx.id, fx.txid(), true, 1);
    let exits = fx.engine.block_on(exits).unwrap().unwrap();
    assert_eq!(exits.resend, Some(ActivityRefusal::Tx(held)));
    let refused = fx.resend();
    assert!(
        matches!(refused, EngineError::TxActionRefused(r) if r == held),
        "{refused:?}"
    );
    let (s, id, at) = (Arc::clone(&fx.session), fx.id, OutPoint::new(fx.txid(), 0));
    let waited = fx.session.on_runtime(async move {
        let wallet = s.wallet(&id).await?;
        let limit = std::time::Duration::from_secs(2);
        s.resume_asset_lock_once(wallet, at, limit).await
    });
    let waited = fx.engine.block_on(waited).unwrap();
    assert!(matches!(waited, ResumedOnce::Held(_)), "{waited:?}");
    let grant = (fx.session.vault)
        .authorize(
            dw_vault::GrantPurpose::PlatformOp {
                max_duffs: 1,
                max_credits: 0,
            },
            Some(&fx.id.0),
            dw_vault::Credential::None,
        )
        .unwrap()
        .id;
    let dp = fx.session.dashpay(fx.id);
    let finish = dp.resume_platform_fund(fx.txid().to_string(), grant.clone(), None);
    assert_eq!(
        fx.engine.block_on(finish).unwrap_err(),
        CreditsError::PreflightRefused
    );
    let kind = dw_vault::GrantKind::PlatformOp;
    let unused = (fx.session.vault).grant_purpose(&grant, kind, Some(&fx.id.0));
    assert!(unused.is_ok(), "the approval is unused");
    assert_eq!(fx.peer.got(), [], "sent by a press");
}

/// Under rules this build does not know an Add's lock that the network does
/// not have stays here, at a connection and at a press, and the press names the
/// update: the version the SDK still holds, whether it credits what the lock
/// pays or not, is not asked.
fn not_sent_under_rules_this_build_does_not_know(credited_last: bool) {
    let mut fx = Fx::new(Kind::PlatformAddress);
    if !credited_last {
        fx.sdk = sdk_refusing_old_addresses();
        fx.restart();
    }
    let newer = dpp::version::PlatformVersion::latest().protocol_version + 1;
    let fetch = crate::platform::protocol::tests::verified_fetch(newer);
    *fx.session.platform.protocol.test_fetch.lock().unwrap() = Some(fetch);
    if !credited_last {
        fx.session.platform.protocol.record(newer, true);
    }
    fx.connect();
    std::thread::sleep(std::time::Duration::from_secs(3));
    assert_eq!(fx.peer.got(), [], "sent by the connection");
    let refused = fx.resend();
    assert!(
        matches!(
            refused,
            EngineError::TxActionRefused(TxActionRefusal::PlatformRules)
        ),
        "{refused:?}"
    );
    let (s, id, at) = (Arc::clone(&fx.session), fx.id, OutPoint::new(fx.txid(), 0));
    let asked = fx.session.on_runtime(async move {
        let tracked = SessionTracked {
            session: Arc::downgrade(&s),
        };
        let pass = tracked.resume(id, at.txid).await;
        let lib = PwFund::open(&s, id).await.unwrap();
        let limit = std::time::Duration::from_secs(2);
        Ok((pass, lib.wait_proof(at, limit).await))
    });
    let (pass, waited) = fx.engine.block_on(asked).unwrap();
    assert!(
        matches!(pass, Resumed::Suppressed),
        "{pass:?} blocks other payments"
    );
    let newer = CreditsError::Platform(PlatformError::RulesUnsupported);
    assert_eq!(waited, Err(FundError::Held(Box::new(newer))));
    assert_eq!(fx.peer.got(), [], "sent by a press");
}

#[test]
fn an_adds_lock_is_not_sent_under_rules_this_build_does_not_know() {
    not_sent_under_rules_this_build_does_not_know(true);
}

#[test]
fn a_held_back_adds_lock_names_the_update_once_the_rules_are_newer_still() {
    not_sent_under_rules_this_build_does_not_know(false);
}

/// Repair's way from the stop to the payment that sends the lock's coins
/// back, which is out when this returns.
fn paid_back_under_repair(fx: &Fx, sent: bool) -> Transaction {
    let kind = fx.kind;
    if kind != Kind::Registration {
        assert_eq!(fx.stuck(), [fx.step.as_str()], "Repair doesn't list it");
    }
    let refused = resolve(&fx.engine, &fx.session, fx.id, &fx.step);
    assert!(
        matches!(refused, Err(EngineError::SpvNotRunning)),
        "{refused:?}"
    );
    if sent {
        fx.assert_pending_once("after Repair offline");
    }

    fx.connect();
    match sent {
        true => eventually("the lock is sent", || !fx.peer.got().is_empty()),
        false => assert_nothing_sends(fx),
    }
    let run = fx.session.manager().unwrap().spv().run_session();
    phase_one(&fx.engine, &fx.session, fx.id, &fx.step, fx.txid());
    eventually("a new client runs", || {
        fx.session.manager().unwrap().spv().run_session() > run
    });
    fx.wait_connected();
    fx.peer.got.lock().unwrap().clear();
    rescan_back(&fx.engine, &fx.session, fx.id, &fx.paid);
    let back = resolve(&fx.engine, &fx.session, fx.id, &fx.step).unwrap();
    assert!(
        back.input.iter().any(|i| i.previous_output == fx.coin),
        "{back:?}"
    );
    back
}

/// How the network takes the lock in [`lands_beside_its_way_back`].
#[derive(Debug, Clone, Copy, PartialEq)]
enum Lands {
    InstantLocked,
    Mined,
    /// The app is closed between the block and its ChainLock.
    MinedBeforeAStart,
}

/// The network takes the lock after all, once its coins are on their way
/// back: both spend the same coin, so the lock counts and the payment back does
/// not, in the total and in Activity, and Repair offers it no more. So it stays
/// after a restart.
fn lands_beside_its_way_back(kind: Kind, lands: Lands) {
    let mut fx = Fx::new(kind);
    let sent = kind != Kind::PlatformAddress;
    if !sent {
        fx.sdk = sdk_refusing_old_addresses();
        fx.restart();
    }
    let back = paid_back_under_repair(&fx, sent);
    // What the payment back started has ended.
    std::thread::sleep(std::time::Duration::from_secs(3));
    match lands {
        Lands::InstantLocked => fx.instant_locked(),
        Lands::Mined => {
            fx.mine_lock();
            fx.chain_lock_it();
        }
        Lands::MinedBeforeAStart => {
            fx.mine_lock();
            fx.restart();
            fx.connect();
            std::thread::sleep(std::time::Duration::from_secs(3));
            assert_ne!(
                status(&fx.session, fx.id, &fx.step),
                Some(DispatchState::Sent)
            );
            fx.chain_lock_it();
        }
    }
    fx.assert_reads_sent();
    for start in 0..=1 {
        if start == 1 {
            fx.restart();
            fx.assert_reads_sent();
        }
        let spent = COIN - change(&fx.engine, &fx.session, fx.id, &fx.lock);
        let whole = COIN * u64::try_from(fx.paid.output.len()).unwrap();
        assert_eq!(balances(&fx.session, fx.id).total, whole - spent);
        let all = rows(&fx.engine, &fx.session, fx.id);
        let listed: Vec<_> = (all.iter())
            .filter(|r| r.0 == fx.txid().to_string())
            .collect();
        assert_eq!(listed.len(), 1, "start {start}: {listed:?}");
        match lands {
            Lands::InstantLocked => assert_eq!(
                (listed[0].1, listed[0].2),
                (TxStatusKind::Unconfirmed, true),
                "start {start}"
            ),
            _ => assert!(matches!(
                listed[0].1,
                TxStatusKind::Confirming | TxStatusKind::Confirmed
            )),
        }
        let other = all.iter().find(|r| r.0 == back.txid().to_string());
        assert!(
            other
                .is_none_or(|r| !matches!(r.1, TxStatusKind::Confirming | TxStatusKind::Confirmed)),
            "{other:?}"
        );
        assert_eq!(fx.stuck(), [""; 0]);
        let again = resolve(&fx.engine, &fx.session, fx.id, &fx.step);
        assert!(again.is_err(), "sent back again: {again:?}");
    }
}

#[test]
fn a_transfer_to_platform_locked_beside_its_way_back_counts_once() {
    lands_beside_its_way_back(Kind::PlatformAddress, Lands::InstantLocked);
}

#[test]
fn a_transfer_to_platform_mined_beside_its_way_back_counts_once() {
    lands_beside_its_way_back(Kind::PlatformAddress, Lands::Mined);
}

#[test]
fn a_transfer_to_platform_mined_beside_its_way_back_before_a_start_counts_once() {
    lands_beside_its_way_back(Kind::PlatformAddress, Lands::MinedBeforeAStart);
}

#[test]
fn a_transfer_to_shielded_locked_beside_its_way_back_counts_once() {
    lands_beside_its_way_back(Kind::Shield, Lands::InstantLocked);
}

fn given_up_under_repair(mut fx: Fx, sent: bool) {
    let back = paid_back_under_repair(&fx, sent);
    let block = block_with(vec![back.clone()]);
    mined(&fx.engine, &fx.session, fx.id, TIP + 1, vec![back.clone()]);
    chain_lock(&fx.engine, &fx.session, fx.id, TIP + 1, block.block_hash());
    refresh(&fx.engine, &fx.session, fx.id);
    assert_eq!(
        status(&fx.session, fx.id, &fx.step),
        Some(DispatchState::NotSent)
    );
    let paid = COIN * u64::try_from(fx.paid.output.len()).unwrap();
    let spent = COIN * u64::try_from(back.input.len()).unwrap();
    let fee = spent - back.output.iter().map(|o| o.value).sum::<u64>();
    assert_eq!(balances(&fx.session, fx.id).total, paid - fee);

    for start in 1..=2 {
        fx.restart();
        fx.connect();
        std::thread::sleep(std::time::Duration::from_secs(3));
        let marked = fx
            .engine
            .block_on(fx.session.abandon_marked(fx.id, fx.txid()));
        let tracked = tracked(&fx.engine, &fx.session, fx.id, fx.txid());
        assert!(
            !fx.peer.got().contains(&fx.txid()),
            "start {start}: sent after it was given up: marked {marked}, tracked {tracked}"
        );
    }
    assert_eq!(fx.stuck(), [""; 0]);
}

#[test]
fn a_transfer_to_shielded_never_sent_is_given_up_under_repair() {
    given_up_under_repair_and_sent_no_more(Kind::Shield);
}

#[test]
fn a_transfer_to_platform_never_sent_is_given_up_under_repair() {
    given_up_under_repair_and_sent_no_more(Kind::PlatformAddress);
}

#[test]
fn a_top_up_never_sent_is_given_up_under_repair() {
    given_up_under_repair_and_sent_no_more(Kind::TopUp);
}

#[test]
fn a_registration_never_sent_is_given_up_under_repair() {
    given_up_under_repair_and_sent_no_more(Kind::Registration);
}

/// The restored folder and the transaction of its transfer, for the process
/// that restores it: a restore runs before any store of a process opens.
const RESTORED: [&str; 2] = ["DWD_TEST_RESTORED_ROOT", "DWD_TEST_RESTORED_LOCK"];

/// A 1.0 folder whose wallet signed a transfer to Shielded and never sent it,
/// upgraded here and then restored from the backup the upgrade made, as
/// "Restore" does: the restored wallet sends nothing until the restore's own
/// rule lets its funds go, then the transfer once.
#[test]
fn a_real_restore_sends_an_unfinished_transfer_only_after_it_clears() {
    use crate::store_upgrade::tests::{engine, fixture_root};
    if let [Ok(root), Ok(lock)] = RESTORED.map(std::env::var) {
        return sends_after_the_restore_clears(root.as_ref(), lock.parse().unwrap());
    }
    const WALLET: &str = "da8b3e81edb50926c70d3cd3c5de4102fa7c1419b0559fe19d06813c64dcca30";
    let id: WalletId = WALLET.parse().unwrap();
    let (_tmp, root) = fixture_root("v1.0.1");
    let net = root.join("regtest");
    // The row as the 1.0 release's own code wrote it.
    let written = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../dw-store-upgrade/data/release-1.0/extended/wallet.sqlite");
    let store = rusqlite::Connection::open(net.join("wallet.sqlite")).unwrap();
    store
        .execute("ATTACH ?1 AS other", [written.to_str().unwrap()])
        .unwrap();
    let copied = store
        .execute(
            "INSERT INTO asset_locks SELECT * FROM other.asset_locks \
             WHERE wallet_id = ?1 AND status = 'built' AND shielded_recipient IS NOT NULL",
            [id.0.as_slice()],
        )
        .unwrap();
    assert_eq!(copied, 1);
    drop(store);

    let engine = engine(&root);
    let open = engine.open_network(DashNetwork::Regtest, super::super::offline());
    let session = engine.block_on(open).unwrap();
    assert!(!session.restored());
    let s = Arc::clone(&session);
    let locks = session.on_runtime(async move {
        let w = s.wallet(&id).await?;
        let state = w.state().await;
        let locks = state.tracked_asset_locks.keys();
        Ok(locks.map(|o| o.txid).collect::<Vec<_>>())
    });
    let locks = engine.block_on(locks).unwrap();
    assert_eq!(locks.len(), 1);
    drop(session);
    engine.block_on(engine.shutdown()).unwrap();
    drop(engine);
    crate::store_upgrade::request_restore(&net).unwrap();

    let test = std::thread::current().name().unwrap().to_owned();
    let restored = std::process::Command::new(std::env::current_exe().unwrap())
        .args([&test, "--exact", "--nocapture", "--test-threads=1"])
        .env(RESTORED[0], &root)
        .env(RESTORED[1], locks[0].to_string())
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&restored.stdout);
    assert!(
        restored.status.success() && said.contains("1 passed"),
        "{said}\n{}",
        String::from_utf8_lossy(&restored.stderr)
    );
}

fn sends_after_the_restore_clears(root: &std::path::Path, lock: Txid) {
    let engine = crate::store_upgrade::tests::engine(root);
    let peer = Peer::new();
    for start in 1..=2 {
        let mut options = super::super::offline();
        options.spv_peers = vec![peer.at.to_string()];
        options.sdk = Some(sdk_knowing_the_version());
        let open = engine.open_network(DashNetwork::Regtest, options);
        let session = engine.block_on(open).unwrap();
        assert!(
            session.restored(),
            "start {start}: the restore left its mark"
        );
        start_offline_spv(&engine, &session);
        eventually("the peer connected", || {
            session.sync_snapshot().unwrap().connected_peers == 1
        });
        std::thread::sleep(std::time::Duration::from_secs(3));
        assert_eq!(peer.got(), [], "start {start}: sent while restored");
        if start == 2 {
            *session.hub.restore.all_synced.lock().unwrap() = Some(true);
            session.hub.restore.wake.notify_one();
            eventually("the restore clears", || !session.restored());
            eventually("the transfer is sent", || !peer.got().is_empty());
            assert!(peer.got().iter().all(|t| *t == lock));
        }
        drop(session);
        let closed = engine.close_network(DashNetwork::Regtest);
        assert!(engine.block_on(closed).unwrap());
    }
}

#[path = "registration_refused_tests.rs"]
mod registration_refused;
