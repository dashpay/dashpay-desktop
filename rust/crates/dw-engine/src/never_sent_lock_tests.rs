//! An asset lock the app signed, stored and recorded in its journal, and was
//! closed before it could send: what the next start shows while offline, that
//! it sends the lock once connected, and that Repair can give it up.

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

use super::super::own_spend_disk_tests::{coins, start_offline_spv};
use super::super::{balances, rows};
use super::*;
use crate::DashNetwork;
use crate::history::TxStatusKind;
use crate::platform::LockOrigin;
use crate::tx_actions::{ActivityRefusal, TxActionRefusal};

/// A peer that takes whatever is sent to it, on every connection.
struct Peer {
    at: std::net::SocketAddr,
    got: Arc<Mutex<Vec<Txid>>>,
}

impl Peer {
    fn new(runtime: &tokio::runtime::Handle) -> Self {
        let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        socket.set_nonblocking(true).unwrap();
        let at = socket.local_addr().unwrap();
        let got = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&got);
        runtime.spawn(async move {
            let socket = TcpListener::from_std(socket).unwrap();
            while let Ok((stream, _)) = socket.accept().await {
                tokio::spawn(answer(stream, at, Arc::clone(&seen)));
            }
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
}

impl Fx {
    /// The wallet at its next start, offline.
    fn new(kind: Kind) -> Self {
        let (_dir, engine, session, id, paid) = wallet_funded_unmined();
        let (funded, _) = final_at_tip(&engine, &session, id, vec![paid]);
        let paid = funded[0].clone();
        let coin = OutPoint::new(paid.txid(), 0);
        let peer = Peer::new(&session.rt);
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
                    .inspect(|r| eprintln!("PROBE {:?} {r:?}", self.kind))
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
                (all.into_iter())
                    .inspect(|s| eprintln!("PROBE {:?} stuck {s:?}", self.kind))
                    .map(|s| s.step)
                    .collect()
            }
            Kind::TopUp => {
                let all = self.engine.block_on(dp.stuck_top_up_fundings()).unwrap();
                (all.into_iter())
                    .inspect(|s| eprintln!("PROBE {:?} stuck {s:?}", self.kind))
                    .map(|s| s.step)
                    .collect()
            }
            Kind::Registration => vec![],
        }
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
    eprintln!("PROBE {kind:?} offline stuck {:?}", fx.stuck());
    assert_eq!(fx.peer.got(), []);

    fx.connect();
    eventually("the lock is sent", || !fx.peer.got().is_empty());
    std::thread::sleep(std::time::Duration::from_secs(2));
    let got = fx.peer.got();
    assert!(got.iter().all(|t| *t == fx.txid()), "{got:?}");
    fx.assert_pending_once("sent");
    eprintln!("PROBE {kind:?} connected stuck {:?}", fx.stuck());

    let block = block_with(vec![fx.lock.clone()]);
    mined(
        &fx.engine,
        &fx.session,
        fx.id,
        TIP + 1,
        vec![fx.lock.clone()],
    );
    chain_lock(&fx.engine, &fx.session, fx.id, TIP + 1, block.block_hash());
    eventually("the step reads sent", || {
        refresh(&fx.engine, &fx.session, fx.id);
        status(&fx.session, fx.id, &fx.step) == Some(DispatchState::Sent)
    });
    let listed = fx.listed();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_ne!(listed[0].0, TxStatusKind::Unconfirmed);
    assert_eq!(fx.stuck(), [""; 0], "Repair lists it");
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

/// The library sends a transfer to Shielded only once Platform has said which
/// version it runs, which it does not here: it stays listed once, unsent.
#[test]
fn a_transfer_to_shielded_never_sent_waits_for_platform() {
    let fx = Fx::new(Kind::Shield);
    fx.assert_pending_once("offline");
    fx.connect();
    std::thread::sleep(std::time::Duration::from_secs(3));
    assert_eq!(fx.peer.got(), []);
    fx.assert_pending_once("connected");
}

/// Repair gives it up once connected: its coin comes back to the wallet, and
/// the app sends the lock no more, not after a restart either. Offline, Repair
/// lists it and changes nothing.
fn given_up_under_repair_and_sent_no_more(kind: Kind) {
    let mut fx = Fx::new(kind);
    if kind != Kind::Registration {
        assert_eq!(fx.stuck(), [fx.step.clone()], "Repair doesn't list it");
    }
    let refused = resolve(&fx.engine, &fx.session, fx.id, &fx.step);
    assert!(
        matches!(refused, Err(EngineError::SpvNotRunning)),
        "{refused:?}"
    );
    fx.assert_pending_once("after Repair offline");

    fx.connect();
    if kind != Kind::Shield {
        eventually("the lock is sent", || !fx.peer.got().is_empty());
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

    fx.restart();
    fx.connect();
    std::thread::sleep(std::time::Duration::from_secs(3));
    let marked = fx
        .engine
        .block_on(fx.session.abandon_marked(fx.id, fx.txid()));
    let tracked = tracked(&fx.engine, &fx.session, fx.id, fx.txid());
    assert!(
        !fx.peer.got().contains(&fx.txid()),
        "sent after it was given up: marked {marked}, tracked {tracked}"
    );
    assert_eq!(fx.stuck(), [""; 0]);
}

#[test]
fn a_transfer_to_shielded_never_sent_is_given_up_under_repair() {
    given_up_under_repair_and_sent_no_more(Kind::Shield);
}

#[test]
fn a_top_up_never_sent_is_given_up_under_repair() {
    given_up_under_repair_and_sent_no_more(Kind::TopUp);
}

#[test]
fn a_registration_never_sent_is_given_up_under_repair() {
    given_up_under_repair_and_sent_no_more(Kind::Registration);
}
