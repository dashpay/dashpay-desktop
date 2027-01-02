//! Asset locks against a dashd that asks for the minimum relay fee of Dash
//! Core v24.1 (dashpay/dash#8303). A node with `-minrelaytxfee=0.001` applies
//! that rule without waiting for the masternodes' signal.
//!
//! Runs only with `DASHD_PATH` set to a dashd 24.1 or later with `dash-cli`
//! next to it; skipped otherwise.

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::Arc;
use std::time::{Duration, Instant};

use dashcore::{OutPoint, Transaction, Txid};
use dw_vault::{Credential, GrantPurpose, KdfParams, KdfPolicy, MemoryOsStore, VaultConfig};
use platform_wallet::AssetLockFundingType;
use zeroize::Zeroizing;

use super::lease::FundingKey;
use super::registration_flow::PwLib;
use super::{DispatchState, FlowKind};
use crate::{
    DashNetwork, Engine, EngineConfig, EngineError, ImportOptions, NetworkSession, SessionOptions,
    SpvState, WalletId, send::SendFailure,
};

const PHRASE: &str =
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
const PASS: &[u8] = b"pass";
const STEP: &str = "paddr/0/funding";
const NEXT_STEP: &str = "paddr/1/funding";
const KEY: FundingKey = FundingKey {
    funding_type: AssetLockFundingType::AssetLockAddressTopUp,
    identity_index: 0,
    account: 0,
};
const COIN: u64 = 5_000_000;
const LOCK: u64 = 2_000_000;
/// What the node asks, in DASH per kB: 100 duffs a byte, and ten times that.
const V24_1: &str = "0.001";
const DEARER: &str = "0.01";
const LOAD_WAIT: Duration = Duration::from_secs(600);

struct Dashd {
    child: Child,
    dashd: PathBuf,
    datadir: PathBuf,
    p2p_port: u16,
    rpc_port: u16,
}

fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

impl Dashd {
    fn start(dashd: &Path, datadir: &Path, min_fee: &str) -> Self {
        Self::start_on(dashd, datadir, (free_port(), free_port()), min_fee)
    }

    fn start_on(dashd: &Path, datadir: &Path, ports: (u16, u16), min_fee: &str) -> Self {
        std::fs::create_dir_all(datadir).unwrap();
        let (p2p_port, rpc_port) = ports;
        let log = std::fs::File::create(datadir.join("dashd.stdout")).unwrap();
        let child = Command::new(dashd)
            .args([
                "-regtest",
                "-server",
                "-printtoconsole",
                "-blockfilterindex=1",
                "-peerblockfilters=1",
                "-peerbloomfilters=1",
                "-listen=1",
                "-listenonion=0",
                "-rpcallowip=127.0.0.1",
                "-rpcuser=dw",
                "-rpcpassword=dw",
                "-fallbackfee=0.001",
            ])
            .args([
                format!("-datadir={}", datadir.display()),
                format!("-bind=127.0.0.1:{p2p_port}"),
                format!("-rpcport={rpc_port}"),
                format!("-rpcbind=127.0.0.1:{rpc_port}"),
                format!("-minrelaytxfee={min_fee}"),
            ])
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .expect("dashd starts");
        let node = Self {
            child,
            dashd: dashd.to_owned(),
            datadir: datadir.to_owned(),
            p2p_port,
            rpc_port,
        };
        eventually("dashd answers", || {
            node.try_cli(&["getblockchaininfo"]).is_ok()
        });
        node
    }

    /// The same node with another minimum fee, its mempool empty.
    fn restarted(self, min_fee: &str) -> Self {
        let (dashd, datadir) = (self.dashd.clone(), self.datadir.clone());
        let ports = (self.p2p_port, self.rpc_port);
        drop(self);
        let _ = std::fs::remove_file(datadir.join("regtest/mempool.dat"));
        let node = Self::start_on(&dashd, &datadir, ports, min_fee);
        node.miner();
        node
    }

    fn miner(&self) {
        let _ = self.try_cli(&["createwallet", "miner"]);
        let _ = self.try_cli(&["loadwallet", "miner"]);
    }

    fn try_cli(&self, args: &[&str]) -> Result<String, String> {
        let out = Command::new(self.dashd.with_file_name("dash-cli"))
            .arg("-regtest")
            .arg(format!("-datadir={}", self.datadir.display()))
            .arg(format!("-rpcport={}", self.rpc_port))
            .args(["-rpcuser=dw", "-rpcpassword=dw"])
            .args(args)
            .output()
            .map_err(|e| e.to_string())?;
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_owned();
        match out.status.success() {
            true => Ok(text(&out.stdout)),
            false => Err(text(&out.stderr)),
        }
    }

    fn cli(&self, args: &[&str]) -> String {
        self.try_cli(args)
            .unwrap_or_else(|e| panic!("dash-cli {args:?}: {e}"))
    }

    fn mine(&self, n: u32) {
        let to = self.cli(&["-rpcwallet=miner", "getnewaddress"]);
        self.cli(&["generatetoaddress", &n.to_string(), &to]);
    }

    fn height(&self) -> u32 {
        self.cli(&["getblockcount"]).parse().unwrap()
    }

    fn in_mempool(&self, txid: &Txid) -> bool {
        self.cli(&["getrawmempool"]).contains(&txid.to_string())
    }

    /// What the node says of `tx`, without taking it.
    fn judges(&self, tx: &Transaction) -> String {
        let raw = dashcore::consensus::encode::serialize_hex(tx);
        self.cli(&["testmempoolaccept", &format!("[\"{raw}\"]")])
    }
}

impl Drop for Dashd {
    fn drop(&mut self) {
        let _ = self.try_cli(&["stop"]);
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn eventually(what: &str, mut ok: impl FnMut() -> bool) {
    let deadline = Instant::now() + LOAD_WAIT;
    while !ok() {
        assert!(Instant::now() < deadline, "never: {what}");
        std::thread::sleep(Duration::from_millis(200));
    }
}

struct Sink;
impl crate::EventSink for Sink {
    fn emit(&self, _: crate::EngineEvent) {}
}

struct App {
    engine: Engine,
    session: Arc<NetworkSession>,
    wallet: WalletId,
}

impl App {
    fn open(root: &Path, node: &Dashd) -> Self {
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
            Arc::new(Sink),
        )
        .unwrap();
        let session = engine
            .block_on(engine.open_network(
                DashNetwork::Regtest,
                SessionOptions {
                    dapi_addresses: vec!["http://127.0.0.1:1".into()],
                    quorum_url: Some("http://127.0.0.1:1".into()),
                    spv_peers: vec![format!("127.0.0.1:{}", node.p2p_port)],
                    no_platform: true,
                    ..Default::default()
                },
            ))
            .unwrap();
        let made = engine.block_on(session.vault_op(|v| v.create(Some(PASS))));
        let id = root.join("wallet-id");
        let wallet: WalletId = match made {
            Ok(_) => {
                let imported = session.import_wallet(
                    Zeroizing::new(PHRASE.as_bytes().to_vec()),
                    Zeroizing::new(Vec::new()),
                    ImportOptions {
                        birth_height: Some(0),
                        ..Default::default()
                    },
                );
                let wallet = engine.block_on(imported).unwrap();
                std::fs::write(&id, wallet.to_string()).unwrap();
                wallet
            }
            Err(_) => {
                engine
                    .block_on(session.vault_op(|v| v.unlock(PASS, dw_vault::UnlockScope::Full)))
                    .unwrap();
                std::fs::read_to_string(&id).unwrap().parse().unwrap()
            }
        };
        let app = Self {
            engine,
            session,
            wallet,
        };
        app.engine.block_on(app.session.start_spv()).unwrap();
        eventually("SPV runs", || {
            app.session.spv_state().unwrap() == SpvState::Running
        });
        // Without it nothing can be sent, and what it scanned before is known at once.
        eventually("it finds the node", || {
            app.session.hub.tracker().snapshot().connected_peers > 0
        });
        app.scanned(node);
        app
    }

    fn close(self) {
        self.engine.block_on(self.engine.shutdown()).unwrap();
    }

    fn scanned(&self, node: &Dashd) {
        let height = node.height();
        eventually("the wallet scans to the tip", || {
            (self.session.wallet_scan_height(&self.wallet)).is_some_and(|h| h >= height)
        });
    }

    fn total(&self) -> u64 {
        let balances = self.session.balances(&self.wallet).unwrap().unwrap();
        balances.confirmed + balances.unconfirmed
    }

    fn grant(&self, max_duffs: u64) -> String {
        self.authorize(GrantPurpose::Spend { max_duffs })
    }

    fn authorize(&self, purpose: GrantPurpose) -> String {
        let pass = Credential::Passphrase(PASS);
        let vault = self.session.vault();
        vault
            .authorize(purpose, Some(&self.wallet.0), pass)
            .unwrap()
            .id
    }

    /// Funding `step` with a lock of `duffs`, until the library broadcast it:
    /// its transaction and what it costs. The wait for its proof is cut, as
    /// when the app is closed meanwhile.
    fn lock(&self, step: &'static str, duffs: u64) -> (Transaction, u64) {
        let grant = self.authorize(GrantPurpose::PlatformOp {
            max_duffs: COIN,
            max_credits: 0,
        });
        let (session, wallet) = (Arc::clone(&self.session), self.wallet);
        let known = self.locks();
        let before = self.total();
        let mut task = self.session.rt.spawn(async move {
            let pw = PwLib {
                wallet: session.wallet(&wallet).await.unwrap(),
                sdk: session.manager().unwrap().sdk_arc(),
                wallet_id: wallet,
                session: Arc::clone(&session),
            };
            let lease = session
                .begin_lease(wallet, FlowKind::PlatformAddressFund, &[grant])
                .await
                .unwrap();
            let fence = pw.fence().await.unwrap();
            let permit = session
                .funding_call_permit(&lease, step, duffs, step.into(), KEY, fence)
                .await
                .unwrap();
            let funded = pw.fund_capped(KEY.funding_type, duffs, &permit).await;
            permit.finish(funded.is_ok());
            funded.map(drop)
        });
        let mut made = None;
        eventually("the lock is broadcast", || {
            let over = task.is_finished();
            made = (self.locks().into_iter()).find(|l| known.iter().all(|k| k.txid() != l.txid()));
            if over && made.is_none() {
                panic!("no lock was made: {:?}", self.engine.block_on(&mut task));
            }
            made.is_some()
        });
        let made = made.unwrap();
        let fee = self.cost(&made) - duffs;
        eventually("only the lock leaves the balance", || {
            self.total() == before - duffs - fee
        });
        assert!(!task.is_finished(), "the lock still waits for its proof");
        std::thread::sleep(Duration::from_secs(5));
        assert_eq!(self.total(), before - duffs - fee);
        task.abort();
        (made, fee)
    }

    fn locks(&self) -> Vec<Transaction> {
        self.engine.block_on(async {
            let wallet = self.session.wallet(&self.wallet).await.unwrap();
            let locks = wallet.asset_locks().list_tracked_locks().await;
            locks.into_iter().map(|l| l.transaction).collect()
        })
    }

    /// What `tx` takes from the wallet's coins of [`COIN`].
    fn cost(&self, tx: &Transaction) -> u64 {
        let change = (tx.output.iter()).filter(|o| !o.script_pubkey.is_op_return());
        tx.input.len() as u64 * COIN - change.map(|o| o.value).sum::<u64>()
    }

    fn status(&self, step: &str) -> Option<DispatchState> {
        let (session, wallet) = (Arc::clone(&self.session), self.wallet);
        let read = async move { Ok(session.leases.refresh_funding(wallet).await) };
        self.engine.block_on(self.session.on_runtime(read)).unwrap();
        self.session.leases.funding_status(self.wallet, step)
    }

    /// Tools ▸ Repair for `step`: stops the lock first, then pays one of its
    /// coins back once they are checked. The one node here can't pass it on, so
    /// the library can't tell that it was taken.
    fn take_back(&self, step: &str, lock: &Transaction) -> Transaction {
        let mut sent = None;
        let began = Instant::now();
        let mut said = String::new();
        eventually("Repair pays the coin back", || {
            let grant = self.grant(crate::send::MAX_TX_FEE);
            let repaired = self.engine.block_on(self.session.resolve_stuck_funding(
                self.wallet,
                step.into(),
                grant,
            ));
            let now = format!("{repaired:?} {}", self.client());
            if now != said {
                eprintln!("{:6.1} s: {now}", began.elapsed().as_secs_f32());
                said = now;
            }
            match repaired {
                Ok(_) | Err(EngineError::Send(SendFailure::BroadcastUnknown { .. })) => {
                    sent = self.way_back(lock);
                }
                Err(EngineError::StuckFunding(r)) if r.retry_later() => {}
                // Its one peer may be away for a moment.
                Err(EngineError::Send(SendFailure::NoPeers)) => {}
                Err(e) => panic!("{e:?}"),
            }
            sent.is_some()
        });
        sent.unwrap()
    }

    /// What the client does, as the log of a failure says it.
    fn client(&self) -> String {
        let hub = &self.session.hub;
        format!(
            "[{:?}, {} peers, run {}, scanned {:?}, rescan {:?}]",
            self.session.spv_state(),
            hub.tracker().snapshot().connected_peers,
            self.session.manager().unwrap().spv().run_session(),
            self.session.wallet_scan_height(&self.wallet),
            hub.rescan().is_some(),
        )
    }

    /// The payment that spends a coin of `lock`.
    fn way_back(&self, lock: &Transaction) -> Option<Transaction> {
        let coins = outpoints(lock);
        self.session.hub.history.read(&self.wallet, |txs| {
            let spends = |tx: &Transaction| outpoints(tx).iter().any(|o| coins.contains(o));
            (txs.iter())
                .find(|(t, e)| **t != lock.txid() && !e.is_abandoned() && spends(&e.tx))
                .map(|(_, e)| Transaction::clone(&e.tx))
        })
    }
}

/// A node with the wallet's three fresh coins.
fn funded(dashd: &Path, dir: &Path, min_fee: &str) -> Dashd {
    let node = Dashd::start(dashd, &dir.join("node"), V24_1);
    node.miner();
    node.mine(501);
    let app = App::open(dir, &node);
    for _ in 0..3 {
        let to = (app.engine)
            .block_on(app.session.next_receive_address(app.wallet, None))
            .unwrap();
        let amount = format!("{:.8}", COIN as f64 / 1e8);
        node.cli(&["-rpcwallet=miner", "sendtoaddress", &to.address, &amount]);
        node.mine(1);
        app.scanned(&node);
    }
    eventually("the coins arrive", || app.total() == 3 * COIN);
    app.close();
    match min_fee == V24_1 {
        true => node,
        false => node.restarted(min_fee),
    }
}

fn outpoints(tx: &Transaction) -> Vec<OutPoint> {
    tx.input.iter().map(|i| i.previous_output).collect()
}

/// A node that asks ten times the fee refuses a lock, and Repair signs its way
/// back. One that asks 100 duffs a byte takes that way back, and the next lock.
/// No wallet runs while the node changes: it would send the first lock again.
#[test]
fn a_lock_and_its_way_back_reach_a_node_that_asks_100_duffs_a_byte() {
    let Some(dashd) = std::env::var_os("DASHD_PATH") else {
        eprintln!("skipped: DASHD_PATH is not set");
        return;
    };
    let dir = dw_testutil::private_tempdir();
    let node = funded(Path::new(&dashd), dir.path(), DEARER);

    let app = App::open(dir.path(), &node);
    let (refused, fee) = app.lock(STEP, LOCK);
    assert!(node.judges(&refused).contains("min relay fee not met"));
    assert!(!node.in_mempool(&refused.txid()), "the lock pays {fee}");
    app.close();

    let app = App::open(dir.path(), &node);
    assert_eq!(app.status(STEP), Some(DispatchState::WillBeSent));
    let back = app.take_back(STEP, &refused);
    assert!(node.judges(&back).contains("min relay fee not met"));
    let taken = |o: &OutPoint| outpoints(&refused).contains(o);
    assert!(outpoints(&back).iter().all(taken));
    app.close();

    let node = node.restarted(V24_1);
    let raw = dashcore::consensus::encode::serialize_hex(&back);
    node.cli(&["sendrawtransaction", &raw]);
    node.mine(1);
    let app = App::open(dir.path(), &node);
    let fee = COIN - back.output[0].value;
    eventually("the coin is back", || app.total() == 3 * COIN - fee);

    let (taken, fee) = app.lock(NEXT_STEP, LOCK);
    eventually("the node takes the lock", || node.in_mempool(&taken.txid()));
    assert!(fee <= crate::fees::asset_lock_fee_bound(taken.input.len()));
    app.close();
}
