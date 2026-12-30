//! Coins on CoinJoin addresses past index 99 against a dashd regtest node:
//! a reload restores each into CoinJoin from the store, and a replay of
//! their blocks (a rescan, an abandon's rescan) counts each once. A coin
//! there is spendable after the reload.
//!
//! dashd pays the addresses directly (regtest has no masternodes to mix
//! with); the store and the restore don't depend on how a coin got there.
//! CoinJoin pools hand out addresses up to their gap of 100 past the last
//! used one, so the coins sit at indexes 60, 150 and 240, in that order.
//!
//! One transaction paying a pool's addresses past its gap (a mixing
//! wallet's denomination transaction, restored from its seed) has every coin
//! credited, and every coin of it reloads. A store that kept only the first
//! gap of them recovers with one rescan on a chain without ChainLocks, as
//! this one is. A transaction whose far output only a later payment's
//! addresses reach is credited by the re-scan pass of its block, also when a
//! ChainLock in the store has already finalized it.
//!
//! Runs only with `DASHD_PATH` set to a dashd binary with `dash-cli` next
//! to it (e.g. `~/.rust-dashcore-test/dashcore-24.0.0-rc.3/bin/dashd`);
//! skipped otherwise.

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::str::FromStr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dashcore::ephemerealdata::chain_lock::ChainLock;
use dashcore::{Network, OutPoint};
use dw_engine::{
    CoinFilter, CoinInfo, CoinSource, DashNetwork, Engine, EngineConfig, EngineError, EngineEvent,
    EventSink, ImportOptions, NetworkSession, Recipient, RescanFrom, SendFailure, SessionOptions,
    SpvState, WalletBalances, WalletId,
};
use dw_vault::{Credential, GrantPurpose, KdfParams, KdfPolicy, MemoryOsStore, VaultConfig};
use key_wallet::Wallet;
use key_wallet::account::AccountType;
use key_wallet::managed_account::managed_account_trait::ManagedAccountTrait;
use key_wallet::mnemonic::Mnemonic;
use key_wallet::wallet::ManagedWalletInfo;
use key_wallet::wallet::initialization::WalletAccountCreationOptions;
use zeroize::Zeroizing;

const PHRASE: &str =
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
const COIN: u64 = 100_000_000;
const COINJOIN_INDEXES: [u32; 3] = [60, 150, 240];

/// How long an eventual wait (SPV, a scan, a rescan) may take on a loaded
/// host.
const LOAD_WAIT: Duration = Duration::from_secs(600);

/// A regtest dashd with its RPC through `dash-cli`; stopped on drop.
struct Dashd {
    child: Child,
    cli: PathBuf,
    datadir: PathBuf,
    rpc_port: u16,
    p2p_port: u16,
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

impl Dashd {
    fn start(dashd: &Path, datadir: &Path) -> Self {
        let (p2p_port, rpc_port) = (free_port(), free_port());
        let log = std::fs::File::create(datadir.join("dashd.stdout")).unwrap();
        let child = Command::new(dashd)
            .args([
                "-regtest".to_owned(),
                format!("-datadir={}", datadir.display()),
                "-server".into(),
                "-printtoconsole".into(),
                "-debug=mempool".into(),
                "-txindex=1".into(),
                "-blockfilterindex=1".into(),
                "-peerblockfilters=1".into(),
                "-peerbloomfilters=1".into(),
                "-listen=1".into(),
                "-listenonion=0".into(),
                format!("-port={p2p_port}"),
                format!("-bind=127.0.0.1:{p2p_port}"),
                format!("-rpcport={rpc_port}"),
                format!("-rpcbind=127.0.0.1:{rpc_port}"),
                "-rpcallowip=127.0.0.1".into(),
                "-rpcuser=dw".into(),
                "-rpcpassword=dw".into(),
                "-fallbackfee=0.00001".into(),
            ])
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .expect("dashd starts");
        let node = Self {
            child,
            cli: dashd.with_file_name("dash-cli"),
            datadir: datadir.to_owned(),
            rpc_port,
            p2p_port,
        };
        let deadline = Instant::now() + Duration::from_secs(300);
        while node.try_cli(&["getblockchaininfo"]).is_err() {
            assert!(Instant::now() < deadline, "dashd RPC never answered");
            std::thread::sleep(Duration::from_millis(250));
        }
        node
    }

    fn try_cli(&self, args: &[&str]) -> Result<String, String> {
        let out = Command::new(&self.cli)
            .arg("-regtest")
            .arg(format!("-datadir={}", self.datadir.display()))
            .arg(format!("-rpcport={}", self.rpc_port))
            .args(["-rpcuser=dw", "-rpcpassword=dw"])
            .args(args)
            .output()
            .map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
        }
    }

    fn cli(&self, args: &[&str]) -> String {
        self.try_cli(args)
            .unwrap_or_else(|e| panic!("dash-cli {args:?}: {e}"))
    }

    fn height(&self) -> u32 {
        self.cli(&["getblockcount"]).parse().unwrap()
    }

    fn mine(&self, n: u32) {
        let to = self.cli(&["-rpcwallet=miner", "getnewaddress"]);
        self.cli(&["generatetoaddress", &n.to_string(), &to]);
    }

    fn pay(&self, to: &str) {
        self.cli(&["-rpcwallet=miner", "sendtoaddress", to, "1.0"]);
        self.mine(1);
    }

    /// One transaction paying `each` DASH to every address of `to`, mined.
    fn pay_each(&self, to: &[String], each: &str) {
        let outputs: serde_json::Map<String, serde_json::Value> = (to.iter())
            .map(|a| (a.clone(), serde_json::Value::String(each.to_owned())))
            .collect();
        let outputs = serde_json::Value::Object(outputs).to_string();
        self.cli(&["-rpcwallet=miner", "sendmany", "", &outputs]);
        self.mine(1);
    }

    fn in_mempool(&self, txid: &str) -> bool {
        self.cli(&["getrawmempool"]).contains(txid)
    }

    fn confirmations(&self, txid: &str) -> u64 {
        let tx: serde_json::Value =
            serde_json::from_str(&self.cli(&["getrawtransaction", txid, "true"])).unwrap();
        tx["confirmations"].as_u64().unwrap_or(0)
    }
}

impl Drop for Dashd {
    fn drop(&mut self) {
        let _ = self.try_cli(&["stop"]);
        let deadline = Instant::now() + Duration::from_secs(60);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Silent;

impl EventSink for Silent {
    fn emit(&self, _: EngineEvent) {}
}

fn session_options(node: &Dashd) -> SessionOptions {
    SessionOptions {
        dapi_addresses: vec!["http://127.0.0.1:1".into()],
        quorum_url: Some("http://127.0.0.1:1".into()),
        spv_peers: vec![format!("127.0.0.1:{}", node.p2p_port)],
        no_platform: true,
        ..Default::default()
    }
}

/// The CoinJoin account 0 addresses of [`PHRASE`] at `indexes`, derived
/// here from the phrase, not read from the engine.
fn coinjoin_addresses(indexes: &[u32]) -> Vec<String> {
    receive_addresses(
        AccountType::CoinJoin {
            index: key_wallet::ChildIndex::ZERO,
        },
        indexes,
    )
}

/// The external-chain addresses of [`PHRASE`]'s funds account `account` at
/// `indexes`, derived here from the phrase.
fn receive_addresses(account: AccountType, indexes: &[u32]) -> Vec<String> {
    let mnemonic = Mnemonic::from_phrase(PHRASE).unwrap();
    let wallet = Wallet::from_mnemonic(
        mnemonic,
        Network::Regtest,
        WalletAccountCreationOptions::Default,
    )
    .unwrap();
    let info = ManagedWalletInfo::from_wallet(&wallet, 0);
    let mut pool = (info.accounts.funds_account(&account).unwrap())
        .managed_account_type()
        .address_pools()[0]
        .clone();
    let top = *indexes.iter().max().unwrap();
    let have = pool.highest_generated().unwrap_or(0);
    if top > have {
        pool.generate_addresses(top - have, &wallet.key_source_for_account(account))
            .unwrap();
    }
    (indexes.iter())
        .map(|i| pool.address_at_index(*i).unwrap().to_string())
        .collect()
}

struct Fixture {
    engine: Engine,
    session: Arc<NetworkSession>,
    wallet: WalletId,
}

impl Fixture {
    fn new(root: &Path, node: &Dashd) -> Self {
        Self::with_lookahead(root, node, None)
    }

    fn with_lookahead(root: &Path, node: &Dashd, lookahead: Option<u32>) -> Self {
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
            Arc::new(Silent),
        )
        .unwrap();
        let session = engine
            .block_on(engine.open_network(DashNetwork::Regtest, session_options(node)))
            .unwrap();
        engine
            .block_on(session.vault_op(|v| v.create(None)))
            .unwrap();
        let wallet = engine
            .block_on(session.import_wallet(
                Zeroizing::new(PHRASE.as_bytes().to_vec()),
                Zeroizing::new(Vec::new()),
                ImportOptions {
                    birth_height: Some(0),
                    core_compat: false,
                    lookahead,
                    ..Default::default()
                },
            ))
            .unwrap();
        Self {
            engine,
            session,
            wallet,
        }
    }

    /// Closes the network and opens it again: the wallet reloads from its
    /// store. SPV stays stopped.
    fn reload(&mut self, node: &Dashd) {
        self.engine.block_on(self.session.stop_spv()).unwrap();
        assert!(
            self.engine
                .block_on(self.engine.close_network(DashNetwork::Regtest))
                .unwrap()
        );
        self.session = self
            .engine
            .block_on(
                self.engine
                    .open_network(DashNetwork::Regtest, session_options(node)),
            )
            .unwrap();
    }

    /// As [`Self::reload`], running `edit` on the wallet's store while the
    /// network is closed.
    fn reload_editing_store(&mut self, node: &Dashd, edit: impl FnOnce(&rusqlite::Connection)) {
        self.engine.block_on(self.session.stop_spv()).unwrap();
        let db = self.session.data_dir().join("wallet.sqlite");
        assert!(
            self.engine
                .block_on(self.engine.close_network(DashNetwork::Regtest))
                .unwrap()
        );
        edit(&rusqlite::Connection::open(db).unwrap());
        self.session = self
            .engine
            .block_on(
                self.engine
                    .open_network(DashNetwork::Regtest, session_options(node)),
            )
            .unwrap();
    }

    /// The wallet's coin count, total and CoinJoin balance.
    fn holdings(&self) -> (usize, u64, u64) {
        let b = self.balances();
        (self.coins().len(), b.total, b.coinjoin)
    }

    /// Starts SPV and waits for it to run with dashd connected. After a
    /// reload the scan height comes from the store and a rescan replays
    /// stored filters, so neither later wait needs a peer to finish.
    fn start_spv(&self) {
        self.engine.block_on(self.session.start_spv()).unwrap();
        let deadline = Instant::now() + LOAD_WAIT;
        while self.session.spv_state().unwrap() != SpvState::Running {
            assert!(Instant::now() < deadline, "SPV did not start");
            std::thread::sleep(Duration::from_millis(100));
        }
        self.wait_connected();
    }

    /// Waits for dashd to be a connected peer: a broadcast without one is
    /// refused with `NoPeers`.
    fn wait_connected(&self) {
        let deadline = Instant::now() + LOAD_WAIT;
        while self.session.sync_snapshot().unwrap().connected_peers == 0 {
            assert!(
                Instant::now() < deadline,
                "SPV never connected to dashd (SPV {:?})",
                self.session.spv_state().ok()
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn wait_scanned(&self, height: u32) {
        let deadline = Instant::now() + LOAD_WAIT;
        while self
            .session
            .wallet_scan_height(&self.wallet)
            .is_none_or(|h| h < height)
        {
            assert!(
                Instant::now() < deadline,
                "the wallet never scanned to {height} ({:?})",
                self.session.wallet_scan_height(&self.wallet)
            );
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    /// Waits for the running rescan to finish and the wallet to scan back
    /// to `height`.
    fn wait_rescanned(&self, height: u32) {
        let deadline = Instant::now() + LOAD_WAIT;
        while self.session.rescan_progress().unwrap().is_some() {
            assert!(Instant::now() < deadline, "the rescan never finished");
            std::thread::sleep(Duration::from_millis(250));
        }
        self.wait_scanned(height);
    }

    fn balances(&self) -> WalletBalances {
        self.session
            .balances(&self.wallet)
            .unwrap()
            .expect("balances known")
    }

    fn coins(&self) -> Vec<CoinInfo> {
        self.engine
            .block_on(self.session.utxos(
                self.wallet,
                CoinFilter {
                    include_locked: true,
                    fully_mixed_only: false,
                    min_confirmations: None,
                },
            ))
            .unwrap()
    }

    fn coin_at(&self, address: &str) -> OutPoint {
        let coins: Vec<_> = (self.coins().into_iter())
            .filter(|c| c.address == address)
            .collect();
        assert_eq!(coins.len(), 1, "one coin on {address}");
        coins[0].outpoint
    }

    fn receive_address(&self) -> String {
        self.engine
            .block_on(self.session.next_receive_address(self.wallet, None))
            .unwrap()
            .address
    }

    fn spend_grant(&self) -> String {
        self.session
            .vault()
            .authorize(
                GrantPurpose::Spend {
                    max_duffs: 2 * COIN,
                },
                Some(&self.wallet.0),
                Credential::None,
            )
            .unwrap()
            .id
    }

    /// A payment of half a DASH to `payee` from exactly `coin`.
    fn prepare_from(
        &self,
        coin: OutPoint,
        payee: &str,
    ) -> (Arc<dw_engine::TxDraft>, Arc<dw_engine::PreparedTx>) {
        let draft = self.session.new_tx_draft(self.wallet).unwrap();
        draft
            .set_recipients(vec![Recipient {
                address: payee.to_owned(),
                amount: COIN / 2,
                subtract_fee_from_amount: false,
                label: None,
                message: None,
            }])
            .unwrap();
        draft.set_source(CoinSource::Outpoints(vec![coin])).unwrap();
        let prepared = self
            .engine
            .block_on(draft.prepare(self.spend_grant()))
            .unwrap();
        (draft, prepared)
    }

    /// The public CoinJoin recovery scan (it raises the lookahead, then
    /// rescans and waits for it), with a deadline. Polls `rescan_progress`
    /// meanwhile, as the app's UI does: only that clears a finished rescan,
    /// which the scan's wait looks for.
    fn recovery_scan(&self) {
        std::thread::scope(|s| {
            let scan = s.spawn(|| {
                self.engine
                    .block_on(self.session.coinjoin_recovery_scan(self.wallet))
            });
            let deadline = Instant::now() + LOAD_WAIT;
            let mut next = Instant::now();
            while !scan.is_finished() {
                let state = format!(
                    "rescan {:?}, scanned to {:?}, SPV {:?}",
                    self.session.rescan_progress().ok().flatten(),
                    self.session.wallet_scan_height(&self.wallet),
                    self.session.spv_state().ok(),
                );
                let now = Instant::now();
                assert!(now < deadline, "the recovery scan never finished: {state}");
                if now >= next {
                    eprintln!("recovery scan running: {state}");
                    next = now + Duration::from_secs(30);
                }
                std::thread::sleep(Duration::from_millis(250));
            }
            scan.join().unwrap().unwrap();
        });
    }

    fn assert_counted(&self, total: u64, coinjoin: u64, when: &str) {
        let b = self.balances();
        assert_eq!(
            (b.total, b.coinjoin),
            (total, coinjoin),
            "{when}: total and CoinJoin balance"
        );
    }
}

/// Pushes `prepared` through `send` and mines it, whether dash-spv's
/// broadcast or dashd's own RPC delivers it first.
fn send_and_mine<T: Send>(
    node: &Dashd,
    txid: &str,
    raw: &[u8],
    send: impl FnOnce() -> Result<T, EngineError> + Send,
) {
    let sent = std::thread::scope(|s| {
        let send = s.spawn(send);
        let deadline = Instant::now() + LOAD_WAIT;
        while !node.in_mempool(txid) && !send.is_finished() {
            assert!(Instant::now() < deadline, "{txid} never reached dashd");
            std::thread::sleep(Duration::from_millis(100));
        }
        if !node.in_mempool(txid)
            && let Err(e) = node.try_cli(&["sendrawtransaction", &hex::encode(raw)])
        {
            assert!(e.contains("already"), "{e}");
        }
        node.mine(1);
        send.join().unwrap()
    });
    match sent {
        Ok(_) | Err(EngineError::Send(SendFailure::BroadcastUnknown { .. })) => {}
        Err(other) => panic!("{other:?}"),
    }
    assert!(node.confirmations(txid) >= 1, "dashd mined {txid}");
}

/// The wallet signs a PSBT spending `coin` whole (less a fee) to dashd's
/// miner wallet, and it is mined. A PSBT, as coin control's CoinJoin rules
/// don't take a coin dashd paid directly.
fn spend_by_psbt(f: &Fixture, node: &Dashd, coin: OutPoint) {
    let fee = 10_000;
    let prev: dashcore::Transaction = dashcore::consensus::encode::deserialize(
        &hex::decode(node.cli(&["getrawtransaction", &coin.txid.to_string()])).unwrap(),
    )
    .unwrap();
    let value = prev.output[coin.vout as usize].value;
    let payee = node.cli(&["-rpcwallet=miner", "getnewaddress"]);
    let payee_info: serde_json::Value =
        serde_json::from_str(&node.cli(&["-rpcwallet=miner", "getaddressinfo", &payee])).unwrap();
    let tx = dashcore::Transaction {
        version: 2,
        lock_time: 0,
        input: vec![dashcore::TxIn {
            previous_output: coin,
            sequence: u32::MAX,
            ..Default::default()
        }],
        output: vec![dashcore::TxOut {
            value: value - fee,
            script_pubkey: dashcore::ScriptBuf::from_bytes(
                hex::decode(payee_info["scriptPubKey"].as_str().unwrap()).unwrap(),
            ),
        }],
        special_transaction_payload: None,
    };
    let unsigned = dw_psbt::create_unsigned(
        tx,
        vec![dw_psbt::InputData {
            prev_tx: prev,
            derivation: None,
        }],
        vec![None],
    )
    .unwrap();
    let signed = f
        .engine
        .block_on(f.session.sign_psbt(f.wallet, unsigned, f.spend_grant()))
        .unwrap();
    let mut complete = signed.clone();
    assert!(
        dw_psbt::finalize(&mut complete),
        "the wallet signed its input"
    );
    let spend = dw_psbt::extract(&complete).unwrap();
    let (raw, txid) = (
        dashcore::consensus::encode::serialize(&spend),
        spend.txid().to_string(),
    );
    f.wait_connected();
    send_and_mine(node, &txid, &raw, || {
        f.engine.block_on(f.session.broadcast_psbt(signed))
    });
}

/// A regtest dashd under `dir` with a `miner` wallet holding mature coins,
/// or `None` when `DASHD_PATH` is not set.
fn funded_node(dir: &Path) -> Option<Dashd> {
    let dashd = PathBuf::from(std::env::var_os("DASHD_PATH")?);
    let node_dir = dir.join("dashd");
    std::fs::create_dir(&node_dir).unwrap();
    let node = Dashd::start(&dashd, &node_dir);
    node.cli(&["createwallet", "miner"]);
    node.mine(101);
    Some(node)
}

#[test]
fn coinjoin_coins_past_99_reload_replay_once_and_spend_against_dashd() {
    let dir = dw_testutil::private_tempdir();
    let Some(node) = funded_node(dir.path()) else {
        eprintln!("skipped: DASHD_PATH is not set");
        return;
    };
    let mut f = Fixture::new(dir.path(), &node);

    // The BIP44 coin first: the abandon below rescans from its block, so
    // the replay covers every CoinJoin coin's block too.
    let bip44 = f.receive_address();
    node.pay(&bip44);
    let coinjoin = coinjoin_addresses(&COINJOIN_INDEXES);
    for to in &coinjoin {
        node.pay(to);
    }
    f.start_spv();
    f.wait_scanned(node.height());
    f.assert_counted(4 * COIN, 3 * COIN, "first sync");
    let held: Vec<OutPoint> = coinjoin.iter().map(|a| f.coin_at(a)).collect();
    let bip44_coin = f.coin_at(&bip44);

    // The store alone, before SPV runs: every CoinJoin coin restores into
    // CoinJoin.
    f.reload(&node);
    f.assert_counted(4 * COIN, 3 * COIN, "reloaded from the store");
    f.start_spv();
    f.wait_scanned(node.height());
    f.assert_counted(4 * COIN, 3 * COIN, "after the catch-up sync");

    // A replay of every block from genesis.
    f.engine
        .block_on(f.session.rescan(RescanFrom::Genesis))
        .unwrap();
    f.wait_rescanned(node.height());
    f.assert_counted(4 * COIN, 3 * COIN, "after a rescan from genesis");
    for (address, outpoint) in coinjoin.iter().zip(&held) {
        assert_eq!(f.coin_at(address), *outpoint);
    }

    // An abandon's rescan: a payment from the BIP44 coin that dashd refuses
    // (its fee lowered in dashd's eyes), abandoned.
    let payee = node.cli(&["-rpcwallet=miner", "getnewaddress"]);
    let (draft, prepared) = f.prepare_from(bip44_coin, &payee);
    let txid = prepared.summary().txid.clone();
    node.cli(&[
        "prioritisetransaction",
        &txid,
        &(-10 * COIN as i64).to_string(),
    ]);
    f.wait_connected();
    let out = f.engine.block_on(draft.broadcast(Arc::clone(&prepared)));
    assert!(
        matches!(
            &out,
            Err(EngineError::Send(SendFailure::BroadcastUnknown { .. }))
        ),
        "{out:?}"
    );
    assert!(!node.in_mempool(&txid));
    f.engine
        .block_on(
            f.session
                .abandon_transaction(f.wallet, txid.parse().unwrap()),
        )
        .unwrap();
    f.wait_rescanned(node.height());
    assert_eq!(f.coin_at(&bip44), bip44_coin, "the abandon released it");
    f.assert_counted(4 * COIN, 3 * COIN, "after the abandon's rescan");

    // Spendable from CoinJoin: the wallet signs the coin at index 150 (a
    // PSBT, as coin control's CoinJoin rules don't take a coin dashd paid
    // directly) and it pays dashd.
    spend_by_psbt(&f, &node, held[1]);
    f.wait_scanned(node.height());
    f.assert_counted(3 * COIN, 2 * COIN, "after spending the coin at 150");

    // And once more from the store.
    f.reload(&node);
    f.assert_counted(3 * COIN, 2 * COIN, "reloaded after the spend");
}

/// Sol r1 M1 through the public CoinJoin recovery scan: coins at CoinJoin
/// 600 and 1,500. The restore's CoinJoin gap (1,000) finds the one at 600,
/// and the one at 1,500 only through it; the recovery scan replays both and
/// counts each once. The wallet spends the coin at 600. Reloaded from the
/// store (the scan's lookahead stored), the coin at 1,500 comes back in
/// CoinJoin; a second recovery scan replays the whole history, the spent
/// coin's included, and counts it once.
#[test]
fn a_coin_past_a_spent_bridge_counts_once_through_the_recovery_scan_against_dashd() {
    let dir = dw_testutil::private_tempdir();
    let Some(node) = funded_node(dir.path()) else {
        eprintln!("skipped: DASHD_PATH is not set");
        return;
    };
    let mut f = Fixture::new(dir.path(), &node);
    let addrs = coinjoin_addresses(&[600, 1_500]);
    for to in &addrs {
        node.pay(to);
    }
    f.start_spv();
    f.wait_scanned(node.height());
    f.assert_counted(2 * COIN, 2 * COIN, "first sync");
    let deep = f.coin_at(&addrs[1]);

    f.recovery_scan();
    f.wait_scanned(node.height());
    f.assert_counted(2 * COIN, 2 * COIN, "after the recovery scan");
    assert_eq!(f.coin_at(&addrs[1]), deep);

    spend_by_psbt(&f, &node, f.coin_at(&addrs[0]));
    f.wait_scanned(node.height());
    f.assert_counted(COIN, COIN, "after spending the coin at 600");

    f.reload(&node);
    f.assert_counted(COIN, COIN, "reloaded from the store");
    assert_eq!(f.coin_at(&addrs[1]), deep);

    f.start_spv();
    f.wait_scanned(node.height());
    f.recovery_scan();
    f.wait_scanned(node.height());
    f.assert_counted(COIN, COIN, "after a second recovery scan's replay");
    assert_eq!(f.coin_at(&addrs[1]), deep);
}

/// A mixing wallet's denomination transaction, restored from its seed:
/// one transaction paying CoinJoin indexes 0..489, contiguous. The first
/// pass of its block matches the first 100; the rest are credited as the
/// block is scanned again for the addresses each pass derives. A reload
/// holds every coin, before and after SPV catches up.
#[test]
fn one_transaction_past_the_coinjoin_gap_reloads_whole_against_dashd() {
    one_transaction_past_the_gap_reloads_whole(
        AccountType::CoinJoin {
            index: key_wallet::ChildIndex::ZERO,
        },
        490,
        49 * COIN,
    );
}

/// As above on the BIP44 receive chain (gap 30): one payment to 45 of the
/// wallet's addresses.
#[test]
fn one_transaction_past_the_bip44_gap_reloads_whole_against_dashd() {
    one_transaction_past_the_gap_reloads_whole(
        AccountType::Standard {
            index: key_wallet::ChildIndex::ZERO,
            standard_account_type: key_wallet::account::StandardAccountType::BIP44Account,
        },
        45,
        0,
    );
}

/// A phrase restored with coins past 40 and past 859 unused addresses on BIP44
/// and on BIP32 `m/0'` (breadwallet's and old dashj's) finds and spends them,
/// and after a restart finds one 950 further on.
#[test]
fn a_restore_finds_coins_past_long_runs_of_unused_addresses_against_dashd() {
    use key_wallet::account::StandardAccountType::{BIP32Account, BIP44Account};
    let dir = dw_testutil::private_tempdir();
    let Some(node) = funded_node(dir.path()) else {
        eprintln!("skipped: DASHD_PATH is not set");
        return;
    };
    let addresses = |indexes: &[u32]| -> Vec<String> {
        ([BIP44Account, BIP32Account].into_iter())
            .flat_map(|standard_account_type| {
                let account = AccountType::Standard {
                    index: key_wallet::ChildIndex::ZERO,
                    standard_account_type,
                };
                receive_addresses(account, indexes)
            })
            .collect()
    };
    let paid = addresses(&[40, 900]);
    node.pay_each(&paid, "1.0");
    let mut f = Fixture::new(dir.path(), &node);
    f.start_spv();
    f.wait_scanned(node.height());
    f.assert_counted(4 * COIN, 0, "first sync");
    for (n, to) in (1..).zip([&paid[1], &paid[3]]) {
        spend_by_psbt(&f, &node, f.coin_at(to));
        f.wait_scanned(node.height());
        f.assert_counted((4 - n) * COIN, 0, "after a spend");
    }

    f.reload(&node);
    node.pay_each(&addresses(&[1_850]), "1.0");
    f.start_spv();
    f.wait_scanned(node.height());
    f.assert_counted(4 * COIN, 0, "after a restart");
}

fn one_transaction_past_the_gap_reloads_whole(account: AccountType, count: u32, coinjoin: u64) {
    let dir = dw_testutil::private_tempdir();
    let Some(node) = funded_node(dir.path()) else {
        eprintln!("skipped: DASHD_PATH is not set");
        return;
    };
    let mut f = Fixture::with_lookahead(dir.path(), &node, Some(30));
    let indexes: Vec<u32> = (0..count).collect();
    node.pay_each(&receive_addresses(account, &indexes), "0.1");
    f.start_spv();
    f.wait_scanned(node.height());
    let first_sync = f.holdings();
    assert_eq!(
        first_sync,
        (count as usize, u64::from(count) * COIN / 10, coinjoin)
    );

    f.reload(&node);
    let reloaded = f.holdings();
    assert_eq!(reloaded, first_sync, "reloaded from the store");
    f.start_spv();
    f.wait_scanned(node.height());
    assert_eq!(f.holdings(), first_sync, "after the catch-up sync");
}

/// A wallet whose store kept only the first 100 coins of such a transaction
/// (what a build without the fix wrote: every other row is the same) gets
/// all 490 back with one rescan, and a reload keeps them, on a chain without
/// ChainLocks.
#[test]
fn a_store_missing_coins_past_the_gap_recovers_with_one_rescan_without_chainlocks_against_dashd() {
    let dir = dw_testutil::private_tempdir();
    let Some(node) = funded_node(dir.path()) else {
        eprintln!("skipped: DASHD_PATH is not set");
        return;
    };
    let mut f = Fixture::new(dir.path(), &node);
    let indexes: Vec<u32> = (0..490).collect();
    let addresses = receive_addresses(
        AccountType::CoinJoin {
            index: key_wallet::ChildIndex::ZERO,
        },
        &indexes,
    );
    node.pay_each(&addresses, "0.1");
    f.start_spv();
    f.wait_scanned(node.height());
    let whole = (490, 49 * COIN, 49 * COIN);
    assert_eq!(f.holdings(), whole);

    f.reload_editing_store(&node, |db| {
        for address in &addresses[100..] {
            let script = dashcore::Address::from_str(address)
                .unwrap()
                .require_network(Network::Regtest)
                .unwrap()
                .script_pubkey();
            let removed = db
                .execute(
                    "DELETE FROM core_utxos WHERE script = ?1",
                    [script.as_bytes()],
                )
                .unwrap();
            assert_eq!(removed, 1, "one stored coin on {address}");
        }
    });
    assert_eq!(
        f.holdings(),
        (100, 10 * COIN, 10 * COIN),
        "the store keeps 100"
    );

    f.start_spv();
    f.wait_scanned(node.height());
    f.engine
        .block_on(f.session.rescan(RescanFrom::Genesis))
        .unwrap();
    f.wait_rescanned(node.height());
    assert_eq!(f.holdings(), whole, "after one rescan");
    f.reload(&node);
    assert_eq!(f.holdings(), whole, "reloaded after the rescan");
}

/// A transaction the wallet recorded under a ChainLock, with an output only
/// a later payment's addresses reach: one transaction pays BIP44 receive
/// indexes 0 and 40 (gap 30), and the next block pays index 20, which
/// derives index 40. The store carries a ChainLock above both blocks (as
/// after a restart on a chainlocked chain), so the first transaction is
/// finalized on its first pass; only the re-scan pass for the derived
/// addresses finds its far output. Both blocks are in the first filter
/// batch, so that re-scan revisits the first one. Every coin is held after
/// the scan, after a reload, and after the catch-up sync.
#[test]
fn a_rescan_pass_credits_a_chainlocked_transactions_output_a_later_payment_derives_against_dashd() {
    let dir = dw_testutil::private_tempdir();
    let Some(node) = funded_node(dir.path()) else {
        eprintln!("skipped: DASHD_PATH is not set");
        return;
    };
    let mut f = Fixture::with_lookahead(dir.path(), &node, Some(30));
    let bip44 = AccountType::Standard {
        index: key_wallet::ChildIndex::ZERO,
        standard_account_type: key_wallet::account::StandardAccountType::BIP44Account,
    };
    let addresses = receive_addresses(bip44, &[0, 20, 40]);
    node.pay_each(&[addresses[0].clone(), addresses[2].clone()], "0.1");
    node.pay_each(&addresses[1..2], "0.1");
    let tip = node.height();
    let tip_hash =
        dashcore::BlockHash::from_str(&node.cli(&["getblockhash", &tip.to_string()])).unwrap();

    let wallet = f.wallet;
    f.reload_editing_store(&node, |db| {
        let mut raw = tip.to_le_bytes().to_vec();
        raw.extend(dashcore::consensus::serialize(&tip_hash));
        raw.extend([0u8; 96]);
        let chain_lock: ChainLock = dashcore::consensus::deserialize(&raw).unwrap();
        let blob = bincode::encode_to_vec(&chain_lock, bincode::config::standard()).unwrap();
        let rows = db
            .execute(
                "INSERT INTO core_sync_state (wallet_id, last_applied_chain_lock, chainlock_height) \
                 VALUES (?1, ?2, ?3) \
                 ON CONFLICT(wallet_id) DO UPDATE SET \
                    last_applied_chain_lock = excluded.last_applied_chain_lock, \
                    chainlock_height = excluded.chainlock_height",
                rusqlite::params![wallet.0.as_slice(), blob, tip],
            )
            .unwrap();
        assert_eq!(rows, 1, "the store carries the ChainLock");
    });

    let whole = (3, 3 * COIN / 10, 0);
    f.start_spv();
    f.wait_scanned(node.height());
    assert_eq!(f.holdings(), whole, "after the scan");
    f.reload(&node);
    assert_eq!(f.holdings(), whole, "reloaded from the store");
    f.start_spv();
    f.wait_scanned(node.height());
    assert_eq!(f.holdings(), whole, "after the catch-up sync");
}

/// The WIF of [`PHRASE`]'s BIP44 account 0 receive key at `index`.
fn receive_key_wif(index: u32) -> String {
    let mnemonic = Mnemonic::from_phrase(PHRASE).unwrap();
    let wallet = Wallet::from_mnemonic(
        mnemonic,
        Network::Regtest,
        WalletAccountCreationOptions::Default,
    )
    .unwrap();
    let path = key_wallet::DerivationPath::from_str(&format!("m/44'/1'/0'/0/{index}")).unwrap();
    wallet.derive_private_key_as_wif(&path).unwrap()
}

/// Row 58 on the late-coin shape: funding F pays the wallet's receive
/// addresses 0 and 40 (past the gap of 30); S, thousands of blocks later,
/// spends only F's output at 40 (dashd signs it); then a payment to 20
/// derives 40. A rescan from F credits the coin at 40 when F replays, until
/// S replays. The app quits while the rescan runs: the reopened session
/// resumes it before SPV starts, refuses a payment until it is back, and
/// the coin is not held once S replays. A relaunch after that (a clean
/// close) resumes nothing.
#[test]
fn a_quit_mid_rescan_resumes_the_replay_on_the_late_coin_shape_against_dashd() {
    let dir = dw_testutil::private_tempdir();
    let Some(node) = funded_node(dir.path()) else {
        eprintln!("skipped: DASHD_PATH is not set");
        return;
    };
    let mut f = Fixture::with_lookahead(dir.path(), &node, Some(30));
    let bip44 = AccountType::Standard {
        index: key_wallet::ChildIndex::ZERO,
        standard_account_type: key_wallet::account::StandardAccountType::BIP44Account,
    };
    let to = receive_addresses(bip44, &[0, 20, 40]);
    node.pay_each(&[to[0].clone(), to[2].clone()], "1.0");
    let funding_height = node.height();
    let funding: serde_json::Value = serde_json::from_str(&node.cli(&[
        "getblock",
        &node.cli(&["getblockhash", &funding_height.to_string()]),
        "2",
    ]))
    .unwrap();
    let (funding_txid, late_vout) = (funding["tx"].as_array().unwrap().iter())
        .find_map(|tx| {
            let vout = tx["vout"].as_array()?.iter().find(|o| {
                o["scriptPubKey"]["address"].as_str() == Some(to[2].as_str())
                    || (o["scriptPubKey"]["addresses"].as_array())
                        .is_some_and(|a| a.iter().any(|x| x.as_str() == Some(to[2].as_str())))
            })?;
            Some((tx["txid"].as_str()?.to_owned(), vout["n"].as_u64()?))
        })
        .expect("F pays address 40");
    // A replay longer than one filter batch (5000 blocks).
    for _ in 0..6 {
        node.mine(1_000);
    }
    let payee = node.cli(&["-rpcwallet=miner", "getnewaddress"]);
    let inputs = format!(r#"[{{"txid":"{funding_txid}","vout":{late_vout}}}]"#);
    let outputs = format!(r#"{{"{payee}":0.9999}}"#);
    let raw = node.cli(&["createrawtransaction", &inputs, &outputs]);
    let keys = format!(r#"["{}"]"#, receive_key_wif(40));
    let signed: serde_json::Value =
        serde_json::from_str(&node.cli(&["signrawtransactionwithkey", &raw, &keys])).unwrap();
    assert_eq!(signed["complete"], true, "{signed}");
    node.cli(&["sendrawtransaction", signed["hex"].as_str().unwrap()]);
    node.mine(1);
    node.pay(&to[1]);
    let tip = node.height();

    f.start_spv();
    f.wait_scanned(tip);
    let late = |f: &Fixture| f.coins().iter().any(|c| c.address == to[2]);
    assert!(!late(&f), "the coin at 40 was not derived on first sight");
    f.assert_counted(2 * COIN, 0, "first sync");

    // dashd leaves the network first, so the quit comes mid-replay.
    node.cli(&["setnetworkactive", "false"]);
    f.engine
        .block_on(f.session.rescan(RescanFrom::Height(funding_height)))
        .unwrap();
    f.reload(&node);
    node.cli(&["setnetworkactive", "true"]);
    let resumed = f.session.wallet_scan_height(&f.wallet);
    let progress = f.session.rescan_progress().unwrap();
    let payment = f.session.new_tx_draft(f.wallet).unwrap();
    payment
        .set_recipients(vec![Recipient {
            address: payee.clone(),
            amount: COIN / 2,
            subtract_fee_from_amount: false,
            label: None,
            message: None,
        }])
        .unwrap();
    let refused = f.engine.block_on(payment.prepare(f.spend_grant()));
    eprintln!(
        "ROW58 regtest quit mid-rescan: tip {tip}, F at {funding_height}, reopened checkpoint \
         {resumed:?}, rescan {progress:?}, late coin held {}, payment {:?}",
        late(&f),
        refused.as_ref().map(|p| p.summary().txid.clone())
    );
    assert!(
        resumed.is_some_and(|h| h < funding_height),
        "the reopened wallet resumes at {resumed:?}, not below F at {funding_height}"
    );
    assert!(
        matches!(refused, Err(EngineError::RescanInProgress)),
        "a payment before the replay is back: {:?}",
        refused.map(|p| p.summary().txid.clone())
    );

    f.start_spv();
    f.wait_rescanned(tip);
    assert!(!late(&f), "the coin at 40 is held after S replayed");
    f.assert_counted(2 * COIN, 0, "after the resumed replay");
    f.reload(&node);
    assert_eq!(
        f.session.wallet_scan_height(&f.wallet),
        Some(tip),
        "a relaunch after the replay resumes it again"
    );
    assert!(f.session.rescan_progress().unwrap().is_none());
    assert!(!late(&f), "reloaded after the replay");
    f.assert_counted(2 * COIN, 0, "reloaded after the replay");
}
