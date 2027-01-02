//! An asset lock that Repair stopped and the network takes all the same: it is
//! read as any other, and counts once.

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use dashcore::Network;
use dashcore::network::address::Address as NetAddress;
use dashcore::network::constants::ServiceFlags;
use dashcore::network::message::{NetworkMessage, RawNetworkMessage, RawNetworkMessageCodec};
use dashcore::network::message_network::VersionMessage;
use futures_util::{SinkExt, StreamExt};
use key_wallet::managed_account::managed_account_trait::ManagedAccountTrait;
use platform_wallet::{AssetLockFundingType, AssetLockStatus};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::codec::Framed;

use super::super::own_spend_disk_tests::start_offline_spv;
use super::super::sent_again_tests::lock_heard;
use super::super::{balances, instant_lock, rows};
use super::*;
use crate::DashNetwork;
use crate::history::TxStatusKind;
use crate::platform::lease::mode_b::ResumedOnce;

/// A peer that takes whatever is sent to it, on every connection.
pub(crate) struct Peer {
    pub(crate) at: std::net::SocketAddr,
    got: Arc<Mutex<Vec<Txid>>>,
    connections: Arc<AtomicUsize>,
    ends: Option<(
        tokio::sync::oneshot::Sender<()>,
        std::thread::JoinHandle<()>,
    )>,
}

impl Drop for Peer {
    fn drop(&mut self) {
        let (end, runs) = self.ends.take().unwrap();
        let _ = end.send(());
        runs.join().unwrap();
    }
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
        let (end, ended) = tokio::sync::oneshot::channel();
        let runs = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async move {
                let socket = TcpListener::from_std(socket).unwrap();
                let accepts = async {
                    while let Ok((stream, _)) = socket.accept().await {
                        made.fetch_add(1, Ordering::SeqCst);
                        tokio::spawn(answer(stream, at, Arc::clone(&seen)));
                    }
                };
                tokio::select! {
                    () = accepts => {}
                    _ = ended => {}
                }
            });
        });
        let ends = Some((end, runs));
        Self {
            at,
            got,
            connections,
            ends,
        }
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
    let opening = async {
        loop {
            match stream.peek(&mut first).await {
                Ok(4) => return true,
                Ok(0) | Err(_) => return false,
                Ok(_) => tokio::time::sleep(std::time::Duration::from_millis(5)).await,
            }
        }
    };
    let whole = tokio::time::timeout(std::time::Duration::from_secs(10), opening).await;
    if !whole.unwrap_or(false) || first != magic.to_le_bytes() {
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

struct Fx {
    _dir: tempfile::TempDir,
    engine: Engine,
    session: Arc<NetworkSession>,
    id: WalletId,
    step: String,
    lock: Transaction,
    coin: OutPoint,
    paid: Transaction,
    peer: Peer,
}

impl Fx {
    /// The wallet at its next start, offline.
    fn new(kind: Kind) -> Self {
        let (_dir, engine, session, id, paid) = wallet_funded_unmined();
        let (funded, _) = final_at_tip(&engine, &session, id, vec![paid]);
        let paid = funded[0].clone();
        let coin = OutPoint::new(paid.txid(), 0);
        let peer = Peer::new();
        let (funding_type, flow) = kind.funding();
        if kind == Kind::TopUp {
            add_top_up_account(&engine, &session, id);
        }
        let credit = credit_script(&engine, &session, id, kind);
        let lock = asset_lock_to(&engine, &session, id, &[coin], (funding_type, credit));
        // Sent before.
        let step = match kind {
            Kind::Shield => "shield/0/funding",
            Kind::PlatformAddress => "paddr/0/funding",
            Kind::TopUp => "topup/0-0/funding",
            Kind::Registration => "",
        };
        let step = match kind {
            Kind::Registration => stuck_on(&engine, &session, id, &lock),
            _ => {
                signed_by(&engine, &session, id, &lock, (step, flow, funding_type));
                step.to_owned()
            }
        };
        mempool(&engine, &session, id, &lock);
        wait_stored(&session, id, &[lock.txid()]);
        let built = (funding_type, AssetLockStatus::Built);
        track_at(&engine, &session, id, &lock, built);
        let mut fx = Self {
            _dir,
            engine,
            session,
            id,
            step,
            lock,
            coin,
            paid,
            peer,
        };
        fx.restart();
        fx
    }

    fn restart(&mut self) {
        let mut options = super::super::offline();
        options.spv_peers = vec![self.peer.at.to_string()];
        let closed = self.engine.close_network(DashNetwork::Regtest);
        assert!(self.engine.block_on(closed).unwrap());
        let open = self.engine.open_network(DashNetwork::Regtest, options);
        self.session = self.engine.block_on(open).unwrap();
        refresh(&self.engine, &self.session, self.id);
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

    /// dash-spv alone hears the network's lock of the lock, as it does of one that is in
    /// its block, and what it has the app store is stored.
    fn heard(&self) {
        lock_heard(&self.session, &self.lock);
        let reruns = self.session.hub.take_lock_reruns();
        self.engine.block_on(async {
            for run in reruns {
                run.await.unwrap();
            }
        });
    }

    /// The store has `blob` as the InstantSend lock of the lock.
    fn store_as_its_lock(&self, blob: Vec<u8>) {
        let db = self.session.data_dir().join(crate::session::WALLET_DB_FILE);
        let db = rusqlite::Connection::open(db).unwrap();
        db.busy_timeout(std::time::Duration::from_secs(5)).unwrap();
        let txid = dashcore::hashes::Hash::to_byte_array(self.txid());
        let sql = "INSERT OR REPLACE INTO core_instant_locks \
                   (wallet_id, txid, islock_blob) VALUES (?1, ?2, ?3)";
        let row = rusqlite::params![&self.id.0[..], &txid[..], blob];
        assert_eq!(db.execute(sql, row).unwrap(), 1);
    }

    /// Activity's rows of the lock: their state and amount.
    fn listed(&self) -> Vec<(TxStatusKind, i64)> {
        let txid = self.txid().to_string();
        (rows(&self.engine, &self.session, self.id).into_iter())
            .filter(|r| r.0 == txid)
            .map(|r| (r.1, r.3))
            .collect()
    }

    /// What all coins of the wallet's own payment are worth.
    fn whole(&self) -> u64 {
        COIN * u64::try_from(self.paid.output.len()).unwrap()
    }

    fn assert_balance(&self, confirmed: u64, unconfirmed: u64, withheld: u64, when: &str) {
        let b = balances(&self.session, self.id);
        assert_eq!(
            (b.confirmed, b.unconfirmed, b.withheld, b.total),
            (confirmed, unconfirmed, withheld, confirmed + unconfirmed),
            "{when}"
        );
    }

    /// The steps Repair lists as stuck.
    fn stuck(&self) -> Vec<String> {
        let dp = self.session.dashpay(self.id);
        let all = self.engine.block_on(dp.stuck_shield_fundings()).unwrap();
        (all.into_iter()).map(|s| s.step).collect()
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

/// Repair's way from the stop to the payment that sends the lock's coins
/// back, which is out when this returns.
fn paid_back_under_repair(fx: &Fx) -> Transaction {
    assert_eq!(fx.stuck(), [fx.step.as_str()], "Repair doesn't list it");
    let refused = resolve(&fx.engine, &fx.session, fx.id, &fx.step);
    assert!(
        matches!(refused, Err(EngineError::SpvNotRunning)),
        "{refused:?}"
    );

    fx.stop();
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
    let back = paid_back_under_repair(&fx);
    fx.attempted();
    match lands {
        Lands::InstantLocked => fx.instant_locked(),
        Lands::Mined => {
            fx.headers(true);
            fx.mine_lock();
            fx.chain_lock_it();
        }
        Lands::MinedBeforeAStart => {
            fx.mine_lock();
            fx.restart();
            fx.headers(true);
            fx.after_an_attempt(Fx::connect);
            fx.attempted();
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

impl Fx {
    /// The headers the app has, in which the lock's block or another one stands.
    fn headers(&self, of_the_lock: bool) {
        let own = block_with(vec![self.lock.clone()]).block_hash();
        let other = block_with(vec![foreign()]).block_hash();
        let at = if of_the_lock { own } else { other };
        header_chain(&self.session, &[(TIP + 1, at), (TIP + 2, other)]);
    }

    /// The next block comes, with its ChainLock: nothing of it names the lock.
    fn a_later_block(&self) {
        let txs = vec![foreign()];
        let hash = block_with(txs.clone()).block_hash();
        mined(&self.engine, &self.session, self.id, TIP + 2, txs);
        chain_lock(&self.engine, &self.session, self.id, TIP + 2, hash);
    }

    /// The lock is stopped under Repair, while nothing waits for its proof, and the app
    /// is connected.
    fn stop(&self) {
        start_spv(&self.engine, &self.session);
        phase_one(
            &self.engine,
            &self.session,
            self.id,
            &self.step,
            self.txid(),
        );
        self.engine.block_on(self.session.stop_spv()).unwrap();
        self.connect();
        self.peer.got.lock().unwrap().clear();
    }

    /// Whether the lock may be read, as nothing holds it back.
    fn may_be_read(&self) -> bool {
        let (session, id, txid) = (Arc::clone(&self.session), self.id, self.txid());
        let gate = self.session.on_runtime(async move {
            let wallet = session.wallet(&id).await?;
            session.asset_lock_resume_gate(&wallet, txid).await
        });
        self.engine.block_on(gate).unwrap().is_some()
    }

    /// The lock was stopped under Repair, and in a block with its ChainLock, in an
    /// earlier session of a version that did not read it.
    fn stopped_and_settled(kind: Kind, closed_in_the_stop: bool) -> Self {
        let mut fx = Self::new(kind);
        fx.stop();
        if closed_in_the_stop {
            fx.restart();
        } else {
            fx.engine.block_on(fx.session.stop_spv()).unwrap();
        }
        rescan_back(&fx.engine, &fx.session, fx.id, &fx.paid);
        fx.headers(true);
        fx.mine_lock();
        fx.chain_lock_it();
        fx.assert_settles();
        let built = (kind.funding().0, AssetLockStatus::Built);
        track_at(&fx.engine, &fx.session, fx.id, &fx.lock, built);
        fx.restart();
        fx.peer.got.lock().unwrap().clear();
        assert_ne!(
            status(&fx.session, fx.id, &fx.step),
            Some(DispatchState::Sent)
        );
        fx
    }

    /// The attempts that `event` asks for have run and ended.
    fn after_an_attempt(&self, event: impl FnOnce(&Self)) {
        let leases = &self.session.leases;
        let begun = || leases.passes_begun();
        // One asked for while another runs is part of that one.
        let mut before = begun();
        eventually("no attempt runs", || {
            before = begun();
            !leases.pass_running(self.id)
        });
        event(self);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while begun() == before || leases.pass_running(self.id) {
            let late = std::time::Instant::now() > deadline;
            assert!(
                !late,
                "no attempt ended: {} begun, {before} before, the peer got {:?}",
                begun(),
                self.peer.got()
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    /// One more attempt has run after all that were asked for.
    fn attempted(&self) {
        self.after_an_attempt(|fx| fx.session.leases.request_resume(Some(fx.id)));
    }

    /// What is under way for the lock has ended.
    fn assert_settles(&self) {
        eventually("no pass runs", || {
            !self.session.leases.pass_running(self.id)
        });
    }

    fn assert_counts_once(&self, when: &str) {
        let spent = COIN - change(&self.engine, &self.session, self.id, &self.lock);
        let whole = COIN * u64::try_from(self.paid.output.len()).unwrap();
        let total = balances(&self.session, self.id).total;
        assert_eq!(total, whole - spent, "{when}");
        assert_eq!(self.stuck(), [""; 0], "{when}: Repair lists it");
        // The network may get the very same payment again, as of any open lock.
        let others: Vec<_> = (self.peer.got().into_iter())
            .filter(|t| *t != self.txid())
            .collect();
        assert_eq!(others, [], "{when}: something else was sent");
        let step = self.session.leases.call_step(self.id, &self.step);
        assert!(step.self_spends.is_empty(), "{when}: paid back");
    }
}

/// A stopped lock that the network settled in an earlier session, of which no word
/// comes any more, is read once any later block has its ChainLock, however many
/// starts pass before. Nothing is sent.
fn read_after_a_start(kind: Kind, closed_in_the_stop: bool) {
    let mut fx = Fx::stopped_and_settled(kind, closed_in_the_stop);
    for start in 1..=2 {
        fx.restart();
        fx.headers(true);
        fx.after_an_attempt(Fx::connect);
        fx.attempted();
        refresh(&fx.engine, &fx.session, fx.id);
        assert_ne!(
            status(&fx.session, fx.id, &fx.step),
            Some(DispatchState::Sent),
            "start {start}"
        );
        assert!(!fx.may_be_read(), "start {start}");
        assert_eq!(fx.peer.got(), [], "start {start}: sent again");
    }
    fx.a_later_block();
    fx.assert_reads_sent();
    fx.assert_counts_once("with the later block");
    fx.restart();
    fx.headers(true);
    fx.connect();
    fx.assert_reads_sent();
    fx.assert_counts_once("at the next start");
}

impl Fx {
    /// As [`Fx::stopped_and_settled`], its record stored with the ChainLock, as a scan
    /// stores one of a block below the ChainLock it knows. No word of it comes any more.
    fn stopped_and_final(kind: Kind) -> Self {
        use platform_wallet::changeset::PlatformWalletPersistence;
        let mut fx = Self::new(kind);
        fx.stop();
        fx.engine.block_on(fx.session.stop_spv()).unwrap();
        rescan_back(&fx.engine, &fx.session, fx.id, &fx.paid);
        fx.headers(true);
        fx.chain_lock_it();
        fx.mine_lock();
        let persister = Arc::clone(&fx.session.live().unwrap().persister);
        eventually("it is stored ChainLocked", || {
            (persister.get_core_tx_record(fx.id.0, &fx.txid()).unwrap())
                .is_some_and(|r| r.context.is_chain_locked())
        });
        drop(persister);
        let built = (kind.funding().0, AssetLockStatus::Built);
        track_at(&fx.engine, &fx.session, fx.id, &fx.lock, built);
        fx.restart();
        fx.headers(true);
        fx.peer.got.lock().unwrap().clear();
        assert_ne!(
            status(&fx.session, fx.id, &fx.step),
            Some(DispatchState::Sent)
        );
        fx
    }

    /// Whether another move of `kind` may begin.
    fn takes_another(&self, kind: Kind) -> bool {
        let (funding_type, flow) = kind.funding();
        let step = match kind {
            Kind::Shield => "shield/1/funding",
            _ => "paddr/1/funding",
        };
        let (funding_type, flow) = match kind {
            Kind::Shield => (funding_type, flow),
            _ => Kind::PlatformAddress.funding(),
        };
        let purpose = GrantPurpose::PlatformOp {
            max_duffs: 10_000_000,
            max_credits: 0,
        };
        let grant = (self.session.vault())
            .authorize(purpose, Some(&self.id.0), Credential::None)
            .unwrap()
            .id;
        let grants = [grant];
        let lease = self.session.begin_lease(self.id, flow, &grants);
        let lease = self.engine.block_on(lease).unwrap();
        let fence = self.session.coin_fence(self.id);
        let fence = self.engine.block_on(fence).unwrap();
        let key = FundingKey {
            funding_type,
            identity_index: 0,
            account: 0,
        };
        let permit = self.session.funding_call_permit(
            &lease,
            "create_funded_asset_lock_proof",
            1_000_000,
            step.to_owned(),
            key,
            fence,
        );
        let permit = self.engine.block_on(permit);
        permit.is_ok()
    }

    /// What Finish of the move does before it has Platform apply it: the lock's proof.
    fn finish(&self) -> ResumedOnce {
        let (session, id) = (Arc::clone(&self.session), self.id);
        let lock = OutPoint::new(self.txid(), 0);
        let wait = std::time::Duration::from_secs(5);
        let finished = self.session.on_runtime(async move {
            let wallet = session.wallet(&id).await?;
            session.resume_asset_lock_once(wallet, lock, wait).await
        });
        self.engine.block_on(finished).unwrap()
    }

    fn assert_offers_no_way_back(&self) {
        let dp = self.session.dashpay(self.id);
        let listed = self.engine.block_on(dp.stuck_shield_fundings()).unwrap();
        assert!(listed.iter().all(|s| s.repair.is_err()), "{listed:?}");
        self.assert_refuses_to_pay_back("final");
    }
}

/// A stopped lock whose record is stored with its ChainLock is read at the next start,
/// with no further word of it, and another move can begin.
fn final_is_read_at_a_start(kind: Kind) {
    let mut fx = Fx::stopped_and_final(kind);
    fx.assert_offers_no_way_back();
    fx.connect();
    fx.assert_reads_sent();
    fx.assert_counts_once("at the start");
    assert!(fx.takes_another(kind));
    fx.restart();
    fx.headers(true);
    fx.assert_reads_sent();
    fx.assert_counts_once("at the next start");
    assert!(fx.takes_another(kind));
}

#[test]
fn a_stopped_transfer_to_shielded_that_is_final_is_read_at_a_start() {
    final_is_read_at_a_start(Kind::Shield);
}

#[test]
fn a_stopped_transfer_to_platform_that_is_final_is_read_at_a_start() {
    final_is_read_at_a_start(Kind::PlatformAddress);
}

#[test]
fn a_stopped_top_up_that_is_final_is_read_at_a_start() {
    final_is_read_at_a_start(Kind::TopUp);
}

#[test]
fn a_stopped_registration_that_is_final_is_read_at_a_start() {
    final_is_read_at_a_start(Kind::Registration);
}

/// A stopped lock that an earlier session sent, and that the network takes all the same, is
/// finished at a start. `closed`: its block and ChainLock come while the app is closed.
fn sent_is_finished_after_a_start(closed: bool) {
    let mut fx = Fx::new(Kind::Shield);
    fx.stop();
    fx.engine.block_on(fx.session.stop_spv()).unwrap();
    rescan_back(&fx.engine, &fx.session, fx.id, &fx.paid);
    let sent = (Kind::Shield.funding().0, AssetLockStatus::Broadcast);
    track_at(&fx.engine, &fx.session, fx.id, &fx.lock, sent);
    if closed {
        // The scan stores both before the app is closed, and nothing reads them.
        fx.chain_lock_it();
        fx.mine_lock();
        wait_stored(&fx.session, fx.id, &[fx.txid()]);
    }
    fx.restart();
    fx.headers(true);
    fx.peer.got.lock().unwrap().clear();
    fx.after_an_attempt(Fx::connect);
    if !closed {
        refresh(&fx.engine, &fx.session, fx.id);
        assert!(!fx.may_be_read(), "in no block yet");
        assert_eq!(fx.peer.got(), []);
        fx.mine_lock();
        fx.chain_lock_it();
    }
    fx.assert_reads_sent();
    fx.assert_counts_once("after the start");
    assert!(fx.takes_another(Kind::Shield));
    fx.restart();
    fx.headers(true);
    fx.connect();
    fx.assert_reads_sent();
    fx.assert_counts_once("at the next start");
}

#[test]
fn a_stopped_transfer_mined_after_a_start_is_finished() {
    sent_is_finished_after_a_start(false);
}

#[test]
fn a_stopped_transfer_mined_while_closed_is_finished_after_a_start() {
    sent_is_finished_after_a_start(true);
}

/// So it is where the headers come only after its first attempt.
fn final_is_read_once_its_headers_come(kind: Kind) {
    let mut fx = Fx::stopped_and_final(kind);
    fx.restart();
    fx.after_an_attempt(Fx::connect);
    fx.attempted();
    refresh(&fx.engine, &fx.session, fx.id);
    assert!(!fx.may_be_read(), "without its header");
    assert_ne!(
        status(&fx.session, fx.id, &fx.step),
        Some(DispatchState::Sent)
    );
    assert_eq!(fx.peer.got(), []);
    fx.headers(true);
    let synced = dash_spv::SyncState::Synced;
    super::super::scanned_block_tests::headers_up_to(&fx.session, synced, TIP + 2);
    fx.assert_reads_sent();
    fx.assert_counts_once("once its headers are there");
    assert!(fx.takes_another(kind));
}

#[test]
fn a_stopped_transfer_to_shielded_is_read_once_its_headers_come() {
    final_is_read_once_its_headers_come(Kind::Shield);
}

#[test]
fn a_stopped_transfer_to_platform_is_read_once_its_headers_come() {
    final_is_read_once_its_headers_come(Kind::PlatformAddress);
}

#[test]
fn a_stopped_top_up_is_read_once_its_headers_come() {
    final_is_read_once_its_headers_come(Kind::TopUp);
}

#[test]
fn a_stopped_registration_is_read_once_its_headers_come() {
    final_is_read_once_its_headers_come(Kind::Registration);
}

/// The next ChainLock or a new connection has it asked again, too.
#[test]
fn a_stopped_transfer_is_asked_about_again_at_a_chain_lock_or_a_connection() {
    use dash_spv::EventHandler;
    use dash_spv::network::NetworkEvent;
    for connection in [false, true] {
        let mut fx = Fx::stopped_and_final(Kind::Shield);
        fx.restart();
        fx.after_an_attempt(Fx::connect);
        fx.attempted();
        assert!(!fx.may_be_read(), "without its header");
        fx.headers(true);
        if connection {
            let hub = &fx.session.hub;
            hub.on_network_event(&NetworkEvent::PeerDisconnected(fx.peer.at));
            hub.on_network_event(&NetworkEvent::PeerConnected(fx.peer.at));
        } else {
            fx.a_later_block();
        }
        fx.assert_reads_sent();
    }
}

/// Its record does not read: another transfer goes on meanwhile, and it is asked again
/// at the next ChainLocks. `locked`: the network's InstantSend lock of it was heard.
fn record_did_not_read(locked: bool) {
    let fx = Fx::stopped_and_settled(Kind::Shield, false);
    let txid = dashcore::hashes::Hash::to_byte_array(fx.txid());
    let db = fx.session.data_dir().join(crate::session::WALLET_DB_FILE);
    let db = rusqlite::Connection::open(db).unwrap();
    db.busy_timeout(std::time::Duration::from_secs(5)).unwrap();
    let store = |blob: &[u8]| {
        let sql = "UPDATE core_transactions SET record_blob = ?1 WHERE txid = ?2";
        let changed = db.execute(sql, rusqlite::params![blob, &txid[..]]);
        assert_eq!(changed.unwrap(), 1);
    };
    let sql = "SELECT record_blob FROM core_transactions WHERE txid = ?1";
    let record: Vec<u8> = (db.query_row(sql, [&txid[..]], |r| r.get(0))).unwrap();
    store(&[0]);
    fx.headers(true);
    if locked {
        let heard = |h: &mut crate::history::WalletHistory| h.session_locks.insert(fx.txid());
        assert!(fx.session.hub.history.with_wallet(fx.id, heard));
    }
    fx.after_an_attempt(Fx::connect);
    fx.attempted();
    assert!(!fx.may_be_read());
    assert_eq!(fx.peer.got(), []);
    assert!(fx.takes_another(Kind::PlatformAddress), "another goes on");
    store(&record);
    for height in [TIP + 2, TIP + 3] {
        let txs = vec![foreign()];
        let hash = block_with(txs.clone()).block_hash();
        let own = block_with(vec![fx.lock.clone()]).block_hash();
        header_chain(&fx.session, &[(TIP + 1, own), (height, hash)]);
        mined(&fx.engine, &fx.session, fx.id, height, txs);
        let before = fx.session.leases.passes_begun();
        chain_lock(&fx.engine, &fx.session, fx.id, height, hash);
        eventually("an attempt follows", || {
            fx.session.leases.passes_begun() > before
        });
        eventually("it ended", || {
            !fx.session.leases.pass_running(fx.id) || fx.may_be_read()
        });
        if fx.may_be_read() {
            break;
        }
    }
    fx.assert_reads_sent();
}

#[test]
fn a_stopped_transfer_whose_record_did_not_read_is_read_later() {
    record_did_not_read(false);
}

#[test]
fn a_stopped_transfer_the_network_locked_whose_record_did_not_read_is_read_later() {
    record_did_not_read(true);
}

/// A lock of `tx` as the store keeps it.
fn stored_lock_of(tx: &Transaction) -> Vec<u8> {
    let lock = dashcore::InstantLock {
        txid: tx.txid(),
        inputs: tx.input.iter().map(|i| i.previous_output).collect(),
        ..Default::default()
    };
    bincode::serde::encode_to_vec(&lock, bincode::config::standard()).unwrap()
}

/// A stored InstantSend lock settles it only while it reads and is its own.
#[test]
fn a_stopped_transfer_whose_stored_lock_does_not_read_stays_stopped() {
    let fx = Fx::new(Kind::Shield);
    fx.stop();
    rescan_back(&fx.engine, &fx.session, fx.id, &fx.paid);
    for blob in [vec![0], vec![], stored_lock_of(&fx.paid)] {
        fx.store_as_its_lock(blob);
        fx.attempted();
        assert!(!fx.may_be_read());
    }
    assert_eq!(fx.peer.got(), []);
    fx.store_as_its_lock(stored_lock_of(&fx.lock));
    assert!(fx.may_be_read());
}

/// Another payment of its coin is final: it stays stopped, though a lock of it was heard.
#[test]
fn a_stopped_transfer_whose_coin_another_payment_took_stays_stopped() {
    let fx = Fx::new(Kind::Shield);
    let back = paid_back_under_repair(&fx);
    let txs = vec![back.clone()];
    let hash = block_with(txs.clone()).block_hash();
    header_chain(&fx.session, &[(TIP + 1, hash)]);
    mined(&fx.engine, &fx.session, fx.id, TIP + 1, txs);
    chain_lock(&fx.engine, &fx.session, fx.id, TIP + 1, hash);
    fx.attempted();
    let heard = |h: &mut crate::history::WalletHistory| h.session_locks.insert(fx.txid());
    assert!(fx.session.hub.history.with_wallet(fx.id, heard));
    fx.peer.got.lock().unwrap().clear();
    fx.attempted();
    assert!(!fx.may_be_read());
    assert!(!fx.peer.got().contains(&fx.txid()));
}

/// Its note names the very block it is in: it is asked about again once the headers have
/// put it back there, with no further word of it.
#[test]
fn a_stopped_transfer_whose_note_names_its_block_is_read_once_its_headers_come() {
    let mut fx = Fx::stopped_and_final(Kind::Shield);
    let block = block_with(vec![fx.lock.clone()]).block_hash();
    let appdb = Arc::clone(&fx.session.live().unwrap().appdb);
    let note = crate::fork_marks::writes(&[(fx.txid(), block)], &Default::default());
    for (key, value) in note {
        (appdb.set_setting(&fx.id.to_string(), &key, value.as_deref())).unwrap();
    }
    drop(appdb);
    fx.restart();
    fx.after_an_attempt(Fx::connect);
    fx.attempted();
    assert!(!fx.may_be_read(), "without its header");
    assert_eq!(fx.peer.got(), []);
    fx.after_an_attempt(|fx| {
        fx.headers(true);
        let synced = dash_spv::SyncState::Synced;
        super::super::scanned_block_tests::headers_up_to(&fx.session, synced, TIP + 2);
    });
    fx.assert_reads_sent();
    fx.assert_counts_once("once its headers are there");
}

/// A block gives its coin to another payment while its lock is looked up: that counts.
#[test]
fn a_stopped_transfer_whose_coin_goes_during_the_look_stays_stopped() {
    let fx = Fx::new(Kind::Shield);
    let back = paid_back_under_repair(&fx);
    fx.attempted();
    let heard = |h: &mut crate::history::WalletHistory| h.session_locks.insert(fx.txid());
    assert!(fx.session.hub.history.with_wallet(fx.id, heard));
    let pause = Arc::new(crate::coins::TestPause::default());
    *fx.session.hub.awaits_evidence.pause.lock().unwrap() = Some(Arc::clone(&pause));
    let (session, id, txid) = (Arc::clone(&fx.session), fx.id, fx.txid());
    let look = fx.session.rt.spawn(async move {
        let wallet = session.wallet(&id).await.unwrap();
        let gate = session.asset_lock_resume_gate(&wallet, txid).await;
        gate.unwrap().is_some()
    });
    eventually("its lock is known", || {
        pause.reached.load(std::sync::atomic::Ordering::SeqCst)
    });
    mined(&fx.engine, &fx.session, fx.id, TIP + 1, vec![back]);
    pause.release.notify_one();
    assert!(!fx.engine.block_on(look).unwrap());
}

/// Finish has its proof, too, also while no peer is there.
#[test]
fn a_stopped_transfer_that_is_final_can_be_finished() {
    for kind in [Kind::Shield, Kind::PlatformAddress] {
        let fx = Fx::stopped_and_final(kind);
        assert!(!fx.takes_another(kind), "{kind:?}");
        let headers = Arc::new(move |_| -> futures_util::future::BoxFuture<'static, _> {
            Box::pin(async { None })
        });
        fx.session.hub.attach_headers(headers);
        assert!(
            matches!(fx.finish(), ResumedOnce::Stopped),
            "{kind:?}: without headers"
        );
        fx.headers(true);
        let finished = fx.finish();
        assert!(
            matches!(finished, ResumedOnce::Ran(Ok(()))),
            "{kind:?}: {finished:?}"
        );
        assert_eq!(fx.peer.got(), [], "{kind:?}");
        fx.assert_reads_sent();
        fx.assert_counts_once("finished");
        assert!(fx.takes_another(kind), "{kind:?}");
    }
}

/// A stopped lock that no block has stays stopped over a start: nothing is sent, its
/// coins are the wallet's, it reads as abandoned, and Repair can send them back.
fn stays_stopped(recorded: bool) {
    let mut fx = Fx::new(Kind::Shield);
    fx.stop();
    rescan_back(&fx.engine, &fx.session, fx.id, &fx.paid);
    let said = |fx: &Fx| (fx.listed(), balances(&fx.session, fx.id).total);
    let stopped = said(&fx);
    let whole = COIN * u64::try_from(fx.paid.output.len()).unwrap();
    assert_eq!(stopped.1, whole);
    assert_eq!(stopped.0[0].0, TxStatusKind::Abandoned);
    if !recorded {
        fx.engine.block_on(fx.session.stop_spv()).unwrap();
        fx.forget_its_record();
    }
    for start in 0..=2 {
        fx.restart();
        fx.headers(false);
        fx.peer.got.lock().unwrap().clear();
        // First one without a connection.
        if start > 0 {
            fx.after_an_attempt(Fx::connect);
            fx.a_later_block();
            fx.attempted();
        }
        assert!(!fx.may_be_read(), "start {start}");
        assert_eq!(fx.peer.got(), [], "start {start}");
        assert_eq!(said(&fx).1, whole, "start {start}");
        if recorded {
            assert_eq!(said(&fx), stopped, "start {start}");
        }
    }
    let back = resolve(&fx.engine, &fx.session, fx.id, &fx.step).unwrap();
    assert!(back.input.iter().any(|i| i.previous_output == fx.coin));
}

#[test]
fn a_stopped_transfer_no_block_has_stays_stopped() {
    stays_stopped(true);
}

#[test]
fn a_stopped_transfer_without_a_record_stays_stopped() {
    stays_stopped(false);
}

impl Fx {
    /// The store has no record of the lock.
    fn forget_its_record(&self) {
        let db = self.session.data_dir().join(crate::session::WALLET_DB_FILE);
        let db = rusqlite::Connection::open(db).unwrap();
        db.busy_timeout(std::time::Duration::from_secs(5)).unwrap();
        let txid: &[u8] = &dashcore::hashes::Hash::to_byte_array(self.txid());
        let gone = db.execute("DELETE FROM core_transactions WHERE txid = ?1", [txid]);
        gone.unwrap();
    }
}

/// While a stop holds the lock, no attempt gives the wallet its record back; the one
/// that waited does.
#[test]
fn a_transfer_keeps_its_record_out_while_it_is_being_stopped() {
    let fx = Fx::stopped_and_settled(Kind::Shield, false);
    let recorded = || {
        let (session, id, txid) = (Arc::clone(&fx.session), fx.id, fx.txid());
        let read = fx.session.on_runtime(async move {
            let wallet = session.wallet(&id).await?;
            let state = wallet.state().await;
            let accounts = state.core_wallet.accounts.all_accounts();
            Ok(accounts
                .iter()
                .any(|a| a.transactions().contains_key(&txid)))
        });
        fx.engine.block_on(read).unwrap()
    };
    assert!(!recorded(), "at the start");
    fx.headers(true);
    let stops = fx.session.asset_lock_gate(fx.id, fx.txid());
    let stops = fx.engine.block_on(stops.write_owned());
    fx.connect();
    eventually("an attempt runs", || fx.session.leases.pass_running(fx.id));
    std::thread::sleep(std::time::Duration::from_secs(3));
    assert!(!recorded(), "while it is stopped");
    drop(stops);
    eventually("its record is back", recorded);
    fx.a_later_block();
    fx.assert_reads_sent();
}

impl Fx {
    /// A stopped lock, in a block or not, whose only InstantSend lock is one of an
    /// unverified row. It is not read.
    fn stopped_with_a_doubt(in_a_block: bool) -> Self {
        let fx = Self::new(Kind::Shield);
        fx.stop();
        rescan_back(&fx.engine, &fx.session, fx.id, &fx.paid);
        if in_a_block {
            fx.headers(true);
            fx.mine_lock();
        }
        let doubt = |h: &mut crate::history::WalletHistory| {
            h.txs.get_mut(&fx.txid()).unwrap().instant_locked = true;
            h.fork_unverified.insert(fx.txid());
        };
        fx.session.hub.history.with_wallet(fx.id, doubt);
        fx.attempted();
        assert!(!fx.may_be_read());
        assert_eq!(fx.peer.got(), []);
        fx
    }
}

/// An InstantSend lock that only an unverified row names doesn't settle a stopped lock,
/// in a block either: its ChainLock does.
#[test]
fn a_stopped_transfer_with_an_unverified_lock_waits_for_its_chain_lock() {
    let fx = Fx::stopped_with_a_doubt(true);
    fx.chain_lock_it();
    fx.assert_reads_sent();
}

/// So does the network's InstantSend lock, heard once.
#[test]
fn a_stopped_transfer_with_an_unverified_lock_is_read_once_it_is_heard() {
    let fx = Fx::stopped_with_a_doubt(false);
    fx.instant_locked();
    fx.assert_reads_sent();
}

/// In a block, too, an attempt follows, though nothing else tells the wallet.
#[test]
fn a_heard_lock_starts_an_attempt_at_a_stopped_transfer() {
    let fx = Fx::stopped_with_a_doubt(true);
    lock_heard(&fx.session, &fx.lock);
    eventually("an attempt goes through", || fx.peer.got() == [fx.txid()]);
    assert!(fx.may_be_read());
}

#[test]
fn a_stopped_transfer_to_shielded_is_read_after_a_start() {
    read_after_a_start(Kind::Shield, false);
}

#[test]
fn a_transfer_to_shielded_closed_while_it_is_stopped_is_read_after_a_start() {
    read_after_a_start(Kind::Shield, true);
}

#[test]
fn a_stopped_transfer_to_platform_is_read_after_a_start() {
    read_after_a_start(Kind::PlatformAddress, false);
}

/// The lock is heard while it is in its block, and the app is opened again: that is
/// known, and it is finished before its ChainLock. `taken`: that block is replaced by one
/// with another payment of its coin, and it stays stopped.
fn heard_in_its_block(taken: bool) {
    let mut fx = Fx::new(Kind::Shield);
    let back = match taken {
        true => vec![paid_back_under_repair(&fx)],
        false => {
            fx.stop();
            rescan_back(&fx.engine, &fx.session, fx.id, &fx.paid);
            vec![]
        }
    };
    fx.attempted();
    fx.headers(true);
    fx.mine_lock();
    let _held = fx.session.leases.stops.hold_passes();
    fx.heard();
    wait_stored(&fx.session, fx.id, &[fx.txid()]);
    if taken {
        super::super::deliver(&fx.engine, &fx.session, fx.id, |wm| {
            Box::pin(async move {
                wm.truncate_above(TIP).unwrap();
            })
        });
        mined(&fx.engine, &fx.session, fx.id, TIP + 1, back.clone());
        wait_stored(&fx.session, fx.id, &[back[0].txid()]);
    }
    fx.restart();
    let hash = match taken {
        true => block_with(back).block_hash(),
        false => block_with(vec![fx.lock.clone()]).block_hash(),
    };
    header_chain(&fx.session, &[(TIP + 1, hash)]);
    fx.peer.got.lock().unwrap().clear();
    if taken {
        fx.after_an_attempt(Fx::connect);
        fx.attempted();
        assert!(!fx.may_be_read());
        assert!(!fx.peer.got().contains(&fx.txid()));
        return;
    }
    assert!(fx.may_be_read());
    fx.connect();
    eventually("an attempt goes through", || fx.peer.got() == [fx.txid()]);
    fx.chain_lock_it();
    fx.assert_reads_sent();
    fx.assert_counts_once("after the start");
}

#[test]
fn a_stopped_transfer_whose_lock_was_heard_in_its_block_is_finished_after_a_start() {
    heard_in_its_block(false);
}

#[test]
fn a_stopped_transfer_whose_coin_a_block_gave_to_another_payment_stays_stopped() {
    heard_in_its_block(true);
}

/// One whose note does not read goes by the lock that is stored of it. Without one Repair
/// stops it again at the tip and pays its coins back, and if a block takes it after all, it
/// counts and the payment back does not. `stored`: a verified one that names another
/// payment, which counts as its lock.
fn goes_by_its_stored_lock(stored: bool) {
    let mut fx = out_of_its_block(Noted::Unreadable);
    if stored {
        fx.store_as_its_lock(stored_lock_of(&fx.paid));
    }
    fx.start_with_its_headers();
    fx.scan_from(FUNDED_AT);
    if stored {
        fx.assert_refuses_to_pay_back("its lock counts as known");
        assert!(!fx.may_be_read());
        return;
    }
    phase_one(&fx.engine, &fx.session, fx.id, &fx.step, fx.txid());
    fx.scan_from(FUNDED_AT);
    fx.start_with_its_headers();
    fx.assert_balance(fx.whole(), 0, 0, "its coins are back");
    let back = resolve(&fx.engine, &fx.session, fx.id, &fx.step).unwrap();
    assert!(back.input.iter().any(|i| i.previous_output == fx.coin));
    fx.attempted();
    assert!(!fx.may_be_read());
    assert!(!fx.peer.got().contains(&fx.txid()));

    let txs = vec![fx.lock.clone()];
    let hash = block_with(txs.clone()).block_hash();
    let other = block_with(vec![foreign()]).block_hash();
    let chain = [(TIP + 1, other), (TIP + 2, other), (TIP + 3, hash)];
    header_chain(&fx.session, &chain);
    mined(&fx.engine, &fx.session, fx.id, TIP + 3, txs);
    chain_lock(&fx.engine, &fx.session, fx.id, TIP + 3, hash);
    fx.assert_reads_sent();
    let change = change(&fx.engine, &fx.session, fx.id, &fx.lock);
    for start in 0..=1 {
        if start == 1 {
            fx.restart();
            header_chain(&fx.session, &chain);
        }
        fx.assert_balance(fx.whole() - COIN + change, 0, 0, "a block has it after all");
        assert_eq!(fx.stuck(), [""; 0], "start {start}");
        let listed = fx.listed();
        assert!(
            matches!(
                listed[..],
                [(TxStatusKind::Confirming | TxStatusKind::Confirmed, _)]
            ),
            "start {start}: {listed:?}"
        );
    }
}

#[test]
fn a_stopped_transfer_whose_note_does_not_read_can_be_paid_back() {
    goes_by_its_stored_lock(false);
}

#[test]
fn a_stopped_transfer_whose_stored_lock_names_another_payment_is_not_paid_back() {
    goes_by_its_stored_lock(true);
}

/// What the wallet noted of a stopped lock's own block, in [`out_of_its_block`].
#[derive(Debug, Clone, Copy, PartialEq)]
enum Noted {
    Kept,
    Unreadable,
}

/// Its block is replaced, and the app is opened again on the new chain: it stays stopped,
/// nothing is sent, the balance is right, and Repair lists it.
fn out_of_its_block(noted: Noted) -> Fx {
    let mut fx = Fx::new(Kind::Shield);
    fx.stop();
    rescan_back(&fx.engine, &fx.session, fx.id, &fx.paid);
    fx.headers(true);
    fx.mine_lock();
    wait_stored(&fx.session, fx.id, &[fx.txid()]);
    fx.replace_its_block();
    let appdb = Arc::clone(&fx.session.live().unwrap().appdb);
    eventually("its block is noted", || {
        let marks = crate::fork_marks::load(&appdb, fx.id).unwrap();
        marks.contains_key(&fx.txid())
    });
    let block = block_with(vec![fx.lock.clone()]).block_hash();
    let locked = std::collections::HashSet::from([fx.txid()]);
    for (key, kept) in crate::fork_marks::writes(&[(fx.txid(), block)], &locked) {
        let value = match noted {
            Noted::Kept => kept,
            Noted::Unreadable => Some("?".to_owned()),
        };
        (appdb.set_setting(&fx.id.to_string(), &key, value.as_deref())).unwrap();
    }
    drop(appdb);
    fx.restart();
    fx.headers(false);
    fx.peer.got.lock().unwrap().clear();
    fx.after_an_attempt(Fx::connect);
    for block in [false, true] {
        if block {
            fx.a_later_block();
            fx.attempted();
        }
        assert!(!fx.may_be_read(), "{noted:?}");
        assert_eq!(fx.peer.got(), [], "{noted:?}");
        assert_ne!(
            status(&fx.session, fx.id, &fx.step),
            Some(DispatchState::Sent)
        );
        assert_eq!(fx.stuck(), [fx.step.as_str()], "Repair lists it");
        let change = change(&fx.engine, &fx.session, fx.id, &fx.lock);
        fx.assert_balance(fx.whole() - COIN, 0, change, "after the start");
    }
    fx
}

#[test]
fn a_stopped_transfer_out_of_its_block_stays_stopped_at_a_start() {
    out_of_its_block(Noted::Kept);
}

#[test]
fn a_stopped_transfer_out_of_its_block_whose_note_does_not_read_stays_stopped() {
    out_of_its_block(Noted::Unreadable);
}

impl Fx {
    /// The app's headers are in `state` and stay so, whatever the client says, which has
    /// no such chain.
    fn headers_are(&self, state: dash_spv::SyncState) {
        let mut headers = dash_spv::BlockHeadersProgress::default();
        headers.set_state(state);
        headers.update_tip_height(TIP + 2);
        headers.update_target_height(TIP + 2);
        let mut progress = dash_spv::SyncProgress::default();
        progress.update_headers(headers);
        self.session.hub.tracker().set_running(true);
        self.session.hub.pin_progress(&progress);
    }

    /// The app is synced, and the wallet's blocks are compared with the headers.
    fn synced(&self) {
        self.headers(false);
        self.headers_are(dash_spv::SyncState::Synced);
        self.engine.block_on(self.session.note_replaced_blocks());
    }

    /// The next start, connected, with the headers the last session had saved.
    fn start_with_its_headers(&mut self) {
        self.engine.block_on(self.session.stop_spv()).unwrap();
        let other = block_with(vec![foreign()]).block_hash();
        let saved = [TIP + 1, TIP + 2].map(|height| (height, other, 1));
        crate::chain_gaps::tests::write_headers_of(self.session.data_dir(), &saved);
        self.restart();
        self.headers(false);
        self.connect();
        self.synced();
    }

    /// The blocks from `from` on are scanned.
    fn scan_from(&self, from: u32) {
        for height in from..=TIP + 2 {
            let txs = match height == FUNDED_AT + 1 {
                true => vec![self.paid.clone()],
                false => vec![foreign()],
            };
            mined(&self.engine, &self.session, self.id, height, txs);
        }
        self.session.hub.settle_rereads();
    }

    /// The next start takes the wallet to its chain with nothing asked of the user, and
    /// Repair pays the coins back. The lock is never sent.
    fn pay_back_after_a_start(mut self) {
        let change = change(&self.engine, &self.session, self.id, &self.lock);
        self.assert_balance(self.whole() - COIN + change, 0, 0, "before the start");
        self.a_later_block();
        self.synced();
        self.start_with_its_headers();
        self.scan_from(FUNDED_AT);
        self.assert_balance(self.whole() - COIN, 0, change, "after the start");
        // Only at the tip is it known what the scanned blocks left out.
        self.headers_are(dash_spv::SyncState::Syncing);
        self.assert_refuses_to_pay_back("not at the tip");
        assert!(!self.listed().iter().any(|r| r.0 == TxStatusKind::Abandoned));
        self.headers_are(dash_spv::SyncState::Synced);
        phase_one(
            &self.engine,
            &self.session,
            self.id,
            &self.step,
            self.txid(),
        );
        self.scan_from(FUNDED_AT);
        self.start_with_its_headers();
        self.assert_balance(self.whole(), 0, 0, "its coins are back");
        let back = resolve(&self.engine, &self.session, self.id, &self.step).unwrap();
        assert!(back.input.iter().any(|i| i.previous_output == self.coin));
        self.attempted();
        assert!(!self.may_be_read());
        assert!(!self.peer.got().contains(&self.txid()));
    }
}

/// News of a block may be on its way into the store, read before the stop: it is written
/// first, or it would put the change of the stopped lock back.
#[test]
fn a_stop_waits_for_the_news_that_is_being_stored() {
    let fx = Fx::new(Kind::Shield);
    start_spv(&fx.engine, &fx.session);
    let manager = fx.session.manager().unwrap();
    let held = fx.engine.block_on(manager.hold_event_writes());
    let (session, id, txid) = (Arc::clone(&fx.session), fx.id, fx.txid());
    let own = BTreeSet::from([txid]);
    let stop = fx.session.rt.spawn(async move {
        let manager = session.manager()?;
        (session.abandon_inner_funding(&manager, id, txid, &own, None, None)).await
    });
    std::thread::sleep(std::time::Duration::from_secs(2));
    assert!(!stop.is_finished());
    let listed = fx.session.hub.history.get(&id, &txid).unwrap();
    assert!(!listed.is_abandoned());
    drop(held);
    let stopped = fx.engine.block_on(stop).unwrap().unwrap();
    assert_eq!(stopped.len(), 1);
    let listed = fx.session.hub.history.get(&id, &txid).unwrap();
    assert!(listed.is_abandoned());
}

/// The store does not take that news in time: the stop says so and changes nothing, holds up
/// nothing after it, and the next one goes through.
#[test]
fn a_stop_gives_up_on_news_that_is_never_stored() {
    let fx = Fx::new(Kind::Shield);
    start_spv(&fx.engine, &fx.session);
    let manager = fx.session.manager().unwrap();
    *fx.session.hub.writes_wait.lock().unwrap() = Some(std::time::Duration::from_millis(300));
    let (id, txid, own) = (fx.id, fx.txid(), BTreeSet::from([fx.txid()]));
    let stop = || {
        (fx.engine).block_on(
            fx.session
                .abandon_inner_funding(&manager, id, txid, &own, None, None),
        )
    };
    let listed = || {
        fx.session
            .hub
            .history
            .get(&id, &txid)
            .unwrap()
            .is_abandoned()
    };
    let held = fx.engine.block_on(manager.hold_event_writes());
    for _ in 0..2 {
        let said = stop();
        assert!(
            matches!(said, Err(crate::EngineError::StoreBehind)),
            "{said:?}"
        );
        assert_eq!(said.unwrap_err().code(), "rescan_in_progress");
        assert!(!listed());
    }
    assert!(fx.session.wallet_lifecycle.try_hold().is_some());
    let fence = (fx.engine).block_on(fx.session.try_coin_fence(id)).unwrap();
    assert!(fence.is_some(), "its coins are free");
    drop((fence, held));
    assert_eq!(stop().unwrap().len(), 1);
    assert!(listed());
}

/// The network is closed while a stop waits for that news: the stop ends at once, having
/// changed nothing, and the close goes on.
#[test]
fn a_close_ends_a_stops_wait_for_the_news() {
    let fx = Fx::new(Kind::Shield);
    start_spv(&fx.engine, &fx.session);
    let manager = fx.session.manager().unwrap();
    let held = fx.engine.block_on(manager.hold_event_writes());
    let (session, id, txid) = (Arc::clone(&fx.session), fx.id, fx.txid());
    let own = BTreeSet::from([txid]);
    let stop = fx.session.rt.spawn(async move {
        let _guard = session.enter().await?;
        let manager = session.manager()?;
        (session.abandon_inner_funding(&manager, id, txid, &own, None, None)).await
    });
    std::thread::sleep(std::time::Duration::from_secs(1));
    assert!(!stop.is_finished());
    let session = Arc::clone(&fx.session);
    let close = (fx.session.rt).spawn(async move { session.close().await });
    let began = std::time::Instant::now();
    let said = fx.engine.block_on(stop).unwrap();
    assert!(
        matches!(said, Err(crate::EngineError::NetworkNotOpen(_))),
        "{said:?}"
    );
    assert!(began.elapsed() < std::time::Duration::from_secs(10));
    let listed = fx.session.hub.history.get(&id, &txid).unwrap();
    assert!(!listed.is_abandoned());
    drop((manager, held));
    fx.engine.block_on(close).unwrap();
}

/// The ChainLock names another block at the height of a stopped lock's own: it stays
/// stopped, and Repair lists it. `stored`: its record is stored as ChainLocked, and the
/// app is opened again.
fn in_a_block_the_chain_lock_does_not_name(stored: bool) -> Fx {
    use platform_wallet::changeset::PlatformWalletPersistence;
    let mut fx = Fx::new(Kind::Shield);
    fx.stop();
    rescan_back(&fx.engine, &fx.session, fx.id, &fx.paid);
    let other = block_with(vec![foreign()]).block_hash();
    let locks_the_other = |fx: &Fx| chain_lock(&fx.engine, &fx.session, fx.id, TIP + 1, other);
    if stored {
        fx.engine.block_on(fx.session.stop_spv()).unwrap();
        locks_the_other(&fx);
        fx.mine_lock();
        let persister = Arc::clone(&fx.session.live().unwrap().persister);
        eventually("it is stored ChainLocked", || {
            (persister.get_core_tx_record(fx.id.0, &fx.txid()).unwrap())
                .is_some_and(|r| r.context.is_chain_locked())
        });
        drop(persister);
        fx.restart();
        fx.headers(false);
        fx.peer.got.lock().unwrap().clear();
        fx.after_an_attempt(Fx::connect);
    } else {
        fx.mine_lock();
        fx.headers(false);
        fx.peer.got.lock().unwrap().clear();
        locks_the_other(&fx);
    }
    fx.attempted();
    assert!(!fx.may_be_read(), "stored {stored}");
    refresh(&fx.engine, &fx.session, fx.id);
    assert_ne!(
        status(&fx.session, fx.id, &fx.step),
        Some(DispatchState::Sent)
    );
    assert_eq!(fx.peer.got(), [], "stored {stored}");
    assert_eq!(fx.stuck(), [fx.step.as_str()], "Repair lists it");
    fx
}

#[test]
fn a_stopped_transfer_whose_block_the_chain_lock_does_not_name_stays_stopped() {
    in_a_block_the_chain_lock_does_not_name(false).pay_back_after_a_start();
}

#[test]
fn a_stopped_transfer_stored_as_final_in_another_chain_stays_stopped() {
    in_a_block_the_chain_lock_does_not_name(true).pay_back_after_a_start();
}

/// When another block takes the place of a stopped lock's own, in
/// [`waits_for_the_chain`].
#[derive(Debug, Clone, Copy, PartialEq)]
enum Replaced {
    BeforeTheAppLooks,
    Afterwards,
    /// While the app is closed, and the wallet hasn't followed yet.
    WhileItIsClosed,
}

/// Without a connection it waits, and so it does where another block takes the place of
/// its own.
fn waits_for_the_chain(replaced: Replaced) {
    let mut fx = Fx::new(Kind::Shield);
    fx.stop();
    rescan_back(&fx.engine, &fx.session, fx.id, &fx.paid);
    fx.engine.block_on(fx.session.stop_spv()).unwrap();
    fx.headers(true);
    fx.mine_lock();
    fx.restart();
    fx.peer.got.lock().unwrap().clear();
    if replaced != Replaced::BeforeTheAppLooks {
        assert!(!fx.may_be_read(), "offline");
    }
    match replaced {
        Replaced::BeforeTheAppLooks => {}
        Replaced::Afterwards => {
            fx.headers(true);
            fx.replace_its_block();
        }
        Replaced::WhileItIsClosed => fx.restart(),
    }
    fx.headers(false);
    fx.after_an_attempt(Fx::connect);
    fx.a_later_block();
    fx.attempted();
    assert!(!fx.may_be_read(), "in another chain");
    assert_eq!(fx.peer.got(), []);
}

#[test]
fn a_stopped_transfer_waits_for_the_chain() {
    waits_for_the_chain(Replaced::Afterwards);
}

#[test]
fn a_stopped_transfer_in_another_chain_stays_stopped() {
    waits_for_the_chain(Replaced::BeforeTheAppLooks);
}

#[test]
fn a_stopped_transfer_stays_stopped_where_the_chain_changed_while_the_app_was_closed() {
    waits_for_the_chain(Replaced::WhileItIsClosed);
}

/// A block alone says nothing yet: it can be replaced.
#[test]
fn a_stopped_transfer_in_a_block_without_a_chain_lock_stays_stopped() {
    let mut fx = Fx::new(Kind::Shield);
    fx.stop();
    rescan_back(&fx.engine, &fx.session, fx.id, &fx.paid);
    fx.headers(true);
    fx.mine_lock();
    fx.restart();
    fx.peer.got.lock().unwrap().clear();
    fx.headers(true);
    fx.after_an_attempt(Fx::connect);
    fx.attempted();
    assert!(!fx.may_be_read());
    assert_eq!(fx.peer.got(), []);
}

/// When Repair is asked to send a stopped lock's coins back, in
/// [`outlives_its_block`].
#[derive(Debug, Clone, Copy, PartialEq)]
enum Asked {
    BeforeItIsLocked,
    OnceItIsLocked,
    OnceItsBlockIsReplaced,
}

impl Fx {
    /// Another block takes the place of the lock's.
    fn replace_its_block(&self) {
        super::super::deliver(&self.engine, &self.session, self.id, |wm| {
            Box::pin(async move {
                wm.truncate_above(TIP).unwrap();
            })
        });
        self.headers(false);
        let txs = vec![foreign()];
        mined(&self.engine, &self.session, self.id, TIP + 1, txs);
        self.session.hub.settle_rereads();
    }

    fn assert_refuses_to_pay_back(&self, when: &str) {
        let asked = resolve(&self.engine, &self.session, self.id, &self.step);
        assert!(asked.is_err(), "{when}: sent back: {asked:?}");
    }
}

/// The network locks a stopped lock, and the block it then came in is replaced: it still
/// counts, once, also after a restart, and Repair pays nothing back once it is locked.
fn outlives_its_block(asked: Asked) {
    let mut fx = Fx::new(Kind::Shield);
    if asked == Asked::BeforeItIsLocked {
        paid_back_under_repair(&fx);
    } else {
        fx.stop();
        rescan_back(&fx.engine, &fx.session, fx.id, &fx.paid);
    }
    fx.attempted();
    assert!(!fx.may_be_read(), "before its lock");
    fx.instant_locked();
    if asked == Asked::OnceItIsLocked {
        fx.assert_refuses_to_pay_back("once it is locked");
    }
    // An attempt that looks only once the block is there waits for its ChainLock.
    fx.assert_reads_sent();
    fx.headers(true);
    fx.mine_lock();
    fx.replace_its_block();
    fx.assert_refuses_to_pay_back("once its block is replaced");
    fx.assert_reads_sent();

    fx.peer.got.lock().unwrap().clear();
    fx.restart();
    fx.headers(false);
    fx.after_an_attempt(Fx::connect);
    fx.attempted();
    fx.assert_reads_sent();
    fx.assert_refuses_to_pay_back("after the restart");
    let others = |got: Vec<Txid>| got.into_iter().filter(|t| *t != fx.txid()).count();
    assert_eq!(others(fx.peer.got()), 0, "something else was sent");

    // Out of a block, its change waits for the next one.
    let change = change(&fx.engine, &fx.session, fx.id, &fx.lock);
    let whole = COIN * u64::try_from(fx.paid.output.len()).unwrap();
    assert_eq!(balances(&fx.session, fx.id).total, whole - COIN);
    let txs = vec![fx.lock.clone()];
    let hash = block_with(txs.clone()).block_hash();
    let other = block_with(vec![foreign()]).block_hash();
    header_chain(&fx.session, &[(TIP + 1, other), (TIP + 2, hash)]);
    mined(&fx.engine, &fx.session, fx.id, TIP + 2, txs);
    chain_lock(&fx.engine, &fx.session, fx.id, TIP + 2, hash);
    fx.session.hub.settle_rereads();
    let total = balances(&fx.session, fx.id).total;
    assert_eq!(total, whole - COIN + change);
    assert_eq!(fx.stuck(), [""; 0]);
    fx.assert_refuses_to_pay_back("in its next block");
}

/// The lock is heard and its block comes before an attempt looks: its ChainLock finishes
/// it. Nothing else is sent, and other moves can begin meanwhile.
#[test]
fn a_locked_transfer_whose_block_comes_at_once_is_finished_at_its_chain_lock() {
    let fx = Fx::new(Kind::Shield);
    fx.stop();
    rescan_back(&fx.engine, &fx.session, fx.id, &fx.paid);
    fx.attempted();
    let go = fx.session.leases.stops.hold_passes();
    fx.instant_locked();
    fx.headers(true);
    fx.mine_lock();
    go.send(true).unwrap();
    eventually("an attempt goes through", || fx.peer.got() == [fx.txid()]);
    assert!(fx.takes_another(Kind::Shield));
    assert!(fx.takes_another(Kind::PlatformAddress));
    fx.chain_lock_it();
    fx.assert_reads_sent();
    fx.assert_counts_once("at its ChainLock");
}

#[test]
fn a_transfer_locked_beside_its_way_back_outlives_its_block() {
    outlives_its_block(Asked::BeforeItIsLocked);
}

#[test]
fn a_stopped_transfer_the_network_locked_is_not_paid_back() {
    outlives_its_block(Asked::OnceItIsLocked);
}

#[test]
fn a_stopped_transfer_out_of_its_block_is_not_paid_back() {
    outlives_its_block(Asked::OnceItsBlockIsReplaced);
}

/// One that no InstantSend lock has, and whose block is replaced, stays stopped: its
/// coins can be sent back, and it does not go out again, also after a restart. What the
/// payment back brings is pending then, and counts once the network locks it (`locked`)
/// or has it in a block.
fn is_paid_back(locked: bool) {
    let mut fx = Fx::new(Kind::Shield);
    fx.stop();
    rescan_back(&fx.engine, &fx.session, fx.id, &fx.paid);
    fx.headers(true);
    fx.mine_lock();
    fx.assert_refuses_to_pay_back("in a block");
    assert!(!fx.may_be_read(), "in a block");
    fx.replace_its_block();
    assert!(!fx.may_be_read(), "out of it");
    // It is stopped once more, and the wallet looks for its coins again.
    phase_one(&fx.engine, &fx.session, fx.id, &fx.step, fx.txid());
    let blocks = vec![vec![fx.paid.clone()], vec![foreign()]];
    rescanned(&fx.engine, &fx.session, fx.id, blocks);
    let whole = COIN * u64::try_from(fx.paid.output.len()).unwrap();
    let counts = |fx: &Fx, total: u64, withheld: u64, when: &str| {
        let b = balances(&fx.session, fx.id);
        assert_eq!((b.total, b.withheld), (total, withheld), "{when}");
    };
    eventually("its coins are back", || {
        balances(&fx.session, fx.id).total == whole
    });
    counts(&fx, whole, 0, "before it");
    let back = resolve(&fx.engine, &fx.session, fx.id, &fx.step).unwrap();
    assert!(back.input.iter().any(|i| i.previous_output == fx.coin));
    mempool(&fx.engine, &fx.session, fx.id, &back);
    wait_stored(&fx.session, fx.id, &[back.txid()]);
    let brings: u64 = back.output.iter().map(|o| o.value).sum();
    let kept = whole - COIN * u64::try_from(back.input.len()).unwrap();
    counts(&fx, kept + brings, 0, "sent");
    fx.attempted();
    assert!(!fx.may_be_read(), "sent back");
    assert!(!fx.peer.got().contains(&fx.txid()), "sent again");

    fx.restart();
    fx.headers(false);
    fx.after_an_attempt(Fx::connect);
    fx.attempted();
    counts(&fx, kept, brings, "after the restart");
    assert!(!fx.may_be_read(), "after the restart");
    assert!(
        !fx.peer.got().contains(&fx.txid()),
        "sent after the restart"
    );

    if locked {
        lock_heard(&fx.session, &back);
        instant_lock(&fx.engine, &fx.session, fx.id, &back);
    } else {
        let txs = vec![back.clone()];
        let hash = block_with(txs.clone()).block_hash();
        let other = block_with(vec![foreign()]).block_hash();
        header_chain(&fx.session, &[(TIP + 1, other), (TIP + 2, hash)]);
        mined(&fx.engine, &fx.session, fx.id, TIP + 2, txs);
    }
    fx.session.hub.settle_rereads();
    counts(&fx, kept + brings, 0, "once the network has it");
    assert!(!fx.may_be_read(), "once the network has it");
}

#[test]
fn a_stopped_transfer_whose_block_is_replaced_can_be_paid_back() {
    is_paid_back(false);
}

#[test]
fn a_stopped_transfer_paid_back_counts_once_the_payment_is_locked() {
    is_paid_back(true);
}

#[path = "unsent_lock_tests.rs"]
mod unsent;
