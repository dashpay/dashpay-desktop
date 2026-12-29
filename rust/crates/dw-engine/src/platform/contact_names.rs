//! Contact usernames for the contacts read model (DP2-01). platform-wallet
//! keeps contacts' profiles but not their DPNS names, so the session keeps
//! them: a read that shows a contact whose names are not known (or are stale)
//! queues a background fetch, and the fetch signals `Platform{Contacts}` for
//! the identities that asked once the names land or change. Reads never wait.
//! The last names fetched are kept in app.sqlite too (`KEPT_PREFIX`, in the
//! wallet's local scope: this installation's cache, not in a `.dwbackup`), so
//! a cold start shows them until the first fetch answers. Every name as it
//! lands or is read back is reported to provenance
//! (`Provenance::show_labels`), whose re-fetch verifies the names shown.
//! An exact lookup that finds a name with someone else takes it from the
//! contact at once (`NetworkSession::name_belongs_to`).
//!
//! An identity may own several names. The one a contact shows is [`pick`]ed
//! from them: the name the wallet added the contact by (the search hit or
//! link a request went out under, kept in app.sqlite as the wallet's
//! `CHOSEN_PREFIX` setting so it survives a restart, a re-sync and a
//! `.dwbackup`), unless the identity also owns a contested name, which then
//! wins; a contact added any other way shows the first by normalized label,
//! as before. A chosen name shows only once a fetch found the identity
//! owning it.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dash_sdk::platform::dpns_usernames::{convert_to_homograph_safe_chars, is_contested_username};
use dpp::document::DocumentV0Getters;
use dpp::platform_value::Value;
use dpp::platform_value::string_encoding::Encoding;
use dpp::prelude::Identifier;
use dw_appdb::AppDb;

use super::errors::PlatformError;
use super::runtime::guard;
use crate::{NetworkSession, PlatformChange, WalletId};

/// The wallet-scoped setting that holds the name a contact was added by:
/// the key is this and the contact's Base58 id, the value the name.
pub(super) const CHOSEN_PREFIX: &str = "dp_contact_name/";

/// The setting in the wallet's local scope that keeps the names last fetched
/// for a contact: the key is this and the contact's Base58 id, the value the
/// names by line.
pub(super) const KEPT_PREFIX: &str = "dp_contact_names/";

/// How long a fetched name is shown before it is asked for again.
const FRESH: Duration = Duration::from_secs(3600);
/// How long after a failed fetch the next read retries.
const RETRY: Duration = Duration::from_secs(60);
/// The names of one identity a fetch reads (DPNS `records.identity`).
const NAMES_PER_IDENTITY: u32 = 10;
/// How long one fetch may take before it counts as failed.
const FETCH_TIMEOUT: Duration = Duration::from_secs(30);

pub(super) type BoxedFuture<'a, T> = std::pin::Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Where usernames come from: the SDK, or a test's script.
pub(super) trait NameSource: Send + Sync {
    /// The usernames `identity` holds, in any order; empty if none.
    fn usernames(
        &self,
        identity: Identifier,
    ) -> BoxedFuture<'_, Result<Vec<String>, PlatformError>>;
    /// `label` as Platform spells it if `identity` holds it, else `None`: a
    /// chosen name the first page of [`Self::usernames`] left out.
    fn holds(
        &self,
        identity: Identifier,
        label: String,
    ) -> BoxedFuture<'_, Result<Option<String>, PlatformError>>;
}

/// DPNS through the SDK: of the first `NAMES_PER_IDENTITY` domains Platform
/// returns for the identity, those whose `records.identity` and owner are
/// the identity (Platform has no main name; the contact's own pick is local
/// to their wallet).
struct SdkNames(Arc<dash_sdk::Sdk>);

impl NameSource for SdkNames {
    fn usernames(
        &self,
        identity: Identifier,
    ) -> BoxedFuture<'_, Result<Vec<String>, PlatformError>> {
        Box::pin(async move {
            let names = (self.0)
                .get_dpns_usernames_by_identity(identity, Some(NAMES_PER_IDENTITY))
                .await?;
            Ok(names
                .into_iter()
                .filter(|n| n.owner_id == identity && n.records_identity_id == Some(identity))
                .map(|n| n.label)
                .collect())
        })
    }

    fn holds(
        &self,
        identity: Identifier,
        label: String,
    ) -> BoxedFuture<'_, Result<Option<String>, PlatformError>> {
        Box::pin(async move {
            let Some(doc) = (self.0)
                .get_dpns_domain_document_by_name(&format!("{label}.dash"))
                .await?
            else {
                return Ok(None);
            };
            let properties = doc.properties();
            let records = match properties.get("records") {
                Some(Value::Map(records)) => (records.iter())
                    .find(|(k, _)| k.as_text() == Some("identity"))
                    .and_then(|(_, v)| v.to_identifier().ok()),
                _ => None,
            };
            let spelled = properties
                .get("label")
                .and_then(|v| v.as_text())
                .map(str::to_owned);
            Ok(spelled.filter(|_| doc.owner_id() == identity && records == Some(identity)))
        })
    }
}

/// `names` first by normalized label (then spelling), one per normalized
/// label.
fn ordered(mut names: Vec<String>) -> Vec<String> {
    names.sort_by_cached_key(|n| (convert_to_homograph_safe_chars(n), n.clone()));
    names.dedup_by_key(|n| convert_to_homograph_safe_chars(n));
    names
}

/// The name a contact shows of `labels`, the names its identity holds first
/// by normalized label. With `chosen` (the name the wallet added it by)
/// among them: a contested name of the identity, the chosen one first, else
/// the chosen one as Platform spells it. Otherwise the first, as a contact
/// added any other way shows.
pub(super) fn pick<'a>(labels: &'a [String], chosen: Option<&str>) -> Option<&'a str> {
    let first = labels.first()?;
    let Some(named) = chosen.and_then(|c| {
        let c = convert_to_homograph_safe_chars(c);
        (labels.iter()).find(|l| convert_to_homograph_safe_chars(l) == c)
    }) else {
        return Some(first);
    };
    if is_contested_username(named) {
        return Some(named);
    }
    Some(
        labels
            .iter()
            .find(|l| is_contested_username(l))
            .unwrap_or(named),
    )
}

#[derive(Debug, Default)]
struct NameState {
    /// The identity's names, first by normalized label.
    labels: Vec<String>,
    /// When the last fetch answered, and whether it failed.
    checked: Option<(Instant, bool)>,
    in_flight: bool,
    /// The fetch in flight has read the chosen names.
    read_chosen: bool,
    /// A name was chosen after that read: the fetch lands due again.
    recheck: bool,
    /// A name moved to another identity while the fetch was in flight: what
    /// it read may be from before, so it lands nothing.
    outdated: bool,
    /// A name was taken from the contact since a fetch answered: names kept
    /// from before may hold it, so none are read back.
    lost: bool,
    /// The identities whose reads showed this contact since the fetch was
    /// queued: each gets a `Contacts` signal when it lands.
    waiters: BTreeSet<(WalletId, String)>,
}

impl NameState {
    fn due(&self, now: Instant) -> bool {
        !self.in_flight
            && self.checked.is_none_or(|(at, failed)| {
                now.duration_since(at) >= if failed { RETRY } else { FRESH }
            })
    }
}

/// A wallet's chosen names (`CHOSEN_PREFIX`), by contact.
#[derive(Debug, Default)]
struct Chosen {
    names: HashMap<Identifier, String>,
    loaded: bool,
    /// The load running now, by its epoch; a load of an earlier entry (a
    /// wallet forgotten meanwhile) lands nothing.
    loading: Option<u64>,
    /// The identities whose reads came before the load: each gets a
    /// `Contacts` signal when it lands.
    waiters: BTreeSet<String>,
    /// The names app.sqlite keeps for the wallet's contacts.
    kept: HashMap<Identifier, Vec<String>>,
}

/// The session's contact usernames. Clones share them.
#[derive(Default, Clone)]
pub(crate) struct ContactNames {
    states: Arc<Mutex<HashMap<Identifier, NameState>>>,
    chosen: Arc<Mutex<HashMap<WalletId, Chosen>>>,
    loads: Arc<std::sync::atomic::AtomicU64>,
    /// Held while kept names are written, from reading what to write: a name
    /// taken from a contact is not written back after it was removed.
    writes: Arc<tokio::sync::Mutex<()>>,
    /// Tests: replaces the SDK.
    #[cfg(test)]
    pub(super) source: Arc<Mutex<Option<Arc<dyn NameSource>>>>,
}

impl ContactNames {
    /// The first name fetched for `identity`, as a contact added without a
    /// chosen name shows.
    #[cfg(test)]
    pub(super) fn label(&self, identity: &Identifier) -> Option<String> {
        guard(&self.states).get(identity)?.labels.first().cloned()
    }

    /// Every name fetched for `identity`, first by normalized label.
    pub(super) fn labels(&self, identity: &Identifier) -> Vec<String> {
        (guard(&self.states).get(identity)).map_or_else(Vec::new, |s| s.labels.clone())
    }

    /// The name `contact` shows to wallet `wallet` ([`pick`]).
    pub(crate) fn shown(&self, wallet: &WalletId, contact: &Identifier) -> Option<String> {
        let chosen = guard(&self.chosen);
        let chosen = chosen.get(wallet).and_then(|c| c.names.get(contact));
        let states = guard(&self.states);
        pick(&states.get(contact)?.labels, chosen.map(String::as_str)).map(str::to_owned)
    }

    /// Records in memory that wallet `wallet` added `contact` by `name`; the
    /// name chosen before, for [`Self::unchoose`].
    pub(super) fn choose(
        &self,
        wallet: WalletId,
        contact: Identifier,
        name: String,
    ) -> Option<String> {
        let before =
            (guard(&self.chosen).entry(wallet).or_default().names).insert(contact, name.clone());
        self.refetch_unless_held(contact, &name);
        before
    }

    /// The names any wallet chose for `contact`.
    fn chosen_for(&self, contact: &Identifier) -> Vec<String> {
        (guard(&self.chosen).values())
            .filter_map(|c| c.names.get(contact).cloned())
            .collect()
    }

    /// [`Self::chosen_for`], read by `contact`'s fetch in flight.
    fn chosen_for_fetch(&self, contact: &Identifier) -> Vec<String> {
        if let Some(state) = guard(&self.states).get_mut(contact) {
            state.read_chosen = true;
        }
        self.chosen_for(contact)
    }

    /// Asks again after `RETRY` for a fetch that landed its names but could
    /// not look up a chosen one.
    fn retry_soon(&self, contact: &Identifier) {
        if let Some(state) = guard(&self.states).get_mut(contact)
            && !state.in_flight
            && let Some((at, _)) = state.checked
        {
            state.checked = Some((at, true));
        }
    }

    /// Makes `contact`'s names due again when its fetched names lack the
    /// chosen `name`: the next read asks Platform for that name itself. A
    /// fetch in flight may have missed it, so it lands due again.
    fn refetch_unless_held(&self, contact: Identifier, name: &str) {
        let name = convert_to_homograph_safe_chars(name);
        if let Some(state) = guard(&self.states).get_mut(&contact)
            && !(state.labels.iter()).any(|l| convert_to_homograph_safe_chars(l) == name)
        {
            if state.in_flight {
                state.recheck |= state.read_chosen;
            } else {
                state.checked = None;
            }
        }
    }

    /// Undoes [`Self::choose`]: `before` is what it returned.
    pub(super) fn unchoose(&self, wallet: WalletId, contact: Identifier, before: Option<String>) {
        let mut chosen = guard(&self.chosen);
        let names = &mut chosen.entry(wallet).or_default().names;
        match before {
            Some(name) => names.insert(contact, name),
            None => names.remove(&contact),
        };
    }

    /// The epoch of a load of wallet `wallet`'s chosen names to start now,
    /// if one is due; records `waiter` while one runs.
    fn claim_chosen(&self, wallet: WalletId, waiter: &str) -> Option<u64> {
        let mut chosen = guard(&self.chosen);
        let c = chosen.entry(wallet).or_default();
        if c.loaded {
            return None;
        }
        c.waiters.insert(waiter.to_owned());
        if c.loading.is_some() {
            return None;
        }
        let epoch = (self.loads).fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        c.loading = Some(epoch);
        Some(epoch)
    }

    /// Lands load `epoch` of wallet `wallet`'s chosen names (`None`: it
    /// failed and the next read retries); the identities to signal. A name
    /// chosen meanwhile stays.
    fn land_chosen(
        &self,
        wallet: WalletId,
        epoch: u64,
        rows: Option<Vec<(Identifier, String)>>,
    ) -> BTreeSet<String> {
        let mut chosen = guard(&self.chosen);
        let Some(c) = (chosen.get_mut(&wallet)).filter(|c| c.loading == Some(epoch)) else {
            return BTreeSet::new();
        };
        c.loading = None;
        let Some(rows) = rows else {
            return BTreeSet::new();
        };
        c.loaded = true;
        let mut landed = Vec::new();
        for (contact, name) in rows {
            landed.push((contact, c.names.entry(contact).or_insert(name).clone()));
        }
        let waiters = std::mem::take(&mut c.waiters);
        drop(chosen);
        for (contact, name) in landed {
            self.refetch_unless_held(contact, &name);
        }
        waiters
    }

    /// Lands load `epoch`: the chosen names ([`Self::land_chosen`]), then the
    /// kept ones ([`Self::read_back`]). In that order: a fetch in flight that
    /// began without a chosen name is made again for it, which a kept name
    /// would hide.
    fn land_load(
        &self,
        wallet: WalletId,
        epoch: u64,
        rows: Option<Vec<(Identifier, String)>>,
        kept: Vec<(Identifier, Vec<String>)>,
        publish: Publish<'_>,
    ) -> BTreeSet<String> {
        let waiters = self.land_chosen(wallet, epoch, rows);
        if !waiters.is_empty() {
            self.read_back(wallet, kept, publish);
        }
        waiters
    }

    /// Reads back the names app.sqlite kept for wallet `wallet`. A contact
    /// whose names a fetch has answered keeps those; the next fetch is due
    /// as if nothing were known.
    fn read_back(
        &self,
        wallet: WalletId,
        kept: Vec<(Identifier, Vec<String>)>,
        publish: Publish<'_>,
    ) {
        {
            let mut chosen = guard(&self.chosen);
            let Some(c) = chosen.get_mut(&wallet) else {
                return;
            };
            for (id, labels) in &kept {
                c.kept.entry(*id).or_insert_with(|| labels.clone());
            }
        }
        let mut states = guard(&self.states);
        for (id, labels) in kept {
            let state = states.entry(id).or_default();
            let answered = state.checked.is_some_and(|(_, failed)| !failed);
            if !answered && !state.lost && state.labels.is_empty() {
                state.labels = labels;
                publish(id, &state.labels);
            }
        }
    }

    /// Whether anyone but `owner` shows by `label` (normalized).
    fn held_by_another(&self, label: &str, owner: Option<Identifier>) -> bool {
        (guard(&self.states).iter()).any(|(id, s)| Some(*id) != owner && holds(&s.labels, label))
    }

    /// Takes `label` (normalized) from everyone but `owner`, whose name it is
    /// now (`None`: no one's); the contacts who lost it. Each one's names are
    /// due again.
    fn take_name(
        &self,
        label: &str,
        owner: Option<Identifier>,
        publish: Publish<'_>,
    ) -> Vec<Identifier> {
        let mut lost = Vec::new();
        for (id, state) in guard(&self.states).iter_mut() {
            if Some(*id) == owner || !holds(&state.labels, label) {
                continue;
            }
            (state.labels).retain(|l| convert_to_homograph_safe_chars(l) != label);
            state.outdated = state.in_flight;
            state.lost = true;
            state.checked = None;
            publish(*id, &state.labels);
            lost.push(*id);
        }
        for wallet in guard(&self.chosen).values_mut() {
            for id in &lost {
                if let Some(kept) = wallet.kept.get_mut(id) {
                    kept.retain(|l| convert_to_homograph_safe_chars(l) != label);
                }
            }
        }
        lost
    }

    /// The wallets whose reads wait for `contact`'s fetch.
    fn readers(&self, contact: &Identifier) -> BTreeSet<WalletId> {
        (guard(&self.states).get(contact))
            .map(|s| s.waiters.iter().map(|(wallet, _)| *wallet).collect())
            .unwrap_or_default()
    }

    /// Those of `wallets` that keep other names for `contact` than the ones
    /// shown now, each to be written: they count as kept from here on.
    fn to_keep(
        &self,
        wallets: BTreeSet<WalletId>,
        contact: &Identifier,
    ) -> Vec<(WalletId, Vec<String>)> {
        let labels = self.labels(contact);
        let mut chosen = guard(&self.chosen);
        (wallets.into_iter())
            .filter(|wallet| {
                chosen.get_mut(wallet).is_some_and(|c| {
                    let before = c.kept.insert(*contact, labels.clone());
                    before.as_ref() != Some(&labels)
                })
            })
            .map(|wallet| (wallet, labels.clone()))
            .collect()
    }

    /// Marks the due ones of `ids` in flight and records `waiter` on each
    /// one still to land; the ones to fetch now.
    fn claim(
        &self,
        ids: impl IntoIterator<Item = Identifier>,
        waiter: (WalletId, String),
    ) -> Vec<Identifier> {
        let now = Instant::now();
        let mut states = guard(&self.states);
        let mut claimed = Vec::new();
        for id in ids {
            let state = states.entry(id).or_default();
            if state.due(now) {
                state.in_flight = true;
                claimed.push(id);
            }
            if state.in_flight {
                state.waiters.insert(waiter.clone());
            }
        }
        claimed
    }

    /// Tests: whether a fetch for `identity` is still owed.
    #[cfg(test)]
    pub(super) fn in_flight(&self, identity: &Identifier) -> bool {
        guard(&self.states)
            .get(identity)
            .is_some_and(|s| s.in_flight)
    }

    /// Tests: whether `identity`'s last fetch counts as failed.
    #[cfg(test)]
    pub(super) fn failed(&self, identity: &Identifier) -> bool {
        guard(&self.states)
            .get(identity)
            .is_some_and(|s| s.checked.is_some_and(|(_, failed)| failed))
    }

    /// Tests: makes `identity`'s name due again.
    #[cfg(test)]
    pub(super) fn expire(&self, identity: &Identifier) {
        if let Some(state) = guard(&self.states).get_mut(identity) {
            state.checked = None;
        }
    }

    /// Tests: lands `name` for `identity` without a fetch.
    #[cfg(test)]
    pub(super) fn show(&self, identity: Identifier, name: &str) {
        let mut states = guard(&self.states);
        let state = states.entry(identity).or_default();
        state.labels = vec![name.to_owned()];
        state.checked = Some((Instant::now(), false));
    }

    /// Shows no name for `identity`, as a fetch that found none does.
    #[cfg(test)]
    pub(super) fn hide(&self, identity: Identifier) {
        guard(&self.states).entry(identity).or_default().labels = Vec::new();
    }

    /// Drops the waiters and chosen names of a wallet the session forgets.
    pub(super) fn forget(&self, wallet: &WalletId) {
        for state in guard(&self.states).values_mut() {
            state.waiters.retain(|(w, _)| w != wallet);
        }
        guard(&self.chosen).remove(wallet);
    }

    /// Stores a fetch's answer; the identities to signal (none when nothing
    /// shown changed). Changed names are published while the names are
    /// locked, so publications follow the landings and the last one is the
    /// names shown (Sol r3 R3-01). A failure keeps the names and publishes
    /// nothing.
    fn land(
        &self,
        id: Identifier,
        answer: Result<Vec<String>, PlatformError>,
        publish: Publish<'_>,
    ) -> BTreeSet<(WalletId, String)> {
        let mut states = guard(&self.states);
        let state = states.entry(id).or_default();
        state.in_flight = false;
        state.read_chosen = false;
        let recheck = std::mem::take(&mut state.recheck);
        let waiters = std::mem::take(&mut state.waiters);
        if std::mem::take(&mut state.outdated) {
            state.checked = None;
            return waiters;
        }
        match answer.map(ordered) {
            Ok(labels) => {
                state.checked = (!recheck).then(|| (Instant::now(), false));
                state.lost = false;
                if state.labels != labels {
                    state.labels = labels;
                    publish(id, &state.labels);
                    return waiters;
                }
                if recheck {
                    return waiters;
                }
            }
            Err(e) => {
                tracing::debug!(error = %e, "could not fetch a contact's username");
                state.checked = Some((Instant::now(), true));
            }
        }
        BTreeSet::new()
    }

    /// Lands a fetch that never answered: the name stays, nothing to
    /// publish.
    fn fail(&self, id: Identifier) {
        self.land(id, Err(PlatformError::Unavailable), &|_, _| {});
    }
}

/// Whether `labels` holds `label` (normalized).
fn holds(labels: &[String], label: &str) -> bool {
    (labels.iter()).any(|l| convert_to_homograph_safe_chars(l) == label)
}

/// Where a landing publishes changed names: `Provenance::show_labels`.
type Publish<'a> = &'a dyn Fn(Identifier, &[String]);

/// The names a fetch task still owes an answer. Whatever it has not landed
/// when it ends (session close, a panic, the runtime shutting down) lands
/// as failed, so no name stays in flight.
struct Owed {
    names: ContactNames,
    ids: VecDeque<Identifier>,
}

impl Drop for Owed {
    fn drop(&mut self) {
        for id in self.ids.drain(..) {
            self.names.fail(id);
        }
    }
}

impl NetworkSession {
    fn name_source(&self) -> Option<Arc<dyn NameSource>> {
        #[cfg(test)]
        if let Some(source) = guard(&self.platform.contacts.names.source).clone() {
            return Some(source);
        }
        let manager = self.manager().ok()?;
        Some(Arc::new(SdkNames(manager.sdk_arc())))
    }

    /// Queues a background fetch of the due names among `ids`, shown to
    /// `identity` of wallet `id`, and a load of the wallet's chosen names
    /// once. Session close cancels them (`ContactsRuntime::close`).
    pub(super) fn fetch_contact_names(
        &self,
        id: WalletId,
        identity: &str,
        ids: impl IntoIterator<Item = Identifier>,
    ) {
        if !self.platform.enabled {
            return;
        }
        self.load_chosen_names(id, identity);
        let names = self.platform.contacts.names.clone();
        let claimed = names.claim(ids, (id, identity.to_owned()));
        if claimed.is_empty() {
            return;
        }
        let (Some(source), Ok(live)) = (self.name_source(), self.live()) else {
            for contact in claimed {
                names.fail(contact);
            }
            return;
        };
        let (hub, provenance, db) = (Arc::clone(&self.hub), live.provenance, live.appdb);
        let mut owed = Owed {
            names,
            ids: claimed.into(),
        };
        (self.platform.contacts).spawn(&self.rt, async move {
            while let Some(&contact) = owed.ids.front() {
                let chosen = owed.names.chosen_for_fetch(&contact);
                let mut partial = false;
                let fetch = async {
                    let mut labels = source.usernames(contact).await?;
                    for name in chosen {
                        let safe = convert_to_homograph_safe_chars(&name);
                        if !(labels.iter()).any(|l| convert_to_homograph_safe_chars(l) == safe) {
                            match source.holds(contact, name).await {
                                Ok(Some(spelled)) => labels.push(spelled),
                                Ok(None) => {}
                                Err(_) => partial = true,
                            }
                        }
                    }
                    Ok(labels)
                };
                let answer = tokio::time::timeout(FETCH_TIMEOUT, fetch)
                    .await
                    .unwrap_or(Err(PlatformError::Timeout));
                owed.ids.pop_front();
                let publish = |c, labels: &[String]| provenance.show_labels(c, labels);
                let answered = answer.is_ok();
                let readers = owed.names.readers(&contact);
                for (wallet, identity) in owed.names.land(contact, answer, &publish) {
                    (hub.pump).mark_platform(wallet, [PlatformChange::Contacts { identity }]);
                }
                if partial {
                    owed.names.retry_soon(&contact);
                }
                if answered {
                    let _writes = owed.names.writes.lock().await;
                    keep(&db, &contact, owed.names.to_keep(readers, &contact)).await;
                }
            }
        });
    }

    /// An exact lookup just answered that `label` (normalized) is `owner`'s
    /// (`None`: no one's). A contact still shown by it loses
    /// it, in memory and in every wallet's kept names, and every
    /// wallet's identities get a `Contacts` signal. In the background, once no payment to a
    /// contact is in the money gate: a name that changes there refuses the
    /// payment (H-09), and this one says nothing of where the money goes.
    pub(crate) fn name_belongs_to(&self, label: &str, owner: Option<Identifier>) {
        let names = self.platform.contacts.names.clone();
        if !names.held_by_another(label, owner) {
            return;
        }
        let Ok(live) = self.live() else { return };
        let readers: Vec<_> = (self.wallet_infos().unwrap_or_default().into_iter())
            .filter_map(|w| Some((w.wallet_id, self.identity_summaries(w.wallet_id).ok()?)))
            .collect();
        let (db, hub, provenance) = (live.appdb, Arc::clone(&self.hub), live.provenance);
        let between = self.platform.money_gate.between_payees();
        let label = label.to_owned();
        (self.platform.contacts).spawn(&self.rt, async move {
            let lost = {
                let _between = between.await;
                let publish = |c, labels: &[String]| provenance.show_labels(c, labels);
                names.take_name(&label, owner, &publish)
            };
            if lost.is_empty() {
                return;
            }
            for (wallet, identities) in readers {
                let changes = (identities.into_iter()).map(|s| PlatformChange::Contacts {
                    identity: s.identity,
                });
                (hub.pump).mark_platform(wallet, changes);
            }
            let _writes = names.writes.lock().await;
            for contact in &lost {
                unkeep(&db, contact, &label).await;
            }
        });
    }

    /// Loads wallet `id`'s chosen names from app.sqlite in the background,
    /// once; `identity` gets a `Contacts` signal when they land.
    fn load_chosen_names(&self, id: WalletId, identity: &str) {
        let names = self.platform.contacts.names.clone();
        let Some(epoch) = names.claim_chosen(id, identity) else {
            return;
        };
        let Ok(live) = self.live() else {
            names.land_chosen(id, epoch, None);
            return;
        };
        let (db, hub, provenance) = (live.appdb, Arc::clone(&self.hub), live.provenance);
        (self.platform.contacts).spawn(&self.rt, async move {
            let scope = id.to_string();
            let read = crate::coins::appdb_job(db, move |db| {
                let kept = db.settings_with_prefix(&dw_appdb::local_scope(&scope), KEPT_PREFIX);
                Ok((db.settings_with_prefix(&scope, CHOSEN_PREFIX)?, kept))
            })
            .await;
            let (read, kept) = match read {
                Ok((chosen, kept)) => (Ok(chosen), kept.map_err(crate::EngineError::from)),
                Err(e) => (Err(e), Ok(Vec::new())),
            };
            let rows = read
                .inspect_err(|e| tracing::warn!(wallet_id = %id, error = %e, "chosen contact names not loaded"))
                .ok()
                .map(|rows| {
                    (rows.into_iter())
                        .filter_map(|(key, name)| {
                            let contact = key.strip_prefix(CHOSEN_PREFIX)?;
                            Some((Identifier::from_string(contact, Encoding::Base58).ok()?, name))
                        })
                        .collect()
                });
            let kept = kept.unwrap_or_else(|e| {
                tracing::warn!(wallet_id = %id, error = %e, "kept contact names not loaded");
                Vec::new()
            });
            let publish = |c, labels: &[String]| provenance.show_labels(c, labels);
            let waiters = names.land_load(id, epoch, rows, kept_names(kept), &publish);
            if !waiters.is_empty() {
                let changes = waiters.into_iter().map(|identity| PlatformChange::Contacts { identity });
                (hub.pump).mark_platform(id, changes);
            }
        });
    }

    /// Records durably that wallet `id` added `contact` by `name`.
    pub(super) async fn record_chosen_name(
        &self,
        id: WalletId,
        contact: Identifier,
        name: String,
    ) -> Result<(), crate::EngineError> {
        let (scope, key) = (id.to_string(), chosen_key(&contact));
        self.appdb_op(move |db| db.set_setting_durable(&scope, &key, Some(&name)))
            .await
    }
}

/// The contacts and names of `KEPT_PREFIX` rows.
fn kept_names(rows: Vec<(String, String)>) -> Vec<(Identifier, Vec<String>)> {
    (rows.into_iter())
        .filter_map(|(key, value)| {
            let contact = key.strip_prefix(KEPT_PREFIX)?;
            let labels = (value.lines().map(str::to_owned))
                .filter(|l| super::users::dpns_may_hold(l))
                .collect();
            Some((
                Identifier::from_string(contact, Encoding::Base58).ok()?,
                ordered(labels),
            ))
        })
        .collect()
}

/// Writes `contact`'s names for each wallet that keeps them. A failed write
/// costs the next cold start only the wait for a fetch.
async fn keep(db: &Arc<AppDb>, contact: &Identifier, wallets: Vec<(WalletId, Vec<String>)>) {
    let key = kept_key(contact);
    for (wallet, labels) in wallets {
        let (scope, key) = (dw_appdb::local_scope(&wallet.to_string()), key.clone());
        let write = crate::coins::appdb_job(Arc::clone(db), move |db| {
            let names = (!labels.is_empty()).then(|| labels.join("\n"));
            db.set_setting(&scope, &key, names.as_deref())
        });
        if let Err(e) = write.await {
            tracing::warn!(wallet_id = %wallet, error = %e, "contact names not kept");
        }
    }
}

/// Drops `label` (normalized) from `contact`'s names in every wallet that
/// keeps them, open or not.
async fn unkeep(db: &Arc<AppDb>, contact: &Identifier, label: &str) {
    let (key, label) = (kept_key(contact), label.to_owned());
    let write = crate::coins::appdb_job(Arc::clone(db), move |db| {
        for (wallet, k, names) in db.local_settings_with_prefix(&key)? {
            if k != key {
                continue;
            }
            let left: Vec<&str> = (names.lines())
                .filter(|l| convert_to_homograph_safe_chars(l) != label)
                .collect();
            let left = (!left.is_empty()).then(|| left.join("\n"));
            db.set_setting(&dw_appdb::local_scope(&wallet), &key, left.as_deref())?;
        }
        Ok(())
    });
    if let Err(e) = write.await {
        tracing::warn!(error = %e, "a contact's lost name is still kept");
    }
}

/// The `KEPT_PREFIX` key of `contact`.
fn kept_key(contact: &Identifier) -> String {
    format!("{KEPT_PREFIX}{}", contact.to_string(Encoding::Base58))
}

/// The `CHOSEN_PREFIX` key of `contact`.
fn chosen_key(contact: &Identifier) -> String {
    format!("{CHOSEN_PREFIX}{}", contact.to_string(Encoding::Base58))
}

#[cfg(test)]
mod tests {
    use super::super::provenance::Provenance;
    use super::*;

    const W: WalletId = WalletId([0xAA; 32]);

    fn id(n: u8) -> Identifier {
        Identifier::from([n; 32])
    }

    fn waiter(owner: &str) -> (WalletId, String) {
        (W, owner.to_owned())
    }

    /// One fetch at a time per name, every reader meanwhile waits for it, and
    /// only a change signals; a failure signals no one and is not retried at
    /// once.
    #[test]
    fn a_name_is_fetched_once_and_signals_only_a_change() {
        let names = ContactNames::default();
        assert_eq!(names.claim([id(2), id(3)], waiter("a")), [id(2), id(3)]);
        assert!(names.claim([id(2)], waiter("b")).is_empty());
        assert_eq!(
            names.land(id(2), Ok(vec!["bob".into()]), &|_, _| {}),
            BTreeSet::from([waiter("a"), waiter("b")])
        );
        assert_eq!(names.label(&id(2)).as_deref(), Some("bob"));
        assert!(names.claim([id(2)], waiter("a")).is_empty());

        assert!(
            names
                .land(id(3), Err(PlatformError::Unavailable), &|_, _| {})
                .is_empty()
        );
        assert_eq!(names.label(&id(3)), None);
        assert!(names.claim([id(3)], waiter("a")).is_empty());

        // Stale again, the same answer: nothing shown changes.
        guard(&names.states).get_mut(&id(2)).unwrap().checked = None;
        assert_eq!(names.claim([id(2)], waiter("a")), [id(2)]);
        assert!(
            names
                .land(id(2), Ok(vec!["bob".into()]), &|_, _| {})
                .is_empty()
        );
        // A name that goes away is a change.
        guard(&names.states).get_mut(&id(2)).unwrap().checked = None;
        assert_eq!(names.claim([id(2)], waiter("a")), [id(2)]);
        assert_eq!(
            names.land(id(2), Ok(vec![]), &|_, _| {}),
            BTreeSet::from([waiter("a")])
        );
        assert_eq!(names.label(&id(2)), None);
    }

    /// The names read back show until a fetch answers, which stays due; an
    /// answer they come after wins, and a wallet that keeps the same names is
    /// not written again.
    #[test]
    fn kept_names_show_until_a_fetch_answers() {
        let names = ContactNames::default();
        let nothing = |_, _: &[String]| {};
        let published = Mutex::new(Vec::new());
        let publish = |c, labels: &[String]| guard(&published).push((c, labels.to_vec()));
        // A wallet nothing reads yet takes nothing.
        names.read_back(W, vec![(id(2), vec!["bob".into()])], &publish);
        assert_eq!(names.label(&id(2)), None);

        names.claim_chosen(W, "a").unwrap();
        names.claim([id(3)], waiter("a"));
        names.land(id(3), Ok(vec!["carol".into()]), &nothing);
        assert_eq!(
            names.to_keep(BTreeSet::from([W]), &id(3)),
            [(W, vec!["carol".to_owned()])]
        );
        let kept = kept_names(vec![
            (kept_key(2), "zed\namy\nnot a name".into()),
            (kept_key(3), "stale".into()),
            (format!("{KEPT_PREFIX}?"), "bob".into()),
        ]);
        names.read_back(W, kept, &publish);
        assert_eq!(names.labels(&id(2)), ["amy", "zed"]);
        assert_eq!(names.shown(&W, &id(2)).as_deref(), Some("amy"));
        assert_eq!(names.labels(&id(3)), ["carol"]);
        assert_eq!(
            *guard(&published),
            [(id(2), vec!["amy".to_owned(), "zed".to_owned()])]
        );

        // Still due; the same answer signals no one and writes nothing.
        assert_eq!(names.claim([id(2)], waiter("a")), [id(2)]);
        assert_eq!(names.readers(&id(2)), BTreeSet::from([W]));
        let same = Ok(vec!["zed".into(), "amy".into()]);
        assert!(names.land(id(2), same, &nothing).is_empty());
        assert!(names.to_keep(BTreeSet::from([W]), &id(2)).is_empty());
        // No names is an answer too, known or not what was kept.
        names.claim([id(4)], waiter("a"));
        names.land(id(4), Ok(vec![]), &nothing);
        assert_eq!(names.to_keep(BTreeSet::from([W]), &id(4)), [(W, vec![])]);
        assert!(names.to_keep(BTreeSet::from([W]), &id(4)).is_empty());
        // Names that are gone are written so.
        names.expire(&id(2));
        names.claim([id(2)], waiter("a"));
        names.land(id(2), Ok(vec![]), &nothing);
        assert_eq!(names.to_keep(BTreeSet::from([W]), &id(2)), [(W, vec![])]);
        // A forgotten wallet keeps none.
        names.forget(&W);
        assert!(names.to_keep(BTreeSet::from([W]), &id(3)).is_empty());
    }

    /// A fetch that began before the wallet's names were loaded is made again
    /// for the name the contact was added by, though that name was kept too.
    #[test]
    fn a_kept_name_does_not_hide_the_one_chosen() {
        let names = ContactNames::default();
        let nothing = |_, _: &[String]| {};
        let epoch = names.claim_chosen(W, "a").unwrap();
        names.claim([id(2)], waiter("a"));
        assert!(names.chosen_for_fetch(&id(2)).is_empty());
        let kept = vec![(id(2), vec!["amy".into(), "zed".into()])];
        let rows = Some(vec![(id(2), "zed".into())]);
        assert!(!names.land_load(W, epoch, rows, kept, &nothing).is_empty());
        assert_eq!(names.shown(&W, &id(2)).as_deref(), Some("zed"));
        // The first page lacks it; the contact is due again at once.
        names.land(id(2), Ok(vec!["amy".into()]), &nothing);
        assert_eq!(names.claim([id(2)], waiter("a")), [id(2)]);

        // A load of a wallet forgotten meanwhile reads nothing back.
        let stale = names.claim_chosen(WalletId([0xBB; 32]), "b").unwrap();
        names.forget(&WalletId([0xBB; 32]));
        let kept = vec![(id(3), vec!["carol".into()])];
        let load = names.land_load(WalletId([0xBB; 32]), stale, Some(vec![]), kept, &nothing);
        assert!(load.is_empty());
        assert_eq!(names.label(&id(3)), None);
    }

    fn kept_key(n: u8) -> String {
        super::kept_key(&id(n))
    }

    /// A name found with another identity leaves the contact who had it,
    /// whose names are due again; its owner keeps it, and a fetch that was
    /// already out cannot bring it back.
    #[test]
    fn a_name_that_moved_leaves_its_old_holder() {
        let names = ContactNames::default();
        let nothing = |_, _: &[String]| {};
        let published = Mutex::new(Vec::new());
        let publish = |c, labels: &[String]| guard(&published).push((c, labels.to_vec()));
        let epoch = names.claim_chosen(W, "a").unwrap();
        let kept = vec![(id(2), vec!["Alice".into(), "amy".into()])];
        names.land_load(W, epoch, Some(vec![]), kept, &nothing);
        names.claim([id(3)], waiter("a"));
        names.land(id(3), Ok(vec!["bob".into()]), &nothing);
        let alice = convert_to_homograph_safe_chars("alice");

        // Its own contact's still, or no one's here: nothing changes.
        assert!(!names.held_by_another(&alice, Some(id(2))));
        assert!(!names.held_by_another("carol", None));
        assert!(names.take_name(&alice, Some(id(2)), &publish).is_empty());
        assert_eq!(names.labels(&id(2)), ["Alice", "amy"]);

        assert_eq!(names.claim([id(2)], waiter("a")), [id(2)]);
        assert!(names.held_by_another(&alice, Some(id(9))));
        assert_eq!(names.take_name(&alice, Some(id(9)), &publish), [id(2)]);
        assert_eq!(names.labels(&id(2)), ["amy"]);
        assert_eq!(names.labels(&id(3)), ["bob"]);
        assert_eq!(*guard(&published), [(id(2), vec!["amy".to_owned()])]);
        assert_eq!(guard(&names.chosen)[&W].kept[&id(2)], ["amy"]);

        // The fetch in flight read the names before: it lands nothing.
        let before = Ok(vec!["Alice".into(), "amy".into()]);
        assert_eq!(names.land(id(2), before, &publish), [waiter("a")].into());
        assert_eq!(names.labels(&id(2)), ["amy"]);
        assert_eq!(names.claim([id(2)], waiter("a")), [id(2)]);
        names.land(id(2), Ok(vec!["amy".into()]), &nothing);
        assert!(names.claim([id(2)], waiter("a")).is_empty());

        // Neither can another wallet's load that read the kept names before.
        assert_eq!(names.take_name("amy", None, &nothing), [id(2)]);
        let other = WalletId([0xBB; 32]);
        let epoch = names.claim_chosen(other, "b").unwrap();
        let kept = vec![(id(2), vec!["Alice".into(), "amy".into()])];
        names.land_load(other, epoch, Some(vec![]), kept, &nothing);
        assert!(names.labels(&id(2)).is_empty());

        // A name no one holds any more goes as well.
        assert_eq!(names.take_name("b0b", None, &nothing), [id(3)]);
        assert!(names.labels(&id(3)).is_empty());
        assert_eq!(names.claim([id(3)], waiter("a")), [id(3)]);
    }

    /// A forgotten wallet's readers are not signalled; a fetch task that
    /// ends early lands what it owed as failed.
    #[test]
    fn forgotten_waiters_and_owed_names() {
        let names = ContactNames::default();
        let other = (WalletId([0xBB; 32]), "b".to_owned());
        names.claim([id(2)], waiter("a"));
        names.claim([id(2)], other.clone());
        names.forget(&W);
        assert_eq!(
            names.land(id(2), Ok(vec!["bob".into()]), &|_, _| {}),
            BTreeSet::from([other])
        );

        names.claim([id(3), id(4)], waiter("a"));
        drop(Owed {
            names: names.clone(),
            ids: VecDeque::from([id(3), id(4)]),
        });
        let states = guard(&names.states);
        for n in [3, 4] {
            let state = &states[&id(n)];
            assert!(!state.in_flight);
            assert!(state.checked.is_some_and(|(_, failed)| failed));
        }
    }

    /// Sol r3 R3-01: a landing publishes its name while the names are
    /// locked, so an earlier landing's publication can never overwrite a
    /// later one, however long it stalls. Worker A lands `bob` and stalls in
    /// its publication; worker B, due again meanwhile, re-spells the name or
    /// withdraws it, and lands only after A has published. Provenance ends
    /// with the name shown. A failure publishes nothing.
    #[test]
    fn a_landing_publishes_before_the_next_one_lands() {
        let bob = id(2);
        for later in [Some("B0b"), None] {
            let names = ContactNames::default();
            let appdb = Arc::new(dw_appdb::AppDb::open_in_memory().unwrap());
            let provenance = Arc::new(Provenance::open(appdb));
            let b = Mutex::new(None);
            names.claim([bob], waiter("a"));
            names.land(bob, Ok(vec!["bob".into()]), &|contact, labels| {
                assert!(names.states.try_lock().is_err(), "published unlocked");
                // Worker B.
                let (b_names, b_provenance) = (names.clone(), Arc::clone(&provenance));
                *guard(&b) = Some(std::thread::spawn(move || {
                    b_names.expire(&bob);
                    assert_eq!(b_names.claim([bob], waiter("a")), [bob]);
                    let publish = |c, labels: &[String]| b_provenance.show_labels(c, labels);
                    b_names.land(
                        bob,
                        Ok(later.map(str::to_owned).into_iter().collect()),
                        &publish,
                    );
                }));
                std::thread::sleep(Duration::from_millis(200));
                let landed = guard(&b).as_ref().is_some_and(|b| b.is_finished());
                assert!(!landed, "B landed during A's publication");
                provenance.show_labels(contact, labels);
            });
            guard(&b).take().unwrap().join().unwrap();
            assert_eq!(names.label(&bob).as_deref(), later);
            let shown: Vec<_> = (later.iter()).map(|l| (bob, l.to_string())).collect();
            assert_eq!(provenance.shown_labels(), shown);

            names.expire(&bob);
            assert_eq!(names.claim([bob], waiter("a")), [bob]);
            let published = |_, _: &[String]| panic!("a failure published");
            names.land(bob, Err(PlatformError::Unavailable), &published);
            assert_eq!(names.label(&bob).as_deref(), later);
            assert_eq!(provenance.shown_labels(), shown);
        }
    }

    /// A name is due when never asked, an hour after an answer, a minute
    /// after a failure, and never while in flight.
    #[test]
    fn when_a_name_is_due() {
        let now = Instant::now();
        let second = Duration::from_secs(1);
        let checked = |failed| NameState {
            checked: Some((now, failed)),
            ..Default::default()
        };
        assert!(NameState::default().due(now));
        assert!(!checked(false).due(now + FRESH - second));
        assert!(checked(false).due(now + FRESH));
        assert!(!checked(true).due(now + RETRY - second));
        assert!(checked(true).due(now + RETRY));
        let flying = NameState {
            in_flight: true,
            ..Default::default()
        };
        assert!(!flying.due(now + FRESH));
    }

    fn labels(names: &[&str]) -> Vec<String> {
        ordered(names.iter().map(|n| n.to_string()).collect())
    }

    /// The issue's identity holds three names. Added by any of them, it
    /// shows that one as Platform spells it; with no choice, or a choice it
    /// does not hold, the first by normalized label, as before.
    #[test]
    fn a_contact_shows_the_name_it_was_added_by() {
        let held = labels(&["xkIsAlittle69", "23456789876543234567", "zz-top-2"]);
        assert_eq!(held, ["23456789876543234567", "xkIsAlittle69", "zz-top-2"]);
        assert_eq!(pick(&held, None), Some("23456789876543234567"));
        assert_eq!(pick(&held, Some("xkisalittle69")), Some("xkIsAlittle69"));
        assert_eq!(pick(&held, Some("XK1SAL1TTLE69")), Some("xkIsAlittle69"));
        assert_eq!(pick(&held, Some("zz-top-2")), Some("zz-top-2"));
        assert_eq!(
            pick(&held, Some("someone-else")),
            Some("23456789876543234567")
        );
        assert_eq!(pick(&[], Some("xkisalittle69")), None);
    }

    /// A contested name the identity holds wins over the chosen one; a
    /// chosen contested name stays itself. Without a choice the first name
    /// shows, contested or not.
    #[test]
    fn a_contested_name_wins_over_the_chosen_one() {
        let held = labels(&["xkisalittle69", "23456789876543234567", "premium"]);
        assert_eq!(pick(&held, Some("xkisalittle69")), Some("premium"));
        assert_eq!(pick(&held, None), Some("23456789876543234567"));
        let two = labels(&["alpha", "bravo", "x-9"]);
        assert_eq!(pick(&two, Some("bravo")), Some("bravo"));
        assert_eq!(pick(&two, Some("x-9")), Some("alpha"));
    }

    /// A single-name identity shows its name whatever was chosen.
    #[test]
    fn a_single_name_identity_is_unchanged() {
        let one = labels(&["bob"]);
        for chosen in [None, Some("bob"), Some("B0B"), Some("other")] {
            assert_eq!(pick(&one, chosen), Some("bob"));
        }
    }

    /// The names shown: a fetch's names with the wallet's choice, per
    /// wallet. A load lands once, signals its waiters, and keeps a name
    /// chosen meanwhile; a failed one is claimed again.
    #[test]
    fn chosen_names_load_once_per_wallet() {
        let names = ContactNames::default();
        let other = WalletId([0xBB; 32]);
        names.claim([id(2)], waiter("a"));
        names.land(id(2), Ok(vec!["zed".into(), "amy".into()]), &|_, _| {});
        assert_eq!(names.labels(&id(2)), ["amy", "zed"]);
        assert_eq!(names.shown(&W, &id(2)).as_deref(), Some("amy"));

        let first = names.claim_chosen(W, "a").unwrap();
        assert_eq!(names.claim_chosen(W, "b"), None);
        assert!(names.land_chosen(W, first, None).is_empty());
        let second = names.claim_chosen(W, "a").unwrap();
        assert_ne!(first, second);
        assert_eq!(names.choose(W, id(3), "carol".into()), None);
        assert_eq!(names.choose(W, id(4), "dan".into()), None);
        names.unchoose(W, id(4), None);
        let rows = vec![(id(2), "zed".to_owned()), (id(3), "stale".to_owned())];
        // An earlier load lands nothing.
        assert!(names.land_chosen(W, first, Some(rows.clone())).is_empty());
        assert_eq!(names.shown(&W, &id(2)).as_deref(), Some("amy"));
        assert_eq!(
            names.land_chosen(W, second, Some(rows)),
            BTreeSet::from(["a".to_owned(), "b".to_owned()])
        );
        assert_eq!(names.claim_chosen(W, "a"), None);
        assert_eq!(names.shown(&W, &id(2)).as_deref(), Some("zed"));
        assert_eq!(names.shown(&other, &id(2)).as_deref(), Some("amy"));
        assert_eq!(guard(&names.chosen)[&W].names[&id(3)], "carol");
        assert!(!guard(&names.chosen)[&W].names.contains_key(&id(4)));

        // A load from before a forget lands nothing into the new entry.
        let stale = names.claim_chosen(other, "a").unwrap();
        names.forget(&other);
        let fresh = names.claim_chosen(other, "a").unwrap();
        let rows = vec![(id(2), "zed".to_owned())];
        assert!(names.land_chosen(other, stale, Some(rows)).is_empty());
        assert_eq!(names.shown(&other, &id(2)).as_deref(), Some("amy"));
        assert!(!names.land_chosen(other, fresh, Some(vec![])).is_empty());

        names.forget(&W);
        assert_eq!(names.shown(&W, &id(2)).as_deref(), Some("amy"));
        assert!(names.claim_chosen(W, "a").is_some());
    }
}
