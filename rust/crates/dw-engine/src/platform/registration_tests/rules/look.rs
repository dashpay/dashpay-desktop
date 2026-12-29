use super::*;
use crate::platform::topup_restore_tests::hold_identity_as;
use crate::platform::{registration_look, restored_locks};
use platform_wallet::AssetLockStatus;

impl Fixture {
    /// The lock of a registration made elsewhere from this phrase, which the
    /// scan found; `used`: Platform proved it used here already.
    fn paid_elsewhere(&self, status: AssetLockStatus, used: bool) -> (OutPoint, String) {
        let registration = platform_wallet::AssetLockFundingType::IdentityRegistration;
        let at = self.tracks(1, registration, 0, status);
        if used {
            let record = restored_locks::record_used(&self.session, self.wallet, at);
            self.engine.block_on(record);
        }
        (at, flow::b58(&flow::identity_for(at)))
    }

    fn starts(&self, lib: &Arc<Hooked>, grant: &str) -> Result<i64, RegistrationError> {
        let draft = self.engine.block_on(registration::start(
            &self.session,
            self.wallet,
            Arc::clone(lib),
            request("erin2"),
            grant.to_owned(),
        ))?;
        Ok(draft.parse().unwrap())
    }

    /// The registration screen opens, or asks again what one costs.
    fn quotes(&self, lib: &Arc<Hooked>) {
        let (lib, req) = (Arc::clone(lib), request("erin2"));
        let quote = registration::quote_and_search(&self.session, self.wallet, lib, &req);
        self.engine.block_on(quote).unwrap();
    }

    fn resumes(&self, lib: &Arc<Hooked>, draft: i64) {
        self.engine
            .block_on(registration::resume(
                &self.session,
                self.wallet,
                Arc::clone(lib),
                &draft.to_string(),
                Some(self.whole_grant()),
            ))
            .unwrap();
    }

    fn whole_grant(&self) -> String {
        self.grant(COIN, 10 * COIN * 1000, Credential::None)
    }

    fn finishes(&self, lib: &Arc<Hooked>, draft: i64) {
        self.settle(draft);
        let row = self.row(draft);
        assert_eq!((phase(&row), row.error), (Phase::Done, None));
        assert_eq!(lib.fake.counts(), (1, 1));
    }
}

const RECOVERED: AssetLockStatus = AssetLockStatus::RecoveredFromChain;

/// The phrase registered in another app while this one ran: a registration
/// here finds that identity instead of paying for a second one, whether or
/// not its payment is final or was checked here before.
#[test]
fn a_registration_finds_an_identity_made_in_another_app() {
    let states = [
        (AssetLockStatus::Broadcast, false),
        (RECOVERED, false),
        (RECOVERED, true),
    ];
    // The search may fail once it has stored the identity, as when the wallet
    // locks: a second press must not pay then either.
    let ends = [None, Some(PlatformError::Cancelled), None];
    for (n, (status, used)) in states.into_iter().enumerate() {
        let f = fixture(false);
        let lib = Arc::new(f.over_the_library());
        let (_, identity) = f.paid_elsewhere(status, used);
        // Past what a bring-up reaches: Platform said that it exists.
        lib.fake.w().elsewhere = vec![(7, identity.clone())];
        lib.fake.w().search_ends = ends[n].clone();
        let grant = f.whole_grant();
        let refused = f.starts(&lib, &grant).unwrap_err();
        assert_eq!(refused.code(), "registration.identity_found", "{n}");
        assert_eq!(lib.fake.w().identities, [(7, identity)], "{n}");
        assert_eq!(lib.fake.counts(), (0, 0), "{n}");
        assert!(f.rows().is_empty(), "{n}");
        let kept = (f.session.vault()).check_grant(
            &grant,
            dw_vault::GrantKind::PlatformOp,
            Some(&f.wallet.0),
        );
        assert!(kept.is_ok(), "{n}: the grant is used");
    }
}

/// A used payment Platform has no identity of does not stand in the way of a
/// registration, which pays once.
#[test]
fn a_used_payment_with_no_identity_holds_nothing_up() {
    let f = fixture(false);
    let lib = Arc::new(f.over_the_library());
    f.paid_elsewhere(RECOVERED, true);
    let draft = f.starts(&lib, &f.whole_grant()).unwrap();
    f.finishes(&lib, draft);
    assert_eq!(lib.fake.w().searches, 1, "the wallet's first registration");
}

/// An identity that exists and that the search does not reach stops a start
/// once, with nothing paid; asked for again, the registration pays once.
#[test]
fn an_identity_out_of_reach_is_said_once_before_paying() {
    for used in [false, true] {
        let f = fixture(false);
        let lib = Arc::new(f.over_the_library());
        let (_, identity) = f.paid_elsewhere(RECOVERED, used);
        lib.fake.w().elsewhere = vec![(FAR, identity)];
        let grant = f.whole_grant();
        let stopped = f.starts(&lib, &grant).unwrap_err();
        assert_eq!(stopped.code(), "registration.identity_out_of_reach");
        assert!(f.rows().is_empty());
        assert_eq!(lib.fake.counts(), (0, 0));
        // The same authorization is still good, and what was answered is not
        // searched for again when the registration pays.
        let draft = f.starts(&lib, &grant).unwrap();
        f.finishes(&lib, draft);
        assert_eq!(lib.fake.w().searches, 2, "{used}");
    }
}

/// C-funding F12: Platform proved that another device registered with this
/// wallet's notes, and an hour of searches did not find that identity. It
/// leaves no lock to go by, so what was missed is kept: every start, and a
/// registration already started, is refused before it pays, in this session
/// and the next, until a search finds the identity. A search that cannot run
/// pays nothing either. Mutants: say it once a session; forget it.
#[test]
fn an_identity_registered_elsewhere_and_not_found_lets_nothing_pay() {
    let mut f = fixture(false);
    let made = "made-with-the-same-notes".to_owned();
    let missed = registration_look::missed(&f.session, f.wallet, &made, 5);
    assert_eq!(f.engine.block_on(missed), Ok((5, 1)));
    let missed = registration_look::missed(&f.session, f.wallet, &made, 9);
    assert_eq!(f.engine.block_on(missed), Ok((5, 2)), "since the first");
    // The scope a backup carries, so a restored wallet is held to it too.
    let key = format!("dp_registration_elsewhere_missing/{made}");
    let carried = f.appdb().setting(&f.wallet.to_string(), &key).unwrap();
    assert_eq!(carried.as_deref(), Some("5 2"));
    let code = "registration.registered_elsewhere";
    for restarted in [false, true] {
        if restarted {
            reopen_with(&mut f, None);
        }
        let lib = Arc::new(f.over_the_library());
        lib.fake.w().elsewhere = vec![(FAR, made.clone())];
        for _ in 0..2 {
            let refused = f.starts(&lib, &f.whole_grant()).unwrap_err();
            assert_eq!(refused.code(), code, "{restarted}");
        }
        let draft = f.insert(core_row(PLAIN));
        f.resumes(&lib, draft);
        f.settle(draft);
        let row = f.row(draft);
        assert_eq!((row.error.as_deref(), row.retryable), (Some(code), false));
        f.appdb()
            .delete_registration(&f.wallet.to_string(), draft, row.owner, &row.phase, None)
            .unwrap();
        assert!(f.rows().is_empty());
        assert_eq!(lib.fake.counts(), (0, 0));

        lib.fake.w().unsearchable = Some(PlatformError::Unavailable);
        let refused = f.starts(&lib, &f.whole_grant()).unwrap_err();
        assert_eq!(refused.code(), "registration.identity_unchecked");
    }
    let lib = Arc::new(f.over_the_library());
    lib.fake.w().elsewhere = vec![(7, made.clone())];
    let found = f.starts(&lib, &f.whole_grant()).unwrap_err();
    assert_eq!(found.code(), "registration.identity_found");
    assert_eq!(lib.fake.w().identities, [(7, made)]);
    assert_eq!(lib.fake.counts(), (0, 0));
    // One the wallet holds stops one start a session, then a further identity
    // is the user's choice.
    let _ = f.starts(&lib, &f.whole_grant());
    let searches = lib.fake.w().searches;
    let refused = f.starts(&lib, &f.whole_grant()).err().map(|e| e.code());
    assert_ne!(refused, Some(code));
    assert_eq!(lib.fake.w().searches, searches, "found: not searched again");
}

/// The same after a backup: the row whose notes another device registered with
/// ends when ten searches over an hour have missed that identity; backed up then
/// and restored into another data folder, with or without the row, the wallet
/// still refuses every start, until a search finds the identity. Mutant: keep
/// what was missed on this install only.
#[test]
fn a_restored_backup_pays_for_no_other_identity_either() {
    for discarded in [false, true] {
        let f = fixture(false);
        let lib = f.fake();
        let made = flow::b58(&dpp::prelude::Identifier::from([0x61u8; 32]));
        let missed = format!("dp_registration_elsewhere_missing/{made}");
        let draft = f.insert(NewRegistration {
            identity_index: Some(0),
            funding: Funding::Shielded {
                denomination: 3_000_000_000,
                fallback: FALLBACK.into(),
                identity: Some(made.clone()),
            }
            .encode(),
            phase: Phase::KeysPrepared.as_str().into(),
            ..core_row(PLAIN)
        });
        for search in 1..=10 {
            assert_eq!(f.row(draft).error, None, "before search {search}");
            if search == 10 {
                let text = f.appdb().setting(&f.wallet.to_string(), &missed).unwrap();
                assert!(text.unwrap().ends_with(" 9"));
                let hour_ago = format!("{} 9", crate::events::unix_now() - 3_600);
                (f.appdb())
                    .set_setting(&f.wallet.to_string(), &missed, Some(&hour_ago))
                    .unwrap();
            }
            lib.w().elsewhere = vec![(FAR, made.clone())];
            lib.w().shielded_fund.extend([(
                None,
                Ok(
                    crate::platform::registration_shielded::ShieldedOutcome::Elsewhere(
                        made.clone(),
                    ),
                ),
            )]);
            f.drive(&lib, draft, None, false);
        }
        let code = "registration.registered_elsewhere";
        assert_eq!(f.row(draft).error.as_deref(), Some(code));
        if discarded {
            f.discard(&lib, draft).unwrap();
        }

        let f = f.restored_elsewhere();
        assert_eq!(f.rows().len(), usize::from(!discarded));
        let lib = Arc::new(f.over_the_library());
        lib.fake.w().elsewhere = vec![(FAR, made.clone())];
        for _ in 0..2 {
            let refused = f.starts(&lib, &f.whole_grant()).unwrap_err();
            assert_eq!(refused.code(), code, "discarded: {discarded}");
        }
        assert_eq!(lib.fake.counts(), (0, 0));
        lib.fake.w().elsewhere = vec![(7, made)];
        let found = f.starts(&lib, &f.whole_grant()).unwrap_err();
        assert_eq!(found.code(), "registration.identity_found");
    }
}

/// The same found by a registration already started: it stops, and Continue
/// takes it on.
#[test]
fn a_started_registration_says_an_identity_is_out_of_reach_once() {
    let f = fixture(false);
    let lib = Arc::new(f.over_the_library());
    let draft = f.insert(core_row(PLAIN));
    let (_, identity) = f.paid_elsewhere(RECOVERED, true);
    lib.fake.w().elsewhere = vec![(FAR, identity)];
    f.resumes(&lib, draft);
    f.settle(draft);
    let row = f.row(draft);
    let failure = (row.error.as_deref(), row.retryable);
    let code = "registration.identity_out_of_reach";
    assert_eq!(failure, (Some(code), true));
    assert_eq!(lib.fake.counts(), (0, 0));
    f.resumes(&lib, draft);
    f.finishes(&lib, draft);
}

/// Platform cannot say whether the payment made an identity, or the wallet
/// cannot search for it: nothing is paid, and a later start looks again.
#[test]
fn a_registration_that_cannot_check_pays_nothing() {
    let unanswered = [
        (
            PlatformError::Unavailable,
            "registration.identity_unchecked",
        ),
        (PlatformError::Timeout, "registration.identity_unchecked"),
        (
            PlatformError::SignerUnavailable,
            "platform.signer_unavailable",
        ),
    ];
    for (error, code) in unanswered {
        for searching in [false, true] {
            let f = fixture(false);
            let lib = Arc::new(f.over_the_library());
            let (_, identity) = f.paid_elsewhere(RECOVERED, true);
            lib.fake.w().elsewhere = vec![(0, identity)];
            let failure = Some(error.clone());
            match searching {
                true => lib.fake.w().unsearchable = failure,
                false => lib.fake.w().unreachable = failure,
            }
            let refused = f.starts(&lib, &f.whole_grant()).unwrap_err();
            assert_eq!(refused.code(), code, "{searching}");
            assert!(f.rows().is_empty(), "{code} {searching}");
            assert_eq!(lib.fake.counts(), (0, 0), "{code} {searching}");

            let mut w = lib.fake.w();
            (w.unreachable, w.unsearchable) = (None, None);
            drop(w);
            let found = f.starts(&lib, &f.whole_grant()).unwrap_err();
            assert_eq!(found.code(), "registration.identity_found");
        }
    }
}

/// A registration already started looks again before it pays: it waits while
/// Platform is out of reach, and stops at an identity it finds, holding
/// nothing up.
#[test]
fn a_started_registration_looks_before_it_pays() {
    for ready in [Phase::Draft, Phase::KeysPrepared] {
        let f = fixture(false);
        let lib = Arc::new(f.over_the_library());
        let mut row = core_row(PLAIN);
        row.phase = ready.as_str().into();
        row.identity_index = (ready == Phase::KeysPrepared).then_some(1);
        let draft = f.insert(row);
        let (_, identity) = f.paid_elsewhere(RECOVERED, true);
        lib.fake.w().elsewhere = vec![(0, identity)];
        lib.fake.w().unreachable = Some(PlatformError::Unavailable);
        f.resumes(&lib, draft);
        eventually("it waits for Platform", || {
            let shown = registration::statuses(&f.session, f.wallet, &*lib);
            let shown = f.engine.block_on(shown).unwrap();
            shown[0].waiting == Some(RegistrationWait::Network)
        });
        assert_eq!(f.row(draft).error, None);
        lib.fake.w().unreachable = None;
        f.settle(draft);
        let row = f.row(draft);
        let failure = (row.error.as_deref(), row.retryable);
        assert_eq!(failure, (Some("registration.identity_found"), false));
        assert_eq!(lib.fake.counts(), (0, 0));
        assert_eq!(lib.fake.w().identities.len(), 1);
        // It holds nothing up: the next start is stopped at the identity
        // itself, once, and the one after goes on.
        let next = f.starts(&lib, &f.whole_grant()).unwrap_err();
        assert_eq!(next.code(), "registration.identity_found");
        f.starts(&lib, &f.whole_grant())
            .expect("the stopped one holds nothing up");
    }
}

/// In a wallet that has an identity and no such payment, nothing is asked of
/// Platform and nothing is searched.
#[test]
fn a_registration_with_nothing_to_look_into_asks_nothing() {
    let f = fixture(false);
    let lib = Arc::new(f.over_the_library());
    lib.fake.w().identities = vec![(0, "earlier".into())];
    f.starts(&lib, &f.whole_grant()).unwrap_err();
    let look = || {
        let look = registration_look::unknown_identity(&f.session, f.wallet, &*lib);
        f.engine.block_on(look)
    };
    lib.fake.w().unreachable = Some(PlatformError::Unavailable);
    assert_eq!(look(), Ok(registration_look::Look::Clear));
    lib.fake.w().unreachable = None;
    let draft = f.starts(&lib, &f.whole_grant()).unwrap();
    f.finishes(&lib, draft);
    // Its own payment and identity are nothing to look into either.
    lib.fake.w().unreachable = Some(PlatformError::Unavailable);
    assert_eq!(look(), Ok(registration_look::Look::Clear));
    assert_eq!(lib.fake.w().searches, 0);
}

/// A bring-up finds the phrase's identity while a registration waits to pay:
/// the registration stops, whatever its name. One started beside an identity
/// goes on.
#[test]
fn an_identity_that_turns_up_while_a_registration_waits_stops_it() {
    for beside in [false, true] {
        let f = fixture(false);
        let lib = Arc::new(f.over_the_library());
        if beside {
            lib.fake.w().identities = vec![(0, "earlier".into())];
        }
        lib.fake.ready.store(false, Ordering::SeqCst);
        if beside {
            f.starts(&lib, &f.whole_grant()).unwrap_err();
        }
        let draft = f.starts(&lib, &f.whole_grant()).unwrap();
        eventually("it waits for sync", || {
            let shown = registration::statuses(&f.session, f.wallet, &*lib);
            let shown = f.engine.block_on(shown).unwrap();
            shown[0].waiting == Some(RegistrationWait::Sync)
        });
        lib.fake.w().identities.push((1, "found".into()));
        lib.fake.ready.store(true, Ordering::SeqCst);
        if beside {
            f.finishes(&lib, draft);
            continue;
        }
        f.settle(draft);
        let row = f.row(draft);
        let failure = (row.error.as_deref(), row.retryable);
        assert_eq!(failure, (Some("registration.identity_found"), false));
        assert_eq!(lib.fake.counts(), (0, 0));
    }
}

/// A bring-up finds the identity between two presses of the same button, once
/// Platform answers again: the second stops at it too, with nothing paid. Only
/// a start asked for after that pays for another.
#[test]
fn an_identity_found_between_two_starts_stops_the_second() {
    let f = fixture(false);
    let lib = Arc::new(f.over_the_library());
    let (at, identity) = f.paid_elsewhere(RECOVERED, false);
    lib.fake.w().unreachable = Some(PlatformError::Unavailable);
    let grant = f.whole_grant();
    let unchecked = f.starts(&lib, &grant).unwrap_err();
    assert_eq!(unchecked.code(), "registration.identity_unchecked");

    lib.fake.w().unreachable = None;
    // As a bring-up does: the library, which the funding check reads, has it.
    let raw = flow::identity_for(at).to_buffer();
    let manager = f.session.manager().unwrap();
    f.engine
        .block_on(hold_identity_as(&manager, f.wallet, raw, 0));
    lib.fake.w().identities = vec![(0, identity)];
    let found = f.starts(&lib, &grant).unwrap_err();
    assert_eq!(found.code(), "registration.identity_found");
    assert!(f.rows().is_empty());
    assert_eq!(lib.fake.counts(), (0, 0));

    let draft = f.starts(&lib, &grant).unwrap();
    f.finishes(&lib, draft);
}

/// The phrase got its identity in another app by an invitation, or from a
/// balance on Platform: this wallet holds no payment of it. A registration
/// here still finds it instead of paying for a second one.
#[test]
fn an_identity_with_no_payment_here_is_found_before_paying() {
    let f = fixture(false);
    let lib = Arc::new(f.over_the_library());
    lib.fake.w().elsewhere = vec![(0, "by-invitation".into())];
    let refused = f.starts(&lib, &f.whole_grant()).unwrap_err();
    assert_eq!(refused.code(), "registration.identity_found");
    assert!(f.rows().is_empty());
    assert_eq!(lib.fake.counts(), (0, 0));
}

/// The search that finds it cannot be done: nothing is paid, and the next
/// start searches again.
#[test]
fn a_first_registration_that_cannot_search_pays_nothing() {
    for (error, code) in [
        (
            PlatformError::Unavailable,
            "registration.identity_unchecked",
        ),
        (
            PlatformError::SignerUnavailable,
            "platform.signer_unavailable",
        ),
    ] {
        let f = fixture(false);
        let lib = Arc::new(f.over_the_library());
        lib.fake.w().unsearchable = Some(error);
        let grant = f.whole_grant();
        assert_eq!(f.starts(&lib, &grant).unwrap_err().code(), code);
        assert!(f.rows().is_empty());
        assert_eq!(lib.fake.counts(), (0, 0));
        lib.fake.w().unsearchable = None;
        let draft = f.starts(&lib, &grant).unwrap();
        f.finishes(&lib, draft);
    }
}

/// The search starts with the quote, when the registration screen opens. A
/// start pressed before its answer waits for it and does not search again.
#[test]
fn a_start_waits_for_the_search_its_screen_began() {
    for found in [false, true] {
        let f = fixture(false);
        let lib = Arc::new(f.over_the_library());
        if found {
            lib.fake.w().elsewhere = vec![(0, "by-invitation".into())];
        }
        lib.fake.search_hold.store(true, Ordering::SeqCst);
        f.quotes(&lib);
        eventually("the search runs", || lib.fake.hung.load(Ordering::SeqCst));
        let grant = f.whole_grant();
        std::thread::scope(|s| {
            let start = s.spawn(|| f.starts(&lib, &grant));
            std::thread::sleep(Duration::from_millis(300));
            assert!(!start.is_finished(), "it did not wait");
            assert!(f.rows().is_empty());
            lib.fake.search_hold.store(false, Ordering::SeqCst);
            let started = start.join().unwrap();
            match found {
                true => {
                    let code = "registration.identity_found";
                    assert_eq!(started.unwrap_err().code(), code);
                }
                false => f.finishes(&lib, started.unwrap()),
            }
        });
        assert_eq!(lib.fake.w().searches, 1);
    }
}

/// The screen asks for its quote again and again while Platform does not
/// answer: a start waits for the one search that runs, then does its own.
#[test]
fn searches_that_fail_do_not_queue_before_a_start() {
    let f = fixture(false);
    let lib = Arc::new(f.over_the_library());
    lib.fake.w().unsearchable = Some(PlatformError::Unavailable);
    lib.fake.search_hold.store(true, Ordering::SeqCst);
    f.quotes(&lib);
    eventually("the search runs", || lib.fake.hung.load(Ordering::SeqCst));
    (0..5).for_each(|_| f.quotes(&lib));
    std::thread::sleep(Duration::from_millis(300));
    let grant = f.whole_grant();
    std::thread::scope(|s| {
        let start = s.spawn(|| f.starts(&lib, &grant));
        std::thread::sleep(Duration::from_millis(300));
        assert!(!start.is_finished(), "it did not wait");
        lib.fake.search_hold.store(false, Ordering::SeqCst);
        let refused = start.join().unwrap().unwrap_err();
        assert_eq!(refused.code(), "registration.identity_unchecked");
    });
    assert_eq!(lib.fake.w().searches, 2);
    assert!(f.rows().is_empty());
}

/// Before masternode sync no search can be answered: none is tried, a start is
/// taken and waits, and it searches before it pays. So too for an identity
/// another device registered that an earlier search missed.
#[test]
fn a_start_before_sync_waits_and_then_searches() {
    let cases = [
        (0, false, "registration.identity_found"),
        (FAR, true, "registration.registered_elsewhere"),
    ];
    for (index, missed, code) in cases {
        let f = fixture(false);
        let lib = Arc::new(f.over_the_library());
        let made = "by-invitation".to_owned();
        if missed {
            let missed = registration_look::missed(&f.session, f.wallet, &made, 5);
            f.engine.block_on(missed).unwrap();
        }
        lib.fake.w().elsewhere = vec![(index, made)];
        lib.fake.w().claim_wait = Some(RegistrationWait::Sync);
        lib.fake.ready.store(false, Ordering::SeqCst);
        f.quotes(&lib);
        let draft = f.starts(&lib, &f.whole_grant()).unwrap();
        eventually("it waits for sync", || {
            let shown = registration::statuses(&f.session, f.wallet, &*lib);
            let shown = f.engine.block_on(shown).unwrap();
            shown[0].waiting == Some(RegistrationWait::Sync)
        });
        assert_eq!(lib.fake.w().searches, 0, "{code}");

        lib.fake.w().claim_wait = None;
        lib.fake.ready.store(true, Ordering::SeqCst);
        f.settle(draft);
        assert_eq!(f.row(draft).error.as_deref(), Some(code));
        assert_eq!(lib.fake.w().searches, 1, "{code}");
        assert_eq!(lib.fake.counts(), (0, 0), "{code}");
    }
}

/// What the search said serves a second try, and not a screen come back to
/// after the app was away: an identity made meanwhile is found.
#[test]
fn a_search_serves_for_a_while() {
    let f = fixture(false);
    let lib = Arc::new(f.over_the_library());
    let look = || {
        let look = registration_look::unknown_identity(&f.session, f.wallet, &*lib);
        f.engine.block_on(look).unwrap()
    };
    assert_eq!(look(), registration_look::Look::Clear);
    assert_eq!(look(), registration_look::Look::Clear);
    assert_eq!(lib.fake.w().searches, 1);
    let checks = &f.session.platform.identity_checks;
    checks.age_search(f.wallet, 11 * 60);
    lib.fake.w().elsewhere = vec![(0, "by-invitation".into())];
    assert_eq!(look(), registration_look::Look::Found);
    assert_eq!(lib.fake.w().searches, 2);
}
