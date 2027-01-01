//! Pay ▸ a two-step payment from the Shielded or Platform balance to a Dash
//! address (dw-engine `send::route`): step 1 moves the funds to one of the
//! wallet's own fresh receiving addresses with the existing move or
//! unshield, step 2 pays the recipient from the Dash wallet once they are
//! spendable there. The engine keeps the route's record; this module quotes
//! step 1, runs it, and reads each source's evidence of it.

use std::collections::HashMap;
use std::sync::Arc;

use dw_engine::platform::{self as engine, DashPay};
use dw_engine::{
    NetworkSession, RouteAuto, RoutePlan, RouteSource, RouteState, RouteStep1, RouteView,
    Step1Evidence, WalletId,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::flows::GrantRequest;
use crate::error::{AppError, ErrorCode, PlatformCode};

/// A duff in credits.
const CREDITS_PER_DUFF: u64 = 1000;

/// How many quotes step 1's amount is sized in: the payout's Core fee is the
/// same at every amount, so the second quote already fits.
const QUOTE_ROUNDS: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum SendRouteSource {
    Shielded,
    Platform,
}

impl From<SendRouteSource> for RouteSource {
    fn from(s: SendRouteSource) -> Self {
        match s {
            SendRouteSource::Shielded => RouteSource::Shielded,
            SendRouteSource::Platform => RouteSource::Platform,
        }
    }
}

impl From<RouteSource> for SendRouteSource {
    fn from(s: RouteSource) -> Self {
        match s {
            RouteSource::Shielded => SendRouteSource::Shielded,
            RouteSource::Platform => SendRouteSource::Platform,
        }
    }
}

/// What a two-step payment takes. Step 1 moves `step1Credits` (its fee
/// `step1FeeCredits` included) from the source; about `step1ExpectedDuffs`
/// reach the Dash wallet. Step 2 pays the recipient exactly `amountDuffs`
/// from the Dash wallet, its network fee (about `step2FeeDuffs`) out of what
/// step 1 moved; `leftOverDuffs` stays in the Dash wallet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SendRouteQuote {
    pub source: SendRouteSource,
    pub recipient: String,
    pub amount_duffs: u64,
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub step1_credits: u64,
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub step1_fee_credits: u64,
    pub step1_expected_duffs: u64,
    pub step2_fee_duffs: u64,
    pub left_over_duffs: u64,
    /// Step 1's grant: `sendRouteStart` runs it under a `platformOp` grant
    /// with these caps.
    pub grant: GrantRequest,
}

/// Where a two-step payment stands. `sent`: the network took it. `sending`:
/// it is being handed over. `unknown`: it was asked for, and no answer says
/// whether the network took it; `held`: the wallet still has the transaction
/// and its coins, so `sendRouteResume` can hand it over again. `cancelled.moved`: step 1 went
/// out, or may have, so its funds are (or will be) in the Dash wallet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SendRouteState {
    Moving,
    Ready,
    Sent { txid: String },
    Sending { txid: String },
    Unknown { txid: String, held: bool },
    NotMoved,
    Cancelled { moved: bool },
}

impl From<RouteState> for SendRouteState {
    fn from(s: RouteState) -> Self {
        match s {
            RouteState::Moving => SendRouteState::Moving,
            RouteState::Ready => SendRouteState::Ready,
            RouteState::Sent { txid } => SendRouteState::Sent { txid },
            RouteState::Sending { txid } => SendRouteState::Sending { txid },
            RouteState::Unknown { txid, held } => SendRouteState::Unknown { txid, held },
            RouteState::NotMoved => SendRouteState::NotMoved,
            RouteState::Cancelled { moved } => SendRouteState::Cancelled { moved },
        }
    }
}

/// `armed` sends automatically. `awaitingPassphrase` retains prior consent
/// but device unlock alone cannot send it. Resume is available in that
/// state, when automatic sending is `off`, or after a `refused` attempt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SendRouteAuto {
    Off,
    Armed,
    AwaitingPassphrase,
    Refused { error: AppError },
}

impl From<RouteAuto> for SendRouteAuto {
    fn from(a: RouteAuto) -> Self {
        match a {
            RouteAuto::Off => SendRouteAuto::Off,
            RouteAuto::Armed => SendRouteAuto::Armed,
            RouteAuto::AwaitingPassphrase => SendRouteAuto::AwaitingPassphrase,
            RouteAuto::Refused(r) => SendRouteAuto::Refused {
                error: r.error().into(),
            },
        }
    }
}

/// A two-step payment as Pay and Home show it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SendRouteView {
    pub id: String,
    pub source: SendRouteSource,
    pub recipient: String,
    pub amount_duffs: u64,
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub step1_credits: u64,
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub step1_fee_credits: u64,
    pub step1_expected_duffs: u64,
    pub step2_fee_duffs: u64,
    /// The wallet's own address step 1 pays.
    pub own_address: String,
    pub created_at: u64,
    pub state: SendRouteState,
    /// What is spendable at `ownAddress` now.
    pub arrived_duffs: u64,
    /// Whether what `state` says of step 1 (moved or not) rests on
    /// something seen: funds at `ownAddress`, step 1's noted outcome, or the
    /// source's own answer. `false` while the source can't be read, and for
    /// a route given up for a new one while its source held no record of
    /// step 1.
    pub step1_known: bool,
    /// Whether step 2 runs on its own.
    pub auto: SendRouteAuto,
    /// The earlier payments to them that the user was warned of at Start.
    pub accept_earlier: Vec<String>,
    /// Cancel was chosen and waits until another payment is sent.
    pub cancel_waits: bool,
}

impl From<RouteView> for SendRouteView {
    fn from(v: RouteView) -> Self {
        let r = v.record;
        SendRouteView {
            id: r.id,
            source: r.source.into(),
            recipient: r.recipient,
            amount_duffs: r.amount_duffs,
            step1_credits: r.step1_credits.parse().unwrap_or(0),
            step1_fee_credits: r.step1_fee_credits.parse().unwrap_or(0),
            step1_expected_duffs: r.step1_expected_duffs,
            step2_fee_duffs: r.step2_fee_duffs,
            own_address: r.own_address,
            created_at: r.created_at,
            state: v.state.into(),
            arrived_duffs: v.arrived_duffs,
            step1_known: v.step1_known,
            auto: v.auto.into(),
            accept_earlier: v.accept_earlier,
            cancel_waits: v.cancel_waits,
        }
    }
}

/// Step 1's quote for `credits`: what leaves the source, its fee, what
/// reaches the Dash wallet, the grant's caps and the move's held exit.
struct Step1Quote {
    input: u64,
    total: u64,
    fee: u64,
    expected: u64,
    grant: GrantRequest,
    exit_of: Option<String>,
}

async fn step1_quote(
    dashpay: &DashPay,
    source: SendRouteSource,
    credits: u64,
) -> Result<Step1Quote, AppError> {
    Ok(match source {
        SendRouteSource::Platform => {
            let q = dashpay
                .move_to_core_quote(engine::WithdrawAmount::Credits { credits })
                .await?;
            Step1Quote {
                input: credits,
                total: q.credits,
                fee: q.fee_credits,
                expected: q.expected_duffs,
                grant: q.grant.into(),
                exit_of: q.exit_of,
            }
        }
        SendRouteSource::Shielded => {
            let q = match dashpay.unshield_quote(credits, None).await {
                Err(engine::ShieldedError::TooManyNotes { notes, max, most }) => {
                    let available = most / CREDITS_PER_DUFF * CREDITS_PER_DUFF;
                    let arrives = dashpay.unshield_quote(available, None).await?.expected_duffs.unwrap_or(0);
                    let most = arrives.saturating_sub(step2_fee()).saturating_mul(CREDITS_PER_DUFF);
                    return Err(engine::ShieldedError::TooManyNotes { notes, max, most }.into());
                }
                result => result?,
            };
            Step1Quote {
                input: credits,
                total: q.total_credits,
                fee: q.fee_credits,
                expected: q.expected_duffs.unwrap_or(0),
                grant: q.grant.into(),
                exit_of: None,
            }
        }
    })
}

/// The first of `quote`'s answers whose arrival (`expected`) covers
/// `need_duffs`: each round asks for the shortfall on top.
async fn size_to<T, F, Fut>(
    need_duffs: u64,
    mut quote: F,
    expected: impl Fn(&T) -> u64,
) -> Result<T, AppError>
where
    F: FnMut(u64) -> Fut,
    Fut: std::future::Future<Output = Result<T, AppError>>,
{
    let mut credits = need_duffs.saturating_mul(CREDITS_PER_DUFF);
    for _ in 0..QUOTE_ROUNDS {
        let q = quote(credits).await?;
        let arrives = expected(&q);
        if arrives >= need_duffs {
            return Ok(q);
        }
        credits = credits.saturating_add((need_duffs - arrives).saturating_mul(CREDITS_PER_DUFF));
    }
    Err(dw_engine::EngineError::Internal("step 1 of the two-step payment could not be sized".into()).into())
}

/// Step 1 sized so that what reaches the Dash wallet covers the amount and
/// step 2's fee.
async fn sized_step1(
    dashpay: &DashPay,
    source: SendRouteSource,
    need_duffs: u64,
) -> Result<Step1Quote, AppError> {
    size_to(need_duffs, |credits| step1_quote(dashpay, source, credits), |q| q.expected).await
}

fn step2_fee() -> u64 {
    dw_engine::route_step2_fee()
}

fn refused(reason: &str) -> AppError {
    dw_engine::EngineError::from(dw_engine::SendFailure::RouteRefused {
        reason: reason.into(),
    })
    .into()
}

/// `sendRouteQuote`.
pub(crate) async fn quote(
    dashpay: &DashPay,
    source: SendRouteSource,
    recipient: String,
    amount_duffs: u64,
) -> Result<SendRouteQuote, AppError> {
    let fee2 = step2_fee();
    let q = sized_step1(dashpay, source, amount_duffs.saturating_add(fee2)).await?;
    Ok(SendRouteQuote {
        source,
        recipient,
        amount_duffs,
        step1_credits: q.total,
        step1_fee_credits: q.fee,
        step1_expected_duffs: q.expected,
        step2_fee_duffs: fee2,
        left_over_duffs: q.expected.saturating_sub(amount_duffs + fee2),
        grant: q.grant,
    })
}

/// Shielded history is read in pages of this many rows, up to
/// [`HISTORY_PAGES`] pages; a longer history reads as unknown.
const HISTORY_PAGE: u32 = 500;
const HISTORY_PAGES: u32 = 10;

/// What a source's rows of moves to the route's address say: one that went
/// or may still land (`true`), seen; only rows that failed and can no longer
/// land, failed; none, not seen.
fn settle(rows: impl IntoIterator<Item = bool>) -> Step1Evidence {
    let mut any = false;
    for live in rows {
        if live {
            return Step1Evidence::Seen;
        }
        any = true;
    }
    if any {
        Step1Evidence::Failed
    } else {
        Step1Evidence::NotSeen
    }
}

/// The Shielded history, or `None` where it can't settle anything: unread,
/// longer than the pages read, or empty (an account not bound yet reads as
/// empty, and a route's step 1 needed Shielded funds that left rows).
async fn shielded_rows(dashpay: &DashPay) -> Option<Vec<engine::ShieldedActivity>> {
    let mut rows = Vec::new();
    for page in 0..HISTORY_PAGES {
        let got = dashpay
            .shielded_history(page * HISTORY_PAGE, HISTORY_PAGE)
            .await
            .ok()?;
        let last = got.len() < HISTORY_PAGE as usize;
        rows.extend(got);
        if last {
            return (!rows.is_empty()).then_some(rows);
        }
    }
    None
}

/// Each source's evidence of step 1 of the routes it may still settle
/// (every route not noted as having moved nothing, or as arrived): whether
/// it holds a record of a move to the route's own address (the sources
/// record before they sign), and whether every such record failed for good.
/// A route whose step 1 runs when the sources are read is unknown: the
/// source may not have written its record yet.
async fn evidence(
    session: &Arc<NetworkSession>,
    dashpay: &DashPay,
    wallet: WalletId,
) -> Result<HashMap<String, Step1Evidence>, AppError> {
    let records = session.route_records(wallet).await?;
    let (running, open): (Vec<_>, Vec<_>) = records
        .into_iter()
        .filter(|r| !r.arrived && !matches!(r.step1, RouteStep1::Refused { .. }))
        .partition(|r| dw_engine::route_in_flight(&r.id));
    let mut found: HashMap<_, _> = (running.into_iter())
        .map(|r| (r.id, Step1Evidence::Unknown))
        .collect();
    if open.is_empty() {
        return Ok(found);
    }
    let platform = if open.iter().any(|r| r.source == RouteSource::Platform) {
        dashpay.platform_activity().await.ok()
    } else {
        None
    };
    let shielded = if open.iter().any(|r| r.source == RouteSource::Shielded) {
        shielded_rows(dashpay).await
    } else {
        None
    };
    for r in open {
        let own = Some(r.own_address.as_str());
        let e = match r.source {
            RouteSource::Platform => platform.as_ref().map(|rows| {
                settle(
                    (rows.iter())
                        .filter(|a| a.kind == engine::PlatformActivityKind::MoveToCore && a.to.as_deref() == own)
                        .map(|a| a.state != engine::PlatformActivityState::Failed || a.may_land),
                )
            }),
            RouteSource::Shielded => shielded.as_ref().map(|rows| {
                settle(
                    (rows.iter())
                        .filter(|a| a.kind == engine::ShieldedActivityKind::Withdrawal && a.counterparty.as_deref() == own)
                        .map(|a| a.status != engine::ShieldedActivityStatus::Failed),
                )
            }),
        };
        found.insert(r.id, e.unwrap_or(Step1Evidence::Unknown));
    }
    Ok(found)
}

/// `sendRoutes`.
pub(crate) async fn views(
    session: &Arc<NetworkSession>,
    dashpay: &DashPay,
    wallet: WalletId,
) -> Result<Vec<SendRouteView>, AppError> {
    let evidence = evidence(session, dashpay, wallet).await?;
    let views = session.route_views(wallet, &evidence).await?;
    if !session.route_auto_runs()
        && wakes_auto_finish_on_read(&views, std::time::Instant::now())
    {
        tauri::async_runtime::spawn(auto_finish(Arc::clone(session)));
    }
    Ok(views.into_iter().map(Into::into).collect())
}

/// The least time between two automatic passes that reads wake: a route
/// that stays ready and armed while it waits (no signing window, no peer)
/// is read as often as its card is.
const READ_WAKE_GAP: std::time::Duration = dw_engine::ROUTE_REST;

/// When a read last woke an automatic pass, or one last ended that tried a
/// payment: the read its end brings wakes no other.
static LAST_PASS: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

fn note_pass(now: std::time::Instant) {
    *LAST_PASS.lock().unwrap_or_else(|p| p.into_inner()) = Some(now);
}

/// Whether a read of the routes at `now` wakes the automatic step 2: one is
/// ready and armed, and no read woke it within [`READ_WAKE_GAP`]. Its funds
/// can become ready with no engine event to wake it (SPV verified the
/// quorum that signed step 1's payout after the payout came), and a pass
/// that finds nothing to send does nothing.
fn wakes_auto_finish_on_read(views: &[RouteView], now: std::time::Instant) -> bool {
    if !(views.iter()).any(|v| v.state == RouteState::Ready && v.auto == RouteAuto::Armed) {
        return false;
    }
    let mut last = LAST_PASS.lock().unwrap_or_else(|p| p.into_inner());
    if last.is_some_and(|at| now.saturating_duration_since(at) < READ_WAKE_GAP) {
        return false;
    }
    *last = Some(now);
    true
}

async fn view_of(
    session: &Arc<NetworkSession>,
    dashpay: &DashPay,
    wallet: WalletId,
    id: &str,
) -> Result<SendRouteView, AppError> {
    views(session, dashpay, wallet)
        .await?
        .into_iter()
        .find(|v| v.id == id)
        .ok_or_else(|| refused("unknown"))
}

/// Step 1 of the payment: what the source's own record of it is, or `None` where it
/// moved nothing.
async fn step1(
    dashpay: &DashPay,
    source: SendRouteSource,
    (q, own): (Step1Quote, String),
    grant: String,
    confirm_unrecorded: bool,
) -> Result<Option<String>, AppError> {
    match source {
        SendRouteSource::Platform => dashpay
            .move_to_core(
                engine::WithdrawAmount::Credits { credits: q.input },
                own,
                q.exit_of,
                grant,
                None,
                engine::MovePurpose::Payment,
            )
            .await
            .map(|o| {
                let failed = o.state == engine::PlatformActivityState::Failed;
                (!failed).then_some(o.id)
            })
            .map_err(AppError::from),
        SendRouteSource::Shielded => dashpay
            .unshield_to_core(
                q.input,
                Some(own),
                grant,
                confirm_unrecorded,
                engine::MovePurpose::Payment,
                None,
            )
            .await
            .map(|o| Some(o.unresolved.map(|u| u.activity_id).unwrap_or_default()))
            .map_err(AppError::from),
    }
}

/// `sendRouteStart`: records the route, then runs step 1 to a fresh own
/// receiving address under `grant`. Step 1's outcome is noted when it says
/// the move went out; on any failure the record stays unnoted and the
/// source's evidence settles it (nothing recorded there: nothing moved).
pub(crate) async fn start(
    session: &Arc<NetworkSession>,
    dashpay: &DashPay,
    wallet: WalletId,
    (source, recipient, amount_duffs, step1_credits, accept_earlier): (
        SendRouteSource,
        String,
        u64,
        u64,
        Vec<String>,
    ),
    spend_grant: String,
    grant: String,
    confirm_unrecorded: bool,
) -> Result<SendRouteView, AppError> {
    // Before anything of the payment is recorded; the move asks again.
    match session.payment_sync(wallet).await? {
        engine::PaymentSync::Ready => {}
        state => return Err(engine::PlatformError::SyncNotReady { state }.into()),
    }
    session.route_refuse_off(wallet)?;
    let evidence = evidence(session, dashpay, wallet).await?;
    if (session.route_views(wallet, &evidence).await?.iter()).any(|v| v.state.open()) {
        return Err(refused("open"));
    }
    let fee2 = step2_fee();
    let q = sized_step1(dashpay, source, amount_duffs.saturating_add(fee2)).await?;
    if q.total > step1_credits {
        return Err(refused("changed"));
    }
    let own = session.next_receive_address(wallet, None).await?.address;
    let plan = RoutePlan {
        source: source.into(),
        recipient,
        amount_duffs,
        own_address: own.clone(),
        step1_credits: q.total.to_string(),
        step1_fee_credits: q.fee.to_string(),
        step1_expected_duffs: q.expected,
        auto: true,
        spend_grant: Some(spend_grant),
        accept_earlier,
    };
    let (record, running) = session.route_begin(wallet, plan, &evidence).await?;
    let id = record.id.clone();
    let approval = grant.clone();
    // From here on nothing but the user stops the sync before step 2 is sent.
    let waits = engine::Waiting::route(wallet, &id);
    let moved = match session.payment_waits(wallet, waits).await {
        Ok(()) => step1(dashpay, source, (q, own), grant, confirm_unrecorded).await,
        Err(e) => Err(e.into()),
    };
    let may_come = match &moved {
        Ok(sent) => sent.is_some(),
        Err(e) => e.code == ErrorCode::Platform(PlatformCode::BroadcastUnknown),
    };
    if !may_come {
        session.payment_waits_no_more(waits);
    }
    let outcome = match moved {
        Ok(Some(reference)) => {
            let reference = (!reference.is_empty()).then_some(reference);
            session
                .route_note_step1(wallet, &id, RouteStep1::Sent { reference })
                .await
                .map(|_| ())
                .map_err(AppError::from)
        }
        Ok(None) => Ok(()),
        Err(e) => {
            // Refused before anything left the wallet: no evidence is needed that nothing moved.
            if nothing_left(session.vault(), &approval, e.code) {
                let code = e.code.as_str().into();
                let noted = session.route_note_step1(wallet, &id, RouteStep1::Refused { code });
                if let Err(e) = noted.await {
                    tracing::warn!(error = %e, "a refused two-step payment was not noted");
                }
            }
            Err(e)
        }
    };
    drop(running);
    outcome?;
    view_of(session, dashpay, wallet, &id).await
}

/// Whether step 1, refused with `code`, surely left nothing: its approval is still there to use, or the engine's last
/// look before the move leaves refused it.
pub(crate) fn nothing_left(vault: &dw_vault::Vault, approval: &str, code: ErrorCode) -> bool {
    code == ErrorCode::Platform(PlatformCode::SyncNotReady)
        || vault.grant_was_asked(approval).is_ok()
}

/// `sendRouteFinish`: step 2 under `grant` (a `payment` grant for the route's payment).
pub(crate) async fn finish(
    session: &Arc<NetworkSession>,
    dashpay: &DashPay,
    wallet: WalletId,
    id: &str,
    grant: String,
    accept_earlier: Vec<String>,
) -> Result<SendRouteView, AppError> {
    session.route_finish(wallet, id, grant, accept_earlier).await?;
    view_of(session, dashpay, wallet, id).await
}

/// `sendRouteResume`.
pub(crate) async fn resume(
    session: &Arc<NetworkSession>,
    dashpay: &DashPay,
    wallet: WalletId,
    id: &str,
) -> Result<SendRouteView, AppError> {
    session.route_resume(wallet, id).await?;
    view_of(session, dashpay, wallet, id).await
}

/// `sendRouteCancel`.
pub(crate) async fn cancel(
    session: &Arc<NetworkSession>,
    dashpay: &DashPay,
    wallet: WalletId,
    id: &str,
    unanswered: Option<String>,
) -> Result<SendRouteView, AppError> {
    let unanswered = unanswered.map(|txid| crate::dto::parse_txid(&txid)).transpose()?;
    let e = evidence(session, dashpay, wallet).await?;
    let e = e.get(id).copied().unwrap_or(Step1Evidence::Unknown);
    session.route_cancel(wallet, id, e, unanswered).await?;
    view_of(session, dashpay, wallet, id).await
}

/// `sendRouteDismiss`.
pub(crate) async fn dismiss(
    session: &Arc<NetworkSession>,
    dashpay: &DashPay,
    wallet: WalletId,
    id: &str,
) -> Result<(), AppError> {
    let e = evidence(session, dashpay, wallet).await?;
    let e = e.get(id).copied().unwrap_or(Step1Evidence::Unknown);
    Ok(session.route_dismiss(wallet, id, e).await?)
}

/// The engine events after which a ready route's step 2 may run on its own:
/// coins changed (the funds may have arrived or been InstantSend-locked), a
/// wallet loaded, a peer connected, a block came, or the vault was
/// fully unlocked (which arms every open route whose Start consented, so a
/// restart sends nothing before the user unlocks).
pub(crate) fn wakes_auto_finish(event: &crate::bridge::AppEvent) -> bool {
    use crate::bridge::AppEvent as E;
    use crate::dto::LockStateName;
    use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
    static ONLINE: AtomicBool = AtomicBool::new(false);
    static ARRIVALS: AtomicU64 = AtomicU64::new(0);
    static TIP: AtomicU32 = AtomicU32::new(0);
    if let E::Sync { status, .. } = event {
        let online = status.connected_peers > 0;
        let was = ONLINE.swap(online, Ordering::SeqCst);
        let came = ARRIVALS.swap(status.peer_arrivals, Ordering::SeqCst) != status.peer_arrivals;
        // While it catches up, what the blocks bring wakes it.
        let block = match status.tip_height {
            Some(tip) if status.caught_up => TIP.swap(tip, Ordering::SeqCst) != tip,
            _ => false,
        };
        return online && (!was || came || block);
    }
    matches!(
        event,
        E::Balances { .. }
            | E::NewTransactions { .. }
            | E::HistoryChanged { .. }
            | E::WalletLoadChanged { .. }
            | E::VaultLockState {
                state: LockStateName::Unlocked,
                ..
            }
    )
}

/// One automatic pass of the open session (`NetworkSession::route_auto_finish`).
pub(crate) async fn auto_finish(session: Arc<NetworkSession>) {
    let outcomes = session.route_auto_finish().await;
    if !outcomes.is_empty() {
        note_pass(std::time::Instant::now());
    }
    for (_, id, outcome) in outcomes {
        match outcome {
            Ok(_) => tracing::debug!(route = %id, "a two-step payment's step 2 ran on its own"),
            Err(e) => tracing::warn!(route = %id, error = %e, "a two-step payment's automatic step 2 was refused"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coins_history_a_wallet_load_a_peer_a_block_and_a_full_unlock_wake_the_automatic_step2() {
        use crate::bridge::AppEvent as E;
        use crate::dto::{LockStateName, SyncStatus};
        let network = || "regtest".to_owned();
        let wallet_id = || "00".repeat(32);
        let arrived = std::cell::Cell::new(0);
        let tip = std::cell::Cell::new((None, false));
        let sync = |connected_peers| E::Sync {
            network: network(),
            status: SyncStatus {
                running: true,
                checking: None,
                phases: Vec::new(),
                scan: None,
                active_phase: None,
                tip_height: tip.get().0,
                tip_time: None,
                chainlock_height: None,
                connected_peers,
                peer_arrivals: arrived.get(),
                caught_up: tip.get().1,
                seconds_since_progress: None,
                stuck: false,
            },
        };
        let lock = |state| E::VaultLockState {
            network: network(),
            state,
        };
        assert!(wakes_auto_finish(&E::Balances {
            network: network(),
            wallet_id: wallet_id(),
            balances: None,
        }));
        assert!(wakes_auto_finish(&E::HistoryChanged {
            network: network(),
            wallet_id: wallet_id(),
            txids: Vec::new(),
        }));
        assert!(wakes_auto_finish(&lock(LockStateName::Unlocked)));
        for state in [
            LockStateName::Locked,
            LockStateName::UnlockedMixingOnly,
            LockStateName::Unencrypted,
        ] {
            assert!(!wakes_auto_finish(&lock(state)));
        }
        // An attempt tells the page so when it starts and ends: no next one by that.
        assert!(!wakes_auto_finish(&E::Platform {
            network: network(),
            wallet_id: wallet_id(),
            change: crate::bridge::PlatformChangeName::PlatformAddresses,
        }));
        // No peers never wakes it; the first peer after none does, each time.
        for _ in 0..2 {
            assert!(!wakes_auto_finish(&sync(0)));
            assert!(wakes_auto_finish(&sync(2)));
            assert!(!wakes_auto_finish(&sync(2)));
        }
        // Nor the last one's going; one that came in its place does, though none
        // was ever seen to be missing.
        assert!(!wakes_auto_finish(&sync(1)));
        arrived.set(7);
        assert!(wakes_auto_finish(&sync(1)));
        assert!(!wakes_auto_finish(&sync(1)));
        // A block does once, and none of the many it catches up with.
        tip.set((Some(100), false));
        assert!(!wakes_auto_finish(&sync(1)));
        for height in [101, 102] {
            tip.set((Some(height), true));
            assert!(wakes_auto_finish(&sync(1)), "{height}");
            assert!(!wakes_auto_finish(&sync(1)), "{height}, again");
        }
    }

    #[test]
    fn a_read_wakes_the_automatic_step2_only_for_a_ready_armed_route() {
        let view = |state: RouteState, auto: RouteAuto| RouteView {
            accept_earlier: Vec::new(),
            record: dw_engine::RouteRecord {
                id: "r".into(),
                source: RouteSource::Shielded,
                recipient: "y".into(),
                amount_duffs: 1_000,
                fee_per_kb: 1_000,
                own_address: "x".into(),
                step1_credits: "2000000".into(),
                step1_fee_credits: "1000".into(),
                step1_expected_duffs: 2_000,
                step2_fee_duffs: 1_000,
                created_at: 0,
                step1: RouteStep1::Sent { reference: None },
                cancelled: false,
                arrived: false,
                auto: true,
                unpaid: false,
                left: false,
            },
            state,
            auto,
            arrived_duffs: 0,
            step1_known: true,
            cancel_waits: false,
        };
        let start = std::time::Instant::now();
        for quiet in [
            view(RouteState::Moving, RouteAuto::Armed),
            view(RouteState::Ready, RouteAuto::Off),
            view(RouteState::Ready, RouteAuto::AwaitingPassphrase),
            view(RouteState::Sent { txid: "t".into() }, RouteAuto::Armed),
        ] {
            assert!(!wakes_auto_finish_on_read(&[quiet], start));
        }
        assert!(!wakes_auto_finish_on_read(&[], start));
        let waiting = [
            view(RouteState::Moving, RouteAuto::Armed),
            view(RouteState::Ready, RouteAuto::Armed),
        ];
        assert!(wakes_auto_finish_on_read(&waiting, start));
        // Read again while it waits: one pass per gap, not one per read.
        assert!(!wakes_auto_finish_on_read(&waiting, start + READ_WAKE_GAP / 2));
        assert!(wakes_auto_finish_on_read(&waiting, start + READ_WAKE_GAP));
        // Nor the read that the end of a pass brings, however it was woken.
        let ended = start + READ_WAKE_GAP * 3;
        note_pass(ended);
        assert!(!wakes_auto_finish_on_read(&waiting, ended + READ_WAKE_GAP / 2));
        assert!(wakes_auto_finish_on_read(&waiting, ended + READ_WAKE_GAP));
    }

    #[test]
    fn a_source_settles_step1_by_its_rows_of_the_move() {
        assert_eq!(settle([]), Step1Evidence::NotSeen);
        assert_eq!(settle([false]), Step1Evidence::Failed);
        assert_eq!(settle([false, false]), Step1Evidence::Failed);
        assert_eq!(settle([false, true]), Step1Evidence::Seen);
        assert_eq!(settle([true]), Step1Evidence::Seen);
    }

    async fn sized(need: u64, fee: u64) -> (Result<u64, AppError>, Vec<u64>) {
        let asked = std::sync::Mutex::new(Vec::new());
        let quote = |credits: u64| {
            asked.lock().unwrap().push(credits);
            async move { Ok::<_, AppError>((credits / CREDITS_PER_DUFF).saturating_sub(fee)) }
        };
        let got = size_to(need, quote, |arrives: &u64| *arrives).await;
        (got, asked.into_inner().unwrap())
    }

    #[tokio::test]
    async fn step1_is_sized_up_until_what_arrives_covers_the_payment_and_its_fee() {
        // A flat fee on the way: the second quote asks for the shortfall on top.
        let (got, asked) = sized(100_000, 2_000).await;
        assert_eq!(got.unwrap(), 100_000);
        assert_eq!(asked, vec![100_000_000, 102_000_000]);
        // Nothing to take: the first quote covers it.
        let (got, asked) = sized(100_000, 0).await;
        assert_eq!(got.unwrap(), 100_000);
        assert_eq!(asked.len(), 1);
    }

    #[tokio::test]
    async fn a_quote_that_never_covers_the_payment_is_refused() {
        let (got, asked) = sized(100_000, u64::MAX).await;
        assert!(got.is_err());
        assert_eq!(asked.len(), QUOTE_ROUNDS);
    }
}
