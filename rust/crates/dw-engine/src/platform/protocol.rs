//! The network's Platform protocol version, for the features and prices
//! that follow it (release 0.1: the contested-name lock, the shielded pool's
//! gate) and for `NetworkSession::protocol_compatibility` (`startup.rs`).
//!
//! The SDK starts at what mainnet and testnet run ([`public_network_version`]),
//! on a devnet or regtest at the library's floor
//! (`dash_sdk::sdk::min_protocol_version`, 14 at the pin), or at the session's
//! `initial_protocol_version`, and every proof-verified response's metadata
//! ratchets it up to at most `PlatformVersion::latest()`. [`NetworkSession::protocol_version`]
//! reads that clamped value offline; [`NetworkSession::refresh_protocol_version`]
//! asks Platform once (a proven `getEpochsInfo`) and keeps returning the
//! clamped SDK version so an upgraded network blocks no flow.
//!
//! [`ProtocolRuntime`] records the unclamped version Platform actually runs,
//! from `ExtendedEpochInfo::fetch_current`'s proved epoch (which decodes raw
//! `u32` bytes and verifies the quorum signature without `PlatformVersion::get`),
//! but only when every quorum key that read's proofs used was SPV-verified
//! (`trust::scoped`). A key the trusted service served in Degraded mode
//! proves nothing about the network's rules, so a version seen under one, or
//! ratcheted by any other response through
//! `SdkBuilder::with_protocol_version_observer`, is logged and never raises it.
//! Before the first verified answer it is `None` ("unknown").

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use dash_sdk::platform::fetch_current_no_parameters::FetchCurrent;
use dash_sdk::sdk::ProtocolVersionObserver;
use dpp::block::extended_epoch_info::ExtendedEpochInfo;
use dpp::block::extended_epoch_info::v0::ExtendedEpochInfoV0Getters;
use dpp::version::PlatformVersion;
use dpp::version::v15::PLATFORM_V15;
use tokio::runtime::Handle;
use tokio::task::JoinSet;

use super::errors::PlatformError;
use super::trust;
use crate::events::SessionHub;
use crate::session::Manager;
use crate::{DashNetwork, NetworkSession, PlatformChange, WalletId};

#[cfg(test)]
pub(crate) type TestProtocolFetch = Arc<dyn Fn() -> Result<u32, PlatformError> + Send + Sync>;

/// How long one proven protocol-version refresh may take, its quorum waits
/// included: an interactive read's budget. The SDK spends up to 10 s on one
/// node before it asks another, so this leaves room for one dead node.
pub(crate) const PROTOCOL_REFRESH_TIMEOUT: Duration = crate::bounded_read::READ_BUDGET;

/// The protocol version mainnet and testnet run; `None` for a network that
/// may run an older one. Raise it once both have moved on. Below it a session's
/// first reads use the system contracts of the version before: a received
/// contact request with a field they lack fails its whole read, and with it
/// the DashPay bring-up.
pub(crate) fn public_network_version(network: &DashNetwork) -> Option<&'static PlatformVersion> {
    match network {
        DashNetwork::Mainnet | DashNetwork::Testnet => Some(&PLATFORM_V15),
        DashNetwork::Devnet { .. } | DashNetwork::Regtest => None,
    }
}

type SessionReach = (Weak<Manager>, Weak<SessionHub>);

/// Tracks the highest Platform protocol version proved under SPV-verified
/// quorum keys in this session (`0` = unknown), and the highest seen only
/// under unverified ones (for the log), and runs background epoch refreshes
/// while SPV runs.
pub(crate) struct ProtocolRuntime {
    observed: AtomicU32,
    unverified: AtomicU32,
    reach: Mutex<Option<SessionReach>>,
    tasks: Mutex<Option<JoinSet<()>>>,
    pass: tokio::sync::Mutex<()>,
    #[cfg(test)]
    pub(crate) test_fetch: Mutex<Option<TestProtocolFetch>>,
    #[cfg(test)]
    pub(crate) hold_fetch: Mutex<Option<Arc<crate::coins::TestPause>>>,
}

fn guard<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Default for ProtocolRuntime {
    fn default() -> Self {
        Self {
            observed: AtomicU32::new(0),
            unverified: AtomicU32::new(0),
            reach: Mutex::new(None),
            tasks: Mutex::new(Some(JoinSet::new())),
            pass: tokio::sync::Mutex::new(()),
            #[cfg(test)]
            test_fetch: Mutex::new(None),
            #[cfg(test)]
            hold_fetch: Mutex::new(None),
        }
    }
}

impl ProtocolRuntime {
    pub(crate) fn attach(&self, manager: Weak<Manager>, hub: Weak<SessionHub>) {
        *guard(&self.reach) = Some((manager, hub));
    }

    pub(crate) fn observed(&self) -> Option<u32> {
        let v = self.observed.load(Ordering::Acquire);
        (v > 0).then_some(v)
    }

    pub(crate) fn observer(self: &Arc<Self>) -> ProtocolVersionObserver {
        let this = Arc::clone(self);
        Arc::new(move |version| this.record(version, false))
    }

    /// `verified`: every quorum key the proof used was SPV-verified. Only
    /// then does `version` count for `protocol_compatibility` and a
    /// pre-check's `credits.rules_unsupported`.
    pub(crate) fn record(&self, version: u32, verified: bool) {
        if version == 0 {
            return;
        }
        if !verified {
            let previous = self.unverified.fetch_max(version, Ordering::AcqRel);
            if previous < version && version > self.observed.load(Ordering::Acquire) {
                tracing::debug!(
                    target: "dash_sdk::protocol_version",
                    version,
                    "protocol version not attributed to SPV-verified quorum keys \
                     (a response's metadata, or a read under a key SPV has not \
                     verified); not used for compatibility or refusals"
                );
            }
            return;
        }
        let previous = self.observed.fetch_max(version, Ordering::AcqRel);
        if previous >= version {
            return;
        }
        let reach = guard(&self.reach).clone();
        let Some((manager, hub)) = reach else {
            return;
        };
        let Some(hub) = hub.upgrade() else {
            return;
        };
        if let Some(manager) = manager.upgrade() {
            for id in manager.list_wallet_ids_blocking() {
                hub.pump
                    .mark_platform(WalletId(id), [PlatformChange::Startup]);
            }
        }
    }

    pub(crate) async fn fetch(&self, sdk: &dash_sdk::Sdk) -> Option<u32> {
        self.fetch_within(sdk, PROTOCOL_REFRESH_TIMEOUT).await
    }

    pub(crate) async fn fetch_within(&self, sdk: &dash_sdk::Sdk, limit: Duration) -> Option<u32> {
        // A quorum wait blocks its thread, so the timeout cannot end it; the
        // read's bound does. A caller's own bound is kept.
        let read = trust::scoped(self.read_network(sdk));
        let read = async move {
            match trust::WaitBound::current() {
                Some(_) => read.await,
                None => trust::WaitBound::scope(trust::WaitBound::new(limit), read).await,
            }
        };
        let Ok((fetched, tally)) = tokio::time::timeout(limit, read).await else {
            tracing::warn!(
                target: "dash_sdk::protocol_version",
                version = sdk.protocol_version_number(),
                "proven protocol-version refresh timed out"
            );
            return None;
        };
        if let Some(version) = fetched {
            self.record(version, tally.verified());
        }
        fetched
    }

    async fn read_network(&self, sdk: &dash_sdk::Sdk) -> Option<u32> {
        #[cfg(test)]
        {
            crate::coins::pause_at(&self.hold_fetch).await;
            let hook = guard(&self.test_fetch).clone();
            if let Some(hook) = hook {
                return hook().ok().filter(|&v| v > 0);
            }
        }
        fetch_epoch_protocol_version(sdk).await
    }

    pub(crate) fn kick(self: &Arc<Self>, rt: &Handle) {
        #[cfg(test)]
        if guard(&self.test_fetch).is_none() {
            return;
        }
        let this = Arc::clone(self);
        let mut tasks = guard(&self.tasks);
        let Some(set) = tasks.as_mut() else {
            return;
        };
        while set.try_join_next().is_some() {}
        set.spawn_on(
            async move {
                let Ok(_pass) = this.pass.try_lock() else {
                    return;
                };
                let sdk = guard(&this.reach)
                    .as_ref()
                    .and_then(|(m, _)| m.upgrade())
                    .map(|m| m.sdk_arc());
                let Some(sdk) = sdk else {
                    return;
                };
                let _ = this.fetch(&sdk).await;
            },
            rt,
        );
    }

    pub(crate) fn stop(&self) {
        if let Some(set) = guard(&self.tasks).as_mut() {
            set.abort_all();
            while set.try_join_next().is_some() {}
        }
    }

    pub(crate) async fn close(&self) {
        let set = guard(&self.tasks).take();
        if let Some(mut set) = set {
            set.abort_all();
            while set.join_next().await.is_some() {}
        }
    }
}

impl NetworkSession {
    /// The network's protocol version as the SDK last proved it (the floor
    /// before any proof). In-memory read.
    #[allow(dead_code, reason = "lane E1's shielded gate reads it")]
    pub(crate) fn protocol_version(&self) -> Result<u32, PlatformError> {
        let _op = self.try_enter()?;
        Ok(self.manager()?.sdk_arc().protocol_version_number())
    }

    /// The rules Platform runs, as far as that is known without asking it:
    /// what this session proved, or what a public network runs at least.
    pub(crate) fn known_rules(&self) -> Option<&'static PlatformVersion> {
        match self.platform.protocol.observed() {
            Some(proved) => platform_version(proved).ok(),
            None => public_network_version(&self.network),
        }
    }

    /// The network's protocol version after one proven read of Platform's
    /// current epoch; the version learned so far when that read fails, and
    /// clamped to at most `PlatformVersion::latest()` so an upgraded network
    /// blocks no flow while `protocol_compatibility` records the real version.
    pub(crate) async fn refresh_protocol_version(self: &Arc<Self>) -> Result<u32, PlatformError> {
        Ok(self.protocol_version_now().await?.0)
    }

    /// [`Self::refresh_protocol_version`] for what Platform must answer first:
    /// `platform.unavailable` when that read fails.
    pub(crate) async fn asked_protocol_version(self: &Arc<Self>) -> Result<u32, PlatformError> {
        let (version, answer) = self.protocol_version_now().await?;
        answer.map(|_| version).ok_or(PlatformError::Unavailable)
    }

    /// [`Self::asked_protocol_version`] for what pays or publishes one of the
    /// wallet's own addresses, which newer rules may credit no more:
    /// `credits.rules_unsupported` above every version this build knows. Read
    /// under a key SPV has not verified, such a version proves nothing and
    /// counts as no answer.
    pub(crate) async fn answered_protocol_version(self: &Arc<Self>) -> Result<u32, PlatformError> {
        let (version, answer) = self.protocol_version_now().await?;
        self.rules_known()?;
        (answer.filter(|&v| v <= PlatformVersion::latest().protocol_version))
            .map(|_| version)
            .ok_or(PlatformError::Unavailable)
    }

    /// `credits.rules_unsupported` once this session proved a version above
    /// every one this build knows. In-memory read.
    pub(crate) fn rules_known(&self) -> Result<(), PlatformError> {
        let latest = PlatformVersion::latest().protocol_version;
        match self.platform.protocol.observed() {
            Some(proved) if proved > latest => Err(PlatformError::RulesUnsupported),
            _ => Ok(()),
        }
    }

    /// The version to go by, and what the read answered, if it did.
    async fn protocol_version_now(self: &Arc<Self>) -> Result<(u32, Option<u32>), PlatformError> {
        let this = Arc::clone(self);
        Ok(self
            .on_runtime(async move {
                #[cfg(test)]
                crate::coins::pause_at(&this.platform.hold_refresh).await;
                let _op = this.enter().await?;
                let sdk = this.manager()?.sdk_arc();
                // A close does not wait for this read: its guard would hold
                // the close's gate for as long as Platform takes to answer.
                let answer = tokio::select! {
                    biased;
                    () = this.gate.until_closed() => return Err(this.not_open()),
                    answer = this.platform.protocol.fetch(&sdk) => answer,
                };
                Ok((sdk.protocol_version_number(), answer))
            })
            .await?)
    }

    pub(crate) fn kick_protocol_refresh(&self) {
        if self.platform.is_running() {
            self.platform.protocol.kick(&self.rt);
        }
    }
}

/// Queries the newest started epoch (proved) and returns its unclamped
/// `protocol_version`. Inside `ExtendedEpochInfo::fetch_current`, verified
/// response metadata also ratchets `sdk`'s clamped version upward when known.
async fn fetch_epoch_protocol_version(sdk: &dash_sdk::Sdk) -> Option<u32> {
    if !sdk.prove() {
        return None;
    }
    match ExtendedEpochInfo::fetch_current(sdk).await {
        Ok(epoch) => Some(epoch.protocol_version()).filter(|&v| v > 0),
        Err(error) => {
            tracing::warn!(
                target: "dash_sdk::protocol_version",
                %error,
                version = sdk.protocol_version_number(),
                "proven protocol-version refresh failed; keeping the highest \
                 proof-verified version learned so far"
            );
            None
        }
    }
}

/// `sdk`'s protocol version after one proven refresh; the one it holds when
/// the refresh fails (the SDK logs why).
pub(crate) async fn refreshed(sdk: &dash_sdk::Sdk) -> u32 {
    sdk.refresh_protocol_version()
        .await
        .unwrap_or_else(|_| sdk.protocol_version_number())
}

/// The rules at `protocol_version`; a version this build does not know is
/// `internal` (the SDK never ratchets past the latest it knows).
pub(crate) fn platform_version(
    protocol_version: u32,
) -> Result<&'static PlatformVersion, PlatformError> {
    PlatformVersion::get(protocol_version).map_err(|e| PlatformError::Internal {
        detail: format!("protocol version {protocol_version}: {e}"),
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::platform::ProtocolCompatibility;
    use crate::{Engine, EngineConfig, EngineEvent, EventSink, SessionOptions};
    use dash_sdk::SdkBuilder;
    use dash_sdk::platform::LimitQuery;
    use dash_sdk::platform::types::epoch::EpochQuery;
    use dash_sdk::query_types::ExtendedEpochInfos;
    use dpp::block::extended_epoch_info::v0::ExtendedEpochInfoV0;
    use dw_vault::{KdfParams, KdfPolicy, MemoryOsStore, VaultConfig};

    struct Collect(Mutex<Vec<EngineEvent>>);

    /// An epoch read whose proofs used the given quorum keys, verified or not.
    fn fetch_under(keys: &'static [bool], version: u32) -> TestProtocolFetch {
        Arc::new(move || {
            for &verified in keys {
                trust::note_lookup(verified);
            }
            Ok(version)
        })
    }

    pub(crate) fn verified_fetch(version: u32) -> TestProtocolFetch {
        fetch_under(&[true], version)
    }

    impl EventSink for Collect {
        fn emit(&self, event: EngineEvent) {
            self.0.lock().unwrap().push(event);
        }
    }

    fn test_engine() -> (tempfile::TempDir, Engine, Arc<Collect>) {
        let dir = dw_testutil::private_tempdir();
        let sink = Arc::new(Collect(Mutex::new(Vec::new())));
        let engine = Engine::new(
            EngineConfig {
                data_root: dir.path().join("data"),
                worker_threads: Some(2),
                vault: VaultConfig {
                    kdf: KdfPolicy::Fixed(KdfParams::TEST),
                    os_store: Arc::new(MemoryOsStore::new()),
                    ..VaultConfig::default()
                },
            },
            Arc::clone(&sink) as Arc<dyn EventSink>,
        )
        .unwrap();
        (dir, engine, sink)
    }

    /// The first read of a session, before any answer told it the network's
    /// version: a received contact request with a field only the running
    /// version's DashPay contract has. A devnet or regtest, which may run an
    /// older version, starts at the library's floor.
    #[test]
    fn a_session_reads_a_contact_request_with_the_newest_field_from_its_start() {
        use dpp::data_contract::accessors::v0::DataContractV0Getters;
        use dpp::document::serialization_traits::DocumentPlatformConversionMethodsV0;
        use dpp::document::{Document, DocumentV0, DocumentV0Getters};
        use dpp::platform_value::Value;
        use dpp::prelude::Identifier;
        use dpp::system_data_contracts::{SystemDataContract, load_system_data_contract};
        use dpp::version::v15::PROTOCOL_VERSION_15;

        const NEW_FIELD: &str = "encryptedShieldedAddress";
        let running = &PLATFORM_V15;
        let contract = load_system_data_contract(SystemDataContract::Dashpay, running).unwrap();
        let requests = contract.document_type_for_name("contactRequest").unwrap();
        let fields = [
            ("toUserId", Value::Identifier([8; 32])),
            ("encryptedPublicKey", Value::Bytes(vec![4; 96])),
            ("senderKeyIndex", Value::U32(1)),
            ("recipientKeyIndex", Value::U32(2)),
            ("accountReference", Value::U32(3)),
            (NEW_FIELD, Value::Bytes(vec![5; 64])),
        ];
        let received = Document::V0(DocumentV0 {
            id: Identifier::new([6; 32]),
            owner_id: Identifier::new([7; 32]),
            properties: fields.map(|(k, v)| (k.to_owned(), v)).into(),
            created_at: Some(1_700_000_000_123),
            created_at_core_block_height: Some(900),
            ..Default::default()
        })
        .serialize(requests, &contract, running)
        .unwrap();
        Document::from_bytes(&received, requests, running).expect("a request the network takes");

        let (_dir, engine, _) = test_engine();
        let floor = dash_sdk::sdk::min_protocol_version(dashcore::Network::Regtest);
        for (network, starts_at) in [
            (DashNetwork::Mainnet, PROTOCOL_VERSION_15),
            (DashNetwork::Testnet, PROTOCOL_VERSION_15),
            (DashNetwork::Regtest, floor),
        ] {
            let session = engine
                .block_on(engine.open_network(
                    network.clone(),
                    SessionOptions {
                        dapi_addresses: vec!["http://127.0.0.1:1".into()],
                        quorum_url: Some("http://127.0.0.1:1".into()),
                        spv_peers: vec!["127.0.0.1:1".into()],
                        ..Default::default()
                    },
                ))
                .unwrap();
            let sdk = session.manager().unwrap().sdk_arc();
            assert_eq!(sdk.protocol_version_number(), starts_at, "{network}");
            let contract = engine
                .block_on(sdk.fetch_system_data_contract(SystemDataContract::Dashpay.id()))
                .unwrap()
                .unwrap();
            let requests = contract.document_type_for_name("contactRequest").unwrap();
            let read = Document::from_bytes(&received, requests, sdk.version());
            match starts_at {
                PROTOCOL_VERSION_15 => {
                    let read = read.unwrap();
                    assert!(read.properties().contains_key(NEW_FIELD), "{network}");
                }
                _ => {
                    let refused = read.unwrap_err().to_string();
                    assert!(refused.contains("trailing bytes"), "{refused}");
                }
            }
            drop((sdk, session));
            engine.block_on(engine.close_network(network)).unwrap();
        }
    }

    #[tokio::test]
    async fn fetch_reads_unclamped_epoch_version_above_supported_without_moving_sdk_past_latest() {
        let supported = PlatformVersion::latest().protocol_version;
        let upgraded = supported + 1;
        let epoch = ExtendedEpochInfo::from(ExtendedEpochInfoV0 {
            index: 0,
            first_block_time: 1_000,
            first_block_height: 10,
            first_core_block_height: 5,
            fee_multiplier_permille: 1_000,
            protocol_version: upgraded,
        });
        let mut sdk = SdkBuilder::new_mock().build().unwrap();
        sdk.mock()
            .expect_fetch::<ExtendedEpochInfo, _>(
                LimitQuery {
                    query: EpochQuery::genesis(),
                    limit: Some(1),
                    start_info: None,
                },
                Some(epoch.clone()),
            )
            .await
            .unwrap();
        sdk.mock()
            .expect_fetch_many::<_, ExtendedEpochInfo, _, ExtendedEpochInfos>(
                LimitQuery {
                    query: EpochQuery::ascending_from(0),
                    limit: Some(2),
                    start_info: None,
                },
                Some(ExtendedEpochInfos::from_iter([(0, Some(epoch))])),
            )
            .await
            .unwrap();

        // The mock answers without a quorum lookup: the version is read, but
        // nothing SPV verified proved it, so it is not observed.
        let runtime = ProtocolRuntime::default();
        assert_eq!(runtime.observed(), None);
        assert_eq!(runtime.fetch(&sdk).await, Some(upgraded));
        assert_eq!(runtime.observed(), None);
        assert!(sdk.protocol_version_number() <= supported);
    }

    #[tokio::test(start_paused = true)]
    async fn a_stalled_protocol_refresh_keeps_the_last_verified_version() {
        let sdk = SdkBuilder::new_mock().build().unwrap();
        let runtime = ProtocolRuntime::default();
        let learned = PlatformVersion::latest().protocol_version;
        *guard(&runtime.test_fetch) = Some(verified_fetch(learned));
        assert_eq!(runtime.fetch(&sdk).await, Some(learned));

        *guard(&runtime.test_fetch) = Some(verified_fetch(learned + 1));
        *guard(&runtime.hold_fetch) = Some(Arc::new(crate::coins::TestPause::default()));
        let watchdog = PROTOCOL_REFRESH_TIMEOUT + Duration::from_secs(1);
        let fetched = tokio::time::timeout(watchdog, runtime.fetch(&sdk))
            .await
            .expect("the protocol fetch exceeded its deadline");
        assert_eq!(fetched, None);
        assert_eq!(runtime.observed(), Some(learned));
    }

    /// What pays an own address is judged by the version Platform answers,
    /// never by the last one this build knows: the SDK keeps that one when it
    /// reads a newer one. A newer one read under a key SPV has not verified
    /// proves nothing, and is no answer either.
    #[test]
    fn a_version_this_build_does_not_know_is_no_answer_for_an_own_address() {
        let (_dir, engine, _sink) = test_engine();
        let supported = PlatformVersion::latest().protocol_version;
        let opts = SessionOptions {
            dapi_addresses: vec!["https://127.0.0.1:1".into()],
            quorum_url: Some("https://127.0.0.1:1".into()),
            spv_peers: vec!["127.0.0.1:1".into()],
            ..Default::default()
        };
        let session = engine
            .block_on(engine.open_network(DashNetwork::Regtest, opts))
            .unwrap();
        let answers = |fetch| {
            *session.platform.protocol.test_fetch.lock().unwrap() = Some(fetch);
            engine.block_on(session.answered_protocol_version())
        };
        assert!(answers(verified_fetch(supported)).is_ok());
        assert_eq!(
            answers(fetch_under(&[true, false], supported + 1)),
            Err(PlatformError::Unavailable)
        );
        assert!(answers(verified_fetch(supported)).is_ok());
        assert_eq!(
            answers(verified_fetch(supported + 1)),
            Err(PlatformError::RulesUnsupported)
        );
        assert!(session.protocol_version().unwrap() <= supported);
        engine.block_on(engine.shutdown()).unwrap();
    }

    #[test]
    fn protocol_compatibility_tracks_unknown_equal_upgraded_no_platform_and_close() {
        let (_dir, engine, _sink) = test_engine();
        let supported = PlatformVersion::latest().protocol_version;
        let opts = SessionOptions {
            dapi_addresses: vec!["https://127.0.0.1:1".into()],
            quorum_url: Some("https://127.0.0.1:1".into()),
            spv_peers: vec!["127.0.0.1:1".into()],
            ..Default::default()
        };
        let session = engine
            .block_on(engine.open_network(DashNetwork::Regtest, opts.clone()))
            .unwrap();
        let wallet = engine
            .block_on(session.vault_op(|v| {
                v.create(None)?;
                Ok(())
            }))
            .and_then(|()| engine.block_on(session.create_wallet(12)))
            .unwrap()
            .wallet_id;

        assert_eq!(
            session.protocol_compatibility().unwrap(),
            ProtocolCompatibility {
                network_version: None,
                supported_version: supported,
            }
        );

        // Equal to supported: recorded, never regresses, and signals the wallet.
        *session.platform.protocol.test_fetch.lock().unwrap() = Some(verified_fetch(supported));
        let clamped = engine.block_on(session.refresh_protocol_version()).unwrap();
        assert!(clamped <= supported);
        assert_eq!(
            session.protocol_compatibility().unwrap(),
            ProtocolCompatibility {
                network_version: Some(supported),
                supported_version: supported,
            }
        );

        // Upgraded past supported: compatibility reports `supported + 1`, while
        // `refresh_protocol_version` stays `<= supported` so flows do not fail.
        let upgraded = supported + 1;
        *session.hub.pump.platform_marks.lock().unwrap() = Some(Vec::new());
        *session.platform.protocol.test_fetch.lock().unwrap() = Some(verified_fetch(upgraded));
        let clamped_after = engine.block_on(session.refresh_protocol_version()).unwrap();
        assert!(clamped_after <= supported);
        assert_eq!(
            session.protocol_compatibility().unwrap(),
            ProtocolCompatibility {
                network_version: Some(upgraded),
                supported_version: supported,
            }
        );
        let marks = session
            .hub
            .pump
            .platform_marks
            .lock()
            .unwrap()
            .take()
            .unwrap();
        assert!(
            marks
                .iter()
                .any(|(w, changes)| *w == wallet && changes.contains(&PlatformChange::Startup))
        );

        // The same proved value again does not signal. Deleting the
        // `previous >= version` return would emit `Platform{Startup}` here.
        *session.hub.pump.platform_marks.lock().unwrap() = Some(Vec::new());
        let _ = engine.block_on(session.refresh_protocol_version()).unwrap();
        assert!(
            session
                .hub
                .pump
                .platform_marks
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .is_empty(),
            "refreshing the same version marked wallets"
        );

        // A lower proved value, from the epoch read and from the observer,
        // does not replace a higher one. `store` in place of `fetch_max`
        // would report `supported` here.
        *session.platform.protocol.test_fetch.lock().unwrap() = Some(verified_fetch(supported));
        let _ = engine.block_on(session.refresh_protocol_version()).unwrap();
        assert_eq!(
            session.protocol_compatibility().unwrap().network_version,
            Some(upgraded)
        );
        session.platform.protocol.record(supported, true);
        assert_eq!(
            session.protocol_compatibility().unwrap().network_version,
            Some(upgraded)
        );

        // A failed refresh keeps the proved version already learned.
        *session.platform.protocol.test_fetch.lock().unwrap() =
            Some(Arc::new(|| Err(PlatformError::Unavailable)));
        let _ = engine.block_on(session.refresh_protocol_version()).unwrap();
        assert_eq!(
            session.protocol_compatibility().unwrap().network_version,
            Some(upgraded)
        );
        // What needs the answer is told that there was none. Once newer rules
        // than this build's are proved, what pays an own address waits for an
        // update, whatever a later read says.
        let asked = || engine.block_on(session.asked_protocol_version());
        let answered = || engine.block_on(session.answered_protocol_version());
        assert_eq!(asked().unwrap_err().code(), "platform.unavailable");
        assert_eq!(answered().unwrap_err(), PlatformError::RulesUnsupported);
        *session.platform.protocol.test_fetch.lock().unwrap() = Some(verified_fetch(supported));
        asked().unwrap();
        assert_eq!(answered().unwrap_err(), PlatformError::RulesUnsupported);

        engine
            .block_on(engine.close_network(DashNetwork::Regtest))
            .unwrap();
        assert_eq!(
            session.protocol_compatibility().unwrap_err().code(),
            "network_not_open"
        );

        // `no_platform`: `network_version` stays `None` even if `record` is called.
        let no_plat = engine
            .block_on(engine.open_network(
                DashNetwork::Regtest,
                SessionOptions {
                    no_platform: true,
                    ..opts
                },
            ))
            .unwrap();
        no_plat.platform.protocol.record(upgraded, true);
        assert_eq!(
            no_plat.protocol_compatibility().unwrap(),
            ProtocolCompatibility {
                network_version: None,
                supported_version: supported,
            }
        );
        engine
            .block_on(engine.close_network(DashNetwork::Regtest))
            .unwrap();
    }

    #[test]
    fn protocol_refresh_kick_observes_the_hook_and_close_joins_its_task() {
        let (_dir, engine, _sink) = test_engine();
        let upgraded = PlatformVersion::latest().protocol_version + 1;
        let session = engine
            .block_on(engine.open_network(
                DashNetwork::Regtest,
                SessionOptions {
                    dapi_addresses: vec!["https://127.0.0.1:1".into()],
                    quorum_url: Some("https://127.0.0.1:1".into()),
                    spv_peers: vec!["127.0.0.1:1".into()],
                    ..Default::default()
                },
            ))
            .unwrap();

        let calls = Arc::new(AtomicU32::new(0));
        let hook_calls = Arc::clone(&calls);
        *session.platform.protocol.test_fetch.lock().unwrap() = Some(Arc::new(move || {
            hook_calls.fetch_add(1, Ordering::SeqCst);
            trust::note_lookup(true);
            Ok(upgraded)
        }));

        let protocol = Arc::clone(&session.platform.protocol);
        protocol.kick(&session.rt);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while protocol.observed() != Some(upgraded) && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(protocol.observed(), Some(upgraded));
        let seen = calls.load(Ordering::SeqCst);
        assert!(seen >= 1);

        engine
            .block_on(engine.close_network(DashNetwork::Regtest))
            .unwrap();
        assert!(
            guard(&protocol.tasks).is_none(),
            "protocol refresh task outlived close"
        );
        protocol.kick(&session.rt);
        assert_eq!(calls.load(Ordering::SeqCst), seen);
        assert_eq!(protocol.observed(), Some(upgraded));
    }

    /// #855: a version proved only under quorum keys SPV has not verified (the
    /// trusted service's, in Degraded mode) never raises `network_version` or
    /// marks a wallet, from the epoch read, a read mixing verified and
    /// unverified keys, a read with no lookup, or the SDK's observer; a failed
    /// refresh afterwards keeps the verified version, and only a verified read
    /// of the higher version reports it.
    #[test]
    fn a_version_proved_only_under_unverified_keys_is_never_reported() {
        let (_dir, engine, _sink) = test_engine();
        let supported = PlatformVersion::latest().protocol_version;
        let upgraded = supported + 1;
        let session = engine
            .block_on(engine.open_network(
                DashNetwork::Regtest,
                SessionOptions {
                    dapi_addresses: vec!["https://127.0.0.1:1".into()],
                    quorum_url: Some("https://127.0.0.1:1".into()),
                    spv_peers: vec!["127.0.0.1:1".into()],
                    ..Default::default()
                },
            ))
            .unwrap();
        let _wallet = engine
            .block_on(session.vault_op(|v| {
                v.create(None)?;
                Ok(())
            }))
            .and_then(|()| engine.block_on(session.create_wallet(12)))
            .unwrap();
        let reported = || session.protocol_compatibility().unwrap().network_version;
        let set =
            |f: TestProtocolFetch| *session.platform.protocol.test_fetch.lock().unwrap() = Some(f);
        let refresh = || engine.block_on(session.refresh_protocol_version()).unwrap();
        let unmarked = || {
            !session
                .hub
                .pump
                .platform_marks
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .iter()
                .any(|(_, changes)| changes.contains(&PlatformChange::Startup))
        };
        *session.hub.pump.platform_marks.lock().unwrap() = Some(Vec::new());

        set(fetch_under(&[false], upgraded));
        assert!(refresh() <= supported);
        assert_eq!(reported(), None, "the fallback key alone");
        set(fetch_under(&[], upgraded));
        refresh();
        assert_eq!(reported(), None, "no quorum lookup");
        session.platform.protocol.observer()(upgraded);
        assert_eq!(reported(), None, "the SDK's observer");
        assert!(unmarked(), "an unverified version marked a wallet");

        set(verified_fetch(supported));
        refresh();
        assert_eq!(reported(), Some(supported));
        *session.hub.pump.platform_marks.lock().unwrap() = Some(Vec::new());

        let mixed: [&'static [bool]; 3] = [&[false], &[true, false], &[false, true]];
        for keys in mixed {
            set(fetch_under(keys, upgraded));
            refresh();
            assert_eq!(reported(), Some(supported), "keys {keys:?}");
        }
        set(Arc::new(|| Err(PlatformError::Unavailable)));
        refresh();
        assert_eq!(
            reported(),
            Some(supported),
            "a failed refresh after the fallback's version"
        );
        assert!(unmarked(), "an unverified version marked a wallet");

        set(fetch_under(&[true, true], upgraded));
        refresh();
        assert_eq!(reported(), Some(upgraded));
        assert!(!unmarked(), "the verified upgrade marks the wallet");

        engine
            .block_on(engine.close_network(DashNetwork::Regtest))
            .unwrap();
    }
}
