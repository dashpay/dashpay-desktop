//! Shared masternodes, slice 1a (MG-04b §7, mn-engine §2.4): v24's
//! multi-party registration, as dash-qt's session envelope runs it. This
//! wallet takes part as coordinator or participant up to its consent
//! signature; slice 1b adds the calls that produce bytes the network
//! accepts, each refusing while [`SHARED_SENDING`] is off (D1, DEC-678).
//!
//! Every signing call begins its own `SharedMasternode` lease from a
//! `MasternodeOp` grant and signs with the vault's shared owner signer
//! (keychain owner keys only, D11); nothing signs as operator. Refusals
//! come in §7's order: arguments, `wallet_not_found`, `unsupported`, the
//! list, the session (its stage, the copy the caller reviewed, D56, and
//! its reservation, D17), the message, Core's rules, the consent checks,
//! the lease.

pub(super) use self::dissolve::{list_settled, row_debit};
pub(crate) use self::flow::{REFUND_LABEL, REWARD_LABEL};
pub(super) use self::store::check_session_id;

mod build;
mod dissolve;
mod flow;
mod import;
mod key_change;
mod reads;
mod recovery;
mod send;
mod standby;
pub use standby::standby_file_transactions;
pub(crate) mod store;
#[cfg(test)]
#[allow(non_snake_case)]
mod tests;
mod together;
mod update;

use std::sync::Arc;

use dw_protx::shared::envelope::{
    SharedMessage as Message, SigsKind, decode_message, encode_base64,
};
use dw_protx::shared::session::funding::{Frozen, verify_consent_signature};
use dw_protx::shared::session::merge::add_signature;
use dw_protx::shared::session::{Session, Share, Stage, Terms};
use dw_protx::shared::{ProRegTxV3, SpecialTx};

use self::build::{ServiceProblem, coordinator_services, participant_services_ok};
use self::flow::{
    OwnRow, check_placeholder, check_reward, put_own_side, recorded_of, signer_refusal,
};
use self::store::{
    Approved, Loaded, bad_signature, envelope_refusal, may_discard, message_name, message_refusal,
    parses, settled_by_columns, stage_refusal, terms_view, unparsed, view,
};
use super::protx::build::{Context, invalid, shared_voting};
use super::protx::ops::InFlight;
use super::protx::require_shared_sending;
use super::protx_records::{OperatorChoice, ProTxOperation, VotingChoice};
use super::shared_records::{
    Activation, DissolvePreview, DissolveRequest, JoinSharedRequest, KeyChangeRequest,
    MaintenanceSent, RewardChoice, SharedCapability, SharedImport, SharedMessage, SharedOutcome,
    SharedRole, SharedSession, SharedStage, SharedWarning, Standby, StandbyFile, StandbyVariant,
    StartSharedRequest, UnreadableSession, UpdateSharePreview, UpdateShareRequest,
};
use super::{Masternodes, MasternodesError, display_hex, parse_pro_tx_hash};
use crate::platform::lease::Lease;
use crate::platform::{BudgetPurpose, FlowKind, PlatformError};
use crate::send::lease_failure;
use crate::{EngineError, NetworkSession, WalletId};

/// A joined or started session without its recorded side: a row this
/// version didn't write.
fn unrecorded() -> MasternodesError {
    EngineError::Internal("a shared session without its recorded contribution".into()).into()
}

/// The one switch for shared-masternode sending (DEC-678): on since slice
/// 1c closed D39 (every net-info entry of the list, D75) and M9 (the
/// dash-qt envelope oracle, D78). Turned off, `can_send` is false and every
/// call that produces bytes the network accepts (`sign_shared_funding`,
/// `send_shared_registration`, `abandon_shared_session`, `update_share`,
/// `dissolve`, `create_standby`, `export_standby`, `send_standby`, and
/// `resend_operation` of an `update_share` or `dissolve` row) refuses
/// `unsupported{feature: "shared_masternodes"}` after the wallet check.
pub(super) const SHARED_SENDING: bool = true;

/// `masternodes.unsupported{feature: "shared_masternodes"}`.
fn unsupported(field: Option<&str>) -> MasternodesError {
    MasternodesError::Unsupported {
        feature: "shared_masternodes".into(),
        field: field.map(Into::into),
    }
}

/// D3: creation needs v24 `active`.
async fn require_v24(s: &NetworkSession) -> Result<(), MasternodesError> {
    if s.v24_active().await? {
        Ok(())
    } else {
        Err(unsupported(None))
    }
}

/// The message to copy now for `l`'s session (§2.3's names by stage).
fn message_of(l: &Loaded) -> Result<SharedMessage, MasternodesError> {
    let session = &l.session;
    if l.role == SharedRole::Participant && l.recorded.is_none() && session.stage == Stage::Draft {
        return Err(stage_refusal(SharedStage::Invited));
    }
    let code = session.session_code();
    Ok(SharedMessage {
        text: session.to_text(),
        code: session.message_code(),
        name: message_name(session.stage, l.role).into(),
        file_name: format!("shared-mn-session-{code}.json"),
    })
}

/// The session record and its message after a write.
async fn outcome(
    s: &NetworkSession,
    wallet: WalletId,
    id: &str,
) -> Result<SharedOutcome, MasternodesError> {
    let l = s.shared_loaded(wallet, id).await?;
    let chain = s.shared_chain(wallet).await?;
    let mut session = view(&l, &chain);
    s.prompt_standbys(wallet, std::slice::from_mut(&mut session))
        .await?;
    Ok(SharedOutcome {
        message: message_of(&l)?,
        session,
    })
}

/// D3, then the list a call's rules run on.
async fn v24_context(s: &NetworkSession, wallet: WalletId) -> Result<Context, MasternodesError> {
    require_v24(s).await?;
    s.protx_context(wallet).await
}

/// The request's terms in the envelope's form, with the keys picked.
fn terms_of(request: &StartSharedRequest, operator: [u8; 48], voting: &str) -> Terms {
    let t = &request.terms;
    Terms {
        core_p2p_addrs: t.service.trim().to_string(),
        operator_pub_key: hex::encode(operator),
        voting_address: voting.to_string(),
        operator_reward: i32::from(t.operator_reward),
        early_period_blocks: t.early_period_blocks,
        early_penalty: i64::try_from(t.early_penalty).unwrap_or(i64::MAX),
    }
}

impl Masternodes {
    /// Whether a call may produce bytes the network accepts:
    /// [`SHARED_SENDING`], or the test-support override.
    fn shared_can_send(&self) -> bool {
        #[cfg(any(test, all(debug_assertions, feature = "test-support")))]
        {
            self.shared_send
        }
        #[cfg(not(any(test, all(debug_assertions, feature = "test-support"))))]
        {
            SHARED_SENDING
        }
    }

    /// `unsupported{feature: "shared_masternodes"}` unless the call may
    /// produce bytes the network accepts.
    pub(super) fn require_sending(&self) -> Result<(), MasternodesError> {
        if self.shared_can_send() {
            Ok(())
        } else {
            Err(unsupported(None))
        }
    }
}

/// The sending override (r2-m4): compiled only in tests and in a debug
/// build with `test-support`, reached from other crates only through
/// `test_support::shared_masternodes_with_send_override`.
#[cfg(any(test, all(debug_assertions, feature = "test-support")))]
impl Masternodes {
    pub(crate) fn with_shared_send(session: &Arc<NetworkSession>, can_send: bool) -> Self {
        Self {
            session: Arc::clone(session),
            shared_send: can_send,
        }
    }
}

impl Masternodes {
    /// What this session can do with shared masternodes (D1, D3, D4).
    pub async fn shared_capability(
        &self,
        wallet: WalletId,
    ) -> Result<SharedCapability, MasternodesError> {
        let can_send = self.shared_can_send();
        self.protx_op(move |s| async move {
            s.require_wallet(&wallet)?;
            Ok(SharedCapability {
                v24: if s.v24_active().await? {
                    Activation::Active
                } else {
                    Activation::Unknown
                },
                evonode_shares: Activation::Inactive,
                can_send,
            })
        })
        .await
    }

    /// The registration's shares from this wallet's history, with maintenance
    /// eligibility and this wallet's reward updates; no session is required.
    pub async fn shared_shares(
        &self,
        wallet: WalletId,
        pro_tx_hash: String,
    ) -> Result<super::shared_records::SharedShares, MasternodesError> {
        let hash = parse_pro_tx_hash(&pro_tx_hash)?;
        self.protx_op(move |s| async move {
            s.require_wallet(&wallet)?;
            s.shared_share_facts(wallet, hash).await
        })
        .await
    }

    /// The wallet's sessions, newest first, each stage derived now (§9.2).
    pub async fn shared_sessions(
        &self,
        wallet: WalletId,
    ) -> Result<Vec<SharedSession>, MasternodesError> {
        let can_send = self.shared_can_send();
        self.protx_op(move |s| async move {
            s.require_wallet(&wallet)?;
            let w = wallet.to_string();
            let all_rows = s.appdb_op(move |db| db.shared_sessions(&w)).await?;
            if all_rows.is_empty() {
                return Ok(Vec::new());
            }
            let network = s.network.core_network();
            let extra = flow::extra_shared_inputs(&all_rows);
            let chain = Arc::new(s.shared_chain_for(wallet, &extra).await?);
            let mut reg_rows = Vec::new();
            let mut together_rows = Vec::new();
            let mut key_change_rows = Vec::new();
            let mut by_id = std::collections::HashMap::with_capacity(all_rows.len());
            for row in all_rows {
                by_id.insert(row.id.clone(), row.clone());
                if row.kind == together::KIND {
                    together_rows.push(row);
                } else if row.kind == key_change::KIND {
                    key_change_rows.push(row);
                } else {
                    reg_rows.push(row);
                }
            }
            let mut inputs = std::collections::HashMap::new();
            // A row that doesn't parse is skipped, as every other reader
            // does; `shared_session` of its id reports it.
            let loaded = flow::loaded_all(reg_rows, network);
            let mut sessions: Vec<SharedSession> = loaded
                .iter()
                .map(|l| {
                    inputs.insert(l.row.id.clone(), l.conflict_inputs());
                    view(l, &chain)
                })
                .collect();
            s.prompt_standbys(wallet, &mut sessions).await?;
            if !together_rows.is_empty() || !key_change_rows.is_empty() {
                let v = s.together_read_with(wallet, Arc::clone(&chain)).await?;
                for row in together_rows {
                    // Skipped as an unparsed registration is.
                    let Ok(t) = together::Together::of(row, network) else {
                        continue;
                    };
                    sessions.push(s.together_session(wallet, &t, &v).await?);
                }
                for row in key_change_rows {
                    let Ok(k) = key_change::KeyChange::of(row, network) else {
                        continue;
                    };
                    inputs.insert(k.row.id.clone(), k.own_inputs());
                    sessions.push(s.key_change_session(&k, &v));
                }
            }
            sessions.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then(a.id.cmp(&b.id)));
            s.fill_recovery_with(wallet, &mut sessions, &by_id, &inputs, &chain, can_send)
                .await;
            Ok(sessions)
        })
        .await
    }

    /// The wallet's sessions whose envelope no longer parses (D57), newest
    /// first. `shared_sessions` skips them and `shared_session` refuses
    /// them, yet each may hold reserved coins: read from its row, it is
    /// `discardable` exactly when `discard_shared_session` accepts it, and
    /// `abandonable` when `abandon_unreadable_shared_session` would spend.
    pub async fn unreadable_shared_sessions(
        &self,
        wallet: WalletId,
    ) -> Result<Vec<UnreadableSession>, MasternodesError> {
        self.protx_op(move |s| async move {
            s.require_wallet(&wallet)?;
            let network = s.network.core_network();
            let w = wallet.to_string();
            let rows = s.appdb_op(move |db| db.shared_sessions(&w)).await?;
            let rows: Vec<_> = rows.into_iter().filter(|r| !parses(r, network)).collect();
            if rows.is_empty() {
                return Ok(Vec::new());
            }
            let extra = flow::extra_shared_inputs(&rows);
            let chain = s.shared_chain_for(wallet, &extra).await?;
            let mut out = Vec::with_capacity(rows.len());
            for row in &rows {
                out.push(s.unreadable_listing(wallet, row, &chain).await);
            }
            out.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then(a.id.cmp(&b.id)));
            Ok(out)
        })
        .await
    }

    /// One session of the wallet.
    pub async fn shared_session(
        &self,
        wallet: WalletId,
        session: String,
    ) -> Result<SharedSession, MasternodesError> {
        check_session_id(&session)?;
        let can_send = self.shared_can_send();
        self.protx_op(move |s| async move {
            s.require_wallet(&wallet)?;
            s.recovered(wallet, &session, can_send).await
        })
        .await
    }

    /// Coordinator (§3.1 step 1): checks the request (§5, D5, D28), picks
    /// this wallet's keys (D10), reserves share + fee with persistent locks
    /// (D9), records its contribution and saves the draft. Returns the
    /// session and its Invitation.
    pub async fn start_shared(
        &self,
        wallet: WalletId,
        request: StartSharedRequest,
    ) -> Result<SharedOutcome, MasternodesError> {
        require_shared_sending(&self.session)?;
        build::check_slots(request.shares.len())?;
        let service = coordinator_services(&request.terms.service);
        if service == Err(ServiceProblem::Invalid) {
            return Err(invalid("the service is one or more IPv4 a.b.c.d:port"));
        }
        build::check_fee(request.fee)?;
        if request.terms.early_penalty > i64::MAX as u64 {
            return Err(invalid("the penalty is out of range"));
        }
        self.protx_op(move |s| async move {
            let network = s.network.core_network();
            check_reward(&request.reward, network)?;
            if let VotingChoice::Address { address } = &request.terms.voting
                && super::protx::keys::p2pkh_id(address, network).is_none()
            {
                return Err(invalid("the voting key is not a P2PKH address"));
            }
            s.require_wallet(&wallet)?;
            require_v24(&s).await?;
            if service.is_err() {
                return Err(unsupported(Some("service")));
            }
            // The fence from the keys to the row's write (D63): another
            // creation call can't take the same owner key or coins.
            let fence = s.coin_fence(wallet).await?;
            // Before an address is issued (`own_row`); `shared_reserve` re-checks.
            s.replay_guard(wallet, 0).await?;
            let mut ctx = s.protx_context(wallet).await?;

            // The draft's table and terms, labels first (D28).
            let id = hex::encode(rand::random::<[u8; 32]>());
            let mut session = Session::new(network, id.clone());
            session.shares = request
                .shares
                .iter()
                .map(|slot| Share {
                    label: slot.label.clone(),
                    amount: i64::try_from(slot.amount).unwrap_or(i64::MAX),
                    ..Share::default()
                })
                .collect();
            session.check_labels().map_err(envelope_refusal)?;

            // Keys (D10): the owner first, so voting never takes it.
            let own = s.own_row(wallet, &mut ctx.used, &request.reward).await?;
            let voting = s
                .pick_voting(wallet, &request.terms.voting, &ctx.used)
                .await?;
            if voting.address == own.owner_address {
                return Err(shared_voting());
            }
            let operator: OperatorChoice = request.terms.operator.clone();
            let operator = s.pick_operator(wallet, &operator, &ctx.used).await?;
            session.terms = terms_of(&request, operator.public_key, &voting.address);
            session.operator_secret_holder = request.node_run_by.clone().unwrap_or_default();
            session.coordinator_label = session.shares[0].label.clone();
            own.fill(&mut session.shares[0]);

            // Core's rules on the terms, stand-ins in the empty rows (§5).
            check_placeholder(&session, &ctx, network)?;

            // The reservation: share + fee, under the fence (D9).
            let target = request.shares[0].amount.saturating_add(request.fee);
            let (selected, change) = s.shared_reserve(&fence, &id, &[], target, None).await?;
            let rec = recorded_of(
                0,
                &own,
                &session.shares[0],
                &selected,
                change,
                Some(request.fee),
            );
            put_own_side(&mut session, &rec)?;
            let reserved = rec.outpoints();
            #[cfg(test)]
            crate::coins::pause_at(&s.coin_fences.pause_row_write).await;
            s.insert_shared(
                wallet,
                &session,
                SharedRole::Coordinator,
                Some(&rec),
                &reserved,
                None,
            )
            .await?;
            drop(fence);
            outcome(&s, wallet, &id).await
        })
        .await
    }

    /// Coordinator, `draft`, before any other party's contribution (D33):
    /// its contribution re-made for share + `fee`, its coins re-reserved
    /// in the same write, `revision` + 1.
    pub async fn set_shared_fee(
        &self,
        wallet: WalletId,
        session: String,
        fee: u64,
    ) -> Result<SharedOutcome, MasternodesError> {
        require_shared_sending(&self.session)?;
        check_session_id(&session)?;
        build::check_fee(fee)?;
        self.protx_op(move |s| async move {
            s.require_wallet(&wallet)?;
            let (_flight, l) = s
                .claim_loaded(
                    wallet,
                    &session,
                    SharedRole::Coordinator,
                    SharedStage::Draft,
                )
                .await?;
            let rec = l
                .recorded
                .clone()
                .ok_or_else(|| EngineError::Internal("a coordinator without its side".into()))?;
            if l.session.contributions.iter().any(|c| c.label != rec.label) {
                return Err(MasternodesError::SharedStage {
                    stage: "replied".into(),
                });
            }
            let revision = build::next_revision(&l.session)?;
            let target = rec.amount.saturating_add(fee);
            let reuse = rec.change.as_ref().map(|c| c.address.clone());
            let fence = s.coin_fence(wallet).await?;
            let (selected, change) = s
                .shared_reserve(&fence, &session, &rec.outpoints(), target, reuse.as_deref())
                .await?;
            let new = recorded_of(
                rec.share_index,
                &OwnRow::from(&rec),
                &rec.row(),
                &selected,
                change,
                Some(fee),
            );
            let mut next = l.session.clone();
            put_own_side(&mut next, &new)?;
            next.revision = revision;
            s.replace_contribution(wallet, &l, &next, &new).await?;
            drop(fence);
            outcome(&s, wallet, &session).await
        })
        .await
    }

    /// Detects a pasted or opened message (§2.1) and applies it by §3.0's
    /// table. Signs nothing; never repeats the text in a refusal (MG-00
    /// D36). A standby is checked and stored (§9.4, D32); a `dissolve`
    /// sigs envelope opens or adds to a dissolve-together session (D92,
    /// D97), a `registrar` one to a key-change session (D104). `target`:
    /// the maintenance session a bare signatures array is for.
    pub async fn import_shared_message(
        &self,
        wallet: WalletId,
        text: String,
        target: Option<String>,
    ) -> Result<SharedImport, MasternodesError> {
        if let Some(t) = &target {
            check_session_id(t)?;
        }
        self.protx_op(move |s| async move {
            s.require_wallet(&wallet)?;
            let network = s.network.core_network();
            let (theirs, received) = match decode_message(&text, network) {
                Ok(Message::Session { session, received }) => (*session, received),
                Ok(Message::BareSigs(_)) if target.is_none() => {
                    return Err(message_refusal("parse"));
                }
                Ok(Message::Standby(_)) if target.is_some() => {
                    return Err(message_refusal("other_session"));
                }
                Ok(Message::Standby(tx)) => return s.import_standby(wallet, tx).await,
                // A key change (D104), else a unanimous dissolution (D92).
                Ok(Message::Sigs(r)) if r.kind == SigsKind::Registrar => {
                    return s.import_key_change(wallet, Some(r), None, target).await;
                }
                Ok(Message::Sigs(r)) => {
                    return s.import_together(wallet, Some(r), None, target).await;
                }
                Ok(Message::BareSigs(entries)) => {
                    let bare = (entries, together::bare_code(&text));
                    if let Some(id) = &target
                        && s.is_key_change(wallet, id).await?
                    {
                        return s.import_key_change(wallet, None, Some(bare), target).await;
                    }
                    return s.import_together(wallet, None, Some(bare), target).await;
                }
                Err(e) => return Err(envelope_refusal(e)),
            };
            let id = theirs.session_id.clone();
            if target.as_deref().is_some_and(|t| t != id) {
                return Err(message_refusal("other_session"));
            }
            let _flight = s.claim_shared_session(wallet, &id)?;
            let ours = s
                .shared_row(wallet, &id)
                .await?
                .map(|r| Loaded::of(r, network))
                .transpose()?;
            let changed = match &ours {
                None if target.is_some() => return Err(MasternodesError::SharedSessionNotFound),
                None => {
                    let new = import::first(&theirs)?;
                    s.insert_shared(wallet, &new, SharedRole::Participant, None, &[], None)
                        .await?;
                    true
                }
                Some(l) => match import::apply(l, &theirs) {
                    Ok(Some(new)) => {
                        s.save_shared(wallet, l, &new, l.approved.as_ref()).await?;
                        true
                    }
                    Ok(None) => false,
                    Err(e) => {
                        // MG-10 EP 4: a refused copy carrying our signature
                        // may still go out, so the session reads out.
                        if let Some(tx) = s.own_signed_copy(wallet, l, &theirs).await? {
                            s.mark_possibly_out(wallet, l, &tx).await?;
                        }
                        return Err(e);
                    }
                },
            };
            let session = s.shared_view(wallet, &id).await?;
            Ok(SharedImport::Session {
                session: Box::new(session),
                changed,
                received_code: received.code,
                warnings: if received.edited {
                    vec![SharedWarning::EditedMessage]
                } else {
                    Vec::new()
                },
            })
        })
        .await
    }

    /// Participant (§3.2 step 2): fills its row (D10), reserves exactly its
    /// share (D9), records its contribution, returns the Details
    /// (`revision` + 1).
    pub async fn join_shared(
        &self,
        wallet: WalletId,
        session: String,
        request: JoinSharedRequest,
    ) -> Result<SharedOutcome, MasternodesError> {
        require_shared_sending(&self.session)?;
        check_session_id(&session)?;
        self.protx_op(move |s| async move {
            let network = s.network.core_network();
            check_reward(&request.reward, network)?;
            s.require_wallet(&wallet)?;
            require_v24(&s).await?;
            // The fence from the keys to the row's write (D63).
            let fence = s.coin_fence(wallet).await?;
            // Before an address is issued (`own_row`); `shared_reserve` re-checks.
            s.replay_guard(wallet, 0).await?;
            let mut ctx = s.protx_context(wallet).await?;
            let (_flight, l) = s
                .claim_loaded(
                    wallet,
                    &session,
                    SharedRole::Participant,
                    SharedStage::Invited,
                )
                .await?;
            if !participant_services_ok(&l.session.terms.core_p2p_addrs) {
                return Err(unsupported(Some("service")));
            }
            let revision = build::next_revision(&l.session)?;
            // `inferMyShare`: the requested row, else the single empty one.
            let empty: Vec<usize> = (l.session.shares.iter().enumerate())
                .filter(|(_, r)| r.owner_address.is_empty())
                .map(|(i, _)| i)
                .collect();
            let index = match request.share_index {
                Some(i) => usize::from(i),
                None if empty.len() == 1 => empty[0],
                None => return Err(invalid("name the share to join")),
            };
            if !empty.contains(&index) {
                return Err(invalid("that share is not open"));
            }
            let mut next = l.session.clone();
            // Core's rules on the terms with this row as it would be.
            let own = s.own_row(wallet, &mut ctx.used, &request.reward).await?;
            own.fill(&mut next.shares[index]);
            check_placeholder(&next, &ctx, network)?;

            let row = next.shares[index].clone();
            let target = u64::try_from(row.amount).unwrap_or(0);
            let (selected, change) = s
                .shared_reserve(&fence, &session, &[], target, None)
                .await?;
            let rec = recorded_of(index, &own, &row, &selected, change, None);
            put_own_side(&mut next, &rec)?;
            next.revision = revision;
            next.check_labels().map_err(envelope_refusal)?;
            #[cfg(test)]
            crate::coins::pause_at(&s.coin_fences.pause_row_write).await;
            s.replace_contribution(wallet, &l, &next, &rec).await?;
            drop(fence);
            outcome(&s, wallet, &session).await
        })
        .await
    }

    /// The message to copy or save now: its text, code, name and Core's
    /// file name `shared-mn-session-<CODE>.json`. Once this wallet signed an
    /// abandon spend of a registration or key change,
    /// `shared_stage{stage: "abandoning"}`: the message would let the
    /// registration compete with the cancellation.
    pub async fn shared_message(
        &self,
        wallet: WalletId,
        session: String,
    ) -> Result<SharedMessage, MasternodesError> {
        check_session_id(&session)?;
        self.protx_op(move |s| async move {
            s.require_wallet(&wallet)?;
            if s.is_together(wallet, &session).await? {
                let t = s.together_loaded(wallet, &session).await?;
                return Ok(t.message(s.network.core_network()));
            }
            if s.is_key_change(wallet, &session).await? {
                let k = s.key_change_loaded(wallet, &session).await?;
                store::check_no_abandon(&k.row)?;
                return Ok(k.message(s.network.core_network()));
            }
            let l = s.shared_loaded(wallet, &session).await?;
            store::check_no_abandon(&l.row)?;
            message_of(&l)
        })
        .await
    }

    /// Coordinator (§3.1 step 3): builds the registration (§2.4), runs
    /// Core's rules, the fee floor (D26) and its own consent checks (§4),
    /// signs its consent under a `SharedMasternode` lease (charged 0) and
    /// returns Locked Terms, `revision` unchanged. `revision` is the
    /// session record's the coordinator reviewed: another one (a reply
    /// absorbed since) is `shared_message{conflict}` (D56).
    pub async fn lock_shared_terms(
        &self,
        wallet: WalletId,
        session: String,
        revision: u32,
        grant: String,
    ) -> Result<SharedOutcome, MasternodesError> {
        require_shared_sending(&self.session)?;
        check_session_id(&session)?;
        self.protx_op(move |s| async move {
            s.require_wallet(&wallet)?;
            let ctx = v24_context(&s, wallet).await?;
            let (_flight, l) = s
                .claim_loaded(
                    wallet,
                    &session,
                    SharedRole::Coordinator,
                    SharedStage::Draft,
                )
                .await?;
            if i64::from(l.session.revision) != i64::from(revision) {
                return Err(message_refusal("conflict"));
            }
            let complete = l.session.shares.iter().all(|r| {
                !r.owner_address.is_empty()
                    && !r.refund_address.is_empty()
                    && l.session.contributions.iter().any(|c| c.label == r.label)
            });
            if !complete {
                return Err(MasternodesError::SharedStage {
                    stage: "incomplete".into(),
                });
            }
            let rec = l.recorded.clone().ok_or_else(unrecorded)?;
            s.reserved_inputs(wallet, &l.row, &rec.outpoints()).await?;
            let mut frozen_session = l.session.clone();
            build::freeze(&mut frozen_session)?;
            let locked = Loaded {
                session: frozen_session,
                ..l.clone()
            };
            let unspent = s.unspent_outpoints(wallet).await?;
            let frozen = s.consent_checks(&locked, &ctx, &unspent, false, Some(&rec))?;
            s.consent_and_save(wallet, &grant, &l, locked.session, &frozen, &rec)
                .await?;
            outcome(&s, wallet, &session).await
        })
        .await
    }

    /// Coordinator: back to `draft` before `combined` (§3.1), `revision`
    /// + 1, every approval discarded.
    pub async fn unlock_shared_terms(
        &self,
        wallet: WalletId,
        session: String,
    ) -> Result<SharedOutcome, MasternodesError> {
        check_session_id(&session)?;
        self.protx_op(move |s| async move {
            s.require_wallet(&wallet)?;
            let (_flight, l) = s
                .claim_loaded(
                    wallet,
                    &session,
                    SharedRole::Coordinator,
                    SharedStage::Signing,
                )
                .await?;
            let mut next = l.session.clone();
            build::unfreeze(&mut next)?;
            s.save_shared(wallet, &l, &next, None).await?;
            outcome(&s, wallet, &session).await
        })
        .await
    }

    /// Participant (§3.2 step 4): §4's checks on the locked registration,
    /// then its consent signature under a `SharedMasternode` lease
    /// (charged 0). Returns the Approval, `revision` unchanged; an approved
    /// session returns its Approval again without signing. `consent_hash`
    /// is the session record's the participant reviewed: another one (a
    /// re-locked copy imported since) is `shared_message{conflict}` (D56).
    pub async fn approve_shared(
        &self,
        wallet: WalletId,
        session: String,
        consent_hash: String,
        grant: String,
    ) -> Result<SharedOutcome, MasternodesError> {
        require_shared_sending(&self.session)?;
        check_session_id(&session)?;
        // The record's `consent_hash`: 64 hex, compared ignoring case.
        if consent_hash.len() != 64 || !consent_hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(invalid("the consent hash is 64 hex digits"));
        }
        self.protx_op(move |s| async move {
            s.require_wallet(&wallet)?;
            let ctx = v24_context(&s, wallet).await?;
            let (_flight, l) = s
                .claim_loaded(
                    wallet,
                    &session,
                    SharedRole::Participant,
                    SharedStage::Signing,
                )
                .await?;
            if !consent_hash.eq_ignore_ascii_case(&l.session.consent_hash) {
                return Err(message_refusal("conflict"));
            }
            let rec = l.recorded.clone().ok_or_else(unrecorded)?;
            // The fence from the reservation's re-check (D50) to the write.
            let _fence = s.coin_fence(wallet).await?;
            s.reserved_inputs(wallet, &l.row, &rec.outpoints()).await?;
            if l.own_approval() {
                return outcome(&s, wallet, &session).await;
            }
            if !participant_services_ok(&l.session.terms.core_p2p_addrs) {
                return Err(unsupported(Some("service")));
            }
            let unspent = s.unspent_outpoints(wallet).await?;
            let frozen = s.consent_checks(&l, &ctx, &unspent, false, None)?;
            s.consent_and_save(wallet, &grant, &l, l.session.clone(), &frozen, &rec)
                .await?;
            outcome(&s, wallet, &session).await
        })
        .await
    }

    /// Participant (§3.2 step 5) †: `unsupported` while sending is off
    /// ([`SHARED_SENDING`]). Re-checks the reservation (D17) and §4,
    /// charges `I − C` (D18), signs only its own inputs (SIGHASH_ALL), saves
    /// the signed copy with `out_at` before returning the Signed
    /// Contribution, the coin fence held from the re-check to that write.
    pub async fn sign_shared_funding(
        &self,
        wallet: WalletId,
        session: String,
        grant: String,
    ) -> Result<SharedOutcome, MasternodesError> {
        require_shared_sending(&self.session)?;
        check_session_id(&session)?;
        let sending = self.require_sending();
        self.protx_op(move |s| async move {
            s.require_wallet(&wallet)?;
            sending?;
            let ctx = v24_context(&s, wallet).await?;
            let (_flight, l) = s
                .claim_loaded(
                    wallet,
                    &session,
                    SharedRole::Participant,
                    SharedStage::Combined,
                )
                .await?;
            let rec = l.recorded.clone().ok_or_else(unrecorded)?;
            // The fence from the reservation's re-check to the `out_at`
            // write, as a send holds it from its coin read through signing.
            let _fence = s.coin_fence(wallet).await?;
            let own = s.reserved_inputs(wallet, &l.row, &rec.outpoints()).await?;
            let unspent = s.unspent_outpoints(wallet).await?;
            let frozen = s.consent_checks(&l, &ctx, &unspent, true, None)?;
            // D56 at the funding step: the copy is the one this wallet
            // approved (D65).
            let approved = l.approved.as_ref().map(|a| a.consent_hash.as_str());
            if approved != Some(ProRegTxV3::display_hash(&frozen.consent_hash).as_str()) {
                return Err(message_refusal("conflict"));
            }
            s.sign_funding(wallet, &grant, &l, &frozen.tx, &own, rec.debit())
                .await?;
            outcome(&s, wallet, &session).await
        })
        .await
    }

    /// Coordinator (§3.1 step 5) †: `unsupported` while sending is off
    /// ([`SHARED_SENDING`]). At `combined`, once every other
    /// party's inputs are signed (`shared_stage{stage: "unsigned"}`
    /// otherwise), signs its own last (D24), charged its debit (D18), saves
    /// the complete registration with `out_at` and hands it off through the
    /// fence (§6.3). At `sent`, hands the saved bytes off again (a resend,
    /// charged the debit, D71). Returns the Final Record; the hand-off's failure is
    /// the session's `last_error`.
    pub async fn send_shared_registration(
        &self,
        wallet: WalletId,
        session: String,
        grant: String,
    ) -> Result<SharedOutcome, MasternodesError> {
        require_shared_sending(&self.session)?;
        check_session_id(&session)?;
        let sending = self.require_sending();
        self.protx_op(move |s| async move {
            s.require_wallet(&wallet)?;
            sending?;
            let ctx = v24_context(&s, wallet).await?;
            let _flight = s.claim_shared_session(wallet, &session)?;
            let l = s.shared_loaded(wallet, &session).await?;
            if l.role != SharedRole::Coordinator {
                return Err(MasternodesError::SharedStage {
                    stage: store::role_name(l.role).into(),
                });
            }
            // The fence from the reservation's re-check through the
            // hand-off (§6.3).
            let fence = s.coin_fence(wallet).await?;
            let chain = s.shared_chain(wallet).await?;
            match store::derive_stage(&l, &chain) {
                SharedStage::Combined => {
                    s.send_registration(wallet, &grant, &l, &ctx, fence).await?
                }
                // The user's exit stands: an abandoned registration isn't
                // handed off again (D72).
                SharedStage::Sent if l.row.abandon_txid.is_some() => {
                    return Err(MasternodesError::SharedStage {
                        stage: "abandoned".into(),
                    });
                }
                SharedStage::Sent => {
                    s.resend_registration(wallet, &grant, &l, &chain, fence)
                        .await?
                }
                stage => return Err(stage_refusal(stage)),
            }
            outcome(&s, wallet, &session).await
        })
        .await
    }

    /// The exit from a session that may be out (§9.3, D26) †: `unsupported`
    /// while sending is off ([`SHARED_SENDING`]). Refused `abandoning`
    /// while its last abandon spend may be out; then spends every reserved
    /// coin the wallet holds unspent, when they include every input that
    /// spend took (MG-10 §4.4 changes 2 and 4), to a fresh address of its
    /// own under its own lease (charged the fee), through the fence,
    /// `abandon_txid` saved first. The row is kept and reads
    /// `conflicted` once that spend is in a block (`confirmed` if the
    /// registration won); its locks are released then (§11). A session not
    /// out is discarded instead (`shared_stage{stage}`), as is one already
    /// settled. One whose envelope no longer parses is refused before
    /// anything is spent, as `shared_session` refuses it: its record can't
    /// be returned, so `abandon_unreadable_shared_session` is its exit.
    pub async fn abandon_shared_session(
        &self,
        wallet: WalletId,
        session: String,
        grant: String,
    ) -> Result<SharedSession, MasternodesError> {
        check_session_id(&session)?;
        let sending = self.require_sending();
        let can_send = self.shared_can_send();
        self.protx_op(move |s| async move {
            s.require_wallet(&wallet)?;
            sending?;
            let _flight = s.claim_shared_session(wallet, &session)?;
            let row = s
                .shared_row(wallet, &session)
                .await?
                .ok_or(MasternodesError::SharedSessionNotFound)?;
            if row.kind == together::KIND {
                // Nothing of a dissolve-together session is this wallet's
                // to spend back (D95).
                return Err(invalid("not a registration session"));
            }
            if !parses(&row, s.network.core_network()) {
                return Err(unparsed());
            }
            if row.kind == key_change::KIND {
                s.abandon_key_change(wallet, &grant, row).await?;
                return s.recovered(wallet, &session, can_send).await;
            }
            let stage = s.stored_stage(wallet, &row).await?;
            if row.out_at.is_none() || recovery::settled_stage(stage, false) {
                return Err(stage_refusal(stage));
            }
            s.check_not_abandoning(wallet, &row).await?;
            let fence = s.coin_fence(wallet).await?;
            s.abandon_session(wallet, &grant, &row, fence).await?;
            s.recovered(wallet, &session, can_send).await
        })
        .await
    }

    /// The latest abandon spend of a session that may be out, its saved
    /// bytes handed off again (MG-10 §4.4 change 4) †: `unsupported` while
    /// sending is off ([`SHARED_SENDING`]). In `abandon_shared_session`'s
    /// order: a dissolve-together session is `invalid_argument`, a key
    /// change's approver `shared_stage{stage: "participant"}`; a settled
    /// session (`confirmed`, `conflicted`, a key change's `dead`) and one
    /// not out are `shared_stage{stage}`; then with no abandon spend signed
    /// the out stage (`sent` / `funding_signed`), a legacy spend with no
    /// bytes `legacy`, one abandoned in Activity `abandon_cancelled`, one
    /// definitely refused `abandon_refused`; then `legacy` when neither its
    /// log entry nor the wallet's coins show its fee; then another pending
    /// spend holding one of its inputs. Charged the spend's fee; the hand-off
    /// runs as a replay, whose refusal never reads as its first.
    pub async fn resend_shared_abandon(
        &self,
        wallet: WalletId,
        session: String,
        grant: String,
    ) -> Result<SharedSession, MasternodesError> {
        check_session_id(&session)?;
        let sending = self.require_sending();
        let can_send = self.shared_can_send();
        self.protx_op(move |s| async move {
            s.require_wallet(&wallet)?;
            sending?;
            let _flight = s.claim_shared_session(wallet, &session)?;
            let row = s
                .shared_row(wallet, &session)
                .await?
                .ok_or(MasternodesError::SharedSessionNotFound)?;
            if row.kind == together::KIND {
                return Err(invalid("not a registration session"));
            }
            let key_change = row.kind == key_change::KIND;
            let stage = match key_change {
                true => {
                    let k = key_change::KeyChange::of(row.clone(), s.network.core_network())?;
                    if k.funded.is_none() {
                        return Err(key_change::not_funder());
                    }
                    s.key_change_stage(wallet, &k).await?
                }
                false => s.stored_stage(wallet, &row).await?,
            };
            if row.out_at.is_none() || recovery::settled_stage(stage, key_change) {
                return Err(stage_refusal(stage));
            }
            s.resend_abandon(wallet, &grant, &row).await?;
            s.recovered(wallet, &session, can_send).await
        })
        .await
    }

    /// `abandon_shared_session` for a session whose envelope no longer
    /// parses (D57) †: `unsupported` while sending is off. Read from its
    /// row alone: a registration or key change with `out_at` set
    /// (`shared_stage` naming the role's out stage otherwise, as an
    /// unparsed row reads), not settled by its stored columns
    /// (`shared_stage{stage: "confirmed" | "conflicted"}`), spends every
    /// reserved coin the wallet holds back to it by `abandon_shared_session`'s
    /// coin test, charged its fee (`UnreadableSession.abandon_charge`).
    /// The follower releases its locks once that spend is buried. A
    /// dissolve-together session is `invalid_argument`, as is one that
    /// parses (`abandon_shared_session` is its exit). Returns the row's
    /// listing as `unreadable_shared_sessions` reads it.
    pub async fn abandon_unreadable_shared_session(
        &self,
        wallet: WalletId,
        session: String,
        grant: String,
    ) -> Result<UnreadableSession, MasternodesError> {
        check_session_id(&session)?;
        let sending = self.require_sending();
        self.protx_op(move |s| async move {
            s.require_wallet(&wallet)?;
            sending?;
            let _flight = s.claim_shared_session(wallet, &session)?;
            let row = s
                .shared_row(wallet, &session)
                .await?
                .ok_or(MasternodesError::SharedSessionNotFound)?;
            if row.kind == together::KIND {
                return Err(invalid("not a registration session"));
            }
            if parses(&row, s.network.core_network()) {
                return Err(invalid("the session reads: abandon_shared_session"));
            }
            if row.out_at.is_none() {
                return Err(stage_refusal(store::out_stage(store::role_of(&row.role))));
            }
            if let Some(stage) = settled_by_columns(&row, &s.shared_chain(wallet).await?) {
                return Err(stage_refusal(stage));
            }
            s.check_not_abandoning(wallet, &row).await?;
            let fence = s.coin_fence(wallet).await?;
            s.abandon_session(wallet, &grant, &row, fence).await?;
            let row = s
                .shared_row(wallet, &session)
                .await?
                .ok_or(MasternodesError::SharedSessionNotFound)?;
            Ok(
                s.unreadable_listing(wallet, &row, &s.shared_chain(wallet).await?)
                    .await,
            )
        })
        .await
    }

    /// Deletes a session nothing of which may be out (D17) and unlocks its
    /// coins; one that may be out is `shared_stage{stage}`. Both are read
    /// from the stored row, so a session whose envelope no longer parses
    /// can still be discarded (D57).
    pub async fn discard_shared_session(
        &self,
        wallet: WalletId,
        session: String,
    ) -> Result<(), MasternodesError> {
        check_session_id(&session)?;
        self.protx_op(move |s| async move {
            s.require_wallet(&wallet)?;
            let _flight = s.claim_shared_session(wallet, &session)?;
            let row = s
                .shared_row(wallet, &session)
                .await?
                .ok_or(MasternodesError::SharedSessionNotFound)?;
            if row.kind == key_change::KIND {
                s.key_change_discard(wallet, &row).await?;
            }
            let out = match row.kind == together::KIND {
                true => s.together_discard(wallet, row).await?,
                false if !may_discard(&row) => {
                    return Err(stage_refusal(s.stored_stage(wallet, &row).await?));
                }
                false => None,
            };
            let (w, id) = (wallet.to_string(), session.clone());
            let evidence = recovery::imported_evidence_key(&id);
            let deleted = s
                .appdb_op(move |db| {
                    let now = crate::coins::now_secs();
                    let removed = match out {
                        Some(txid) => db.delete_out_shared_session_durable(&w, &id, &txid, now)?,
                        None => db.delete_unsent_shared_session_durable(&w, &id, now)?,
                    };
                    if removed && db.setting(&w, &evidence)?.is_some() {
                        db.set_setting_durable(&w, &evidence, None)?;
                    }
                    Ok(removed)
                })
                .await?;
            if !deleted {
                return Err(MasternodesError::SharedSessionNotFound);
            }
            s.masternodes.local_change();
            s.hub.pump.mark_balances(wallet);
            Ok(())
        })
        .await
    }

    /// The ProUpShareTx this wallet would build for one of its shares
    /// (§5.1, D29, D31): from the registration of a confirmed session of
    /// the wallet, Core's rules run on it. Issues, locks and signs nothing.
    pub async fn preview_update_share(
        &self,
        wallet: WalletId,
        request: UpdateShareRequest,
    ) -> Result<UpdateSharePreview, MasternodesError> {
        let hash = parse_pro_tx_hash(&request.pro_tx_hash)?;
        self.protx_op(move |s| async move {
            check_reward(&request.reward, s.network.core_network())?;
            s.require_wallet(&wallet)?;
            let ctx = v24_context(&s, wallet).await?;
            let fence = s.coin_fence(wallet).await?;
            let plan = s
                .plan_share_update(wallet, &request, hash, &ctx, &fence, false)
                .await?;
            drop(fence);
            let reward_address = match &request.reward {
                RewardChoice::NewAddress => None,
                _ => Some(plan.mn_terms.payout_address.clone()).filter(|a| !a.is_empty()),
            };
            Ok(UpdateSharePreview {
                pro_tx_hash: display_hex(&hash),
                share_index: request.share_index,
                reward_address,
                reward_is_refund: plan.reward_script == plan.refund_script,
                fee: plan.funding.fee,
                total_debit: plan.funding.fee,
            })
        })
        .await
    }

    /// A reward change (§5.1, §6.3) †: `unsupported` while sending is off
    /// ([`SHARED_SENDING`]). [`Self::preview_update_share`]'s
    /// ProUpShareTx, signed by the share's keychain owner key and paid by
    /// the wallet's coins under one `SharedMasternode` lease charged the
    /// fee, then sent as an MG-04 operation of kind `update_share`: saved
    /// with its input locks before the hand-off, its outcome the
    /// operation's state. `masternodes.update_pending{operation}` while
    /// another reward change of the masternode may still be mined (D23).
    pub async fn update_share(
        &self,
        wallet: WalletId,
        request: UpdateShareRequest,
        grant: String,
    ) -> Result<ProTxOperation, MasternodesError> {
        require_shared_sending(&self.session)?;
        let hash = parse_pro_tx_hash(&request.pro_tx_hash)?;
        let sending = self.require_sending();
        self.protx_op(move |s| async move {
            check_reward(&request.reward, s.network.core_network())?;
            s.require_wallet(&wallet)?;
            sending?;
            s.send_share_update(wallet, request, hash, &grant).await
        })
        .await
    }

    /// The unilateral ProDisTx this wallet would send now for one of its
    /// shares (§5, §8): Core's `BuildDissolution` output for the share as
    /// actor, with the penalty `DissolveShared` picks at the next height,
    /// from the registration of a confirmed session of the wallet; the fee
    /// at least the relay minimum for its size and Core's rules run on it.
    /// Signs nothing.
    pub async fn preview_dissolve(
        &self,
        wallet: WalletId,
        request: DissolveRequest,
    ) -> Result<DissolvePreview, MasternodesError> {
        let hash = parse_pro_tx_hash(&request.pro_tx_hash)?;
        dissolve::check_request(&request)?;
        self.protx_op(move |s| async move {
            s.require_wallet(&wallet)?;
            let ctx = v24_context(&s, wallet).await?;
            let plan = s.plan_dissolve(wallet, &request, hash, &ctx).await?;
            Ok(DissolvePreview {
                early: plan.early,
                penalty: plan.penalty,
                fee: request.fee,
                valid_from_height: plan.valid_from_height,
                returns: plan.returns,
                warnings: plan.warnings,
                total_debit: plan.penalty + request.fee,
            })
        })
        .await
    }

    /// Dissolve now (§5, §6.3) †: `unsupported` while sending is off
    /// ([`SHARED_SENDING`]). [`Self::preview_dissolve`]'s ProDisTx, signed
    /// by the share's keychain owner key under one `Dissolution` lease
    /// charged what the share gives up (the penalty and the fee), then
    /// sent as an MG-04 operation of kind `dissolve`, saved before the
    /// hand-off. `masternodes.update_pending{operation}` while a reward
    /// change or another dissolution of the masternode may still be mined
    /// (D23).
    pub async fn dissolve(
        &self,
        wallet: WalletId,
        request: DissolveRequest,
        grant: String,
    ) -> Result<ProTxOperation, MasternodesError> {
        let hash = parse_pro_tx_hash(&request.pro_tx_hash)?;
        dissolve::check_request(&request)?;
        let sending = self.require_sending();
        self.protx_op(move |s| async move {
            s.require_wallet(&wallet)?;
            sending?;
            s.send_dissolve(wallet, request, hash, &grant).await
        })
        .await
    }

    /// Signs both standby variants paying `fee` (one when the penalty is
    /// 0) for each of this wallet's shares of the masternode and stores
    /// them (§9.4, D21) †: `unsupported` while sending is off
    /// ([`SHARED_SENDING`]). One `Dissolution` lease is charged what the
    /// immediate variants give up, the penalty and the fee per share
    /// (§6.3). Returns the masternode's standbys.
    pub async fn create_standby(
        &self,
        wallet: WalletId,
        pro_tx_hash: String,
        fee: u64,
        grant: String,
    ) -> Result<Vec<Standby>, MasternodesError> {
        let hash = parse_pro_tx_hash(&pro_tx_hash)?;
        dissolve::check_request(&DissolveRequest {
            pro_tx_hash,
            share_index: 0,
            fee,
        })?;
        let sending = self.require_sending();
        self.protx_op(move |s| async move {
            s.require_wallet(&wallet)?;
            sending?;
            s.create_standbys(wallet, hash, fee, &grant).await
        })
        .await
    }

    /// The wallet's standbys of the masternode, by share and fee: their
    /// descriptions, never their bytes (m-22).
    pub async fn standby(
        &self,
        wallet: WalletId,
        pro_tx_hash: String,
    ) -> Result<Vec<Standby>, MasternodesError> {
        let hash = parse_pro_tx_hash(&pro_tx_hash)?;
        self.protx_op(move |s| async move {
            s.require_wallet(&wallet)?;
            s.standbys(wallet, hash).await
        })
        .await
    }

    /// Core's file of the standby of `share` paying `fee` (§9.4, D22) †:
    /// the signed bytes leave the wallet, so it takes a `MasternodeOp{0}`
    /// "Dissolution" grant and charges nothing (m-22, D21).
    pub async fn export_standby(
        &self,
        wallet: WalletId,
        pro_tx_hash: String,
        share: u16,
        fee: u64,
        grant: String,
    ) -> Result<StandbyFile, MasternodesError> {
        self.export_standby_at(
            wallet,
            pro_tx_hash,
            share,
            fee,
            grant,
            crate::coins::now_secs(),
        )
        .await
    }

    /// [`Self::export_standby`] with `now` the clock the file's date is
    /// estimated from (the tests freeze it).
    pub(crate) async fn export_standby_at(
        &self,
        wallet: WalletId,
        pro_tx_hash: String,
        share: u16,
        fee: u64,
        grant: String,
        now: u64,
    ) -> Result<StandbyFile, MasternodesError> {
        let hash = parse_pro_tx_hash(&pro_tx_hash)?;
        let sending = self.require_sending();
        self.protx_op(move |s| async move {
            s.require_wallet(&wallet)?;
            sending?;
            s.export_standby(wallet, hash, share, fee, &grant, now)
                .await
        })
        .await
    }

    /// Sends a variant of the stored standby of `share` paying `fee` as an
    /// operation of kind `dissolve` (§9.4) †: `unsupported` while sending
    /// is off ([`SHARED_SENDING`]). The full variant before it is valid is
    /// `shared_too_early`; the immediate one once the full one is valid
    /// and stored is `shared_stage{full_valid}` (m-20). D23 holds it as it
    /// holds `dissolve`.
    pub async fn send_standby(
        &self,
        wallet: WalletId,
        pro_tx_hash: String,
        share: u16,
        fee: u64,
        variant: StandbyVariant,
        grant: String,
    ) -> Result<ProTxOperation, MasternodesError> {
        let hash = parse_pro_tx_hash(&pro_tx_hash)?;
        let sending = self.require_sending();
        self.protx_op(move |s| async move {
            s.require_wallet(&wallet)?;
            sending?;
            s.send_standby(wallet, hash, share, fee, variant, &grant)
                .await
        })
        .await
    }

    /// Prepares the unanimous dissolution of a shared masternode (§3.3,
    /// `protx shared_dissolve_prepare`) with `share_index` the actor, one
    /// of this wallet's shares, paying `fee`, and signs every share of this
    /// wallet under one `Dissolution` lease charged the fee (§6.3) †:
    /// `unsupported` while sending is off ([`SHARED_SENDING`]). Returns the
    /// session (this wallet its coordinator) and its Request.
    pub async fn start_dissolve_together(
        &self,
        wallet: WalletId,
        request: DissolveRequest,
        grant: String,
    ) -> Result<SharedOutcome, MasternodesError> {
        let hash = parse_pro_tx_hash(&request.pro_tx_hash)?;
        dissolve::check_request(&request)?;
        let sending = self.require_sending();
        self.protx_op(move |s| async move {
            s.require_wallet(&wallet)?;
            sending?;
            s.start_together(wallet, request, hash, &grant).await
        })
        .await
    }

    /// Prepares a change of a shared masternode's registrar keys
    /// (`protx shared_update_registrar_prepare`, §3.3): each key kept or
    /// set, the fee inputs reserved and locked, the list's keys recorded as
    /// the base (D25), and this wallet's shares signed under a
    /// `SharedMasternode` lease charged 0 (D100). Returns the session (this
    /// wallet its funder) and its Request.
    pub async fn start_key_change(
        &self,
        wallet: WalletId,
        request: KeyChangeRequest,
        grant: String,
    ) -> Result<SharedOutcome, MasternodesError> {
        require_shared_sending(&self.session)?;
        let hash = parse_pro_tx_hash(&request.pro_tx_hash)?;
        self.protx_op(move |s| async move {
            s.require_wallet(&wallet)?;
            s.start_key_change_session(wallet, request, hash, &grant)
                .await
        })
        .await
    }

    /// Signs this wallet's unsigned shares of a maintenance session †. A
    /// dissolve-together session's under one `Dissolution` lease charged
    /// the fee when the actor share is this wallet's, else 0 (§6.3); a
    /// request another wallet prepared that takes its fee from this
    /// wallet's share is `shared_actor_fee{fee}` unless `accept_actor_fee`
    /// (m-15). A key change's under a `SharedMasternode` lease charged 0,
    /// refused `shared_message{stale}` once the list moved off its base
    /// (D25, D100); `accept_actor_fee` isn't read. Returns the session and
    /// its Reply.
    pub async fn approve_maintenance(
        &self,
        wallet: WalletId,
        session: String,
        grant: String,
        accept_actor_fee: bool,
    ) -> Result<SharedOutcome, MasternodesError> {
        check_session_id(&session)?;
        let sending = self.require_sending();
        self.protx_op(move |s| async move {
            s.require_wallet(&wallet)?;
            sending?;
            if s.is_key_change(wallet, &session).await? {
                require_shared_sending(&s)?;
                return s.approve_key_change(wallet, &session, &grant).await;
            }
            s.approve_together(wallet, &session, &grant, accept_actor_fee)
                .await
        })
        .await
    }

    /// Sends a complete maintenance session † (D99). A dissolve-together
    /// session is combined and sent as an MG-04 operation of kind
    /// `dissolve` (D95), charged nothing (the approvals were). A key change
    /// is sent by its funder alone: the signatures inserted, its fee inputs
    /// signed again, charged the fee, the session itself the record
    /// (`MaintenanceSent::Session`); a key change already `sent` is resent.
    /// D23 holds either.
    pub async fn send_maintenance(
        &self,
        wallet: WalletId,
        session: String,
        grant: String,
    ) -> Result<MaintenanceSent, MasternodesError> {
        check_session_id(&session)?;
        let sending = self.require_sending();
        self.protx_op(move |s| async move {
            s.require_wallet(&wallet)?;
            sending?;
            if s.is_key_change(wallet, &session).await? {
                require_shared_sending(&s)?;
                return s.send_key_change(wallet, &session, &grant).await;
            }
            let operation = s.send_together(wallet, &session, &grant).await?;
            Ok(MaintenanceSent::Operation {
                operation: Box::new(operation),
            })
        })
        .await
    }
}

impl NetworkSession {
    /// One session of the wallet with its recovery (MG-10 §4.4 EP 4).
    async fn recovered(
        &self,
        wallet: WalletId,
        id: &str,
        can_send: bool,
    ) -> Result<SharedSession, MasternodesError> {
        let mut session = if self.is_together(wallet, id).await? {
            self.together_outcome(wallet, id).await?.session
        } else if self.is_key_change(wallet, id).await? {
            self.key_change_outcome(wallet, id).await?.session
        } else {
            self.shared_view(wallet, id).await?
        };
        self.fill_recovery(wallet, std::slice::from_mut(&mut session), can_send)
            .await;
        Ok(session)
    }

    /// What a call that signs or changes a stored session begins with, in
    /// §7's order: the session marked in flight, read back, the caller's
    /// role, and the stage it must be at.
    async fn claim_loaded(
        self: &Arc<Self>,
        wallet: WalletId,
        id: &str,
        role: SharedRole,
        stage: SharedStage,
    ) -> Result<(InFlight, Loaded), MasternodesError> {
        let flight = self.claim_shared_session(wallet, id)?;
        let l = self.shared_loaded(wallet, id).await?;
        if l.role != role {
            return Err(MasternodesError::SharedStage {
                stage: store::role_name(l.role).into(),
            });
        }
        let chain = self.shared_chain(wallet).await?;
        let current = store::derive_stage(&l, &chain);
        if current != stage {
            return Err(stage_refusal(current));
        }
        Ok((flight, l))
    }

    /// A `SharedMasternode` lease on `grant`.
    async fn shared_lease(
        self: &Arc<Self>,
        wallet: WalletId,
        grant: &str,
    ) -> Result<Lease, MasternodesError> {
        Ok(self
            .begin_lease(wallet, FlowKind::SharedMasternode, &[grant.to_string()])
            .await
            .map_err(PlatformError::from)?)
    }

    /// [`Self::sign_consent`] on `next` (a copy of the registration `l`
    /// holds), saved over `l` with the terms it now approves.
    async fn consent_and_save(
        self: &Arc<Self>,
        wallet: WalletId,
        grant: &str,
        l: &Loaded,
        mut next: Session,
        frozen: &Frozen,
        rec: &store::Recorded,
    ) -> Result<(), MasternodesError> {
        self.sign_consent(wallet, grant, &mut next, frozen, rec)
            .await?;
        let approved = Approved {
            terms: terms_view(&next),
            consent_hash: next.consent_hash.clone(),
        };
        self.save_shared(wallet, l, &next, Some(&approved)).await
    }

    /// This wallet's consent signature on `session`'s frozen registration
    /// (§4) under its own `SharedMasternode` lease, charged 0 (§6.3): the
    /// vault's shared signer by the share's keychain owner key, checked
    /// before it is added.
    async fn sign_consent(
        self: &Arc<Self>,
        wallet: WalletId,
        grant: &str,
        session: &mut Session,
        frozen: &Frozen,
        rec: &store::Recorded,
    ) -> Result<(), MasternodesError> {
        let lease = self.shared_lease(wallet, grant).await?;
        let result = (|| {
            let (_, signer) = lease
                .charge_tx_signer(BudgetPurpose::Masternode, 0)
                .map_err(|e| lease_failure(e, 0))?;
            let sig = signer
                .sign_shared_consent(rec.owner_index, &frozen.tx.to_bytes())
                .map_err(signer_refusal)?;
            let b64 = encode_base64(&sig);
            let share = rec.share_index as i32;
            if !verify_consent_signature(frozen, share, &b64) {
                return Err(MasternodesError::ShareNotMine);
            }
            add_signature(session, frozen, share, &b64)
                .map_err(|_| bad_signature(Some(share as u16)))?;
            Ok(())
        })();
        lease.end();
        result
    }

    /// The participant's funding signatures (D17, D18): `debit` charged to
    /// the lease's masternode budget before signing, this wallet's inputs
    /// signed, the signed copy saved with `out_at` before anything is
    /// returned, then the envelope.
    async fn sign_funding(
        self: &Arc<Self>,
        wallet: WalletId,
        grant: &str,
        l: &Loaded,
        tx: &SpecialTx,
        own: &[build::OwnInput],
        debit: u64,
    ) -> Result<(), MasternodesError> {
        let lease = self.shared_lease(wallet, grant).await?;
        let result = async {
            let (charge, signer) = lease
                .charge_tx_signer(BudgetPurpose::Masternode, debit)
                .map_err(|e| lease_failure(e, debit))?;
            let signed = match build::sign_own_inputs(tx, own, &signer).await {
                Ok(signed) => signed,
                Err(e) => {
                    lease.refund(BudgetPurpose::Masternode, charge);
                    return Err(e);
                }
            };
            let bytes = signed.to_bytes();
            let txid = signed.txid().to_string();
            let (w, id) = (wallet.to_string(), l.row.id.clone());
            let out = self
                .appdb_op(move |db| {
                    db.mark_shared_session_out_durable(
                        &w,
                        &id,
                        &bytes,
                        &txid,
                        crate::coins::now_secs(),
                    )
                })
                .await;
            // Nothing saved, so nothing returned: the charge goes back.
            let saved = match out {
                Ok(true) => Ok(()),
                Ok(false) => Err(MasternodesError::SharedStage {
                    stage: "funding_signed".into(),
                }),
                Err(e) => Err(e.into()),
            };
            if let Err(e) = saved {
                lease.refund(BudgetPurpose::Masternode, charge);
                return Err(e);
            }
            #[cfg(test)]
            super::protx::ops::crash_at(self, super::protx::ops::CrashPoint::SharedOut)?;
            let mut next = l.session.clone();
            next.protx = hex::encode(signed.to_bytes());
            if signed.input.iter().all(|i| !i.script_sig.is_empty()) {
                next.stage = next.stage.max(Stage::FundingSigned);
            }
            self.save_shared(wallet, l, &next, l.approved.as_ref())
                .await
        }
        .await;
        lease.end();
        result
    }
}
