//! Same-seed recovery and the main identity (DASHPAY §3.2, §3.4; ROADMAP
//! DP1-05): the identity read model behind `DashPay::identities`, the main
//! identity and each identity's main name, the names pass that follows a
//! discovery, and `discover_identities`.
//!
//! A restore recovers in two passes:
//!
//! 1. the bring-up (`bringup.rs`): `start_wallet_subsystems` discovers the
//!    seed's identities, fetches their names as far as its budget allows,
//!    runs a DashPay pass and turns the contact requests into DIP-15
//!    accounts, all before SPV starts, so SPV's first filter scan finds the
//!    contact payments;
//! 2. the names pass, right after it: a full DPNS refresh of each wallet
//!    whose identities that bring-up discovered. The library's enrichment
//!    is best-effort and stops at the budget; the `dpns_sync` loop would
//!    pick the rest up, but only every 10 minutes for a wallet added while
//!    it runs. At a start the loop's first pass does the same refresh at
//!    once; ours waits for it (the two share the library's DPNS gate) and
//!    repeats it, once per recovery, which buys a pass that ends inside
//!    this module's bounds rather than whenever the loop's does. A pass cut
//!    off by a stop is owed again at the next start.
//!
//! The main identity is ours (§1): the `dp_main_identity` row while that
//! identity is still the wallet's, else the lowest identity index. The main
//! name is DP1-03's rule ([`resolve_main_name`]): the `dp_prefs` `main_name`
//! row while the identity still owns that label, else its won contested
//! name, else its temporary name, else the name acquired first, over the names Platform
//! evidence shows it owns ([`evident_names`]: a label whose write may be in
//! flight is none). The rows are wallet rows, so a `.dwbackup` brings them
//! back; a restore from the phrase alone gets the defaults, which are what a
//! fresh choice would show on every machine.
//!
//! The choice API other tasks build on (DP1-03's main-name choice and
//! contest outcomes; stable from DP1-05):
//!
//! - `NetworkSession::set_main_name(wallet, identity, Some(label) | None)`
//!   stores (or clears, back to the default) an identity's main name in
//!   `dp_prefs` under [`MAIN_NAME_PREF`]; `set_name_pref` does the same for
//!   DP1-03's other main-name rows ([`MainNamePrefs`]), and `name_prefs`
//!   reads them; `set_main_identity_of` is `DashPay::set_main_identity`'s
//!   body and updates the cache. All serialize with each other and with
//!   loads, so the cache ends as the database does. Write the rows only
//!   through them, never directly.
//! - Which names show is never the cache's to say (DEC-124): `identities()`
//!   reads the main-name rows from the database on every call, in one read,
//!   and filters the library's list with them; the last snapshot, read while
//!   a sync pass holds that list, shows no names (DEC-138).
//! - [`resolve_main_name`] is the selection rule; `identities()` and
//!   `DashPay::main_name` apply it.
//! - dw-appdb's `main_identity`/`set_main_identity` and
//!   `dp_prefs`/`set_dp_pref` are the storage underneath.
//!
//! `identities()` is a sync call (m4 §1): it reads the library's in-memory
//! identity state when its lock is free and the last snapshot otherwise, the
//! main identity from a cache loaded at open, at each bring-up and on writes,
//! and the main-name rows from the database.

use std::collections::{BTreeMap, HashMap, HashSet};
#[cfg(test)]
use std::sync::atomic::{AtomicBool, AtomicU32};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use dpp::identity::accessors::IdentityGettersV0;
use dpp::platform_value::string_encoding::Encoding;
use dpp::prelude::Identifier;
use dpp::util::strings::convert_to_homograph_safe_chars;
use dw_uri::text::{profile_message, profile_name};
use dw_vault::{Credential, GrantKind, GrantPurpose, KeyHold, ScanKey, Vault, VaultError};
use platform_wallet::changeset::{DpnsNameSaleStatus, DpnsNameStateEntry};
use platform_wallet::key_wallet_manager::WalletManager;
use platform_wallet::manager::startup::DEFAULT_STARTUP_BUDGET;
use platform_wallet::wallet::identity::network::IdentityDiscoveryOptions;
use platform_wallet::{DashPayProfile, DpnsNameInfo, PlatformWalletInfo};
use tokio::sync::watch;

use super::VaultScanKey;
use super::bringup::until;
use super::credit_costs::{cost_table, credit_level};
use super::errors::{IdentityError, PlatformError};
use super::identity::IdentitySummary;
use super::keys_policy::missing_dashpay_purposes;
use super::names::{MainNamePrefs, evident_names, resolve_main_name, shown_names};
use super::names_check::{NamesChecks, NamesRuns};
use super::profile::Profile;
use super::provenance::Entity;
use super::reverify::{Held, identity_and_profile};
use super::runtime::PlatformSignal;
use super::runtime::guard;
use crate::session::Manager;
use crate::{EngineError, NetworkSession, PlatformChange, WalletId};

/// The `dp_prefs` key of an identity's chosen main name (DP1-03 writes it
/// when the user picks one).
pub(crate) const MAIN_NAME_PREF: &str = "main_name";
/// The longest a names pass may take: a DPNS walk is a few queries per
/// identity, so this is generous; a pass cut off is finished by `dpns_sync`.
const NAMES_PASS_BUDGET: Duration = DEFAULT_STARTUP_BUDGET;
/// How long `discover_identities` may scan: a gap-limit walk is one query
/// per index, and the call holds the session open meanwhile.
const DISCOVERY_BUDGET: Duration = Duration::from_secs(60);

/// One of the wallet's identities as the library holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct OwnedIdentity {
    pub(super) identity: String,
    pub(super) index: u32,
    /// The owned DPNS labels in the library's order, each with when it was
    /// acquired (ms), if known.
    pub(super) names: Vec<(String, Option<u64>)>,
    /// The labels it contends for (DP1-03): not names yet.
    pub(super) open_contests: Vec<String>,
    /// The labels (normalized) a marketplace row says it owns.
    pub(super) row_owned: Vec<String>,
    pub(super) balance: Option<u64>,
    /// `balance`'s Platform block time (ms), once refreshed.
    pub(super) balance_as_of: Option<u64>,
    pub(super) has_dashpay_keys: bool,
    pub(super) profile: Option<Profile>,
    /// The identity and its shown profile as provenance sees them, digests
    /// of this content included (DEC-183). The names are checked as shown.
    pub(super) entities: Vec<Entity>,
    /// The identity, owner of the names shown.
    pub(super) owner: Identifier,
}

/// The wallet's identity choices, as stored: the main identity (cached) and
/// identity → its main-name rows (read from the database for each call).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct IdentityChoices {
    pub(super) main_identity: Option<String>,
    pub(super) names: HashMap<String, MainNamePrefs>,
}

/// The session's recovery state: the choices cache, the last identity
/// snapshot per wallet, the wallets that owe a names pass, and the
/// explicit discoveries under way.
#[derive(Default)]
pub(crate) struct Recovery {
    choices: Mutex<HashMap<WalletId, IdentityChoices>>,
    /// Held across each choice's database write or read and its cache
    /// update, so the cache ends as the database does (review r1 N2).
    choice_writer: tokio::sync::Mutex<()>,
    pub(super) snapshots: Mutex<HashMap<WalletId, Vec<OwnedIdentity>>>,
    names_due: Mutex<HashSet<WalletId>>,
    /// What Platform said of the names of the identities showing none
    /// (DP1-08 D23).
    pub(super) names_checks: NamesChecks,
    /// The names checks running in the background (D27).
    pub(super) names_runs: NamesRuns,
    /// Wallets with identities a discovery stored that no bring-up has
    /// replayed yet: the next bring-up to reach its Platform pass starts a
    /// recovery phase and then consumes it (DEC-139, DEC-143). Dropped with
    /// the wallet's other state on unload or close.
    discovered: Mutex<HashSet<WalletId>>,
    /// Per wallet, the admission of its explicit discoveries (review r1 M3,
    /// r2 M3-R2).
    discoveries: Mutex<HashMap<WalletId, DiscoveryGate>>,
    /// The last wallet generation a [`DiscoveryGate`] was opened for.
    generations: AtomicU64,
    /// Names passes started this session.
    #[cfg(test)]
    pub(super) names_passes: AtomicU32,
    #[cfg(test)]
    pub(super) mock: Mutex<Option<Arc<dyn MockPlatform>>>,
    /// Tests: stands in for the read of an open identity index
    /// ([`NetworkSession::beside_open_indexes`]).
    #[cfg(test)]
    pub(super) index_answers: Mutex<Option<IndexAnswers>>,
    /// Tests: holds the next `set_main_identity` between its database write
    /// and its cache update.
    #[cfg(test)]
    pub(super) pause_after_choice: Mutex<Option<Arc<Pause>>>,
    /// Tests: blocks the minute's retry before its second kick (D32): it
    /// says so on the first, waits on the second, and says on the third
    /// once that kick has returned.
    #[cfg(test)]
    pub(super) pause_between_kicks: Mutex<Option<KickPause>>,
    /// Tests: the names retry's period and a check's budget, if not the
    /// real ones.
    #[cfg(test)]
    pub(super) retry_every: Mutex<Option<Duration>>,
    #[cfg(test)]
    pub(super) check_budget: Mutex<Option<Duration>>,
    /// Tests: blocks the next names check just before it applies its
    /// answers: it says so on the first, then waits on the second.
    #[cfg(test)]
    pub(super) pause_before_answer:
        Mutex<Option<(std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>)>>,
}

/// A wallet's explicit discoveries: the channel that ends them, the wallet
/// generation they belong to, and how many teardowns (removal, unload, a
/// restore's rollback) hold admission closed. The gate lives from the first
/// discovery until the last teardown holding it is done; the next one opens
/// a new generation, so nothing admitted before a teardown applies after it.
struct DiscoveryGate {
    ending: Arc<watch::Sender<bool>>,
    generation: u64,
    closers: usize,
}

/// Holds a wallet's discovery admission closed while its teardown runs;
/// dropping it, on any path out of the teardown, reopens it for a new
/// generation once no other teardown holds it.
pub(crate) struct DiscoveriesClosed<'a> {
    recovery: &'a Recovery,
    id: WalletId,
}

impl Drop for DiscoveriesClosed<'_> {
    fn drop(&mut self) {
        let mut all = guard(&self.recovery.discoveries);
        if let Some(gate) = all.get_mut(&self.id) {
            gate.closers -= 1;
            if gate.closers == 0 {
                all.remove(&self.id);
            }
        }
    }
}

/// A test's hold on the minute's retry: reached, release, kicked.
#[cfg(test)]
pub(super) type KickPause = (
    std::sync::mpsc::Sender<()>,
    std::sync::mpsc::Receiver<()>,
    std::sync::mpsc::Sender<()>,
);

/// A test's hold on one call at a known point.
#[cfg(test)]
#[derive(Default)]
pub(super) struct Pause {
    pub(super) reached: AtomicBool,
    pub(super) release: tokio::sync::Notify,
}

impl Recovery {
    fn choices_of(&self, id: &WalletId) -> IdentityChoices {
        guard(&self.choices).get(id).cloned().unwrap_or_default()
    }

    /// Applies a choice just written to the database, under the writer
    /// lock that write took.
    fn update_choices(&self, id: WalletId, update: impl FnOnce(&mut IdentityChoices)) {
        update(guard(&self.choices).entry(id).or_default());
    }

    fn gate<'a>(
        &self,
        all: &'a mut HashMap<WalletId, DiscoveryGate>,
        id: WalletId,
    ) -> &'a mut DiscoveryGate {
        all.entry(id).or_insert_with(|| DiscoveryGate {
            ending: Arc::new(watch::channel(false).0),
            generation: self.generations.fetch_add(1, Ordering::SeqCst) + 1,
            closers: 0,
        })
    }

    /// Admits an explicit discovery of `id`: its wallet generation, and the
    /// receiver that turns `true` when that generation is torn down. `None`
    /// while a teardown holds admission closed.
    fn begin_discovery(&self, id: WalletId) -> Option<(watch::Receiver<bool>, u64)> {
        let mut all = guard(&self.discoveries);
        let gate = self.gate(&mut all, id);
        (gate.closers == 0).then(|| (gate.ending.subscribe(), gate.generation))
    }

    /// Whether a discovery of `generation` may still apply what it found:
    /// no teardown of the wallet has begun since it was admitted.
    fn admits(&self, id: WalletId, generation: u64) -> bool {
        guard(&self.discoveries)
            .get(&id)
            .is_some_and(|gate| gate.generation == generation && gate.closers == 0)
    }

    /// Closes the discovery admission of a wallet about to be torn down,
    /// ends its explicit discoveries and waits until every one has returned,
    /// its keys dropped and nothing of it applied. Admission stays closed
    /// until the returned guard drops: hold it until the teardown is done
    /// (the wallet out of the manager, its records and secret gone).
    pub(crate) async fn end_discoveries(&self, id: WalletId) -> DiscoveriesClosed<'_> {
        let ending = {
            let mut all = guard(&self.discoveries);
            let gate = self.gate(&mut all, id);
            gate.closers += 1;
            Arc::clone(&gate.ending)
        };
        // Before the wait, so a cancelled teardown reopens admission too.
        let closed = DiscoveriesClosed { recovery: self, id };
        ending.send_replace(true);
        ending.closed().await;
        closed
    }

    /// Identities were discovered for `id`: a names pass follows (again, if
    /// the one taken was cut off).
    pub(super) fn names_due(&self, id: WalletId) {
        // Both under `names_due`, as `names_pass_ended` reads them.
        let mut due = guard(&self.names_due);
        due.insert(id);
        self.names_checks.owe(id);
    }

    /// A names pass of `id`, begun at wallet `generation`, ended: the pass
    /// owed ends too, unless another came due meanwhile (a discovery stored
    /// more). The check that follows settles it.
    fn names_pass_ended(&self, id: WalletId, generation: u64) {
        let due = guard(&self.names_due);
        if !due.contains(&id) {
            self.names_checks.pass_ended(id, generation);
        }
    }

    pub(super) fn take_names_due(&self) -> Vec<WalletId> {
        guard(&self.names_due).drain().collect()
    }

    /// Whether a discovery stored identities for `id` that no bring-up has
    /// replayed yet.
    pub(super) fn is_discovered(&self, id: &WalletId) -> bool {
        guard(&self.discovered).contains(id)
    }

    /// A bring-up's recovery advance for `id` has completed (DEC-143).
    pub(super) fn consume_discovered(&self, id: &WalletId) {
        guard(&self.discovered).remove(id);
    }

    /// Forgets a removed or closed wallet.
    pub(crate) fn forget(&self, id: &WalletId) {
        guard(&self.choices).remove(id);
        guard(&self.snapshots).remove(id);
        guard(&self.names_due).remove(id);
        self.names_runs.forget(id);
        self.names_checks.forget(id);
        guard(&self.discovered).remove(id);
    }

    /// Fences the names checks of `id` again: a failed restore's rollback,
    /// once the wallet is out of the manager (D33). A check begun since its
    /// [`Self::forget`] read the wallet still there; its answer is dropped.
    pub(crate) fn fence_names(&self, id: &WalletId) {
        self.names_runs.forget(id);
        self.names_checks.forget(id);
    }

    #[cfg(test)]
    fn index_answers(&self) -> Option<IndexAnswers> {
        guard(&self.index_answers).clone()
    }

    #[cfg(test)]
    pub(super) fn mock(&self) -> Option<Arc<dyn MockPlatform>> {
        guard(&self.mock).clone()
    }
}

#[cfg(test)]
pub(super) type IndexAnswers =
    Arc<dyn Fn(IdentityDiscoveryOptions) -> BoxedFuture<()> + Send + Sync>;

/// Stands in for the library calls of a recovery in tests, so pass
/// counts and selection can be checked without Platform.
#[cfg(test)]
pub(super) trait MockPlatform: Send + Sync {
    /// `start_wallet_subsystems`.
    fn bring_up(
        &self,
        manager: Arc<Manager>,
        id: WalletId,
    ) -> BoxedFuture<Result<platform_wallet::manager::startup::WalletStartupOutcome, EngineError>>;
    /// The names pass.
    fn names_pass(&self, manager: Arc<Manager>, id: WalletId) -> BoxedFuture<()>;
    /// Whether `identity` owns a DPNS name; `None` when Platform did not
    /// answer. By default it owns none.
    fn owns_a_name(&self, _id: WalletId, _identity: String) -> BoxedFuture<Option<bool>> {
        Box::pin(async { Some(false) })
    }
    /// Whether that search left an index unanswered.
    fn scan_incomplete(&self) -> bool {
        false
    }
    /// `discover_from_master`: the number of identities found.
    fn discover(
        &self,
        manager: Arc<Manager>,
        id: WalletId,
    ) -> BoxedFuture<Result<usize, PlatformError>>;
}

#[cfg(test)]
pub(super) type BoxedFuture<T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send>>;

/// The names `o` owns by Platform's evidence on a live read: the rule of
/// `summaries`, whose main name `resolve_main_name` picks from them.
pub(super) fn evident(o: &OwnedIdentity, prefs: &MainNamePrefs) -> Vec<(String, Option<u64>)> {
    evident_names(o.names.clone(), prefs, |label| {
        o.row_owned
            .contains(&convert_to_homograph_safe_chars(label))
    })
}

/// The read model: identities by index, the main identity marked, each with
/// the names Platform evidence shows it owns and its main name.
///
/// `current`: `owned` was read from the library now, and the pending and
/// refused labels decide ([`evident_names`]). Otherwise it is an older
/// snapshot, which may predate any settlement, refusal or departure since,
/// and whatever it holds that looks like evidence is as old (DEC-138): it
/// shows no names and no main name, and says so with `names_updating`.
/// Identity, profile and balance still come from it.
///
/// `is_unverified` is the provenance check (DEC-125, DEC-183): a row is
/// unverified if the identity, its shown profile or any of the names it
/// shows is, as the snapshot holds them. A name it hides (a contest, a
/// pending or refused copy) does not count (Opus-high M2).
pub(super) fn summaries(
    mut owned: Vec<OwnedIdentity>,
    choices: &IdentityChoices,
    current: bool,
    is_unverified: impl Fn(&Entity) -> bool,
) -> Vec<IdentitySummary> {
    owned.sort_by(|a, b| (a.index, &a.identity).cmp(&(b.index, &b.identity)));
    let main = choices
        .main_identity
        .as_deref()
        .and_then(|chosen| owned.iter().position(|o| o.identity == chosen))
        .unwrap_or(0);
    owned
        .into_iter()
        .enumerate()
        .map(|(i, o)| {
            let prefs = choices.names.get(&o.identity).cloned().unwrap_or_default();
            let names = if current {
                evident(&o, &prefs)
            } else {
                Vec::new()
            };
            let shown = shown_names(&names, &o.open_contests);
            let unverified = o.entities.iter().any(&is_unverified)
                || (shown.iter()).any(|n| is_unverified(&Held::label(n, o.owner).entity()));
            IdentitySummary {
                main_name: resolve_main_name(&names, &o.open_contests, &prefs),
                is_main: i == main,
                names: shown,
                names_updating: !current,
                names_check: None,
                identity: o.identity,
                index: o.index,
                balance: o.balance,
                balance_as_of: o.balance_as_of,
                balance_stale: false,
                credit_level: None,
                has_dashpay_keys: o.has_dashpay_keys,
                profile: o.profile,
                unverified,
            }
        })
        .collect()
}

/// The library's marketplace rows, by wallet identity and domain document.
pub(super) type NameStates = BTreeMap<(Identifier, Identifier), DpnsNameStateEntry>;

/// An identity's names from the library's list and the marketplace sweep's
/// rows (`rows`). A name whose row says it was sold or transferred is gone,
/// though the list keeps it until the library has settled the departure.
/// Each is stamped with when Platform says the identity got it (the domain
/// document's `$transferredAt`, else `$createdAt`), and with the library's
/// stamp only without a row: that is the fetch time, the same for every
/// name a restore finds, which would leave the default main name to DPNS
/// query order.
pub(super) fn owned_names(
    identity: Identifier,
    names: &[DpnsNameInfo],
    rows: &NameStates,
) -> Vec<(String, Option<u64>)> {
    names
        .iter()
        .filter_map(|n| {
            let normalized = convert_to_homograph_safe_chars(&n.label);
            // Unique per label: DPNS keys a name's document by it, and keeps
            // that document across transfers.
            let row = rows.values().find(|row| {
                row.wallet_identity_id == identity && row.normalized_label == normalized
            });
            let acquired = match row {
                Some(row) if row.status != DpnsNameSaleStatus::Owned => return None,
                Some(row) => row.transferred_at_ms.or(row.created_at_ms),
                None => None,
            };
            Some((n.label.clone(), acquired.or(n.acquired_at)))
        })
        .collect()
}

/// The labels (normalized) of `identity` that a marketplace row says it
/// owns: Platform's evidence for a label the library listed after a write.
pub(super) fn row_owned(identity: Identifier, rows: &NameStates) -> Vec<String> {
    rows.values()
        .filter(|row| row.wallet_identity_id == identity && row.status == DpnsNameSaleStatus::Owned)
        .map(|row| row.normalized_label.clone())
        .collect()
}

/// The wallet's identities in the library, none for a wallet it does not
/// hold.
fn owned_of(wm: &WalletManager<PlatformWalletInfo>, id: &WalletId) -> Vec<OwnedIdentity> {
    (wm.get_wallet_info(&id.0))
        .map(|info| owned_identities(info, id))
        .unwrap_or_default()
}

/// The wallet's identities from the library's state.
pub(super) fn owned_identities(info: &PlatformWalletInfo, id: &WalletId) -> Vec<OwnedIdentity> {
    info.identity_manager
        .wallet_managed_identities(&id.0)
        .filter_map(|m| {
            Some(OwnedIdentity {
                identity: m.identity.id().to_string(Encoding::Base58),
                // Every identity in a wallet's bucket has one.
                index: m.identity_index?,
                names: owned_names(m.identity.id(), &m.dpns_names, &info.dpns_name_states),
                open_contests: m.contested_dpns_names.clone(),
                row_owned: row_owned(m.identity.id(), &info.dpns_name_states),
                balance: Some(m.identity.balance()),
                balance_as_of: m.last_updated_balance_block_time.map(|t| t.timestamp),
                has_dashpay_keys: missing_dashpay_purposes(m.identity.public_keys().values())
                    .is_empty(),
                profile: m.dashpay().profile.as_ref().map(profile_of),
                entities: identity_and_profile(m).iter().map(Held::entity).collect(),
                owner: m.identity.id(),
            })
        })
        .collect()
}

/// One read of the wallet's identities ([`NetworkSession::identity_read`]).
pub(super) struct IdentityRead {
    pub(super) summaries: Vec<IdentitySummary>,
    /// From the library, not the snapshot a sync pass left (DEC-138).
    pub(super) live: bool,
    /// The labels each identity still contends for, as the library lists
    /// them (`contested_dpns_names`), identity → labels.
    pub(super) open_contests: HashMap<String, Vec<String>>,
}

/// The facade's form of another user's stored DashPay profile: its texts as
/// they are shown (`dw_uri::text`).
pub(super) fn contact_profile_of(p: &DashPayProfile) -> Profile {
    let own = profile_of(p);
    Profile {
        display_name: own.display_name.as_deref().and_then(profile_name),
        public_message: own.public_message.as_deref().and_then(profile_message),
        ..own
    }
}

/// The facade's form of an identity's own stored DashPay profile.
pub(super) fn profile_of(p: &DashPayProfile) -> Profile {
    Profile {
        display_name: p.display_name.clone(),
        public_message: p.public_message.clone().or_else(|| p.bio.clone()),
        avatar_url: p.avatar_url.clone(),
        avatar_hash: p.avatar_hash.map(hex::encode),
        avatar_fingerprint: p.avatar_fingerprint.map(hex::encode),
        updated_at: None,
    }
}

impl NetworkSession {
    /// `DashPay::identities`: in memory, but for one database read of the
    /// main-name rows, which decide the names shown (DEC-124); without that
    /// read the call fails rather than show a name it cannot vouch for.
    pub(crate) fn identity_summaries(
        &self,
        id: WalletId,
    ) -> Result<Vec<IdentitySummary>, EngineError> {
        Ok(self.identity_read(id)?.summaries)
    }

    /// [`Self::identity_summaries`] with what `DashPay::status` also needs
    /// of the same read: whether it was live, and the open contests.
    pub(super) fn identity_read(&self, id: WalletId) -> Result<IdentityRead, EngineError> {
        let _op = self.try_enter()?;
        self.require_wallet(&id)?;
        let manager = self.manager()?;
        // Before the identity state: a name settled or refused after this
        // read is at worst hidden by it, never shown.
        let names = wallet_name_prefs(&self.live()?.appdb, id)?;
        // A writer holds the lock (a sync pass applying its results): the
        // last snapshot, which that write is about to replace.
        let live = (manager.wallet_manager_arc().try_read().ok()).map(|wm| owned_of(&wm, &id));
        self.read_of(&manager, id, names, live)
    }

    /// [`Self::identity_summaries`] from the library: waits out a sync pass
    /// that holds its lock rather than read the snapshot, which shows no
    /// names (DEC-138).
    pub(crate) async fn identity_summaries_live(
        &self,
        id: WalletId,
    ) -> Result<Vec<IdentitySummary>, EngineError> {
        let manager = {
            let _op = self.try_enter()?;
            self.require_wallet(&id)?;
            self.manager()?
        };
        let wm = manager.wallet_manager_arc();
        let wm = wm.read().await;
        let _op = self.try_enter()?;
        self.require_wallet(&id)?;
        // Under the lock, as `identity_read` reads them: the wait can take a
        // whole sync pass, which may settle or refuse a name.
        let names = wallet_name_prefs(&self.live()?.appdb, id)?;
        let owned = owned_of(&wm, &id);
        drop(wm);
        Ok(self.read_of(&manager, id, names, Some(owned))?.summaries)
    }

    /// The read of `live`, the library's identities, or of the snapshot
    /// without them.
    fn read_of(
        &self,
        manager: &Manager,
        id: WalletId,
        names: HashMap<String, MainNamePrefs>,
        live: Option<Vec<OwnedIdentity>>,
    ) -> Result<IdentityRead, EngineError> {
        let recovery = &self.platform.recovery;
        let current = live.is_some();
        let owned = match live {
            Some(owned) => {
                guard(&recovery.snapshots).insert(id, owned.clone());
                owned
            }
            None => (guard(&recovery.snapshots).get(&id).cloned()).unwrap_or_default(),
        };
        let choices = IdentityChoices {
            names,
            ..recovery.choices_of(&id)
        };
        let provenance = self.live()?.provenance;
        let open_contests = (owned.iter())
            .map(|o| (o.identity.clone(), o.open_contests.clone()))
            .collect();
        let mut summaries = summaries(owned, &choices, current, |e| provenance.is_unverified(e));
        // The levels are display data: a table the version cannot price
        // leaves them unknown, never the identities.
        if !summaries.is_empty()
            && let Ok(table) = cost_table(manager.sdk_arc().protocol_version_number())
        {
            for s in &mut summaries {
                s.credit_level = s.balance.map(|b| credit_level(b, &table));
            }
        }
        for s in &mut summaries {
            // Only Platform's answer makes an identity without a name
            // nameless (D23).
            if s.main_name.is_none() {
                s.names_check = recovery.names_checks.of(&id, &s.identity);
            }
            s.balance_stale = Identifier::from_string(&s.identity, Encoding::Base58)
                .map_or(true, |i| {
                    (self.platform.balances).stale(id, i, s.balance_as_of)
                });
        }
        Ok(IdentityRead {
            summaries,
            live: current,
            open_contests,
        })
    }

    /// Takes the identity snapshot after a pass of ours changed the
    /// identities, so a read while the next writer holds the lock shows them.
    pub(super) async fn refresh_identities(&self, manager: &Manager, id: WalletId) {
        let wm = manager.wallet_manager_arc();
        let wm = wm.read().await;
        let Some(owned) = wm
            .get_wallet_info(&id.0)
            .map(|info| owned_identities(info, &id))
        else {
            return;
        };
        drop(wm);
        guard(&self.platform.recovery.snapshots).insert(id, owned);
    }

    /// Loads the wallet's identity choices into the cache. A read error
    /// leaves the cache as it was: the defaults show until the next load.
    pub(crate) async fn load_identity_choices(&self, id: WalletId) {
        let recovery = &self.platform.recovery;
        let _writer = recovery.choice_writer.lock().await;
        let wallet = id.to_string();
        let read = self
            .appdb_op(move |db| {
                Ok(IdentityChoices {
                    main_identity: db.main_identity(&wallet)?,
                    names: HashMap::new(),
                })
            })
            .await;
        match read {
            Ok(read) => {
                guard(&recovery.choices).insert(id, read);
            }
            Err(e) => {
                tracing::warn!(wallet_id = %id, error = %e, "could not read the identity choices");
            }
        }
    }

    /// `DashPay::set_main_identity`.
    pub(super) async fn set_main_identity_of(
        &self,
        id: WalletId,
        identity: String,
    ) -> Result<(), PlatformError> {
        let _op = self.enter().await?;
        self.require_wallet(&id)?;
        if !self.owns_identity(id, &identity).await? {
            return Err(IdentityError::NotFound.into());
        }
        let (wallet, chosen) = (id.to_string(), identity.clone());
        let _writer = self.platform.recovery.choice_writer.lock().await;
        self.appdb_op(move |db| db.set_main_identity(&wallet, &chosen))
            .await?;
        #[cfg(test)]
        {
            let pause = guard(&self.platform.recovery.pause_after_choice).take();
            if let Some(pause) = pause {
                pause.reached.store(true, Ordering::SeqCst);
                pause.release.notified().await;
            }
        }
        self.platform
            .recovery
            .update_choices(id, |c| c.main_identity = Some(identity));
        // No changeset carries the choice: the list's main mark and
        // `DashPay::status` re-read on these (DP6-01 review B1).
        (self.hub.pump).mark_platform(id, [PlatformChange::Identities, PlatformChange::Startup]);
        Ok(())
    }

    /// Records `label` as `identity`'s main name; `None` returns it to the
    /// default. DP1-03's main-name choice calls it.
    pub(crate) async fn set_main_name(
        &self,
        id: WalletId,
        identity: String,
        label: Option<String>,
    ) -> Result<(), EngineError> {
        self.set_name_pref(id, identity, MAIN_NAME_PREF, label)
            .await
    }

    /// Stores one of `identity`'s main-name rows ([`MainNamePrefs::set`]),
    /// or deletes it for `None`. No cache holds them (DEC-124).
    pub(crate) async fn set_name_pref(
        &self,
        id: WalletId,
        identity: String,
        key: &'static str,
        value: Option<String>,
    ) -> Result<(), EngineError> {
        let wallet = id.to_string();
        let _writer = self.platform.recovery.choice_writer.lock().await;
        self.appdb_op(move |db| db.set_dp_pref(&wallet, &identity, key, value.as_deref()))
            .await?;
        // No changeset carries a pref, and `identities()` reads every one
        // (main, pending, refused, temporary, contested, won): it signals itself
        // (DP6-01 D15, review N4).
        (self.hub.pump).mark_platform(id, [PlatformChange::Identities]);
        Ok(())
    }

    /// `identity`'s main-name rows as stored.
    pub(crate) async fn name_prefs(
        &self,
        id: WalletId,
        identity: String,
    ) -> Result<MainNamePrefs, EngineError> {
        let _writer = self.platform.recovery.choice_writer.lock().await;
        self.appdb_op(move |db| {
            let mut all = read_name_prefs(db, id)?;
            Ok(all.remove(&identity).unwrap_or_default())
        })
        .await
    }

    async fn owns_identity(&self, id: WalletId, identity: &str) -> Result<bool, EngineError> {
        let manager = self.manager()?;
        Ok(wallet_identities(&manager, id)
            .await
            .iter()
            .any(|i| i.to_string(Encoding::Base58) == identity))
    }

    /// The names pass of a recovery (pass 2): a full DPNS refresh of the
    /// wallet's identities, within [`NAMES_PASS_BUDGET`]. Failures are
    /// logged; `dpns_sync` repairs them on its next pass.
    /// A recovery phase: it advances the catch-up boundary (DEC-125).
    pub(super) async fn names_pass(
        self: &Arc<Self>,
        manager: &Arc<Manager>,
        id: WalletId,
        epoch: u64,
    ) {
        let generation = self.platform.recovery.names_checks.generation(&id);
        self.advance_catch_up(id).await;
        self.run_names_pass(manager, id).await;
        self.refresh_identities(manager, id).await;
        // The pass skips an identity whose names it could not fetch, and
        // one that fetched nothing new writes nothing: only Platform's
        // answer per identity settles them (D23), in the background (D27).
        self.platform.recovery.names_pass_ended(id, generation);
        self.kick_names_check(id, epoch);
    }

    async fn run_names_pass(&self, manager: &Arc<Manager>, id: WalletId) {
        #[cfg(test)]
        {
            self.platform
                .recovery
                .names_passes
                .fetch_add(1, Ordering::SeqCst);
            if let Some(mock) = self.platform.recovery.mock() {
                return mock.names_pass(Arc::clone(manager), id).await;
            }
        }
        let Some(wallet) = manager.get_wallet(&id.0).await else {
            return;
        };
        match tokio::time::timeout(NAMES_PASS_BUDGET, wallet.identity().sync_dpns_marketplace())
            .await
        {
            Ok(Ok(summary)) => {
                tracing::info!(wallet_id = %id, ?summary, "recovery names pass done");
            }
            Ok(Err(e)) => tracing::warn!(wallet_id = %id, error = %e, "recovery names pass failed"),
            Err(_) => tracing::warn!(wallet_id = %id, "recovery names pass ran out of time"),
        }
    }

    /// `DashPay::discover_identities`: same-seed discovery past the wallet's
    /// highest known identity index, under an `IdentityScan` grant; the
    /// number of identities it stored. The next start's bring-up runs
    /// discovery too, even if this one finds nothing (E0-05 r1 ruling:
    /// DP6-01's "find").
    ///
    /// The key work follows the bring-up's rules: counted by `key_work`, and
    /// dropped (`Cancelled`) if the vault locks meanwhile. The wallet's
    /// removal or unload ends the call too, and waits for it
    /// ([`Recovery::end_discoveries`]). Identities the scan stored get the
    /// rest of a recovery from the supervisor, whatever the call returns: a
    /// bring-up of the wallet (its DashPay pass and contact accounts, now
    /// with an identity on file) and the names pass after it; while SPV is
    /// stopped, both come with the next start, and what a locked vault keeps
    /// the bring-up from doing, with the unlock.
    pub(super) async fn discover_identities_of(
        self: &Arc<Self>,
        id: WalletId,
        grant: String,
    ) -> Result<u32, PlatformError> {
        let _op = self.enter().await?;
        let options = IdentityDiscoveryOptions::default();
        let (found, _) = self.discover_with(id, Some(grant), options).await?;
        Ok(found)
    }

    /// [`Self::discover_identities_of`] from index 0 until `gap` indexes in a
    /// row are empty, with no grant: the vault must answer without a prompt.
    /// One with a read unanswered, or that ended early, fails, though what it
    /// found is stored: what it did not find may exist. Run in a
    /// registration's call, which holds the session's admission, or in a task
    /// that a close aborts.
    pub(super) async fn search_identities_of(
        self: &Arc<Self>,
        id: WalletId,
        gap: u32,
    ) -> Result<u32, PlatformError> {
        let options = IdentityDiscoveryOptions {
            start_index: Some(0),
            gap_limit: gap,
        };
        match self.discover_with(id, None, options).await? {
            (_, Some(cut)) => Err(cut),
            (_, None) if self.identity_scan_incomplete(id).await? => {
                Err(PlatformError::Unavailable)
            }
            (found, None) => Ok(found),
        }
    }

    /// Whether the wallet's last search left an index unanswered.
    async fn identity_scan_incomplete(&self, id: WalletId) -> Result<bool, PlatformError> {
        #[cfg(test)]
        if let Some(mock) = self.platform.recovery.mock() {
            return Ok(mock.scan_incomplete());
        }
        let wallet = self.wallet(&id).await?;
        let info = crate::wallet_read::info_of(&wallet).await?;
        Ok(info.identity_manager.identity_scan_is_incomplete(&id.0))
    }

    /// How many identities it found, and what cut it short if it stored some
    /// first. The caller holds the session's admission, or a close aborts it.
    async fn discover_with(
        self: &Arc<Self>,
        id: WalletId,
        grant: Option<String>,
        options: IdentityDiscoveryOptions,
    ) -> Result<(u32, Option<PlatformError>), PlatformError> {
        // Admitted before the wallet is checked, so a removal from here on
        // waits for this call.
        let (mut ending, generation) = self
            .platform
            .recovery
            .begin_discovery(id)
            .ok_or(PlatformError::WalletNotFound)?;
        self.require_wallet(&id)?;
        // A recovery phase: it advances the catch-up boundary (DEC-125).
        self.advance_catch_up(id).await;
        let manager = self.manager()?;
        let before = wallet_identities(&manager, id).await;
        tokio::select! {
            biased;
            // The wallet is leaving: nothing of this call applies.
            () = until(&mut ending, |ending| *ending) => Err(PlatformError::Cancelled),
            ended = self.discover(&manager, id, grant, options) => {
                // Bound to the generation it was admitted for.
                if !self.platform.recovery.admits(id, generation) {
                    return Err(PlatformError::Cancelled);
                }
                let stored = self.queue_discovered(&manager, id, &before).await;
                if stored > 0
                    && let Err(e) = self.forget_proven_absence(id).await
                {
                    tracing::warn!(wallet_id = %id, error = %e, "could not forget that the wallet has no identity");
                }
                match ended {
                    // Over budget, perhaps in the names enrichment after it
                    // stored what it found: that counts.
                    // So does one at an index asked again beside a scan that
                    // got no answer.
                    Err(
                        cut @ (PlatformError::Timeout
                        | PlatformError::Unavailable
                        | PlatformError::ContextUnavailable),
                    ) if stored > 0 => Ok((stored, Some(cut))),
                    ended => ended.map(|found| (found.max(stored), None)),
                }
            }
        }
    }

    /// The scan of `discover_identities_of`: the number of identities found.
    async fn discover(
        self: &Arc<Self>,
        manager: &Arc<Manager>,
        id: WalletId,
        grant: Option<String>,
        options: IdentityDiscoveryOptions,
    ) -> Result<u32, PlatformError> {
        let locks = self.platform.lock.borrow().locks;
        let asked = grant.is_some();
        // A refused grant is the caller's answer, not failed key work.
        let (scan, _hold) = self
            .platform
            .key_work
            .run(self.vault.clone(), move |vault| {
                let grant = match grant {
                    Some(grant) => Ok(grant),
                    None => vault
                        .authorize(GrantPurpose::IdentityScan, Some(&id.0), Credential::None)
                        .map(|grant| grant.id),
                };
                Ok(grant.and_then(|grant| scan_key_for(vault, id, &grant)))
            })
            .await
            .ok_or(PlatformError::Cancelled)??;
        let scan = VaultScanKey::new(scan);
        if asked {
            self.look_again(id).await?;
        }
        let wallet = manager
            .get_wallet(&id.0)
            .await
            .ok_or(PlatformError::WalletNotFound)?;
        let seed = scan.seed().map_err(|e| {
            tracing::warn!(wallet_id = %id, error = %e, "no scan key for discovery");
            PlatformError::SignerUnavailable
        })?;
        let discovery = async {
            #[cfg(test)]
            if let Some(mock) = self.platform.recovery.mock() {
                return Ok(mock.discover(Arc::clone(manager), id).await);
            }
            // What a scan from index 0 walks anyway is not asked twice. Index
            // 0 is left to such a scan: the library takes an answer there for
            // one that also covered where an earlier scan was cut off.
            let from = match options.start_index {
                Some(0) => options.gap_limit,
                _ => 1,
            };
            let found = async {
                let found = wallet.identity().discover_from_seed(options, &seed);
                found.await.map(|f| f.len()).map_err(PlatformError::from)
            };
            let found = self.beside_open_indexes(manager, id, from, &seed, found);
            tokio::time::timeout(DISCOVERY_BUDGET, found).await
        };
        let mut lock = self.platform.lock.subscribe();
        // The seed, the scan key and the hold drop on every return,
        // in that order.
        let found = tokio::select! {
            biased;
            () = until(&mut lock, |v| v.locks != locks) => return Err(PlatformError::Cancelled),
            ended = discovery => ended.map_err(|_| PlatformError::Timeout)??,
        };
        Ok(u32::try_from(found).unwrap_or(u32::MAX))
    }

    /// `scan`, with each identity index from `from` on that an earlier scan
    /// left unanswered asked again beside it, one read each. The library
    /// drops such an index only once a scan covers it, and a scan ends after
    /// a few empty ones: one left open further up would keep the seed's
    /// identities unsettled, and the wallet's fundings held (`startup_hold`),
    /// at every start. Each answer is on file at once; what gets none is left
    /// to the next scan. The reads end with `scan`.
    pub(super) async fn beside_open_indexes<T>(
        &self,
        manager: &Manager,
        id: WalletId,
        from: u32,
        seed: &[u8; 64],
        scan: impl Future<Output = T>,
    ) -> T {
        let asks = async {
            let open = open_indexes(manager, id).await;
            let wallet = manager.get_wallet(&id.0).await;
            let asks = (wallet.iter())
                .flat_map(|wallet| open.iter().map(move |index| (wallet, *index)))
                .filter(|(_, index)| *index >= from)
                .map(|(wallet, index)| async move {
                    let options = IdentityDiscoveryOptions {
                        start_index: Some(index),
                        gap_limit: 1,
                    };
                    #[cfg(test)]
                    if let Some(answers) = self.platform.recovery.index_answers() {
                        return answers(options).await;
                    }
                    if let Err(e) = (wallet.identity().discover_from_seed(options, seed)).await {
                        tracing::debug!(wallet_id = %id, index, error = %e, "an open identity index got no answer again");
                    }
                });
            futures_util::future::join_all(asks).await;
            std::future::pending::<std::convert::Infallible>().await
        };
        tokio::select! {
            biased;
            never = asks => match never {},
            ended = scan => ended,
        }
    }

    /// Gives the identities stored since `before` the rest of a recovery
    /// (review r1 M2: a lock or an error after the library stored them must
    /// not lose it); how many there are.
    pub(super) async fn queue_discovered(
        &self,
        manager: &Manager,
        id: WalletId,
        before: &[Identifier],
    ) -> u32 {
        let stored = wallet_identities(manager, id)
            .await
            .into_iter()
            .filter(|identity| !before.contains(identity))
            .count();
        if stored > 0 {
            // Before the snapshot: no read shows them as having no name.
            self.platform.recovery.names_due(id);
            self.refresh_identities(manager, id).await;
            guard(&self.platform.recovery.discovered).insert(id);
            self.platform.signal(PlatformSignal::Readmit(id));
        }
        u32::try_from(stored).unwrap_or(u32::MAX)
    }
}

/// The scan key an `IdentityScan` grant releases, with the hold it needs
/// (E0-04 §3.5): a grant authorized with the vault's key issues it directly,
/// one that carries its own key (a passphrase on a locked or mixing-only
/// vault) only through a hold, which must outlive every use of the key.
fn scan_key_for(
    vault: &Vault,
    id: WalletId,
    grant: &str,
) -> Result<(ScanKey, Option<KeyHold>), VaultError> {
    let mut tokens = [vault.redeem_grant(grant, GrantKind::IdentityScan, Some(&id.0))?];
    let hold = vault.hold_key(&mut tokens)?;
    let [token] = &tokens;
    let scan = match &hold {
        Some(hold) => vault.scan_key_held(&id.0, hold, token)?,
        None => vault.scan_key(&id.0, token)?,
    };
    Ok((scan, hold))
}

/// The wallet's main-name rows, identity → rows, from one SELECT (DEC-129):
/// one snapshot of every row, never assembled from several reads.
pub(super) fn read_name_prefs(
    db: &dw_appdb::AppDb,
    id: WalletId,
) -> Result<HashMap<String, MainNamePrefs>, dw_appdb::AppDbError> {
    let mut all = HashMap::<String, MainNamePrefs>::new();
    for (identity, key, value) in db.wallet_dp_prefs(&id.to_string())? {
        // Another task's row is no main-name row (`set` ignores it).
        all.entry(identity).or_default().set(&key, Some(value));
    }
    Ok(all)
}

/// [`read_name_prefs`] for the sync `identities()`.
fn wallet_name_prefs(
    db: &dw_appdb::AppDb,
    id: WalletId,
) -> Result<HashMap<String, MainNamePrefs>, EngineError> {
    read_name_prefs(db, id).map_err(|e| {
        tracing::warn!(wallet_id = %id, error = %e, "could not read the main-name rows");
        EngineError::from(e)
    })
}

/// Whether the library has a scan of `id`'s identities on record as
/// incomplete.
pub(super) async fn scan_is_incomplete(manager: &Manager, id: WalletId) -> bool {
    let wm = manager.wallet_manager_arc();
    let wm = wm.read().await;
    wm.get_wallet_info(&id.0)
        .is_some_and(|info| info.identity_manager.identity_scan_is_incomplete(&id.0))
}

/// The identity indexes scans of `id` left unanswered, ascending.
pub(super) async fn open_indexes(manager: &Manager, id: WalletId) -> Vec<u32> {
    let wm = manager.wallet_manager_arc();
    let wm = wm.read().await;
    wm.get_wallet_info(&id.0)
        .and_then(|info| info.identity_manager.identity_scan_state(&id.0))
        .map(|state| state.failed_indices.clone())
        .unwrap_or_default()
}

/// The ids of the wallet's identities.
pub(super) async fn wallet_identities(manager: &Manager, id: WalletId) -> Vec<Identifier> {
    let wm = manager.wallet_manager_arc();
    let wm = wm.read().await;
    wm.get_wallet_info(&id.0)
        .map(|info| info.identity_manager.wallet_identity_ids(&id.0))
        .unwrap_or_default()
}
