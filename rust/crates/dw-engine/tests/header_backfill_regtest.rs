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
//! scanned past it gets its payment there at the first start that looks.
//!
//! Runs only with `DASHD_PATH` set to a dashd binary with `dash-cli` next
//! to it (e.g. `~/.rust-dashcore-test/dashcore-23.1.0/bin/dashd`); skipped
//! otherwise.

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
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
    ImportOptions, NetworkSession, NoticeCode, SessionOptions, SpvState, WalletId,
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

    /// Pays one DASH to `to` in a block of its own; returns the txid.
    fn pay(&self, to: &str) -> String {
        let txid = self.cli(&["-rpcwallet=miner", "sendtoaddress", to, "1.0"]);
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
    let wallet = Wallet::from_mnemonic(
        Mnemonic::from_phrase(phrase).unwrap(),
        Network::Regtest,
        WalletAccountCreationOptions::Default,
    )
    .unwrap();
    let info = ManagedWalletInfo::from_wallet(&wallet, 0);
    let account = AccountType::Standard {
        index: 0,
        standard_account_type: StandardAccountType::BIP44Account,
    };
    let pool = (info.accounts.funds_account(&account).unwrap())
        .managed_account_type()
        .address_pools()[0]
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
        let spv = fixture.session.data_dir().join("spv");
        let headers: Vec<_> = (HEADER_START..=ANCHOR).map(|h| node.header(h)).collect();
        fixture.engine.block_on(async {
            let mut storage = PersistentBlockHeaderStorage::open(&spv).await.unwrap();
            storage
                .store_headers_at_height(&headers, HEADER_START)
                .await
                .unwrap();
            storage.persist(&spv).await.unwrap();
        });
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
            .block_on(
                self.engine
                    .open_network(DashNetwork::Regtest, session_options(node)),
            )
            .unwrap();
    }

    fn gap(&self) -> Option<HistoryGap> {
        self.engine
            .block_on(self.session.history_gap(false))
            .unwrap()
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
        std::fs::remove_file(data.join(FILTERS)).unwrap();
        let mut storage = PersistentFilterStorage::open(&spv).await.unwrap();
        for (height, filter) in (2_000..).zip(&filters) {
            storage.store_filter(height, filter).await.unwrap();
        }
        storage.persist(&spv).await.unwrap();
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
