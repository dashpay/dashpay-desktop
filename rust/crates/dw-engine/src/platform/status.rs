//! Platform reachability check (`dwcli platform-status`): one proof-verified
//! fetch of the DPNS system contract. It exercises DAPI, TLS (including a
//! custom CA), the quorum context and proof verification end to end, with no
//! wallet or identity involved. Its proof verifies only with a quorum key
//! SPV verified, so it needs SPV running and waits for this run's masternode
//! sync, up to [`MASTERNODE_SYNC_WAIT`].

use std::sync::Arc;
use std::time::Duration;

use dash_sdk::platform::Fetch;
use dpp::data_contract::accessors::v0::DataContractV0Getters;
use dpp::platform_value::string_encoding::Encoding;
use dpp::prelude::DataContract;
use dpp::system_data_contracts::SystemDataContract;

use crate::{EngineError, NetworkSession};

/// How long the check waits for SPV's masternode sync.
const MASTERNODE_SYNC_WAIT: Duration = Duration::from_secs(120);

/// What the DPNS fetch proved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlatformStatus {
    /// Base58 id of the DPNS contract.
    pub dpns_contract_id: String,
    /// The contract's own version counter.
    pub dpns_contract_version: u32,
    /// Base58 owner identity of the contract.
    pub dpns_contract_owner: String,
    /// Protocol version the SDK settled on after the fetch (it starts at what
    /// mainnet and testnet run, the library's floor elsewhere, or
    /// `initial_protocol_version`, and ratchets up).
    pub protocol_version: u32,
}

impl NetworkSession {
    /// Fetches the DPNS data contract with proof verification. Runs on the
    /// engine runtime, so proof descent gets its 8 MiB stack whatever thread
    /// the caller polls from. With SPV not running it fails at once
    /// (`spv_not_running`); otherwise it first waits for this run's
    /// masternode sync, up to [`MASTERNODE_SYNC_WAIT`].
    pub async fn platform_status(self: &Arc<Self>) -> Result<PlatformStatus, EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            if this.trust.requires_spv() {
                if this.trust.spv_running() && !this.spv_config()?.enable_masternodes {
                    return Err(EngineError::Spv(
                        "SPV keeps no masternode list on this network, so no proof verifies \
                         (on regtest, set DWD_REGTEST_MASTERNODES=1)"
                            .into(),
                    ));
                }
                this.trust.wait_synced(MASTERNODE_SYNC_WAIT).await?;
            }
            let sdk = this.manager()?.sdk_arc();
            let id = SystemDataContract::DPNS.id();
            let contract = DataContract::fetch(&sdk, id).await?.ok_or_else(|| {
                EngineError::Sdk(format!(
                    "the DPNS contract {} was not found",
                    id.to_string(Encoding::Base58)
                ))
            })?;
            Ok(PlatformStatus {
                dpns_contract_id: contract.id().to_string(Encoding::Base58),
                dpns_contract_version: contract.version(),
                dpns_contract_owner: contract.owner_id().to_string(Encoding::Base58),
                protocol_version: sdk.protocol_version_number(),
            })
        })
        .await
    }
}
