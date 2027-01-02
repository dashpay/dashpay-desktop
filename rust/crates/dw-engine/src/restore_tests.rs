//! A wallet's coins come back from its store in the funds account that
//! derives their address: platform-wallet-storage's rehydrate (key-wallet
//! `restore_utxos`) within the default gaps, the engine's restore
//! (`crate::restore`) past them, through a stored or raised lookahead, a
//! spent coin's stored address or the search window. A replay of their
//! blocks (a rescan, an abandon's rescan, a crash catch-up) counts each once,
//! and the duplicate reconcile after block events stays as the safety net.

use std::sync::Arc;

use dashcore::{Address, BlockHash, OutPoint, Transaction, TxIn, TxOut, Txid};
use key_wallet::Utxo;
use key_wallet::Wallet;
use key_wallet::account::AccountType;
use key_wallet::managed_account::managed_account_trait::ManagedAccountTrait;
use key_wallet::transaction_checking::{BlockInfo, TransactionContext, WalletTransactionChecker};
use key_wallet::wallet::ManagedWalletInfo;
use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;

use crate::session::NetworkSession;
use crate::{DashNetwork, Engine, EngineError, WalletId};

/// A 1.00001 DASH CoinJoin denomination.
const VALUE: u64 = 100_001_000;
const HEIGHT: u32 = 1_000;

const PHRASE: &[u8] =
    b"abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";

/// For tests that make the engine fail for one wallet id: no other test
/// imports it.
const HOOK_PHRASE: &[u8] =
    b"legal winner thank year wave sausage worth useful legal winner thank yellow";

/// As [`HOOK_PHRASE`], for the test whose marker cannot be read at open.
const MARKER_READ_PHRASE: &[u8] =
    b"jelly better achieve collect unaware mountain thought cargo oxygen act hood bridge";

struct Silent;

impl crate::EventSink for Silent {
    fn emit(&self, _: crate::EngineEvent) {}
}

fn cj() -> AccountType {
    AccountType::CoinJoin { index: 0 }
}

fn bip44() -> AccountType {
    AccountType::Standard {
        index: 0,
        standard_account_type: key_wallet::account::StandardAccountType::BIP44Account,
    }
}

/// Unreachable SPV peer, DAPI and quorum service: no network.
fn offline() -> crate::SessionOptions {
    crate::SessionOptions {
        dapi_addresses: vec!["http://127.0.0.1:1".into()],
        quorum_url: Some("http://127.0.0.1:1".into()),
        spv_peers: vec!["127.0.0.1:1".into()],
        ..Default::default()
    }
}

/// A real engine on `data_root` and its offline regtest session.
fn open_engine(data_root: std::path::PathBuf) -> (Engine, Arc<NetworkSession>) {
    open_engine_with(data_root, offline())
}

fn open_engine_with(
    data_root: std::path::PathBuf,
    options: crate::SessionOptions,
) -> (Engine, Arc<NetworkSession>) {
    open_engine_heard(data_root, options, Arc::new(Silent))
}

fn open_engine_heard(
    data_root: std::path::PathBuf,
    options: crate::SessionOptions,
    sink: Arc<dyn crate::EventSink>,
) -> (Engine, Arc<NetworkSession>) {
    use crate::EngineConfig;
    use dw_vault::{KdfParams, KdfPolicy, MemoryOsStore, VaultConfig};
    let engine = Engine::new(
        EngineConfig {
            data_root,
            worker_threads: Some(2),
            vault: VaultConfig {
                kdf: KdfPolicy::Fixed(KdfParams::TEST),
                os_store: Arc::new(MemoryOsStore::new()),
                ..Default::default()
            },
        },
        sink,
    )
    .unwrap();
    let session = engine
        .block_on(engine.open_network(DashNetwork::Regtest, options))
        .unwrap();
    (engine, session)
}

/// A real engine and offline regtest session with one imported wallet.
fn engine_wallet() -> (tempfile::TempDir, Engine, Arc<NetworkSession>, WalletId) {
    use crate::ImportOptions;
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    engine
        .block_on(session.vault_op(|v| v.create(None)))
        .unwrap();
    let id = engine
        .block_on(session.import_wallet(
            zeroize::Zeroizing::new(PHRASE.to_vec()),
            zeroize::Zeroizing::new(Vec::new()),
            ImportOptions {
                birth_height: Some(0),
                ..Default::default()
            },
        ))
        .unwrap();
    (dir, engine, session, id)
}

/// The CoinJoin account's external address at `index`, derived on a copy of
/// its pool (the wallet's own pool is left as it is).
fn coinjoin_address(wallet: &Wallet, info: &ManagedWalletInfo, index: u32) -> Address {
    coinjoin_pool_address(wallet, info, 0, index)
}

fn coinjoin_pool_address(
    wallet: &Wallet,
    info: &ManagedWalletInfo,
    pool_index: usize,
    index: u32,
) -> Address {
    let mut pool = (info.accounts.funds_account(&cj()).unwrap())
        .managed_account_type()
        .address_pools()[pool_index]
        .clone();
    let have = pool.highest_generated().unwrap_or(0);
    if index > have {
        pool.generate_addresses(index - have, &wallet.key_source_for_account(cj()))
            .unwrap();
    }
    pool.address_at_index(index).unwrap()
}

/// The CoinJoin addresses at `indexes`, from wallet `id` as the session holds it.
fn coinjoin_addresses(
    engine: &Engine,
    session: &NetworkSession,
    id: WalletId,
    indexes: &[u32],
) -> Vec<Address> {
    engine.block_on(async {
        let manager = session.manager().unwrap();
        let wm = manager.wallet_manager_arc();
        let wm = wm.read().await;
        let wallet = wm.get_wallet(&id.0).unwrap();
        let info = &wm.get_wallet_info(&id.0).unwrap().core_wallet;
        (indexes.iter())
            .map(|i| coinjoin_address(wallet, info, *i))
            .collect()
    })
}

fn pays(n: u8, to: &Address) -> Transaction {
    Transaction {
        version: 2,
        lock_time: 0,
        input: vec![TxIn {
            previous_output: OutPoint::new(Txid::from_byte_array([n; 32]), 0),
            ..Default::default()
        }],
        output: vec![TxOut {
            value: VALUE,
            script_pubkey: to.script_pubkey(),
        }],
        special_transaction_payload: None,
    }
}

fn confirmed_coin(tx: &Transaction, to: &Address) -> Utxo {
    let mut coin = Utxo::new(
        OutPoint::new(tx.txid(), 0),
        tx.output[0].clone(),
        to.clone(),
        HEIGHT,
        false,
    );
    coin.is_confirmed = true;
    coin
}

/// Writes `unspent` and `spent` to wallet `id`'s store as SPV would: no pool
/// row for any of their addresses (the persister never writes the rows of
/// addresses SPV derives).
fn store_coins(session: &NetworkSession, id: WalletId, unspent: Vec<Utxo>, spent: Vec<Utxo>) {
    use platform_wallet::changeset::{
        CoreChangeSet, PlatformWalletChangeSet, PlatformWalletPersistence,
    };
    let live = session.live().unwrap();
    let mut new_utxos = unspent;
    new_utxos.extend(spent.iter().cloned());
    let core = CoreChangeSet {
        new_utxos,
        spent_utxos: spent,
        last_processed_height: Some(HEIGHT + 300),
        synced_height: Some(HEIGHT + 300),
        ..Default::default()
    };
    live.persister
        .store(
            id.0,
            PlatformWalletChangeSet {
                core: Some(core),
                ..Default::default()
            },
        )
        .unwrap();
    live.persister.flush(id.0).unwrap();
}

/// Closes the network and opens it again, offline: the wallet is loaded
/// from its store.
fn reopen(engine: &Engine, session: Arc<NetworkSession>) -> Arc<NetworkSession> {
    drop(session);
    assert!(
        engine
            .block_on(engine.close_network(DashNetwork::Regtest))
            .unwrap()
    );
    engine
        .block_on(engine.open_network(DashNetwork::Regtest, offline()))
        .unwrap()
}

fn holders(info: &ManagedWalletInfo, outpoint: &OutPoint) -> Vec<AccountType> {
    (info.accounts.all_funding_accounts().into_iter())
        .filter(|a| a.utxos.contains_key(outpoint))
        .map(|a| a.managed_account_type().to_account_type())
        .collect()
}

/// Whether `account` can sign for `address`: a build that selects the coin
/// finds its derivation path there.
fn derives(info: &ManagedWalletInfo, account: &AccountType, address: &Address) -> bool {
    (info.accounts.funds_account(account)).is_some_and(|a| {
        a.managed_account_type()
            .get_address_derivation_path(address)
            .is_some()
    })
}

/// Replays `txs` in a block, as a rescan, an abandon's rescan or a crash
/// catch-up does, then reads the wallet into the hub.
fn replay(engine: &Engine, session: &NetworkSession, id: WalletId, txs: &[Transaction]) {
    replay_at(engine, session, id, txs, HEIGHT);
}

/// [`replay`] in a block at `height`.
fn replay_at(
    engine: &Engine,
    session: &NetworkSession,
    id: WalletId,
    txs: &[Transaction],
    height: u32,
) {
    engine.block_on(async {
        let manager = session.manager().unwrap();
        {
            let wm = manager.wallet_manager_arc();
            let mut wm = wm.write().await;
            let (wallet, info) = wm.get_wallet_and_info_mut(&id.0).unwrap();
            let mut wallet = wallet.clone();
            let info = &mut info.core_wallet;
            for tx in txs {
                let context = TransactionContext::InChainLockedBlock(BlockInfo::new(
                    height,
                    BlockHash::from_byte_array([1; 32]),
                    1_793_598_712,
                ));
                info.check_core_transaction(tx, context, &mut wallet, true, true)
                    .await;
            }
            info.update_balance();
        }
        session.refresh_wallet_state(&manager, id).await;
    });
}

/// Checks wallet `id`'s coins: each `(outpoint, address)` held once, by
/// `account`, which signs for it; the wallet and the hub count `total`.
fn assert_coins(
    engine: &Engine,
    session: &NetworkSession,
    id: WalletId,
    coins: &[(OutPoint, Address)],
    account: AccountType,
    total: u64,
) {
    engine.block_on(async {
        let manager = session.manager().unwrap();
        let wm = manager.wallet_manager_arc();
        let wm = wm.read().await;
        let info = &wm.get_wallet_info(&id.0).unwrap().core_wallet;
        for (outpoint, address) in coins {
            assert_eq!(holders(info, outpoint), [account], "{address}");
            assert!(derives(info, &account, address), "{address} is signable");
        }
        assert_eq!(info.balance.total(), total);
    });
    assert_eq!(
        session.hub.wallet_state(&id).unwrap().balance.total(),
        total
    );
}

/// A CoinJoin coin past index 99, stored with no pool row next to the spent
/// coin whose address made SPV derive that far, comes back in CoinJoin on a
/// session reopen; replaying both blocks counts it once.
#[test]
fn a_reopened_session_restores_a_coinjoin_coin_past_99_and_a_replay_counts_it_once() {
    let (_dir, engine, session, id) = engine_wallet();
    let addrs = coinjoin_addresses(&engine, &session, id, &[60, 150]);
    let (anchor, deep) = (pays(1, &addrs[0]), pays(2, &addrs[1]));
    store_coins(
        &session,
        id,
        vec![confirmed_coin(&deep, &addrs[1])],
        vec![confirmed_coin(&anchor, &addrs[0])],
    );

    let session = reopen(&engine, session);

    let coin = [(OutPoint::new(deep.txid(), 0), addrs[1].clone())];
    assert_coins(&engine, &session, id, &coin, cj(), VALUE);
    replay(&engine, &session, id, &[deep]);
    assert_coins(&engine, &session, id, &coin, cj(), VALUE);
}

/// A restored wallet finds CoinJoin coins at index 100 and past it, on both
/// chains, and so does the same wallet reopened. The default gap derives
/// only through index 99, so those keys are outside it until the import and
/// the load widen the account.
#[test]
fn an_imported_and_reopened_wallet_finds_coinjoin_coins_at_index_100_and_beyond() {
    let (_dir, engine, session, id) = engine_wallet();
    let external = coinjoin_addresses(&engine, &session, id, &[100, 240]);
    let internal = engine.block_on(async {
        let manager = session.manager().unwrap();
        let wm = manager.wallet_manager_arc();
        let wm = wm.read().await;
        let wallet = wm.get_wallet(&id.0).unwrap();
        let info = &wm.get_wallet_info(&id.0).unwrap().core_wallet;
        coinjoin_pool_address(wallet, info, 1, 100)
    });
    let txs = [
        pays(1, &external[0]),
        pays(2, &external[1]),
        pays(3, &internal),
    ];
    replay(&engine, &session, id, &txs);
    let coins = [
        (OutPoint::new(txs[0].txid(), 0), external[0].clone()),
        (OutPoint::new(txs[1].txid(), 0), external[1].clone()),
        (OutPoint::new(txs[2].txid(), 0), internal.clone()),
    ];
    assert_coins(&engine, &session, id, &coins, cj(), 3 * VALUE);

    let session = reopen(&engine, session);
    let further = coinjoin_addresses(&engine, &session, id, &[400]).remove(0);
    let later = pays(4, &further);
    replay(&engine, &session, id, std::slice::from_ref(&later));
    assert_coins(
        &engine,
        &session,
        id,
        &[(OutPoint::new(later.txid(), 0), further)],
        cj(),
        VALUE,
    );
}

/// An offline regtest session without Platform, whose SPV client can run.
fn open_spv_engine(data_root: std::path::PathBuf) -> (Engine, Arc<NetworkSession>) {
    open_engine_with(
        data_root,
        crate::SessionOptions {
            no_platform: true,
            ..offline()
        },
    )
}

fn create_vault(engine: &Engine, session: &Arc<NetworkSession>) {
    engine
        .block_on(session.vault_op(|v| v.create(None)))
        .unwrap();
}

fn import_from_genesis(engine: &Engine, session: &Arc<NetworkSession>) -> WalletId {
    engine
        .block_on(session.import_wallet(
            zeroize::Zeroizing::new(PHRASE.to_vec()),
            zeroize::Zeroizing::new(Vec::new()),
            crate::ImportOptions {
                birth_height: Some(0),
                ..Default::default()
            },
        ))
        .unwrap()
}

fn start_offline_spv(engine: &Engine, session: &Arc<NetworkSession>) {
    engine.block_on(session.start_spv_unreachable()).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while session.spv_state().unwrap() != crate::SpvState::Running {
        assert!(std::time::Instant::now() < deadline, "SPV did not start");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// The BIP158 filter of a block holding `tx` alone, and the block's hash.
fn block_filter(nonce: u32, tx: &Transaction) -> (BlockHash, dashcore::bip158::BlockFilter) {
    let block = dashcore::Block {
        header: dashcore::block::Header {
            version: dashcore::block::Version::ONE,
            prev_blockhash: BlockHash::all_zeros(),
            merkle_root: dashcore::TxMerkleNode::all_zeros(),
            time: 1_793_598_712,
            bits: dashcore::CompactTarget::from_consensus(0x207f_ffff),
            nonce,
        },
        txdata: vec![tx.clone()],
    };
    let mut raw = Vec::new();
    let mut writer = dashcore::bip158::BlockFilterWriter::new(&mut raw, &block);
    writer.add_output_scripts();
    writer.finish().unwrap();
    (block.block_hash(), dashcore::bip158::BlockFilter::new(&raw))
}

/// Whether SPV, querying with `scripts`, downloads the block of `filter`.
fn matches_filter(
    (hash, filter): &(BlockHash, dashcore::bip158::BlockFilter),
    scripts: &[dashcore::ScriptBuf],
) -> bool {
    let mut query = dashcore::bip158::FilterQuery::new();
    for script in scripts {
        query.push(script.as_bytes());
    }
    filter.match_any(hash, &query).unwrap()
}

/// What wallet `id` gives SPV to match filters with.
fn scan_scripts(
    engine: &Engine,
    session: &NetworkSession,
    id: WalletId,
) -> Vec<dashcore::ScriptBuf> {
    engine.block_on(async {
        let manager = session.manager().unwrap();
        let wm = manager.wallet_manager_arc();
        let wm = wm.read().await;
        (wm.get_wallet_info(&id.0).unwrap().core_wallet).scan_script_pubkeys()
    })
}

fn synced_height(engine: &Engine, session: &NetworkSession, id: WalletId) -> u32 {
    engine.block_on(async {
        let manager = session.manager().unwrap();
        let wm = manager.wallet_manager_arc();
        let wm = wm.read().await;
        (wm.get_wallet_info(&id.0).unwrap().core_wallet).synced_height()
    })
}

/// A batch SPV commits up to `height` for wallet `id`.
fn commit_batch(engine: &Engine, session: &NetworkSession, id: WalletId, height: u32) {
    use platform_wallet::key_wallet_manager::WalletInterface;
    engine.block_on(async {
        let manager = session.manager().unwrap();
        let wm = manager.wallet_manager_arc();
        let mut wm = wm.write().await;
        wm.update_wallet_synced_height(&id.0, height);
        wm.update_wallet_last_processed_height(&id.0, height);
    });
}

/// Puts wallet `id`'s CoinJoin account back to the pools a fresh wallet
/// publishes: gap 100, indexes 0 to 99.
fn narrow_coinjoin(engine: &Engine, session: &NetworkSession, id: WalletId) {
    engine.block_on(async {
        let manager = session.manager().unwrap();
        let wm = manager.wallet_manager_arc();
        let mut wm = wm.write().await;
        let (wallet, info) = wm.get_wallet_and_info_mut(&id.0).unwrap();
        let fresh = key_wallet::managed_account::ManagedCoreFundsAccount::from_account(
            wallet.accounts.account_of_type(cj()).unwrap(),
        )
        .unwrap();
        let accounts = &mut info.core_wallet.accounts.coinjoin_accounts;
        *accounts.get_mut(&0).unwrap() = fresh;
    });
    assert_eq!(gap(engine, session, id, cj()), 100);
}

/// The filters of two blocks paying CoinJoin index 100, on the receive and
/// on the change chain, of the wallet of `PHRASE`.
fn filters_past_99() -> [(BlockHash, dashcore::bip158::BlockFilter); 2] {
    let mnemonic =
        key_wallet::mnemonic::Mnemonic::from_phrase(std::str::from_utf8(PHRASE).unwrap()).unwrap();
    let wallet = Wallet::from_mnemonic(
        mnemonic,
        dashcore::Network::Regtest,
        key_wallet::wallet::initialization::WalletAccountCreationOptions::Default,
    )
    .unwrap();
    let info = ManagedWalletInfo::from_wallet(&wallet, 0);
    [0, 1].map(|pool| {
        let to = coinjoin_pool_address(&wallet, &info, pool, 100);
        block_filter(pool as u32, &pays(20 + pool as u8, &to))
    })
}

/// The public rescan widens a CoinJoin pool left at the default gap before
/// it rewinds: the filters of blocks paying index 100, on either chain, then
/// match the scan's scripts, and the coins they deliver are counted.
#[test]
fn a_public_rescan_matches_filters_paying_coinjoin_index_100() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_spv_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = import_from_genesis(&engine, &session);
    start_offline_spv(&engine, &session);
    let (external, internal) = engine.block_on(async {
        let manager = session.manager().unwrap();
        let wm = manager.wallet_manager_arc();
        let wm = wm.read().await;
        let wallet = wm.get_wallet(&id.0).unwrap();
        let info = &wm.get_wallet_info(&id.0).unwrap().core_wallet;
        (
            coinjoin_pool_address(wallet, info, 0, 100),
            coinjoin_pool_address(wallet, info, 1, 100),
        )
    });
    narrow_coinjoin(&engine, &session, id);
    commit_batch(&engine, &session, id, HEIGHT + 100);
    let txs = [pays(11, &external), pays(12, &internal)];
    let filters = [block_filter(11, &txs[0]), block_filter(12, &txs[1])];
    let before = scan_scripts(&engine, &session, id);
    assert!(filters.iter().all(|f| !matches_filter(f, &before)));

    engine
        .block_on(session.rescan(crate::RescanFrom::Genesis))
        .unwrap();

    assert_eq!(synced_height(&engine, &session, id), 0);
    let after = scan_scripts(&engine, &session, id);
    assert!(filters.iter().all(|f| matches_filter(f, &after)));
    replay(&engine, &session, id, &txs);
    assert_coins(
        &engine,
        &session,
        id,
        &[
            (OutPoint::new(txs[0].txid(), 0), external),
            (OutPoint::new(txs[1].txid(), 0), internal),
        ],
        cj(),
        2 * VALUE,
    );
}

/// platform-wallet publishes an imported wallet to SPV with the default
/// CoinJoin gap. A batch SPV commits before the import widens it matched
/// the narrow pools, so the import rewinds the wallet to its birth, with a
/// replay record, and the next scan matches index 100.
#[test]
fn an_import_rescans_a_batch_spv_committed_before_the_coinjoin_gap_was_widened() {
    use platform_wallet::key_wallet_manager::WalletInterface;
    use std::sync::atomic::{AtomicBool, Ordering};
    let filters = filters_past_99();
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_spv_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let matched_when_published = Arc::new(AtomicBool::new(true));
    {
        let live = session.live().unwrap();
        let wm = live.manager.wallet_manager_arc();
        let matched = Arc::clone(&matched_when_published);
        let filters = filters.clone();
        *live.store.on_register.lock().unwrap() = Some(Box::new(move |wallet| {
            let mut wm = wm.try_write().expect("registered, the manager unlocked");
            let scripts = (wm.get_wallet_info(&wallet).unwrap().core_wallet).scan_script_pubkeys();
            matched.store(
                filters.iter().any(|f| matches_filter(f, &scripts)),
                Ordering::SeqCst,
            );
            wm.update_wallet_synced_height(&wallet, HEIGHT);
            wm.update_wallet_last_processed_height(&wallet, HEIGHT);
        }));
    }

    let id = import_from_genesis(&engine, &session);

    assert!(!matched_when_published.load(Ordering::SeqCst));
    assert_eq!(synced_height(&engine, &session, id), 0);
    let scripts = scan_scripts(&engine, &session, id);
    assert!(filters.iter().all(|f| matches_filter(f, &scripts)));
    let record = engine
        .block_on(session.live().unwrap().replay.get(id))
        .unwrap()
        .unwrap();
    assert_eq!((record.reached, record.target), (0, HEIGHT));
}

/// The same for a wallet opened again: `load_from_persistor` publishes it
/// with the default CoinJoin gap, and a batch SPV commits before the load
/// widens it is rescanned from the checkpoint the wallet was loaded with.
#[test]
fn a_load_rescans_a_batch_spv_committed_before_the_coinjoin_gap_was_widened() {
    let filters = filters_past_99();
    let (_dir, engine, session, id) = engine_wallet();
    engine.block_on(session.unload_wallet(id)).unwrap();
    let live = session.live().unwrap();
    live.store.set_unloaded(id.0, false);
    engine.block_on(live.manager.load_from_persistor()).unwrap();
    let loaded_at = live.store.loaded_checkpoint(&id.0).unwrap();
    assert_eq!(synced_height(&engine, &session, id), loaded_at);
    narrow_coinjoin(&engine, &session, id);
    commit_batch(&engine, &session, id, loaded_at + 50);
    let before = scan_scripts(&engine, &session, id);
    assert!(filters.iter().all(|f| !matches_filter(f, &before)));

    engine
        .block_on(session.restore_loaded_wallet(&live.manager, id))
        .unwrap();

    assert_eq!(synced_height(&engine, &session, id), loaded_at);
    let after = scan_scripts(&engine, &session, id);
    assert!(filters.iter().all(|f| matches_filter(f, &after)));
    let record = engine.block_on(live.replay.get(id)).unwrap().unwrap();
    assert_eq!((record.reached, record.target), (loaded_at, loaded_at + 50));
}

/// A rescan waits for an unload in flight, then widens and rewinds the
/// wallets still open.
#[test]
fn a_rescan_waits_for_an_unload_and_widens_the_wallets_left() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_spv_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let w1 = engine
        .block_on(session.create_wallet(12))
        .unwrap()
        .wallet_id;
    let w2 = engine
        .block_on(session.create_wallet(12))
        .unwrap()
        .wallet_id;
    start_offline_spv(&engine, &session);
    narrow_coinjoin(&engine, &session, w2);

    let pause = Arc::new(crate::coins::TestPause::default());
    *session.hub.pause_unload.lock().unwrap() = Some(Arc::clone(&pause));
    engine.block_on(async {
        let unload = {
            let s = Arc::clone(&session);
            session.rt.spawn(async move { s.unload_wallet(w1).await })
        };
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(60);
        while !pause.reached.load(std::sync::atomic::Ordering::SeqCst) {
            assert!(tokio::time::Instant::now() < deadline, "the unload began");
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        let rescan = {
            let s = Arc::clone(&session);
            (session.rt).spawn(async move { s.rescan(crate::RescanFrom::Genesis).await })
        };
        while session.wallet_lifecycle.waiting() == 0 {
            assert!(
                tokio::time::Instant::now() < deadline,
                "the rescan waits for the unload"
            );
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        pause.release.notify_one();
        unload.await.unwrap().unwrap();
        rescan.await.unwrap().unwrap();
    });
    assert!(
        engine
            .block_on(session.manager().unwrap().get_wallet(&w1.0))
            .is_none()
    );
    assert_eq!(
        gap(&engine, &session, w2, cj()),
        crate::keys::COINJOIN_SCAN_GAP
    );
}

/// The same through `unload_wallet` and `load_wallet`.
#[test]
fn a_reloaded_wallet_restores_coinjoin_coins_past_99_and_a_replay_counts_them_once() {
    let (_dir, engine, session, id) = engine_wallet();
    let addrs = coinjoin_addresses(&engine, &session, id, &[60, 150, 240]);
    let txs: Vec<Transaction> = (addrs.iter().enumerate())
        .map(|(n, a)| pays(n as u8 + 1, a))
        .collect();
    store_coins(
        &session,
        id,
        (txs.iter().zip(&addrs))
            .map(|(tx, a)| confirmed_coin(tx, a))
            .collect(),
        Vec::new(),
    );
    engine.block_on(session.unload_wallet(id)).unwrap();

    engine.block_on(session.load_wallet(id)).unwrap();

    let coins: Vec<(OutPoint, Address)> = (txs.iter().zip(&addrs))
        .map(|(tx, a)| (OutPoint::new(tx.txid(), 0), a.clone()))
        .collect();
    assert_coins(&engine, &session, id, &coins, cj(), 3 * VALUE);
    replay(&engine, &session, id, &txs);
    assert_coins(&engine, &session, id, &coins, cj(), 3 * VALUE);
}

/// A coin only a stored lookahead's gap reaches (CoinJoin index 500, with no
/// used address below it) is restored into CoinJoin once the lookahead
/// applies, so a replay with that gap counts it once.
#[test]
fn a_stored_lookahead_restores_a_coin_only_its_gap_reaches() {
    let (_dir, engine, session, id) = engine_wallet();
    assert!(!session.wallet_info(&id).unwrap().raised_lookahead);
    engine.block_on(session.store_lookahead(id, crate::keys::MAX_LOOKAHEAD));
    assert!(!session.wallet_info(&id).unwrap().raised_lookahead);
    let to = coinjoin_addresses(&engine, &session, id, &[500]).remove(0);
    let tx = pays(1, &to);
    store_coins(&session, id, vec![confirmed_coin(&tx, &to)], Vec::new());

    let session = reopen(&engine, session);

    let coin = [(OutPoint::new(tx.txid(), 0), to)];
    assert_coins(&engine, &session, id, &coin, cj(), VALUE);
    replay(&engine, &session, id, &[tx]);
    assert_coins(&engine, &session, id, &coin, cj(), VALUE);
}

/// A coin no account reaches within its gap (CoinJoin index 5,000, nothing
/// used below it) stays in the first funds account, counted once, and a
/// replay of its block reaches it no further.
#[test]
fn a_coin_no_gap_reaches_stays_counted_once_through_a_replay() {
    let (_dir, engine, session, id) = engine_wallet();
    let to = coinjoin_addresses(&engine, &session, id, &[5_000]).remove(0);
    let tx = pays(1, &to);
    store_coins(&session, id, vec![confirmed_coin(&tx, &to)], Vec::new());

    let session = reopen(&engine, session);
    replay(&engine, &session, id, std::slice::from_ref(&tx));

    engine.block_on(async {
        let manager = session.manager().unwrap();
        let wm = manager.wallet_manager_arc();
        let wm = wm.read().await;
        let info = &wm.get_wallet_info(&id.0).unwrap().core_wallet;
        assert_eq!(holders(info, &OutPoint::new(tx.txid(), 0)), [bip44()]);
        assert_eq!(info.balance.total(), VALUE);
    });
    assert_eq!(
        session.hub.wallet_state(&id).unwrap().balance.total(),
        VALUE
    );
}

/// Copies directory `from` into `to` with private modes (0700 dirs, 0600
/// files), as the storage permission check wants under any umask.
fn copy_private(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(to, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let dest = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_private(&entry.path(), &dest);
        } else {
            std::fs::copy(entry.path(), &dest).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o600)).unwrap();
            }
        }
    }
}

/// The data root dw 0.1.0 (v0.1.0, 67b6dd4b) wrote for [`PHRASE`] and then
/// reloaded itself: CoinJoin pool rows 0..99 only, a spent coin at CoinJoin
/// index 60, an unspent one at CoinJoin index 150 (no pool row) and one at
/// BIP44 index 0 (`tests/fixtures/README.md`). It loads with no migration:
/// the coin past 99 in CoinJoin, signable from there, each coin counted once
/// before and after a replay of their blocks.
#[test]
fn a_0_1_0_store_loads_its_coinjoin_coin_past_99_into_coinjoin() {
    let dir = dw_testutil::private_tempdir();
    let fixture =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v0_1_0-regtest");
    copy_private(&fixture, &dir.path().join("data"));
    let (engine, session) = open_engine(dir.path().join("data"));
    let id: WalletId = "0ff35f248c69653efce8336ce14b78e29cd3bbaf4162c42246259850af2c2add"
        .parse()
        .unwrap();

    let (deep_addr, bip_addr) = engine.block_on(async {
        let manager = session.manager().unwrap();
        let wm = manager.wallet_manager_arc();
        let wm = wm.read().await;
        let wallet = wm.get_wallet(&id.0).unwrap();
        let info = &wm.get_wallet_info(&id.0).unwrap().core_wallet;
        let bip = (info.accounts.funds_account(&bip44()).unwrap())
            .managed_account_type()
            .address_pools()[0]
            .address_at_index(0)
            .unwrap();
        // The spent coin's address stays used: never handed out again.
        let spent = coinjoin_address(wallet, info, 60);
        let pools = info
            .accounts
            .funds_account(&cj())
            .unwrap()
            .managed_account_type();
        assert!(
            (pools.address_pools().iter())
                .any(|p| p.address_info(&spent).is_some_and(|a| a.is_used())),
            "CoinJoin 60 is used"
        );
        (coinjoin_address(wallet, info, 150), bip)
    });
    let (deep, bip) = (pays(2, &deep_addr), pays(3, &bip_addr));
    let check = |session: &NetworkSession| {
        assert_coins(
            &engine,
            session,
            id,
            &[(OutPoint::new(deep.txid(), 0), deep_addr.clone())],
            cj(),
            2 * VALUE,
        );
        assert_coins(
            &engine,
            session,
            id,
            &[(OutPoint::new(bip.txid(), 0), bip_addr.clone())],
            bip44(),
            2 * VALUE,
        );
    };
    check(&session);
    replay(&engine, &session, id, &[deep.clone(), bip.clone()]);
    check(&session);
}

/// The same through `unload_wallet` and `load_wallet`: opening a closed
/// wallet applies its stored lookahead too.
#[test]
fn a_reloaded_wallet_with_a_stored_lookahead_restores_a_coin_only_its_gap_reaches() {
    let (_dir, engine, session, id) = engine_wallet();
    engine.block_on(session.store_lookahead(id, crate::keys::MAX_LOOKAHEAD));
    let to = coinjoin_addresses(&engine, &session, id, &[500]).remove(0);
    let tx = pays(1, &to);
    store_coins(&session, id, vec![confirmed_coin(&tx, &to)], Vec::new());
    engine.block_on(session.unload_wallet(id)).unwrap();

    engine.block_on(session.load_wallet(id)).unwrap();

    let coin = [(OutPoint::new(tx.txid(), 0), to)];
    assert_coins(&engine, &session, id, &coin, cj(), VALUE);
    replay(&engine, &session, id, &[tx]);
    assert_coins(&engine, &session, id, &coin, cj(), VALUE);
}

/// A lookahead raised while the wallet is open, as the CoinJoin recovery
/// scan raises it before its rescan, restores a coin the load left outside
/// its account (CoinJoin index 1,500: past the default gap and the search
/// window past it) into CoinJoin, so the replay counts it once.
#[test]
fn a_lookahead_raised_after_the_load_restores_a_coin_before_its_replay() {
    let (_dir, engine, session, id) = engine_wallet();
    engine.block_on(session.store_lookahead(id, 30));
    let to = coinjoin_addresses(&engine, &session, id, &[1_500]).remove(0);
    let tx = pays(1, &to);
    store_coins(&session, id, vec![confirmed_coin(&tx, &to)], Vec::new());
    let session = reopen(&engine, session);
    let outpoint = OutPoint::new(tx.txid(), 0);
    engine.block_on(async {
        let manager = session.manager().unwrap();
        let wm = manager.wallet_manager_arc();
        let wm = wm.read().await;
        let info = &wm.get_wallet_info(&id.0).unwrap().core_wallet;
        assert_eq!(
            holders(info, &outpoint),
            [bip44()],
            "out of the default gap and the search"
        );
    });

    raise(&engine, &session, id);

    let coin = [(outpoint, to)];
    assert_coins(&engine, &session, id, &coin, cj(), VALUE);
    replay(&engine, &session, id, &[tx]);
    assert_coins(&engine, &session, id, &coin, cj(), VALUE);
}

/// The CoinJoin recovery scan's raise before its rescan
/// ([`NetworkSession::raise_for_recovery`]): wallet `id`'s lookahead to the
/// most, then the hub reads the wallet.
fn recover(engine: &Engine, session: &NetworkSession, id: WalletId) -> Result<(), EngineError> {
    engine.block_on(async {
        let manager = session.manager().unwrap();
        session.raise_for_recovery(&manager, id).await
    })
}

/// [`recover`], which must succeed.
fn raise(engine: &Engine, session: &NetworkSession, id: WalletId) {
    recover(engine, session, id).unwrap();
}

/// [`recover`] with its restore failing ([`crate::restore::FAIL_RESTORE`]).
fn recover_failing_restore(
    engine: &Engine,
    session: &NetworkSession,
    id: WalletId,
) -> Result<(), EngineError> {
    engine.block_on(crate::restore::FAIL_RESTORE.scope((), async {
        let manager = session.manager().unwrap();
        session.raise_for_recovery(&manager, id).await
    }))
}

/// Adds BIP44 account 1 to wallet `id`'s managed accounts only: the wallet
/// has no such account, so raising its lookahead fails, between BIP44 0 and
/// CoinJoin 0, which are raised.
fn insert_unraisable_account(engine: &Engine, session: &NetworkSession, id: WalletId) {
    use key_wallet::bip32::{ExtendedPrivKey, ExtendedPubKey};
    let master = ExtendedPrivKey::new_master(dashcore::Network::Regtest, &[9; 64]).unwrap();
    let managed =
        key_wallet::managed_account::ManagedCoreFundsAccount::from_account(&key_wallet::Account {
            parent_wallet_id: Some(id.0),
            account_type: AccountType::Standard {
                index: 1,
                standard_account_type: key_wallet::account::StandardAccountType::BIP44Account,
            },
            network: dashcore::Network::Regtest,
            account_xpub: ExtendedPubKey::from_priv(&master),
            is_watch_only: true,
        })
        .unwrap();
    engine.block_on(async {
        let manager = session.manager().unwrap();
        let wm = manager.wallet_manager_arc();
        let mut wm = wm.write().await;
        let (_, info) = wm.get_wallet_and_info_mut(&id.0).unwrap();
        (info.core_wallet.accounts)
            .insert_funds_bearing_account(managed)
            .unwrap();
    });
}

/// Moves `outpoint` from CoinJoin to BIP44 in the managed wallet, where a
/// load that missed its address leaves it.
fn misplace(engine: &Engine, session: &NetworkSession, id: WalletId, outpoint: &OutPoint) {
    engine.block_on(async {
        let manager = session.manager().unwrap();
        let wm = manager.wallet_manager_arc();
        let mut wm = wm.write().await;
        let info = &mut wm.get_wallet_and_info_mut(&id.0).unwrap().1.core_wallet;
        let utxo = (info.accounts.funds_account_mut(&cj()).unwrap())
            .utxos
            .remove(outpoint)
            .unwrap();
        (info.accounts.funds_account_mut(&bip44()).unwrap())
            .utxos
            .insert(*outpoint, utxo);
        info.update_balance();
        assert_eq!(holders(info, outpoint), [bip44()]);
    });
}

/// Zeroes the hub's balance of wallet `id`, so only a read of the wallet
/// shows it again.
fn stale_hub(session: &NetworkSession, id: WalletId) {
    (session.hub).update_wallet_state(id, |s| s.balance = Default::default());
    assert_eq!(session.hub.wallet_state(&id).unwrap().balance.total(), 0);
}

/// The gap limit of `account`'s first pool in wallet `id`.
fn gap(engine: &Engine, session: &NetworkSession, id: WalletId, account: AccountType) -> u32 {
    engine.block_on(async {
        let manager = session.manager().unwrap();
        let wm = manager.wallet_manager_arc();
        let wm = wm.read().await;
        let info = &wm.get_wallet_info(&id.0).unwrap().core_wallet;
        let funds = info.accounts.funds_account(&account).unwrap();
        funds.managed_account_type().address_pools()[0].gap_limit()
    })
}

/// Sol r1 M1: a CoinJoin coin at index 1,500 whose address a scan with a
/// 1,000 lookahead reached only through the spent coin at 600 (stored, no
/// pool row for either). Returns the coin's outpoint and address, and the
/// replay of their history: the bridge's funding, the coin's, the bridge's
/// spend.
fn store_spent_bridge(
    engine: &Engine,
    session: &NetworkSession,
    id: WalletId,
) -> ((OutPoint, Address), Vec<Transaction>) {
    let addrs = coinjoin_addresses(engine, session, id, &[600, 1_500]);
    let (bridge, deep) = (pays(1, &addrs[0]), pays(2, &addrs[1]));
    store_coins(
        session,
        id,
        vec![confirmed_coin(&deep, &addrs[1])],
        vec![confirmed_coin(&bridge, &addrs[0])],
    );
    let spend = spends(&bridge);
    let coin = (OutPoint::new(deep.txid(), 0), addrs[1].clone());
    (coin, vec![bridge, deep, spend])
}

/// A transaction spending output 0 of `prev`, less a fee, to `foreign()`.
fn spends(prev: &Transaction) -> Transaction {
    Transaction {
        version: 2,
        lock_time: 0,
        input: vec![TxIn {
            previous_output: OutPoint::new(prev.txid(), 0),
            ..Default::default()
        }],
        output: vec![TxOut {
            value: VALUE - 1_000,
            script_pubkey: foreign().script_pubkey(),
        }],
        special_transaction_payload: None,
    }
}

/// Asserts the one coin is CoinJoin's, counted once, at `VALUE`.
fn assert_home(
    engine: &Engine,
    session: &NetworkSession,
    id: WalletId,
    coin: &(OutPoint, Address),
) {
    assert_coins(engine, session, id, std::slice::from_ref(coin), cj(), VALUE);
}

/// An address of no account of the wallet's.
fn foreign() -> Address {
    Address::p2pkh(
        &dashcore::PublicKey::from_slice(&[2; 33]).unwrap(),
        dashcore::Network::Regtest,
    )
}

/// Sol r1 M1, session reopen: with the stored lookahead applied, the coin
/// past the spent bridge comes back in CoinJoin before anything replays it,
/// and the replay of its whole history (the bridge's funding and spend
/// included) leaves one copy and the exact balance.
#[test]
fn a_reopened_session_restores_a_coin_past_a_spent_bridge_and_a_replay_counts_it_once() {
    let (_dir, engine, session, id) = engine_wallet();
    engine.block_on(session.store_lookahead(id, crate::keys::MAX_LOOKAHEAD));
    let (coin, history) = store_spent_bridge(&engine, &session, id);

    let session = reopen(&engine, session);

    assert_home(&engine, &session, id, &coin);
    replay(&engine, &session, id, &history);
    assert_home(&engine, &session, id, &coin);
}

/// Sol r1 M1, through `unload_wallet` and `load_wallet`.
#[test]
fn a_reloaded_wallet_restores_a_coin_past_a_spent_bridge_and_a_replay_counts_it_once() {
    let (_dir, engine, session, id) = engine_wallet();
    engine.block_on(session.store_lookahead(id, crate::keys::MAX_LOOKAHEAD));
    let (coin, history) = store_spent_bridge(&engine, &session, id);
    engine.block_on(session.unload_wallet(id)).unwrap();

    engine.block_on(session.load_wallet(id)).unwrap();

    assert_home(&engine, &session, id, &coin);
    replay(&engine, &session, id, &history);
    assert_home(&engine, &session, id, &coin);
}

/// Sol r1 M1, with no stored lookahead: the load's search finds the spent
/// bridge's stored address and, past its gap, the coin; the recovery scan's
/// raise keeps it there, and the replay counts it once.
#[test]
fn a_raised_lookahead_keeps_a_coin_past_a_spent_bridge_counted_once() {
    let (_dir, engine, session, id) = engine_wallet();
    let (coin, history) = store_spent_bridge(&engine, &session, id);
    let session = reopen(&engine, session);
    assert_home(&engine, &session, id, &coin);

    raise(&engine, &session, id);

    assert_home(&engine, &session, id, &coin);
    replay(&engine, &session, id, &history);
    assert_home(&engine, &session, id, &coin);
}

/// Sol r1 M1 through the recovery scan's raise, partially failing: the coin
/// past the spent bridge, left in BIP44, and an account the raise can't
/// reach. The other accounts are raised, the restore still takes the coin
/// home, the hub reads the wallet before the error (naming that account)
/// returns, and a replay counts the coin once.
#[test]
fn a_partial_recovery_raise_still_takes_a_coin_past_a_spent_bridge_home_counted_once() {
    let (_dir, engine, session, id) = engine_wallet();
    let (coin, history) = store_spent_bridge(&engine, &session, id);
    let session = reopen(&engine, session);
    misplace(&engine, &session, id, &coin.0);
    insert_unraisable_account(&engine, &session, id);
    stale_hub(&session, id);

    let error = recover(&engine, &session, id).unwrap_err().to_string();

    assert!(error.contains("BIP44 #1"), "{error}");
    let raised = crate::coinjoin::RECOVERY_LOOKAHEAD;
    assert_eq!(gap(&engine, &session, id, cj()), raised);
    assert_eq!(gap(&engine, &session, id, bip44()), raised);
    assert_home(&engine, &session, id, &coin);
    replay(&engine, &session, id, &history);
    assert_home(&engine, &session, id, &coin);
}

/// Sol r1 M1 through the recovery scan's raise, its restore failing: the
/// coin past the spent bridge stays where the load left it (BIP44), counted
/// once; the hub reads the wallet before the error returns. A replay copies
/// it into CoinJoin; the replay's block event starts
/// the reconcile, which leaves one copy, at home. The next load keeps it
/// there.
#[test]
fn a_failed_recovery_restore_keeps_a_coin_past_a_spent_bridge_counted_once() {
    let (_dir, engine, session, id) = engine_wallet();
    let (coin, history) = store_spent_bridge(&engine, &session, id);
    let session = reopen(&engine, session);
    misplace(&engine, &session, id, &coin.0);
    stale_hub(&session, id);

    let error = recover_failing_restore(&engine, &session, id)
        .unwrap_err()
        .to_string();

    assert!(error.contains("restoring coins past the gap"), "{error}");
    assert!(!error.contains("raising the lookahead"), "{error}");
    assert_eq!(
        session.hub.wallet_state(&id).unwrap().balance.total(),
        VALUE
    );
    // The replay copies the coin into CoinJoin; its block event starts the
    // reconcile, which keeps that copy only.
    replay(&engine, &session, id, &history);
    let pw = engine
        .block_on(session.manager().unwrap().get_wallet(&id.0))
        .unwrap();
    deliver(&session, &pw, id, 2 * VALUE);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while session.hub.wallet_state(&id).unwrap().balance.total() != VALUE {
        assert!(std::time::Instant::now() < deadline, "no reconcile ran");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_home(&engine, &session, id, &coin);
    drop(pw);
    let session = reopen(&engine, session);
    assert_home(&engine, &session, id, &coin);
}

/// The recovery scan's raise with both its raise and its restore failing:
/// one error names both, the restore's first.
#[test]
fn a_recovery_raise_failing_twice_names_both_failures() {
    let (_dir, engine, session, id) = engine_wallet();
    insert_unraisable_account(&engine, &session, id);
    stale_hub(&session, id);

    let error = recover_failing_restore(&engine, &session, id)
        .unwrap_err()
        .to_string();

    assert!(error.contains("restoring coins past the gap"), "{error}");
    assert!(error.contains("raising the lookahead to 1000"), "{error}");
    assert!(error.contains("BIP44 #1"), "{error}");
}

/// Signs, through the session, a PSBT spending `outpoint` of `prev`: whether
/// the wallet signed it (it has the coin's key and derivation path), or
/// why it refused.
fn signs(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    prev: &Transaction,
) -> Result<bool, EngineError> {
    use dw_vault::{Credential, GrantPurpose};
    let unsigned = dw_psbt::create_unsigned(
        spends(prev),
        vec![dw_psbt::InputData {
            prev_tx: prev.clone(),
            derivation: None,
        }],
        vec![None],
    )
    .unwrap();
    let grant = session
        .vault()
        .authorize(
            GrantPurpose::Spend { max_duffs: VALUE },
            Some(&id.0),
            Credential::None,
        )
        .unwrap()
        .id;
    (engine.block_on(session.sign_psbt(id, unsigned, grant)))
        .map(|mut signed| dw_psbt::finalize(&mut signed))
}

/// Sol r1 M2 (the deleted `a_real_load_marks_a_sparse_bip44_coin_used`): a
/// BIP44 coin at external index 1,049, written by the real persister with no
/// pool row and no used address near it, past the stored lookahead. After
/// `unload_wallet` and `load_wallet` its address is derived and used, the gap
/// is kept past it, it counts once, and the wallet signs a spend of it once
/// the replay the load started from the birth has caught up.
#[test]
fn a_real_load_restores_a_sparse_bip44_coin_spendable() {
    let (_dir, engine, session, id) = engine_wallet();
    let (to, index) = engine.block_on(async {
        let manager = session.manager().unwrap();
        let wm = manager.wallet_manager_arc();
        let wm = wm.read().await;
        let wallet = wm.get_wallet(&id.0).unwrap();
        let info = wm.get_wallet_info(&id.0).unwrap();
        let mut pool = (info.core_wallet.accounts.funds_account(&bip44()).unwrap())
            .managed_account_type()
            .address_pools()[0]
            .clone();
        let index = pool.highest_generated().unwrap() + 50;
        pool.generate_addresses(50, &wallet.key_source_for_account(bip44()))
            .unwrap();
        (pool.address_at_index(index).unwrap(), index)
    });
    assert_eq!(index, 1_049);
    let tx = pays(1, &to);
    store_coins(&session, id, vec![confirmed_coin(&tx, &to)], Vec::new());
    engine.block_on(session.unload_wallet(id)).unwrap();

    engine.block_on(session.load_wallet(id)).unwrap();

    engine.block_on(async {
        let manager = session.manager().unwrap();
        let wm = manager.wallet_manager_arc();
        let wm = wm.read().await;
        let info = &wm.get_wallet_info(&id.0).unwrap().core_wallet;
        let pool = &info
            .accounts
            .funds_account(&bip44())
            .unwrap()
            .managed_account_type()
            .address_pools()[0];
        let at = pool.address_info(&to).expect("the load derives it");
        assert!(at.is_used(), "highest_used={:?}", pool.highest_used());
        assert!(
            pool.highest_generated().unwrap() >= index + pool.gap_limit(),
            "the gap is kept past it"
        );
    });
    let coin = [(OutPoint::new(tx.txid(), 0), to)];
    assert_coins(&engine, &session, id, &coin, bip44(), VALUE);
    assert!(
        matches!(
            signs(&engine, &session, id, &tx),
            Err(EngineError::RescanInProgress)
        ),
        "signing waits for the load's replay"
    );
    store_checkpoint(&engine, &session, id, HEIGHT + 300);
    assert!(
        signs(&engine, &session, id, &tx).unwrap(),
        "the wallet signs a spend of it"
    );
}

/// Opus r1 M2: a watch-only wallet imported with a lookahead keeps it: it is
/// stored, and raised again at every load on the wallet's own BIP44 account
/// (here account 3), so a coin only that gap reaches (external index 1,100:
/// past the default 30 and the search window past it, within 200 and the
/// window) comes back in that account, counted once.
#[test]
fn a_watch_only_lookahead_is_stored_and_raised_on_its_account_at_load() {
    use key_wallet::bip32::{ChildNumber, DerivationPath, ExtendedPrivKey, ExtendedPubKey};
    let (_dir, engine, session, _) = engine_wallet();
    let master = ExtendedPrivKey::new_master(dashcore::Network::Regtest, &[7; 64]).unwrap();
    let path: DerivationPath = "m/44'/1'/3'".parse().unwrap();
    let xpub = ExtendedPubKey::from_priv(&master.derive_priv(&path).unwrap());
    let id = engine
        .block_on(session.import_watch_only(
            xpub.to_string(),
            crate::WatchOnlyOptions {
                lookahead: Some(200),
                ..Default::default()
            },
        ))
        .unwrap();
    let child = xpub
        .derive_pub(&[
            ChildNumber::Normal { index: 0 },
            ChildNumber::Normal { index: 1_100 },
        ])
        .unwrap();
    let to = Address::p2pkh(
        &dashcore::PublicKey::new(child.public_key),
        dashcore::Network::Regtest,
    );
    let tx = pays(1, &to);
    store_coins(&session, id, vec![confirmed_coin(&tx, &to)], Vec::new());

    let session = reopen(&engine, session);

    let account = AccountType::Standard {
        index: 3,
        standard_account_type: key_wallet::account::StandardAccountType::BIP44Account,
    };
    engine.block_on(async {
        let manager = session.manager().unwrap();
        let wm = manager.wallet_manager_arc();
        let wm = wm.read().await;
        let info = &wm.get_wallet_info(&id.0).unwrap().core_wallet;
        let pools = info
            .accounts
            .funds_account(&account)
            .unwrap()
            .managed_account_type();
        assert_eq!(
            pools.address_pools()[0].gap_limit(),
            200,
            "the stored lookahead"
        );
    });
    assert_coins(
        &engine,
        &session,
        id,
        &[(OutPoint::new(tx.txid(), 0), to)],
        account,
        VALUE,
    );
}

/// Delivers `balance` to platform-wallet's balance mirror of wallet `id`
/// and to the hub, as a block event does.
fn deliver(
    session: &NetworkSession,
    pw: &Arc<platform_wallet::PlatformWallet>,
    id: WalletId,
    balance: u64,
) {
    use dash_spv::EventHandler;
    use key_wallet::wallet::balance::WalletCoreBalance;
    use std::collections::BTreeMap;
    let mirrors = Arc::new(Default::default());
    let handler = platform_wallet::wallet::core::BalanceUpdateHandler::new(&mirrors);
    mirrors.store(Arc::new(BTreeMap::from([(id.0, Arc::clone(pw))])));
    let event = platform_wallet::events::WalletEvent::BlockProcessed {
        locked_outpoints: Vec::new(),
        wallet_id: id.0,
        height: HEIGHT,
        chain_lock: None,
        inserted: vec![],
        updated: vec![],
        matured: vec![],
        balance: WalletCoreBalance::new(balance, 0, 0, 0),
        account_balances: BTreeMap::new(),
        addresses_derived: vec![],
    };
    handler.on_wallet_event(&event);
    session.hub.apply_wallet_event(&event);
}

/// A copy of a CoinJoin coin in BIP44 too, as a replay of a coin no restore
/// placed leaves it: the balance counts it twice.
fn duplicate(engine: &Engine, session: &NetworkSession, id: WalletId) -> OutPoint {
    engine.block_on(async {
        let manager = session.manager().unwrap();
        let wm = manager.wallet_manager_arc();
        let mut wm = wm.write().await;
        let (wallet, info) = wm.get_wallet_and_info_mut(&id.0).unwrap();
        let info = &mut info.core_wallet;
        let to = coinjoin_address(wallet, info, 5);
        let tx = pays(1, &to);
        let coin = confirmed_coin(&tx, &to);
        for account in [bip44(), cj()] {
            (info.accounts.funds_account_mut(&account).unwrap().utxos)
                .insert(coin.outpoint, coin.clone());
        }
        info.update_balance();
        assert_eq!(info.balance.total(), 2 * VALUE);
        coin.outpoint
    })
}

/// A replay's duplicate, then a block event through the hub: the attached
/// reconcile runs on its own, drops the copy the holder can't derive and
/// publishes the deduplicated balance.
#[test]
fn a_block_event_starts_the_attached_reconcile() {
    let (_dir, engine, session, id) = engine_wallet();
    let op = duplicate(&engine, &session, id);
    let pw = engine
        .block_on(session.manager().unwrap().get_wallet(&id.0))
        .unwrap();

    deliver(&session, &pw, id, 2 * VALUE);

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while session.hub.wallet_state(&id).unwrap().balance.total() != VALUE {
        assert!(std::time::Instant::now() < deadline, "no reconcile ran");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    engine.block_on(async {
        let manager = session.manager().unwrap();
        let wm = manager.wallet_manager_arc();
        let wm = wm.read().await;
        let info = &wm.get_wallet_info(&id.0).unwrap().core_wallet;
        assert_eq!(holders(info, &op), [cj()]);
    });
}

/// A replay's doubled balance reaches platform-wallet's mirror; the
/// reconcile corrects key-wallet and the hub; a later refresh (a birth
/// height change, a cancelled rescan, a send) must not bring the doubled
/// total back.
#[test]
fn a_refresh_after_the_reconcile_keeps_the_deduplicated_total() {
    let (_dir, engine, session, id) = engine_wallet();
    duplicate(&engine, &session, id);
    engine.block_on(async {
        let manager = session.manager().unwrap();
        let pw = manager.get_wallet(&id.0).await.unwrap();
        deliver(&session, &pw, id, 2 * VALUE);
        session.reconcile_duplicate_coins(id).await;
        assert_eq!(
            session.hub.wallet_state(&id).unwrap().balance.total(),
            VALUE
        );

        session.refresh_wallet_state(&manager, id).await;

        assert_eq!(
            session.hub.wallet_state(&id).unwrap().balance.total(),
            VALUE
        );
    });
}

/// A reconcile that finds no duplicate takes no write lock (it would block
/// SPV's block processing on every height step), and still publishes
/// key-wallet's balance.
#[test]
fn a_reconcile_without_duplicates_needs_no_write_lock() {
    let (_dir, engine, session, id) = engine_wallet();
    engine.block_on(async {
        let manager = session.manager().unwrap();
        let wm = manager.wallet_manager_arc();
        let reader = wm.read().await;

        let ran = tokio::time::timeout(
            std::time::Duration::from_secs(60),
            session.reconcile_duplicate_coins(id),
        )
        .await;

        drop(reader);
        assert!(ran.is_ok(), "it waited for the write lock");
        assert_eq!(session.hub.wallet_state(&id).unwrap().balance.total(), 0);
    });
}

fn wide_scan(
    engine: &Engine,
    session: &NetworkSession,
    id: WalletId,
) -> Option<crate::keys::WideScan> {
    engine.block_on(session.wide_scan(id)).unwrap()
}

fn set_wide_scan(
    engine: &Engine,
    session: &NetworkSession,
    id: WalletId,
    marker: Option<crate::keys::WideScan>,
) {
    engine.block_on(session.set_wide_scan(id, marker));
}

/// Stores wallet `id`'s filter checkpoint at `height`, as a committed SPV
/// batch does, and moves the wallet in memory there too.
fn store_checkpoint(engine: &Engine, session: &NetworkSession, id: WalletId, height: u32) {
    use platform_wallet::changeset::{
        CoreChangeSet, PlatformWalletChangeSet, PlatformWalletPersistence,
    };
    commit_batch(engine, session, id, height);
    (session.hub).apply_wallet_event(&platform_wallet::events::WalletEvent::SyncHeightAdvanced {
        wallet_id: id.0,
        height,
    });
    let live = session.live().unwrap();
    let core = CoreChangeSet {
        last_processed_height: Some(height),
        synced_height: Some(height),
        ..Default::default()
    };
    let changeset = PlatformWalletChangeSet {
        core: Some(core),
        ..Default::default()
    };
    live.store.store(id.0, changeset).unwrap();
    live.store.flush(id.0).unwrap();
    engine.block_on(live.replay.settled());
}

/// Stores wallet `id`'s checkpoint in wallet.sqlite alone, as a rewind
/// that no committed batch has stored yet leaves it.
fn store_synced_only(session: &NetworkSession, id: WalletId, height: u32) {
    use platform_wallet::changeset::{
        CoreChangeSet, PlatformWalletChangeSet, PlatformWalletPersistence,
    };
    let live = session.live().unwrap();
    let core = CoreChangeSet {
        last_processed_height: Some(height),
        synced_height: Some(height),
        ..Default::default()
    };
    let changeset = PlatformWalletChangeSet {
        core: Some(core),
        ..Default::default()
    };
    live.store.store(id.0, changeset).unwrap();
    live.store.flush(id.0).unwrap();
}

/// `id` was scanned to a block at `height`.
fn store_block(engine: &Engine, session: &NetworkSession, id: WalletId, height: u32) {
    let scope = dw_appdb::local_scope(&id.to_string());
    let block = format!("1:{height}:{}", "ff".repeat(32));
    let write =
        session.appdb_op(move |db| db.set_setting(&scope, crate::scanned_block::KEY, Some(&block)));
    engine.block_on(write).unwrap();
}

fn replay_record(engine: &Engine, session: &NetworkSession, id: WalletId) -> Option<(u32, u32)> {
    let live = session.live().unwrap();
    (engine.block_on(live.replay.get(id)).unwrap()).map(|r| (r.reached, r.target))
}

/// An import marks the wallet before platform-wallet publishes it, and
/// marks it scanned with wide pools once they are widened.
#[test]
fn an_import_marks_the_wallet_before_it_is_published_and_done_once_widened() {
    use std::sync::Mutex;
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let seen = Arc::new(Mutex::new(None));
    {
        let live = session.live().unwrap();
        let appdb = Arc::clone(&live.appdb);
        let seen = Arc::clone(&seen);
        *live.store.on_register.lock().unwrap() = Some(Box::new(move |wallet| {
            let scope = dw_appdb::local_scope(&WalletId(wallet).to_string());
            *seen.lock().unwrap() = appdb
                .setting(&scope, crate::keys::WIDE_SCAN_SETTING)
                .unwrap();
        }));
    }

    let id = import_from_genesis(&engine, &session);

    assert_eq!(seen.lock().unwrap().as_deref(), Some("3:birth"));
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::Done)
    );
}

/// The app quit after SPV stored a batch matched with an import's narrow
/// pools and before the import rewound: the marker the import left makes
/// the next open replay from the wallet's birth.
#[test]
fn a_quit_mid_import_replays_from_the_birth_at_the_next_open() {
    let (_dir, engine, session, id) = engine_wallet();
    store_checkpoint(&engine, &session, id, HEIGHT);
    set_wide_scan(&engine, &session, id, Some(crate::keys::WideScan::Birth));

    let session = reopen(&engine, session);

    assert_eq!(synced_height(&engine, &session, id), 0);
    assert_eq!(replay_record(&engine, &session, id), Some((0, HEIGHT)));
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::Done)
    );
}

/// An unload leaves the wallet's checkpoint as its marker. The app quit
/// after the next load published it and SPV stored a batch above that
/// checkpoint, before the load rewound: the next open replays from it.
#[test]
fn a_quit_mid_load_replays_from_the_checkpoint_the_wallet_was_closed_at() {
    // Cut short before the load has stored that it looked through its last 100
    // blocks, the next open does that as well.
    for (looked_through, from) in [(true, HEIGHT), (false, HEIGHT - 100)] {
        let (_dir, engine, session, id) = engine_wallet();
        store_checkpoint(&engine, &session, id, HEIGHT);
        engine.block_on(session.unload_wallet(id)).unwrap();
        if looked_through {
            engine.block_on(session.unmark_closed(id, None)).unwrap();
        }
        assert_eq!(
            wide_scan(&engine, &session, id),
            Some(crate::keys::WideScan::From(HEIGHT))
        );
        let live = session.live().unwrap();
        live.store.set_unloaded(id.0, false);
        engine.block_on(live.manager.load_from_persistor()).unwrap();
        store_checkpoint(&engine, &session, id, HEIGHT + 50);
        drop(live);

        let session = reopen(&engine, session);

        assert_eq!(
            synced_height(&engine, &session, id),
            from,
            "{looked_through}"
        );
        assert_eq!(
            replay_record(&engine, &session, id),
            Some((from, HEIGHT + 50)),
            "{looked_through}"
        );
        assert_eq!(
            wide_scan(&engine, &session, id),
            Some(crate::keys::WideScan::Done),
            "{looked_through}"
        );
    }
}

/// A wallet an older build restored and scanned has no marker. Its CoinJoin
/// account was used (a spent coin at index 5), and a coin at index 100 below
/// its checkpoint was never matched. Its first open replays once from its
/// birth, which finds the coin; once that replay is done, the next open
/// replays nothing.
#[test]
fn a_wallet_an_older_build_scanned_is_replayed_once_from_its_birth() {
    let (_dir, engine, session, id) = engine_wallet();
    let [used, to] = coinjoin_addresses(&engine, &session, id, &[5, 100])
        .try_into()
        .unwrap();
    let mixed = pays(2, &used);
    store_coins(
        &session,
        id,
        Vec::new(),
        vec![confirmed_coin(&mixed, &used)],
    );
    let tx = pays(1, &to);
    store_checkpoint(&engine, &session, id, HEIGHT + 300);
    set_wide_scan(&engine, &session, id, None);

    let session = reopen(&engine, session);

    assert_eq!(synced_height(&engine, &session, id), 0);
    assert_eq!(
        replay_record(&engine, &session, id),
        Some((0, HEIGHT + 300))
    );
    replay(&engine, &session, id, std::slice::from_ref(&tx));
    assert_coins(
        &engine,
        &session,
        id,
        &[(OutPoint::new(tx.txid(), 0), to)],
        cj(),
        VALUE,
    );
    store_checkpoint(&engine, &session, id, HEIGHT + 301);
    assert_eq!(replay_record(&engine, &session, id), None);

    let session = reopen(&engine, session);

    assert_eq!(synced_height(&engine, &session, id), HEIGHT + 301);
    assert_eq!(replay_record(&engine, &session, id), None);
}

/// A wallet created here, with no marker, is replayed once from its birth:
/// the same seed may have been mixed by another app, past the narrow pool.
#[test]
fn a_wallet_created_here_without_a_marker_is_replayed_from_its_birth() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = engine
        .block_on(session.create_wallet(12))
        .unwrap()
        .wallet_id;
    store_checkpoint(&engine, &session, id, HEIGHT);
    set_wide_scan(&engine, &session, id, None);
    let birth = birth_height(&engine, &session, id).saturating_sub(1);

    let session = reopen(&engine, session);

    assert_eq!(synced_height(&engine, &session, id), birth);
    assert_eq!(replay_record(&engine, &session, id), Some((birth, HEIGHT)));
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::Done)
    );
}

/// A plain reopen leaves the checkpoint where it was and stores no replay
/// record: no rescan at every launch.
#[test]
fn a_plain_reopen_leaves_the_checkpoint_alone() {
    let (_dir, engine, session, id) = engine_wallet();
    store_checkpoint(&engine, &session, id, HEIGHT);

    let session = reopen(&engine, session);
    let session = reopen(&engine, session);

    assert_eq!(synced_height(&engine, &session, id), HEIGHT);
    assert_eq!(replay_record(&engine, &session, id), None);
}

/// Through `load_wallet`: a batch SPV commits after the load published the
/// wallet with narrow pools, before it widens them, is rescanned from the
/// checkpoint the wallet was loaded with.
#[test]
fn load_wallet_rescans_a_batch_spv_committed_before_it_widened_the_pools() {
    use platform_wallet::key_wallet_manager::WalletInterface;
    use std::sync::atomic::{AtomicBool, Ordering};
    let filters = filters_past_99();
    let (_dir, engine, session, id) = engine_wallet();
    store_checkpoint(&engine, &session, id, HEIGHT);
    engine.block_on(session.store_scanned_block(id));
    engine.block_on(session.unload_wallet(id)).unwrap();
    let matched_when_published = Arc::new(AtomicBool::new(true));
    {
        let live = session.live().unwrap();
        let wm = live.manager.wallet_manager_arc();
        let matched = Arc::clone(&matched_when_published);
        let filters = filters.clone();
        *session.hub.on_published.lock().unwrap() = Some(Box::new(move |wallet| {
            let mut wm = wm.try_write().expect("published, the manager unlocked");
            let scripts =
                (wm.get_wallet_info(&wallet.0).unwrap().core_wallet).scan_script_pubkeys();
            matched.store(
                filters.iter().any(|f| matches_filter(f, &scripts)),
                Ordering::SeqCst,
            );
            wm.update_wallet_synced_height(&wallet.0, HEIGHT + 50);
            wm.update_wallet_last_processed_height(&wallet.0, HEIGHT + 50);
            false
        }));
    }

    engine.block_on(session.load_wallet(id)).unwrap();

    assert!(!matched_when_published.load(Ordering::SeqCst));
    assert_eq!(synced_height(&engine, &session, id), HEIGHT);
    assert!((filters.iter()).all(|f| matches_filter(f, &scan_scripts(&engine, &session, id))));
    assert_eq!(
        replay_record(&engine, &session, id),
        Some((HEIGHT, HEIGHT + 50))
    );
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::Done)
    );
}

/// A watch-only wallet's lookahead is raised after the load published it:
/// a batch SPV committed in between matched the default gap, so the import
/// rewinds to the checkpoint it was published with.
#[test]
fn a_watch_only_import_rescans_a_batch_committed_before_its_lookahead_was_raised() {
    use key_wallet::bip32::{DerivationPath, ExtendedPrivKey, ExtendedPubKey};
    use platform_wallet::key_wallet_manager::WalletInterface;
    let (_dir, engine, session, _) = engine_wallet();
    let master = ExtendedPrivKey::new_master(dashcore::Network::Regtest, &[9; 64]).unwrap();
    let path: DerivationPath = "m/44'/1'/0'".parse().unwrap();
    let xpub = ExtendedPubKey::from_priv(&master.derive_priv(&path).unwrap());
    {
        let live = session.live().unwrap();
        let wm = live.manager.wallet_manager_arc();
        *session.hub.on_published.lock().unwrap() = Some(Box::new(move |wallet| {
            let mut wm = wm.try_write().expect("published, the manager unlocked");
            wm.update_wallet_synced_height(&wallet.0, HEIGHT);
            wm.update_wallet_last_processed_height(&wallet.0, HEIGHT);
            false
        }));
    }

    let id = engine
        .block_on(session.import_watch_only(
            xpub.to_string(),
            crate::WatchOnlyOptions {
                lookahead: Some(200),
                ..Default::default()
            },
        ))
        .unwrap();

    let published_at = session
        .live()
        .unwrap()
        .store
        .loaded_checkpoint(&id.0)
        .unwrap();
    assert!(published_at < HEIGHT);
    assert_eq!(synced_height(&engine, &session, id), published_at);
    assert_eq!(
        replay_record(&engine, &session, id),
        Some((published_at, HEIGHT))
    );
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::Done)
    );
}

/// A watch-only wallet born at `HEIGHT` synced past its birth. A payment to
/// receive index 500, outside its pool, sits in block 10, below that birth.
/// A Dash Core file of its seed attaches the keys with Core's range, which
/// reaches that index, rewinds to the start of Core's import (genesis) and
/// lowers the birth to block 1 first: dash-spv scans from the birth up, and its
/// commit certifies a wallet whose checkpoint is just below a batch's start,
/// so the checkpoint must not sit below the birth. The payment counts.
#[test]
fn a_wallet_dat_attached_to_a_synced_watch_only_wallet_recovers_a_payment_past_its_pool() {
    const PAID_AT: u32 = 10;
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = import_narrow(&engine, &session, PHRASE, HEIGHT);
    assert!(session.vault().delete_wallet_secret(&id.0).unwrap());
    let to = engine.block_on(async {
        let manager = session.manager().unwrap();
        let wm = manager.wallet_manager_arc();
        let wm = wm.read().await;
        let wallet = wm.get_wallet(&id.0).unwrap();
        let info = &wm.get_wallet_info(&id.0).unwrap().core_wallet;
        let mut pool = (info.accounts.funds_account(&bip44()).unwrap())
            .managed_account_type()
            .address_pools()[0]
            .clone();
        assert!(pool.highest_generated().unwrap_or(0) < 500);
        let have = pool.highest_generated().unwrap_or(0);
        pool.generate_addresses(500 - have, &wallet.key_source_for_account(bip44()))
            .unwrap();
        pool.address_at_index(500).unwrap()
    });
    let txs = [pays(31, &to)];
    let filter = block_filter(31, &txs[0]);
    commit_batch(&engine, &session, id, HEIGHT + 100);
    assert!(!matches_filter(
        &filter,
        &scan_scripts(&engine, &session, id)
    ));

    let attached = engine
        .block_on(
            session.import_wallet_dat(
                std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../../testdata/compat/walletdat/bdb_wide_range.dat"),
                None,
                crate::ImportOptions::default(),
            ),
        )
        .unwrap();

    assert_eq!(attached.wallet_id, id);
    assert!(session.vault().has_wallet_secret(&id.0));
    let synced = synced_height(&engine, &session, id);
    let birth = birth_height(&engine, &session, id);
    assert_eq!((synced, birth), (0, 1));
    assert!(
        synced + 1 >= birth,
        "dash-spv restarts at the birth, above the checkpoint"
    );
    assert!(birth <= PAID_AT);
    assert_eq!(
        replay_record(&engine, &session, id),
        Some((0, HEIGHT + 100))
    );
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::Done)
    );
    assert!(matches_filter(
        &filter,
        &scan_scripts(&engine, &session, id)
    ));
    replay_at(&engine, &session, id, &txs, PAID_AT);
    assert_coins(
        &engine,
        &session,
        id,
        &[(OutPoint::new(txs[0].txid(), 0), to)],
        bip44(),
        VALUE,
    );
    let session = reopen(&engine, session);
    assert_eq!(
        birth_height(&engine, &session, id),
        1,
        "the lowered birth is stored"
    );
}

/// Wallet `id`'s birth height, as dash-spv reads it.
fn birth_height(engine: &Engine, session: &NetworkSession, id: WalletId) -> u32 {
    engine.block_on(async {
        let manager = session.manager().unwrap();
        let wm = manager.wallet_manager_arc();
        let wm = wm.read().await;
        (wm.get_wallet_info(&id.0).unwrap().core_wallet).birth_height()
    })
}

/// A load whose widening fails keeps the wallet's marker, so the next load
/// widens and replays again instead of leaving coins hidden.
#[test]
fn a_failed_widening_keeps_the_marker_for_the_next_load() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = engine
        .block_on(session.create_wallet(12))
        .unwrap()
        .wallet_id;
    store_checkpoint(&engine, &session, id, HEIGHT);
    engine.block_on(session.store_scanned_block(id));
    engine.block_on(session.unload_wallet(id)).unwrap();
    let loaded = failing_in(&crate::keys::FAIL_WIDEN, session.data_dir(), id, || {
        engine.block_on(session.load_wallet(id))
    });
    loaded.unwrap();
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::From(HEIGHT))
    );
    engine.block_on(session.store_scanned_block(id));
    engine.block_on(session.unload_wallet(id)).unwrap();
    engine.block_on(session.load_wallet(id)).unwrap();
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::Done)
    );
    assert_eq!(
        gap(&engine, &session, id, cj()),
        crate::keys::COINJOIN_SCAN_GAP
    );
}

/// Nothing is stored of the block a wallet was scanned to: opened later, it has all
/// its addresses watched and its last blocks scanned again, and stands at its old
/// height once that is done.
#[test]
fn a_wallet_without_a_scanned_block_is_opened_and_catches_up() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = import_from_genesis(&engine, &session);
    store_checkpoint(&engine, &session, id, HEIGHT);
    engine.block_on(session.unload_wallet(id)).unwrap();
    engine.block_on(session.load_wallet(id)).unwrap();
    assert_eq!(synced_height(&engine, &session, id), HEIGHT - 100);
    assert_eq!(
        replay_record(&engine, &session, id),
        Some((HEIGHT - 100, HEIGHT))
    );
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::Done)
    );
    assert_eq!(
        gap(&engine, &session, id, cj()),
        crate::keys::COINJOIN_SCAN_GAP
    );
    store_checkpoint(&engine, &session, id, HEIGHT + 1);
    assert_eq!(synced_height(&engine, &session, id), HEIGHT + 1);
    assert_eq!(replay_record(&engine, &session, id), None);
}

/// One wallet whose pools fail to widen does not stop the rescan of the
/// others.
#[test]
fn a_rescan_goes_on_when_one_wallet_fails_to_widen() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_spv_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let w1 = engine
        .block_on(session.create_wallet(12))
        .unwrap()
        .wallet_id;
    let w2 = engine
        .block_on(session.create_wallet(12))
        .unwrap()
        .wallet_id;
    start_offline_spv(&engine, &session);
    narrow_coinjoin(&engine, &session, w2);
    commit_batch(&engine, &session, w2, HEIGHT);
    let rescanned = failing_in(&crate::keys::FAIL_WIDEN, session.data_dir(), w1, || {
        engine.block_on(session.rescan(crate::RescanFrom::Genesis))
    });
    rescanned.unwrap();
    assert_eq!(
        gap(&engine, &session, w2, cj()),
        crate::keys::COINJOIN_SCAN_GAP
    );
    assert_eq!(synced_height(&engine, &session, w2), 0);
}

/// A removed wallet's loaded checkpoint is forgotten at the next load.
#[test]
fn a_removed_wallets_loaded_checkpoint_is_pruned() {
    use key_wallet::bip32::{DerivationPath, ExtendedPrivKey, ExtendedPubKey};
    let (_dir, engine, session, kept) = engine_wallet();
    let master = ExtendedPrivKey::new_master(dashcore::Network::Regtest, &[11; 64]).unwrap();
    let path: DerivationPath = "m/44'/1'/0'".parse().unwrap();
    let xpub = ExtendedPubKey::from_priv(&master.derive_priv(&path).unwrap());
    let id = engine
        .block_on(session.import_watch_only(xpub.to_string(), Default::default()))
        .unwrap();
    let live = session.live().unwrap();
    assert!(live.store.loaded_checkpoint(&id.0).is_some());
    let wipe = (session.vault())
        .authorize(
            dw_vault::GrantPurpose::Wipe,
            Some(&id.0),
            dw_vault::Credential::None,
        )
        .unwrap()
        .id;
    engine.block_on(session.remove_wallet(id, wipe)).unwrap();

    engine.block_on(live.manager.load_from_persistor()).unwrap();

    assert_eq!(live.store.loaded_checkpoint(&id.0), None);
    assert!(live.store.loaded_checkpoint(&kept.0).is_some());
}

/// A wallet off the load-on-startup list opens unloaded with no unload to
/// note its checkpoint. A load that published it, saw SPV store a batch
/// above that checkpoint and quit before its rewind is replayed from the
/// checkpoint at the next load.
#[test]
fn a_wallet_opened_unloaded_and_quit_mid_load_is_replayed_at_the_next_load() {
    use platform_wallet::changeset::{
        CoreChangeSet, PlatformWalletChangeSet, PlatformWalletPersistence,
    };
    use platform_wallet::key_wallet_manager::WalletInterface;
    let (_dir, engine, session, id) = engine_wallet();
    let _stays_on_the_list = engine
        .block_on(session.create_wallet(12))
        .unwrap()
        .wallet_id;
    store_checkpoint(&engine, &session, id, HEIGHT);
    engine.block_on(session.store_scanned_block(id));
    engine
        .block_on(session.set_load_on_startup(id, false))
        .unwrap();
    let session = reopen(&engine, session);
    assert!(session.live().unwrap().store.is_unloaded(&id.0));
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::Done)
    );
    {
        let live = session.live().unwrap();
        let wm = live.manager.wallet_manager_arc();
        let store = Arc::clone(&live.store);
        *session.hub.on_published.lock().unwrap() = Some(Box::new(move |wallet| {
            {
                let mut wm = wm.try_write().expect("published, the manager unlocked");
                wm.update_wallet_synced_height(&wallet.0, HEIGHT + 50);
                wm.update_wallet_last_processed_height(&wallet.0, HEIGHT + 50);
            }
            let core = CoreChangeSet {
                last_processed_height: Some(HEIGHT + 50),
                synced_height: Some(HEIGHT + 50),
                ..Default::default()
            };
            let changeset = PlatformWalletChangeSet {
                core: Some(core),
                ..Default::default()
            };
            store.store(wallet.0, changeset).unwrap();
            store.flush(wallet.0).unwrap();
            true
        }));
    }
    assert!(engine.block_on(session.load_wallet(id)).is_err());

    let session = reopen(&engine, session);
    // Nothing but the marker leads back.
    store_block(&engine, &session, id, HEIGHT + 50);
    engine.block_on(session.load_wallet(id)).unwrap();

    assert_eq!(synced_height(&engine, &session, id), HEIGHT);
    assert_eq!(
        replay_record(&engine, &session, id),
        Some((HEIGHT, HEIGHT + 50))
    );
}

/// A rescan from block 500 that cannot widen a wallet's pools leaves it a
/// marker at checkpoint 499, the one the rescan rewinds to, so the next
/// load widens and replays block 500 too.
#[test]
fn a_rescan_that_cannot_widen_a_wallet_marks_it_for_the_next_load() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_spv_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let w = engine
        .block_on(session.create_wallet(12))
        .unwrap()
        .wallet_id;
    store_checkpoint(&engine, &session, w, HEIGHT);
    start_offline_spv(&engine, &session);
    let rescanned = failing_in(&crate::keys::FAIL_WIDEN, session.data_dir(), w, || {
        engine.block_on(session.rescan(crate::RescanFrom::Height(500)))
    });
    rescanned.unwrap();
    assert_eq!(
        wide_scan(&engine, &session, w),
        Some(crate::keys::WideScan::From(499))
    );
}

/// A marker at or below the wallet's birth checkpoint already names a
/// replay from below the birth: a rescan from the birth that cannot widen
/// the wallet keeps it instead of raising it to the birth.
#[test]
fn a_rescan_from_the_birth_that_cannot_widen_keeps_a_marker_below_the_birth() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_spv_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let w = engine
        .block_on(session.import_wallet(
            zeroize::Zeroizing::new(HOOK_PHRASE.to_vec()),
            zeroize::Zeroizing::new(Vec::new()),
            crate::ImportOptions {
                birth_height: Some(HEIGHT),
                ..Default::default()
            },
        ))
        .unwrap();
    set_wide_scan(&engine, &session, w, Some(crate::keys::WideScan::From(5)));
    start_offline_spv(&engine, &session);
    let rescanned = failing_in(&crate::keys::FAIL_WIDEN, session.data_dir(), w, || {
        engine.block_on(session.rescan(crate::RescanFrom::WalletBirth))
    });
    rescanned.unwrap();
    assert_eq!(
        wide_scan(&engine, &session, w),
        Some(crate::keys::WideScan::From(5))
    );
}

/// A watch-only import whose registration fails puts the wallet's marker
/// back as it was before the import wrote its own, as a seed import does.
#[test]
fn a_watch_only_import_whose_registration_fails_puts_the_marker_back() {
    use key_wallet::bip32::{DerivationPath, ExtendedPrivKey, ExtendedPubKey};
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let master = ExtendedPrivKey::new_master(dashcore::Network::Regtest, &[9; 64]).unwrap();
    let path: DerivationPath = "m/44'/1'/0'".parse().unwrap();
    let xpub = ExtendedPubKey::from_priv(&master.derive_priv(&path).unwrap());
    let id = crate::multiwallet::watch_only_wallet_id(&xpub, dashcore::Network::Regtest);
    set_wide_scan(&engine, &session, id, Some(crate::keys::WideScan::Done));
    (crate::keys::FAIL_REGISTRATION_IN.lock().unwrap()).push(session.data_dir().to_path_buf());

    let refused = engine
        .block_on(session.import_watch_only(xpub.to_string(), crate::WatchOnlyOptions::default()));

    assert!(refused.is_err());
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::Done)
    );
}

/// A watch-only import with a lookahead whose registration fails puts the
/// stored lookahead back as it was (here none): a retry with the default
/// scans with the whole window after a restart, not the failed request's.
#[test]
fn a_watch_only_import_whose_registration_fails_puts_the_lookahead_back() {
    use key_wallet::bip32::{DerivationPath, ExtendedPrivKey, ExtendedPubKey};
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let master = ExtendedPrivKey::new_master(dashcore::Network::Regtest, &[12; 64]).unwrap();
    let path: DerivationPath = "m/44'/1'/0'".parse().unwrap();
    let xpub = ExtendedPubKey::from_priv(&master.derive_priv(&path).unwrap());
    let id = crate::multiwallet::watch_only_wallet_id(&xpub, dashcore::Network::Regtest);
    (crate::keys::FAIL_REGISTRATION_IN.lock().unwrap()).push(session.data_dir().to_path_buf());

    let refused = engine.block_on(session.import_watch_only(
        xpub.to_string(),
        crate::WatchOnlyOptions {
            lookahead: Some(1),
            ..Default::default()
        },
    ));

    assert!(refused.is_err());
    assert_eq!(engine.block_on(session.stored_lookahead(id)).unwrap(), None);
    let imported = engine
        .block_on(session.import_watch_only(xpub.to_string(), crate::WatchOnlyOptions::default()));
    assert_eq!(imported.unwrap(), id);
    let session = reopen(&engine, session);
    assert_eq!(gap(&engine, &session, id, bip44()), 1_000);
}

/// A watch-only import whose registration fails puts back a lookahead that
/// was stored before it, as well as the absence of one.
#[test]
fn a_watch_only_import_whose_registration_fails_keeps_the_lookahead_stored_before() {
    use key_wallet::bip32::{DerivationPath, ExtendedPrivKey, ExtendedPubKey};
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let master = ExtendedPrivKey::new_master(dashcore::Network::Regtest, &[14; 64]).unwrap();
    let path: DerivationPath = "m/44'/1'/0'".parse().unwrap();
    let xpub = ExtendedPubKey::from_priv(&master.derive_priv(&path).unwrap());
    let id = crate::multiwallet::watch_only_wallet_id(&xpub, dashcore::Network::Regtest);
    store_setting(&engine, &session, id, crate::keys::LOOKAHEAD_SETTING, "200");
    (crate::keys::FAIL_REGISTRATION_IN.lock().unwrap()).push(session.data_dir().to_path_buf());

    let refused = engine.block_on(session.import_watch_only(
        xpub.to_string(),
        crate::WatchOnlyOptions {
            lookahead: Some(1),
            ..Default::default()
        },
    ));

    assert!(refused.is_err());
    assert_eq!(
        engine.block_on(session.stored_lookahead(id)).unwrap(),
        Some(200)
    );
}

/// An import of a seed the vault already holds, whose registration fails,
/// puts the wallet's marker back as it was before the import wrote its own.
#[test]
fn an_import_whose_registration_fails_puts_the_marker_back() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let secret = dw_vault::mnemonic::derive_secret(PHRASE, b"", false).unwrap();
    let id = WalletId(
        dw_vault::mnemonic::wallet_id_for_seed(&secret.seed, dashcore::Network::Regtest).unwrap(),
    );
    session.vault().store_wallet_secret(&id.0, &secret).unwrap();
    set_wide_scan(&engine, &session, id, Some(crate::keys::WideScan::Done));
    (crate::keys::FAIL_REGISTRATION_IN.lock().unwrap()).push(session.data_dir().to_path_buf());

    let refused = engine.block_on(session.import_wallet(
        zeroize::Zeroizing::new(PHRASE.to_vec()),
        zeroize::Zeroizing::new(Vec::new()),
        crate::ImportOptions::default(),
    ));

    assert!(refused.is_err());
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::Done)
    );
}

/// Scopes fault injection to one session and wallet, including during unwinding.
fn failing_in<T>(
    list: &crate::keys::WalletFaults,
    data_dir: &std::path::Path,
    id: WalletId,
    f: impl FnOnce() -> T,
) -> T {
    struct Guard<'a>(&'a crate::keys::WalletFaults, std::path::PathBuf, [u8; 32]);
    impl Drop for Guard<'_> {
        fn drop(&mut self) {
            self.0
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .retain(|(dir, w)| !(dir == &self.1 && *w == self.2));
        }
    }
    let dir = data_dir.to_path_buf();
    list.lock()
        .unwrap_or_else(|e| e.into_inner())
        .push((dir.clone(), id.0));
    let _guard = Guard(list, dir, id.0);
    f()
}

#[test]
fn a_restore_read_fault_only_applies_in_the_session_that_armed_it() {
    let (_dir, engine, session, id) = engine_wallet();
    let (_other_dir, other_engine, other_session, other_id) = engine_wallet();
    assert_eq!(id, other_id);
    failing_in(
        &crate::keys::FAIL_RESTORE_READ,
        session.data_dir(),
        id,
        || {
            assert!(engine.block_on(session.lookahead_row(id)).is_err());
            assert!(
                other_engine
                    .block_on(other_session.lookahead_row(id))
                    .is_ok()
            );
        },
    );
    assert!(engine.block_on(session.lookahead_row(id)).is_ok());
}

fn created(engine: &Engine, session: &Arc<NetworkSession>) -> WalletId {
    engine
        .block_on(session.create_wallet(12))
        .unwrap()
        .wallet_id
}

/// A session open whose widening fails for a wallet already marked done
/// marks it pending from its checkpoint: SPV then scans it with narrow
/// pools, and the next open replays from there.
#[test]
fn a_session_open_that_cannot_widen_a_done_wallet_marks_it_pending() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = created(&engine, &session);
    store_checkpoint(&engine, &session, id, HEIGHT);
    set_wide_scan(&engine, &session, id, Some(crate::keys::WideScan::Done));

    let data_dir = session.data_dir().to_path_buf();
    let session = failing_in(&crate::keys::FAIL_WIDEN, &data_dir, id, || {
        reopen(&engine, session)
    });

    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::From(HEIGHT))
    );
    let session = reopen(&engine, session);
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::Done)
    );
}

/// Review r2 finding 1: a session open that can neither widen a wallet nor
/// store the replay it then owes does not open, so SPV never scans that
/// wallet with narrow pools unmarked. The failed open unloads no wallet,
/// and a healthy open after it opens, with the wallet's marker as it was.
#[test]
fn a_session_open_that_cannot_store_an_owed_replay_does_not_open() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = created(&engine, &session);
    store_checkpoint(&engine, &session, id, HEIGHT);
    set_wide_scan(&engine, &session, id, Some(crate::keys::WideScan::Done));
    let data_dir = session.data_dir().to_path_buf();
    let before = crate::failed_open_tests::shown(&engine, &session, id);
    drop(session);
    assert!(
        engine
            .block_on(engine.close_network(DashNetwork::Regtest))
            .unwrap()
    );
    let rows = crate::failed_open_tests::stored_rows(&data_dir, id);

    let opened = failing_in(&crate::keys::FAIL_WIDEN, &data_dir, id, || {
        failing_in(&crate::keys::FAIL_WIDE_SCAN_IO, &data_dir, id, || {
            engine.block_on(engine.open_network(DashNetwork::Regtest, offline()))
        })
    });

    assert!(opened.is_err());
    // The failed open owes the wallet a replay from its birth height, which
    // the retry resumes: it shows the wallet catching up, its stored
    // checkpoint as it was.
    let session = crate::failed_open_tests::assert_kept_and_reopened(
        &engine,
        &data_dir,
        id,
        &rows,
        &before.catching_up(),
    );
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::Done)
    );
    let db = data_dir.join(crate::session::WALLET_DB_FILE);
    assert_eq!(
        crate::store::stored_heights(&db, &id.0).unwrap().0,
        Some(HEIGHT)
    );
}

/// A load whose pending marker cannot be stored is refused before the
/// wallet is published, and the wallet stays closed.
#[test]
fn a_load_that_cannot_store_its_marker_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = created(&engine, &session);
    store_checkpoint(&engine, &session, id, HEIGHT);
    engine.block_on(session.unload_wallet(id)).unwrap();
    set_wide_scan(&engine, &session, id, Some(crate::keys::WideScan::Done));

    let loaded = failing_in(
        &crate::keys::FAIL_WIDE_SCAN_IO,
        session.data_dir(),
        id,
        || engine.block_on(session.load_wallet(id)),
    );

    assert!(loaded.is_err());
    let live = session.live().unwrap();
    assert!(live.store.is_unloaded(&id.0));
    assert!(engine.block_on(live.manager.get_wallet(&id.0)).is_none());
    engine.block_on(session.load_wallet(id)).unwrap();
}

/// An unload whose marker cannot be stored is refused, and the wallet stays
/// loaded.
#[test]
fn an_unload_that_cannot_store_its_marker_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = created(&engine, &session);
    store_checkpoint(&engine, &session, id, HEIGHT);

    let unloaded = failing_in(
        &crate::keys::FAIL_WIDE_SCAN_IO,
        session.data_dir(),
        id,
        || engine.block_on(session.unload_wallet(id)),
    );

    assert!(unloaded.is_err());
    let live = session.live().unwrap();
    assert!(!live.store.is_unloaded(&id.0));
    assert!(engine.block_on(live.manager.get_wallet(&id.0)).is_some());
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::Done)
    );
}

/// A session open that cannot read a pending wallet's stored lookahead or
/// range keeps it pending: the replay it starts ran without that range.
#[test]
fn a_session_open_that_cannot_read_the_restore_state_keeps_the_marker() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = created(&engine, &session);
    engine.block_on(session.store_lookahead(id, 200));
    set_wide_scan(&engine, &session, id, Some(crate::keys::WideScan::Birth));

    let data_dir = session.data_dir().to_path_buf();
    let session = failing_in(&crate::keys::FAIL_RESTORE_READ, &data_dir, id, || {
        reopen(&engine, session)
    });

    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::Birth)
    );
    let session = reopen(&engine, session);
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::Done)
    );
    assert_eq!(gap(&engine, &session, id, bip44()), 200);
}

/// The lookahead `bip44.lookahead` of the wallet platform-wallet registers,
/// as stored at that moment.
fn lookahead_at_registration(session: &NetworkSession) -> Arc<std::sync::Mutex<Option<String>>> {
    let seen = Arc::new(std::sync::Mutex::new(None));
    let live = session.live().unwrap();
    let appdb = Arc::clone(&live.appdb);
    let out = Arc::clone(&seen);
    *live.store.on_register.lock().unwrap() = Some(Box::new(move |wallet| {
        *out.lock().unwrap() = appdb
            .setting(
                &WalletId(wallet).to_string(),
                crate::keys::LOOKAHEAD_SETTING,
            )
            .unwrap();
    }));
    seen
}

/// A seed import stores its lookahead before the wallet is registered: a
/// crash after SPV saw it still replays with that range.
#[test]
fn an_import_stores_its_lookahead_before_the_wallet_is_registered() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let seen = lookahead_at_registration(&session);

    engine
        .block_on(session.import_wallet(
            zeroize::Zeroizing::new(PHRASE.to_vec()),
            zeroize::Zeroizing::new(Vec::new()),
            crate::ImportOptions {
                birth_height: Some(0),
                lookahead: Some(200),
                ..Default::default()
            },
        ))
        .unwrap();

    assert_eq!(seen.lock().unwrap().as_deref(), Some("200"));
}

/// A watch-only import stores its lookahead before the wallet is
/// registered.
#[test]
fn a_watch_only_import_stores_its_lookahead_before_the_wallet_is_registered() {
    use key_wallet::bip32::{DerivationPath, ExtendedPrivKey, ExtendedPubKey};
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let seen = lookahead_at_registration(&session);
    let master = ExtendedPrivKey::new_master(dashcore::Network::Regtest, &[11; 64]).unwrap();
    let path: DerivationPath = "m/44'/1'/0'".parse().unwrap();
    let xpub = ExtendedPubKey::from_priv(&master.derive_priv(&path).unwrap());

    engine
        .block_on(session.import_watch_only(
            xpub.to_string(),
            crate::WatchOnlyOptions {
                lookahead: Some(200),
                ..Default::default()
            },
        ))
        .unwrap();

    assert_eq!(seen.lock().unwrap().as_deref(), Some("200"));
}

/// Keys attached to a watch-only wallet with a lookahead and no Core range
/// raise and store that lookahead, and replay from the wallet's birth with
/// it before the wallet is marked done.
#[test]
fn keys_attached_with_a_lookahead_raise_it_and_replay_from_the_birth() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let import = |lookahead| {
        engine.block_on(session.import_wallet(
            zeroize::Zeroizing::new(PHRASE.to_vec()),
            zeroize::Zeroizing::new(Vec::new()),
            crate::ImportOptions {
                birth_height: Some(HEIGHT),
                lookahead,
                ..Default::default()
            },
        ))
    };
    let id = import(Some(30)).unwrap();
    assert!(session.vault().delete_wallet_secret(&id.0).unwrap());
    commit_batch(&engine, &session, id, HEIGHT + 100);

    assert_eq!(import(Some(200)).unwrap(), id);

    assert_eq!(gap(&engine, &session, id, bip44()), 200);
    assert_eq!(
        engine.block_on(session.stored_lookahead(id)).unwrap(),
        Some(200)
    );
    let synced = synced_height(&engine, &session, id);
    assert!(
        synced < HEIGHT,
        "rewound to the birth checkpoint, at {synced}"
    );
    assert_eq!(
        replay_record(&engine, &session, id),
        Some((synced, HEIGHT + 100))
    );
    // Not the whole window: the next open raises it and replays.
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::Legacy(synced))
    );
    let session = reopen(&engine, session);
    assert_eq!(gap(&engine, &session, id, bip44()), 1_000);
    assert_eq!(
        replay_record(&engine, &session, id),
        Some((synced, HEIGHT + 100))
    );
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::Done)
    );
}

/// Keys attached with a lookahead smaller than the one the wallet has keep
/// the larger: an address the wallet watched at index 500 is still derived
/// after a restart.
#[test]
fn keys_attached_with_a_smaller_lookahead_keep_the_wallets_larger_one() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let import = |lookahead| {
        engine.block_on(session.import_wallet(
            zeroize::Zeroizing::new(PHRASE.to_vec()),
            zeroize::Zeroizing::new(Vec::new()),
            crate::ImportOptions {
                birth_height: Some(HEIGHT),
                lookahead,
                ..Default::default()
            },
        ))
    };
    let id = import(Some(1_000)).unwrap();
    assert!(session.vault().delete_wallet_secret(&id.0).unwrap());

    assert_eq!(import(Some(200)).unwrap(), id);

    assert_eq!(
        engine.block_on(session.stored_lookahead(id)).unwrap(),
        Some(1_000)
    );
    let session = reopen(&engine, session);
    assert_eq!(gap(&engine, &session, id, bip44()), 1_000);
    let highest = engine.block_on(async {
        let manager = session.manager().unwrap();
        let wm = manager.wallet_manager_arc();
        let wm = wm.read().await;
        let info = &wm.get_wallet_info(&id.0).unwrap().core_wallet;
        let funds = info.accounts.funds_account(&bip44()).unwrap();
        funds.managed_account_type().address_pools()[0].highest_generated()
    });
    assert!(highest.is_some_and(|h| h >= 500), "{highest:?}");
}

/// A restored backup's lookahead is stored and raised before the wallet is
/// registered, not only once its settings rows land.
#[test]
fn a_restored_backup_raises_its_lookahead_before_the_wallet_is_registered() {
    let dir = tempfile::tempdir().unwrap();
    let backup = dir.path().join("w.dwbackup");
    let pass = || Some(zeroize::Zeroizing::new(b"bk".to_vec()));
    let id = {
        let (engine, session) = open_engine(dir.path().join("a"));
        create_vault(&engine, &session);
        let id = created(&engine, &session);
        engine.block_on(session.store_lookahead(id, 200));
        engine
            .block_on(session.backup_wallet(id, backup.clone(), pass()))
            .unwrap();
        id
    };
    let (engine, session) = open_engine(dir.path().join("b"));
    create_vault(&engine, &session);
    let seen = lookahead_at_registration(&session);

    assert_eq!(
        engine
            .block_on(session.restore_backup(backup, pass()))
            .unwrap(),
        vec![id]
    );

    assert_eq!(seen.lock().unwrap().as_deref(), Some("1000"));
    assert_eq!(gap(&engine, &session, id, bip44()), 1_000);
}

/// CoinJoin Recovery stores the replay it owes from the birth and its
/// larger lookahead in one write: when that write fails, neither is stored,
/// so no replay is owed without the range it needs. Before, the replay was
/// stored first, and a failure or a quit before the lookahead left it owed
/// with the narrow BIP44 range. Once the write works, Recovery runs to its
/// end and leaves the lookahead stored and the wallet marked done.
#[test]
fn a_recovery_scan_whose_write_fails_stores_neither_its_replay_nor_its_lookahead() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_spv_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = import_narrow(&engine, &session, PHRASE, 100);
    store_checkpoint(&engine, &session, id, HEIGHT);
    start_offline_spv(&engine, &session);
    let marker = wide_scan(&engine, &session, id);

    let recovered = failing_in(
        &crate::keys::FAIL_LOOKAHEAD_WRITE,
        session.data_dir(),
        id,
        || {
            engine.block_on(async {
                tokio::time::timeout(
                    std::time::Duration::from_secs(20),
                    session.coinjoin_recovery_scan(id),
                )
                .await
            })
        },
    );

    assert!(
        matches!(&recovered, Ok(Err(e)) if e.to_string().contains("test: lookahead not stored")),
        "refused at the write: {recovered:?}"
    );
    assert_eq!(
        engine.block_on(session.stored_lookahead(id)).unwrap(),
        Some(30)
    );
    assert_eq!(wide_scan(&engine, &session, id), marker);
    assert_eq!(replay_record(&engine, &session, id), None);

    let recovery = recovery_running(&engine, &session, id);
    store_checkpoint(&engine, &session, id, HEIGHT);
    let recovered = engine.block_on(async {
        tokio::time::timeout(std::time::Duration::from_secs(20), recovery).await
    });

    assert!(
        matches!(recovered, Ok(Ok(Ok(_)))),
        "runs once the write works: {recovered:?}"
    );
    assert_eq!(
        engine.block_on(session.stored_lookahead(id)).unwrap(),
        Some(crate::coinjoin::RECOVERY_LOOKAHEAD)
    );
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::Done)
    );
}

/// CoinJoin Recovery that stops right after its write, as a quit there
/// would: the next open raises the BIP44 range to the stored lookahead and
/// replays from the wallet's birth, which finds a payment to BIP44 index
/// 150 below the old checkpoint.
#[test]
fn a_recovery_scan_that_quits_after_its_write_replays_with_its_lookahead() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_spv_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = import_narrow(&engine, &session, PHRASE, 100);
    store_checkpoint(&engine, &session, id, HEIGHT);
    start_offline_spv(&engine, &session);
    let birth = birth_height(&engine, &session, id).saturating_sub(1);
    let to = bip44_address(&engine, &session, id, 150);
    let tx = pays(1, &to);
    let data = session.data_dir().to_path_buf();
    (crate::coinjoin::QUIT_AFTER_RECOVERY_WRITE_IN
        .lock()
        .unwrap())
    .push(data);

    let recovered = engine.block_on(async {
        tokio::time::timeout(
            std::time::Duration::from_secs(20),
            session.coinjoin_recovery_scan(id),
        )
        .await
    });
    assert!(
        matches!(&recovered, Ok(Err(e)) if e.to_string().contains("test: quit after the write")),
        "{recovered:?}"
    );
    assert!(gap(&engine, &session, id, bip44()) < crate::coinjoin::RECOVERY_LOOKAHEAD);

    let session = reopen(&engine, session);

    assert_eq!(
        engine.block_on(session.stored_lookahead(id)).unwrap(),
        Some(crate::coinjoin::RECOVERY_LOOKAHEAD)
    );
    assert_eq!(
        gap(&engine, &session, id, bip44()),
        crate::coinjoin::RECOVERY_LOOKAHEAD
    );
    assert_eq!(synced_height(&engine, &session, id), birth);
    assert_eq!(replay_record(&engine, &session, id), Some((birth, HEIGHT)));
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::Done)
    );
    replay(&engine, &session, id, std::slice::from_ref(&tx));
    assert_coins(
        &engine,
        &session,
        id,
        &[(OutPoint::new(tx.txid(), 0), to)],
        bip44(),
        VALUE,
    );
}

/// Review r7 finding 2: a wallet scanned to 1,000 holds a cancelled replay
/// at 800, and CoinJoin Recovery stored a wide replay owed from block 0 with
/// its lookahead before the app quit, ahead of its rescan. The next open
/// leaves the cancelled replay as it was and keeps the replay from 0 owed:
/// done is not written over it.
#[test]
fn a_cancelled_replay_above_an_owed_start_keeps_that_start_owed() {
    let (_dir, engine, session, id) = engine_wallet();
    store_checkpoint(&engine, &session, id, HEIGHT);
    engine.block_on(session.store_lookahead(id, 1_000));
    set_wide_scan(&engine, &session, id, Some(crate::keys::WideScan::From(0)));
    store_setting(&engine, &session, id, "replay", "2:1000:800:1:0");

    let session = reopen(&engine, session);

    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::From(0))
    );
    let live = session.live().unwrap();
    let record = engine.block_on(live.replay.get(id)).unwrap().unwrap();
    assert!(record.cancelled && record.reached == 800, "{record:?}");
}

/// A cancelled replay below the birth holds no lower than the birth
/// checkpoint once resumed, so a start owed above its own start but below
/// that hold stays owed: a rescan from the birth would clear the hold
/// without scanning it.
#[test]
fn a_cancelled_replay_below_the_birth_keeps_a_start_owed_below_its_hold() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = born_at_700(&engine, &session);
    set_wide_scan(
        &engine,
        &session,
        id,
        Some(crate::keys::WideScan::From(199)),
    );
    store_setting(&engine, &session, id, "replay", "2:1000:99:1:0");

    let session = reopen(&engine, session);

    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::From(199))
    );
}

/// A rescan that cannot widen a wallet without a marker (an older build's,
/// or one whose done mark was not stored) stores what it owes, from the
/// rescan's start and no later than the birth, before it scans narrow.
#[test]
fn a_rescan_that_cannot_widen_a_wallet_without_a_marker_marks_it_owed() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_spv_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = born_at_700(&engine, &session);
    set_wide_scan(&engine, &session, id, None);
    start_offline_spv(&engine, &session);

    let rescanned = failing_in(&crate::keys::FAIL_WIDEN, session.data_dir(), id, || {
        engine.block_on(session.rescan(crate::RescanFrom::WalletBirth))
    });

    rescanned.unwrap();
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::From(699))
    );
}

/// A rescan from above birth that cannot widen a wallet without a marker
/// stores the birth checkpoint, not the higher requested start.
#[test]
fn a_rescan_above_birth_that_cannot_widen_an_unmarked_wallet_marks_it_from_birth() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_spv_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = born_at_700(&engine, &session);
    set_wide_scan(&engine, &session, id, None);
    start_offline_spv(&engine, &session);

    let rescanned = failing_in(&crate::keys::FAIL_WIDEN, session.data_dir(), id, || {
        engine.block_on(session.rescan(crate::RescanFrom::Height(900)))
    });

    rescanned.unwrap();
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::From(699))
    );
}

/// The same rescan is refused when storing its marker fails.
#[test]
fn a_rescan_above_birth_of_an_unmarked_wallet_refuses_when_marker_write_fails() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_spv_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = born_at_700(&engine, &session);
    set_wide_scan(&engine, &session, id, None);
    start_offline_spv(&engine, &session);

    let rescanned = failing_in(&crate::keys::FAIL_WIDEN, session.data_dir(), id, || {
        failing_in(
            &crate::keys::FAIL_WIDE_SCAN_IO,
            session.data_dir(),
            id,
            || engine.block_on(session.rescan(crate::RescanFrom::Height(900))),
        )
    });

    assert!(rescanned.is_err(), "{rescanned:?}");
    assert_eq!(wide_scan(&engine, &session, id), None);
}

/// An attach whose stored lookahead cannot be read is refused with the
/// injected error and leaves the wide-scan marker unchanged.
#[test]
fn an_attach_whose_stored_lookahead_cannot_be_read_changes_no_marker() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = import_narrow(&engine, &session, ATTACH_PHRASE, 100);
    assert!(session.vault().delete_wallet_secret(&id.0).unwrap());
    store_checkpoint(&engine, &session, id, HEIGHT);
    set_wide_scan(&engine, &session, id, Some(crate::keys::WideScan::Done));
    let attach = || {
        engine.block_on(session.import_wallet(
            zeroize::Zeroizing::new(ATTACH_PHRASE.to_vec()),
            zeroize::Zeroizing::new(Vec::new()),
            crate::ImportOptions {
                birth_height: Some(800),
                lookahead: Some(200),
                ..Default::default()
            },
        ))
    };

    let refused = failing_in(
        &crate::keys::FAIL_RESTORE_READ,
        session.data_dir(),
        id,
        attach,
    );

    assert!(
        matches!(&refused, Err(EngineError::Storage(m)) if m.contains("test: lookahead not read")),
        "refused at the lookahead read: {refused:?}"
    );
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::Done)
    );
    assert_eq!(
        engine.block_on(session.stored_lookahead(id)).unwrap(),
        Some(30)
    );
}

/// A recovery scan of a wallet that is not open is refused before anything
/// is stored for it: its marker stays as its unload left it, not owed from
/// block 0, which would lower its birth to block 1 at the next load.
#[test]
fn a_recovery_scan_of_an_unloaded_wallet_stores_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_spv_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = born_at_700(&engine, &session);
    engine.block_on(session.unload_wallet(id)).unwrap();
    let before = wide_scan(&engine, &session, id);
    assert_ne!(before, Some(crate::keys::WideScan::From(0)));
    start_offline_spv(&engine, &session);

    let recovered = engine.block_on(session.coinjoin_recovery_scan(id));

    assert!(
        matches!(recovered, Err(EngineError::WalletNotFound(_))),
        "{recovered:?}"
    );
    assert_eq!(wide_scan(&engine, &session, id), before);
}

/// A recovery scan of a wallet id never registered here is refused with
/// nothing stored for it.
#[test]
fn a_recovery_scan_of_an_unknown_wallet_stores_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_spv_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    start_offline_spv(&engine, &session);
    let id = WalletId([7; 32]);

    let recovered = engine.block_on(session.coinjoin_recovery_scan(id));

    assert!(
        matches!(recovered, Err(EngineError::WalletNotFound(_))),
        "{recovered:?}"
    );
    assert_eq!(wide_scan(&engine, &session, id), None);
}

/// A wallet born at block 700 and scanned to 1,000.
fn born_at_700(engine: &Engine, session: &Arc<NetworkSession>) -> WalletId {
    let id = created(engine, session);
    engine.block_on(session.set_birth_height(id, 700)).unwrap();
    store_checkpoint(engine, session, id, HEIGHT);
    assert_eq!(birth_height(engine, session, id), 700);
    id
}

/// A replay stored from below the birth, by a lower birth height or a
/// rescan below it that quit before the birth was stored, lowers the birth
/// to its start when it is resumed: dash-spv scans no block below the
/// earliest birth and never certifies a wallet whose checkpoint is below
/// it, so the replay would never finish and spends would wait for good.
#[test]
fn a_replay_resumed_from_below_the_birth_lowers_the_birth_to_its_start() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = born_at_700(&engine, &session);
    store_setting(&engine, &session, id, "replay", "2:1000:99:0:0");

    let session = reopen(&engine, session);

    assert_eq!(synced_height(&engine, &session, id), 99);
    assert_eq!(birth_height(&engine, &session, id), 100);
    assert_eq!(stored_birth(&session, id), Some(100));
    assert_eq!(replay_record(&engine, &session, id), Some((99, HEIGHT)));
}

/// The birth height wallet.sqlite holds for wallet `id`.
fn stored_birth(session: &NetworkSession, id: WalletId) -> Option<u32> {
    let db_path = session.data_dir().join(crate::session::WALLET_DB_FILE);
    crate::store::stored_heights(&db_path, &id.0).unwrap().1
}

/// A replay from below the birth whose lower birth cannot be stored is not
/// resumed: the checkpoint stays, the record is kept, spends are held, and
/// a rescan from the birth lifts the hold.
#[test]
fn a_replay_below_the_birth_whose_lower_birth_cannot_be_stored_is_held() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_spv_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = born_at_700(&engine, &session);
    store_setting(&engine, &session, id, "replay", "2:1000:99:0:0");

    let data_dir = session.data_dir().to_path_buf();
    let session = failing_in(&crate::tools::FAIL_BIRTH_STORE, &data_dir, id, || {
        drop(session);
        assert!(
            engine
                .block_on(engine.close_network(DashNetwork::Regtest))
                .unwrap()
        );
        let options = crate::SessionOptions {
            no_platform: true,
            ..offline()
        };
        (engine.block_on(engine.open_network(DashNetwork::Regtest, options))).unwrap()
    });

    assert_eq!(birth_height(&engine, &session, id), 700);
    assert_eq!(stored_birth(&session, id), Some(700));
    assert_eq!(synced_height(&engine, &session, id), HEIGHT);
    assert_eq!(replay_record(&engine, &session, id), Some((99, HEIGHT)));
    let guard = engine.block_on(session.replay_guard(id, 0));
    assert!(
        matches!(guard, Err(EngineError::RescanInterrupted)),
        "{guard:?}"
    );
    start_offline_spv(&engine, &session);
    (engine.block_on(session.rescan(crate::RescanFrom::WalletBirth))).unwrap();
    let guard = engine.block_on(session.replay_guard(id, 0));
    assert!(
        matches!(guard, Err(EngineError::RescanInProgress)),
        "{guard:?}"
    );
}

/// A session open whose widening fails under a replay from below the birth
/// owes the wide scan from the replay's start, where the resume rescans
/// from, not from the old birth: the next open replays it from there.
#[test]
fn a_failed_widening_under_a_replay_below_the_birth_owes_from_its_start() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = born_at_700(&engine, &session);
    set_wide_scan(&engine, &session, id, Some(crate::keys::WideScan::Done));
    store_setting(&engine, &session, id, "replay", "2:1000:99:0:0");

    let data_dir = session.data_dir().to_path_buf();
    let session = failing_in(&crate::keys::FAIL_WIDEN, &data_dir, id, || {
        reopen(&engine, session)
    });

    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::From(99))
    );
    let session = reopen(&engine, session);
    assert_eq!(synced_height(&engine, &session, id), 99);
    assert_eq!(replay_record(&engine, &session, id), Some((99, HEIGHT)));
}

fn fail_replay_writes(session: &NetworkSession, fail: bool) {
    (session.live().unwrap().replay.fail_writes).store(fail, std::sync::atomic::Ordering::SeqCst);
}

/// SPV scanned wallet `id` past `HEIGHT` again: the rescan, or the new
/// chain's scan above a fork, is done, and its replay record with it.
fn scanned_past_the_tip(engine: &Engine, session: &NetworkSession, id: WalletId) {
    store_checkpoint(engine, session, id, HEIGHT + 1);
    assert_eq!(replay_record(engine, session, id), None);
}

/// After a healthy open, wallet `id` is replayed from `from`, and a CoinJoin
/// payment past index 99 in block `paid_at` above it is found.
fn assert_replays_a_deep_coinjoin_payment(
    engine: &Engine,
    session: &NetworkSession,
    id: WalletId,
    from: u32,
    paid_at: u32,
) {
    assert_eq!(synced_height(engine, session, id), from);
    assert!(from < paid_at);
    let to = coinjoin_addresses(engine, session, id, &[150]).remove(0);
    let paid = pays(1, &to);
    replay_at(engine, session, id, std::slice::from_ref(&paid), paid_at);
    assert_coins(
        engine,
        session,
        id,
        &[(OutPoint::new(paid.txid(), 0), to)],
        cj(),
        VALUE,
    );
}

/// #1235: a lower birth height whose rescan cannot widen the CoinJoin
/// pools owes the wide scan from the new birth's checkpoint. The rescan
/// matches blocks 100 to 1,000 with narrow pools; a payment past index 99
/// in block 500 stays hidden unless the next open replays from there, not
/// from the start the marker owed before (1,000).
#[test]
fn a_lower_birth_height_that_cannot_widen_owes_the_wide_scan_from_its_checkpoint() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = born_at_700(&engine, &session);
    set_wide_scan(&engine, &session, id, Some(crate::keys::WideScan::Done));
    let data_dir = session.data_dir().to_path_buf();
    let session = failing_in(&crate::keys::FAIL_WIDEN, &data_dir, id, || {
        reopen(&engine, session)
    });
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::From(HEIGHT))
    );

    let set = failing_in(&crate::keys::FAIL_WIDEN, session.data_dir(), id, || {
        engine.block_on(session.set_birth_height(id, 100))
    });

    set.unwrap();
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::From(99))
    );
    scanned_past_the_tip(&engine, &session, id);
    let session = reopen(&engine, session);
    assert_replays_a_deep_coinjoin_payment(&engine, &session, id, 99, 500);
}

/// #1236: a fork below a pending marker's start lowers the marker to the
/// fork. The new chain's blocks 991 to 1,000 are matched with the narrow
/// pools; a payment past index 99 in replacement block 995 stays hidden
/// unless the next open replays from 990, not from 1,000.
#[test]
fn a_fork_below_a_pending_marker_lowers_it_to_the_fork() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = created(&engine, &session);
    store_checkpoint(&engine, &session, id, HEIGHT);
    set_wide_scan(&engine, &session, id, Some(crate::keys::WideScan::Done));
    let data_dir = session.data_dir().to_path_buf();
    let session = failing_in(&crate::keys::FAIL_WIDEN, &data_dir, id, || {
        reopen(&engine, session)
    });
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::From(HEIGHT))
    );

    fork_to(&engine, &session, id, 990);

    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::From(990))
    );
    scanned_past_the_tip(&engine, &session, id);
    let session = reopen(&engine, session);
    assert_replays_a_deep_coinjoin_payment(&engine, &session, id, 990, 995);
}

/// A fork done and a marker owed in full stay as they are: a `Done` marker
/// is not lowered, and neither is a start at or below the fork.
#[test]
fn a_fork_lowers_no_done_marker_and_no_start_at_or_below_it() {
    for marker in [
        crate::keys::WideScan::Done,
        crate::keys::WideScan::From(990),
        crate::keys::WideScan::From(500),
        crate::keys::WideScan::Birth,
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (engine, session) = open_engine(dir.path().join("data"));
        create_vault(&engine, &session);
        let id = created(&engine, &session);
        store_checkpoint(&engine, &session, id, HEIGHT);
        set_wide_scan(&engine, &session, id, Some(marker));

        fork_to(&engine, &session, id, 990);

        assert_eq!(wide_scan(&engine, &session, id), Some(marker), "{marker:?}");
    }
}

/// A fork truncates wallet `id`'s chain to `height`, as dash-spv does: the
/// hub hears it and the replay records apply it.
fn fork_to(engine: &Engine, session: &NetworkSession, id: WalletId, height: u32) {
    use dash_spv::EventHandler;
    use platform_wallet::key_wallet_manager::WalletInterface;
    let manager = session.manager().unwrap();
    let events: Vec<platform_wallet::events::WalletEvent> = engine.block_on(async move {
        let wm = manager.wallet_manager_arc();
        let mut wm = wm.write().await;
        let mut rx = wm.subscribe_events();
        wm.truncate_above(height).unwrap();
        std::iter::from_fn(|| rx.try_recv().ok()).collect()
    });
    assert!(!events.is_empty());
    for event in &events {
        session.hub.on_wallet_event(event);
    }
    session.hub.settle_rereads();
    engine.block_on(session.live().unwrap().replay.settled());
    assert_eq!(synced_height(engine, session, id), height);
}

/// Review r7 finding 4: a birth height lowered below the checkpoint stores
/// its rescan before the birth. When the rescan cannot be stored, the birth
/// stays, so no open trusts the old checkpoint under the lower birth.
#[test]
fn a_lower_birth_height_whose_rescan_cannot_be_stored_is_not_stored() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = born_at_700(&engine, &session);

    fail_replay_writes(&session, true);
    let set = engine.block_on(session.set_birth_height(id, 100));
    fail_replay_writes(&session, false);

    assert!(set.is_err());
    assert_eq!(birth_height(&engine, &session, id), 700);
    let session = reopen(&engine, session);
    assert_eq!(birth_height(&engine, &session, id), 700);
}

/// Review r7 finding 4: a lower birth height asked for while a rescan runs
/// is refused before anything is stored.
#[test]
fn a_lower_birth_height_during_a_rescan_is_refused_before_it_is_stored() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_spv_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = born_at_700(&engine, &session);
    start_offline_spv(&engine, &session);
    engine
        .block_on(session.rescan(crate::RescanFrom::Height(900)))
        .unwrap();

    let set = engine.block_on(session.set_birth_height(id, 100));

    assert!(matches!(set, Err(EngineError::RescanInProgress)), "{set:?}");
    assert_eq!(birth_height(&engine, &session, id), 700);
}

/// Review r7 finding 4: a rescan from below the birth stores its replay
/// before the lower birth; when the replay cannot be stored, the birth
/// stays.
#[test]
fn a_rescan_below_the_birth_whose_replay_cannot_be_stored_keeps_the_birth() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_spv_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = born_at_700(&engine, &session);
    start_offline_spv(&engine, &session);

    fail_replay_writes(&session, true);
    let rescanned = engine.block_on(session.rescan(crate::RescanFrom::Height(100)));
    fail_replay_writes(&session, false);

    assert!(rescanned.is_err());
    assert_eq!(birth_height(&engine, &session, id), 700);
}

/// Review r7 finding 5a: a session open that cannot read a wallet's marker
/// treats it as owed: the wallet is replayed from its birth, though its
/// widening succeeds, and the marker it could not read is not overwritten
/// with done. Here that marker owed a replay from block 100.
#[test]
fn a_marker_that_cannot_be_read_at_open_is_owed_from_the_birth() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = import_phrase(&engine, &session, MARKER_READ_PHRASE, 0).unwrap();
    store_checkpoint(&engine, &session, id, HEIGHT);
    set_wide_scan(
        &engine,
        &session,
        id,
        Some(crate::keys::WideScan::From(100)),
    );

    let data_dir = session.data_dir().to_path_buf();
    let session = failing_in(&crate::keys::FAIL_WIDE_SCAN_READ, &data_dir, id, || {
        reopen(&engine, session)
    });

    assert_eq!(synced_height(&engine, &session, id), 0);
    assert_eq!(replay_record(&engine, &session, id), Some((0, HEIGHT)));
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::From(100))
    );
}

/// Review r7 finding 5b: a backup whose lookahead is present but malformed
/// is refused as corrupt before its wallet is registered, as one with a
/// malformed legacy range is: it is not restored as having none.
#[test]
fn a_backup_with_a_malformed_lookahead_is_refused_before_registration() {
    let dir = tempfile::tempdir().unwrap();
    let backup = dir.path().join("w.dwbackup");
    let pass = || Some(zeroize::Zeroizing::new(b"bk".to_vec()));
    let id = {
        let (engine, session) = open_engine(dir.path().join("a"));
        create_vault(&engine, &session);
        let id = created(&engine, &session);
        store_setting(
            &engine,
            &session,
            id,
            crate::keys::LOOKAHEAD_SETTING,
            "two hundred",
        );
        engine
            .block_on(session.backup_wallet(id, backup.clone(), pass()))
            .unwrap();
        id
    };
    let (engine, session) = open_engine(dir.path().join("b"));
    create_vault(&engine, &session);

    let restored = engine.block_on(session.restore_backup(backup, pass()));

    assert!(restored.is_err(), "{restored:?}");
    assert!(
        engine
            .block_on(session.manager().unwrap().get_wallet(&id.0))
            .is_none()
    );
    assert!(!session.vault().has_wallet_secret(&id.0));
}

/// A rescan that can neither widen a wallet's pools nor store its marker is
/// refused before anything is rewound narrow.
#[test]
fn a_rescan_that_cannot_mark_a_wallet_it_cannot_widen_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_spv_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let w = created(&engine, &session);
    store_checkpoint(&engine, &session, w, HEIGHT);
    start_offline_spv(&engine, &session);

    let rescanned = failing_in(&crate::keys::FAIL_WIDEN, session.data_dir(), w, || {
        failing_in(
            &crate::keys::FAIL_WIDE_SCAN_IO,
            session.data_dir(),
            w,
            || engine.block_on(session.rescan(crate::RescanFrom::Height(500))),
        )
    });

    assert!(rescanned.is_err());
    assert_eq!(synced_height(&engine, &session, w), HEIGHT);
}

/// A wallet an older build restored and scanned, whose only CoinJoin use
/// is a payment to index 100 in a block that matched nothing else of it:
/// nothing on disk shows that use, and its first open still replays it once
/// from its birth, which finds the coin.
#[test]
fn an_older_build_wallet_whose_only_coinjoin_payment_left_no_trace_is_replayed() {
    let (_dir, engine, session, id) = engine_wallet();
    let to = coinjoin_addresses(&engine, &session, id, &[100]).remove(0);
    let tx = pays(1, &to);
    store_checkpoint(&engine, &session, id, HEIGHT + 300);
    set_wide_scan(&engine, &session, id, None);

    let session = reopen(&engine, session);

    assert_eq!(synced_height(&engine, &session, id), 0);
    assert_eq!(
        replay_record(&engine, &session, id),
        Some((0, HEIGHT + 300))
    );
    replay(&engine, &session, id, std::slice::from_ref(&tx));
    assert_coins(
        &engine,
        &session,
        id,
        &[(OutPoint::new(tx.txid(), 0), to)],
        cj(),
        VALUE,
    );
}

/// A watch-only wallet an older build scanned 30 addresses ahead is replayed
/// once from its birth with the whole window, as a restored one.
#[test]
fn an_older_build_watch_only_wallet_is_replayed_with_the_whole_window() {
    use key_wallet::bip32::{DerivationPath, ExtendedPrivKey, ExtendedPubKey};
    let (_dir, engine, session, _) = engine_wallet();
    let master = ExtendedPrivKey::new_master(dashcore::Network::Regtest, &[9; 64]).unwrap();
    let path: DerivationPath = "m/44'/1'/0'".parse().unwrap();
    let xpub = ExtendedPubKey::from_priv(&master.derive_priv(&path).unwrap());
    let id = engine
        .block_on(session.import_watch_only(xpub.to_string(), Default::default()))
        .unwrap();
    store_checkpoint(&engine, &session, id, HEIGHT + 300);
    set_wide_scan(&engine, &session, id, None);
    engine
        .block_on(session.set_lookahead_row(id, None))
        .unwrap();

    let session = reopen(&engine, session);

    assert_eq!(gap(&engine, &session, id, bip44()), 1_000);
    assert_eq!(synced_height(&engine, &session, id), 0);
    assert_eq!(
        replay_record(&engine, &session, id),
        Some((0, HEIGHT + 300))
    );
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::Done)
    );
}

/// A wallet an older build scanned, left off the start-up list, is loaded;
/// SPV commits a batch with its narrow pools and the app quits before they
/// are widened. The next open replays it from its birth, below that batch.
#[test]
fn an_older_build_wallet_loaded_then_quit_before_widening_is_replayed_from_its_birth() {
    use platform_wallet::key_wallet_manager::WalletInterface;
    let (_dir, engine, session, id) = engine_wallet();
    store_checkpoint(&engine, &session, id, HEIGHT);
    engine.block_on(session.unload_wallet(id)).unwrap();
    set_wide_scan(&engine, &session, id, None);
    {
        let live = session.live().unwrap();
        let wm = live.manager.wallet_manager_arc();
        *session.hub.on_published.lock().unwrap() = Some(Box::new(move |wallet| {
            let mut wm = wm.try_write().expect("published, the manager unlocked");
            wm.update_wallet_synced_height(&wallet.0, HEIGHT + 50);
            wm.update_wallet_last_processed_height(&wallet.0, HEIGHT + 50);
            true
        }));
    }

    let quit = engine.block_on(session.load_wallet(id)).unwrap_err();
    assert!(
        quit.to_string().contains("quit after the publish"),
        "{quit}"
    );
    store_synced_only(&session, id, HEIGHT + 50);
    let session = reopen(&engine, session);
    if session.live().unwrap().store.is_unloaded(&id.0) {
        engine.block_on(session.load_wallet(id)).unwrap();
    }

    assert_eq!(synced_height(&engine, &session, id), 0);
    assert_eq!(replay_record(&engine, &session, id), Some((0, HEIGHT + 50)));
}

/// #172: 0.3.0 could store `done` for a wallet an older build scanned
/// without replaying it. That marker reads as none: the open replays the
/// wallet once from its birth and stores this build's `done`.
#[test]
fn a_done_marker_an_older_build_stored_is_decided_again() {
    let (_dir, engine, session, id) = engine_wallet();
    store_checkpoint(&engine, &session, id, HEIGHT + 300);
    let scope = dw_appdb::local_scope(&id.to_string());
    engine
        .block_on(session.appdb_op(move |db| {
            db.set_setting(&scope, crate::keys::WIDE_SCAN_SETTING, Some("done"))
        }))
        .unwrap();
    assert_eq!(wide_scan(&engine, &session, id), None);

    let session = reopen(&engine, session);

    assert_eq!(synced_height(&engine, &session, id), 0);
    assert_eq!(
        replay_record(&engine, &session, id),
        Some((0, HEIGHT + 300))
    );
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::Done)
    );
}

fn store_marker(engine: &Engine, session: &NetworkSession, id: WalletId, value: &'static str) {
    let scope = dw_appdb::local_scope(&id.to_string());
    engine
        .block_on(session.appdb_op(move |db| {
            db.set_setting(&scope, crate::keys::WIDE_SCAN_SETTING, Some(value))
        }))
        .unwrap();
}

/// #172: an unload turned 0.3.0's `done` into a bare height above the
/// birth. That height is owed from no higher than the birth.
#[test]
fn a_height_marker_an_older_build_stored_is_owed_from_the_birth() {
    let (_dir, engine, session, id) = engine_wallet();
    store_checkpoint(&engine, &session, id, HEIGHT + 300);
    store_marker(&engine, &session, id, "1200");
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::Legacy(1200))
    );

    let session = reopen(&engine, session);

    assert_eq!(synced_height(&engine, &session, id), 0);
    assert_eq!(
        replay_record(&engine, &session, id),
        Some((0, HEIGHT + 300))
    );
}

/// #172: a load notes the wallet's narrow start over an older build's bare
/// height without trusting it: under a cancelled replay holding at 800,
/// the wallet stays owed from its birth, not marked done.
#[test]
fn a_load_keeps_an_older_build_height_marker_owed_from_the_birth() {
    let (_dir, engine, session, id) = engine_wallet();
    store_checkpoint(&engine, &session, id, HEIGHT + 300);
    store_setting(&engine, &session, id, "replay", "2:1300:800:1:0");
    let session = reopen(&engine, session);
    engine.block_on(session.unload_wallet(id)).unwrap();
    store_marker(&engine, &session, id, "1200");

    engine.block_on(session.load_wallet(id)).unwrap();

    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::Legacy(800))
    );
}

/// #172: an older-build wallet owed a replay from its birth, under a
/// cancelled replay that holds at 800, stays owed from the birth when its
/// pools cannot widen, not from the checkpoint.
#[test]
fn a_failed_widening_under_a_cancelled_hold_keeps_the_birth_owed() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = created(&engine, &session);
    store_checkpoint(&engine, &session, id, HEIGHT);
    set_wide_scan(&engine, &session, id, None);
    store_setting(&engine, &session, id, "replay", "2:1000:800:1:0");
    let birth = birth_height(&engine, &session, id).saturating_sub(1);
    assert!(birth < 800, "{birth}");

    let data_dir = session.data_dir().to_path_buf();
    let session = failing_in(&crate::keys::FAIL_WIDEN, &data_dir, id, || {
        reopen(&engine, session)
    });

    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::From(birth))
    );
}

/// Wallets the hook tests below import: no other test imports them.
const ATTACH_PHRASE: &[u8] = b"zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo wrong";
const IMPORT_READ_PHRASE: &[u8] = b"all all all all all all all all all all all all";

fn import_phrase(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    phrase: &[u8],
    birth: u32,
) -> Result<WalletId, EngineError> {
    engine.block_on(session.import_wallet(
        zeroize::Zeroizing::new(phrase.to_vec()),
        zeroize::Zeroizing::new(Vec::new()),
        crate::ImportOptions {
            birth_height: Some(birth),
            ..Default::default()
        },
    ))
}

/// [`import_phrase`] with key-wallet's default lookahead of 30.
fn import_narrow(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    phrase: &[u8],
    birth: u32,
) -> WalletId {
    engine
        .block_on(session.import_wallet(
            zeroize::Zeroizing::new(phrase.to_vec()),
            zeroize::Zeroizing::new(Vec::new()),
            crate::ImportOptions {
                birth_height: Some(birth),
                lookahead: Some(30),
                ..Default::default()
            },
        ))
        .unwrap()
}

/// The BIP44 account's receive address at `index`, derived on a copy of its
/// pool.
fn bip44_address(engine: &Engine, session: &NetworkSession, id: WalletId, index: u32) -> Address {
    engine.block_on(async {
        let manager = session.manager().unwrap();
        let wm = manager.wallet_manager_arc();
        let wm = wm.read().await;
        let wallet = wm.get_wallet(&id.0).unwrap();
        let info = &wm.get_wallet_info(&id.0).unwrap().core_wallet;
        let mut pool = (info.accounts.funds_account(&bip44()).unwrap())
            .managed_account_type()
            .address_pools()[0]
            .clone();
        let have = pool.highest_generated().unwrap_or(0);
        if index > have {
            pool.generate_addresses(index - have, &wallet.key_source_for_account(bip44()))
                .unwrap();
        }
        pool.address_at_index(index).unwrap()
    })
}

/// Review r2 finding 1: a replay from 0 to 1,000 is recorded and the wallet
/// marked done, and the app quits before the replay reaches block 500, which
/// holds a payment past the narrow pool. The next open cannot widen: it
/// stores the replay's start, not the loaded checkpoint, before SPV may
/// finish that replay with narrow pools. The open after that, healthy,
/// replays from there and finds the payment.
#[test]
fn a_start_that_cannot_widen_keeps_an_unfinished_replays_start() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = created(&engine, &session);
    let to = coinjoin_addresses(&engine, &session, id, &[100]).remove(0);
    let tx = pays(1, &to);
    store_checkpoint(&engine, &session, id, HEIGHT);
    set_wide_scan(&engine, &session, id, Some(crate::keys::WideScan::Birth));
    let session = reopen(&engine, session);
    assert_eq!(replay_record(&engine, &session, id), Some((0, HEIGHT)));
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::Done)
    );
    // The app quits before SPV commits a batch of the replay: the store
    // still reads 1,000, and the record still starts at 0.
    store_synced_only(&session, id, HEIGHT);
    assert_eq!(replay_record(&engine, &session, id), Some((0, HEIGHT)));

    let data_dir = session.data_dir().to_path_buf();
    let session = failing_in(&crate::keys::FAIL_WIDEN, &data_dir, id, || {
        reopen(&engine, session)
    });

    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::From(0))
    );
    // SPV finishes the replay with the narrow pools.
    store_checkpoint(&engine, &session, id, HEIGHT + 1);
    assert_eq!(replay_record(&engine, &session, id), None);
    let session = reopen(&engine, session);
    assert_eq!(synced_height(&engine, &session, id), 0);
    replay_at(&engine, &session, id, std::slice::from_ref(&tx), 500);
    assert_coins(
        &engine,
        &session,
        id,
        &[(OutPoint::new(tx.txid(), 0), to)],
        cj(),
        VALUE,
    );
}

/// Review r2 finding 2: keys attached to a watch-only wallet marked done,
/// with a lookahead of 200, whose replay obligation cannot be stored, store
/// no lookahead either: the done marker never stands beside the wider
/// range. Attached again, with a start above the wallet's birth, the replay
/// starts at the birth, the earlier, and finds a payment to receive index
/// 150 in block 500.
#[test]
fn an_attach_stores_its_replay_before_its_lookahead() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = import_narrow(&engine, &session, ATTACH_PHRASE, 100);
    assert!(session.vault().delete_wallet_secret(&id.0).unwrap());
    let to = bip44_address(&engine, &session, id, 150);
    let tx = pays(4, &to);
    store_checkpoint(&engine, &session, id, HEIGHT);
    set_wide_scan(&engine, &session, id, Some(crate::keys::WideScan::Done));
    let attach = || {
        engine.block_on(session.import_wallet(
            zeroize::Zeroizing::new(ATTACH_PHRASE.to_vec()),
            zeroize::Zeroizing::new(Vec::new()),
            crate::ImportOptions {
                birth_height: Some(800),
                lookahead: Some(200),
                ..Default::default()
            },
        ))
    };

    let refused = failing_in(
        &crate::keys::FAIL_WIDE_SCAN_IO,
        session.data_dir(),
        id,
        attach,
    );

    assert!(refused.is_err());
    assert_eq!(
        engine.block_on(session.stored_lookahead(id)).unwrap(),
        Some(30)
    );
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::Done)
    );
    assert_eq!(attach().unwrap(), id);
    assert!(synced_height(&engine, &session, id) < 500);
    assert_eq!(gap(&engine, &session, id, bip44()), 200);
    replay_at(&engine, &session, id, std::slice::from_ref(&tx), 500);
    assert_coins(
        &engine,
        &session,
        id,
        &[(OutPoint::new(tx.txid(), 0), to)],
        bip44(),
        VALUE,
    );
}

/// CoinJoin Recovery whose wide-scan marker cannot be read is refused
/// before it stores anything.
#[test]
fn a_recovery_scan_whose_marker_cannot_be_read_stores_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_spv_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = import_narrow(&engine, &session, PHRASE, 100);
    store_checkpoint(&engine, &session, id, HEIGHT);
    start_offline_spv(&engine, &session);

    let recovered = failing_in(
        &crate::keys::FAIL_WIDE_SCAN_IO,
        session.data_dir(),
        id,
        || {
            engine.block_on(async {
                tokio::time::timeout(
                    std::time::Duration::from_secs(20),
                    session.coinjoin_recovery_scan(id),
                )
                .await
            })
        },
    );

    assert!(
        matches!(&recovered, Ok(Err(e)) if e.to_string().contains("test: marker not read")),
        "refused at the read: {recovered:?}"
    );
    assert_eq!(
        engine.block_on(session.stored_lookahead(id)).unwrap(),
        Some(30)
    );
    assert_eq!(replay_record(&engine, &session, id), None);
}

/// Review r2 finding 4: a birth height that cannot be stored leaves the
/// wallet's birth in memory as it was.
#[test]
fn a_birth_height_that_cannot_be_stored_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = created(&engine, &session);
    store_checkpoint(&engine, &session, id, HEIGHT);
    let before = birth_height(&engine, &session, id);

    let set = failing_in(
        &crate::tools::FAIL_BIRTH_STORE,
        session.data_dir(),
        id,
        || engine.block_on(session.set_birth_height(id, before + 500)),
    );

    assert!(set.is_err());
    assert_eq!(birth_height(&engine, &session, id), before);
    let session = reopen(&engine, session);
    assert_eq!(birth_height(&engine, &session, id), before);
}

/// Review r2 finding 5: a rescan from block 500 of a wallet whose stored
/// lookahead cannot be applied, marked from 1,000, lowers its marker to 499
/// though its CoinJoin pools widen: the rescan scans 500 to 1,000 with a
/// narrow BIP44 pool.
#[test]
fn a_rescan_with_a_range_it_cannot_apply_marks_the_wallet_from_its_start() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_spv_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = created(&engine, &session);
    engine.block_on(session.store_lookahead(id, 200));
    store_checkpoint(&engine, &session, id, HEIGHT);
    set_wide_scan(
        &engine,
        &session,
        id,
        Some(crate::keys::WideScan::From(HEIGHT)),
    );
    start_offline_spv(&engine, &session);

    let rescanned = failing_in(
        &crate::keys::FAIL_RESTORE_READ,
        session.data_dir(),
        id,
        || engine.block_on(session.rescan(crate::RescanFrom::Height(500))),
    );

    rescanned.unwrap();
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::From(499))
    );
}

/// Review r2 finding 5: a rescan refused because one runs changes no
/// marker.
#[test]
fn a_refused_second_rescan_changes_no_marker() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_spv_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = created(&engine, &session);
    store_checkpoint(&engine, &session, id, HEIGHT);
    set_wide_scan(&engine, &session, id, Some(crate::keys::WideScan::Done));
    start_offline_spv(&engine, &session);
    engine
        .block_on(session.rescan(crate::RescanFrom::Height(900)))
        .unwrap();

    let second = failing_in(&crate::keys::FAIL_WIDEN, session.data_dir(), id, || {
        engine.block_on(session.rescan(crate::RescanFrom::Height(500)))
    });

    assert!(
        matches!(second, Err(EngineError::RescanInProgress)),
        "{second:?}"
    );
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::Done)
    );
}

/// Review r2 finding 6: a seed import that cannot read the marker already
/// stored for its wallet is refused, and registers nothing.
#[test]
fn an_import_that_cannot_read_the_previous_marker_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let secret = dw_vault::mnemonic::derive_secret(IMPORT_READ_PHRASE, b"", false).unwrap();
    let id = WalletId(
        dw_vault::mnemonic::wallet_id_for_seed(&secret.seed, dashcore::Network::Regtest).unwrap(),
    );
    set_wide_scan(&engine, &session, id, Some(crate::keys::WideScan::From(5)));

    let imported = failing_in(
        &crate::keys::FAIL_WIDE_SCAN_READ,
        session.data_dir(),
        id,
        || import_phrase(&engine, &session, IMPORT_READ_PHRASE, 0),
    );

    assert!(imported.is_err());
    assert!(!session.vault().has_wallet_secret(&id.0));
    assert!(
        engine
            .block_on(session.manager().unwrap().get_wallet(&id.0))
            .is_none()
    );
}

/// Review r2 finding 6: as above, for a watch-only import.
#[test]
fn a_watch_only_import_that_cannot_read_the_previous_marker_is_refused() {
    use key_wallet::bip32::{DerivationPath, ExtendedPrivKey, ExtendedPubKey};
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let master = ExtendedPrivKey::new_master(dashcore::Network::Regtest, &[13; 64]).unwrap();
    let path: DerivationPath = "m/44'/1'/0'".parse().unwrap();
    let xpub = ExtendedPubKey::from_priv(&master.derive_priv(&path).unwrap());
    let id = crate::multiwallet::watch_only_wallet_id(&xpub, dashcore::Network::Regtest);
    set_wide_scan(&engine, &session, id, Some(crate::keys::WideScan::From(5)));

    let imported = failing_in(
        &crate::keys::FAIL_WIDE_SCAN_READ,
        session.data_dir(),
        id,
        || {
            engine.block_on(
                session.import_watch_only(xpub.to_string(), crate::WatchOnlyOptions::default()),
            )
        },
    );

    assert!(imported.is_err());
    assert!(
        engine
            .block_on(session.manager().unwrap().get_wallet(&id.0))
            .is_none()
    );
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::From(5))
    );
}

fn store_setting(
    engine: &Engine,
    session: &NetworkSession,
    id: WalletId,
    key: &'static str,
    value: &'static str,
) {
    let scope = id.to_string();
    engine
        .block_on(session.appdb_op(move |db| db.set_setting(&scope, key, Some(value))))
        .unwrap();
}

/// Review r2 finding 6: a malformed stored lookahead is not "none stored":
/// the wallet's pending marker stays.
#[test]
fn a_malformed_stored_lookahead_keeps_the_marker() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = created(&engine, &session);
    store_setting(
        &engine,
        &session,
        id,
        crate::keys::LOOKAHEAD_SETTING,
        "two hundred",
    );
    set_wide_scan(&engine, &session, id, Some(crate::keys::WideScan::Birth));

    let session = reopen(&engine, session);

    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::Birth)
    );
    assert!(session.wallet_info(&id).unwrap().raised_lookahead);
}

/// Review r2 finding 6: a malformed stored legacy range is not "none
/// stored" either.
#[test]
fn a_malformed_stored_range_keeps_the_marker() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = created(&engine, &session);
    store_setting(&engine, &session, id, crate::compat::ISSUED_SETTING, "12;x");
    set_wide_scan(&engine, &session, id, Some(crate::keys::WideScan::Birth));

    let session = reopen(&engine, session);

    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::Birth)
    );
}

/// The upgrade rule: a wallet an older build scanned whose stored CoinJoin
/// pool has an address marked used is replayed once from its birth.
#[test]
fn an_older_build_wallet_with_a_used_coinjoin_pool_row_is_replayed() {
    let (_dir, engine, session, id) = engine_wallet();
    store_checkpoint(&engine, &session, id, HEIGHT + 300);
    set_wide_scan(&engine, &session, id, None);
    let db_path = session.data_dir().join(crate::session::WALLET_DB_FILE);
    drop(session);
    assert!(
        engine
            .block_on(engine.close_network(DashNetwork::Regtest))
            .unwrap()
    );
    let db = rusqlite::Connection::open(&db_path).unwrap();
    let marked = db
        .execute(
            "UPDATE core_address_pool SET used = 1 WHERE wallet_id = ?1 \
             AND account_type = 'coinjoin' AND pool_type = 0 AND address_index = 3",
            [&id.0[..]],
        )
        .unwrap();
    assert_eq!(marked, 1, "the stored pool row");
    drop(db);

    let session = engine
        .block_on(engine.open_network(DashNetwork::Regtest, offline()))
        .unwrap();

    assert_eq!(synced_height(&engine, &session, id), 0);
    assert_eq!(
        replay_record(&engine, &session, id),
        Some((0, HEIGHT + 300))
    );
}

/// The upgrade rule: a wallet an older build scanned with a raised
/// lookahead is replayed once from its birth, though its CoinJoin account
/// shows no use.
#[test]
fn an_older_build_wallet_with_a_raised_lookahead_is_replayed() {
    let (_dir, engine, session, id) = engine_wallet();
    engine.block_on(session.store_lookahead(id, 200));
    store_checkpoint(&engine, &session, id, HEIGHT + 300);
    set_wide_scan(&engine, &session, id, None);

    let session = reopen(&engine, session);

    assert_eq!(synced_height(&engine, &session, id), 0);
    assert_eq!(
        replay_record(&engine, &session, id),
        Some((0, HEIGHT + 300))
    );
}

/// Review r2 finding 1, on a load: a wallet opened unloaded whose replay
/// from 0 is unfinished, and whose store still reads 1,000, is marked from
/// the replay's start before the load publishes it. A quit right after the
/// publish leaves that mark.
#[test]
fn a_load_notes_an_unfinished_replays_start_before_it_publishes() {
    let (_dir, engine, session, id) = engine_wallet();
    let _stays_on_the_list = created(&engine, &session);
    store_checkpoint(&engine, &session, id, HEIGHT);
    engine
        .block_on(session.set_load_on_startup(id, false))
        .unwrap();
    let session = reopen(&engine, session);
    assert!(session.live().unwrap().store.is_unloaded(&id.0));
    let live = session.live().unwrap();
    engine
        .block_on(live.replay.note_rewind(id, 0, HEIGHT, 0))
        .unwrap();
    *session.hub.on_published.lock().unwrap() = Some(Box::new(|_| true));

    assert!(engine.block_on(session.load_wallet(id)).is_err());

    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::From(0))
    );
}

/// PHRASE's wallet id, as an import derives it.
fn phrase_id() -> WalletId {
    let secret = dw_vault::mnemonic::derive_secret(PHRASE, b"", false).unwrap();
    WalletId(
        dw_vault::mnemonic::wallet_id_for_seed(&secret.seed, dashcore::Network::Regtest).unwrap(),
    )
}

/// F-B: keys attached while the vault is unlocked for mixing only are
/// refused, and the marker and lookahead they replaced are back: a reopen
/// neither lowers the birth nor replays.
#[test]
fn an_attach_the_vault_refuses_leaves_nothing_behind() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    engine
        .block_on(session.vault_op(|v| v.create(Some(b"pw"))))
        .unwrap();
    let id = import_narrow(&engine, &session, PHRASE, HEIGHT);
    assert!(session.vault().delete_wallet_secret(&id.0).unwrap());
    store_checkpoint(&engine, &session, id, HEIGHT + 100);
    set_wide_scan(&engine, &session, id, Some(crate::keys::WideScan::Done));
    session.vault().lock();
    (session.vault())
        .unlock(b"pw", dw_vault::UnlockScope::MixingOnly)
        .unwrap();

    let refused = engine.block_on(session.import_wallet(
        zeroize::Zeroizing::new(PHRASE.to_vec()),
        zeroize::Zeroizing::new(Vec::new()),
        crate::ImportOptions {
            birth_height: Some(0),
            lookahead: Some(200),
            ..Default::default()
        },
    ));

    assert!(refused.is_err());
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::Done)
    );
    assert_eq!(
        engine.block_on(session.stored_lookahead(id)).unwrap(),
        Some(30)
    );
    let session = reopen(&engine, session);
    assert_eq!(birth_height(&engine, &session, id), HEIGHT);
    assert_eq!(replay_record(&engine, &session, id), None);
}

/// Keys attached while an unencrypted vault's data key is not in memory
/// and its OS store is unavailable are refused before anything is written,
/// and the marker, lookahead and birth they changed are back, as for a
/// vault unlocked for mixing only.
#[test]
fn an_attach_the_os_store_refuses_leaves_nothing_behind() {
    use crate::EngineConfig;
    use dw_vault::{KdfParams, KdfPolicy, MemoryOsStore, VaultConfig};
    let dir = tempfile::tempdir().unwrap();
    let engine_with = |store: MemoryOsStore| {
        let config = EngineConfig {
            data_root: dir.path().join("data"),
            worker_threads: Some(2),
            vault: VaultConfig {
                kdf: KdfPolicy::Fixed(KdfParams::TEST),
                os_store: Arc::new(store),
                ..Default::default()
            },
        };
        let engine = Engine::new(config, Arc::new(Silent)).unwrap();
        let session = engine
            .block_on(engine.open_network(DashNetwork::Regtest, offline()))
            .unwrap();
        (engine, session)
    };
    let (engine, session) = engine_with(MemoryOsStore::new());
    create_vault(&engine, &session);
    let id = import_narrow(&engine, &session, PHRASE, HEIGHT);
    assert!(session.vault().delete_wallet_secret(&id.0).unwrap());
    store_checkpoint(&engine, &session, id, HEIGHT + 100);
    set_wide_scan(&engine, &session, id, Some(crate::keys::WideScan::Done));
    drop(session);
    engine.block_on(engine.shutdown()).unwrap();
    drop(engine);
    let (engine, session) = engine_with(MemoryOsStore::unavailable());

    let refused = engine.block_on(session.import_wallet(
        zeroize::Zeroizing::new(PHRASE.to_vec()),
        zeroize::Zeroizing::new(Vec::new()),
        crate::ImportOptions {
            birth_height: Some(0),
            lookahead: Some(200),
            ..Default::default()
        },
    ));

    assert!(
        matches!(
            refused,
            Err(EngineError::Vault(
                dw_vault::VaultError::OsStoreUnavailable(_)
            ))
        ),
        "{refused:?}"
    );
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::Done)
    );
    assert_eq!(
        engine.block_on(session.stored_lookahead(id)).unwrap(),
        Some(30)
    );
    assert_eq!(birth_height(&engine, &session, id), HEIGHT);
    assert_eq!(stored_birth(&session, id), Some(HEIGHT));
    let session = reopen(&engine, session);
    assert_eq!(birth_height(&engine, &session, id), HEIGHT);
    assert_eq!(replay_record(&engine, &session, id), None);
}

/// F-A: a seed import with the default lookahead replaces a row an earlier
/// attempt left before registration: the next load scans with the default.
#[test]
fn an_import_with_the_default_lookahead_replaces_a_row_left_before_it() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = phrase_id();
    store_setting(&engine, &session, id, crate::keys::LOOKAHEAD_SETTING, "1");

    assert_eq!(import_from_genesis(&engine, &session), id);

    let session = reopen(&engine, session);
    assert_eq!(gap(&engine, &session, id, bip44()), 1_000);
}

/// Core handed out 1,200 addresses of the wallet, whose store was then lost. The
/// phrase typed again watches them from the first scan on, and the gap past them.
#[test]
fn the_phrase_typed_again_after_a_lost_store_watches_every_address_the_wallet_had() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = phrase_id();
    let issued = crate::compat::ISSUED_SETTING;
    store_setting(&engine, &session, id, issued, "1200,0");

    assert_eq!(import_from_genesis(&engine, &session), id);

    let manager = session.manager().unwrap();
    let wm = manager.wallet_manager_arc();
    let wm = engine.block_on(wm.read());
    let accounts = &wm.get_wallet_info(&id.0).unwrap().core_wallet.accounts;
    let pools = accounts.standard_bip44_accounts[&0]
        .managed_account_type()
        .address_pools();
    assert!(pools[0].address_at_index(1_199).is_some());
    assert!(pools[0].address_at_index(1_199 + 1_000).is_some());
}

/// F-A: as a seed import, a watch-only import with the default lookahead
/// replaces a row an earlier attempt left.
#[test]
fn a_watch_only_import_with_the_default_lookahead_replaces_a_row_left_before_it() {
    use key_wallet::bip32::{DerivationPath, ExtendedPrivKey, ExtendedPubKey};
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let master = ExtendedPrivKey::new_master(dashcore::Network::Regtest, &[15; 64]).unwrap();
    let path: DerivationPath = "m/44'/1'/0'".parse().unwrap();
    let xpub = ExtendedPubKey::from_priv(&master.derive_priv(&path).unwrap());
    let id = crate::multiwallet::watch_only_wallet_id(&xpub, dashcore::Network::Regtest);
    store_setting(&engine, &session, id, crate::keys::LOOKAHEAD_SETTING, "1");

    let imported = engine
        .block_on(session.import_watch_only(xpub.to_string(), crate::WatchOnlyOptions::default()));

    assert_eq!(imported.unwrap(), id);
    let session = reopen(&engine, session);
    assert_eq!(gap(&engine, &session, id, bip44()), 1_000);
}

/// F-G: keys attached with a lookahead below the default the wallet was
/// restored with keep the default.
#[test]
fn keys_attached_with_a_lookahead_below_the_default_keep_the_default() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = import_phrase(&engine, &session, PHRASE, HEIGHT).unwrap();
    assert!(session.vault().delete_wallet_secret(&id.0).unwrap());

    let attached = engine.block_on(session.import_wallet(
        zeroize::Zeroizing::new(PHRASE.to_vec()),
        zeroize::Zeroizing::new(Vec::new()),
        crate::ImportOptions {
            birth_height: Some(HEIGHT),
            lookahead: Some(1),
            ..Default::default()
        },
    ));

    assert_eq!(attached.unwrap(), id);
    let session = reopen(&engine, session);
    assert_eq!(gap(&engine, &session, id, bip44()), 1_000);
}

/// F-F: keys attached to a wallet whose stored lookahead does not parse
/// read it as none and go on.
#[test]
fn keys_attached_over_a_malformed_stored_lookahead_go_on() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = import_phrase(&engine, &session, PHRASE, HEIGHT).unwrap();
    assert!(session.vault().delete_wallet_secret(&id.0).unwrap());
    store_setting(&engine, &session, id, crate::keys::LOOKAHEAD_SETTING, "x");

    let attached = engine.block_on(session.import_wallet(
        zeroize::Zeroizing::new(PHRASE.to_vec()),
        zeroize::Zeroizing::new(Vec::new()),
        crate::ImportOptions {
            birth_height: Some(HEIGHT),
            lookahead: Some(200),
            ..Default::default()
        },
    ));

    assert_eq!(attached.unwrap(), id);
    assert_eq!(
        engine.block_on(session.stored_lookahead(id)).unwrap(),
        Some(1_000)
    );
}

/// F-H: a marker that does not decode owes a replay from genesis, not from
/// the birth.
#[test]
fn an_undecodable_marker_is_owed_from_genesis() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = created(&engine, &session);

    store_marker(&engine, &session, id, "3:x");
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::From(0))
    );
    store_marker(&engine, &session, id, "x");
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::Legacy(0))
    );
}

/// Round 4, 2: keys attached with a lookahead below the wallet's live
/// CoinJoin gap, refused by the vault, leave the live gap as it was.
#[test]
fn an_attach_the_vault_refuses_keeps_the_live_coinjoin_gap() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    engine
        .block_on(session.vault_op(|v| v.create(Some(b"pw"))))
        .unwrap();
    let id = import_phrase(&engine, &session, PHRASE, HEIGHT).unwrap();
    assert!(session.vault().delete_wallet_secret(&id.0).unwrap());
    let manager = session.manager().unwrap();
    engine
        .block_on(session.ensure_coinjoin_scan_gap(&manager, id))
        .unwrap();
    let wide = gap(&engine, &session, id, cj());
    assert!(wide > 200, "{wide}");
    session.vault().lock();
    (session.vault())
        .unlock(b"pw", dw_vault::UnlockScope::MixingOnly)
        .unwrap();

    let refused = engine.block_on(session.import_wallet(
        zeroize::Zeroizing::new(PHRASE.to_vec()),
        zeroize::Zeroizing::new(Vec::new()),
        crate::ImportOptions {
            birth_height: Some(HEIGHT),
            lookahead: Some(200),
            ..Default::default()
        },
    ));

    assert!(refused.is_err());
    assert_eq!(gap(&engine, &session, id, cj()), wide);
}

/// Round 4, 3: a removal that fails to delete the wallet from its store
/// leaves its lookahead row; an import of it again with the default
/// lookahead stores the whole window before its registration.
#[test]
fn a_default_reimport_widens_the_lookahead_of_a_wallet_still_stored() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let import = |lookahead| {
        engine.block_on(session.import_wallet(
            zeroize::Zeroizing::new(PHRASE.to_vec()),
            zeroize::Zeroizing::new(Vec::new()),
            crate::ImportOptions {
                birth_height: Some(HEIGHT),
                lookahead,
                ..Default::default()
            },
        ))
    };
    let id = import(Some(200)).unwrap();
    let wipe = (session.vault())
        .authorize(
            dw_vault::GrantPurpose::Wipe,
            Some(&id.0),
            dw_vault::Credential::None,
        )
        .unwrap()
        .id;
    (crate::wallets::FAIL_DELETE_IN.lock().unwrap()).push(session.data_dir().to_path_buf());
    assert!(engine.block_on(session.remove_wallet(id, wipe)).is_err());
    let seen = lookahead_at_registration(&session);

    let _ = import(None);

    assert_eq!(seen.lock().unwrap().as_deref(), Some("1000"));
}

/// Writes a `.dwbackup` of `wallets` sealed by `session`'s vault (backup
/// passphrase `bk`), each bundle born at 0 and carrying the lookahead row
/// given.
fn craft_backup(
    session: &NetworkSession,
    path: &std::path::Path,
    wallets: &[(WalletId, &[(&str, &str)])],
) {
    let header = serde_json::json!({
        "format": "dwbackup", "format_version": 1, "network": "regtest", "created_at": 1,
        "wallet_ids": wallets.iter().map(|(id, _)| id.to_string()).collect::<Vec<_>>(),
        "automatic": false, "app_version": "test",
    });
    let header_line = serde_json::to_vec(&header).unwrap();
    let bundles: Vec<_> = (wallets.iter())
        .map(|(id, settings)| {
            let rows: Vec<_> = (settings.iter())
                .map(|(k, v)| serde_json::json!([{ "t": id.to_string() }, { "t": k }, { "t": v }]))
                .collect();
            let payload = serde_json::json!({
                "name": "A", "birth_height": 0, "created_at": null,
                "app_rows": [{ "table": "settings_kv", "columns": ["scope", "key", "value"], "rows": rows }],
            });
            (session.vault())
                .backup_bundle(&id.0, Some(b"bk"), &serde_json::to_vec(&payload).unwrap(), &header_line)
                .unwrap()
        })
        .collect();
    let mut out = b"DWBACKUP 1\n".to_vec();
    out.extend_from_slice(&header_line);
    out.push(b'\n');
    out.extend(serde_json::to_vec(&serde_json::json!({ "bundles": bundles })).unwrap());
    out.push(b'\n');
    std::fs::write(path, out).unwrap();
}

/// Round 4, 6: a restore whose first bundle, carrying a lookahead, attaches
/// keys to a watch-only wallet and whose second fails (a wallet with keys
/// already) leaves the first wallet's scan as it was: a reopen keeps its
/// birth and marker and owes no replay.
#[test]
fn a_failed_restore_leaves_the_scan_of_a_wallet_it_attached_keys_to() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let a = born_at_700(&engine, &session);
    let b = import_phrase(&engine, &session, PHRASE, HEIGHT).unwrap();
    let backup = dir.path().join("two.dwbackup");
    craft_backup(
        &session,
        &backup,
        &[(a, &[(crate::keys::LOOKAHEAD_SETTING, "200")]), (b, &[])],
    );
    assert!(session.vault().delete_wallet_secret(&a.0).unwrap());
    let marker = wide_scan(&engine, &session, a);

    let restored = engine
        .block_on(session.restore_backup(backup, Some(zeroize::Zeroizing::new(b"bk".to_vec()))));

    assert!(restored.is_err(), "{restored:?}");
    let session = reopen(&engine, session);
    assert_eq!(birth_height(&engine, &session, a), 700);
    assert_eq!(replay_record(&engine, &session, a), None);
    assert_eq!(wide_scan(&engine, &session, a), marker);
}

/// A restore whose bundle carries Dash Core counters, onto a watch-only
/// wallet not yet synced to its own birth, lowers the birth to the
/// bundle's before the wallet is marked scanned: no rewind is owed, so
/// nothing else lowers it, and dash-spv scans no block below the birth.
#[test]
fn a_restore_with_counters_onto_a_wallet_not_synced_to_its_birth_lowers_the_birth() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let a = born_at_700(&engine, &session);
    let backup = dir.path().join("one.dwbackup");
    craft_backup(
        &session,
        &backup,
        &[(a, &[(crate::compat::ISSUED_SETTING, "1001,2")])],
    );
    assert!(session.vault().delete_wallet_secret(&a.0).unwrap());
    store_synced_only(&session, a, 0);
    engine.block_on(async {
        let manager = session.manager().unwrap();
        let wm = manager.wallet_manager_arc();
        let mut wm = wm.write().await;
        let info = wm.get_wallet_info_mut(&a.0).unwrap();
        info.core_wallet.update_synced_height(0);
    });

    let restored = engine
        .block_on(session.restore_backup(backup, Some(zeroize::Zeroizing::new(b"bk".to_vec()))));

    assert!(restored.is_ok(), "{restored:?}");
    assert!(session.vault().has_wallet_secret(&a.0));
    assert_eq!(synced_height(&engine, &session, a), 0);
    assert_eq!(birth_height(&engine, &session, a), 1);
    assert_eq!(stored_birth(&session, a), Some(1));
}

/// Round 4, 7: keys attached with only a lookahead to a wallet whose stored
/// legacy range start-up could not apply apply that range before the
/// replay: its addresses are derived, and the wallet is marked done.
#[test]
fn keys_attached_with_a_lookahead_apply_a_stored_range_start_up_left() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = import_phrase(&engine, &session, PHRASE, HEIGHT).unwrap();
    assert!(session.vault().delete_wallet_secret(&id.0).unwrap());
    store_setting(
        &engine,
        &session,
        id,
        crate::compat::ISSUED_SETTING,
        "1001,2",
    );
    let data = session.data_dir().to_path_buf();
    (crate::keys::FAIL_RANGES_IN.lock().unwrap()).push(data);
    let session = reopen(&engine, session);

    let attached = engine.block_on(session.import_wallet(
        zeroize::Zeroizing::new(PHRASE.to_vec()),
        zeroize::Zeroizing::new(Vec::new()),
        crate::ImportOptions {
            birth_height: Some(HEIGHT),
            lookahead: Some(200),
            ..Default::default()
        },
    ));

    assert_eq!(attached.unwrap(), id);
    let highest = engine.block_on(async {
        let manager = session.manager().unwrap();
        let wm = manager.wallet_manager_arc();
        let wm = wm.read().await;
        let info = &wm.get_wallet_info(&id.0).unwrap().core_wallet;
        let funds = info.accounts.funds_account(&bip44()).unwrap();
        funds.managed_account_type().address_pools()[0].highest_generated()
    });
    assert!(highest.is_some_and(|h| h >= 1001), "{highest:?}");
}

/// Round 5, B: a fresh import with a lookahead of 1 runs with 1, and so
/// does a reopen of it, as on main: only an attach keeps a wider pool.
#[test]
fn a_fresh_import_and_a_reopen_with_a_lookahead_of_one_run_with_one() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);

    let id = engine
        .block_on(session.import_wallet(
            zeroize::Zeroizing::new(PHRASE.to_vec()),
            zeroize::Zeroizing::new(Vec::new()),
            crate::ImportOptions {
                birth_height: Some(HEIGHT),
                lookahead: Some(1),
                ..Default::default()
            },
        ))
        .unwrap();

    assert_eq!(gap(&engine, &session, id, bip44()), 1, "fresh import");
    let session = reopen(&engine, session);
    assert_eq!(gap(&engine, &session, id, bip44()), 1, "reopen");
}

/// Round 5, 1: a backup restored onto a watch-only wallet whose stored
/// lookahead start-up could not apply, with the wallet's legacy counters
/// and no lookahead, applies that lookahead before it marks the wallet
/// scanned.
#[test]
fn a_range_only_attach_applies_the_stored_lookahead_start_up_left() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = import_phrase(&engine, &session, PHRASE, HEIGHT).unwrap();
    engine.block_on(session.store_lookahead(id, 1000));
    let backup = dir.path().join("one.dwbackup");
    craft_backup(
        &session,
        &backup,
        &[(id, &[(crate::compat::ISSUED_SETTING, "5,2")])],
    );
    assert!(session.vault().delete_wallet_secret(&id.0).unwrap());
    let data = session.data_dir().to_path_buf();
    (crate::keys::FAIL_RANGES_IN.lock().unwrap()).push(data);
    let session = reopen(&engine, session);
    assert!(gap(&engine, &session, id, bip44()) < 1000);

    engine
        .block_on(session.restore_backup(backup, Some(zeroize::Zeroizing::new(b"bk".to_vec()))))
        .unwrap();

    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::Done)
    );
    assert_eq!(gap(&engine, &session, id, bip44()), 1000);
}

/// Round 5, 2: a rescan of a wallet whose live BIP44 gap is wider than
/// its stored lookahead (a raise whose row was not written) keeps the
/// live gap.
#[test]
fn a_rescan_keeps_a_live_gap_wider_than_the_stored_one() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_spv_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = created(&engine, &session);
    engine.block_on(session.store_lookahead(id, 50));
    let manager = session.manager().unwrap();
    (engine.block_on(session.raise_lookahead(&manager, id, 1000))).unwrap();
    store_checkpoint(&engine, &session, id, HEIGHT);
    start_offline_spv(&engine, &session);

    (engine.block_on(session.rescan(crate::RescanFrom::Height(500)))).unwrap();

    assert_eq!(gap(&engine, &session, id, bip44()), 1000);
}

/// Review N2: keys attached to a synced watch-only wallet show the replay
/// they start as a rescan before any reopen or block: spends wait for it,
/// so it reports progress and can be cancelled.
#[test]
fn keys_attached_to_a_synced_wallet_show_their_replay() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let import = |lookahead| {
        engine.block_on(session.import_wallet(
            zeroize::Zeroizing::new(PHRASE.to_vec()),
            zeroize::Zeroizing::new(Vec::new()),
            crate::ImportOptions {
                birth_height: Some(HEIGHT),
                lookahead,
                ..Default::default()
            },
        ))
    };
    let id = import(None).unwrap();
    assert!(session.vault().delete_wallet_secret(&id.0).unwrap());
    commit_batch(&engine, &session, id, HEIGHT + 100);

    assert_eq!(import(Some(200)).unwrap(), id);

    let synced = synced_height(&engine, &session, id);
    let progress = session.rescan_progress().unwrap();
    assert_eq!(progress.map(|p| p.from_height), Some(synced + 1));
    // The replay's own target, with no network tip known.
    let progress = session.rescan_progress().unwrap();
    assert_eq!(progress.and_then(|p| p.target_height), Some(HEIGHT + 100));
    let guard = engine.block_on(session.replay_guard(id, 0));
    assert!(
        matches!(guard, Err(EngineError::RescanInProgress)),
        "{guard:?}"
    );
    assert!(engine.block_on(session.cancel_rescan()).unwrap());
    assert_eq!(synced_height(&engine, &session, id), HEIGHT + 100);
    let record = engine.block_on(session.live().unwrap().replay.get(id));
    assert!(record.unwrap().is_some_and(|r| r.cancelled));
    let guard = engine.block_on(session.replay_guard(id, 0));
    assert!(
        matches!(guard, Err(EngineError::RescanInterrupted)),
        "{guard:?}"
    );
}

/// Review #208, 2: keys attached to a synced wallet whose replay SPV
/// finishes before the attach publishes it show no rescan.
#[test]
fn keys_attached_show_no_replay_spv_already_finished() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let import = |lookahead| {
        engine.block_on(session.import_wallet(
            zeroize::Zeroizing::new(PHRASE.to_vec()),
            zeroize::Zeroizing::new(Vec::new()),
            crate::ImportOptions {
                birth_height: Some(HEIGHT),
                lookahead,
                ..Default::default()
            },
        ))
    };
    let id = import(None).unwrap();
    assert!(session.vault().delete_wallet_secret(&id.0).unwrap());
    commit_batch(&engine, &session, id, HEIGHT + 100);
    let data = session.data_dir().to_path_buf();
    (crate::keys::REACH_BEFORE_PUBLISH_IN.lock().unwrap()).push(data);

    assert_eq!(import(Some(200)).unwrap(), id);

    assert_eq!(synced_height(&engine, &session, id), HEIGHT + 100);
    assert_eq!(
        session.rescan_progress().unwrap().map(|p| p.from_height),
        None
    );
}

/// Starts CoinJoin Recovery of wallet `id` on the engine's runtime and
/// returns it once its rescan runs.
fn recovery_running(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
) -> tokio::task::JoinHandle<Result<crate::coinjoin::RecoveryReport, EngineError>> {
    let s = Arc::clone(session);
    let runtime = engine.block_on(async { tokio::runtime::Handle::current() });
    let recovery = runtime.spawn(async move { s.coinjoin_recovery_scan(id).await });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while session.rescan_progress().unwrap().is_none() {
        if recovery.is_finished() {
            panic!("Recovery ended first: {:?}", engine.block_on(recovery));
        }
        assert!(
            std::time::Instant::now() < deadline,
            "Recovery's rescan did not start"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    recovery
}

/// CoinJoin Recovery started after a rescan that finished with nobody
/// reading its progress runs: a finished rescan is no rescan running.
#[test]
fn a_recovery_scan_after_a_finished_rescan_nobody_read_runs() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_spv_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = created(&engine, &session);
    store_checkpoint(&engine, &session, id, HEIGHT);
    start_offline_spv(&engine, &session);
    engine
        .block_on(session.rescan(crate::RescanFrom::WalletBirth))
        .unwrap();
    store_checkpoint(&engine, &session, id, HEIGHT);

    let s = Arc::clone(&session);
    let runtime = engine.block_on(async { tokio::runtime::Handle::current() });
    let recovery = runtime.spawn(async move { s.coinjoin_recovery_scan(id).await });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !recovery.is_finished()
        && engine.block_on(session.stored_lookahead(id)).unwrap()
            != Some(crate::coinjoin::RECOVERY_LOOKAHEAD)
    {
        assert!(
            std::time::Instant::now() < deadline,
            "Recovery did not start"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(
        !recovery.is_finished(),
        "Recovery ended at its start: {:?}",
        engine.block_on(recovery)
    );
    while session.rescan_progress().unwrap().is_none() {
        assert!(
            std::time::Instant::now() < deadline,
            "Recovery's rescan did not start"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    store_checkpoint(&engine, &session, id, HEIGHT);
    let recovered = engine.block_on(async {
        tokio::time::timeout(std::time::Duration::from_secs(20), recovery).await
    });

    assert!(matches!(recovered, Ok(Ok(Ok(_)))), "{recovered:?}");
}

/// A wallet born at its creation, scanned to `HEIGHT`, whose CoinJoin
/// Recovery was cancelled while its rescan ran: Recovery returns
/// `RescanInterrupted`, not a report.
fn cancelled_recovery(dir: &std::path::Path) -> (Engine, Arc<NetworkSession>, WalletId) {
    let (engine, session) = open_spv_engine(dir.join("data"));
    create_vault(&engine, &session);
    let id = created(&engine, &session);
    store_checkpoint(&engine, &session, id, HEIGHT);
    start_offline_spv(&engine, &session);
    let recovery = recovery_running(&engine, &session, id);

    assert!(engine.block_on(session.cancel_rescan()).unwrap());

    let recovered = engine.block_on(async {
        tokio::time::timeout(std::time::Duration::from_secs(20), recovery).await
    });
    assert!(
        matches!(recovered, Ok(Ok(Err(EngineError::RescanInterrupted)))),
        "{recovered:?}"
    );
    (engine, session, id)
}

/// A cancelled CoinJoin Recovery is not reported as finished: it returns
/// `RescanInterrupted`, and sends stay held as interrupted.
#[test]
fn a_cancelled_recovery_scan_is_not_reported_as_finished() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session, id) = cancelled_recovery(dir.path());

    let guard = engine.block_on(session.replay_guard(id, 0));
    assert!(
        matches!(guard, Err(EngineError::RescanInterrupted)),
        "{guard:?}"
    );
}

/// After a cancelled CoinJoin Recovery, a plain rescan from the wallet's
/// birth lifts the cancel's hold and scans with Recovery's 1,000-address
/// range on both chains; once it reaches the old checkpoint, sends go.
#[test]
fn a_cancelled_recovery_then_a_rescan_from_the_birth_keeps_its_range_and_lifts_the_hold() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session, id) = cancelled_recovery(dir.path());

    (engine.block_on(session.rescan(crate::RescanFrom::WalletBirth))).unwrap();

    let raised = crate::coinjoin::RECOVERY_LOOKAHEAD;
    assert_eq!(gap(&engine, &session, id, bip44()), raised);
    assert_eq!(gap(&engine, &session, id, cj()), raised);
    assert_eq!(
        engine.block_on(session.stored_lookahead(id)).unwrap(),
        Some(raised)
    );
    let guard = engine.block_on(session.replay_guard(id, 0));
    assert!(
        matches!(guard, Err(EngineError::RescanInProgress)),
        "{guard:?}"
    );
    store_checkpoint(&engine, &session, id, HEIGHT);
    let guard = engine.block_on(session.replay_guard(id, 0));
    assert!(guard.is_ok(), "{guard:?}");
}

/// A cancelled CoinJoin Recovery whose rescan is replaced at once by a
/// rescan from the birth, before Recovery looks again and with nobody
/// reading progress, still returns `RescanInterrupted`: the replacement
/// finishing is not Recovery's.
#[test]
fn a_cancelled_recovery_replaced_at_once_by_a_rescan_is_not_reported_as_finished() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_spv_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = created(&engine, &session);
    store_checkpoint(&engine, &session, id, HEIGHT);
    start_offline_spv(&engine, &session);
    let recovery = recovery_running(&engine, &session, id);

    assert!(engine.block_on(session.cancel_rescan()).unwrap());
    engine
        .block_on(session.rescan(crate::RescanFrom::WalletBirth))
        .unwrap();
    store_checkpoint(&engine, &session, id, HEIGHT);
    let recovered = engine.block_on(async {
        tokio::time::timeout(std::time::Duration::from_secs(20), recovery).await
    });

    assert!(
        matches!(recovered, Ok(Ok(Err(EngineError::RescanInterrupted)))),
        "{recovered:?}"
    );
}

/// A quit while CoinJoin Recovery's rescan runs: the next start resumes the
/// replay from the wallet's birth with the 1,000-address range, shows it as
/// a rescan, and holds sends until it ends.
#[test]
fn a_recovery_scan_quit_mid_rescan_resumes_at_the_next_start() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_spv_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = created(&engine, &session);
    store_checkpoint(&engine, &session, id, HEIGHT);
    start_offline_spv(&engine, &session);
    let birth = birth_height(&engine, &session, id).saturating_sub(1);
    let recovery = recovery_running(&engine, &session, id);

    let session = reopen(&engine, session);

    let ended = engine.block_on(async {
        tokio::time::timeout(std::time::Duration::from_secs(20), recovery).await
    });
    assert!(
        matches!(
            ended,
            Ok(Ok(Err(EngineError::CoinJoin(
                crate::coinjoin::CoinJoinFailure::SpvNotRunning
            ) | EngineError::NetworkNotOpen(_))))
        ),
        "{ended:?}"
    );
    let raised = crate::coinjoin::RECOVERY_LOOKAHEAD;
    assert_eq!(gap(&engine, &session, id, bip44()), raised);
    assert_eq!(synced_height(&engine, &session, id), birth);
    assert_eq!(replay_record(&engine, &session, id), Some((birth, HEIGHT)));
    assert!(session.rescan_progress().unwrap().is_some());
    let guard = engine.block_on(session.replay_guard(id, 0));
    assert!(
        matches!(guard, Err(EngineError::RescanInProgress)),
        "{guard:?}"
    );
}

/// CoinJoin Recovery's two settings go in one transaction: with the
/// database refusing the wide-scan marker, written after the lookahead in
/// that write, the lookahead does not stay either.
#[test]
fn a_recovery_scan_whose_marker_write_is_refused_keeps_no_lookahead() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_spv_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = import_narrow(&engine, &session, PHRASE, 100);
    store_checkpoint(&engine, &session, id, HEIGHT);
    start_offline_spv(&engine, &session);
    let marker = wide_scan(&engine, &session, id);
    let scope = dw_appdb::local_scope(&id.to_string());
    let db = rusqlite::Connection::open(session.data_dir().join(dw_appdb::APP_DB_FILE)).unwrap();
    db.busy_timeout(std::time::Duration::from_secs(5)).unwrap();
    for (name, event) in [
        ("no_marker_insert", "INSERT"),
        ("no_marker_update", "UPDATE"),
    ] {
        db.execute_batch(&format!(
            "CREATE TRIGGER {name} BEFORE {event} ON settings_kv \
             WHEN NEW.scope = '{scope}' AND NEW.key = '{key}' \
             BEGIN SELECT RAISE(ABORT, 'test: marker refused'); END;",
            key = crate::keys::WIDE_SCAN_SETTING,
        ))
        .unwrap();
    }

    let recovered = engine.block_on(async {
        tokio::time::timeout(
            std::time::Duration::from_secs(20),
            session.coinjoin_recovery_scan(id),
        )
        .await
    });

    db.execute_batch("DROP TRIGGER no_marker_insert; DROP TRIGGER no_marker_update;")
        .unwrap();
    assert!(
        matches!(&recovered, Ok(Err(e)) if e.to_string().contains("test: marker refused")),
        "refused by the database: {recovered:?}"
    );
    assert_eq!(
        engine.block_on(session.stored_lookahead(id)).unwrap(),
        Some(30)
    );
    assert_eq!(wide_scan(&engine, &session, id), marker);
    assert_eq!(replay_record(&engine, &session, id), None);
}

/// CoinJoin Recovery whose in-memory raise fails after its write is
/// refused, and both settings stay: the next open raises the BIP44 range to
/// the stored lookahead and replays from the wallet's birth.
#[test]
fn a_recovery_scan_whose_raise_fails_after_its_write_replays_with_its_lookahead() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_spv_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = created(&engine, &session);
    store_checkpoint(&engine, &session, id, HEIGHT);
    start_offline_spv(&engine, &session);
    let birth = birth_height(&engine, &session, id).saturating_sub(1);
    insert_unraisable_account(&engine, &session, id);

    let recovered = engine.block_on(async {
        tokio::time::timeout(
            std::time::Duration::from_secs(20),
            session.coinjoin_recovery_scan(id),
        )
        .await
    });

    assert!(
        matches!(&recovered, Ok(Err(e)) if e.to_string().contains("BIP44 #1")),
        "refused at the raise: {recovered:?}"
    );
    let raised = crate::coinjoin::RECOVERY_LOOKAHEAD;
    assert_eq!(
        engine.block_on(session.stored_lookahead(id)).unwrap(),
        Some(raised)
    );
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::From(birth))
    );
    let session = reopen(&engine, session);
    assert_eq!(gap(&engine, &session, id, bip44()), raised);
    assert_eq!(synced_height(&engine, &session, id), birth);
    assert_eq!(replay_record(&engine, &session, id), Some((birth, HEIGHT)));
}

/// Keys attached alone (no Dash Core range, no lookahead) with a birth
/// height below a synced watch-only wallet's lower its birth and replay
/// from there.
#[test]
fn keys_attached_alone_with_an_earlier_birth_replay_from_it() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let import = |birth| {
        engine.block_on(session.import_wallet(
            zeroize::Zeroizing::new(PHRASE.to_vec()),
            zeroize::Zeroizing::new(Vec::new()),
            crate::ImportOptions {
                birth_height: Some(birth),
                ..Default::default()
            },
        ))
    };
    let id = import(HEIGHT).unwrap();
    assert!(session.vault().delete_wallet_secret(&id.0).unwrap());
    commit_batch(&engine, &session, id, HEIGHT + 100);

    assert_eq!(import(HEIGHT - 500).unwrap(), id);

    assert_eq!(birth_height(&engine, &session, id), HEIGHT - 500);
    assert_eq!(stored_birth(&session, id), Some(HEIGHT - 500));
    assert_eq!(synced_height(&engine, &session, id), HEIGHT - 501);
    assert_eq!(
        replay_record(&engine, &session, id),
        Some((HEIGHT - 501, HEIGHT + 100))
    );
}

/// Keys attached with an earlier birth to a watch-only wallet whose
/// checkpoint is already at or below the attach's start need no rewind, and
/// still lower the birth: dash-spv scans nothing below it.
#[test]
fn keys_attached_with_an_earlier_birth_below_no_checkpoint_still_lower_the_birth() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let import = |birth, lookahead| {
        engine.block_on(session.import_wallet(
            zeroize::Zeroizing::new(PHRASE.to_vec()),
            zeroize::Zeroizing::new(Vec::new()),
            crate::ImportOptions {
                birth_height: Some(birth),
                lookahead,
                ..Default::default()
            },
        ))
    };
    let id = import(HEIGHT, None).unwrap();
    assert!(session.vault().delete_wallet_secret(&id.0).unwrap());
    store_synced_only(&session, id, 0);
    engine.block_on(async {
        let manager = session.manager().unwrap();
        let wm = manager.wallet_manager_arc();
        let mut wm = wm.write().await;
        let info = wm.get_wallet_info_mut(&id.0).unwrap();
        info.core_wallet.update_synced_height(0);
    });
    assert_eq!(synced_height(&engine, &session, id), 0);

    assert_eq!(import(HEIGHT - 500, Some(200)).unwrap(), id);

    assert_eq!(synced_height(&engine, &session, id), 0);
    assert_eq!(birth_height(&engine, &session, id), HEIGHT - 500);
    assert_eq!(stored_birth(&session, id), Some(HEIGHT - 500));
    assert_eq!(replay_record(&engine, &session, id), None, "no rewind");
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::Done)
    );
}

/// Keys attached with an earlier birth whose lookahead cannot be stored are
/// refused, and the lookahead row, the birth and the marker the attach
/// changed are put back.
#[test]
fn keys_attached_with_an_earlier_birth_that_are_refused_put_the_birth_back() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let import = |birth, lookahead| {
        engine.block_on(session.import_wallet(
            zeroize::Zeroizing::new(REFUSED_PHRASE.to_vec()),
            zeroize::Zeroizing::new(Vec::new()),
            crate::ImportOptions {
                birth_height: Some(birth),
                lookahead,
                ..Default::default()
            },
        ))
    };
    let id = import(HEIGHT, Some(30)).unwrap();
    assert!(session.vault().delete_wallet_secret(&id.0).unwrap());
    commit_batch(&engine, &session, id, HEIGHT + 100);
    let marker = wide_scan(&engine, &session, id);

    let refused = failing_in(
        &crate::keys::FAIL_LOOKAHEAD_WRITE,
        session.data_dir(),
        id,
        || import(HEIGHT - 500, Some(200)),
    );

    assert!(refused.is_err());
    assert!(!session.vault().has_wallet_secret(&id.0));
    assert_eq!(birth_height(&engine, &session, id), HEIGHT);
    assert_eq!(stored_birth(&session, id), Some(HEIGHT));
    assert_eq!(wide_scan(&engine, &session, id), marker);
    assert_eq!(
        engine
            .block_on(session.lookahead_row(id))
            .unwrap()
            .as_deref(),
        Some("30")
    );
    assert_eq!(synced_height(&engine, &session, id), HEIGHT + 100);
    assert_eq!(replay_record(&engine, &session, id), None);
}

/// An attach whose seed write fails other than by the vault refusing it
/// before writing keeps the lower birth and the replay it marked: the
/// vault may hold the seed all the same, where taking it out again fails
/// too, and the next open replays from the lower start, with the keys or
/// without them. The keys can be attached again at once. A refusal before any write puts
/// them back (`an_attach_the_vault_refuses_leaves_nothing_behind`).
#[test]
fn keys_attached_whose_seed_write_fails_keep_the_lower_birth_and_the_replay() {
    use dw_vault::fault::Fault;
    let (synced, undone) = (Fault::DirSync, Fault::Move);
    let unclear = [synced, undone, undone, undone, undone, undone];
    for fault in [
        None,
        Some(&[synced; 3][..]),
        Some(&unclear),
        Some(&[Fault::ReadBack]),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (engine, session) = open_engine(dir.path().join("data"));
        create_vault(&engine, &session);
        let import = |session: &Arc<NetworkSession>, birth| {
            engine.block_on(session.import_wallet(
                zeroize::Zeroizing::new(PHRASE.to_vec()),
                zeroize::Zeroizing::new(Vec::new()),
                crate::ImportOptions {
                    birth_height: Some(birth),
                    ..Default::default()
                },
            ))
        };
        let id = import(&session, HEIGHT).unwrap();
        assert!(session.vault().delete_wallet_secret(&id.0).unwrap());
        commit_batch(&engine, &session, id, HEIGHT + 100);
        let appdb = session.data_dir().join(dw_appdb::APP_DB_FILE);
        match fault {
            Some(fault) => {
                let vault = session.data_dir().join(dw_vault::VAULT_DIR);
                for fault in fault {
                    dw_vault::fault::arm(&vault, *fault);
                }
            }
            None => dw_appdb::fault::arm(
                &appdb,
                crate::keys::IMPORT_ROWS,
                dw_appdb::fault::Stage::After,
            ),
        }

        let refused = import(&session, HEIGHT - 500);

        dw_appdb::fault::disarm(&appdb);
        assert!(refused.is_err(), "{fault:?}");
        assert_eq!(
            birth_height(&engine, &session, id),
            HEIGHT - 500,
            "{fault:?}"
        );
        assert_eq!(stored_birth(&session, id), Some(HEIGHT - 500), "{fault:?}");
        assert_eq!(
            wide_scan(&engine, &session, id),
            Some(crate::keys::WideScan::From(HEIGHT - 501)),
            "{fault:?}"
        );
        let session = reopen(&engine, session);
        assert!(!session.vault().has_wallet_secret(&id.0), "{fault:?}");
        assert_eq!(
            birth_height(&engine, &session, id),
            HEIGHT - 500,
            "{fault:?}"
        );
        assert_eq!(
            synced_height(&engine, &session, id),
            HEIGHT - 501,
            "{fault:?}"
        );
        assert_eq!(
            replay_record(&engine, &session, id),
            Some((HEIGHT - 501, HEIGHT + 100)),
            "{fault:?}"
        );
        assert_eq!(import(&session, HEIGHT - 500).unwrap(), id, "{fault:?}");
        assert!(session.vault().has_wallet_secret(&id.0), "{fault:?}");
    }
}

/// A removal whose vault write failed: where the new file reached the disk the
/// wallet is gone, and where it did not everything of it is still there, its
/// keys too, as where the removal failed before that. The next write and a
/// restart keep it so.
#[test]
fn a_removal_whose_vault_write_failed_is_done_or_not_done() {
    use dw_vault::fault::Fault;
    for (fault, landed) in [
        (Some(Fault::DirSync), true),
        (Some(Fault::Move), false),
        (None, false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (engine, session) = open_engine(dir.path().join("data"));
        create_vault(&engine, &session);
        let import = |session: &Arc<NetworkSession>, phrase: &[u8]| {
            let import = session.import_wallet(
                zeroize::Zeroizing::new(phrase.to_vec()),
                zeroize::Zeroizing::new(Vec::new()),
                crate::ImportOptions {
                    birth_height: Some(HEIGHT),
                    ..Default::default()
                },
            );
            engine.block_on(import).unwrap()
        };
        let id = import(&session, PHRASE);
        let wipe = (session.vault())
            .authorize(
                dw_vault::GrantPurpose::Wipe,
                Some(&id.0),
                dw_vault::Credential::None,
            )
            .unwrap()
            .id;
        engine.block_on(session.ensure_background());
        assert!(session.leases.background(&id).is_some());
        let appdb =
            || rusqlite::Connection::open(session.data_dir().join(dw_appdb::APP_DB_FILE)).unwrap();
        match fault {
            Some(fault) => (0..3).for_each(|_| {
                dw_vault::fault::arm(&session.data_dir().join(dw_vault::VAULT_DIR), fault);
            }),
            None => appdb()
                .execute_batch("ALTER TABLE mg_proposals_kept RENAME TO kept_aside")
                .unwrap(),
        }
        let removed = engine.block_on(session.remove_wallet(id, wipe));
        if fault.is_none() {
            appdb()
                .execute_batch("ALTER TABLE kept_aside RENAME TO mg_proposals_kept")
                .unwrap();
        }
        assert_eq!(removed.is_ok(), landed, "{fault:?}: {removed:?}");
        // What runs in the background without a prompt goes on for a wallet that stays.
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !landed && session.leases.background(&id).is_none() {
            assert!(std::time::Instant::now() < until, "{fault:?}");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let there = |session: &NetworkSession| {
            (
                session.wallet_info(&id).is_ok(),
                session.vault().has_wallet_secret(&id.0),
            )
        };
        assert_eq!(there(&session), (!landed, !landed), "{fault:?}");
        let other = import(&session, ATTACH_PHRASE);
        assert_eq!(there(&session), (!landed, !landed), "{fault:?}");
        let session = reopen(&engine, session);
        assert_eq!(there(&session), (!landed, !landed), "{fault:?}");
        assert!(session.vault().has_wallet_secret(&other.0), "{fault:?}");
    }
}

/// An import that fails takes out of the vault only what it wrote: every sealed
/// entry that was there before is the same, byte for byte, after each kind of
/// failure and after a restart. So for a wallet in the list with its keys, a
/// watch-only one that gets them, one whose keys are there though it is in no
/// list, and one that is new, with another wallet's keys and a masternode key
/// beside them.
#[test]
fn a_failed_import_leaves_every_key_that_was_there() {
    use dw_vault::fault::Fault::{self, DirSync, Move, ReadBack};
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Listed {
        WithKeys,
        WatchOnly,
        OnlyKeys,
        No,
    }
    let sealed = |session: &NetworkSession| {
        let file = session
            .data_dir()
            .join(dw_vault::VAULT_DIR)
            .join("vault.dwv");
        let file: serde_json::Value =
            serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
        file["records"].as_object().unwrap().clone()
    };
    let mut full = [Move; 9];
    full[0] = DirSync;
    let faults: [&[Fault]; 6] = [
        &[Move; 3],
        &[DirSync; 3],
        &[DirSync; 6],
        &full[..6],
        &full,
        &[ReadBack],
    ];
    for listed in [
        Listed::WithKeys,
        Listed::WatchOnly,
        Listed::OnlyKeys,
        Listed::No,
    ] {
        for faults in faults {
            let why = format!("{listed:?}, {faults:?}");
            let dir = tempfile::tempdir().unwrap();
            let (engine, session) = open_engine(dir.path().join("data"));
            create_vault(&engine, &session);
            let import = |session: &Arc<NetworkSession>, phrase: &[u8]| {
                engine.block_on(session.import_wallet(
                    zeroize::Zeroizing::new(phrase.to_vec()),
                    zeroize::Zeroizing::new(Vec::new()),
                    crate::ImportOptions {
                        birth_height: Some(HEIGHT),
                        ..Default::default()
                    },
                ))
            };
            let other = import(&session, ATTACH_PHRASE).unwrap();
            (session.vault())
                .store_masternode_key(&[5; 32], "owner", &[7; 32])
                .unwrap();
            if listed == Listed::OnlyKeys {
                let secret = dw_vault::mnemonic::derive_secret(PHRASE, b"", false).unwrap();
                let id = dw_vault::mnemonic::wallet_id_for_seed(
                    &secret.seed,
                    dashcore::Network::Regtest,
                );
                let stored = session.vault().store_wallet_secret(&id.unwrap(), &secret);
                stored.unwrap();
            } else if listed != Listed::No {
                let id = import(&session, PHRASE).unwrap();
                if listed == Listed::WatchOnly {
                    assert!(session.vault().delete_wallet_secret(&id.0).unwrap());
                }
            }
            let before = sealed(&session);
            let kept = |session: &NetworkSession| {
                let now = sealed(session);
                for (id, entry) in &before {
                    assert_eq!(now.get(id), Some(entry), "{why}: {id}");
                }
                assert!(session.vault().has_wallet_secret(&other.0), "{why}");
                now.len() - before.len()
            };
            for fault in faults {
                dw_vault::fault::arm(&session.data_dir().join(dw_vault::VAULT_DIR), *fault);
            }
            let refused = import(&session, PHRASE);
            dw_vault::fault::disarm(&session.data_dir().join(dw_vault::VAULT_DIR));
            // Nothing reads back keys that are there already.
            let works = listed == Listed::OnlyKeys && faults == [ReadBack];
            assert_eq!(refused.is_ok(), works, "{why}: {refused:?}");
            // Its own stay only where the disk takes nothing more.
            let writes = [Listed::WatchOnly, Listed::No].contains(&listed);
            let left = writes && faults.len() == full.len();
            assert_eq!(kept(&session) > 0, left, "{why}");
            let session = reopen(&engine, session);
            assert_eq!(kept(&session) > 0, left, "{why}");
            let again = import(&session, PHRASE);
            // Keys that stayed are a listed wallet's own after the restart.
            let has_them =
                listed == Listed::WithKeys || works || (listed == Listed::WatchOnly && left);
            assert_eq!(again.is_err(), has_them, "{why}: {again:?}");
            let id = session.wallet_load_states().unwrap();
            assert_eq!(id.iter().filter(|w| w.watch_only).count(), 0, "{why}");
            kept(&session);
        }
    }
}

/// A wallet whose keys' write never holds is not added: it is in no list, and a
/// restart shows none. Its keys are taken out again, or stay unlisted where the
/// disk takes nothing more. Added again, it is listed only once they hold.
#[test]
fn a_wallet_whose_keys_do_not_hold_is_not_listed() {
    use dw_vault::fault::Fault::{DirSync, Move};
    let listed = |session: &NetworkSession| session.wallet_load_states().unwrap().len();
    let mut full = [Move; 9];
    full[0] = DirSync;
    for (faults, left) in [
        (&[DirSync; 3][..], false),
        (&[DirSync; 6], false),
        (&full[..6], false),
        (&full, true),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (engine, session) = open_engine(dir.path().join("data"));
        create_vault(&engine, &session);
        let import = |session: &Arc<NetworkSession>, faults: &[dw_vault::fault::Fault]| {
            for fault in faults {
                dw_vault::fault::arm(&session.data_dir().join(dw_vault::VAULT_DIR), *fault);
            }
            engine.block_on(session.import_wallet(
                zeroize::Zeroizing::new(PHRASE.to_vec()),
                zeroize::Zeroizing::new(Vec::new()),
                crate::ImportOptions {
                    birth_height: Some(HEIGHT),
                    ..Default::default()
                },
            ))
        };
        let refused = |session: &Arc<NetworkSession>, faults: &[dw_vault::fault::Fault]| {
            let refused = import(session, faults);
            assert!(
                matches!(
                    refused,
                    Err(crate::EngineError::Vault(dw_vault::VaultError::Storage(_)))
                ),
                "{faults:?}: {refused:?}"
            );
            assert_eq!(listed(session), 0, "{faults:?}");
        };
        let keys = |session: &NetworkSession| session.vault().status().wallets_with_secrets.len();
        refused(&session, faults);
        assert_eq!(keys(&session), usize::from(left), "{faults:?}");
        let session = reopen(&engine, session);
        assert_eq!(listed(&session), 0, "{faults:?}");
        assert_eq!(keys(&session), usize::from(left), "{faults:?}");
        refused(&session, if left { &[DirSync] } else { &[DirSync; 3] });
        let id = import(&session, &[]).unwrap();
        assert!(session.vault().has_wallet_secret(&id.0), "{faults:?}");
        assert_eq!(listed(&session), 1, "{faults:?}");
    }
}

/// Wallets the tests below import, each its own: their faults go by wallet
/// id.
const REFUSED_PHRASE: &[u8] =
    b"please owner emotion tobacco bulk cupboard flash squirrel across fame only monitor";
const LOWERING_PHRASE: &[u8] =
    b"afford alter spike radar gate glance object seek swamp infant panel yellow";
const PUT_BACK_PHRASE: &[u8] =
    b"turtle front uncle idea crush write shrug there lottery flower risk shell";
const LATER_BIRTH_PHRASE: &[u8] =
    b"mammal actual flee path apple leaf mechanic right feed strategy trust sugar";
const CUT_OFF_PHRASE: &[u8] =
    b"scheme spot photo card baby mountain device kick cradle pact join borrow";
const UNREADABLE_MARKER_PHRASE: &[u8] =
    b"surface boost boring system put where shoot duty coconut wine can square";

/// Keys alone with an earlier birth whose lowering cannot be stored are
/// refused with the replay from that birth still owed: the next load lowers
/// the birth and replays.
#[test]
fn keys_attached_alone_whose_lower_birth_cannot_be_stored_leave_the_replay_owed() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let import = |birth| {
        engine.block_on(session.import_wallet(
            zeroize::Zeroizing::new(LOWERING_PHRASE.to_vec()),
            zeroize::Zeroizing::new(Vec::new()),
            crate::ImportOptions {
                birth_height: Some(birth),
                ..Default::default()
            },
        ))
    };
    let id = import(HEIGHT).unwrap();
    assert!(session.vault().delete_wallet_secret(&id.0).unwrap());
    store_checkpoint(&engine, &session, id, HEIGHT + 100);

    let refused = failing_in(
        &crate::tools::FAIL_BIRTH_STORE,
        session.data_dir(),
        id,
        || import(HEIGHT - 500),
    );

    assert!(refused.is_err());
    assert_eq!(birth_height(&engine, &session, id), HEIGHT);
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::From(HEIGHT - 501))
    );
    let session = reopen(&engine, session);
    assert_eq!(birth_height(&engine, &session, id), HEIGHT - 500);
    assert_eq!(synced_height(&engine, &session, id), HEIGHT - 501);
    assert_eq!(
        replay_record(&engine, &session, id),
        Some((HEIGHT - 501, HEIGHT + 100))
    );
}

/// A refused attach that cannot put its lower birth back keeps the replay
/// owed rather than marking the lower birth scanned. Attaching the keys
/// again, in the same session or after a reopen, alone or with a
/// lookahead, stores them and replays from the lower birth.
#[test]
fn keys_attached_whose_birth_cannot_be_put_back_leave_the_replay_owed_for_a_retry() {
    for (reopened, retry_lookahead) in [
        (false, None),
        (false, Some(200)),
        (true, None),
        (true, Some(200)),
    ] {
        let case = format!("reopened {reopened}, retry lookahead {retry_lookahead:?}");
        let dir = tempfile::tempdir().unwrap();
        let (engine, session) = open_engine(dir.path().join("data"));
        create_vault(&engine, &session);
        let import = |session: &Arc<NetworkSession>, birth, lookahead| {
            engine.block_on(session.import_wallet(
                zeroize::Zeroizing::new(PUT_BACK_PHRASE.to_vec()),
                zeroize::Zeroizing::new(Vec::new()),
                crate::ImportOptions {
                    birth_height: Some(birth),
                    lookahead,
                    ..Default::default()
                },
            ))
        };
        let id = import(&session, HEIGHT, Some(30)).unwrap();
        assert!(session.vault().delete_wallet_secret(&id.0).unwrap());
        store_checkpoint(&engine, &session, id, HEIGHT + 100);

        let refused = failing_in(
            &crate::keys::FAIL_BIRTH_PUT_BACK,
            session.data_dir(),
            id,
            || {
                failing_in(
                    &crate::keys::FAIL_LOOKAHEAD_WRITE,
                    session.data_dir(),
                    id,
                    || import(&session, HEIGHT - 500, Some(200)),
                )
            },
        );

        assert!(refused.is_err(), "{case}");
        assert_eq!(birth_height(&engine, &session, id), HEIGHT - 500, "{case}");
        assert_eq!(
            wide_scan(&engine, &session, id),
            Some(crate::keys::WideScan::Legacy(HEIGHT - 501)),
            "{case}"
        );
        let session = if reopened {
            reopen(&engine, session)
        } else {
            session
        };

        let retried = import(&session, HEIGHT - 500, retry_lookahead);

        assert_eq!(retried.unwrap(), id, "{case}");
        assert!(session.vault().has_wallet_secret(&id.0), "{case}");
        assert_eq!(birth_height(&engine, &session, id), HEIGHT - 500, "{case}");
        assert_eq!(stored_birth(&session, id), Some(HEIGHT - 500), "{case}");
        assert_eq!(synced_height(&engine, &session, id), HEIGHT - 501, "{case}");
        assert_eq!(
            replay_record(&engine, &session, id),
            Some((HEIGHT - 501, HEIGHT + 100)),
            "{case}"
        );
        if let Some(lookahead) = retry_lookahead {
            // The reopen raised it to the whole window.
            let kept = if reopened { 1_000 } else { lookahead };
            assert_eq!(gap(&engine, &session, id, bip44()), kept, "{case}");
        }
    }
}

/// An attach whose lower birth cannot be stored leaves its replay owed from
/// the start it asked for. Keys attached again with a later birth, alone or
/// with a lookahead, lower the birth to that owed start, not to their own,
/// before the wallet is marked scanned: dash-spv scans no block below the
/// birth.
#[test]
fn keys_attached_again_with_a_later_birth_lower_the_birth_to_the_replay_still_owed() {
    for lookahead in [None, Some(200)] {
        let dir = tempfile::tempdir().unwrap();
        let (engine, session) = open_engine(dir.path().join("data"));
        create_vault(&engine, &session);
        let import = |birth, lookahead| {
            engine.block_on(session.import_wallet(
                zeroize::Zeroizing::new(LATER_BIRTH_PHRASE.to_vec()),
                zeroize::Zeroizing::new(Vec::new()),
                crate::ImportOptions {
                    birth_height: Some(birth),
                    lookahead,
                    ..Default::default()
                },
            ))
        };
        let id = import(HEIGHT, None).unwrap();
        assert!(session.vault().delete_wallet_secret(&id.0).unwrap());
        store_synced_only(&session, id, 0);
        engine.block_on(async {
            let manager = session.manager().unwrap();
            let wm = manager.wallet_manager_arc();
            let mut wm = wm.write().await;
            let info = wm.get_wallet_info_mut(&id.0).unwrap();
            info.core_wallet.update_synced_height(0);
        });
        let refused = failing_in(
            &crate::tools::FAIL_BIRTH_STORE,
            session.data_dir(),
            id,
            || import(HEIGHT - 700, None),
        );
        assert!(refused.is_err());
        assert_eq!(
            wide_scan(&engine, &session, id),
            Some(crate::keys::WideScan::From(HEIGHT - 701))
        );

        assert_eq!(
            import(HEIGHT - 500, lookahead).unwrap(),
            id,
            "{lookahead:?}"
        );

        assert_eq!(synced_height(&engine, &session, id), 0, "{lookahead:?}");
        assert_eq!(
            birth_height(&engine, &session, id),
            HEIGHT - 700,
            "{lookahead:?}"
        );
        assert_eq!(
            stored_birth(&session, id),
            Some(HEIGHT - 700),
            "{lookahead:?}"
        );
        assert_eq!(
            wide_scan(&engine, &session, id),
            Some(crate::keys::WideScan::Done),
            "{lookahead:?}"
        );
    }
}

/// Keys attached alone, with no earlier birth, to a wallet whose marker
/// owes a replay but cannot be read leave the marker as it is, without
/// marking the wallet scanned: the next open replays from where it owes.
#[test]
fn keys_attached_alone_over_an_unreadable_marker_leave_the_replay_owed() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let import = |session: &Arc<NetworkSession>| {
        engine.block_on(session.import_wallet(
            zeroize::Zeroizing::new(UNREADABLE_MARKER_PHRASE.to_vec()),
            zeroize::Zeroizing::new(Vec::new()),
            crate::ImportOptions {
                birth_height: Some(HEIGHT),
                ..Default::default()
            },
        ))
    };
    let id = import(&session).unwrap();
    assert!(session.vault().delete_wallet_secret(&id.0).unwrap());
    store_checkpoint(&engine, &session, id, HEIGHT + 100);
    let owed = crate::keys::WideScan::From(HEIGHT + 50);
    set_wide_scan(&engine, &session, id, Some(owed));

    let attached = failing_in(
        &crate::keys::FAIL_WIDE_SCAN_READ,
        session.data_dir(),
        id,
        || import(&session),
    );

    assert_eq!(attached.unwrap(), id);
    assert!(session.vault().has_wallet_secret(&id.0));
    assert_eq!(wide_scan(&engine, &session, id), Some(owed));
    let session = reopen(&engine, session);
    assert_eq!(synced_height(&engine, &session, id), HEIGHT + 50);
    assert_eq!(
        replay_record(&engine, &session, id),
        Some((HEIGHT + 50, HEIGHT + 100))
    );
}

/// #172: the replay an upgrade owes lists its wallet in
/// [`crate::RescanProgress::upgrade_wallets`], also when it is resumed after
/// a quit; once it is done, the next open clears that. A replay any other
/// change owes, even one stored right after the upgrade's finished, lists
/// none.
#[test]
fn an_upgrade_replay_names_its_wallet_until_it_is_done() {
    let upgrading = |s: &NetworkSession| (s.rescan_progress().unwrap()).map(|p| p.upgrade_wallets);
    let (_dir, engine, session, id) = engine_wallet();
    store_checkpoint(&engine, &session, id, HEIGHT + 300);
    set_wide_scan(&engine, &session, id, None);

    let session = reopen(&engine, session);
    assert_eq!(upgrading(&session), Some(vec![id]));
    let session = reopen(&engine, session);
    assert_eq!(upgrading(&session), Some(vec![id]));
    commit_batch(&engine, &session, id, 200);
    let stored = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while replay_record(&engine, &session, id) != Some((200, HEIGHT + 300)) {
        assert!(std::time::Instant::now() < stored, "the progress is stored");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let session = reopen(&engine, session);
    assert_eq!(synced_height(&engine, &session, id), 200);
    assert_eq!(upgrading(&session), Some(vec![id]), "the same replay");

    store_checkpoint(&engine, &session, id, HEIGHT + 301);
    assert_eq!(replay_record(&engine, &session, id), None);
    let live = session.live().unwrap();
    engine
        .block_on(live.replay.note_rewind(id, 0, HEIGHT + 400, 0))
        .unwrap();
    drop(live);
    let session = reopen(&engine, session);
    assert_eq!(upgrading(&session), Some(Vec::new()));

    store_checkpoint(&engine, &session, id, HEIGHT + 401);
    let session = reopen(&engine, session);
    assert_eq!(upgrading(&session), None);
    assert_eq!(engine.block_on(session.upgrade_replay(id)), None);
}

/// Stores one block header at `height` under the session's chain data, as
/// dash-spv anchors its headers there.
fn store_header_anchor(engine: &Engine, session: &NetworkSession, height: u32) {
    let dir = session.data_dir().join(crate::session::SPV_DIR);
    engine.block_on(crate::tools::store_test_headers(&dir, height, 1));
}

#[test]
fn onboarding_sync_waits_for_backfill_before_recommending_a_reset() {
    let dir = dw_testutil::private_tempdir();
    let (engine, session) = open_spv_engine(dir.path().join("data"));
    store_header_anchor(&engine, &session, HEIGHT);
    start_offline_spv(&engine, &session);
    create_vault(&engine, &session);
    let id = import_from_genesis(&engine, &session);
    assert_eq!(engine.block_on(session.history_gap(false)).unwrap(), None);
    engine.block_on(session.stop_spv()).unwrap();
    let gap = engine
        .block_on(session.history_gap(false))
        .unwrap()
        .unwrap();
    assert_eq!(gap.wallets, [id]);
    assert_eq!(gap.start_height, HEIGHT);
}

/// A wallet whose birth is below the first stored block header is reported
/// until "Reset chain data and resync". The reset replays it from its
/// birth, and the next SPV start anchors its headers at or below that
/// birth, so nothing is reported with headers stored again. A payment in a
/// block below the old header start then shows once the replay reaches it.
#[test]
fn a_wallet_born_below_the_stored_headers_is_reported_until_the_chain_data_is_reset() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_spv_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = import_from_genesis(&engine, &session);
    store_checkpoint(&engine, &session, id, HEIGHT + 100);
    store_header_anchor(&engine, &session, HEIGHT);
    let to = bip44_address(&engine, &session, id, 3);
    let tx = pays(1, &to);

    let gap = engine.block_on(session.history_gap(false)).unwrap();

    assert_eq!(
        gap,
        Some(crate::tools::HistoryGap {
            start_height: HEIGHT,
            wallets: vec![id],
        })
    );
    engine.block_on(session.reset_chain_data()).unwrap();
    assert_eq!(engine.block_on(session.history_gap(false)).unwrap(), None);
    let birth = birth_height(&engine, &session, id);
    assert_eq!(
        synced_height(&engine, &session, id),
        birth.saturating_sub(1)
    );
    assert_eq!(
        replay_record(&engine, &session, id),
        Some((birth.saturating_sub(1), HEIGHT + 100))
    );
    start_offline_spv(&engine, &session);
    let spv = session.data_dir().join(crate::session::SPV_DIR);
    let header_start = || crate::tools::stored_header_start(&spv);
    // SPV counts as running before it has stored its first header.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !matches!(header_start(), Ok(Some(_))) {
        assert!(std::time::Instant::now() < deadline, "no header stored");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    engine.block_on(session.stop_spv()).unwrap();
    let start = header_start().unwrap();
    assert!(start.is_some_and(|h| h <= birth), "{start:?}");
    assert_eq!(engine.block_on(session.history_gap(false)).unwrap(), None);
    replay_at(
        &engine,
        &session,
        id,
        std::slice::from_ref(&tx),
        HEIGHT - 400,
    );
    assert_coins(
        &engine,
        &session,
        id,
        &[(OutPoint::new(tx.txid(), 0), to)],
        bip44(),
        VALUE,
    );
}

/// The folders a reset has set aside or given up in `data`.
fn set_aside(data: &std::path::Path) -> Vec<String> {
    (std::fs::read_dir(data).unwrap())
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.starts_with("spv-"))
        .collect()
}

/// A reset whose replays cannot be stored deletes nothing, and the same one
/// works once they can.
#[test]
fn a_reset_that_cannot_store_its_replays_keeps_the_chain_data() {
    let (_dir, engine, session, id) = engine_wallet();
    store_checkpoint(&engine, &session, id, HEIGHT + 100);
    store_header_anchor(&engine, &session, HEIGHT);
    let data = session.data_dir().to_path_buf();
    let start = || crate::tools::stored_header_start(&data.join("spv")).unwrap();

    fail_replay_writes(&session, true);
    engine.block_on(session.reset_chain_data()).unwrap_err();
    assert_eq!(start(), Some(HEIGHT));
    assert_eq!(set_aside(&data), [""; 0]);
    fail_replay_writes(&session, false);
    engine.block_on(session.reset_chain_data()).unwrap();
    assert_eq!(start(), None);
}

/// An SPV start in the same session ends a reset that was cut short too,
/// although dash-spv's config makes an empty chain folder before it.
#[test]
fn an_spv_start_puts_back_the_chain_data_set_aside() {
    let (_dir, engine, session, _) = engine_wallet();
    let data = session.data_dir().to_path_buf();
    // dash-spv leaves this folder in its own alone.
    std::fs::create_dir_all(data.join("spv-resetting/logs")).unwrap();
    std::fs::write(data.join("spv-resetting/logs/mine"), b"x").unwrap();
    std::fs::create_dir(data.join("spv-deleted-3")).unwrap();

    start_offline_spv(&engine, &session);
    engine.block_on(session.stop_spv()).unwrap();
    assert!(data.join("spv/logs/mine").exists());
    assert_eq!(set_aside(&data), [""; 0]);
}

/// "Reset chain data and resync" that the system refuses, or that ends
/// halfway with the process. What the next open finds is the chain data as it
/// was, or none; none only with the wallet's replay from its birth stored.
#[test]
fn a_reset_cut_short_leaves_the_chain_data_whole_or_gone() {
    use dw_appdb::fault::{Stage, arm};
    for (point, kept, recorded) in [
        ("chain_reset.refused", true, false),
        ("chain_reset.aside", true, false),
        ("chain_reset.stored", true, true),
        ("chain_reset.gone", false, true),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (engine, session) = open_spv_engine(dir.path().join("data"));
        create_vault(&engine, &session);
        let id = import_from_genesis(&engine, &session);
        store_checkpoint(&engine, &session, id, HEIGHT + 100);
        store_header_anchor(&engine, &session, HEIGHT);
        let data = session.data_dir().to_path_buf();
        let filters = |folder: &str| data.join(folder).join("filters");
        std::fs::create_dir_all(filters("spv")).unwrap();
        for file in ["a", "b"] {
            std::fs::write(filters("spv").join(file), b"x").unwrap();
        }

        arm(&data, point, Stage::After);
        let reset = engine.block_on(session.reset_chain_data());
        assert_eq!(reset.is_err(), kept, "{point}: {reset:?}");
        if point == "chain_reset.refused" {
            assert!(filters("spv").join("a").exists());
        }
        if !kept {
            // As far as the deletion came.
            std::fs::remove_file(filters("spv-deleted-0").join("a")).unwrap();
        }
        let session = reopen(&engine, session);

        assert_eq!(data.join("spv").exists(), kept, "{point}");
        for file in ["a", "b"] {
            assert_eq!(filters("spv").join(file).exists(), kept, "{point}");
        }
        assert_eq!(set_aside(&data), [""; 0], "{point}");
        let birth = birth_height(&engine, &session, id).saturating_sub(1);
        assert_eq!(
            replay_record(&engine, &session, id),
            recorded.then_some((birth, HEIGHT + 100)),
            "{point}"
        );
    }
}

/// Filters are missing from 4,100 to 5,999, and stored up to 7,999; or block
/// headers are, and all chain data goes. A wallet scanned past them goes back
/// to just below, or to its birth among them, open or closed; one still below
/// them and one born above them stay, also where it was scanned further than
/// the filters are stored, as when the app is killed. Without its headers dash-spv cannot tell
/// a fork while the app was closed: each then goes back 100 blocks at least.
#[test]
fn a_wallet_scanned_past_missing_chain_data_goes_back_to_it() {
    use crate::chain_gaps::LOOKED;
    use crate::chain_gaps::tests::{numbers, write, write_headers};
    for (synced, birth, back_to) in [
        (7_000, 0, Some(4_099)),
        (4_100, 0, Some(4_099)),
        (7_000, 5_000, Some(4_999)),
        (4_099, 0, None),
        (7_000, 6_000, None),
        (9_000, 6_000, None),
    ] {
        for (closed, headers) in [(false, false), (true, false), (false, true), (true, true)] {
            let case = format!("{synced}, born {birth}, closed {closed}, headers {headers}");
            let dir = tempfile::tempdir().unwrap();
            let (engine, session) = open_spv_engine(dir.path().join("data"));
            create_vault(&engine, &session);
            let id = import_narrow(&engine, &session, PHRASE, birth);
            store_checkpoint(&engine, &session, id, synced);
            let data = session.data_dir().to_path_buf();
            let missing = |height| (4_100..6_000).contains(&height);
            let damage = || {
                for number in 0..4 {
                    write(&data, number, |place| {
                        headers || !missing(number * 2_000 + place)
                    });
                }
                write_headers(&data, 0, |place| !headers || !missing(place));
            };
            damage();
            let left: &[u32] = if headers { &[] } else { &[0, 1] };
            if closed {
                // The hash every saved header has here.
                store_block(&engine, &session, id, synced);
                engine.block_on(session.unload_wallet(id)).unwrap();
            }
            let repair = |session: &Arc<NetworkSession>| {
                let manager = session.manager().unwrap();
                engine
                    .block_on(session.repair_chain_gaps(&manager, None))
                    .unwrap();
            };

            repair(&session);

            assert_eq!(numbers(&data), left, "{case}");
            let looked = session.appdb_op(|db| db.setting(dw_appdb::GLOBAL_SCOPE, LOOKED));
            assert!(engine.block_on(looked).unwrap().is_some(), "{case}");
            if closed {
                engine.block_on(session.load_wallet(id)).unwrap();
            }
            let fork = headers.then_some(synced - 100);
            let back_to = back_to.into_iter().chain(fork).min();
            let record = back_to.map(|checkpoint| (checkpoint, synced));
            assert_eq!(replay_record(&engine, &session, id), record, "{case}");
            let at = back_to.unwrap_or(synced);
            assert_eq!(synced_height(&engine, &session, id), at, "{case}");
            // Once: neither this session nor the next looks again.
            damage();
            repair(&session);
            let session = reopen(&engine, session);
            repair(&session);
            assert_eq!(numbers(&data), [0, 1, 2, 3], "{case}");
        }
    }
}

/// The app ends while missing filters are repaired: before any is deleted,
/// the wallet's way back is stored. What is left has no gap: the highest file
/// ends just where the scan starts again. The user hears of it once.
#[test]
fn a_repair_of_missing_filters_cut_short_is_ended_by_the_next_start() {
    use crate::chain_gaps::tests::{numbers, write};
    let dir = tempfile::tempdir().unwrap();
    let told = Arc::new(Told::default());
    let (engine, session) = open_engine_heard(dir.path().join("data"), offline(), told.clone());
    create_vault(&engine, &session);
    let id = import_from_genesis(&engine, &session);
    store_checkpoint(&engine, &session, id, 7_000);
    let data = session.data_dir().to_path_buf();
    for number in 0..4 {
        write(&data, number, |place| number != 2 || place < 100);
    }
    dw_appdb::fault::arm(&data, "chain_gaps.cut", dw_appdb::fault::Stage::After);
    let manager = session.manager().unwrap();
    (engine.block_on(session.repair_chain_gaps(&manager, None))).unwrap_err();
    drop(manager);
    assert_eq!(told.times(), 0, "nothing is checked yet");
    assert_eq!(numbers(&data), [0, 1, 2]);
    let back = Some((4_099, 7_000));
    assert_eq!(replay_record(&engine, &session, id), back);
    assert_eq!(
        synced_height(&engine, &session, id),
        4_099,
        "in this session"
    );

    let session = reopen(&engine, session);
    assert_eq!(replay_record(&engine, &session, id), back);
    let manager = session.manager().unwrap();
    engine
        .block_on(session.repair_chain_gaps(&manager, None))
        .unwrap();
    assert_eq!(numbers(&data), [0, 1, 2]);
    assert_eq!(replay_record(&engine, &session, id), back);
    assert_eq!(synced_height(&engine, &session, id), 4_099);
    // dash-spv reads the made-up checksum of a test file as filters: too many in
    // a full one.
    std::fs::remove_dir_all(data.join("spv")).unwrap();
    start_offline_spv(&engine, &session);
    engine.block_on(session.stop_spv()).unwrap();
    assert_eq!(told.times(), 1);
}

/// The missing filters are repaired, and then the start is cancelled, dash-spv
/// does not start, SPV is stopped while it does, or the setting cannot be
/// read. The user hears of the missed blocks at the next start, and once.
#[test]
fn the_user_hears_of_missed_blocks_once_spv_runs() {
    use crate::chain_gaps::tests::{numbers, write};
    use std::sync::atomic::Ordering;
    for case in ["none", "cancelled", "refused", "stopped", "unread"] {
        let dir = tempfile::tempdir().unwrap();
        let told = Arc::new(Told::default());
        let (engine, session) = open_engine_heard(dir.path().join("data"), offline(), told.clone());
        create_vault(&engine, &session);
        let id = import_from_genesis(&engine, &session);
        store_checkpoint(&engine, &session, id, 7_000);
        let data = session.data_dir().to_path_buf();
        for number in 0..4 {
            write(&data, number, |place| number > 0 || place < 100);
        }
        let wait = |what: &str, there: &dyn Fn() -> bool| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
            while !there() {
                assert!(std::time::Instant::now() < deadline, "{case}: {what}");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        match case {
            "cancelled" => {
                let manager = session.manager().unwrap();
                (engine.block_on(session.repair_chain_gaps(&manager, None))).unwrap();
                let this = Arc::clone(&session);
                let start = session.on_runtime(async move {
                    let (_cancel, cancel) = tokio::sync::watch::channel(true);
                    this.start_spv_inner(&manager, Some(&cancel)).await
                });
                engine.block_on(start).unwrap_err();
            }
            "refused" => {
                // dash-spv cannot open its lock file.
                std::fs::create_dir(data.join("spv.lock")).unwrap();
                engine.block_on(session.start_spv_unreachable()).unwrap();
                let stopped = || session.spv_state().unwrap() == crate::SpvState::Stopped;
                wait("SPV still starts", &stopped);
                std::fs::remove_dir(data.join("spv.lock")).unwrap();
            }
            "stopped" => {
                let pause = Arc::default();
                *session.platform.pause_before_running.lock().unwrap() = Some(Arc::clone(&pause));
                engine.block_on(session.start_spv_unreachable()).unwrap();
                wait("no start", &|| pause.reached.load(Ordering::SeqCst));
                let cancelled = session.platform.stopping().unwrap();
                let this = Arc::clone(&session);
                let stop = std::thread::spawn(move || {
                    let rt = this.rt.clone();
                    rt.block_on(this.stop_spv())
                });
                wait("not told to stop", &|| *cancelled.borrow());
                pause.release.notify_one();
                stop.join().unwrap().unwrap();
            }
            "unread" => {
                let point = "chain_gaps.untold";
                dw_appdb::fault::arm(&data, point, dw_appdb::fault::Stage::After);
                start_offline_spv(&engine, &session);
                engine.block_on(session.stop_spv()).unwrap();
            }
            _ => {}
        }
        assert_eq!(told.times(), 0, "{case}");
        let repaired = case != "none";
        assert_eq!(numbers(&data).contains(&3), !repaired, "{case}");

        let session = reopen(&engine, session);
        for _ in 0..2 {
            start_offline_spv(&engine, &session);
            // Waits for the start, which tells once it reads `Running`.
            engine.block_on(session.stop_spv()).unwrap();
            assert_eq!(told.times(), 1, "{case}");
        }
    }
}

/// How often the engine said that blocks were missed.
#[derive(Default)]
struct Told(std::sync::atomic::AtomicUsize);

impl Told {
    fn times(&self) -> usize {
        self.0.load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl crate::EventSink for Told {
    fn emit(&self, event: crate::EngineEvent) {
        let missed = crate::NoticeCode::BlocksMissed;
        if matches!(event, crate::EngineEvent::Notice { code, .. } if code == missed) {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }
}

/// Block headers are missing, and the app ends while the chain data goes: it
/// is still whole, or gone from where dash-spv reads it. The system does not
/// let go of it at first: the wallet is back all the same, and the user hears
/// of it once.
#[test]
fn missing_headers_leave_the_chain_data_whole_or_gone() {
    use crate::chain_gaps::tests::{numbers, write, write_headers};
    for (point, whole) in [("chain_reset.refused", true), ("chain_reset.gone", false)] {
        let dir = tempfile::tempdir().unwrap();
        let options = crate::SessionOptions {
            no_platform: true,
            ..offline()
        };
        let told = Arc::new(Told::default());
        let (engine, session) =
            open_engine_heard(dir.path().join("data"), options, Arc::clone(&told) as _);
        create_vault(&engine, &session);
        let id = import_from_genesis(&engine, &session);
        store_checkpoint(&engine, &session, id, 7_000);
        let data = session.data_dir().to_path_buf();
        for number in 0..4 {
            write(&data, number, |_| true);
        }
        write_headers(&data, 0, |place| !(4_100..6_000).contains(&place));
        dw_appdb::fault::arm(&data, point, dw_appdb::fault::Stage::After);
        let manager = session.manager().unwrap();
        let repaired = engine.block_on(session.repair_chain_gaps(&manager, None));
        drop(manager);
        assert_eq!(repaired.is_err(), whole, "{point}");
        assert_eq!(told.times(), 0, "{point}");
        let left: &[u32] = if whole { &[0, 1, 2, 3] } else { &[] };
        assert_eq!(numbers(&data), left, "{point}");
        assert_eq!(synced_height(&engine, &session, id), 4_099, "{point}");

        let session = reopen(&engine, session);
        start_offline_spv(&engine, &session);
        assert_eq!(set_aside(&data), [""; 0], "{point}");
        assert_eq!(numbers(&data), [0; 0], "{point}");
        let record = replay_record(&engine, &session, id);
        assert_eq!(record, Some((4_099, 7_000)), "{point}");
        assert_eq!(synced_height(&engine, &session, id), 4_099, "{point}");
        engine.block_on(session.stop_spv()).unwrap();
        assert_eq!(told.times(), 1);
    }
}

/// The chain data cannot be deleted at one start after another. Each finds
/// the wallet, open or closed, back already, and leads it no further.
#[test]
fn a_repair_that_fails_again_and_again_leads_a_wallet_back_once() {
    use crate::chain_gaps::tests::{numbers, write, write_filter_headers};
    for closed in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let (engine, mut session) = open_spv_engine(dir.path().join("data"));
        create_vault(&engine, &session);
        let id = import_from_genesis(&engine, &session);
        store_checkpoint(&engine, &session, id, 3_000);
        let data = session.data_dir().to_path_buf();
        write(&data, 0, |_| true);
        write_filter_headers(&data, 0, |place| place != 7 && place < 3_000);
        for fails in [true, true, true, false] {
            if closed {
                engine.block_on(session.unload_wallet(id)).unwrap();
            }
            if fails {
                let point = "chain_reset.refused";
                dw_appdb::fault::arm(&data, point, dw_appdb::fault::Stage::After);
            }
            let manager = session.manager().unwrap();
            let repaired = engine.block_on(session.repair_chain_gaps(&manager, None));
            drop(manager);
            assert_eq!(repaired.is_err(), fails);
            assert_eq!(numbers(&data).is_empty(), !fails);
            if closed {
                engine.block_on(session.load_wallet(id)).unwrap();
            }
            let record = replay_record(&engine, &session, id);
            assert_eq!(record, Some((2_900, 3_000)), "closed {closed}");
            assert_eq!(synced_height(&engine, &session, id), 2_900);
            session = reopen(&engine, session);
        }
    }
}

/// Of two gaps a wallet was scanned past only the second: it goes back to
/// that one, and one that was scanned only between them stays. The filters go
/// from the first up.
#[test]
fn a_wallet_goes_back_to_the_missing_blocks_it_was_scanned_past_only() {
    use crate::chain_gaps::tests::{numbers, write};
    for (synced, back_to) in [(7_000, None), (9_500, Some(7_999))] {
        let dir = tempfile::tempdir().unwrap();
        let (engine, session) = open_spv_engine(dir.path().join("data"));
        create_vault(&engine, &session);
        let id = import_narrow(&engine, &session, PHRASE, 3_000);
        store_checkpoint(&engine, &session, id, synced);
        let data = session.data_dir().to_path_buf();
        for number in 0..6 {
            write(&data, number, |place| number % 3 != 1 || place >= 1_000);
        }
        let manager = session.manager().unwrap();
        engine
            .block_on(session.repair_chain_gaps(&manager, None))
            .unwrap();
        assert_eq!(numbers(&data), [0]);
        let record = back_to.map(|checkpoint| (checkpoint, synced));
        assert_eq!(replay_record(&engine, &session, id), record);
        let at = back_to.unwrap_or(synced);
        assert_eq!(synced_height(&engine, &session, id), at);
    }
}

/// The repair ends after each file it deletes, start after start: a wallet
/// that was scanned only between two gaps stays all the time.
#[test]
fn a_deletion_cut_short_leads_no_further_wallet_back() {
    use crate::chain_gaps::tests::{numbers, write};
    let dir = tempfile::tempdir().unwrap();
    let (engine, mut session) = open_spv_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let between = import_narrow(&engine, &session, PHRASE, 3_000);
    store_checkpoint(&engine, &session, between, 7_000);
    let data = session.data_dir().to_path_buf();
    for number in 0..6 {
        write(&data, number, |place| number % 3 != 1 || place >= 1_000);
    }
    for left in [5, 4, 3, 2, 1] {
        dw_appdb::fault::arm(&data, "chain_gaps.cut", dw_appdb::fault::Stage::After);
        let manager = session.manager().unwrap();
        (engine.block_on(session.repair_chain_gaps(&manager, None))).unwrap_err();
        drop(manager);
        assert_eq!(numbers(&data).len(), left);
        session = reopen(&engine, session);
        assert_eq!(replay_record(&engine, &session, between), None);
        assert_eq!(synced_height(&engine, &session, between), 7_000);
    }
    assert_eq!(numbers(&data), [0]);
}

/// The filters release 0.3.0 stored, up to block 105, and the next file but
/// one: dash-spv makes its own form of them at this start, after the look.
#[test]
fn missing_filters_among_those_of_an_older_release_are_found() {
    use crate::chain_gaps::tests::{numbers, of_release};
    let (_dir, engine, session, id) = engine_wallet();
    store_checkpoint(&engine, &session, id, 4_050);
    let data = session.data_dir().to_path_buf();
    let spv = data.join("spv");
    std::fs::create_dir_all(spv.join("filters")).unwrap();
    std::fs::write(spv.join("version.json"), r#"{"version": 2}"#).unwrap();
    for number in [0, 2] {
        let to = spv.join(format!("filters/segment_{number:06}.dat"));
        std::fs::copy(of_release("v0.3.0", "filters"), to).unwrap();
    }
    use crate::{chain_files::opening, sync::Opening};
    assert_eq!(opening(&data), Opening::Rewrite);
    start_offline_spv(&engine, &session);
    assert_eq!(opening(&data), Opening::Read, "dash-spv's own form");
    std::fs::write(spv.join("migration_in_progress"), []).unwrap();
    assert_eq!(opening(&data), Opening::Rewrite, "one was cut short");
    std::fs::remove_file(spv.join("migration_in_progress")).unwrap();
    let record = replay_record(&engine, &session, id);
    assert_eq!(record, Some((105, 4_050)));
    assert_eq!(numbers(&data), [0; 0]);
}

/// dash-spv deletes damaged chain data file by file. Ended halfway, by the app
/// or by an error, it leaves filters with a file missing among them, which it
/// takes for whole. The look is done long since, but whatever opens the data
/// next looks again, in this session or a later one: the wallet goes back to
/// the missing filters, and the user hears of it once.
#[test]
fn a_filter_file_missing_at_a_later_start_is_found() {
    use crate::chain_gaps::tests::{numbers, write_unchecked};
    use std::sync::atomic::Ordering::SeqCst;
    for start in ["reopened", "restarted", "peers", "rebuilt", "revived"] {
        let dir = tempfile::tempdir().unwrap();
        let told = Arc::new(Told::default());
        let (engine, mut session) =
            open_engine_heard(dir.path().join("data"), offline(), told.clone());
        create_vault(&engine, &session);
        let id = import_from_genesis(&engine, &session);
        store_checkpoint(&engine, &session, id, 7_000);
        let data = session.data_dir().to_path_buf();
        write_unchecked(&data, 4);
        for _ in 0..2 {
            start_offline_spv(&engine, &session);
            assert_eq!(numbers(&data), [0, 1, 2, 3], "{start}");
            assert_eq!(replay_record(&engine, &session, id), None, "{start}");
            engine.block_on(session.stop_spv()).unwrap();
        }

        let running = matches!(start, "peers" | "rebuilt" | "revived");
        if running {
            start_offline_spv(&engine, &session);
        }
        std::fs::remove_file(data.join("spv/filters/segment_000001.dat")).unwrap();
        match start {
            "reopened" => session = reopen(&engine, session),
            // One that held a lock the check takes would wait for itself.
            "peers" => engine
                .block_on(async {
                    let limit = std::time::Duration::from_secs(60);
                    tokio::time::timeout(limit, session.rotate_peers()).await
                })
                .expect("the restart ends")
                .unwrap(),
            "rebuilt" => session.request_rebroadcast_rebuild(),
            // The sync's own loop ended, and it starts again by itself.
            "revived" => session.spv_ended.store(true, SeqCst),
            _ => {}
        }
        if !running {
            start_offline_spv(&engine, &session);
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while told.times() == 0 {
            assert!(std::time::Instant::now() < deadline, "{start}: not told");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        session.spv_ended.store(false, SeqCst);
        let back = Some((1_999, 7_000));
        assert_eq!(replay_record(&engine, &session, id), back, "{start}");
        engine.block_on(session.stop_spv()).unwrap();
        assert_eq!(numbers(&data), [0], "{start}");

        start_offline_spv(&engine, &session);
        engine.block_on(session.stop_spv()).unwrap();
        assert_eq!(replay_record(&engine, &session, id), back, "{start}");
        assert_eq!(told.times(), 1, "{start}");
    }
}

/// A start raises a wallet's processed height to its scan's place, and no
/// further: not above where a replay stands, and not to a block above the scan,
/// which a run that was ended had processed. Nothing else changes, with no peer
/// to sync from.
#[test]
fn a_start_raises_the_processed_height_to_the_scans_place() {
    use platform_wallet::changeset::{
        CoreChangeSet, PlatformWalletChangeSet, PlatformWalletPersistence,
    };
    for (processed, replay, raised) in [
        (2_000, None, 7_000),
        (2_000, Some(3_000), 3_000),
        (7_100, None, 7_100),
        (7_000, Some(3_000), 7_000),
        (7_000, None, 7_000),
    ] {
        let case = format!("{processed}, {replay:?}");
        let dir = tempfile::tempdir().unwrap();
        let told = Arc::new(Told::default());
        let (engine, session) = open_engine_heard(dir.path().join("data"), offline(), told.clone());
        create_vault(&engine, &session);
        let id = import_from_genesis(&engine, &session);
        let live = session.live().unwrap();
        let changeset = PlatformWalletChangeSet {
            core: Some(CoreChangeSet {
                last_processed_height: Some(processed),
                synced_height: Some(7_000),
                ..Default::default()
            }),
            ..Default::default()
        };
        live.store.store(id.0, changeset).unwrap();
        live.store.flush(id.0).unwrap();
        if let Some(reached) = replay {
            engine
                .block_on(live.replay.note_rewind(id, reached, 7_000, 0))
                .unwrap();
        }
        engine.block_on(live.replay.settled());
        drop(live);
        let session = reopen(&engine, session);
        let heights = || {
            let manager = session.manager().unwrap();
            let wm = manager.wallet_manager_arc();
            let wm = engine.block_on(wm.read());
            let core = &wm.get_wallet_info(&id.0).unwrap().core_wallet;
            (core.last_processed_height(), core.synced_height())
        };
        let hub_height = || session.hub.wallet_state(&id).unwrap().processed_height;
        let seen = || {
            let state = session.wallet_scan_height(&id);
            let record = replay_record(&engine, &session, id);
            (state, record, session.balances(&id).unwrap(), told.times())
        };
        let scanned = replay.unwrap_or(7_000);
        assert_eq!(heights(), (processed, scanned), "{case}");
        let before = seen();
        assert_eq!(before.1, replay.map(|reached| (reached, 7_000)), "{case}");
        for _ in 0..2 {
            start_offline_spv(&engine, &session);
            assert_eq!(heights(), (raised, scanned), "{case}");
            assert_eq!(hub_height(), raised, "{case}");
            engine.block_on(session.stop_spv()).unwrap();
            assert_eq!(seen(), before, "{case}");
        }
        if replay.is_none() {
            start_offline_spv(&engine, &session);
            engine.block_on(session.store_scanned_block(id));
            engine.block_on(session.unload_wallet(id)).unwrap();
            engine.block_on(session.load_wallet(id)).unwrap();
            assert_eq!(
                heights(),
                (raised, scanned),
                "{case}, opened while SPV runs"
            );
            assert_eq!(hub_height(), raised, "{case}, opened while SPV runs");
            engine.block_on(session.stop_spv()).unwrap();
        }
    }
}

/// A deletion that ended after the headers can leave filters without a file
/// missing among them, where no headers are stored. The next start deletes all
/// of it. The wallet, scanned long before, goes back over its last blocks as
/// after any deletion of the headers, and hears of nothing.
#[test]
fn filters_left_without_headers_go_at_the_next_start() {
    use crate::chain_gaps::tests::{numbers, write_unchecked};
    for left in [&[0u32, 1][..], &[2, 3], &[0, 1, 2, 3], &[0, 3]] {
        let dir = tempfile::tempdir().unwrap();
        let told = Arc::new(Told::default());
        let (engine, session) = open_engine_heard(dir.path().join("data"), offline(), told.clone());
        create_vault(&engine, &session);
        let id = import_from_genesis(&engine, &session);
        store_checkpoint(&engine, &session, id, 7_000);
        let data = session.data_dir().to_path_buf();
        write_unchecked(&data, 4);
        start_offline_spv(&engine, &session);
        engine.block_on(session.stop_spv()).unwrap();
        assert_eq!(numbers(&data), [0, 1, 2, 3]);
        assert_eq!(replay_record(&engine, &session, id), None);

        std::fs::remove_dir_all(data.join("spv/block_headers")).unwrap();
        for number in (0..4).filter(|number| !left.contains(number)) {
            let file = format!("spv/filters/segment_{number:06}.dat");
            std::fs::remove_file(data.join(file)).unwrap();
        }
        let session = reopen(&engine, session);
        for _ in 0..2 {
            start_offline_spv(&engine, &session);
            engine.block_on(session.stop_spv()).unwrap();
            assert!(numbers(&data).is_empty(), "{left:?}");
            let back = Some((6_900, 7_000));
            assert_eq!(replay_record(&engine, &session, id), back, "{left:?}");
            assert!(data.join("spv/block_headers/segment_000000.dat").exists());
        }
        assert_eq!(told.times(), 0, "{left:?}");
    }
}

/// dash-spv refuses a second client beside a running one: the start went on only
/// because the chain data's check, which finds nothing here, stopped the first.
#[test]
fn the_chain_data_is_checked_with_no_client_left() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_spv_engine(dir.path().join("data"));
    start_offline_spv(&engine, &session);
    let s = Arc::clone(&session);
    engine
        .block_on(session.on_runtime(async move { s.start_spv_inner(&*s.manager()?, None).await }))
        .unwrap();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while session.spv_state().unwrap() != crate::SpvState::Running {
        assert!(std::time::Instant::now() < until, "it doesn't run");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    engine.block_on(session.stop_spv()).unwrap();
}

/// The repair of a missing file is cut short once the files above it are gone:
/// no number is missing any more, but a gap further down is still there.
#[test]
fn a_repair_of_a_missing_file_cut_short_is_ended_by_the_next_start() {
    use crate::chain_gaps::tests::{numbers, write};
    let (_dir, engine, session, id) = engine_wallet();
    store_checkpoint(&engine, &session, id, 9_000);
    let data = session.data_dir().to_path_buf();
    let repair = |session: &Arc<NetworkSession>| {
        let manager = session.manager().unwrap();
        engine.block_on(session.repair_chain_gaps(&manager, None))
    };
    for number in 0..5 {
        write(&data, number, |_| true);
    }
    repair(&session).unwrap();

    write(&data, 1, |place| !(100..=200).contains(&place));
    std::fs::remove_file(data.join("spv/filters/segment_000003.dat")).unwrap();
    dw_appdb::fault::arm(&data, "chain_gaps.cut", dw_appdb::fault::Stage::After);
    repair(&session).unwrap_err();
    assert_eq!(numbers(&data), [0, 1, 2]);

    let session = reopen(&engine, session);
    repair(&session).unwrap();
    assert_eq!(numbers(&data), [0]);
    assert_eq!(replay_record(&engine, &session, id), Some((2_099, 9_000)));
}

const DELETION_ROOT: &str = "DWD_DELETION_ROOT";
/// Enough filter files for a deletion that takes a while.
const DELETION_FILES: u32 = 3_000;

/// Starts SPV on chain data with one damaged filter file, scanned to its end.
#[test]
#[ignore = "the child process of the kill test below"]
fn cut_deletion_child() {
    let Some(root) = std::env::var_os(DELETION_ROOT) else {
        return;
    };
    let root = std::path::PathBuf::from(root);
    let (engine, session) = open_spv_engine(root.join("data"));
    create_vault(&engine, &session);
    let id = import_from_genesis(&engine, &session);
    store_checkpoint(&engine, &session, id, DELETION_FILES * 2_000 - 1);
    let data = session.data_dir().to_path_buf();
    crate::chain_gaps::tests::write_unchecked(&data, DELETION_FILES);
    start_offline_spv(&engine, &session);
    engine.block_on(session.stop_spv()).unwrap();
    let damaged = data.join("spv/filters/segment_001500.dat");
    let mut bytes = std::fs::read(&damaged).unwrap();
    bytes[0] ^= 1;
    std::fs::write(&damaged, bytes).unwrap();
    std::fs::write(root.join("ready.tmp"), data.to_str().unwrap()).unwrap();
    std::fs::rename(root.join("ready.tmp"), root.join("ready")).unwrap();
    let _ = engine.block_on(session.start_spv());
    std::thread::sleep(std::time::Duration::from_secs(120));
}

/// The app is killed while dash-spv itself deletes damaged chain data. The
/// next start finds the filters missing among those left, though the look is
/// done, and the wallet goes back to them. The file system decides what goes
/// first: with the headers gone the wallet goes back over its last blocks
/// only. A kill before the first or after the last file leaves none missing:
/// then another child is killed. On a file system that lists its files in
/// order (tmpfs) none ever is.
#[test]
#[ignore = "kills a child process (nightly)"]
fn kill9_chain_data_deleted_in_part_is_looked_through_again() {
    use crate::chain_gaps::tests::numbers;
    use std::process::{Command, Stdio};
    let hole = |left: &[u32]| {
        (left.windows(2))
            .find(|pair| pair[1] - pair[0] > 1)
            .map(|pair| pair[0] + 1)
    };
    let (dir, missing) = (0..10)
        .find_map(|_| {
            let dir = dw_testutil::private_tempdir();
            let mut child = Command::new(std::env::current_exe().unwrap())
                .args(["restore_tests::cut_deletion_child", "--exact", "--ignored"])
                .env(DELETION_ROOT, dir.path())
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
            let ready = dir.path().join("ready");
            while !ready.exists() {
                assert!(child.try_wait().unwrap().is_none(), "the child ended");
                assert!(std::time::Instant::now() < deadline, "the child hangs");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let data = std::path::PathBuf::from(std::fs::read_to_string(ready).unwrap());
            let files = || std::fs::read_dir(data.join("spv/filters")).map_or(0, |d| d.count());
            while files() == DELETION_FILES as usize {
                assert!(std::time::Instant::now() < deadline, "nothing is deleted");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            child.kill().unwrap();
            child.wait().unwrap();
            hole(&numbers(&data)).map(|missing| (dir, missing))
        })
        .expect("a deletion cut short");

    let (engine, session) = open_spv_engine(dir.path().join("data"));
    let id = WalletId(session.manager().unwrap().list_wallet_ids_blocking()[0]);
    let first = missing * 2_000;
    let headers = std::fs::read_dir(session.data_dir().join("spv/block_headers"));
    let headers_left = headers.is_ok_and(|mut files| files.next().is_some());
    start_offline_spv(&engine, &session);
    engine.block_on(session.stop_spv()).unwrap();
    let scanned = DELETION_FILES * 2_000 - 1;
    let back = if headers_left {
        first - 1
    } else {
        scanned - 100
    };
    let record = replay_record(&engine, &session, id);
    assert_eq!(
        record,
        Some((back, scanned)),
        "headers left: {headers_left}"
    );
    let left = numbers(session.data_dir());
    assert_eq!(hole(&left), None);
    assert!(left.last().is_none_or(|last| last * 2_000 < first));
}

/// A number missing beside files without a filter is no gap, so the look has
/// no wallet to set back. It deletes those files, whichever end they are at,
/// and no later start takes the number for a missing file again.
#[test]
fn a_number_missing_beside_empty_files_is_looked_at_once() {
    use crate::chain_gaps::tests::{numbers, write};
    let (_dir, engine, session, id) = engine_wallet();
    store_checkpoint(&engine, &session, id, 15_000);
    let data = session.data_dir().to_path_buf();
    let repair = |session: &Arc<NetworkSession>| {
        let manager = session.manager().unwrap();
        (engine.block_on(session.repair_chain_gaps(&manager, None))).unwrap();
    };
    for number in [2, 3] {
        write(&data, number, |_| true);
    }
    repair(&session);

    for number in [0, 5, 6] {
        write(&data, number, |_| false);
    }
    std::fs::write(data.join("spv/filters/segment_4294967295.dat"), b"x").unwrap();
    std::fs::write(data.join("spv/filters/segment_1 (copy).dat"), b"x").unwrap();
    let session = reopen(&engine, session);
    repair(&session);
    assert_eq!(numbers(&data), [2, 3, u32::MAX]);
    assert_eq!(replay_record(&engine, &session, id), None);

    // A further look would find this.
    write(&data, 2, |place| !(100..=200).contains(&place));
    let session = reopen(&engine, session);
    repair(&session);
    assert_eq!(numbers(&data), [2, 3, u32::MAX]);
    assert_eq!(replay_record(&engine, &session, id), None);
}

/// A file of a form the look does not know may be one dash-spv is about to
/// convert: the next start looks again.
#[test]
fn a_look_past_a_file_of_unknown_form_is_not_the_last() {
    use crate::chain_gaps::LOOKED;
    use crate::chain_gaps::tests::write;
    let (_dir, engine, session, id) = engine_wallet();
    store_checkpoint(&engine, &session, id, 5_000);
    let data = session.data_dir().to_path_buf();
    write(&data, 0, |_| true);
    write(&data, 1, |_| true);
    std::fs::write(data.join("spv/filters/segment_000001.dat"), [1; 5_000]).unwrap();
    write(&data, 2, |_| true);
    let look = |session: &Arc<NetworkSession>| {
        let manager = session.manager().unwrap();
        engine
            .block_on(session.repair_chain_gaps(&manager, None))
            .unwrap();
        let looked = session.appdb_op(|db| db.setting(dw_appdb::GLOBAL_SCOPE, LOOKED));
        engine.block_on(looked).unwrap().is_some()
    };
    assert!(!look(&session));
    assert_eq!(replay_record(&engine, &session, id), None);

    write(&data, 1, |place| place < 100);
    let session = reopen(&engine, session);
    assert!(look(&session));
    assert_eq!(replay_record(&engine, &session, id), Some((2_099, 5_000)));
}

/// The new name of the chain folder cannot be made sure of: the look is not
/// done, so should a power cut bring the old one back, the next start finds
/// it.
#[test]
fn chain_data_that_can_come_back_is_looked_through_again() {
    use crate::chain_gaps::LOOKED;
    use crate::chain_gaps::tests::{numbers, write, write_headers};
    use dw_appdb::fault::{Stage, arm};
    let (_dir, engine, session, id) = engine_wallet();
    store_checkpoint(&engine, &session, id, 7_000);
    let data = session.data_dir().to_path_buf();
    write(&data, 0, |_| true);
    write_headers(&data, 0, |place| !(4_100..6_000).contains(&place));
    // Once before the files would go, once before the look is done.
    arm(&data, "chain_files.sync", Stage::After);
    arm(&data, "chain_files.sync", Stage::After);
    let repair = |session: &Arc<NetworkSession>| {
        let manager = session.manager().unwrap();
        engine
            .block_on(session.repair_chain_gaps(&manager, None))
            .unwrap();
        let looked = session.appdb_op(|db| db.setting(dw_appdb::GLOBAL_SCOPE, LOOKED));
        engine.block_on(looked).unwrap().is_some()
    };
    assert!(!repair(&session));
    let back = Some((4_099, 7_000));
    assert_eq!(replay_record(&engine, &session, id), back);

    std::fs::rename(data.join("spv-deleted-0"), data.join("spv")).unwrap();
    let session = reopen(&engine, session);
    assert_eq!(numbers(&data), [0]);
    assert!(repair(&session));
    assert_eq!(numbers(&data), [0; 0]);
    assert_eq!(set_aside(&data), [""; 0]);
    assert_eq!(replay_record(&engine, &session, id), back);
    assert_eq!(synced_height(&engine, &session, id), 4_099);
}

/// Filter headers alone are missing, which no scan reads: the chain data goes
/// at once, not file by file as dash-spv deletes it, and a wallet goes back
/// only over the blocks a fork could have replaced meanwhile.
#[test]
fn missing_filter_headers_set_a_wallet_back_over_its_last_blocks() {
    use crate::chain_gaps::tests::{numbers, write, write_filter_headers};
    let (_dir, engine, session, id) = engine_wallet();
    store_checkpoint(&engine, &session, id, 3_000);
    let data = session.data_dir().to_path_buf();
    write(&data, 0, |_| true);
    write_filter_headers(&data, 0, |place| place != 7 && place < 3_000);
    let manager = session.manager().unwrap();
    engine
        .block_on(session.repair_chain_gaps(&manager, None))
        .unwrap();
    assert_eq!(numbers(&data), [0; 0]);
    assert_eq!(set_aside(&data), [""; 0]);
    assert_eq!(replay_record(&engine, &session, id), Some((2_900, 3_000)));
    assert_eq!(synced_height(&engine, &session, id), 2_900);
}

/// Starts SPV with filters 0 to 7,999 stored, some missing in the first file,
/// and holds the look at the second. By then it has lasted long enough for
/// hosts to see it.
fn hold_the_look(engine: &Engine, session: &Arc<NetworkSession>) -> crate::chain_gaps::tests::Hold {
    let data = session.data_dir();
    for number in 0..4 {
        crate::chain_gaps::tests::write(data, number, |place| number > 0 || place < 100);
    }
    let held = data.join("spv/filters/segment_000001.dat");
    let hold = crate::chain_gaps::tests::Hold::at(held);

    let began = std::time::Instant::now();
    engine.block_on(session.start_spv()).unwrap();
    hold.reached();
    assert_eq!(session.spv_state().unwrap(), crate::SpvState::Starting);
    let checking = session.sync_snapshot().unwrap().checking;
    if began.elapsed() < crate::sync::CHECK_QUIET {
        assert_eq!(checking, None, "too soon");
    }
    std::thread::sleep(crate::sync::CHECK_QUIET);
    let check = session.sync_snapshot().unwrap().checking.unwrap();
    assert!((1..100).contains(&check.percent.unwrap()), "{check:?}");
    hold
}

/// The watch that starts SPV again when it is down (`spv_watch`) leaves a
/// start alone that looks through the stored blocks, however long it stays at
/// one file, and hosts see for how long. A stop and a quit wait for no file:
/// a system that never answers would hold them up.
#[test]
fn a_look_that_hangs_is_not_started_again_and_holds_up_no_stop_or_quit() {
    use crate::chain_gaps::{LOOKED, tests::numbers};
    let limit = std::time::Duration::from_secs(20);
    let (_dir, engine, session, id) = engine_wallet();
    store_checkpoint(&engine, &session, id, 9_000);
    let hold = hold_the_look(&engine, &session);
    let cancelled = session.platform.stopping().unwrap();
    let at = session.sync_snapshot().unwrap().checking;
    // Several times what the watch waits before it starts SPV again.
    std::thread::sleep(std::time::Duration::from_secs(1));
    let revived = &session.spv_revived;
    assert_eq!(revived.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert!(!*cancelled.borrow());
    assert_eq!(session.spv_state().unwrap(), crate::SpvState::Starting);
    let snapshot = session.sync_snapshot().unwrap();
    assert_eq!(snapshot.checking, at);
    assert!(snapshot.seconds_since_progress.unwrap() >= 3);
    assert!(!session.start_hangs());

    let stop = async { tokio::time::timeout(limit, session.stop_spv()).await };
    engine.block_on(stop).expect("the stop waits").unwrap();
    assert_eq!(session.spv_state().unwrap(), crate::SpvState::Stopped);
    // What that look still reads is no check any more, and what it finds says
    // nothing of any file: the gap is still there, and still to be found.
    drop(hold);
    std::thread::sleep(crate::sync::CHECK_QUIET);
    let untouched = |engine: &Engine, session: &Arc<NetworkSession>| {
        assert_eq!(session.sync_snapshot().unwrap().checking, None);
        assert_eq!(synced_height(engine, session, id), 9_000);
        assert_eq!(replay_record(engine, session, id), None);
        assert_eq!(numbers(session.data_dir()), [0, 1, 2, 3]);
        assert_eq!(set_aside(session.data_dir()), [""; 0]);
        let looked = session.appdb_op(|db| db.setting(dw_appdb::GLOBAL_SCOPE, LOOKED));
        assert_eq!(engine.block_on(looked).unwrap(), None);
    };
    untouched(&engine, &session);

    let hold = hold_the_look(&engine, &session);
    let quit = async { tokio::time::timeout(limit, engine.shutdown()).await };
    engine.block_on(quit).expect("the quit waits").unwrap();
    // The next start meets the files while that read still goes on.
    drop(session);
    let session = engine
        .block_on(engine.open_network(DashNetwork::Regtest, offline()))
        .unwrap();
    untouched(&engine, &session);
    drop(hold);
    start_offline_spv(&engine, &session);
    assert_eq!(replay_record(&engine, &session, id), Some((99, 9_000)));
}

/// A file that cannot be read ends the start: hosts no longer see the check,
/// nothing has changed, and the look is not done.
#[test]
fn an_error_ends_the_look_and_the_check_hosts_see() {
    let (_dir, engine, session, id) = engine_wallet();
    store_checkpoint(&engine, &session, id, 9_000);
    let hold = hold_the_look(&engine, &session);
    let next = session.data_dir().join("spv/filters/segment_000002.dat");
    std::fs::remove_file(&next).unwrap();
    std::fs::create_dir(&next).unwrap();
    drop(hold);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while session.spv_state().unwrap() != crate::SpvState::Stopped {
        assert!(std::time::Instant::now() < deadline, "still starting");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(session.sync_snapshot().unwrap().checking, None);
    let looked =
        session.appdb_op(|db| db.setting(dw_appdb::GLOBAL_SCOPE, crate::chain_gaps::LOOKED));
    assert_eq!(engine.block_on(looked).unwrap(), None);
    assert_eq!(replay_record(&engine, &session, id), None);
    assert_eq!(synced_height(&engine, &session, id), 9_000);
}

/// SPV is stopped (the app quits, another network is chosen) while the first
/// look reads the files. The stop waits for one file, not for the look, and
/// the look counts as not done: nothing has changed, and the next start looks
/// from the beginning. Hosts see it meanwhile, once it takes a while.
#[test]
fn a_stop_ends_the_look_which_the_next_start_begins_again() {
    use crate::chain_gaps::{LOOKED, tests::numbers};
    let (_dir, engine, session, id) = engine_wallet();
    store_checkpoint(&engine, &session, id, 9_000);
    let data = session.data_dir().to_path_buf();
    let hold = hold_the_look(&engine, &session);

    let cancelled = session.platform.stopping().unwrap();
    let stop = {
        let session = Arc::clone(&session);
        std::thread::spawn(move || {
            let rt = session.rt.clone();
            rt.block_on(session.stop_spv())
        })
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !*cancelled.borrow() {
        assert!(std::time::Instant::now() < deadline, "not told to stop");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    drop(hold);
    stop.join().unwrap().unwrap();
    assert_eq!(session.spv_state().unwrap(), crate::SpvState::Stopped);
    assert_eq!(session.sync_snapshot().unwrap().checking, None);
    let looked = session.appdb_op(|db| db.setting(dw_appdb::GLOBAL_SCOPE, LOOKED));
    assert_eq!(engine.block_on(looked).unwrap(), None);
    assert_eq!(replay_record(&engine, &session, id), None);
    assert_eq!(synced_height(&engine, &session, id), 9_000);
    assert_eq!(numbers(&data), [0, 1, 2, 3]);

    start_offline_spv(&engine, &session);
    let back = Some((99, 9_000));
    assert_eq!(replay_record(&engine, &session, id), back);
    assert_eq!(session.sync_snapshot().unwrap().checking, None);
}

/// The first SPV start looks, before dash-spv opens the files.
#[test]
fn the_first_spv_start_looks_for_missing_filters() {
    use crate::chain_gaps::tests::write;
    let (_dir, engine, session, id) = engine_wallet();
    store_checkpoint(&engine, &session, id, 3_000);
    write(session.data_dir(), 0, |place| place < 100);
    write(session.data_dir(), 1, |_| true);
    start_offline_spv(&engine, &session);
    let back = Some((99, 3_000));
    assert_eq!(replay_record(&engine, &session, id), back);
}

#[test]
fn a_wallet_born_at_the_first_stored_header_is_not_reported() {
    let (_dir, engine, session, _) = engine_wallet();
    store_header_anchor(&engine, &session, 0);

    assert_eq!(engine.block_on(session.history_gap(false)).unwrap(), None);
}

#[test]
fn multi_wallet_rescan_publishes_earlier_rewinds_when_a_later_wallet_fails() {
    let dir = dw_testutil::private_tempdir();
    let (engine, session) = open_spv_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let _a = created(&engine, &session);
    let _b = created(&engine, &session);
    let order = session.manager().unwrap().list_wallet_ids_blocking();
    assert_eq!(order.len(), 2);
    let (first, second) = (WalletId(order[0]), WalletId(order[1]));
    for id in [first, second] {
        engine
            .block_on(session.set_birth_height(id, HEIGHT))
            .unwrap();
        store_checkpoint(&engine, &session, id, HEIGHT);
    }
    start_offline_spv(&engine, &session);

    let from = HEIGHT - 500;
    let err = failing_in(
        &crate::tools::FAIL_BIRTH_STORE,
        session.data_dir(),
        second,
        || engine.block_on(session.rescan(crate::RescanFrom::Height(from))),
    )
    .expect_err("second wallet's birth store fails");
    assert!(
        err.to_string().contains("test: birth height not stored"),
        "{err:?}"
    );

    let progress = session
        .rescan_progress()
        .unwrap()
        .expect("earlier rewound wallet must be published");
    assert_eq!(progress.from_height, from);
    assert_eq!(progress.target_height, Some(HEIGHT));
    assert_eq!(synced_height(&engine, &session, first), from - 1);
    assert_eq!(synced_height(&engine, &session, second), HEIGHT);

    assert!(
        engine.block_on(session.cancel_rescan()).unwrap(),
        "cancel_rescan must cancel the published rewind"
    );
    assert_eq!(session.rescan_progress().unwrap(), None);
    assert_eq!(synced_height(&engine, &session, first), HEIGHT);
}

/// Wallet `id`'s address at `index` of `account`'s chain `pool` (0 receive, 1
/// change), derived on a copy of the pool.
fn chain_address(
    engine: &Engine,
    session: &NetworkSession,
    id: WalletId,
    account: AccountType,
    pool: usize,
    index: u32,
) -> Address {
    engine.block_on(async {
        let manager = session.manager().unwrap();
        let wm = manager.wallet_manager_arc();
        let wm = wm.read().await;
        let wallet = wm.get_wallet(&id.0).unwrap();
        let info = &wm.get_wallet_info(&id.0).unwrap().core_wallet;
        let mut pool = (info.accounts.funds_account(&account).unwrap())
            .managed_account_type()
            .address_pools()[pool]
            .clone();
        let have = pool.highest_generated().unwrap();
        pool.generate_addresses(
            index.saturating_sub(have),
            &wallet.key_source_for_account(account),
        )
        .unwrap();
        pool.address_at_index(index).unwrap()
    })
}

/// BIP32 `m/0'`, where breadwallet and old dashj kept their coins.
fn bip32() -> AccountType {
    AccountType::Standard {
        index: 0,
        standard_account_type: key_wallet::account::StandardAccountType::BIP32Account,
    }
}

/// The four chains the mobile apps put ordinary coins on.
fn standard_chains() -> [(AccountType, usize); 4] {
    [(bip44(), 0), (bip44(), 1), (bip32(), 0), (bip32(), 1)]
}

/// A coin on each of [`standard_chains`] at `index`, whose blocks SPV
/// downloads only when wallet `id` watches that far. `n` keeps coins apart.
fn coins_at(
    engine: &Engine,
    session: &NetworkSession,
    id: WalletId,
    index: u32,
    n: u8,
) -> Vec<(AccountType, Transaction, Address)> {
    (standard_chains().into_iter().zip(n..))
        .map(|((account, pool), n)| {
            let to = chain_address(engine, session, id, account, pool, index);
            (account, pays(n, &to), to)
        })
        .collect()
}

/// Scans the blocks of `coins` as SPV does: matched with the scripts wallet
/// `id` watches, then replayed.
fn scan(
    engine: &Engine,
    session: &NetworkSession,
    id: WalletId,
    coins: &[(AccountType, Transaction, Address)],
) {
    for (n, (account, tx, to)) in coins.iter().enumerate() {
        assert!(
            matches_filter(
                &block_filter(n as u32, tx),
                &scan_scripts(engine, session, id)
            ),
            "{account:?} {to} is watched"
        );
        replay(engine, session, id, std::slice::from_ref(tx));
    }
}

fn assert_found(
    engine: &Engine,
    session: &NetworkSession,
    id: WalletId,
    coins: &[(AccountType, Transaction, Address)],
) {
    let total = coins.len() as u64 * VALUE;
    for (account, tx, to) in coins {
        let coin = [(OutPoint::new(tx.txid(), 0), to.clone())];
        assert_coins(engine, session, id, &coin, *account, total);
    }
}

/// A phrase restore finds coins past runs of 30, 100 and 800 unused
/// addresses on the receive and change chains of BIP44 and of BIP32 `m/0'`,
/// and can spend them; so does the wallet reopened. key-wallet's default gap
/// of 30 leaves the first out of the balance with nothing said.
#[test]
fn a_restored_phrase_finds_and_spends_coins_past_long_runs_of_unused_addresses() {
    let (_dir, engine, session, id) = engine_wallet();
    let mut coins = Vec::new();
    for (index, n) in [(31, 10), (150, 20), (951, 30)] {
        let next = coins_at(&engine, &session, id, index, n);
        scan(&engine, &session, id, &next);
        coins.extend(next);
    }
    assert_found(&engine, &session, id, &coins);
    for (_, tx, to) in &coins {
        assert!(signs(&engine, &session, id, tx).unwrap(), "{to} is signed");
    }

    store_coins(
        &session,
        id,
        (coins.iter())
            .map(|(_, tx, to)| confirmed_coin(tx, to))
            .collect(),
        Vec::new(),
    );
    let session = reopen(&engine, session);

    assert_eq!(replay_record(&engine, &session, id), None);
    assert_found(&engine, &session, id, &coins);
    assert!(signs(&engine, &session, id, &coins[11].1).unwrap());
    let later = coins_at(&engine, &session, id, 1_900, 40);
    scan(&engine, &session, id, &later);
}

/// The app is killed in the middle of a restore's first scan: the next start
/// scans on from the stored checkpoint with the whole window, with no address
/// missing below the ones the first run used (the hole dash-wallet's
/// b8ab079df had after a restart).
#[test]
fn a_restore_killed_mid_scan_goes_on_with_the_whole_window() {
    let dir = dw_testutil::private_tempdir();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = import_from_genesis(&engine, &session);
    let first = coins_at(&engine, &session, id, 151, 10);
    scan(&engine, &session, id, &first);
    store_coins(
        &session,
        id,
        (first.iter())
            .map(|(_, tx, to)| confirmed_coin(tx, to))
            .collect(),
        Vec::new(),
    );
    // What a kill leaves on disk: the store as it is, nothing closed.
    copy_private(&dir.path().join("data"), &dir.path().join("killed"));

    let (next, reopened) = open_engine(dir.path().join("killed"));

    assert_eq!(synced_height(&next, &reopened, id), HEIGHT + 300);
    assert_eq!(replay_record(&next, &reopened, id), None);
    assert_found(&next, &reopened, id, &first);
    let mut coins = first;
    for (index, n) in [(40, 20), (1_151, 30)] {
        let later = coins_at(&next, &reopened, id, index, n);
        scan(&next, &reopened, id, &later);
        coins.extend(later);
    }
    assert_found(&next, &reopened, id, &coins);
}

/// Leaves wallet `id` as builds up to 1.0.0-rc.63 stored a finished restore:
/// marked done, with `lookahead` stored, scanned to [`HEIGHT`] + 300.
fn scanned_by_an_older_build(
    engine: &Engine,
    session: &NetworkSession,
    id: WalletId,
    lookahead: Option<&str>,
) {
    store_checkpoint(engine, session, id, HEIGHT + 300);
    store_marker(engine, session, id, "2:done");
    let row = lookahead.map(str::to_owned);
    engine.block_on(session.set_lookahead_row(id, row)).unwrap();
}

/// A wallet restored by a build that looked 30 addresses ahead is replayed
/// from its birth at the first start, with the whole window, and only once.
/// So is a Dash Core one, whose BIP32 account that build left at 30.
#[test]
fn a_wallet_restored_with_the_short_window_is_replayed_once_with_the_whole_one() {
    for lookahead in [None, Some("1000")] {
        let (_dir, engine, session, id) = engine_wallet();
        scanned_by_an_older_build(&engine, &session, id, lookahead);

        let session = reopen(&engine, session);

        assert_eq!(synced_height(&engine, &session, id), 0);
        assert_eq!(
            replay_record(&engine, &session, id),
            Some((0, HEIGHT + 300))
        );
        let progress = session.rescan_progress().unwrap().unwrap();
        assert_eq!(progress.upgrade_wallets, [id], "Home says why");
        let coins = coins_at(&engine, &session, id, 637, 10);
        scan(&engine, &session, id, &coins);
        assert_found(&engine, &session, id, &coins);
        store_checkpoint(&engine, &session, id, HEIGHT + 301);

        let session = reopen(&engine, session);

        assert_eq!(synced_height(&engine, &session, id), HEIGHT + 301);
        assert_eq!(replay_record(&engine, &session, id), None);
        assert_eq!(gap(&engine, &session, id, bip32()), 1_000);
    }
}

/// The replay of a wallet restored with the short window is quit before it
/// is done: the next start resumes it, still with the whole window.
#[test]
fn a_replay_with_the_whole_window_quit_midway_is_resumed() {
    let (_dir, engine, session, id) = engine_wallet();
    scanned_by_an_older_build(&engine, &session, id, None);
    let session = reopen(&engine, session);
    store_checkpoint(&engine, &session, id, HEIGHT);

    let session = reopen(&engine, session);

    assert_eq!(
        replay_record(&engine, &session, id),
        Some((HEIGHT, HEIGHT + 300)),
        "from what it stored"
    );
    let coins = coins_at(&engine, &session, id, 637, 10);
    scan(&engine, &session, id, &coins);
    assert_found(&engine, &session, id, &coins);
}

/// A start that cannot read or store the lookahead of a wallet restored with
/// the short window opens all the same and leaves its replay owed, also for
/// a wallet 0.3.0 left without a marker: the next start raises the window
/// and replays.
#[test]
fn a_start_that_cannot_raise_the_window_leaves_the_whole_replay_owed() {
    for fault in [
        &crate::keys::FAIL_LOOKAHEAD_WRITE,
        &crate::keys::FAIL_RESTORE_READ,
    ] {
        for marked in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let (engine, session) = open_engine(dir.path().join("data"));
            create_vault(&engine, &session);
            let id = import_from_genesis(&engine, &session);
            scanned_by_an_older_build(&engine, &session, id, None);
            if !marked {
                set_wide_scan(&engine, &session, id, None);
            }
            let data_dir = session.data_dir().to_path_buf();

            let session = failing_in(fault, &data_dir, id, || reopen(&engine, session));

            assert_ne!(
                wide_scan(&engine, &session, id),
                Some(crate::keys::WideScan::Done)
            );

            let session = reopen(&engine, session);

            assert_eq!(gap(&engine, &session, id, bip44()), 1_000);
            assert_eq!(gap(&engine, &session, id, bip32()), 1_000);
            assert_eq!(
                wide_scan(&engine, &session, id),
                Some(crate::keys::WideScan::Done)
            );
            assert_eq!(
                replay_record(&engine, &session, id),
                Some((0, HEIGHT + 300))
            );
        }
    }
}

/// Keys attached in a session that could not raise the window do not mark
/// the wallet scanned with it: the next start raises it and replays.
#[test]
fn keys_attached_while_the_window_cannot_be_raised_leave_the_replay_owed() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = import_from_genesis(&engine, &session);
    assert!(session.vault().delete_wallet_secret(&id.0).unwrap());
    scanned_by_an_older_build(&engine, &session, id, None);
    let data_dir = session.data_dir().to_path_buf();
    let session = failing_in(&crate::keys::FAIL_LOOKAHEAD_WRITE, &data_dir, id, || {
        reopen(&engine, session)
    });

    assert_eq!(import_from_genesis(&engine, &session), id);

    assert_ne!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::Done)
    );
    let session = reopen(&engine, session);
    assert_eq!(gap(&engine, &session, id, bip32()), 1_000);
    assert_eq!(
        replay_record(&engine, &session, id),
        Some((0, HEIGHT + 300))
    );
}

/// As above, for a wallet an older build scanned with a lookahead of its own
/// (dwcli's) below the whole window.
#[test]
fn keys_attached_over_a_smaller_stored_lookahead_leave_the_replay_owed() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = import_from_genesis(&engine, &session);
    assert!(session.vault().delete_wallet_secret(&id.0).unwrap());
    scanned_by_an_older_build(&engine, &session, id, Some("100"));
    let data_dir = session.data_dir().to_path_buf();
    let session = failing_in(&crate::keys::FAIL_LOOKAHEAD_WRITE, &data_dir, id, || {
        reopen(&engine, session)
    });

    assert_eq!(import_from_genesis(&engine, &session), id);

    assert_ne!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::Done)
    );
    let session = reopen(&engine, session);
    assert_eq!(gap(&engine, &session, id, bip32()), 1_000);
    assert_eq!(
        replay_record(&engine, &session, id),
        Some((0, HEIGHT + 300))
    );
}

/// An app that ends during an attach with less than the whole window, once
/// that window is stored, still owes the full scan, whatever the wallet's
/// marker said before: the next open raises the window and replays.
#[test]
fn an_attach_cut_off_with_a_smaller_window_stored_leaves_the_full_scan_owed() {
    use crate::keys::WideScan;
    for before in [WideScan::Done, WideScan::From(HEIGHT - 1), WideScan::Birth] {
        let dir = tempfile::tempdir().unwrap();
        let (engine, session) = open_engine(dir.path().join("data"));
        create_vault(&engine, &session);
        let import = |lookahead| {
            engine.block_on(session.import_wallet(
                zeroize::Zeroizing::new(PHRASE.to_vec()),
                zeroize::Zeroizing::new(Vec::new()),
                crate::ImportOptions {
                    birth_height: Some(HEIGHT),
                    lookahead,
                    ..Default::default()
                },
            ))
        };
        let id = import(Some(30)).unwrap();
        assert!(session.vault().delete_wallet_secret(&id.0).unwrap());
        commit_batch(&engine, &session, id, HEIGHT + 100);
        set_wide_scan(&engine, &session, id, Some(before));
        let appdb = session.data_dir().join(dw_appdb::APP_DB_FILE);
        // Fails where the app would end, and puts nothing back.
        dw_appdb::fault::arm(
            &appdb,
            crate::keys::IMPORT_ROWS,
            dw_appdb::fault::Stage::After,
        );

        assert!(import(Some(200)).is_err(), "{before:?}");

        dw_appdb::fault::disarm(&appdb);
        assert_eq!(
            engine.block_on(session.stored_lookahead(id)).unwrap(),
            Some(200),
            "{before:?}"
        );
        let session = reopen(&engine, session);
        assert_eq!(gap(&engine, &session, id, bip44()), 1_000, "{before:?}");
        assert_eq!(
            replay_record(&engine, &session, id),
            Some((HEIGHT - 1, HEIGHT + 100)),
            "{before:?}"
        );
        assert_eq!(
            wide_scan(&engine, &session, id),
            Some(WideScan::Done),
            "{before:?}"
        );
    }
}

/// The same for an attach with the whole window that ends before it stores
/// it, over the marker of a wallet an older build scanned.
#[test]
fn an_attach_cut_off_before_its_window_is_stored_leaves_the_full_scan_owed() {
    use crate::keys::WideScan;
    for before in [None, Some(WideScan::Legacy(HEIGHT - 1))] {
        let dir = tempfile::tempdir().unwrap();
        let (engine, session) = open_engine(dir.path().join("data"));
        create_vault(&engine, &session);
        let import = |birth, lookahead| {
            engine.block_on(session.import_wallet(
                zeroize::Zeroizing::new(CUT_OFF_PHRASE.to_vec()),
                zeroize::Zeroizing::new(Vec::new()),
                crate::ImportOptions {
                    birth_height: Some(birth),
                    lookahead: Some(lookahead),
                    ..Default::default()
                },
            ))
        };
        let id = import(HEIGHT, 30).unwrap();
        assert!(session.vault().delete_wallet_secret(&id.0).unwrap());
        store_checkpoint(&engine, &session, id, HEIGHT + 100);
        set_wide_scan(&engine, &session, id, before);

        // Fails where the app would end; the second fault leaves the marker.
        let cut_off = failing_in(
            &crate::keys::FAIL_BIRTH_PUT_BACK,
            session.data_dir(),
            id,
            || {
                failing_in(
                    &crate::keys::FAIL_LOOKAHEAD_WRITE,
                    session.data_dir(),
                    id,
                    || import(HEIGHT - 500, 1_000),
                )
            },
        );

        assert!(cut_off.is_err(), "{before:?}");
        assert_eq!(
            engine.block_on(session.stored_lookahead(id)).unwrap(),
            Some(30),
            "{before:?}"
        );
        let session = reopen(&engine, session);
        assert_eq!(gap(&engine, &session, id, bip44()), 1_000, "{before:?}");
        assert_eq!(
            replay_record(&engine, &session, id),
            Some((HEIGHT - 501, HEIGHT + 100)),
            "{before:?}"
        );
        assert_eq!(
            wide_scan(&engine, &session, id),
            Some(WideScan::Done),
            "{before:?}"
        );
    }
}

/// Keys attached with the whole window, when one account's pools could not
/// be raised to it, still owe the replay: the next open runs it.
#[test]
fn keys_attached_whose_window_is_only_stored_leave_the_replay_owed() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, session) = open_engine(dir.path().join("data"));
    create_vault(&engine, &session);
    let id = import_narrow(&engine, &session, PHRASE, HEIGHT);
    assert!(session.vault().delete_wallet_secret(&id.0).unwrap());
    store_checkpoint(&engine, &session, id, HEIGHT + 300);
    insert_unraisable_account(&engine, &session, id);

    let attached = engine.block_on(session.import_wallet(
        zeroize::Zeroizing::new(PHRASE.to_vec()),
        zeroize::Zeroizing::new(Vec::new()),
        crate::ImportOptions {
            birth_height: Some(HEIGHT),
            lookahead: Some(1_000),
            ..Default::default()
        },
    ));

    assert_eq!(attached.unwrap(), id);
    assert_ne!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::Done)
    );
    let session = reopen(&engine, session);
    assert_eq!(gap(&engine, &session, id, bip32()), 1_000);
    assert_eq!(
        replay_record(&engine, &session, id),
        Some((HEIGHT - 1, HEIGHT + 300))
    );
    assert_eq!(
        wide_scan(&engine, &session, id),
        Some(crate::keys::WideScan::Done)
    );
}

/// The power goes out in the middle of a rescan. app.sqlite is on disk as it
/// stood; of wallet.sqlite only what was last synced is. The replay goes on
/// from a height whose spends that store holds, so a coin the rescan had
/// credited again is not left unspent.
#[test]
fn a_power_loss_in_a_replay_keeps_the_start_below_the_spends_the_store_lost() {
    use platform_wallet::changeset::{
        CoreChangeSet, PlatformWalletChangeSet, PlatformWalletPersistence,
    };
    let (dir, engine, session, id) = engine_wallet();
    let to = bip44_address(&engine, &session, id, 0);
    let tx = pays(9, &to);
    let coin = Utxo {
        height: 150,
        ..confirmed_coin(&tx, &to)
    };
    let store = |core: CoreChangeSet| {
        let live = session.live().unwrap();
        let changeset = PlatformWalletChangeSet {
            core: Some(core),
            ..Default::default()
        };
        live.store.store(id.0, changeset).unwrap();
        live.store.flush(id.0).unwrap();
    };
    let credited = || CoreChangeSet {
        new_utxos: vec![coin.clone()],
        ..Default::default()
    };
    let spent = || CoreChangeSet {
        spent_utxos: vec![coin.clone()],
        ..Default::default()
    };
    store(credited());
    store(spent());
    {
        let live = session.live().unwrap();
        engine.block_on(live.replay.scan_starts(&live.manager));
    }
    store_checkpoint(&engine, &session, id, HEIGHT);
    let network_dir = session.data_dir().to_path_buf();
    let disk = dir.path().join("disk");
    let files = |from: &std::path::Path, to: &std::path::Path| {
        std::fs::create_dir_all(to)?;
        for suffix in ["", "-wal"] {
            let name = format!("{}{suffix}", crate::session::WALLET_DB_FILE);
            std::fs::copy(from.join(&name), to.join(&name))?;
        }
        std::io::Result::Ok(())
    };
    let live = session.live().unwrap();
    *live.replay.on_sync.lock().unwrap() = Some(Box::new({
        let (network_dir, disk) = (network_dir.clone(), disk.clone());
        move || files(&network_dir, &disk)
    }));
    let s = Arc::clone(&session);
    engine
        .block_on(session.on_runtime(async move { s.start_rescan(vec![id], 100, |_| 100).await }))
        .unwrap();
    let reached = |height: u32| {
        commit_batch(&engine, &session, id, height);
        let limit = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while replay_record(&engine, &session, id).is_none_or(|(reached, _)| reached != height) {
            assert!(
                std::time::Instant::now() < limit,
                "the start follows to {height}"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    store(credited());
    reached(160);
    store(spent());
    reached(700);

    copy_private(&dir.path().join("data"), &dir.path().join("after"));
    let after = dir.path().join("after");
    let left = after.join(network_dir.strip_prefix(dir.path().join("data")).unwrap());
    let _ = std::fs::remove_file(left.join(format!("{}-shm", crate::session::WALLET_DB_FILE)));
    files(&disk, &left).unwrap();
    let (next, reopened) = open_engine(after);

    assert_eq!(synced_height(&next, &reopened, id), 700);
    let held = next.block_on(async {
        let wm = reopened.manager().unwrap().wallet_manager_arc();
        let wm = wm.read().await;
        holders(
            &wm.get_wallet_info(&id.0).unwrap().core_wallet,
            &coin.outpoint,
        )
    });
    assert_eq!(held, [], "the spent coin");
}

/// While the wallet store cannot be synced, a replay's start stays and its
/// record does not go.
#[test]
fn a_store_that_cannot_be_synced_keeps_the_replays_start() {
    let (_dir, engine, session, id) = engine_wallet();
    store_checkpoint(&engine, &session, id, HEIGHT);
    let s = Arc::clone(&session);
    engine
        .block_on(session.on_runtime(async move { s.start_rescan(vec![id], 100, |_| 100).await }))
        .unwrap();
    let live = session.live().unwrap();
    let fail = || Err(std::io::Error::other("no sync"));
    *live.replay.on_sync.lock().unwrap() = Some(Box::new(fail));
    store_checkpoint(&engine, &session, id, 700);
    store_checkpoint(&engine, &session, id, HEIGHT + 1);
    assert_eq!(replay_record(&engine, &session, id), Some((99, HEIGHT)));
    *live.replay.on_sync.lock().unwrap() = None;
    store_checkpoint(&engine, &session, id, HEIGHT + 2);
    assert_eq!(replay_record(&engine, &session, id), None);
}
