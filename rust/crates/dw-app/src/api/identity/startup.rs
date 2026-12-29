//! DashPay status, bring-up outcome and sync loops.

use dw_engine::platform as engine;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::dto::mirror_enum;
use crate::dto::platform::{StartupStatus, SyncLoopStatus};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum NoIdentityReason {
    /// The wallet has no keys (DashPay is read-only).
    WatchOnly,
    /// Core or masternode sync has not finished.
    WaitingForSync,
}

mirror_enum!(engine::NoIdentityReason => NoIdentityReason { WatchOnly, WaitingForSync });

/// A username still being voted on; `endsAt` is `null` while its end is not read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct OpenContest {
    pub label: String,
    pub ends_at: Option<u64>,
}

impl From<engine::OpenContest> for OpenContest {
    fn from(c: engine::OpenContest) -> Self {
        let engine::OpenContest { label, ends_at } = c;
        OpenContest { label, ends_at }
    }
}

/// The banner state shared by the Home card, the identity chip and the
/// Contacts empty state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum DashPayStatus {
    /// No identity yet. `reason` is why joining is not offered now; `null`
    /// means the user can join.
    NoIdentity { reason: Option<NoIdentityReason> },
    /// A registration flow is running; `draft` is its id.
    Registering { draft: String },
    /// The main identity's username is in a contest. `others`: its further
    /// open contests, if it asked for several names.
    ContestPending {
        identity: String,
        label: String,
        ends_at: Option<u64>,
        vote_poll_ms: Option<u64>,
        others: Vec<OpenContest>,
    },
    /// `main` is the main identity.
    Ready { main: String },
    /// The bring-up did not settle.
    StartupIncomplete { startup: StartupStatus },
}

impl From<engine::DashPayStatus> for DashPayStatus {
    fn from(s: engine::DashPayStatus) -> Self {
        use engine::DashPayStatus as E;
        match s {
            E::NoIdentity { reason } => DashPayStatus::NoIdentity {
                reason: reason.map(Into::into),
            },
            E::Registering { draft } => DashPayStatus::Registering { draft },
            E::ContestPending {
                identity,
                label,
                ends_at,
                vote_poll_ms,
                others,
            } => DashPayStatus::ContestPending {
                identity,
                label,
                ends_at,
                vote_poll_ms,
                others: others.into_iter().map(Into::into).collect(),
            },
            E::Ready { main } => DashPayStatus::Ready { main },
            E::StartupIncomplete { startup } => DashPayStatus::StartupIncomplete {
                startup: startup.into(),
            },
        }
    }
}

/// Where Platform proofs get their quorum keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum QuorumSource {
    /// dash-spv's masternode state.
    Spv,
    /// The trusted service, before masternode sync; results are unverified.
    TrustedFallback,
    /// The trusted service only.
    Trusted,
}

mirror_enum!(engine::QuorumSource => QuorumSource { Spv, TrustedFallback, Trusted });

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SyncPassReport {
    pub started_at: u64,
    pub finished_at: u64,
    pub new_requests: u32,
    pub new_contacts: u32,
    pub new_payments: u32,
    /// The error code of a failed pass.
    pub failure_code: Option<String>,
}

impl From<engine::SyncPassReport> for SyncPassReport {
    fn from(r: engine::SyncPassReport) -> Self {
        let engine::SyncPassReport {
            started_at,
            finished_at,
            new_requests,
            new_contacts,
            new_payments,
            failure_code,
        } = r;
        SyncPassReport {
            started_at,
            finished_at,
            new_requests,
            new_contacts,
            new_payments,
            failure_code,
        }
    }
}

/// Tools ▸ Information's DashPay card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DashPaySyncStatus {
    pub startup: StartupStatus,
    pub last_pass: Option<SyncPassReport>,
    /// Contact accounts still to be built. The session goes on building them
    /// while the vault is unlocked.
    pub pending_contact_crypto: u32,
    /// The last try at them, or at the pass that finds them, got nowhere, or
    /// none came for ten minutes. The session tries again by itself.
    pub contacts_paused: bool,
    pub loops: Vec<SyncLoopStatus>,
    pub quorum_source: QuorumSource,
    /// The session runs with Platform (not `--no-platform`): without it no
    /// bring-up or pass runs, and none is waited on.
    pub platform_enabled: bool,
    /// The wallet's last Platform-address pass of this session.
    pub addresses: AddressSync,
}

/// A wallet's Platform-address pass, as the status bar waits on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum AddressSync {
    /// No pass has run for the wallet yet this session.
    Pending,
    /// Its last pass failed; the next one tries again.
    Failed,
    Done,
}

mirror_enum!(engine::AddressSync => AddressSync { Pending, Failed, Done });

impl From<engine::DashPaySyncStatus> for DashPaySyncStatus {
    fn from(s: engine::DashPaySyncStatus) -> Self {
        let engine::DashPaySyncStatus {
            startup,
            last_pass,
            pending_contact_crypto,
            contacts_paused,
            loops,
            quorum_source,
            platform_enabled,
            addresses,
        } = s;
        DashPaySyncStatus {
            startup: startup.into(),
            last_pass: last_pass.map(Into::into),
            pending_contact_crypto,
            contacts_paused,
            loops: loops.into_iter().map(Into::into).collect(),
            quorum_source: quorum_source.into(),
            platform_enabled,
            addresses: addresses.into(),
        }
    }
}

/// Platform protocol compatibility of the open network.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ProtocolCompatibility {
    /// Active Platform protocol version from the latest proved epoch read;
    /// `null` until Platform has answered, or when Platform is off.
    pub network_version: Option<u32>,
    /// Highest Platform protocol version this build supports.
    pub supported_version: u32,
}

impl From<engine::ProtocolCompatibility> for ProtocolCompatibility {
    fn from(c: engine::ProtocolCompatibility) -> Self {
        let engine::ProtocolCompatibility {
            network_version,
            supported_version,
        } = c;
        ProtocolCompatibility {
            network_version,
            supported_version,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_is_tagged_in_camel_case() {
        let s = DashPayStatus::from(engine::DashPayStatus::ContestPending {
            identity: "id".into(),
            label: "alice".into(),
            ends_at: Some(9),
            vote_poll_ms: Some(5_400_000),
            others: vec![engine::OpenContest {
                label: "bob".into(),
                ends_at: None,
            }],
        });
        assert_eq!(
            serde_json::to_value(s).unwrap(),
            serde_json::json!({
                "kind": "contestPending", "identity": "id", "label": "alice", "endsAt": 9, "votePollMs": 5_400_000,
                "others": [{"label": "bob", "endsAt": null}]
            })
        );
        let s = DashPayStatus::from(engine::DashPayStatus::StartupIncomplete {
            startup: engine::StartupStatus::SeedBindingUnverified,
        });
        assert_eq!(
            serde_json::to_value(s).unwrap(),
            serde_json::json!({"kind": "startupIncomplete", "startup": "seedBindingUnverified"})
        );
    }
}
