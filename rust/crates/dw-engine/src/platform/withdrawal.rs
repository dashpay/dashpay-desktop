//! Credit withdrawal (DP6-02; design `docs/design/DP6-02-withdraw-credits.md`):
//! an IdentityCreditWithdrawal from one of the wallet's identities to a
//! Core address, its quote, and the identity's recent withdrawals, behind
//! the facade calls of `credits.rs`. Not part of the facade.
//!
//! Every figure is Platform's at the network's protocol version (D2–D5):
//!
//! - **The range.** Drive's basic structure checks (`identity_credit_withdrawal/structure`):
//!   from `min_withdrawal_amount` (plus the asset unlock's Core fee from
//!   structure v2, `min_withdrawal_amount_with_core_fee`) up to
//!   `max_withdrawal_amount`, raised where needed so the payout clears
//!   Core's dust threshold: a payout below it is signed and never mined,
//!   and Platform keeps its credits (`WithdrawalStatus::FAILED`).
//! - **The fee reserve.** Drive refuses a withdrawal whose identity holds
//!   less than the amount plus dpp's `calculate_min_required_fee`, then
//!   meters the fee and refuses it if it exceeds what the amount leaves.
//!   The reserve is the larger of that minimum and a bound on the metered
//!   fee (`credit_costs::withdrawal_metered_bound`), so "Max" is the
//!   balance less the reserve, in whole duffs.
//! - **The payout.** Platform's own conversion of the withdrawal document
//!   Drive would write (`try_into_asset_unlock_base_transaction_info`): the
//!   credits in duffs, less the Core fee where the version carves it out.
//!
//! A withdrawal signs with a CRITICAL ECDSA TRANSFER key
//! (`requests::flow_keys`), never the OWNER key (Platform refuses an OWNER
//! key paying to an address of the user's choice), at Core fee rate 1 and
//! pooling `Never` (the SDK's choices; Drive accepts no other pooling). It
//! runs under the identity's write lock, from before the grant is redeemed,
//! after the money gate (rule 5, DP3-04), in a `Withdraw` lease charged the
//! amount plus the reserve.
//!
//! Once the transition is signed it may have landed whatever the broadcast
//! answered (D21, D24). It counts as executed only on proved evidence: the
//! identity's proved balance down by at least the amount from the one read
//! under the lock, or the withdrawal's document, whose id the transition
//! fixes (Drive's entropy is the nonce and the output script), read back
//! with the amount. A refusal Platform answered with no such document is
//! that refusal; any other answer is `platform.broadcast_unknown` naming
//! the document, and nothing retries it. The nonce is never the SDK's
//! cache's ([`WithdrawalNonces`]): a later withdrawal of the session first
//! reads back the unconfirmed one's documents (one there executed, and the
//! new one is refused as `credits.withdrawal_landed`), then signs at its
//! nonce while Platform would still take it, so at most one of them
//! executes.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::future::Future;
use std::str::FromStr;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use dash_sdk::drive::query::{OrderClause, WhereClause, WhereOperator};
use dash_sdk::platform::transition::broadcast::BroadcastStateTransition;
use dash_sdk::platform::{DocumentQuery, Fetch, FetchMany};
use dash_sdk::query_types::{AddressInfo, IdentityBalance, IdentityNonceFetcher};
use dpp::address_funds::PlatformAddress;
use dpp::balances::credits::CREDITS_PER_DUFF;
use dpp::dashcore::{Address, Network, ScriptBuf};
use dpp::data_contract::DataContract;
use dpp::document::{Document, DocumentV0, DocumentV0Getters};
use dpp::identity::accessors::IdentityGettersV0;
use dpp::identity::core_script::CoreScript;
use dpp::identity::identity_nonce::{
    IDENTITY_NONCE_VALUE_FILTER, MAX_MISSING_IDENTITY_REVISIONS, validate_identity_nonce_update,
    validate_new_identity_nonce,
};
use dpp::identity::signer::Signer;
use dpp::identity::{Identity, IdentityPublicKey};
use dpp::platform_value::btreemap_extensions::BTreeValueMapHelper;
use dpp::platform_value::string_encoding::Encoding;
use dpp::platform_value::{Value, platform_value};
use dpp::prelude::Identifier;
use dpp::state_transition::StateTransition;
use dpp::state_transition::StateTransitionEstimatedFeeValidation;
use dpp::state_transition::identity_credit_withdrawal_transition::IdentityCreditWithdrawalTransition;
use dpp::state_transition::identity_credit_withdrawal_transition::MIN_CORE_FEE_PER_BYTE;
use dpp::state_transition::identity_credit_withdrawal_transition::methods::{
    IdentityCreditWithdrawalTransitionMethodsV0, PreferredKeyPurposeForSigningWithdrawal,
};
use dpp::state_transition::identity_credit_withdrawal_transition::v1::IdentityCreditWithdrawalTransitionV1;
use dpp::state_transition::proof_result::StateTransitionProofResult;
use dpp::system_data_contracts::withdrawals_contract::v1::document_types::withdrawal;
use dpp::system_data_contracts::withdrawals_contract::{self, WithdrawalStatus as DocStatus};
use dpp::system_data_contracts::{SystemDataContract, load_system_data_contract};
use dpp::version::PlatformVersion;
use dpp::withdrawal::{Pooling, min_withdrawal_amount_with_core_fee};
use platform_wallet::PlatformWallet;

use super::app_connect::{DisconnectNonceKind, HeldDisconnect};
use super::app_sign::HeldNonce;
use super::credit_costs::withdrawal_metered_bound;
use super::credits::{
    WithdrawAmount, WithdrawOutcome, WithdrawQuote, Withdrawal, WithdrawalStatus,
};
use super::errors::{ContactError, CreditsError, IdentityError, PlatformError};
use super::flows::{FlowKind, GrantRequest};
use super::identity::KeyPurpose;
use super::identity_writes::identity_locks;
use super::money_gate::Subject;
use super::registration_flow::parse_identity;
use super::requests::{flow_signer, leased, write_lease, write_permit};
use super::unconfirmed::{self, Row, Undelivered, Write};
use super::used_nonce::{self, used};
use crate::events::unix_now;
use crate::{NetworkSession, WalletId};

/// The Core fee rate the withdrawal asks for, in duffs per byte: Platform's
/// minimum, as the SDK's default (D5).
pub(crate) const CORE_FEE_PER_BYTE: u32 = MIN_CORE_FEE_PER_BYTE;
/// The withdrawals a `withdrawals` read returns at most, newest first.
const RECENT_WITHDRAWALS: u32 = 20;

/// Documents per page of [`SdkWithdrawals`]'s read.
const WITHDRAWALS_PAGE: u32 = 100;

/// Why a signed withdrawal's broadcast failed.
#[derive(Debug)]
pub(crate) enum Unsent {
    /// Platform answered with a refusal (its check or its execution): the
    /// withdrawal did not happen.
    Refused(PlatformError),
    /// No answer that says: it may have landed.
    Unknown(PlatformError),
}

/// What a withdrawal asks of Platform, behind a seam (as `RequestNet`):
/// [`SdkWithdrawals`] asks the SDK; `withdrawal_tests.rs` scripts it.
pub(crate) trait WithdrawNet: Send + Sync {
    /// The network's protocol version, as the SDK last proved it: the
    /// SDK's seed until a proved read ratchets it, so read it after one.
    fn version(&self) -> &'static PlatformVersion;
    /// The identity's credits, proved; `None` when Platform does not know it.
    fn balance(
        &self,
        id: Identifier,
    ) -> impl Future<Output = Result<Option<u64>, PlatformError>> + Send;
    /// The identity's credits, proved, and the block height of the proof.
    fn balance_at(
        &self,
        id: Identifier,
    ) -> impl Future<Output = Result<(Option<u64>, u64), PlatformError>> + Send;
    /// The identity's nonce as Drive stores it (the newest nonce and the
    /// missing-revision bits above it), proved, and the block height of
    /// the proof; 0 when Platform has none. Never the SDK's cache (D24).
    fn nonce_state(
        &self,
        id: Identifier,
    ) -> impl Future<Output = Result<(u64, u64), PlatformError>> + Send;
    /// Broadcasts `transition` and waits for its result: the identity's new
    /// balance, proved.
    fn broadcast(
        &self,
        transition: StateTransition,
    ) -> impl Future<Output = Result<u64, Unsent>> + Send;
    /// The withdrawal document `id`, proved, `None` when it is not there,
    /// and the block height of the proof.
    fn withdrawal(
        &self,
        id: Identifier,
    ) -> impl Future<Output = Result<(Option<Document>, u64), PlatformError>> + Send;
    /// The nonce and the credits of Platform address `address`, in one proof
    /// (0 and 0 when Platform does not know it), and its block height.
    fn address_funds(
        &self,
        address: PlatformAddress,
    ) -> impl Future<Output = Result<((u32, u64), u64), PlatformError>> + Send;
    /// `owner`'s withdrawal documents, the most recently updated first, at
    /// most `limit`.
    fn withdrawals(
        &self,
        owner: Identifier,
        limit: u32,
    ) -> impl Future<Output = Result<Vec<Document>, PlatformError>> + Send;
}

pub(crate) struct SdkWithdrawals(pub(crate) Arc<dash_sdk::Sdk>);

impl WithdrawNet for SdkWithdrawals {
    fn version(&self) -> &'static PlatformVersion {
        self.0.version()
    }

    async fn balance(&self, id: Identifier) -> Result<Option<u64>, PlatformError> {
        Ok(IdentityBalance::fetch(&self.0, id).await?)
    }

    async fn balance_at(&self, id: Identifier) -> Result<(Option<u64>, u64), PlatformError> {
        let (balance, at) = IdentityBalance::fetch_with_metadata(&self.0, id, None).await?;
        Ok((balance, at.height))
    }

    async fn nonce_state(&self, id: Identifier) -> Result<(u64, u64), PlatformError> {
        let (state, at) = IdentityNonceFetcher::fetch_with_metadata(&self.0, id, None).await?;
        Ok((state.map_or(0, |IdentityNonceFetcher(n)| n), at.height))
    }

    async fn broadcast(&self, transition: StateTransition) -> Result<u64, Unsent> {
        let owner = transition.owner_id();
        let result = transition
            .broadcast_and_wait_for_affected_state::<StateTransitionProofResult>(&self.0, None)
            .await;
        // Every other identity-nonce write takes the SDK's cache: re-read
        // it from Platform and step it, so they take a later nonce (D24).
        if let Some(owner) = owner {
            self.0.refresh_identity_nonce(&owner).await;
            if let Err(e) = self.0.get_identity_nonce(owner, true, None).await {
                tracing::info!("advancing the SDK's nonce cache: {e}");
            }
        }
        settled(result)
    }

    async fn withdrawal(&self, id: Identifier) -> Result<(Option<Document>, u64), PlatformError> {
        let query = withdrawal_query(&id)?;
        let (document, at) = Document::fetch_with_metadata(&self.0, query, None).await?;
        Ok((document, at.height))
    }

    async fn address_funds(
        &self,
        address: PlatformAddress,
    ) -> Result<((u32, u64), u64), PlatformError> {
        let (infos, at) =
            AddressInfo::fetch_many_with_metadata(&self.0, BTreeSet::from([address]), None).await?;
        let info = infos.get(&address).cloned().flatten();
        let funds = info.map_or((0, 0), |i| (i.nonce, i.balance));
        Ok((funds, at.height))
    }

    /// Reads every page oldest first and keeps the newest `limit`: at the
    /// pin a descending query's proof does not verify ("inverted op in a
    /// left-to-right walk", T2 D16).
    async fn withdrawals(
        &self,
        owner: Identifier,
        limit: u32,
    ) -> Result<Vec<Document>, PlatformError> {
        use dash_sdk::dapi_grpc::platform::v0::get_documents_request::get_documents_request_v0::Start;
        let contract = withdrawals_contract_v()?;
        let sdk = &self.0;
        newest(limit, |start: Option<Identifier>| {
            let contract = Arc::clone(&contract);
            async move {
                let mut query = DocumentQuery::new(contract, withdrawal::NAME)
                    .map_err(|e| PlatformError::from(dash_sdk::Error::from(e)))?
                    .with_where(WhereClause {
                        field: withdrawal::properties::OWNER_ID.into(),
                        operator: WhereOperator::Equal,
                        value: Value::Identifier(owner.to_buffer()),
                    })
                    .with_order_by(OrderClause {
                        field: withdrawal::properties::UPDATED_AT.into(),
                        ascending: true,
                    });
                query.limit = WITHDRAWALS_PAGE;
                query.start = start.map(|id| Start::StartAfter(id.to_buffer().to_vec()));
                Ok(Document::fetch_many(sdk, query)
                    .await?
                    .into_iter()
                    .collect())
            }
        })
        .await
    }
}

/// What a broadcast's result says (D21): only a refusal that carries
/// Platform's consensus error says the withdrawal did not happen. DAPI
/// answers a failed wait (its own timeout, a dropped Tenderdash
/// subscription) with a broadcast error too, without a cause, while the
/// transition may sit in the mempool and land: that is `Unknown`. So is a
/// consensus error from the broadcast step: the SDK resends to other nodes,
/// and a later send's refusal (the nonce used, the credits gone) can follow
/// a first send Platform took.
fn settled(result: Result<StateTransitionProofResult, dash_sdk::Error>) -> Result<u64, Unsent> {
    match result {
        Ok(
            StateTransitionProofResult::VerifiedPartialIdentity(identity)
            | StateTransitionProofResult::VerifiedIdentityWithAddressInfos(identity, _),
        ) => identity
            .balance
            .ok_or_else(|| Unsent::Unknown(internal("the proved identity has no balance"))),
        Ok(_) => Err(Unsent::Unknown(internal("the proof is not of an identity"))),
        Err(
            e @ dash_sdk::Error::StateTransitionBroadcastError(
                dash_sdk::error::StateTransitionBroadcastError { cause: Some(_), .. },
            ),
        ) => Err(Unsent::Refused(e.into())),
        Err(e) => Err(Unsent::Unknown(e.into())),
    }
}

/// What the session knows of its identities' nonces past Platform's proved
/// state (D24), beside what `unconfirmed.rs` and `used_nonce.rs` store. Not kept
/// across a restart itself.
#[derive(Default)]
pub(crate) struct WithdrawalNonces {
    /// The nonces of each identity known to be used, and when that was known
    /// (`used_nonce.rs`).
    known: Mutex<HashMap<Identifier, (u64, u64)>>,
    /// The newest one of each identity that went through while no answer showed its nonce
    /// used, and when it was signed: known to this session alone, and no proof.
    passed: Mutex<HashMap<Identifier, (u64, u64)>>,
    #[cfg(test)]
    pub(super) silent: std::sync::atomic::AtomicBool,
    /// Whose kept ones are in there; since when where they can't be read.
    loaded: Mutex<HashMap<(WalletId, Identifier), Option<u64>>>,
    /// The nonce states Platform answers `used_nonce.rs` in a test, each with its
    /// block's time; the last one stays.
    #[cfg(test)]
    pub(super) answers: Mutex<HashMap<Identifier, std::collections::VecDeque<(u64, u64)>>>,
    /// The nonces whose writes are decided: their stored rows count for nothing.
    settled: Mutex<HashSet<(WalletId, Identifier, u64)>>,
    /// Those of them that went through with their answer still on its way: their rows
    /// stay.
    undelivered: Mutex<HashSet<(WalletId, Identifier, u64)>>,
    /// The nonce the last key change of an identity was signed at and when, in unix
    /// seconds, unless nothing of it was sent.
    key_changes: Mutex<HashMap<Identifier, (u64, u64)>>,
}

/// A write signed at an identity nonce: a withdrawal, by its document and
/// amount, or a transfer to an own Platform address, by its transition's
/// hash and the effect it would have (#994).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Signed {
    Withdrawal { document: Identifier, credits: u64 },
    Transfer { st_hash: [u8; 32], effect: Effect },
}

/// What a transfer to an own Platform address does once it executes: `to`
/// gains `credits` and the identity loses at least them, from the proved
/// balances read before it was signed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Effect {
    pub(super) to: PlatformAddress,
    pub(super) credits: u64,
    /// `to`'s own nonce before the transfer was signed: credits leave `to` only
    /// with it.
    pub(super) to_nonce: u32,
    /// `to`'s credits before the transfer was signed, of the same proof.
    pub(super) to_before: u64,
    /// The identity's credits before the transfer was signed.
    pub(super) identity_before: u64,
}

/// What a nonce's read back decides of the writes signed at it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Decided {
    /// None is known to have executed, and Drive may still take the nonce.
    Open,
    /// This one executed.
    Landed(Signed),
    /// None of them executed, and none can from now on.
    Never,
    /// Drive no longer takes the nonce, so none of them can execute from now on,
    /// and whether one did can't be told.
    Unknown,
    /// They were signed for a test network that was started over since.
    Gone,
}

/// Whether a withdrawal or a transfer of the wallet holds a nonce of its
/// identity, given Platform's proved nonce `state`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NonceOwner {
    /// None holds an admissible nonce at `state`.
    Free,
    /// One signed a moment ago, named `id`, may still arrive: wait for it.
    Pending { id: String },
    /// One signed some time ago at this nonce may still execute. It stays stored,
    /// so no later one of the wallet executes beside it; another write may take
    /// its nonce, and then it never executes.
    Open(u64),
    /// `state` lags behind a nonce the wallet already signed or saw executed.
    Behind,
}

/// Whose `id`'s next nonce is ([`NonceOwner`]), for a write that is neither a
/// withdrawal nor a transfer.
pub(super) async fn ownership(
    session: &NetworkSession,
    wallet: WalletId,
    id: Identifier,
    state: u64,
) -> Result<NonceOwner, PlatformError> {
    let tip = state & IDENTITY_NONCE_VALUE_FILTER;
    let mut owner = NonceOwner::Free;
    for row in unconfirmed::rows(session, wallet, id).await? {
        // Only for as long as an answer can be from before it ran.
        let from_before = row.done().is_some() && !row.is_old();
        if takes(state, row.nonce, id) && from_before {
            return Ok(NonceOwner::Behind);
        }
        if takes(state, row.nonce, id) {
            if row.waits() {
                let id = row.writes.first().map(|w| name(w.signed));
                let id = id.unwrap_or_default();
                return Ok(NonceOwner::Pending { id });
            }
            if owner == NonceOwner::Free {
                owner = NonceOwner::Open(row.nonce);
            }
        } else if row.nonce > tip && !started_over(session, &row) {
            return Ok(NonceOwner::Behind);
        }
    }
    let unseen = session.withdrawal_nonces.unseen(id, state);
    if unseen.is_some() || used_nonce::is_behind(session, wallet, id, state).await? {
        return Ok(NonceOwner::Behind);
    }
    Ok(owner)
}

/// Why a change of an identity's keys is not signed now ([`key_change_nonce`]).
#[derive(Debug)]
pub(super) enum KeyChangeWaits {
    /// The write named `id` comes first: it may still arrive, or a person can
    /// still send it.
    For { id: String },
    /// The nonce read lags behind what the wallet already signed or saw.
    Behind,
    /// What the wallet stores could not be read.
    Unread(PlatformError),
}

impl From<PlatformError> for KeyChangeWaits {
    fn from(e: PlatformError) -> Self {
        Self::Unread(e)
    }
}

/// The nonce a change of `id`'s keys from `revision` is signed at, for every flow
/// that makes one: Platform's next one at the `state` it proved at `height`, or
/// one below it, or the same, that another write of the wallet leaves open. Only
/// one of the two can execute then, and Platform charges nothing for the other.
/// In this order:
/// - that of this record's own retired Disconnect, `own`, which it then replaces;
/// - that of an earlier change of this session whose outcome isn't known;
/// - that of a change kept in DashPay Sign for the same revision;
/// - that of a withdrawal or transfer signed a while ago ([`NonceOwner::Open`]);
/// - that of a Disconnect among `disconnects` that is retired or overdue.
///
/// It waits while a withdrawal, a transfer or a Disconnect may still arrive, while
/// another request kept in DashPay Sign holds the nonce, and beside a change kept
/// there for a later one. Nothing is signed or redeemed yet.
pub(super) async fn key_change_nonce(
    session: &NetworkSession,
    wallet: WalletId,
    id: Identifier,
    revision: u64,
    (state, height): (u64, u64),
    (disconnects, own): (Vec<HeldDisconnect>, Option<u64>),
) -> Result<u64, KeyChangeWaits> {
    let mut own_free: Option<u64> = None;
    let mut retired: Option<u64> = None;
    let open = match ownership(session, wallet, id, state).await? {
        NonceOwner::Free => None,
        NonceOwner::Open(nonce) => Some(nonce),
        NonceOwner::Pending { id } => return Err(KeyChangeWaits::For { id }),
        NonceOwner::Behind => return Err(KeyChangeWaits::Behind),
    };
    let tip = state & IDENTITY_NONCE_VALUE_FILTER;
    let next = tip.saturating_add(1);
    for (held, name, kind) in disconnects {
        match kind {
            DisconnectNonceKind::Overdue { started_over: true } if !takes(state, held, id) => {}
            _ if !takes(state, held, id) => {
                if held > tip {
                    return Err(KeyChangeWaits::Behind);
                }
            }
            DisconnectNonceKind::Pending => return Err(KeyChangeWaits::For { id: name }),
            DisconnectNonceKind::Overdue { .. } if held <= next => {
                retired = Some(retired.map_or(held, |k| k.min(held)));
            }
            DisconnectNonceKind::Overdue { .. } => {}
            // A retired Disconnect can only use its nonce up, so the change may
            // take it. On a read as recent as the one that retired it.
            DisconnectNonceKind::Reserved {
                observed_tip,
                observed_height,
            } => {
                if observed_tip.is_none_or(|seen| tip < seen)
                    || observed_height.is_none_or(|seen| height < seen)
                {
                    return Err(KeyChangeWaits::Behind);
                }
                // Its own record keeps one nonce alone: signed at another one, the
                // earlier update could still be charged at this.
                own_free = own_free.or(own.filter(|k| *k == held));
                if held <= next {
                    retired = Some(retired.map_or(held, |k| k.min(held)));
                }
            }
        }
    }
    let earlier =
        (session.withdrawal_nonces.key_change(id)).filter(|k| *k > tip || takes(state, *k, id));
    if earlier.is_some_and(|k| !takes(state, k, id)) {
        // A read from before it was signed.
        return Err(KeyChangeWaits::Behind);
    }
    let mut kept = session.platform.app_sign.held_nonces(wallet, id);
    // One past the window is taken once Platform's nonce has come closer.
    kept.retain(|k| k.nonce > tip || takes(state, k.nonce, id));
    let same_change = |k: &HeldNonce| k.revision.is_some() && k.revision == revision.checked_add(1);
    let shared = own_free.or(earlier).or_else(|| {
        let changes = kept.iter().filter(|k| same_change(k) && k.nonce <= next);
        changes.map(|k| k.nonce).min()
    });
    let nonce = shared.or(open).or(retired).unwrap_or(next);
    // A new change beside one kept for a later nonce could be charged as well as
    // that one. One that shares its nonce adds none to those approved already.
    let waits = |k: &HeldNonce| {
        if same_change(k) {
            shared.is_none()
        } else {
            k.nonce == nonce
        }
    };
    if let Some(k) = kept.iter().find(|k| waits(k)) {
        let id = hex::encode(k.transition_hash);
        return Err(KeyChangeWaits::For { id });
    }
    if !takes(state, nonce, id) {
        return Err(KeyChangeWaits::Behind);
    }
    Ok(nonce)
}

/// Whether `row`, at a nonce too far past Platform's to be taken, is of a test
/// network before it was started over: no answer about the one it was signed for
/// is this old.
fn started_over(session: &NetworkSession, row: &Row) -> bool {
    session.vault.network() != Network::Mainnet && row.is_old()
}

impl WithdrawalNonces {
    /// Keeps that the nonces are used that `state` shows so, known at `at`, in unix
    /// seconds.
    pub(super) fn learn(&self, id: Identifier, state: u64, at: u64) {
        let mut all = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        let (known, since) = all.entry(id).or_default();
        let merged = used_nonce::merged(*known, state);
        if merged != *known {
            (*known, *since) = (merged, at.max(*since));
        }
    }

    /// `id`'s nonces known to be used, as Platform's nonce state says them, and when
    /// that was known.
    pub(super) fn known(&self, id: Identifier) -> Option<(u64, u64)> {
        let all = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        all.get(&id).copied()
    }

    /// One of `id` at `nonce`, signed at `at`, went through, and no answer shows it yet.
    pub(super) fn pass(&self, id: Identifier, (nonce, at): (u64, u64)) {
        let mut all = self.passed.lock().unwrap_or_else(PoisonError::into_inner);
        let newest = all.entry(id).or_default();
        if nonce >= newest.0 {
            *newest = (nonce, at);
        }
    }

    /// The nonce of one that went through and that `state` doesn't show, for as long as an
    /// answer can be from before it.
    pub(super) fn unseen(&self, id: Identifier, state: u64) -> Option<u64> {
        let all = self.passed.lock().unwrap_or_else(PoisonError::into_inner);
        let (nonce, at) = all.get(&id).copied()?;
        (!shows_used(state, nonce, id) && !unconfirmed::is_old(at)).then_some(nonce)
    }

    /// What was known of `id` was of a test network before it was started over.
    pub(super) fn drop_known(&self, id: Identifier) {
        let mut all = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        all.remove(&id);
    }

    /// Whether what is kept of `id`'s used nonces is known here already.
    pub(super) fn is_loaded(&self, wallet: WalletId, id: Identifier) -> bool {
        let loaded = self.loaded.lock().unwrap_or_else(PoisonError::into_inner);
        loaded.get(&(wallet, id)).is_some_and(Option::is_none)
    }

    pub(super) fn loaded(&self, wallet: WalletId, id: Identifier) {
        let mut loaded = self.loaded.lock().unwrap_or_else(PoisonError::into_inner);
        loaded.insert((wallet, id), None);
    }

    /// When this session noticed that what is kept can't be read, `now` the first
    /// time.
    pub(super) fn unread_since(&self, wallet: WalletId, id: Identifier, now: u64) -> u64 {
        let mut loaded = self.loaded.lock().unwrap_or_else(PoisonError::into_inner);
        *(loaded.entry((wallet, id)).or_default()).get_or_insert(now)
    }

    /// A key change of `id` is signed at `nonce`: it may execute from now on.
    /// The nonce of the one before it, if any.
    pub(super) fn key_change_signed(&self, id: Identifier, nonce: u64) -> Option<(u64, u64)> {
        let mut all = (self.key_changes.lock()).unwrap_or_else(PoisonError::into_inner);
        all.insert(id, (nonce, unix_now()))
    }

    /// Nothing of `id`'s last key change was sent: the `earlier` one is its last
    /// again.
    pub(super) fn key_change_unsent(&self, id: Identifier, earlier: Option<(u64, u64)>) {
        let mut all = (self.key_changes.lock()).unwrap_or_else(PoisonError::into_inner);
        match earlier {
            Some(signed) => all.insert(id, signed),
            None => all.remove(&id),
        };
    }

    /// The nonce of `id`'s last key change that is not known to have executed.
    pub(super) fn key_change(&self, id: Identifier) -> Option<u64> {
        let all = (self.key_changes.lock()).unwrap_or_else(PoisonError::into_inner);
        all.get(&id).map(|(nonce, _)| *nonce)
    }

    /// Whether that one was signed so lately that it may still arrive at a nonce that
    /// `state` shows open, and that this session did not see used.
    fn key_change_waits(&self, id: Identifier, state: u64) -> bool {
        let all = (self.key_changes.lock()).unwrap_or_else(PoisonError::into_inner);
        (all.get(&id)).is_some_and(|(nonce, at)| {
            takes(state, *nonce, id) && !self.is_used(id, *nonce) && unconfirmed::waits_since(*at)
        })
    }

    /// The last key change was signed `secs` seconds earlier.
    #[cfg(test)]
    pub(super) fn age_key_changes(&self, secs: u64) {
        for (_, at) in self.key_changes.lock().unwrap().values_mut() {
            *at -= secs;
        }
    }

    /// Whether `nonce` is known to be used.
    pub(super) fn is_used(&self, id: Identifier, nonce: u64) -> bool {
        (self.known(id)).is_some_and(|(known, _)| shows_used(known, nonce, id))
    }

    /// One past `id`'s newest nonce that is known to be used; 0: none is.
    pub(crate) fn floor(&self, id: Identifier) -> u64 {
        (self.known(id)).map_or(0, |(known, _)| used_nonce::newest(known) + 1)
    }

    /// `wallet`'s writes at `id`'s nonce `nonce` are decided.
    pub(super) fn settle(&self, wallet: WalletId, id: Identifier, nonce: u64) {
        let mut settled = self.settled.lock().unwrap_or_else(PoisonError::into_inner);
        settled.insert((wallet, id, nonce));
    }

    /// `wallet` signs a write at `id`'s nonce `nonce`.
    pub(super) fn unsettle(&self, wallet: WalletId, id: Identifier, nonce: u64) {
        let mut settled = self.settled.lock().unwrap_or_else(PoisonError::into_inner);
        settled.remove(&(wallet, id, nonce));
    }

    pub(super) fn is_settled(&self, wallet: WalletId, id: Identifier, nonce: u64) -> bool {
        let settled = self.settled.lock().unwrap_or_else(PoisonError::into_inner);
        settled.contains(&(wallet, id, nonce))
    }

    /// What went through at `id`'s nonce `nonce` is not answered yet.
    pub(super) fn undelivered(&self, wallet: WalletId, id: Identifier, nonce: u64) {
        let mut all = (self.undelivered.lock()).unwrap_or_else(PoisonError::into_inner);
        all.insert((wallet, id, nonce));
    }

    pub(super) fn delivered(&self, wallet: WalletId, id: Identifier, nonce: u64) {
        let mut all = (self.undelivered.lock()).unwrap_or_else(PoisonError::into_inner);
        all.remove(&(wallet, id, nonce));
    }

    pub(super) fn is_undelivered(&self, wallet: WalletId, id: Identifier, nonce: u64) -> bool {
        let all = (self.undelivered.lock()).unwrap_or_else(PoisonError::into_inner);
        all.contains(&(wallet, id, nonce))
    }

    #[cfg(test)]
    pub(crate) fn forget_all(&self) {
        self.undelivered.lock().unwrap().clear();
        self.known.lock().unwrap().clear();
        self.passed.lock().unwrap().clear();
        self.loaded.lock().unwrap().clear();
        self.settled.lock().unwrap().clear();
        self.key_changes.lock().unwrap().clear();
    }
}

/// Whether Drive executes a write at nonce `k` of an identity whose stored nonce is
/// `state` (0: none stored): its own check, which also passes one exactly as far
/// below the newest as the window is long. Storing that one is refused.
pub(crate) fn takes(state: u64, k: u64, id: Identifier) -> bool {
    if state == 0 {
        return validate_new_identity_nonce(k, id).is_valid();
    }
    let tip = state & IDENTITY_NONCE_VALUE_FILTER;
    validate_identity_nonce_update(state, k, id).is_valid()
        && tip.saturating_sub(k) < MAX_MISSING_IDENTITY_REVISIONS
}

/// Whether `state` shows `nonce` used, or too far behind to be used any more.
pub(super) fn shows_used(state: u64, nonce: u64, id: Identifier) -> bool {
    nonce <= used_nonce::newest(state) && !takes(state, nonce, id)
}

/// Reads of a withdrawal's document before one recent enough decides: the
/// SDK asks another node each time, and one a block behind is common.
pub(crate) const READ_BACK_TRIES: usize = 3;

/// Which withdrawal of `writes` executed, by its document read back with
/// its amount; `None` when none did. Each read is at least as recent as `height`, so a
/// node behind cannot hide one; when [`READ_BACK_TRIES`] reads all come
/// from further back, nothing is decided (`platform.unavailable`).
async fn landed(
    net: &impl WithdrawNet,
    writes: &[Write],
    height: u64,
) -> Result<Option<Signed>, PlatformError> {
    for w in writes {
        let Signed::Withdrawal { document, credits } = w.signed else {
            continue;
        };
        let mut tries = 0;
        let document = loop {
            let (document, at) = net.withdrawal(document).await?;
            if at >= height {
                break document;
            }
            tries += 1;
            if tries == READ_BACK_TRIES {
                return Err(PlatformError::Unavailable);
            }
        };
        if document.is_some_and(|d| amount_of(&d) == Some(credits)) {
            return Ok(Some(w.signed));
        }
    }
    Ok(None)
}

/// What the writes of `row` did (C6-7), given `id`'s proved nonce `state` at
/// `height`. A withdrawal's document read back with its amount decides first. A
/// used nonce is necessary for a transfer, never enough: any write of the
/// identity uses it, another device's included (#994). A transfer executed only
/// when its own effect shows ([`moved`]).
///
/// With the nonce used and none shown to have executed, none did
/// ([`Decided::Never`]) only if each says so: a transfer by its address, whose nonce
/// did not change while it gained less than the transfer. A withdrawal's missing
/// document never says it: Platform lets an identity delete that of a complete one.
/// Anything else is [`Decided::Unknown`]. A `state` behind the nonce decides nothing
/// (`platform.unavailable`).
pub(super) async fn executed(
    net: &impl WithdrawNet,
    session: &NetworkSession,
    row: &Row,
    id: Identifier,
    (state, height): (u64, u64),
) -> Result<Decided, PlatformError> {
    if let Some(w) = landed(net, &row.writes, height).await? {
        return Ok(Decided::Landed(w));
    }
    if takes(state, row.nonce, id) {
        return Ok(Decided::Open);
    }
    if row.nonce > state & IDENTITY_NONCE_VALUE_FILTER {
        if started_over(session, row) {
            return Ok(Decided::Gone);
        }
        return Err(PlatformError::Unavailable);
    }
    let withdrawal = |w: &Write| matches!(w.signed, Signed::Withdrawal { .. });
    // Whether one that doesn't show may have run, or another one shows too.
    let mut unsure = row.unread || row.writes.iter().any(withdrawal);
    let mut ran: Option<(Signed, Effect)> = None;
    for w in &row.writes {
        let Signed::Transfer { effect, .. } = w.signed else {
            continue;
        };
        match (moved(net, id, effect, height).await?, ran) {
            (Moved::No, _) => {}
            (Moved::Yes, None) => ran = Some((w.signed, effect)),
            // Of the same amount to the same address, whichever it was.
            (Moved::Yes, Some((_, e))) if (e.to, e.credits) == (effect.to, effect.credits) => {}
            (Moved::Yes | Moved::Unknown, _) => unsure = true,
        }
    }
    Ok(match ran {
        _ if unsure => Decided::Unknown,
        Some((transfer, _)) => Decided::Landed(transfer),
        None => Decided::Never,
    })
}

/// Whether a transfer's effect shows.
enum Moved {
    Yes,
    /// The transfer did not execute.
    No,
    Unknown,
}

/// Platform address `to`'s nonce and credits, read at least as recent as
/// `height`; `platform.unavailable` after [`READ_BACK_TRIES`] reads from further
/// back.
pub(super) async fn address_at(
    net: &impl WithdrawNet,
    to: PlatformAddress,
    height: u64,
) -> Result<(u32, u64), PlatformError> {
    for _ in 0..READ_BACK_TRIES {
        let (funds, at) = net.address_funds(to).await?;
        if at >= height {
            return Ok(funds);
        }
    }
    Err(PlatformError::Unavailable)
}

/// Whether a transfer's `effect` shows (#994): `to`'s proved credits, read
/// at least as recent as `height`, at least its credits above what it held
/// before the transfer was signed, and the identity's proved credits at
/// least them below, also read at least as recent as `height`. A read of
/// either from further back, [`READ_BACK_TRIES`] times, decides nothing
/// (`platform.unavailable`). A later spend from `to`
/// or a later top-up of the identity can hide the effect: never shown, it
/// is never claimed.
async fn moved(
    net: &impl WithdrawNet,
    id: Identifier,
    effect: Effect,
    height: u64,
) -> Result<Moved, PlatformError> {
    let (nonce, to_now) = address_at(net, effect.to, height).await?;
    let to_then = effect.to_before.saturating_add(effect.credits);
    if to_now < to_then {
        return Ok(if nonce == effect.to_nonce {
            Moved::No
        } else {
            Moved::Unknown
        });
    }
    let mut tries = 0;
    let identity_now = loop {
        let (balance, at) = net.balance_at(id).await?;
        if at >= height {
            break balance.ok_or(PlatformError::Unavailable)?;
        }
        tries += 1;
        if tries == READ_BACK_TRIES {
            return Err(PlatformError::Unavailable);
        }
    };
    if identity_now.saturating_add(effect.credits) > effect.identity_before {
        return Ok(Moved::Unknown);
    }
    Ok(Moved::Yes)
}

/// What a write is called in an answer: a withdrawal's document, a transfer's
/// transition hash.
pub(super) fn name(s: Signed) -> String {
    match s {
        Signed::Withdrawal { document, .. } => document.to_string(Encoding::Base58),
        Signed::Transfer { st_hash, .. } => hex::encode(st_hash),
    }
}

/// `credits.withdrawal_landed` naming `s`.
pub(super) fn landed_error(s: Signed) -> CreditsError {
    CreditsError::WithdrawalLanded { artifact: name(s) }
}

/// The nonce a withdrawal or a `transfer` of `id` signs at (D24, C6-6),
/// read before its grant is redeemed, and the height of that read. The
/// wallet's earlier writes are decided first ([`executed`]), at least as recent
/// as the nonce. One that may still execute shares its nonce with this one, so at
/// most one of them does; a second transfer waits a while for the first
/// (`credits.move_pending{id}` naming it). One that executed is
/// `credits.withdrawal_landed` naming it, and one of which that can't be told
/// `credits.earlier_withdrawal_unknown` or `credits.earlier_unknown`: each once in
/// a session, with nothing signed, and the next try goes on. So is one that went through
/// for its own call, whose answer was not delivered before a restart.
pub(super) async fn nonce_for(
    net: &impl WithdrawNet,
    session: &Arc<NetworkSession>,
    wallet_id: WalletId,
    id: Identifier,
    transfer: bool,
) -> Result<(u64, u64), CreditsError> {
    let nonces = &session.withdrawal_nonces;
    // The SDK asks another node each time. With only older answers the last one is
    // taken for what it is, below.
    let mut tries = 0;
    let (state, height, behind) = loop {
        let (state, height) = net.nonce_state(id).await?;
        let behind = used_nonce::is_behind(session, wallet_id, id, state).await?;
        tries += 1;
        if !behind || tries == READ_BACK_TRIES {
            break (state, height, behind);
        }
    };
    if transfer && behind {
        // What its recipient had is from before the last one too (#994).
        return Err(PlatformError::Unavailable.into());
    }
    let tip = used_nonce::newest(state);
    let mut had_spent_disconnect = false;
    let mut retired: Option<u64> = None;
    for (d_nonce, transition_hash, kind) in
        super::app_connect::pending_disconnects_for_identity(session, wallet_id, id).await?
    {
        if takes(state, d_nonce, id) {
            match kind {
                DisconnectNonceKind::Pending => {
                    return Err(CreditsError::MovePending {
                        id: transition_hash,
                    });
                }
                DisconnectNonceKind::Overdue { .. } => {
                    retired = Some(retired.map_or(d_nonce, |k| k.min(d_nonce)));
                }
                DisconnectNonceKind::Reserved {
                    observed_tip,
                    observed_height,
                } => {
                    if observed_tip.is_none_or(|obs| tip < obs)
                        || observed_height.is_none_or(|obs_h| height < obs_h)
                    {
                        return Err(PlatformError::Unavailable.into());
                    }
                    // It can only use its nonce up, so this write may take it:
                    // only one of the two can execute.
                    retired = Some(retired.map_or(d_nonce, |k| k.min(d_nonce)));
                }
            }
            continue;
        }
        if matches!(kind, DisconnectNonceKind::Overdue { started_over: true }) {
            continue;
        }
        if d_nonce > tip {
            return Err(PlatformError::Unavailable.into());
        }
        had_spent_disconnect = true;
    }
    if had_spent_disconnect {
        super::app_connect::clear_spent_conflict_nonces(session, wallet_id, id, state).await;
    }
    if nonces.key_change_waits(id, state) {
        return Err(CreditsError::MovePending {
            id: id.to_string(Encoding::Base58),
        });
    }
    let mut open = None;
    for row in unconfirmed::rows(session, wallet_id, id).await? {
        let k = row.nonce;
        // What is stored says it, also where this answer is from before it ran; only a test
        // network that was started over forgets it, below.
        if let Some(done) = row.done()
            && (k <= tip || !started_over(session, &row))
        {
            // Or about to be, by the call that saw it: read before anything is waited for.
            let told = row.all_told() || nonces.is_undelivered(wallet_id, id, k);
            let shown = shows_used(state, k, id);
            if shown {
                used(session, wallet_id, id, (k, state), row.all_told()).await;
            } else {
                // No proof that the number is used: this session goes past it, and no more.
                nonces.pass(id, (k, row.at()));
            }
            if told {
                continue;
            }
            if !shown {
                nonces.settle(wallet_id, id, k);
            }
            return Err(landed_error(done));
        }
        match executed(net, session, &row, id, (state, height)).await? {
            Decided::Landed(s) => {
                used(session, wallet_id, id, (k, state), false).await;
                super::app_connect::overtaken(session, wallet_id, id, k).await;
                return Err(landed_error(s));
            }
            Decided::Unknown => {
                used(session, wallet_id, id, (k, state), false).await;
                return Err(if row.withdrawals_only() {
                    CreditsError::EarlierWithdrawalUnknown
                } else {
                    CreditsError::EarlierUnknown
                });
            }
            Decided::Never => {
                used(session, wallet_id, id, (k, state), true).await;
            }
            Decided::Gone => {
                nonces.settle(wallet_id, id, k);
                unconfirmed::forget(session, wallet_id, id, k).await;
            }
            Decided::Open => {
                if transfer && let Some(earlier) = row.waiting_transfer() {
                    return Err(CreditsError::MovePending { id: name(earlier) });
                }
                open = open.or(Some(k));
            }
        }
    }
    // Asked again: another wallet of the app with this identity has its own write lock, and
    // may have learned of a used nonce since.
    let known = nonces.known(id).map_or(0, |(known, _)| known);
    let behind = behind || used_nonce::merged(known, state) != state;
    let unseen = nonces.unseen(id, state);
    let held = open.or(retired);
    if (held.is_some() || transfer) && (behind || unseen.is_some()) {
        // What an older answer shows open may be used since, and what the recipient had is
        // from before too (#994).
        return Err(PlatformError::Unavailable.into());
    }
    let past = unseen.map_or(0, |k| k + 1);
    let next = held.unwrap_or_else(|| (tip + 1).max(nonces.floor(id)).max(past));
    if !takes(state, next, id) {
        return Err(PlatformError::Unavailable.into());
    }
    Ok((next, height))
}

/// The newest `limit` documents of pages read oldest first: `page(start)`
/// reads up to [`WITHDRAWALS_PAGE`] documents after `start`, and a shorter
/// page is the last. Only the owner creates its withdrawals, so the pages
/// end.
async fn newest<F, Fut>(limit: u32, mut page: F) -> Result<Vec<Document>, PlatformError>
where
    F: FnMut(Option<Identifier>) -> Fut,
    Fut: Future<Output = Result<Vec<(Identifier, Option<Document>)>, PlatformError>>,
{
    let mut newest = std::collections::VecDeque::new();
    let mut start = None;
    loop {
        let read = page(start.take()).await?;
        let (len, last) = (read.len(), read.last().map(|(id, _)| *id));
        for document in read.into_iter().filter_map(|(_, d)| d) {
            if newest.len() == limit as usize {
                newest.pop_front();
            }
            newest.push_back(document);
        }
        match last {
            Some(id) if len >= WITHDRAWALS_PAGE as usize => start = Some(id),
            _ => return Ok(newest.into_iter().rev().collect()),
        }
    }
}

/// The withdrawals contract, as dpp holds it (a system contract: the
/// network's is this one).
pub(crate) fn withdrawals_contract_v() -> Result<Arc<DataContract>, PlatformError> {
    static CONTRACT: std::sync::OnceLock<Arc<DataContract>> = std::sync::OnceLock::new();
    if let Some(contract) = CONTRACT.get() {
        return Ok(Arc::clone(contract));
    }
    let contract =
        load_system_data_contract(SystemDataContract::Withdrawals, PlatformVersion::latest())
            .map_err(|e| internal(format!("the withdrawals contract: {e}")))?;
    Ok(Arc::clone(CONTRACT.get_or_init(|| Arc::new(contract))))
}

/// Platform's withdrawal rules at one protocol version (module doc).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Rules {
    /// The least a withdrawal takes, in credits.
    pub(crate) min: u64,
    /// The most a withdrawal takes, in credits.
    pub(crate) max: u64,
    /// The fee reserve, in credits.
    pub(crate) fee: u64,
}

impl Rules {
    /// The rules at `version`, computed once per version. A version whose
    /// Drive does not take withdrawals is `invalid_argument`.
    pub(crate) fn at(version: &PlatformVersion) -> Result<Self, PlatformError> {
        static RULES: LazyLock<Mutex<HashMap<u32, Rules>>> = LazyLock::new(Mutex::default);
        let mut rules = RULES.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(r) = rules.get(&version.protocol_version) {
            return Ok(*r);
        }
        let r = Self::compute(version)?;
        rules.insert(version.protocol_version, r);
        Ok(r)
    }

    fn compute(version: &PlatformVersion) -> Result<Self, PlatformError> {
        let limits = &version.system_limits;
        let structure = (version
            .drive_abci
            .validation_and_processing
            .state_transitions)
            .identity_credit_withdrawal_state_transition
            .basic_structure;
        let platform_min = match structure {
            Some(1) => limits.min_withdrawal_amount,
            Some(2) => min_withdrawal_amount_with_core_fee(CORE_FEE_PER_BYTE, version),
            _ => {
                return Err(PlatformError::InvalidArgument {
                    detail: format!(
                        "no withdrawal rules known for protocol version {}",
                        version.protocol_version
                    ),
                });
            }
        };
        let min_fee =
            IdentityCreditWithdrawalTransition::V1(IdentityCreditWithdrawalTransitionV1::default())
                .calculate_min_required_fee(version)
                .map_err(internal)?;
        Ok(Self {
            min: platform_min.max(dust_floor(version)?),
            max: limits.max_withdrawal_amount,
            fee: min_fee.max(withdrawal_metered_bound(version)?),
        })
    }

    /// The credits `amount` takes from an identity holding `balance`:
    /// - "Max": the balance less the reserve, in whole duffs (the rest
    ///   stays), at most [`Self::max`]; one below [`Self::min`] is
    ///   `platform.insufficient_credits` for the least withdrawal;
    /// - an amount: outside the range `credits.withdrawal_out_of_range`,
    ///   above the balance less the reserve `platform.insufficient_credits`.
    pub(crate) fn credits(
        &self,
        balance: u64,
        amount: WithdrawAmount,
    ) -> Result<u64, CreditsError> {
        let insufficient = |credits: u64| PlatformError::InsufficientCredits {
            needed: credits.saturating_add(self.fee),
            available: balance,
        };
        match amount {
            WithdrawAmount::All | WithdrawAmount::QuotedAll { .. } => {
                let free = balance.saturating_sub(self.fee);
                let credits = (free - free % CREDITS_PER_DUFF).min(self.max);
                if credits < self.min {
                    return Err(insufficient(self.min).into());
                }
                Ok(credits)
            }
            WithdrawAmount::Credits { credits } => {
                if credits < self.min || credits > self.max {
                    return Err(CreditsError::WithdrawalOutOfRange {
                        min: self.min,
                        max: self.max,
                    });
                }
                if balance < credits.saturating_add(self.fee) {
                    return Err(insufficient(credits).into());
                }
                Ok(credits)
            }
        }
    }
}

/// The document Drive writes for a withdrawal of `credits` to `script`
/// (`IdentityCreditWithdrawalTransitionAction`), stamped with the contract
/// version where Drive's `transform_into_action` v1 stamps it.
pub(crate) fn drive_document(
    credits: u64,
    script: &CoreScript,
    version: &PlatformVersion,
) -> Result<Document, PlatformError> {
    let transform = (version
        .drive_abci
        .validation_and_processing
        .state_transitions)
        .identity_credit_withdrawal_state_transition
        .transform_into_action;
    let properties = platform_value!({
        withdrawal::properties::AMOUNT: credits,
        withdrawal::properties::CORE_FEE_PER_BYTE: CORE_FEE_PER_BYTE,
        withdrawal::properties::POOLING: Pooling::Never,
        withdrawal::properties::OUTPUT_SCRIPT: script.as_bytes(),
        withdrawal::properties::STATUS: DocStatus::QUEUED,
    });
    Ok(Document::V0(DocumentV0 {
        contract_version: (transform >= 1)
            .then_some(u32::from(version.system_data_contracts.withdrawals)),
        properties: properties.into_btree_string_map().map_err(internal)?,
        revision: Some(1),
        ..DocumentV0::default()
    }))
}

/// What reaches `script` on Core for a withdrawal document: Platform's own
/// conversion into its asset unlock (module doc).
pub(crate) fn payout(document: &Document, version: &PlatformVersion) -> Result<u64, PlatformError> {
    let info =
        (document.try_into_asset_unlock_base_transaction_info(0, version)).map_err(internal)?;
    (info.output.first())
        .map(|o| o.value)
        .ok_or_else(|| internal("the asset unlock pays nothing"))
}

/// What a withdrawal of `credits` pays out on Core, in duffs. The same for
/// either address kind: only the dust threshold differs.
pub(crate) fn expected_duffs(
    credits: u64,
    version: &PlatformVersion,
) -> Result<u64, PlatformError> {
    payout(&drive_document(credits, &p2pkh_probe(), version)?, version)
}

/// A P2PKH script, the address kind with the higher dust threshold.
pub(super) fn p2pkh_probe() -> CoreScript {
    CoreScript::new_p2pkh([0; 20])
}

/// The least withdrawal whose payout to a P2PKH address is not dust.
fn dust_floor(version: &PlatformVersion) -> Result<u64, PlatformError> {
    let dust = p2pkh_probe().dust_value().to_sat();
    // The Core fee a payout carries is the same at every amount.
    let probe = version.system_limits.max_withdrawal_amount;
    let carved = (probe / CREDITS_PER_DUFF).saturating_sub(expected_duffs(probe, version)?);
    Ok((dust + carved) * CREDITS_PER_DUFF)
}

/// The least and the most an address-funds withdrawal (a Platform-address
/// move, release 0.1) takes at `version`, in credits. The least is keyed on
/// `address_funds.validate_credit_withdrawal_structure`, as dpp's address
/// structure check is (platform-wallet's `min_withdrawal_amount_for`):
/// `min_withdrawal_amount` alone at structure 0, plus the asset unlock's
/// Core fee from 1 on; raised, as [`Rules::min`] is, to a payout above
/// dust. `invalid_argument` before address funds exist.
pub(crate) fn address_range(version: &PlatformVersion) -> Result<(u64, u64), PlatformError> {
    let limits = &version.system_limits;
    let structure = version
        .dpp
        .state_transitions
        .address_funds
        .validate_credit_withdrawal_structure;
    let platform_min = if structure == 0 {
        limits.min_withdrawal_amount
    } else {
        min_withdrawal_amount_with_core_fee(CORE_FEE_PER_BYTE, version)
    };
    Ok((
        platform_min.max(dust_floor(version)?),
        limits.max_withdrawal_amount,
    ))
}

/// The output script of `to`, a P2PKH or P2SH address of `network`;
/// anything else is `invalid_argument`.
pub(crate) fn destination(network: Network, to: &str) -> Result<CoreScript, PlatformError> {
    let invalid = |detail: &str| PlatformError::InvalidArgument {
        detail: detail.into(),
    };
    let address = Address::from_str(to.trim()).map_err(|_| invalid("not a Dash address"))?;
    let address = (address.require_network(network))
        .map_err(|_| invalid("the address is of another network"))?;
    let script = address.script_pubkey();
    if !script.is_p2pkh() && !script.is_p2sh() {
        return Err(invalid("only P2PKH and P2SH addresses take withdrawals"));
    }
    Ok(CoreScript::new(script))
}

/// The id of the withdrawal document Drive writes for `owner`'s withdrawal
/// at `nonce` to `script` (its entropy: the nonce, then the script).
pub(crate) fn document_id(owner: &Identifier, nonce: u64, script: &CoreScript) -> Identifier {
    let mut entropy = nonce.to_be_bytes().to_vec();
    entropy.extend_from_slice(script.as_bytes());
    Document::generate_document_id_v0(&withdrawals_contract::ID, owner, withdrawal::NAME, &entropy)
}

/// The signed withdrawal: dpp's own construction (the SDK's
/// `withdraw_with_metadata`) with `key`, the one key `signer` signs with.
pub(crate) async fn transition(
    identity: &Identity,
    (script, credits, nonce): (CoreScript, u64, u64),
    key: &IdentityPublicKey,
    signer: impl Signer<IdentityPublicKey>,
    version: &PlatformVersion,
) -> Result<StateTransition, PlatformError> {
    IdentityCreditWithdrawalTransition::try_from_identity(
        identity,
        Some(script),
        credits,
        Pooling::Never,
        CORE_FEE_PER_BYTE,
        0,
        signer,
        Some(key),
        PreferredKeyPurposeForSigningWithdrawal::TransferPreferred,
        nonce,
        version,
        None,
    )
    .await
    .map_err(internal)
}

/// The wallet's identity `id` (its index and keys); one it only watches is
/// `invalid_argument`.
pub(super) async fn own(
    wallet: &PlatformWallet,
    id: Identifier,
) -> Result<(u32, Identity), PlatformError> {
    let state = crate::wallet_read::info_of(wallet).await?;
    let m = (state.identity_manager.managed_identity(&id))
        .filter(|m| m.wallet_id == Some(wallet.wallet_id()))
        .ok_or(PlatformError::Identity(IdentityError::NotFound))?;
    let index = m
        .identity_index
        .ok_or_else(|| PlatformError::InvalidArgument {
            detail: "the wallet only watches this identity; it cannot withdraw".into(),
        })?;
    Ok((index, m.identity.clone()))
}

/// The plan both the quote and the withdrawal check: the credits taken,
/// the rules they were taken by, at the network's version, and the proved
/// balance they were taken from.
async fn plan(
    net: &impl WithdrawNet,
    id: Identifier,
    amount: WithdrawAmount,
) -> Result<(u64, Rules, u64), CreditsError> {
    let balance =
        (net.balance(id).await?).ok_or(PlatformError::Identity(IdentityError::NotFound))?;
    // After the proved read, which ratchets the SDK from its seed to the
    // network's protocol version (T2 D17).
    let rules = Rules::at(net.version())?;
    Ok((rules.credits(balance, amount)?, rules, balance))
}

pub(crate) async fn quote(
    net: &impl WithdrawNet,
    wallet: &PlatformWallet,
    identity: &str,
    amount: WithdrawAmount,
) -> Result<WithdrawQuote, CreditsError> {
    let id = parse_identity(identity)?;
    own(wallet, id).await?;
    let (credits, rules, _) = plan(net, id, amount).await?;
    Ok(WithdrawQuote {
        credits,
        fee_credits: rules.fee,
        expected_duffs: expected_duffs(credits, net.version())?,
        grant: GrantRequest {
            max_duffs: 0,
            max_credits: credits + rules.fee,
        },
    })
}

/// A write's refusal from the shared lease helpers as the `PlatformError`
/// it wraps.
pub(super) fn platform(e: ContactError) -> PlatformError {
    e.platform().cloned().unwrap_or_else(|| internal(e))
}

/// [`nonce_for`] a withdrawal to `script`, past each at which Platform already has the
/// document it would get: another device of the wallet, or another wallet with the
/// identity, used that nonce for an equal one, and its document would pass for this one's.
async fn withdrawal_nonce(
    net: &impl WithdrawNet,
    session: &Arc<NetworkSession>,
    (wallet_id, id): (WalletId, Identifier),
    script: &CoreScript,
) -> Result<u64, CreditsError> {
    for _ in 0..READ_BACK_TRIES {
        let (nonce, _) = nonce_for(net, session, wallet_id, id, false).await?;
        // Also where a write of ours is stored there: it may be another one.
        let (document, _) = net.withdrawal(document_id(&id, nonce, script)).await?;
        if document.is_none() {
            return Ok(nonce);
        }
        used_nonce::learn(session, wallet_id, id, used_nonce::only(nonce)).await;
    }
    Err(PlatformError::Unavailable.into())
}

/// `DashPay::withdraw` (module doc).
pub(crate) async fn withdraw(
    net: &impl WithdrawNet,
    session: &Arc<NetworkSession>,
    wallet: &PlatformWallet,
    (wallet_id, identity): (WalletId, &str),
    (to, amount): (&str, WithdrawAmount),
    grant: &str,
) -> Result<Undelivered<WithdrawOutcome>, CreditsError> {
    let id = parse_identity(identity)?;
    let script = destination(session.vault.network(), to)?;
    own(wallet, id).await?;
    // Rule 5 (DP3-04): the identity verified, before its write lock (not
    // held across the wait) and before the grant.
    (session.money_gate(Subject::Identity(wallet_id, id)).await)
        .map_err(|refusal| CreditsError::from(refusal.platform()))?;
    let _refresh = session.after_spend(wallet_id, id);
    let locks = identity_locks(wallet_id, id);
    let _write = locks.write.lock().await;
    // Under the write lock, so the balance is the one this withdrawal
    // takes from, and before the grant, so a refusal keeps it.
    let (index, me) = own(wallet, id).await?;
    let (credits, rules, before) = plan(net, id, amount).await?;
    let version = net.version();
    let expected = expected_duffs(credits, version)?;
    let quote = credits + rules.fee;
    amount.check_quoted(credits, quote)?;
    let nonce = withdrawal_nonce(net, session, (wallet_id, id), &script).await?;
    let signs = (index, &me);
    let lease = write_lease(
        session,
        wallet_id,
        grant,
        (&[FlowKind::Withdraw], quote),
        signs,
        || Ok(()),
    )
    .await
    .map_err(platform)?;
    let permit = write_permit(&lease, "withdraw", quote)?;
    let signer = flow_signer(&permit, index, &me, &[]).map_err(platform)?;
    let key = (me.public_keys().values())
        .find(|k| signer.can_sign_with(k))
        .cloned()
        .ok_or(PlatformError::Identity(IdentityError::KeysMissing {
            purpose: KeyPurpose::Transfer,
        }))?;
    let doc = document_id(&id, nonce, &script);
    let this = Signed::Withdrawal {
        document: doc,
        credits,
    };
    let sent = leased(&lease, async {
        let signed = transition(
            &me,
            (script.clone(), credits, nonce),
            &key,
            signer.clone(),
            version,
        )
        .await?;
        let row = unconfirmed::store(session, wallet_id, id, nonce, this).await?;
        Ok::<_, PlatformError>((row, net.broadcast(signed).await))
    })
    .await;
    drop(signer);
    if sent.is_err() {
        // Nothing signed, or not stored: nothing went out.
        permit.abort_unsent();
    }
    permit.finish(matches!(sent, Ok((_, Ok(_)))));
    // Every write signed at this nonce: at most one executes.
    let (row, broadcast) = sent.map_err(CreditsError::from)?;
    let withdrawal = doc.to_string(Encoding::Base58);
    let done = |remaining| WithdrawOutcome {
        credits,
        expected_duffs: Some(expected),
        remaining_credits: remaining,
        withdrawal: withdrawal.clone(),
    };
    // A proved balance is the identity's state after the wait, not proof
    // that this transition executed (rs-sdk's `wait_for_affected_state`):
    // only a drop by the amount is, and at a nonce signed more than once,
    // where an earlier one's execution drops it too, this document (D24).
    let dropped =
        (broadcast.as_ref().ok().copied()).filter(|b| b.saturating_add(credits) <= before);
    let failure = match broadcast {
        Ok(balance) if dropped.is_some() && row.writes.len() == 1 && !row.unread => {
            // That is no proof that its nonce is used: a read is.
            if let Some(state) = shown_used(net, id, nonce).await {
                used(session, wallet_id, id, (nonce, state), false).await;
            }
            let outcome = done(Some(balance));
            return Ok(unconfirmed::done(session, (wallet_id, id), row, this, outcome).await);
        }
        Ok(_) if dropped.is_some() => {
            Unsent::Unknown(internal("the nonce was signed more than once"))
        }
        Ok(balance) => Unsent::Unknown(internal(format!(
            "the proved balance {balance} is not {credits} below {before}"
        ))),
        Err(failure) => failure,
    };
    // Signed, so it may have landed: the documents signed at this nonce
    // with their amounts decide, and a failed read decides nothing. A
    // refusal is one node's unproved answer (D21), so it is read back too.
    let (Unsent::Refused(e) | Unsent::Unknown(e)) = &failure;
    tracing::info!(identity = %identity, "a withdrawal's broadcast failed: {e}");
    let (decided, shown) = match net.nonce_state(id).await {
        Ok(read) => (executed(net, session, &row, id, read).await, read.0),
        Err(e) => (Err(e), 0),
    };
    let decided = match decided {
        Ok(decided) => Ok(decided),
        // A document there says it without the nonce too.
        Err(e) => match landed(net, &row.writes, 0).await {
            Ok(Some(s)) => Ok(Decided::Landed(s)),
            _ => Err(e),
        },
    };
    match decided {
        Ok(Decided::Landed(s)) => {
            used(session, wallet_id, id, (nonce, shown), false).await;
            if s == this {
                let outcome = done(dropped);
                Ok(unconfirmed::done(session, (wallet_id, id), row, this, outcome).await)
            } else {
                Err(landed_error(s))
            }
        }
        decided => {
            match decided {
                // The nonce is used, and the next withdrawal says so first.
                Ok(Decided::Unknown) => {
                    used_nonce::learn(session, wallet_id, id, shown).await;
                }
                Ok(_) => {}
                Err(again) => tracing::info!("reading the withdrawal back: {again}"),
            }
            Err(match failure {
                Unsent::Refused(e) => e,
                Unsent::Unknown(_) => PlatformError::BroadcastUnknown {
                    artifact: withdrawal,
                },
            }
            .into())
        }
    }
}

/// `id`'s nonce state that shows `nonce` used after a write at it ran, asked again where
/// an answer is from before; `None` where none does.
async fn shown_used(net: &impl WithdrawNet, id: Identifier, nonce: u64) -> Option<u64> {
    for _ in 0..READ_BACK_TRIES {
        match net.nonce_state(id).await {
            Ok((state, _)) if shows_used(state, nonce, id) => return Some(state),
            Ok(_) => {}
            Err(e) => {
                tracing::info!("reading a nonce after its withdrawal: {}", e.code());
                return None;
            }
        }
    }
    None
}

/// A withdrawal document's amount, in credits.
pub(crate) fn amount_of(d: &Document) -> Option<u64> {
    d.properties()
        .get_integer(withdrawal::properties::AMOUNT)
        .ok()
}

/// `owner`'s recent withdrawals (`identityRecent`), newest first.
pub(crate) async fn recent(
    net: &impl WithdrawNet,
    wallet: &PlatformWallet,
    network: Network,
    identity: &str,
) -> Result<Vec<Withdrawal>, CreditsError> {
    let id = parse_identity(identity)?;
    (crate::wallet_read::info_of(wallet)
        .await
        .map_err(PlatformError::from)?
        .identity_manager
        .managed_identity(&id))
    .filter(|m| m.wallet_id == Some(wallet.wallet_id()))
    .ok_or(PlatformError::Identity(IdentityError::NotFound))?;
    let mut documents = net.withdrawals(id, RECENT_WITHDRAWALS).await?;
    let version = net.version();
    documents.retain(|d| d.owner_id() == id);
    documents.sort_by_key(|d| std::cmp::Reverse((d.updated_at(), d.created_at())));
    // A document updated between two page reads comes twice: keep its newest.
    let mut seen = std::collections::HashSet::new();
    documents.retain(|d| seen.insert(d.id()));
    Ok((documents.iter())
        .map(|d| record(d, network, version))
        .collect())
}

/// The query of the withdrawal document `id` (also MG-13's reads).
pub(crate) fn withdrawal_query(id: &Identifier) -> Result<DocumentQuery, PlatformError> {
    Ok(
        DocumentQuery::new(withdrawals_contract_v()?, withdrawal::NAME)
            .map_err(|e| PlatformError::from(dash_sdk::Error::from(e)))?
            .with_document_id(id),
    )
}

/// Drive's withdrawal document `status` as the host sees it (also MG-13's
/// records).
pub(crate) fn status_of(status: u8) -> WithdrawalStatus {
    DocStatus::try_from(status).map_or(WithdrawalStatus::Unknown, |s| match s {
        DocStatus::QUEUED => WithdrawalStatus::Queued,
        DocStatus::POOLED => WithdrawalStatus::Pooled,
        DocStatus::BROADCASTED => WithdrawalStatus::Broadcasted,
        DocStatus::COMPLETE => WithdrawalStatus::Complete,
        DocStatus::EXPIRED => WithdrawalStatus::Expired,
        DocStatus::FAILED => WithdrawalStatus::Failed,
    })
}

/// `script`'s address on `network`, if it has one (also MG-13's).
pub(crate) fn address_of(script: &[u8], network: Network) -> Option<String> {
    let address = Address::from_script(&ScriptBuf::from_bytes(script.to_vec()), network).ok()?;
    Some(address.to_string())
}

/// A withdrawal document as the host sees it; a property it cannot read is
/// absent (or `Unknown` for the status), never an error.
fn record(d: &Document, network: Network, version: &PlatformVersion) -> Withdrawal {
    let p = d.properties();
    let script = p.get_bytes(withdrawal::properties::OUTPUT_SCRIPT).ok();
    let to = script.and_then(|s| address_of(&s, network));
    let status = (p.get_integer::<u8>(withdrawal::properties::STATUS).ok())
        .map_or(WithdrawalStatus::Unknown, status_of);
    Withdrawal {
        id: d.id().to_string(Encoding::Base58),
        credits: amount_of(d),
        expected_duffs: payout(d, version).ok(),
        to,
        status,
        created_at: d.created_at(),
        updated_at: d.updated_at(),
    }
}

pub(super) fn internal(e: impl std::fmt::Display) -> PlatformError {
    PlatformError::Internal {
        detail: format!("the withdrawal: {e}"),
    }
}

#[cfg(test)]
#[path = "withdrawal_tests.rs"]
pub(super) mod tests;
