//! A name that goes to a vote takes new contenders only at the start of the
//! vote. A registration for one is refused, or its row stopped, before
//! anything pays for it, whichever balance pays; one already paid for never
//! asks and goes on to its name step.

use dpp::address_funds::PlatformAddress;
use dpp::prelude::Identifier;

use super::invitation::{ClaimScript, claim_lease, claimed_id, invitation_row, stash, worth};
use super::platform::platform_row;
use super::rules::registration_lock;
use super::shielded::{created, ready, shielded_row};
use super::*;
use crate::platform::names::{Lookup, NameAvailability};
use crate::platform::platform_moves::RegisterOutcome;
use crate::platform::registration_ledger::test_views::Views;
use crate::platform::registration_shielded::ShieldedOutcome;

const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;
/// Slack for the clock moving on under a test.
const TICK: i64 = 30;
const CLOSED: &str = "name.contest_open";

/// How a registration is paid for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    Core,
    Platform,
    Shielded,
    Invitation,
    /// Another username for an identity the wallet has; `true`: with an
    /// instant username beside it.
    Existing(bool),
}

/// The ways that pay for an identity.
const PAYING: [Way; 4] = [Way::Core, Way::Platform, Way::Shielded, Way::Invitation];

fn contest(contenders: Vec<Identifier>, ends_at: Option<u64>) -> Lookup {
    Lookup {
        availability: NameAvailability::ContestOpen {
            ends_at,
            contenders: contenders.len() as u32,
            joinable: None,
        },
        contenders,
        read_at: in_secs(0),
    }
}

/// A contest that is over and that Platform left open for good, its winner's
/// document unreadable: its end is a time no block reaches.
fn left_open() -> Lookup {
    contest(vec![[9; 32].into()], Some(i64::MAX as u64 / 1000))
}

fn verdict(availability: NameAvailability) -> Lookup {
    Lookup {
        availability,
        contenders: Vec::new(),
        read_at: 0,
    }
}

fn in_secs(secs: i64) -> u64 {
    crate::events::unix_now().checked_add_signed(secs).unwrap()
}

/// Another identity's contest that stops taking contenders in `secs`, on the
/// network `lib` reads as: mainnet's vote goes on for 7 days after that, a
/// test network's for 45 minutes.
fn joinable_for(lib: &Fake, secs: i64) -> Lookup {
    let rest = if lib.w().mainnet {
        7 * 24 * HOUR
    } else {
        45 * MINUTE
    };
    contest(vec![[9; 32].into()], Some(in_secs(secs + rest)))
}

fn margin(lib: &Fake) -> i64 {
    if lib.w().mainnet { HOUR } else { 10 * MINUTE }
}

fn says(lib: &Fake, found: Result<Lookup, PlatformError>) {
    lib.w().lookup = Some(found);
}

fn existing() -> String {
    flow::b58(&[7; 32].into())
}

/// A wallet that can pay `way`, and what its registration of a contested name
/// asks for.
fn able(f: &Fixture, lib: &Fake, way: Way) -> RegistrationRequest {
    let funding = match way {
        Way::Core => RegistrationFunding::CoreBalance,
        Way::Platform => {
            lib.w().platform = [(PlatformAddress::P2pkh([2; 20]), 9 * COIN * 1000)].into();
            RegistrationFunding::PlatformAddresses {
                funding_credits: 0,
                fee_reserve_credits: 0,
            }
        }
        Way::Shielded => {
            lib.w().shielded = ready();
            RegistrationFunding::Shielded { denomination: 0 }
        }
        Way::Invitation => {
            lib.w().invitation = Some(worth(COIN));
            RegistrationFunding::Invitation {
                link_id: stash(f),
                request_inviter: false,
            }
        }
        Way::Existing(_) => {
            lib.w().identities.push((3, existing()));
            lib.w().identity_balance = 9 * COIN * 1000;
            RegistrationFunding::ExistingIdentity {
                identity: existing(),
            }
        }
    };
    script_the_payment(lib, way);
    RegistrationRequest {
        funding,
        temporary_label: (way != Way::Existing(false)).then(|| PLAIN.into()),
        ..request(CONTESTED)
    }
}

/// The next payment of `way` makes its identity.
fn script_the_payment(lib: &Fake, way: Way) {
    let mut w = lib.w();
    match way {
        Way::Platform => (w.platform_fund)
            .push_back((true, Ok(RegisterOutcome::Registered(platform_identity())))),
        Way::Shielded => (w.shielded_fund)
            .push_back((Some(created()), Ok(ShieldedOutcome::Registered(created())))),
        _ => {}
    }
}

/// Quotes `req`, asks for the quote's grant, and starts under it as a host
/// does; the grant too.
fn begin(
    f: &Fixture,
    lib: &Arc<Fake>,
    mut req: RegistrationRequest,
) -> (Result<String, RegistrationError>, String) {
    let quote = f
        .engine
        .block_on(registration::quote(&**lib, &req))
        .unwrap();
    match &mut req.funding {
        RegistrationFunding::PlatformAddresses {
            funding_credits,
            fee_reserve_credits,
        } => {
            let p = quote.platform.unwrap();
            (*funding_credits, *fee_reserve_credits) = (p.funding_credits, p.fee_reserve_credits);
        }
        RegistrationFunding::Shielded { denomination } => {
            *denomination = quote.readiness.unwrap().denomination.unwrap();
        }
        _ => {}
    }
    let credits = quote.grant.max_credits.max(2 * NAME_CREDITS);
    let grant = f.grant(quote.grant.max_duffs, credits, Credential::None);
    let started = f.engine.block_on(registration::start(
        &f.session,
        f.wallet,
        Arc::clone(lib),
        req,
        grant.clone(),
    ));
    (started, grant)
}

/// Payments asked of the library so far, whatever pays.
fn payments(lib: &Fake) -> usize {
    let w = lib.w();
    w.funds as usize + w.claims as usize + w.platform_asks.len() + w.shielded_asks.len()
}

fn grant_unused(f: &Fixture, grant: &str) -> bool {
    let kind = dw_vault::GrantKind::PlatformOp;
    (f.session.vault())
        .check_grant(grant, kind, Some(&f.wallet.0))
        .is_ok()
}

/// What Platform may say that lets nobody new in, and the start's refusal.
fn refusals(lib: &Fake) -> Vec<(&'static str, Result<Lookup, PlatformError>, &'static str)> {
    let other = vec![Identifier::from([9; 32])];
    let read = "platform.unavailable";
    vec![
        (
            "inside the margin",
            Ok(joinable_for(lib, margin(lib) - TICK)),
            CLOSED,
        ),
        ("after the deadline", Ok(joinable_for(lib, -TICK)), CLOSED),
        (
            "after the deadline, the clock slow",
            Ok(Lookup {
                read_at: in_secs(3 * HOUR),
                ..joinable_for(lib, 2 * HOUR)
            }),
            CLOSED,
        ),
        (
            "after the deadline, the node behind",
            Ok(Lookup {
                read_at: in_secs(-3 * HOUR),
                ..joinable_for(lib, -HOUR)
            }),
            CLOSED,
        ),
        (
            "past its end",
            Ok(contest(other.clone(), Some(in_secs(-HOUR)))),
            CLOSED,
        ),
        ("left open for good", Ok(left_open()), CLOSED),
        ("not in the list of votes", Ok(contest(other, None)), read),
        (
            "no vote state",
            Ok(verdict(NameAvailability::Unknown)),
            read,
        ),
        ("no answer", Err(PlatformError::Unavailable), read),
        ("too late", Err(PlatformError::Timeout), "platform.timeout"),
        (
            "locked",
            Ok(verdict(NameAvailability::Locked)),
            "name.locked",
        ),
        (
            "won",
            Ok(verdict(NameAvailability::Taken {
                owner: Some("somebody".into()),
            })),
            "name.taken",
        ),
    ]
}

/// Every refusal of a start of `way`, on one wallet: nothing is written,
/// paid or taken, and the grant is left. Then the same request while the
/// vote still takes contenders for a little longer than the margin.
fn a_start_is_refused_until_the_vote_is_open(way: Way, mainnet: bool) {
    let f = fixture(false);
    let lib = f.fake();
    lib.w().mainnet = mainnet;
    let req = able(&f, &lib, way);
    for (what, found, code) in refusals(&lib) {
        let what = format!("{way:?}, mainnet {mainnet}, {what}");
        says(&lib, found);
        let (started, grant) = begin(&f, &lib, req.clone());
        assert_eq!(started.map_err(|e| e.code()), Err(code), "{what}");
        assert!(f.rows().is_empty(), "{what}");
        assert_eq!(payments(&lib), 0, "{what}");
        assert_eq!(lib.w().fallbacks_taken, 0, "{what}");
        assert!(lib.w().names.is_empty(), "{what}");
        assert!(grant_unused(&f, &grant), "{what}: the grant is redeemed");
    }
    says(&lib, Ok(joinable_for(&lib, margin(&lib) + TICK)));
    let draft = begin(&f, &lib, req).0.unwrap().parse().unwrap();
    f.settle(draft);
    let row = f.row(draft);
    let what = format!("{way:?}, mainnet {mainnet}: {row:?}");
    assert_eq!(
        (phase(&row), row.error, row.name_error),
        (Phase::Done, None, None),
        "{what}"
    );
    assert!(lib.w().names.iter().any(|(_, l)| l == CONTESTED), "{what}");
}

#[test]
fn a_start_from_the_dash_wallet_needs_an_open_vote() {
    for mainnet in [false, true] {
        a_start_is_refused_until_the_vote_is_open(Way::Core, mainnet);
    }
}

/// Mainnet takes no registration from the Platform addresses.
#[test]
fn a_start_from_the_platform_balance_needs_an_open_vote() {
    a_start_is_refused_until_the_vote_is_open(Way::Platform, false);
}

#[test]
fn a_start_from_the_shielded_balance_needs_an_open_vote() {
    for mainnet in [false, true] {
        a_start_is_refused_until_the_vote_is_open(Way::Shielded, mainnet);
    }
}

#[test]
fn a_start_from_an_invitation_needs_an_open_vote() {
    for mainnet in [false, true] {
        a_start_is_refused_until_the_vote_is_open(Way::Invitation, mainnet);
    }
}

#[test]
fn a_start_of_another_username_needs_an_open_vote() {
    for mainnet in [false, true] {
        for instant in [false, true] {
            a_start_is_refused_until_the_vote_is_open(Way::Existing(instant), mainnet);
        }
    }
}

/// An identity already in the contest asks again at no cost, whenever: its
/// `register_name` only answers that it contends.
#[test]
fn an_identity_already_in_the_vote_may_ask_again() {
    let f = fixture(false);
    let lib = f.fake();
    let req = able(&f, &lib, Way::Existing(false));
    let me = flow::parse_identity(&existing()).unwrap();
    for ends_at in [Some(in_secs(TICK)), None] {
        says(&lib, Ok(contest(vec![[9; 32].into(), me], ends_at)));
        let draft = begin(&f, &lib, req.clone()).0.unwrap().parse().unwrap();
        f.settle(draft);
        let row = f.row(draft);
        assert_eq!((phase(&row), row.name_error), (Phase::Done, None));
    }
    assert_eq!(payments(&lib), 0);
}

/// A name that needs no vote, and a registration without one, ask nothing
/// more than before.
#[test]
fn a_name_without_a_vote_is_not_asked_about() {
    for req in [request(PLAIN), identity_only()] {
        let f = fixture(false);
        let lib = f.fake();
        says(&lib, Err(PlatformError::Unavailable));
        let draft = begin(&f, &lib, req).0.unwrap().parse().unwrap();
        f.settle(draft);
        assert_eq!(phase(&f.row(draft)), Phase::Done);
        assert_eq!(lib.w().lookups, 0);
        assert_eq!(payments(&lib), 1);
    }
}

/// A row of `way` for the contested name, not paid yet, and its lease.
fn unpaid(f: &Fixture, lib: &Fake, way: Way) -> (i64, Lease) {
    script_the_payment(lib, way);
    let (row, lease) = match way {
        Way::Core => (core_row(CONTESTED), f.lease()),
        Way::Platform => (platform_row(None), f.lease()),
        Way::Shielded => (shielded_row(None), f.lease()),
        Way::Invitation => (invitation_row(&stash(f), None), claim_lease(f)),
        Way::Existing(_) => unreachable!("pays for no identity"),
    };
    let draft = f.insert(NewRegistration {
        label: CONTESTED.into(),
        temp_label: Some(PLAIN.into()),
        ..row
    });
    (draft, lease)
}

/// A started row can wait for days, for the sync or for an approval: it asks
/// again before it pays, stops for good with nothing paid once the vote is
/// closed, and holds up neither its discard nor the next registration.
#[test]
fn a_row_that_waited_stops_before_it_pays_for_a_closed_vote() {
    for way in PAYING {
        for (mainnet, forever) in [(false, false), (true, false), (false, true)] {
            if way == Way::Platform && mainnet {
                continue;
            }
            let what = format!("{way:?}, mainnet {mainnet}, left open {forever}");
            let f = fixture(false);
            let lib = f.fake();
            lib.w().mainnet = mainnet;
            let found = match forever {
                true => left_open(),
                false => joinable_for(&lib, margin(&lib) - TICK),
            };
            says(&lib, Ok(found));
            let (draft, lease) = unpaid(&f, &lib, way);
            f.drive(&lib, draft, Some(lease), true);
            let row = f.row(draft);
            assert_eq!(
                (phase(&row), row.error.as_deref(), row.retryable),
                (Phase::KeysPrepared, Some(CLOSED), false),
                "{what}"
            );
            assert_eq!(payments(&lib), 0, "{what}");
            assert!(!f.status(&lib, draft).funds_committed, "{what}");
            let next = begin(&f, &lib, request(PLAIN)).0;
            assert!(next.is_ok(), "{what}: {next:?}");
            f.discard(&lib, draft).unwrap();
        }
    }
}

/// While Platform does not say, the row waits unpaid, and pays once it does:
/// a vote that has just begun is not in a list of votes one block behind it,
/// which never ends the row.
#[test]
fn a_row_waits_unpaid_while_the_vote_cannot_be_read() {
    for way in PAYING {
        let f = fixture(false);
        let lib = f.fake();
        let (draft, lease) = unpaid(&f, &lib, way);
        for unread in [
            Err(PlatformError::Unavailable),
            Err(PlatformError::Timeout),
            Ok(verdict(NameAvailability::Unknown)),
            Ok(contest(vec![[9; 32].into()], None)),
        ] {
            says(&lib, unread);
            f.drive(&lib, draft, Some(lease.clone()), false);
            let row = f.row(draft);
            assert_eq!(
                (phase(&row), row.error.as_deref()),
                (Phase::KeysPrepared, None),
                "{way:?}"
            );
            assert_eq!(payments(&lib), 0, "{way:?}");
        }
        says(&lib, Ok(joinable_for(&lib, margin(&lib) + TICK)));
        f.drive(&lib, draft, Some(lease), true);
        let row = f.row(draft);
        assert_eq!(
            (phase(&row), row.error, row.name_error),
            (Phase::Done, None, None),
            "{way:?}"
        );
        assert_eq!(payments(&lib), 1, "{way:?}");
    }
}

/// A row held while DashPay waits for the network asks once that wait is over,
/// right before it pays, whatever the vote was when the wait began: one that
/// closed meanwhile stops the row with nothing paid. Held before its keys are
/// chosen, or at its funding.
#[test]
fn a_row_held_for_the_network_asks_about_the_vote_after_the_wait() {
    let held = |way: Way, prepared: bool, closes: bool| {
        let what = format!("{way:?}, prepared {prepared}, closes {closes}");
        let f = fixture_at(false, true);
        let lib = f.fake();
        let (draft, lease) = unpaid(&f, &lib, way);
        if prepared {
            says(&lib, Err(PlatformError::Unavailable));
            f.drive(&lib, draft, Some(lease.clone()), false);
            assert_eq!(phase(&f.row(draft)), Phase::KeysPrepared, "{what}");
        }
        says(&lib, Ok(joinable_for(&lib, margin(&lib) + TICK)));
        let platform = Arc::new(PartialBringUp::default());
        *guard(&f.session.platform.recovery.mock) = Some(Arc::clone(&platform) as _);
        f.engine.block_on(f.session.start_spv()).unwrap();
        let so_far = || {
            let calls = platform.calls.load(Ordering::SeqCst);
            let spv = f.session.spv_state();
            let startup = f.session.dashpay_startup(&f.wallet).map(|s| s.startup);
            let phase = f.row(draft).phase;
            format!("{what}: {calls} bring-ups, SPV {spv:?}, startup {startup:?}, row {phase}")
        };
        // A rerun asked for before SPV runs is asked for again only 5 s later,
        // and one asked for before the supervisor listens waits for that.
        eventually_or(
            || format!("SPV; {}", so_far()),
            || f.session.spv_state().unwrap() == SpvState::Running,
        );
        eventually_or(
            || format!("the supervisor; {}", so_far()),
            || f.session.platform.look_awaits_sync.load(Ordering::SeqCst) > 0,
        );
        eventually("the wait for the network", || {
            f.session.dashpay_startup(&f.wallet).unwrap().startup
                == StartupStatus::WaitingForNetwork
        });
        lib.startup_hold.store(true, Ordering::SeqCst);
        let asked = lib.w().lookups;
        f.spawn(&lib, draft, Some(lease));
        eventually_or(
            || format!("the rerun the row asked for; {}", so_far()),
            || platform.calls.load(Ordering::SeqCst) == 2,
        );
        assert_eq!(
            f.status(&lib, draft).waiting,
            Some(RegistrationWait::Startup),
            "{what}"
        );
        assert_eq!((payments(&lib), lib.w().lookups), (0, asked), "{what}");
        if closes {
            says(&lib, Ok(joinable_for(&lib, margin(&lib) - TICK)));
        }
        platform.rerun.notify_one();
        f.settle(draft);
        let row = f.row(draft);
        assert!(lib.w().lookups > asked, "{what}");
        if closes {
            assert_eq!(
                (phase(&row), row.error.as_deref(), row.retryable),
                (Phase::KeysPrepared, Some(CLOSED), false),
                "{what}"
            );
            assert_eq!(payments(&lib), 0, "{what}");
            assert!(!f.status(&lib, draft).funds_committed, "{what}");
        } else {
            assert_eq!((phase(&row), row.error), (Phase::Done, None), "{what}");
            assert_eq!(payments(&lib), 1, "{what}");
        }
        f.engine.block_on(f.engine.shutdown()).unwrap();
    };
    for closes in [true, false] {
        for prepared in [false, true] {
            std::thread::scope(|s| {
                for way in PAYING {
                    s.spawn(move || held(way, prepared, closes));
                }
            });
        }
    }
}

/// A payment that provably never happened is not made again for a closed
/// vote: a lock that never reached the wire or whose build the vault locked
/// under, a Platform create whose plan was cleared, a Shielded one whose name
/// was.
#[test]
fn a_payment_that_never_happened_is_not_retried_for_a_closed_vote() {
    for (way, script) in [
        (Way::Core, FundScript::FailUntracked),
        (Way::Core, FundScript::LockedMidway),
        (Way::Platform, FundScript::Ok),
        (Way::Shielded, FundScript::Ok),
    ] {
        let f = fixture(false);
        let lib = f.fake();
        let (draft, lease) = unpaid(&f, &lib, way);
        {
            let mut w = lib.w();
            w.fund_script = Some(script);
            w.platform_fund = [(true, Ok(RegisterOutcome::Unknown))].into();
            w.platform_fund
                .push_back((false, Ok(RegisterOutcome::Replan(None))));
            w.shielded_fund = [(Some(created()), Ok(ShieldedOutcome::Unknown))].into();
            w.shielded_fund
                .push_back((None, Ok(ShieldedOutcome::Cleared)));
        }
        f.drive(&lib, draft, Some(lease.clone()), false);
        assert_eq!(phase(&f.row(draft)), Phase::KeysPrepared, "{way:?}");
        if way == Way::Core {
            assert!(f.row(draft).retryable, "{script:?}");
            assert!(!f.status(&lib, draft).funds_committed, "{script:?}");
        }
        says(&lib, Ok(joinable_for(&lib, -TICK)));
        lib.w().fund_script = None;
        let before = payments(&lib);
        super::resume(&f, &lib, draft, None);
        f.settle(draft);
        f.drive(&lib, draft, Some(lease), true);
        let row = f.row(draft);
        assert_eq!(
            (row.error.as_deref(), row.retryable),
            (Some(CLOSED), false),
            "{way:?}"
        );
        let settled = usize::from(way != Way::Core);
        assert_eq!(payments(&lib), before + settled, "{way:?}");
        assert!(row.identity.is_none(), "{way:?}");
    }
}

/// A lock the library refused to send, or one never signed for want of a
/// peer, paid nothing: the row asks about the vote again before the next
/// one. Closed by then, it stops as one that never paid, and a new start is
/// asked about its own name's vote too.
#[test]
fn a_lock_that_was_refused_is_not_replaced_for_a_closed_vote() {
    for (mainnet, signed) in [(false, true), (true, true), (false, false)] {
        for closes in [true, false] {
            let what = format!("mainnet {mainnet}, signed {signed}, closes {closes}");
            let f = fixture(false);
            let lib = f.fake();
            lib.w().mainnet = mainnet;
            let (draft, lease) = unpaid(&f, &lib, Way::Core);
            let open = joinable_for(&lib, margin(&lib) + HOUR / 2);
            says(&lib, Ok(open));
            lib.w().fund_script = Some(FundScript::Rejected);
            lib.no_peers.store(!signed, Ordering::SeqCst);
            f.drive(&lib, draft, Some(lease.clone()), false);
            let row = f.row(draft);
            assert_eq!(
                (phase(&row), row.error, row.asset_lock_outpoint),
                (Phase::KeysPrepared, None, None),
                "{what}"
            );
            assert_eq!(payments(&lib), usize::from(signed), "{what}");
            assert!(!f.status(&lib, draft).funds_committed, "{what}");

            lib.w().fund_script = None;
            lib.no_peers.store(false, Ordering::SeqCst);
            if closes {
                let closed = joinable_for(&lib, -TICK);
                says(&lib, Ok(closed));
            }
            let before = (payments(&lib), lib.w().lookups);
            f.drive(&lib, draft, Some(lease), true);
            let row = f.row(draft);
            assert_eq!(lib.w().lookups, before.1 + 1, "{what}: asked again");
            if !closes {
                assert_eq!((phase(&row), row.error), (Phase::Done, None), "{what}");
                assert_eq!(payments(&lib), before.0 + 1, "{what}");
                continue;
            }
            assert_eq!(
                (phase(&row), row.error.as_deref(), row.retryable),
                (Phase::KeysPrepared, Some(CLOSED), false),
                "{what}"
            );
            assert_eq!((&row.identity, &row.name_error), (&None, &None), "{what}");
            assert_eq!(payments(&lib), before.0, "{what}");
            let status = f.status(&lib, draft);
            assert!(!status.funds_committed, "{what}");
            assert_eq!((status.txid, status.waiting), (None, None), "{what}");

            let (again, grant) = begin(&f, &lib, request(CONTESTED));
            assert_eq!(again.map_err(|e| e.code()), Err(CLOSED), "{what}");
            assert!(grant_unused(&f, &grant), "{what}");
            assert_eq!(f.rows().len(), 1, "{what}");
            let next = begin(&f, &lib, request(PLAIN)).0;
            assert!(next.is_ok(), "{what}: {next:?}");
            f.discard(&lib, draft).unwrap();
        }
    }
}

/// Brings a row of `way` to where its payment may be out and its identity is
/// not here yet.
fn paid(f: &Fixture, lib: &Fake, way: Way) -> (i64, Lease) {
    let (draft, lease) = unpaid(f, lib, way);
    {
        let mut w = lib.w();
        w.fund_script = Some(FundScript::IsTimeout);
        w.proof_arrives = false;
        w.platform_fund = [(true, Ok(RegisterOutcome::Unknown))].into();
        w.shielded_fund = [(Some(created()), Ok(ShieldedOutcome::Unknown))].into();
        w.claim_script = [ClaimScript::ReleasedThenUnavailable].into();
    }
    f.drive(lib, draft, Some(lease.clone()), false);
    let row = f.row(draft);
    assert!(row.identity.is_none() && row.error.is_none(), "{row:?}");
    assert_eq!(payments(lib), 1, "{way:?}");
    match way {
        // The row names its identity already.
        Way::Shielded => {
            (lib.w().shielded_fund).push_back((None, Ok(ShieldedOutcome::Registered(created()))))
        }
        _ => script_the_payment(lib, way),
    }
    lib.w().proof_arrives = true;
    (draft, lease)
}

/// The money rule: once a payment may be out, nothing about the vote stops
/// the row. It makes its identity, and its name is asked for up to the
/// deadline itself, inside the margin too; after that the row ends `Done`
/// with the name's refusal and asks no more. Its identity then takes another
/// name, and nothing is paid for a second one.
#[test]
fn a_paid_registration_finishes_whatever_the_vote_says() {
    for way in PAYING {
        for mainnet in [false, true] {
            if way == Way::Platform && mainnet {
                continue;
            }
            for (left, name_error) in [
                (Some(MINUTE), None),
                (Some(-TICK), Some(CLOSED)),
                (Some(-8 * 24 * HOUR), Some(CLOSED)),
                (None, Some(CLOSED)),
            ] {
                let what = format!("{way:?}, mainnet {mainnet}, {left:?} s left");
                let f = fixture(false);
                let lib = f.fake();
                lib.w().mainnet = mainnet;
                let (draft, lease) = paid(&f, &lib, way);
                let asked = lib.w().lookups;
                let found = left.map_or_else(left_open, |secs| joinable_for(&lib, secs));
                says(&lib, Ok(found));
                f.drive(&lib, draft, Some(lease), true);
                let row = f.row(draft);
                assert!(row.identity.is_some(), "{what}: {row:?}");
                assert_eq!(
                    (phase(&row), row.error.as_deref()),
                    (Phase::Done, None),
                    "{what}"
                );
                assert_eq!(row.name_error.as_deref(), name_error, "{what}");
                assert_eq!(lib.w().lookups, asked, "{what}: a paid row asked");
                if name_error.is_none() {
                    continue;
                }
                let status = f.status(&lib, draft);
                assert_eq!(status.name_failure.as_deref(), name_error, "{what}");
                assert_eq!(status.waiting, None, "{what}");
                let identity = row.identity.unwrap();
                let listed = (lib.w().identities.iter()).any(|(_, id)| *id == identity);
                if !listed {
                    // The scripted Platform and Shielded creates list none.
                    let index = row.identity_index.unwrap();
                    lib.w().identities.push((index, identity.clone()));
                }
                let (paid, identities) = (payments(&lib), lib.w().identities.len());
                let next = RegistrationRequest {
                    funding: RegistrationFunding::ExistingIdentity {
                        identity: identity.clone(),
                    },
                    temporary_label: Some(PLAIN.into()),
                    ..request(CONTESTED)
                };
                lib.w().identity_balance = 9 * COIN * 1000;
                lib.w().lookup = None;
                let next = begin(&f, &lib, next).0.unwrap().parse().unwrap();
                f.settle(next);
                let row = f.row(next);
                assert_eq!((phase(&row), row.name_error), (Phase::Done, None), "{what}");
                let named = (identity, PLAIN.to_owned());
                assert!(lib.w().names.contains(&named), "{what}");
                assert_eq!(payments(&lib), paid, "{what}: paid again");
                assert_eq!(lib.w().identities.len(), identities, "{what}");
            }
        }
    }
}

/// The same through `resume_registration`, with no answer from Platform about
/// the name: the identity is made all the same.
#[test]
fn a_paid_registration_resumes_when_the_vote_cannot_be_read() {
    for way in PAYING {
        let f = fixture(false);
        let lib = f.fake();
        let (draft, _) = paid(&f, &lib, way);
        says(&lib, Err(PlatformError::Unavailable));
        f.kill(draft);
        let duffs = if way == Way::Core { COIN } else { 0 };
        let grant = f.grant(duffs, 9 * COIN * 1000, Credential::None);
        super::resume(&f, &lib, draft, Some(grant));
        eventually("the identity", || f.row(draft).identity.is_some());
        assert_eq!(f.row(draft).error, None, "{way:?}");
        says(&lib, Ok(joinable_for(&lib, MINUTE)));
        f.kill(draft);
        f.drive(&lib, draft, Some(f.lease()), true);
        let row = f.row(draft);
        assert_eq!(
            (phase(&row), row.name_error),
            (Phase::Done, None),
            "{way:?}"
        );
    }
}

/// What an earlier run or install paid for is taken before the vote is asked
/// about: a lock tracked at the row's index, and an identity there.
#[test]
fn evidence_of_a_payment_is_adopted_before_the_vote_is_asked_about() {
    for way in PAYING {
        let f = fixture(false);
        let lib = f.fake();
        says(&lib, Ok(joinable_for(&lib, -TICK)));
        let (row, identity) = match way {
            Way::Core => {
                // Index 0 past `Built` reads as an index not known.
                lib.lock_at(1, LockStatus::ChainLocked);
                (core_row(CONTESTED), None)
            }
            Way::Platform => (platform_row(None), Some(platform_identity())),
            Way::Shielded => (shielded_row(None), Some(created())),
            Way::Invitation => (invitation_row(&stash(&f), None), Some(claimed_id())),
            Way::Existing(_) => unreachable!("pays for no identity"),
        };
        lib.w().identities.extend(identity.map(|id| (0, id)));
        let draft = f.insert(NewRegistration {
            identity_index: Some(u32::from(way == Way::Core)),
            label: CONTESTED.into(),
            phase: Phase::KeysPrepared.as_str().into(),
            ..row
        });
        let lease = match way {
            Way::Invitation => claim_lease(&f),
            _ => f.lease(),
        };
        f.drive(&lib, draft, Some(lease), true);
        let row = f.row(draft);
        assert!(row.identity.is_some(), "{way:?}: {row:?}");
        assert_eq!((phase(&row), row.error), (Phase::Done, None), "{way:?}");
        assert_eq!(payments(&lib), 0, "{way:?}");
        assert_eq!(lib.w().lookups, 0, "{way:?}");
    }
}

/// The process died before the row's failure was written.
fn unwrite_the_failure(f: &Fixture, draft: i64) {
    f.kill(draft);
    let row = f.row(draft);
    let unwritten = RegistrationChange {
        failure: Some(None),
        ..Default::default()
    };
    f.appdb()
        .update_registration(
            &f.wallet.to_string(),
            draft,
            row.owner,
            &row.phase,
            row.error.is_some(),
            &unwritten,
            2,
        )
        .unwrap();
    assert_eq!(f.row(draft).error, None);
}

/// A funding whose outcome is unknown keeps saying so: the vote's end neither
/// replaces that nor frees the row for a discard, also where the process died
/// before the outcome was written, in the same session or the next.
#[test]
fn an_unknown_funding_is_not_ended_by_the_vote() {
    for reopened in [false, true] {
        let mut f = fixture(false);
        let lib = f.fake();
        let (draft, lease) = unpaid(&f, &lib, Way::Core);
        lib.w().fund_script = Some(FundScript::LostUntracked);
        f.drive(&lib, draft, Some(lease), false);
        let before = f.row(draft);
        assert_eq!(before.error.as_deref(), Some("platform.broadcast_unknown"));
        assert_eq!(lib.w().funds, 1);
        unwrite_the_failure(&f, draft);
        if reopened {
            reopen_with(&mut f, None);
        }
        let lib = f.fake();
        says(&lib, Ok(joinable_for(&lib, -TICK)));
        f.drive(&lib, draft, Some(f.lease()), false);
        let row = f.row(draft);
        assert_eq!(
            (row.error, row.phase),
            (before.error, before.phase),
            "reopened {reopened}"
        );
        assert_eq!(lib.w().funds, 0, "reopened {reopened}");
        assert_eq!(lib.w().lookups, 0, "reopened {reopened}");
        assert!(f.discard(&lib, draft).is_err(), "reopened {reopened}");
    }
}

/// A signed lock the wallet lost without the library's word that it was not
/// sent may be out, whether the row names it or not: the vote is not asked
/// about, nothing is paid again, and once the lock shows the row goes on
/// with it to its identity.
#[test]
fn a_lost_lock_is_waited_for_whatever_the_vote_says() {
    for named in [true, false] {
        let f = fixture(false);
        let lib = f.fake();
        let (draft, lease) = unpaid(&f, &lib, Way::Core);
        {
            let mut w = lib.w();
            w.fund_script = Some(FundScript::Swept);
            w.skip_tap = !named;
            w.proof_arrives = false;
        }
        f.drive(&lib, draft, Some(lease), false);
        assert_eq!(f.row(draft).asset_lock_outpoint.is_some(), named);
        if !named {
            unwrite_the_failure(&f, draft);
        }
        let closed = joinable_for(&lib, -TICK);
        says(&lib, Ok(closed));
        lib.w().fund_script = None;
        let asked = lib.w().lookups;
        f.drive(&lib, draft, Some(f.lease()), false);
        let row = f.row(draft);
        let unknown = (!named).then(flow::broadcast_unknown);
        assert_eq!(row.error.as_deref(), unknown, "named {named}");
        assert_eq!(payments(&lib), 1, "named {named}");
        assert_eq!(lib.w().lookups, asked, "named {named}");
        assert!(f.status(&lib, draft).funds_committed, "named {named}");
        assert!(f.discard(&lib, draft).is_err(), "named {named}");
        if !named {
            continue;
        }
        let at = flow::outpoint_of(&row).unwrap();
        let index = row.identity_index.unwrap();
        let lock = registration_lock(at, index, LockStatus::InstantSendLocked);
        lib.w().locks.push(lock);
        lib.w().proof_arrives = true;
        f.drive(&lib, draft, Some(f.lease()), true);
        let row = f.row(draft);
        assert!(row.identity.is_some(), "{row:?}");
        assert_eq!(
            (phase(&row), row.error, row.name_error.as_deref()),
            (Phase::Done, None, Some(CLOSED))
        );
        assert_eq!(payments(&lib), 1);
        assert_eq!(lib.w().lookups, asked);
    }
}

/// A start past a funding whose outcome stays unknown pays for a new
/// identity: it needs an open vote as any other, and refused it leaves the
/// earlier row as it was.
#[test]
fn a_start_past_an_unknown_funding_needs_an_open_vote() {
    let f = fixture(false);
    let lib = f.fake();
    let (draft, lease) = unpaid(&f, &lib, Way::Core);
    lib.w().fund_script = Some(FundScript::LostUntracked);
    f.drive(&lib, draft, Some(lease), false);
    let before = f.row(draft);
    assert_eq!(before.error.as_deref(), Some(flow::broadcast_unknown()));
    lib.w().fund_script = None;
    {
        let mut tracker = f.session.hub.tracker();
        tracker.set_tip_height(1000);
        tracker.set_tip_time(1000, Some(in_secs(0)));
    }
    let views = Views::new(&f.session.leases, f.wallet);
    views.set_released(draft, in_secs(-2 * HOUR));
    let past = |grant: &str| {
        f.engine.block_on(registration::start_past(
            &f.session,
            f.wallet,
            Arc::clone(&lib),
            request(CONTESTED),
            grant.into(),
            &[draft.to_string()],
        ))
    };
    let closed = joinable_for(&lib, -TICK);
    says(&lib, Ok(closed));
    let grant = f.grant(COIN, 10 * COIN * 1000, Credential::None);
    let refused = past(&grant);
    assert_eq!(refused.map_err(|e| e.code()), Err(CLOSED));
    assert!(grant_unused(&f, &grant));
    assert_eq!(f.rows().len(), 1);
    assert_eq!(payments(&lib), 1);
    let row = f.row(draft);
    assert_eq!((row.error, row.phase), (before.error, before.phase));
    assert!(f.status(&lib, draft).funds_committed);
    let open = joinable_for(&lib, margin(&lib) + TICK);
    says(&lib, Ok(open));
    let next = past(&grant).unwrap().parse().unwrap();
    f.settle(next);
    assert_eq!(phase(&f.row(next)), Phase::Done);
    assert_eq!(payments(&lib), 2);
}

/// A dispatch journal that cannot be read shows no more of a claim that may be
/// out than of one never sent: the vote is not asked about, the claim's permit
/// refuses, and the row stays to go on once the journal is readable.
#[test]
fn a_claim_whose_journal_cannot_be_read_is_not_ended_by_the_vote() {
    let mut f = fixture(false);
    let lib = f.fake();
    let (draft, _) = paid(&f, &lib, Way::Invitation);
    let kept = journal_now(&f);
    f.kill(draft);
    let garbage = f._dir.path().join("garbage");
    std::fs::write(&garbage, [0x5a; 4096]).unwrap();
    reopen_on(&mut f, Some(&garbage));
    assert!(!f.session.leases.journal_ready());
    let lib = f.fake();
    let closed = joinable_for(&lib, -TICK);
    says(&lib, Ok(closed.clone()));
    f.drive(&lib, draft, Some(claim_lease(&f)), false);
    let row = f.row(draft);
    assert_eq!(lib.w().lookups, 0, "{row:?}");
    assert_eq!(payments(&lib), 0, "{row:?}");
    assert_eq!(phase(&row), Phase::KeysPrepared, "{row:?}");
    assert!(row.error.is_none() || row.retryable, "{row:?}");

    f.kill(draft);
    reopen_with(&mut f, Some(&kept));
    let lib = f.fake();
    says(&lib, Ok(closed));
    let grant = f.grant(0, 9 * COIN * 1000, Credential::None);
    super::resume(&f, &lib, draft, Some(grant));
    f.settle(draft);
    let row = f.row(draft);
    assert_eq!(lib.w().lookups, 0, "{row:?}");
    assert_eq!(row.identity, Some(claimed_id()), "{row:?}");
    assert_eq!(
        (phase(&row), row.error, row.name_error.as_deref()),
        (Phase::Done, None, Some(CLOSED))
    );
}
