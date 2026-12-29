//! The changeset tap (DASHPAY §2.7, §3.5; ROADMAP E0-06). Every changeset
//! the library stores goes through [`crate::store::WalletStore`], which hands
//! it here once the SQLite persister has accepted it: it becomes debounced
//! `EngineEvent::Platform` signals and `dp_events` journal rows.
//!
//! - Signals go through the event pump's `Platform` domain (≤ 4 Hz per
//!   domain, trailing edge kept). Hosts re-query; rows are never pushed.
//! - Journal writes are `INSERT OR IGNORE` on (identity, kind, contact, ref),
//!   so the library's whole-snapshot changesets, seen again and again, add
//!   each event once. Contact events are once per relationship: a rotated
//!   request (new `$createdAt`) is not news.
//! - Catch-up silence (DEC-114, DEC-125, DEC-135, DEC-139). Each wallet has
//!   one boundary ([`CATCH_UP_BEFORE_KEY`], persisted), which every recovery
//!   phase start raises to `max(boundary, now)` in one atomic upsert
//!   ([`ChangesetTap::advance_catch_up`]): a discovery, a names pass, a
//!   restore's bring-up, and the bring-up after a discovery stored
//!   identities. A plain warm start never moves it. An event whose authoritative time
//!   predates the boundary is stored read: a request's `$createdAt`, a
//!   payment's confirmed block time, a name's marketplace row time, the last
//!   two read from the persister ([`Times`]). Local fetch or observation
//!   times are never ages. Everything else is news, except a username with no
//!   authoritative time once the wallet has a boundary (every wallet after its
//!   first bring-up here): stored read, whether a restore listed it or the
//!   wallet registered it (the registration says so itself). Another old
//!   event with no authoritative time may show unread once (declared
//!   residual, cosmetic).
//! - Trust is not the tap's: provenance is positive (DEC-125,
//!   `super::provenance`), so nothing here has to be written for a fetched
//!   entity to count as unverified.
//! - A refused changeset leaves no event. The journal is display data: a
//!   failure to write it is logged, never returned to the library.
//! - The bell (DP2-05). Rows this tap adds signal `Platform{Events}`, and
//!   those it adds unread and that notify (`notifications::notifies`) are
//!   the identity's `EngineEvent::DashPayNews`, on the same clock: news
//!   comes only from rows a write actually inserted, so a replay, a
//!   restart, a second path to the same request or a `.dwbackup` import
//!   never announces a row twice, and catch-up rows (stored read) never.
//!   The tap also keeps the unread counts `unread_count` answers from.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use dashcore::{OutPoint, Txid};
use dpp::platform_value::string_encoding::Encoding;
use dpp::prelude::Identifier;
use dpp::util::strings::convert_to_homograph_safe_chars;
use dw_appdb::{AppDb, JournalEntry};
use key_wallet::account::AccountType;
use platform_wallet::changeset::{
    Merge, PendingContactCryptoKind, PlatformWalletChangeSet, PlatformWalletPersistence,
};
use platform_wallet::wallet::identity::{PaymentDirection, PaymentStatus};
use platform_wallet::{ContactRequest, DpnsNameInfo};

use super::lease::{FundingKey, LeaseTable, StoredLock};
use super::notifications::{DashPayEvent, EventKind, notifies};
use super::runtime::guard;
use crate::events::{SessionHub, unix_now};
use crate::{NetworkSession, PlatformChange, WalletId};

/// The wallet's local setting (not exported to a `.dwbackup`): when this
/// installation first brought the wallet up, UNIX seconds. What happened
/// before is catch-up.
pub(crate) const CATCH_UP_BEFORE_KEY: &str = "dashpay.catch_up_before";

/// The `dp_events.kind` text: `EventKind`'s serde name.
pub(crate) fn kind_name(kind: EventKind) -> &'static str {
    match kind {
        EventKind::UsernameRegistered => "username_registered",
        EventKind::ContestWon => "contest_won",
        EventKind::ContestLost => "contest_lost",
        EventKind::ContestLocked => "contest_locked",
        EventKind::RequestReceived => "request_received",
        EventKind::RequestAccepted => "request_accepted",
        EventKind::ContactEstablished => "contact_established",
        EventKind::PaymentReceived => "payment_received",
    }
}

/// The `EventKind` of a `dp_events.kind` text (its serde name, as
/// [`kind_name`]); `None` for one this build does not know.
pub(crate) fn kind_of(name: &str) -> Option<EventKind> {
    use serde::de::{Deserialize, IntoDeserializer, value::Error};
    EventKind::deserialize(IntoDeserializer::<Error>::into_deserializer(name)).ok()
}

/// A journal row as the facade shows it; `None` for a kind this build does
/// not know.
pub(crate) fn event_of(row: &dw_appdb::JournalRow) -> Option<DashPayEvent> {
    Some(DashPayEvent::journaled(
        u64::try_from(row.id).ok()?,
        kind_of(&row.kind)?,
        &row.contact,
        &row.reference,
        row.at,
        row.read_at,
    ))
}

/// Kinds whose row for the same contact makes an event no news: one
/// "sent you a request" per contact and none once established, one
/// "accepted" or "is now your contact" per relationship.
fn exclusive_with(kind: EventKind) -> &'static [&'static str] {
    const ESTABLISHED: &[&str] = &["request_accepted", "contact_established"];
    const ANY_CONTACT: &[&str] = &[
        "request_received",
        "request_accepted",
        "contact_established",
    ];
    match kind {
        EventKind::RequestReceived => ANY_CONTACT,
        EventKind::RequestAccepted | EventKind::ContactEstablished => ESTABLISHED,
        _ => &[],
    }
}

/// The journal `ref` of a name event: the label, then after `@` what tells
/// two holdings of it apart, so a name that leaves and comes back is a new
/// event (DPNS labels have no `@`): when it was acquired (ms) for
/// `UsernameRegistered`, the contest's end for the contest kinds. DP1-04
/// writes contest outcomes with the same text.
pub(crate) fn name_ref(label: &str, stamp: Option<u64>) -> String {
    match stamp {
        Some(stamp) => format!("{label}@{stamp}"),
        None => label.to_string(),
    }
}

/// The journal `ref` of a request event: the request's `$createdAt` (ms),
/// which names it among the contact's requests (the library's
/// `ContactRequest` carries no document id).
pub(super) fn request_ref(request: &ContactRequest) -> String {
    request.created_at.to_string()
}

fn b58(id: &Identifier) -> String {
    id.to_string(Encoding::Base58)
}

/// How old what an event reports is, for catch-up (DEC-114).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Age {
    /// The source's authoritative time, UNIX ms.
    At(u64),
    /// No authoritative time: news, except a username once the wallet has a
    /// boundary (`journal`).
    Unknown,
    /// The companion of an event that notifies (a won contest's username):
    /// stored read whatever its time.
    Shadowed,
}

/// Where the tap reads authoritative times (DEC-114): the persister, which
/// has accepted the changeset by the time the tap records it.
pub(crate) trait Times {
    /// The block time (s) of the wallet's confirmed transaction.
    fn block_time(&self, wallet: WalletId, txid: &Txid) -> Option<u32>;
    /// When the identity acquired the name on Platform (ms): its marketplace
    /// row's transfer, else creation time.
    fn name_time(&self, wallet: WalletId, identity: &Identifier, normalized: &str) -> Option<u64>;
}

impl<P: PlatformWalletPersistence + ?Sized> Times for P {
    fn block_time(&self, wallet: WalletId, txid: &Txid) -> Option<u32> {
        match self.get_core_tx_record(wallet.0, txid) {
            Ok(record) => Some(record?.context.block_info()?.timestamp()),
            Err(e) => {
                tracing::warn!(wallet_id = %wallet, error = %e, "could not read a transaction's time");
                None
            }
        }
    }

    fn name_time(&self, wallet: WalletId, identity: &Identifier, normalized: &str) -> Option<u64> {
        match self.get_dpns_name_state(wallet.0, identity, normalized) {
            Ok(row) => row.and_then(|r| r.transferred_at_ms.or(r.created_at_ms)),
            Err(e) => {
                tracing::warn!(wallet_id = %wallet, error = %e, "could not read a name's time");
                None
            }
        }
    }
}

/// One journal event before its read state is known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Event {
    pub(crate) identity: String,
    pub(crate) kind: EventKind,
    pub(crate) contact: String,
    pub(crate) reference: String,
    pub(crate) age: Age,
}

/// What a changeset means for DashPay, before the lookups that finish it
/// (the registration a lock funds, the contests being watched, transaction
/// times).
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Classified {
    changes: BTreeSet<PlatformChange>,
    /// Tracked asset locks touched: each signals its registration.
    locks: BTreeSet<OutPoint>,
    /// The tracked rows stored, of any status (their txids and funding
    /// keys): a funding call's coin fence is released by its own (E0-04
    /// §2a.6).
    tracked: Vec<(Txid, FundingKey)>,
    /// The same rows' transactions, each with whether its row is `Built`,
    /// for the provenance check before the persister takes them (§2a.6,
    /// §2a.7).
    lock_txs: Vec<(dashcore::Transaction, bool)>,
    /// Registration locks of account 0 written, as the registration
    /// ledger reads them (DP1-02 §6).
    registration_locks: Vec<super::registration_flow::LockInfo>,
    /// Contact and payment events.
    events: Vec<Event>,
    /// The DPNS names of the wallet's own identities, by identity.
    names: BTreeMap<Identifier, Vec<DpnsNameInfo>>,
    /// A contact profile the library checked since the engine expired it
    /// (DP4-01 D12): a pass fetched contact profiles.
    contact_profiles_checked: bool,
    /// A contact's account build was queued (`RegisterReceiving`,
    /// `RegisterExternal`): drained at once while the vault is unlocked.
    contact_accounts_queued: bool,
}

impl Classified {
    /// The tracked rows stored (tests).
    #[cfg(test)]
    pub(crate) fn tracked(&self) -> &[(Txid, FundingKey)] {
        &self.tracked
    }
}

/// Classifies a changeset by the §3.5 table. `None` when it touches nothing
/// DashPay (Core-only changesets, the common case).
pub(crate) fn classify(cs: &PlatformWalletChangeSet) -> Option<Classified> {
    let mut c = Classified::default();

    // `identities`: Identities; username registered, contest outcome.
    if let Some(ids) = cs.identities.as_ref().filter(|i| !i.is_empty()) {
        c.changes.insert(PlatformChange::Identities);
        for (id, entry) in &ids.identities {
            // Names of identities the wallet only watches are not news.
            if entry.identity_index.is_some() && !entry.dpns_names.is_empty() {
                c.names.insert(*id, entry.dpns_names.clone());
            }
        }
        c.contact_profiles_checked = (ids.identities.values())
            .flat_map(|e| e.contact_profiles.values())
            .any(|p| p.checked_at_ms != 0);
    }
    // Keys and profiles are identity data too.
    if cs.identity_keys.as_ref().is_some_and(|k| !k.is_empty())
        || cs.dashpay_profiles.as_ref().is_some_and(|p| !p.is_empty())
    {
        c.changes.insert(PlatformChange::Identities);
    }

    // `contacts`: received, established, and the local edits (alias, note,
    // hidden ride `established`; ignored senders their own sets).
    if let Some(contacts) = cs.contacts.as_ref().filter(|c| !c.is_empty()) {
        let owners: BTreeSet<Identifier> = (contacts.sent_requests.keys().map(|k| k.owner_id))
            .chain(contacts.removed_sent.iter().map(|k| k.owner_id))
            .chain(contacts.incoming_requests.keys().map(|k| k.owner_id))
            .chain(contacts.removed_incoming.iter().map(|k| k.owner_id))
            .chain(contacts.established.keys().map(|k| k.owner_id))
            .chain((contacts.ignored.iter().chain(&contacts.unignored)).map(|(owner, _)| *owner))
            .collect();
        c.changes.extend(
            owners
                .iter()
                .map(|o| PlatformChange::Contacts { identity: b58(o) }),
        );
        for (key, entry) in &contacts.incoming_requests {
            c.events.push(Event {
                identity: b58(&key.owner_id),
                kind: EventKind::RequestReceived,
                contact: b58(&key.sender_id),
                reference: request_ref(&entry.request),
                age: Age::At(entry.request.created_at),
            });
        }
        for (key, contact) in &contacts.established {
            let (outgoing, incoming) = (&contact.outgoing_request, &contact.incoming_request);
            // Ours came first: they accepted it. Theirs came first: we did.
            let kind = if outgoing.created_at < incoming.created_at {
                EventKind::RequestAccepted
            } else {
                EventKind::ContactEstablished
            };
            c.events.push(Event {
                identity: b58(&key.owner_id),
                kind,
                contact: b58(&key.recipient_id),
                reference: request_ref(incoming),
                // When the relationship was made: the later request.
                age: Age::At(outgoing.created_at.max(incoming.created_at)),
            });
        }
    }

    // `asset_locks`: the registration the lock funds.
    if let Some(locks) = cs.asset_locks.as_ref().filter(|l| !l.is_empty()) {
        c.locks.extend(locks.asset_locks.keys().copied());
        c.locks.extend(locks.removed.iter().copied());
        // Any status: the persister may fold a lock's `Built` into a later
        // status before it stores the changeset.
        c.tracked.extend(locks.asset_locks.values().map(|e| {
            let key = FundingKey {
                funding_type: e.funding_type,
                identity_index: e.identity_index,
                account: e.account_index,
            };
            (e.out_point.txid, key)
        }));
        c.lock_txs.extend(locks.asset_locks.values().map(|e| {
            let built = matches!(e.status, platform_wallet::AssetLockStatus::Built);
            (e.transaction.clone(), built)
        }));
        c.registration_locks.extend(
            locks
                .asset_locks
                .values()
                .filter(|e| {
                    e.funding_type == platform_wallet::AssetLockFundingType::IdentityRegistration
                        && e.account_index == 0
                })
                .map(|e| super::registration_flow::LockInfo {
                    outpoint: e.out_point,
                    registration: true,
                    identity_index: e.identity_index,
                    account: e.account_index,
                    amount: e.amount_duffs,
                    status: super::registration_flow::lock_status(&e.status),
                }),
        );
    }

    // `dashpay_payments_overlay`: every payment write rides it (the library
    // funnels them through one method), received ones are journaled.
    if let Some(overlay) = &cs.dashpay_payments_overlay {
        for (identity, payments) in overlay.iter().filter(|(_, p)| !p.is_empty()) {
            let identity = b58(identity);
            c.changes.insert(PlatformChange::Payments {
                identity: identity.clone(),
            });
            for (txid, payment) in payments {
                if payment.direction == PaymentDirection::Received
                    && payment.status != PaymentStatus::Failed
                {
                    c.events.push(Event {
                        identity: identity.clone(),
                        kind: EventKind::PaymentReceived,
                        contact: b58(&payment.counterparty_id),
                        reference: txid.clone(),
                        age: Age::Unknown,
                    });
                }
            }
        }
    }

    // `account_registrations`: contact accounts.
    for entry in &cs.account_registrations {
        if let AccountType::DashpayReceivingFunds {
            user_identity_id, ..
        }
        | AccountType::DashpayExternalAccount {
            user_identity_id, ..
        } = entry.account_type
        {
            c.changes.insert(PlatformChange::Contacts {
                identity: b58(&Identifier::from(user_identity_id)),
            });
        }
    }

    // `pending_contact_crypto_*`: the unlock-to-finish work that builds a
    // contact's accounts or accepts its request moves the setup count and
    // the channel (DP2-01). Not news; `ContactInfoDecrypt` changes neither.
    let setup =
        |kind: PendingContactCryptoKind| kind != PendingContactCryptoKind::ContactInfoDecrypt;
    c.contact_accounts_queued = (cs.pending_contact_crypto_added.iter()).any(|p| {
        matches!(
            p.op.kind(),
            PendingContactCryptoKind::RegisterReceiving
                | PendingContactCryptoKind::RegisterExternal
        )
    });
    let queued = (cs.pending_contact_crypto_added.iter())
        .filter(|p| setup(p.op.kind()))
        .map(|p| p.owner_identity_id);
    let dequeued = (cs.pending_contact_crypto_cleared.iter())
        .filter(|k| setup(k.kind))
        .map(|k| k.owner_identity_id);
    c.changes.extend(
        (queued.chain(dequeued).collect::<BTreeSet<_>>().iter())
            .map(|o| PlatformChange::Contacts { identity: b58(o) }),
    );

    // `dpns_name_states`: Names.
    if cs.dpns_name_states.as_ref().is_some_and(|s| !s.is_empty()) {
        c.changes.insert(PlatformChange::Names);
    }

    (!c.changes.is_empty() || !c.locks.is_empty()).then_some(c)
}

/// A wallet's unread journal rows in memory.
enum Unread {
    /// Its first count, queued as number `.0`, has not landed: 0 for now.
    Counting(u64),
    /// Per identity, as the last [`ChangesetTap::refresh_unread`] counted
    /// them.
    Counted(HashMap<String, u32>),
}

/// The session's changeset tap: where classified changesets go.
pub(crate) struct ChangesetTap {
    hub: Arc<SessionHub>,
    appdb: Arc<AppDb>,
    /// [`CATCH_UP_BEFORE_KEY`] per wallet, UNIX seconds, once known.
    catch_up_before: Mutex<HashMap<WalletId, u64>>,
    /// The lease table Mode B's statuses are derived in (E0-04 §2a.5, H15):
    /// every `asset_locks` changeset requests a refresh of its wallet, and
    /// so does a Core changeset of a wallet awaiting a self-spend's
    /// ChainLock.
    locks_changed: OnceLock<Weak<LeaseTable>>,
    /// Told when a registration reached `FundingSent` here (DP1-02: the
    /// automatic backup of §3.4 Restore rule 4). Set once the session
    /// exists.
    pub(crate) on_funded: OnceLock<Box<dyn Fn(WalletId, i64) + Send + Sync>>,
    /// Told when a pass fetched contact profiles (DP4-01 D12), so the
    /// session expires them again. Set once the session exists.
    pub(crate) on_contact_profiles: OnceLock<Box<dyn Fn(WalletId) + Send + Sync>>,
    /// Told when a changeset queued a contact's account build, so the
    /// session drains it while unlocked. Set once the session exists.
    pub(crate) on_contact_accounts_queued: OnceLock<Box<dyn Fn(WalletId) + Send + Sync>>,
    /// The session's registration flows, whose actors write a tracked
    /// lock's outpoint (DEC-173). Set once the session exists.
    pub(crate) registrations: OnceLock<Arc<super::registration_flow::Flows>>,
    /// Unread journal rows per wallet (DP2-05); a wallet is absent until
    /// its first count is queued.
    unread: Mutex<HashMap<WalletId, Unread>>,
    /// Tells apart the first counts [`Self::load_unread`] queues.
    counts_queued: AtomicU64,
    /// Orders [`Self::refresh_unread`]: every write is followed by a
    /// refresh, so the last to run counts every write before it.
    refreshing: Mutex<()>,
    /// Bumped by [`Self::forget`]: a write or count begun before a wallet
    /// was removed (or a restore of it rolled back) leaves no rows, no news
    /// and no count behind, though the wallet was imported again since.
    /// Taken before `unread` and the pump, and with app.sqlite held (a
    /// journal write's check, [`AppDb::record_events_if`]).
    epochs: Mutex<HashMap<WalletId, u64>>,
    /// Tests: holds the next journal write before it runs.
    #[cfg(test)]
    pub(crate) pause_journal: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// Tests: holds the next store call between the library's commit and
    /// its record ([`Self::hold_record`]).
    #[cfg(test)]
    pub(crate) pause_record: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// Tests: holds the next count scheduled off the caller's thread.
    #[cfg(test)]
    pub(crate) pause_count: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// Tests: counts fail while set.
    #[cfg(test)]
    pub(crate) fail_count: std::sync::atomic::AtomicBool,
}

impl ChangesetTap {
    pub(crate) fn new(hub: Arc<SessionHub>, appdb: Arc<AppDb>) -> Self {
        Self {
            hub,
            appdb,
            catch_up_before: Mutex::new(HashMap::new()),
            locks_changed: OnceLock::new(),
            on_funded: OnceLock::new(),
            on_contact_profiles: OnceLock::new(),
            on_contact_accounts_queued: OnceLock::new(),
            registrations: OnceLock::new(),
            unread: Mutex::new(HashMap::new()),
            counts_queued: AtomicU64::new(0),
            refreshing: Mutex::new(()),
            epochs: Mutex::new(HashMap::new()),
            #[cfg(test)]
            pause_journal: Mutex::new(None),
            #[cfg(test)]
            pause_record: Mutex::new(None),
            #[cfg(test)]
            pause_count: Mutex::new(None),
            #[cfg(test)]
            fail_count: std::sync::atomic::AtomicBool::new(false),
        }
    }

    /// The lease table [`Self::watch_locks`] was given, if it still lives.
    fn table(&self) -> Option<Arc<LeaseTable>> {
        self.locks_changed.get().and_then(Weak::upgrade)
    }

    /// Has every tracked asset-lock change of a wallet refresh `table`'s
    /// Mode B snapshot of it (once).
    pub(crate) fn watch_locks(&self, table: &Arc<LeaseTable>) {
        let _ = self.locks_changed.set(Arc::downgrade(table));
    }

    /// The persister is about to take a changeset of `id`: the asset locks
    /// in it that a running funding call signed are recorded as its step's
    /// own first (§2a.6, [`LeaseTable::record_signed_locks`]). Blocking:
    /// the library's store call waits for it, and broadcasts a `Built`
    /// lock only after. The check (a sighash and a signature verified per
    /// input) runs only while a funding call of `id` runs or after one
    /// that released a signature ended: no other lock can carry a call's
    /// signature. An asset-lock changeset with no lock transaction (a
    /// removal) is checked too (review P2b r7): a running call's released
    /// signatures must be covered by then.
    pub(crate) fn note_signed(&self, id: WalletId, c: &Classified) {
        if !c.locks.is_empty()
            && let Some(table) = self.table()
            && table.funding_signatures_out(id)
        {
            let locks: Vec<StoredLock> = (c.lock_txs.iter())
                .map(|(tx, built)| StoredLock {
                    built: *built,
                    ..StoredLock::of(tx)
                })
                .collect();
            table.record_signed_locks(id, &locks);
        }
    }

    /// A Core changeset of `id` was stored: it may carry the ChainLock of
    /// one of Repair's self-spends (§2a.5 row 1), so a wallet awaiting one
    /// is refreshed. Spawned: this runs inside the library's store call.
    pub(crate) fn core_changed(&self, id: WalletId) {
        if let Some(table) = self.table()
            && table.awaits_self_spend_lock(id)
        {
            table.request_refresh(id);
        }
    }

    /// The wallet's [`CATCH_UP_BEFORE_KEY`], from the cache or the database;
    /// `None` when unknown (logged when it could not be read).
    pub(super) fn catch_up_before(&self, id: WalletId) -> Option<u64> {
        self.load_catch_up_before(id).unwrap_or_else(|e| {
            tracing::warn!(wallet_id = %id, error = %e, "could not read the catch-up time");
            None
        })
    }

    /// `Ok(None)` only when nothing is on file.
    fn load_catch_up_before(&self, id: WalletId) -> Result<Option<u64>, String> {
        if let Some(at) = guard(&self.catch_up_before).get(&id) {
            return Ok(Some(*at));
        }
        let scope = dw_appdb::local_scope(&id.to_string());
        let Some(text) = (self.appdb)
            .setting(&scope, CATCH_UP_BEFORE_KEY)
            .map_err(|e| e.to_string())?
        else {
            return Ok(None);
        };
        let at: u64 = text.parse().map_err(|_| format!("not a time: {text:?}"))?;
        Ok(Some(self.remember(id, at)))
    }

    /// Caches `at` as `id`'s boundary unless a later one is cached (a read
    /// or a write that finishes after a newer one); the cached value.
    pub(super) fn remember(&self, id: WalletId, at: u64) -> u64 {
        let mut cache = guard(&self.catch_up_before);
        let cached = cache.entry(id).or_insert(at);
        *cached = (*cached).max(at);
        *cached
    }

    /// A recovery phase of `id` starts: its catch-up boundary becomes
    /// `max(boundary, now)`, so it never moves back. Whether a boundary at
    /// least now is on file afterwards. Blocking (app.sqlite).
    pub(crate) fn advance_catch_up(&self, id: WalletId) -> bool {
        self.move_boundary(id, false)
    }

    /// The first bring-up of `id` in this installation: the boundary starts
    /// there, so what happened before is catch-up (an upgrade's first pass
    /// replays old contacts). Kept when on file. Blocking (app.sqlite).
    pub(crate) fn note_first_bring_up(&self, id: WalletId) {
        self.move_boundary(id, true);
    }

    fn move_boundary(&self, id: WalletId, first_only: bool) -> bool {
        self.move_boundary_to(id, unix_now(), first_only)
    }

    /// Raises the boundary to `at` (DEC-135): one upsert computes
    /// `max(stored, at)` (with `first_only`, keeps any stored value) and the
    /// cache takes what it returns, so overlapping phase starts cannot lower
    /// it. A stored value that is not a time is left alone (more news, never
    /// less). Whether a time is on file afterwards (`false`: not stored, or
    /// not a time).
    pub(super) fn move_boundary_to(&self, id: WalletId, at: u64, first_only: bool) -> bool {
        let scope = dw_appdb::local_scope(&id.to_string());
        match self
            .appdb
            .raise_setting(&scope, CATCH_UP_BEFORE_KEY, at, first_only)
        {
            Ok(stored) => match stored.parse() {
                Ok(stored) => {
                    self.remember(id, stored);
                    true
                }
                Err(_) => {
                    tracing::warn!(wallet_id = %id, value = %stored, "the catch-up time on file is not a time");
                    false
                }
            },
            Err(e) => {
                tracing::warn!(wallet_id = %id, error = %e, "could not store the catch-up time");
                false
            }
        }
    }

    /// Forgets a removed wallet's cached boundary (the same seed imported
    /// again starts from what is on file: nothing, after removal), its
    /// unread counts and the news not delivered yet.
    pub(crate) fn forget(&self, id: &WalletId) {
        let mut epochs = guard(&self.epochs);
        *epochs.entry(*id).or_default() += 1;
        guard(&self.catch_up_before).remove(id);
        guard(&self.unread).remove(id);
        self.hub.pump.forget_news(id);
    }

    /// Tests: holds the store call here while `pause_record` is set.
    #[cfg(test)]
    pub(crate) fn hold_record(&self) {
        // Taken first: the store calls the hold lets through (the
        // reimport's) take this lock too.
        let pause = guard(&self.pause_record).take();
        if let Some(pause) = pause {
            pause.hold();
        }
    }

    /// The wallet's epoch: [`Self::forget`] moves it on.
    pub(crate) fn epoch(&self, id: WalletId) -> u64 {
        guard(&self.epochs).get(&id).copied().unwrap_or_default()
    }

    /// The identity's unread count; `None` until the wallet's first count
    /// is queued, 0 until it lands.
    pub(crate) fn unread(&self, id: WalletId, identity: &str) -> Option<u32> {
        match guard(&self.unread).get(&id)? {
            Unread::Counting(_) => Some(0),
            Unread::Counted(counts) => Some(counts.get(identity).copied().unwrap_or(0)),
        }
    }

    /// Counts the wallet's unread rows again; the identities whose count
    /// moved. For work begun at the wallet's `epoch`: nothing once `forget`
    /// ran since. Blocking (app.sqlite).
    pub(crate) fn refresh_unread(
        &self,
        id: WalletId,
        epoch: u64,
    ) -> dw_appdb::Result<BTreeSet<String>> {
        let _order = guard(&self.refreshing);
        #[cfg(test)]
        if self.fail_count.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(dw_appdb::AppDbError::Corrupt(
                "test: the count fails".into(),
            ));
        }
        let counts: HashMap<String, u32> = (self.appdb.unread_counts(&id.to_string())?)
            .into_iter()
            .collect();
        let epochs = guard(&self.epochs);
        if epochs.get(&id).copied().unwrap_or_default() != epoch {
            return Ok(BTreeSet::new());
        }
        let old = match guard(&self.unread).insert(id, Unread::Counted(counts.clone())) {
            Some(Unread::Counted(old)) => old,
            _ => HashMap::new(),
        };
        drop(epochs);
        Ok((old.keys().chain(counts.keys()))
            .filter(|i| old.get(*i) != counts.get(*i))
            .cloned()
            .collect())
    }

    /// The wallet's first count, off the caller's thread: an identity whose
    /// count is not 0 signals `Platform{Events}` (until then `unread_count`
    /// answers 0). Started once per wallet: [`Unread::Counting`] stands in
    /// until a count lands, and goes again if this count fails while it
    /// still stands in, for the next call to retry. Both for the wallet as
    /// it is now: after a `forget` the count puts nothing back and its
    /// failure clears nothing. Only while the wallet is still at `epoch`,
    /// the caller's as it checked the wallet: a removal since then queues
    /// nothing.
    pub(crate) fn load_unread(
        self: &Arc<Self>,
        id: WalletId,
        epoch: u64,
        rt: &tokio::runtime::Handle,
    ) {
        let queued = {
            let epochs = guard(&self.epochs);
            let mut unread = guard(&self.unread);
            let now = epochs.get(&id).copied().unwrap_or_default();
            (now == epoch && !unread.contains_key(&id)).then(|| {
                let number = self.counts_queued.fetch_add(1, Ordering::Relaxed);
                unread.insert(id, Unread::Counting(number));
                number
            })
        };
        if let Some(number) = queued {
            self.count_later(id, epoch, number, rt);
        }
    }

    /// [`Self::unread_moved_since`] `epoch` on the blocking pool; a failed
    /// count takes out its own stand-in (`number`), never a count that
    /// landed meanwhile (a journal write's, say) nor a later stand-in.
    fn count_later(
        self: &Arc<Self>,
        id: WalletId,
        epoch: u64,
        number: u64,
        rt: &tokio::runtime::Handle,
    ) {
        let tap = Arc::clone(self);
        #[cfg(test)]
        let pause = guard(&self.pause_count).take();
        rt.spawn_blocking(move || {
            let count = || tap.unread_moved_since(id, epoch);
            #[cfg(test)]
            let count = || match pause {
                Some(pause) => pause.hold_then(count),
                None => count(),
            };
            if !count() {
                let mut unread = guard(&tap.unread);
                if matches!(unread.get(&id), Some(Unread::Counting(n)) if *n == number) {
                    unread.remove(&id);
                }
            }
        });
    }

    /// [`Self::refresh_unread`] now, signalling `Platform{Events}` for each
    /// identity whose count moved; a failure is logged. Whether it counted.
    pub(crate) fn unread_moved(&self, id: WalletId) -> bool {
        self.unread_moved_since(id, self.epoch(id))
    }

    fn unread_moved_since(&self, id: WalletId, epoch: u64) -> bool {
        let Some(moved) = self.recount(id, epoch) else {
            return false;
        };
        if !moved.is_empty() {
            self.hub.pump.mark_platform(id, moved);
        }
        true
    }

    /// [`Self::refresh_unread`], a failure logged: the `Platform{Events}`
    /// of the identities whose count moved.
    fn recount(&self, id: WalletId, epoch: u64) -> Option<BTreeSet<PlatformChange>> {
        let moved = (self.refresh_unread(id, epoch)).inspect_err(|e| {
            tracing::warn!(wallet_id = %id, error = %e, "could not count the unread DashPay events")
        });
        let events = |identity| PlatformChange::Events { identity };
        Some(moved.ok()?.into_iter().map(events).collect())
    }

    /// Marks the identity's unread rows up to `up_to` read (with `contact`,
    /// only that contact's), recounts and signals `Platform{Events}` when a
    /// row changed. How many changed. Blocking (app.sqlite).
    pub(crate) fn mark_read(
        &self,
        id: WalletId,
        identity: &str,
        up_to: u64,
        contact: Option<&str>,
    ) -> dw_appdb::Result<usize> {
        let up_to = i64::try_from(up_to).unwrap_or(i64::MAX);
        let epoch = self.epoch(id);
        let changed =
            (self.appdb).mark_events_read(&id.to_string(), identity, up_to, contact, unix_now())?;
        if changed > 0 {
            self.unread_moved_since(id, epoch);
            self.hub.pump.mark_platform(
                id,
                [PlatformChange::Events {
                    identity: identity.to_owned(),
                }],
            );
        }
        Ok(changed)
    }

    /// Finishes and records a changeset the persister accepted, reading
    /// authoritative times from `times`. `epoch` is the wallet's as the
    /// store call began ([`Self::epoch`]): its journal rows are written
    /// only while the wallet is still at it.
    pub(crate) fn record(&self, id: WalletId, epoch: u64, mut c: Classified, times: &dyn Times) {
        let wallet = id.to_string();
        if c.contact_profiles_checked
            && let Some(expire) = self.on_contact_profiles.get()
        {
            expire(id);
        }
        if c.contact_accounts_queued
            && let Some(queued) = self.on_contact_accounts_queued.get()
        {
            queued(id);
        }
        let mut changes = std::mem::take(&mut c.changes);
        // Before the library broadcasts a registration's lock, its
        // outpoint goes to the flow's row (§3.4 Restore rule 3).
        let locks = std::mem::take(&mut c.registration_locks);
        // The lease table holds the signed-lock provenance the tap gives a
        // lock by; without it the lock is left to the funding call and
        // "Finish transfers" (fail closed).
        match (self.registrations.get(), self.table()) {
            (Some(flows), Some(leases)) => {
                for lock in locks {
                    let tracked = super::registration_flow::lock_tracked(
                        flows,
                        &self.appdb,
                        &leases,
                        id,
                        lock,
                    );
                    match tracked {
                        Ok(Some(draft)) => {
                            if let Some(funded) = self.on_funded.get() {
                                funded(id, draft);
                            }
                        }
                        Ok(None) => {}
                        Err(e) => {
                            tracing::warn!(wallet_id = %id, error = %e, "could not record a registration's lock")
                        }
                    }
                }
            }
            _ if !locks.is_empty() => {
                tracing::warn!(wallet_id = %id, "a registration lock was tracked before the session's flows")
            }
            _ => {}
        }
        if !c.locks.is_empty()
            && let Some(table) = self.table()
        {
            // A funding call's coin fence: one J step, no await.
            table.note_tracked(id, &c.tracked);
            // Spawned: this runs inside the library's store call.
            table.request_refresh(id);
        }
        for outpoint in &c.locks {
            let draft = self
                .appdb
                .registration_for_lock(&wallet, &outpoint.to_string())
                .unwrap_or_else(|e| {
                    tracing::warn!(wallet_id = %id, error = %e, "could not read the registrations");
                    None
                });
            changes.insert(PlatformChange::Registration {
                draft: draft.map(|d| d.to_string()),
            });
        }

        let mut events = std::mem::take(&mut c.events);
        for e in events
            .iter_mut()
            .filter(|e| e.kind == EventKind::PaymentReceived)
        {
            // The confirmed transaction's block time.
            let block = Txid::from_str(&e.reference)
                .ok()
                .and_then(|txid| times.block_time(id, &txid));
            e.age = block.map_or(Age::Unknown, |s| Age::At(u64::from(s) * 1000));
        }
        events.extend(self.name_events(id, std::mem::take(&mut c.names), times));

        self.journal(id, epoch, events, &mut changes);
        if !changes.is_empty() {
            self.hub.pump.mark_platform(id, changes);
        }
    }

    /// Journals `events` (catch-up by their age): once the write is done,
    /// `changes`, the feed signals of the rows it wrote and the counts it
    /// moved go out in one mark, then their news is queued. The one
    /// writer of `dp_events` rows that can be news: DP1-04's contest
    /// outcomes come through here. For the wallet at `epoch`: once `forget`
    /// moved it on (a removal, a rollback), nothing is written, even into
    /// the same wallet imported again, and nothing is news. `false` when
    /// the write failed (logged).
    pub(crate) fn journal(
        &self,
        id: WalletId,
        epoch: u64,
        events: Vec<Event>,
        changes: &mut BTreeSet<PlatformChange>,
    ) -> bool {
        let wallet = id.to_string();
        let now = unix_now();
        let before_ms = (!events.is_empty())
            .then(|| self.catch_up_before(id))
            .flatten()
            .map(|s| s.saturating_mul(1000));
        let history = |kind: EventKind, age: Age| match age {
            Age::At(at) => before_ms.is_some_and(|before| at < before),
            Age::Shadowed => true,
            // A username with no time of its own is never news once the wallet has a boundary
            // (set at its first bring-up here): a restore's old names (every names pass raises
            // the boundary to its start) and the wallet's own registration, which its flow and
            // the profile already announce. Closes DEC-114 (4)'s residual.
            Age::Unknown => kind == EventKind::UsernameRegistered && before_ms.is_some(),
        };
        let kinds: Vec<EventKind> = events.iter().map(|e| e.kind).collect();
        let entries: Vec<JournalEntry> = events
            .into_iter()
            .map(|e| JournalEntry {
                read_at: history(e.kind, e.age).then_some(now),
                // The event's own time where its source says, else the write's.
                at: match e.age {
                    Age::At(ms) => Some(ms / 1000),
                    Age::Unknown | Age::Shadowed => None,
                },
                identity: e.identity,
                kind: kind_name(e.kind),
                contact: e.contact,
                reference: e.reference,
                unless_any: exclusive_with(e.kind),
            })
            .collect();

        if !entries.is_empty() {
            // Checked with app.sqlite held: a removal's `forget` comes
            // after its delete (done or failed) and before a readmission, so
            // a write that loses to it writes nothing.
            let admit = || self.epoch(id) == epoch;
            let write = || (self.appdb).record_events_if(&wallet, &entries, now, admit);
            #[cfg(test)]
            let write = || {
                // Taken first: other writes go on while this one is held.
                let pause = guard(&self.pause_journal).take();
                match pause {
                    Some(pause) => pause.hold_then(write),
                    None => write(),
                }
            };
            match write() {
                Ok(added) => {
                    let (news, unread) = self.added(&entries, &kinds, &added, now, changes);
                    // With the write's own signals, in one mark: the host
                    // sees the count move with the rows that moved it.
                    if unread && let Some(moved) = self.recount(id, epoch) {
                        changes.extend(moved);
                    }
                    self.hub.pump.mark_platform(id, std::mem::take(changes));
                    // Under the lock `forget` takes: none for a wallet
                    // removed since the write began.
                    let epochs = guard(&self.epochs);
                    if epochs.get(&id).copied().unwrap_or_default() == epoch {
                        for (identity, events) in news {
                            self.hub.pump.mark_news(id, &identity, events);
                        }
                    }
                }
                Err(e) => {
                    tracing::warn!(wallet_id = %id, error = %e, "could not write the DashPay journal");
                    return false;
                }
            }
        }
        true
    }

    /// The rows a write added: each signals its identity's feed, and the
    /// unread ones that notify are the news, by identity. Whether one was
    /// unread.
    fn added(
        &self,
        entries: &[JournalEntry],
        kinds: &[EventKind],
        added: &[(usize, i64)],
        now: u64,
        changes: &mut BTreeSet<PlatformChange>,
    ) -> (BTreeMap<String, Vec<DashPayEvent>>, bool) {
        let mut news: BTreeMap<String, Vec<DashPayEvent>> = BTreeMap::new();
        let mut unread = false;
        for &(i, row) in added {
            let (e, kind) = (&entries[i], kinds[i]);
            changes.insert(PlatformChange::Events {
                identity: e.identity.clone(),
            });
            if e.read_at.is_some() {
                continue;
            }
            unread = true;
            if notifies(kind) {
                news.entry(e.identity.clone())
                    .or_default()
                    .push(DashPayEvent::journaled(
                        row as u64,
                        kind,
                        &e.contact,
                        &e.reference,
                        e.at.unwrap_or(now),
                        None,
                    ));
            }
        }
        (news, unread)
    }

    /// The name events: `UsernameRegistered` for each listed name. A name
    /// in a watched contest is history (stored read): every outcome of a
    /// contest, the win too, is DP1-04's contest watch's to journal, aged
    /// by the block that resolved its poll, so a restore's old win is
    /// stored read even when the name is listed before the watch asks (the
    /// marketplace persists the label before its name-state row). The
    /// watch removes its row once the contest resolves and the name is
    /// listed (a row left behind would hide a later purchase of the label).
    /// A name's age is its marketplace row time, never its `acquired_at`
    /// (a fetch's wall clock on some library paths).
    fn name_events(
        &self,
        id: WalletId,
        names: BTreeMap<Identifier, Vec<DpnsNameInfo>>,
        times: &dyn Times,
    ) -> Vec<Event> {
        let wallet = id.to_string();
        let wallet = wallet.as_str();
        let mut out = Vec::new();
        for (identity_id, names) in names {
            let identity = b58(&identity_id);
            // A watched label's win is the contest watch's to journal, at
            // the time of the block that resolved its poll (DP1-04): here
            // the name is no news, whichever comes first.
            let watched: Vec<String> = self
                .appdb
                .contest_watches(wallet, &identity)
                .unwrap_or_else(|e| {
                    tracing::warn!(wallet_id = wallet, error = %e, "could not read the contest watches");
                    Vec::new()
                })
                .into_iter()
                .map(|(label, _)| convert_to_homograph_safe_chars(&label))
                .collect();
            for name in names {
                let safe = convert_to_homograph_safe_chars(&name.label);
                let age = if watched.contains(&safe) {
                    Age::Shadowed
                } else {
                    (times.name_time(id, &identity_id, &safe)).map_or(Age::Unknown, Age::At)
                };
                out.push(Event {
                    identity: identity.clone(),
                    kind: EventKind::UsernameRegistered,
                    contact: String::new(),
                    reference: name_ref(&name.label, name.acquired_at),
                    age,
                });
            }
        }
        out
    }
}

impl NetworkSession {
    /// [`ChangesetTap::advance_catch_up`] off the caller's thread: a
    /// recovery phase of `id` starts. Whether the advance completed.
    pub(super) async fn advance_catch_up(&self, id: WalletId) -> bool {
        self.with_tap(move |tap| tap.advance_catch_up(id))
            .await
            .unwrap_or(false)
    }

    /// [`ChangesetTap::note_first_bring_up`] off the caller's thread. Then
    /// the wallet's unread counts for `unread_count` (DP2-05), which signal
    /// `Platform{Events}` for each identity with unread events: not
    /// awaited, so the bring-up's budget never waits for the bell.
    pub(super) async fn note_first_bring_up(&self, id: WalletId) {
        self.with_tap(move |tap| tap.note_first_bring_up(id)).await;
        // Detached, for the wallet as it is now; a failure keeps the
        // counts it has.
        if let Ok(live) = self.live() {
            let (tap, epoch) = (Arc::clone(&live.tap), live.tap.epoch(id));
            self.rt
                .spawn_blocking(move || tap.unread_moved_since(id, epoch));
        }
    }

    /// Whether `id` has a catch-up boundary yet (its first bring-up here,
    /// or a recovery phase, set it): before that, an old event would be
    /// news, so the contest watch leaves the wallet alone (DP1-04).
    pub(super) async fn has_catch_up(&self, id: WalletId) -> bool {
        (self
            .with_tap(move |tap| tap.catch_up_before(id).is_some())
            .await)
            .unwrap_or(false)
    }

    /// `None` when the session is closed or the blocking task failed.
    async fn with_tap<R: Send + 'static>(
        &self,
        f: impl FnOnce(&ChangesetTap) -> R + Send + 'static,
    ) -> Option<R> {
        let tap = self.live().ok()?.tap;
        tokio::task::spawn_blocking(move || f(&tap))
            .await
            .inspect_err(|e| tracing::warn!(error = %e, "could not store the catch-up time"))
            .ok()
    }
}
