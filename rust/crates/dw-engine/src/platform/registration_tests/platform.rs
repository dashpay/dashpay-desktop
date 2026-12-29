//! C-funding C4a: a Platform-funded registration's quote, the start's
//! checks, its stored kind and its funding step (F2–F10, F22).

use dpp::address_funds::PlatformAddress;

use super::*;
use crate::platform::errors::CreditsError;
use crate::platform::platform_moves::RegisterOutcome;
use crate::platform::registration::RegistrationWait;
use crate::platform::registration::{PlatformRegistrationQuote, RegistrationQuote};
use crate::platform::registration_flow::is_unsupported;
use crate::platform::registration_platform::{
    FEATURE, REGISTER_FEE_BAND, min_funding, register_fee, register_keep, register_metered,
};
use crate::platform::registration_rows::PlatformPlan;

const HELD: u64 = 900_000_000;

fn platform(funding_credits: u64, fee_reserve_credits: u64) -> RegistrationRequest {
    RegistrationRequest {
        funding: RegistrationFunding::PlatformAddresses {
            funding_credits,
            fee_reserve_credits,
        },
        ..request(PLAIN)
    }
}

fn quoted(q: &PlatformRegistrationQuote) -> RegistrationRequest {
    platform(q.funding_credits, q.fee_reserve_credits)
}

fn funded(lib: &Fake) {
    lib.w().platform = [(PlatformAddress::P2pkh([2; 20]), HELD)].into();
}

#[test]
fn platform_identity_only_funds_the_minimum_and_resumes_without_name_credits() {
    let f = fixture(false);
    let lib = f.fake();
    funded(&lib);
    lib.w().names_offline = true;
    let req = RegistrationRequest {
        funding: platform(0, 0).funding,
        ..identity_only()
    };
    let quote = f.engine.block_on(registration::quote(&*lib, &req)).unwrap();
    let plan = quote.platform.unwrap();
    assert_eq!(
        plan.funding_credits,
        min_funding(PlatformVersion::get(PROTOCOL_VERSION_13).unwrap())
    );
    assert_eq!(quote.grant.max_credits, plan.debit_credits);
    let draft = f.insert(NewRegistration {
        label: String::new(),
        initial_profile: None,
        ..platform_row(None)
    });
    let grant = f
        .engine
        .block_on(registration::resume_grant(
            &f.session,
            f.wallet,
            &*lib,
            &draft.to_string(),
        ))
        .unwrap();
    assert_eq!(grant.max_credits, FUNDING + RESERVE);
    script(
        &lib,
        [(true, Ok(RegisterOutcome::Registered(platform_identity())))],
    );
    f.drive(&lib, draft, Some(f.lease()), false);
    assert_eq!(phase(&f.row(draft)), Phase::Done);
    assert!(lib.w().names.is_empty());
}

fn quote(f: &Fixture, lib: &Arc<Fake>) -> Result<RegistrationQuote, RegistrationError> {
    f.engine
        .block_on(registration::quote(&**lib, &platform(0, 0)))
}

fn start(f: &Fixture, lib: &Arc<Fake>, req: RegistrationRequest) -> RegistrationError {
    f.engine
        .block_on(registration::start(
            &f.session,
            f.wallet,
            Arc::clone(lib),
            req,
            "unused".into(),
        ))
        .unwrap_err()
}

/// F5, F9: the identity receives what its name takes; the first address
/// keeps three fees; nothing comes from the Core balance; the grant covers
/// what the addresses may lose and the name.
#[test]
fn the_quote_names_what_leaves_the_platform_balance_and_the_grant_covers_it() {
    let f = fixture(false);
    let lib = f.fake();
    funded(&lib);
    let q = quote(&f, &lib).unwrap();
    let version = PlatformVersion::get(PROTOCOL_VERSION_13).unwrap();
    let names = f.engine.block_on(lib.name_credits(PLAIN)).unwrap();
    let keys = crate::platform::keys_policy::registration_specs().len();
    let fee = register_fee(version, 1, keys);
    let bound = register_metered(version, 1, keys);
    let funding = names.max(min_funding(version));
    let p = q.platform.clone().unwrap();
    assert_eq!(
        p,
        PlatformRegistrationQuote {
            funding_credits: funding,
            fee_credits: fee,
            fee_reserve_credits: bound,
            debit_credits: funding + bound,
        }
    );
    assert!(bound > REGISTER_FEE_BAND * fee);
    assert_eq!(
        (q.lock_duffs, q.fee_duffs, q.total_duffs, q.available_duffs),
        (0, 0, 0, 0)
    );
    assert_eq!(q.grant.max_duffs, 0);
    // One budget (#2276): the identity pays the name out of its funding.
    assert_eq!(q.grant.max_credits, p.debit_credits);
    assert_eq!(q.writes_credits, names);
    assert_eq!(q.remaining_credits, funding - names);
    assert!(q.readiness.is_none());
    // Only Platform funding carries it.
    let core = f
        .engine
        .block_on(registration::quote(&*lib, &request(PLAIN)));
    assert!(core.unwrap().platform.is_none());
}

/// F9: a move that may still execute refuses the plan; so does a balance
/// that cannot pay the funding and the reserve.
#[test]
fn the_quote_refuses_beside_a_held_move_and_without_enough() {
    let f = fixture(false);
    let lib = f.fake();
    let e = quote(&f, &lib).unwrap_err();
    assert_eq!(e.code(), "platform.insufficient_credits", "{e:?}");
    funded(&lib);
    lib.w().platform_held = Some("move-7-0".into());
    let e = quote(&f, &lib).unwrap_err();
    assert_eq!(e.code(), "credits.move_pending", "{e:?}");
    let e = start(&f, &lib, platform(0, 0));
    assert_eq!(e.code(), "credits.move_pending", "{e:?}");
    assert!(f.rows().is_empty());
}

/// F4: a start passes back the numbers its quote showed; other numbers
/// are `registration.quote_changed`, with nothing written.
#[test]
fn a_start_checks_the_quoted_numbers_and_writes_nothing() {
    let f = fixture(false);
    let lib = f.fake();
    funded(&lib);
    let p = quote(&f, &lib).unwrap().platform.unwrap();
    for changed in [
        platform(p.funding_credits + 1, p.fee_reserve_credits),
        platform(p.funding_credits, p.fee_reserve_credits - 1),
        platform(0, 0),
    ] {
        let e = start(&f, &lib, changed);
        assert_eq!(e, RegistrationError::QuoteChanged);
    }
    // Another Platform balance since the quote plans two inputs, and so
    // another reserve.
    let version = PlatformVersion::get(PROTOCOL_VERSION_13).unwrap();
    let keys = crate::platform::keys_policy::registration_specs().len();
    let (one, two) = (
        register_keep(version, 1, keys),
        register_keep(version, 2, keys),
    );
    lib.w().platform = [
        (PlatformAddress::P2pkh([2; 20]), one + 1_000_000),
        (PlatformAddress::P2pkh([3; 20]), two + 1_000_000),
        (PlatformAddress::P2pkh([4; 20]), HELD),
    ]
    .into();
    assert_ne!(two, p.fee_reserve_credits);
    assert_eq!(start(&f, &lib, quoted(&p)), RegistrationError::QuoteChanged);
    assert!(f.rows().is_empty());
}

/// F5: a lease named as a Platform registration's grant that does not
/// carry the Platform-address signer is `grant_invalid`: no row, nothing
/// funded or created, the lease's credits untouched and still no signer.
#[test]
fn a_lease_without_the_platform_signer_starts_no_platform_registration() {
    let f = fixture(false);
    let lib = f.fake();
    funded(&lib);
    let q = quote(&f, &lib).unwrap();
    let p = q.platform.clone().unwrap();
    let g = f.grant(0, q.grant.max_credits, Credential::None);
    let lease = (f.engine)
        .block_on(
            f.session
                .begin_lease(f.wallet, FlowKind::Registration, &[g]),
        )
        .unwrap();
    assert!(lease.call_platform_address_signer().is_err());
    let before = lease.available(BudgetPurpose::Credits);
    let e = (f.engine)
        .block_on(registration::start(
            &f.session,
            f.wallet,
            Arc::clone(&lib),
            quoted(&p),
            lease.id_string(),
        ))
        .unwrap_err();
    assert_eq!(e.code(), "platform.grant_invalid", "{e:?}");
    assert!(f.rows().is_empty());
    assert_eq!(lib.counts(), (0, 0), "nothing funded or created");
    assert_eq!(lease.available(BudgetPurpose::Credits), before);
    assert!(lease.call_platform_address_signer().is_err());
}

/// F2: this build reads and runs a Platform row, planned or not.
#[test]
fn a_platform_row_is_run_by_this_build() {
    let f = fixture(false);
    for plan in [None, Some(platform_plan_of(25_000_000))] {
        let draft = f.insert(platform_row(plan));
        assert!(!is_unsupported(&f.row(draft)));
    }
}

const FUNDING: u64 = 25_000_000;
const RESERVE: u64 = 64_500_000;

pub(super) fn platform_row(plan: Option<PlatformPlan>) -> NewRegistration {
    NewRegistration {
        identity_index: Some(0),
        funding: Funding::PlatformAddresses {
            funding_credits: FUNDING,
            fee_reserve_credits: RESERVE,
            plan,
        }
        .encode(),
        phase: Phase::KeysPrepared.as_str().into(),
        ..core_row(PLAIN)
    }
}

fn plan_of(row: &RegistrationRow) -> Option<PlatformPlan> {
    match Funding::decode(&row.funding) {
        crate::platform::registration_rows::Decoded::Known(Funding::PlatformAddresses {
            plan,
            ..
        }) => plan,
        other => panic!("{other:?}"),
    }
}

/// One scripted pass: whether it writes a plan, and how it ends.
fn script(
    lib: &Fake,
    passes: impl IntoIterator<Item = (bool, Result<RegisterOutcome, CreditsError>)>,
) {
    lib.w().platform_fund.extend(passes);
}

/// F9, F10: the step writes the plan into the row before anything is
/// signed; a proved identity is adopted and the flow goes on to its name;
/// the pass names the row, its index and the quoted numbers.
#[test]
fn a_proved_create_registers_the_planned_identity() {
    let f = fixture(false);
    let lib = f.fake();
    let draft = f.insert(platform_row(None));
    let id = platform_identity();
    script(&lib, [(true, Ok(RegisterOutcome::Registered(id.clone())))]);
    f.drive(&lib, draft, Some(f.lease()), false);
    let row = f.row(draft);
    assert_eq!(row.identity.as_deref(), Some(id.as_str()));
    assert!(phase(&row) > Phase::IdentityRegistered, "{}", row.phase);
    assert_eq!(
        plan_of(&row),
        Some(platform_plan_of(FUNDING)),
        "the plan stays"
    );
    let asks = lib.w().platform_asks.clone();
    assert_eq!(asks.len(), 1);
    let ask = &asks[0];
    assert_eq!(
        (
            ask.draft,
            ask.index,
            ask.funding_credits,
            ask.fee_reserve_credits
        ),
        (draft, 0, FUNDING, RESERVE)
    );
    assert!(ask.plan.is_none() && ask.resign);
}

/// F6, F7: a create whose outcome is unknown keeps the row's plan and
/// waits `payment_unknown`; its funds are committed and it is not
/// discarded. The next pass passes the stored plan back, signs nothing new
/// in the same run (a double submit), and settles it by evidence.
#[test]
fn an_unknown_create_waits_keeps_its_plan_and_refuses_the_discard() {
    let f = fixture(false);
    let lib = f.fake();
    let draft = f.insert(platform_row(None));
    script(&lib, [(true, Ok(RegisterOutcome::Unknown))]);
    f.drive(&lib, draft, Some(f.lease()), false);
    let row = f.row(draft);
    assert_eq!(phase(&row), Phase::KeysPrepared);
    assert_eq!(plan_of(&row), Some(platform_plan_of(FUNDING)));
    let status = f.status(&lib, draft);
    assert!(status.funds_committed);
    assert!(
        f.discard(&lib, draft).is_err(),
        "a signed plan is not discarded"
    );
    // The run's next pass: the stored plan, no second signature.
    script(
        &lib,
        [
            (true, Ok(RegisterOutcome::Unknown)),
            (true, Ok(RegisterOutcome::Registered(platform_identity()))),
        ],
    );
    let lease = f.lease();
    f.engine.block_on(async {
        let claim = (f.session.platform.registrations)
            .claim(&f.session, (f.wallet, draft))
            .await
            .unwrap()
            .unwrap();
        let driver = Driver::new(&f.session, &*lib, &claim, Some(lease), true);
        tokio::time::timeout(Duration::from_secs(120), driver.run())
            .await
            .unwrap()
            .unwrap();
    });
    let asks = lib.w().platform_asks.clone();
    assert_eq!(asks.len(), 3);
    assert!(
        asks[1..]
            .iter()
            .all(|a| a.plan == Some(platform_plan_of(FUNDING)))
    );
    assert_eq!(
        asks.iter().map(|a| a.resign).collect::<Vec<_>>(),
        [true, true, false],
        "one signature per run"
    );
    assert_eq!(f.row(draft).identity, Some(platform_identity()));
}

/// F22: a create failed by height parks `payment_held`, its plan kept.
#[test]
fn a_held_create_parks_for_the_way_out() {
    let f = fixture(false);
    let lib = f.fake();
    let draft = f.insert(platform_row(Some(platform_plan_of(FUNDING))));
    script(&lib, [(false, Ok(RegisterOutcome::Held))]);
    f.drive(&lib, draft, Some(f.lease()), false);
    // Parked, its status reads the stored record: until one fails by
    // height, the payment is unknown.
    assert_eq!(
        f.status(&lib, draft).waiting,
        Some(RegistrationWait::PaymentUnknown)
    );
    let record = format!(
        r#"{{"id":"register-{draft}-x","kind":"register","inputs":[],"credits":1,
            "fee_credits":1,"expected_duffs":0,"to":"x","at":1,"state":"failed",
            "can_land":true}}"#
    );
    let scope = dw_appdb::local_scope(&f.wallet.to_string());
    let key = format!("platform_address/move/register-{draft}-x");
    f.appdb()
        .set_setting_durable(&scope, &key, Some(&record))
        .unwrap();
    assert_eq!(
        f.status(&lib, draft).waiting,
        Some(RegistrationWait::PaymentHeld)
    );
    assert_eq!(plan_of(&f.row(draft)), Some(platform_plan_of(FUNDING)));
    assert!(f.status(&lib, draft).funds_committed);
}

/// F22: the exit executed: the plan is cleared and the row fails back to
/// Confirm (`registration.quote_changed`), free to discard.
#[test]
fn an_executed_exit_sends_the_row_back_to_confirm() {
    let f = fixture(false);
    let lib = f.fake();
    let draft = f.insert(platform_row(Some(platform_plan_of(FUNDING))));
    script(&lib, [(false, Ok(RegisterOutcome::Exited))]);
    f.drive(&lib, draft, Some(f.lease()), false);
    let row = f.row(draft);
    assert_eq!(plan_of(&row), None);
    assert_eq!(
        (row.error.as_deref(), row.retryable),
        (Some("registration.quote_changed"), false)
    );
    assert!(!f.status(&lib, draft).funds_committed);
    f.discard(&lib, draft).unwrap();
}

/// F10, F12: nonces taken with no identity and no exit: an identity of the
/// seed at the row's index is adopted; else the row fails
/// `registration.refunded`, not retryable, its plan cleared.
#[test]
fn a_create_failed_in_a_block_is_refunded_unless_the_index_holds_one() {
    let f = fixture(false);
    let lib = f.fake();
    let draft = f.insert(platform_row(Some(platform_plan_of(FUNDING))));
    script(&lib, [(false, Ok(RegisterOutcome::PaidFailure))]);
    f.drive(&lib, draft, Some(f.lease()), false);
    let row = f.row(draft);
    assert_eq!(plan_of(&row), None);
    assert_eq!(
        (row.error.as_deref(), row.retryable),
        (Some("registration.refunded"), false)
    );
    let draft = f.insert(platform_row(Some(platform_plan_of(FUNDING))));
    let found = flow::b58(&dpp::prelude::Identifier::from([0x52u8; 32]));
    lib.w().identities.push((0, found.clone()));
    script(&lib, [(false, Ok(RegisterOutcome::PaidFailure))]);
    f.drive(&lib, draft, Some(f.lease()), false);
    assert_eq!(f.row(draft).identity, Some(found));
}

/// A row restored from a backup older than its create, whose identity the
/// seed already holds at its index, takes that identity and plans nothing.
#[test]
fn an_identity_found_at_the_index_is_taken_before_any_plan() {
    let f = fixture(false);
    let lib = f.fake();
    let found = flow::b58(&dpp::prelude::Identifier::from([0x53u8; 32]));
    lib.w().identities.push((0, found.clone()));
    let draft = f.insert(platform_row(None));
    f.drive(&lib, draft, Some(f.lease()), false);
    assert!(lib.w().platform_asks.is_empty());
    let row = f.row(draft);
    assert_eq!((plan_of(&row), row.identity), (None, Some(found)));
}

/// F10: a create that can never execute clears the plan and the row plans
/// again; one that released no signature also takes its refusal's step.
#[test]
fn a_create_that_never_lands_plans_again() {
    let f = fixture(false);
    let lib = f.fake();
    let draft = f.insert(platform_row(Some(platform_plan_of(FUNDING))));
    script(
        &lib,
        [
            (false, Ok(RegisterOutcome::Replan(None))),
            (
                true,
                Ok(RegisterOutcome::Replan(Some(
                    PlatformError::SignerUnavailable,
                ))),
            ),
        ],
    );
    f.drive(&lib, draft, Some(f.lease()), false);
    let asks = lib.w().platform_asks.clone();
    assert_eq!(asks.len(), 2);
    assert!(asks[0].plan.is_some() && asks[1].plan.is_none());
    assert_eq!(plan_of(&f.row(draft)), None);
    assert!(!f.status(&lib, draft).funds_committed);
    assert!(matches!(
        f.status(&lib, draft).waiting,
        Some(RegistrationWait::Unlock | RegistrationWait::Authorize)
    ));
}

/// F9: refusals before anything is written: the quote's numbers changed
/// (for good), a move pending (a wait); the row keeps no plan.
#[test]
fn a_refused_pass_writes_no_plan() {
    let f = fixture(false);
    let lib = f.fake();
    let draft = f.insert(platform_row(None));
    script(&lib, [(false, Err(CreditsError::QuoteChanged))]);
    f.drive(&lib, draft, Some(f.lease()), false);
    let row = f.row(draft);
    assert_eq!(plan_of(&row), None);
    assert_eq!(row.error.as_deref(), Some("registration.quote_changed"));
    let draft = f.insert(platform_row(None));
    script(
        &lib,
        [(
            false,
            Err(CreditsError::MovePending {
                id: "move-1-0".into(),
            }),
        )],
    );
    f.drive(&lib, draft, Some(f.lease()), false);
    let row = f.row(draft);
    assert_eq!((plan_of(&row), row.error), (None, None));
    assert!(f.status(&lib, draft).waiting.is_some());
}

/// Mainnet: off (flag `platform_registration`). On mainnet the quote and
/// the start are refused before any name is looked up (DAPI is down) or the
/// addresses are read (the held move is never reached), the grant redeemed
/// or a row written; a Core-funded registration is unchanged there.
#[test]
fn mainnet_refuses_a_platform_registration_before_anything_is_written() {
    let f = fixture(false);
    let lib = f.fake();
    funded(&lib);
    let p = quote(&f, &lib).unwrap().platform.unwrap();
    lib.w().mainnet = true;
    lib.w().platform_held = Some("move-7-0".into());
    lib.w().names_offline = true;
    let off = |e: &RegistrationError| {
        matches!(e, RegistrationError::Platform(PlatformError::FeatureOff { feature })
            if feature == FEATURE)
    };
    let e = quote(&f, &lib).unwrap_err();
    assert!(off(&e), "{e:?}");
    let e = start(&f, &lib, quoted(&p));
    assert!(off(&e), "{e:?}");
    assert!(f.rows().is_empty());
    lib.w().names_offline = false;
    let core = f
        .engine
        .block_on(registration::quote(&*lib, &request(PLAIN)));
    assert!(core.unwrap().platform.is_none());
    // The step too: a row with no plan fails, signing nothing; one with a
    // plan (another build's) waits, its plan kept.
    let draft = f.insert(platform_row(None));
    script(
        &lib,
        [(true, Ok(RegisterOutcome::Registered(platform_identity())))],
    );
    f.drive(&lib, draft, Some(f.lease()), false);
    let row = f.row(draft);
    assert_eq!(row.error.as_deref(), Some("platform.feature_off"));
    assert_eq!((plan_of(&row), row.identity), (None, None));
    let draft = f.insert(platform_row(Some(platform_plan_of(FUNDING))));
    f.drive(&lib, draft, Some(f.lease()), false);
    assert_eq!(plan_of(&f.row(draft)), Some(platform_plan_of(FUNDING)));
    assert!(lib.w().platform_asks.is_empty(), "no pass ran on mainnet");
    // A row past its create (from another build) runs no step there.
    let draft = f.insert(NewRegistration {
        identity: Some(platform_identity()),
        phase: Phase::IdentityRegistered.as_str().into(),
        ..platform_row(Some(platform_plan_of(FUNDING)))
    });
    f.drive(&lib, draft, Some(f.lease()), false);
    assert_eq!(f.row(draft).phase, Phase::IdentityRegistered.as_str());
    // A resume refuses before its grant is redeemed: the same grant still
    // opens a lease after it.
    let draft = f.insert(platform_row(Some(platform_plan_of(FUNDING))));
    let before = f.row(draft);
    let grant = f.grant(0, 10 * COIN * 1000, Credential::None);
    let e = (f.engine)
        .block_on(registration::resume(
            &f.session,
            f.wallet,
            Arc::clone(&lib),
            &draft.to_string(),
            Some(grant.clone()),
        ))
        .unwrap_err();
    assert!(off(&e), "{e:?}");
    assert_eq!(f.row(draft), before);
    (f.engine)
        .block_on(
            f.session
                .begin_lease(f.wallet, FlowKind::Registration, &[grant]),
        )
        .expect("the refused resume left its grant unredeemed");
    // Finish transfers runs none of the Platform rows.
    let rows = f.rows();
    (f.engine)
        .block_on(registration::finish(
            &f.session,
            f.wallet,
            &*lib,
            f.grant(COIN, 10 * COIN * 1000, Credential::None),
        ))
        .unwrap();
    assert_eq!(f.rows(), rows);
    assert!(lib.w().platform_asks.is_empty(), "no pass ran on mainnet");
}

/// F5 (#685): a Platform row's resume grant is sized from the row alone,
/// never a quote: no duffs, the stored funding and fee reserve while its
/// identity is not created, then the names and the profile. A Core row
/// has none.
#[test]
fn a_platform_rows_resume_grant_is_its_own() {
    let f = fixture(false);
    let lib = f.fake();
    let grant = |row: NewRegistration| {
        let draft = f.insert(row);
        (f.engine)
            .block_on(registration::resume_grant(
                &f.session,
                f.wallet,
                &*lib,
                &draft.to_string(),
            ))
            .map(|g| (g.max_duffs, g.max_credits))
            .map_err(|e| e.code())
    };
    // The create alone while the identity is to be created: its names and
    // profile are paid out of the funding (#2276); after it, those writes.
    let later = NAME_CREDITS + flow::PROFILE_CREDITS;
    assert_eq!(grant(platform_row(None)), Ok((0, FUNDING + RESERVE)));
    assert_eq!(
        grant(platform_row(Some(platform_plan_of(FUNDING)))),
        Ok((0, FUNDING + RESERVE))
    );
    assert_eq!(
        grant(NewRegistration {
            identity: Some(platform_identity()),
            phase: Phase::IdentityRegistered.as_str().into(),
            ..platform_row(Some(platform_plan_of(FUNDING)))
        }),
        Ok((0, later))
    );
    // The Platform addresses are not read for it: a held create refuses
    // their quote, not this.
    lib.w().platform_held = Some("move-7-0".into());
    assert_eq!(
        grant(platform_row(Some(platform_plan_of(FUNDING)))),
        Ok((0, FUNDING + RESERVE))
    );
    assert_eq!(grant(core_row(PLAIN)), Err("invalid_argument"));
    let platform = f.insert(platform_row(Some(platform_plan_of(FUNDING))));
    let core = f.insert(core_row(PLAIN));
    assert!(f.status(&lib, platform).from_platform);
    assert!(!f.status(&lib, core).from_platform);
}

/// F22 (#685): Continue on a held create: the resume takes the grant its
/// row sizes and signs the stored plan once more, at its nonces; nothing
/// is planned again. A grant with duffs is still refused.
#[test]
fn a_held_platform_row_resumes_with_its_own_grant() {
    let f = fixture(false);
    let lib = f.fake();
    let draft = f.insert(platform_row(Some(platform_plan_of(FUNDING))));
    script(&lib, [(false, Ok(RegisterOutcome::Held))]);
    f.drive(&lib, draft, Some(f.lease()), false);
    let request = (f.engine)
        .block_on(registration::resume_grant(
            &f.session,
            f.wallet,
            &*lib,
            &draft.to_string(),
        ))
        .unwrap();
    let resume = |grant: String| {
        (f.engine).block_on(registration::resume(
            &f.session,
            f.wallet,
            Arc::clone(&lib),
            &draft.to_string(),
            Some(grant),
        ))
    };
    let with_duffs = f.grant(1, request.max_credits, Credential::None);
    assert_eq!(
        resume(with_duffs).map_err(|e| e.code()),
        Err("platform.grant_invalid")
    );
    assert_eq!(lib.w().platform_asks.len(), 1);
    script(
        &lib,
        [(false, Ok(RegisterOutcome::Registered(platform_identity())))],
    );
    let grant = f.grant(request.max_duffs, request.max_credits, Credential::None);
    resume(grant).unwrap();
    f.settle(draft);
    let asks = lib.w().platform_asks.clone();
    assert_eq!(asks.len(), 2);
    assert_eq!(asks[1].plan, Some(platform_plan_of(FUNDING)));
    assert_eq!(
        (asks[1].funding_credits, asks[1].fee_reserve_credits),
        (FUNDING, RESERVE)
    );
    assert_eq!(
        f.row(draft).identity.as_deref(),
        Some(platform_identity().as_str())
    );
}

/// F5 (#685): a resume grant is never sized from defaults: a Platform row
/// whose stored funding is missing a field, whose plan is half stored, or
/// whose plan is not one the funding step makes (an address twice, nonce
/// 0, a zero claim, claims below the stored funding, an address or an
/// identity that does not parse) has none.
#[test]
fn an_edited_or_missing_platform_funding_sizes_no_grant() {
    let f = fixture(false);
    let lib = f.fake();
    let grant = |funding: String| {
        let draft = f.insert(NewRegistration {
            funding,
            ..platform_row(None)
        });
        (f.engine)
            .block_on(registration::resume_grant(
                &f.session,
                f.wallet,
                &*lib,
                &draft.to_string(),
            ))
            .map(|g| (g.max_duffs, g.max_credits))
            .map_err(|e| e.code())
    };
    let identity = platform_identity();
    let raw = |rest: &str| {
        format!(r#"{{"v":1,"kind":"platform_addresses","funding_credits":{FUNDING}{rest}}}"#)
    };
    let planned_by = |inputs: &str, identity: &str| {
        raw(&format!(
            r#","fee_reserve_credits":{RESERVE},"inputs":{inputs},"identity":"{identity}""#
        ))
    };
    let planned = |inputs: &str| planned_by(inputs, &identity);
    let address = |b: u8| {
        crate::platform::platform_moves::bech32m(
            &PlatformAddress::P2pkh([b; 20]),
            dpp::dashcore::Network::Testnet,
        )
    };
    let (a, b) = (address(0xa1), address(0xb1));
    let one = |address: &str, nonce: u32, credits: u64| {
        format!(r#"{{"address":"{address}","nonce":{nonce},"credits":{credits}}}"#)
    };
    assert!(grant(raw(&format!(r#","fee_reserve_credits":{RESERVE}"#))).is_ok());
    assert_eq!(grant(raw("")), Err("invalid_argument"), "no reserve");
    assert_eq!(
        grant(raw(&format!(
            r#","fee_reserve_credits":{RESERVE},"inputs":[{}]"#,
            one(&a, 1, FUNDING)
        ))),
        Err("invalid_argument"),
        "inputs without the identity"
    );
    assert!(grant(planned(&format!("[{}]", one(&a, 1, FUNDING)))).is_ok());
    for (inputs, why) in [
        (
            format!("[{},{}]", one(&a, 1, FUNDING), one(&a, 2, 1)),
            "an address twice",
        ),
        (
            format!(
                "[{},{}]",
                one(&a, 1, FUNDING - 1),
                one(&a.to_ascii_uppercase(), 2, 1)
            ),
            "one address in two spellings",
        ),
        (format!("[{}]", one(&a, 0, FUNDING)), "nonce 0"),
        (
            format!("[{},{}]", one(&a, 1, FUNDING), one(&b, 1, 0)),
            "a zero claim",
        ),
        (
            format!("[{}]", one(&a, 1, FUNDING - 1)),
            "claims below the funding",
        ),
        (
            format!("[{}]", one(&a, 1, FUNDING + 1)),
            "claims above the funding",
        ),
        (
            format!("[{}]", one("tdashevo1plan", 1, FUNDING)),
            "an address that does not parse",
        ),
        ("[]".to_owned(), "no inputs"),
    ] {
        assert_eq!(grant(planned(&inputs)), Err("invalid_argument"), "{why}");
    }
    assert_eq!(
        grant(planned_by(
            &format!("[{}]", one(&a, 1, FUNDING)),
            "not-an-identity"
        )),
        Err("invalid_argument"),
        "an identity that does not parse"
    );
    let unfunded = format!(
        r#"{{"v":1,"kind":"platform_addresses","funding_credits":0,"fee_reserve_credits":{RESERVE},"inputs":[],"identity":"{identity}"}}"#
    );
    assert_eq!(
        grant(unfunded),
        Err("invalid_argument"),
        "no inputs, no funding"
    );
}

/// F5 (#685): a plan the funding step makes is one `resume_grant` accepts.
/// The quote stores the plan's `funding_credits`, the sum of its claims,
/// even where a claim was raised past the requested funding to the input
/// minimum; the step stores those inputs only when its plan gives the same
/// numbers. Through the real planner: one input, two inputs, and a last
/// claim raised to the input minimum.
#[test]
fn a_plan_the_funding_step_makes_sizes_a_grant() {
    use crate::platform::keys_policy::registration_specs;
    use crate::platform::platform_moves::bech32m;
    use crate::platform::registration_platform::register_plan;
    use dpp::dashcore::Network;
    use dpp::version::PlatformVersion;

    let f = fixture(false);
    let lib = f.fake();
    let version = PlatformVersion::latest();
    let keys = registration_specs().len();
    let reserve = |inputs: usize| register_keep(version, inputs, keys);
    let min_input = version.dpp.state_transitions.address_funds.min_input_amount;
    let address = |b: u8| PlatformAddress::P2pkh([b; 20]);
    let short = 50_000;
    for (entries, inputs, raised, why) in [
        (vec![(1u8, HELD)], 1, false, "one input"),
        (
            vec![
                (1, reserve(1) + 10_000_000),
                (2, reserve(2) + 10_000_000),
                (3, 20_000_000),
            ],
            2,
            false,
            "two inputs",
        ),
        (
            vec![
                (1, reserve(1) + 200_000),
                (2, reserve(2) + FUNDING - short),
                (3, HELD),
            ],
            2,
            true,
            "a last claim raised to the input minimum",
        ),
    ] {
        let balances = entries.iter().map(|(b, c)| (address(*b), *c)).collect();
        let nonces = entries
            .iter()
            .map(|(b, _)| (address(*b), *b as u32))
            .collect();
        let planned = register_plan((&balances, &nonces), FUNDING, keys, version).unwrap();
        let claims: u64 = planned.inputs.values().map(|(_, c)| *c).sum();
        assert_eq!(planned.inputs.len(), inputs, "{why}");
        assert_eq!(planned.funding_credits, claims, "{why}");
        assert_eq!(planned.funding_credits > FUNDING, raised, "{why}");
        if raised {
            assert!(
                planned.inputs.values().any(|(_, c)| *c == min_input),
                "{why}"
            );
        }
        let plan = PlatformPlan {
            inputs: (planned.inputs.iter())
                .map(|(a, (n, c))| (bech32m(a, Network::Testnet), *n, *c))
                .collect(),
            identity: platform_identity(),
        };
        let draft = f.insert(NewRegistration {
            funding: Funding::PlatformAddresses {
                funding_credits: planned.funding_credits,
                fee_reserve_credits: planned.fee_reserve_credits,
                plan: Some(plan),
            }
            .encode(),
            ..platform_row(None)
        });
        let grant = (f.engine)
            .block_on(registration::resume_grant(
                &f.session,
                f.wallet,
                &*lib,
                &draft.to_string(),
            ))
            .unwrap_or_else(|e| panic!("{why}: {e:?}"));
        assert_eq!(
            (grant.max_duffs, grant.max_credits),
            (0, planned.funding_credits + planned.fee_reserve_credits),
            "{why}"
        );
    }
}

/// F5 (#685), mainnet off: a held row's resume grant is not sized, and a
/// grant of that size is refused before it is redeemed; nothing runs.
#[test]
fn mainnet_refuses_a_platform_resume_before_redeeming_its_grant() {
    let f = fixture(false);
    let lib = f.fake();
    let draft = f.insert(platform_row(Some(platform_plan_of(FUNDING))));
    let request = (f.engine)
        .block_on(registration::resume_grant(
            &f.session,
            f.wallet,
            &*lib,
            &draft.to_string(),
        ))
        .unwrap();
    lib.w().mainnet = true;
    let refused = (f.engine).block_on(registration::resume_grant(
        &f.session,
        f.wallet,
        &*lib,
        &draft.to_string(),
    ));
    assert_eq!(refused.unwrap_err().code(), "platform.feature_off");
    let before = f.row(draft);
    let grant = f.grant(request.max_duffs, request.max_credits, Credential::None);
    let e = (f.engine)
        .block_on(registration::resume(
            &f.session,
            f.wallet,
            Arc::clone(&lib),
            &draft.to_string(),
            Some(grant.clone()),
        ))
        .unwrap_err();
    assert_eq!(e.code(), "platform.feature_off");
    assert_eq!(f.row(draft), before);
    assert!(lib.w().platform_asks.is_empty());
    (f.engine)
        .block_on(
            f.session
                .begin_lease(f.wallet, FlowKind::Registration, &[grant]),
        )
        .expect("the refused resume left its grant unredeemed");
}

/// One budget (#2276): a Platform-funded row's grant is its debit alone,
/// the funding and the fee bound. The create charges it; once the identity
/// exists, the name and the profile it pays draw on its funding, so the row
/// finishes under that grant, with only the fee bound left charged.
#[test]
fn the_name_and_profile_draw_on_the_creates_funding() {
    let f = fixture(false);
    let lib = f.fake();
    lib.w().charges = true;
    let funding = NAME_CREDITS + flow::PROFILE_CREDITS;
    let draft = f.insert(NewRegistration {
        funding: Funding::PlatformAddresses {
            funding_credits: funding,
            fee_reserve_credits: RESERVE,
            plan: None,
        }
        .encode(),
        ..platform_row(None)
    });
    let g = f.grant(0, funding + RESERVE, f.credential());
    let lease = (f.engine)
        .block_on(
            f.session
                .begin_lease(f.wallet, FlowKind::Registration, &[g]),
        )
        .unwrap();
    script(
        &lib,
        [(true, Ok(RegisterOutcome::Registered(platform_identity())))],
    );
    f.drive(&lib, draft, Some(lease.clone()), false);
    let row = f.row(draft);
    assert_eq!(phase(&row), Phase::Done, "{:?}", f.status(&lib, draft));
    assert_eq!(lib.w().names, [(platform_identity(), PLAIN.to_owned())]);
    assert_eq!(lease.available(BudgetPurpose::Credits).unwrap(), 0);
}
