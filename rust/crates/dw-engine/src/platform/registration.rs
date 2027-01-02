//! Registration: quote, the persisted state machine (§3.4), resume, discard
//! and stranded asset locks (DP1-02).

use std::collections::{BTreeSet, HashSet};
use std::future::Future;
use std::sync::Arc;

use dashcore::OutPoint;
use dpp::platform_value::string_encoding::Encoding;
use dpp::prelude::Identifier;
use dpp::shielded::compute_shielded_identity_create_fee;
use dpp::version::PlatformVersion;
use dw_appdb::{ContestWatch, NewRegistration, RegistrationChange, RegistrationRow};
use dw_vault::{GrantKind, GrantPurpose};
use platform_wallet::wallet::shielded::ShieldedNote;
use platform_wallet::wallet::shielded::note_selection::{
    select_notes, select_notes_for_denomination,
};
use serde::{Deserialize, Serialize};

use super::contest_watch::watch_of;
use super::dashpay::DashPay;
use super::errors::{IdentityError, InvitationError, NameError, PlatformError, RegistrationError};
use super::flows::{BudgetPurpose, FlowKind, GrantRequest, LeaseStateView};
use super::invitations::InvitationStatus;
use super::keys_policy::registration_specs;
use super::lease::{Lease, LeaseError};
use super::names::valid_label;
use super::registration_flow::{self as flow, PwLib, RegistrationLib};
use super::registration_ledger::{Ledger, Owner, Standing};
use super::registration_look::{self, Look};
use super::registration_platform;
use super::registration_rows::{Decoded, Funding, Phase, PlatformPlan, ProfileRecord};
use super::registration_shielded;
use super::restored_locks::Restored;
use super::shielded::SHIELDED_ACTIVATION_VERSION;
use super::shielded_bound;
use super::shielded_pool::MIN_ACTIONS;
use super::unfinished::{LockKindId, TransfersReport};
use crate::session::Manager;
use crate::{EngineError, NetworkSession, PlatformChange, WalletId};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistrationRequest {
    #[serde(default)]
    pub identity_only: bool,
    pub label: String,
    pub temporary_label: Option<String>,
    pub funding: RegistrationFunding,
    pub initial_profile: Option<InitialProfile>,
}

/// The profile entered at Draft. Kept in `dp_registration.initial_profile`
/// until `ProfileCreated`, across restarts and restores.
/// `avatar_candidate` must name a candidate whose `url` is set (a `Url` or
/// `Gravatar` source, or a file after `upload_avatar`); the engine stores its
/// URL, hash and fingerprint, never the candidate id, and never uploads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InitialProfile {
    pub display_name: Option<String>,
    pub public_message: Option<String>,
    pub avatar_candidate: Option<String>,
}

/// Persisted as `dp_registration.funding` in DP1-02's versioned encoding
/// (§3.4), never in this type's serde form.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RegistrationFunding {
    CoreBalance,
    /// A `stash_invitation` id. `request_inviter`: send the inviter a
    /// contact request once the identity exists (DP5-03 D7); `false`
    /// asks no one.
    Invitation {
        link_id: String,
        request_inviter: bool,
    },
    /// The id goes to the row's `identity` column.
    ExistingIdentity {
        identity: String,
    },
    /// Developer builds only. `key` is a `prepare_faucet_lock` key id and
    /// `proof` the hex `assetLockProof` the faucet returned for its public
    /// key. The engine re-derives the private key; nothing secret crosses
    /// the facade.
    FaucetAssetLock {
        key: String,
        proof: String,
    },
    /// Paid from the shielded pool (C-funding F11–F17). `denomination`, in
    /// credits, is the quote's `readiness.denomination`: the quote ignores
    /// it, and the start refuses another (`registration.quote_changed`).
    Shielded {
        denomination: u64,
    },
    /// Paid from the wallet's Platform addresses (C-funding F4, F8–F10):
    /// the quote's `platform.funding_credits` and
    /// `platform.fee_reserve_credits`; the start refuses others
    /// (`registration.quote_changed`).
    PlatformAddresses {
        funding_credits: u64,
        fee_reserve_credits: u64,
    },
}

/// What a registration from the Platform addresses takes (C-funding F9).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformRegistrationQuote {
    /// What the identity receives, exactly.
    pub funding_credits: u64,
    /// dpp's minimum fee for the create.
    pub fee_credits: u64,
    /// The most the create's fee can take, shown as "Platform fee, up to":
    /// a bound on the fee Platform meters for these inputs and keys
    /// (#2276).
    pub fee_reserve_credits: u64,
    /// `funding_credits + fee_reserve_credits`, shown as "Total, up to":
    /// the grant's cap. The names and the profile are paid by the new
    /// identity out of the funding, so the grant adds nothing for them.
    pub debit_credits: u64,
}

/// Whether the Shielded balance can pay a registration now (C-funding F16).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShieldedReadiness {
    /// The member of the protocol version's denomination set the
    /// registration spends, in credits; `None` while none fits (F14).
    pub denomination: Option<u64>,
    /// Every check, in the order the start refuses them.
    pub checks: Vec<ShieldedCheckState>,
    /// While `Rested` is not ready: when it will be, unix seconds.
    pub ready_at: Option<u64>,
    /// Platform's shielded note count, proved; `None` while unknown.
    pub pool_notes: Option<u64>,
    /// The count Platform requires before a create may leave the pool.
    pub pool_required: u64,
    /// What the create's notes hold above the denomination, in credits:
    /// the library pays it back to the wallet's own default shielded
    /// address. `None` while the notes cannot pay the denomination.
    pub change: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShieldedCheckState {
    pub check: ShieldedCheck,
    pub ready: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShieldedCheck {
    /// The network's protocol version takes shielded transitions.
    PoolActive,
    /// Platform runs in this build and session.
    FeatureOn,
    /// A member of the version's set covers the fee, the name and profile.
    Denomination,
    /// The notes cover the denomination.
    Balance,
    /// No spend of the wallet is unrecorded or unresolved.
    NoUnsettledSpend,
    /// The note tree is scanned.
    Synced,
    /// 3 hours since the latest incoming shielded activity (F17).
    Rested,
    /// The shielded pool holds the notes Platform requires before a create
    /// may leave it; an unknown count passes.
    PoolSize,
}

/// An asset-lock key the engine derived for the faucet's
/// `POST /api/asset-lock-proof`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FaucetLockKey {
    pub key: String,
    /// The compressed secp256k1 public key, 66 hex characters.
    pub public_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistrationQuote {
    pub contested: bool,
    /// Duffs locked into the asset lock (an invitation's: the inviter's).
    pub lock_duffs: u64,
    pub fee_duffs: u64,
    /// `lock_duffs + fee_duffs` of the wallet's coins: what the grant must
    /// cover. 0 for an invitation, whose lock the inviter paid.
    pub total_duffs: u64,
    /// Credits the identity keeps after the name and profile.
    pub remaining_credits: u64,
    /// What the registration's Platform writes take: the names and the
    /// profile, and, funded from the Core balance or an invitation, the
    /// identity create and the inviter's contact request. A Platform- or
    /// Shielded-funded identity pays them out of its funding (#2276).
    pub writes_credits: u64,
    /// What the funding can spend now: the funding account's auto-selectable
    /// coins, the set `start_registration` checks `total_duffs` against
    /// (`registration.funding_insufficient`). 0 for funding that is not the
    /// Core balance.
    pub available_duffs: u64,
    /// The lock would spend more coins than it may: `start_registration`
    /// refuses it. The grant stands for finishing a lock already sent.
    pub too_many_coins: bool,
    /// The grant to ask for: `max_duffs` covers `total_duffs` (one duff
    /// more for a lock, which the identity step's proof signer needs left
    /// once the funding charged the total), and `max_credits` the identity
    /// creation, name and profile; from the Platform addresses or the
    /// Shielded balance, the funding alone, which pays them (#2276).
    pub grant: GrantRequest,
    /// `Shielded` funding only.
    pub readiness: Option<ShieldedReadiness>,
    /// `PlatformAddresses` funding only.
    pub platform: Option<PlatformRegistrationQuote>,
}

/// One `dp_registration` row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistrationStatus {
    pub draft: String,
    pub identity_only: bool,
    pub phase: RegistrationPhase,
    pub label: String,
    pub temporary_label: Option<String>,
    pub identity: Option<String>,
    pub txid: Option<String>,
    /// What a parked or slow flow waits for; `None` while it runs or after
    /// it ends. `resume_registration` needs a grant exactly when this is
    /// `Unlock` or `Authorize`.
    pub waiting: Option<RegistrationWait>,
    /// A lease holds a key for this flow ("Registration in progress — Lock
    /// to cancel").
    pub holds_key: bool,
    /// A driver runs the flow now (its task, or "Finish transfers"), and
    /// `waiting` is what that run waits for. Otherwise nothing moves the
    /// row until `resume_registration` claims it, and `waiting` is what the
    /// resumed run would wait for first (DP1-09 D26).
    pub running: bool,
    /// True once a funding of the flow has committed and is not definitely
    /// unsent (E0-04 §16.5, copied in the contract's §4.1). A live `Unsent`
    /// entry is not committed. "Funds committed — finishing".
    pub funds_committed: bool,
    /// While `phase` is `Contested`.
    pub contest_ends_at: Option<u64>,
    /// Set when `phase` is `Failed`.
    pub failure: Option<RegistrationFailure>,
    /// The code the name step ended with when the identity was registered
    /// but its name was not (`name.taken`, `name.contest_open`, …): the
    /// flow still ends `Done`, and the identity claims a name with
    /// `register_name`.
    pub name_failure: Option<String>,
    /// The same for the initial profile, which `update_profile` publishes.
    pub profile_failure: Option<String>,
    /// `registered` or the error code of the temporary name attempt.
    pub temporary_name_outcome: Option<String>,
    /// Set for a row funded by an invitation (DP5-03 D8).
    pub invitation: Option<RegistrationInvitation>,
    /// A row funded from the Platform addresses: its resume takes the grant
    /// `registration_resume_grant` sizes, as a claim's does.
    pub from_platform: bool,
    /// A row funded from the Shielded balance (C-funding F11): its wait
    /// `payment_unknown` is the shielded create's, settled by the journal.
    pub from_shielded: bool,
    pub created_at: u64,
    pub updated_at: u64,
}

/// What an invitation-funded row says of its claim (DP5-03 D8).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistrationInvitation {
    /// The stash id the claim was started with; the link itself is gone
    /// once the identity is recorded.
    pub link_id: String,
    /// The identity the claim sends a contact request to; `None` when the
    /// link names no inviter or the request was declined at the start.
    pub inviter: Option<String>,
    /// On a `Done` row, the code the request to the inviter was refused
    /// with for good (DP5-02 D15).
    pub request_failure: Option<String>,
}

/// The §3.4 state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegistrationPhase {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegistrationWait {
    /// Parked keyless: "Unlock to finish". The resume needs a grant.
    Unlock,
    /// The vault is unlocked but the flow's grant died (an unlock, a scope
    /// or a passphrase change) or its budget ran short: "Confirm to
    /// finish". The resume needs a grant.
    Authorize,
    /// Held until SPV has synced: "Waiting for the network to sync".
    Sync,
    InstantSend,
    ChainLock,
    /// Platform or the peers are unreachable; retried on reconnect.
    Network,
    /// A funding call of the flow may have sent a lock this device cannot
    /// name (its signed record was lost): the flow waits until the lock is
    /// tracked or the funding is resolved unsent (DP1-02 §8, Q4).
    FundingUnknown,
    /// What holds the flow's index is a lock only wedged funding steps
    /// contest (DEC-198 am.1): "Finish transfers" recovers it, and the flow
    /// then funds at its own index.
    NeedsFinish,
    /// SPV has synced, but the wallet's DashPay bring-up has not answered
    /// which identity indexes the seed uses (§3.4 Restore rule 1): "Waiting
    /// for DashPay to start". A run waiting here has the bring-up run again,
    /// on a backoff.
    Startup,
    /// A Platform-funded create may still execute and no proof says it did
    /// (C-funding F7): the next proved read settles it; "Check again".
    PaymentUnknown,
    /// A Platform-funded create failed by height and may still execute
    /// (F22): "Move to Dash wallet" frees its addresses; a resume signs it
    /// once more.
    PaymentHeld,
}

/// Why a flow is `Failed`, with the parameters its code carries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistrationFailure {
    /// The phase the flow stopped in.
    pub phase: RegistrationPhase,
    pub code: String,
    pub retryable: bool,
    /// `needed` and `available` of a `*_insufficient*` code.
    pub needed: Option<u64>,
    pub available: Option<u64>,
    /// Amount held back and its primary reason for a funding shortfall.
    pub held: Option<u64>,
    pub held_reason: Option<super::credits::MaxHeldReason>,
}

/// Tools ▸ Repair "Finish transfers". The totals count every finish it
/// ran, the unfinished transfers' (§2.14) too.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FinishReport {
    pub resumed: u32,
    pub completed: u32,
    pub still_pending: u32,
    /// Transfers Platform reported already used for their exact output
    /// (unproved; Core → Platform address locks, and restored Core →
    /// Shielded ones): taken as finished elsewhere, no longer listed, not
    /// settled.
    pub already_used: u32,
    /// The unfinished transfers' part, per kind that had any.
    pub by_kind: Vec<TransfersReport>,
    /// The kinds whose unfinished transfers could not be read (the
    /// journal unread, the kind's side not open): none of their locks is
    /// counted, so "nothing pending" is not known for them.
    pub unread: Vec<LockKindId>,
}

impl DashPay {
    pub async fn registration_quote(
        &self,
        req: RegistrationRequest,
    ) -> Result<RegistrationQuote, RegistrationError> {
        let wallet = self.wallet_id;
        self.on_lib(move |session, _, lib| async move {
            quote_and_search(&session, wallet, lib, &req).await
        })
        .await
    }

    pub async fn registration_resume_grant(
        &self,
        draft: String,
    ) -> Result<GrantRequest, RegistrationError> {
        let wallet = self.wallet_id;
        self.on_lib(move |session, _, lib| async move {
            resume_grant(&session, wallet, &*lib, &draft).await
        })
        .await
    }

    pub async fn start_registration(
        &self,
        req: RegistrationRequest,
        grant: String,
    ) -> Result<String, RegistrationError> {
        self.session.refuse_platform_funds(self.wallet_id)?;
        let wallet = self.wallet_id;
        self.on_lib(
            move |session, _, lib| async move { start(&session, wallet, lib, req, grant).await },
        )
        .await
    }

    /// [`Self::start_registration`] past earlier registrations whose
    /// funding is unknown (DEC-197, ownership model §8.1): `past` names
    /// them as `registration.in_progress` does. Call it only after the user
    /// confirmed that each one's payment may still confirm, and that its
    /// funds then show up as a lock the wallet can recover later (DEC-198:
    /// nothing attaches it to its registration). Each must be blocked
    /// only by its unknown funding, SPV caught up, and its funding released
    /// at least an hour ago; anything else still blocks.
    pub async fn start_registration_past_unknown_funding(
        &self,
        req: RegistrationRequest,
        grant: String,
        past: Vec<String>,
    ) -> Result<String, RegistrationError> {
        self.session.refuse_platform_funds(self.wallet_id)?;
        let wallet = self.wallet_id;
        self.on_lib(move |session, _, lib| async move {
            start_past(&session, wallet, lib, req, grant, &past).await
        })
        .await
    }

    pub async fn registrations(&self) -> Result<Vec<RegistrationStatus>, RegistrationError> {
        let wallet = self.wallet_id;
        self.on_lib(move |session, _, lib| async move { statuses(&session, wallet, &*lib).await })
            .await
    }

    pub async fn resume_registration(
        &self,
        draft: String,
        grant: Option<String>,
    ) -> Result<(), RegistrationError> {
        self.session.refuse_platform_funds(self.wallet_id)?;
        let wallet = self.wallet_id;
        self.on_lib(move |session, _, lib| async move {
            resume(&session, wallet, lib, &draft, grant).await
        })
        .await
    }

    pub async fn discard_registration(&self, draft: String) -> Result<(), RegistrationError> {
        let wallet = self.wallet_id;
        self.on_lib(
            move |session, _, lib| async move { discard(&session, wallet, lib, &draft).await },
        )
        .await
    }

    /// Also applies the wallet's proved top-up locks that Platform has not
    /// taken (DP1-06, `topup.rs`), then the unfinished transfers (§2.14),
    /// one at a time.
    pub async fn finish_asset_locks(
        &self,
        grant: String,
    ) -> Result<FinishReport, RegistrationError> {
        let wallet = self.wallet_id;
        // Its shields sign as `resume_shield` does: admitted as a signing
        // call (`on_pool_signing`).
        self.run_lib(true, move |session, _, lib| async move {
            let lease = authority(&session, wallet, &grant, PaidFrom::Other).await?;
            let mut report = finish_under(&session, wallet, &*lib, &lease).await?;
            super::topup::finish(&session, wallet, &*lib, &lease, &mut report).await?;
            super::unfinished::finish_all(&session, wallet, &lease, &mut report).await;
            Ok(report)
        })
        .await
    }

    /// No build is a developer build yet: the faucet stays off (contract
    /// §2.2).
    pub async fn prepare_faucet_lock(
        &self,
        grant: String,
    ) -> Result<FaucetLockKey, RegistrationError> {
        drop(grant);
        Err(faucet_off().into())
    }

    /// Runs `body` on the engine runtime with the wallet's library.
    pub(super) async fn on_lib<T, F, Fut>(&self, body: F) -> Result<T, RegistrationError>
    where
        T: Send + 'static,
        F: FnOnce(Arc<NetworkSession>, Arc<Manager>, Arc<PwLib>) -> Fut + Send + 'static,
        Fut: Future<Output = Result<T, RegistrationError>> + Send + 'static,
    {
        self.run_lib(false, body).await
    }

    /// [`Self::on_lib`]; `signing`: admitted under the session's
    /// `close_preflight` first, as `shielded_pool::on_pool_signing` is, so
    /// an in-app close is refused while it runs.
    pub(super) async fn run_lib<T, F, Fut>(
        &self,
        signing: bool,
        body: F,
    ) -> Result<T, RegistrationError>
    where
        T: Send + 'static,
        F: FnOnce(Arc<NetworkSession>, Arc<Manager>, Arc<PwLib>) -> Fut + Send + 'static,
        Fut: Future<Output = Result<T, RegistrationError>> + Send + 'static,
    {
        let session = Arc::clone(&self.session);
        let wallet_id = self.wallet_id;
        self.session
            .rt
            .spawn(async move {
                if signing {
                    session.refuse_platform_funds(wallet_id)?;
                }
                // Before the session's gate, as `run_on_pool` takes it.
                let _admitted = session
                    .signing_preflight(signing)
                    .await
                    .map_err(PlatformError::from)?;
                let _op = session.enter().await.map_err(PlatformError::from)?;
                let (manager, lib) = PwLib::open(&session, wallet_id).await?;
                body(Arc::clone(&session), manager, Arc::new(lib)).await
            })
            .await
            .map_err(|e| PlatformError::from(EngineError::from(e)))?
    }
}

fn faucet_off() -> PlatformError {
    PlatformError::FeatureOff {
        feature: "faucet".into(),
    }
}

fn invalid(detail: impl Into<String>) -> RegistrationError {
    PlatformError::InvalidArgument {
        detail: detail.into(),
    }
    .into()
}

/// What a request costs, as both the quote and the start compute it.
struct Plan {
    funding: Funding,
    contested: bool,
    /// The temporary name, kept only for a contested label.
    temp_label: Option<String>,
    identity: Option<String>,
    profile: Option<ProfileRecord>,
    lock_duffs: u64,
    fee_duffs: u64,
    /// The coins the lock needs, when those are more than it may spend.
    too_many: Option<usize>,
    /// IdentityCreate (when funded here), the names and the profile.
    credits: u64,
    /// The credits the identity will hold before those writes.
    credits_held: u64,
    available_duffs: u64,
    protected_coins: usize,
    held_duffs: u64,
    held_reason: Option<super::credits::MaxHeldReason>,
    readiness: Option<ShieldedReadiness>,
    platform: Option<PlatformRegistrationQuote>,
}

/// What `req` costs and how it is funded, for the quote and the start.
async fn plan<L: RegistrationLib>(
    lib: &L,
    req: &RegistrationRequest,
) -> Result<Plan, RegistrationError> {
    let contested = if req.identity_only {
        if !req.label.is_empty()
            || req.temporary_label.is_some()
            || req.initial_profile.is_some()
            || !matches!(
                req.funding,
                RegistrationFunding::CoreBalance
                    | RegistrationFunding::PlatformAddresses { .. }
                    | RegistrationFunding::Shielded { .. }
            )
        {
            return Err(invalid(
                "identity-only registration requires wallet funding and no name or profile",
            ));
        }
        false
    } else {
        valid_label(&req.label)?.contested
    };
    let temp_label = match (&req.temporary_label, contested) {
        (Some(temp), true) => {
            let temp_check = valid_label(temp)?;
            if temp_check.contested {
                return Err(invalid("the temporary name must not be contested"));
            }
            Some(temp.clone())
        }
        // Only a contested name waits for a vote.
        _ => None,
    };
    let profile = match &req.initial_profile {
        // DP4-02 seam: `prepare_avatar` resolves a candidate to its URL.
        Some(p) if p.avatar_candidate.is_some() => {
            return Err(invalid("an avatar candidate without a URL"));
        }
        Some(p) => Some(ProfileRecord::without_avatar(p)),
        None => None,
    };
    if let RegistrationFunding::FaucetAssetLock { .. } = &req.funding {
        return Err(faucet_off().into());
    }
    if let RegistrationFunding::PlatformAddresses { .. } = &req.funding {
        registration_platform::require_enabled_lib(lib)?;
    }
    if let RegistrationFunding::Shielded { .. } = &req.funding {
        registration_shielded::require_offered(lib).await?;
    }
    let mut credits = if req.identity_only {
        0
    } else {
        lib.name_credits(&req.label).await?
    };
    if let Some(temp) = &temp_label {
        credits = credits.saturating_add(lib.name_credits(temp).await?);
    }
    if profile.is_some() {
        credits = credits.saturating_add(flow::PROFILE_CREDITS);
    }
    let base = Plan {
        funding: Funding::ExistingIdentity,
        contested,
        temp_label,
        identity: None,
        profile,
        lock_duffs: 0,
        fee_duffs: 0,
        too_many: None,
        credits,
        credits_held: 0,
        available_duffs: 0,
        protected_coins: 0,
        held_duffs: 0,
        held_reason: None,
        readiness: None,
        platform: None,
    };
    match &req.funding {
        RegistrationFunding::CoreBalance => {
            let credits = credits.saturating_add(flow::IDENTITY_CREATE_CREDITS);
            let floor = if contested {
                flow::contested_lock_duffs(lib.platform_version().await)
            } else {
                flow::LOCK_DUFFS
            };
            // A lock always covers what it is meant to pay for.
            let lock_duffs = floor.max(credits.div_ceil(flow::CREDITS_PER_DUFF));
            let spendable = lib.spendable().await?;
            let fee = lib.fee_bound(lock_duffs).await?;
            Ok(Plan {
                funding: Funding::CoreBalance { lock_duffs },
                lock_duffs,
                fee_duffs: fee.duffs,
                too_many: fee.too_many,
                credits,
                credits_held: lock_duffs.saturating_mul(flow::CREDITS_PER_DUFF),
                available_duffs: spendable.duffs,
                protected_coins: spendable.protected,
                held_duffs: spendable.held_duffs,
                held_reason: spendable.held_reason,
                ..base
            })
        }
        RegistrationFunding::ExistingIdentity { identity } => {
            let id = Identifier::from_string(identity, Encoding::Base58)
                .map_err(|_| invalid("identity is not a base58 identifier"))?;
            let identity = flow::b58(&id);
            if !lib.identities().await?.iter().any(|(_, i)| *i == identity) {
                return Err(PlatformError::Identity(IdentityError::NotFound).into());
            }
            let credits_held = lib.credit_balance(&identity).await?.unwrap_or(0);
            if base.temp_label.is_some() && credits_held < base.credits {
                return Err(PlatformError::InsufficientCredits {
                    needed: base.credits,
                    available: credits_held,
                }
                .into());
            }
            Ok(Plan {
                identity: Some(identity),
                credits_held,
                ..base
            })
        }
        RegistrationFunding::Invitation {
            link_id,
            request_inviter,
        } => invitation_plan(lib, link_id, *request_inviter, credits, base).await,
        RegistrationFunding::FaucetAssetLock { .. } => unreachable!("refused above"),
        RegistrationFunding::Shielded { .. } => shielded_plan(lib, base).await,
        RegistrationFunding::PlatformAddresses { .. } => platform_plan(lib, base).await,
    }
}

/// A Platform-funded plan (C-funding F9): the identity receives what its
/// names and profile take, at least dpp's funding minimum; Platform meters
/// the create's fee from the first input, which keeps the reserve for it.
async fn platform_plan<L: RegistrationLib>(lib: &L, base: Plan) -> Result<Plan, RegistrationError> {
    let planned = lib.platform_plan(base.credits).await?;
    let quote = PlatformRegistrationQuote {
        funding_credits: planned.funding_credits,
        fee_credits: planned.fee_credits,
        fee_reserve_credits: planned.fee_reserve_credits,
        debit_credits: planned.debit_credits(),
    };
    Ok(Plan {
        funding: Funding::PlatformAddresses {
            funding_credits: quote.funding_credits,
            fee_reserve_credits: quote.fee_reserve_credits,
            plan: None,
        },
        credits_held: quote.funding_credits,
        platform: Some(quote),
        ..base
    })
}

/// The start of a Platform-funded request, before anything is written:
/// the numbers the quote showed (C-funding F4).
fn platform_start(
    quote: &PlatformRegistrationQuote,
    funding: &RegistrationFunding,
) -> Result<(), RegistrationError> {
    match funding {
        RegistrationFunding::PlatformAddresses {
            funding_credits,
            fee_reserve_credits,
        } if *funding_credits == quote.funding_credits
            && *fee_reserve_credits == quote.fee_reserve_credits =>
        {
            Ok(())
        }
        _ => Err(RegistrationError::QuoteChanged),
    }
}

/// The notes rest this long after the wallet's latest incoming shielded
/// activity before they may fund a registration (C-funding F17).
pub(crate) const SHIELDED_REST_SECS: u64 = 3 * 3600;

/// What a Shielded-funded registration reads of the wallet (C-funding F16).
#[derive(Debug, Clone, Default)]
pub(crate) struct ShieldedFacts {
    pub(crate) platform_enabled: bool,
    /// The account's ledger is established and its note tree scanned.
    pub(crate) synced: bool,
    /// The notes a spend may select.
    pub(crate) notes: Vec<ShieldedNote>,
    /// A spend of the wallet is unrecorded or unresolved, or the dispatch
    /// journal is not read yet.
    pub(crate) unsettled: bool,
    /// The rest clock was read and the wallet's first shielded scan in this
    /// install has completed (`shielded_pool::observe_rest`).
    pub(crate) rest_known: bool,
    /// The newest time of the wallet's unspent own and incoming shielded
    /// notes: when the engine first saw each, or an earlier `created_at`;
    /// none for the notes of the first scan (restored).
    pub(crate) latest_incoming: Option<u64>,
    /// Platform's shielded note count; `None` while unknown.
    pub(crate) pool_notes: Option<u64>,
}

/// A Shielded-funded plan: the smallest denomination of the version that
/// pays the create's fee and `base.credits` (the names and the profile),
/// and the readiness the start checks again. The identity starts with the
/// denomination less the predicted fee; the change returns to the pool.
/// The fallback address is the start's to fix (F13), never the caller's.
async fn shielded_plan<L: RegistrationLib>(lib: &L, base: Plan) -> Result<Plan, RegistrationError> {
    let version = lib.platform_version().await;
    let facts = lib.shielded_facts().await?;
    let pick = denomination(version, &facts.notes, base.credits);
    let now = crate::events::unix_now();
    let readiness = shielded_readiness(version, &facts, pick.map(|(d, _)| d), now);
    let (denomination, fee) = pick.unwrap_or_default();
    Ok(Plan {
        funding: Funding::Shielded {
            denomination,
            fallback: String::new(),
            identity: None,
        },
        credits_held: denomination.saturating_sub(fee),
        readiness: Some(readiness),
        ..base
    })
}

/// The smallest member of `version`'s denomination set that, less the
/// create's fee for the notes it would select (at least the Core path's
/// bound, as Platform meters it), covers `needed`; with that fee (F14).
pub(crate) fn denomination(
    version: &PlatformVersion,
    notes: &[ShieldedNote],
    needed: u64,
) -> Option<(u64, u64)> {
    let set = (version.drive_abci.validation_and_processing.event_constants)
        .shielded_identity_create_denominations;
    let keys = registration_specs().len();
    (set.iter())
        .filter_map(|&d| {
            let actions = select_notes(notes, d, 0).map_or(MIN_ACTIONS, |n| n.len());
            let archived = shielded_bound::identity_create_archived(actions, keys, version).ok()?;
            let fee = compute_shielded_identity_create_fee(actions.max(MIN_ACTIONS), keys, version)
                .ok()?
                .saturating_add(archived)
                .max(flow::IDENTITY_CREATE_CREDITS);
            (d > fee && d - fee >= needed).then_some((d, fee))
        })
        .min()
}

/// Each check of C-funding F16 and F17 at `now`, the pool's note floor
/// last.
pub(crate) fn shielded_readiness(
    version: &PlatformVersion,
    facts: &ShieldedFacts,
    denomination: Option<u64>,
    now: u64,
) -> ShieldedReadiness {
    let ready_at = (facts.latest_incoming)
        .map(|at| at.saturating_add(SHIELDED_REST_SECS))
        .filter(|&at| facts.rest_known && at > now);
    let pool_required = (version.drive_abci.validation_and_processing.event_constants)
        .minimum_pool_notes_for_outgoing;
    let checks = [
        (
            ShieldedCheck::PoolActive,
            version.protocol_version >= SHIELDED_ACTIVATION_VERSION,
        ),
        (ShieldedCheck::FeatureOn, facts.platform_enabled),
        (ShieldedCheck::Denomination, denomination.is_some()),
        (
            ShieldedCheck::Balance,
            denomination.is_some_and(|d| select_notes(&facts.notes, d, 0).is_ok()),
        ),
        (ShieldedCheck::NoUnsettledSpend, !facts.unsettled),
        (ShieldedCheck::Synced, facts.synced),
        (
            ShieldedCheck::Rested,
            facts.synced && facts.rest_known && ready_at.is_none(),
        ),
        (
            ShieldedCheck::PoolSize,
            facts.pool_notes.is_none_or(|n| n >= pool_required),
        ),
    ];
    ShieldedReadiness {
        denomination,
        checks: (checks.into_iter())
            .map(|(check, ready)| ShieldedCheckState { check, ready })
            .collect(),
        ready_at,
        pool_notes: facts.pool_notes,
        pool_required,
        change: denomination.and_then(|d| change(version, &facts.notes, d)),
    }
}

/// What the notes the library's create selects for `denomination` hold
/// above it (`select_notes_for_denomination`, as the library calls it).
pub(crate) fn change(
    version: &PlatformVersion,
    notes: &[ShieldedNote],
    denomination: u64,
) -> Option<u64> {
    let keys = registration_specs().len();
    let (_, total, _) =
        select_notes_for_denomination(notes, denomination, MIN_ACTIONS, keys, version).ok()?;
    total.checked_sub(denomination)
}

/// The start of a Shielded-funded request, before anything is written:
/// every readiness check again, with no override; then the denomination
/// the quote showed.
fn shielded_start(
    readiness: &ShieldedReadiness,
    funding: &RegistrationFunding,
) -> Result<(), RegistrationError> {
    let off = || {
        PlatformError::FeatureOff {
            feature: registration_shielded::FEATURE.into(),
        }
        .into()
    };
    match readiness.checks.iter().find(|c| !c.ready).map(|c| c.check) {
        Some(
            ShieldedCheck::PoolActive | ShieldedCheck::FeatureOn | ShieldedCheck::Denomination,
        ) => {
            return Err(off());
        }
        Some(reason) => {
            return Err(RegistrationError::ShieldedNotReady {
                reason,
                ready_at: readiness
                    .ready_at
                    .filter(|_| reason == ShieldedCheck::Rested),
            });
        }
        None => {}
    }
    match funding {
        RegistrationFunding::Shielded { denomination }
            if readiness.denomination == Some(*denomination) =>
        {
            Ok(())
        }
        _ => Err(RegistrationError::QuoteChanged),
    }
}

/// The plan of an invitation's claim (DP5-02 §3): the invitation pays for
/// everything, so nothing comes from the wallet's coins and the grant asks
/// for no duffs (D8). Refused when the wallet has an identity (D7), the
/// invitation is not `Valid`, it cannot buy a contested name, or its value
/// does not cover what the plan writes. Without `request_inviter` the row
/// keeps no inviter, so no request is planned or sent (DP5-03 D7).
async fn invitation_plan<L: RegistrationLib>(
    lib: &L,
    link_id: &str,
    request_inviter: bool,
    credits: u64,
    base: Plan,
) -> Result<Plan, RegistrationError> {
    if !lib.identities().await?.is_empty() {
        return Err(InvitationError::AlreadyHasIdentity.into());
    }
    let (status, identity) = lib.invitation(link_id).await?;
    let (inviter, funding_duffs, contested_allowed) = match status {
        InvitationStatus::Valid {
            inviter,
            funding_duffs,
            contested_allowed,
            ..
        } => (
            inviter.filter(|_| request_inviter).map(|i| i.identity),
            funding_duffs,
            contested_allowed,
        ),
        InvitationStatus::Claimed => return Err(InvitationError::Claimed.into()),
        InvitationStatus::Expired => return Err(InvitationError::Expired.into()),
        InvitationStatus::Invalid { .. } => return Err(InvitationError::Invalid.into()),
    };
    // D26: the claim's own identity, the only one the row adopts.
    let Some(identity) = identity else {
        return Err(PlatformError::Internal {
            detail: "a valid invitation without its identity id".into(),
        }
        .into());
    };
    if base.contested && !contested_allowed {
        return Err(NameError::UnavailableForInvite.into());
    }
    let mut credits = credits.saturating_add(flow::IDENTITY_CREATE_CREDITS);
    if inviter.is_some() {
        credits = credits.saturating_add(lib.contact_request_credits());
    }
    let credits_held = funding_duffs.saturating_mul(flow::CREDITS_PER_DUFF);
    if credits_held < credits {
        return Err(RegistrationError::FundingInsufficient {
            needed: credits.div_ceil(flow::CREDITS_PER_DUFF),
            available: funding_duffs,
            held: None,
            held_reason: None,
        });
    }
    Ok(Plan {
        funding: Funding::Invitation {
            link_id: link_id.to_owned(),
            inviter,
            identity,
            request_error: None,
        },
        lock_duffs: funding_duffs,
        credits,
        credits_held,
        ..base
    })
}

/// [`quote`] for the registration screen, whose opening also starts the
/// search that a start waits for.
pub(crate) async fn quote_and_search<L: RegistrationLib + 'static>(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: Arc<L>,
    req: &RegistrationRequest,
) -> Result<RegistrationQuote, RegistrationError> {
    let quoted = quote(&*lib, req).await?;
    registration_look::begin_search(session, wallet, lib);
    Ok(quoted)
}

pub(crate) async fn quote<L: RegistrationLib>(
    lib: &L,
    req: &RegistrationRequest,
) -> Result<RegistrationQuote, RegistrationError> {
    let plan = plan(lib, req).await?;
    if plan.protected_coins > 0 {
        return Err(RegistrationError::CoinsLocked);
    }
    let total_duffs = match plan.funding {
        Funding::Invitation { .. } => 0,
        _ => plan.lock_duffs.saturating_add(plan.fee_duffs),
    };
    let proof_authority = match plan.funding {
        Funding::CoreBalance { .. } => flow::PROOF_AUTHORITY_DUFFS,
        _ => 0,
    };
    // F5: the notes spent, or the addresses' debit, is the whole budget:
    // the new identity pays the names and the profile out of that funding
    // (#2276), which the run draws on once the identity exists
    // ([`flow::draws_on_funding`]).
    let max_credits = match &plan.funding {
        Funding::Shielded { denomination, .. } => *denomination,
        Funding::PlatformAddresses { .. } => plan.platform.as_ref().map_or(0, |p| p.debit_credits),
        _ => plan.credits,
    };
    Ok(RegistrationQuote {
        contested: plan.contested,
        lock_duffs: plan.lock_duffs,
        fee_duffs: plan.fee_duffs,
        total_duffs,
        remaining_credits: plan.credits_held.saturating_sub(plan.credits),
        writes_credits: plan.credits,
        available_duffs: plan.available_duffs,
        too_many_coins: plan.too_many.is_some(),
        grant: GrantRequest {
            max_duffs: total_duffs.saturating_add(proof_authority),
            max_credits,
        },
        readiness: plan.readiness,
        platform: plan.platform,
    })
}

/// A claim row's, an existing identity's, a Platform- or Shielded-funded row's resume grant
/// (DP5-03 D20; C-funding F5), from the row alone, never a quote: no duffs,
/// and the credits of the steps it has left. A claim's identity create is
/// its fee; a Platform row's is the funding and the fee reserve it stored;
/// a Shielded row's the denomination it stored. A Platform or Shielded row
/// whose identity is still to be created asks for that alone: its names and
/// profile are paid out of the funding (#2276). Never
/// from the invitation's status, which reads `Claimed` once the row's own
/// claim has landed.
pub(crate) async fn resume_grant<L: RegistrationLib>(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: &L,
    draft: &str,
) -> Result<GrantRequest, RegistrationError> {
    let row = registration_row(session, wallet, draft).await?;
    let (phase, create, inviter) = match flow::interpret(&row) {
        Ok((phase, Funding::Invitation { inviter, .. })) => {
            (phase, flow::IDENTITY_CREATE_CREDITS, inviter)
        }
        Ok((
            phase,
            Funding::PlatformAddresses {
                funding_credits,
                fee_reserve_credits,
                plan,
            },
        )) => {
            registration_platform::require_enabled_lib(lib)?;
            if plan
                .as_ref()
                .is_some_and(|p| !plan_as_made(p, funding_credits))
            {
                return Err(invalid("the row's stored plan is not one this wallet made"));
            }
            (
                phase,
                funding_credits.saturating_add(fee_reserve_credits),
                None,
            )
        }
        // A Shielded row's create is the denomination its quote took
        // (C-funding F5).
        Ok((phase, Funding::Shielded { denomination, .. })) => (phase, denomination, None),
        Ok((phase, Funding::ExistingIdentity)) => (phase, 0, None),
        _ => {
            return Err(invalid(
                "not an invitation, existing identity, Platform or Shielded registration",
            ));
        }
    };
    let mut credits = 0u64;
    if row.identity.is_none() {
        credits = credits.saturating_add(create);
        if matches!(paid_from(&row), PaidFrom::Platform | PaidFrom::Shielded) {
            return Ok(GrantRequest {
                max_duffs: 0,
                max_credits: credits,
            });
        }
    }
    if phase < Phase::NameRegistered && !row.label.is_empty() {
        credits = credits.saturating_add(lib.name_credits(&row.label).await?);
        if let Some(temp) = &row.temp_label {
            credits = credits.saturating_add(lib.name_credits(temp).await?);
        }
    }
    if row.initial_profile.is_some() {
        credits = credits.saturating_add(flow::PROFILE_CREDITS);
    }
    if inviter.is_some() && phase < Phase::Done {
        credits = credits.saturating_add(lib.contact_request_credits());
    }
    Ok(GrantRequest {
        max_duffs: 0,
        max_credits: credits,
    })
}

/// A stored plan as the funding step makes one: distinct addresses that
/// parse, each at a nonce past 0 and claiming something, the claims
/// exactly the funding the row stored, and an identity that parses.
fn plan_as_made(plan: &PlatformPlan, funding_credits: u64) -> bool {
    let mut addresses = BTreeSet::new();
    let mut claims = 0u64;
    for (a, n, c) in &plan.inputs {
        let Some(parsed) = super::platform_moves::parse(a) else {
            return false;
        };
        if *n == 0 || *c == 0 || !addresses.insert(parsed) {
            return false;
        }
        let Some(sum) = claims.checked_add(*c) else {
            return false;
        };
        claims = sum;
    }
    !plan.inputs.is_empty()
        && claims == funding_credits
        && Identifier::from_string(&plan.identity, Encoding::Base58).is_ok()
}

/// The wallet's registration ledger (DP1-02 §5), for the gates.
pub(super) async fn ledger<L: RegistrationLib>(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &L,
) -> Result<Ledger, PlatformError> {
    Ledger::load(session, wallet, lib).await
}

/// The Funding cap `grant` gives, read without redeeming it: a refused
/// start leaves the grant for the next try (as `register_name` does; a
/// top-up too).
pub(super) async fn funding_cap(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    grant: &str,
) -> Result<u64, PlatformError> {
    if let Some(lease) = funding_lease(session, wallet, grant) {
        return Ok(lease?.available(BudgetPurpose::Funding)?);
    }
    grant_cap(session, wallet, grant, BudgetPurpose::Funding).await
}

/// The `purpose` cap `grant` gives (a lease's remaining budget, or a
/// vault grant's `PlatformOp` cap), read without redeeming it.
pub(super) async fn grant_cap(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    grant: &str,
    purpose: BudgetPurpose,
) -> Result<u64, PlatformError> {
    if let Some(lease) = named_lease(session, wallet, grant) {
        return Ok(lease?.available(purpose)?);
    }
    let budget = purpose;
    let vault = session.vault.clone();
    let grant = grant.to_owned();
    let purpose = tokio::task::spawn_blocking(move || {
        vault.grant_purpose(&grant, GrantKind::PlatformOp, Some(&wallet.0))
    })
    .await
    .map_err(|e| PlatformError::Internal {
        detail: e.to_string(),
    })?
    .map_err(PlatformError::from)?;
    match (purpose, budget) {
        (GrantPurpose::PlatformOp { max_duffs, .. }, BudgetPurpose::Funding) => Ok(max_duffs),
        (GrantPurpose::PlatformOp { max_credits, .. }, BudgetPurpose::Credits) => Ok(max_credits),
        _ => Err(PlatformError::GrantInvalid),
    }
}

/// Whether `grant` can sign a Core input (DP5-02 D8): a lease issued with
/// a funding signer, whatever its budget has left, or a vault grant with
/// duffs.
async fn grant_funds(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    grant: &str,
) -> Result<bool, PlatformError> {
    if let Some(lease) = funding_lease(session, wallet, grant) {
        return match lease?.call_funding_signer() {
            Ok(_) => Ok(true),
            Err(LeaseError::NeedsGrant(BudgetPurpose::Funding)) => Ok(false),
            Err(e) => Err(e.into()),
        };
    }
    Ok(funding_cap(session, wallet, grant).await? > 0)
}

/// The lease `grant` names, if it names one of this wallet. A "Move mixed
/// coins" drain's is `grant_invalid`: its funding signer signs CoinJoin
/// coins, for the drain alone (0.2 MIX-SHIELD).
fn named_lease(
    session: &NetworkSession,
    wallet: WalletId,
    grant: &str,
) -> Option<Result<Lease, PlatformError>> {
    let lease = session.lease_for(&wallet, grant)?;
    Some(match lease {
        Ok(lease) if lease.flow() == FlowKind::ShieldDrain => Err(PlatformError::GrantInvalid),
        lease => lease.map_err(PlatformError::from),
    })
}

/// [`named_lease`] for a funding or a registration: a contact payout's
/// lease pays its payout alone, `grant_invalid` (its credits are still
/// read through [`grant_cap`]).
fn funding_lease(
    session: &NetworkSession,
    wallet: WalletId,
    grant: &str,
) -> Option<Result<Lease, PlatformError>> {
    Some(match named_lease(session, wallet, grant)? {
        Ok(lease) if lease.flow() == FlowKind::ContactPayFromBalance => {
            Err(PlatformError::GrantInvalid)
        }
        lease => lease,
    })
}

/// What a registration is paid from, as its lease needs to know it
/// (C-funding F5): a row paid from the Platform addresses carries their
/// signer, one paid from the Shielded balance the shielded spend key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PaidFrom {
    /// The Core balance, an invitation, or an identity the wallet has.
    Other,
    Platform,
    Shielded,
}

impl PaidFrom {
    fn of(funding: &Funding) -> Self {
        match funding {
            Funding::PlatformAddresses { .. } => Self::Platform,
            Funding::Shielded { .. } => Self::Shielded,
            _ => Self::Other,
        }
    }

    /// The scope a rebind of the row's lease issues ([`issue`]).
    ///
    /// [`issue`]: super::lease::session::issue
    fn scope(self) -> (bool, Option<super::payments::PaymentSource>) {
        match self {
            Self::Other => (false, None),
            Self::Platform => (true, None),
            Self::Shielded => (false, Some(super::payments::PaymentSource::Shielded)),
        }
    }
}

/// A facade call's `grant`: a lease of this wallet, or a vault grant
/// redeemed into a new registration lease of the row's source (`paid`). A
/// lease without that source's key is `platform.grant_invalid`.
async fn authority(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    grant: &str,
    paid: PaidFrom,
) -> Result<Lease, RegistrationError> {
    let lease = match funding_lease(session, wallet, grant) {
        Some(lease) => {
            let lease = lease?;
            let keyless = match paid {
                PaidFrom::Other => false,
                PaidFrom::Platform => lease.call_platform_address_signer().is_err(),
                PaidFrom::Shielded => {
                    lease.call_shielded_spend_key().is_err()
                        || lease.call_identity_signer(&[]).is_err()
                }
            };
            if keyless {
                return Err(PlatformError::GrantInvalid.into());
            }
            lease
        }
        None => {
            let grants = [grant.to_owned()];
            let begun = match paid {
                PaidFrom::Shielded => {
                    session
                        .begin_shielded_registration_lease(wallet, &grants)
                        .await
                }
                _ => {
                    let platform = paid == PaidFrom::Platform;
                    session
                        .begin_registration_lease(wallet, &grants, platform)
                        .await
                }
            };
            begun.map_err(PlatformError::from)?
        }
    };
    Ok(lease)
}

/// What a row is paid from; [`PaidFrom::Other`] for one this build cannot
/// run.
fn paid_from(row: &RegistrationRow) -> PaidFrom {
    flow::interpret(row).map_or(PaidFrom::Other, |(_, funding)| PaidFrom::of(&funding))
}

/// A row paid from the Platform addresses.
fn from_platform(row: &RegistrationRow) -> bool {
    paid_from(row) == PaidFrom::Platform
}

pub(crate) async fn start<L: RegistrationLib + 'static>(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: Arc<L>,
    req: RegistrationRequest,
    grant: String,
) -> Result<String, RegistrationError> {
    start_past(session, wallet, lib, req, grant, &[]).await
}

pub(crate) async fn start_past<L: RegistrationLib + 'static>(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: Arc<L>,
    req: RegistrationRequest,
    grant: String,
    past: &[String],
) -> Result<String, RegistrationError> {
    let mut plan = plan(&*lib, &req).await?;
    if let Some(readiness) = &plan.readiness {
        shielded_start(readiness, &req.funding)?;
    }
    if let Some(quote) = &plan.platform {
        platform_start(quote, &req.funding)?;
    }
    let past = past
        .iter()
        .map(|p| past_draft(p).ok_or_else(|| invalid(format!("{p} names no registration"))))
        .collect::<Result<Vec<_>, _>>()?;
    let shielded_start = if matches!(plan.funding, Funding::Shielded { .. }) {
        Some(
            super::platform_moves::wallet_lock(wallet)
                .lock_owned()
                .await,
        )
    } else {
        None
    };
    drop_unfinishable(session, wallet, &*lib).await;
    // Checked here so a refused start keeps its grant, and again with the
    // insert, in the one job of the wallet's actor (DEC-173).
    let (locks, identities) = (lib.tracked_locks().await, lib.identities().await?);
    let leases = Arc::clone(&session.leases);
    let (l, i, p) = (locks.clone(), identities.clone(), past.clone());
    let (blocking, passed, found) = flow::ledger_op(session, wallet, move |db, flows| {
        let ledger = Ledger::read(db, flows, &leases, wallet, l, i)?;
        let found = ledger.rows().iter().any(flow::claim_found_identity);
        Ok((
            ledger.blocking_past(&p),
            passed_releases(&ledger, &p),
            found,
        ))
    })
    .await?;
    if let Some(draft) = blocking {
        return Err(RegistrationError::InProgress { draft });
    }
    if !matches!(plan.funding, Funding::ExistingIdentity) {
        let look = registration_look::unknown_identity(session, wallet, &*lib).await;
        let found = match look {
            // Not synced yet: the row waits for that, then looks before it pays.
            Err(PlatformError::ContextUnavailable) => Look::Clear,
            look => look.map_err(registration_look::refusal)?,
        };
        match found {
            Look::Clear => {}
            Look::Found | Look::Elsewhere if matches!(plan.funding, Funding::Invitation { .. }) => {
                return Err(InvitationError::AlreadyHasIdentity.into());
            }
            Look::Found => return Err(RegistrationError::IdentityFound),
            Look::Elsewhere => return Err(RegistrationError::RegisteredElsewhere),
            Look::OutOfReach => return Err(RegistrationError::IdentityOutOfReach),
        }
    }
    if !matches!(
        plan.funding,
        Funding::ExistingIdentity | Funding::Invitation { .. }
    ) {
        let ledger = ledger(session, wallet, &*lib).await?;
        if registration_look::known_elsewhere(session, wallet, &ledger) {
            return Err(RegistrationError::IdentityFound);
        }
    }
    if req.identity_only && (found || !identities.is_empty()) {
        return Err(invalid("this wallet already has an identity"));
    }
    // D24: a claim refused for the seed's other identity refuses the next
    // claim too, until the discovery finds that identity (DP5-02 D7).
    if found && matches!(plan.funding, Funding::Invitation { .. }) {
        return Err(InvitationError::AlreadyHasIdentity.into());
    }
    may_pass(session, &*lib, &passed).await?;
    // Nothing is paid yet, and the grant is still the caller's.
    let known = (plan.identity.as_deref())
        .map(flow::parse_identity)
        .transpose()?;
    flow::check_vote_open(&*lib, &req.label, known.as_ref()).await?;
    if let Funding::CoreBalance { lock_duffs } = plan.funding {
        // The same checks the funding step makes, before a row exists.
        let needed = lock_duffs.saturating_add(plan.fee_duffs);
        let asked = needed.saturating_add(flow::PROOF_AUTHORITY_DUFFS);
        let remaining = funding_cap(session, wallet, &grant).await?;
        if asked > remaining {
            return Err(PlatformError::GrantExceeded {
                purpose: BudgetPurpose::Funding,
                needed: asked,
                remaining,
            }
            .into());
        }
        if plan.protected_coins > 0 {
            return Err(RegistrationError::CoinsLocked);
        }
        if plan.available_duffs < needed {
            return Err(RegistrationError::FundingInsufficient {
                needed,
                available: plan.available_duffs,
                held: Some(plan.held_duffs),
                held_reason: plan.held_reason,
            });
        }
        if let Some(n) = plan.too_many {
            return Err(super::lock_inputs::too_many(Some(n)).into());
        }
    }
    // D8: a claim's grant carries no duffs, so its lease has no funding
    // signer; nor does a Platform- or Shielded-funded row's (C-funding F5).
    let paid = PaidFrom::of(&plan.funding);
    let existing_pair =
        matches!(plan.funding, Funding::ExistingIdentity) && plan.temp_label.is_some();
    if (paid != PaidFrom::Other
        || matches!(plan.funding, Funding::Invitation { .. })
        || existing_pair)
        && grant_funds(session, wallet, &grant).await?
    {
        return Err(PlatformError::GrantInvalid.into());
    }
    if existing_pair {
        let remaining = grant_cap(session, wallet, &grant, BudgetPurpose::Credits).await?;
        if remaining < plan.credits {
            return Err(PlatformError::GrantExceeded {
                purpose: BudgetPurpose::Credits,
                needed: plan.credits,
                remaining,
            }
            .into());
        }
    }
    let lease = authority(session, wallet, &grant, paid).await?;
    // F13: the fallback is the wallet's own Platform address, fixed at Draft
    // and never the caller's; taken only once nothing refuses the start, as
    // each is kept from every later hand-out.
    if let Funding::Shielded { fallback, .. } = &mut plan.funding {
        *fallback = lib.fallback_address().await?;
    }
    let row = NewRegistration {
        identity_index: None,
        identity: plan.identity,
        label: req.label.clone(),
        temp_label: plan.temp_label,
        funding: plan.funding.encode(),
        initial_profile: plan.profile.as_ref().map(ProfileRecord::encode),
        phase: Phase::Draft.as_str().into(),
    };
    let wallet_text = wallet.to_string();
    let now = crate::events::unix_now();
    let (leases, checked) = (Arc::clone(&session.leases), passed.clone());
    let draft = flow::ledger_op(session, wallet, move |db, flows| {
        let ledger = Ledger::read(db, flows, &leases, wallet, locks, identities)?;
        // What passes now must be what was checked, with the release
        // checked: a step wedged or released again since is named as still
        // blocking.
        let unchecked = (passed_releases(&ledger, &past).into_iter())
            .find(|d| !checked.contains(d))
            .map(|(draft, _)| draft);
        if let Some(draft) = ledger.blocking_past(&past) {
            return Ok(Err(draft));
        }
        if let Some(draft) = unchecked {
            return Ok(Err(ledger.blocker_of(draft)));
        }
        let first = ledger.identities().is_empty();
        let draft = db
            .insert_registration(&wallet_text, &row, now)
            .map_err(flow::db_error)?;
        if first && let Err(e) = registration_look::started_with_none(db, wallet, draft) {
            let _ = db.delete_registration(&wallet_text, draft, 0, &row.phase, None);
            return Err(e);
        }
        Ok(Ok(draft))
    })
    .await?
    .map_err(|draft| RegistrationError::InProgress { draft })?;
    drop(shielded_start);
    if passed.is_empty() {
        tracing::info!(draft, "registration started");
    } else {
        tracing::warn!(
            draft,
            ?passed,
            "registration started past unknown fundings (DEC-197)"
        );
    }
    // An open claim keeps its link past the stash's TTL and eviction
    // (DP5-03 D12).
    if let Funding::Invitation { link_id, .. } = &plan.funding {
        session.hold_invitation(link_id.clone(), true).await;
    }
    flow::signal(session, wallet, draft);
    flow::start_run(session, wallet, lib, draft, Some(lease)).await?;
    Ok(draft.to_string())
}

/// The draft a `registration.in_progress` name gives: the draft id, or its
/// funding step id.
fn past_draft(name: &str) -> Option<i64> {
    let id = (name.strip_prefix("registration/"))
        .and_then(|rest| rest.strip_suffix("/funding"))
        .unwrap_or(name);
    id.parse().ok()
}

/// How long a funding step's release must stand before a start may pass
/// its unknown funding (DEC-197): a lock that was sent is most likely
/// InstantSend locked, and seen by a synced wallet, by then.
pub(crate) const PAST_UNKNOWN_FUNDING_AFTER: u64 = 3600;

/// The steps `ledger` lets a start pass with `past` confirmed, each with
/// its release time as its own view showed it (DEC-197).
fn passed_releases(ledger: &Ledger, past: &[i64]) -> Vec<(i64, Option<u64>)> {
    (ledger.passed(past).into_iter())
        .map(|draft| (draft, ledger.released_at(draft)))
        .collect()
}

/// Whether a start may pass the unknown fundings of `passed` (DEC-197): SPV
/// caught up, and each one's funding released an hour ago or more.
async fn may_pass<L: RegistrationLib>(
    session: &NetworkSession,
    lib: &L,
    passed: &[(i64, Option<u64>)],
) -> Result<(), RegistrationError> {
    if passed.is_empty() {
        return Ok(());
    }
    if !lib.spv_synced().await {
        return Err(RegistrationError::NotSynced);
    }
    for &(draft, at) in passed {
        let wait =
            at.and_then(|at| (session.leases).left_since_release(at, PAST_UNKNOWN_FUNDING_AFTER));
        if wait != Some(0) {
            return Err(RegistrationError::FundingUnknownRecent {
                draft: draft.to_string(),
                wait_secs: wait,
            });
        }
    }
    Ok(())
}

async fn registration_row(
    session: &NetworkSession,
    wallet: WalletId,
    draft: &str,
) -> Result<RegistrationRow, RegistrationError> {
    let id: i64 = draft.parse().map_err(|_| invalid("unknown draft"))?;
    let wallet = wallet.to_string();
    session
        .appdb_op(move |db| db.registration_row(&wallet, id))
        .await
        .map_err(PlatformError::from)?
        .ok_or_else(|| invalid("unknown draft"))
}

pub(crate) async fn statuses<L: RegistrationLib>(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: &L,
) -> Result<Vec<RegistrationStatus>, RegistrationError> {
    let ledger = ledger(session, wallet, lib).await?;
    let mut spendable = None;
    let mut watches = None;
    let mut out = Vec::new();
    for row in ledger.rows() {
        let state = session.platform.registrations.get((wallet, row.id));
        let phase = Phase::parse(&row.phase);
        let failure = match flow::failure_of(row) {
            Some((code, retryable)) => {
                let (mut needed, mut available, mut held, mut held_reason) =
                    (None, None, None, None);
                if code
                    == (RegistrationError::FundingInsufficient {
                        needed: 0,
                        available: 0,
                        held: None,
                        held_reason: None,
                    })
                    .code()
                    && let Decoded::Known(Funding::CoreBalance { lock_duffs }) =
                        Funding::decode(&row.funding)
                {
                    let s = match spendable {
                        Some(s) => s,
                        None => *spendable.insert(lib.spendable().await.ok()),
                    };
                    if let Some(s) = s {
                        needed = (lib.fee_bound(lock_duffs).await.ok())
                            .map(|fee| lock_duffs.saturating_add(fee.duffs));
                        available = Some(s.duffs);
                        held = Some(s.held_duffs);
                        held_reason = s.held_reason;
                    }
                }
                Some(RegistrationFailure {
                    phase: phase.map_or(RegistrationPhase::Draft, Phase::facade),
                    code: code.to_owned(),
                    retryable,
                    needed,
                    available,
                    held,
                    held_reason,
                })
            }
            None => None,
        };
        // An `Awaiting` row waits for its step's lock, failed or not (D5).
        let awaiting = ledger.standing(row) == Standing::Awaiting;
        let waiting = match (&failure, phase) {
            (Some(_), _) if !awaiting => None,
            (None, Some(Phase::Done)) => None,
            _ if state.running() => state.wait,
            // C-funding F7, F22: what its create's record reads.
            _ if phase == Some(Phase::KeysPrepared) && flow::platform_committed(row) => Some(
                match super::platform_moves::register_held(session, wallet, row.id).await {
                    Ok(true) => RegistrationWait::PaymentHeld,
                    _ => RegistrationWait::PaymentUnknown,
                },
            ),
            // C-funding F12: its create named an identity; only evidence
            // settles it.
            _ if phase == Some(Phase::KeysPrepared) && flow::shielded_committed(row) => {
                Some(RegistrationWait::PaymentUnknown)
            }
            _ => Some(idle_wait(session, wallet, lib, row, phase, &ledger)),
        };
        out.push(RegistrationStatus {
            draft: row.id.to_string(),
            identity_only: row.label.is_empty(),
            phase: match (&failure, phase) {
                (Some(_), _) => RegistrationPhase::Failed,
                (None, Some(p)) => p.facade(),
                (None, None) => RegistrationPhase::Failed,
            },
            label: row.label.clone(),
            temporary_label: row.temp_label.clone(),
            identity: row.identity.clone(),
            txid: flow::outpoint_of(row).map(|o| o.txid.to_string()),
            waiting,
            holds_key: state
                .lease
                .as_ref()
                .is_some_and(|held| flow::holds_own_key(&held.0)),
            running: state.running(),
            funds_committed: ledger.funds_committed(row),
            contest_ends_at: match (&failure, phase, &row.identity) {
                (None, Some(phase), Some(identity))
                    if phase == Phase::Contested
                        || (phase == Phase::Done
                            && row.temporary_name_outcome.is_some()
                            && matches!(
                                Funding::decode(&row.funding),
                                Decoded::Known(Funding::ExistingIdentity)
                            )) =>
                {
                    if watches.is_none() {
                        watches = Some(contest_watches(session, wallet).await);
                    }
                    watch_of(watches.as_deref().unwrap_or_default(), identity, &row.label)
                        .map(|w| w.ends_at)
                        .filter(|&end| end > 0)
                }
                _ => None,
            },
            failure,
            name_failure: row.name_error.clone(),
            profile_failure: row.profile_error.clone(),
            temporary_name_outcome: row.temporary_name_outcome.clone(),
            invitation: match Funding::decode(&row.funding) {
                Decoded::Known(Funding::Invitation {
                    link_id,
                    inviter,
                    request_error,
                    ..
                }) => Some(RegistrationInvitation {
                    link_id,
                    inviter,
                    request_failure: request_error,
                }),
                _ => None,
            },
            from_platform: from_platform(row),
            from_shielded: paid_from(row) == PaidFrom::Shielded,
            created_at: row.created_at,
            updated_at: row.updated_at,
        });
    }
    // Q7: a funding step whose row is gone, read-only (no resume, no
    // discard), until its lock is attributed or it resolves.
    for (draft, unknown) in ledger.orphans() {
        out.push(RegistrationStatus {
            draft: flow::funding_step(draft),
            identity_only: false,
            phase: RegistrationPhase::KeysPrepared,
            label: String::new(),
            temporary_label: None,
            identity: None,
            txid: ledger.orphan_txid(draft).map(|t| t.to_string()),
            waiting: Some(if unknown {
                RegistrationWait::FundingUnknown
            } else {
                RegistrationWait::ChainLock
            }),
            holds_key: false,
            running: false,
            funds_committed: true,
            contest_ends_at: None,
            failure: None,
            name_failure: None,
            profile_failure: None,
            temporary_name_outcome: None,
            invitation: None,
            from_platform: false,
            from_shielded: false,
            created_at: 0,
            updated_at: 0,
        });
    }
    Ok(out)
}

/// The wallet's contest watch rows (DP1-04), which know each contest's
/// end; none when they cannot be read.
async fn contest_watches(session: &NetworkSession, wallet: WalletId) -> Vec<ContestWatch> {
    let w = wallet.to_string();
    (session
        .appdb_op(move |db| db.wallet_contest_watches(&w))
        .await)
        .unwrap_or_else(|e| {
            tracing::warn!(wallet_id = %wallet, error = %e, "could not read the contest watches");
            Vec::new()
        })
}

/// What a flow no task drives waits for: the funding hold before funding,
/// the ChainLock for a lock without a proof or for evidence at its index it
/// cannot attribute yet, else an authority. A row held on the bring-up has
/// it run again, as a run waiting there does: no run of the row's asks, and
/// the host prompts for none until the hold lifts.
fn idle_wait<L: RegistrationLib>(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &L,
    row: &RegistrationRow,
    phase: Option<Phase>,
    ledger: &Ledger,
) -> RegistrationWait {
    // A step of the row's is outstanding and its lock is not here (D5).
    if ledger.standing(row) == Standing::Awaiting {
        return if ledger.funding_unknown(row) {
            RegistrationWait::FundingUnknown
        } else if ledger.awaits_discovery(row) {
            // §5.2a: its consumed lock's identity is not discovered yet.
            RegistrationWait::Network
        } else {
            RegistrationWait::ChainLock
        };
    }
    let unfunded = phase.is_some_and(Phase::unfunded) && row.identity.is_none();
    // A claim waits for no sync (DP5-02 D9).
    let hold = if matches!(flow::interpret(row), Ok((_, Funding::Invitation { .. }))) {
        lib.claim_hold()
    } else {
        lib.funding_hold()
    };
    if unfunded && let Some(hold) = hold {
        if hold == RegistrationWait::Startup {
            session.platform.retry_startup(wallet);
        }
        return hold;
    }
    if unfunded && ledger.live(row).is_none() && ledger.unattributed(row) {
        return ledger.unattributed_wait(row);
    }
    let proofless = matches!(phase, Some(Phase::FundingSent | Phase::ProofWaiting))
        && flow::outpoint_of(row)
            .and_then(|op| ledger.locks().iter().find(|l| l.outpoint == op))
            .is_none_or(|l| !l.status.has_proof() && l.status != flow::LockStatus::Consumed);
    if proofless {
        return RegistrationWait::ChainLock;
    }
    flow::authority_wait(session)
}

/// Clears the failure of `claim`'s row (a resume), keeping its phase, if
/// the row may run again (read and written in one job of the actor);
/// otherwise why not.
async fn clear_failure<L: RegistrationLib>(
    session: &NetworkSession,
    claim: &flow::Claim,
    wallet: WalletId,
    lib: &L,
) -> Result<Result<(), String>, PlatformError> {
    let (locks, identities) = (lib.tracked_locks().await, lib.identities().await?);
    let (w, id, owner) = (wallet.to_string(), claim.draft(), claim.owner());
    let now = crate::events::unix_now();
    let leases = Arc::clone(&session.leases);
    flow::ledger_op(session, wallet, move |db, flows| {
        let ledger = Ledger::read(db, flows, &leases, wallet, locks, identities)?;
        let Some(row) = ledger.rows().iter().find(|r| r.id == id) else {
            return Ok(Err("unknown draft".into()));
        };
        let Some(code) = row.error.as_deref() else {
            return Ok(Ok(()));
        };
        if !ledger.resumable(row) {
            return Ok(Err(format!("registration {id} failed for good ({code})")));
        }
        let change = RegistrationChange {
            failure: Some(None),
            ..Default::default()
        };
        db.update_registration(&w, id, owner, &row.phase, true, &change, now)
            .map_err(flow::db_error)?;
        Ok(Ok(()))
    })
    .await
}

pub(crate) async fn resume<L: RegistrationLib + 'static>(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: Arc<L>,
    draft: &str,
    grant: Option<String>,
) -> Result<(), RegistrationError> {
    let row = registration_row(session, wallet, draft).await?;
    let (phase, funding) = flow::interpret(&row)
        .map_err(|code| invalid(format!("registration {draft} failed for good ({code})")))?;
    if row.phase == Phase::Done.as_str() && row.error.is_none() {
        return Ok(());
    }
    // D8 on every grant a claim is given, not only the start's; F5 on a
    // Platform- or Shielded-funded row's. Where its funding is off, a
    // Platform-funded row, and a Shielded-funded one not yet funded nor
    // named, are refused before any grant is redeemed; a named one still
    // settles by evidence.
    let paid = PaidFrom::of(&funding);
    if paid == PaidFrom::Platform {
        registration_platform::require_enabled_lib(lib.as_ref())?;
    }
    if let Funding::Shielded { identity: None, .. } = funding
        && phase.unfunded()
    {
        registration_shielded::require_offered(lib.as_ref()).await?;
    }
    let credits_only = matches!(
        funding,
        Funding::Invitation { .. } | Funding::PlatformAddresses { .. } | Funding::Shielded { .. }
    ) || (matches!(funding, Funding::ExistingIdentity)
        && row.temp_label.is_some());
    if credits_only
        && let Some(grant) = &grant
        && grant_funds(session, wallet, grant).await?
    {
        return Err(PlatformError::GrantInvalid.into());
    }
    let key = (wallet, row.id);
    let flows = &session.platform.registrations;
    let state = flows.get(key);
    let (mut grant, mut lease) = (grant, None);
    if state.running() {
        // The flow's run takes the grant (DEC-171: asked, not taken over):
        // a parked lease rebinds to it (§4.3); a run with no lease, or one
        // that no longer signs, is offered a new one, so it signs when its
        // proof arrives.
        let Some(grant) = grant.take() else {
            return Ok(());
        };
        let current = state
            .lease
            .as_ref()
            .and_then(|held| held.0.view().map(|v| (held.0.clone(), v.state)));
        match current {
            Some((_, LeaseStateView::Active | LeaseStateView::AwaitingProof)) => return Ok(()),
            Some((lease, LeaseStateView::Parked { .. } | LeaseStateView::NeedsGrant))
                if session.lease_for(&wallet, &grant).is_none() =>
            {
                session
                    .rebind_lease_scoped(&lease, &[grant], paid.scope())
                    .await
                    .map_err(PlatformError::from)?;
                return Ok(());
            }
            _ => match flows.offer(key, authority(session, wallet, &grant, paid).await?) {
                Ok(()) => return Ok(()),
                // The run ended meanwhile: this resume runs the flow.
                Err(offered) => lease = Some(offered),
            },
        }
    }
    let Some(claim) = flows.claim(session, key).await? else {
        // Another run, or a discard deciding, holds it now.
        return Ok(());
    };
    if let Err(why) = clear_failure(session, &claim, wallet, &*lib).await? {
        return Err(invalid(why));
    }
    let lease = match (lease, grant) {
        (Some(lease), _) => Some(lease),
        (None, Some(grant)) => Some(authority(session, wallet, &grant, paid).await?),
        (None, None) => None,
    };
    flow::spawn(session, lib, claim, lease);
    Ok(())
}

pub(crate) async fn discard<L: RegistrationLib + 'static>(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: Arc<L>,
    draft: &str,
) -> Result<(), RegistrationError> {
    let row = registration_row(session, wallet, draft).await?;
    let key = (wallet, row.id);
    let flows = &session.platform.registrations;
    // Judged first without the flow, so a refusal leaves its run alone.
    let ledger = ledger(session, wallet, &*lib).await?;
    let Some(current) = ledger.rows().iter().find(|r| r.id == row.id) else {
        return Err(invalid("unknown draft"));
    };
    let claim_step = move |leases: &super::lease::LeaseTable, id: i64| {
        leases.call_step(wallet, &flow::identity_step(id)).status
    };
    if let Some(why) = (ledger.discard_refused(current))
        .or_else(|| flow::claim_discard_refused(current, claim_step(&session.leases, row.id)))
        .or_else(|| flow::platform_discard_refused(current))
    {
        return Err(invalid(why));
    }
    // Then with the flow taken from its run (DEC-171): no call of it starts
    // and no write of the run applies from here on.
    let Some((claim, preempted)) = flows.take(session, key).await? else {
        return Err(invalid("a registration call is running"));
    };
    // Judged again on the rows read in the delete's own job (DEC-173).
    let (locks, identities) = (lib.tracked_locks().await, lib.identities().await);
    let (w, id, owner) = (wallet.to_string(), row.id, claim.owner());
    let leases = Arc::clone(&session.leases);
    let decided = async {
        let identities = identities?;
        flow::ledger_op(session, wallet, move |db, flows| {
            let ledger = Ledger::read(db, flows, &leases, wallet, locks, identities)?;
            let Some(row) = ledger.rows().iter().find(|r| r.id == id).cloned() else {
                return Ok(Err("unknown draft"));
            };
            // The claim taken holds no call: the run it took has none running.
            if let Some(why) = (ledger.discard_refused(&row))
                .or_else(|| flow::claim_discard_refused(&row, claim_step(&leases, id)))
                .or_else(|| flow::platform_discard_refused(&row))
            {
                return Ok(Err(why));
            }
            let outpoint = row.asset_lock_outpoint.as_deref();
            super::registration_shielded::keep_published(db, &w, &row.funding)
                .map_err(flow::db_error)?;
            if !db
                .delete_registration(&w, id, owner, &row.phase, outpoint)
                .map_err(flow::db_error)?
            {
                return Ok(Err("the registration changed meanwhile"));
            }
            flows.forget(key);
            Ok(Ok(()))
        })
        .await
    }
    .await
    .map_err(RegistrationError::from)
    .and_then(|judged| judged.map_err(invalid));
    if let Err(e) = decided {
        drop(claim);
        if preempted.ran
            && !matches!(
                e,
                RegistrationError::Platform(PlatformError::WalletNotFound)
            )
        {
            flow::start_run(session, wallet, lib, row.id, preempted.lease).await?;
        }
        return Err(e);
    }
    if let Ok((_, Funding::Invitation { link_id, .. })) = flow::interpret(&row) {
        session.settle_invitation_hold(link_id).await;
    }
    flow::signal(session, wallet, row.id);
    tracing::info!(draft = row.id, "registration discarded");
    Ok(())
}

/// [`finish_under`] under the lease `grant` gives (the tests' entry).
#[cfg(test)]
pub(crate) async fn finish<L: RegistrationLib>(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: &L,
    grant: String,
) -> Result<FinishReport, RegistrationError> {
    let lease = authority(session, wallet, &grant, PaidFrom::Other).await?;
    finish_under(session, wallet, lib, &lease).await
}

/// Tools ▸ Repair "Finish transfers": every registration lock the wallet
/// tracks that no row holds and no identity of the wallet consumed gets a
/// row (the `KeysPrepared` row its known index names, else a new one at an
/// unused index), and every funded row runs once under `lease`. Builds no
/// lock and waits for no proof.
async fn finish_under<L: RegistrationLib>(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: &L,
    lease: &Lease,
) -> Result<FinishReport, RegistrationError> {
    let mut report = FinishReport::default();
    drop_unfinishable(session, wallet, lib).await;
    let (locks, identities) = (lib.tracked_locks().await, lib.identities().await?);
    let held = lib.funding_hold().is_some();
    let now = crate::events::unix_now();
    let leases = Arc::clone(&session.leases);
    let (pending, closed) = flow::ledger_op(session, wallet, move |db, flows| {
        flow::import_stranded(db, flows, &leases, wallet, locks, identities, held, now)
    })
    .await?;
    report.still_pending += pending;
    for draft in closed {
        flow::backup_again(session, wallet, draft);
        flow::signal(session, wallet, draft);
    }
    let ledger = ledger(session, wallet, lib).await?;
    for row in ledger.rows() {
        // DEC-171 (4): funded by its evidence, whatever its phase says.
        let Ok((phase, funding)) = flow::interpret(row) else {
            continue;
        };
        // DP5-02 D8: a claim holds no lock to finish, and runs only under a
        // grant its resume checked for duffs. A Platform-funded row never
        // runs on mainnet.
        if matches!(funding, Funding::Invitation { .. })
            || (matches!(funding, Funding::PlatformAddresses { .. })
                && registration_platform::require_enabled_lib(lib).is_err())
        {
            continue;
        }
        let funded = row.asset_lock_outpoint.is_some() || !phase.unfunded();
        if !funded || phase == Phase::Done {
            continue;
        }
        if row.error.is_some() && !ledger.resumable(row) {
            continue;
        }
        // One row's storage failure leaves it pending and the others run.
        match finish_row(session, wallet, lib, lease, row.id).await {
            Ok(Finished::Skipped) => {}
            Ok(Finished::Held) => report.still_pending += 1,
            Ok(Finished::Ran { done }) => {
                report.resumed += 1;
                if done {
                    report.completed += 1;
                } else {
                    report.still_pending += 1;
                }
            }
            Ok(Finished::Failed(e)) => {
                tracing::warn!(draft = row.id, error = %e, "a registration's run failed in Finish transfers");
                report.resumed += 1;
                report.still_pending += 1;
            }
            Err(e) => {
                tracing::warn!(draft = row.id, error = %e, "Finish transfers could not run a registration");
                report.still_pending += 1;
            }
        }
    }
    Ok(report)
}

/// Deletes the rows no run can finish ([`Ledger::unfinishable`]), which would
/// hold up every registration. The lock stays tracked: should Platform come
/// to ask for less, "Finish transfers" makes its row again.
pub(super) async fn drop_unfinishable<L: RegistrationLib>(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: &L,
) {
    let rows: Vec<i64> = match ledger(session, wallet, lib).await {
        Ok(ledger) => (ledger.rows().iter())
            .filter(|r| ledger.unfinishable(r))
            .map(|r| r.id)
            .collect(),
        Err(e) => {
            tracing::debug!(wallet_id = %wallet, error = %e, "the registrations could not be read");
            return;
        }
    };
    for id in rows {
        match drop_row(session, wallet, lib, id).await {
            Ok(false) => {}
            Ok(true) => {
                flow::signal(session, wallet, id);
                tracing::info!(
                    draft = id,
                    "a registration no payment can finish was removed"
                );
            }
            Err(e) => {
                tracing::warn!(draft = id, error = %e, "a registration no payment can finish could not be removed");
            }
        }
    }
}

/// Deletes row `id` if it is still [`Ledger::unfinishable`] and nothing runs
/// it.
async fn drop_row<L: RegistrationLib>(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: &L,
    id: i64,
) -> Result<bool, PlatformError> {
    let flows = &session.platform.registrations;
    let Some(claim) = flows.claim(session, (wallet, id)).await? else {
        return Ok(false);
    };
    let (locks, identities) = (lib.tracked_locks().await, lib.identities().await?);
    let (w, owner) = (wallet.to_string(), claim.owner());
    let leases = Arc::clone(&session.leases);
    flow::ledger_op(session, wallet, move |db, flows| {
        let ledger = Ledger::read(db, flows, &leases, wallet, locks, identities)?;
        let Some(row) = ledger.row(id).filter(|r| ledger.unfinishable(r)) else {
            return Ok(false);
        };
        let outpoint = row.asset_lock_outpoint.as_deref();
        let deleted = db
            .delete_registration(&w, id, owner, &row.phase, outpoint)
            .map_err(flow::db_error)?;
        if deleted {
            flows.forget((wallet, id));
        }
        Ok(deleted)
    })
    .await
}

/// The registration locks a restore read back from the chain that nothing
/// of this install claims and that can pay for an identity: those
/// `restored_locks` asks Platform about once they have their proof. A row of
/// any other could never finish, and would hold up every registration.
pub(super) async fn restored_free<L: RegistrationLib>(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &L,
) -> Restored {
    match ledger(session, wallet, lib).await {
        Ok(ledger) => (ledger.locks().iter())
            .filter(|l| l.status != flow::LockStatus::Built && ledger.owner(l) == Some(Owner::Free))
            .collect(),
        Err(e) => {
            tracing::warn!(wallet_id = %wallet, error = %e, "the restored registration locks could not be read");
            Restored::default()
        }
    }
}

/// Gives each restored registration lock among `unused` (Platform proved it
/// unused) its row, as "Finish transfers" does before it runs one, so the
/// host shows a registration to continue. For a wallet with no identity: one
/// that has an identity sees the lock in "Finish transfers" only. Signs
/// nothing and runs no row.
pub(super) async fn import_restored<L: RegistrationLib>(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: &L,
    unused: &HashSet<OutPoint>,
) {
    let free = restored_free(session, wallet, lib).await.proved;
    let identities = lib.identities().await;
    let listed = |l: &flow::LockInfo| free.contains(&l.outpoint) && unused.contains(&l.outpoint);
    if !identities.is_ok_and(|i| i.is_empty()) {
        return;
    }
    // Any other lock nothing claims stays out, whatever its state: another
    // device may be registering with it, or it is too small to finish.
    let Ok(ledger) = ledger(session, wallet, lib).await else {
        return;
    };
    if !ledger.locks().iter().any(listed) {
        return;
    }
    let mut locks = ledger.locks().to_vec();
    locks.retain(|l| listed(l) || ledger.owner(l) != Some(Owner::Free));
    let now = crate::events::unix_now();
    let leases = Arc::clone(&session.leases);
    let imported = flow::ledger_op(session, wallet, move |db, flows| {
        flow::import_stranded(db, flows, &leases, wallet, locks, Vec::new(), false, now)
    })
    .await;
    match imported {
        Ok((_, closed)) => {
            for draft in closed {
                flow::backup_again(session, wallet, draft);
                flow::signal(session, wallet, draft);
            }
            // One no index is left for stays as it was: nothing to tell.
            if restored_free(session, wallet, lib).await.proved != free {
                (session.hub.pump).mark_platform(
                    wallet,
                    [
                        PlatformChange::Registration { draft: None },
                        PlatformChange::Startup,
                    ],
                );
            }
        }
        Err(e) => {
            tracing::warn!(wallet_id = %wallet, error = %e, "a restored registration could not be recorded");
        }
    }
}

/// What "Finish transfers" did with one funded row.
enum Finished {
    /// Another claim holds it.
    Held,
    /// It failed for good: not run.
    Skipped,
    Ran {
        done: bool,
    },
    /// Its run ended with a storage error: still pending.
    Failed(PlatformError),
}

async fn finish_row<L: RegistrationLib>(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: &L,
    lease: &Lease,
    draft: i64,
) -> Result<Finished, RegistrationError> {
    let flows = &session.platform.registrations;
    let Some(claim) = flows.claim(session, (wallet, draft)).await? else {
        return Ok(Finished::Held);
    };
    if clear_failure(session, &claim, wallet, lib).await?.is_err() {
        return Ok(Finished::Skipped);
    }
    let driver = flow::Driver::new(session, lib, &claim, Some(lease.clone()), false);
    if let Err(e) = driver.run().await {
        return Ok(Finished::Failed(e));
    }
    let done = registration_row(session, wallet, &draft.to_string())
        .await
        .is_ok_and(|r| r.error.is_none() && r.phase == Phase::Done.as_str());
    Ok(Finished::Ran { done })
}
