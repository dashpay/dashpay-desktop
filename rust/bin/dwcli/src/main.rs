//! `dwcli` — headless driver over dw-engine. Grows into the regtest test driver
//! and console host (DESIGN-opus §1.4).

mod coinjoin;
mod compat;
mod dashpay;
mod gov;
mod governance;
mod log;
mod masternodes;
mod pay;
mod teardown;
#[cfg(test)]
mod test_stub;
mod tools;

// DP5-02 D18: the test-only invitation maker never reaches a release build.
#[cfg(all(feature = "invitation-create-test", not(debug_assertions)))]
compile_error!("the invitation-create-test feature is for debug builds only");
#[cfg(all(feature = "platform-addr-fund", not(debug_assertions)))]
compile_error!("the platform-addr-fund feature is for debug builds only");
#[cfg(all(feature = "mix-shield-test", not(debug_assertions)))]
compile_error!("the mix-shield-test feature is for debug builds only");

use std::io::Read;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

use clap::{Parser, Subcommand};
use dw_engine::{
    DashNetwork, Engine, EngineConfig, EngineError, EngineEvent, EventSink, HistoryFilter,
    HistoryQuery, HistorySort, ImportOptions, NetworkSession, SessionOptions, WalletId,
};
use dw_vault::{LockState, UnlockScope, VaultConfig};
use zeroize::{Zeroize, Zeroizing};

#[derive(Parser)]
#[command(name = "dwcli", about = "DashPay Desktop engine CLI")]
struct Cli {
    /// Data root (each network gets a sub-directory).
    #[arg(long)]
    datadir: PathBuf,
    /// mainnet | testnet | regtest | devnet:<name>
    #[arg(long, default_value = "regtest", value_parser = parse_network)]
    network: DashNetwork,
    /// DAPI endpoint; repeatable. Required for regtest/devnet.
    #[arg(long = "dapi")]
    dapi: Vec<String>,
    /// Trusted quorum service URL override.
    #[arg(long)]
    quorum_url: Option<String>,
    /// SPV peer ip:port; repeatable.
    #[arg(long = "peer")]
    peers: Vec<String>,
    /// PEM CA certificate DAPI TLS is checked against (a dashmate devnet's
    /// self-signed gateway) in addition to the system roots.
    #[arg(long)]
    ca_cert: Option<PathBuf>,
    /// Protocol version the Platform SDK starts at, used as given (even below
    /// the network's floor); it still ratchets up from what the network
    /// reports.
    #[arg(long)]
    initial_protocol_version: Option<u32>,
    /// The chain has no Platform (a plain dashd regtest): no DashPay
    /// bring-up before SPV, no Platform sync loops, and every DashPay
    /// command refuses up front with `platform.feature_off`.
    #[arg(long)]
    no_platform: bool,
    /// Regtest only: dashd's JSON-RPC URL (`http://user:password@host:port`,
    /// txindex on) governance fetches ProRegTxs from to resolve vote
    /// outpoints, as DAPI does on other networks (MG-02 D80).
    #[arg(long)]
    collateral_rpc: Option<String>,
    /// Print engine events to stderr.
    #[arg(long)]
    verbose_events: bool,
    /// File holding the vault passphrase (first line). `init-vault` encrypts
    /// the new vault with it; other commands unlock an encrypted vault with it.
    #[arg(long)]
    passphrase_file: Option<PathBuf>,
    /// Seconds stopping SPV and shutting the engine down may each take;
    /// past it dwcli exits with status 1 without them (DEC-110), or with 0 once
    /// it has answered that a withdrawal went through.
    #[arg(
        long,
        env = "DWCLI_SHUTDOWN_TIMEOUT",
        value_name = "SECS",
        default_value_t = 10,
        value_parser = clap::value_parser!(u64).range(1..)
    )]
    shutdown_timeout: u64,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum NetworkCmd {
    /// The saved choice (`null` when none; the app then opens mainnet).
    Get,
    /// Save `mainnet` or `testnet`.
    Set {
        #[arg(value_parser = ["mainnet", "testnet"])]
        network: String,
    },
}

/// `dwcli network get|set`: one JSON line, no engine.
fn network_cmd(root: &std::path::Path, cmd: &NetworkCmd) -> ExitCode {
    use dw_engine::network_choice::{NetworkChoice, read_network_choice, write_network_choice};
    let name = |c: NetworkChoice| match c {
        NetworkChoice::Mainnet => "mainnet",
        NetworkChoice::Testnet => "testnet",
    };
    let result = match cmd {
        NetworkCmd::Get => Ok(read_network_choice(root).map(name)),
        NetworkCmd::Set { network } => {
            let choice = if network == "testnet" {
                NetworkChoice::Testnet
            } else {
                NetworkChoice::Mainnet
            };
            std::fs::create_dir_all(root)
                .map_err(EngineError::from)
                .and_then(|()| write_network_choice(root, choice))
                .map(|()| Some(name(choice)))
        }
    };
    match result {
        Ok(network) => {
            println!(
                "{}",
                serde_json::json!({"ok": true, "result": {"network": network}})
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            println!(
                "{}",
                serde_json::json!({"ok": false, "error": {"code": e.code(), "message": e.to_string()}})
            );
            ExitCode::FAILURE
        }
    }
}

#[derive(Subcommand)]
enum Command {
    /// Create the network's vault: encrypted with --passphrase-file, or
    /// unencrypted (data key in the OS keyring) with --unencrypted.
    InitVault {
        #[arg(long)]
        unencrypted: bool,
    },
    /// Create a wallet from a fresh mnemonic, stored in the vault; prints id
    /// and phrase.
    Create {
        #[arg(long, default_value_t = 12)]
        words: u8,
    },
    /// Restore a wallet into the vault; reads the mnemonic from stdin (never
    /// argv).
    Import {
        /// First block to scan; omit for the SPV tip (new wallets only).
        #[arg(long)]
        birth_height: Option<u32>,
        /// Derive the seed with Dash Core's BIP39 quirks (QT-104).
        #[arg(long)]
        core_compat: bool,
        /// Display name.
        #[arg(long)]
        name: Option<String>,
        /// Address lookahead of the restore scan (1..=1000, default 1000).
        #[arg(long)]
        lookahead: Option<u32>,
        /// File holding the BIP39 passphrase ("25th word"), first line, as
        /// bytes.
        #[arg(long)]
        bip39_passphrase_file: Option<PathBuf>,
    },
    /// Add the next account of a wallet: a wallet of its own whose keys
    /// derive from that wallet's recovery phrase (docs/design/ACCOUNTS.md).
    AddAccount {
        /// The wallet, not one of its accounts.
        #[arg(long)]
        wallet: String,
        /// Display name.
        #[arg(long)]
        name: Option<String>,
    },
    /// List wallets with names and balances (duffs; `catching_up=true` until
    /// the scan reaches the birth block, `unknown` before the wallet is read).
    List,
    /// The network the desktop app opens (release 0.1), kept in the data
    /// root's `network.json`; `set` takes effect at the app's next start.
    /// Opens no network.
    Network {
        #[command(subcommand)]
        cmd: NetworkCmd,
    },
    /// Start SPV, fetch and verify the DPNS contract from DAPI once SPV's
    /// masternode list has synced (proofs verify only with quorum keys SPV
    /// verified), stop SPV: checks the endpoints, TLS (`--ca-cert`), the
    /// quorum keys and proofs. Needs no wallet.
    PlatformStatus,
    /// Start SPV, wait until the condition holds, print the sync state and
    /// the wallets, stop SPV. Without `--txid` / `--min-height` it waits
    /// until dash-spv is caught up.
    Sync {
        /// Give up after this many seconds (exit status 1).
        #[arg(long, default_value_t = 120)]
        timeout_secs: u64,
        /// Wait until every wallet has scanned this height.
        #[arg(long)]
        min_height: Option<u32>,
        /// Wait until this txid is in the first wallet's history; repeatable.
        #[arg(long = "txid")]
        txids: Vec<String>,
        /// Confirmations the `--txid` transactions need.
        #[arg(long, default_value_t = 0)]
        confirmations: u32,
    },
    /// Print the first wallet's history, newest first, one record per line:
    /// txid, record index, type, amount, status, confirmations, address.
    History {
        #[arg(long, default_value_t = 100)]
        limit: u32,
    },
    /// Print the first wallet's current receive address, or issue a fresh
    /// one with `--next`.
    Receive {
        #[arg(long)]
        next: bool,
        #[arg(long)]
        label: Option<String>,
    },
    #[command(flatten)]
    Pay(pay::PayCommand),
    #[command(flatten)]
    Tools(tools::ToolsCommand),
    #[command(flatten)]
    Compat(compat::CompatCommand),
    #[command(flatten)]
    CoinJoin(coinjoin::CoinJoinCommand),
    #[command(flatten)]
    DashPay(dashpay::DashPayCommand),
    /// Masternodes (MG-03): one JSON line per command.
    Mn(masternodes::MnArgs),
    /// Governance (MG-08): one JSON line per command.
    Gov(gov::GovArgs),
    /// MG-02: turn governance sync on, wait until it is synced, print the
    /// state, info, proposals and votes as JSON lines; optionally relay a
    /// vote and run console lines.
    Governance(governance::GovernanceArgs),
}

fn parse_network(s: &str) -> Result<DashNetwork, String> {
    let network = match s {
        "mainnet" => DashNetwork::Mainnet,
        "testnet" => DashNetwork::Testnet,
        "regtest" => DashNetwork::Regtest,
        other => match other.strip_prefix("devnet:") {
            Some(name) => DashNetwork::Devnet {
                name: name.to_string(),
            },
            None => return Err(format!("unknown network {other:?}")),
        },
    };
    network.validate().map_err(|e| e.to_string())?;
    Ok(network)
}

struct StderrSink {
    verbose: bool,
    /// Print `NewTransactions` events to stdout (`watch-events`).
    new_tx: bool,
    /// An `mn` command: `--verbose-events` prints each event's kind only,
    /// since its fields may carry an option's value (a devnet name, a
    /// notice quoting `--quorum-url`; MG-03 D33).
    kind_only: bool,
}

impl EventSink for StderrSink {
    fn emit(&self, event: EngineEvent) {
        if self.new_tx
            && let EngineEvent::NewTransactions {
                wallet_id,
                txids,
                catch_up,
                ..
            } = &event
        {
            let list: Vec<String> = txids.iter().map(ToString::to_string).collect();
            println!(
                "newtx wallet={wallet_id} count={} catch_up={} txids={}",
                txids.len(),
                u8::from(*catch_up),
                list.join(",")
            );
        }
        if self.verbose {
            if self.kind_only {
                eprintln!("event: {}", event_kind(&event));
            } else {
                eprintln!("event: {event:?}");
            }
        }
    }
}

/// The event's variant name, a fixed identifier.
fn event_kind(event: &EngineEvent) -> String {
    let text = format!("{event:?}");
    let end = text
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(text.len());
    text[..end].to_string()
}

/// The first line of `path`, as bytes.
fn read_passphrase(path: &std::path::Path) -> Result<Zeroizing<Vec<u8>>, String> {
    let raw = Zeroizing::new(std::fs::read(path).map_err(|e| format!("passphrase file: {e}"))?);
    let line = raw.split(|b| *b == b'\n').next().unwrap_or_default();
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    Ok(Zeroizing::new(line.to_vec()))
}

/// Unlocks an encrypted, locked vault with the passphrase file, if one was
/// given. Other states are left as they are.
fn unlock_if_needed(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    passphrase: Option<&Zeroizing<Vec<u8>>>,
) -> Result<(), String> {
    unlock(engine, session, passphrase).map_err(|e| e.to_string())
}

/// [`unlock_if_needed`] with the engine's error, for callers that report
/// its code.
fn unlock(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    passphrase: Option<&Zeroizing<Vec<u8>>>,
) -> Result<(), EngineError> {
    let Some(passphrase) = passphrase else {
        return Ok(());
    };
    if session.vault().lock_state() != LockState::Locked {
        return Ok(());
    }
    let passphrase = passphrase.clone();
    engine
        .block_on(session.vault_op(move |v| v.unlock(&passphrase, UnlockScope::Full)))
        .map(drop)
}

fn print_wallets(session: &Arc<NetworkSession>) -> Result<(), EngineError> {
    for w in session.wallet_infos()? {
        let balances = match w.balances {
            Some(b) => format!(
                "confirmed={} unconfirmed={} immature={} locked={} total={} coinjoin={} catching_up={}",
                b.confirmed,
                b.unconfirmed,
                b.immature,
                b.locked,
                b.total,
                b.coinjoin,
                b.catching_up
            ),
            None => "balance=unknown".to_string(),
        };
        println!("{} name={:?} {balances}", w.wallet_id, w.name);
    }
    Ok(())
}

/// The oldest wallet; the headless commands act on it.
fn first_wallet(session: &Arc<NetworkSession>) -> Result<WalletId, EngineError> {
    session
        .wallet_infos()?
        .first()
        .map(|w| w.wallet_id)
        .ok_or_else(|| EngineError::WalletNotFound("no wallet on this network".into()))
}

/// Whether every `txids` entry is in `wallet`'s history with
/// `confirmations` or more.
fn txids_seen(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    txids: &[String],
    confirmations: u32,
) -> Result<bool, EngineError> {
    for txid in txids {
        match engine.block_on(session.tx_detail(wallet, txid.clone())) {
            Ok(d) if d.status.confirmations >= confirmations => {}
            Ok(_) | Err(EngineError::TxNotFound(_)) => return Ok(false),
            Err(e) => return Err(e),
        }
    }
    Ok(true)
}

/// How long `platform-status` waits for SPV to run.
const PLATFORM_STATUS_SPV_START: Duration = Duration::from_secs(60);

/// `platform-status`: SPV runs for the check (the engine waits for its
/// masternode sync) and is stopped after it, whatever the check's outcome.
fn platform_status(engine: &Engine, session: &Arc<NetworkSession>) -> Result<(), EngineError> {
    // The developer toggle (debug builds) takes keys from the trusted service.
    let spv = !session.trusted_quorums_only()?;
    let fetched = if spv {
        pay::ensure_spv_running(engine, session, PLATFORM_STATUS_SPV_START)
            .map_err(EngineError::Spv)
    } else {
        Ok(())
    }
    .and_then(|()| engine.block_on(session.platform_status()));
    let stopped = if spv {
        teardown::stop_spv(session, false)
    } else {
        Ok(())
    };
    let s = fetched?;
    stopped?;
    println!(
        "dpns_contract id={} version={} owner={}",
        s.dpns_contract_id, s.dpns_contract_version, s.dpns_contract_owner
    );
    println!("protocol_version {}", s.protocol_version);
    Ok(())
}

fn sync(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    timeout: Duration,
    min_height: Option<u32>,
    txids: &[String],
    confirmations: u32,
) -> Result<(), EngineError> {
    let deadline = Instant::now() + timeout;
    pay::ensure_spv_running(engine, session, timeout).map_err(EngineError::Spv)?;
    let mut last_line = String::new();
    let outcome = loop {
        let snap = session.sync_snapshot()?;
        let mut line = format!(
            "sync running={} caught_up={} tip={:?} peers={} active={:?}",
            snap.running, snap.caught_up, snap.tip_height, snap.connected_peers, snap.active_phase
        );
        if let Some(scan) = snap.scan {
            line += &format!(
                " scan={}/{} from={} blocks_read={} went_back={}",
                scan.height, scan.target_height, scan.from_height, scan.blocks_read, scan.went_back
            );
        }
        if line != last_line {
            eprintln!("{line}");
            last_line = line;
        }
        let wallets = session.wallet_infos()?;
        let heights_ok = min_height.is_none_or(|h| {
            !wallets.is_empty()
                && wallets.iter().all(|w| {
                    session
                        .wallet_scan_height(&w.wallet_id)
                        .is_some_and(|scanned| scanned >= h)
                })
        });
        let txids_ok = match wallets.first() {
            Some(w) if !txids.is_empty() => {
                txids_seen(engine, session, w.wallet_id, txids, confirmations)?
            }
            _ => txids.is_empty(),
        };
        let done = if min_height.is_none() && txids.is_empty() {
            snap.caught_up
        } else {
            heights_ok && txids_ok
        };
        if done {
            println!(
                "synced tip={} peers={} caught_up={}",
                snap.tip_height.map_or("-".into(), |h| h.to_string()),
                snap.connected_peers,
                snap.caught_up
            );
            break Ok(());
        }
        if Instant::now() >= deadline {
            break Err(EngineError::Spv(format!(
                "sync condition not reached within {timeout:?}: {last_line}"
            )));
        }
        std::thread::sleep(Duration::from_millis(250));
    };
    let printed = outcome.and_then(|()| print_wallets(session));
    teardown::stop_spv(session, false)?;
    printed
}

/// A setup step before the command that failed. Other commands print its
/// `detail`; `mn` prints only `fixed`, which names the option at fault and
/// never its value. Only the engine error's code is logged (MG-03 D32).
#[derive(Debug)]
struct SetupError {
    fixed: &'static str,
    detail: String,
}

/// Why [`run`] failed: a setup step, or the command (its message).
#[derive(Debug)]
enum RunError {
    Setup(SetupError),
    Command(String),
}

impl std::fmt::Display for RunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RunError::Setup(s) => f.write_str(&s.detail),
            RunError::Command(m) => f.write_str(m),
        }
    }
}

fn setup_error(fixed: &'static str) -> impl FnOnce(String) -> RunError {
    move |detail| RunError::Setup(SetupError { fixed, detail })
}

/// The option at fault when the network didn't open, for `mn`'s fixed text
/// (MG-03 D32). The engine's message may quote the value, so it is only
/// classified.
fn open_failure(e: &EngineError, opts: &SessionOptions) -> &'static str {
    if opts
        .spv_peers
        .iter()
        .any(|p| p.parse::<std::net::SocketAddr>().is_err())
    {
        return "invalid --peer value";
    }
    match e {
        EngineError::InvalidConfig(m) if m.starts_with("CA certificate") => {
            "--ca-cert file not readable or not a PEM certificate"
        }
        EngineError::InvalidConfig(m) if m.starts_with("initial protocol version") => {
            "unknown --initial-protocol-version"
        }
        EngineError::InvalidArgument(m) if m.contains("collateral RPC") => {
            "invalid --collateral-rpc value"
        }
        EngineError::InvalidArgument(m) | EngineError::InvalidConfig(m) if m.contains("DAPI") => {
            "invalid or missing --dapi value"
        }
        EngineError::StorageInUse { .. } => "--datadir is in use by another process",
        EngineError::StorageTooNew(_) => "--datadir was written by a newer version",
        EngineError::Storage(_)
        | EngineError::DataFolderNotPrivate { .. }
        | EngineError::Io(_)
        | EngineError::Vault(_) => "--datadir could not be opened",
        _ => "the network could not be opened (check --dapi, --quorum-url and --peer)",
    }
}

/// The session the global options ask for (also the log test's, D37).
fn session_options(cli: &Cli) -> SessionOptions {
    SessionOptions {
        dapi_addresses: cli.dapi.clone(),
        quorum_url: cli.quorum_url.clone(),
        spv_peers: cli.peers.clone(),
        ca_cert_path: cli.ca_cert.clone(),
        initial_protocol_version: cli.initial_protocol_version,
        no_platform: cli.no_platform,
        collateral_rpc: cli.collateral_rpc.clone(),
    }
}

fn run(cli: Cli) -> Result<(), RunError> {
    teardown::set_deadline(Duration::from_secs(cli.shutdown_timeout));
    let passphrase = cli
        .passphrase_file
        .as_deref()
        .map(read_passphrase)
        .transpose()
        .map_err(setup_error("--passphrase-file not readable"))?;
    let opts = session_options(&cli);
    let engine = Engine::new(
        EngineConfig {
            data_root: cli.datadir,
            worker_threads: None,
            vault: VaultConfig::default(),
        },
        Arc::new(StderrSink {
            verbose: cli.verbose_events,
            kind_only: matches!(cli.command, Command::Mn(_) | Command::Gov(_)),
            new_tx: matches!(
                cli.command,
                Command::Tools(tools::ToolsCommand::WatchEvents { .. })
            ),
        }),
    )
    .map_err(|e| {
        let fixed = match e {
            EngineError::StorageInUse { .. } => "--datadir is in use by another process",
            _ => "--datadir could not be opened",
        };
        setup_error(fixed)(e.to_string())
    })?;
    let session = match engine.block_on(engine.open_network(cli.network, opts.clone())) {
        Ok(session) => session,
        Err(e) => {
            // The message may quote an option's value; the code doesn't.
            tracing::warn!(code = e.code(), "the network could not be opened");
            return Err(setup_error(open_failure(&e, &opts))(e.to_string()));
        }
    };
    run_command(engine, session, passphrase, cli.command).map_err(RunError::Command)
}

/// Runs the command on the opened session and ends the engine.
fn run_command(
    engine: Engine,
    session: Arc<NetworkSession>,
    mut passphrase: Option<Zeroizing<Vec<u8>>>,
    command: Command,
) -> Result<(), String> {
    let result = match command {
        Command::InitVault { unencrypted } => {
            let error = match (unencrypted, passphrase.is_some()) {
                (true, true) => Some("--unencrypted and --passphrase-file are exclusive"),
                (false, false) => Some("init-vault needs --passphrase-file or --unencrypted"),
                _ => None,
            };
            if let Some(message) = error {
                return finish(engine, &session, passphrase, Err(message.into()));
            }
            let secret = passphrase.take();
            engine
                .block_on(session.vault_op(move |v| v.create(secret.as_ref().map(|p| &p[..]))))
                .map(|status| println!("vault {:?}", status.state))
        }
        Command::Create { words } => {
            unlock_if_needed(&engine, &session, passphrase.as_ref())?;
            engine.block_on(session.create_wallet(words)).map(|w| {
                println!("wallet_id {}", w.wallet_id);
                // The seed is in the vault; the phrase is printed so the
                // operator can record it.
                println!("mnemonic {}", w.mnemonic.as_str());
            })
        }
        Command::Import {
            birth_height,
            core_compat,
            name,
            lookahead,
            bip39_passphrase_file,
        } => {
            let bip39_passphrase = bip39_passphrase_file
                .as_deref()
                .map(read_passphrase)
                .transpose()?
                .unwrap_or_default();
            unlock_if_needed(&engine, &session, passphrase.as_ref())?;
            let mut phrase = Zeroizing::new(String::new());
            std::io::stdin()
                .read_to_string(&mut phrase)
                .map_err(|e| e.to_string())?;
            let phrase = Zeroizing::new(phrase.trim().as_bytes().to_vec());
            engine
                .block_on(session.import_wallet(
                    phrase,
                    bip39_passphrase,
                    ImportOptions {
                        birth_height,
                        core_compat,
                        name,
                        lookahead,
                    },
                ))
                .map(|id| println!("wallet_id {id}"))
        }
        Command::AddAccount { wallet, name } => {
            unlock_if_needed(&engine, &session, passphrase.as_ref())?;
            wallet
                .parse()
                .and_then(|id| engine.block_on(session.add_account(id, name)))
                .map(|id| println!("wallet_id {id}"))
        }
        Command::List => print_wallets(&session),
        // `cli_main` answers it before any engine opens.
        Command::Network { .. } => Err(EngineError::InvalidArgument(
            "`network` opens no session".into(),
        )),
        Command::PlatformStatus => platform_status(&engine, &session),
        Command::Sync {
            timeout_secs,
            min_height,
            txids,
            confirmations,
        } => sync(
            &engine,
            &session,
            Duration::from_secs(timeout_secs),
            min_height,
            &txids,
            confirmations,
        ),
        Command::History { limit } => first_wallet(&session).and_then(|id| {
            let page = engine.block_on(session.history_page(
                id,
                HistoryQuery {
                    filter: HistoryFilter::default(),
                    sort: HistorySort::NewestFirst,
                    cursor: None,
                    limit,
                },
            ))?;
            for r in page.records {
                println!(
                    "{} {} {:?} {} {:?} {} {}",
                    r.txid,
                    r.record_index,
                    r.tx_type,
                    r.amount,
                    r.status.kind,
                    r.status.confirmations,
                    r.address.as_deref().unwrap_or("-")
                );
            }
            Ok(())
        }),
        Command::Receive { next, label } => first_wallet(&session).and_then(|id| {
            let a = if next {
                engine.block_on(session.next_receive_address(id, label))?
            } else {
                engine.block_on(session.current_receive_address(id))?
            };
            println!(
                "address {} index {} path {}",
                a.address, a.index, a.derivation_path
            );
            Ok(())
        }),
        Command::Tools(cmd) => {
            unlock_if_needed(&engine, &session, passphrase.as_ref())?;
            let result = tools::run(&engine, &session, passphrase.as_ref(), cmd);
            return finish(engine, &session, passphrase, result);
        }
        Command::Pay(cmd) => {
            unlock_if_needed(&engine, &session, passphrase.as_ref())?;
            let result = pay::run(&engine, &session, passphrase.as_ref(), cmd);
            return finish(engine, &session, passphrase, result);
        }
        Command::Compat(cmd) => {
            unlock_if_needed(&engine, &session, passphrase.as_ref())?;
            let result = compat::run(&engine, &session, passphrase.as_ref(), cmd);
            return finish(engine, &session, passphrase, result);
        }
        Command::Governance(args) => {
            // Only a proposal needs the vault; the sync checks run with none.
            if args.proposes() {
                unlock_if_needed(&engine, &session, passphrase.as_ref())?;
            }
            let result = governance::run(&engine, &session, passphrase.as_ref(), args);
            return finish(engine, &session, passphrase, result);
        }
        Command::CoinJoin(cmd) => {
            // `coinjoin-mix --mixing-only` unlocks for mixing only itself.
            if !cmd.mixing_only() {
                unlock_if_needed(&engine, &session, passphrase.as_ref())?;
            }
            let result = coinjoin::run(&engine, &session, passphrase.as_ref(), cmd);
            return finish(engine, &session, passphrase, result);
        }
        Command::Mn(args) => {
            let started_spv = args.starts_spv();
            return finish_json(engine, &session, passphrase, started_spv, |e, p| {
                masternodes::run(e, &session, p, args)
            });
        }
        Command::Gov(args) => {
            let started_spv = args.starts_spv();
            return finish_json(engine, &session, passphrase, started_spv, |e, p| {
                gov::run(e, &session, p, args)
            });
        }
        Command::DashPay(cmd) => {
            // Unlocks itself, so a failed unlock is a JSON error too, and
            // prints its JSON line once the engine is shut down, a withdrawal's
            // before that: the engine forgets it once it is told. A panic on
            // this thread is answered too, and the engine still ends through
            // `teardown`, never by unwinding on this thread.
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                dashpay::run(&engine, &session, passphrase.as_ref(), cmd)
            }))
            .unwrap_or_else(|_| Err(dashpay::panic_error("dwcli", "the command")));
            let early = dashpay::reports_early();
            if early {
                // DEC-106, as below.
                drop(passphrase.take());
                dashpay::report_early(&result);
            }
            return match teardown::shut_down(engine, &session, dashpay::probe_fault()) {
                Ok(done) => {
                    // DEC-106: wiped before the last line, whose write may
                    // block.
                    drop(passphrase);
                    dashpay::report(result, done.map_err(|e| format!("shutdown: {e}")))
                }
                Err(why) => {
                    // What went through and is answered must not read as not sent.
                    let status = i32::from(!early || result.is_err());
                    abandon(passphrase, &why, status, || {
                        dashpay::report_abandoned(&result);
                    })
                }
            };
        }
    };
    finish(
        engine,
        &session,
        passphrase,
        result.map_err(|e| e.to_string()),
    )
}

/// Runs an `mn` or `gov` command (which unlocks itself), stops SPV, shuts
/// the engine down and prints the single JSON line (MG-03 D32).
fn finish_json(
    engine: Engine,
    session: &Arc<NetworkSession>,
    passphrase: Option<Zeroizing<Vec<u8>>>,
    started_spv: bool,
    f: impl FnOnce(
        &Engine,
        Option<&Zeroizing<Vec<u8>>>,
    ) -> Result<serde_json::Value, masternodes::Failure>,
) -> Result<(), String> {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        f(&engine, passphrase.as_ref())
    }))
    .unwrap_or_else(|_| Err(masternodes::panicked()));
    let stopped = !started_spv || teardown::stop_spv(session, false).is_ok();
    match teardown::shut_down(engine, session, dashpay::probe_fault()) {
        Ok(done) => {
            drop(passphrase);
            masternodes::report(result, stopped && done.is_ok())
        }
        Err(why) => abandon(passphrase, &why, 1, || {
            let _ = masternodes::report(result, false);
        }),
    }
}

/// Shuts the engine down after a command ([`teardown::shut_down`]): the
/// shutdown's error, else the command's result. If the engine is abandoned
/// instead, exits ([`abandon`]).
fn finish(
    engine: Engine,
    session: &Arc<NetworkSession>,
    passphrase: Option<Zeroizing<Vec<u8>>>,
    result: Result<(), String>,
) -> Result<(), String> {
    match teardown::shut_down(engine, session, false) {
        Ok(done) => done.map_err(|e| e.to_string()).and(result),
        Err(why) => abandon(passphrase, &why, 1, || {}),
    }
}

/// Exits with `status` without the rest of the engine's shutdown, which may
/// never finish (DEC-110). `exit` runs no destructor, so the passphrase is
/// wiped first, before `last_lines` (a DashPay or `mn` command's), whose
/// write may block.
fn abandon(
    mut passphrase: Option<Zeroizing<Vec<u8>>>,
    why: &str,
    status: i32,
    last_lines: impl FnOnce(),
) -> ! {
    if let Some(p) = passphrase.as_mut() {
        p.zeroize();
    }
    dashpay::report_wiped(passphrase.as_ref());
    eprintln!("error: {why}; exiting without the engine's shutdown");
    last_lines();
    std::process::exit(status)
}

/// The stack the command line runs on: the engine's worker size
/// (`dw_engine`'s `ENGINE_THREAD_STACK_SIZE`).
const CLI_STACK_SIZE: usize = 8 * 1024 * 1024;

/// Runs [`cli_main`] on a thread with [`CLI_STACK_SIZE`]. A debug build's
/// argument parsing alone (clap's command tree, every subcommand's
/// arguments) takes about 1 MiB of stack since MG-04b slice 1b's `mn shared`
/// commands, all of Windows' main-thread stack: every command overflowed
/// before printing anything. A panic that escapes it panics `main` as it
/// would have, its message already printed by the hooks.
fn main() -> ExitCode {
    let cli = std::thread::Builder::new()
        .name("dwcli".into())
        .stack_size(CLI_STACK_SIZE)
        .spawn(cli_main)
        .expect("start the command line's thread");
    cli.join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

fn cli_main() -> ExitCode {
    // Links never reach a log or a panic message (DASHPAY §3.8, DP5-01
    // D14); DashPay commands withhold panic messages altogether. The log
    // starts once the arguments are parsed (`log::init`).
    dw_uri::redact::redact_panics();
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(e) => return parse_failure(&e),
    };
    // `DWCLI_LOG=info,dash_spv=debug` (EnvFilter syntax) logs to stderr.
    let json_cli = matches!(cli.command, Command::Mn(_) | Command::Gov(_));
    log::init(&cli, json_cli);
    if let Command::Network { cmd } = &cli.command {
        return network_cmd(&cli.datadir, cmd);
    }
    // `mn` and `gov` commands print one JSON line whatever happens (MG-03
    // D26), and a panic's payload never reaches stderr.
    if json_cli {
        dashpay::quiet_panics();
        return match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(cli))) {
            Ok(Ok(())) => ExitCode::SUCCESS,
            Ok(Err(RunError::Setup(s))) => {
                masternodes::report_setup_failure(s.fixed);
                eprintln!("error: {}", s.fixed);
                ExitCode::FAILURE
            }
            Ok(Err(RunError::Command(m))) => {
                eprintln!("error: {m}");
                ExitCode::FAILURE
            }
            Err(_) => {
                masternodes::report_panic();
                ExitCode::FAILURE
            }
        };
    }
    if !matches!(cli.command, Command::DashPay(_)) {
        return match run(cli) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        };
    }
    // DashPay commands print one JSON line whatever happens, and a panic's
    // payload never reaches stderr (it may quote an input).
    if cli.no_platform {
        return dashpay::refuse_no_platform().map_or(ExitCode::FAILURE, |()| ExitCode::SUCCESS);
    }
    dashpay::quiet_panics();
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(cli))) {
        Ok(Ok(())) => ExitCode::SUCCESS,
        Ok(Err(e)) => {
            dashpay::report_setup_failure(&e.to_string());
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
        Err(_) => {
            dashpay::report_panic();
            ExitCode::FAILURE
        }
    }
}

/// A refused command line. clap's own text quotes the refused argument,
/// which may be a bearer input (review DW-E0-09 r1), so only the error
/// kind, the names of the arguments involved and the usage are printed.
/// Help and version print as usual.
fn parse_failure(e: &clap::Error) -> ExitCode {
    use clap::CommandFactory;
    use clap::error::ErrorKind;
    let code = u8::try_from(e.exit_code()).unwrap_or(2);
    // An `mn` or `gov` command line answers with its JSON line too (MG-03
    // D26): the subcommand as clap reads it past the error.
    let mn = Cli::command()
        .ignore_errors(true)
        .try_get_matches()
        .is_ok_and(|m| matches!(m.subcommand_name(), Some("mn" | "gov")));
    if e.kind() == ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand && mn {
        masternodes::report_parse_failure("a subcommand is required");
    }
    if matches!(
        e.kind(),
        ErrorKind::DisplayHelp
            | ErrorKind::DisplayVersion
            | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
    ) {
        let _ = e.print();
        return ExitCode::from(code);
    }
    let text = dashpay::clap_error_text(e);
    if mn {
        masternodes::report_parse_failure(&text);
    }
    eprintln!(
        "error: {text}\n\n{}\n\nFor more information, try '--help'.",
        Cli::command().render_usage()
    );
    ExitCode::from(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_events_kind_is_its_variant_name() {
        let opened = EngineEvent::SessionOpened {
            network: DashNetwork::Devnet {
                name: "secret".into(),
            },
        };
        assert_eq!(event_kind(&opened), "SessionOpened");
        assert_eq!(
            event_kind(&EngineEvent::SessionClosed {
                network: DashNetwork::Regtest
            }),
            "SessionClosed"
        );
    }

    #[test]
    fn network_set_is_what_the_app_reads() {
        let dir = dw_testutil::private_tempdir();
        let root = dir.path().join("data");
        assert_eq!(network_cmd(&root, &NetworkCmd::Get), ExitCode::SUCCESS);
        let set = |n: &str| NetworkCmd::Set { network: n.into() };
        assert_eq!(network_cmd(&root, &set("testnet")), ExitCode::SUCCESS);
        assert_eq!(
            dw_engine::network_choice::read_network_choice(&root),
            Some(dw_engine::network_choice::NetworkChoice::Testnet)
        );
        assert_eq!(network_cmd(&root, &set("mainnet")), ExitCode::SUCCESS);
        assert_eq!(
            dw_engine::network_choice::read_network_choice(&root),
            Some(dw_engine::network_choice::NetworkChoice::Mainnet)
        );
    }

    #[test]
    fn parses_networks() {
        assert_eq!(parse_network("regtest").unwrap(), DashNetwork::Regtest);
        assert_eq!(
            parse_network("devnet:abc").unwrap(),
            DashNetwork::Devnet { name: "abc".into() }
        );
        assert!(parse_network("devnet:../x").is_err());
        assert!(parse_network("moon").is_err());
    }

    #[test]
    fn create_then_list_round_trips_through_cli_paths() {
        let _exclusive = teardown::exclusive();
        let dir = dw_testutil::private_tempdir();
        let pass = dir.path().join("pass");
        std::fs::write(&pass, "dwcli test passphrase\n").unwrap();
        let base = |cmd: Command, passphrase: bool| Cli {
            datadir: dir.path().join("data"),
            network: DashNetwork::Regtest,
            dapi: vec!["http://127.0.0.1:1".into()],
            quorum_url: None,
            peers: vec![],
            ca_cert: None,
            initial_protocol_version: None,
            no_platform: false,
            collateral_rpc: None,
            verbose_events: false,
            passphrase_file: passphrase.then(|| pass.clone()),
            shutdown_timeout: 10,
            command: cmd,
        };
        // Without a vault there is nowhere to keep the seed.
        let err = run(base(Command::Create { words: 12 }, false)).unwrap_err();
        assert!(err.to_string().contains("no vault"), "{err}");
        let err = run(base(Command::InitVault { unencrypted: false }, false)).unwrap_err();
        assert_eq!(
            err.to_string(),
            "init-vault needs --passphrase-file or --unencrypted"
        );
        run(base(Command::InitVault { unencrypted: false }, true)).unwrap();
        // A fresh process sees a locked vault; the passphrase file unlocks it.
        let err = run(base(Command::Create { words: 12 }, false)).unwrap_err();
        assert!(err.to_string().contains("locked"), "{err}");
        run(base(Command::Create { words: 12 }, true)).unwrap();
        run(base(Command::List, false)).unwrap();
        assert!(dir.path().join("data/regtest/wallet.sqlite").exists());
        assert!(dir.path().join("data/regtest/vault").exists());
    }

    #[test]
    fn passphrase_file_takes_the_first_line() {
        let dir = dw_testutil::private_tempdir();
        let p = dir.path().join("p");
        std::fs::write(&p, "secret\r\nignored\n").unwrap();
        assert_eq!(&read_passphrase(&p).unwrap()[..], b"secret");
    }
}
