//! A wallet born below the first block header dash-spv stores gets its
//! payments there without "Reset chain data and resync": dash-spv fills in
//! the headers and filter headers below its anchor (`HeadersBackfillNeeded`)
//! and its filters then scan the wallet from its birth. The wallet is added
//! while SPV runs, or while it is stopped and then started on a reopened
//! network. It is reported as a history gap while SPV is stopped.
//! It never reads as scanned past the old anchor without its
//! payment below it, and that payment ends up a coin.
//!
//! dash-spv has no regtest checkpoints, so the anchor is made the way a
//! checkpoint makes one: dashd's own headers ending at `ANCHOR` are stored
//! under the network's `spv` directory before SPV first starts.
//!
//! Also chain data that is missing between what is stored: a wallet
//! scanned past it gets its payment there at the first start that looks. And
//! filters that are left without headers: a payment above them is found.
//!
//! Runs only with `DASHD_PATH` set to a dashd binary with `dash-cli` next
//! to it (e.g. `~/.rust-dashcore-test/dashcore-23.1.0/bin/dashd`); skipped
//! otherwise.

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use dash_spv::chain::checkpoints::CHECKPOINT_HEADERS;
use dash_spv::test_utils::{
    BlockHeaderStorage, FilterStorage, PersistentBlockHeaderStorage, PersistentFilterStorage,
    PersistentStorage,
};
use dash_spv::types::HashedBlockHeader;
use dashcore::Network;
use dw_engine::{
    CoinFilter, DashNetwork, Engine, EngineConfig, EngineEvent, EventSink, HistoryGap,
    HistoryQuery, ImportOptions, NetworkSession, NoticeCode, RescanFrom, SessionOptions, SpvState,
    SyncPhase, TxStatusKind, WalletId,
};
use dw_vault::{KdfParams, KdfPolicy, MemoryOsStore, VaultConfig};
use key_wallet::Wallet;
use key_wallet::account::{AccountType, StandardAccountType};
use key_wallet::managed_account::managed_account_trait::ManagedAccountTrait;
use key_wallet::mnemonic::Mnemonic;
use key_wallet::wallet::ManagedWalletInfo;
use key_wallet::wallet::initialization::WalletAccountCreationOptions;
use zeroize::Zeroizing;

/// The wallet with history below the anchor.
const HISTORY_PHRASE: &str =
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
/// The wallet open when dash-spv first syncs, born near the tip.
const TIP_PHRASE: &str =
    "legal winner thank year wave sausage worth useful legal winner thank yellow";
const COIN: u64 = 100_000_000;

/// The last of the headers stored before SPV first starts.
const ANCHOR: u32 = 200;
/// The first stored header: dash-spv's header start before the backfill.
const HEADER_START: u32 = ANCHOR + 1 - CHECKPOINT_HEADERS as u32;
/// The chain's height once the tip wallet is synced.
const TIP: u32 = 260;

/// How long an eventual wait (SPV, a scan, the backfill) may take on a
/// loaded host.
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
        Self::start_with(dashd, datadir, &[])
    }

    fn start_with(dashd: &Path, datadir: &Path, more: &[&str]) -> Self {
        let (p2p_port, rpc_port) = (free_port(), free_port());
        let log = std::fs::File::create(datadir.join("dashd.stdout")).unwrap();
        let child = Command::new(dashd)
            .args([
                "-regtest".to_owned(),
                format!("-datadir={}", datadir.display()),
                "-server".into(),
                "-printtoconsole".into(),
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
            .args(more)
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

    /// Mines `raw` alone: no peer hears of it before.
    fn mine_only(&self, raw: &str) {
        let to = self.cli(&["-rpcwallet=miner", "getnewaddress"]);
        self.cli(&["generateblock", &to, &format!("[\"{raw}\"]")]);
    }

    /// Replaces the blocks from `from` up by others up to `tip`. The third of
    /// them holds one DASH for each of `to`; returns that payment's txid.
    fn replace_blocks(&self, from: u32, tip: u32, to: &[&str]) -> String {
        self.cli(&[
            "invalidateblock",
            &self.cli(&["getblockhash", &from.to_string()]),
        ]);
        self.mine(2);
        let outputs: Vec<String> = to.iter().map(|a| format!("\"{a}\":1")).collect();
        let raw = self.cli(&[
            "-rpcwallet=miner",
            "createrawtransaction",
            "[]",
            &format!("{{{}}}", outputs.join(",")),
        ]);
        let raw = self.hex(&["-rpcwallet=miner", "fundrawtransaction", &raw]);
        let raw = self.hex(&["-rpcwallet=miner", "signrawtransactionwithwallet", &raw]);
        self.mine_only(&raw);
        self.mine(tip - self.height());
        self.cli(&["decoderawtransaction", &raw])
            .parse::<serde_json::Value>()
            .unwrap()["txid"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    /// The `hex` field of a call's answer.
    fn hex(&self, args: &[&str]) -> String {
        let answer: serde_json::Value = self.cli(args).parse().unwrap();
        answer["hex"].as_str().unwrap().to_owned()
    }

    /// Pays one DASH to `to` in a block of its own; returns the txid.
    fn pay(&self, to: &str) -> String {
        let txid = self.cli(&["-rpcwallet=miner", "sendtoaddress", to, "1.0"]);
        self.mine(1);
        txid
    }

    /// Pays one DASH from `wallet` to `to`, valid only in a block above
    /// `lock_time`, in a block of its own; returns the txid.
    fn pay_locked(&self, wallet: &str, to: &str, lock_time: u32) -> String {
        let wallet = format!("-rpcwallet={wallet}");
        let raw = self.cli(&[
            &wallet,
            "createrawtransaction",
            "[]",
            &format!("{{\"{to}\":1}}"),
            &lock_time.to_string(),
        ]);
        let raw = self.hex(&[&wallet, "fundrawtransaction", &raw]);
        let raw = self.hex(&[&wallet, "signrawtransactionwithwallet", &raw]);
        let txid = self.cli(&["sendrawtransaction", &raw]);
        self.mine(1);
        txid
    }

    fn header(&self, height: u32) -> HashedBlockHeader {
        let hash = self.cli(&["getblockhash", &height.to_string()]);
        let raw = hex::decode(self.cli(&["getblockheader", &hash, "false"])).unwrap();
        let header: dashcore::block::Header = dashcore::consensus::deserialize(&raw).unwrap();
        header.into()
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

/// How often the engine said it repaired block filters.
#[derive(Default)]
struct Repairs(AtomicUsize);

impl EventSink for Repairs {
    fn emit(&self, event: EngineEvent) {
        if let EngineEvent::Notice {
            code: NoticeCode::BlocksMissed,
            ..
        } = event
        {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }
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

/// `phrase`'s first BIP44 receive address, derived here, not read from the
/// engine.
fn first_receive_address(phrase: &str) -> String {
    address(phrase, 0)
}

/// The first address of `phrase`'s receive (0) or change (1) pool.
fn address(phrase: &str, pool: usize) -> String {
    let wallet = Wallet::from_mnemonic(
        Mnemonic::from_phrase(phrase).unwrap(),
        Network::Regtest,
        WalletAccountCreationOptions::Default,
    )
    .unwrap();
    let info = ManagedWalletInfo::from_wallet(&wallet, 0);
    let account = AccountType::Standard {
        index: key_wallet::ChildIndex::ZERO,
        standard_account_type: StandardAccountType::BIP44Account,
    };
    let pool = (info.accounts.funds_account(&account).unwrap())
        .managed_account_type()
        .address_pools()[pool]
        .clone();
    pool.address_at_index(0).unwrap().to_string()
}

/// A regtest chain of [`TIP`] blocks whose block 102 pays one DASH to
/// [`HISTORY_PHRASE`]; `None` when `DASHD_PATH` is not set. Returns the
/// node and the payment's txid.
fn chain_with_history(dir: &Path) -> Option<(Dashd, String)> {
    let dashd = PathBuf::from(std::env::var_os("DASHD_PATH")?);
    let node_dir = dir.join("dashd");
    std::fs::create_dir(&node_dir).unwrap();
    let node = Dashd::start(&dashd, &node_dir);
    node.cli(&["createwallet", "miner"]);
    node.mine(101);
    let txid = node.pay(&first_receive_address(HISTORY_PHRASE));
    node.mine(TIP - node.height());
    assert_eq!(node.height(), TIP);
    Some((node, txid))
}

/// Stores dashd's headers that end at `anchor`, as many as a checkpoint has.
fn store_anchor(engine: &Engine, data: &Path, node: &Dashd, anchor: u32) {
    let spv = data.join("spv");
    let start = anchor + 1 - CHECKPOINT_HEADERS as u32;
    let headers: Vec<_> = (start..=anchor).map(|h| node.header(h)).collect();
    engine.block_on(async {
        let mut storage = PersistentBlockHeaderStorage::open(&spv).await.unwrap();
        storage
            .store_headers_at_height(&headers, start)
            .await
            .unwrap();
        storage.persist(&spv).await.unwrap();
    });
}

struct Fixture {
    engine: Arc<Engine>,
    repairs: Arc<Repairs>,
    session: Arc<NetworkSession>,
}

impl Fixture {
    /// An engine on `root` with a vault and SPV stopped.
    fn new(root: &Path, node: &Dashd) -> Self {
        let repairs = Arc::new(Repairs::default());
        let engine = Arc::new(
            Engine::new(
                EngineConfig {
                    data_root: root.join("data"),
                    worker_threads: Some(4),
                    vault: VaultConfig {
                        kdf: KdfPolicy::Fixed(KdfParams::TEST),
                        os_store: Arc::new(MemoryOsStore::new()),
                        ..VaultConfig::default()
                    },
                },
                repairs.clone(),
            )
            .unwrap(),
        );
        let session = engine
            .block_on(engine.open_network(DashNetwork::Regtest, session_options(node)))
            .unwrap();
        engine
            .block_on(session.vault_op(|v| v.create(None)))
            .unwrap();
        Self {
            engine,
            repairs,
            session,
        }
    }

    /// [`Self::new`] whose `spv` directory holds dashd's headers
    /// [`HEADER_START`]..=[`ANCHOR`].
    fn anchored(root: &Path, node: &Dashd) -> Self {
        let fixture = Self::new(root, node);
        store_anchor(&fixture.engine, fixture.session.data_dir(), node, ANCHOR);
        fixture
    }

    fn import(&self, phrase: &str, birth: u32) -> WalletId {
        self.engine
            .block_on(self.session.import_wallet(
                Zeroizing::new(phrase.as_bytes().to_vec()),
                Zeroizing::new(Vec::new()),
                ImportOptions {
                    birth_height: Some(birth),
                    core_compat: false,
                    ..Default::default()
                },
            ))
            .unwrap()
    }

    fn start_spv(&self) {
        self.engine.block_on(self.session.start_spv()).unwrap();
        let deadline = Instant::now() + LOAD_WAIT;
        while self.session.spv_state().unwrap() != SpvState::Running {
            assert!(Instant::now() < deadline, "SPV did not start");
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Stops SPV, closes the network and opens it again: the wallets reload
    /// from their store and the headers stay as stored.
    fn reopen(&mut self, node: &Dashd) {
        self.reopen_after(node, |_| {});
    }

    /// [`Self::reopen`], with `closed` run on the network's folder in between.
    fn reopen_after(&mut self, node: &Dashd, closed: impl FnOnce(&Path)) {
        self.reopen_with(session_options(node), closed);
    }

    fn reopen_with(&mut self, options: SessionOptions, closed: impl FnOnce(&Path)) {
        let data = self.session.data_dir().to_path_buf();
        self.engine.block_on(self.session.stop_spv()).unwrap();
        assert!(
            self.engine
                .block_on(self.engine.close_network(DashNetwork::Regtest))
                .unwrap()
        );
        closed(&data);
        self.session = self
            .engine
            .block_on(self.engine.open_network(DashNetwork::Regtest, options))
            .unwrap();
    }

    fn gap(&self) -> Option<HistoryGap> {
        self.engine
            .block_on(self.session.history_gap(false))
            .unwrap()
    }

    /// A stop then stores the block each wallet is scanned to, and compares the one
    /// before it: the headers are known to be synced.
    fn wait_caught_up(&self) {
        let deadline = Instant::now() + LOAD_WAIT;
        while !self.session.sync_snapshot().unwrap().caught_up {
            assert!(Instant::now() < deadline, "never caught up");
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn wait_scanned(&self, id: WalletId, height: u32) {
        let deadline = Instant::now() + LOAD_WAIT;
        while self
            .session
            .wallet_scan_height(&id)
            .is_none_or(|h| h < height)
        {
            assert!(
                Instant::now() < deadline,
                "wallet {id} never scanned to {height} ({:?})",
                self.session.wallet_scan_height(&id)
            );
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    /// Waits until wallet `id` holds `paid`, scans to `tip` and its history
    /// gap clears (the gap reads the stored header files, which dash-spv
    /// writes after it backfilled them). Meanwhile `id` never reads as
    /// scanned to [`HEADER_START`] or above without `paid`, whose block is
    /// below it: its replay is not taken as done before the backfill
    /// reached its birth. Returns the samples taken.
    fn wait_backfilled(&self, id: WalletId, paid: &str, tip: u32) -> usize {
        let deadline = Instant::now() + LOAD_WAIT;
        let mut samples = 0;
        loop {
            samples += 1;
            // Scan height first: a coin read after it was there before it.
            let scanned = self.session.wallet_scan_height(&id);
            let held = self.holdings(id).0.iter().any(|t| t == paid);
            assert!(
                held || scanned.is_none_or(|h| h < HEADER_START),
                "wallet {id} reads scanned to {scanned:?} without its payment below {HEADER_START}"
            );
            let gap = self.gap();
            if held && scanned.is_some_and(|h| h >= tip) && gap.is_none() {
                return samples;
            }
            assert!(
                Instant::now() < deadline,
                "wallet {id} never caught up: scanned {scanned:?}, held {held}, gap {gap:?}"
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// The txids and total of wallet `id`'s coins.
    fn holdings(&self, id: WalletId) -> (Vec<String>, u64) {
        let coins = self
            .engine
            .block_on(self.session.utxos(
                id,
                CoinFilter {
                    include_locked: true,
                    fully_mixed_only: false,
                    min_confirmations: None,
                },
            ))
            .unwrap();
        let total = coins.iter().map(|c| c.amount).sum();
        let txids = coins.iter().map(|c| c.outpoint.txid.to_string()).collect();
        (txids, total)
    }
}

/// The tip wallet syncs first with the headers anchored above the history
/// wallet's payment; the history wallet is then added with its birth at
/// genesis, while SPV runs or across a reopen, and gets its payment with no
/// reset. A block mined once the backfill is done is scanned too; one mined
/// while it runs can be dropped by dash-spv on a single peer
/// (dashpay/rust-dashcore#1551).
fn a_wallet_born_below_the_header_anchor_gets_its_payment(restart: bool, retain: bool) {
    let dir = dw_testutil::private_tempdir();
    let Some((node, paid)) = chain_with_history(dir.path()) else {
        eprintln!("skipped: DASHD_PATH is not set");
        return;
    };
    let mut f = Fixture::anchored(dir.path(), &node);
    let tip_wallet = f.import(TIP_PHRASE, TIP - 10);
    f.start_spv();
    f.wait_scanned(tip_wallet, TIP);
    assert_eq!(f.gap(), None);

    if restart {
        f.engine.block_on(f.session.stop_spv()).unwrap();
    }
    f.session.set_retain_block_filters(retain);
    let history = f.import(HISTORY_PHRASE, 0);
    let expected = HistoryGap {
        start_height: HEADER_START,
        wallets: vec![history],
    };
    // A running SPV may have backfilled already.
    let gap = f.gap();
    if restart {
        assert_eq!(gap, Some(expected));
    } else {
        assert!(gap.as_ref().is_none_or(|g| *g == expected), "{gap:?}");
    }
    if restart {
        f.reopen(&node);
        f.session.set_retain_block_filters(retain);
        f.start_spv();
    }
    let samples = f.wait_backfilled(history, &paid, TIP);
    eprintln!("caught up after {samples} samples");

    node.mine(1);
    let tip = TIP + 1;
    f.wait_scanned(history, tip);

    assert_eq!(f.gap(), None);
    assert_eq!(f.holdings(history), (vec![paid], COIN));
    assert_eq!(f.holdings(tip_wallet), (Vec::new(), 0));
    f.wait_scanned(tip_wallet, tip);
    f.engine.block_on(f.session.stop_spv()).unwrap();
}

#[test]
fn onboarding_sync_reaches_the_tip_before_a_wallet_and_recovers_older_payments() {
    let dir = dw_testutil::private_tempdir();
    let Some((node, paid)) = chain_with_history(dir.path()) else {
        eprintln!("skipped: DASHD_PATH is not set");
        return;
    };
    let fixture = Fixture::anchored(dir.path(), &node);
    fixture.start_spv();
    let deadline = Instant::now() + LOAD_WAIT;
    while fixture.session.sync_snapshot().unwrap().tip_height != Some(TIP) {
        assert!(
            Instant::now() < deadline,
            "walletless SPV never reached the tip"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(fixture.session.wallet_infos().unwrap().is_empty());
    let history = fixture.import(HISTORY_PHRASE, 0);
    fixture.wait_backfilled(history, &paid, TIP);
    assert_eq!(fixture.holdings(history), (vec![paid], COIN));
    fixture.engine.block_on(fixture.session.stop_spv()).unwrap();
}

#[test]
fn a_wallet_added_at_runtime_below_the_header_anchor_gets_its_payment_without_a_reset() {
    a_wallet_born_below_the_header_anchor_gets_its_payment(false, false);
}

#[test]
fn a_wallet_added_before_a_restart_below_the_header_anchor_gets_its_payment_without_a_reset() {
    a_wallet_born_below_the_header_anchor_gets_its_payment(true, false);
}

#[test]
fn retained_filters_recover_older_payments_at_runtime() {
    a_wallet_born_below_the_header_anchor_gets_its_payment(false, true);
}

#[test]
fn retained_filters_recover_older_payments_after_reopen() {
    a_wallet_born_below_the_header_anchor_gets_its_payment(true, true);
}

/// Lets the next start look through the chain data again.
fn forget_the_look(data: &Path) {
    let db = rusqlite::Connection::open(data.join(dw_appdb::APP_DB_FILE)).unwrap();
    let forgot = db.execute(
        "DELETE FROM settings_kv WHERE key = 'chain_gaps.looked'",
        [],
    );
    assert_eq!(forgot.unwrap(), 1);
}

/// The second file of dash-spv's block filters: 2,000 to 3,999.
const FILTERS: &str = "spv/filters/segment_000001.dat";

/// Stores the filters of [`FILTERS`] again as `change` leaves them; an empty
/// one is none.
fn change_filters(engine: &Engine, data: &Path, change: impl FnOnce(&mut Vec<Vec<u8>>)) {
    let spv = data.join("spv");
    engine.block_on(async {
        let storage = PersistentFilterStorage::open(&spv).await.unwrap();
        let mut filters = storage.load_filters(2_000..4_000).await.unwrap();
        change(&mut filters);
        // Written apart: dash-spv refuses to write where a file it stored is gone.
        let apart = data.join("filters-apart");
        let mut storage = PersistentFilterStorage::open(&apart).await.unwrap();
        for (height, filter) in (2_000..).zip(&filters) {
            storage.store_filter(height, filter).await.unwrap();
        }
        storage.persist(&apart).await.unwrap();
        let file = Path::new(FILTERS).strip_prefix("spv").unwrap();
        std::fs::rename(apart.join(file), data.join(FILTERS)).unwrap();
        std::fs::remove_dir_all(&apart).unwrap();
    });
}

/// A wallet was scanned past its payment's block without seeing it, and the
/// filters around it are missing. The next start that looks finds the place,
/// fetches the filters again and scans the wallet from there: the payment is a
/// coin. Likewise with block headers missing. A later start finds nothing more
/// to do.
///
/// A release build of dash-spv passes over missing filters by itself; a debug
/// build panics there. So the wallet is scanned with another block's
/// filter in the place of the payment's.
#[test]
fn a_payment_passed_over_for_missing_chain_data_is_found() {
    const LONG_TIP: u32 = 4_300;
    const HEADERS: &str = "spv/block_headers/segment_000000.dat";
    let Some(dashd) = std::env::var_os("DASHD_PATH").map(PathBuf::from) else {
        eprintln!("skipped: DASHD_PATH is not set");
        return;
    };
    let dir = dw_testutil::private_tempdir();
    let node_dir = dir.path().join("dashd");
    std::fs::create_dir(&node_dir).unwrap();
    let node = Dashd::start(&dashd, &node_dir);
    node.cli(&["createwallet", "miner"]);
    node.mine(3_000);
    let paid = node.pay(&first_receive_address(HISTORY_PHRASE));
    assert_eq!(node.height(), 3_001);
    node.mine(LONG_TIP - node.height());

    for headers in [false, true] {
        let root = dir.path().join(format!("headers-{headers}"));
        std::fs::create_dir(&root).unwrap();
        let mut f = Fixture::new(&root, &node);
        let other = f.import(TIP_PHRASE, 0);
        let tip = node.height();
        f.start_spv();
        f.wait_scanned(other, tip);
        let engine = Arc::clone(&f.engine);
        let mut whole = Vec::new();
        f.reopen_after(&node, |data| {
            whole = std::fs::read(data.join(FILTERS)).unwrap();
            change_filters(&engine, data, |filters| filters[1_001] = filters[0].clone());
        });
        let history = f.import(HISTORY_PHRASE, 0);
        f.start_spv();
        f.wait_scanned(history, tip);
        assert_eq!(f.holdings(history), (vec![], 0), "headers {headers}");

        f.reopen_after(&node, |data| {
            if headers {
                // The filters are whole; headers around the payment are not.
                std::fs::write(data.join(FILTERS), &whole).unwrap();
                let mut file = std::fs::read(data.join(HEADERS)).unwrap();
                for height in 2_900..3_100 {
                    file[height * 112..][..80].fill(0xff);
                    file[height * 112 + 3] = 0x7f;
                }
                std::fs::write(data.join(HEADERS), file).unwrap();
            } else {
                change_filters(&engine, data, |filters| {
                    filters[500..1_500].fill(Vec::new());
                });
            }
            // As at the first start with this code.
            forget_the_look(data);
        });
        assert_eq!(f.repairs.0.load(Ordering::SeqCst), 0);
        f.start_spv();
        f.wait_scanned(history, tip);
        assert_eq!(f.holdings(history), (vec![paid.clone()], COIN));
        assert_eq!(f.repairs.0.load(Ordering::SeqCst), 1);

        f.reopen(&node);
        f.start_spv();
        node.mine(1);
        f.wait_scanned(history, tip + 1);
        f.wait_scanned(other, tip + 1);
        assert_eq!(f.holdings(history), (vec![paid.clone()], COIN));
        assert_eq!(f.repairs.0.load(Ordering::SeqCst), 1);
        f.engine.block_on(f.session.stop_spv()).unwrap();
    }
}

/// A block was replaced while the app was closed, and the next start deletes
/// all chain data, as a filter header is missing: without the old headers
/// dash-spv cannot tell. The wallet, scanned to the old tip, gets its payment
/// in the new block all the same, and hears of no missed blocks.
#[test]
fn a_payment_in_a_block_replaced_before_the_chain_data_goes_is_found() {
    let Some(dashd) = std::env::var_os("DASHD_PATH").map(PathBuf::from) else {
        eprintln!("skipped: DASHD_PATH is not set");
        return;
    };
    let dir = dw_testutil::private_tempdir();
    let node_dir = dir.path().join("dashd");
    std::fs::create_dir(&node_dir).unwrap();
    let node = Dashd::start(&dashd, &node_dir);
    node.cli(&["createwallet", "miner"]);
    node.mine(300);
    let mut f = Fixture::new(dir.path(), &node);
    let id = f.import(HISTORY_PHRASE, 0);
    f.start_spv();
    f.wait_scanned(id, 300);
    let mut paid = String::new();
    f.reopen_after(&node, |data| {
        let old = node.cli(&["getblockhash", "299"]);
        node.cli(&["invalidateblock", &old]);
        paid = node.pay(&first_receive_address(HISTORY_PHRASE));
        assert_eq!(node.height(), 299);
        node.mine(3);
        let file = data.join("spv/filter_headers/segment_000000.dat");
        let mut hashes = std::fs::read(&file).unwrap();
        hashes[100 * 32..][..32].fill(0);
        std::fs::write(file, hashes).unwrap();
        forget_the_look(data);
    });
    f.start_spv();
    f.wait_scanned(id, 302);
    assert_eq!(f.holdings(id), (vec![paid], COIN));
    assert_eq!(f.repairs.0.load(Ordering::SeqCst), 0);
    f.engine.block_on(f.session.stop_spv()).unwrap();
}

/// dash-spv deleted damaged chain data and was ended in between: the headers
/// are gone, and the lowest filters are left. An older wallet is closed, so the
/// headers start again above those filters. Opened while SPV runs, it gets its
/// payment between the two.
///
/// As above, dash-spv passes over the missing filters only in a release build.
#[test]
fn a_payment_above_filters_left_without_headers_is_found() {
    const LONG_TIP: u32 = 4_300;
    let Some(dashd) = std::env::var_os("DASHD_PATH").map(PathBuf::from) else {
        eprintln!("skipped: DASHD_PATH is not set");
        return;
    };
    let dir = dw_testutil::private_tempdir();
    let node_dir = dir.path().join("dashd");
    std::fs::create_dir(&node_dir).unwrap();
    let node = Dashd::start(&dashd, &node_dir);
    node.cli(&["createwallet", "miner"]);
    node.mine(2_500);
    let mut f = Fixture::new(dir.path(), &node);
    let older = f.import(HISTORY_PHRASE, 0);
    f.start_spv();
    f.wait_scanned(older, 2_500);
    f.engine.block_on(f.session.unload_wallet(older)).unwrap();
    node.mine(500);
    let paid = node.pay(&first_receive_address(HISTORY_PHRASE));
    node.mine(LONG_TIP - node.height());
    let younger = f.import(TIP_PHRASE, LONG_TIP - 10);
    f.engine
        .block_on(f.session.set_load_on_startup(older, false))
        .unwrap();
    f.wait_scanned(younger, LONG_TIP);

    let offline = SessionOptions {
        spv_peers: vec!["127.0.0.1:1".into()],
        ..session_options(&node)
    };
    f.reopen_with(offline, |data| {
        std::fs::remove_dir_all(data.join("spv/block_headers")).unwrap();
        std::fs::remove_dir_all(data.join("spv/filter_headers")).unwrap();
        for number in 1..=LONG_TIP / 2_000 {
            let file = format!("spv/filters/segment_{number:06}.dat");
            std::fs::remove_file(data.join(file)).unwrap();
        }
    });
    f.start_spv();
    // The next headers start at a checkpoint above the filters left; regtest
    // has none.
    let engine = Arc::clone(&f.engine);
    f.reopen_after(&node, |data| {
        std::fs::remove_dir_all(data.join("spv/block_headers")).unwrap();
        let _ = std::fs::remove_dir_all(data.join("spv/filter_headers"));
        store_anchor(&engine, data, &node, LONG_TIP - 100);
    });
    f.start_spv();
    // Their filters are stored above the ones left.
    node.mine(5);
    let tip = LONG_TIP + 5;
    f.wait_scanned(younger, tip);

    f.engine.block_on(f.session.load_wallet(older)).unwrap();
    f.wait_scanned(older, tip);
    assert_eq!(f.holdings(older), (vec![paid], COIN));
    assert_eq!(f.repairs.0.load(Ordering::SeqCst), 0);
    f.engine.block_on(f.session.stop_spv()).unwrap();
}

/// Blocks were replaced while the app was closed. Each open wallet looks at the
/// new ones.
#[test]
fn a_payment_in_a_block_replaced_while_the_app_was_closed_is_found() {
    let Some(dashd) = std::env::var_os("DASHD_PATH").map(PathBuf::from) else {
        eprintln!("skipped: DASHD_PATH is not set");
        return;
    };
    let dir = dw_testutil::private_tempdir();
    let node_dir = dir.path().join("dashd");
    std::fs::create_dir(&node_dir).unwrap();
    let node = Dashd::start(&dashd, &node_dir);
    node.cli(&["createwallet", "miner"]);
    let to = [HISTORY_PHRASE, TIP_PHRASE].map(first_receive_address);
    node.mine(149);
    node.pay(&to[0]);
    node.mine(294 - node.height());
    node.pay(&to[1]);
    node.mine(300 - node.height());
    let mut f = Fixture::new(dir.path(), &node);
    let wallets = [HISTORY_PHRASE, TIP_PHRASE].map(|phrase| f.import(phrase, 0));
    f.start_spv();
    for id in wallets {
        f.wait_scanned(id, 300);
    }
    let mut paid = String::new();
    f.reopen_after(&node, |_| {
        paid = node.replace_blocks(290, 305, &[&to[0], &to[1]]);
    });
    f.start_spv();
    for id in wallets {
        f.wait_scanned(id, 305);
        assert!(f.holdings(id).0.contains(&paid), "{id}");
        assert_eq!(f.holdings(id).1, 2 * COIN, "{id}");
    }
    assert_eq!(f.repairs.0.load(Ordering::SeqCst), 0);
    f.engine.block_on(f.session.stop_spv()).unwrap();
}

/// Spends `got`, a payment to `phrase`'s first address, with change to its first
/// change address; returns the payment's txid and what the change is worth.
fn spend(node: &Dashd, phrase: &str, got: &str) -> (String, u64) {
    let to = first_receive_address(phrase);
    let pays = |n: &u32| {
        let out = node.cli(&["gettxout", got, &n.to_string()]);
        serde_json::from_str::<serde_json::Value>(&out)
            .is_ok_and(|out| out["scriptPubKey"].to_string().contains(&to))
    };
    let coin = (0..2)
        .find(pays)
        .map(|n| serde_json::json!([{"txid": got, "vout": n}]))
        .unwrap();
    let key = Wallet::from_mnemonic(
        Mnemonic::from_phrase(phrase).unwrap(),
        Network::Regtest,
        WalletAccountCreationOptions::Default,
    )
    .unwrap()
    .derive_private_key_as_wif(&"m/44'/1'/0'/0/0".parse().unwrap())
    .unwrap();
    let elsewhere = node.cli(&["-rpcwallet=miner", "getnewaddress"]);
    let change = address(phrase, 1);
    let raw = node.cli(&[
        "createrawtransaction",
        &coin.to_string(),
        &format!("{{\"{elsewhere}\":0.4,\"{change}\":0.599}}"),
    ]);
    let raw = node.hex(&["signrawtransactionwithkey", &raw, &format!("[\"{key}\"]")]);
    let made = node.cli(&["sendrawtransaction", &raw]);
    (made, COIN / 1_000 * 599)
}

/// What was in the replaced blocks and is in the new ones too: a payment the
/// wallet got, and one it made from it, with change. Both are confirmed again,
/// and the change counts, after the next starts too.
#[test]
fn payments_in_the_replaced_and_the_new_blocks_stay() {
    let Some(dashd) = std::env::var_os("DASHD_PATH").map(PathBuf::from) else {
        eprintln!("skipped: DASHD_PATH is not set");
        return;
    };
    let dir = dw_testutil::private_tempdir();
    let node_dir = dir.path().join("dashd");
    std::fs::create_dir(&node_dir).unwrap();
    let node = Dashd::start(&dashd, &node_dir);
    node.cli(&["createwallet", "miner"]);
    let to = first_receive_address(HISTORY_PHRASE);
    // A coin no replaced block made and a payment without a lock time: both are
    // still valid in the shorter branch.
    node.mine(149);
    node.cli(&["createwallet", "payer"]);
    let payer = node.cli(&["-rpcwallet=payer", "getnewaddress"]);
    node.cli(&["-rpcwallet=miner", "sendtoaddress", &payer, "5.0"]);
    node.mine(293 - node.height());
    let got = node.pay_locked("payer", &to, 0);
    let (made, change) = spend(&node, HISTORY_PHRASE, &got);
    node.mine(300 - node.height());
    let mut f = Fixture::new(dir.path(), &node);
    let id = f.import(HISTORY_PHRASE, 0);
    f.start_spv();
    f.wait_scanned(id, 300);
    let after = (vec![made.clone()], change);
    let confirmed = |f: &Fixture| f.session.balances(&id).unwrap().unwrap().confirmed;
    assert_eq!(f.holdings(id), after);
    assert_eq!(confirmed(&f), after.1);
    f.reopen_after(&node, |_| {
        node.replace_blocks(
            290,
            305,
            &[&node.cli(&["-rpcwallet=miner", "getnewaddress"])],
        );
        let blocks = (290..=305).map(|h: u32| node.cli(&["getblockhash", &h.to_string()]));
        let blocks: Vec<String> = blocks.map(|hash| node.cli(&["getblock", &hash])).collect();
        for txid in [&got, &made] {
            assert!(blocks.iter().any(|b| b.contains(txid)), "not mined again");
        }
    });
    f.start_spv();
    f.wait_scanned(id, 305);
    assert_eq!(f.holdings(id), after);
    assert_eq!(confirmed(&f), after.1);
    for _ in 0..2 {
        f.reopen(&node);
        assert_eq!(f.holdings(id), after);
        assert_eq!(confirmed(&f), after.1);
        f.start_spv();
        assert_eq!(confirmed(&f), after.1);
    }
    f.engine.block_on(f.session.stop_spv()).unwrap();
}

/// The replaced blocks held a payment the wallet got and one it made, and the
/// new ones do not: after a restart neither counts, and without a network the
/// wallet's own can be abandoned. Mined again later, both count.
#[test]
fn payments_mined_again_only_after_a_restart_count() {
    let Some(dashd) = std::env::var_os("DASHD_PATH").map(PathBuf::from) else {
        eprintln!("skipped: DASHD_PATH is not set");
        return;
    };
    let dir = dw_testutil::private_tempdir();
    let node_dir = dir.path().join("dashd");
    std::fs::create_dir(&node_dir).unwrap();
    let node = Dashd::start(&dashd, &node_dir);
    node.cli(&["createwallet", "miner"]);
    let to = first_receive_address(HISTORY_PHRASE);
    node.mine(293);
    // Not valid in a shorter branch, which drops them.
    let got = node.pay_locked("miner", &to, node.height());
    let (made, change) = spend(&node, HISTORY_PHRASE, &got);
    let kept = node.pay_locked("miner", &to, node.height());
    let payments = [&got, &made, &kept].map(|t| node.cli(&["getrawtransaction", t]));
    node.mine(300 - node.height());
    let mut f = Fixture::new(dir.path(), &node);
    let id = f.import(HISTORY_PHRASE, 0);
    f.start_spv();
    f.wait_scanned(id, 300);
    let confirmed = |f: &Fixture| f.session.balances(&id).unwrap().unwrap().confirmed;
    assert_eq!(confirmed(&f), change + COIN);
    f.reopen_after(&node, |_| {
        node.replace_blocks(
            290,
            305,
            &[&node.cli(&["-rpcwallet=miner", "getnewaddress"])],
        );
        let blocks = (290..=305).map(|h: u32| node.cli(&["getblockhash", &h.to_string()]));
        let blocks: Vec<String> = blocks.map(|hash| node.cli(&["getblock", &hash])).collect();
        for txid in [&got, &made, &kept] {
            assert!(!blocks.iter().any(|b| b.contains(txid)), "mined again");
        }
    });
    f.start_spv();
    f.wait_scanned(id, 305);

    let offline = SessionOptions {
        spv_peers: vec!["127.0.0.1:1".into()],
        ..session_options(&node)
    };
    f.reopen_with(offline, |_| {});
    assert_eq!(
        f.session.wallet_scan_height(&id),
        Some(305),
        "it is scanned"
    );
    f.start_spv();
    assert_eq!(confirmed(&f), 0);
    let own = (f.engine).block_on(f.session.tx_detail_extras(id, made.parse().unwrap()));
    assert!(own.unwrap().can_abandon);

    f.reopen(&node);
    f.start_spv();
    for raw in &payments {
        node.cli(&["sendrawtransaction", raw]);
    }
    node.mine(3);
    f.wait_scanned(id, 308);
    let deadline = Instant::now() + LOAD_WAIT;
    while confirmed(&f) != change + COIN {
        assert!(Instant::now() < deadline, "{} counts", confirmed(&f));
        std::thread::sleep(Duration::from_millis(100));
    }
    for _ in 0..2 {
        f.reopen(&node);
        assert_eq!(confirmed(&f), change + COIN);
        f.start_spv();
    }
    assert_eq!(confirmed(&f), change + COIN);
    f.engine.block_on(f.session.stop_spv()).unwrap();
}

/// The port of a proxy to the node at `port`, which must not encrypt, that passes no
/// block on while `held`.
fn without_blocks(port: u16, held: Arc<AtomicBool>) -> u16 {
    use std::io::{Read, Write};
    use std::net::TcpStream;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = listener.local_addr().unwrap().port();
    let passes = move |mut from: TcpStream, mut to: TcpStream| -> std::io::Result<()> {
        loop {
            let mut header = [0; 24];
            from.read_exact(&mut header)?;
            let size = u32::from_le_bytes(header[16..20].try_into().unwrap());
            let mut message = header.to_vec();
            message.resize(24 + size as usize, 0);
            from.read_exact(&mut message[24..])?;
            if &header[4..10] != b"block\0" || !held.load(Ordering::SeqCst) {
                to.write_all(&message)?;
            }
        }
    };
    std::thread::spawn(move || {
        for peer in listener.incoming().map_while(Result::ok) {
            let node = TcpStream::connect(("127.0.0.1", port)).unwrap();
            let (mut asks, mut asked) = (peer.try_clone().unwrap(), node.try_clone().unwrap());
            std::thread::spawn(move || {
                let _ = std::io::copy(&mut asks, &mut asked);
                let _ = asked.shutdown(std::net::Shutdown::Both);
            });
            let passes = passes.clone();
            std::thread::spawn(move || {
                let end = peer.try_clone().unwrap();
                let _ = passes(node, peer);
                let _ = end.shutdown(std::net::Shutdown::Both);
            });
        }
    });
    at
}

/// A block with a payment never comes, while new ones do, with their filters: the
/// scan stands below it, however far the rest gets.
#[test]
fn the_scan_stands_below_a_block_that_does_not_come() {
    let Some(dashd) = std::env::var_os("DASHD_PATH").map(PathBuf::from) else {
        eprintln!("skipped: DASHD_PATH is not set");
        return;
    };
    let dir = dw_testutil::private_tempdir();
    let node_dir = dir.path().join("dashd");
    std::fs::create_dir(&node_dir).unwrap();
    let node = Dashd::start_with(&dashd, &node_dir, &["-v2transport=0"]);
    node.cli(&["createwallet", "miner"]);
    node.mine(300);
    let mut f = Fixture::new(dir.path(), &node);
    let id = f.import(HISTORY_PHRASE, 0);
    let held = Arc::new(AtomicBool::new(false));
    let options = SessionOptions {
        spv_peers: vec![format!(
            "127.0.0.1:{}",
            without_blocks(node.p2p_port, Arc::clone(&held))
        )],
        ..session_options(&node)
    };
    f.reopen_with(options, |_| {});
    f.start_spv();
    f.wait_scanned(id, 300);
    f.wait_caught_up();
    let height = |f: &Fixture, phase: SyncPhase| {
        let snapshot = f.session.sync_snapshot().unwrap();
        let phase = snapshot.phases.into_iter().find(|p| p.phase == phase);
        phase.and_then(|p| p.current_height)
    };
    // dash-spv replaces it as a whole.
    let filters = (f.session.data_dir()).join("spv/filters/segment_000000.dat");
    let written = || std::fs::metadata(&filters).map_or(0, |file| file.len());
    held.store(true, Ordering::SeqCst);
    let paid = node.pay(&first_receive_address(HISTORY_PHRASE));
    let mut before = written();
    for tip in 302..=304 {
        node.mine(1);
        let deadline = Instant::now() + LOAD_WAIT;
        while height(&f, SyncPhase::FilterHeaders) != Some(tip) || written() <= before {
            assert!(Instant::now() < deadline, "no filter came with {tip}");
            std::thread::sleep(Duration::from_millis(100));
        }
        before = written();
        let scan = (
            height(&f, SyncPhase::Filters),
            f.session.wallet_scan_height(&id),
        );
        assert_eq!(scan, (Some(300), Some(300)), "at {tip}");
        assert!(!f.session.sync_snapshot().unwrap().caught_up);
    }
    held.store(false, Ordering::SeqCst);
    f.reopen(&node);
    f.start_spv();
    f.wait_scanned(id, 304);
    assert_eq!(f.holdings(id), (vec![paid], COIN));
    f.engine.block_on(f.session.stop_spv()).unwrap();
}

/// Eleven payments another wallet with the same phrase made hold their fifteen coins
/// while they are out of their blocks: in the open session, when the blocks that paid
/// the coins are scanned again and after a restart, as Dash Core counts them. In a block
/// again, their change counts.
#[test]
fn payments_of_another_wallet_out_of_their_blocks_hold_their_coins() {
    let Some(dashd) = std::env::var_os("DASHD_PATH").map(PathBuf::from) else {
        eprintln!("skipped: DASHD_PATH is not set");
        return;
    };
    let dir = dw_testutil::private_tempdir();
    let node_dir = dir.path().join("dashd");
    std::fs::create_dir(&node_dir).unwrap();
    let node = Dashd::start(&dashd, &node_dir);
    node.cli(&["createwallet", "miner"]);
    node.cli(&["createwallet", "other", "false", "true"]);
    let other = |args: &[&str]| node.cli(&[&["-rpcwallet=other"], args].concat());
    other(&["upgradetohd", HISTORY_PHRASE]);
    let elsewhere = node.cli(&["-rpcwallet=miner", "getnewaddress"]);
    node.mine(280);
    for _ in 0..16 {
        let to = other(&["getnewaddress"]);
        node.cli(&["-rpcwallet=miner", "sendtoaddress", &to, "1.0"]);
    }
    node.mine(290 - node.height());
    let coins: serde_json::Value = other(&["listunspent"]).parse().unwrap();
    let coins: Vec<_> = (coins.as_array().unwrap().iter())
        .map(|c| serde_json::json!({"txid": c["txid"], "vout": c["vout"]}))
        .collect();
    assert_eq!(coins.len(), 16);
    let (two, one) = coins[1..].split_at(8);
    let payments: Vec<String> = (two.chunks(2).chain(one.chunks(1)))
        .map(|coins| {
            let change = other(&["getrawchangeaddress"]);
            let back = format!("{}.599", coins.len() - 1);
            // Not valid in a shorter branch, which drops it.
            let raw = node.cli(&[
                "createrawtransaction",
                &serde_json::json!(coins).to_string(),
                &format!("{{\"{elsewhere}\":0.4,\"{change}\":{back}}}"),
                &node.height().to_string(),
            ]);
            let raw = node.hex(&["-rpcwallet=other", "signrawtransactionwithwallet", &raw]);
            node.cli(&["sendrawtransaction", &raw]);
            raw
        })
        .collect();
    assert_eq!(payments.len(), 11);
    node.mine(300 - node.height());
    let counts = || {
        let mine: serde_json::Value = other(&["getbalances"]).parse().unwrap();
        (mine["mine"]["trusted"].as_f64().unwrap() * COIN as f64).round() as u64
    };
    let all = COIN + 4 * COIN / 1_000 * 1_599 + 7 * COIN / 1_000 * 599;
    assert_eq!(counts(), all);

    let mut f = Fixture::new(dir.path(), &node);
    let id = f.import(HISTORY_PHRASE, 0);
    f.start_spv();
    f.wait_scanned(id, 300);
    let has = |f: &Fixture, expected: u64, state: &str| {
        let counted = |f: &Fixture| f.session.balances(&id).unwrap().unwrap().total;
        let deadline = Instant::now() + LOAD_WAIT;
        while counted(f) != expected {
            assert!(Instant::now() < deadline, "{state}: {}", counted(f));
            std::thread::sleep(Duration::from_millis(100));
        }
    };
    has(&f, all, "synced");
    f.wait_caught_up();
    f.reopen_after(&node, |_| {
        node.replace_blocks(286, 305, &[&elsewhere]);
    });
    assert_eq!(counts(), COIN);
    f.start_spv();
    f.wait_scanned(id, 305);
    f.wait_caught_up();
    has(&f, COIN, "in the open session");
    let rescan = |f: &Fixture, state: &str| {
        (f.engine)
            .block_on(f.session.rescan(RescanFrom::Height(281)))
            .unwrap();
        let deadline = Instant::now() + LOAD_WAIT;
        while f.session.rescan_progress().unwrap().is_some() {
            assert!(Instant::now() < deadline, "{state}: the scan never ends");
            std::thread::sleep(Duration::from_millis(50));
        }
        f.wait_scanned(id, 305);
        has(f, COIN, state);
        std::thread::sleep(Duration::from_secs(1));
        has(f, COIN, state);
    };
    rescan(&f, "scanned again");
    f.reopen(&node);
    has(&f, COIN, "a restart");
    f.start_spv();
    f.wait_scanned(id, 305);
    f.wait_caught_up();
    rescan(&f, "scanned again after a restart");
    for raw in &payments {
        node.cli(&["sendrawtransaction", raw]);
    }
    node.mine(1);
    f.wait_scanned(id, 306);
    has(&f, all, "mined again");
    assert_eq!(counts(), all);
    f.reopen(&node);
    has(&f, all, "mined again, a restart");
}

/// A wallet opened later has the payments in the chain's blocks and no others, in
/// that session and after the next start.
#[test]
fn a_wallet_opened_later_has_the_payments_of_the_chain() {
    a_wallet_opened_later(false, true, false);
}

/// As before, with nothing stored of the block the wallet was scanned to.
#[test]
fn a_wallet_without_a_scanned_block_has_the_payments_of_the_chain() {
    a_wallet_opened_later(true, true, false);
}

/// Nothing is stored of that block, and the wallet has no payment that shows it.
#[test]
fn a_wallet_without_a_scanned_block_has_a_payment_of_the_chains_last_blocks() {
    a_wallet_opened_later(true, false, false);
}

/// The chain data is gone as well, and the wallet is opened before any of it is
/// there again.
#[test]
fn a_wallet_opened_without_chain_data_has_a_payment_of_the_chains_last_blocks() {
    a_wallet_opened_later(true, false, true);
}

fn a_wallet_opened_later(nothing_stored: bool, had_payments: bool, no_chain_data: bool) {
    let Some(dashd) = std::env::var_os("DASHD_PATH").map(PathBuf::from) else {
        eprintln!("skipped: DASHD_PATH is not set");
        return;
    };
    let dir = dw_testutil::private_tempdir();
    let node_dir = dir.path().join("dashd");
    std::fs::create_dir(&node_dir).unwrap();
    let node = Dashd::start(&dashd, &node_dir);
    node.cli(&["createwallet", "miner"]);
    let to = first_receive_address(HISTORY_PHRASE);
    node.mine(149);
    node.cli(&["createwallet", "payer"]);
    let payer = node.cli(&["-rpcwallet=payer", "getnewaddress"]);
    node.cli(&["-rpcwallet=miner", "sendtoaddress", &payer, "5.0"]);
    node.mine(293 - node.height());
    let elsewhere = node.cli(&["-rpcwallet=miner", "getnewaddress"]);
    let first = if had_payments { &to } else { &elsewhere };
    let in_both = node.pay_locked("payer", first, 0);
    let replaced = node.pay_locked("miner", first, node.height());
    let (before, after) = if had_payments { (2, 2) } else { (0, 1) };
    node.mine(300 - node.height());
    let mut f = Fixture::new(dir.path(), &node);
    let closed = f.import(HISTORY_PHRASE, 0);
    let open = f.import(TIP_PHRASE, 0);
    f.start_spv();
    f.wait_scanned(closed, 300);
    f.wait_scanned(open, 300);
    let confirmed = |f: &Fixture| f.session.balances(&closed).unwrap().unwrap().confirmed;
    assert_eq!(confirmed(&f), before * COIN);
    f.engine.block_on(f.session.unload_wallet(closed)).unwrap();
    f.engine
        .block_on(f.session.set_load_on_startup(closed, false))
        .unwrap();
    let mut paid = String::new();
    f.reopen_after(&node, |data| {
        if nothing_stored {
            let db = rusqlite::Connection::open(data.join("app.sqlite")).unwrap();
            let stored = "DELETE FROM settings_kv WHERE key IN ('scanned_block', 'off_chain')";
            assert!(db.execute(stored, []).unwrap() >= 2);
        }
        if no_chain_data {
            std::fs::remove_dir_all(data.join("spv")).unwrap();
        }
        paid = node.replace_blocks(290, 305, &[&to]);
        let blocks = (290..=305).map(|h: u32| node.cli(&["getblockhash", &h.to_string()]));
        let blocks: Vec<String> = blocks.map(|hash| node.cli(&["getblock", &hash])).collect();
        let mined = |txid: &String| blocks.iter().any(|b| b.contains(txid));
        assert!(mined(&in_both) && !mined(&replaced));
    });
    for start in ["the first", "the next"] {
        if no_chain_data {
            f.engine.block_on(f.session.load_wallet(closed)).unwrap();
        }
        f.start_spv();
        f.wait_scanned(open, 305);
        f.engine.block_on(f.session.load_wallet(closed)).unwrap();
        f.wait_scanned(closed, 305);
        let deadline = Instant::now() + Duration::from_secs(60);
        while confirmed(&f) != after * COIN || !f.holdings(closed).0.contains(&paid) {
            assert!(
                Instant::now() < deadline,
                "{start} start: {} counts, the new payment is there: {}",
                confirmed(&f),
                f.holdings(closed).0.contains(&paid)
            );
            std::thread::sleep(Duration::from_millis(100));
        }
        f.reopen(&node);
    }
}

/// The wallet's store has blocks above the last saved header, and the chain others.
/// The first session with a network compares them, and the next start has the wallet
/// scanned again from below: a payment in the new ones is found.
#[test]
fn a_payment_above_the_last_saved_header_is_found() {
    let Some(dashd) = std::env::var_os("DASHD_PATH").map(PathBuf::from) else {
        eprintln!("skipped: DASHD_PATH is not set");
        return;
    };
    let dir = dw_testutil::private_tempdir();
    let node_dir = dir.path().join("dashd");
    std::fs::create_dir(&node_dir).unwrap();
    let node = Dashd::start(&dashd, &node_dir);
    node.cli(&["createwallet", "miner"]);
    node.mine(295);
    let mut f = Fixture::new(dir.path(), &node);
    let id = f.import(HISTORY_PHRASE, 0);
    f.start_spv();
    f.wait_scanned(id, 295);
    let saved = dir.path().join("saved");
    f.reopen_after(&node, |data| {
        dw_testutil::copy_dir(&data.join("spv"), &saved)
    });
    f.start_spv();
    node.mine(5);
    f.wait_scanned(id, 300);
    f.wait_caught_up();
    let mut paid = String::new();
    f.reopen_after(&node, |data| {
        std::fs::remove_dir_all(data.join("spv")).unwrap();
        dw_testutil::copy_dir(&saved, &data.join("spv"));
        // The payment is in 299, and the saved headers end at 295.
        paid = node.replace_blocks(297, 305, &[&first_receive_address(HISTORY_PHRASE)]);
        let hash = node.cli(&["getblockhash", "299"]);
        assert!(node.cli(&["getblock", &hash]).contains(&paid));
    });
    f.start_spv();
    f.wait_scanned(id, 305);
    assert_eq!(f.holdings(id), (vec![], 0), "not before the next start");
    f.wait_caught_up();
    f.reopen(&node);
    f.start_spv();
    f.wait_scanned(id, 305);
    let deadline = Instant::now() + Duration::from_secs(30);
    while f.holdings(id) != (vec![paid.clone()], COIN) {
        assert!(Instant::now() < deadline, "missing: {:?}", f.holdings(id));
        std::thread::sleep(Duration::from_millis(100));
    }
    f.engine.block_on(f.session.stop_spv()).unwrap();
}

/// A payment that sent everything and was mined while the app was closed is confirmed,
/// and it is at the next start before any connection.
#[test]
fn a_payment_of_everything_mined_while_the_app_was_closed_is_confirmed() {
    let Some(dashd) = std::env::var_os("DASHD_PATH").map(PathBuf::from) else {
        eprintln!("skipped: DASHD_PATH is not set");
        return;
    };
    let dir = dw_testutil::private_tempdir();
    let node_dir = dir.path().join("dashd");
    std::fs::create_dir(&node_dir).unwrap();
    let node = Dashd::start(&dashd, &node_dir);
    node.cli(&["createwallet", "miner"]);
    node.mine(149);
    node.pay(&first_receive_address(HISTORY_PHRASE));
    node.mine(1);
    let mut f = Fixture::new(dir.path(), &node);
    let id = f.import(HISTORY_PHRASE, 0);
    f.start_spv();
    f.wait_scanned(id, node.height());
    f.wait_caught_up();
    let draft = f.session.new_tx_draft(id).unwrap();
    draft
        .set_recipients(vec![dw_engine::Recipient {
            address: node.cli(&["-rpcwallet=miner", "getnewaddress"]),
            amount: COIN,
            subtract_fee_from_amount: true,
            label: None,
            message: None,
        }])
        .unwrap();
    let purpose = dw_vault::GrantPurpose::Spend {
        max_duffs: 2 * COIN,
    };
    let grant = (f.session.vault())
        .authorize(purpose, Some(&id.0), dw_vault::Credential::None)
        .unwrap();
    let prepared = f.engine.block_on(draft.prepare(grant.id)).unwrap();
    let txid = prepared.summary().txid.clone();
    // One peer that relays nothing back leaves the outcome unknown.
    let _ = f.engine.block_on(draft.broadcast(prepared));
    let deadline = Instant::now() + LOAD_WAIT;
    while !node.cli(&["getrawmempool"]).contains(&txid) {
        assert!(Instant::now() < deadline, "the peer never got the payment");
        std::thread::sleep(Duration::from_millis(100));
    }
    let shown = |f: &Fixture| {
        let query = HistoryQuery {
            filter: Default::default(),
            sort: dw_engine::HistorySort::NewestFirst,
            cursor: None,
            limit: 10,
        };
        let page = f
            .engine
            .block_on(f.session.history_page(id, query))
            .unwrap();
        let payment = page.records.into_iter().find(|r| r.txid == txid);
        payment.map(|r| r.status.kind)
    };
    f.reopen_after(&node, |_| node.mine(7));
    assert_eq!(shown(&f), Some(TxStatusKind::Unconfirmed));
    f.start_spv();
    f.wait_scanned(id, node.height());
    let deadline = Instant::now() + LOAD_WAIT;
    while shown(&f) != Some(TxStatusKind::Confirmed) {
        assert!(
            Instant::now() < deadline,
            "never confirmed: {:?}",
            shown(&f)
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    f.wait_caught_up();
    f.reopen(&node);
    assert_eq!(shown(&f), Some(TxStatusKind::Confirmed), "the next start");
    assert_eq!(f.session.balances(&id).unwrap().unwrap().total, 0);
    f.start_spv();
    f.wait_caught_up();
    let becomes = |kind: TxStatusKind| {
        let deadline = Instant::now() + LOAD_WAIT;
        while shown(&f) != Some(kind) {
            assert!(Instant::now() < deadline, "{:?}, not {kind:?}", shown(&f));
            std::thread::sleep(Duration::from_millis(100));
        }
    };
    // The new blocks leave it out, and a later one has it again.
    let replaced = node.height() - 6;
    node.cli(&[
        "invalidateblock",
        &node.cli(&["getblockhash", &replaced.to_string()]),
    ]);
    let to = node.cli(&["-rpcwallet=miner", "getnewaddress"]);
    for _ in 0..9 {
        node.cli(&["generateblock", &to, "[]"]);
    }
    becomes(TxStatusKind::Unconfirmed);
    node.mine(7);
    becomes(TxStatusKind::Confirmed);
    f.engine.block_on(f.session.stop_spv()).unwrap();
}

/// A chain with two payments to [`HISTORY_PHRASE`], mined once for all tests that copy it.
struct SharedChain {
    dir: tempfile::TempDir,
    kept: String,
    spent: String,
}

static CHAIN: Mutex<Weak<SharedChain>> = Mutex::new(Weak::new());

impl SharedChain {
    /// The chain another test holds, or a new one; the last test to drop it deletes it.
    fn get(dashd: &Path) -> Arc<Self> {
        let mut shared = CHAIN.lock().unwrap_or_else(|e| e.into_inner());
        shared.upgrade().unwrap_or_else(|| {
            let chain = Arc::new(Self::mine(dashd));
            *shared = Arc::downgrade(&chain);
            chain
        })
    }

    fn mine(dashd: &Path) -> Self {
        let dir = dw_testutil::private_tempdir();
        let node = Dashd::start_with(dashd, dir.path(), &["-checkblockindex=0"]);
        node.cli(&["createwallet", "miner"]);
        let to = first_receive_address(HISTORY_PHRASE);
        let nobodys = first_receive_address("zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo wrong");
        node.mine(149);
        let (kept, spent) = (node.pay(&to), node.pay(&to));
        while node.height() < 20_000 {
            let blocks = 1_000.min(20_000 - node.height()).to_string();
            node.cli(&["generatetoaddress", &blocks, &nobodys]);
        }
        Self { dir, kept, spent }
    }
}

fn copy_folder(from: &Path, to: &Path) {
    std::fs::create_dir(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_folder(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// The txids and total of the coins a payment from wallet `id` can take.
fn offered(f: &Fixture, id: WalletId) -> (Vec<String>, u64) {
    let filter = CoinFilter {
        include_locked: true,
        fully_mixed_only: false,
        min_confirmations: None,
    };
    let coins = f.engine.block_on(f.session.utxos(id, filter)).unwrap();
    let coins: Vec<_> = coins.into_iter().filter(|c| c.spendable).collect();
    let mut txids: Vec<_> = coins.iter().map(|c| c.outpoint.txid.to_string()).collect();
    txids.sort();
    (txids, coins.iter().map(|c| c.amount).sum())
}

/// A payment the wallet got and one it made were in the replaced block. Out of the blocks,
/// neither counts, each shows once as pending and no coin of theirs is offered; in a block
/// again, both count.
#[test]
fn payments_in_a_replaced_last_block_wait_for_the_new_chain() {
    the_last_block_is_replaced(false, false);
}

/// The new blocks have both payments.
#[test]
fn payments_in_a_replaced_last_block_are_confirmed_by_the_new_chain() {
    the_last_block_is_replaced(true, false);
}

/// As the first, for a wallet that is opened once the sync is through.
#[test]
fn payments_wait_for_the_new_chain_after_a_start() {
    the_last_block_is_replaced(false, true);
}

fn the_last_block_is_replaced(mined_again: bool, opened_later: bool) {
    let Some(dashd) = std::env::var_os("DASHD_PATH").map(PathBuf::from) else {
        eprintln!("skipped: DASHD_PATH is not set");
        return;
    };
    let chain = SharedChain::get(&dashd);
    let dir = dw_testutil::private_tempdir();
    let node_dir = dir.path().join("dashd");
    copy_folder(chain.dir.path(), &node_dir);
    let node = Dashd::start(&dashd, &node_dir);
    node.cli(&["loadwallet", "miner"]);
    let (kept, spent) = (chain.kept.clone(), chain.spent.clone());
    let to = first_receive_address(HISTORY_PHRASE);
    let elsewhere = node.cli(&["-rpcwallet=miner", "getnewaddress"]);
    let empty = |n: u32| {
        for _ in 0..n {
            node.cli(&["generateblock", &elsewhere, "[]"]);
        }
    };
    let got = node.cli(&["-rpcwallet=miner", "sendtoaddress", &to, "1.0"]);
    let (made, change) = spend(&node, HISTORY_PHRASE, &spent);
    node.mine(1);
    let tip = node.height();

    let mut f = Fixture::new(dir.path(), &node);
    let id = f.import(HISTORY_PHRASE, 0);
    let open = f.import(TIP_PHRASE, 0);
    f.start_spv();
    f.wait_scanned(id, tip);
    f.wait_scanned(open, tip);
    f.wait_caught_up();
    // Every row of Activity: a payment that shows twice is there twice.
    let shown = |f: &Fixture| {
        let query = HistoryQuery {
            filter: Default::default(),
            sort: dw_engine::HistorySort::NewestFirst,
            cursor: None,
            limit: 10,
        };
        let page = (f.engine)
            .block_on(f.session.history_page(id, query))
            .unwrap();
        let mut rows: Vec<_> = (page.records.into_iter())
            .map(|r| (r.txid, format!("{:?}", r.status.kind)))
            .collect();
        rows.sort();
        rows
    };
    let rows = |last_two: TxStatusKind| {
        let mut rows: Vec<_> = [&kept, &spent]
            .map(|txid| (txid.clone(), format!("{:?}", TxStatusKind::Confirmed)))
            .into();
        rows.extend([&got, &made].map(|txid| (txid.clone(), format!("{last_two:?}"))));
        rows.sort();
        rows
    };
    let state = |f: &Fixture| {
        let (coins, total) = offered(f, id);
        let balances = f.session.balances(&id).unwrap().unwrap();
        (coins, total, balances.confirmed, balances.total, shown(f))
    };
    let sorted = |mut coins: Vec<String>| {
        coins.sort();
        coins
    };
    let all = 2 * COIN + change;
    let in_blocks = |kind: TxStatusKind| {
        let coins = sorted(vec![kept.clone(), got.clone(), made.clone()]);
        (coins, all, all, all, rows(kind))
    };
    let becomes = |f: &Fixture, expected: &_, what: &str| {
        let deadline = Instant::now() + Duration::from_secs(60);
        while state(f) != *expected {
            assert!(
                Instant::now() < deadline,
                "{what}: {:?}, not {expected:?}",
                state(f)
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    };
    becomes(&f, &in_blocks(TxStatusKind::Confirming), "synced");
    if opened_later {
        f.engine.block_on(f.session.unload_wallet(id)).unwrap();
        (f.engine)
            .block_on(f.session.set_load_on_startup(id, false))
            .unwrap();
    }

    f.reopen_after(&node, |_| {
        node.cli(&["invalidateblock", &node.cli(&["getbestblockhash"])]);
        if mined_again {
            node.mine(2);
        } else {
            empty(2);
        }
        let blocks = [tip, tip + 1].map(|h| node.cli(&["getblockhash", &h.to_string()]));
        for txid in [&got, &made] {
            let mined = |hash: &String| node.cli(&["getblock", hash]).contains(txid);
            assert_eq!(blocks.iter().any(mined), mined_again, "{txid}");
        }
    });
    f.start_spv();
    f.wait_scanned(open, tip + 1);
    if opened_later {
        f.engine.block_on(f.session.load_wallet(id)).unwrap();
    }
    f.wait_scanned(id, tip + 1);
    let after = if mined_again {
        in_blocks(TxStatusKind::Confirming)
    } else {
        let pending = rows(TxStatusKind::Unconfirmed);
        (vec![kept.clone()], COIN, COIN, COIN, pending)
    };
    becomes(&f, &after, "the new chain");
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(state(&f), after, "it stays");

    f.reopen(&node);
    if opened_later {
        f.engine.block_on(f.session.load_wallet(id)).unwrap();
    }
    becomes(&f, &after, "the next start");
    f.start_spv();
    node.mine(7);
    f.wait_scanned(id, tip + 8);
    becomes(&f, &in_blocks(TxStatusKind::Confirmed), "mined");
    f.engine.block_on(f.session.stop_spv()).unwrap();
}
