//! App Connect sign-ins (DASHPAY F24): the sheet, the quote, the approval
//! and the answer to the app, for a request the inbox keeps by id
//! (`shell::links::ConnectLinks`). The request itself never crosses IPC
//! from the renderer: every command names its link id, and the return link
//! is built and opened here.

use dw_engine::platform as engine;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::error::{AppCode, AppError, EngineCode, ErrorCode, ErrorData};
use crate::ipc::commands;
use crate::shell::links::{ConnectLink, SignLink};

pub(crate) const EXCLUDED: &[(&str, &str)] = &[];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ConnectLevel {
    Critical,
    High,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ConnectDocumentType {
    pub contract: String,
    pub document_type: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ConnectToken {
    pub contract: String,
    pub position: u16,
}

/// A contract group as Platform proves it now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ConnectGroup {
    pub group: String,
    pub owner: String,
    pub admins: Vec<String>,
    pub contracts: Vec<String>,
    pub document_types: Vec<ConnectDocumentType>,
    pub tokens: Vec<ConnectToken>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ConnectScope {
    Contract { contract: String, tokens: bool },
    DocumentType { contract: String, document_type: String },
    Profile,
    Group { group: ConnectGroup },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ConnectTokenCharge {
    pub token_name: String,
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub max_amount: u64,
    pub decimals: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ConnectTokenCost {
    None,
    Known {
        charges: Vec<ConnectTokenCharge>,
        mutable: bool,
    },
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ConnectBinding {
    pub index: u8,
    pub primary: bool,
    pub level: ConnectLevel,
    pub scope: ConnectScope,
    pub token_cost: ConnectTokenCost,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ConnectIdentity {
    pub identity: String,
    pub username: String,
    #[ts(type = "string | null")]
    #[serde(with = "crate::dto::credits::option")]
    pub balance: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ConnectTerms {
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub funding_limit: u64,
    /// UNIX milliseconds.
    #[ts(type = "number")]
    pub expires_at_ms: u64,
}

/// The approval sheet. `label` is the app's own claim: nothing verifies
/// it. `returnsTo` is the host the app is returned to, for a request the
/// OS delivered with a return link.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ConnectSheet {
    pub request: String,
    pub app_id: String,
    pub label: String,
    pub app_owner: String,
    pub returns_to: Option<String>,
    pub identities: Vec<ConnectIdentity>,
    pub bindings: Vec<ConnectBinding>,
    pub encryption: bool,
    pub terms: ConnectTerms,
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub max_funding_limit: u64,
    /// UNIX milliseconds: the highest expiry an approval may set.
    #[ts(type = "number")]
    pub max_expires_at_ms: u64,
    /// An approval of this request went to Platform from this wallet and no
    /// response to it is published: its keys may be on the identity, and
    /// approving again with this choice reuses them.
    pub earlier_approval: Option<ConnectChoice>,
    /// UNIX milliseconds: Platform's block time the sheet was read at.
    #[ts(type = "number")]
    pub block_time_ms: u64,
    /// The digest of the group facts the bindings show, hex.
    pub groups: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ConnectChoice {
    pub identity: String,
    pub selection: Vec<u8>,
    pub terms: ConnectTerms,
}

/// What an approval costs and the `appConnect` grant to ask for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ConnectQuote {
    pub grant: crate::api::vault::GrantPurposeSpec,
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub fee: u64,
    #[ts(type = "Array<string>")]
    pub budgets: Vec<String>,
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub balance: u64,
    /// The digest of the group facts the quote read, hex: the sheet reads
    /// the request again when it shows others.
    pub groups: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ConnectDone {
    pub identity: String,
    pub keys_added: Vec<u32>,
}

/// One still-enabled AUTHENTICATION session key of a connected app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ConnectedAppKey {
    pub key_id: u32,
    pub level: ConnectLevel,
    pub scope: ConnectScope,
    #[ts(type = "string | null")]
    #[serde(with = "crate::dto::credits::option")]
    pub budget: Option<u64>,
    #[ts(type = "number | null")]
    pub expires_at_ms: Option<u64>,
}

/// One app this wallet approved for an identity that still has enabled
/// session keys on Platform. `label` is the app's own claim: nothing
/// verifies it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ConnectedApp {
    pub request: String,
    pub app_id: String,
    pub label: String,
    pub returns_to: Option<String>,
    pub identity: String,
    pub keys: Vec<ConnectedAppKey>,
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub funding_limit: u64,
    #[ts(type = "number | null")]
    pub expires_at_ms: Option<u64>,
    #[ts(type = "number")]
    pub approved_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ConnectedApps {
    pub identity: String,
    pub apps: Vec<ConnectedApp>,
    #[ts(type = "number")]
    pub block_time_ms: u64,
}

/// What disconnecting one app costs and the `appDisconnect` grant to ask for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DisconnectQuote {
    pub grant: crate::api::vault::GrantPurposeSpec,
    pub identity: String,
    pub keys: Vec<u32>,
    pub needs_legacy_key_confirmation: bool,
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub fee: u64,
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub balance: u64,
    /// True when an earlier Disconnect attempt for this app was retired after
    /// a revision or nonce conflict and may already have been charged a fee.
    pub prior_attempt_conflict: bool,
    /// Observed identity balance debit (in credits) from that retired attempt,
    /// or `null` when no balance drop was proved.
    #[ts(type = "string | null")]
    #[serde(with = "crate::dto::credits::option")]
    pub prior_attempt_debit: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DisconnectDone {
    pub identity: String,
    pub keys_disabled: Vec<u32>,
    pub keys_remaining: u32,
    /// At least one recorded key has yet to be verified on Platform.
    pub has_unresolved_keys: bool,
    /// True when an earlier sign-in response document for this approval was
    /// still in flight or confirmed on Platform, so a decryption key may
    /// already have reached the app despite the session keys being disabled.
    pub response_may_have_landed: bool,
}

/// High-visibility warning flags rendered on the `dashpay://sign` sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum SignWarning {
    MasterKey,
    FeeIncrease,
    MovesFunds,
    PartialDescription,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SignField {
    pub label: String,
    pub value: String,
    pub mono: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SignItem {
    pub heading: String,
    pub fields: Vec<SignField>,
    pub warning: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SignKeyInfo {
    pub key_id: u32,
    pub purpose: String,
    pub security_level: String,
    pub key_type: String,
}

/// Everything the approval sheet shows for a `dashpay://sign` request before
/// the user decides, plus the exact `appSign` grant specification to request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SignSheet {
    pub identity: String,
    pub username: Option<String>,
    pub transition_hash: String,
    pub signing_key: SignKeyInfo,
    pub app_id: Option<String>,
    pub app_owner: Option<String>,
    pub returns_to: Option<String>,
    /// UNIX seconds from `exp=`.
    #[ts(type = "number")]
    pub expires_at_secs: u64,
    /// UNIX milliseconds: Platform's block time when read.
    #[ts(type = "number")]
    pub block_time_ms: u64,
    pub kind: String,
    pub summary: String,
    pub summary_amount: Option<String>,
    pub warnings: Vec<SignWarning>,
    pub fields: Vec<SignField>,
    pub items: Vec<SignItem>,
    pub raw_fields_json: String,
    pub description_complete: bool,
    pub user_fee_increase: u16,
    pub grant: crate::api::vault::GrantPurposeSpec,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SignDone {
    pub identity: String,
    pub key_id: u32,
    pub transaction_id: String,
}

impl From<engine::ConnectLevel> for ConnectLevel {
    fn from(l: engine::ConnectLevel) -> Self {
        match l {
            engine::ConnectLevel::Critical => Self::Critical,
            engine::ConnectLevel::High => Self::High,
        }
    }
}

impl From<engine::ConnectScope> for ConnectScope {
    fn from(s: engine::ConnectScope) -> Self {
        use engine::ConnectScope as S;
        match s {
            S::Contract { contract, tokens } => Self::Contract { contract, tokens },
            S::DocumentType {
                contract,
                document_type,
            } => Self::DocumentType {
                contract,
                document_type,
            },
            S::Profile => Self::Profile,
            S::Group(g) => Self::Group {
                group: ConnectGroup {
                    group: g.group,
                    owner: g.owner,
                    admins: g.admins,
                    contracts: g.contracts,
                    document_types: (g.document_types.into_iter())
                        .map(|d| ConnectDocumentType {
                            contract: d.contract,
                            document_type: d.document_type,
                        })
                        .collect(),
                    tokens: (g.tokens.into_iter())
                        .map(|t| ConnectToken {
                            contract: t.contract,
                            position: t.position,
                        })
                        .collect(),
                },
            },
        }
    }
}

impl From<engine::ConnectTerms> for ConnectTerms {
    fn from(t: engine::ConnectTerms) -> Self {
        Self {
            funding_limit: t.funding_limit,
            expires_at_ms: t.expires_at_ms,
        }
    }
}

impl From<ConnectTerms> for engine::ConnectTerms {
    fn from(t: ConnectTerms) -> Self {
        Self {
            funding_limit: t.funding_limit,
            expires_at_ms: t.expires_at_ms,
        }
    }
}

impl From<engine::ConnectChoice> for ConnectChoice {
    fn from(c: engine::ConnectChoice) -> Self {
        Self {
            identity: c.identity,
            selection: c.selection,
            terms: c.terms.into(),
        }
    }
}

impl From<ConnectChoice> for engine::ConnectChoice {
    fn from(c: ConnectChoice) -> Self {
        Self {
            identity: c.identity,
            selection: c.selection,
            terms: c.terms.into(),
        }
    }
}

impl From<engine::ConnectTokenCharge> for ConnectTokenCharge {
    fn from(c: engine::ConnectTokenCharge) -> Self {
        Self {
            token_name: c.token_name,
            max_amount: c.max_amount,
            decimals: c.decimals,
        }
    }
}

impl From<engine::ConnectTokenCost> for ConnectTokenCost {
    fn from(c: engine::ConnectTokenCost) -> Self {
        match c {
            engine::ConnectTokenCost::None => Self::None,
            engine::ConnectTokenCost::Known { charges, mutable } => Self::Known {
                charges: charges.into_iter().map(Into::into).collect(),
                mutable,
            },
            engine::ConnectTokenCost::Unknown => Self::Unknown,
        }
    }
}

fn sheet_of(s: engine::ConnectSheet, link: &ConnectLink) -> ConnectSheet {
    ConnectSheet {
        request: s.request,
        app_id: s.app_id,
        label: s.label,
        app_owner: s.app_owner,
        returns_to: link.returns_to(),
        identities: (s.identities.into_iter())
            .map(|i| ConnectIdentity {
                identity: i.identity,
                username: i.username,
                balance: i.balance,
            })
            .collect(),
        bindings: (s.bindings.into_iter())
            .map(|b| ConnectBinding {
                index: b.index,
                primary: b.primary,
                level: b.level.into(),
                scope: b.scope.into(),
                token_cost: b.token_cost.into(),
            })
            .collect(),
        encryption: s.encryption,
        terms: s.terms.into(),
        max_funding_limit: s.max_funding_limit,
        max_expires_at_ms: s.max_expires_at_ms,
        earlier_approval: s.earlier_approval.map(Into::into),
        block_time_ms: s.block_time_ms,
        groups: hex::encode(s.groups),
    }
}

impl From<engine::ConnectDone> for ConnectDone {
    fn from(d: engine::ConnectDone) -> Self {
        ConnectDone {
            identity: d.identity,
            keys_added: d.keys_added,
        }
    }
}

impl From<engine::ConnectedAppKey> for ConnectedAppKey {
    fn from(k: engine::ConnectedAppKey) -> Self {
        Self {
            key_id: k.key_id,
            level: k.level.into(),
            scope: k.scope.into(),
            budget: k.budget,
            expires_at_ms: k.expires_at_ms,
        }
    }
}

impl From<engine::ConnectedApp> for ConnectedApp {
    fn from(a: engine::ConnectedApp) -> Self {
        Self {
            request: a.request,
            app_id: a.app_id,
            label: a.label,
            returns_to: a.returns_to,
            identity: a.identity,
            keys: a.keys.into_iter().map(Into::into).collect(),
            funding_limit: a.funding_limit,
            expires_at_ms: a.expires_at_ms,
            approved_at_ms: a.approved_at_ms,
        }
    }
}

impl From<engine::ConnectedApps> for ConnectedApps {
    fn from(c: engine::ConnectedApps) -> Self {
        Self {
            identity: c.identity,
            apps: c.apps.into_iter().map(Into::into).collect(),
            block_time_ms: c.block_time_ms,
        }
    }
}

impl From<engine::DisconnectDone> for DisconnectDone {
    fn from(d: engine::DisconnectDone) -> Self {
        Self {
            identity: d.identity,
            keys_disabled: d.keys_disabled,
            keys_remaining: d.keys_remaining,
            has_unresolved_keys: d.has_unresolved_keys,
            response_may_have_landed: d.response_may_have_landed,
        }
    }
}

impl From<engine::SignWarning> for SignWarning {
    fn from(w: engine::SignWarning) -> Self {
        match w {
            engine::SignWarning::MasterKey => Self::MasterKey,
            engine::SignWarning::FeeIncrease => Self::FeeIncrease,
            engine::SignWarning::MovesFunds => Self::MovesFunds,
            engine::SignWarning::PartialDescription => Self::PartialDescription,
        }
    }
}

impl From<engine::SignField> for SignField {
    fn from(f: engine::SignField) -> Self {
        Self {
            label: f.label,
            value: f.value,
            mono: f.mono,
        }
    }
}

impl From<engine::SignItem> for SignItem {
    fn from(i: engine::SignItem) -> Self {
        Self {
            heading: i.heading,
            fields: i.fields.into_iter().map(Into::into).collect(),
            warning: i.warning,
        }
    }
}

impl From<engine::SignDone> for SignDone {
    fn from(d: engine::SignDone) -> Self {
        Self {
            identity: d.identity,
            key_id: d.key_id,
            transaction_id: d.transaction_id,
        }
    }
}

fn sign_sheet_of(s: engine::SignSheet, link: &SignLink) -> SignSheet {
    let key_id = s.signing_key.key_id;
    SignSheet {
        identity: s.identity,
        username: s.username,
        transition_hash: s.transition_hash,
        signing_key: SignKeyInfo {
            key_id,
            purpose: s.signing_key.purpose,
            security_level: s.signing_key.security_level,
            key_type: s.signing_key.key_type,
        },
        app_id: s.app_id,
        app_owner: s.app_owner,
        returns_to: link.returns_to(),
        expires_at_secs: s.expires_at_secs,
        block_time_ms: s.block_time_ms,
        kind: s.kind,
        summary: s.summary,
        summary_amount: s.summary_amount,
        warnings: s.warnings.into_iter().map(Into::into).collect(),
        fields: s.fields.into_iter().map(Into::into).collect(),
        items: s.items.into_iter().map(Into::into).collect(),
        raw_fields_json: s.raw_fields_json,
        description_complete: s.description_complete,
        user_fee_increase: s.user_fee_increase,
        grant: crate::api::vault::GrantPurposeSpec::AppSign {
            identity: s.identity_id,
            transition_hash: s.transition_hash_bytes,
            key_id,
        },
    }
}

fn unknown_sign_link() -> AppError {
    AppError::invalid_argument("no such signing request")
}

fn sign_answered<T>(
    links: &crate::shell::links::SignLinks,
    link_id: &str,
    link: &SignLink,
    by: Refused,
    result: Result<T, engine::SignError>,
) -> Result<T, AppError> {
    let e = match result {
        Ok(v) => return Ok(v),
        Err(e) => e,
    };
    match (e.status(), by) {
        (Some(status), Refused::ByApproval) => links.answer(link_id, status),
        (Some(status), Refused::ByRead) => links.refuse(link_id, status),
        (None, _) => {}
    }
    let network = matches!(e, engine::SignError::Network);
    let mut e = AppError::from(e);
    if network {
        e.data = Some(ErrorData::ConnectNetwork {
            requested: link.uri.network.into(),
        });
    }
    Err(e)
}

struct SignApproving<'a> {
    links: &'a crate::shell::links::SignLinks,
    link_id: &'a str,
    armed: bool,
}

impl<'a> SignApproving<'a> {
    fn new(links: &'a crate::shell::links::SignLinks, link_id: &'a str) -> Self {
        Self {
            links,
            link_id,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for SignApproving<'_> {
    fn drop(&mut self) {
        if self.armed {
            self.links.finish(self.link_id);
        }
    }
}

/// An approval or resend finished after its WalletConnect request was
/// answered expired: the keys are on the identity all the same.
fn expired_granted() -> AppError {
    AppError::app(
        AppCode::ConnectExpiredGranted,
        "the request expired before the app got its response; the keys were added",
    )
}

fn unknown_link() -> AppError {
    AppError::invalid_argument("no such sign-in request")
}

/// A WalletConnect request may only be shown, quoted, approved or resent
/// for the wallet its session was approved for.
fn wallet_scope(link: &crate::shell::links::ConnectLink, wallet_id: &str) -> Result<(), AppError> {
    if let crate::shell::links::ConnectReturnChannel::WalletConnect(reply) = &link.return_channel {
        let approved = crate::state::parse_wallet_id(&reply.wallet_id).ok();
        if approved.is_none() || approved != crate::state::parse_wallet_id(wallet_id).ok() {
            return Err(AppError::invalid_argument(
                "this sign-in request belongs to another wallet",
            ));
        }
    }
    Ok(())
}

/// Who a refusal came from: the request's approval answers it whatever its
/// state; a read for its sheet or quote only while no approval started.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Refused {
    ByApproval,
    ByRead,
}

/// A WalletConnect request ends by itself, when its time is up or the wallet
/// locks: its app was told, so no sheet or quote offers it any longer.
fn check_still_asked(
    links: &crate::shell::links::ConnectLinks,
    link_id: &str,
) -> Result<(), AppError> {
    use crate::shell::links::ConnectReturnChannel::WalletConnect;
    let link = links.get(link_id).ok_or_else(unknown_link)?;
    let over = !link.started && link.answer.is_some();
    if over && matches!(link.return_channel, WalletConnect(_)) {
        return Err(engine::ConnectError::Stale.into());
    }
    Ok(())
}

/// What `read` answers for a sheet or quote, unless the request ended before
/// it or while it ran.
async fn while_asked<T>(
    links: &crate::shell::links::ConnectLinks,
    link_id: &str,
    read: impl Future<Output = Result<T, AppError>>,
) -> Result<T, AppError> {
    check_still_asked(links, link_id)?;
    let read = read.await?;
    check_still_asked(links, link_id)?;
    Ok(read)
}

/// Records the status a refusal answers the app with, then passes it on.
fn answered<T>(
    links: &crate::shell::links::ConnectLinks,
    link_id: &str,
    link: &ConnectLink,
    by: Refused,
    result: Result<T, engine::ConnectError>,
) -> Result<T, AppError> {
    let e = match result {
        Ok(v) => return Ok(v),
        Err(e) => e,
    };
    match (e.status(), by) {
        (Some(status), Refused::ByApproval) => links.answer(link_id, status),
        (Some(status), Refused::ByRead) => links.refuse(link_id, status),
        (None, _) => {}
    }
    let network = matches!(e, engine::ConnectError::Network);
    let mut e = AppError::from(e);
    if network {
        e.data = Some(ErrorData::ConnectNetwork {
            requested: link.uri.network.into(),
        });
    }
    Err(e)
}

/// Holds a started request as approving while its approval or a resend
/// runs, until the command returns with its outcome recorded, however it
/// returns, unless an approval that left the request open disarmed it.
struct Approving<'a> {
    links: &'a crate::shell::links::ConnectLinks,
    link_id: &'a str,
    armed: bool,
}

impl<'a> Approving<'a> {
    fn new(links: &'a crate::shell::links::ConnectLinks, link_id: &'a str) -> Self {
        Self {
            links,
            link_id,
            armed: true,
        }
    }

    /// The request reopened: a later approval owns it now.
    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for Approving<'_> {
    fn drop(&mut self) {
        if self.armed {
            self.links.finish(self.link_id);
        }
    }
}

/// Claims the started request "Retry sending" may resend: refused,
/// unanswered, while its approval or another resend still runs
/// (`connect.answered`), since that one's outcome answers the app, and
/// once the request is answered (`connect.stale` when it expired, so no
/// response goes out after the app was told so).
fn resendable<'a>(
    links: &'a crate::shell::links::ConnectLinks,
    link_id: &'a str,
) -> Result<(ConnectLink, Approving<'a>), AppError> {
    match links.resend(link_id).ok_or_else(unknown_link)? {
        crate::shell::links::Resend::Ready(link) => Ok((*link, Approving::new(links, link_id))),
        crate::shell::links::Resend::Approving => Err(engine::ConnectError::Answered.into()),
        crate::shell::links::Resend::Answered(dw_uri::connect::Status::Stale) => {
            Err(engine::ConnectError::Stale.into())
        }
        crate::shell::links::Resend::Answered(_) => Err(engine::ConnectError::Answered.into()),
    }
}

commands! {
    /// The approval sheet of the App Connect request `link_id` for the
    /// wallet `wallet_id`, which the inbox then keeps as the one on screen.
    /// A refusal answers the request (its status goes back with the return
    /// link).
    #[facade("DashPay::app_connect_sheet")]
    fn app_connect_sheet(state, wallet_id: String, link_id: String) -> ConnectSheet {
        let links = &state.shell.inbox.connect;
        wallet_scope(&links.get(&link_id).ok_or_else(unknown_link)?, &wallet_id)?;
        let link = links.show(&link_id).ok_or_else(unknown_link)?;
        let sheet = while_asked(links, &link_id, async {
            let dashpay = state.dashpay(&wallet_id).await?;
            let sheet = dashpay.app_connect_sheet(link.uri.clone()).await;
            answered(links, &link_id, &link, Refused::ByRead, sheet)
        })
        .await?;
        Ok(sheet_of(sheet, &link))
    }

    /// What approving `choice` costs and the `appConnect` grant to ask
    /// for, bound to what this quote read.
    #[facade("DashPay::app_connect_quote")]
    fn app_connect_quote(
        state,
        wallet_id: String,
        link_id: String,
        choice: ConnectChoice,
    ) -> ConnectQuote {
        let links = &state.shell.inbox.connect;
        let link = links.get(&link_id).ok_or_else(unknown_link)?;
        wallet_scope(&link, &wallet_id)?;
        let q = while_asked(links, &link_id, async {
            let dashpay = state.dashpay(&wallet_id).await?;
            let q = dashpay.app_connect_quote(link.uri.clone(), choice.into()).await;
            answered(links, &link_id, &link, Refused::ByRead, q)
        })
        .await?;
        Ok(ConnectQuote {
            grant: crate::api::vault::GrantPurposeSpec::AppConnect {
                max_credits: q.max_credits,
                request: q.request,
                plan: q.plan,
            },
            fee: q.fee,
            budgets: q.budgets.iter().map(u64::to_string).collect(),
            balance: q.balance,
            groups: hex::encode(q.groups),
        })
    }

    /// Approves `choice` under `grant` (an `appConnect` grant from this
    /// request's quote): adds the keys and sends the app its response.
    /// `app.connect_expired_granted` when the request expired while it ran
    /// and the keys were added all the same.
    #[facade("DashPay::app_connect_approve")]
    fn app_connect_approve(
        state,
        wallet_id: String,
        link_id: String,
        choice: ConnectChoice,
        grant: String,
    ) -> ConnectDone {
        let links = &state.shell.inbox.connect;
        if let Some(link) = links.get(&link_id) {
            wallet_scope(&link, &wallet_id)?;
        }
        let dashpay = state.dashpay(&wallet_id).await?;
        let reserved = match links.get(&link_id) {
            Some(crate::shell::links::ConnectLink {
                return_channel: crate::shell::links::ConnectReturnChannel::WalletConnect(reply),
                started: false,
                answer: None,
                ..
            }) => state
                .walletconnect
                .reserve_live_request(&reply.session_topic, reply.request_id, || links.start(&link_id))
                .await,
            _ => Some(links.start(&link_id)),
        };
        let Some(reserved) = reserved else {
            if links.decline(&link_id) {
                state.shell.inbox.drop_pre_routed(&link_id);
            }
            return Err(engine::ConnectError::Stale.into());
        };
        let link = reserved.ok_or(engine::ConnectError::Answered)?;
        let mut approving = Approving::new(links, &link_id);
        let done = dashpay.app_connect_approve(link.uri.clone(), choice.into(), grant).await;
        if done.as_ref().is_err_and(engine::ConnectError::keeps_open) {
            match &link.return_channel {
                crate::shell::links::ConnectReturnChannel::WalletConnect(reply) => {
                    if !(state.walletconnect)
                        .reopen_app_connect(&reply.session_topic, reply.request_id, &link_id)
                        .await
                    {
                        return Err(engine::ConnectError::Stale.into());
                    }
                }
                crate::shell::links::ConnectReturnChannel::DeepLink => links.unstart(&link_id),
            }
            approving.disarm();
        }
        let done = answered(links, &link_id, &link, Refused::ByApproval, done)?;
        if !links.complete(&link_id, done.identity.clone(), done.keys_added.clone()) {
            return Err(expired_granted());
        }
        Ok(done.into())
    }

    /// Sends the response an approval of `link_id` could not send; a
    /// request with no approval started has none (`invalid_argument`), and
    /// one whose approval or another resend still runs is refused
    /// unanswered (`connect.answered`).
    #[facade("DashPay::app_connect_retry_send")]
    fn app_connect_retry_send(state, wallet_id: String, link_id: String) -> ConnectDone {
        let links = &state.shell.inbox.connect;
        let (link, _resending) = resendable(links, &link_id)?;
        wallet_scope(&link, &wallet_id)?;
        let dashpay = state.dashpay(&wallet_id).await?;
        let done = dashpay.app_connect_retry_send(link.uri.clone()).await;
        let done = answered(links, &link_id, &link, Refused::ByApproval, done)?;
        if !links.complete(&link_id, done.identity.clone(), done.keys_added.clone()) {
            return Err(expired_granted());
        }
        Ok(done.into())
    }

    /// The user denied the request: nothing is read, derived or signed.
    /// Refused once an approval started (`connect.answered`).
    #[facade()]
    fn app_connect_deny(state, link_id: String) -> () {
        let links = &state.shell.inbox.connect;
        links.get(&link_id).ok_or_else(unknown_link)?;
        if !links.decline(&link_id) {
            return Err(engine::ConnectError::Answered.into());
        }
        Ok(())
    }

    /// Opens the return link of an answered request the OS delivered, with
    /// its answer, in the system browser, after the user's click. A request
    /// typed, pasted or scanned, or not answered yet, opens nothing:
    /// `invalid_argument`.
    #[facade()]
    fn app_connect_return(state, link_id: String) -> () {
        let link = (state.shell.inbox.connect).get(&link_id).ok_or_else(unknown_link)?;
        if matches!(
            link.return_channel,
            crate::shell::links::ConnectReturnChannel::WalletConnect(_)
        ) {
            if link.answer.is_none() {
                return Err(AppError::invalid_argument("no return link to open"));
            }
            // Answer was already sent over WalletConnect JSON-RPC; never open a browser URL.
            return Ok(());
        }
        let url = link
            .return_url()
            .ok_or_else(|| AppError::invalid_argument("no return link to open"))?;
        tauri::async_runtime::spawn_blocking(move || crate::shell::open_detached(&url))
            .await
            .map_err(|e| AppError::app(AppCode::BrowserOpen, e.to_string()))?
            .map_err(|e| AppError::app(AppCode::BrowserOpen, e.to_string()))?;
        Ok(())
    }

    /// Forgets the request: the sheet closed.
    #[facade()]
    fn app_connect_dismiss(state, link_id: String) -> () {
        state.shell.inbox.connect.forget(&link_id);
        Ok(())
    }

    /// Lists each app this wallet approved for `identity` that still has
    /// enabled session keys on Platform.
    #[facade("DashPay::app_connect_list")]
    fn app_connect_list(state, wallet_id: String, identity: String) -> ConnectedApps {
        let dashpay = state.dashpay(&wallet_id).await?;
        let apps = dashpay.app_connect_list(identity).await?;
        Ok(apps.into())
    }

    /// What disconnecting `request` on `identity` costs and the
    /// `appDisconnect` grant to ask for.
    #[facade("DashPay::app_connect_disconnect_quote")]
    fn app_connect_disconnect_quote(
        state,
        wallet_id: String,
        identity: String,
        request: String,
    ) -> DisconnectQuote {
        let dashpay = state.dashpay(&wallet_id).await?;
        let q = dashpay.app_connect_disconnect_quote(identity, request).await?;
        Ok(DisconnectQuote {
            grant: crate::api::vault::GrantPurposeSpec::AppDisconnect {
                max_credits: q.max_credits,
                identity: q.identity_id,
                request: q.request,
                revision: q.revision,
                confirmed_legacy_keys: false,
                prior_conflict: q.prior_conflict,
            },
            identity: q.identity,
            keys: q.keys,
            needs_legacy_key_confirmation: q.needs_legacy_key_confirmation,
            fee: q.fee,
            balance: q.balance,
            prior_attempt_conflict: q.prior_attempt_conflict,
            prior_attempt_debit: q.prior_attempt_debit,
        })
    }

    /// Disables the verified AUTHENTICATION session keys of `request` on
    /// `identity` under `grant` (an `appDisconnect` grant).
    #[facade("DashPay::app_connect_disconnect")]
    fn app_connect_disconnect(
        state,
        wallet_id: String,
        identity: String,
        request: String,
        grant: String,
    ) -> DisconnectDone {
        let dashpay = state.dashpay(&wallet_id).await?;
        let done = dashpay.app_connect_disconnect(identity, request, grant).await?;
        Ok(done.into())
    }

    /// The approval sheet for a `dashpay://sign` transition-signing request
    /// `link_id` on `wallet_id`.
    #[facade("DashPay::app_sign_sheet")]
    fn app_sign_sheet(state, wallet_id: String, link_id: String) -> SignSheet {
        let links = &state.shell.inbox.sign;
        let link = links.show(&link_id).ok_or_else(unknown_sign_link)?;
        if link.answer.is_some() || link.started {
            return Err(engine::SignError::Answered.into());
        }
        let dashpay = state.dashpay(&wallet_id).await?;
        let sheet = sign_answered(
            links,
            &link_id,
            &link,
            Refused::ByRead,
            dashpay.app_sign_sheet(link.uri.clone()).await,
        )?;
        Ok(sign_sheet_of(sheet, &link))
    }

    /// Signs and broadcasts the `dashpay://sign` transition `link_id` under
    /// `grant` (an `appSign` grant bound to the sheet's identity, transition
    /// hash, and key id).
    #[facade("DashPay::app_sign_approve")]
    fn app_sign_approve(
        state,
        wallet_id: String,
        link_id: String,
        grant: String,
    ) -> SignDone {
        let links = &state.shell.inbox.sign;
        links.get(&link_id).ok_or_else(unknown_sign_link)?;
        let dashpay = state.dashpay(&wallet_id).await?;
        let link = links
            .start(&link_id)
            .ok_or(engine::SignError::Answered)?;
        let mut approving = SignApproving::new(links, &link_id);
        let done = dashpay.app_sign_approve(link.uri.clone(), grant).await;
        if done.as_ref().is_err_and(engine::SignError::keeps_open) {
            links.unstart(&link_id);
            approving.disarm();
        }
        let done = sign_answered(links, &link_id, &link, Refused::ByApproval, done)?;
        links.answer(&link_id, dw_uri::connect::Status::Ok);
        Ok(done.into())
    }

    /// Re-broadcasts the identical signed bytes of a `dashpay://sign` request
    /// whose initial broadcast failed transiently.
    #[facade("DashPay::app_sign_retry_broadcast")]
    fn app_sign_retry_broadcast(state, wallet_id: String, link_id: String) -> SignDone {
        let links = &state.shell.inbox.sign;
        let (link, _resending) = match links.resend(&link_id).ok_or_else(unknown_sign_link)? {
            crate::shell::links::SignResend::Ready(link) => {
                (*link, SignApproving::new(links, &link_id))
            }
            crate::shell::links::SignResend::Approving => {
                return Err(engine::SignError::Answered.into());
            }
            crate::shell::links::SignResend::Answered(dw_uri::connect::Status::Stale) => {
                return Err(engine::SignError::Stale.into());
            }
            crate::shell::links::SignResend::Answered(_) => {
                return Err(engine::SignError::Answered.into());
            }
        };
        let dashpay = state.dashpay(&wallet_id).await?;
        let done = dashpay.app_sign_retry_broadcast(link.uri.clone()).await;
        let done = sign_answered(links, &link_id, &link, Refused::ByApproval, done)?;
        links.answer(&link_id, dw_uri::connect::Status::Ok);
        Ok(done.into())
    }

    /// The user declined the `dashpay://sign` request (`ac=declined`).
    #[facade()]
    fn app_sign_deny(state, link_id: String) -> () {
        let links = &state.shell.inbox.sign;
        links.get(&link_id).ok_or_else(unknown_sign_link)?;
        if !links.decline(&link_id) {
            return Err(engine::SignError::Answered.into());
        }
        Ok(())
    }

    /// Opens the return link of an answered OS-delivered `dashpay://sign`
    /// request in the system browser with `ac=<status>`.
    #[facade()]
    fn app_sign_return(state, link_id: String) -> () {
        let link = state
            .shell
            .inbox
            .sign
            .get(&link_id)
            .ok_or_else(unknown_sign_link)?;
        let url = link
            .return_url()
            .ok_or_else(|| AppError::invalid_argument("no return link to open"))?;
        tauri::async_runtime::spawn_blocking(move || crate::shell::open_detached(&url))
            .await
            .map_err(|e| AppError::app(AppCode::BrowserOpen, e.to_string()))?
            .map_err(|e| AppError::app(AppCode::BrowserOpen, e.to_string()))?;
        Ok(())
    }

    /// Forgets the `dashpay://sign` request whose sheet the person closed, and
    /// first the signed bytes of one that could not be sent: while those are
    /// kept, so is the request. They are the session's, and gone without one.
    #[facade("DashPay::app_sign_forget")]
    fn app_sign_dismiss(state, wallet_id: String, link_id: String) -> () {
        let links = &state.shell.inbox.sign;
        let link = links.get(&link_id).filter(|l| l.started);
        if let Some(link) = link {
            match state.dashpay(&wallet_id).await {
                Ok(dashpay) => dashpay.app_sign_forget(link.uri).await?,
                Err(e) if e.code == ErrorCode::Engine(EngineCode::NetworkNotOpen) => {}
                Err(e) => return Err(e),
            }
        }
        links.forget(&link_id);
        Ok(())
    }
}

#[cfg(test)]
#[path = "connect_tests.rs"]
mod tests;
