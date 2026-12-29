//! Deep links (DASHPAY §3.8, IOS-048, IOS-125, QT-019): the inbox the OS
//! delivers into and the routes the renderer opens.
//!
//! - **Intake.** A link arrives as a launch argument, in a second launch's
//!   arguments (forwarded by the single-instance plugin) or, on macOS, as an
//!   `Opened` event. [`Inbox::deliver`] queues it and the shell tells the
//!   renderer (`linksPending`); the renderer takes the queue
//!   (`take_links`) when it is ready, so a link that arrives before the page
//!   listens waits instead of being lost.
//! - **Bounded.** At most [`MAX_QUEUED`] links of at most [`MAX_LINK_BYTES`]
//!   each wait; a longer one is queued as a [`LinkRejected::TooLong`]
//!   marker, and further links are dropped until the renderer takes the
//!   queue.
//! - **Secret-safe.** An invitation link is a bearer secret (DASHPAY §3.8):
//!   queued links are zeroed when dropped, their text is never logged (the
//!   self-test trace records the scheme only), and an invitation goes into
//!   the engine's link stash at intake ([`intake`], DP5-01): the renderer
//!   gets [`LinkRoute::Invitation`] with the stash id only. Zeroing is best
//!   effort: the copies `classify_link` makes and the forwarded command line
//!   (D-Bus, the plugin's buffers) are not zeroed, and a link typed into
//!   File ▸ Open URI comes from the renderer.
//! - **Kept for after onboarding** (DP5-01 D2). While the window's network
//!   has no wallet, a payment or contact link goes into the stash too and
//!   comes back as [`LinkRoute::Saved`]; the renderer offers it once a
//!   wallet exists (`stashed_links`, `open_stashed_link`).
//! - **App Connect** (DASHPAY F24). A `dashpay://connect` request, or a
//!   `dash-key:` v2 one typed or scanned, is parsed here and kept in the
//!   inbox's [`ConnectLinks`] under an id, with where it came from: only a
//!   link the OS delivered may open its return link, after the user
//!   answers, and the renderer never passes a URL.
//! - **Payment links are Core's.** `dash:` and `pay:` go through dash-qt's
//!   URI handler (`api::send::uri`) for the window's network, with `pay:`
//!   read as `dash:` and the iOS `user=` key kept as the DashPay username.
//!   `dashwallet://pay=…` is rebuilt as a `dash:` URI and checked the same
//!   way.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use dw_engine::NetworkSession;
use dw_engine::platform::{BearerSecret, StashedLink, StashedLinkKind};
use dw_uri::deeplink::{DeepLink, classify_link as classify_deep_link};
use dw_uri::keyio::{self, AddressKind};
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use zeroize::Zeroizing;

use crate::api::send::uri::{self, PaymentRequestLink, PaymentUri, UriParse, UriRejected};
use crate::error::AppError;

/// The schemes the app registers with the OS (`tauri.conf.json`
/// `plugins.deep-link.desktop.schemes`).
pub const SCHEMES: [&str; 5] = ["dash", "pay", "dashwallet", "dashpay", "dash-key"];

/// Links waiting for the renderer at most.
pub const MAX_QUEUED: usize = 16;

/// The longest link queued as text. A BIP21 URI with a label and a message
/// is a few hundred bytes; dash-qt's QR limit is 255 characters.
pub const MAX_LINK_BYTES: usize = 4096;

/// The scheme of `arg` (lower-cased) when it is one the app registers.
pub fn link_scheme(arg: &str) -> Option<&'static str> {
    let (scheme, _) = arg.trim().split_once(':')?;
    SCHEMES.into_iter().find(|s| s.eq_ignore_ascii_case(scheme))
}

/// Undoes the `/` the Windows shell adds to a URL-protocol link whose
/// authority has no path. Launched through `ShellExecute` (a click, `start`,
/// `url.dll`), `dashpay://user?id=…` reaches the app as
/// `dashpay://user/?id=…` and `dashwallet://scanqr` as `dashwallet://scanqr/`
/// (electron/electron#10786). The `dashpay:` and `dashwallet:` links the app
/// reads never have a path, so a lone `/` there is dropped. `dash:` and
/// `pay:` links are opaque (no `//`) and never get one (D24).
pub fn without_shell_slash(link: String) -> String {
    let text = link.trim();
    let Some(scheme @ ("dashpay" | "dashwallet")) = link_scheme(text) else {
        return link;
    };
    let Some(after) = text[scheme.len() + 1..].strip_prefix("//") else {
        return link;
    };
    let Some(end) = after.find(['/', '?', '#']) else {
        return link;
    };
    match after[end..].strip_prefix('/') {
        Some(rest) if rest.is_empty() || rest.starts_with(['?', '#']) => {
            format!("{}//{}{rest}", &text[..=scheme.len()], &after[..end])
        }
        _ => link,
    }
}

/// Where a link came from, for the self-test trace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkSource {
    /// An argument of this launch.
    Launch,
    /// An argument of a second launch, forwarded to this instance.
    Forwarded,
    /// macOS `application:openURLs:`.
    Opened,
}

impl LinkSource {
    pub fn as_str(self) -> &'static str {
        match self {
            LinkSource::Launch => "launch",
            LinkSource::Forwarded => "forwarded",
            LinkSource::Opened => "opened",
        }
    }
}

enum Queued {
    Link(Zeroizing<String>),
    TooLong,
}

/// The links waiting for the renderer.
#[derive(Default)]
pub struct Inbox {
    queue: Mutex<VecDeque<Queued>>,
    /// Pre-routed links scoped to a network directory name (e.g. WalletConnect
    /// `dashevo_appConnect` requests), drained by [`Inbox::take`] alongside OS
    /// deep links.
    pre_routed: Mutex<VecDeque<(String, LinkRoute)>>,
    pub connect: ConnectLinks,
    pub sign: SignLinks,
}

/// Where an App Connect request came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkOrigin {
    /// Delivered by the OS (a click in a browser or another app).
    Os,
    /// Typed into Open URI, pasted or scanned: its return link is never
    /// opened (DIP "Return Link").
    Entered,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct WalletConnectOrigin {
    pub host: String,
    pub verified: bool,
    /// The wallet the session was approved for: the only one the sheet may
    /// open with.
    pub wallet_id: String,
}

/// Extracts a plain lowercase DNS host from an `https` WalletConnect peer URL.
/// Rejects missing, non-`https`, credentialed, IP-literal, single-label, or
/// malformed URLs so the App Connect sheet always shows a real DNS origin.
pub fn peer_https_host(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return None;
    }
    let parsed = reqwest::Url::parse(trimmed).ok()?;
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return None;
    }
    let host = parsed.host_str()?;
    if !host.contains('.')
        || host.parse::<std::net::IpAddr>().is_ok()
        || !dw_uri::connect::is_plain_host_name(host)
    {
        return None;
    }
    let no_edge_hyphens = host
        .split('.')
        .all(|label| !label.starts_with('-') && !label.ends_with('-'));
    no_edge_hyphens.then(|| host.to_owned())
}

/// Error returned when a WalletConnect `dashevo_appConnect` request cannot be
/// accepted into the App Connect inbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WalletConnectIntakeError {
    InvalidParams(String),
    RequestPending,
    InboxFull,
}

impl WalletConnectIntakeError {
    pub fn code(&self) -> i64 {
        match self {
            Self::InvalidParams(_) => -32602,
            Self::RequestPending | Self::InboxFull => -32000,
        }
    }

    pub fn message(&self) -> &str {
        match self {
            Self::InvalidParams(msg) => msg,
            Self::RequestPending => "request pending",
            Self::InboxFull => "App Connect inbox is busy",
        }
    }
}

/// Outcome delivered back to a WalletConnect `dashevo_appConnect` requester.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectOutcome {
    Approved {
        identity: String,
        keys_added: Vec<u32>,
    },
    Rejected {
        code: i64,
        message: String,
    },
}

/// One-shot return channel bound to a specific WalletConnect session and
/// JSON-RPC request id, carrying the session's peer metadata so the App Connect
/// sheet displays its origin host. Delivers at most one outcome.
#[derive(Clone)]
pub struct WalletConnectReply {
    pub session_topic: String,
    pub request_id: u64,
    pub peer_host: String,
    pub peer_name: String,
    pub wallet_id: String,
    sender: Arc<Mutex<Option<tokio::sync::oneshot::Sender<ConnectOutcome>>>>,
}

impl std::fmt::Debug for WalletConnectReply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WalletConnectReply")
            .field("session_topic", &self.session_topic)
            .field("request_id", &self.request_id)
            .field("peer_host", &self.peer_host)
            .field("peer_name", &self.peer_name)
            .field("wallet_id", &self.wallet_id)
            .finish_non_exhaustive()
    }
}

impl WalletConnectReply {
    pub fn channel(
        session_topic: String,
        request_id: u64,
        peer_host: String,
        peer_name: String,
        wallet_id: String,
    ) -> (Self, tokio::sync::oneshot::Receiver<ConnectOutcome>) {
        let (tx, rx) = tokio::sync::oneshot::channel();
        (
            Self {
                session_topic,
                request_id,
                peer_host,
                peer_name,
                wallet_id,
                sender: Arc::new(Mutex::new(Some(tx))),
            },
            rx,
        )
    }

    pub fn send(&self, outcome: ConnectOutcome) {
        if let Some(tx) = self.sender.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = tx.send(outcome);
        }
    }

    pub fn reject_user(&self) {
        self.send(ConnectOutcome::Rejected {
            code: dw_walletconnect::WC_ERR_USER_REJECTED,
            message: "User rejected".into(),
        });
    }

    pub fn reject_status(&self, status: dw_uri::connect::Status) {
        use dw_uri::connect::Status;
        let (code, message) = match status {
            Status::Ok => return,
            Status::Declined | Status::Stale => {
                (dw_walletconnect::WC_ERR_USER_REJECTED, "User rejected")
            }
            Status::Unsupported => (
                dw_walletconnect::WC_ERR_UNSUPPORTED_METHODS,
                "Unsupported App Connect request",
            ),
            Status::Invalid => (-32602, "Invalid App Connect request"),
            Status::Failed => (-32000, "App Connect approval failed"),
        };
        self.send(ConnectOutcome::Rejected {
            code,
            message: message.into(),
        });
    }
}

/// How an App Connect request delivers its answer back to the caller.
#[derive(Debug, Clone, Default)]
pub enum ConnectReturnChannel {
    /// Standard OS deep link or entered URI.
    #[default]
    DeepLink,
    /// WalletConnect v2 `dashevo_appConnect`: replies via JSON-RPC instead of
    /// opening any browser return link.
    WalletConnect(WalletConnectReply),
}

/// The App Connect requests the renderer can act on, by id, at most
/// [`MAX_CONNECT_LINKS`]: the oldest neither shown nor started goes first,
/// so the sheet on screen keeps its request and a running approval keeps
/// its link for "Retry sending". When every one is shown or started, a new
/// request is refused instead.
#[derive(Default)]
pub struct ConnectLinks(Mutex<VecDeque<(String, ConnectLink)>>);

/// What "Retry sending" finds for a started request.
#[derive(Debug)]
pub enum Resend {
    /// Its approval returned, and this resend now holds it: its outcome
    /// answers the request.
    Ready(Box<ConnectLink>),
    /// Its approval, or another resend, still runs and answers the request.
    Approving,
    /// It is answered already, with this status: there is nothing to resend.
    Answered(dw_uri::connect::Status),
}

/// The most App Connect requests kept.
pub const MAX_CONNECT_LINKS: usize = 8;

/// One App Connect request and its answer so far.
#[derive(Debug, Clone)]
pub struct ConnectLink {
    pub uri: dw_uri::connect::ConnectUri,
    pub origin: LinkOrigin,
    pub return_channel: ConnectReturnChannel,
    /// The status the app gets back, once the request is answered.
    pub answer: Option<dw_uri::connect::Status>,
    /// An approval started: Deny no longer answers it.
    pub started: bool,
    /// The approval that started, or a resend of its response, is still
    /// running: only its outcome may answer the request until it returns,
    /// so another "Retry sending" waits.
    pub approving: bool,
    /// Its sheet is the one the window shows: the last one read.
    pub shown: bool,
}

impl ConnectLink {
    /// The host the approval sheet displays as the request's origin / return
    /// target: the callback host for OS deep links, or the WalletConnect
    /// session peer's DNS host for WalletConnect requests.
    pub fn returns_to(&self) -> Option<String> {
        match (&self.return_channel, self.origin) {
            (ConnectReturnChannel::DeepLink, LinkOrigin::Os) => {
                self.uri.callback.as_ref().map(|c| c.host().to_owned())
            }
            (ConnectReturnChannel::WalletConnect(reply), _) => Some(reply.peer_host.clone()),
            _ => None,
        }
    }

    /// The return link with the answer, when the request came from the OS,
    /// has one and is answered. Never returns a URL for WalletConnect requests.
    pub fn return_url(&self) -> Option<String> {
        if !matches!(self.return_channel, ConnectReturnChannel::DeepLink) {
            return None;
        }
        let callback = self.uri.callback.as_ref()?;
        let answer = self.answer?;
        (self.origin == LinkOrigin::Os).then(|| callback.with_status(answer))
    }
}

impl ConnectLinks {
    /// Keeps `link` under a new id; `None` when the inbox is full of
    /// requests shown or started, none of which may go.
    pub fn put(&self, link: ConnectLink) -> Option<String> {
        let mut id = [0u8; 16];
        getrandom::getrandom(&mut id).expect("OS random source");
        let id = hex::encode(id);
        let evicted = {
            let mut links = self.0.lock().unwrap_or_else(|e| e.into_inner());
            let evicted = if links.len() >= MAX_CONNECT_LINKS {
                let oldest = links.iter().position(|(_, l)| !l.started && !l.shown)?;
                links.remove(oldest).map(|(_, l)| l)
            } else {
                None
            };
            links.push_back((id.clone(), link));
            evicted
        };
        if let Some(ConnectLink {
            return_channel: ConnectReturnChannel::WalletConnect(reply),
            ..
        }) = evicted
        {
            reply.reject_user();
        }
        Some(id)
    }

    /// Keeps a WalletConnect `link` under a new id, enforcing:
    /// - at most one open (unanswered) request per `session_topic`;
    /// - never evicts a [`ConnectReturnChannel::DeepLink`] entry to make room.
    pub fn put_walletconnect(&self, link: ConnectLink) -> Result<String, WalletConnectIntakeError> {
        let session_topic = match &link.return_channel {
            ConnectReturnChannel::WalletConnect(r) => r.session_topic.clone(),
            ConnectReturnChannel::DeepLink => {
                return Err(WalletConnectIntakeError::InvalidParams(
                    "not a WalletConnect request".into(),
                ));
            }
        };
        let mut id = [0u8; 16];
        getrandom::getrandom(&mut id).expect("OS random source");
        let id = hex::encode(id);
        let evicted = {
            let mut links = self.0.lock().unwrap_or_else(|e| e.into_inner());
            let has_open = links.iter().any(|(_, existing)| {
                existing.answer.is_none()
                    && matches!(
                        &existing.return_channel,
                        ConnectReturnChannel::WalletConnect(r) if r.session_topic == session_topic
                    )
            });
            if has_open {
                return Err(WalletConnectIntakeError::RequestPending);
            }
            let evicted = if links.len() >= MAX_CONNECT_LINKS {
                let oldest_wc = links.iter().position(|(_, existing)| {
                    !existing.started
                        && !existing.shown
                        && matches!(
                            existing.return_channel,
                            ConnectReturnChannel::WalletConnect(_)
                        )
                });
                let Some(pos) = oldest_wc else {
                    return Err(WalletConnectIntakeError::InboxFull);
                };
                links.remove(pos).map(|(_, l)| l)
            } else {
                None
            };
            links.push_back((id.clone(), link));
            evicted
        };
        if let Some(ConnectLink {
            return_channel: ConnectReturnChannel::WalletConnect(reply),
            ..
        }) = evicted
        {
            reply.reject_user();
        }
        Ok(id)
    }

    fn with<R>(&self, id: &str, f: impl FnOnce(&mut ConnectLink) -> R) -> Option<R> {
        let mut links = self.0.lock().unwrap_or_else(|e| e.into_inner());
        links.iter_mut().find(|(i, _)| i == id).map(|(_, l)| f(l))
    }

    pub fn get(&self, id: &str) -> Option<ConnectLink> {
        self.with(id, |l| l.clone())
    }

    /// Marks `id` as the request whose sheet is on screen, and no other:
    /// the window shows one sheet at a time.
    pub fn show(&self, id: &str) -> Option<ConnectLink> {
        let mut links = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let mut shown = None;
        for (i, l) in links.iter_mut() {
            l.shown = i == id;
            if l.shown {
                shown = Some(l.clone());
            }
        }
        shown
    }

    /// The link of `id` when an approval of it started: only that approval
    /// parked a response to send again.
    pub fn started(&self, id: &str) -> Option<ConnectLink> {
        self.get(id).filter(|l| l.started)
    }

    /// Records the answer of `id`; a request keeps its first answer.
    pub fn answer(&self, id: &str, status: dw_uri::connect::Status) {
        self.record(id, status, true);
    }

    /// Records a refusal of `id` that did not come from its approval, such
    /// as a failed read for its sheet: unless an approval started, whose
    /// own outcome then answers the request.
    pub fn refuse(&self, id: &str, status: dw_uri::connect::Status) {
        self.record(id, status, false);
    }

    fn record(&self, id: &str, status: dw_uri::connect::Status, started_too: bool) {
        let wc_reply = self
            .with(id, |l| {
                let first = l.answer.is_none() && (started_too || !l.started);
                if first {
                    l.answer = Some(status);
                }
                match &l.return_channel {
                    ConnectReturnChannel::WalletConnect(reply) if first => Some(reply.clone()),
                    _ => None,
                }
            })
            .flatten();
        if let Some(reply) = wc_reply {
            reply.reject_status(status);
        }
    }

    /// Records an approved App Connect outcome and delivers it on the return
    /// channel (if WalletConnect), unless `id` was answered already: the
    /// app gets the outcome recorded first. `false` when that first answer
    /// is not an approval, such as a WalletConnect request that expired
    /// while its approval ran.
    pub fn complete(&self, id: &str, identity: String, keys_added: Vec<u32>) -> bool {
        let (approved, wc_reply) = self
            .with(id, |l| {
                if let Some(answer) = l.answer {
                    return (answer == dw_uri::connect::Status::Ok, None);
                }
                l.answer = Some(dw_uri::connect::Status::Ok);
                let reply = match &l.return_channel {
                    ConnectReturnChannel::WalletConnect(reply) => Some(reply.clone()),
                    ConnectReturnChannel::DeepLink => None,
                };
                (true, reply)
            })
            .unwrap_or((true, None));
        if let Some(reply) = wc_reply {
            reply.send(ConnectOutcome::Approved {
                identity,
                keys_added,
            });
        }
        approved
    }

    /// Marks an approval of `id` started and running: the link, unless it
    /// is answered or started already.
    pub fn start(&self, id: &str) -> Option<ConnectLink> {
        self.with(id, |l| {
            (l.answer.is_none() && !l.started).then(|| {
                l.started = true;
                l.approving = true;
                l.clone()
            })
        })
        .flatten()
    }

    /// Answers `id` expired, sending nothing: its WalletConnect waiter
    /// answers the app itself. `false` when it was answered already.
    pub fn expire(&self, id: &str) -> bool {
        self.with(id, |l| {
            let open = l.answer.is_none();
            if open {
                l.answer = Some(dw_uri::connect::Status::Stale);
            }
            open
        })
        .unwrap_or(false)
    }

    /// The approval or resend of `id` returned, its outcome recorded:
    /// "Retry sending" may now answer the request.
    pub fn finish(&self, id: &str) {
        self.with(id, |l| l.approving = false);
    }

    /// Claims `id` for a "Retry sending", as [`Self::start`] does for an
    /// approval, until [`Self::finish`]: `None` when no approval of it
    /// started, [`Resend::Answered`] once it is answered, such as expired,
    /// [`Resend::Approving`] while its approval or another resend still runs.
    pub fn resend(&self, id: &str) -> Option<Resend> {
        self.with(id, |l| {
            l.started.then(|| {
                if let Some(answer) = l.answer {
                    Resend::Answered(answer)
                } else if l.approving {
                    Resend::Approving
                } else {
                    l.approving = true;
                    Resend::Ready(Box::new(l.clone()))
                }
            })
        })
        .flatten()
    }

    /// An approval ended in a refusal that keeps the request open
    /// (`ConnectError::keeps_open`): Approve and Deny answer again. Keys may
    /// already be on the identity.
    pub fn unstart(&self, id: &str) {
        self.with(id, |l| {
            l.started = false;
            l.approving = false;
        });
    }

    /// Answers `id` declined, unless an approval started or it is answered.
    pub fn decline(&self, id: &str) -> bool {
        let (declined, wc_reply) = self
            .with(id, |l| {
                let open = !l.started && l.answer.is_none();
                if open {
                    l.answer = Some(dw_uri::connect::Status::Declined);
                }
                let reply = match &l.return_channel {
                    ConnectReturnChannel::WalletConnect(r) if open => Some(r.clone()),
                    _ => None,
                };
                (open, reply)
            })
            .unwrap_or((false, None));
        if let Some(reply) = wc_reply {
            reply.reject_user();
        }
        declined
    }

    /// Declines every open (unstarted, unanswered) WalletConnect App Connect
    /// request, scoped to `session_topic` when `Some` or all WalletConnect
    /// entries when `None` (e.g. on vault lock or session close). Started
    /// approvals and OS/entered deep links are never touched. Returns the link
    /// ids that were declined.
    pub fn decline_walletconnect(&self, session_topic: Option<&str>) -> Vec<String> {
        let mut declined_ids = Vec::new();
        let mut replies = Vec::new();
        {
            let mut links = self.0.lock().unwrap_or_else(|e| e.into_inner());
            for (id, link) in links.iter_mut() {
                if link.started || link.answer.is_some() {
                    continue;
                }
                if let ConnectReturnChannel::WalletConnect(reply) = &link.return_channel
                    && session_topic.is_none_or(|topic| reply.session_topic == topic)
                {
                    link.answer = Some(dw_uri::connect::Status::Declined);
                    declined_ids.push(id.clone());
                    replies.push(reply.clone());
                }
            }
        }
        for reply in replies {
            reply.reject_user();
        }
        declined_ids
    }

    pub fn forget(&self, id: &str) {
        let removed = {
            let mut links = self.0.lock().unwrap_or_else(|e| e.into_inner());
            let mut removed = None;
            if let Some(pos) = links.iter().position(|(i, _)| i == id) {
                removed = links.remove(pos).map(|(_, l)| l);
            }
            removed
        };
        if let Some(ConnectLink {
            return_channel: ConnectReturnChannel::WalletConnect(reply),
            ..
        }) = removed
        {
            reply.reject_user();
        }
    }
}

/// The most `dashpay://sign` requests kept in the inbox at once.
pub const MAX_SIGN_LINKS: usize = 8;

/// One `dashpay://sign` request and its lifecycle state.
#[derive(Debug, Clone)]
pub struct SignLink {
    pub uri: dw_uri::sign::SignUri,
    pub origin: LinkOrigin,
    /// The status the app gets back (`ac=<status>`), once answered.
    pub answer: Option<dw_uri::connect::Status>,
    /// Signing/broadcast started: Deny no longer answers it.
    pub started: bool,
    /// Signing or retry broadcast is currently running.
    pub approving: bool,
    /// Its sheet is the one the window currently shows.
    pub shown: bool,
}

impl SignLink {
    /// Host displayed as the return target (only for OS-delivered links with `cb`).
    pub fn returns_to(&self) -> Option<String> {
        (self.origin == LinkOrigin::Os)
            .then(|| self.uri.callback.as_ref().map(|c| c.host().to_owned()))
            .flatten()
    }

    /// Return link with `ac=<status>` when OS-delivered, has `cb`, and answered.
    pub fn return_url(&self) -> Option<String> {
        let callback = self.uri.callback.as_ref()?;
        let answer = self.answer?;
        (self.origin == LinkOrigin::Os).then(|| callback.with_status(answer))
    }
}

/// What "Retry broadcast" finds for a started `dashpay://sign` request.
#[derive(Debug)]
pub enum SignResend {
    Ready(Box<SignLink>),
    Approving,
    Answered(dw_uri::connect::Status),
}

/// Bounded in-memory inbox of `dashpay://sign` requests kept by opaque id so
/// raw URIs never cross IPC from the renderer.
#[derive(Default)]
pub struct SignLinks(Mutex<VecDeque<(String, SignLink)>>);

impl SignLinks {
    pub fn put(&self, link: SignLink) -> Option<String> {
        let mut id = [0u8; 16];
        getrandom::getrandom(&mut id).expect("OS random source");
        let id = hex::encode(id);
        let mut links = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if links.len() >= MAX_SIGN_LINKS {
            let oldest = links.iter().position(|(_, l)| !l.started && !l.shown)?;
            links.remove(oldest);
        }
        links.push_back((id.clone(), link));
        Some(id)
    }

    pub fn get(&self, id: &str) -> Option<SignLink> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|(i, _)| i == id)
            .map(|(_, l)| l.clone())
    }

    pub fn show(&self, id: &str) -> Option<SignLink> {
        let mut links = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let mut found = None;
        for (i, link) in links.iter_mut() {
            if i == id {
                link.shown = true;
                found = Some(link.clone());
            } else {
                link.shown = false;
            }
        }
        found
    }

    pub fn start(&self, id: &str) -> Option<SignLink> {
        let mut links = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let (_, link) = links.iter_mut().find(|(i, _)| i == id)?;
        if link.started || link.answer.is_some() {
            return None;
        }
        link.started = true;
        link.approving = true;
        Some(link.clone())
    }

    pub fn unstart(&self, id: &str) {
        let mut links = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, link)) = links.iter_mut().find(|(i, _)| i == id) {
            link.started = false;
            link.approving = false;
        }
    }

    pub fn finish(&self, id: &str) {
        let mut links = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, link)) = links.iter_mut().find(|(i, _)| i == id) {
            link.approving = false;
        }
    }

    pub fn resend(&self, id: &str) -> Option<SignResend> {
        let mut links = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let (_, link) = links.iter_mut().find(|(i, _)| i == id)?;
        if !link.started {
            return None;
        }
        if let Some(status) = link.answer {
            return Some(SignResend::Answered(status));
        }
        if link.approving {
            return Some(SignResend::Approving);
        }
        link.approving = true;
        Some(SignResend::Ready(Box::new(link.clone())))
    }

    pub fn decline(&self, id: &str) -> bool {
        let mut links = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let Some((_, link)) = links.iter_mut().find(|(i, _)| i == id) else {
            return false;
        };
        if link.started || link.answer.is_some() {
            return false;
        }
        link.answer = Some(dw_uri::connect::Status::Declined);
        true
    }

    pub fn refuse(&self, id: &str, status: dw_uri::connect::Status) {
        let mut links = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, link)) = links.iter_mut().find(|(i, _)| i == id)
            && !link.started
            && link.answer.is_none()
        {
            link.answer = Some(status);
        }
    }

    pub fn answer(&self, id: &str, status: dw_uri::connect::Status) {
        let mut links = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, link)) = links.iter_mut().find(|(i, _)| i == id)
            && link.answer.is_none()
        {
            link.answer = Some(status);
        }
    }

    pub fn forget(&self, id: &str) {
        let mut links = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(pos) = links.iter().position(|(i, _)| i == id) {
            links.remove(pos);
        }
    }
}

impl Inbox {
    /// Queues `link`; `false` when the queue is full and it was dropped.
    pub fn deliver(&self, link: String) -> bool {
        let link = Zeroizing::new(link);
        let mut queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        if queue.len() >= MAX_QUEUED {
            return false;
        }
        let max_bytes = if dw_uri::sign::is_sign_link(&link) {
            dw_uri::sign::MAX_SIGN_URI_BYTES_OS
        } else {
            MAX_LINK_BYTES
        };
        queue.push_back(if link.len() > max_bytes {
            Queued::TooLong
        } else {
            Queued::Link(link)
        });
        true
    }

    /// Takes every queued link, in arrival order, for `network` (a
    /// directory name, checked first so a bad name leaves the queue as it
    /// was): its text, or `None` for one longer than [`MAX_LINK_BYTES`].
    pub fn drain(&self, network: &str) -> Result<Vec<Option<Zeroizing<String>>>, AppError> {
        crate::dto::parse_network(network)?;
        let mut queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        Ok(queue
            .drain(..)
            .map(|q| match q {
                Queued::Link(text) => Some(text),
                Queued::TooLong => None,
            })
            .collect())
    }

    /// Takes every queued link, routed for `network`, as
    /// [`Inbox::drain`] and [`intake`] do: `session` is the window's. An
    /// invitation that arrives with no session of `network` to keep it in
    /// stays queued, in order, for the next take; a link that fails to
    /// route is rejected alone, and the batch goes on (review r1 #8). A
    /// window already on another network (a switch went first) takes
    /// none: the page it boots again takes them for its own.
    pub async fn take(
        &self,
        session: Option<Arc<NetworkSession>>,
        network: &str,
    ) -> Result<Vec<LinkRoute>, AppError> {
        if session
            .as_ref()
            .is_some_and(|s| s.network().dir_name() != network)
        {
            crate::dto::parse_network(network)?;
            return Ok(Vec::new());
        }
        let mut routes = Vec::new();
        let mut waiting = Vec::new();
        for link in self.drain(network)? {
            let Some(text) = link else {
                routes.push(LinkRoute::rejected(LinkRejected::TooLong));
                continue;
            };
            if session.is_none() && matches!(route_text(network, &text), Ok(Routed::Invitation)) {
                waiting.push(text);
                continue;
            }
            routes.push(
                match self
                    .intake(session.clone(), network, &text, LinkOrigin::Os)
                    .await
                {
                    Ok(route) => route,
                    Err(e) => {
                        tracing::warn!(code = e.code_str(), "a queued link could not be routed");
                        LinkRoute::rejected(LinkRejected::NotALink)
                    }
                },
            );
        }
        if !waiting.is_empty() {
            let mut queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
            for text in waiting.into_iter().rev() {
                queue.push_front(Queued::Link(text));
            }
            // Links delivered meanwhile past the bound go, newest first, as
            // `deliver` would have dropped them.
            let over = queue.len().saturating_sub(MAX_QUEUED);
            if over > 0 {
                queue.truncate(MAX_QUEUED);
                tracing::warn!(dropped = over, "link queue full");
            }
        }
        {
            let mut pre = self.pre_routed.lock().unwrap_or_else(|e| e.into_inner());
            let mut keep = VecDeque::new();
            for (target_net, route) in pre.drain(..) {
                if target_net == network {
                    routes.push(route);
                } else {
                    keep.push_back((target_net, route));
                }
            }
            *pre = keep;
        }
        Ok(routes)
    }

    /// Parses a `dashpay://connect?...` URI received over WalletConnect for
    /// `network` (mainnet or testnet), validates the session peer's `https` DNS
    /// host (and any `cb` callback host against it), stores it in
    /// [`ConnectLinks`] with a WalletConnect return channel, and queues the
    /// [`LinkRoute::AppConnect`] for that network's window.
    #[allow(clippy::too_many_arguments)]
    pub fn deliver_walletconnect_app_connect_for_network(
        &self,
        network: &dw_engine::DashNetwork,
        uri_text: &str,
        peer_url: &str,
        peer_name: &str,
        session_topic: String,
        request_id: u64,
        wallet_id: String,
    ) -> Result<(String, tokio::sync::oneshot::Receiver<ConnectOutcome>), WalletConnectIntakeError>
    {
        let expected_network = match network {
            dw_engine::DashNetwork::Mainnet => dw_uri::connect::NetworkSel::Mainnet,
            dw_engine::DashNetwork::Testnet => dw_uri::connect::NetworkSel::Testnet,
            _ => {
                return Err(WalletConnectIntakeError::InvalidParams(
                    "WalletConnect only supports mainnet and testnet App Connect requests".into(),
                ));
            }
        };
        let peer_host = peer_https_host(peer_url).ok_or_else(|| {
            WalletConnectIntakeError::InvalidParams(
                "WalletConnect peer URL must be https with a plain DNS host".into(),
            )
        })?;
        if uri_text.len() > MAX_LINK_BYTES {
            return Err(WalletConnectIntakeError::InvalidParams(
                "App Connect URI is too long".into(),
            ));
        }
        let trimmed = uri_text.trim();
        if !dw_uri::connect::is_connect_link(trimmed) {
            return Err(WalletConnectIntakeError::InvalidParams(
                "not a dashpay://connect URI".into(),
            ));
        }
        let parsed = dw_uri::connect::parse(trimmed).map_err(|_| {
            WalletConnectIntakeError::InvalidParams("invalid App Connect URI".into())
        })?;
        if parsed.network != expected_network {
            return Err(WalletConnectIntakeError::InvalidParams(
                "App Connect request network does not match this WalletConnect session".into(),
            ));
        }
        if let Some(cb) = &parsed.callback
            && cb.host() != peer_host
        {
            return Err(WalletConnectIntakeError::InvalidParams(
                "App Connect callback host does not match WalletConnect peer".into(),
            ));
        }
        let (reply, rx) = WalletConnectReply::channel(
            session_topic,
            request_id,
            peer_host.clone(),
            peer_name.to_owned(),
            wallet_id.clone(),
        );
        let link = ConnectLink {
            uri: parsed,
            origin: LinkOrigin::Entered,
            return_channel: ConnectReturnChannel::WalletConnect(reply),
            answer: None,
            started: false,
            approving: false,
            shown: false,
        };
        let link_id = self.connect.put_walletconnect(link)?;
        let mut pre = self.pre_routed.lock().unwrap_or_else(|e| e.into_inner());
        if pre.len() >= MAX_QUEUED {
            self.connect.forget(&link_id);
            return Err(WalletConnectIntakeError::InboxFull);
        }
        pre.push_back((
            network.dir_name(),
            LinkRoute::AppConnect {
                link_id: link_id.clone(),
                returns_to: None,
                wallet_connect: Some(WalletConnectOrigin {
                    host: peer_host,
                    verified: false,
                    wallet_id,
                }),
            },
        ));
        Ok((link_id, rx))
    }

    #[cfg(test)]
    pub fn deliver_walletconnect_app_connect(
        &self,
        uri_text: &str,
        peer_url: &str,
        peer_name: &str,
        session_topic: String,
        request_id: u64,
        wallet_id: String,
    ) -> Result<(String, tokio::sync::oneshot::Receiver<ConnectOutcome>), WalletConnectIntakeError>
    {
        self.deliver_walletconnect_app_connect_for_network(
            &dw_engine::DashNetwork::Testnet,
            uri_text,
            peer_url,
            peer_name,
            session_topic,
            request_id,
            wallet_id,
        )
    }

    /// Drops an un-taken `pre_routed` App Connect route matching `link_id`.
    pub fn drop_pre_routed(&self, link_id: &str) {
        let mut pre = self.pre_routed.lock().unwrap_or_else(|e| e.into_inner());
        pre.retain(|(_, route)| !matches!(route, LinkRoute::AppConnect { link_id: id, .. } if id == link_id));
    }

    /// Declines open WalletConnect App Connect entries (scoped to
    /// `session_topic` when `Some`, or all when `None`) and drops any matching
    /// un-taken `pre_routed` routes.
    pub fn decline_walletconnect(&self, session_topic: Option<&str>) -> usize {
        let declined = self.connect.decline_walletconnect(session_topic);
        if !declined.is_empty() {
            let mut pre = self.pre_routed.lock().unwrap_or_else(|e| e.into_inner());
            pre.retain(|(_, route)| match route {
                LinkRoute::AppConnect { link_id, .. } => !declined.iter().any(|id| id == link_id),
                _ => true,
            });
        }
        declined.len()
    }

    pub fn len(&self) -> usize {
        self.queue.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Where a link sends the window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum LinkRoute {
    /// Pay ▸ To an address, prefilled. `username` is the DashPay name the
    /// link claims for the payee (iOS `user=`), unverified.
    Pay {
        uri: PaymentUri,
        username: Option<String>,
    },
    /// A BIP70/BIP72 payment request (`r=`, with or without an address):
    /// the request screen, which fetches it once it opens.
    PaymentRequest {
        request: PaymentRequestLink,
    },
    /// `dashwallet://scanqr`: Pay ▸ To an address, ready for a QR code.
    ScanQr,
    /// `dashpay://user`: Contacts ▸ Add contact, prefilled. The username
    /// claim is not verified here.
    AddContact {
        identity: String,
        username: String,
    },
    /// A DashPay invitation, kept in the engine's link stash under
    /// `link_id`. The link, a bearer secret, does not cross IPC.
    Invitation {
        link_id: String,
    },
    /// An App Connect sign-in request, kept in the inbox under `link_id`.
    /// `returns_to` is the host the return link opens, for a request the
    /// OS delivered with one; never for one typed, pasted or scanned.
    AppConnect {
        link_id: String,
        returns_to: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        wallet_connect: Option<WalletConnectOrigin>,
    },
    /// A `dashpay://sign` transition-signing request, kept in the inbox under
    /// `link_id`. `returns_to` is the host the return link opens, only for an
    /// OS-delivered link with a valid `cb`.
    AppSign {
        link_id: String,
        returns_to: Option<String>,
    },
    /// A payment or contact link that arrived while the network has no
    /// wallet: kept in the link stash and offered once a wallet exists.
    Saved {
        link: StashedLinkInfo,
    },
    /// A link the desktop wallet recognises but does not act on.
    Unsupported {
        what: UnsupportedLink,
    },
    Rejected {
        reason: LinkRejected,
    },
}

impl LinkRoute {
    fn rejected(reason: LinkRejected) -> Self {
        LinkRoute::Rejected { reason }
    }

    /// The route's `kind`, as the JSON tags it: for logs.
    pub fn kind_name(&self) -> &'static str {
        match self {
            LinkRoute::Pay { .. } => "pay",
            LinkRoute::PaymentRequest { .. } => "paymentRequest",
            LinkRoute::ScanQr => "scanQr",
            LinkRoute::AddContact { .. } => "addContact",
            LinkRoute::Invitation { .. } => "invitation",
            LinkRoute::AppConnect { .. } => "appConnect",
            LinkRoute::AppSign { .. } => "appSign",
            LinkRoute::Saved { .. } => "saved",
            LinkRoute::Unsupported { .. } => "unsupported",
            LinkRoute::Rejected { .. } => "rejected",
        }
    }
}

/// Links the desktop wallet does not act on (D-row "links").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum UnsupportedLink {
    /// `dashwallet://request=address`: the iOS inter-app address hand-off
    /// (IOS-125), which needs a callback scheme the desktop has no use for.
    AddressRequest,
    /// `dash-key:` / `dash-st:` (DashConnect), from Open URI only.
    DashConnect,
    /// An exchange integration callback (Uphold).
    Integration,
}

/// Why a link was not routed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum LinkRejected {
    /// Not a link the wallet reads.
    NotALink,
    /// Longer than the shell queues.
    TooLong,
    /// A payment link dash-qt's URI handler refused.
    Payment { reason: UriRejected },
    /// An invitation that could not be kept (no network open, or the stash
    /// failed): open it again.
    NotSaved,
    /// An App Connect request this wallet cannot read or answer.
    Connect { reason: ConnectRejected },
}

/// Why an App Connect link was refused before any sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ConnectRejected {
    /// It breaks the protocol's rules.
    Invalid,
    /// A version or binding this wallet does not support.
    Unsupported,
    /// A `dashpay://` verb this version does not know.
    NeedsNewerWallet,
    /// Every request the inbox keeps is on screen or being approved.
    Busy,
}

/// A link in the stash, without its text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct StashedLinkInfo {
    pub id: String,
    pub kind: StashedLinkKindName,
    /// UNIX seconds.
    #[ts(type = "number")]
    pub stashed_at: u64,
    /// UNIX seconds: the link is dropped from then on.
    #[ts(type = "number")]
    pub expires_at: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum StashedLinkKindName {
    Payment,
    Contact,
    Invitation,
}

impl From<StashedLink> for StashedLinkInfo {
    fn from(l: StashedLink) -> Self {
        StashedLinkInfo {
            id: l.id,
            kind: match l.kind {
                StashedLinkKind::Payment => StashedLinkKindName::Payment,
                StashedLinkKind::Contact => StashedLinkKindName::Contact,
                StashedLinkKind::Invitation => StashedLinkKindName::Invitation,
            },
            stashed_at: l.stashed_at,
            expires_at: l.expires_at,
        }
    }
}

/// A link routed before intake: an invitation still needs its stash id,
/// an App Connect request its inbox id.
#[derive(Debug, PartialEq)]
pub(crate) enum Routed {
    Route(LinkRoute),
    Invitation,
    Connect(Box<dw_uri::connect::ConnectUri>),
    Sign(Box<dw_uri::sign::SignUri>),
}

/// Takes one link in (DP5-01 D2, D3): routes it for `network`, then keeps
/// it in the engine's link stash when it must wait. An invitation always
/// waits there, and its route names the stash id; without the window's
/// session it is [`LinkRejected::NotSaved`]. A payment or contact link
/// waits while the session has no wallet ([`LinkRoute::Saved`]); otherwise,
/// or when keeping it fails, it routes as before. `session` is the
/// window's; one of another network counts as none.
impl Inbox {
    pub async fn intake(
        &self,
        session: Option<Arc<NetworkSession>>,
        network: &str,
        text: &str,
        origin: LinkOrigin,
    ) -> Result<LinkRoute, AppError> {
        let routed = route_text_with_origin(network, text, origin)?;
        let session = session.filter(|s| s.network().dir_name() == network);
        let stash = |s: Arc<NetworkSession>| async move {
            s.stash_link(BearerSecret::new(text.trim().to_owned()))
                .await
        };
        let route = match (routed, session) {
            (Routed::Invitation, None) => LinkRoute::rejected(LinkRejected::NotSaved),
            (Routed::Invitation, Some(s)) => match stash(s).await {
                Ok(link) => LinkRoute::Invitation { link_id: link.id },
                Err(e) => {
                    tracing::warn!(code = e.code(), "an invitation link could not be kept");
                    LinkRoute::rejected(LinkRejected::NotSaved)
                }
            },
            (
                Routed::Route(
                    r @ (LinkRoute::Pay { .. }
                    | LinkRoute::PaymentRequest { .. }
                    | LinkRoute::AddContact { .. }),
                ),
                Some(s),
            ) if s.wallet_infos().is_ok_and(|w| w.is_empty()) => match stash(s).await {
                Ok(link) => LinkRoute::Saved { link: link.into() },
                Err(e) => {
                    tracing::warn!(
                        code = e.code(),
                        "a link could not be kept for after onboarding"
                    );
                    r
                }
            },
            (Routed::Route(r), _) => r,
            (Routed::Connect(uri), _) => {
                let link = ConnectLink {
                    uri: *uri,
                    origin,
                    return_channel: ConnectReturnChannel::DeepLink,
                    answer: None,
                    started: false,
                    approving: false,
                    shown: false,
                };
                let returns_to = link.returns_to();
                match self.connect.put(link) {
                    Some(link_id) => LinkRoute::AppConnect {
                        link_id,
                        returns_to,
                        wallet_connect: None,
                    },
                    None => LinkRoute::rejected(LinkRejected::Connect {
                        reason: ConnectRejected::Busy,
                    }),
                }
            }
            (Routed::Sign(uri), _) => {
                let link = SignLink {
                    uri: *uri,
                    origin,
                    answer: None,
                    started: false,
                    approving: false,
                    shown: false,
                };
                let returns_to = link.returns_to();
                match self.sign.put(link) {
                    Some(link_id) => LinkRoute::AppSign {
                        link_id,
                        returns_to,
                    },
                    None => LinkRoute::rejected(LinkRejected::Connect {
                        reason: ConnectRejected::Busy,
                    }),
                }
            }
        };
        // The route's kind only: never the link or what it carries (D14).
        tracing::debug!(route = route.kind_name(), "link taken in");
        Ok(route)
    }
}

/// Routes one link for `network` without intake, for tests: an invitation
/// is [`LinkRejected::NotSaved`] here.
#[cfg(test)]
pub(crate) fn route(network: &str, text: &str) -> Result<LinkRoute, AppError> {
    Ok(match route_text(network, text)? {
        Routed::Route(r) => r,
        Routed::Invitation => LinkRoute::rejected(LinkRejected::NotSaved),
        Routed::Connect(_) => LinkRoute::AppConnect {
            link_id: String::new(),
            returns_to: None,
            wallet_connect: None,
        },
        Routed::Sign(_) => LinkRoute::AppSign {
            link_id: String::new(),
            returns_to: None,
        },
    })
}

/// Routes one link (Open URI, or a queued one) for `network`.
pub(crate) fn route_text(network: &str, text: &str) -> Result<Routed, AppError> {
    route_text_with_origin(network, text, LinkOrigin::Entered)
}

pub(crate) fn route_text_with_origin(
    network: &str,
    text: &str,
    origin: LinkOrigin,
) -> Result<Routed, AppError> {
    let max_bytes = if dw_uri::sign::is_sign_link(text) {
        match origin {
            LinkOrigin::Os => dw_uri::sign::MAX_SIGN_URI_BYTES_OS,
            LinkOrigin::Entered => dw_uri::sign::MAX_SIGN_URI_BYTES_SCANNER,
        }
    } else {
        MAX_LINK_BYTES
    };
    if text.len() > max_bytes {
        return Ok(Routed::Route(LinkRoute::rejected(LinkRejected::TooLong)));
    }
    let text = text.trim();
    if let Some("dash" | "pay") = link_scheme(text) {
        let rest = text.split_once(':').map_or("", |(_, rest)| rest);
        let username = dw_uri::ext::parse_payment_uri(text)
            .and_then(|r| r.dashpay_username)
            .filter(|u| !u.trim().is_empty());
        return pay(network, &Zeroizing::new(format!("dash:{rest}")), username).map(Routed::Route);
    }
    Ok(Routed::Route(match classify_deep_link(text) {
        DeepLink::Payment(req) => return payment_link(network, req).map(Routed::Route),
        DeepLink::ScanQr => LinkRoute::ScanQr,
        DeepLink::DashPayUser(user) => LinkRoute::AddContact {
            identity: user.identity_base58(),
            username: user.username,
        },
        DeepLink::Invitation(secret) => {
            drop(Zeroizing::new(secret));
            return Ok(Routed::Invitation);
        }
        DeepLink::AddressRequest { .. } => LinkRoute::Unsupported {
            what: UnsupportedLink::AddressRequest,
        },
        DeepLink::DashConnectKey(text) | DeepLink::DashConnect(text)
            if dw_uri::connect::is_connect_link(&text) =>
        {
            return Ok(connect_link(&text));
        }
        DeepLink::DashSign(text) => {
            return Ok(sign_link(&text, origin));
        }
        DeepLink::DashConnectKey(_) | DeepLink::DashConnectSt(_) | DeepLink::DashConnect(_) => {
            LinkRoute::Unsupported {
                what: UnsupportedLink::DashConnect,
            }
        }
        DeepLink::NeedsNewerWallet => LinkRoute::rejected(LinkRejected::Connect {
            reason: ConnectRejected::NeedsNewerWallet,
        }),
        DeepLink::Integration(_) => LinkRoute::Unsupported {
            what: UnsupportedLink::Integration,
        },
        DeepLink::Unknown => LinkRoute::rejected(LinkRejected::NotALink),
    }))
}

/// A `dashpay://sign` request, parsed with the origin's URI byte ceiling.
fn sign_link(text: &str, origin: LinkOrigin) -> Routed {
    use dw_uri::connect::Status;
    let max_bytes = match origin {
        LinkOrigin::Os => dw_uri::sign::MAX_SIGN_URI_BYTES_OS,
        LinkOrigin::Entered => dw_uri::sign::MAX_SIGN_URI_BYTES_SCANNER,
    };
    match dw_uri::sign::parse(text, max_bytes) {
        Ok(uri) => Routed::Sign(Box::new(uri)),
        Err(refusal) => Routed::Route(LinkRoute::rejected(LinkRejected::Connect {
            reason: match refusal.status {
                Status::Unsupported => ConnectRejected::Unsupported,
                _ => ConnectRejected::Invalid,
            },
        })),
    }
}

/// An App Connect request, parsed: refused as the codec says, else kept
/// for intake.
fn connect_link(text: &str) -> Routed {
    use dw_uri::connect::Status;
    match dw_uri::connect::parse(text) {
        Ok(uri) => Routed::Connect(Box::new(uri)),
        Err(refusal) => Routed::Route(LinkRoute::rejected(LinkRejected::Connect {
            reason: match refusal.status {
                Status::Unsupported => ConnectRejected::Unsupported,
                _ => ConnectRejected::Invalid,
            },
        })),
    }
}

/// `dashwallet://pay=…` (or, from Open URI, an https payment string):
/// rebuilt as a `dash:` URI and checked as dash-qt reads it.
fn payment_link(network: &str, req: dw_uri::ext::PaymentRequest) -> Result<LinkRoute, AppError> {
    let payment = |reason| Ok(LinkRoute::rejected(LinkRejected::Payment { reason }));
    let Some(address) = req.address else {
        return payment(UriRejected::Unparsable);
    };
    // The iOS hand-off has no memo, which a shielded payee may need to
    // credit the payment: it stays a link to a Dash address.
    let core = crate::dto::parse_network(network)?.core_network();
    if let AddressKind::Shielded(_) = keyio::classify_address(&address, core)
        && let Err(e) = keyio::decode_destination(address.trim(), core)
    {
        return payment(UriRejected::InvalidAddress { problem: e.into() });
    }
    // The username travels beside the URI, not in it.
    match uri::build_payment_uri(address, req.amount, req.label, req.message, None) {
        Ok(dash_uri) => pay(network, &dash_uri, req.dashpay_username),
        Err(_) => payment(UriRejected::InvalidAmount),
    }
}

fn pay(network: &str, dash_uri: &str, username: Option<String>) -> Result<LinkRoute, AppError> {
    Ok(match uri::parse_payment_uri(network, dash_uri)? {
        UriParse::Accepted { uri } => LinkRoute::Pay { uri, username },
        UriParse::PaymentRequest { request } => LinkRoute::PaymentRequest { request },
        UriParse::Rejected { reason } => LinkRoute::rejected(LinkRejected::Payment { reason }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ADDR: &str = "XwnLY9Tf7Zsef8gMGL2fhWA9ZmMjt4KPwg";

    fn r(text: &str) -> LinkRoute {
        route("mainnet", text).unwrap()
    }

    fn pay_route(address: &str, amount: Option<u64>, label: Option<&str>) -> LinkRoute {
        LinkRoute::Pay {
            uri: PaymentUri {
                address: address.into(),
                amount,
                label: label.map(Into::into),
                message: None,
                memo: None,
            },
            username: None,
        }
    }

    #[test]
    fn only_the_registered_schemes_are_links() {
        assert_eq!(link_scheme("dash:X"), Some("dash"));
        assert_eq!(link_scheme("  PAY:X"), Some("pay"));
        assert_eq!(link_scheme("DashPay://user"), Some("dashpay"));
        assert_eq!(link_scheme("dashwallet://scanqr"), Some("dashwallet"));
        assert_eq!(link_scheme("dash-key:request?n=t&v=2"), Some("dash-key"));
        for other in ["https://x", "file.txt", "-psn_0_1", "--datadir", ""] {
            assert_eq!(link_scheme(other), None, "{other}");
        }
    }

    #[test]
    fn dash_and_pay_links_are_read_as_dash_qt_reads_them() {
        let expect = pay_route(ADDR, Some(150_000_000), Some("a b"));
        assert_eq!(r(&format!("dash:{ADDR}?amount=1.5&label=a%20b")), expect);
        assert_eq!(r(&format!("pay:{ADDR}?amount=1.5&label=a%20b")), expect);
        assert_eq!(r(&format!("PAY:{ADDR}?amount=1.5&label=a%20b")), expect);
        // iOS `user=` names the payee's DashPay account.
        assert_eq!(
            r(&format!("pay:{ADDR}?user=alice")),
            LinkRoute::Pay {
                uri: PaymentUri {
                    address: ADDR.into(),
                    amount: None,
                    label: None,
                    message: None,
                    memo: None,
                },
                username: Some("alice".into()),
            }
        );
        let payment = |reason| LinkRoute::Rejected {
            reason: LinkRejected::Payment { reason },
        };
        assert_eq!(
            r(&format!("dash://{ADDR}")),
            payment(UriRejected::DoubleSlash)
        );
        assert_eq!(
            r(&format!("pay://{ADDR}")),
            payment(UriRejected::DoubleSlash)
        );
        assert_eq!(
            r(&format!("dash:{ADDR}?amount=-1")),
            payment(UriRejected::InvalidAmount)
        );
        assert_eq!(
            r(&format!("dash:{ADDR}?req-flux=1")),
            payment(UriRejected::Unparsable)
        );
        // The window's network decides the address.
        assert!(matches!(
            route("testnet", &format!("dash:{ADDR}")).unwrap(),
            LinkRoute::Rejected {
                reason: LinkRejected::Payment {
                    reason: UriRejected::InvalidAddress { .. }
                }
            }
        ));
        // A payment request wins over the address beside it (BIP72), and
        // `pay:` reads as `dash:`.
        let request = |uri: &str| LinkRoute::PaymentRequest {
            request: PaymentRequestLink {
                uri: uri.into(),
                host: Some("merchant.example".into()),
            },
        };
        assert_eq!(
            r("dash:?r=https://merchant.example/pr"),
            request("dash:?r=https://merchant.example/pr")
        );
        assert_eq!(
            r(&format!(
                "pay:{ADDR}?amount=1&r=https%3A%2F%2Fmerchant.example%2Fpr"
            )),
            request(&format!(
                "dash:{ADDR}?amount=1&r=https%3A%2F%2Fmerchant.example%2Fpr"
            ))
        );
        // An empty `r=` is no request.
        assert_eq!(r(&format!("dash:{ADDR}?r=")), pay_route(ADDR, None, None));
    }

    #[test]
    fn a_link_to_a_shielded_address_opens_pay_with_its_memo() {
        const TSHIELDED: &str =
            "tdash1zrlpvqcgyx2rag5d5rkhq0wy69hz3q37xe54xlrreqgp8htpv3gmm2l52gznxha0fd3kq9s9zx9et";
        let expect = LinkRoute::Pay {
            uri: PaymentUri {
                address: TSHIELDED.into(),
                amount: Some(10_000_000),
                label: None,
                message: None,
                memo: Some("Für Ana ❤".into()),
            },
            username: None,
        };
        let link = format!("dash:{TSHIELDED}?amount=0.1&memo=F%C3%BCr%20Ana%20%E2%9D%A4");
        assert_eq!(route("testnet", &link).unwrap(), expect);
        assert_eq!(route("testnet", &format!("  {link}\n")).unwrap(), expect);
        let pay = format!("PAY:{TSHIELDED}?amount=0.1&memo=F%C3%BCr%20Ana%20%E2%9D%A4");
        assert_eq!(route("testnet", &pay).unwrap(), expect);
        // The window's network decides, as for a Dash address.
        assert!(matches!(
            route("mainnet", &link).unwrap(),
            LinkRoute::Rejected {
                reason: LinkRejected::Payment {
                    reason: UriRejected::InvalidAddress { .. }
                }
            }
        ));
        // The iOS hand-off carries no memo: a shielded address there is refused.
        assert!(matches!(
            route(
                "testnet",
                &format!("dashwallet://pay={TSHIELDED}&sender=shop&amount=0.1&memo=x")
            )
            .unwrap(),
            LinkRoute::Rejected {
                reason: LinkRejected::Payment {
                    reason: UriRejected::InvalidAddress { .. }
                }
            }
        ));
        assert_eq!(
            route("testnet", &format!("dash:{TSHIELDED}?req-memo=x")).unwrap(),
            LinkRoute::Rejected {
                reason: LinkRejected::Payment {
                    reason: UriRejected::Unparsable
                }
            }
        );
    }

    #[test]
    fn the_windows_shell_slash_is_undone_for_hierarchical_links() {
        let fix = |s: &str| without_shell_slash(s.to_owned());
        let id = "US517G5965aydkZ46HS38QLi7UQiSojurfbQfKCELFx";
        let user = format!("dashpay://user?id={id}&username=bob");
        assert_eq!(fix(&format!("dashpay://user/?id={id}&username=bob")), user);
        assert_eq!(fix(&user), user);
        assert_eq!(fix("dashwallet://scanqr/"), "dashwallet://scanqr");
        assert_eq!(fix("DashPay://user/#x"), "DashPay://user#x");
        // A real path, and the opaque payment links, stay as they are.
        assert_eq!(fix("dashwallet://x/scanqr"), "dashwallet://x/scanqr");
        assert_eq!(fix("dashpay://user//?id=1"), "dashpay://user//?id=1");
        assert_eq!(fix("pay:yAddr?label=a/"), "pay:yAddr?label=a/");
        assert_eq!(fix("dash:yAddr/"), "dash:yAddr/");
        assert_eq!(fix("dashpay:user"), "dashpay:user");
        // As the router reads it: the slashed link is not a link at all.
        let r = |s: &str| route("mainnet", s).unwrap();
        assert!(matches!(
            r(&format!("dashpay://user/?id={id}&username=bob")),
            LinkRoute::Rejected { .. }
        ));
        assert!(matches!(
            r(&fix(&format!("dashpay://user/?id={id}&username=bob"))),
            LinkRoute::AddContact { .. }
        ));
    }

    #[test]
    fn dashwallet_links_follow_ios() {
        assert_eq!(r("dashwallet://scanqr"), LinkRoute::ScanQr);
        assert_eq!(
            r(&format!("dashwallet://pay={ADDR}&sender=shop")),
            pay_route(
                ADDR,
                None,
                Some("Application Shop is requesting a payment to")
            )
        );
        assert_eq!(
            r("dashwallet://request=address&sender=shop"),
            LinkRoute::Unsupported {
                what: UnsupportedLink::AddressRequest
            }
        );
        assert_eq!(
            r("dashwallet://brokers/coinbase/connect"),
            LinkRoute::Rejected {
                reason: LinkRejected::NotALink
            }
        );
    }

    #[test]
    fn dashpay_links_route_without_their_secrets() {
        let user = dw_uri::deeplink::DashPayUserLink {
            identity_id: [7; 32],
            username: "bob".into(),
        };
        let id = user.identity_base58();
        assert_eq!(
            r(&format!("dashpay://user?id={id}&username=bob.dash")),
            LinkRoute::AddContact {
                identity: id.clone(),
                username: "bob".into(),
            }
        );
        assert_eq!(
            r("dashpay://user?id=notbase58&username=bob"),
            LinkRoute::Rejected {
                reason: LinkRejected::NotALink
            }
        );
        // An invitation needs the stash (intake); routed alone it names
        // nothing of the link.
        for invite in [
            "dashpay://invite?du=alice&assetlocktx=00&pk=secret&islock=00",
            "https://invitations.dashpay.io/applink?du=alice&pk=secret",
        ] {
            assert_eq!(route_text("mainnet", invite).unwrap(), Routed::Invitation);
            let json = serde_json::to_string(&r(invite)).unwrap();
            assert_eq!(json, r#"{"kind":"rejected","reason":{"kind":"notSaved"}}"#);
        }
    }

    #[test]
    fn the_inbox_is_bounded_and_keeps_order() {
        let inbox = Inbox::default();
        assert!(inbox.deliver("dashwallet://scanqr".into()));
        assert!(inbox.deliver(format!("dash:{ADDR}?{}", "x".repeat(MAX_LINK_BYTES))));
        assert!(inbox.deliver("nonsense".into()));
        for _ in 3..MAX_QUEUED {
            assert!(inbox.deliver("dashwallet://scanqr".into()));
        }
        assert!(!inbox.deliver("dashwallet://scanqr".into()), "full");
        assert_eq!(inbox.len(), MAX_QUEUED);
        // A bad network leaves the queue as it was.
        assert!(inbox.drain("moon").is_err());
        assert_eq!(inbox.len(), MAX_QUEUED);
        let routes: Vec<LinkRoute> = inbox
            .drain("mainnet")
            .unwrap()
            .into_iter()
            .map(|l| match l {
                Some(text) => r(&text),
                None => LinkRoute::rejected(LinkRejected::TooLong),
            })
            .collect();
        assert_eq!(routes.len(), MAX_QUEUED);
        assert_eq!(routes[0], LinkRoute::ScanQr);
        assert_eq!(
            routes[1],
            LinkRoute::Rejected {
                reason: LinkRejected::TooLong
            }
        );
        assert_eq!(
            routes[2],
            LinkRoute::Rejected {
                reason: LinkRejected::NotALink
            }
        );
        assert!(inbox.is_empty());
        assert!(inbox.deliver("dashwallet://scanqr".into()), "room again");
    }

    #[test]
    fn routes_serialise_with_a_kind() {
        assert_eq!(
            serde_json::to_value(r("dashwallet://request=address&sender=x")).unwrap(),
            serde_json::json!({"kind": "unsupported", "what": "addressRequest"})
        );
        assert_eq!(
            serde_json::to_value(r(&format!("dash:{ADDR}?amount=1"))).unwrap(),
            serde_json::json!({
                "kind": "pay",
                "uri": {"address": ADDR, "amount": 100_000_000, "label": null, "message": null, "memo": null},
                "username": null,
            })
        );
    }
}
