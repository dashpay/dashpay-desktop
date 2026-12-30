//! Tests of names.rs (DP1-03): the main-name order, the temporary-name
//! policy, the contest join deadline, the vote-state verdicts and
//! registration steps, and, on a session with no network, a main name that
//! survives DPNS sync (platform #4978) and a restart.

use std::path::Path;
use std::sync::Arc;

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use dash_sdk::drive::query::vote_poll_vote_state_query::ContestedDocumentVotePollDriveQuery;
use dash_sdk::drive::query::{VotePollsByEndDateDriveQuery, WhereClause, WhereOperator};
use dash_sdk::platform::DocumentQuery;
use dash_sdk::query_types::{Documents, VotePollsGroupedByTimestamp};
use dpp::data_contract::accessors::v0::DataContractV0Getters;
use dpp::document::Document;
use dpp::identity::identity_public_key::v0::IdentityPublicKeyV0;
use dpp::identity::v0::IdentityV0;
use dpp::identity::{Identity, IdentityPublicKey};
use dpp::platform_value::Value;
use dpp::voting::contender_structs::ContenderWithSerializedDocumentV0;
use dpp::voting::vote_polls::VotePoll;
use dw_vault::Credential;
use dw_vault::{KdfParams, KdfPolicy, MemoryOsStore, VaultConfig};
use platform_wallet::DpnsFetch;
use platform_wallet::changeset::{DpnsNameSaleStatus, DpnsNameStateEntry};

use super::*;
use crate::platform::flows::{LeaseStateView, LeaseView};
use crate::platform::recovery_tests::live_identities;
use crate::{Engine, EngineConfig, EventSink, PlatformChange, SessionOptions};

fn names(labels: &[&str]) -> Vec<DpnsNameInfo> {
    labels
        .iter()
        .map(|label| DpnsNameInfo {
            label: label.to_string(),
            acquired_at: None,
        })
        .collect()
}

fn contests(labels: &[&str]) -> Vec<String> {
    labels.iter().map(|l| l.to_string()).collect()
}

fn prefs(pick: Option<&str>, temporary: Option<&str>, contested: Option<&str>) -> MainNamePrefs {
    MainNamePrefs {
        pick: pick.map(str::to_string),
        temporary: temporary.map(str::to_string),
        contested: contested.map(str::to_string),
        ..MainNamePrefs::default()
    }
}

fn untimed(labels: &[&str]) -> Vec<(String, Option<u64>)> {
    labels.iter().map(|l| (l.to_string(), None)).collect()
}

fn main_of(owned: &[&str], open: &[&str], prefs: MainNamePrefs) -> Option<String> {
    resolve_main_name(&untimed(owned), &contests(open), &prefs)
}

#[test]
fn the_pick_wins_while_owned_in_the_owned_spelling() {
    let main = main_of(
        &["alice2", "Bob-Builder"],
        &[],
        prefs(Some("b0b-bui1der"), Some("alice2"), None),
    );
    assert_eq!(main.as_deref(), Some("Bob-Builder"));
}

#[test]
fn a_pick_no_longer_owned_is_skipped_not_lost() {
    let pick = || prefs(Some("alice"), None, None);
    assert_eq!(
        main_of(&["carol", "dave"], &[], pick()).as_deref(),
        Some("carol")
    );
    assert_eq!(
        main_of(&["carol", "dave", "alice"], &[], pick()).as_deref(),
        Some("alice")
    );
}

#[test]
fn the_temporary_name_shows_while_the_contest_is_open() {
    // platform-wallet appends a contested label to the owned list; until
    // `record_contest` moves it, the open contests filter it out.
    let open = &["a11ce"];
    let main = main_of(
        &["alice2", "alice"],
        open,
        prefs(None, Some("alice2"), Some("alice")),
    );
    assert_eq!(main.as_deref(), Some("alice2"));
    // Picking the contested label does not show it before it is won.
    let main = main_of(
        &["carol", "alice2", "alice"],
        open,
        prefs(Some("alice"), Some("alice2"), Some("alice")),
    );
    assert_eq!(main.as_deref(), Some("alice2"));
}

#[test]
fn a_won_contest_shows_the_won_name_and_a_lost_one_the_oldest_name() {
    let after = || prefs(None, Some("alice2"), Some("alice"));
    assert_eq!(
        main_of(&["carol", "alice2", "alice"], &[], after()).as_deref(),
        Some("alice")
    );
    assert_eq!(
        main_of(&["alice2"], &[], after()).as_deref(),
        Some("alice2")
    );
    // A later extra name does not displace the oldest one after a lost
    // contest (review DP1-03 #5).
    assert_eq!(
        main_of(&["alice2", "bob"], &[], after()).as_deref(),
        Some("alice2")
    );
}

/// #1771: a later contest, with or without a temporary name of its own,
/// leaves the won name main; it changes once that contest is won.
#[test]
fn a_won_name_stays_main_through_a_later_contest() {
    let owned = &["alice2", "cutest", "alice"];
    let during = |temporary: &str| MainNamePrefs {
        won: Some("alice".into()),
        ..prefs(None, Some(temporary), Some("bob"))
    };
    for (owned, temporary) in [
        (&owned[..], "alice2"),
        (&["alice2", "cutest", "alice", "bob2"][..], "bob2"),
    ] {
        assert_eq!(
            main_of(owned, &["bob"], during(temporary)).as_deref(),
            Some("alice")
        );
    }
    assert_eq!(
        main_of(&["alice2", "cutest", "alice", "bob"], &[], during("alice2")).as_deref(),
        Some("bob")
    );
    assert_eq!(
        main_of(owned, &[], during("alice2")).as_deref(),
        Some("alice")
    );
    // The user's pick still comes first.
    let picked = MainNamePrefs {
        pick: Some("cutest".into()),
        ..during("alice2")
    };
    assert_eq!(main_of(owned, &["bob"], picked).as_deref(), Some("cutest"));
}

#[test]
fn no_name_and_no_temporary_name_is_none() {
    assert_eq!(main_of(&[], &[], prefs(Some("alice"), None, None)), None);
    // A temporary name the identity does not own is not shown.
    assert_eq!(
        main_of(&[], &["a11ce"], prefs(None, Some("alice2"), None)),
        None
    );
    // Without prefs the oldest owned name shows.
    assert_eq!(
        main_of(&["zed", "amy"], &[], MainNamePrefs::default()).as_deref(),
        Some("zed")
    );
}

fn id(byte: u8) -> Identifier {
    Identifier::from([byte; 32])
}

fn b58(byte: u8) -> Option<String> {
    Some(id(byte).to_string(Encoding::Base58))
}

#[test]
fn the_vote_state_verdicts() {
    use ContestedDocumentVotePollWinnerInfo as W;
    let available = NameAvailability::Available {
        contested: true,
        vote_poll_ms: None,
    };
    let taken = NameAvailability::Taken { owner: b58(1) };
    assert_eq!(vote_verdict(None, vec![]).availability, available);
    assert_eq!(
        vote_verdict(Some(W::NoWinner), vec![]).availability,
        available
    );
    assert_eq!(
        vote_verdict(Some(W::WonByIdentity(id(1))), vec![id(2)]).availability,
        taken
    );
    assert_eq!(
        vote_verdict(Some(W::Locked), vec![id(2)]).availability,
        NameAvailability::Locked
    );
    let open = vote_verdict(None, vec![id(2), id(3)]);
    assert_eq!(
        open.availability,
        NameAvailability::ContestOpen {
            ends_at: None,
            contenders: 2,
            joinable: None,
        }
    );
    assert_eq!(open.contenders, vec![id(2), id(3)]);
}

#[test]
fn the_registration_steps() {
    let me = id(1);
    let step =
        |found: &Lookup, until: Option<u64>| registration_step(found, Some(&me), until, 1_000);
    let code = |r: Result<Option<NameOutcome>, NameError>| r.unwrap_err().code();
    let verdict = Lookup::verdict;

    assert_eq!(
        step(
            &verdict(NameAvailability::Available {
                contested: false,
                vote_poll_ms: None
            }),
            None
        ),
        Ok(None)
    );
    assert_eq!(
        step(&verdict(NameAvailability::Taken { owner: b58(1) }), None),
        Ok(Some(NameOutcome::Registered))
    );
    assert_eq!(
        code(step(
            &verdict(NameAvailability::Taken { owner: b58(2) }),
            None
        )),
        "name.taken"
    );
    assert_eq!(
        code(step(&verdict(NameAvailability::Locked), None)),
        "name.locked"
    );
    assert_eq!(
        code(step(&verdict(NameAvailability::Unknown), None)),
        "platform.unavailable"
    );

    let contest = |contenders: Vec<Identifier>| Lookup {
        availability: NameAvailability::ContestOpen {
            ends_at: Some(5_000),
            contenders: u32::try_from(contenders.len()).unwrap(),
            joinable: None,
        },
        contenders,
        read_at: 0,
    };
    // Already contending: no second join, whatever the deadline.
    assert_eq!(
        step(&contest(vec![id(2), me]), Some(10)),
        Ok(Some(NameOutcome::ContestStarted {
            ends_at: Some(5_000)
        }))
    );
    assert_eq!(step(&contest(vec![id(2)]), Some(1_001)), Ok(None));
    // A new contender with no known deadline may be past the window: no
    // fee is spent on it (review DP1-03 R2).
    assert_eq!(
        code(step(&contest(vec![id(2)]), None)),
        "platform.unavailable"
    );
    assert_eq!(
        code(step(&contest(vec![id(2)]), Some(1_000))),
        "name.contest_open"
    );
    // A full vote-state page may hide the identity and cannot be priced.
    let crowded: Vec<Identifier> = (2..=101).map(id).collect();
    assert_eq!(code(step(&contest(crowded), None)), "name.contest_open");
}

#[test]
fn a_contested_registration_moves_to_the_open_contests() {
    let dir = dw_testutil::private_tempdir();
    // What platform-wallet leaves after registering a contested label.
    let f = Fixture::new(dir.path(), &["carol", "Alice"]);
    f.with_identity(|managed, persister| {
        record_contest(managed, "Alice", persister);
        let labels: Vec<&str> = managed
            .dpns_names
            .iter()
            .map(|n| n.label.as_str())
            .collect();
        assert_eq!(labels, ["carol"]);
        assert_eq!(managed.contested_dpns_names, ["a11ce"]);
    });
}

#[test]
fn the_temporary_name_policy() {
    assert!(check_temporary_name("alice", "alice2").is_ok());
    assert!(check_temporary_name("alice", "Alice-Temp-7").is_ok());
    let code = |r: Result<(), NameError>| r.unwrap_err().code();
    // Contested itself: `[a-z01-]` only after folding, 3–19 characters.
    assert_eq!(
        code(check_temporary_name("alice", "alice1")),
        "invalid_argument"
    );
    assert_eq!(
        code(check_temporary_name("alice", "a11ce")),
        "invalid_argument"
    );
    // The requested name under folding, when it is not contested.
    assert_eq!(
        code(check_temporary_name("alice2", "A1ice2")),
        "invalid_argument"
    );
    assert_eq!(code(check_temporary_name("alice", "a")), "name.invalid");
    assert_eq!(
        code(check_temporary_name("alice", "al--ice2")),
        "name.invalid"
    );
}

#[test]
fn the_join_deadline_is_the_poll_less_the_join_window_before_the_end() {
    let version = PlatformVersion::latest();
    let end = 1_800_000_000;
    // Mainnet: a two-week poll that takes contenders for its first week.
    assert_eq!(
        join_deadline(end, &DashNetwork::Mainnet, version),
        end - 7 * 24 * 3600
    );
    // Test networks: 90 minutes, of which the first 45 take contenders.
    for network in [
        DashNetwork::Testnet,
        DashNetwork::Devnet { name: "d".into() },
        DashNetwork::Regtest,
    ] {
        assert_eq!(join_deadline(end, &network, version), end - 45 * 60);
    }
}

/// Paying for a contested name stops an hour before mainnet's join deadline
/// and 10 minutes before a test network's; a name already paid for has until
/// the deadline itself.
#[test]
fn a_contested_name_is_paid_for_only_well_before_its_deadline() {
    let version = PlatformVersion::latest();
    let end = 1_800_000_000;
    for (network, left, margin) in [
        (DashNetwork::Mainnet, 7 * 24 * 3600, 3600),
        (DashNetwork::Testnet, 45 * 60, 600),
        (DashNetwork::Regtest, 45 * 60, 600),
    ] {
        let on = (&network, version);
        let deadline = end - left;
        let found = contest_read_at(deadline - margin - 1, vec![id(2)], Some(end));
        let pay = |now| contest_entry(&found, None, on, now).map_err(|e| e.code());
        let shown = |now| match shown_availability(found.clone(), &[id(7)], on, now) {
            NameAvailability::ContestOpen {
                ends_at: Some(at),
                contenders: 1,
                joinable,
            } if at == end => joinable.unwrap(),
            other => panic!("{other:?}"),
        };
        for (now, open) in [
            (deadline - margin - 1, true),
            (deadline - margin, false),
            (deadline - 1, false),
            (deadline, false),
            (end, false),
            (end + 1, false),
        ] {
            let want = if open {
                Ok(())
            } else {
                Err("name.contest_open")
            };
            assert_eq!(pay(now), want, "{network:?} at {now}");
            assert_eq!(shown(now), open, "{network:?} at {now}");
        }
        let until = Some(join_deadline(end, &network, version));
        assert_eq!(
            registration_step(&found, None, until, deadline - 1),
            Ok(None),
            "{network:?}: a paid name's last second"
        );
    }
}

/// The deadline is the network's: a machine clock that is slow lets nobody in
/// late, one that is fast only refuses, and a node that lags is caught by a
/// clock that is right.
#[test]
fn a_wrong_clock_never_lets_a_late_payment_through() {
    let version = PlatformVersion::latest();
    let end = 1_800_000_000;
    for (network, left, margin) in [
        (DashNetwork::Mainnet, 7 * 24 * 3600, 3600),
        (DashNetwork::Testnet, 45 * 60, 600),
    ] {
        let on = (&network, version);
        let last = end - left - margin - 1;
        for (block, clock, open) in [
            (last, last, true),
            (last, 0, true),
            (last + 1, last - 30 * 60, false),
            (last + 1, 0, false),
            (last, last + 1, false),
            (last - 600, last + 1, false),
        ] {
            let found = contest_read_at(block, vec![id(2)], Some(end));
            let what = format!("{network:?}, block {block}, clock {clock}");
            assert_eq!(
                contest_entry(&found, None, on, clock).is_ok(),
                open,
                "{what}"
            );
            let shown = shown_availability(found, &[], on, clock);
            let NameAvailability::ContestOpen { joinable, .. } = shown else {
                panic!("{what}: {shown:?}");
            };
            assert_eq!(joinable, Some(open), "{what}");
        }
    }
}

/// What nobody can be shown to join: no known end, a vote-state page too full
/// to price. The wallet's own contest stays joinable throughout: asked for
/// again, it costs nothing.
#[test]
fn a_contest_of_unknown_end_is_joinable_only_for_its_contender() {
    let on = (&DashNetwork::Mainnet, PlatformVersion::latest());
    let now = 1_800_000_000;
    let crowded: Vec<Identifier> = (2..=101).map(id).collect();
    let joinable = |found: &Lookup, own: &[Identifier]| match shown_availability(
        found.clone(),
        own,
        on,
        now,
    ) {
        NameAvailability::ContestOpen { joinable, .. } => joinable,
        other => panic!("{other:?}"),
    };
    let closed = ("name.contest_open", Some(false));
    let read = |contenders, ends_at| contest_read_at(now, contenders, ends_at);
    for (found, (code, shown)) in [
        (read(vec![id(2)], None), ("platform.unavailable", None)),
        (read(crowded, Some(now + 13 * 24 * 3600)), closed),
        (read(vec![id(2)], Some(1)), closed),
    ] {
        let refused = contest_entry(&found, None, on, now).unwrap_err();
        assert_eq!(refused.code(), code);
        assert_eq!(joinable(&found, &[]), shown);
        assert_eq!(joinable(&found, &[id(150)]), shown);
        assert_eq!(joinable(&found, &[id(150), id(2)]), Some(true));
    }
    // Every other answer is passed on as it is.
    let taken = Lookup::verdict(NameAvailability::Taken { owner: b58(3) });
    assert_eq!(
        shown_availability(taken.clone(), &[id(3)], on, now),
        taken.availability
    );
}

struct NullSink;
impl EventSink for NullSink {
    fn emit(&self, _: crate::EngineEvent) {}
}

const IDENTITY: [u8; 32] = [7; 32];

/// What `identities()` shows from the older snapshot (DEC-138).
const UPDATING: (Vec<String>, Option<String>, bool) = (Vec::new(), None, true);

fn identity_id() -> String {
    Identifier::from(IDENTITY).to_string(Encoding::Base58)
}

/// A regtest session with no network, whose new wallet holds a keyless
/// identity at index 0 owning `labels`.
struct Fixture {
    engine: Engine,
    session: Arc<NetworkSession>,
    wallet: WalletId,
}

impl Fixture {
    fn new(dir: &Path, labels: &[&str]) -> Self {
        Self::build(dir, labels, false)
    }

    /// With a HIGH ECDSA authentication key, which may sign DPNS documents.
    fn signing(dir: &Path, labels: &[&str]) -> Self {
        Self::build(dir, labels, true)
    }

    fn build(dir: &Path, labels: &[&str], signing: bool) -> Self {
        let engine = Engine::new(
            EngineConfig {
                data_root: dir.join("data"),
                worker_threads: Some(2),
                vault: VaultConfig {
                    kdf: KdfPolicy::Fixed(KdfParams::TEST),
                    os_store: Arc::new(MemoryOsStore::new()),
                    ..VaultConfig::default()
                },
            },
            Arc::new(NullSink),
        )
        .unwrap();
        let session = Self::open(&engine);
        engine
            .block_on(session.vault_op(|v| v.create(None)))
            .unwrap();
        let wallet = engine
            .block_on(session.create_wallet(12))
            .unwrap()
            .wallet_id;
        let f = Self {
            engine,
            session,
            wallet,
        };
        f.give_identity(labels, signing);
        f
    }

    fn open(engine: &Engine) -> Arc<NetworkSession> {
        engine
            .block_on(engine.open_network(
                DashNetwork::Regtest,
                SessionOptions {
                    dapi_addresses: vec!["http://127.0.0.1:1".into()],
                    quorum_url: Some("http://127.0.0.1:1".into()),
                    spv_peers: vec!["127.0.0.1:1".into()],
                    ..Default::default()
                },
            ))
            .unwrap()
    }

    fn reopen(&mut self) {
        self.engine
            .block_on(self.engine.close_network(DashNetwork::Regtest))
            .unwrap();
        self.session = Self::open(&self.engine);
    }

    fn dp(&self) -> Arc<DashPay> {
        self.session.dashpay(self.wallet)
    }

    /// Runs `f` on the identity under the wallet's write lock.
    fn with_identity(
        &self,
        f: impl FnOnce(&mut ManagedIdentity, &WalletPersister) + Send + 'static,
    ) {
        let manager = self.session.manager().unwrap();
        let id = self.wallet;
        self.engine.block_on(async move {
            let wallet = manager.get_wallet(&id.0).await.unwrap();
            let mut state = wallet.state_mut().await;
            let managed = state
                .identity_manager
                .managed_identity_mut(&IDENTITY.into())
                .unwrap();
            f(managed, wallet.persister());
        });
    }

    fn give_identity(&self, labels: &[&str], signing: bool) {
        let manager = self.session.manager().unwrap();
        let id = self.wallet;
        self.engine.block_on(async move {
            let wallet = manager.get_wallet(&id.0).await.unwrap();
            let key = IdentityPublicKey::V0(IdentityPublicKeyV0 {
                id: 0,
                purpose: Purpose::AUTHENTICATION,
                security_level: SecurityLevel::HIGH,
                contract_bounds: None,
                key_type: KeyType::ECDSA_SECP256K1,
                read_only: false,
                data: vec![2; 33].into(),
                disabled_at: None,
            });
            let identity = Identity::V0(IdentityV0 {
                id: IDENTITY.into(),
                public_keys: signing.then_some((0, key)).into_iter().collect(),
                balance: 0,
                revision: 0,
            });
            wallet
                .state_mut()
                .await
                .identity_manager
                .add_identity(identity, 0, id.0, wallet.persister())
                .unwrap();
        });
        let labels = names(labels);
        self.with_identity(move |m, p| m.set_dpns_names(labels, p));
    }

    /// What a DPNS username sync does with a fetch of `labels`.
    fn sync_names(&self, labels: &[&str], fetch: DpnsFetch) {
        let labels = names(labels);
        self.with_identity(move |m, p| {
            m.apply_fetched_dpns_names(labels, fetch, p);
        });
    }

    fn main_name(&self) -> Option<String> {
        self.engine
            .block_on(self.dp().main_name(identity_id()))
            .unwrap()
    }

    fn code<T: std::fmt::Debug>(
        &self,
        call: impl Future<Output = Result<T, NameError>>,
    ) -> &'static str {
        self.engine.block_on(call).unwrap_err().code()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.engine.block_on(self.engine.shutdown());
    }
}

/// Platform #4978: the chosen name is the user's. A username sync that does
/// not list it (a partial page, or a complete fetch of a wallet identity,
/// which only merges) leaves it chosen, and so does a restart.
#[test]
fn the_main_name_survives_sync_and_a_restart() {
    let dir = dw_testutil::private_tempdir();
    let mut f = Fixture::new(dir.path(), &["carol", "alice"]);
    assert_eq!(f.main_name().as_deref(), Some("carol"));
    *f.session.hub.pump.platform_marks.lock().unwrap() = Some(Vec::new());
    f.engine
        .block_on(f.dp().set_main_name(identity_id(), Some("A1ICE".into())))
        .unwrap();
    assert_eq!(f.main_name().as_deref(), Some("alice"));
    // No changeset carries the pick: it signals itself (DP6-01 review B1).
    let marks = f
        .session
        .hub
        .pump
        .platform_marks
        .lock()
        .unwrap()
        .take()
        .unwrap();
    assert!(
        marks
            .iter()
            .any(|(w, c)| *w == f.wallet && c.contains(&PlatformChange::Identities)),
        "{marks:?}"
    );

    f.sync_names(&["carol"], DpnsFetch::Partial);
    assert_eq!(f.main_name().as_deref(), Some("alice"));
    f.sync_names(&["carol", "dave"], DpnsFetch::Complete);
    assert_eq!(f.main_name().as_deref(), Some("alice"));

    f.reopen();
    assert_eq!(f.main_name().as_deref(), Some("alice"));

    // Clearing the pick falls back to the oldest name.
    f.engine
        .block_on(f.dp().set_main_name(identity_id(), None))
        .unwrap();
    assert_eq!(f.main_name().as_deref(), Some("carol"));
}

/// Every pref write signals itself, not only the main-name pick: none
/// rides a changeset, and `identities()` reads them all (DP6-01 review N4).
#[test]
fn every_name_pref_write_signals_the_identities() {
    let dir = dw_testutil::private_tempdir();
    let f = Fixture::new(dir.path(), &["carol"]);
    for key in [
        PREF_TEMPORARY_NAME,
        PREF_CONTESTED_NAME,
        PREF_PENDING_NAME,
        PREF_REFUSED_NAME,
    ] {
        *f.session.hub.pump.platform_marks.lock().unwrap() = Some(Vec::new());
        f.engine
            .block_on(
                f.session
                    .set_name_pref(f.wallet, identity_id(), key, Some("carol".into())),
            )
            .unwrap();
        let marks = f
            .session
            .hub
            .pump
            .platform_marks
            .lock()
            .unwrap()
            .take()
            .unwrap();
        assert!(
            marks
                .iter()
                .any(|(w, c)| *w == f.wallet && c.contains(&PlatformChange::Identities)),
            "{key}: {marks:?}"
        );
    }
}

#[test]
fn only_an_owned_name_can_be_the_main_name() {
    let dir = dw_testutil::private_tempdir();
    let f = Fixture::new(dir.path(), &["carol"]);
    let dp = f.dp();
    assert_eq!(
        f.code(dp.set_main_name(identity_id(), Some("zed".into()))),
        "invalid_argument"
    );
    // Another identity, or another wallet, is not this wallet's identity.
    let other = Identifier::from([8; 32]).to_string(Encoding::Base58);
    assert_eq!(f.code(dp.set_main_name(other, None)), "identity.not_found");
    let stranger = f.session.dashpay(WalletId([9; 32]));
    assert_eq!(
        f.code(stranger.set_main_name(identity_id(), None)),
        "wallet_not_found"
    );
    assert_eq!(
        f.code(dp.main_name("not base58!".into())),
        "invalid_argument"
    );
}

/// The answers `register_name` gives without the network or the grant.
#[test]
fn register_name_answers_owned_names_and_keyless_identities_offline() {
    let dir = dw_testutil::private_tempdir();
    let f = Fixture::new(dir.path(), &["carol"]);
    let dp = f.dp();
    let register = |label: &str| dp.register_name(identity_id(), label.into(), "no grant".into());
    assert_eq!(
        f.engine.block_on(register("CAR0L")),
        Ok(NameOutcome::Registered)
    );
    // A label it contends for is not owned: it goes on to the checks.
    f.with_identity(|m, p| record_contest(m, "carol", p));
    assert_eq!(f.code(register("carol")), "identity.keys_missing");
    assert_eq!(f.code(register("bob-the-builder")), "identity.keys_missing");
    assert_eq!(f.code(register("b--b")), "name.invalid");
}

// Review DP1-03 R4: the fallback is the first acquired name, by Platform's
// times, not list order.

#[test]
fn the_fallback_is_the_first_acquired_name() {
    let owned = |names: &[(&str, Option<u64>)]| -> Vec<(String, Option<u64>)> {
        names.iter().map(|(n, at)| (n.to_string(), *at)).collect()
    };
    let none = MainNamePrefs::default();
    let main = |names| resolve_main_name(&owned(names), &[], &none);
    assert_eq!(
        main(&[("new2", Some(200)), ("old2", Some(100))]).as_deref(),
        Some("old2")
    );
    // No time comes last; a tie keeps list order.
    assert_eq!(
        main(&[("untimed", None), ("late", Some(900))]).as_deref(),
        Some("late")
    );
    assert_eq!(
        main(&[("b-tie", Some(5)), ("a-tie", Some(5))]).as_deref(),
        Some("b-tie")
    );
    // The pick, the temporary name and the won name still come first.
    let late_pick = prefs(Some("new2"), None, None);
    let names = owned(&[("new2", Some(200)), ("old2", Some(100))]);
    assert_eq!(
        resolve_main_name(&names, &[], &late_pick).as_deref(),
        Some("new2")
    );
}

fn row(
    document: u8,
    label: &str,
    status: DpnsNameSaleStatus,
    created: Option<u64>,
    transferred: Option<u64>,
) -> DpnsNameStateEntry {
    DpnsNameStateEntry {
        document_id: id(document),
        wallet_identity_id: IDENTITY.into(),
        label: label.into(),
        normalized_label: convert_to_homograph_safe_chars(label),
        normalized_parent_domain_name: "dash".into(),
        price: None,
        status,
        created_at_ms: created,
        updated_at_ms: None,
        transferred_at_ms: transferred,
        last_synced_at_ms: 0,
    }
}

/// A restore stamps every name with one fetch time, in DPNS query order;
/// the marketplace rows carry when the identity got each one.
#[test]
fn acquisition_times_come_from_the_marketplace_rows() {
    let fetched = |label: &str| DpnsNameInfo {
        label: label.into(),
        acquired_at: Some(7_000),
    };
    let names = [
        fetched("zed"),
        fetched("Amy"),
        fetched("sold1"),
        fetched("bob"),
    ];
    let rows: BTreeMap<_, _> = [
        row(1, "zed", DpnsNameSaleStatus::Owned, Some(3_000), None),
        // Bought later than zed was registered.
        row(
            2,
            "amy",
            DpnsNameSaleStatus::Owned,
            Some(1_000),
            Some(4_000),
        ),
        row(3, "amy-earlier", DpnsNameSaleStatus::Owned, Some(1), None),
        row(
            4,
            "so1d1",
            DpnsNameSaleStatus::Sold { to: id(9) },
            Some(1),
            None,
        ),
    ]
    .map(|row| (row.key(), row))
    .into();
    let owned = owned_names(IDENTITY.into(), &names, &rows);
    assert_eq!(
        owned,
        [
            ("zed".to_string(), Some(3_000)),
            ("Amy".to_string(), Some(4_000)),
            ("bob".to_string(), Some(7_000)),
        ]
    );
    assert_eq!(
        resolve_main_name(&owned, &[], &MainNamePrefs::default()).as_deref(),
        Some("zed")
    );
}

#[test]
fn the_main_name_follows_the_rows_on_a_session() {
    let dir = dw_testutil::private_tempdir();
    let f = Fixture::new(dir.path(), &["new2", "old2"]);
    assert_eq!(f.main_name().as_deref(), Some("new2"));
    f.give_rows(vec![
        row(1, "new2", DpnsNameSaleStatus::Owned, Some(200), None),
        row(2, "old2", DpnsNameSaleStatus::Owned, Some(100), None),
    ]);
    assert_eq!(f.main_name().as_deref(), Some("old2"));
}

// Review DP1-03 R1–R3: `register_name` on a scripted network.

struct FakeNet {
    /// Answers in order, the last one repeating: for any label, and per
    /// normalized label ([`FakeNet::script`]).
    lookups: Mutex<VecDeque<Lookup>>,
    scripts: Mutex<HashMap<String, VecDeque<Lookup>>>,
    balance: Option<u64>,
    end: Option<u64>,
    /// The write fails, and the label's state is whatever the next lookup
    /// says; otherwise it lands as the library's does: the label joins the
    /// list.
    fails: bool,
    submits: AtomicU32,
}

impl FakeNet {
    fn new(lookups: Vec<Lookup>) -> Self {
        Self {
            lookups: Mutex::new(lookups.into()),
            scripts: Mutex::default(),
            balance: Some(u64::MAX / 2),
            end: None,
            fails: false,
            submits: AtomicU32::new(0),
        }
    }

    fn available(contested: bool) -> Self {
        Self::new(vec![Lookup::verdict(NameAvailability::Available {
            contested,
            vote_poll_ms: None,
        })])
    }

    fn balance(mut self, credits: u64) -> Self {
        self.balance = Some(credits);
        self
    }

    /// Answers for `label` alone.
    fn script(self, label: &str, lookups: Vec<Lookup>) -> Self {
        let key = convert_to_homograph_safe_chars(label);
        self.scripts.lock().unwrap().insert(key, lookups.into());
        self
    }

    fn failing(mut self) -> Self {
        self.fails = true;
        self
    }

    fn ending(mut self, at: u64) -> Self {
        self.end = Some(at);
        self
    }

    fn submits(&self) -> u32 {
        self.submits.load(Ordering::SeqCst)
    }
}

impl NameNet for FakeNet {
    fn version(&self) -> &PlatformVersion {
        PlatformVersion::latest()
    }

    async fn lookup(&self, check: &UsernameCheck) -> Result<Lookup, PlatformError> {
        let mut scripts = self.scripts.lock().unwrap();
        let mut any = self.lookups.lock().unwrap();
        let lookups = scripts.get_mut(&check.normalized).unwrap_or(&mut any);
        let found = match lookups.len() {
            0 => panic!("no lookup scripted"),
            1 => lookups[0].clone(),
            _ => lookups.pop_front().unwrap(),
        };
        Ok(found)
    }

    async fn contest_end(&self, _: &str) -> Option<u64> {
        self.end
    }

    async fn balance(&self, _: Identifier) -> Result<Option<u64>, PlatformError> {
        Ok(self.balance)
    }

    async fn submit(
        &self,
        wallet: &PlatformWallet,
        identity: Identifier,
        label: &str,
        _: Option<u64>,
        _: &VaultIdentitySigner,
    ) -> Result<(), PlatformError> {
        self.submits.fetch_add(1, Ordering::SeqCst);
        if self.fails {
            return Err(PlatformError::Unavailable);
        }
        let mut state = wallet.state_mut().await;
        let managed = state
            .identity_manager
            .managed_identity_mut(&identity)
            .unwrap();
        let mut names = managed.dpns_names.clone();
        names.push(DpnsNameInfo {
            label: label.into(),
            acquired_at: Some(crate::events::unix_now() * 1000),
        });
        managed.set_dpns_names(names, wallet.persister());
        Ok(())
    }
}

/// A network a call must not reach.
fn offline() -> FakeNet {
    FakeNet::new(vec![])
}

fn me() -> Option<String> {
    Some(identity_id())
}

fn contest_with(contenders: Vec<Identifier>, ends_at: Option<u64>) -> Lookup {
    contest_read_at(crate::events::unix_now(), contenders, ends_at)
}

/// A contest as a node whose block's time is `read_at` answers it.
fn contest_read_at(read_at: u64, contenders: Vec<Identifier>, ends_at: Option<u64>) -> Lookup {
    Lookup {
        availability: NameAvailability::ContestOpen {
            ends_at,
            contenders: u32::try_from(contenders.len()).unwrap(),
            joinable: None,
        },
        contenders,
        read_at,
    }
}

impl Fixture {
    /// A `PlatformOp` grant for this wallet capped at `max_credits`.
    fn grant(&self, max_credits: u64) -> String {
        self.session
            .vault
            .authorize(
                GrantPurpose::PlatformOp {
                    max_duffs: 0,
                    max_credits,
                },
                Some(&self.wallet.0),
                Credential::None,
            )
            .unwrap()
            .id
    }

    /// A `NameRegistration` lease of this wallet with `max_credits`.
    fn lease(&self, max_credits: u64) -> String {
        let grant = self.grant(max_credits);
        self.engine
            .block_on(self.session.begin_flow(
                self.wallet,
                FlowKind::NameRegistration,
                vec![grant],
                None,
            ))
            .unwrap()
    }

    fn lease_view(&self, lease: &str) -> LeaseView {
        let hex = lease.strip_prefix("lease-").unwrap();
        self.session
            .leases()
            .unwrap()
            .into_iter()
            .find(|v| hex.starts_with(&v.id))
            .unwrap()
    }

    fn grant_unused(&self, grant: &str) -> bool {
        self.session
            .vault
            .check_grant(grant, GrantKind::PlatformOp, Some(&self.wallet.0))
            .is_ok()
    }

    fn register(
        &self,
        net: &Arc<FakeNet>,
        label: &str,
        grant: &str,
    ) -> Result<NameOutcome, NameError> {
        self.register_as(NameCall::Press, net, label, grant)
    }

    fn register_as(
        &self,
        call: NameCall,
        net: &Arc<FakeNet>,
        label: &str,
        grant: &str,
    ) -> Result<NameOutcome, NameError> {
        let ask = Registration {
            wallet_id: self.wallet,
            identity: IDENTITY.into(),
            label: label.into(),
            check: valid_label(label).unwrap(),
            ours: false,
        };
        let (net, grant) = (Arc::clone(net), grant.to_string());
        self.engine
            .block_on(self.dp().on_wallet(move |session, _, wallet| async move {
                let authority = NameAuthority::of(&session, ask.wallet_id, grant)?;
                DashPay::register(&*net, &session, &wallet, ask, authority, call).await
            }))
    }

    fn prefs(&self) -> MainNamePrefs {
        let (session, wallet) = (Arc::clone(&self.session), self.wallet);
        self.engine
            .block_on(
                async move { DashPay::main_name_prefs(&session, wallet, &IDENTITY.into()).await },
            )
            .unwrap()
    }

    fn set_pref(&self, key: &'static str, value: &str) {
        let (session, wallet, value) = (Arc::clone(&self.session), self.wallet, value.to_string());
        self.engine
            .block_on(async move {
                DashPay::set_main_name_pref(&session, wallet, &IDENTITY.into(), key, Some(value))
                    .await
            })
            .unwrap();
    }

    /// A write of each of `labels` returned, as far as the library knows
    /// (it lists the label), and the process stopped before the engine
    /// heard Platform's answer.
    fn cut_short(&self, labels: &[&str], listed: &[&str]) {
        self.set_pref(PREF_PENDING_NAME, &labels.join("\n"));
        let mut all = self.labels().0;
        all.extend(listed.iter().map(|l| l.to_string()));
        let all: Vec<&str> = all.iter().map(String::as_str).collect();
        self.sync_names(&all, DpnsFetch::Partial);
    }

    /// The identity's `(names, main_name, names_updating)` as the live
    /// `identities()` shows them.
    fn summary(&self) -> (Vec<String>, Option<String>, bool) {
        let s = live_identities(&self.dp()).remove(0);
        (s.names, s.main_name, s.names_updating)
    }

    /// As `summary`, but one read, whichever path it takes: under
    /// `with_manager_held` the older snapshot's.
    fn summary_now(&self) -> (Vec<String>, Option<String>, bool) {
        let s = self.dp().identities().unwrap().remove(0);
        (s.names, s.main_name, s.names_updating)
    }

    /// Runs `body` while a writer holds the wallet manager, so
    /// `identities()` reads the older snapshot.
    fn with_manager_held(&self, body: impl FnOnce()) {
        let manager = self.session.manager().unwrap();
        let wm = manager.wallet_manager_arc();
        let held = self.engine.block_on(wm.write());
        body();
        drop(held);
    }

    fn pick(&self, label: &str) -> Result<(), NameError> {
        self.engine
            .block_on(self.dp().set_main_name(identity_id(), Some(label.into())))
    }

    fn labels(&self) -> (Vec<String>, Vec<String>) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.with_identity(move |m, _| {
            let names = m.dpns_names.iter().map(|n| n.label.clone()).collect();
            tx.send((names, m.contested_dpns_names.clone())).unwrap();
        });
        rx.recv().unwrap()
    }

    fn contend(&self, label: &'static str) {
        self.with_identity(move |m, p| record_contest(m, label, p));
    }

    fn give_rows(&self, rows: Vec<DpnsNameStateEntry>) {
        let manager = self.session.manager().unwrap();
        let id = self.wallet;
        self.engine.block_on(async move {
            let wallet = manager.get_wallet(&id.0).await.unwrap();
            wallet
                .state_mut()
                .await
                .dpns_name_states
                .extend(rows.into_iter().map(|row| (row.key(), row)));
        });
    }
}

#[test]
fn a_plain_name_budgets_its_fees_against_the_grant_and_the_balance() {
    let dir = dw_testutil::private_tempdir();
    let f = Fixture::signing(dir.path(), &["carol"]);
    let plain = name_cost(
        &valid_label("alice2").unwrap(),
        0,
        PlatformVersion::latest(),
    );
    assert_eq!(
        plain,
        NameCost {
            fund: None,
            total: NAME_FEE_BOUND
        }
    );

    // A one-credit grant, and a zero-credit one, are refused and kept.
    let net = Arc::new(FakeNet::available(false));
    for cap in [0, 1, NAME_FEE_BOUND - 1] {
        let grant = f.grant(cap);
        let err = f.register(&net, "alice2", &grant).unwrap_err();
        assert_eq!(
            err.platform(),
            Some(&PlatformError::GrantExceeded {
                purpose: BudgetPurpose::Credits,
                needed: NAME_FEE_BOUND,
                remaining: cap,
            })
        );
        assert!(f.grant_unused(&grant));
    }
    // A balance short of the fees, before the grant is looked at.
    let poor = Arc::new(FakeNet::available(false).balance(NAME_FEE_BOUND - 1));
    let grant = f.grant(NAME_FEE_BOUND);
    assert_eq!(
        f.register(&poor, "alice2", &grant).unwrap_err().platform(),
        Some(&PlatformError::InsufficientCredits {
            needed: NAME_FEE_BOUND,
            available: NAME_FEE_BOUND - 1,
        })
    );
    assert!(f.grant_unused(&grant));
    // Another wallet's grant, or another kind, is refused and kept too.
    let wipe = f
        .session
        .vault
        .authorize(GrantPurpose::Wipe, Some(&f.wallet.0), Credential::None)
        .unwrap()
        .id;
    assert_eq!(
        f.register(&net, "alice2", &wipe).unwrap_err().code(),
        "platform.grant_invalid"
    );
    assert_eq!(net.submits() + poor.submits(), 0);

    // Fees covered exactly: one write, and the grant is spent.
    let rich = Arc::new(FakeNet::available(false).balance(NAME_FEE_BOUND));
    assert_eq!(
        f.register(&rich, "alice2", &grant),
        Ok(NameOutcome::Registered)
    );
    assert_eq!(rich.submits(), 1);
    assert!(!f.grant_unused(&grant));
    assert_eq!(f.labels().0, ["carol", "alice2"]);
}

#[test]
fn a_contested_name_budgets_the_fund_and_the_fees() {
    let dir = dw_testutil::private_tempdir();
    let f = Fixture::signing(dir.path(), &["carol"]);
    let cost = name_cost(&valid_label("alice").unwrap(), 0, PlatformVersion::latest());
    let fund = cost.fund.unwrap();
    assert!(fund > 0);
    assert_eq!(cost.total, fund + NAME_FEE_BOUND);

    // The quote is the cost.
    let quote = f
        .engine
        .block_on(DashPay::name_grant(
            &FakeNet::available(true),
            &valid_label("alice").unwrap(),
        ))
        .unwrap();
    assert_eq!(
        quote,
        GrantRequest {
            max_duffs: 0,
            max_credits: cost.total
        }
    );

    // A grant, or a balance, that covers only the fund.
    let net = Arc::new(FakeNet::available(true));
    let grant = f.grant(fund);
    assert_eq!(
        f.register(&net, "alice", &grant).unwrap_err().code(),
        "platform.grant_exceeded"
    );
    assert!(f.grant_unused(&grant));
    let fund_only = Arc::new(FakeNet::available(true).balance(fund));
    let grant = f.grant(cost.total);
    assert_eq!(
        f.register(&fund_only, "alice", &grant).unwrap_err().code(),
        "platform.insufficient_credits"
    );
    assert!(f.grant_unused(&grant));
    assert_eq!(net.submits() + fund_only.submits(), 0);

    // Both covered: the contest starts and is recorded.
    let both = Arc::new(FakeNet::available(true).balance(cost.total).ending(9_000));
    assert_eq!(
        f.register(&both, "alice", &grant),
        Ok(NameOutcome::ContestStarted {
            ends_at: Some(9_000)
        })
    );
    assert_eq!(f.labels(), (vec!["carol".into()], vec!["a11ce".into()]));
    let prefs = f.prefs();
    assert_eq!(prefs.contested.as_deref(), Some("alice"));
    assert!(prefs.pending.is_empty());
}

/// A failed write spends the grant: a retry needs a new one, whose cap is
/// held against the cost again.
#[test]
fn a_retry_after_a_failed_write_needs_a_new_grant() {
    let dir = dw_testutil::private_tempdir();
    let f = Fixture::signing(dir.path(), &["carol"]);
    let net = Arc::new(FakeNet::available(false).failing());
    let grant = f.grant(NAME_FEE_BOUND);
    assert_eq!(
        f.register(&net, "alice2", &grant).unwrap_err().code(),
        "platform.unavailable"
    );
    assert_eq!(net.submits(), 1);
    assert_eq!(
        f.register(&net, "alice2", &grant).unwrap_err().code(),
        "platform.grant_invalid"
    );
    let short = f.grant(NAME_FEE_BOUND - 1);
    assert_eq!(
        f.register(&net, "alice2", &short).unwrap_err().code(),
        "platform.grant_exceeded"
    );
    assert_eq!(net.submits(), 1);
    // Platform does not show the write, so it may still land: the label
    // stays pending, and a read records nothing.
    assert_eq!(f.prefs().pending, ["alice2"]);
    assert_eq!(f.main_name().as_deref(), Some("carol"));
    assert_eq!(f.prefs().pending, ["alice2"]);
}

/// E0-04 D2: a lease id pays as a grant does, through a call permit
/// charged with the cost; a raw grant runs under a one-shot lease that ends
/// with the call.
#[test]
fn a_name_registers_under_a_lease_or_a_one_shot_lease() {
    let dir = dw_testutil::private_tempdir();
    let f = Fixture::signing(dir.path(), &["carol"]);
    let net = Arc::new(FakeNet::available(false));
    // A lease short of the cost is refused before the write, uncharged.
    let short = f.lease(NAME_FEE_BOUND - 1);
    assert_eq!(
        f.register(&net, "alice2", &short).unwrap_err().platform(),
        Some(&PlatformError::GrantExceeded {
            purpose: BudgetPurpose::Credits,
            needed: NAME_FEE_BOUND,
            remaining: NAME_FEE_BOUND - 1,
        })
    );
    assert_eq!(f.lease_view(&short).budgets[0].spent, 0);
    // An unknown lease is no grant.
    let unknown = format!("lease-{}", "0".repeat(32));
    assert_eq!(
        f.register(&net, "alice2", &unknown).unwrap_err().code(),
        "platform.grant_invalid"
    );
    assert_eq!(net.submits(), 0);

    // A lease that covers it: one write, charged the cost; the lease lives
    // on for the flow's other calls.
    let lease = f.lease(2 * NAME_FEE_BOUND);
    assert_eq!(
        f.register(&net, "alice2", &lease),
        Ok(NameOutcome::Registered)
    );
    let view = f.lease_view(&lease);
    assert_eq!(view.budgets[0].spent, NAME_FEE_BOUND);
    assert_eq!((view.in_flight, view.call_running), (0, false));
    assert!(matches!(view.state, LeaseStateView::Active));

    // A raw grant leaves no lease behind.
    let grant = f.grant(NAME_FEE_BOUND);
    assert_eq!(
        f.register(&net, "alice3", &grant),
        Ok(NameOutcome::Registered)
    );
    assert_eq!(net.submits(), 2);
    let live = f
        .session
        .leases()
        .unwrap()
        .into_iter()
        .filter(|v| !matches!(v.state, LeaseStateView::Ended))
        .count();
    assert_eq!(live, 2, "only the two flow leases");
}

/// Review DP1-03 R2: joining another identity's contest needs its deadline.
#[test]
fn an_unknown_join_deadline_spends_nothing() {
    let dir = dw_testutil::private_tempdir();
    let f = Fixture::signing(dir.path(), &["carol"]);
    let grant = f.grant(u64::MAX);
    let unknown = Arc::new(FakeNet::new(vec![contest_with(vec![id(2)], None)]));
    assert_eq!(
        f.register(&unknown, "alice", &grant).unwrap_err().code(),
        "platform.unavailable"
    );
    let closed = Arc::new(FakeNet::new(vec![contest_with(vec![id(2)], Some(1))]));
    assert_eq!(
        f.register(&closed, "alice", &grant).unwrap_err().code(),
        "name.contest_open"
    );
    assert_eq!(unknown.submits() + closed.submits(), 0);
    assert!(f.grant_unused(&grant));
    assert!(f.prefs().pending.is_empty());

    // An open window: the join goes out.
    let later = crate::events::unix_now() + 80 * 60;
    let open = Arc::new(FakeNet::new(vec![contest_with(vec![id(2)], Some(later))]));
    assert!(matches!(
        f.register(&open, "alice", &grant),
        Ok(NameOutcome::ContestStarted { .. })
    ));
    assert_eq!(open.submits(), 1);
}

/// Platform as [`lookup`] asks it about "a11ce": no domain, `contenders` in its
/// vote state, in as many pages as they fill, and `polls`, by end date (ms) and normalized label, in the
/// list of vote polls (`None`: it does not answer). Every answer is a block
/// of `time_ms`'s.
async fn network(
    contenders: &[Identifier],
    polls: Option<&[(u64, &str)]>,
    time_ms: u64,
) -> dash_sdk::Sdk {
    // Pinned, so that no answer raises it and changes the requests after it.
    let version = PlatformVersion::latest();
    // The mock's own provider reads contracts from files; this one has none.
    let mut sdk = dash_sdk::SdkBuilder::new_mock()
        .with_version(version)
        .with_context_provider(crate::platform::app_sign_net::tests::Recording::default())
        .build()
        .unwrap();
    let dpns =
        dpp::system_data_contracts::load_system_data_contract(SystemDataContract::DPNS, version)
            .unwrap();
    let is = |field: &str, value: &str| WhereClause {
        field: field.into(),
        operator: WhereOperator::Equal,
        value: Value::Text(value.into()),
    };
    let mut domain = DocumentQuery::new(dpns.clone(), DPNS_DOMAIN)
        .unwrap()
        .with_where(is("normalizedParentDomainName", "dash"))
        .with_where(is("normalizedLabel", "a11ce"));
    domain.limit = 1;
    let state = |page: &[Identifier]| Contenders {
        winner: None,
        contenders: page
            .iter()
            .map(|id| {
                let contender = ContenderWithSerializedDocumentV0 {
                    identity_id: *id,
                    serialized_document: None,
                    vote_tally: Some(0),
                };
                (*id, ContenderWithSerializedDocument::V0(contender))
            })
            .collect(),
        abstain_vote_tally: Some(0),
        lock_vote_tally: Some(0),
    };
    let page = |from: Option<(u64, bool)>| {
        let ends = polls
            .unwrap_or_default()
            .iter()
            .filter(|(end, _)| match from {
                None => true,
                Some((at, true)) => *end >= at,
                Some((at, false)) => *end > at,
            });
        VotePollsGroupedByTimestamp(
            ends.map(|(end, label)| {
                let poll = super::super::contest_watch::dpns_poll(label);
                (
                    *end,
                    vec![VotePoll::ContestedDocumentResourceVotePoll(poll)],
                )
            })
            .collect(),
        )
    };
    let mut pages = vec![];
    if let Some(polls) = polls {
        pages.push(None);
        if let Some((last, _)) = polls.last() {
            pages.extend([Some((*last, true)), Some((*last, false))]);
        }
    }
    let mut mock = sdk.mock();
    mock.set_response_time_ms(time_ms);
    mock.expect_fetch(dpns.id(), Some(dpns)).await.unwrap();
    mock.expect_fetch_many::<_, Document, _, Documents>(domain, Some(Documents::default()))
        .await
        .unwrap();
    let mut after = None;
    for page in contenders.chunks(usize::from(DEFAULT_QUERY_LIMIT)) {
        let query = ContestedDocumentVotePollDriveQuery {
            start_at: after,
            ..vote_state_query("a11ce", DEFAULT_QUERY_LIMIT)
        };
        mock.expect_fetch_many::<_, ContenderWithSerializedDocument, _, Contenders>(
            query,
            Some(state(page)),
        )
        .await
        .unwrap();
        after = page.last().map(|id| (id.to_buffer(), false));
    }
    for from in pages {
        let query = VotePollsByEndDateDriveQuery {
            start_time: from,
            end_time: None,
            limit: Some(DEFAULT_QUERY_LIMIT),
            offset: None,
            order_ascending: true,
        };
        mock.expect_fetch_many::<_, VotePoll, _, VotePollsGroupedByTimestamp>(
            query,
            Some(page(from)),
        )
        .await
        .unwrap();
    }
    drop(mock);
    sdk
}

/// What Platform lists a contest under that it left open for good, ms.
const LEFT_OPEN: u64 = i64::MAX as u64;

/// A running contest carries the time of the block its contenders are from,
/// also when the list of ends does not answer, and its end where the list has
/// it: one past its end is still there until it is settled. One the list
/// lacks, as when it began in the block after the list's, has no known end
/// and is never taken as closed.
#[tokio::test]
async fn a_running_contest_is_looked_up_with_its_blocks_time() {
    let on = (&DashNetwork::Mainnet, PlatformVersion::latest());
    let time = 1_800_000_000;
    let soon = (time + 500) * 1000;
    let later = (time + 13 * 24 * 3600) * 1000;
    let read = "platform.unavailable";
    let closed = "name.contest_open";
    for (polls, end, says) in [
        (None, None, Err(read)),
        (Some(vec![]), None, Err(read)),
        (Some(vec![(soon, "b0b")]), None, Err(read)),
        (
            Some(vec![(soon, "a11ce"), (later, "b0b")]),
            Some(soon),
            Err(closed),
        ),
        (
            Some(vec![(soon - 1_000_000, "a11ce")]),
            Some(soon - 1_000_000),
            Err(closed),
        ),
        (Some(vec![(later, "a11ce")]), Some(later), Ok(())),
        (
            Some(vec![(later, "b0b"), (LEFT_OPEN, "a11ce")]),
            Some(LEFT_OPEN),
            Err(closed),
        ),
    ] {
        let sdk = network(&[id(2), id(3)], polls.as_deref(), time * 1000 + 7).await;
        let found = lookup(&sdk, &username_check("alice")).await.unwrap();
        let want = contest_read_at(time, vec![id(2), id(3)], end.map(|ms| ms / 1000));
        assert_eq!(found, want);
        let entry = contest_entry(&found, None, on, 0).map_err(|e| e.code());
        assert_eq!(entry, says, "{end:?}");
    }
}

/// A contest whose contenders fill more than a page is read whole, at the
/// block time its answers carry: an identity on the second page is in the vote
/// already and may ask again after the deadline, as nobody else may.
#[tokio::test]
async fn a_contest_of_more_than_a_page_of_contenders_is_read_whole() {
    let on = (&DashNetwork::Mainnet, PlatformVersion::latest());
    let time = 1_800_000_000;
    let end = time + 24 * 3600;
    let all: Vec<_> = (1..=103).map(id).collect();
    let sdk = network(&all, Some(&[(end * 1000, "a11ce")]), time * 1000 + 7).await;
    let found = lookup(&sdk, &username_check("alice")).await.unwrap();
    assert_eq!(found, contest_read_at(time, all, Some(end)));
    for (who, says) in [
        (Some(id(1)), Ok(())),
        (Some(id(103)), Ok(())),
        (Some(id(104)), Err("name.contest_open")),
        (None, Err("name.contest_open")),
    ] {
        let entry = contest_entry(&found, who.as_ref(), on, 0).map_err(|e| e.code());
        assert_eq!(entry, says, "{who:?}");
    }
}

/// A contest Platform left open for good takes nobody in, though its end is
/// ages away: it is not offered, not paid for and not asked for again. One
/// that began after the block its contenders were read at, as far as two
/// answers can lie apart, stays open.
#[test]
fn a_contest_left_open_for_good_is_closed() {
    let version = PlatformVersion::latest();
    let time = 1_800_000_000;
    for (network, length) in [
        (DashNetwork::Mainnet, 14 * 24 * 3600),
        (DashNetwork::Testnet, 90 * 60),
        (DashNetwork::Regtest, 90 * 60),
    ] {
        let on = (&network, version);
        for (end, open) in [
            (time + length, true),
            (time + length + 62 * 60, true),
            (LEFT_OPEN / 1000, false),
        ] {
            let what = format!("{network:?}, {end}");
            let found = contest_read_at(time, vec![id(2)], Some(end));
            let entry = contest_entry(&found, None, on, time).map_err(|e| e.code());
            let want = if open {
                Ok(())
            } else {
                Err("name.contest_open")
            };
            assert_eq!(entry, want, "{what}");
            let joinable = |own| match shown_availability(found.clone(), own, on, time) {
                NameAvailability::ContestOpen { joinable, .. } => joinable,
                other => panic!("{what}: {other:?}"),
            };
            assert_eq!(joinable(&[]), Some(open), "{what}");
            assert_eq!(joinable(&[id(2)]), Some(true), "{what}: its contender");
        }
    }

    let dir = dw_testutil::private_tempdir();
    let f = Fixture::signing(dir.path(), &["carol"]);
    f.cut_short(&["alice"], &["alice"]);
    let end = Some(LEFT_OPEN / 1000);
    let net = Arc::new(FakeNet::new(vec![contest_with(vec![id(2)], end)]));
    let grant = f.grant(u64::MAX);
    assert_eq!(
        f.register(&net, "alice", &grant).unwrap_err().code(),
        "name.contest_open"
    );
    assert_eq!(net.submits(), 0);
    assert!(f.grant_unused(&grant));
    assert!(f.prefs().pending.is_empty());
}

/// A join whose reply was lost is never settled as closed on contenders read
/// before the deadline, however late it is by now: a registration's step asks
/// again, and a press, which spends nothing on a node that lags, keeps the
/// label for the next one.
#[test]
fn a_join_older_contenders_lack_is_not_dropped() {
    for call in [NameCall::Step, NameCall::Press] {
        let dir = dw_testutil::private_tempdir();
        let f = Fixture::signing(dir.path(), &["carol"]);
        f.cut_short(&["alice"], &["alice"]);
        let past = -20 * 60;
        let me = Identifier::from(IDENTITY);
        let net = Arc::new(
            FakeNet::new(vec![
                closing(&f, vec![id(2)], past, past - 60),
                closing(&f, vec![id(2), me], past, 0),
            ])
            .failing(),
        );
        let lease = f.lease(u64::MAX);
        let ask = || f.register_as(call, &net, "alice", &lease);
        if call == NameCall::Press {
            assert_eq!(ask(), Err(NameError::ContestOpen));
            assert_eq!(f.prefs().pending, ["alice"]);
            assert_eq!(net.submits(), 0);
        }
        assert!(matches!(ask(), Ok(NameOutcome::ContestStarted { .. })));
        assert_eq!(net.submits(), u32::from(call == NameCall::Step));
        assert!(f.prefs().pending.is_empty());
        assert_eq!(f.prefs().contested.as_deref(), Some("alice"));
    }
}

/// `contenders`' contest that stops taking new ones in `left` seconds by this
/// machine's clock, as a node reads it whose block is `ahead` of that clock.
fn closing(f: &Fixture, contenders: Vec<Identifier>, left: i64, ahead: i64) -> Lookup {
    let now = crate::events::unix_now();
    let rest = now - join_deadline(now, &f.session.network, PlatformVersion::latest());
    contest_read_at(
        now.checked_add_signed(ahead).unwrap(),
        contenders,
        now.checked_add_signed(left).map(|until| until + rest),
    )
}

/// What a name paid for with `spend` comes to: whether it was asked for. A
/// refusal is for the closed vote, spends nothing and leaves nothing pending.
fn joins(f: &Fixture, call: NameCall, found: Lookup, spend: &str) -> bool {
    let net = Arc::new(FakeNet::new(vec![found]));
    let done = f.register_as(call, &net, "alice", spend);
    let joined = match done {
        Ok(NameOutcome::ContestStarted { .. }) => true,
        Err(NameError::ContestOpen) => false,
        other => panic!("{other:?}"),
    };
    assert_eq!(net.submits(), u32::from(joined));
    assert!(f.prefs().pending.is_empty());
    joined
}

/// The name step of a registration whose identity is paid for goes by the
/// network's time alone, whatever this machine's clock says: nothing is spent
/// after the deadline, and a name paid for is not refused before it.
#[test]
fn a_name_step_goes_by_the_networks_time() {
    // The join deadline is half an hour away for a slow clock, or was as long
    // ago for a fast one.
    for (left, ahead, open) in [(1800, 3600, false), (-1800, -3600, true)] {
        let dir = dw_testutil::private_tempdir();
        let f = Fixture::signing(dir.path(), &["carol"]);
        let lease = f.lease(u64::MAX);
        let found = closing(&f, vec![id(2)], left, ahead);
        assert_eq!(joins(&f, NameCall::Step, found, &lease), open);
    }
}

/// A press that pays for a name from the identity's credits spends now: it is
/// refused past the deadline by the later of the two times, so a node that lags
/// lets none through late. Under a lease too.
#[test]
fn a_press_goes_by_the_later_of_the_two_times() {
    for (left, ahead, open) in [
        (900, 0, true),
        (900, -1800, true),
        (-900, -1800, false),
        (900, 1800, false),
    ] {
        let dir = dw_testutil::private_tempdir();
        let f = Fixture::signing(dir.path(), &["carol"]);
        let found = || closing(&f, vec![id(2)], left, ahead);
        if !open {
            let lease = f.lease(u64::MAX);
            assert!(!joins(&f, NameCall::Press, found(), &lease));
        }
        let grant = f.grant(u64::MAX);
        assert_eq!(joins(&f, NameCall::Press, found(), &grant), open);
        assert_eq!(f.grant_unused(&grant), !open);
    }
}

/// Which of the two an entry point is. The name is the identity's already, so
/// neither asks the network.
#[test]
fn a_users_call_is_a_press_and_a_registrations_a_step() {
    let dir = dw_testutil::private_tempdir();
    let f = Fixture::signing(dir.path(), &["carol"]);
    let calls = || std::mem::take(&mut *f.session.platform.name_calls.lock().unwrap());
    let press = |spend| {
        let dp = f.dp();
        let done = dp.register_name(identity_id(), "carol".into(), spend);
        assert_eq!(f.engine.block_on(done), Ok(NameOutcome::Registered));
        assert_eq!(calls(), [NameCall::Press]);
    };
    press(f.grant(u64::MAX));
    press(f.lease(u64::MAX));
    let lease = (f.session.lease_for(&f.wallet, &f.lease(u64::MAX)))
        .unwrap()
        .unwrap();
    let step =
        DashPay::register_name_for_flow(&f.session, f.wallet, IDENTITY.into(), "carol", lease);
    assert_eq!(f.engine.block_on(step), Ok(NameOutcome::Registered));
    assert_eq!(calls(), [NameCall::Step]);
}

/// This machine's clock refuses a press but proves nothing: a label whose write
/// may be out stays pending until the network's time is past the deadline, and
/// an identity that is in the vote is still told so.
#[test]
fn a_press_refused_by_this_machines_clock_forgets_no_label() {
    let dir = dw_testutil::private_tempdir();
    let f = Fixture::signing(dir.path(), &["carol"]);
    let margin = i64::try_from(CLOSED_MARGIN).unwrap();
    let past = -2 * margin;
    f.cut_short(&["alice"], &["alice"]);
    let ask = |contenders, ahead| {
        let net = Arc::new(FakeNet::new(vec![closing(&f, contenders, past, ahead)]));
        let done = f.register(&net, "alice", "no grant");
        assert_eq!(net.submits(), 0);
        done
    };
    assert_eq!(ask(vec![id(2)], past - 60), Err(NameError::ContestOpen));
    assert_eq!(f.prefs().pending, ["alice"]);
    // By the network's time alone it is final.
    assert_eq!(ask(vec![id(2)], 0), Err(NameError::ContestOpen));
    assert!(f.prefs().pending.is_empty());

    f.cut_short(&["alice"], &["alice"]);
    assert!(matches!(
        ask(vec![id(2), IDENTITY.into()], past - 60),
        Ok(NameOutcome::ContestStarted { .. })
    ));
    assert_eq!(f.prefs().contested.as_deref(), Some("alice"));
}

/// An identity that owns `carol2` and contends for `alice`.
fn contending(dir: &Path) -> Fixture {
    let f = Fixture::signing(dir, &["carol2"]);
    f.contend("alice");
    assert_eq!(f.main_name().as_deref(), Some("carol2"));
    f
}

fn taken_by(owner: Option<String>) -> Lookup {
    Lookup::verdict(NameAvailability::Taken { owner })
}

/// Review DP1-03 R3: every path on which Platform shows a temporary name
/// records it.
#[test]
fn a_temporary_name_is_recorded_on_every_path() {
    // Cut short after the library listed it: not a name until Platform
    // says so, then the temporary name.
    let dir = dw_testutil::private_tempdir();
    let f = contending(dir.path());
    f.cut_short(&["alice2"], &["alice2"]);
    assert_eq!(f.main_name().as_deref(), Some("carol2"));
    let net = Arc::new(FakeNet::new(vec![taken_by(me())]));
    assert_eq!(
        f.register(&net, "alice2", "no grant"),
        Ok(NameOutcome::Registered)
    );
    assert_eq!(f.main_name().as_deref(), Some("alice2"));
    assert!(f.prefs().pending.is_empty());

    // Platform has it, the wallet does not, and no write of it was the
    // engine's: a name, not the temporary name.
    let dir = dw_testutil::private_tempdir();
    let f = contending(dir.path());
    assert_eq!(
        f.register(&net, "alice2", "no grant"),
        Ok(NameOutcome::Registered)
    );
    assert_eq!(f.labels().0, ["carol2", "alice2"]);
    assert_eq!(f.prefs().temporary, None);
    assert_eq!(f.main_name().as_deref(), Some("carol2"));

    // The write landed but its confirmation failed.
    let dir = dw_testutil::private_tempdir();
    let f = contending(dir.path());
    let net = Arc::new(
        FakeNet::new(vec![
            Lookup::verdict(NameAvailability::Available {
                contested: false,
                vote_poll_ms: None,
            }),
            taken_by(me()),
        ])
        .failing(),
    );
    let grant = f.grant(NAME_FEE_BOUND);
    assert_eq!(
        f.register(&net, "alice2", &grant),
        Ok(NameOutcome::Registered)
    );
    assert_eq!(net.submits(), 1);
    assert_eq!(f.main_name().as_deref(), Some("alice2"));
    assert!(f.prefs().pending.is_empty());

    // Another identity took it meanwhile: nothing stays pending.
    let dir = dw_testutil::private_tempdir();
    let f = contending(dir.path());
    let net = Arc::new(
        FakeNet::new(vec![
            Lookup::verdict(NameAvailability::Available {
                contested: false,
                vote_poll_ms: None,
            }),
            taken_by(b58(2)),
        ])
        .failing(),
    );
    let grant = f.grant(NAME_FEE_BOUND);
    assert_eq!(f.register(&net, "alice2", &grant), Err(NameError::Taken));
    assert!(f.prefs().pending.is_empty());
    assert_eq!(f.main_name().as_deref(), Some("carol2"));
}

/// Review DP1-03 R3: every path on which Platform shows a contest records
/// it.
#[test]
fn a_contest_is_recorded_on_every_path() {
    let recorded = |f: &Fixture| {
        assert_eq!(f.labels(), (vec!["carol".into()], vec!["a11ce".into()]));
        assert_eq!(f.prefs().contested.as_deref(), Some("alice"));
        assert!(f.prefs().pending.is_empty());
        assert_eq!(f.main_name().as_deref(), Some("carol"));
        // DP1-04: watched, with the end Platform gave.
        let w = f.wallet.to_string();
        let rows = (f.engine)
            .block_on(f.session.appdb_op(move |db| db.wallet_contest_watches(&w)))
            .unwrap();
        let rows: Vec<_> = rows.iter().map(|r| (r.label.as_str(), r.ends_at)).collect();
        assert_eq!(rows, [("alice", 5)]);
    };
    // Platform lists the identity as a contender: no second join.
    let dir = dw_testutil::private_tempdir();
    let f = Fixture::signing(dir.path(), &["carol"]);
    let net = Arc::new(FakeNet::new(vec![contest_with(
        vec![id(2), IDENTITY.into()],
        Some(5),
    )]));
    let grant = f.grant(u64::MAX);
    assert_eq!(
        f.register(&net, "alice", &grant),
        Ok(NameOutcome::ContestStarted { ends_at: Some(5) })
    );
    assert_eq!(net.submits(), 0);
    assert!(f.grant_unused(&grant));
    recorded(&f);

    // The join landed but its confirmation failed.
    let dir = dw_testutil::private_tempdir();
    let f = Fixture::signing(dir.path(), &["carol"]);
    let net = Arc::new(
        FakeNet::new(vec![
            Lookup::verdict(NameAvailability::Available {
                contested: true,
                vote_poll_ms: None,
            }),
            contest_with(vec![IDENTITY.into()], Some(5)),
        ])
        .failing(),
    );
    let grant = f.grant(u64::MAX);
    assert_eq!(
        f.register(&net, "alice", &grant),
        Ok(NameOutcome::ContestStarted { ends_at: Some(5) })
    );
    assert_eq!(net.submits(), 1);
    recorded(&f);

    // A contest the identity won shows as its name.
    let net = Arc::new(FakeNet::new(vec![taken_by(me())]));
    assert_eq!(
        f.register(&net, "alice", "no grant"),
        Ok(NameOutcome::Registered)
    );
    assert_eq!(f.labels(), (vec!["carol".into(), "alice".into()], vec![]));
    assert_eq!(f.main_name().as_deref(), Some("alice"));

    // #1771: a contest for another label keeps the won one main.
    let net = Arc::new(FakeNet::new(vec![contest_with(
        vec![IDENTITY.into()],
        Some(9),
    )]));
    let grant = f.grant(u64::MAX);
    assert_eq!(
        f.register(&net, "bobby", &grant),
        Ok(NameOutcome::ContestStarted { ends_at: Some(9) })
    );
    assert_eq!(f.prefs().contested.as_deref(), Some("bobby"));
    assert_eq!(f.prefs().won.as_deref(), Some("alice"));
    assert_eq!(f.main_name().as_deref(), Some("alice"));
}

/// Review DP1-03 r2 R2-1: a contested label the library listed after its
/// write may be a running contest, so it is no name and no pick until
/// Platform shows the identity owns it.
#[test]
fn a_pending_label_is_not_owned_until_platform_says_so() {
    let dir = dw_testutil::private_tempdir();
    let f = Fixture::signing(dir.path(), &[]);
    f.cut_short(&["alice"], &["alice"]);
    assert_eq!(f.main_name(), None);
    assert_eq!(f.pick("alice").unwrap_err().code(), "invalid_argument");

    // A marketplace row is Platform's word that the identity owns it.
    f.give_rows(vec![row(
        1,
        "alice",
        DpnsNameSaleStatus::Owned,
        Some(9),
        None,
    )]);
    assert_eq!(f.main_name().as_deref(), Some("alice"));
    assert_eq!(f.pick("alice"), Ok(()));

    // So is a domain document, on a retry.
    let dir = dw_testutil::private_tempdir();
    let f = Fixture::signing(dir.path(), &[]);
    f.cut_short(&["alice"], &["alice"]);
    let net = Arc::new(FakeNet::new(vec![taken_by(me())]));
    assert_eq!(
        f.register(&net, "alice", "no grant"),
        Ok(NameOutcome::Registered)
    );
    assert!(f.prefs().pending.is_empty());
    assert_eq!(f.main_name().as_deref(), Some("alice"));
    assert_eq!(f.pick("alice"), Ok(()));
}

/// Review DP1-03 r2 R2-2: a registration asks Platform about the
/// identity's earlier cut-short writes before it classifies its own label,
/// and a retry derives its kind from Platform's state now.
#[test]
fn a_cut_short_contest_is_concluded_before_the_next_name() {
    let dir = dw_testutil::private_tempdir();
    let f = Fixture::signing(dir.path(), &["carol2"]);
    f.give_rows(vec![row(
        1,
        "carol2",
        DpnsNameSaleStatus::Owned,
        Some(100),
        None,
    )]);
    f.cut_short(&["alice"], &["alice"]);
    let net = Arc::new(
        FakeNet::available(false)
            .script("alice", vec![contest_with(vec![IDENTITY.into()], Some(5))]),
    );
    let grant = f.grant(NAME_FEE_BOUND);
    assert_eq!(
        f.register(&net, "alice2", &grant),
        Ok(NameOutcome::Registered)
    );
    assert_eq!(
        f.labels(),
        (vec!["carol2".into(), "alice2".into()], vec!["a11ce".into()])
    );
    let prefs = f.prefs();
    assert_eq!(prefs.contested.as_deref(), Some("alice"));
    assert_eq!(prefs.temporary.as_deref(), Some("alice2"));
    assert!(prefs.pending.is_empty());
    assert_eq!(f.main_name().as_deref(), Some("alice2"));
}

/// A contested cut-short write Platform cannot place yet leaves a plain
/// registration unclassifiable: refused before anything is spent.
#[test]
fn an_unplaced_contest_holds_back_the_next_plain_name() {
    let dir = dw_testutil::private_tempdir();
    let f = Fixture::signing(dir.path(), &["carol2"]);
    f.cut_short(&["alice"], &["alice"]);
    let crowded: Vec<Identifier> = (100..200).map(id).collect();
    for found in [
        Lookup::verdict(NameAvailability::Unknown),
        contest_with(vec![id(2)], None),
        contest_with(crowded, Some(crate::events::unix_now() + 80 * 60)),
    ] {
        let net = Arc::new(FakeNet::available(false).script("alice", vec![found]));
        let grant = f.grant(NAME_FEE_BOUND);
        assert_eq!(
            f.register(&net, "alice2", &grant).unwrap_err().code(),
            "platform.unavailable"
        );
        assert_eq!(net.submits(), 0);
        assert!(f.grant_unused(&grant));
        assert_eq!(f.prefs().pending, ["alice"]);
    }
}

/// A write cut short in a vote that is over never joined it, so it does not
/// hold back another name for the same identity.
#[test]
fn a_vote_that_is_over_does_not_hold_back_another_name() {
    let dir = dw_testutil::private_tempdir();
    let f = Fixture::signing(dir.path(), &[]);
    f.cut_short(&["alice"], &["alice"]);
    let net = Arc::new(
        FakeNet::available(false).script("alice", vec![contest_with(vec![id(2)], Some(1))]),
    );
    let grant = f.grant(u64::MAX);
    assert_eq!(
        f.register(&net, "alice", &grant).unwrap_err().code(),
        "name.contest_open"
    );
    assert_eq!(net.submits(), 0);
    assert!(f.prefs().pending.is_empty());
    assert_eq!(
        f.register(&net, "alice2", &grant),
        Ok(NameOutcome::Registered)
    );
    assert_eq!(f.main_name().as_deref(), Some("alice2"));
}

/// A contest Platform shows closed is forgotten only well past its join
/// deadline (DAPI nodes lag); just after it, the intent stays.
#[test]
fn a_contest_just_closed_keeps_the_intent() {
    let dir = dw_testutil::private_tempdir();
    let f = Fixture::signing(dir.path(), &["carol"]);
    f.cut_short(&["alice"], &["alice"]);
    let now = crate::events::unix_now();
    let lag = now - join_deadline(now, &f.session.network, PlatformVersion::latest());
    // The join deadline was a minute ago.
    let net = Arc::new(FakeNet::new(vec![contest_with(
        vec![id(2)],
        Some(now + lag - 60),
    )]));
    assert_eq!(
        f.register(&net, "alice", "no grant").unwrap_err().code(),
        "name.contest_open"
    );
    assert_eq!(f.prefs().pending, ["alice"]);
    assert_eq!(net.submits(), 0);
}

/// Review DP1-03 r2 R2-3: a refusal that rests on incomplete evidence keeps
/// the intent; a refusal for good clears it and the copy the library
/// listed. Neither ever becomes `Registered`.
#[test]
fn refusals_never_turn_a_pending_label_into_a_name() {
    // A full vote-state page may hide the identity among the contenders.
    let dir = dw_testutil::private_tempdir();
    let f = Fixture::signing(dir.path(), &[]);
    f.cut_short(&["alice"], &["alice"]);
    let crowded: Vec<Identifier> = (100..200).map(id).collect();
    let net = Arc::new(FakeNet::new(vec![contest_with(crowded, Some(5))]));
    for _ in 0..2 {
        assert_eq!(
            f.register(&net, "alice", "no grant").unwrap_err().code(),
            "name.contest_open"
        );
        assert_eq!(f.prefs().pending, ["alice"]);
        assert_eq!(f.main_name(), None);
    }

    for (found, code) in [
        (Lookup::verdict(NameAvailability::Locked), "name.locked"),
        (taken_by(b58(2)), "name.taken"),
        (contest_with(vec![id(2)], Some(1)), "name.contest_open"),
    ] {
        let dir = dw_testutil::private_tempdir();
        let f = Fixture::signing(dir.path(), &["carol"]);
        f.cut_short(&["alice"], &["alice"]);
        let net = Arc::new(FakeNet::new(vec![found]));
        for _ in 0..2 {
            assert_eq!(
                f.register(&net, "alice", "no grant").unwrap_err().code(),
                code
            );
            assert!(f.prefs().pending.is_empty(), "{code}");
            assert_eq!(f.labels(), (vec!["carol".into()], vec![]), "{code}");
            assert_eq!(f.main_name().as_deref(), Some("carol"));
        }
        assert_eq!(net.submits(), 0);
    }
}

#[test]
fn an_owned_contested_name_is_not_a_won_contest() {
    let dir = dw_testutil::private_tempdir();
    let f = Fixture::signing(dir.path(), &["carol", "alice"]);
    f.contend("bob");
    f.set_pref(PREF_CONTESTED_NAME, "bob");
    let net = Arc::new(offline());
    assert_eq!(
        f.register(&net, "alice", "no grant"),
        Ok(NameOutcome::Registered)
    );
    assert_eq!(f.prefs().contested.as_deref(), Some("bob"));
    assert_eq!(f.main_name().as_deref(), Some("carol"));
}

/// One identity's registrations run one at a time.
#[test]
fn registrations_of_one_identity_are_serial() {
    let dir = dw_testutil::private_tempdir();
    let f = Fixture::signing(dir.path(), &["carol"]);
    let locks = identity_locks(f.wallet, IDENTITY.into());
    let held = f.engine.block_on(async { locks.write.lock().await });
    let ask = Registration {
        wallet_id: f.wallet,
        identity: IDENTITY.into(),
        label: "carol".into(),
        check: valid_label("carol").unwrap(),
        ours: false,
    };
    let (session, dp) = (Arc::clone(&f.session), f.dp());
    let call = f.session.rt.spawn(async move {
        dp.on_wallet(move |_, _, wallet| async move {
            DashPay::register(
                &offline(),
                &session,
                &wallet,
                ask,
                NameAuthority::Grant("no grant".into()),
                NameCall::Press,
            )
            .await
        })
        .await
    });
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert!(!call.is_finished());
    // Reads do not wait for a registration.
    assert_eq!(f.main_name().as_deref(), Some("carol"));
    drop(held);
    assert_eq!(
        f.engine.block_on(call).unwrap(),
        Ok(NameOutcome::Registered)
    );
}

/// Settling never writes the user's pick.
#[test]
fn settling_keeps_the_pick() {
    let dir = dw_testutil::private_tempdir();
    let f = contending(dir.path());
    f.engine
        .block_on(f.dp().set_main_name(identity_id(), Some("carol2".into())))
        .unwrap();
    let net = Arc::new(FakeNet::available(false));
    let grant = f.grant(NAME_FEE_BOUND);
    assert_eq!(
        f.register(&net, "alice2", &grant),
        Ok(NameOutcome::Registered)
    );
    let prefs = f.prefs();
    assert_eq!(prefs.pick.as_deref(), Some("carol2"));
    assert_eq!(prefs.temporary.as_deref(), Some("alice2"));
    assert_eq!(f.main_name().as_deref(), Some("carol2"));
}

/// Review DP1-03 R5: the rows reach DP1-05's `identities()` through its
/// cache, which applies the same rule and filter as `main_name`.
#[test]
fn identities_show_the_main_name_main_name_does() {
    let dir = dw_testutil::private_tempdir();
    let f = Fixture::signing(dir.path(), &["carol", "bob"]);
    f.cut_short(&["alice"], &["alice"]);
    let shown = || {
        let s = live_identities(&f.dp()).remove(0);
        (s.names, s.main_name)
    };
    assert_eq!(
        shown(),
        (vec!["carol".into(), "bob".into()], Some("carol".into()))
    );
    assert_eq!(f.main_name().as_deref(), Some("carol"));
    assert_eq!(f.pick("alice").unwrap_err().code(), "invalid_argument");

    f.pick("bob").unwrap();
    assert_eq!(shown().1.as_deref(), Some("bob"));
    assert_eq!(f.main_name().as_deref(), Some("bob"));
    assert_eq!(f.prefs().pick.as_deref(), Some("bob"));
}

/// Review DP1-03 r3 R3-1 (DEC-124): with no choices cache (a failed load, a
/// wallet forgotten and not yet reloaded) `identities()` still hides a label
/// whose write may be in flight: the database says so on every call.
#[test]
fn a_missing_cache_shows_no_pending_name() {
    let dir = dw_testutil::private_tempdir();
    let f = Fixture::signing(dir.path(), &["carol"]);
    f.cut_short(&["alice"], &["alice"]);
    f.session.platform.recovery.forget(&f.wallet);
    let shown = live_identities(&f.dp()).remove(0);
    assert_eq!(shown.names, ["carol"]);
    assert_eq!(shown.main_name.as_deref(), Some("carol"));
    assert_eq!(f.main_name().as_deref(), Some("carol"));
    assert_eq!(f.pick("alice").unwrap_err().code(), "invalid_argument");
}

/// Review DP1-03 r3 R3-2 (DEC-124): a snapshot taken while a label was
/// pending, read after Platform refused it, does not bring it back.
#[test]
fn an_older_snapshot_shows_no_refused_name() {
    let dir = dw_testutil::private_tempdir();
    let f = Fixture::signing(dir.path(), &["carol"]);
    f.cut_short(&["alice"], &["alice"]);
    let shown = || {
        let s = live_identities(&f.dp()).remove(0);
        (s.names, s.main_name)
    };
    let carol = (vec!["carol".to_string()], Some("carol".to_string()));
    // The snapshot this takes holds the library's provisional `alice`.
    assert_eq!(shown(), carol);
    let net = Arc::new(FakeNet::new(vec![Lookup::verdict(
        NameAvailability::Locked,
    )]));
    assert_eq!(
        f.register(&net, "alice", "no grant").unwrap_err().code(),
        "name.locked"
    );
    assert_eq!(f.labels().0, ["carol"]);
    assert!(f.prefs().pending.is_empty());

    // A writer holds the wallet manager: the older snapshot is read, and it
    // shows no names, `carol` included, until the lock is free (DEC-138).
    f.with_manager_held(|| assert_eq!(f.summary_now(), UPDATING));
    assert_eq!(shown(), carol);
}

/// Review DP1-03 r4 R4-1 (Sol's `review_r4_split_read_during_contention`):
/// the main-name rows are one SELECT, so no write lands between their
/// reads; and the end state the split read met (a provisional label
/// settled as a contest the identity joined, the older snapshot still
/// holding it) shows no name.
#[test]
fn review_r4_split_read_during_contention() {
    let dir = dw_testutil::private_tempdir();
    let f = Fixture::signing(dir.path(), &[]);
    f.cut_short(&["alice"], &["alice"]);
    let shown = || {
        let s = live_identities(&f.dp()).remove(0);
        (s.names, s.main_name)
    };
    assert_eq!(shown(), (vec![], None));
    let end = crate::events::unix_now() + 24 * 3600;
    let net = Arc::new(FakeNet::new(vec![contest_with(
        vec![IDENTITY.into()],
        Some(end),
    )]));
    assert!(matches!(
        f.register(&net, "alice", "no grant"),
        Ok(NameOutcome::ContestStarted { .. })
    ));
    assert!(f.prefs().pending.is_empty());
    assert_eq!(f.prefs().contested.as_deref(), Some("alice"));
    f.with_manager_held(|| assert_eq!(f.summary_now(), UPDATING));
    assert_eq!(f.main_name(), None);
}

/// Review DP1-03 r4 R4-2 (Sol's `review_r4_two_contenders_in_older_snapshot`):
/// two cut-short contested writes, both settled as contests the identity
/// joined (`bob` by `conclude_others`, then `alice`); the contested-name
/// pref keeps only `alice`, and the older snapshot still shows neither.
#[test]
fn review_r4_two_contenders_in_older_snapshot() {
    let dir = dw_testutil::private_tempdir();
    let f = Fixture::signing(dir.path(), &[]);
    f.cut_short(&["alice", "bob"], &["alice", "bob"]);
    let shown = || {
        let s = live_identities(&f.dp()).remove(0);
        (s.names, s.main_name)
    };
    assert_eq!(shown(), (vec![], None));
    let end = crate::events::unix_now() + 24 * 3600;
    let net = Arc::new(FakeNet::new(vec![contest_with(
        vec![IDENTITY.into()],
        Some(end),
    )]));
    assert!(matches!(
        f.register(&net, "alice", "no grant"),
        Ok(NameOutcome::ContestStarted { .. })
    ));
    assert!(f.prefs().pending.is_empty());
    assert_eq!(f.labels().1.len(), 2);
    f.with_manager_held(|| assert_eq!(f.summary_now(), UPDATING));
    assert_eq!(shown(), (vec![], None));
    assert_eq!(f.main_name(), None);
}

/// Review DP1-03 r5 R5-1 (DEC-138): a name owned, with its marketplace row,
/// when the snapshot was taken, then transferred away. The older snapshot
/// still holds the name and the row saying it was owned; it shows no names.
/// Once the lock is free the live read has it gone.
#[test]
fn review_r5_transferred_name_in_older_snapshot() {
    let dir = dw_testutil::private_tempdir();
    let f = Fixture::signing(dir.path(), &["Al1ce"]);
    f.give_rows(vec![row(
        1,
        "Al1ce",
        DpnsNameSaleStatus::Owned,
        Some(100),
        None,
    )]);
    let owned = (vec!["Al1ce".to_string()], Some("Al1ce".to_string()), false);
    assert_eq!(f.summary(), owned);
    f.give_rows(vec![row(
        1,
        "Al1ce",
        DpnsNameSaleStatus::Transferred { to: id(9) },
        Some(100),
        Some(200),
    )]);
    assert_eq!(f.main_name(), None);
    assert_eq!(f.pick("alice").unwrap_err().code(), "invalid_argument");

    f.with_manager_held(|| assert_eq!(f.summary_now(), UPDATING));
    assert_eq!(f.summary(), (vec![], None, false));
}

/// Review DP1-03 r5 R5-2 (DEC-138): the pick of a name the identity owned,
/// kept after the name left; a later retry of it cut short, then refused
/// for good. The older snapshot holds the provisional copy matching the
/// pick; it shows no names. Once the lock is free the live read shows none
/// either, and the pick stays stored.
#[test]
fn review_r5_retained_pick_and_refused_retry_in_older_snapshot() {
    let dir = dw_testutil::private_tempdir();
    let f = Fixture::signing(dir.path(), &["Al1ce"]);
    f.pick("alice").unwrap();
    assert_eq!(f.prefs().pick.as_deref(), Some("Al1ce"));
    f.with_identity(|m, p| m.set_dpns_names(Vec::new(), p));
    assert_eq!(f.main_name(), None);

    f.cut_short(&["alice"], &["Al1ce"]);
    assert_eq!(f.summary(), (vec![], None, false));
    let net = Arc::new(FakeNet::new(vec![Lookup::verdict(
        NameAvailability::Locked,
    )]));
    assert_eq!(
        f.register(&net, "alice", "no grant").unwrap_err().code(),
        "name.locked"
    );
    assert_eq!(f.labels().0, Vec::<String>::new());
    assert_eq!(f.prefs().refused, ["alice"]);

    f.with_manager_held(|| assert_eq!(f.summary_now(), UPDATING));
    assert_eq!(f.summary(), (vec![], None, false));
    assert_eq!(f.main_name(), None);
    assert_eq!(f.prefs().pick.as_deref(), Some("Al1ce"));
}

/// The race the desktop gate met after DP1-03: a read while a sync pass
/// holds the wallet manager comes from the older snapshot and shows no
/// names. The tests' live read (`live_identities`) waits that writer out
/// rather than compare the snapshot's.
#[test]
fn the_live_read_waits_out_a_writer_holding_the_manager() {
    let dir = dw_testutil::private_tempdir();
    let f = Fixture::signing(dir.path(), &["carol"]);
    let carol = (vec!["carol".to_string()], Some("carol".to_string()), false);
    assert_eq!(f.summary(), carol);

    let manager = f.session.manager().unwrap();
    let held = f
        .engine
        .block_on(manager.wallet_manager_arc().write_owned());
    let (release, released) = std::sync::mpsc::channel::<()>();
    let writer = std::thread::spawn(move || {
        released.recv().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        drop(held);
    });
    assert_eq!(f.summary_now(), UPDATING);
    release.send(()).unwrap();
    assert_eq!(f.summary(), carol);
    writer.join().unwrap();
}

/// #263: the identity's names read, for a wallet gone from the manager,
/// fails; no panic.
#[test]
fn names_of_a_wallet_gone_from_the_manager_do_not_panic() {
    use crate::wallet_read::gone_tests::{assert_gone, detached};
    let d = detached();
    let identity = Identifier::from([1; 32]);
    let r = (d.engine).block_on(own_names(&d.wallet, &identity, &MainNamePrefs::default()));
    assert_gone(r.map(drop).map_err(|e| e.code()));
}

/// #263: a names edit, for a wallet gone from the manager, fails; no panic.
#[test]
fn a_names_edit_of_a_wallet_gone_from_the_manager_does_not_panic() {
    use crate::wallet_read::gone_tests::{assert_gone, detached};
    let d = detached();
    let ask = Registration {
        wallet_id: d.id,
        identity: Identifier::from([1; 32]),
        label: "carol".into(),
        check: valid_label("carol").unwrap(),
        ours: false,
    };
    let r = (d.engine).block_on(DashPay::edit_names(&d.wallet, &ask, |_, _| {}));
    assert_gone(r.map_err(|e| e.code()));
}

/// Adding a second username to an identity that already owns one charges
/// the fee budget once, keeps the original username as primary until the
/// user switches it, and treats a repeat call as idempotent without spending
/// another grant.
#[test]
fn second_name_charges_fees_once_and_preserves_primary_until_chosen() {
    let dir = dw_testutil::private_tempdir();
    let mut f = Fixture::signing(dir.path(), &["alice"]);
    f.with_identity(|m, p| {
        m.set_dpns_names(
            vec![DpnsNameInfo {
                label: "alice".into(),
                acquired_at: Some(1_000),
            }],
            p,
        );
    });
    let net = Arc::new(FakeNet::available(false).balance(10 * NAME_FEE_BOUND));

    let lease = f.lease(2 * NAME_FEE_BOUND);
    assert_eq!(
        f.register(&net, "alice2", &lease),
        Ok(NameOutcome::Registered)
    );
    assert_eq!(net.submits(), 1);
    assert_eq!(f.lease_view(&lease).budgets[0].spent, NAME_FEE_BOUND);
    assert_eq!(f.labels().0, ["alice", "alice2"]);
    assert_eq!(f.main_name().as_deref(), Some("alice"));
    assert_eq!(
        f.summary(),
        (
            vec!["alice".to_string(), "alice2".to_string()],
            Some("alice".to_string()),
            false,
        )
    );

    // Repeating the second name (or the first) spends no grant and sends no write.
    let fresh = f.grant(NAME_FEE_BOUND);
    assert_eq!(
        f.register(&net, "alice2", &fresh),
        Ok(NameOutcome::Registered)
    );
    assert_eq!(
        f.register(&net, "alice", &fresh),
        Ok(NameOutcome::Registered)
    );
    assert_eq!(net.submits(), 1);
    assert!(f.grant_unused(&fresh));
    assert_eq!(f.lease_view(&lease).budgets[0].spent, NAME_FEE_BOUND);

    // Switching primary to the second name persists across a session reopen.
    f.pick("alice2").unwrap();
    assert_eq!(f.main_name().as_deref(), Some("alice2"));
    assert_eq!(f.summary().1.as_deref(), Some("alice2"));
    f.reopen();
    assert_eq!(f.main_name().as_deref(), Some("alice2"));
    assert_eq!(f.summary().1.as_deref(), Some("alice2"));
}

/// Every refusal code on a second-name registration rejects before
/// redeeming the grant or touching the existing username.
#[test]
fn second_name_refusal_codes_leave_existing_name_and_grant_intact() {
    let dir = dw_testutil::private_tempdir();
    let f = Fixture::signing(dir.path(), &["alice"]);
    let grant = f.grant(NAME_FEE_BOUND);

    // Invalid label (offline, through the public API).
    let net = Arc::new(FakeNet::available(false));
    assert_eq!(
        f.code(
            f.dp()
                .register_name(identity_id(), "-bad".into(), grant.clone())
        ),
        "name.invalid"
    );
    assert!(f.grant_unused(&grant));

    // Taken by another identity.
    let taken = Arc::new(FakeNet::new(vec![taken_by(b58(9))]));
    assert_eq!(
        f.register(&taken, "bob2", &grant).unwrap_err().code(),
        "name.taken"
    );
    assert!(f.grant_unused(&grant));

    // Locked by a prior vote.
    let locked = Arc::new(FakeNet::new(vec![Lookup::verdict(
        NameAvailability::Locked,
    )]));
    assert_eq!(
        f.register(&locked, "satoshi", &grant).unwrap_err().code(),
        "name.locked"
    );
    assert!(f.grant_unused(&grant));

    // Running contest past its join deadline.
    let closed = Arc::new(FakeNet::new(vec![contest_with(
        vec![id(9)],
        Some(crate::events::unix_now().saturating_sub(60)),
    )]));
    assert_eq!(
        f.register(&closed, "charlie", &grant).unwrap_err().code(),
        "name.contest_open"
    );
    assert!(f.grant_unused(&grant));

    // Insufficient credits on the identity.
    let poor = Arc::new(FakeNet::available(false).balance(NAME_FEE_BOUND - 1));
    assert_eq!(
        f.register(&poor, "alice2", &grant).unwrap_err().code(),
        "platform.insufficient_credits"
    );
    assert!(f.grant_unused(&grant));

    // Grant cap below required credits.
    let small = f.grant(NAME_FEE_BOUND - 1);
    assert_eq!(
        f.register(&net, "alice2", &small).unwrap_err().code(),
        "platform.grant_exceeded"
    );
    assert!(f.grant_unused(&small));

    // Invalid grant id.
    assert_eq!(
        f.register(&net, "alice2", "not-a-grant")
            .unwrap_err()
            .code(),
        "platform.grant_invalid"
    );

    assert_eq!(
        net.submits() + taken.submits() + locked.submits() + closed.submits() + poor.submits(),
        0
    );
    assert_eq!(f.labels().0, ["alice"]);
    assert_eq!(f.main_name().as_deref(), Some("alice"));

    // A keyless identity that already owns a name is refused with identity.keys_missing.
    let dir2 = dw_testutil::private_tempdir();
    let keyless = Fixture::new(dir2.path(), &["alice"]);
    assert_eq!(
        keyless
            .register(&net, "alice2", "no grant")
            .unwrap_err()
            .code(),
        "identity.keys_missing"
    );
    assert_eq!(net.submits(), 0);
}

/// Concurrent second-name registrations for one identity serialize on its
/// write lock so identity-contract nonces advance cleanly (preorder then
/// domain per name) with zero overlapping submits.
#[test]
fn second_name_concurrent_writes_serialize_identity_nonces() {
    use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

    struct NonceTrackingNet {
        in_flight: AtomicU32,
        max_in_flight: AtomicU32,
        nonce: AtomicU64,
        recorded: Mutex<Vec<(String, u64, u64)>>,
    }

    impl NameNet for NonceTrackingNet {
        fn version(&self) -> &PlatformVersion {
            PlatformVersion::latest()
        }

        async fn lookup(&self, check: &UsernameCheck) -> Result<Lookup, PlatformError> {
            Ok(Lookup::verdict(NameAvailability::Available {
                contested: check.contested,
                vote_poll_ms: None,
            }))
        }

        async fn contest_end(&self, _: &str) -> Option<u64> {
            None
        }

        async fn balance(&self, _: Identifier) -> Result<Option<u64>, PlatformError> {
            Ok(Some(10 * NAME_FEE_BOUND))
        }

        async fn submit(
            &self,
            _: &PlatformWallet,
            _: Identifier,
            label: &str,
            _: Option<u64>,
            _: &VaultIdentitySigner,
        ) -> Result<(), PlatformError> {
            let now = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_in_flight.fetch_max(now, Ordering::SeqCst);
            let preorder_nonce = self.nonce.fetch_add(1, Ordering::SeqCst) + 1;
            tokio::time::sleep(std::time::Duration::from_millis(60)).await;
            let domain_nonce = self.nonce.fetch_add(1, Ordering::SeqCst) + 1;
            self.recorded
                .lock()
                .unwrap()
                .push((label.to_owned(), preorder_nonce, domain_nonce));
            self.in_flight.fetch_sub(1, Ordering::SeqCst);
            Ok(())
        }
    }

    let dir = dw_testutil::private_tempdir();
    let f = Fixture::signing(dir.path(), &["alice"]);
    let net = Arc::new(NonceTrackingNet {
        in_flight: AtomicU32::new(0),
        max_in_flight: AtomicU32::new(0),
        nonce: AtomicU64::new(0),
        recorded: Mutex::new(Vec::new()),
    });
    let g1 = f.grant(NAME_FEE_BOUND);
    let g2 = f.grant(NAME_FEE_BOUND);

    let spawn = |label: &'static str, grant: String| {
        let (session, dp, net) = (Arc::clone(&f.session), f.dp(), Arc::clone(&net));
        let wallet_id = f.wallet;
        f.session.rt.spawn(async move {
            dp.on_wallet(move |_, _, wallet| async move {
                let ask = Registration {
                    wallet_id,
                    identity: IDENTITY.into(),
                    label: label.into(),
                    check: valid_label(label)?,
                    ours: false,
                };
                let auth = NameAuthority::of(&session, wallet_id, grant)?;
                DashPay::register(&*net, &session, &wallet, ask, auth, NameCall::Press).await
            })
            .await
        })
    };

    let h1 = spawn("alice2", g1);
    let h2 = spawn("alice3", g2);
    assert_eq!(f.engine.block_on(h1).unwrap(), Ok(NameOutcome::Registered));
    assert_eq!(f.engine.block_on(h2).unwrap(), Ok(NameOutcome::Registered));

    assert_eq!(net.max_in_flight.load(Ordering::SeqCst), 1);
    let recorded = net.recorded.lock().unwrap().clone();
    assert_eq!(recorded.len(), 2);
    // Strict sequential nonces: (1, 2) for the first serialized call, (3, 4) for the second.
    assert_eq!((recorded[0].1, recorded[0].2), (1, 2));
    assert_eq!((recorded[1].1, recorded[1].2), (3, 4));
    let owned = f.labels().0;
    assert_eq!(owned.len(), 3);
    assert!(owned.contains(&"alice".to_string()));
    assert!(owned.contains(&"alice2".to_string()));
    assert!(owned.contains(&"alice3".to_string()));
    assert_eq!(f.main_name().as_deref(), Some("alice"));
}

/// Adding a contested second username budgets the contest fund plus fees
/// once, starts watching the contest, and keeps the existing owned name as
/// primary while voting runs.
#[test]
fn second_name_contested_charges_fund_plus_fees_and_preserves_primary() {
    let dir = dw_testutil::private_tempdir();
    let f = Fixture::signing(dir.path(), &["alice2"]);
    let cost = name_cost(&valid_label("diana").unwrap(), 0, PlatformVersion::latest());
    assert!(cost.fund.is_some());
    let net = Arc::new(FakeNet::available(true).balance(cost.total).ending(12_000));
    let lease = f.lease(cost.total);

    assert_eq!(
        f.register(&net, "diana", &lease),
        Ok(NameOutcome::ContestStarted {
            ends_at: Some(12_000),
        })
    );
    assert_eq!(net.submits(), 1);
    assert_eq!(f.lease_view(&lease).budgets[0].spent, cost.total);
    assert_eq!(f.labels(), (vec!["alice2".into()], vec!["d1ana".into()]));
    assert_eq!(f.main_name().as_deref(), Some("alice2"));
}
