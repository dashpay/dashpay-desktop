//! Chain and sync: SPV, peers, rescans, node information and the Platform
//! runtime's start-up and loops.
//!
//! dw-ffi's `network_stats` (the "Network" sub-tab) only reshapes
//! `node_info`, so it has no command: the renderer takes the masternode
//! counts and the best ChainLock from `node_info`. The console is
//! `api::console`.

use dw_engine::platform::{DashPayStartup, PaymentSync, PlatformCadence};
use dw_engine::{
    ChainLockInfo, CoinJoinFailure, EngineError, EngineWarning, HistoryGap, MasternodeCount, NetworkSession, NodeInfo,
    PeerInfo, PlatformStatus, RescanFrom, RescanProgress, SpvState, WarningCode,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use ts_rs::TS;

use crate::dto::platform::{StartupStatus, SyncLoopStatus};
use crate::dto::{NetworkInfo, SyncStatus, mirror_enum};
use crate::error::AppError;
use crate::ipc::commands;
use crate::state::{AppState, parse_wallet_id};
use crate::sync_owner::{Choice, Shown};

pub(crate) const EXCLUDED: &[(&str, &str)] = &[];

/// A connected SPV peer. dash-spv reports only addresses: the other fields
/// are `null`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PeerSummary {
    /// `ip:port`.
    pub address: String,
    pub user_agent: Option<String>,
    pub protocol_version: Option<u32>,
    pub best_height: Option<u32>,
    pub ping_ms: Option<u32>,
    /// UNIX seconds.
    pub connected_since: Option<u64>,
    pub inbound: bool,
    pub bytes_sent: Option<u64>,
    pub bytes_received: Option<u64>,
}

impl From<PeerInfo> for PeerSummary {
    fn from(p: PeerInfo) -> Self {
        let PeerInfo {
            address,
            user_agent,
            protocol_version,
            best_height,
            ping_ms,
            connected_since,
            inbound,
            bytes_sent,
            bytes_received,
        } = p;
        PeerSummary {
            address,
            user_agent,
            protocol_version,
            best_height,
            ping_ms,
            connected_since,
            inbound,
            bytes_sent,
            bytes_received,
        }
    }
}

/// Where a rescan starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum RescanStart {
    /// Each wallet's own birth height.
    WalletBirth,
    Genesis,
    Height { height: u32 },
}

impl From<RescanStart> for RescanFrom {
    fn from(r: RescanStart) -> Self {
        match r {
            RescanStart::WalletBirth => RescanFrom::WalletBirth,
            RescanStart::Genesis => RescanFrom::Genesis,
            RescanStart::Height { height } => RescanFrom::Height(height),
        }
    }
}

impl From<RescanFrom> for RescanStart {
    fn from(r: RescanFrom) -> Self {
        match r {
            RescanFrom::WalletBirth => RescanStart::WalletBirth,
            RescanFrom::Genesis => RescanStart::Genesis,
            RescanFrom::Height(height) => RescanStart::Height { height },
        }
    }
}

/// "Total: X (Enabled: Y)".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct MasternodeCounts {
    pub total: u32,
    pub enabled: u32,
}

impl From<MasternodeCount> for MasternodeCounts {
    fn from(c: MasternodeCount) -> Self {
        let MasternodeCount { total, enabled } = c;
        MasternodeCounts { total, enabled }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ChainLock {
    pub height: u32,
    pub block_hash: String,
    pub block_time: Option<u64>,
}

impl From<ChainLockInfo> for ChainLock {
    fn from(c: ChainLockInfo) -> Self {
        let ChainLockInfo {
            height,
            block_hash,
            block_time,
        } = c;
        ChainLock {
            height,
            block_hash,
            block_time,
        }
    }
}

/// dash-qt Tools, Information. Values only a full node has are `null` or
/// empty.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct NodeSummary {
    /// The user agent announced to peers.
    pub user_agent: String,
    pub data_dir: String,
    /// UNIX seconds this session opened.
    pub startup_time: u64,
    pub network: NetworkInfo,
    pub connections_in: u32,
    pub connections_out: u32,
    pub local_addresses: Vec<String>,
    pub tip_height: Option<u32>,
    pub tip_time: Option<u64>,
    pub tip_hash: Option<String>,
    pub best_chainlock: Option<ChainLock>,
    /// From the synced masternode list; `null` before that phase finished.
    pub masternodes: Option<MasternodeCounts>,
    pub evonodes: Option<MasternodeCounts>,
    pub mempool_tx_count: Option<u32>,
    pub mempool_usage_bytes: Option<u64>,
}

impl From<NodeInfo> for NodeSummary {
    fn from(n: NodeInfo) -> Self {
        let NodeInfo {
            user_agent,
            data_dir,
            startup_time,
            network,
            connections_in,
            connections_out,
            local_addresses,
            tip_height,
            tip_time,
            tip_hash,
            best_chainlock,
            masternodes,
            evonodes,
            mempool_tx_count,
            mempool_usage_bytes,
        } = n;
        NodeSummary {
            user_agent,
            data_dir,
            startup_time,
            network: NetworkInfo::from(&network),
            connections_in,
            connections_out,
            local_addresses,
            tip_height,
            tip_time,
            tip_hash,
            best_chainlock: best_chainlock.map(Into::into),
            masternodes: masternodes.map(Into::into),
            evonodes: evonodes.map(Into::into),
            mempool_tx_count,
            mempool_usage_bytes,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum WarningCodeName {
    UncleanShutdown,
    SyncStalled,
    ClockSkew,
    PlatformContextUnavailable,
    PrereleaseBuild,
}

mirror_enum!(WarningCode => WarningCodeName {
    UncleanShutdown, SyncStalled, ClockSkew, PlatformContextUnavailable, PrereleaseBuild
});

/// A node warning for the alert banner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct NodeWarning {
    pub code: WarningCodeName,
    /// Diagnostic text for logs only.
    pub detail: String,
}

impl From<EngineWarning> for NodeWarning {
    fn from(w: EngineWarning) -> Self {
        let EngineWarning { code, detail } = w;
        NodeWarning {
            code: code.into(),
            detail,
        }
    }
}

/// Open wallets whose history starts before this install's block data:
/// their earlier payments are not shown until "Reset chain data and
/// resync".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct WalletHistoryGap {
    /// The height the stored block data starts at.
    pub start_height: u32,
    /// The wallets whose history starts below it.
    pub wallet_ids: Vec<String>,
}

impl From<HistoryGap> for WalletHistoryGap {
    fn from(g: HistoryGap) -> Self {
        let HistoryGap {
            start_height,
            wallets,
        } = g;
        WalletHistoryGap {
            start_height,
            wallet_ids: wallets.iter().map(ToString::to_string).collect(),
        }
    }
}

/// The running rescan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct RescanStatus {
    pub from_height: u32,
    /// The lowest filter checkpoint among the wallets still rescanning.
    pub current_height: Option<u32>,
    pub target_height: Option<u32>,
    /// UNIX seconds.
    pub started_at: u64,
    /// Lower-case hex ids of the wallets still rescanning because an older
    /// version scanned them: the first open after an update replays each
    /// once from its birth.
    pub upgrade_wallets: Vec<String>,
}

impl From<RescanProgress> for RescanStatus {
    fn from(p: RescanProgress) -> Self {
        let RescanProgress {
            from_height,
            current_height,
            target_height,
            started_at,
            upgrade_wallets,
        } = p;
        RescanStatus {
            from_height,
            current_height,
            target_height,
            started_at,
            upgrade_wallets: upgrade_wallets.iter().map(ToString::to_string).collect(),
        }
    }
}

/// SPV as the window sees it; `starting` covers the Platform bring-up and
/// dash-spv's own start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum SpvStateName {
    Stopped,
    Starting,
    Running,
}

mirror_enum!(SpvState => SpvStateName { Stopped, Starting, Running });

/// Whether a payment that waits for Dash on its way can start now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum PaymentSyncName {
    Ready,
    Starting,
    /// It looks through the stored blocks first, which can take minutes.
    Checking,
    Stopped,
    /// The wallet is scanned again, which can take hours: nothing of it is
    /// spent until then.
    Rescanning,
    /// The user stopped a rescan part way: it has to run again first.
    RescanInterrupted,
    /// Coins a chain reorganization gave back are held until a rescan.
    RescanFirst,
    /// A phone's sync waits for Wi-Fi, or is about to.
    OnHold,
}
mirror_enum!(PaymentSync => PaymentSyncName {
    Ready, Starting, Checking, Stopped, Rescanning, RescanInterrupted, RescanFirst, OnHold,
});

/// SPV as a command sees it. The engine's build has not finished: `starting`,
/// without waiting. A failed build is that error. Otherwise the session's state.
pub(crate) async fn spv_state_of(state: &AppState) -> Result<SpvStateName, AppError> {
    use crate::state::EngineBuildView;

    match state.engine.build_view() {
        EngineBuildView::Pending => Ok(SpvStateName::Starting),
        EngineBuildView::Failed(err) => Err(err),
        EngineBuildView::Ready => Ok(state.session().await?.spv_state()?.into()),
    }
}

/// The outcome of a wallet's DashPay bring-up.
/// One wallet's last DashPay bring-up.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DashPayStartupInfo {
    pub startup: StartupStatus,
    /// The wallet has no keys, so DashPay is read-only for it.
    pub read_only: bool,
    /// Base58 id of the identity the bring-up knew, if any.
    pub identity: Option<String>,
    /// Contact-account builds still queued for an unlock or the DIP-15 rescan.
    pub contact_accounts_pending: u32,
    pub identity_scan_incomplete: bool,
    /// UNIX seconds the bring-up ended.
    pub finished_at: Option<u64>,
}

impl From<DashPayStartup> for DashPayStartupInfo {
    fn from(s: DashPayStartup) -> Self {
        let DashPayStartup {
            startup,
            read_only,
            identity,
            contact_accounts_pending,
            identity_scan_incomplete,
            finished_at,
        } = s;
        DashPayStartupInfo {
            startup: startup.into(),
            read_only,
            identity,
            contact_accounts_pending,
            identity_scan_incomplete,
            finished_at,
        }
    }
}

/// How the window paces the Platform loops.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PlatformPacing {
    /// A window is visible: `dashpay_sync` every 15 s; hidden, every 60 s.
    pub window_visible: bool,
    /// A watched DPNS contest ends within the hour: its watch polls every
    /// minute instead of every 10.
    pub contest_ending_soon: bool,
}

impl From<PlatformPacing> for PlatformCadence {
    fn from(p: PlatformPacing) -> Self {
        let PlatformPacing {
            window_visible,
            contest_ending_soon,
        } = p;
        PlatformCadence {
            window_visible,
            contest_ending_soon: Some(contest_ending_soon),
        }
    }
}

impl From<PlatformCadence> for PlatformPacing {
    fn from(c: PlatformCadence) -> Self {
        let PlatformCadence {
            window_visible,
            contest_ending_soon,
        } = c;
        PlatformPacing {
            window_visible,
            contest_ending_soon: contest_ending_soon.unwrap_or(false),
        }
    }
}

/// What a proof-verified fetch of the DPNS system contract showed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PlatformReachability {
    /// Base58 id of the DPNS contract.
    pub dpns_contract_id: String,
    pub dpns_contract_version: u32,
    /// Base58 owner identity of the contract.
    pub dpns_contract_owner: String,
    /// The protocol version the SDK settled on.
    pub protocol_version: u32,
}

impl From<PlatformStatus> for PlatformReachability {
    fn from(s: PlatformStatus) -> Self {
        let PlatformStatus {
            dpns_contract_id,
            dpns_contract_version,
            dpns_contract_owner,
            protocol_version,
        } = s;
        PlatformReachability {
            dpns_contract_id,
            dpns_contract_version,
            dpns_contract_owner,
            protocol_version,
        }
    }
}

/// Whether the sync is off until the phone's connection charges for nothing.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SyncWait {
    /// Of two answers the one with the higher number is the newer.
    #[ts(type = "number")]
    pub number: u64,
    pub waits: bool,
    /// It waits although its download had begun: Wi-Fi went away.
    pub paused: bool,
    /// It will wait, once a payment or another step on its way has ended.
    pub waits_later: bool,
}

impl From<Shown> for SyncWait {
    fn from(s: Shown) -> Self {
        Self {
            number: s.number,
            waits: s.waits,
            paused: s.paused,
            waits_later: s.waits_later,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum WifiAnswer {
    Wait,
    DownloadNow,
}

impl From<WifiAnswer> for Choice {
    fn from(answer: WifiAnswer) -> Self {
        match answer {
            WifiAnswer::Wait => Self::Wait,
            WifiAnswer::DownloadNow => Self::Now,
        }
    }
}

/// Resets `session`'s chain data; its sync is off.
pub(crate) async fn reset_chain_data_of(session: &Arc<NetworkSession>) -> Result<(), AppError> {
    match session.reset_chain_data().await {
        Err(EngineError::CoinJoin(CoinJoinFailure::MixingActive)) => {
            Err(crate::api::network::mixing_busy_error())
        }
        r => Ok(r?),
    }
}

commands! {
    /// Raw sync state of the active network; the renderer derives the percentage.
    #[facade("NetworkSession::sync_snapshot")]
    fn sync_status(state) -> SyncStatus {
        Ok(state.session().await?.sync_snapshot()?.into())
    }

    /// Connected SPV peers (empty while SPV is stopped).
    #[facade("NetworkSession::peers")]
    fn peers(state) -> Vec<PeerSummary> {
        let peers = state.session().await?.peers()?;
        Ok(peers.into_iter().map(Into::into).collect())
    }

    /// "Change peers": restarts the SPV client, which drops every connection
    /// and dials again. With configured peers only, the same ones are dialled.
    #[facade("NetworkSession::rotate_peers")]
    fn rotate_peers(state) -> () {
        Ok(state.session().await?.rotate_peers().await?)
    }

    /// Schedules a compact-filter rescan of every wallet of the network.
    /// Returns once scheduled; progress arrives as `sync` events. It goes on
    /// after a restart, and the wallets' Dash is held until it is through.
    /// `answer`: to "Wait for Wi-Fi?", where it has blocks downloaded.
    #[facade("NetworkSession::rescan")]
    fn rescan(state, from: RescanStart, answer: Option<WifiAnswer>) -> () {
        let session = state.session().await?;
        let rescan = async { Ok(session.rescan(from.into()).await?) };
        state.sync.downloading(answer.map(Into::into), false, rescan).await
    }

    /// The running rescan, `null` when none runs.
    #[facade("NetworkSession::rescan_progress")]
    fn rescan_progress(state) -> Option<RescanStatus> {
        Ok(state.session().await?.rescan_progress()?.map(Into::into))
    }

    /// dash-qt `abortrescan`: stops the running rescan where it is; the
    /// wallets keep what was found. `false` when no rescan ran.
    #[facade("NetworkSession::cancel_rescan")]
    fn cancel_rescan(state) -> bool {
        Ok(state.session().await?.cancel_rescan().await?)
    }

    /// dash-qt Tools, Information.
    #[facade("NetworkSession::node_info")]
    fn node_info(state) -> NodeSummary {
        Ok(state.session().await?.node_info()?.into())
    }

    /// Node warnings for the alert banner, most severe first.
    #[facade("NetworkSession::warnings")]
    fn warnings(state) -> Vec<NodeWarning> {
        let warnings = state.session().await?.warnings()?;
        Ok(warnings.into_iter().map(Into::into).collect())
    }

    /// The open wallets whose history starts before this install's block
    /// data, for the notice on Home; `null` when there are none.
    #[facade("NetworkSession::history_gap")]
    fn history_gap(state) -> Option<WalletHistoryGap> {
        // Read before the session: a wait shows before its stop has happened.
        let waits = state.sync.shown().waits;
        Ok(state.session().await?.history_gap(waits).await?.map(Into::into))
    }

    /// "Rebuild index": stops SPV, deletes its chain data, keeps wallets,
    /// vault and app data, and has SPV sync headers again and rescan each
    /// wallet from its birth height. SPV goes on as before whether the reset succeeds
    /// or not; a download that waits for Wi-Fi goes on waiting. Refused with
    /// `app.network_busy` while mixing, as a network switch is, and with
    /// `coinjoin.inputs_held` while a signed round's inputs are held.
    #[facade("NetworkSession::reset_chain_data")]
    fn reset_chain_data(state, answer: Option<WifiAnswer>) -> () {
        state.session().await?;
        state.sync.reset(answer.map(Into::into)).await
    }

    /// Edits a wallet's birth height. Lower than its filter checkpoint: a
    /// rescan of the wallet from `height` is scheduled. Above the known
    /// tip: `height_out_of_range`. `answer`: to "Wait for Wi-Fi?", if a phone
    /// asked, as in `resetChainData`.
    #[facade("NetworkSession::set_birth_height")]
    fn set_birth_height(state, wallet_id: String, height: u32, answer: Option<WifiAnswer>) -> () {
        let id = parse_wallet_id(&wallet_id)?;
        let session = state.session().await?;
        let set = async { Ok(session.set_birth_height(id, height).await?) };
        state.sync.downloading(answer.map(Into::into), false, set).await
    }

    /// Starts SPV. Returns once the start is scheduled: the wallets'
    /// DashPay bring-up runs first, `spvState` is `starting` meanwhile and
    /// `spvStateChanged` reports the start. Idempotent while starting or
    /// running. A download that waits for Wi-Fi goes on waiting.
    #[facade("NetworkSession::start_spv")]
    fn start_spv(state) -> () {
        let network = state.session().await?.network().dir_name();
        state.sync.settled(state.sync.ask(&network)).await
    }

    /// Whether the sync waits for Wi-Fi. Read again on `ShellEvent::SyncWait`.
    /// A computer's never does.
    #[facade()]
    fn sync_wait(state) -> SyncWait {
        Ok(state.sync.shown().into())
    }

    /// The answer to "Wait for Wi-Fi?", kept until the download it is given for
    /// is through, after a restart too. `for_import`: given before an import,
    /// which must begin only once this has returned; `wifi_import_ended` takes
    /// the number that is returned. An answer that can't be kept is an error
    /// and changes nothing.
    #[facade("NetworkSession::wallet_load_states")]
    fn answer_wifi(state, answer: WifiAnswer, for_import: bool) -> u32 {
        let network = state.window_network().dir_name();
        // Wallets that can't be read would each look like the import's.
        let wallets = match state.session_for_lock().filter(|_| for_import) {
            Some(session) => {
                let stored = session.wallet_load_states()?;
                Some(stored.iter().map(|w| w.wallet_id.to_string()).collect())
            }
            None => for_import.then(Vec::new),
        };
        let number = (state.sync.answer(&network, answer.into(), wallets)).map_err(EngineError::from)?;
        Ok(u32::try_from(number).unwrap_or(u32::MAX))
    }

    /// The import that `answer_wifi` was told of has ended. `failed`: it added
    /// no wallet, so the answer goes and the one before it holds again. An
    /// answer given meanwhile stays.
    #[facade()]
    fn wifi_import_ended(state, answer: u32, failed: bool) -> () {
        let network = state.window_network().dir_name();
        Ok((state.sync.import_ended(&network, answer.into(), failed)).map_err(EngineError::from)?)
    }

    /// Stops SPV: cancels a bring-up still running, quiesces the Platform
    /// loops, then stops dash-spv. Idempotent.
    #[facade("NetworkSession::stop_spv")]
    fn stop_spv(state) -> () {
        state.session().await?;
        state.sync.settled(state.sync.stop()).await
    }

    /// Whether a payment of the wallet that waits for Dash on its way to the
    /// Dash wallet can start now.
    #[facade("NetworkSession::payment_sync")]
    fn payment_sync(state, wallet_id: String) -> PaymentSyncName {
        let wallet = parse_wallet_id(&wallet_id)?;
        Ok(state.session().await?.payment_sync(wallet).await?.into())
    }

    /// Whether SPV is starting or running (`spvState` tells which).
    #[facade("NetworkSession::spv_running")]
    fn spv_running(state) -> bool {
        Ok(state.session().await?.spv_running()?)
    }

    /// SPV's state, `starting` included.
    #[facade("NetworkSession::spv_state")]
    fn spv_state(state) -> SpvStateName {
        spv_state_of(&state).await
    }

    /// A wallet's last DashPay bring-up (`notRun` before the first one).
    #[facade("NetworkSession::dashpay_startup")]
    fn dashpay_startup(state, wallet_id: String) -> DashPayStartupInfo {
        let id = parse_wallet_id(&wallet_id)?;
        Ok(state.session().await?.dashpay_startup(&id)?.into())
    }

    /// Runs a DashPay pass now, in the background (Contacts or the bell
    /// opened, after an unlock, after a DashPay write). Nothing runs while
    /// SPV is stopped; a pass in flight is not repeated.
    #[facade("NetworkSession::dashpay_sync_soon")]
    fn dashpay_sync_soon(state) -> () {
        Ok(state.session().await?.dashpay_sync_soon()?)
    }

    #[facade("NetworkSession::shielded_receive_check")]
    fn shielded_receive_check(state) -> () {
        Ok(state.session().await?.shielded_receive_check()?)
    }

    /// The Platform sync loops this session runs.
    #[facade("NetworkSession::platform_loops")]
    fn platform_loops(state) -> Vec<SyncLoopStatus> {
        let loops = state.session().await?.platform_loops()?;
        Ok(loops.into_iter().map(Into::into).collect())
    }

    /// Paces the Platform loops by window visibility and watched contests.
    /// A window becoming visible also runs a DashPay pass at once.
    #[facade("NetworkSession::set_platform_cadence")]
    fn set_platform_cadence(state, cadence: PlatformPacing) -> () {
        Ok(state.session().await?.set_platform_cadence(cadence.into())?)
    }

    /// One proof-verified fetch of the DPNS system contract: DAPI, TLS, the
    /// quorum keys and proof verification end to end. Needs SPV running
    /// (`spv_not_running` at once) and waits for its masternode sync, up to
    /// two minutes.
    #[facade("NetworkSession::platform_status")]
    fn platform_status(state) -> PlatformReachability {
        Ok(state.session().await?.platform_status().await?.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rescan_start_is_a_tagged_enum() {
        let height: RescanStart = serde_json::from_str(r#"{"kind":"height","height":42}"#).unwrap();
        assert_eq!(RescanFrom::from(height), RescanFrom::Height(42));
        let birth: RescanStart = serde_json::from_str(r#"{"kind":"walletBirth"}"#).unwrap();
        assert_eq!(RescanFrom::from(birth), RescanFrom::WalletBirth);
        let genesis: RescanStart = serde_json::from_str(r#"{"kind":"genesis"}"#).unwrap();
        assert_eq!(RescanFrom::from(genesis), RescanFrom::Genesis);
        assert_eq!(
            serde_json::to_string(&RescanStart::from(RescanFrom::Height(7))).unwrap(),
            r#"{"kind":"height","height":7}"#
        );
        assert!(serde_json::from_str::<RescanStart>(r#"{"kind":"height"}"#).is_err());
    }

    #[test]
    fn the_cadence_crosses_in_camel_case_both_ways() {
        let pacing: PlatformPacing =
            serde_json::from_str(r#"{"windowVisible":false,"contestEndingSoon":true}"#).unwrap();
        let cadence = PlatformCadence::from(pacing);
        assert!(!cadence.window_visible && cadence.contest_ending_soon == Some(true));
        assert_eq!(PlatformPacing::from(cadence), pacing);
    }

    #[test]
    fn a_loop_and_a_startup_status_name_themselves_in_camel_case() {
        let l = SyncLoopStatus::from(dw_engine::SyncLoopStatus {
            sync_loop: dw_engine::platform::SyncLoop::DashPaySync,
            running: true,
            last_run_at: Some(5),
            next_run_at: None,
        });
        let json = serde_json::to_value(&l).unwrap();
        assert_eq!(json["syncLoop"], "dashPaySync");
        assert_eq!(json["lastRunAt"], 5);
        let s = DashPayStartupInfo::from(DashPayStartup {
            startup: dw_engine::platform::StartupStatus::PartialAccountsPending,
            read_only: false,
            identity: Some("id".into()),
            contact_accounts_pending: 2,
            identity_scan_incomplete: true,
            finished_at: None,
        });
        let json = serde_json::to_value(&s).unwrap();
        assert_eq!(json["startup"], "partialAccountsPending");
        assert_eq!(json["contactAccountsPending"], 2);
    }

    #[test]
    fn spv_states_mirror_the_engine() {
        assert_eq!(SpvStateName::from(SpvState::Starting), SpvStateName::Starting);
        assert_eq!(
            serde_json::to_string(&SpvStateName::Running).unwrap(),
            r#""running""#
        );
    }
}
