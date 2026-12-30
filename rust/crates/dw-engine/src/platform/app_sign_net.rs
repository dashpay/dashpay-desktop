//! What `dashpay://sign` asks of Platform, behind a seam (as
//! `app_connect_net.rs`): [`SdkSign`] asks the SDK with proofs; unit tests
//! script a fake [`SignNet`]. Not part of the facade.

use std::collections::BTreeMap;
use std::future::Future;
use std::sync::Arc;

use dash_context_provider::ContextProvider;
use dash_sdk::platform::fetch_current_no_parameters::FetchCurrent;
use dash_sdk::platform::transition::broadcast::BroadcastStateTransition;
use dash_sdk::platform::{DocumentQuery, Fetch};
use dpp::block::extended_epoch_info::ExtendedEpochInfo;
use dpp::block::extended_epoch_info::v0::ExtendedEpochInfoV0Getters;
use dpp::consensus::ConsensusError;
use dpp::consensus::basic::BasicError;
use dpp::consensus::state::state_error::StateError;
use dpp::data_contract::DataContract;
use dpp::document::Document;
use dpp::identity::Identity;
use dpp::prelude::Identifier;
use dpp::serialization::PlatformDeserializableTrusted;
use dpp::state_transition::StateTransition;
use dpp::state_transition::proof_result::StateTransitionProofResult;

use super::errors::PlatformError;

/// Outcome of broadcasting a signed `StateTransition`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SignBroadcastError {
    /// Nonce or revision is stale: Platform refused it, and the app must
    /// rebuild the transition (`ac=stale`).
    Stale,
    /// Identity lacks credits to pay for the transition.
    InsufficientCredits { needed: u64, available: u64 },
    /// Platform rejected the transition for a non-stale consensus rule
    /// (`ac=failed`).
    Rejected,
    /// Network / timeout / unconfirmed error: the exact signed bytes may be
    /// re-broadcast idempotently.
    Retryable(PlatformError),
}

pub(crate) trait SignNet: Send + Sync {
    /// The current epoch's protocol version, proved.
    fn protocol_version(&self) -> impl Future<Output = Result<u32, PlatformError>> + Send;

    /// The identity with its disabled keys, proved block time (ms), and
    /// proved block height.
    fn identity(
        &self,
        id: Identifier,
    ) -> impl Future<Output = Result<(Option<Identity>, u64, u64), PlatformError>> + Send;

    /// Fetches a `DataContract` by id (for Batch security level resolution
    /// and token / display enrichment).
    fn data_contract(
        &self,
        id: Identifier,
    ) -> impl Future<Output = Result<Option<DataContract>, PlatformError>> + Send;

    /// The document `id` of `contract`'s type `doc_type` as Platform holds it
    /// now, to say what an action on it does.
    fn document(
        &self,
        contract: &DataContract,
        doc_type: &str,
        id: Identifier,
    ) -> impl Future<Output = Result<Option<Document>, PlatformError>> + Send;

    /// Hands the proved contracts a transition names to the SDK's context
    /// provider before its broadcast: the broadcast's proof of a document or
    /// token batch is verified against them, and the provider otherwise holds
    /// only the DPNS, DashPay and Withdrawals contracts.
    fn register_contracts(&self, _contracts: &BTreeMap<Identifier, DataContract>) {}

    /// The wallet's wall clock in Unix seconds; `None` if before the epoch.
    fn wallet_now_secs(&self) -> Option<u64> {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .map(|d| d.as_secs())
    }

    /// Broadcasts the already-signed serialized state transition bytes and
    /// waits for proof confirmation.
    fn broadcast_signed(
        &self,
        owner: Identifier,
        signed_bytes: &[u8],
    ) -> impl Future<Output = Result<(), SignBroadcastError>> + Send;

    /// Probes Platform for a proof of the already-signed state transition
    /// without broadcasting it again (used when retrying an ambiguous
    /// broadcast that Platform now refuses with a stale/rejected error).
    fn wait_signed(
        &self,
        owner: Identifier,
        signed_bytes: &[u8],
    ) -> impl Future<Output = Result<(), SignBroadcastError>> + Send;
}

pub(crate) struct SdkSign(pub(crate) Arc<dash_sdk::Sdk>);

fn classify_consensus_error(cause: &ConsensusError) -> SignBroadcastError {
    match cause {
        ConsensusError::StateError(
            StateError::InvalidIdentityNonceError(_)
            | StateError::InvalidIdentityRevisionError(_)
            | StateError::InvalidDocumentRevisionError(_)
            | StateError::DocumentTimestampWindowViolationError(_)
            | StateError::AddressInvalidNonceError(_),
        )
        | ConsensusError::BasicError(BasicError::NonceOutOfBoundsError(_)) => {
            SignBroadcastError::Stale
        }
        ConsensusError::StateError(StateError::IdentityInsufficientBalanceError(bal)) => {
            SignBroadcastError::InsufficientCredits {
                needed: bal.required_balance(),
                available: bal.balance(),
            }
        }
        _ => {
            tracing::info!(error = %cause, "dashpay://sign broadcast rejected by Platform");
            SignBroadcastError::Rejected
        }
    }
}

/// Classifies an SDK broadcast error for `dashpay://sign` (DIP "Transition
/// Signing" #7 & "Status Codes").
pub(crate) fn classify_broadcast_error(err: dash_sdk::Error) -> SignBroadcastError {
    let mut inner = &err;
    while let dash_sdk::Error::NoAvailableAddressesToRetry(last) = inner {
        inner = last.as_ref();
    }
    match inner {
        dash_sdk::Error::Protocol(dpp::ProtocolError::ConsensusError(cause)) => {
            classify_consensus_error(cause)
        }
        dash_sdk::Error::StateTransitionBroadcastError(ste) => {
            if let Some(cause) = &ste.cause {
                classify_consensus_error(cause)
            } else {
                tracing::info!(
                    code = ste.code,
                    "dashpay://sign broadcast error without cause"
                );
                SignBroadcastError::Rejected
            }
        }
        _ => {
            tracing::warn!(error = ?err, "dashpay://sign broadcast error");
            SignBroadcastError::Retryable(PlatformError::from(err))
        }
    }
}

impl SignNet for SdkSign {
    async fn protocol_version(&self) -> Result<u32, PlatformError> {
        let epoch = ExtendedEpochInfo::fetch_current(&self.0).await?;
        Ok(epoch.protocol_version())
    }

    async fn identity(
        &self,
        id: Identifier,
    ) -> Result<(Option<Identity>, u64, u64), PlatformError> {
        let (identity, metadata) = Identity::fetch_with_metadata(&self.0, id, None).await?;
        Ok((identity, metadata.time_ms, metadata.height))
    }

    async fn data_contract(&self, id: Identifier) -> Result<Option<DataContract>, PlatformError> {
        Ok(DataContract::fetch(&self.0, id).await?)
    }

    async fn document(
        &self,
        contract: &DataContract,
        doc_type: &str,
        id: Identifier,
    ) -> Result<Option<Document>, PlatformError> {
        // A type the contract lacks names no document.
        let Ok(query) = DocumentQuery::new(Arc::new(contract.clone()), doc_type) else {
            return Ok(None);
        };
        Ok(Document::fetch(&self.0, query.with_document_id(&id)).await?)
    }

    fn register_contracts(&self, contracts: &BTreeMap<Identifier, DataContract>) {
        if let Some(provider) = self.0.context_provider() {
            for contract in contracts.values() {
                provider.register_data_contract(Arc::new(contract.clone()));
            }
        }
    }

    async fn broadcast_signed(
        &self,
        owner: Identifier,
        signed_bytes: &[u8],
    ) -> Result<(), SignBroadcastError> {
        let transition =
            StateTransition::deserialize_from_bytes_trusted(signed_bytes).map_err(|e| {
                SignBroadcastError::Retryable(PlatformError::Internal {
                    detail: format!("deserialize signed transition: {e}"),
                })
            })?;
        // Use `broadcast_and_wait_for_affected_state` because balance-transfer
        // transition families (IdentityCreditTransfer, IdentityCreditWithdrawal,
        // IdentityCreditTransferToAddresses) return verified `AffectedState`
        // proofs while other families return `ExecutionProved`, and this API
        // accepts both.
        let result = transition
            .broadcast_and_wait_for_affected_state::<StateTransitionProofResult>(&self.0, None)
            .await;
        // Refresh the SDK's cached identity nonce so subsequent wallet writes
        // stay in sync with Platform.
        self.0.refresh_identity_nonce(&owner).await;
        let _ = self.0.get_identity_nonce(owner, false, None).await;
        result.map(|_| ()).map_err(classify_broadcast_error)
    }

    async fn wait_signed(
        &self,
        owner: Identifier,
        signed_bytes: &[u8],
    ) -> Result<(), SignBroadcastError> {
        let transition =
            StateTransition::deserialize_from_bytes_trusted(signed_bytes).map_err(|e| {
                SignBroadcastError::Retryable(PlatformError::Internal {
                    detail: format!("deserialize signed transition: {e}"),
                })
            })?;
        let result = transition
            .wait_for_affected_state::<StateTransitionProofResult>(&self.0, None)
            .await;
        self.0.refresh_identity_nonce(&owner).await;
        let _ = self.0.get_identity_nonce(owner, false, None).await;
        result.map(|_| ()).map_err(classify_broadcast_error)
    }
}

#[cfg(test)]
pub(super) mod tests {
    use dpp::consensus::state::identity::invalid_identity_contract_nonce_error::InvalidIdentityNonceError;
    use dpp::identity::identity_nonce::MergeIdentityNonceResult;

    use super::*;

    #[derive(Clone, Default)]
    pub(crate) struct Recording(Arc<std::sync::Mutex<Vec<Identifier>>>);

    impl ContextProvider for Recording {
        fn get_data_contract(
            &self,
            _id: &Identifier,
            _platform_version: &dpp::version::PlatformVersion,
        ) -> Result<Option<Arc<DataContract>>, dash_context_provider::ContextProviderError>
        {
            Ok(None)
        }

        fn register_data_contract(&self, contract: Arc<DataContract>) {
            use dpp::data_contract::accessors::v0::DataContractV0Getters;
            self.0.lock().unwrap().push(contract.id());
        }

        fn get_token_configuration(
            &self,
            _token_id: &Identifier,
        ) -> Result<
            Option<dpp::data_contract::TokenConfiguration>,
            dash_context_provider::ContextProviderError,
        > {
            Ok(None)
        }

        fn get_quorum_public_key(
            &self,
            _quorum_type: u32,
            _quorum_hash: [u8; 32],
            _core_chain_locked_height: u32,
        ) -> Result<[u8; 48], dash_context_provider::ContextProviderError> {
            Ok([0; 48])
        }

        fn get_platform_activation_height(
            &self,
        ) -> Result<dpp::prelude::CoreBlockHeight, dash_context_provider::ContextProviderError>
        {
            Ok(1)
        }
    }

    #[test]
    fn registers_the_transition_contracts_with_the_sdk_context_provider() {
        use dpp::data_contract::accessors::v0::DataContractV0Getters;
        let charters = dpp::system_data_contracts::load_system_data_contract(
            dpp::system_data_contracts::SystemDataContract::ModerationCharters,
            dpp::version::PlatformVersion::latest(),
        )
        .unwrap();
        let recording = Recording::default();
        let sdk = dash_sdk::SdkBuilder::new_mock()
            .with_context_provider(recording.clone())
            .build()
            .unwrap();
        SdkSign(Arc::new(sdk))
            .register_contracts(&BTreeMap::from([(charters.id(), charters.clone())]));
        assert_eq!(*recording.0.lock().unwrap(), vec![charters.id()]);
    }

    #[test]
    fn classifies_checktx_and_delivertx_nonce_errors_as_stale() {
        let nonce_err = ConsensusError::StateError(StateError::InvalidIdentityNonceError(
            InvalidIdentityNonceError::new(
                Identifier::from([1u8; 32]),
                Some(4),
                4,
                MergeIdentityNonceResult::NonceAlreadyPresentInPast(4),
            ),
        ));
        let checktx = dash_sdk::Error::Protocol(dpp::ProtocolError::ConsensusError(Box::new(
            nonce_err.clone(),
        )));
        assert_eq!(classify_broadcast_error(checktx), SignBroadcastError::Stale);

        let wrapped = dash_sdk::Error::NoAvailableAddressesToRetry(Box::new(
            dash_sdk::Error::StateTransitionBroadcastError(
                dash_sdk::error::StateTransitionBroadcastError {
                    receipt: None,
                    state_around_block: None,
                    code: 40204,
                    message: "stale".into(),
                    cause: Some(nonce_err),
                },
            ),
        ));
        assert_eq!(classify_broadcast_error(wrapped), SignBroadcastError::Stale);
    }
}
