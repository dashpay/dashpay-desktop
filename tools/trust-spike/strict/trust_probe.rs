//! Strict-trust probe (docs/research/dashpay/trust-spike.md, re-run at the
//! current pin). Runs platform-wallet's `SpvRuntime` as a session does, and
//! every `--interval-secs` makes three read-only proved Platform reads (the
//! current epoch, the DPNS and DashPay contracts). Each quorum key a proof
//! asks for is looked up in SPV with its status and at the trusted service,
//! logged, and served only when SPV holds it `Verified` (strict mode): a read
//! succeeds only on SPV-verified keys. Mainnet and testnet, reads only.
//!
//! Copy into rust/crates/dw-engine/examples/ (it uses dw-engine's dependencies), then:
//! cargo run -p dw-engine --example trust_probe -- --network testnet \
//!     --dir <spv dir> --out <log.jsonl> --duration-secs 3600 [--interval-secs 30]

use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use dash_context_provider::{ContextProvider, ContextProviderError};
use dash_sdk::SdkBuilder;
use dash_sdk::platform::Fetch;
use dash_sdk::platform::fetch_current_no_parameters::FetchCurrent;
use dash_spv::ClientConfig;
use dashcore::sml::llmq_entry_verification::LLMQEntryVerificationStatus;
use dpp::block::extended_epoch_info::ExtendedEpochInfo;
use dpp::block::extended_epoch_info::v0::ExtendedEpochInfoV0Getters;
use dpp::data_contract::DataContract;
use dpp::system_data_contracts::{dashpay_contract, dpns_contract};
use platform_wallet::key_wallet_manager::WalletManager;
use platform_wallet::{PlatformEventManager, PlatformWalletInfo, SpvRuntime};
use rs_sdk_trusted_context_provider::TrustedHttpContextProvider;
use serde_json::{Value, json};
use tokio::sync::RwLock;

struct Log(Mutex<std::fs::File>, Instant);

impl Log {
    fn write(&self, mut v: Value) {
        use std::io::Write;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        v["t"] = json!(now.as_secs_f64());
        v["since_start"] = json!(self.1.elapsed().as_secs_f64());
        let mut f = self.0.lock().unwrap();
        let _ = writeln!(f, "{v}");
        let _ = f.flush();
    }
}

struct Probe {
    spv: Arc<SpvRuntime>,
    trusted: TrustedHttpContextProvider,
    log: Arc<Log>,
    round: Mutex<(u64, &'static str)>,
}

fn status_name(s: &LLMQEntryVerificationStatus) -> String {
    match s {
        LLMQEntryVerificationStatus::Verified => "Verified".into(),
        other => format!("{other:?}"),
    }
}

impl ContextProvider for Probe {
    fn get_data_contract(
        &self,
        id: &dpp::prelude::Identifier,
        v: &dpp::version::PlatformVersion,
    ) -> Result<Option<Arc<DataContract>>, ContextProviderError> {
        self.trusted.get_data_contract(id, v)
    }

    fn get_token_configuration(
        &self,
        id: &dpp::prelude::Identifier,
    ) -> Result<Option<dpp::data_contract::TokenConfiguration>, ContextProviderError> {
        self.trusted.get_token_configuration(id)
    }

    fn get_platform_activation_height(
        &self,
    ) -> Result<dpp::prelude::CoreBlockHeight, ContextProviderError> {
        self.trusted.get_platform_activation_height()
    }

    fn get_quorum_public_key(
        &self,
        quorum_type: u32,
        quorum_hash: [u8; 32],
        height: u32,
    ) -> Result<[u8; 48], ContextProviderError> {
        let spv = Arc::clone(&self.spv);
        let asked = Instant::now();
        let handle = tokio::runtime::Handle::current();
        let looked = tokio::task::block_in_place(|| {
            handle.block_on(async move {
                let progress = spv.sync_progress().await;
                let r = spv
                    .get_quorum_public_key_with_status(quorum_type, quorum_hash, height)
                    .await;
                (r, progress)
            })
        });
        let lookup_ms = asked.elapsed().as_secs_f64() * 1000.0;
        // Before the trusted lookup, which can take seconds: `since_start`
        // is the row's write time.
        let asked_at = self.log.1.elapsed().as_secs_f64();
        let trusted = tokio::task::block_in_place(|| {
            self.trusted
                .get_quorum_public_key(quorum_type, quorum_hash, height)
        });
        let (round, read) = *self.round.lock().unwrap();
        let (spv_r, progress) = looked;
        let (hdr_tip, mn_height, mn_state) = progress
            .as_ref()
            .map(|p| {
                (
                    p.headers().ok().map(|h| h.tip_height()),
                    p.masternodes().ok().map(|m| m.current_height()),
                    p.masternodes().ok().map(|m| format!("{:?}", m.state())),
                )
            })
            .unwrap_or_default();
        let mut row = json!({
            "kind": "lookup", "round": round, "read": read,
            "type": quorum_type, "hash": hex::encode(quorum_hash), "height": height,
            "lookup_ms": lookup_ms, "asked_at": asked_at,
            "header_tip": hdr_tip, "mn_height": mn_height,
            "mn_state": mn_state,
        });
        let served = match &spv_r {
            Ok(q) => {
                row["spv"] = json!(status_name(&q.status));
                if let Ok(t) = &trusted {
                    row["key_match"] = json!(*t == q.public_key);
                }
                (q.status == LLMQEntryVerificationStatus::Verified).then_some(q.public_key)
            }
            Err(e) => {
                row["spv"] = json!("absent");
                row["spv_error"] = json!(e.to_string());
                None
            }
        };
        if let Err(e) = &trusted {
            row["trusted_error"] = json!(e.to_string());
        }
        row["served"] = json!(served.is_some());
        self.log.write(row);
        served.ok_or_else(|| {
            ContextProviderError::InvalidQuorum("strict probe: quorum not SPV-verified".into())
        })
    }
}

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

#[tokio::main(flavor = "multi_thread", worker_threads = 4)]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let network = match arg(&args, "--network").as_deref() {
        Some("mainnet") => dashcore::Network::Mainnet,
        Some("testnet") => dashcore::Network::Testnet,
        _ => panic!("--network mainnet|testnet"),
    };
    let dir = PathBuf::from(arg(&args, "--dir").expect("--dir"));
    let out = PathBuf::from(arg(&args, "--out").expect("--out"));
    let duration = Duration::from_secs(
        arg(&args, "--duration-secs")
            .expect("--duration-secs")
            .parse()
            .unwrap(),
    );
    let interval = Duration::from_secs(
        arg(&args, "--interval-secs")
            .map(|s| s.parse().unwrap())
            .unwrap_or(30),
    );
    let started = Instant::now();
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&out)
        .unwrap();
    let log = Arc::new(Log(Mutex::new(file), started));
    log.write(json!({"kind": "start", "network": format!("{network:?}"),
        "dir": dir.display().to_string(), "fresh": !dir.exists()}));

    let manager = Arc::new(RwLock::new(WalletManager::<PlatformWalletInfo>::new(
        network,
    )));
    let spv = Arc::new(SpvRuntime::new(
        manager,
        Arc::new(PlatformEventManager::new(vec![])),
    ));
    let mut config = ClientConfig::new(network)
        .with_storage_path(dir.clone())
        .with_user_agent("/trust-probe:0.1/".to_string());
    config.enable_masternodes = true;
    config = config.with_mempool_during_sync(true);
    // A wallet created now anchors at the latest checkpoint (`ImportOptions`).
    let start = arg(&args, "--start-height")
        .map(|s| s.parse().unwrap())
        .unwrap_or_else(|| {
            dash_spv::chain::CheckpointManager::for_network(network)
                .last_checkpoint_before_height(u32::MAX)
                .map_or(0, |c| c.height())
        });
    config = config.with_start_height(start);
    log.write(json!({"kind": "start_height", "height": start}));
    config.validate().unwrap();
    spv.start(config).await.unwrap();
    spv.spawn_run_loop();
    log.write(json!({"kind": "spv_started"}));

    let trusted =
        TrustedHttpContextProvider::new(network, None, NonZeroUsize::new(64).unwrap()).unwrap();
    let probe = Arc::new(Probe {
        spv: Arc::clone(&spv),
        trusted,
        log: Arc::clone(&log),
        round: Mutex::new((0, "")),
    });
    struct Shared(Arc<Probe>);
    impl ContextProvider for Shared {
        fn get_data_contract(
            &self,
            id: &dpp::prelude::Identifier,
            v: &dpp::version::PlatformVersion,
        ) -> Result<Option<Arc<DataContract>>, ContextProviderError> {
            self.0.get_data_contract(id, v)
        }
        fn get_token_configuration(
            &self,
            id: &dpp::prelude::Identifier,
        ) -> Result<Option<dpp::data_contract::TokenConfiguration>, ContextProviderError> {
            self.0.get_token_configuration(id)
        }
        fn get_platform_activation_height(
            &self,
        ) -> Result<dpp::prelude::CoreBlockHeight, ContextProviderError> {
            self.0.get_platform_activation_height()
        }
        fn get_quorum_public_key(
            &self,
            t: u32,
            h: [u8; 32],
            c: u32,
        ) -> Result<[u8; 48], ContextProviderError> {
            self.0.get_quorum_public_key(t, h, c)
        }
    }
    let builder = match network {
        dashcore::Network::Mainnet => SdkBuilder::new_mainnet(),
        _ => SdkBuilder::new_testnet(),
    };
    let sdk = builder
        .with_context_provider(Shared(Arc::clone(&probe)))
        .build()
        .unwrap();

    let progress_log = Arc::clone(&log);
    let progress_spv = Arc::clone(&spv);
    tokio::spawn(async move {
        let mut synced_logged = false;
        loop {
            if let Some(p) = progress_spv.sync_progress().await {
                let hdr = p.headers().ok();
                let mn = p.masternodes().ok();
                let synced = hdr.is_some_and(|h| h.state() == dash_spv::SyncState::Synced)
                    && mn.is_some_and(|m| m.state() == dash_spv::SyncState::Synced);
                progress_log.write(json!({"kind": "progress",
                    "headers": hdr.map(|h| (format!("{:?}", h.state()), h.tip_height())),
                    "masternodes": mn.map(|m| (format!("{:?}", m.state()), m.current_height(),
                        m.block_header_tip_height())),
                    "synced": synced}));
                if synced && !synced_logged {
                    synced_logged = true;
                    progress_log.write(json!({"kind": "masternodes_synced"}));
                }
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    });

    let mut round = 0u64;
    while started.elapsed() < duration {
        round += 1;
        let reads: [(&'static str, dpp::prelude::Identifier); 2] = [
            ("dpns_contract", dpns_contract::ID),
            ("dashpay_contract", dashpay_contract::ID),
        ];
        *probe.round.lock().unwrap() = (round, "epoch");
        let t0 = Instant::now();
        let r = ExtendedEpochInfo::fetch_current(&sdk).await;
        log.write(json!({"kind": "read", "round": round, "read": "epoch",
            "ok": r.is_ok(), "ms": t0.elapsed().as_millis() as u64,
            "protocol_version": r.as_ref().ok().map(|e| e.protocol_version()),
            "error": r.as_ref().err().map(|e| e.to_string())}));
        for (name, id) in reads {
            *probe.round.lock().unwrap() = (round, name);
            let t0 = Instant::now();
            let r = DataContract::fetch(&sdk, id).await;
            log.write(json!({"kind": "read", "round": round, "read": name,
                "ok": matches!(r, Ok(Some(_))), "ms": t0.elapsed().as_millis() as u64,
                "error": r.as_ref().err().map(|e| e.to_string())}));
        }
        tokio::time::sleep(interval).await;
    }
    log.write(json!({"kind": "stopping"}));
    let _ = tokio::time::timeout(Duration::from_secs(30), spv.stop()).await;
    log.write(json!({"kind": "stopped"}));
}
