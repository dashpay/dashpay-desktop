//! What a two-step payment says of its second step from the hand-off on:
//! on its way, sent once the network has it, unknown when no answer came,
//! also after the app ended meanwhile; and what Resume, Cancel and Dismiss
//! do then.

use std::collections::{HashSet, VecDeque};
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use dashcore::Network;
use dashcore::network::address::Address as NetAddress;
use dashcore::network::constants::ServiceFlags;
use dashcore::network::message::{NetworkMessage, RawNetworkMessage, RawNetworkMessageCodec};
use dashcore::network::message_blockdata::Inventory;
use dashcore::network::message_network::VersionMessage;
use futures_util::{SinkExt, StreamExt};
use platform_wallet::PlatformWalletError;
use platform_wallet::key_wallet_manager::WalletInterface as _;
use tokio_util::codec::Framed;

use super::*;
use crate::kill9;
use crate::platform::abandoned_payment::{answered_key, step_key};
use crate::send::route::ROUTE_PREFIX;
use crate::send::route_more::{Answer, By};

const PASS: &[u8] = b"pass phrase";
const KEPT: &str = "send-route-more:";

type Told = Result<(), PlatformWalletError>;
type Handed<T> = std::pin::Pin<Box<dyn Future<Output = T> + Send>>;

#[expect(clippy::result_large_err, reason = "the broadcaster's own answer")]
fn unanswered() -> Told {
    Err(PlatformWalletError::TransactionBroadcastUnconfirmed(
        "no acceptance signal".into(),
    ))
}

#[expect(clippy::result_large_err, reason = "the broadcaster's own answer")]
fn refused_with(reason: &str) -> Told {
    Err(PlatformWalletError::TransactionBroadcast(reason.into()))
}

/// A network that holds a hand-off until the test answers it, and takes
/// every one it was given no answer for.
#[derive(Default)]
struct Net {
    answers: Mutex<VecDeque<tokio::sync::oneshot::Receiver<Told>>>,
    reached: Mutex<Option<std::sync::mpsc::Sender<()>>>,
    taken: Mutex<Vec<Txid>>,
}

impl crate::send::TestBroadcaster for Net {
    fn before_entry(&self) -> Handed<()> {
        Box::pin(async {})
    }

    fn broadcast(
        &self,
        tx: &Transaction,
        _first: bool,
    ) -> Handed<Result<Txid, PlatformWalletError>> {
        let txid = tx.txid();
        let answer = self.answers.lock().unwrap().pop_front();
        if answer.is_none() {
            self.taken.lock().unwrap().push(txid);
        }
        if let Some(reached) = self.reached.lock().unwrap().take() {
            let _ = reached.send(());
        }
        Box::pin(async move {
            match answer {
                Some(answer) => answer.await.unwrap().map(|()| txid),
                None => Ok(txid),
            }
        })
    }
}

/// The events of an engine, by name.
#[derive(Default)]
struct Heard(Mutex<Vec<crate::EngineEvent>>);

impl crate::EventSink for Heard {
    fn emit(&self, event: crate::EngineEvent) {
        self.0.lock().unwrap().push(event);
    }
}

impl Heard {
    /// Whether the host was told since the last call to read the history
    /// again, and with it the routes.
    fn reads_again(&self) -> bool {
        self.hears(|e| matches!(e, crate::EngineEvent::HistoryChanged { .. }))
    }

    /// Whether the host was told `what` since the last call.
    fn hears(&self, what: fn(&crate::EngineEvent) -> bool) -> bool {
        let limit = Instant::now() + Duration::from_secs(20);
        while Instant::now() < limit {
            let mut events = self.0.lock().unwrap();
            if events.iter().any(what) {
                events.clear();
                return true;
            }
            drop(events);
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }
}

/// A peer that takes transactions and says nothing of them.
pub(crate) struct Peer {
    pub(crate) at: std::net::SocketAddr,
    pub(crate) got: Arc<Mutex<Vec<Txid>>>,
    says: tokio::sync::broadcast::Sender<Txid>,
    open: Arc<AtomicBool>,
    _rt: tokio::runtime::Runtime,
}

impl Peer {
    fn new() -> Self {
        let peer = Self::shut();
        peer.opens();
        peer
    }

    /// It has its port and hangs up on everybody until it [`Self::opens`].
    pub(crate) fn shut() -> Self {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let listener = rt
            .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
            .unwrap();
        let at = listener.local_addr().unwrap();
        let got = Arc::new(Mutex::new(Vec::new()));
        let taken = Arc::clone(&got);
        let says = tokio::sync::broadcast::channel(8).0;
        let heard = says.clone();
        let open = Arc::new(AtomicBool::new(false));
        let is_open = Arc::clone(&open);
        rt.spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                if !is_open.load(Ordering::SeqCst) {
                    continue;
                }
                tokio::spawn(Self::serve(
                    stream,
                    at,
                    Arc::clone(&taken),
                    heard.subscribe(),
                ));
            }
        });
        Self {
            at,
            got,
            says,
            open,
            _rt: rt,
        }
    }

    pub(crate) fn opens(&self) {
        self.open.store(true, Ordering::SeqCst);
    }

    /// It has `txid` from somebody else.
    pub(crate) fn says(&self, txid: Txid) {
        let _ = self.says.send(txid);
    }

    async fn serve(
        stream: tokio::net::TcpStream,
        at: std::net::SocketAddr,
        got: Arc<Mutex<Vec<Txid>>>,
        mut says: tokio::sync::broadcast::Receiver<Txid>,
    ) {
        let mut head = [0; 4];
        while (stream.peek(&mut head).await).is_ok_and(|n| n > 0 && n < head.len()) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let magic = Network::Regtest.magic();
        // The encrypted transport is tried first.
        if u32::from_le_bytes(head) != magic {
            return;
        }
        let mut stream = Framed::new(stream, RawNetworkMessageCodec);
        let wrap = |payload| RawNetworkMessage { magic, payload };
        loop {
            let message = tokio::select! {
                message = stream.next() => message,
                Ok(txid) = says.recv() => {
                    let inv = vec![Inventory::Transaction(txid)];
                    let _ = stream.send(wrap(NetworkMessage::Inv(inv))).await;
                    continue;
                }
            };
            let Some(Ok(message)) = message else {
                return;
            };
            match message.payload {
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
                        "/test/".into(),
                        1,
                        true,
                        [0; 32],
                    );
                    let _ = stream.send(wrap(NetworkMessage::Version(version))).await;
                    let _ = stream.send(wrap(NetworkMessage::Verack)).await;
                }
                NetworkMessage::Ping(nonce) => {
                    let _ = stream.send(wrap(NetworkMessage::Pong(nonce))).await;
                }
                NetworkMessage::Tx(tx) => got.lock().unwrap().push(tx.txid()),
                _ => {}
            }
        }
    }
}

fn open_at(root: &Path, peers: Vec<String>, heard: Arc<Heard>) -> (Engine, Arc<NetworkSession>) {
    let engine = Engine::new(
        EngineConfig {
            data_root: root.join("data"),
            worker_threads: Some(4),
            vault: VaultConfig {
                kdf: KdfPolicy::Fixed(KdfParams::TEST),
                os_store: Arc::new(MemoryOsStore::new()),
                ..VaultConfig::default()
            },
        },
        heard,
    )
    .unwrap();
    let session = engine
        .block_on(engine.open_network(
            DashNetwork::Regtest,
            crate::SessionOptions {
                dapi_addresses: vec!["http://127.0.0.1:1".into()],
                quorum_url: Some("http://127.0.0.1:1".into()),
                spv_peers: peers,
                ..Default::default()
            },
        ))
        .unwrap();
    (engine, session)
}

fn new_wallet(engine: &Engine, session: &Arc<NetworkSession>) -> WalletId {
    engine
        .block_on(session.vault_op(|v| v.create(Some(PASS))))
        .unwrap();
    engine
        .block_on(session.adopt_signing_window_default())
        .unwrap();
    imported(engine, session)
}

fn imported(engine: &Engine, session: &Arc<NetworkSession>) -> WalletId {
    engine
        .block_on(session.import_wallet(
            Zeroizing::new(PHRASE.as_bytes().to_vec()),
            Zeroizing::new(Vec::new()),
            ImportOptions {
                birth_height: Some(0),
                core_compat: false,
                ..Default::default()
            },
        ))
        .unwrap()
}

/// A block's payment of `value` to `address`.
fn funding(address: &str, seed: u8, value: u64) -> Transaction {
    let address: dashcore::Address = (address.parse::<dashcore::Address<_>>().unwrap())
        .require_network(Network::Regtest)
        .unwrap();
    Transaction {
        version: 2,
        lock_time: 0,
        input: vec![dashcore::TxIn {
            previous_output: OutPoint::new(Txid::from_byte_array([seed; 32]), 3),
            ..Default::default()
        }],
        output: vec![TxOut {
            value,
            script_pubkey: address.script_pubkey(),
        }],
        special_transaction_payload: None,
    }
}

impl Fixture {
    fn listening(heard: &Arc<Heard>) -> Self {
        let dir = dw_testutil::private_tempdir();
        let peers = vec!["127.0.0.1:1".into()];
        let (engine, session) = open_at(dir.path(), peers, Arc::clone(heard));
        let wallet = new_wallet(&engine, &session);
        Fixture {
            _dir: dir,
            engine,
            session,
            wallet,
        }
    }

    /// Step 2 of a new route ends with `answer`, asked for by the approval
    /// of its Start; its coin came in a block.
    fn answered(&self, answer: Told) -> (RouteRecord, Txid) {
        self.answered_from(EXPECTED, answer)
    }

    /// [`Self::answered`] from a coin of `value`: what it holds past the payment and its
    /// fee comes back as change.
    fn answered_from(&self, value: u64, answer: Told) -> (RouteRecord, Txid) {
        let record = authorized_route(self, false);
        let net = Arc::new(Net::default());
        let (tell, told) = tokio::sync::oneshot::channel();
        net.answers.lock().unwrap().push_back(told);
        *self.session.route_auto.broadcaster.lock().unwrap() = Some(net);
        tip_at(self, 5, vec![funding(&record.own_address, 77, value)]);
        tell.send(answer).unwrap();
        self.auto();
        let txid = self.bound(&record.id).map(|t| t.parse().unwrap());
        (record, txid.unwrap_or_else(Txid::all_zeros))
    }

    /// Whether the next payment to [`FOREIGN`] asks about `txid`.
    fn is_asked_about(&self, txid: Txid) -> bool {
        let to = crate::send::l1_address(FOREIGN, dashcore::Network::Regtest).unwrap();
        let to = crate::platform::abandoned_payment::To {
            addresses: vec![to],
            ..Default::default()
        };
        let (session, wallet) = (Arc::clone(&self.session), self.wallet);
        let asked = (self.engine).block_on(async move {
            let none = Default::default();
            crate::platform::abandoned_payment::standing(&session, wallet, &to, &none).await
        });
        asked.unwrap().iter().any(|a| a.txid == txid.to_string())
    }

    fn state_of(&self, id: &str) -> RouteState {
        self.state(id, Step1Evidence::Unknown)
    }

    /// SPV runs with a peer, and what is handed over again goes to the list.
    fn connected(&self) -> Arc<Mutex<Vec<Txid>>> {
        self.engine
            .block_on(self.session.start_spv_unreachable())
            .unwrap();
        let limit = Instant::now() + Duration::from_secs(120);
        while self.session.spv_state().unwrap() != crate::SpvState::Running {
            assert!(Instant::now() < limit, "SPV runs");
            std::thread::sleep(Duration::from_millis(20));
        }
        dash_spv::EventHandler::on_network_event(
            &*self.session.hub,
            &dash_spv::network::NetworkEvent::PeerConnected("127.0.0.1:9".parse().unwrap()),
        );
        let wire = Arc::new(Mutex::new(Vec::new()));
        *self.session.hub.resend_wire.lock().unwrap() = Some(Arc::clone(&wire));
        wire
    }

    /// SPV runs, connected to the session's `peers`.
    fn with_peers(&self, peers: u32) {
        self.engine
            .block_on(self.session.start_spv_unreachable())
            .unwrap();
        let limit = Instant::now() + Duration::from_secs(120);
        while self.session.sync_snapshot().unwrap().connected_peers != peers {
            assert!(Instant::now() < limit, "the peer connected");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn resume(&self, id: &str) -> Result<RouteView, EngineError> {
        self.engine
            .block_on(self.session.route_resume(self.wallet, id))
    }

    fn cancel_route(&self, id: &str) -> Result<RouteView, EngineError> {
        self.cancel_asked(id, None)
    }

    /// Cancel, with the transaction the user was told has no answer.
    fn cancel_asked(&self, id: &str, unanswered: Option<Txid>) -> Result<RouteView, EngineError> {
        let evidence = Step1Evidence::Unknown;
        self.engine.block_on(
            self.session
                .route_cancel(self.wallet, id, evidence, unanswered),
        )
    }

    fn setting(&self, key: &str) -> Option<String> {
        let db = self.session.live().unwrap().appdb;
        db.setting(&self.wallet.to_string(), key).unwrap()
    }

    fn set(&self, key: &str, value: Option<&str>) {
        let db = self.session.live().unwrap().appdb;
        db.set_setting_durable(&self.wallet.to_string(), key, value)
            .unwrap();
    }

    /// `tx` is mined at `height`, in the chain whose headers the sync has: the
    /// app takes a block that spent the wallet's coin for the payment's once it
    /// is in that chain.
    fn mined_in_chain(&self, height: u32, tx: Transaction) {
        let block = crate::mempool_sync_tests::block_with(vec![tx.clone()]);
        self.active_header(height, block.block_hash());
        crate::mempool_sync_tests::mined(
            &self.engine,
            &self.session,
            self.wallet,
            height,
            vec![tx],
        );
    }

    /// The sync reached the tip, and the wallet read every block to `height`.
    fn read_to(&self, height: u32) {
        tip_at(self, height, vec![]);
        let mut headers = dash_spv::BlockHeadersProgress::default();
        headers.set_state(dash_spv::SyncState::Synced);
        headers.update_tip_height(height);
        headers.update_target_height(height);
        let mut progress = dash_spv::SyncProgress::default();
        progress.update_headers(headers);
        self.session.hub.tracker().set_running(true);
        self.session.hub.pin_progress(&progress);
        assert!(self.session.hub.tracker().caught_up());
    }

    fn eventually(&self, what: &str, id: &str, state: &RouteState) {
        let limit = Instant::now() + Duration::from_secs(60);
        while self.state_of(id) != *state {
            assert!(Instant::now() < limit, "{what}: {:?}", self.state_of(id));
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

fn unknown(txid: Txid) -> RouteState {
    RouteState::Unknown {
        txid: txid.to_string(),
        held: true,
    }
}

fn sent_as(txid: Txid) -> RouteState {
    RouteState::Sent {
        txid: txid.to_string(),
    }
}

/// From the hand-off to `answer`, with the user done with the payment and
/// asking for another one meanwhile: what both get.
fn from_the_hand_off_to(answer: Told) -> (Arc<Heard>, Fixture, RouteRecord, String, String) {
    let heard = Arc::new(Heard::default());
    let f = Fixture::listening(&heard);
    let record = authorized_route(&f, false);
    let net = Arc::new(Net::default());
    let (tell, told) = tokio::sync::oneshot::channel();
    net.answers.lock().unwrap().push_back(told);
    let (reached, at) = std::sync::mpsc::channel();
    *net.reached.lock().unwrap() = Some(reached);
    *f.session.route_auto.broadcaster.lock().unwrap() = Some(net);
    f.credit_at(&record.own_address, 42, EXPECTED, true);
    let next = plan(&f.own_address());
    let session = Arc::clone(&f.session);
    let pass = (f.session.rt).spawn(async move { session.route_auto_finish().await });
    at.recv_timeout(Duration::from_secs(60)).unwrap();
    assert!(
        matches!(f.state_of(&record.id), RouteState::Sending { .. }),
        "{:?}",
        f.state_of(&record.id)
    );
    let (session, wallet, id) = (Arc::clone(&f.session), f.wallet, record.id.clone());
    let done = (f.session.rt).spawn(async move {
        session
            .route_dismiss(wallet, &id, Step1Evidence::Unknown)
            .await
    });
    let session = Arc::clone(&f.session);
    let another = (f.session.rt)
        .spawn(async move { session.route_begin(wallet, next, &HashMap::new()).await });
    std::thread::sleep(Duration::from_millis(300));
    assert!(!done.is_finished() && !another.is_finished());
    heard.0.lock().unwrap().clear();
    tell.send(answer).unwrap();
    f.engine.block_on(pass).unwrap();
    let words = |r: Result<(), EngineError>| r.map_or_else(|e| format!("{e:?}"), |()| "ok".into());
    let done = words(f.engine.block_on(done).unwrap());
    let another = words((f.engine.block_on(another).unwrap()).map(|_| ()));
    (heard, f, record, done, another)
}

#[test]
fn a_payment_is_on_its_way_until_the_network_took_it() {
    let (heard, f, record, done, another) = from_the_hand_off_to(Ok(()));
    assert!(heard.reads_again());
    assert_eq!((done.as_str(), another.as_str()), ("ok", "ok"));
    let txid: Txid = f.bound(&record.id).unwrap().parse().unwrap();
    // Put away by the user; it stays recorded until a block has it.
    assert!(f.shown().iter().all(|v| v.record.id != record.id));
    let f = f.reopen();
    let kept = f.setting(&format!("{KEPT}{}", record.id)).unwrap();
    assert!(kept.contains(&txid.to_string()) && kept.contains("taken"));
    assert!(f.shown().iter().all(|v| v.record.id != record.id));
}

#[test]
fn a_payment_no_peer_took_is_not_sent_and_goes_with_the_next_peer() {
    let (heard, f, record, done, another) =
        from_the_hand_off_to(refused_with("no peers connected"));
    assert!(heard.reads_again());
    assert!(done.contains("ready") && another.contains("open"));
    assert_eq!(f.state_of(&record.id), RouteState::Ready);
    assert_eq!(f.setting(&format!("{KEPT}{}", record.id)), None);
    f.a_peer_comes();
    assert!(sent(&f.auto(), &record.id));
    assert!(f.auto().is_empty());
    assert_eq!(refusal(f.finish(&record.id)), "sent");
}

#[test]
fn a_payment_the_network_refused_is_not_sent_and_waits_for_finish() {
    let (heard, f, record, done, another) = from_the_hand_off_to(refused_with("rejected: no"));
    assert!(heard.reads_again());
    assert!(done.contains("ready") && another.contains("open"));
    let view = f.view(&record.id, Step1Evidence::Unknown);
    assert_eq!(view.state, RouteState::Ready);
    assert!(matches!(view.auto, RouteAuto::Refused(_)));
    assert!(f.auto().is_empty());
    f.finish(&record.id).unwrap();
    assert!(matches!(f.state_of(&record.id), RouteState::Sent { .. }));
}

#[test]
fn a_payment_without_an_answer_stays_in_sight_and_the_next_one_asks() {
    let (heard, f, record, done, another) = from_the_hand_off_to(unanswered());
    assert!(heard.reads_again());
    assert_eq!(done, "ok");
    let txid: Txid = f.bound(&record.id).unwrap().parse().unwrap();
    assert!(another.contains(&format!("EarlierOpen {{ txid: \"{txid}\" }}")));
    f.begin_past(&f.own_address(), &[txid]);
    assert_eq!(f.state_of(&record.id), unknown(txid));
    assert_eq!(refusal(f.finish(&record.id)), "unsure");
}

#[test]
fn an_answer_that_never_came_is_still_missing_after_a_restart() {
    let f = fixture(true);
    let (record, txid) = f.answered(unanswered());
    assert_eq!(f.state_of(&record.id), unknown(txid));
    let f = f.reopen();
    f.unlock(dw_vault::UnlockScope::Full);
    assert_eq!(f.state_of(&record.id), unknown(txid));
    assert!(f.auto().is_empty(), "nothing goes out by itself");
    assert_eq!(f.bound(&record.id), Some(txid.to_string()));
    // Its block says it all, also one read after another restart.
    let paid = f.sent_tx(&record.id);
    let f = f.reopen();
    f.mined_in_chain(6, paid.clone());
    f.eventually("its block says it all", &record.id, &sent_as(txid));
    let f = f.reopen();
    // The stored headers are there from the start.
    let block = crate::mempool_sync_tests::block_with(vec![paid]);
    f.active_header(6, block.block_hash());
    f.engine
        .block_on(f.session.reconcile_duplicate_coins(f.wallet));
    f.eventually("its block still does", &record.id, &sent_as(txid));
    f.dismiss(&record.id).unwrap();
    assert!(f.shown().is_empty());
}

#[test]
fn resume_hands_the_same_transaction_over_again() {
    let f = fixture(true);
    let (record, txid) = f.answered(unanswered());
    let f = f.reopen();
    // Offline it is refused, and still unknown.
    assert!(f.resume(&record.id).is_err());
    assert_eq!(f.state_of(&record.id), unknown(txid));
    let wire = f.connected();
    f.resume(&record.id).unwrap();
    f.eventually("the network took it", &record.id, &sent_as(txid));
    assert_eq!(*wire.lock().unwrap(), [txid]);
    assert_eq!(refusal(f.resume(&record.id)), "sent");
    assert_eq!(*wire.lock().unwrap(), [txid]);
    let f = f.reopen();
    assert_eq!(f.state_of(&record.id), sent_as(txid));
}

#[test]
fn a_payment_whose_coin_went_elsewhere_is_not_handed_over_again() {
    let f = fixture(true);
    let (record, txid) = f.answered(unanswered());
    let wire = f.connected();
    let coin = f.sent_tx(&record.id).input[0].previous_output;
    let mut other = funding(FOREIGN, 78, 1_000);
    other.input[0].previous_output = coin;
    tip_at(&f, 6, vec![other]);
    assert!(f.resume(&record.id).is_err());
    assert!(wire.lock().unwrap().is_empty());
    assert_ne!(f.state_of(&record.id), sent_as(txid));
}

#[test]
fn cancel_abandons_a_payment_without_an_answer_and_its_block_brings_it_back() {
    let f = fixture(true);
    let (record, txid) = f.answered(unanswered());
    let f = f.reopen();
    let paid = f.sent_tx(&record.id);
    // The sync is off: nothing is abandoned.
    assert!(f.cancel_asked(&record.id, Some(txid)).is_err());
    assert_eq!(f.state_of(&record.id), unknown(txid));
    let wire = f.connected();
    // Asked about something else, before it was handed over.
    assert_eq!(refusal(f.cancel_route(&record.id)), "unsure");
    let other = Txid::from_byte_array([8; 32]);
    assert_eq!(refusal(f.cancel_asked(&record.id, Some(other))), "unsure");
    assert_eq!(f.state_of(&record.id), unknown(txid));
    let view = f.cancel_asked(&record.id, Some(txid)).unwrap();
    assert_eq!(view.state, RouteState::Cancelled { moved: true });
    assert_eq!(refusal(f.resume(&record.id)), "cancelled");
    assert!(wire.lock().unwrap().is_empty());
    let f = f.reopen();
    assert_eq!(
        f.state_of(&record.id),
        RouteState::Cancelled { moved: true }
    );
    f.mined_in_chain(6, paid);
    f.eventually("its block brings it back", &record.id, &sent_as(txid));
}

/// The next payment, to the same address: from the Dash wallet, from chosen
/// coins, and as another route.
#[test]
fn the_next_payment_leaves_the_coins_of_one_without_an_answer() {
    let f = fixture(true);
    let (record, first) = f.answered(unanswered());
    let coins: Vec<OutPoint> = (f.sent_tx(&record.id).input.iter())
        .map(|input| input.previous_output)
        .collect();
    let own = f.own_address();
    tip_at(&f, 6, vec![funding(&own, 79, EXPECTED)]);
    // Each under a signing window of its own.
    let grant = |f: &Fixture| {
        f.relock_and_unlock();
        f.spend_grant(AMOUNT + FEE_ROOM)
    };
    let looks = |f: &Fixture, when: &str| {
        let listed = (f.engine)
            .block_on(
                f.session
                    .utxos(f.wallet, crate::coins::CoinFilter::default()),
            )
            .unwrap();
        assert!(
            listed
                .iter()
                .all(|c| !coins.contains(&c.outpoint) || !c.spendable),
            "{when}: offered by hand"
        );
        let picked = f.draft(vec![pay(FOREIGN, AMOUNT)]);
        let by_hand = picked.set_source(crate::send::CoinSource::Outpoints(coins.clone()));
        let by_hand =
            by_hand.and_then(|()| f.engine.block_on(picked.prepare(grant(f))).map(|_| ()));
        assert!(by_hand.is_err(), "{when}: taken by hand");
        let draft = f.draft(vec![pay(FOREIGN, AMOUNT)]);
        let next = f.engine.block_on(draft.prepare(grant(f))).unwrap();
        for input in &next.summary().inputs {
            assert!(!coins.contains(&input.outpoint), "{when}: taken");
        }
        f.engine.block_on(draft.abandon(next)).unwrap();
        // Another two-step payment: from what its own first step brings, and,
        // where that falls short, from any of the wallet's coins with it.
        for (seed, brings) in [(80, EXPECTED), (81, EXPECTED * 19 / 20)] {
            let (another, running) = f.begin_past(&f.own_address(), &[first]);
            f.note(&another.id, RouteStep1::Sent { reference: None });
            drop(running);
            let seed = seed + if when == "after a restart" { 2 } else { 0 };
            tip_at(
                f,
                u32::from(seed) - 73,
                vec![funding(&another.own_address, seed, brings)],
            );
            let draft = f
                .engine
                .block_on(f.session.route_draft(f.wallet, &another.id))
                .unwrap();
            let next = f.engine.block_on(draft.prepare(grant(f))).unwrap();
            for input in &next.summary().inputs {
                assert!(!coins.contains(&input.outpoint), "{when}: taken by {seed}");
            }
            f.engine.block_on(draft.abandon(next)).unwrap();
            f.cancel_route(&another.id).unwrap();
        }
    };
    looks(&f, "in the same session");
    let f = f.reopen();
    f.unlock(dw_vault::UnlockScope::Full);
    looks(&f, "after a restart");
}

#[test]
fn a_payment_an_earlier_version_sent_reads_unknown_only_some_blocks_later() {
    let peers = vec!["127.0.0.1:1".into()];
    let first = Fixture::listening(&Arc::default());
    let (record, txid) = first.answered(Ok(()));
    let kept = format!("{KEPT}{}", record.id);
    first.set(&kept, None);
    // Put away, as the user would one that read as sent.
    first.dismiss(&record.id).unwrap();
    first.set(&kept, None);
    let Fixture {
        _dir,
        engine,
        session,
        wallet,
    } = first;
    drop(session);
    engine.block_on(engine.shutdown()).unwrap();
    drop(engine);
    let heard = Arc::new(Heard::default());
    let (engine, session) = open_at(_dir.path(), peers, Arc::clone(&heard));
    let f = Fixture {
        _dir,
        engine,
        session,
        wallet,
    };
    let id = record.id.as_str();
    assert!(f.shown().is_empty(), "put away, and nothing to say of it");
    let look = f.setting(&kept).unwrap();
    assert!(look.contains("\"readTo\":5"), "{look}");
    f.read_to(10);
    assert!(f.shown().is_empty());
    assert_eq!(refusal(f.cancel_route(id)), "sent");
    assert_eq!(refusal(f.resume(id)), "sent");
    std::thread::sleep(Duration::from_millis(500));
    heard.0.lock().unwrap().clear();
    f.read_to(11);
    assert!(heard.reads_again(), "the host is told to look");
    assert_eq!(f.state_of(id), unknown(txid));
    // It stays so while the sync is behind again.
    f.session.hub.tracker().set_running(false);
    assert_eq!(f.state_of(id), unknown(txid));
}

/// Cancel was asked for while the payment waited to be sent; it was handed
/// over before Cancel had its turn, and no answer came.
#[test]
fn a_cancel_overtaken_by_the_hand_off_leaves_the_payment() {
    let f = fixture(true);
    let record = authorized_route(&f, false);
    let net = Arc::new(Net::default());
    let (tell, told) = tokio::sync::oneshot::channel();
    net.answers.lock().unwrap().push_back(told);
    let (reached, at) = std::sync::mpsc::channel();
    *net.reached.lock().unwrap() = Some(reached);
    *f.session.route_auto.broadcaster.lock().unwrap() = Some(net);
    f.credit_at(&record.own_address, 42, EXPECTED, true);
    let session = Arc::clone(&f.session);
    let pass = (f.session.rt).spawn(async move { session.route_auto_finish().await });
    at.recv_timeout(Duration::from_secs(60)).unwrap();
    let (waits, waiting) = std::sync::mpsc::channel();
    *f.session.route_auto.cancel_waits.lock().unwrap() = Some(waits);
    let (session, wallet, id) = (Arc::clone(&f.session), f.wallet, record.id.clone());
    let cancel = (f.session.rt).spawn(async move {
        session
            .route_cancel(wallet, &id, Step1Evidence::Unknown, None)
            .await
    });
    waiting.recv_timeout(Duration::from_secs(60)).unwrap();
    tell.send(unanswered()).unwrap();
    f.engine.block_on(pass).unwrap();
    assert_eq!(refusal(f.engine.block_on(cancel).unwrap()), "unsure");
    let txid: Txid = f.bound(&record.id).unwrap().parse().unwrap();
    assert_eq!(f.state_of(&record.id), unknown(txid));
    let coins: Vec<OutPoint> = (f.sent_tx(&record.id).input.iter())
        .map(|input| input.previous_output)
        .collect();
    let free = |f: &Fixture| {
        (f.engine)
            .block_on(
                f.session
                    .utxos(f.wallet, crate::coins::CoinFilter::default()),
            )
            .unwrap()
            .into_iter()
            .any(|c| c.spendable && coins.contains(&c.outpoint))
    };
    assert!(!free(&f), "its coin is given back");
    f.dismiss(&record.id).unwrap();
    assert_eq!(f.state_of(&record.id), unknown(txid));
    assert!(!free(&f), "its coin is given back by Dismiss");
}

#[test]
fn an_acceptance_that_comes_late_still_counts() {
    let heard = Arc::new(Heard::default());
    let f = Fixture::listening(&heard);
    let (record, txid) = f.answered(unanswered());
    assert_eq!(f.state_of(&record.id), unknown(txid));
    f.took(Txid::from_byte_array([8; 32]));
    assert_eq!(f.state_of(&record.id), unknown(txid));
    std::thread::sleep(Duration::from_millis(500));
    heard.0.lock().unwrap().clear();
    f.took(txid);
    f.eventually("the network has it", &record.id, &sent_as(txid));
    assert!(heard.reads_again());
    let f = f.reopen();
    assert_eq!(f.state_of(&record.id), sent_as(txid));
}

/// A session beside `peers`, whose two-step payment they took and said
/// nothing of.
fn unanswered_by(peers: &[&Peer], heard: &Arc<Heard>) -> (Fixture, RouteRecord, Txid) {
    let dir = dw_testutil::private_tempdir();
    let at = peers.iter().map(|peer| peer.at.to_string()).collect();
    let (engine, session) = open_at(dir.path(), at, Arc::clone(heard));
    let wallet = new_wallet(&engine, &session);
    let f = Fixture {
        _dir: dir,
        engine,
        session,
        wallet,
    };
    let record = authorized_route(&f, false);
    *f.session.route_auto.broadcaster.lock().unwrap() = None;
    tip_at(&f, 5, vec![funding(&record.own_address, 77, EXPECTED)]);
    f.with_peers(u32::try_from(peers.len()).unwrap());
    f.auto();
    let txid: Txid = f.bound(&record.id).unwrap().parse().unwrap();
    assert_eq!(f.state_of(&record.id), unknown(txid));
    (f, record, txid)
}

/// A session beside `peers` with a two-step payment that the next pass hands over,
/// started and noted as the app does; it waits `wait` s for its answer in all.
fn about_to_go(peers: &[&Peer], heard: &Arc<Heard>, wait: u64) -> (Fixture, RouteRecord) {
    let dir = dw_testutil::private_tempdir();
    let at = peers.iter().map(|peer| peer.at.to_string()).collect();
    let (engine, session) = open_at(dir.path(), at, Arc::clone(heard));
    let wallet = new_wallet(&engine, &session);
    let f = Fixture {
        _dir: dir,
        engine,
        session,
        wallet,
    };
    f.relock_and_unlock();
    let record = route_with_approval(&f, Credential::Passphrase(PASS));
    // As the app notes it while its first step is under way.
    f.syncs();
    let waits = crate::platform::Waiting::route(f.wallet, &record.id);
    f.engine
        .block_on(f.session.payment_waits(f.wallet, waits))
        .unwrap();
    *f.session.platform.spv_state_in_tests.lock().unwrap() = None;
    tip_at(&f, 5, vec![funding(&record.own_address, 77, EXPECTED)]);
    f.with_peers(u32::try_from(peers.len()).unwrap());
    *f.session.route_auto.answers.lock().unwrap() = Some(Duration::from_secs(wait));
    (f, record)
}

/// A session beside `peers`, whose two-step payment one of them has: the time it
/// had to be handed over is up, no answer came so far, and it waits `wait` s for
/// one in all.
fn handed_to(peers: &[&Peer], heard: &Arc<Heard>, wait: u64) -> (Fixture, RouteRecord, Txid) {
    let (f, record) = about_to_go(peers, heard, wait);
    let passed = f.auto();
    let txid: Txid = f.bound(&record.id).unwrap().parse().unwrap();
    let still = RouteState::Sending {
        txid: txid.to_string(),
    };
    let ended: Vec<_> = (passed.into_iter())
        .map(|(_, _, view)| view.unwrap().state)
        .collect();
    assert_eq!(ended, std::slice::from_ref(&still));
    assert_eq!(f.state_of(&record.id), still);
    (f, record, txid)
}

/// The answer may come after the pass that sent the payment ended: it is being
/// sent until then, for every read, pass, Resume and Cancel.
#[test]
fn a_payment_is_being_sent_until_its_answer_comes() {
    let (one, two) = (Peer::new(), Peer::new());
    let heard = Arc::new(Heard::default());
    let (f, record, txid) = handed_to(&[&one, &two], &heard, 600);
    assert!(f.auto().is_empty());
    assert_eq!(refusal(f.resume(&record.id)), "sent");
    assert_eq!(refusal(f.cancel_asked(&record.id, Some(txid))), "sent");
    assert!(!f.hold(), "it still waits");
    let has = |peer: &Peer| peer.got.lock().unwrap().contains(&txid);
    let other = if has(&one) { &two } else { &one };
    heard.0.lock().unwrap().clear();
    other.says(txid);
    until("the page reads it again", || heard.reads_again());
    f.eventually("the network has it", &record.id, &sent_as(txid));
    until("nothing waits for it any more", || f.hold());
    assert!(f.auto().is_empty());
    let got = [
        one.got.lock().unwrap().clone(),
        two.got.lock().unwrap().clone(),
    ];
    assert_eq!(got.concat(), [txid], "handed over once");
    let f = f.reopen();
    assert_eq!(f.state_of(&record.id), sent_as(txid));
}

/// No answer comes: nobody can tell, and the page hears of it. The same when the
/// peer that has it leaves.
#[test]
fn a_payment_whose_answer_never_comes_reads_unknown() {
    for leaves in [false, true] {
        let peer = Peer::new();
        let heard = Arc::new(Heard::default());
        let (f, record, txid) = handed_to(&[&peer], &heard, 18);
        heard.0.lock().unwrap().clear();
        if leaves {
            drop(peer);
        }
        until("the page reads it again", || heard.reads_again());
        f.eventually("no answer came", &record.id, &unknown(txid));
        until("nothing waits for it any more", || f.hold());
        assert!(f.auto().is_empty());
    }
}

/// The sync goes on while a payment waits for its answer, also once the wallet is
/// locked, and may stop when the wait is over: with an answer, without one, and
/// after Resume. What else is being sent keeps it on only where its host says so.
#[test]
fn the_sync_may_stop_once_no_payment_waits_for_its_answer() {
    let stops = |f: &Fixture| {
        until("the sync may stop", || f.hold());
        assert_eq!(f.session.spv_state().unwrap(), crate::SpvState::Stopped);
    };
    for answered in [true, false] {
        let peer = Peer::new();
        let wait = if answered { 600 } else { 60 };
        let (f, record, txid) = handed_to(&[&peer], &Arc::default(), wait);
        f.session.lock_vault_sync().unwrap();
        assert!(!f.hold(), "locked, and it still waits");
        if answered {
            f.took(txid);
        }
        stops(&f);
        let state = if answered { sent_as } else { unknown }(txid);
        f.eventually("how it ended", &record.id, &state);
    }

    let peer = Peer::new();
    let (f, record, txid) = unanswered_by(&[&peer], &Arc::default());
    f.resume(&record.id).unwrap();
    until("the peer has it again", || {
        peer.got.lock().unwrap().len() > 1
    });
    f.session.lock_vault_sync().unwrap();
    assert!(!f.hold(), "locked, and Resume waits");
    f.took(txid);
    stops(&f);
    f.eventually("the network has it", &record.id, &sent_as(txid));

    let f = fixture(false);
    f.syncs();
    let _other = f.session.hand_over.again();
    assert!(f.hold(), "no payment of Send's");
}

/// Nor does it once the wallet of that payment is removed, or its network is left.
#[test]
fn the_sync_may_stop_once_the_wallet_or_the_network_is_gone() {
    let peer = Peer::new();
    let (f, _, _) = handed_to(&[&peer], &Arc::default(), 600);
    f.relock_and_unlock();
    assert!(!f.hold(), "locked meanwhile, and it still waits");
    let wipe = (f.session.vault())
        .authorize(
            GrantPurpose::Wipe,
            Some(&f.wallet.0),
            Credential::Passphrase(PASS),
        )
        .unwrap();
    let removal = f.session.remove_wallet(f.wallet, wipe.id);
    f.engine.block_on(removal).unwrap();
    let begun = Instant::now();
    until("the sync may stop", || f.hold());
    assert!(begun.elapsed() < Duration::from_secs(30));

    let peer = Peer::new();
    let (f, _, _) = handed_to(&[&peer], &Arc::default(), 600);
    f.session.lock_vault_sync().unwrap();
    assert!(!f.hold(), "locked, and it still waits");
    let begun = Instant::now();
    let f = f.reopen();
    assert!(begun.elapsed() < Duration::from_secs(30));
    assert!(!f.session.payment_is_waiting());
    assert!(f.hold());
}

/// Nobody waits where the hand-off itself ended without an answer.
#[test]
fn a_hand_off_that_ends_without_an_answer_reads_unknown_at_once() {
    let f = fixture(true);
    *f.session.route_auto.answers.lock().unwrap() = Some(Duration::from_secs(600));
    let record = authorized_route(&f, false);
    let net = Arc::new(Net::default());
    let (tell, told) = tokio::sync::oneshot::channel();
    net.answers.lock().unwrap().push_back(told);
    *f.session.route_auto.broadcaster.lock().unwrap() = Some(net);
    tip_at(&f, 5, vec![funding(&record.own_address, 77, EXPECTED)]);
    tell.send(unanswered()).unwrap();
    let ended: Vec<_> = (f.auto().into_iter()).map(|(_, _, view)| view).collect();
    assert!(
        matches!(
            &ended[..],
            [Err(EngineError::Send(SendFailure::BroadcastUnknown { .. }))]
        ),
        "{ended:?}"
    );
    let txid: Txid = f.bound(&record.id).unwrap().parse().unwrap();
    assert_eq!(f.state_of(&record.id), unknown(txid));
}

/// The sync stops, the wallet locks or the app closes: none waits for the answer.
#[test]
fn what_ends_the_app_waits_for_no_answer() {
    let soon = |begun: Instant| assert!(begun.elapsed() < Duration::from_secs(30));
    let peer = Peer::new();
    let (f, record, txid) = handed_to(&[&peer], &Arc::default(), 60);
    let begun = Instant::now();
    f.session.lock_vault_sync().unwrap();
    soon(begun);
    let still = f.state_of(&record.id);
    assert!(matches!(still, RouteState::Sending { .. }), "{still:?}");
    f.engine.block_on(f.session.stop_spv()).unwrap();
    f.eventually("nobody waits any more", &record.id, &unknown(txid));
    soon(begun);

    let peer = Peer::new();
    let (f, record, txid) = handed_to(&[&peer], &Arc::default(), 60);
    let begun = Instant::now();
    let f = f.reopen();
    soon(begun);
    assert_eq!(f.state_of(&record.id), unknown(txid));
}

/// Cancel of another payment meanwhile waits for it, which keeps its answer.
#[test]
fn cancel_leaves_a_payment_that_waits_for_its_answer_that() {
    let (one, two) = (Peer::new(), Peer::new());
    let heard = Arc::new(Heard::default());
    let (f, first, unanswered) = unanswered_by(&[&one, &two], &heard);
    f.relock_and_unlock();
    *f.session.route_auto.answers.lock().unwrap() = Some(Duration::from_secs(600));
    let second = route_past(&f, Credential::Passphrase(PASS), &[unanswered]);
    tip_at(&f, 6, vec![funding(&second.own_address, 78, EXPECTED)]);
    until("the second is handed over", || {
        f.auto();
        f.bound(&second.id).is_some()
    });
    let txid: Txid = f.bound(&second.id).unwrap().parse().unwrap();
    let (session, wallet, id) = (Arc::clone(&f.session), f.wallet, first.id.clone());
    std::thread::sleep(Duration::from_secs(1));
    heard.0.lock().unwrap().clear();
    let cancel = (f.session.rt).spawn(async move {
        session
            .route_cancel(wallet, &id, Step1Evidence::Unknown, Some(unanswered))
            .await
    });
    std::thread::sleep(Duration::from_secs(1));
    assert!(!cancel.is_finished(), "Cancel waits");
    let waits = |id: &str| f.view(id, Step1Evidence::Unknown).cancel_waits;
    assert!(waits(&first.id) && !waits(&second.id));
    let changed = |e: &crate::EngineEvent| matches!(e, crate::EngineEvent::Platform { .. });
    assert!(heard.hears(changed), "the page reads that it waits");
    let has = |peer: &Peer| peer.got.lock().unwrap().contains(&txid);
    let other = if has(&one) { &two } else { &one };
    other.says(txid);
    let view = f.engine.block_on(cancel).unwrap().unwrap();
    assert_eq!(view.state, RouteState::Cancelled { moved: true });
    assert!(!view.cancel_waits && !waits(&first.id));
    f.eventually("the network has the second", &second.id, &sent_as(txid));
}

/// Of two Cancels of a payment one gives up: it still says that Cancel waits, until the
/// other is over, too.
#[test]
fn a_cancel_that_gives_up_leaves_another_waiting() {
    let (one, two) = (Peer::new(), Peer::new());
    let (f, record, unanswered) = unanswered_by(&[&one, &two], &Arc::default());
    let sending = f.session.payment_broadcasts();
    let cancel = |wait| {
        *f.session.hand_over.waits.lock().unwrap() = Some(Duration::from_secs(wait));
        let (session, wallet, id) = (Arc::clone(&f.session), f.wallet, record.id.clone());
        let cancel = (f.session.rt).spawn(async move {
            session
                .route_cancel(wallet, &id, Step1Evidence::Unknown, Some(unanswered))
                .await
        });
        std::thread::sleep(Duration::from_secs(1));
        cancel
    };
    let waits = || f.view(&record.id, Step1Evidence::Unknown).cancel_waits;
    let first = cancel(4);
    let second = cancel(600);
    assert!(!first.is_finished() && waits());
    assert!(f.engine.block_on(first).unwrap().is_err(), "it gives up");
    assert!(!second.is_finished() && waits(), "the other waits");
    drop(sending);
    let view = f.engine.block_on(second).unwrap().unwrap();
    assert_eq!(view.state, RouteState::Cancelled { moved: true });
    assert!(!view.cancel_waits && !waits());
}

/// A new payment to the same recipient goes out meanwhile, once the user was warned
/// of this one.
#[test]
fn another_payment_goes_out_while_one_waits_for_its_answer() {
    let (one, two) = (Peer::new(), Peer::new());
    let (f, record, txid) = handed_to(&[&one, &two], &Arc::default(), 600);
    let own = f.own_address();
    tip_at(&f, 6, vec![funding(&own, 79, EXPECTED)]);
    f.relock_and_unlock();
    let draft = f.draft(vec![pay(FOREIGN, AMOUNT)]);
    draft.set_payee(None, Vec::new()).unwrap();
    let grant = f.spend_grant(AMOUNT + FEE_ROOM);
    match f.engine.block_on(draft.prepare(grant.clone())) {
        Err(EngineError::Contact(e)) => assert_eq!(e.code(), "shielded.earlier_open"),
        other => panic!("not asked: {other:?}"),
    }
    draft.set_payee(None, vec![txid.to_string()]).unwrap();
    let prepared = f.engine.block_on(draft.prepare(grant)).unwrap();
    let another: Txid = prepared.summary().txid.parse().unwrap();
    let begun = Instant::now();
    let _sending = (f.session.rt).spawn(async move { draft.broadcast(prepared).await });
    let has = |peer: &Peer| peer.got.lock().unwrap().contains(&another);
    until("a peer has the other one", || has(&one) || has(&two));
    assert!(begun.elapsed() < Duration::from_secs(30));
    let state = f.state_of(&record.id);
    assert!(matches!(state, RouteState::Sending { .. }), "{state:?}");
    assert_ne!(another, txid);
}

/// A block or a lock that has it says that it is sent at once, and the library's
/// word of it ends the wait.
#[test]
fn a_payment_in_a_block_or_locked_is_sent_while_it_waits_for_its_answer() {
    for how in ["block", "lock"] {
        let peer = Peer::new();
        let (f, record, txid) = handed_to(&[&peer], &Arc::default(), 600);
        let paid = f.sent_tx(&record.id);
        if how == "block" {
            f.mined_in_chain(6, paid);
        } else {
            crate::mempool_sync_tests::instant_lock(&f.engine, &f.session, f.wallet, &paid);
        }
        assert_eq!(f.state_of(&record.id), sent_as(txid), "{how}");
        assert!(f.session.hand_over.runs_again(), "{how}");
        let begun = Instant::now();
        f.took(txid);
        until("nobody waits any more", || {
            !f.session.hand_over.runs_again()
        });
        assert!(begun.elapsed() < Duration::from_secs(30), "{how}");
        assert_eq!(f.state_of(&record.id), sent_as(txid), "{how}");
    }
}

impl Fixture {
    fn kept(&self, id: &str) -> String {
        self.setting(&format!("{KEPT}{id}")).unwrap_or_default()
    }

    /// A payment whose answer is awaited is seen in a block meanwhile, and the
    /// wait ends: with what the network says, or without an answer.
    fn seen_in_a_block_while_it_waits(peer: &Peer, accepted: bool) -> (Self, RouteRecord, Txid) {
        let wait = if accepted { 600 } else { 60 };
        let (f, record, txid) = handed_to(&[peer], &Arc::default(), wait);
        f.mined_in_chain(6, f.sent_tx(&record.id));
        f.noted_in_a_block(&record.id, txid);
        assert!(f.session.payment_is_waiting(), "it still waits");
        if accepted {
            f.took(txid);
        }
        until("the wait is over", || !f.session.payment_is_waiting());
        (f, record, txid)
    }

    /// The wallet goes back to before the block.
    fn goes_back(&self) {
        crate::mempool_sync_tests::deliver(&self.engine, &self.session, self.wallet, |wm| {
            Box::pin(async move {
                wm.truncate_above(5).unwrap();
            })
        });
    }

    fn replaces_the_block(&self) {
        self.goes_back();
        self.mined_in_chain(6, funding(FOREIGN, 90, 1_000));
    }
}

/// A payment that was seen in a block while its answer was awaited, which did not
/// come, stays sent: also at a start at which the wallet has yet to read that block
/// again and the chain is not there.
#[test]
fn a_payment_seen_in_a_block_while_it_waits_stays_sent() {
    let peer = Peer::new();
    let (f, record, txid) = Fixture::seen_in_a_block_while_it_waits(&peer, false);
    f.goes_back();
    let f = f.reopen();
    assert_eq!(
        f.entry_of(txid),
        Some((None, false)),
        "in no block it knows"
    );
    assert_eq!(f.state_of(&record.id), sent_as(txid));
}

/// An answer that did come leaves its block recorded.
#[test]
fn an_answer_leaves_the_block_of_a_payment_recorded() {
    let peer = Peer::new();
    let (f, record, _) = Fixture::seen_in_a_block_while_it_waits(&peer, true);
    assert!(f.kept(&record.id).contains("\"mined\""));
}

/// It goes by its block from then on: one that is replaced says nothing any more.
#[test]
fn a_payment_seen_in_a_block_while_it_waits_goes_by_that_block() {
    let peer = Peer::new();
    let (f, record, txid) = Fixture::seen_in_a_block_while_it_waits(&peer, true);
    f.replaces_the_block();
    f.eventually("another block is there", &record.id, &unknown(txid));
}

/// Resume of a payment that a block has by the time it begins takes nothing back.
#[test]
fn resume_leaves_what_a_block_says() {
    let peer = Peer::new();
    let (f, record, txid) = unanswered_by(&[&peer], &Arc::default());
    let (reached, looked) = std::sync::mpsc::channel();
    let (go, release) = tokio::sync::oneshot::channel();
    *f.session.route_auto.resume_looked.lock().unwrap() = Some((reached, release));
    let (session, wallet, id) = (Arc::clone(&f.session), f.wallet, record.id.clone());
    let resumed = (f.session.rt).spawn(async move { session.route_resume(wallet, &id).await });
    looked.recv_timeout(Duration::from_secs(60)).unwrap();
    // As a read stores it that saw the block.
    let mined = Answer::Mined {
        height: 6,
        block: dashcore::BlockHash::from_byte_array([6; 32]),
    };
    let read = txid.to_string();
    let noted = (f.session).route_note_answer(f.wallet, &record.id, &read, mined, By::Chain);
    f.engine.block_on(noted).unwrap();
    go.send(()).unwrap();
    let _ = f.engine.block_on(resumed).unwrap();
    assert!(f.kept(&record.id).contains("\"mined\""));
    assert_eq!(f.state_of(&record.id), sent_as(txid));
}

/// Only the chain says anything else of a payment that was seen in a block: that
/// another block has it, or that its block is gone.
#[test]
fn only_the_chain_replaces_what_a_block_says() {
    let f = fixture(true);
    let (record, txid) = f.answered(unanswered());
    let f = f.reopen();
    f.mined_in_chain(6, f.sent_tx(&record.id));
    f.noted_in_a_block(&record.id, txid);
    let mined = f.kept(&record.id);
    let note = |answer, by| {
        let id = txid.to_string();
        let noted = (f.session).route_note_answer(f.wallet, &record.id, &id, answer, by);
        f.engine.block_on(noted).unwrap();
        f.kept(&record.id)
    };
    let another = Answer::Mined {
        height: 7,
        block: dashcore::BlockHash::from_byte_array([7; 32]),
    };
    for answer in [Answer::Asked, Answer::Unknown, Answer::Taken] {
        assert_eq!(note(answer, By::HandOff), mined, "{answer:?}");
    }
    for (answer, says) in [(another, "\"height\":7"), (Answer::Unknown, "\"unknown\"")] {
        let kept = note(answer, By::Chain);
        assert!(kept.contains(says), "{kept}");
    }
}

/// Once it is final, a payment that was seen in a block is sent for good.
#[test]
fn a_final_payment_needs_no_block_any_more() {
    let f = fixture(true);
    let (record, txid) = f.answered(unanswered());
    let f = f.reopen();
    let paid = f.sent_tx(&record.id);
    f.mined_in_chain(6, paid.clone());
    f.noted_in_a_block(&record.id, txid);
    crate::mempool_sync_tests::instant_lock(&f.engine, &f.session, f.wallet, &paid);
    assert_eq!(f.state_of(&record.id), sent_as(txid));
    assert!(f.kept(&record.id).contains("\"taken\""));
}

/// Resume after the wait hands over the very same transaction, and a late word of
/// it is its answer: the recipient is paid once.
#[test]
fn resume_after_the_wait_hands_the_same_payment_over() {
    let (one, two) = (Peer::new(), Peer::new());
    let (f, record, txid) = handed_to(&[&one, &two], &Arc::default(), 18);
    f.eventually("no answer came", &record.id, &unknown(txid));
    let signed = f.sent_tx(&record.id);
    f.resume(&record.id).unwrap();
    let got = || {
        let one = one.got.lock().unwrap().clone();
        [one, two.got.lock().unwrap().clone()].concat()
    };
    until("a peer has it again", || got().len() > 1);
    f.took(txid);
    f.eventually("the network has it", &record.id, &sent_as(txid));
    assert!(f.auto().is_empty());
    assert_eq!(refusal(f.resume(&record.id)), "sent");
    assert!(got().iter().all(|t| *t == txid), "{:?}", got());
    assert_eq!(f.sent_tx(&record.id), signed);
    let paying = (f.session.hub.history).read_wallet(&f.wallet, |h| {
        (h.txs.values())
            .filter(|e| paid_to(&e.tx, FOREIGN) > 0)
            .count()
    });
    assert_eq!(paying, 1, "nothing else was signed for them");
}

/// Its wallet is removed: nobody waits for it, nothing of it is kept, and the
/// same wallet added again knows of none.
#[test]
fn a_removed_wallets_payment_is_waited_for_no_more() {
    let (one, two) = (Peer::new(), Peer::new());
    let (f, record, txid) = handed_to(&[&one, &two], &Arc::default(), 600);
    let wipe = (f.session.vault())
        .authorize(
            GrantPurpose::Wipe,
            Some(&f.wallet.0),
            Credential::Passphrase(PASS),
        )
        .unwrap();
    assert!(f.session.hand_over.runs_again());
    let removal = f.session.remove_wallet(f.wallet, wipe.id);
    f.engine.block_on(removal).unwrap();
    let begun = Instant::now();
    until("nobody waits any more", || {
        !f.session.hand_over.runs_again()
    });
    assert!(begun.elapsed() < Duration::from_secs(30));
    let kept = || {
        let scope = f.wallet.to_string();
        let rows = f
            .session
            .appdb_op(move |db| db.settings_with_prefix(&scope, ""));
        f.engine.block_on(rows).unwrap()
    };
    let of_it = |rows: Vec<(String, String)>| {
        let id = &record.id;
        let about = |t: &str| t.contains(id.as_str()) || t.contains(&txid.to_string());
        (rows.into_iter())
            .filter(|(key, value)| about(key) || about(value))
            .collect::<Vec<_>>()
    };
    f.took(txid);
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(of_it(kept()), [], "nothing of it is stored");
    assert_eq!(imported(&f.engine, &f.session), f.wallet);
    f.relock_and_unlock();
    assert!(f.route_records().is_empty() && f.shown().is_empty());
    assert!(f.auto().is_empty());
    assert_eq!(of_it(kept()), []);
}

/// The library's word comes as the hand-over ends, before the wait for it begins:
/// it is sent, and nobody waits any more.
#[test]
fn an_acceptance_before_the_wait_begins_ends_it_at_once() {
    let peer = Peer::new();
    let (f, record) = about_to_go(&[&peer], &Arc::default(), 600);
    let session = Arc::clone(&f.session);
    let pass = (f.session.rt).spawn(async move { session.route_auto_finish().await.len() });
    until("the peer has it", || !peer.got.lock().unwrap().is_empty());
    let txid = peer.got.lock().unwrap()[0];
    f.took(txid);
    let handed = RouteState::Sending {
        txid: txid.to_string(),
    };
    assert_eq!(f.state_of(&record.id), handed, "the hand-over goes on");
    assert_eq!(f.engine.block_on(pass).unwrap(), 1);
    let begun = Instant::now();
    f.eventually("the network has it", &record.id, &sent_as(txid));
    until("nobody waits for it", || !f.session.hand_over.runs_again());
    assert!(begun.elapsed() < Duration::from_secs(30));
    let f = f.reopen();
    assert_eq!(f.state_of(&record.id), sent_as(txid));
}

/// A wallet removed while its payment is still being handed over: no wait begins
/// for it afterwards.
#[test]
fn a_wallet_removed_during_the_hand_over_begins_no_wait() {
    let peer = Peer::new();
    let (f, record) = about_to_go(&[&peer], &Arc::default(), 600);
    let session = Arc::clone(&f.session);
    let pass = (f.session.rt).spawn(async move { session.route_auto_finish().await.len() });
    until("the peer has it", || !peer.got.lock().unwrap().is_empty());
    // What the removal does to the payments that are being sent.
    f.session.route_auto.forget_wallet(f.wallet);
    assert_eq!(f.engine.block_on(pass).unwrap(), 1);
    let begun = Instant::now();
    until("nobody waits for it", || !f.session.hand_over.runs_again());
    assert!(begun.elapsed() < Duration::from_secs(30));
    let txid: Txid = f.bound(&record.id).unwrap().parse().unwrap();
    f.eventually("no answer came", &record.id, &unknown(txid));
}

/// A removal that fails leaves the wallet for the next start: what Resume waited
/// for is unknown there, as nobody said that the network has it.
#[test]
fn a_removal_that_fails_says_nothing_of_a_payment_that_is_resumed() {
    let (one, two) = (Peer::new(), Peer::new());
    let (f, record, txid) = handed_to(&[&one, &two], &Arc::default(), 18);
    f.eventually("no answer came", &record.id, &unknown(txid));
    f.resume(&record.id).unwrap();
    let got = || one.got.lock().unwrap().len() + two.got.lock().unwrap().len();
    until("a peer has it again", || got() > 1);
    until("Resume waits for the answer", || {
        f.session.route_auto.resume_waits(&txid)
    });
    assert!(f.kept(&record.id).contains("\"asked\""));
    let wipe = (f.session.vault())
        .authorize(
            GrantPurpose::Wipe,
            Some(&f.wallet.0),
            Credential::Passphrase(PASS),
        )
        .unwrap();
    (crate::wallets::FAIL_DELETE_IN.lock().unwrap()).push(f.session.data_dir().to_path_buf());
    let removal = f.session.remove_wallet(f.wallet, wipe.id);
    f.engine.block_on(removal).unwrap_err();
    until("Resume notes what came of its wait", || {
        f.kept(&record.id).contains("\"unknown\"")
    });
    let f = f.reopen();
    assert_eq!(f.state_of(&record.id), unknown(txid));
}

/// Cancel says that it waits while another payment holds the route lock for its
/// answer, and no longer once it is over.
#[test]
fn cancel_says_that_it_waits_for_another_payment() {
    let peer = Peer::new();
    let (f, record, txid) = unanswered_by(&[&peer], &Arc::default());
    let routes = f.engine.block_on(crate::send::route::hold_routes());
    let (session, wallet, id) = (Arc::clone(&f.session), f.wallet, record.id.clone());
    let cancel = (f.session.rt).spawn(async move {
        session
            .route_cancel(wallet, &id, Step1Evidence::Unknown, Some(txid))
            .await
    });
    let says = || f.view(&record.id, Step1Evidence::Unknown).cancel_waits;
    until("it says so", says);
    assert!(!cancel.is_finished());
    drop(routes);
    let view = f.engine.block_on(cancel).unwrap().unwrap();
    assert_eq!(view.state, RouteState::Cancelled { moved: true });
    assert!(!view.cancel_waits && !says());
}

/// A lock leaves a Cancel that waits alone: it goes on when its turn comes.
#[test]
fn a_cancel_that_waits_goes_on_while_the_wallet_is_locked() {
    let peer = Peer::new();
    let (f, record, txid) = unanswered_by(&[&peer], &Arc::default());
    f.relock_and_unlock();
    let routes = f.engine.block_on(crate::send::route::hold_routes());
    let (session, wallet, id) = (Arc::clone(&f.session), f.wallet, record.id.clone());
    let cancel = (f.session.rt).spawn(async move {
        session
            .route_cancel(wallet, &id, Step1Evidence::Unknown, Some(txid))
            .await
    });
    let says = || f.view(&record.id, Step1Evidence::Unknown).cancel_waits;
    until("it waits", says);
    f.session.lock_vault_sync().unwrap();
    assert!(says() && !cancel.is_finished());
    drop(routes);
    let view = f.engine.block_on(cancel).unwrap().unwrap();
    assert_eq!(view.state, RouteState::Cancelled { moved: true });
    let f = f.reopen();
    assert_eq!(
        f.state_of(&record.id),
        RouteState::Cancelled { moved: true }
    );
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let limit = Instant::now() + Duration::from_secs(180);
    while !done() {
        assert!(Instant::now() < limit, "{what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

impl Fixture {
    fn run(&self) -> u64 {
        self.session.manager().unwrap().spv().run_session()
    }

    /// Its block said that the payment is sent, as the page reads it once the
    /// block is there.
    fn noted_in_a_block(&self, id: &str, txid: Txid) {
        until("its block is noted", || {
            let sent = self.state_of(id) == sent_as(txid);
            let kept = self.setting(&format!("{KEPT}{id}"));
            sent && kept.is_some_and(|kept| kept.contains("mined"))
        });
    }

    fn took(&self, txid: Txid) {
        let took = dash_spv::SyncEvent::TransactionBroadcastResult {
            txid,
            result: dash_spv::BroadcastResult::Accepted { relayed_by: 1 },
        };
        dash_spv::EventHandler::on_sync_event(&*self.session.hub, &took);
    }
}

/// A peer takes the payment and says nothing, in one run of the app: Resume
/// sends it again, which the client that has it already would not.
#[test]
fn resume_in_the_same_run_sends_the_payment_again() {
    let peer = Peer::new();
    let (f, record, txid) = unanswered_by(&[&peer], &Arc::default());
    let run = f.run();
    assert_eq!(*peer.got.lock().unwrap(), [txid]);
    let view = f.resume(&record.id).unwrap();
    assert!(
        matches!(view.state, RouteState::Sending { .. }),
        "{:?}",
        view.state
    );
    assert_eq!(refusal(f.resume(&record.id)), "sent");
    assert_eq!(refusal(f.cancel_asked(&record.id, Some(txid))), "sent");
    until("the peer has it again", || {
        peer.got.lock().unwrap().len() > 1
    });
    assert_eq!(*peer.got.lock().unwrap(), [txid, txid]);
    assert_eq!(f.run(), run + 1, "one restart");
    // The sync stops before an answer: still nobody can tell.
    f.engine.block_on(f.session.stop_spv()).unwrap();
    f.eventually("no answer came", &record.id, &unknown(txid));
}

/// Put away while Resume sends it, a payment comes back into sight when that
/// ends without an answer.
#[test]
fn a_payment_put_away_while_it_is_sent_comes_back_without_an_answer() {
    let peer = Peer::new();
    let (f, record, txid) = unanswered_by(&[&peer], &Arc::default());
    f.resume(&record.id).unwrap();
    until("the peer has it again", || {
        peer.got.lock().unwrap().len() > 1
    });
    let state = f.state_of(&record.id);
    assert!(matches!(state, RouteState::Sending { .. }), "{state:?}");
    f.dismiss(&record.id).unwrap();
    assert!(f.shown().is_empty(), "put away");
    f.engine.block_on(f.session.stop_spv()).unwrap();
    until("no answer came", || {
        let shown: Vec<_> = f.shown().into_iter().map(|v| v.state).collect();
        shown == [unknown(txid)]
    });
}

/// Two payments without an answer, both resumed at once: the client runs anew
/// once, and each gets its own answer.
#[test]
fn two_resumes_share_one_restart_and_keep_their_answers() {
    let peer = Peer::new();
    let (f, first, one) = unanswered_by(&[&peer], &Arc::default());
    f.relock_and_unlock();
    let second = route_past(&f, Credential::Passphrase(PASS), &[one]);
    tip_at(&f, 6, vec![funding(&second.own_address, 78, EXPECTED)]);
    until("the second is handed over", || {
        f.auto();
        f.bound(&second.id).is_some()
    });
    let two: Txid = f.bound(&second.id).unwrap().parse().unwrap();
    f.eventually("no answer came", &second.id, &unknown(two));
    let run = f.run();
    f.resume(&first.id).unwrap();
    f.resume(&second.id).unwrap();
    let times = |txid| {
        let got = peer.got.lock().unwrap();
        got.iter().filter(|got| **got == txid).count()
    };
    until("the peer has the first again", || times(one) == 2);
    assert_eq!(times(two), 1, "the second waits");
    f.took(one);
    f.eventually("the network has the first", &first.id, &sent_as(one));
    until("the peer has the second again", || times(two) == 2);
    f.took(two);
    f.eventually("the network has the second", &second.id, &sent_as(two));
    // Each recipient is paid once: one transaction of each, whatever was handed
    // over again.
    assert_ne!(one, two);
    let handed: HashSet<Txid> = peer.got.lock().unwrap().iter().copied().collect();
    assert_eq!(handed, HashSet::from([one, two]));
    for route in [&first, &second] {
        assert_eq!(paid_to(&f.sent_tx(&route.id), FOREIGN), AMOUNT);
    }
    assert_eq!(f.run(), run + 1, "one restart");
    assert_eq!(times(one), 2);
}

/// Resume waits for an ordinary payment that is being sent, which gets its
/// answer: another peer tells of it.
#[test]
fn resume_leaves_a_payment_that_is_being_sent_its_answer() {
    let (one, two) = (Peer::new(), Peer::new());
    let (f, record, txid) = unanswered_by(&[&one, &two], &Arc::default());
    let own = f.own_address();
    tip_at(&f, 6, vec![funding(&own, 79, EXPECTED)]);
    f.relock_and_unlock();
    let draft = f.draft(vec![pay(FOREIGN, AMOUNT)]);
    let prepared = f
        .engine
        .block_on(draft.prepare(f.spend_grant(AMOUNT + FEE_ROOM)))
        .unwrap();
    let ordinary: Txid = prepared.summary().txid.parse().unwrap();
    let run = f.run();
    let sending =
        (f.session.rt).spawn(async move { draft.broadcast(prepared).await.map(|o| o.txid) });
    let has = |peer: &Peer, txid| peer.got.lock().unwrap().contains(&txid);
    until("a peer has the ordinary one", || {
        has(&one, ordinary) || has(&two, ordinary)
    });
    f.resume(&record.id).unwrap();
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(f.run(), run, "the restart waits");
    let other = if has(&one, ordinary) { &two } else { &one };
    other.says.send(ordinary).unwrap();
    let sent = f.engine.block_on(sending).unwrap().unwrap();
    assert_eq!(sent, ordinary.to_string());
    until("the client ran anew", || f.run() == run + 1);
    let times = || {
        let count = |peer: &Peer| {
            let got = peer.got.lock().unwrap();
            got.iter().filter(|got| **got == txid).count()
        };
        count(&one) + count(&two)
    };
    until("the peers have the two-step one again", || times() > 1);
}

/// A move into or out of Shielded runs: its proof comes through the client
/// Resume has run anew, so Resume waits for it.
#[test]
fn resume_waits_for_a_move_that_is_on_its_way() {
    let peer = Peer::new();
    let (f, record, _) = unanswered_by(&[&peer], &Arc::default());
    let run = f.run();
    let session = Arc::clone(&f.session);
    let moving = f.engine.block_on(session.platform.close_preflight.read());
    f.resume(&record.id).unwrap();
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(f.run(), run, "the restart waits");
    assert_eq!(f.session.spv_state().unwrap(), crate::SpvState::Running);
    drop(moving);
    until("the peer has it again", || {
        peer.got.lock().unwrap().len() > 1
    });
    assert_eq!(f.run(), run + 1);
}

/// A Shielded pass can take hours: Resume does not wait for it, and the client
/// that runs anew leaves the pass and the loops that run it alone.
#[test]
fn a_shielded_pass_goes_on_while_resume_has_the_client_run_anew() {
    let peer = Peer::new();
    let (f, record, _) = unanswered_by(&[&peer], &Arc::default());
    let run = f.run();
    let session = Arc::clone(&f.session);
    let loops = || {
        let on = &session.platform.loops_on;
        on.load(std::sync::atomic::Ordering::SeqCst)
    };
    until("the loops run", loops);
    let passes = Arc::clone(&session.platform.shielded_passes);
    let pass = f.engine.block_on(passes.read());
    f.resume(&record.id).unwrap();
    until("the peer has it again", || {
        assert!(loops(), "a pass would end");
        peer.got.lock().unwrap().len() > 1
    });
    assert_eq!(f.run(), run + 1);
    drop(pass);
    assert!(loops());
}

/// The client does not run anew: Resume says so, and the sync comes back by
/// itself once it can.
#[cfg(unix)]
#[test]
fn a_restart_that_fails_leaves_the_payment_and_the_sync_comes_back() {
    use std::os::unix::fs::PermissionsExt;
    let peer = Peer::new();
    let (f, record, txid) = unanswered_by(&[&peer], &Arc::default());
    let run = f.run();
    let held = f.engine.block_on(f.session.platform.close_preflight.read());
    f.resume(&record.id).unwrap();
    let chain = f.session.data_dir().join(crate::session::SPV_DIR);
    let open = std::fs::metadata(&chain).unwrap().permissions();
    std::fs::set_permissions(&chain, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read_dir(&chain).is_ok() {
        // No folder is closed to root.
        return;
    }
    drop(held);
    until("the sync is off", || {
        f.session.spv_state().unwrap() != crate::SpvState::Running
    });
    // Resume waits for as long as a slow stop can take.
    until("Resume ends", || f.state_of(&record.id) == unknown(txid));
    let view = f.view(&record.id, Step1Evidence::Unknown);
    assert!(
        matches!(view.auto, RouteAuto::Refused(_)),
        "{:?}",
        view.auto
    );
    assert_eq!(*peer.got.lock().unwrap(), [txid]);
    std::fs::set_permissions(&chain, open).unwrap();
    until("the sync is back", || {
        f.session.sync_snapshot().unwrap().connected_peers == 1
    });
    assert!(f.run() > run);
    f.resume(&record.id).unwrap();
    until("the peer has it again", || {
        peer.got.lock().unwrap().len() > 1
    });
    assert_eq!(*peer.got.lock().unwrap(), [txid, txid]);
}

/// Cancel has the client run anew too, so it waits for a payment that is being
/// sent, which gets its answer.
#[test]
fn cancel_leaves_a_payment_that_is_being_sent_its_answer() {
    let (one, two) = (Peer::new(), Peer::new());
    let (f, record, txid) = unanswered_by(&[&one, &two], &Arc::default());
    let own = f.own_address();
    tip_at(&f, 6, vec![funding(&own, 79, EXPECTED)]);
    f.relock_and_unlock();
    let draft = f.draft(vec![pay(FOREIGN, AMOUNT)]);
    let prepared = f
        .engine
        .block_on(draft.prepare(f.spend_grant(AMOUNT + FEE_ROOM)))
        .unwrap();
    let ordinary: Txid = prepared.summary().txid.parse().unwrap();
    let sending =
        (f.session.rt).spawn(async move { draft.broadcast(prepared).await.map(|o| o.txid) });
    let has = |peer: &Peer| peer.got.lock().unwrap().contains(&ordinary);
    until("a peer has the ordinary one", || has(&one) || has(&two));
    let (session, wallet, id) = (Arc::clone(&f.session), f.wallet, record.id.clone());
    let cancel = (f.session.rt).spawn(async move {
        session
            .route_cancel(wallet, &id, Step1Evidence::Unknown, Some(txid))
            .await
    });
    std::thread::sleep(Duration::from_secs(2));
    assert!(!cancel.is_finished(), "Cancel waits");
    let other = if has(&one) { &two } else { &one };
    other.says.send(ordinary).unwrap();
    let sent = f.engine.block_on(sending).unwrap().unwrap();
    assert_eq!(sent, ordinary.to_string());
    let view = f.engine.block_on(cancel).unwrap().unwrap();
    assert_eq!(view.state, RouteState::Cancelled { moved: true });
}

/// The connection does not come back: Resume says so, and is there again.
#[test]
fn resume_that_finds_no_peer_says_so_and_can_be_pressed_again() {
    let peer = Peer::new();
    let heard = Arc::new(Heard::default());
    let (f, record, txid) = unanswered_by(&[&peer], &heard);
    f.resume(&record.id).unwrap();
    drop(peer);
    f.eventually("no peer came back", &record.id, &unknown(txid));
    let view = f.view(&record.id, Step1Evidence::Unknown);
    let RouteAuto::Refused(why) = view.auto else {
        panic!("{:?}", view.auto)
    };
    assert!(matches!(
        why.error(),
        EngineError::Send(SendFailure::NoPeers)
    ));
    assert!(heard.reads_again());
    assert_eq!(f.session.spv_state().unwrap(), crate::SpvState::Running);
    assert!(matches!(
        send_failure(f.resume(&record.id)),
        SendFailure::NoPeers
    ));
    assert_eq!(f.state_of(&record.id), unknown(txid));
    let view = f.cancel_asked(&record.id, Some(txid)).unwrap();
    assert_eq!(view.state, RouteState::Cancelled { moved: true });
}

/// What says that the network has a payment counts whatever was noted before,
/// and nothing said later takes it back.
#[test]
fn a_block_a_lock_or_an_acceptance_ends_what_nobody_could_tell() {
    let earlier = |how: &str| {
        let f = fixture(true);
        let (record, txid) = f.answered(Ok(()));
        f.set(&format!("{KEPT}{}", record.id), None);
        let f = f.reopen();
        assert!(matches!(f.state_of(&record.id), RouteState::Sending { .. }));
        f.read_to(11);
        assert_eq!(f.state_of(&record.id), unknown(txid), "{how}");
        f.session.hub.tracker().set_running(false);
        let paid = f.sent_tx(&record.id);
        match how {
            "block" => f.mined_in_chain(12, paid),
            "lock" => {
                crate::mempool_sync_tests::instant_lock(&f.engine, &f.session, f.wallet, &paid);
            }
            _ => {
                f.connected();
                *f.session.hub.resend_wire.lock().unwrap() = None;
                f.resume(&record.id)
                    .unwrap_or_else(|_| f.view(&record.id, Step1Evidence::Unknown));
                f.eventually("no peer takes it", &record.id, &unknown(txid));
                f.took(txid);
            }
        }
        f.eventually(how, &record.id, &sent_as(txid));
        let unknown = Answer::Unknown;
        let id = txid.to_string();
        let late = (f.session).route_note_answer(f.wallet, &record.id, &id, unknown, By::HandOff);
        f.engine.block_on(late).unwrap();
        assert_eq!(
            f.state_of(&record.id),
            sent_as(txid),
            "{how}, then a late refusal"
        );
    };
    earlier("block");
    earlier("lock");
    earlier("acceptance");
}

#[test]
fn a_payment_whose_transaction_the_wallet_lost_can_only_be_put_away() {
    let f = fixture(true).reopen();
    let own = f.own_address();
    let (record, running) = f.begin(&own).unwrap();
    f.note(&record.id, RouteStep1::Sent { reference: None });
    drop(running);
    let txid = Txid::from_byte_array([9; 32]);
    let invoice = route_key(f.wallet, &record.id);
    let db = f.session.live().unwrap().appdb;
    let bound = (hex::encode(invoice), txid.to_string());
    db.set_setting_durable(crate::send::INVOICE_SCOPE, &bound.0, Some(&bound.1))
        .unwrap();
    drop(db);
    f.engine
        .block_on(f.session.route_note_answer(
            f.wallet,
            &record.id,
            &txid.to_string(),
            Answer::Unknown,
            By::HandOff,
        ))
        .unwrap();
    let gone = RouteState::Unknown {
        txid: txid.to_string(),
        held: false,
    };
    assert_eq!(f.state_of(&record.id), gone);
    // While the history is not read yet nothing is said to be lost.
    let whole = |whole| (f.session.hub.history).with_wallet(f.wallet, |h| h.loaded = whole);
    whole(false);
    assert_eq!(f.state_of(&record.id), unknown(txid));
    f.dismiss(&record.id).unwrap();
    assert_eq!(f.route_records().len(), 1, "nothing is forgotten");
    whole(true);
    assert_eq!(f.state_of(&record.id), gone);
    assert_eq!(refusal(f.resume(&record.id)), "unsure");
    assert_eq!(refusal(f.cancel_asked(&record.id, Some(txid))), "unsure");
    f.dismiss(&record.id).unwrap();
    assert!(f.route_records().is_empty());
    assert_eq!(f.setting(&format!("{KEPT}{}", record.id)), None);
}

#[test]
fn a_payment_without_an_answer_outlives_the_chain_data() {
    let f = fixture(true);
    let (record, txid) = f.answered(unanswered());
    f.engine.block_on(f.session.reset_chain_data()).unwrap();
    assert_eq!(f.state_of(&record.id), unknown(txid));
    let f = f.reopen();
    assert_eq!(f.state_of(&record.id), unknown(txid));
    let wire = f.connected();
    f.resume(&record.id).unwrap();
    f.eventually("the network took it", &record.id, &sent_as(txid));
    assert_eq!(*wire.lock().unwrap(), [txid]);
}

/// The record as 1.0.0 to 1.0.2 write it, field by field.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct EarlierRecord {
    id: String,
    source: RouteSource,
    recipient: String,
    amount_duffs: u64,
    fee_per_kb: u64,
    own_address: String,
    step1_credits: String,
    step1_fee_credits: String,
    step1_expected_duffs: u64,
    step2_fee_duffs: u64,
    created_at: u64,
    step1: RouteStep1,
    cancelled: bool,
    #[serde(default)]
    arrived: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    auto: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    unpaid: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    left: bool,
}

/// What 1.0.2 would find in the record's place if it wrote back what it reads.
fn as_earlier_versions_write(stored: &str) -> String {
    serde_json::to_string(&serde_json::from_str::<EarlierRecord>(stored).unwrap()).unwrap()
}

#[test]
fn the_record_stays_as_earlier_versions_write_it() {
    let f = fixture(true);
    let own = f.own_address();
    let warned = Txid::from_byte_array([3; 32]).to_string();
    let plan = RoutePlan {
        accept_earlier: vec![warned.clone()],
        ..plan(&own)
    };
    let (record, running) = f
        .engine
        .block_on(f.session.route_begin(f.wallet, plan, &HashMap::new()))
        .unwrap();
    drop(running);
    let key = format!("{}{}", crate::send::route::ROUTE_PREFIX, record.id);
    let same = |f: &Fixture, when: &str| {
        let stored = f.setting(&key).unwrap();
        assert_eq!(stored, as_earlier_versions_write(&stored), "{when}");
        stored
    };
    let stored = same(&f, "recorded");
    assert_eq!(f.shown()[0].accept_earlier, std::slice::from_ref(&warned));

    // As a candidate of this version wrote it.
    f.set(&format!("{KEPT}{}", record.id), None);
    let field = format!(",\"acceptEarlier\":[\"{warned}\"]}}");
    f.set(
        &key,
        Some(&stored.replacen('}', &field, 2).replacen(&field, "}", 1)),
    );
    assert_ne!(f.setting(&key).unwrap(), stored);
    let f = f.reopen();
    assert_eq!(f.shown()[0].accept_earlier, std::slice::from_ref(&warned));
    assert_eq!(same(&f, "read"), stored);
    let f = f.reopen();
    assert_eq!(f.shown()[0].accept_earlier, [warned]);

    f.note(&record.id, RouteStep1::Sent { reference: None });
    same(&f, "moved");
    f.cancel_route(&record.id).unwrap();
    same(&f, "cancelled");
    f.dismiss(&record.id).unwrap();
    assert_eq!(f.setting(&key), None);
    assert_eq!(f.setting(&format!("{KEPT}{}", record.id)), None);
}

#[test]
fn what_is_kept_beside_a_record_goes_with_it() {
    let f = fixture(false);
    let (record, _) = f.ready_route();
    f.finish(&record.id).unwrap();
    let (key, beside) = (
        format!("{}{}", crate::send::route::ROUTE_PREFIX, record.id),
        format!("{KEPT}{}", record.id),
    );
    assert!(f.setting(&beside).is_some());
    // An earlier version forgot the route.
    f.set(&key, None);
    assert!(f.shown().is_empty());
    assert_eq!(f.setting(&beside), None);
}

/// A gift card's payment, a payment request's and a swap's are bound to keys
/// of their own.
#[test]
fn a_payment_of_another_order_has_nothing_kept_beside_it() {
    let f = fixture(false);
    let (record, running) = f.begin(&f.own_address()).unwrap();
    drop(running);
    f.credit(1, COIN);
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    *draft.broadcaster.lock().unwrap() = Some(Arc::new(AcceptBroadcast));
    let prepared = f
        .engine
        .block_on(draft.prepare(f.spend_grant(10_000_000 + FEE_ROOM)))
        .unwrap();
    f.engine
        .block_on(draft.broadcast_invoice(prepared, [4; 32]))
        .unwrap();
    let db = f.session.live().unwrap().appdb;
    let kept = db
        .settings_with_prefix(&f.wallet.to_string(), KEPT)
        .unwrap();
    assert_eq!(kept, []);
    assert_eq!(f.bound(&record.id), None);
}

/// Reports the payment it is sending.
struct Stopped(Mutex<std::sync::mpsc::Sender<()>>);

impl crate::send::TestBroadcaster for Stopped {
    fn before_entry(&self) -> Handed<()> {
        let _ = self.0.lock().unwrap().send(());
        Box::pin(std::future::pending())
    }

    fn broadcast(
        &self,
        _tx: &Transaction,
        _first: bool,
    ) -> Handed<Result<Txid, PlatformWalletError>> {
        unreachable!("not reached")
    }
}

#[test]
#[ignore = "a child process of the test below"]
fn route_child() {
    let Some(child) = kill9::child("route") else {
        return;
    };
    let peers = vec!["127.0.0.1:1".into()];
    let (engine, session) = open_at(&child.root, peers, Arc::default());
    let wallet = new_wallet(&engine, &session);
    let f = Fixture {
        _dir: kill9::scratch(&child),
        engine,
        session,
        wallet,
    };
    let record = authorized_route(&f, false);
    let (reached, at) = std::sync::mpsc::channel();
    let stop = Arc::new(Stopped(Mutex::new(reached)));
    *f.session.route_auto.broadcaster.lock().unwrap() = Some(stop);
    tip_at(&f, 5, vec![funding(&record.own_address, 77, EXPECTED)]);
    let session = Arc::clone(&f.session);
    let _pass = (f.session.rt).spawn(async move { session.route_auto_finish().await });
    at.recv_timeout(Duration::from_secs(120)).unwrap();
    let txid = f.bound(&record.id).unwrap();
    kill9::reached(&child, &format!("{txid} {}", record.id));
}

/// Its payment has no answer, and Resume was pressed in the same run.
#[test]
#[ignore = "a child process of the test below"]
fn resuming_child() {
    let Some(child) = kill9::child("resuming") else {
        return;
    };
    let peer = Peer::new();
    let (engine, session) = open_at(&child.root, vec![peer.at.to_string()], Arc::default());
    let wallet = new_wallet(&engine, &session);
    let f = Fixture {
        _dir: kill9::scratch(&child),
        engine,
        session,
        wallet,
    };
    let record = authorized_route(&f, false);
    *f.session.route_auto.broadcaster.lock().unwrap() = None;
    tip_at(&f, 5, vec![funding(&record.own_address, 77, EXPECTED)]);
    f.with_peers(1);
    f.auto();
    let txid: Txid = f.bound(&record.id).unwrap().parse().unwrap();
    f.eventually("no answer came", &record.id, &unknown(txid));
    f.resume(&record.id).unwrap();
    kill9::reached(&child, &format!("{txid} {}", record.id));
}

/// A payment that waits for its answer, in a process of its own: as the app
/// starts one, or with the consent an earlier version stored.
#[test]
#[ignore = "a child process of the test below"]
fn waiting_child() {
    let row = |row| kill9::child(row).map(|child| (child, row == "waiting-consent"));
    let Some((child, consent)) = row("waiting").or_else(|| row("waiting-consent")) else {
        return;
    };
    let peer = Peer::new();
    let (engine, session) = open_at(&child.root, vec![peer.at.to_string()], Arc::default());
    let wallet = new_wallet(&engine, &session);
    let f = Fixture {
        _dir: kill9::scratch(&child),
        engine,
        session,
        wallet,
    };
    let record = if consent {
        f.relock_and_unlock();
        let (record, running) = f.begin_shown(&f.own_address(), true).unwrap();
        f.note(&record.id, RouteStep1::Sent { reference: None });
        drop(running);
        f.session.route_note_unlock();
        record
    } else {
        authorized_route(&f, false)
    };
    assert_eq!(f.route_records()[0].auto, consent);
    *f.session.route_auto.broadcaster.lock().unwrap() = None;
    *f.session.route_auto.answers.lock().unwrap() = Some(Duration::from_secs(600));
    tip_at(&f, 5, vec![funding(&record.own_address, 77, EXPECTED)]);
    f.with_peers(1);
    let session = Arc::clone(&f.session);
    let pass = (f.session.rt).spawn(async move { session.route_auto_finish().await.len() });
    // One without an approval waits for its answer in the pass itself.
    if !consent {
        f.engine.block_on(pass).unwrap();
    }
    until("the peer has it", || !peer.got.lock().unwrap().is_empty());
    let txid = f.bound(&record.id).unwrap();
    let state = f.state_of(&record.id);
    assert!(matches!(state, RouteState::Sending { .. }), "{state:?}");
    kill9::reached(&child, &format!("{txid} {}", record.id));
}

/// The app ends while a payment is being sent, or during a Resume; the next
/// start can't tell, and Resume hands over that one transaction.
fn after_the_process_ended(test: &str, row: &str) {
    let test = format!("send::flow_tests::route_tests::answer::{test}");
    let (dir, report) = kill9::killed_at(&test, row, "marked");
    let (txid, id) = report.split_once(' ').unwrap();
    let txid: Txid = txid.parse().unwrap();
    let peer = Peer::new();
    let (engine, session) = open_at(dir.path(), vec![peer.at.to_string()], Arc::default());
    let wallet = session.wallet_infos().unwrap()[0].wallet_id;
    let f = Fixture {
        _dir: dir,
        engine,
        session,
        wallet,
    };
    assert_eq!(f.state_of(id), unknown(txid));
    f.unlock(dw_vault::UnlockScope::Full);
    f.with_peers(1);
    assert!(f.auto().is_empty());
    assert_eq!(f.state_of(id), unknown(txid));
    std::thread::sleep(Duration::from_secs(2));
    assert!(peer.got.lock().unwrap().is_empty());
    let view = f.resume(id).unwrap();
    assert!(
        matches!(view.state, RouteState::Sending { .. }),
        "{:?}",
        view.state
    );
    assert_eq!(refusal(f.resume(id)), "sent");
    let limit = Instant::now() + Duration::from_secs(30);
    while peer.got.lock().unwrap().is_empty() {
        assert!(Instant::now() < limit, "the peer has it");
        std::thread::sleep(Duration::from_millis(20));
    }
    let paid = f.sent_tx(id);
    assert_eq!(paid_to(&paid, FOREIGN), AMOUNT);
    f.mined_in_chain(6, paid);
    f.eventually("its block says it all", id, &sent_as(txid));
    f.dismiss(id).unwrap();
    assert!(f.route_records().is_empty());
    assert_eq!(f.setting(&format!("{KEPT}{id}")), None);
    assert_eq!(*peer.got.lock().unwrap(), [txid]);
}

/// The block that had the payment is replaced by a chain without it. What the
/// network said of the payment before is no longer proof of anything.
#[test]
fn a_payment_whose_block_is_replaced_does_not_stay_sent() {
    for answer in [Ok(()), unanswered()] {
        let f = fixture(true);
        let (record, txid) = f.answered(answer);
        let f = f.reopen();
        f.mined_in_chain(6, f.sent_tx(&record.id));
        f.noted_in_a_block(&record.id, txid);
        crate::mempool_sync_tests::deliver(&f.engine, &f.session, f.wallet, |wm| {
            Box::pin(async move {
                wm.truncate_above(5).unwrap();
            })
        });
        f.mined_in_chain(6, funding(FOREIGN, 90, 1_000));
        f.eventually("nobody can tell again", &record.id, &unknown(txid));
        until("the wallet follows", || {
            f.state_of(&record.id) == unknown(txid) && f.entry_of(txid) == Some((None, false))
        });
        // Still so at the next start, whose sync is off.
        until("it is stored", || {
            assert_eq!(f.state_of(&record.id), unknown(txid));
            let kept = f.setting(&format!("{KEPT}{}", record.id)).unwrap();
            kept.contains("\"unknown\"")
        });
        let f = f.reopen();
        assert_eq!(f.state_of(&record.id), unknown(txid));
        let wire = f.connected();
        f.resume(&record.id).unwrap();
        f.eventually("the network took it", &record.id, &sent_as(txid));
        assert_eq!(*wire.lock().unwrap(), [txid]);
    }
}

/// How a payment stood when the user put it away.
#[derive(Debug, Clone, Copy, PartialEq)]
enum PutAway {
    InABlock,
    /// Its block came later, and a read forgot it then.
    BeforeItsBlock,
    /// Another one with its coin is in a block.
    Beaten,
    /// Neither its copy nor its coins read.
    Unread,
}

impl Fixture {
    fn replaced_and_followed(&self, txid: Txid) {
        self.replaces_the_block();
        until("the wallet follows, and asks about it", || {
            self.entry_of(txid) == Some((None, false)) && self.is_asked_about(txid)
        });
    }

    /// Nothing of the two-step payments shows, nor is any kept.
    fn shows_none(&self) -> bool {
        let none = HashMap::new();
        let views = self.session.route_views(self.wallet, &none);
        self.engine.block_on(views).unwrap().is_empty() && self.route_records().is_empty()
    }
}

/// A payment that is put away leaves the mark of a second step, also where its sent mark
/// does not read.
#[test]
fn a_payment_put_away_leaves_its_mark_where_its_sent_mark_does_not_read() {
    let f = fixture(true);
    let (record, txid) = f.answered(Ok(()));
    let f = f.reopen();
    f.mined_in_chain(6, f.sent_tx(&record.id));
    f.noted_in_a_block(&record.id, txid);
    crate::mempool_sync_tests::sent_marks_do_not_read(&f.session, f.wallet, txid);
    f.dismiss(&record.id).unwrap();
    assert!(f.shows_none());
    assert!(f.setting(&step_key(txid)).is_some());
}

/// A payment that was put away is forgotten, and the next one to its recipient still
/// asks about it while it may go through: in no block, and without an answer since.
#[test]
fn a_payment_put_away_is_still_asked_about() {
    use crate::tx_actions::{SENT_IN_PREFIX, SENT_PREFIX, SENT_TX_PREFIX};
    for how in [
        PutAway::InABlock,
        PutAway::BeforeItsBlock,
        PutAway::Beaten,
        PutAway::Unread,
    ] {
        let taken = matches!(how, PutAway::InABlock | PutAway::BeforeItsBlock);
        let f = fixture(true);
        let (record, txid) = f.answered(if taken { Ok(()) } else { unanswered() });
        let f = f.reopen();
        let id = &record.id;
        let (paid, mark) = (f.sent_tx(id), step_key(txid));
        let never = RouteState::Unknown {
            txid: txid.to_string(),
            held: false,
        };
        assert_eq!(f.is_asked_about(txid), !taken, "{how:?}");
        match how {
            PutAway::InABlock => {
                f.mined_in_chain(6, paid);
                f.noted_in_a_block(id, txid);
                f.dismiss(id).unwrap();
            }
            PutAway::BeforeItsBlock => {
                f.dismiss(id).unwrap();
                assert_eq!(f.route_records().len(), 1);
                assert_eq!(f.setting(&mark), None, "it has its record");
                f.mined_in_chain(6, paid);
                until("a read forgets it", || f.shows_none());
            }
            PutAway::Beaten => {
                let mut other = funding(FOREIGN, 78, EXPECTED - 1_000);
                other.input[0].previous_output = paid.input[0].previous_output;
                f.mined_in_chain(6, other);
                f.eventually("it can't be sent any more", id, &never);
                f.dismiss(id).unwrap();
            }
            PutAway::Unread => {
                f.set(&format!("{SENT_PREFIX}{txid}"), Some("zz"));
                f.set(&format!("{SENT_IN_PREFIX}{txid}"), None);
                f.set(&format!("{SENT_TX_PREFIX}{txid}"), None);
                (f.session.hub.history).with_wallet(f.wallet, |h| h.txs.remove(&txid));
                f.eventually("it is lost", id, &never);
                f.dismiss(id).unwrap();
            }
        }
        assert!(f.shows_none(), "{how:?}");
        assert!(f.setting(&mark).is_some(), "{how:?}");
        if taken {
            assert!(!f.is_asked_about(txid), "{how:?}: in a block");
        }
        if how != PutAway::Unread {
            f.replaced_and_followed(txid);
        }
        assert!(f.is_asked_about(txid), "{how:?}");
        let f = f.reopen();
        assert!(f.is_asked_about(txid), "{how:?}: after a start");
        assert!(f.shows_none(), "{how:?}: after a start");
        f.took(txid);
        until("it has an answer", || !f.is_asked_about(txid));
        let f = f.reopen();
        assert!(!f.is_asked_about(txid), "{how:?}: answered");
        assert!(f.shows_none(), "{how:?}: answered");
    }
}

/// An order's payment has no such mark, and asks for itself. A mark that doesn't read
/// counts all the same.
#[test]
fn only_a_payment_marked_as_a_second_step_is_one() {
    let f = fixture(true);
    let (record, txid) = f.answered(unanswered());
    let f = f.reopen();
    let order = crate::tx_actions::invoice_tx_key(&txid.to_string());
    assert!(f.is_asked_about(txid));
    f.set(&order, Some(&"07".repeat(32)));
    assert!(!f.is_asked_about(txid), "an order's");
    f.set(&step_key(txid), Some(""));
    assert!(f.is_asked_about(txid), "marked");
    f.stores(&step_key(txid), "CAST(X'FF' AS TEXT)");
    assert!(f.is_asked_about(txid), "marked, and it does not read");
    f.set(&step_key(txid), None);
    assert!(!f.is_asked_about(txid), "an order's again");
    assert_eq!(f.route_records()[0].id, record.id);
}

/// The mark is in the very write that forgets the payment: without it, that stays.
#[test]
fn a_payment_is_not_forgotten_without_its_mark() {
    let f = fixture(true);
    let (record, txid) = f.answered(Ok(()));
    let f = f.reopen();
    f.mined_in_chain(6, f.sent_tx(&record.id));
    f.noted_in_a_block(&record.id, txid);
    let run = |sql: &str| {
        let path = f.session.data_dir().join(dw_appdb::APP_DB_FILE);
        let db = rusqlite::Connection::open(path).unwrap();
        db.execute_batch(sql).unwrap();
    };
    run("CREATE TRIGGER refused BEFORE INSERT ON settings_kv
         WHEN substr(NEW.key, 1, 12) = 'second-step:'
         BEGIN SELECT RAISE(ABORT, 'refused'); END;");
    assert!(f.dismiss(&record.id).is_err());
    assert_eq!(f.route_records().len(), 1);
    assert!(f.kept(&record.id).contains("\"mined\""));
    run("DROP TRIGGER refused;");
    f.dismiss(&record.id).unwrap();
    assert!(f.shows_none() && f.setting(&step_key(txid)).is_some());
}

/// A payment in a block, which the user puts away as the app is killed.
#[test]
#[ignore = "a child process of the test below"]
fn putting_away_child() {
    let Some(child) = kill9::child("putting-away") else {
        return;
    };
    let peers = vec!["127.0.0.1:1".into()];
    let (engine, session) = open_at(&child.root, peers, Arc::default());
    let wallet = new_wallet(&engine, &session);
    let f = Fixture {
        _dir: kill9::scratch(&child),
        engine,
        session,
        wallet,
    };
    let (record, txid) = f.answered(Ok(()));
    f.mined_in_chain(6, f.sent_tx(&record.id));
    f.noted_in_a_block(&record.id, txid);
    let (session, id) = (Arc::clone(&f.session), record.id.clone());
    (f.session.rt).spawn(async move {
        let evidence = Step1Evidence::Unknown;
        session.route_dismiss(wallet, &id, evidence).await.unwrap();
    });
    kill9::reached(&child, &format!("{txid} {}", record.id));
}

/// Whenever that is: it is there as before, or it is gone and has its mark.
#[test]
fn a_kill_leaves_a_payment_or_its_mark() {
    for _ in 0..4 {
        let test = "send::flow_tests::route_tests::answer::putting_away_child";
        let (dir, report) = kill9::killed_at(test, "putting-away", "marked");
        let (txid, id) = report.split_once(' ').unwrap();
        let peers = vec!["127.0.0.1:1".into()];
        let (engine, session) = open_at(dir.path(), peers, Arc::default());
        let wallet = session.wallet_infos().unwrap()[0].wallet_id;
        let f = Fixture {
            _dir: dir,
            engine,
            session,
            wallet,
        };
        let there = f.route_records().iter().any(|r| r.id == id);
        let marked = f.setting(&step_key(txid.parse().unwrap())).is_some();
        assert_ne!(there, marked);
        assert_eq!(f.setting(&format!("{KEPT}{id}")).is_some(), there);
    }
}

/// An older version forgets a payment without the mark, and lets the mark stand when its
/// sent mark goes. Neither has a newer one ask about it, nor show it.
#[test]
fn what_an_older_version_leaves_asks_nothing() {
    use crate::tx_actions::{SENT_IN_PREFIX, SENT_PREFIX, SENT_TX_PREFIX};
    for marked in [false, true] {
        let f = fixture(true);
        let (record, txid) = f.answered(unanswered());
        let f = f.reopen();
        assert!(f.is_asked_about(txid));
        f.set(&format!("{ROUTE_PREFIX}{}", record.id), None);
        f.set(&format!("{KEPT}{}", record.id), None);
        if marked {
            f.set(&step_key(txid), Some("1"));
            assert!(f.is_asked_about(txid));
            for prefix in [SENT_PREFIX, SENT_IN_PREFIX, SENT_TX_PREFIX] {
                f.set(&format!("{prefix}{txid}"), None);
            }
        }
        assert!(!f.is_asked_about(txid), "marked {marked}");
        let f = f.reopen();
        assert!(!f.is_asked_about(txid), "marked {marked}: after a start");
        assert!(f.shows_none(), "marked {marked}");
    }
}

/// What the mark of a second step says ends with its sent mark, once its block is final.
#[test]
fn the_mark_of_a_second_step_goes_with_its_sent_mark() {
    let f = fixture(true);
    let (record, txid) = f.answered(Ok(()));
    let paid = f.sent_tx(&record.id);
    f.mined_in_chain(6, paid.clone());
    f.noted_in_a_block(&record.id, txid);
    f.dismiss(&record.id).unwrap();
    assert!(f.setting(&step_key(txid)).is_some());
    let block = crate::mempool_sync_tests::block_with(vec![paid]).block_hash();
    crate::mempool_sync_tests::deliver(&f.engine, &f.session, f.wallet, move |wm| {
        Box::pin(async move {
            wm.apply_chain_lock(dashcore::ChainLock {
                block_height: 6,
                block_hash: block,
                signature: dashcore::bls_sig_utils::BLSSignature::from([0; 96]),
            });
        })
    });
    let sent = format!("{}{txid}", crate::tx_actions::SENT_PREFIX);
    until("its marks go", || f.setting(&sent).is_none());
    assert_eq!(f.setting(&step_key(txid)), None);
}

/// How the network's answer and a replaced block follow each other.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Read {
    /// Nobody looked at the payment while it was in its block.
    Never,
    WhileMined,
    /// The block is replaced while the app is closed.
    Closed,
}

/// A replaced block takes the answer of a second step from before it, whoever looked at
/// it meanwhile. One that comes after it counts.
#[test]
fn an_answer_counts_only_since_the_last_replaced_block() {
    for read in [Read::Never, Read::WhileMined, Read::Closed] {
        let f = fixture(true);
        let (record, txid) = f.answered(Ok(()));
        let mut f = f.reopen();
        assert!(!f.is_asked_about(txid), "{read:?}: answered");
        f.mined_in_chain(6, f.sent_tx(&record.id));
        until("its block is there", || {
            f.entry_of(txid) == Some((Some(6), false))
        });
        if read == Read::WhileMined {
            f.noted_in_a_block(&record.id, txid);
        }
        assert!(!f.is_asked_about(txid), "{read:?}: in a block");
        if read == Read::Closed {
            f.active_header(6, dashcore::BlockHash::from_byte_array([0xff; 32]));
            f.engine.block_on(f.session.note_replaced_blocks());
            crate::chain_gaps::tests::write_headers(f.session.data_dir(), 0, |_| true);
            f = f.reopen();
        } else {
            f.replaced_and_followed(txid);
        }
        let says = ["\"taken\"", "\"mined\""][usize::from(read == Read::WhileMined)];
        assert!(f.kept(&record.id).contains(says), "{read:?}");
        assert!(f.is_asked_about(txid), "{read:?}: replaced");
        let f = f.reopen();
        assert!(f.is_asked_about(txid), "{read:?}: after a start");
        f.took(txid);
        until("it is answered again", || !f.is_asked_about(txid));
        let f = f.reopen();
        assert!(!f.is_asked_about(txid), "{read:?}: answered, after a start");
    }
}

/// The same with a second step that has change, in the run that sent it and after a start:
/// the store has its record in the block.
#[test]
fn a_second_step_with_change_is_asked_about_out_of_its_block() {
    for started in [false, true] {
        let f = fixture(true);
        let (record, txid) = f.answered_from(EXPECTED + AMOUNT, Ok(()));
        let paid = f.sent_tx(&record.id);
        assert_eq!(paid.output.len(), 2, "it has change");
        let f = if started { f.reopen() } else { f };
        assert!(!f.is_asked_about(txid), "started {started}: answered");
        f.mined_in_chain(6, paid);
        until("its block is there", || {
            f.entry_of(txid) == Some((Some(6), false))
        });
        assert!(!f.is_asked_about(txid), "started {started}: in a block");
        f.replaced_and_followed(txid);
        let mark = format!("{}{txid}", crate::fork_marks::FORK_MARK_PREFIX);
        until("it had a record there", || f.setting(&mark).is_some());
        assert!(f.is_asked_about(txid), "started {started}: replaced");
        let f = f.reopen();
        assert!(f.is_asked_about(txid), "started {started}: after a start");
        f.took(txid);
        until("it is answered again", || !f.is_asked_about(txid));
        let f = f.reopen();
        assert!(!f.is_asked_about(txid), "started {started}: answered since");
    }
}

/// Where a second step has a note, that alone decides: one in no known form is no answer,
/// whatever its route keeps.
#[test]
fn the_note_of_a_second_step_alone_decides() {
    let f = fixture(true);
    let (record, txid) = f.answered(Ok(()));
    let f = f.reopen();
    assert!(f.kept(&record.id).contains("\"taken\""));
    let note = crate::platform::abandoned_payment::answered_key(txid);
    assert_eq!(f.setting(&note).as_deref(), Some("1"));
    for (value, asked) in [
        (Some("1"), false),
        (Some("x"), true),
        (Some(""), true),
        (Some("1:0a"), true),
        (None, false),
    ] {
        f.set(&note, value);
        assert_eq!(f.is_asked_about(txid), asked, "{value:?}");
    }
    f.set(&note, Some("x"));
    f.took(txid);
    until("it is answered", || !f.is_asked_about(txid));
    assert_eq!(f.setting(&note).as_deref(), Some("1"));
}

/// Where the answer of a second step is in its route's entry alone, as an older version has
/// it, one from a backup is asked about again, and the route shows as it did.
#[test]
fn an_answer_in_the_routes_entry_alone_is_asked_about() {
    let f = fixture(true);
    let (record, txid) = f.answered(Ok(()));
    f.set(&answered_key(txid), None);
    assert!(!f.is_asked_about(txid), "its route has the answer");
    let (entry, state) = (f.kept(&record.id), f.state_of(&record.id));
    let file = f._dir.path().join("w.dwbackup");
    let saved = f.session.backup_wallet(f.wallet, file.clone(), None);
    f.engine.block_on(saved).unwrap();
    let wipe = (f.session.vault()).authorize(
        GrantPurpose::Wipe,
        Some(&f.wallet.0),
        Credential::Passphrase(b"pass phrase"),
    );
    let removed = f.session.remove_wallet(f.wallet, wipe.unwrap().id);
    f.engine.block_on(removed).unwrap();
    let phrase = Zeroizing::new(b"pass phrase".to_vec());
    f.engine
        .block_on(f.session.restore_backup(file, Some(phrase)))
        .unwrap();
    assert!(f.is_asked_about(txid), "restored");
    assert_eq!(f.kept(&record.id), entry);
    assert_eq!(f.state_of(&record.id), state);
    let f = f.reopen();
    assert!(f.is_asked_about(txid), "after a start");
    assert_eq!(f.state_of(&record.id), state, "after a start");
    f.took(txid);
    until("it is answered again", || !f.is_asked_about(txid));
}

/// So does the answer that Resume brings.
#[test]
fn resume_after_a_replaced_block_ends_the_question() {
    let f = fixture(true);
    let (record, txid) = f.answered(Ok(()));
    let f = f.reopen();
    f.mined_in_chain(6, f.sent_tx(&record.id));
    f.noted_in_a_block(&record.id, txid);
    f.replaced_and_followed(txid);
    f.eventually("nobody can tell", &record.id, &unknown(txid));
    assert!(f.is_asked_about(txid));
    let wire = f.connected();
    f.resume(&record.id).unwrap();
    f.eventually("the network took it", &record.id, &sent_as(txid));
    assert_eq!(*wire.lock().unwrap(), [txid]);
    until("it is asked about no more", || !f.is_asked_about(txid));
    let f = f.reopen();
    assert!(!f.is_asked_about(txid), "after a start");
}

/// An InstantSend lock outlives the block: what replaces it has the payment
/// again.
#[test]
fn a_locked_payment_stays_sent_when_its_block_is_replaced() {
    let f = fixture(true);
    let (record, txid) = f.answered(unanswered());
    let f = f.reopen();
    let paid = f.sent_tx(&record.id);
    let lock = dash_spv::SyncEvent::InstantLockReceived {
        instant_lock: dashcore::InstantLock {
            txid,
            inputs: spent(&paid),
            ..Default::default()
        },
        validated: true,
    };
    dash_spv::EventHandler::on_sync_event(&*f.session.hub, &lock);
    f.eventually("it is locked", &record.id, &sent_as(txid));
    f.mined_in_chain(6, paid);
    until("its block is noted", || {
        f.entry_of(txid) == Some((Some(6), false))
    });
    crate::mempool_sync_tests::deliver(&f.engine, &f.session, f.wallet, |wm| {
        Box::pin(async move {
            wm.truncate_above(5).unwrap();
        })
    });
    f.mined_in_chain(6, funding(FOREIGN, 90, 1_000));
    until("the wallet follows", || {
        f.entry_of(txid) == Some((None, true))
    });
    assert_eq!(f.state_of(&record.id), sent_as(txid));
    let f = f.reopen();
    assert_eq!(f.state_of(&record.id), sent_as(txid));
}

/// A lock that only a stored row speaks of after a fork says nothing for sure,
/// be it the payment's own or that of another with its coin.
#[test]
fn only_a_lock_that_is_known_to_be_right_counts() {
    let f = fixture(true);
    let (record, txid) = f.answered(unanswered());
    let f = f.reopen();
    let history = &f.session.hub.history;
    history.with_wallet(f.wallet, |h| {
        h.txs.get_mut(&txid).unwrap().instant_locked = true;
        h.fork_unverified.insert(txid);
    });
    assert_eq!(f.state_of(&record.id), unknown(txid));
    history.with_wallet(f.wallet, |h| {
        h.txs.get_mut(&txid).unwrap().instant_locked = false;
        h.fork_unverified.remove(&txid);
    });
    let mut other = funding(FOREIGN, 78, EXPECTED - 1_000);
    other.input[0].previous_output = f.sent_tx(&record.id).input[0].previous_output;
    let its = other.txid();
    history.with_wallet(f.wallet, |h| {
        let mut entry = h.txs[&txid].clone();
        entry.tx = other;
        entry.instant_locked = true;
        h.txs.insert(its, entry);
        h.fork_unverified.insert(its);
    });
    assert_eq!(f.state_of(&record.id), unknown(txid));
    history.with_wallet(f.wallet, |h| h.fork_unverified.remove(&its));
    let never = RouteState::Unknown {
        txid: txid.to_string(),
        held: false,
    };
    assert_eq!(f.state_of(&record.id), never);
    assert_eq!(refusal(f.resume(&record.id)), "unsure");
}

/// The same in one run of the app, after the network took the payment: Resume
/// waits for an answer of its own.
#[test]
fn an_acceptance_from_before_a_replaced_block_is_no_answer_to_resume() {
    let f = fixture(true);
    let (record, txid) = f.answered(unanswered());
    let f = f.reopen();
    f.connected();
    f.resume(&record.id).unwrap();
    f.took(txid);
    f.eventually("the network took it", &record.id, &sent_as(txid));
    assert!(!f.is_asked_about(txid));
    f.mined_in_chain(6, f.sent_tx(&record.id));
    f.noted_in_a_block(&record.id, txid);
    crate::mempool_sync_tests::deliver(&f.engine, &f.session, f.wallet, |wm| {
        Box::pin(async move {
            wm.truncate_above(5).unwrap();
        })
    });
    f.mined_in_chain(6, funding(FOREIGN, 90, 1_000));
    f.eventually("nobody can tell again", &record.id, &unknown(txid));
    assert!(f.is_asked_about(txid), "nobody can tell");
    *f.session.hub.resend_wire.lock().unwrap() = None;
    f.resume(&record.id).unwrap();
    f.eventually("no answer came", &record.id, &unknown(txid));
    assert!(f.is_asked_about(txid), "no answer came");
}

impl Fixture {
    /// Runs `answers`, and waits until the app is through with the network's answer.
    fn through_with(&self, answers: impl FnOnce()) {
        let through = || (self.session.route_auto.through).load(Ordering::SeqCst);
        let before = through();
        answers();
        until("the app is through with it", || through() > before);
    }

    /// The network takes `txid`, and `meanwhile` runs before the app gets to that.
    fn took_while<T>(&self, txid: Txid, meanwhile: impl FnOnce() -> T) -> T {
        let held = Arc::new(crate::coins::TestPause::default());
        *self.session.hub.pause_answer.lock().unwrap() = Some(Arc::clone(&held));
        let mut ran = None;
        self.through_with(|| {
            self.took(txid);
            assert!(held.wait_reached(Duration::from_secs(20)));
            ran = Some(meanwhile());
            held.release.notify_one();
        });
        ran.unwrap()
    }

    /// Resume is pressed, and its hand-over has begun and waits.
    fn resume_begins(&self, id: &str) -> Resuming {
        let waits = Arc::new(crate::coins::TestPause::default());
        *self.session.hub.pause_resend.lock().unwrap() = Some(Arc::clone(&waits));
        let (session, wallet, id) = (Arc::clone(&self.session), self.wallet, id.to_owned());
        let resumed = async move { session.route_resume(wallet, &id).await };
        let resumed = self.session.rt.spawn(resumed);
        assert!(waits.wait_reached(Duration::from_secs(60)));
        Resuming { waits, resumed }
    }

    fn goes_on(&self, resuming: Resuming) {
        resuming.waits.release.notify_one();
        self.engine.block_on(resuming.resumed).unwrap().unwrap();
    }

    fn in_a_block_that_is_replaced(&self, id: &str, txid: Txid) {
        self.mined_in_chain(6, self.sent_tx(id));
        until("its block is there", || {
            self.entry_of(txid) == Some((Some(6), false))
        });
        self.replaced_and_followed(txid);
        // The store follows the history.
        let answers = &self.session.hub.answers;
        until("answers from before are over", || {
            answers.unless_ended(txid, 0, || ()).is_none()
        });
    }

    /// The network takes `txid` for good: nothing asks about it, also after a start.
    fn gets_its_answer(self, txid: Txid) {
        self.took(txid);
        until("it is answered", || !self.is_asked_about(txid));
        let f = self.reopen();
        assert!(!f.is_asked_about(txid), "after a start");
    }
}

struct Resuming {
    waits: Arc<crate::coins::TestPause>,
    resumed: tokio::task::JoinHandle<Result<RouteView, EngineError>>,
}

/// An answer from before the payment's block was replaced is none to a Resume since, however
/// late the app gets to it, also where the wallet was closed meanwhile. It asks, in this run
/// and the next, until the network answers again.
#[test]
fn an_answer_that_is_over_is_none_to_a_later_resume() {
    for closed in [false, true] {
        for starts in [false, true] {
            let when = format!("closed {closed}, starts {starts}");
            let peer = Peer::new();
            let (f, record, txid) = unanswered_by(&[&peer], &Arc::default());
            let resuming = f.took_while(txid, || {
                f.in_a_block_that_is_replaced(&record.id, txid);
                if closed {
                    (f.engine)
                        .block_on(f.session.unload_wallet(f.wallet))
                        .unwrap();
                    (f.engine)
                        .block_on(f.session.load_wallet(f.wallet))
                        .unwrap();
                }
                f.eventually("nobody can tell", &record.id, &unknown(txid));
                f.resume_begins(&record.id)
            });
            assert!(!f.session.route_auto.is_accepted(&txid), "{when}");
            f.goes_on(resuming);
            let still = RouteState::Sending {
                txid: txid.to_string(),
            };
            assert_eq!(f.state_of(&record.id), still, "{when}: it waits");
            assert!(f.is_asked_about(txid), "{when}: no answer came");
            if starts {
                let f = f.reopen();
                assert_eq!(f.state_of(&record.id), unknown(txid), "{when}");
                assert!(f.is_asked_about(txid), "{when}: after a start");
                f.gets_its_answer(txid);
            } else {
                f.through_with(|| f.took(txid));
                f.eventually("the network took it", &record.id, &sent_as(txid));
                f.gets_its_answer(txid);
            }
        }
    }
}

/// What ends the answer to another payment leaves this one's: it counts for a Resume that
/// began since it came.
#[test]
fn an_answer_to_a_later_resume_counts_beside_another_that_is_over() {
    let peer = Peer::new();
    let (f, record, txid) = unanswered_by(&[&peer], &Arc::default());
    let resuming = f.took_while(txid, || {
        let another = Txid::from_byte_array([8; 32]);
        f.session.hub.answers.end(std::iter::once(another));
        f.resume_begins(&record.id)
    });
    assert!(f.session.route_auto.is_accepted(&txid));
    f.goes_on(resuming);
    f.eventually("the network took it", &record.id, &sent_as(txid));
    assert!(!f.is_asked_about(txid));
    let f = f.reopen();
    assert_eq!(f.state_of(&record.id), sent_as(txid));
    assert!(!f.is_asked_about(txid), "after a start");
}

/// An answer that the app has, and that is over before the Resume it came to ends, is none.
#[test]
fn an_answer_that_ends_before_resume_does_is_none() {
    let peer = Peer::new();
    let (f, record, txid) = unanswered_by(&[&peer], &Arc::default());
    let resuming = f.resume_begins(&record.id);
    f.through_with(|| f.took(txid));
    assert!(f.session.route_auto.is_accepted(&txid));
    f.in_a_block_that_is_replaced(&record.id, txid);
    f.goes_on(resuming);
    f.eventually("nobody can tell", &record.id, &unknown(txid));
    assert!(f.is_asked_about(txid));
    let f = f.reopen();
    assert_eq!(f.state_of(&record.id), unknown(txid));
    assert!(f.is_asked_about(txid), "after a start");
    f.gets_its_answer(txid);
}

/// So is the answer that Resume's own hand-over gets, where it was over by then.
#[test]
fn an_answer_of_resumes_own_that_is_over_is_none() {
    let peer = Peer::new();
    let (f, record, txid) = unanswered_by(&[&peer], &Arc::default());
    let wire = Arc::new(Mutex::new(Vec::new()));
    *f.session.hub.resend_wire.lock().unwrap() = Some(Arc::clone(&wire));
    let resuming = f.resume_begins(&record.id);
    f.session.hub.answers.end(std::iter::once(txid));
    f.goes_on(resuming);
    f.eventually("nobody can tell", &record.id, &unknown(txid));
    assert_eq!(*wire.lock().unwrap(), [txid], "it was taken");
    assert!(f.is_asked_about(txid));
    let f = f.reopen();
    assert_eq!(f.state_of(&record.id), unknown(txid));
    assert!(f.is_asked_about(txid), "after a start");
    f.gets_its_answer(txid);
}

/// A block had the payment. The next start can't tell whether that block is in
/// the chain until the sync has its headers: the payment stays sent, unless
/// there is another block in its place.
#[test]
fn a_mined_payment_stays_sent_while_the_sync_is_off() {
    let f = fixture(true);
    let (record, txid) = f.answered(unanswered());
    let f = f.reopen();
    f.mined_in_chain(6, f.sent_tx(&record.id));
    f.noted_in_a_block(&record.id, txid);
    let f = f.reopen();
    assert_eq!(f.state_of(&record.id), sent_as(txid));
    let another = funding(FOREIGN, 90, 1_000);
    let block = crate::mempool_sync_tests::block_with(vec![another]);
    f.active_header(6, block.block_hash());
    assert_eq!(f.state_of(&record.id), unknown(txid));
}

/// The network refused the payment, and the user sends it: what was refused is
/// not said beside a hand-off that got no answer.
#[test]
fn a_refusal_from_before_the_hand_off_is_past() {
    let f = fixture(false);
    let (record, _) = f.ready_route();
    f.broadcast_refusing("rejected: no");
    f.auto();
    let auto = |f: &Fixture| f.view(&record.id, Step1Evidence::Unknown).auto;
    assert!(matches!(auto(&f), RouteAuto::Refused(_)));
    let net = Arc::new(Net::default());
    let (tell, told) = tokio::sync::oneshot::channel();
    net.answers.lock().unwrap().push_back(told);
    tell.send(unanswered()).unwrap();
    *f.session.route_auto.broadcaster.lock().unwrap() = Some(net);
    let grant = f.payment_grant(FOREIGN, AMOUNT, route_finish_cap(&record));
    let finish = (f.session).route_finish(f.wallet, &record.id, grant, Vec::new());
    assert!(f.engine.block_on(finish).is_err());
    let state = f.state_of(&record.id);
    assert!(matches!(state, RouteState::Unknown { .. }), "{state:?}");
    assert_eq!(auto(&f), RouteAuto::Off);
}

/// After the same, another transaction spends the payment's coin in a block,
/// with a Resume the network answered before that, and without.
#[test]
fn a_payment_whose_coin_another_spent_in_a_block_is_never_sent() {
    for resumed in [false, true] {
        let test = "send::flow_tests::route_tests::answer::route_child";
        let (dir, report) = kill9::killed_at(test, "route", "marked");
        let (txid, id) = report.split_once(' ').unwrap();
        let txid: Txid = txid.parse().unwrap();
        let peers = vec!["127.0.0.1:1".into()];
        let (engine, session) = open_at(dir.path(), peers, Arc::default());
        let wallet = session.wallet_infos().unwrap()[0].wallet_id;
        let f = Fixture {
            _dir: dir,
            engine,
            session,
            wallet,
        };
        f.unlock(dw_vault::UnlockScope::Full);
        assert_eq!(f.state_of(id), unknown(txid));
        if resumed {
            let wire = f.connected();
            f.resume(id).unwrap();
            f.eventually("the network took it", id, &sent_as(txid));
            assert_eq!(*wire.lock().unwrap(), [txid]);
        }
        let mut other = funding(FOREIGN, 78, EXPECTED - 1_000);
        other.input[0].previous_output = f.sent_tx(id).input[0].previous_output;
        f.mined_in_chain(6, other);
        let never = RouteState::Unknown {
            txid: txid.to_string(),
            held: false,
        };
        f.eventually("it can't be sent any more", id, &never);
        assert_eq!(refusal(f.resume(id)), "unsure", "resumed {resumed}");
        assert_eq!(refusal(f.cancel_asked(id, Some(txid))), "unsure");
        let f = f.reopen();
        assert_eq!(f.state_of(id), never);
        // Which transaction spent the coin is no longer known.
        let stored = Arc::clone(&f.session.live().unwrap().persister);
        assert!(stored.clear_block_spends(&f.wallet.0).unwrap() > 0);
        drop(stored);
        let f = f.reopen();
        let before = if resumed {
            sent_as(txid)
        } else {
            unknown(txid)
        };
        assert_eq!(f.state_of(id), before);
        let mut again = funding(FOREIGN, 78, EXPECTED - 1_000);
        again.input[0].previous_output = f.sent_tx(id).input[0].previous_output;
        f.mined_in_chain(7, again);
        f.eventually("it can't be sent any more", id, &never);
        f.dismiss(id).unwrap();
        assert!(f.route_records().is_empty());
    }
}

#[test]
fn a_payment_the_app_ended_beside_reads_unknown_and_resume_sends_it_once() {
    after_the_process_ended("route_child", "route");
}

#[test]
fn a_resume_the_app_ended_beside_can_be_pressed_again() {
    after_the_process_ended("resuming_child", "resuming");
}

/// Killed while it waits for its answer, it reads unknown, and nothing goes out
/// before Resume: also with a stored consent and after an unlock.
#[test]
fn a_payment_the_app_ended_beside_while_it_waited_goes_out_with_resume_alone() {
    after_the_process_ended("waiting_child", "waiting");
    after_the_process_ended("waiting_child", "waiting-consent");
}

#[path = "resend_tests.rs"]
mod again;

#[path = "route_attempt_tests.rs"]
mod attempt;
