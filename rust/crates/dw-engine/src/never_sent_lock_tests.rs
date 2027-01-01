//! An asset lock that Repair stopped and the network takes all the same: it is
//! read as any other, and counts once.

use std::sync::Mutex;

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

/// A peer that takes whatever is sent to it, on every connection.
struct Peer {
    at: std::net::SocketAddr,
    got: Arc<Mutex<Vec<Txid>>>,
}

impl Peer {
    fn new() -> Self {
        let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        socket.set_nonblocking(true).unwrap();
        let at = socket.local_addr().unwrap();
        let got = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&got);
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async move {
                let socket = TcpListener::from_std(socket).unwrap();
                while let Ok((stream, _)) = socket.accept().await {
                    tokio::spawn(answer(stream, at, Arc::clone(&seen)));
                }
            });
        });
        Self { at, got }
    }

    fn got(&self) -> Vec<Txid> {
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

    /// Activity's rows of the lock: their state and amount.
    fn listed(&self) -> Vec<(TxStatusKind, i64)> {
        let txid = self.txid().to_string();
        (rows(&self.engine, &self.session, self.id).into_iter())
            .filter(|r| r.0 == txid)
            .map(|r| (r.1, r.3))
            .collect()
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

/// Gives the wallet the account of its first identity's top-ups, as its first one does.
fn add_top_up_account(engine: &Engine, session: &Arc<NetworkSession>, id: WalletId) {
    use key_wallet::AccountType;
    use key_wallet::managed_account::ManagedCoreKeysAccount;
    use platform_wallet::changeset::{
        AccountAddressPoolEntry, AccountRegistrationEntry, PlatformWalletChangeSet,
        PlatformWalletPersistence,
    };
    let account_type = AccountType::IdentityTopUp {
        registration_index: 0,
    };
    let phrase = std::str::from_utf8(super::super::PHRASE).unwrap();
    let mut keys = key_wallet::Wallet::from_mnemonic(
        key_wallet::Mnemonic::from_phrase(phrase).unwrap(),
        Network::Regtest,
        key_wallet::wallet::initialization::WalletAccountCreationOptions::Default,
    )
    .unwrap();
    keys.add_account(account_type, None).unwrap();
    let account_xpub = keys.accounts.identity_topup[&0].account_xpub;
    let (manager, live) = (session.manager().unwrap(), session.live().unwrap());
    engine.block_on(async move {
        let wm = manager.wallet_manager_arc();
        let mut wm = wm.write().await;
        let (wallet, info) = wm.get_wallet_mut_and_info_mut(&id.0).unwrap();
        wallet
            .add_account(account_type, Some(account_xpub))
            .unwrap();
        let account = &wallet.accounts.identity_topup[&0];
        let managed = ManagedCoreKeysAccount::from_account(account).unwrap();
        let account_address_pools = (managed.managed_account_type().address_pools().into_iter())
            .map(|pool| AccountAddressPoolEntry {
                account_type,
                pool_type: pool.pool_type(),
                addresses: pool.addresses().values().cloned().collect(),
            })
            .collect();
        info.core_wallet.accounts.identity_topup.insert(0, managed);
        let changes = PlatformWalletChangeSet {
            account_registrations: vec![AccountRegistrationEntry {
                account_type,
                account_xpub,
            }],
            account_address_pools,
            ..Default::default()
        };
        live.store.store(id.0, changes).unwrap();
        live.store.flush(id.0).unwrap();
    });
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
            Kind::TopUp => accounts.identity_topup.get(&0),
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
        fx.connect();
        std::thread::sleep(std::time::Duration::from_secs(4));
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
            persister.flush(fx.id.0).unwrap();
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
    fn finish(&self) -> Option<Result<(), platform_wallet::PlatformWalletError>> {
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

/// Finish has its proof, too, also while no peer is there.
#[test]
fn a_stopped_transfer_that_is_final_can_be_finished() {
    for kind in [Kind::Shield, Kind::PlatformAddress] {
        let fx = Fx::stopped_and_final(kind);
        assert!(!fx.takes_another(kind), "{kind:?}");
        let finished = fx.finish();
        assert!(matches!(finished, Some(Ok(()))), "{kind:?}: {finished:?}");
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
            fx.connect();
            fx.a_later_block();
        }
        std::thread::sleep(std::time::Duration::from_secs(4));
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
        use platform_wallet::changeset::PlatformWalletPersistence;
        let persister = Arc::clone(&self.session.live().unwrap().persister);
        persister.flush(self.id.0).unwrap();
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
        fx.session.leases.request_resume(Some(fx.id));
        std::thread::sleep(std::time::Duration::from_secs(3));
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
        std::thread::sleep(std::time::Duration::from_secs(2));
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
    fx.connect();
    fx.a_later_block();
    std::thread::sleep(std::time::Duration::from_secs(4));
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
    fx.connect();
    std::thread::sleep(std::time::Duration::from_secs(4));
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
    std::thread::sleep(std::time::Duration::from_secs(3));
    assert!(!fx.may_be_read(), "before its lock");
    fx.instant_locked();
    if asked == Asked::OnceItIsLocked {
        fx.assert_refuses_to_pay_back("once it is locked");
    }
    fx.headers(true);
    fx.mine_lock();
    fx.replace_its_block();
    fx.assert_refuses_to_pay_back("once its block is replaced");
    fx.assert_reads_sent();

    fx.peer.got.lock().unwrap().clear();
    fx.restart();
    fx.headers(false);
    fx.connect();
    std::thread::sleep(std::time::Duration::from_secs(4));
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
    counts(&fx, whole, 0, "before it");
    let back = resolve(&fx.engine, &fx.session, fx.id, &fx.step).unwrap();
    assert!(back.input.iter().any(|i| i.previous_output == fx.coin));
    mempool(&fx.engine, &fx.session, fx.id, &back);
    wait_stored(&fx.session, fx.id, &[back.txid()]);
    let brings: u64 = back.output.iter().map(|o| o.value).sum();
    let kept = whole - COIN * u64::try_from(back.input.len()).unwrap();
    counts(&fx, kept + brings, 0, "sent");
    std::thread::sleep(std::time::Duration::from_secs(3));
    assert!(!fx.may_be_read(), "sent back");
    assert!(!fx.peer.got().contains(&fx.txid()), "sent again");

    fx.restart();
    fx.headers(false);
    fx.connect();
    std::thread::sleep(std::time::Duration::from_secs(4));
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
