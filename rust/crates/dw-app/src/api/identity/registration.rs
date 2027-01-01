//! Registration: quote, the persisted state machine, resume, discard and
//! stranded asset locks.

use dw_engine::platform as engine;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::flows::GrantRequest;
use super::unfinished::{LockKind, TransfersReport};
use crate::dto::mirror_enum;
use crate::dto::platform::ShieldedCheckName;

/// What to register. Passed to the quote and to the start alike.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct RegistrationRequest {
    #[serde(default)]
    #[ts(optional, as = "Option<bool>")]
    pub identity_only: bool,
    pub label: String,
    /// A non-contested name registered next to a contested `label`.
    pub temporary_label: Option<String>,
    pub funding: RegistrationFunding,
    pub initial_profile: Option<InitialProfile>,
}

impl From<RegistrationRequest> for engine::RegistrationRequest {
    fn from(r: RegistrationRequest) -> Self {
        let RegistrationRequest {
            identity_only,
            label,
            temporary_label,
            funding,
            initial_profile,
        } = r;
        engine::RegistrationRequest {
            identity_only,
            label,
            temporary_label,
            funding: funding.into(),
            initial_profile: initial_profile.map(Into::into),
        }
    }
}

/// The profile entered at the draft. `avatarCandidate` names a candidate
/// whose URL is set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct InitialProfile {
    pub display_name: Option<String>,
    pub public_message: Option<String>,
    pub avatar_candidate: Option<String>,
}

impl From<InitialProfile> for engine::InitialProfile {
    fn from(p: InitialProfile) -> Self {
        let InitialProfile {
            display_name,
            public_message,
            avatar_candidate,
        } = p;
        engine::InitialProfile {
            display_name,
            public_message,
            avatar_candidate,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum RegistrationFunding {
    CoreBalance,
    /// A `stashInvitation` id. `request_inviter: false` skips the contact
    /// request to the inviter (DP5-03 D7).
    Invitation {
        link_id: String,
        request_inviter: bool,
    },
    ExistingIdentity {
        identity: String,
    },
    /// Developer builds only. `key` is a `prepareFaucetLock` key id and
    /// `proof` the hex `assetLockProof` the faucet returned for its public key.
    FaucetAssetLock {
        key: String,
        proof: String,
    },
    /// From the Shielded balance: `denomination`, in credits, is the quote's
    /// `readiness.denomination` (the quote ignores it).
    Shielded {
        #[ts(type = "string")]
        #[serde(with = "crate::dto::credits")]
        denomination: u64,
    },
    /// From the Platform balance: the quote's `platform.fundingCredits` and
    /// `platform.feeReserveCredits`, passed back as shown.
    PlatformAddresses {
        #[ts(type = "string")]
        #[serde(with = "crate::dto::credits")]
        funding_credits: u64,
        #[ts(type = "string")]
        #[serde(with = "crate::dto::credits")]
        fee_reserve_credits: u64,
    },
}

impl From<RegistrationFunding> for engine::RegistrationFunding {
    fn from(f: RegistrationFunding) -> Self {
        match f {
            RegistrationFunding::CoreBalance => engine::RegistrationFunding::CoreBalance,
            RegistrationFunding::Invitation {
                link_id,
                request_inviter,
            } => engine::RegistrationFunding::Invitation {
                link_id,
                request_inviter,
            },
            RegistrationFunding::ExistingIdentity { identity } => {
                engine::RegistrationFunding::ExistingIdentity { identity }
            }
            RegistrationFunding::FaucetAssetLock { key, proof } => {
                engine::RegistrationFunding::FaucetAssetLock { key, proof }
            }
            RegistrationFunding::Shielded { denomination } => {
                engine::RegistrationFunding::Shielded { denomination }
            }
            RegistrationFunding::PlatformAddresses {
                funding_credits,
                fee_reserve_credits,
            } => engine::RegistrationFunding::PlatformAddresses {
                funding_credits,
                fee_reserve_credits,
            },
        }
    }
}

/// An asset-lock key the engine derived for the faucet's
/// `POST /api/asset-lock-proof`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct FaucetLockKey {
    pub key: String,
    /// The compressed secp256k1 public key, 66 hex characters.
    pub public_key: String,
}

impl From<engine::FaucetLockKey> for FaucetLockKey {
    fn from(k: engine::FaucetLockKey) -> Self {
        let engine::FaucetLockKey { key, public_key } = k;
        FaucetLockKey { key, public_key }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct RegistrationQuote {
    pub contested: bool,
    /// Duffs locked into the asset lock.
    pub lock_duffs: u64,
    pub fee_duffs: u64,
    /// `lockDuffs + feeDuffs`: what the grant must cover.
    pub total_duffs: u64,
    /// Credits the identity keeps after the name and profile.
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub remaining_credits: u64,
    /// What the registration's Platform writes take: the names and the
    /// profile (and, funded from the Dash wallet or an invitation, the
    /// identity create and the inviter's contact request). A Platform- or
    /// Shielded-funded identity pays them out of its funding.
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub writes_credits: u64,
    /// What the funding can spend now (the set the start checks the total
    /// against); 0 for funding that is not the Core balance.
    pub available_duffs: u64,
    /// The payment would spend more coins than it may: the start refuses it.
    pub too_many_coins: bool,
    /// The grant to ask for: from the Platform or Shielded balance, the
    /// funding alone (`platform.debitCredits`, the denomination), which
    /// pays the names and the profile too.
    pub grant: GrantRequest,
    /// Shielded funding only: whether the Shielded balance can pay now.
    pub readiness: Option<ShieldedReadiness>,
    /// Platform funding only: what the Platform balance pays.
    pub platform: Option<PlatformRegistrationQuote>,
}

/// What a registration from the Platform balance takes, in credits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PlatformRegistrationQuote {
    /// What the identity receives, exactly.
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub funding_credits: u64,
    /// The network fee's estimate (dpp's minimum).
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub fee_credits: u64,
    /// The most the fee can take, shown as "up to": a bound on the fee
    /// Platform meters for this create.
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub fee_reserve_credits: u64,
    /// The funding and `feeReserveCredits`: the grant's cap, shown as
    /// "Total, up to".
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub debit_credits: u64,
}

impl From<engine::PlatformRegistrationQuote> for PlatformRegistrationQuote {
    fn from(q: engine::PlatformRegistrationQuote) -> Self {
        let engine::PlatformRegistrationQuote {
            funding_credits,
            fee_credits,
            fee_reserve_credits,
            debit_credits,
        } = q;
        PlatformRegistrationQuote {
            funding_credits,
            fee_credits,
            fee_reserve_credits,
            debit_credits,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ShieldedReadiness {
    /// What the registration spends, in credits; `null` while no member of
    /// the network's set fits.
    #[ts(type = "string | null")]
    #[serde(with = "crate::dto::credits::option")]
    pub denomination: Option<u64>,
    /// Every check, in the order the start refuses them.
    pub checks: Vec<ShieldedCheckState>,
    /// While `rested` is not ready: when it will be (unix seconds).
    pub ready_at: Option<u64>,
    /// The shielded pool's note count, proved; `null` while unknown.
    pub pool_notes: Option<u64>,
    /// The count Platform requires before a payment may leave the pool.
    pub pool_required: u64,
    /// What returns to this wallet's Shielded balance after the create, in
    /// credits; `null` while the notes cannot pay.
    #[ts(type = "string | null")]
    #[serde(with = "crate::dto::credits::option")]
    pub change: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ShieldedCheckState {
    pub check: ShieldedCheckName,
    pub ready: bool,
}

impl From<engine::ShieldedReadiness> for ShieldedReadiness {
    fn from(r: engine::ShieldedReadiness) -> Self {
        let engine::ShieldedReadiness {
            denomination,
            checks,
            ready_at,
            pool_notes,
            pool_required,
            change,
        } = r;
        ShieldedReadiness {
            denomination,
            checks: (checks.into_iter())
                .map(|c| ShieldedCheckState {
                    check: c.check.into(),
                    ready: c.ready,
                })
                .collect(),
            ready_at,
            pool_notes,
            pool_required,
            change,
        }
    }
}

impl From<engine::RegistrationQuote> for RegistrationQuote {
    fn from(q: engine::RegistrationQuote) -> Self {
        let engine::RegistrationQuote {
            contested,
            lock_duffs,
            fee_duffs,
            total_duffs,
            remaining_credits,
            writes_credits,
            available_duffs,
            too_many_coins,
            grant,
            readiness,
            platform,
        } = q;
        RegistrationQuote {
            contested,
            lock_duffs,
            fee_duffs,
            total_duffs,
            remaining_credits,
            writes_credits,
            available_duffs,
            too_many_coins,
            grant: grant.into(),
            readiness: readiness.map(Into::into),
            platform: platform.map(Into::into),
        }
    }
}

/// The registration state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum RegistrationPhaseName {
    Draft,
    KeysPrepared,
    FundingSent,
    ProofWaiting,
    IdentityRegistered,
    NameRequested,
    NameRegistered,
    Contested,
    ProfileCreated,
    Done,
    Failed,
}

mirror_enum!(engine::RegistrationPhase => RegistrationPhaseName {
    Draft, KeysPrepared, FundingSent, ProofWaiting, IdentityRegistered, NameRequested,
    NameRegistered, Contested, ProfileCreated, Done, Failed
});

/// What a parked or slow registration waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum RegistrationWaitName {
    /// Parked keyless: "Unlock to finish". The resume needs a grant.
    Unlock,
    /// The grant died or its budget ran short: "Confirm to finish". The
    /// resume needs a grant.
    Authorize,
    Sync,
    InstantSend,
    ChainLock,
    Network,
    /// A funding call may have sent a lock this device cannot name: the
    /// flow waits until the lock is tracked or the funding is resolved
    /// unsent.
    FundingUnknown,
    /// A lock only wedged funding steps contest holds the flow's index:
    /// "Finish transfers" recovers it.
    NeedsFinish,
    /// SPV has synced, but the wallet's DashPay startup has not answered
    /// which identity indexes the seed uses: "Waiting for DashPay to
    /// start". The engine runs it again meanwhile.
    Startup,
    /// A registration paid from the Platform balance may still go through
    /// and nothing proves it did yet: the next check settles it ("Check
    /// again").
    PaymentUnknown,
    /// A registration paid from the Platform balance did not go through in
    /// time and still may: "Move to Dash wallet" frees the balance, and a
    /// resume tries it once more.
    PaymentHeld,
}

mirror_enum!(engine::RegistrationWait => RegistrationWaitName {
    Unlock, Authorize, Sync, InstantSend, ChainLock, Network, FundingUnknown, NeedsFinish, Startup,
    PaymentUnknown, PaymentHeld
});

/// Why a registration is `failed`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct RegistrationFailure {
    /// The phase the flow stopped in.
    pub phase: RegistrationPhaseName,
    pub code: String,
    pub retryable: bool,
    /// `needed` and `available` of a `*_insufficient*` code, as decimal
    /// strings in that code's unit: duffs for `registration.funding_insufficient`,
    /// credits for `platform.insufficient_credits`.
    #[ts(type = "string | null")]
    #[serde(with = "crate::dto::credits::option")]
    pub needed: Option<u64>,
    #[ts(type = "string | null")]
    #[serde(with = "crate::dto::credits::option")]
    pub available: Option<u64>,
    #[ts(type = "string | null")]
    #[ts(optional)]
    #[serde(with = "crate::dto::credits::option")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub held: Option<u64>,
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub held_reason: Option<String>,
}

impl From<engine::RegistrationFailure> for RegistrationFailure {
    fn from(f: engine::RegistrationFailure) -> Self {
        let engine::RegistrationFailure {
            phase,
            code,
            retryable,
            needed,
            available,
            held,
            held_reason,
        } = f;
        RegistrationFailure {
            phase: phase.into(),
            code,
            retryable,
            needed,
            available,
            held,
            held_reason: held_reason.map(|r| r.as_str().to_owned()),
        }
    }
}

/// One persisted registration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct RegistrationStatus {
    #[ts(optional, as = "Option<bool>")]
    pub identity_only: bool,
    pub draft: String,
    pub phase: RegistrationPhaseName,
    pub label: String,
    pub temporary_label: Option<String>,
    pub identity: Option<String>,
    pub txid: Option<String>,
    /// `resumeRegistration` needs a grant exactly when this is `unlock` or
    /// `authorize`.
    pub waiting: Option<RegistrationWaitName>,
    /// A lease holds a key for this flow ("Lock to cancel").
    pub holds_key: bool,
    /// A driver runs the flow now, and `waiting` is what it waits for;
    /// otherwise nothing moves the row until `resumeRegistration`.
    pub running: bool,
    /// A funding of the flow has committed and is not definitely unsent.
    pub funds_committed: bool,
    /// While `phase` is `contested`.
    pub contest_ends_at: Option<u64>,
    pub failure: Option<RegistrationFailure>,
    /// The code the name step ended with when the identity was registered
    /// but its name was not (`name.taken`, …): the flow still ends `done`,
    /// and the identity claims a name with `registerName`.
    pub name_failure: Option<String>,
    /// The same for the initial profile, which `updateProfile` publishes.
    pub profile_failure: Option<String>,
    /// `registered` or the error code of the temporary name attempt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub temporary_name_outcome: Option<String>,
    /// Set on an invitation claim's row.
    pub invitation: Option<RegistrationInvitation>,
    /// A row funded from the Platform addresses: like a claim's, its resume
    /// takes the grant `registrationResumeGrant` sizes.
    pub from_platform: bool,
    /// A row funded from the Shielded balance.
    pub from_shielded: bool,
    pub created_at: u64,
    pub updated_at: u64,
}

/// What a claim row records about its invitation (DP5-03 D8).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct RegistrationInvitation {
    /// The stash id; it no longer opens once the identity is registered.
    pub link_id: String,
    /// The identity the contact request goes to; `None` when the link named
    /// no inviter or the user opted out.
    pub inviter: Option<String>,
    /// The code the request to the inviter was refused with for good; the
    /// row still ends `done`.
    pub request_failure: Option<String>,
}

impl From<engine::RegistrationInvitation> for RegistrationInvitation {
    fn from(i: engine::RegistrationInvitation) -> Self {
        let engine::RegistrationInvitation {
            link_id,
            inviter,
            request_failure,
        } = i;
        RegistrationInvitation {
            link_id,
            inviter,
            request_failure,
        }
    }
}

impl From<engine::RegistrationStatus> for RegistrationStatus {
    fn from(s: engine::RegistrationStatus) -> Self {
        let engine::RegistrationStatus {
            identity_only,
            draft,
            phase,
            label,
            temporary_label,
            identity,
            txid,
            waiting,
            holds_key,
            running,
            funds_committed,
            contest_ends_at,
            failure,
            name_failure,
            profile_failure,
            temporary_name_outcome,
            invitation,
            from_platform,
            from_shielded,
            created_at,
            updated_at,
        } = s;
        RegistrationStatus {
            identity_only,
            draft,
            phase: phase.into(),
            label,
            temporary_label,
            identity,
            txid,
            waiting: waiting.map(Into::into),
            holds_key,
            running,
            funds_committed,
            contest_ends_at,
            failure: failure.map(Into::into),
            name_failure,
            profile_failure,
            temporary_name_outcome,
            invitation: invitation.map(Into::into),
            from_platform,
            from_shielded,
            created_at,
            updated_at,
        }
    }
}

/// Tools ▸ Repair "Finish transfers". The totals count the unfinished
/// transfers too; `byKind` has one row per kind that had any.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct FinishReport {
    pub resumed: u32,
    pub completed: u32,
    pub still_pending: u32,
    /// Transfers Platform reported already used for their exact output
    /// (unproved; Core → Platform address locks, and restored Core →
    /// Shielded ones): taken as finished elsewhere, no longer listed, not
    /// settled.
    pub already_used: u32,
    pub by_kind: Vec<TransfersReport>,
    /// Kinds whose transfers could not be read: none of theirs is counted.
    pub unread: Vec<LockKind>,
}

impl From<engine::FinishReport> for FinishReport {
    fn from(r: engine::FinishReport) -> Self {
        let engine::FinishReport {
            resumed,
            completed,
            still_pending,
            already_used,
            by_kind,
            unread,
        } = r;
        FinishReport {
            resumed,
            completed,
            still_pending,
            already_used,
            by_kind: by_kind.into_iter().map(Into::into).collect(),
            unread: unread.into_iter().map(Into::into).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_parse_with_a_tagged_funding() {
        let r: RegistrationRequest = serde_json::from_str(
            r#"{"label":"alice","temporaryLabel":null,
                "funding":{"kind":"invitation","linkId":"abc","requestInviter":false},
                "initialProfile":{"displayName":"Alice","publicMessage":null,"avatarCandidate":null}}"#,
        )
        .unwrap();
        let e = engine::RegistrationRequest::from(r);
        assert_eq!(
            e.funding,
            engine::RegistrationFunding::Invitation {
                link_id: "abc".into(),
                request_inviter: false,
            }
        );
        assert_eq!(
            e.initial_profile.unwrap().display_name.as_deref(),
            Some("Alice")
        );
        let f: RegistrationFunding = serde_json::from_str(r#"{"kind":"coreBalance"}"#).unwrap();
        assert_eq!(
            engine::RegistrationFunding::from(f),
            engine::RegistrationFunding::CoreBalance
        );
    }

    #[test]
    fn shielded_funding_and_readiness_carry_credits_as_strings() {
        let f: RegistrationFunding =
            serde_json::from_str(r#"{"kind":"shielded","denomination":"3000000000"}"#).unwrap();
        assert_eq!(
            engine::RegistrationFunding::from(f),
            engine::RegistrationFunding::Shielded {
                denomination: 3_000_000_000
            }
        );
        let r = ShieldedReadiness::from(engine::ShieldedReadiness {
            denomination: Some(3_000_000_000),
            checks: vec![engine::ShieldedCheckState {
                check: engine::ShieldedCheck::NoUnsettledSpend,
                ready: false,
            }],
            ready_at: Some(7),
            pool_notes: Some(12),
            pool_required: 250,
            change: Some(7_000_000_000),
        });
        assert_eq!(
            serde_json::to_value(&r).unwrap(),
            serde_json::json!({
                "denomination": "3000000000",
                "checks": [{"check": "noUnsettledSpend", "ready": false}],
                "readyAt": 7,
                "poolNotes": 12,
                "poolRequired": 250,
                "change": "7000000000",
            })
        );
    }

    #[test]
    fn platform_funding_and_its_quote_carry_credits_as_strings() {
        let f: RegistrationFunding = serde_json::from_str(
            r#"{"kind":"platformAddresses","fundingCredits":"25000000","feeReserveCredits":"64500000"}"#,
        )
        .unwrap();
        assert_eq!(
            engine::RegistrationFunding::from(f),
            engine::RegistrationFunding::PlatformAddresses {
                funding_credits: 25_000_000,
                fee_reserve_credits: 64_500_000,
            }
        );
        let q = PlatformRegistrationQuote::from(engine::PlatformRegistrationQuote {
            funding_credits: 25_000_000,
            fee_credits: 21_500_000,
            fee_reserve_credits: 64_500_000,
            debit_credits: 89_500_000,
        });
        assert_eq!(
            serde_json::to_value(&q).unwrap(),
            serde_json::json!({
                "fundingCredits": "25000000",
                "feeCredits": "21500000",
                "feeReserveCredits": "64500000",
                "debitCredits": "89500000",
            })
        );
    }

    #[test]
    fn a_failure_carries_its_figures_as_strings() {
        let f = RegistrationFailure::from(engine::RegistrationFailure {
            phase: engine::RegistrationPhase::FundingSent,
            code: "platform.insufficient_credits".into(),
            retryable: false,
            needed: Some(u64::MAX),
            available: None,
            held: None,
            held_reason: None,
        });
        assert_eq!(
            serde_json::to_value(&f).unwrap(),
            serde_json::json!({
                "phase": "fundingSent",
                "code": "platform.insufficient_credits",
                "retryable": false,
                "needed": "18446744073709551615",
                "available": null,
            })
        );
    }

    #[test]
    fn waits_are_camel_case() {
        let w = RegistrationWaitName::from(engine::RegistrationWait::InstantSend);
        assert_eq!(serde_json::to_string(&w).unwrap(), r#""instantSend""#);
    }
}
