use super::*;
use crate::platform::restored_locks;
use crate::platform::startup::DashPayStatus;
use crate::platform::unfinished_conformance::{on_engine_stack, tracked, transaction};
use key_wallet::managed_account::managed_account_trait::ManagedAccountTrait;
use platform_wallet::{AssetLockFundingType, AssetLockStatus};

/// The library's refusal to register from the lock at `outpoint`; `None`
/// once its check has passed: the session is offline, so the call then ends
/// on the network or runs on.
pub(super) async fn refusal(
    library: &flow::PwLib,
    outpoint: OutPoint,
    index: u32,
    permit: &CallPermit,
) -> Option<PlatformError> {
    let runtime = tokio::runtime::Handle::current();
    let ended = on_engine_stack(|| {
        runtime.block_on(async {
            let call = library.register_identity(outpoint, index, permit);
            tokio::time::timeout(Duration::from_secs(3), call).await
        })
    });
    match ended {
        Ok(Err(e)) if refuses(&e) => Some(e),
        _ => None,
    }
}

/// The errors of the library's `refuse_a_lock_another_registration_holds`.
fn refuses(e: &PlatformError) -> bool {
    let text = format!("{e:?}").to_lowercase();
    [
        "is ineligible for",
        "cannot be reused",
        "not tracked",
        "funds the registration of identity slot",
    ]
    .iter()
    .any(|why| text.contains(why))
}

impl Fixture {
    /// The real library beside a fake Platform.
    pub(super) fn over_the_library(&self) -> Hooked {
        let wallet = self.engine.block_on(self.session.wallet(&self.wallet));
        Hooked {
            library: Some(self.pw_lib(&wallet.unwrap())),
            ..Hooked::new(&self.fake())
        }
    }

    /// The library tracks lock `n`, of `funding` at `index`, as `status`,
    /// with its ChainLock proof.
    pub(super) fn tracks(
        &self,
        n: u8,
        funding: AssetLockFundingType,
        index: u32,
        status: AssetLockStatus,
    ) -> OutPoint {
        self.tracks_of(n, funding, index, status, (flow::LOCK_DUFFS, 0))
    }

    /// [`Self::tracks`], the lock being of `duffs` at output `vout`.
    fn tracks_of(
        &self,
        n: u8,
        funding: AssetLockFundingType,
        index: u32,
        status: AssetLockStatus,
        (duffs, vout): (u64, u32),
    ) -> OutPoint {
        self.engine.block_on(async {
            let wallet = self.session.wallet(&self.wallet).await.unwrap();
            let mut state = wallet.state_mut().await;
            let account = state.core_wallet.accounts.identity_registration.as_ref();
            let script = account.unwrap().all_script_pubkeys()[0].clone();
            let tx = transaction(n, vout as usize + 1, duffs, &script);
            let mut lock = tracked(&tx, vout, funding, status, true);
            lock.identity_index = index;
            let at = lock.out_point;
            state.tracked_asset_locks.insert(at, lock);
            at
        })
    }

    /// Lock `n` as a restore reads a registration's back: at index 0,
    /// whatever index it was paid for.
    fn restored(&self, n: u8) -> OutPoint {
        let registration = AssetLockFundingType::IdentityRegistration;
        self.tracks(n, registration, 0, AssetLockStatus::RecoveredFromChain)
    }
}

/// The test double answers a registration from a lock as the library does,
/// for every kind, index and state of lock: a test green over the double
/// cannot rest on a lock the library refuses.
#[test]
fn the_double_refuses_what_the_library_refuses() {
    use AssetLockFundingType::{IdentityRegistration, IdentityTopUp};
    use AssetLockStatus::{ChainLocked, Consumed, RecoveredFromChain};
    let f = fixture(false);
    let lib = f.over_the_library();
    let lease = f.lease();
    let mut answers = Vec::new();
    for (n, (funding, index, status)) in [
        (IdentityRegistration, 1, RecoveredFromChain),
        (IdentityRegistration, 1, ChainLocked),
        (IdentityRegistration, 0, RecoveredFromChain),
        (IdentityRegistration, 5, ChainLocked),
        (IdentityRegistration, 1, Consumed),
        (IdentityTopUp, 1, RecoveredFromChain),
    ]
    .into_iter()
    .enumerate()
    {
        let at = f.tracks(n as u8 + 1, funding, index, status.clone());
        let (library, double) = f.engine.block_on(async {
            lib.tracked_locks().await;
            let permit = lease.call_permit("identity", None).unwrap();
            let library = refusal(lib.library.as_ref().unwrap(), at, 1, &permit).await;
            (library, lib.fake.library_takes(at, 1).err())
        });
        assert_eq!(library, double, "{funding:?} {index} {status:?}");
        answers.push(library.is_none());
    }
    assert_eq!(answers, [true, true, false, false, false, false]);
    let nowhere = OutPoint::new(Txid::from_byte_array([0xaa; 32]), 0);
    let permit = lease.call_permit("identity", None).unwrap();
    let library = lib.library.as_ref().unwrap();
    let refused = (f.engine).block_on(refusal(library, nowhere, 1, &permit));
    assert!(refused.is_some());
    assert_eq!(refused, lib.fake.library_takes(nowhere, 1).err());
}

/// "Finish transfers" creates the identity of a registration a restore
/// found, in a wallet with none.
#[test]
fn finish_registers_a_restored_lock() {
    let f = fixture(false);
    let lib = f.over_the_library();
    let lock = f.restored(1);
    let report = finish_over(&f, &lib);
    assert_eq!((report.resumed, report.completed), (1, 1), "{report:?}");
    let rows = f.rows();
    assert_eq!((rows.len(), phase(&rows[0])), (1, Phase::Done));
    assert_eq!(flow::outpoint_of(&rows[0]), Some(lock));
    let made = flow::b58(&flow::identity_for(lock));
    assert_eq!(rows[0].identity, Some(made));
    assert_eq!(lib.fake.counts(), (0, 1), "nothing paid again");
}

/// The same beside an identity: the new one takes an index of its own.
#[test]
fn finish_registers_a_restored_lock_beside_an_identity() {
    let f = fixture(false);
    let lib = f.over_the_library();
    (lib.fake.w().identities).push((3, "earlier-identity".into()));
    let lock = f.restored(1);
    let report = finish_over(&f, &lib);
    assert_eq!((report.resumed, report.completed), (1, 1), "{report:?}");
    let made = flow::b58(&flow::identity_for(lock));
    let identities = lib.fake.w().identities.clone();
    assert_eq!(identities, [(3, "earlier-identity".into()), (4, made)]);
}

/// A lock this install's library still tracks at the index it was paid for,
/// whose registration is gone: its new row has another index.
#[test]
fn finish_registers_a_lock_tracked_at_another_index() {
    let f = fixture(false);
    let lib = f.over_the_library();
    let registration = AssetLockFundingType::IdentityRegistration;
    f.tracks(1, registration, 5, AssetLockStatus::ChainLocked);
    let report = finish_over(&f, &lib);
    assert_eq!((report.resumed, report.completed), (1, 1), "{report:?}");
    assert_ne!(f.rows()[0].identity_index, Some(5));
}

/// A lock Platform already used: "Finish transfers" makes no row of it once
/// that is proved, and no second identity when only the identity is known.
#[test]
fn finish_leaves_a_used_restored_lock_alone() {
    let f = fixture(false);
    let lib = f.over_the_library();
    let proved = f.restored(1);
    let discovered = f.restored(2);
    let made = flow::b58(&flow::identity_for(discovered));
    lib.fake.w().identities.push((0, made));
    (f.engine).block_on(restored_locks::record_used(&f.session, f.wallet, proved));
    let report = finish_over(&f, &lib);
    let counts = (report.resumed, report.completed, report.still_pending);
    assert_eq!(counts, (0, 0, 0), "{report:?}");
    assert!(f.rows().is_empty());
    assert_eq!(lib.fake.counts(), (0, 0));
}

/// A registration the background check listed is continued over the
/// library's check too.
#[test]
fn a_listed_restored_registration_is_continued() {
    let f = fixture(false);
    let lib = Arc::new(f.over_the_library());
    let lock = f.restored(1);
    f.engine.block_on(registration::import_restored(
        &f.session,
        f.wallet,
        &*lib,
        &[lock].into(),
    ));
    let draft = f.rows()[0].id;
    let grant = f.grant(COIN, 10 * COIN * 1000, Credential::None);
    f.engine
        .block_on(registration::resume(
            &f.session,
            f.wallet,
            Arc::clone(&lib),
            &draft.to_string(),
            Some(grant),
        ))
        .unwrap();
    f.settle(draft);
    let row = f.row(draft);
    assert_eq!((phase(&row), row.error), (Phase::Done, None));
    assert_eq!(lib.fake.counts(), (0, 1));
}

impl Fixture {
    /// The restored registration locks no identity can be made from: one duff
    /// short of it, and one whose credit is its transaction's second.
    fn unfit(&self) -> [(u64, u32); 2] {
        let least = crate::platform::credit_costs::registration_least(&self.session);
        [(least.unwrap() - 1, 0), (flow::LOCK_DUFFS, 1)]
    }

    fn restored_unfit(&self, n: u8, lock: (u64, u32)) -> OutPoint {
        let registration = AssetLockFundingType::IdentityRegistration;
        let recovered = AssetLockStatus::RecoveredFromChain;
        self.tracks_of(n, registration, 0, recovered, lock)
    }

    /// A new registration is started and gets its identity; its row is the
    /// wallet's only one.
    fn registers(&self, lib: &Arc<Hooked>) {
        let draft: i64 = (self.engine)
            .block_on(registration::start(
                &self.session,
                self.wallet,
                Arc::clone(lib),
                request("erin2"),
                self.grant(COIN, 10 * COIN * 1000, Credential::None),
            ))
            .unwrap()
            .parse()
            .unwrap();
        self.settle(draft);
        let rows = self.rows();
        assert_eq!((rows.len(), rows[0].id), (1, draft));
        assert_eq!(
            (phase(&rows[0]), rows[0].error.as_deref()),
            (Phase::Done, None)
        );
        assert_eq!(lib.fake.counts(), (1, 1));
    }

    fn says_registering(&self) -> bool {
        let status = self.session.dashpay_status_of(self.wallet).unwrap();
        matches!(status, DashPayStatus::Registering { .. })
    }
}

/// A restored payment no identity can be made from: "Finish transfers" makes
/// no registration of it and says one transfer is left, and a registration
/// started then is not held up by it.
#[test]
fn a_payment_no_identity_can_be_made_from_gets_no_registration() {
    for kind in [0, 1] {
        let f = fixture(false);
        let lib = Arc::new(f.over_the_library());
        f.restored_unfit(1, f.unfit()[kind]);
        let report = finish_over(&f, &*lib);
        let counts = (report.resumed, report.completed, report.still_pending);
        assert_eq!(counts, (0, 0, 1), "{report:?}");
        assert!(f.rows().is_empty());
        f.registers(&lib);
    }
}

/// Such a payment short of its ChainLock: no registration is made of it
/// either, and one started meanwhile waits for that, then goes on.
#[test]
fn a_registration_waits_while_such_a_payment_has_no_proof() {
    let f = fixture(false);
    let lib = Arc::new(f.over_the_library());
    let registration = AssetLockFundingType::IdentityRegistration;
    let lock = f.tracks_of(1, registration, 0, AssetLockStatus::Broadcast, f.unfit()[0]);
    assert_eq!(finish_over(&f, &*lib).still_pending, 1);
    assert!(f.rows().is_empty());
    let grant = || f.grant(COIN, 10 * COIN * 1000, Credential::None);
    let draft: i64 = (f.engine)
        .block_on(registration::start(
            &f.session,
            f.wallet,
            Arc::clone(&lib),
            request("erin2"),
            grant(),
        ))
        .unwrap()
        .parse()
        .unwrap();
    eventually("it waits for the ChainLock", || {
        let shown = registration::statuses(&f.session, f.wallet, &*lib);
        let shown = f.engine.block_on(shown).unwrap();
        shown[0].waiting == Some(RegistrationWait::ChainLock)
    });
    f.kill(draft);
    assert_eq!(f.row(draft).error, None);
    assert_eq!(lib.fake.counts(), (0, 0));

    f.engine.block_on(async {
        let wallet = f.session.wallet(&f.wallet).await.unwrap();
        let mut state = wallet.state_mut().await;
        let lock = state.tracked_asset_locks.get_mut(&lock).unwrap();
        lock.status = AssetLockStatus::ChainLocked;
    });
    f.engine
        .block_on(registration::resume(
            &f.session,
            f.wallet,
            Arc::clone(&lib),
            &draft.to_string(),
            Some(grant()),
        ))
        .unwrap();
    f.settle(draft);
    assert_eq!(phase(&f.row(draft)), Phase::Done);
    assert_eq!(lib.fake.counts(), (1, 1));
}

/// The registration an earlier version made for such a payment is removed by
/// the background look, by "Finish transfers" and by a start, whichever comes
/// first: the wallet no longer reads as registering, and can register.
#[test]
fn a_registration_made_for_such_a_payment_is_removed() {
    let ways = [Way::Look, Way::Finish, Way::Start];
    for (n, way) in ways.into_iter().enumerate() {
        for (kind, index, failed) in [(0, 1, false), (0, 4, true), (1, 1, true)] {
            let f = fixture(false);
            let lib = Arc::new(f.over_the_library());
            let lock = f.restored_unfit(1, f.unfit()[kind]);
            f.made_earlier(lock, index, failed);
            assert!(f.says_registering(), "{n} {kind} {index}");
            match way {
                Way::Look => {
                    restored_locks::start(&f.session, f.wallet);
                    eventually("the row is removed", || f.rows().is_empty());
                }
                Way::Finish => {
                    assert_eq!(finish_over(&f, &*lib).still_pending, 1);
                    assert!(f.rows().is_empty());
                }
                Way::Start => {}
            }
            if !matches!(way, Way::Start) {
                assert!(!f.says_registering(), "{n} {kind} {index}");
            }
            f.registers(&lib);
        }
    }
}

enum Way {
    Look,
    Finish,
    Start,
}

/// A registration of the same kind whose payment is good is left alone.
#[test]
fn a_registration_made_for_a_good_payment_is_kept() {
    let f = fixture(false);
    let lib = f.over_the_library();
    let lock = f.restored(1);
    f.made_earlier(lock, 1, true);
    f.engine
        .block_on(registration::drop_unfinishable(&f.session, f.wallet, &lib));
    assert_eq!(f.rows().len(), 1);
    assert_eq!(finish_over(&f, &lib).completed, 1);
}

impl Fixture {
    /// The unnamed row "Finish transfers" of an earlier version made for
    /// `lock`.
    fn made_earlier(&self, lock: OutPoint, index: u32, failed: bool) {
        let (db, w) = (self.appdb(), self.wallet.to_string());
        let row = NewRegistration {
            identity_index: Some(index),
            phase: Phase::ProofWaiting.as_str().into(),
            initial_profile: None,
            ..core_row("")
        };
        let made = db.adopt_registration_lock(&w, &flow::canonical(lock), &row, 1);
        let Ok(dw_appdb::Adoption::Inserted(id)) = made else {
            panic!("not inserted");
        };
        if failed {
            let change = RegistrationChange {
                failure: Some(Some(("internal".into(), true))),
                ..Default::default()
            };
            let waiting = Phase::ProofWaiting.as_str();
            db.update_registration(&w, id, 0, waiting, false, &change, 1)
                .unwrap();
        }
    }
}
