//! `DashPay::status`, the banner state (BL-153; DASHPAY §3.6, F1): what
//! the identity chip, the Home card and the Contacts empty state show.
//!
//! The call is sync and offline-safe: it reads memory (the bring-up's
//! outcome, the identity list, the sync tracker, the vault's seed index)
//! and app.sqlite (registration rows, contest watches, main-name rows, the
//! bring-up markers), never Platform. [`derive_status`] holds the rules
//! (`docs/design/BL-153-dashpay-status.md`); [`NetworkSession::dashpay_status_of`]
//! gathers what they read.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use dw_appdb::{ContestWatch, RegistrationRow};
use tokio::runtime::Handle;
use tokio::task::AbortHandle;

use super::bringup::read_bring_up_markers;
use super::contest_watch::{Seen, watch_of};
use super::names::same_name;
use super::registration_flow::failure_of;
use super::registration_rows::{Decoded, Funding, Phase};
use super::runtime::guard;
use super::startup::{DashPayStatus, NoIdentityReason, OpenContest, StartupStatus};
use crate::events::{SessionHub, unix_now};
use crate::{EngineError, NetworkSession, PlatformChange, WalletId};

/// The main identity as the identity list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MainIdentity {
    pub(super) identity: String,
    /// The names it shows (owned by Platform's evidence).
    pub(super) names: Vec<String>,
    /// The labels it still contends for, as the library lists them: the
    /// watch's end of a contest drops its label (D20).
    pub(super) open_contests: Vec<String>,
}

/// Everything [`derive_status`] reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct StatusInputs {
    /// The wallet has no keys.
    pub(super) read_only: bool,
    pub(super) startup: StartupStatus,
    /// The identity the bring-up named.
    pub(super) startup_identity: Option<String>,
    pub(super) main: Option<MainIdentity>,
    /// The identity list was read from the library, not the snapshot a
    /// sync pass left (DEC-138): only then does an empty list, or a list of
    /// names, say anything.
    pub(super) live: bool,
    pub(super) registrations: Vec<RegistrationRow>,
    pub(super) contests: Vec<ContestWatch>,
    /// Created here, or Platform proved within its TTL that the seed owns no
    /// identity (the bring-up's markers).
    pub(super) absence_on_file: bool,
    /// SPV is caught up: Core and masternode sync are done.
    pub(super) caught_up: bool,
}

/// The banner state (D2–D7 of the BL-153 design).
pub(super) fn derive_status(i: &StatusInputs) -> DashPayStatus {
    let Some(main) = i
        .main
        .as_ref()
        .map(|m| m.identity.as_str())
        .or_else(|| on_file(i))
    else {
        if i.read_only {
            return DashPayStatus::NoIdentity {
                reason: Some(NoIdentityReason::WatchOnly),
            };
        }
        let registering_one =
            |r: &&RegistrationRow| creates_identity(r) && in_progress(r).is_some();
        if let Some(row) = newest(i.registrations.iter().filter(registering_one)) {
            return registering(row);
        }
        // An empty snapshot proves nothing: the identity may be on file.
        if i.live && (i.startup == StartupStatus::NoIdentity || i.absence_on_file) {
            return DashPayStatus::NoIdentity {
                reason: (!i.caught_up).then_some(NoIdentityReason::WaitingForSync),
            };
        }
        return DashPayStatus::StartupIncomplete { startup: i.startup };
    };
    // The flow that creates `main`, before its name step ended (D5).
    let creating_main = i.registrations.iter().filter(|r| {
        r.identity.as_deref() == Some(main)
            && creates_identity(r)
            && in_progress(r).is_some_and(before_name)
    });
    if let Some(row) = newest(creating_main) {
        return registering(row);
    }
    let mut contests = (i.main.as_ref())
        .map(|m| open_contests(i, m))
        .unwrap_or_default()
        .into_iter();
    if let Some(OpenContest { label, ends_at }) = contests.next() {
        return DashPayStatus::ContestPending {
            identity: main.to_owned(),
            label,
            ends_at,
            vote_poll_ms: None,
            others: contests.collect(),
        };
    }
    DashPayStatus::Ready {
        main: main.to_owned(),
    }
}

/// A flow that creates its identity and has not ended without a name: not
/// one adding a name to an identity that existed before it (D15).
fn creates_identity(r: &RegistrationRow) -> bool {
    r.name_error.is_none()
        && !matches!(
            Funding::decode(&r.funding),
            Decoded::Known(Funding::ExistingIdentity)
        )
}

/// While the list is a snapshot with no identity (D4): the identity the
/// bring-up named, else the newest finished flow's.
fn on_file(i: &StatusInputs) -> Option<&str> {
    if i.live {
        return None;
    }
    let done = |r: &&RegistrationRow| {
        r.identity.is_some()
            && failure_of(r).is_none()
            && Phase::parse(&r.phase) == Some(Phase::Done)
    };
    (i.startup_identity.as_deref()).or_else(|| {
        newest(i.registrations.iter().filter(done))?
            .identity
            .as_deref()
    })
}

/// A phase before the name step's end.
fn before_name(p: Phase) -> bool {
    matches!(
        p,
        Phase::Draft
            | Phase::KeysPrepared
            | Phase::FundingSent
            | Phase::ProofWaiting
            | Phase::IdentityRegistered
            | Phase::NameRequested
    )
}

/// The main identity's open contests for names it does not show yet, on a
/// live read (D6): the newest `Contested` registration's, then the watched
/// ones by their end. An end is `None` while the watch has not read it.
/// Other names the identity owns do not hide them.
fn open_contests(i: &StatusInputs, m: &MainIdentity) -> Vec<OpenContest> {
    if !i.live {
        return Vec::new();
    }
    let shown = |label: &str| m.names.iter().any(|n| same_name(n, label));
    let open = |w: &&ContestWatch| {
        w.identity == m.identity
            && !matches!(Seen::parse(w.last_state.as_deref()), Seen::Won { .. })
            && !shown(&w.label)
    };
    // A `Contested` flow whose contest the watch ended stays `Contested`
    // while its profile step is parked: only a contest still open counts.
    let mut registered: Vec<_> = (i.registrations.iter())
        .filter(|r| {
            r.identity.as_deref() == Some(m.identity.as_str())
                && in_progress(r) == Some(Phase::Contested)
                && m.open_contests.iter().any(|c| same_name(c, &r.label))
                && !shown(&r.label)
        })
        .collect();
    registered.sort_by_key(|r| Reverse(r.id));
    let mut watched: Vec<_> = i.contests.iter().filter(open).collect();
    watched.sort_by_key(|w| (w.ends_at == 0, w.ends_at, w.label.as_str()));

    let mut rows = registered.iter().map(|r| &r.label);
    let newest = rows.next();
    let labels = (newest.into_iter())
        .chain(watched.iter().map(|w| &w.label))
        .chain(rows);
    let mut contests: Vec<OpenContest> = Vec::new();
    for label in labels {
        if contests.iter().any(|c| same_name(&c.label, label)) {
            continue;
        }
        let ends_at = watch_of(&i.contests, &m.identity, label)
            .filter(open)
            .map(|w| w.ends_at)
            .filter(|&end| end > 0);
        contests.push(OpenContest {
            label: label.clone(),
            ends_at,
        });
    }
    contests
}

/// The row's phase while its flow is in progress: short of `Done`, and not
/// failed, or failed retryably (D5). A row this build cannot read is a
/// failure that cannot be retried.
fn in_progress(row: &RegistrationRow) -> Option<Phase> {
    if failure_of(row).is_some_and(|(_, retryable)| !retryable) {
        return None;
    }
    Phase::parse(&row.phase).filter(|&p| p != Phase::Done)
}

fn newest<'a>(rows: impl Iterator<Item = &'a RegistrationRow>) -> Option<&'a RegistrationRow> {
    rows.max_by_key(|r| r.id)
}

fn registering(row: &RegistrationRow) -> DashPayStatus {
    DashPayStatus::Registering {
        draft: row.id.to_string(),
    }
}

impl NetworkSession {
    /// `DashPay::status`: the inputs of [`derive_status`], from memory and
    /// app.sqlite. A read that fails fails the call.
    pub(crate) fn dashpay_status_of(&self, id: WalletId) -> Result<DashPayStatus, EngineError> {
        // Admitted like the reads below, so no timer is scheduled after the
        // session's close cancelled them (D23).
        let _op = self.try_enter()?;
        let startup = self.dashpay_startup(&id)?;
        let mut read = self.identity_read(id)?;
        let main = read
            .summaries
            .into_iter()
            .find(|s| s.is_main)
            .map(|s| MainIdentity {
                open_contests: read.open_contests.remove(&s.identity).unwrap_or_default(),
                identity: s.identity,
                names: s.names,
            });
        let db = self.live()?.appdb;
        let wallet = id.to_string();
        let (created_here, proven_until) = if main.is_none() && read.live {
            read_bring_up_markers(&db, id)?
        } else {
            (false, None)
        };
        let bring_up_said_none = startup.startup == StartupStatus::NoIdentity;
        let mut status = derive_status(&StatusInputs {
            read_only: startup.read_only,
            startup: startup.startup,
            startup_identity: startup.identity,
            main,
            live: read.live,
            registrations: db.registration_rows(&wallet)?,
            contests: db.wallet_contest_watches(&wallet)?,
            absence_on_file: created_here || proven_until.is_some(),
            caught_up: self.hub.tracker().caught_up(),
        });
        if let DashPayStatus::ContestPending { vote_poll_ms, .. } = &mut status {
            *vote_poll_ms = self
                .manager()
                .ok()
                .map(|m| {
                    let v =
                        super::protocol::platform_version(m.sdk_arc().protocol_version_number());
                    v.map(|pv| super::names::vote_poll_ms(self.network(), pv))
                })
                .and_then(Result::ok);
        }
        // Only an answer the proof alone gives turns at its expiry (D23).
        let relies_on_proof = !created_here
            && !bring_up_said_none
            && matches!(
                status,
                DashPayStatus::NoIdentity {
                    reason: None | Some(NoIdentityReason::WaitingForSync)
                }
            );
        if let Some(until) = proven_until.filter(|_| relies_on_proof) {
            self.platform
                .absence_expiries
                .schedule(&self.rt, &self.hub, id, until);
        }
        Ok(status)
    }
}

/// The timers that signal `Platform{Startup}` when a proof of no identity a
/// status relied on expires (D21): the status turns `StartupIncomplete`
/// then, and no other signal says so. One per wallet, for its newest proof
/// (D23); removing the wallet or closing the session aborts it, and it
/// holds the session's hub weakly.
#[derive(Default)]
pub(crate) struct AbsenceExpiries(Arc<Mutex<HashMap<WalletId, (u64, AbortHandle)>>>);

impl AbsenceExpiries {
    fn schedule(&self, rt: &Handle, hub: &Arc<SessionHub>, id: WalletId, until: u64) {
        let mut timers = guard(&self.0);
        if timers.get(&id).is_some_and(|(at, _)| *at == until) {
            return;
        }
        let (hub, own) = (Arc::downgrade(hub), Arc::downgrade(&self.0));
        let wait = Duration::from_secs(until.saturating_sub(unix_now()));
        // Spawned under the lock: the task's own removal waits for its entry.
        let task = rt.spawn(async move {
            tokio::time::sleep(wait).await;
            if let Some(own) = own.upgrade() {
                let mut timers = guard(&own);
                if timers.get(&id).is_some_and(|(at, _)| *at == until) {
                    timers.remove(&id);
                }
            }
            if let Some(hub) = hub.upgrade() {
                hub.pump.mark_platform(id, [PlatformChange::Startup]);
            }
        });
        if let Some((_, older)) = timers.insert(id, (until, task.abort_handle())) {
            older.abort();
        }
    }

    /// The wallet left the session.
    pub(crate) fn forget(&self, id: &WalletId) {
        if let Some((_, task)) = guard(&self.0).remove(id) {
            task.abort();
        }
    }

    /// The session closes.
    pub(crate) fn abort_all(&self) {
        for (_, (_, task)) in guard(&self.0).drain() {
            task.abort();
        }
    }

    /// Tests: the proof each wallet's timer waits for.
    #[cfg(test)]
    pub(crate) fn pending(&self) -> HashMap<WalletId, u64> {
        guard(&self.0)
            .iter()
            .map(|(id, (at, _))| (*id, *at))
            .collect()
    }
}
