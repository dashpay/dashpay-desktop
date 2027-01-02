//! Opus-high MN-4: one test per contract rule that a review mutant broke
//! with no test catching it (mutants B, I, N, O, W, G, H, R and F of
//! `/work/scratch/dp1-02-opus/review-probes.patch`).

use super::*;
use crate::platform::DispatchState;
use crate::platform::lease::mode_b::FundingStepView;
use crate::platform::registration_ledger::test_views::Views;
use crate::platform::registration_ledger::{IndexOwner, Ledger, Standing, Taker};

/// The fixture's [`Fake`] with one twist the library can show but the
/// Fake does not script.
struct Hooked {
    fake: Arc<Fake>,
    /// `fund` reports a failure that tracked its lock as `NotSent`.
    fund_not_sent: bool,
    /// The funded lock gains its InstantSend proof after the call decided
    /// its error and before the flow reads the locks (Sol r6 R6-01).
    proof_before_return: bool,
    /// Another device's registration lock on the seed shows up, rebuilt
    /// from the mempool, while the call runs (Sol r6 R6-03).
    foreign_after_fund: bool,
    /// An `Ok` reports this outpoint instead of the call's own lock (I3).
    ok_returns: Option<OutPoint>,
    /// The call's own lock is untracked before the flow reads the locks.
    own_lock_away: bool,
    /// Platform's profile reads, scripted ahead of the Fake's own.
    profile_reads: Mutex<std::collections::VecDeque<Result<Option<ProfileRecord>, PlatformError>>>,
    /// Runs before a `tracked_locks` read once it returns `true`, then
    /// never again.
    before_locks: Mutex<Option<Box<dyn FnMut() -> bool + Send>>>,
    /// Scripted `identities()` errors, popped in order; `None` delegates to `fake`.
    identities_results: Mutex<std::collections::VecDeque<Option<PlatformError>>>,
    /// The real library: it lists the locks, beside those `fake` funds, and
    /// a registration is created only from one of its that it does not refuse.
    library: Option<flow::PwLib>,
}

impl Hooked {
    fn new(fake: &Arc<Fake>) -> Self {
        Self {
            fake: Arc::clone(fake),
            fund_not_sent: false,
            proof_before_return: false,
            foreign_after_fund: false,
            ok_returns: None,
            own_lock_away: false,
            profile_reads: Mutex::default(),
            before_locks: Mutex::new(None),
            identities_results: Mutex::default(),
            library: None,
        }
    }
}

impl RegistrationLib for Hooked {
    async fn tracked_locks(&self) -> Vec<LockInfo> {
        {
            let mut hook = self.before_locks.lock().unwrap();
            if hook.as_mut().is_some_and(|h| h()) {
                *hook = None;
            }
        }
        if let Some(library) = &self.library {
            let mut locks = library.tracked_locks().await;
            let mut w = self.fake.w();
            let funded = |l: &LockInfo| !locks.iter().any(|t| t.outpoint == l.outpoint);
            let funded: Vec<_> = w.locks.iter().filter(|l| funded(l)).cloned().collect();
            locks.extend(funded);
            w.locks.clone_from(&locks);
            return locks;
        }
        self.fake.tracked_locks().await
    }

    async fn identities(&self) -> Result<Vec<(u32, String)>, PlatformError> {
        if let Some(Some(err)) = self.identities_results.lock().unwrap().pop_front() {
            return Err(err);
        }
        self.fake.identities().await
    }

    async fn spendable(&self) -> Result<Spendable, PlatformError> {
        self.fake.spendable().await
    }

    async fn fee_bound(&self, duffs: u64) -> Result<LockFee, PlatformError> {
        self.fake.fee_bound(duffs).await
    }

    fn funding_hold(&self) -> Option<RegistrationWait> {
        self.fake.funding_hold()
    }

    fn claim_hold(&self) -> Option<RegistrationWait> {
        self.fake.claim_hold()
    }

    fn network(&self) -> DashNetwork {
        self.fake.network()
    }

    async fn invitation(
        &self,
        link_id: &str,
    ) -> Result<
        (
            crate::platform::invitations::InvitationStatus,
            Option<String>,
        ),
        crate::platform::errors::InvitationError,
    > {
        self.fake.invitation(link_id).await
    }

    async fn claim_invitation(
        &self,
        link: &str,
        index: u32,
        permit: &CallPermit,
    ) -> Result<String, flow::ClaimError> {
        self.fake.claim_invitation(link, index, permit).await
    }

    async fn request_inviter(
        &self,
        identity: &str,
        inviter: &str,
        lease: &Lease,
    ) -> Result<(), crate::platform::errors::ContactError> {
        self.fake.request_inviter(identity, inviter, lease).await
    }

    async fn shielded_facts(
        &self,
    ) -> Result<crate::platform::registration::ShieldedFacts, PlatformError> {
        self.fake.shielded_facts().await
    }

    async fn platform_plan(
        &self,
        funding: u64,
    ) -> Result<
        crate::platform::registration_platform::RegisterPlan,
        crate::platform::errors::CreditsError,
    > {
        self.fake.platform_plan(funding).await
    }

    fn platform_fund<'a>(
        &'a self,
        ask: crate::platform::platform_moves::RegisterAsk,
        lease: Option<&'a Lease>,
        write_plan: crate::platform::platform_moves::PlanWriter<'a>,
    ) -> crate::platform::platform_moves::PlanFund<'a> {
        self.fake.platform_fund(ask, lease, write_plan)
    }

    async fn funding_permit(
        &self,
        lease: &Lease,
        step: String,
        key: FundingKey,
        lock_duffs: u64,
    ) -> Result<CallPermit, FundError> {
        self.fake.funding_permit(lease, step, key, lock_duffs).await
    }

    async fn fund(
        &self,
        duffs: u64,
        index: u32,
        permit: &CallPermit,
    ) -> Result<OutPoint, FundError> {
        let funded = self.fake.fund(duffs, index, permit).await;
        if self.proof_before_return {
            let lock = self.fake.w().locks[0].outpoint;
            self.fake.set_status(lock, LockStatus::InstantSendLocked);
        }
        if self.foreign_after_fund {
            self.fake.w().locks.push(LockInfo {
                outpoint: OutPoint::new(Txid::from_byte_array([99; 32]), 0),
                registration: true,
                identity_index: 0,
                account: 0,
                amount: flow::LOCK_DUFFS,
                status: LockStatus::Broadcast,
            });
        }
        if self.own_lock_away
            && let Ok(own) = &funded
        {
            self.fake.w().locks.retain(|l| l.outpoint != *own);
        }
        match funded {
            Err(FundError::Failed(e)) if self.fund_not_sent => Err(FundError::NotSent(e)),
            Ok(_) if let Some(other) = self.ok_returns => Ok(other),
            other => other,
        }
    }

    async fn wait_proof(&self, outpoint: OutPoint, timeout: Duration) -> Result<(), FundError> {
        self.fake.wait_proof(outpoint, timeout).await
    }

    async fn spv_synced(&self) -> bool {
        self.fake.spv_synced().await
    }

    async fn tracked_row(&self, outpoint: OutPoint) -> Option<TrackedRow> {
        self.fake.tracked_row(outpoint).await
    }

    async fn find_identity(&self, outpoint: OutPoint) -> Result<Option<String>, PlatformError> {
        self.fake.find_identity(outpoint).await
    }

    async fn search_identities(&self, gap: u32) -> Result<(), PlatformError> {
        self.fake.search_identities(gap).await
    }

    async fn take_index(&self, outpoint: OutPoint, index: u32) -> Result<(), PlatformError> {
        self.fake.take_index(outpoint, index).await?;
        match &self.library {
            Some(library) => library.take_index(outpoint, index).await,
            None => Ok(()),
        }
    }

    async fn register_identity(
        &self,
        outpoint: OutPoint,
        index: u32,
        permit: &CallPermit,
    ) -> Result<String, PlatformError> {
        if let Some(library) = &self.library
            && (library.tracked_locks().await.iter()).any(|l| l.outpoint == outpoint)
            && let Some(refused) = library::refusal(library, outpoint, index, permit).await
        {
            return Err(refused);
        }
        self.fake.register_identity(outpoint, index, permit).await
    }

    async fn register_name(
        &self,
        identity: &str,
        label: &str,
        lease: &Lease,
    ) -> Result<NameOutcome, NameError> {
        self.fake.register_name(identity, label, lease).await
    }

    async fn platform_profile(
        &self,
        identity: &str,
    ) -> Result<Option<ProfileRecord>, PlatformError> {
        let scripted = self.profile_reads.lock().unwrap().pop_front();
        match scripted {
            Some(read) => read,
            None => self.fake.platform_profile(identity).await,
        }
    }

    async fn create_profile(
        &self,
        identity: &str,
        index: u32,
        profile: &ProfileRecord,
        lease: &Lease,
    ) -> Result<(), PlatformError> {
        self.fake
            .create_profile(identity, index, profile, lease)
            .await
    }

    async fn update_profile(
        &self,
        identity: &str,
        index: u32,
        profile: &ProfileRecord,
        lease: &Lease,
    ) -> Result<(), PlatformError> {
        self.fake
            .update_profile(identity, index, profile, lease)
            .await
    }

    async fn name_lookup(
        &self,
        check: &crate::platform::names::UsernameCheck,
    ) -> Result<crate::platform::names::Lookup, PlatformError> {
        self.fake.name_lookup(check).await
    }

    async fn name_credits(&self, label: &str) -> Result<u64, NameError> {
        self.fake.name_credits(label).await
    }

    async fn platform_version(&self) -> &'static dpp::version::PlatformVersion {
        self.fake.platform_version().await
    }

    async fn credit_balance(&self, identity: &str) -> Result<Option<u64>, PlatformError> {
        self.fake.credit_balance(identity).await
    }

    async fn fallback_address(&self) -> Result<String, PlatformError> {
        self.fake.fallback_address().await
    }

    async fn shielded_identity_matches_index(
        &self,
        draft_identity: (i64, &str),
        expected_index: u32,
        lease: Option<&Lease>,
    ) -> Result<bool, PlatformError> {
        self.fake
            .shielded_identity_matches_index(draft_identity, expected_index, lease)
            .await
    }

    async fn shielded_fund(
        &self,
        ask: crate::platform::registration_shielded::ShieldedAsk,
        lease: Option<&Lease>,
    ) -> Result<crate::platform::registration_shielded::ShieldedOutcome, PlatformError> {
        self.fake.shielded_fund(ask, lease).await
    }
}

/// A restored `KeysPrepared` row at `index` with nothing funded.
fn prepared_row(index: u32) -> NewRegistration {
    let mut row = core_row(PLAIN);
    row.identity_index = Some(index);
    row.phase = Phase::KeysPrepared.as_str().into();
    row
}

/// [`prepared_row`] as a newer build wrote it: this build cannot read it.
fn unreadable_row(index: u32) -> NewRegistration {
    let mut row = prepared_row(index);
    row.funding = r#"{"v":2,"kind":"core_balance","lock_duffs":3000000}"#.into();
    row
}

/// The changeset tap's report of the registration lock `outpoint` built
/// for `index`; the draft it moved.
fn tap(f: &Fixture, outpoint: OutPoint, index: u32) -> Option<i64> {
    flow::lock_tracked(
        &f.session.platform.registrations,
        &f.appdb(),
        &f.session.leases,
        f.wallet,
        tapped(outpoint, Some(index)),
    )
    .unwrap()
}

fn held_by(f: &Fixture, outpoint: OutPoint) -> Vec<i64> {
    f.rows()
        .into_iter()
        .filter(|r| flow::outpoint_of(r) == Some(outpoint))
        .map(|r| r.id)
        .collect()
}

/// Opus-high MN-4 (W): the tap's lock goes to the row whose funding call
/// runs, not to the first row at its index. A row restored behind reality
/// lands at the index while the newer row's call runs; the lock that call
/// built (signed, P2b's record: `Step`, DP1-02 §3.4) is the newer row's.
#[test]
fn the_tap_gives_its_lock_to_the_row_whose_funding_call_runs() {
    let f = fixture(false);
    let lib = f.fake();
    // The call signs and records its lock, and the tap reports it below.
    lib.w().skip_tap = true;
    lib.hang_at(Call::Fund, When::Tracked);
    let older = f.insert(prepared_row(9));
    let calling = f.insert(prepared_row(1));
    f.spawn(&lib, calling, Some(f.lease()));
    eventually("the funding call runs", || {
        f.session
            .platform
            .registrations
            .get((f.wallet, calling))
            .in_call
    });
    let moved = f
        .appdb()
        .update_registration(
            &f.wallet.to_string(),
            older,
            f.row(older).owner,
            Phase::KeysPrepared.as_str(),
            false,
            &RegistrationChange {
                identity_index: Some(1),
                ..Default::default()
            },
            2,
        )
        .unwrap();
    assert_eq!(moved, dw_appdb::RegistrationUpdate::Applied);
    eventually("the call signed its lock", || {
        lib.hung.load(Ordering::SeqCst)
    });
    let lock = lib.w().locks[0].outpoint;
    assert_eq!(tap(&f, lock, 1), Some(calling));
    assert_eq!(held_by(&f, lock), [calling]);
    let older = f.row(older);
    assert_eq!(
        (phase(&older), older.asset_lock_outpoint),
        (Phase::KeysPrepared, None)
    );
    f.kill(calling);
}

/// Opus-high MN-4 (B), DEC-173 (2): the tap gives a lock to no row while a
/// row this build cannot read, with no outpoint or identity and past
/// `Draft`, sits at its index: that row may have built it. The readable
/// row beside it stays unfunded, and the unreadable row's funds count as
/// committed.
#[test]
fn the_tap_gives_no_lock_while_an_unreadable_row_sits_at_its_index() {
    let f = fixture(false);
    let lib = f.fake();
    let readable = f.insert(prepared_row(1));
    let unreadable = f.insert(unreadable_row(1));
    let lock = lib.lock_at(1, LockStatus::Built);
    assert_eq!(tap(&f, lock, 1), None);
    assert!(held_by(&f, lock).is_empty(), "{:?}", f.rows());
    let row = f.row(readable);
    assert_eq!(
        (phase(&row), row.asset_lock_outpoint),
        (Phase::KeysPrepared, None)
    );
    assert!(f.status(&lib, unreadable).funds_committed);
}

/// Opus-high MN-4 (I), DEC-173 (1): a run whose generation was taken stops
/// at its next write. The generation is taken while the run waits for its
/// proof, between its `ProofWaiting` write and its identity write: the
/// identity write does not apply, the run ends, and the claim that took the
/// row finishes it with the one identity.
#[test]
fn a_run_whose_generation_was_taken_stops_at_its_next_write() {
    let f = fixture(false);
    let lib = f.fake();
    lib.w().proof_arrives = false;
    let draft = adopted_lock_row(&f, &lib, 1, LockStatus::Broadcast);
    f.spawn(&lib, draft, Some(f.lease()));
    eventually("the proof wait", || !lib.w().waits.is_empty());
    assert_eq!(phase(&f.row(draft)), Phase::ProofWaiting);
    let raised = f
        .appdb()
        .claim_registration(&f.wallet.to_string(), draft)
        .unwrap()
        .unwrap();
    lib.w().proof_arrives = true;
    eventually("the run whose generation was taken stops", || {
        !f.running(draft)
    });
    let row = f.row(draft);
    assert_eq!(
        (phase(&row), row.identity.as_deref(), row.owner),
        (Phase::ProofWaiting, None, raised),
        "a write of the lost generation applied"
    );
    f.drive(&lib, draft, Some(f.lease()), false);
    assert_eq!(phase(&f.row(draft)), Phase::Done);
    assert_eq!(lib.counts(), (0, 1));
}

/// Opus-high MN-4 (N): "Finish transfers" gives a lock whose index the
/// library lost to a restored row waiting for one, not to one whose
/// funding call runs. Before its signature that call's step is `Unknown`,
/// so the lock may be its own: `Contested` (DP1-02 §3.4, §10 R6-03), given
/// to no row, and pending with the step (§5.2). Nor to a recovery row once
/// the call has released a signature: a step in its call isn't wedged
/// (DEC-198).
#[test]
fn finish_gives_no_unindexed_lock_to_a_row_whose_funding_call_runs() {
    for released in [false, true] {
        finish_gives_no_unindexed_lock_to_a_calling_row(released);
    }
}

fn finish_gives_no_unindexed_lock_to_a_calling_row(released: bool) {
    let f = fixture(false);
    let lib = f.fake();
    lib.hang_at(Call::Fund, When::Before);
    let calling = f.insert(prepared_row(2));
    f.spawn(&lib, calling, Some(f.lease()));
    // Inside the library call, its permit's marker durable: `in_call`
    // alone is set before the permit, when nothing can have signed the lock
    // yet and Finish rightly recovers it.
    eventually("the funding call runs", || lib.hung.load(Ordering::SeqCst));
    assert!(
        f.session
            .platform
            .registrations
            .get((f.wallet, calling))
            .in_call
    );
    let views = Views::new(&f.session.leases, f.wallet);
    if released {
        views.set_released(calling, crate::events::unix_now() - 2 * 3600);
    }
    let lock = lib.lock_at(0, LockStatus::RecoveredFromChain);
    let report = f
        .engine
        .block_on(registration::finish(
            &f.session,
            f.wallet,
            &*lib,
            f.grant(COIN, 10 * COIN * 1000, Credential::None),
        ))
        .unwrap();
    let row = f.row(calling);
    assert_eq!(
        (phase(&row), row.asset_lock_outpoint),
        (Phase::KeysPrepared, None),
        "Finish gave the calling row a lock"
    );
    assert!(held_by(&f, lock).is_empty(), "{:?}", f.rows());
    assert_eq!(f.rows().len(), 1, "a recovery row for a contested lock");
    assert_eq!(report.still_pending, 2, "the step and the lock: {report:?}");
    f.kill(calling);
}

/// The window before P2b's marker, which the test above waits past:
/// `calling` is set (OD-05) and the step has no marker yet. Nothing can
/// have signed (the marker is durable before the library starts), so an
/// unindexed lock is `Free`, never the calling row's (`¬calling`, §5.1), and
/// Finish gives it to a recovery row at a fresh index (§6). The call then
/// funds its own lock at its own index.
#[test]
fn finish_before_the_marker_gives_an_unindexed_lock_to_recovery() {
    let f = fixture(false);
    let lib = f.fake();
    lib.permit_hold.store(true, Ordering::SeqCst);
    let calling = f.insert(prepared_row(2));
    f.spawn(&lib, calling, Some(f.lease()));
    eventually("the call waits for its permit", || {
        lib.hung.load(Ordering::SeqCst)
    });
    assert!(
        f.session
            .platform
            .registrations
            .get((f.wallet, calling))
            .in_call
    );
    let steps = f.session.leases.registration_funding_steps(f.wallet);
    assert!(steps.is_ok_and(|s| s.is_empty()), "no marker yet");
    let lock = lib.lock_at(0, LockStatus::RecoveredFromChain);
    f.engine
        .block_on(registration::finish(
            &f.session,
            f.wallet,
            &*lib,
            f.grant(COIN, 10 * COIN * 1000, Credential::None),
        ))
        .unwrap();
    let row = f.row(calling);
    assert_eq!(
        (phase(&row), row.asset_lock_outpoint),
        (Phase::KeysPrepared, None),
        "Finish gave the calling row a lock"
    );
    let [recovery] = held_by(&f, lock)[..] else {
        panic!("no recovery row: {:?}", f.rows());
    };
    assert_ne!(recovery, calling);
    assert_ne!(f.row(recovery).identity_index, Some(2));
    lib.hang_at(Call::WaitProof, When::Before);
    lib.permit_hold.store(false, Ordering::SeqCst);
    eventually("the call funds its own lock", || {
        flow::outpoint_of(&f.row(calling)).is_some()
    });
    assert_ne!(flow::outpoint_of(&f.row(calling)), Some(lock));
    assert_eq!(held_by(&f, lock), [recovery]);
    assert_eq!(lib.counts().0, 1);
    f.kill(calling);
}

/// Sol f1 r2: with the wallet's highest identity index at `u32::MAX`,
/// "Finish transfers" gives a recovered lock no row rather than one at an
/// index in use (`next_index` once saturated there): the lock stays
/// pending.
#[test]
fn finish_adopts_no_lock_once_no_identity_index_is_left() {
    let f = fixture(false);
    let lib = f.fake();
    lib.w().identities.push((u32::MAX, "taken".into()));
    let lock = lib.lock_at(0, LockStatus::RecoveredFromChain);
    let report = f
        .engine
        .block_on(registration::finish(
            &f.session,
            f.wallet,
            &*lib,
            f.grant(COIN, 10 * COIN * 1000, Credential::None),
        ))
        .unwrap();
    assert!(f.rows().is_empty(), "{:?}", f.rows());
    assert!(held_by(&f, lock).is_empty());
    assert_eq!(report.still_pending, 1, "the lock: {report:?}");
}

/// Sol f1 r2: a new flow takes no index once none is left, and fails for
/// good instead of taking the highest one in use.
#[test]
fn a_flow_fails_once_no_identity_index_is_left() {
    let f = fixture(false);
    let lib = f.fake();
    lib.w().identities.push((
        crate::platform::registration_ledger::MAX_IDENTITY_INDEX,
        "taken".into(),
    ));
    let draft = f.insert(core_row(PLAIN));
    f.drive(&lib, draft, Some(f.lease()), false);
    let row = f.row(draft);
    assert_eq!(row.identity_index, None);
    assert_eq!(
        (row.error.as_deref(), row.retryable),
        (
            Some(
                PlatformError::Internal {
                    detail: String::new()
                }
                .code()
            ),
            false
        )
    );
    assert_eq!(lib.counts(), (0, 0));
}

/// Opus-high MN-4 (O), H12: after a failed funding call a tracked lock
/// means committed, whatever the error's class. A call that reports
/// `NotSent` with its lock still tracked leaves the row funded at that
/// lock, never unfunded, and the flow goes on with it to the end.
#[test]
fn a_tracked_lock_wins_over_a_not_sent_failure() {
    let f = fixture(false);
    let fake = f.fake();
    fake.w().fund_script = Some(FundScript::FailTracked);
    let lib = Hooked {
        fund_not_sent: true,
        ..Hooked::new(&fake)
    };
    let draft = f.insert(core_row(PLAIN));
    let lease = f.lease();
    f.engine
        .block_on(async {
            let claim = f
                .session
                .platform
                .registrations
                .claim(&f.session, (f.wallet, draft))
                .await?
                .expect("the flow is free");
            Driver::new(&f.session, &lib, &claim, Some(lease), true)
                .run()
                .await
        })
        .unwrap();
    let lock = fake.w().locks.first().map(|l| l.outpoint);
    let row = f.row(draft);
    assert_eq!(
        (phase(&row), row.error.as_deref()),
        (Phase::Done, None),
        "the tracked row was unfunded"
    );
    assert_eq!(flow::outpoint_of(&row), lock);
    assert_eq!(fake.counts(), (1, 1));
}

/// Opus-high MN-4 (G): rows restored behind reality may share an index;
/// a flow not yet funded leaves it to an older row there and takes a new
/// one. Both register, each at its own index, the older at the shared one.
#[test]
fn a_shared_index_stays_with_the_older_row() {
    let f = fixture(false);
    let lib = f.fake();
    let older = f.insert(prepared_row(1));
    let newer = f.insert(prepared_row(1));
    f.drive(&lib, newer, Some(f.lease()), false);
    let row = f.row(newer);
    assert_eq!((phase(&row), row.identity_index), (Phase::Done, Some(2)));
    let row = f.row(older);
    assert_eq!(
        (phase(&row), row.identity_index, row.asset_lock_outpoint),
        (Phase::KeysPrepared, Some(1), None)
    );
    f.drive(&lib, older, Some(f.lease()), false);
    let row = f.row(older);
    assert_eq!((phase(&row), row.identity_index), (Phase::Done, Some(1)));
    assert_eq!(lib.counts(), (2, 2));
}

/// Opus-high MN-4 (H): an identity with no lock to prove it is never
/// adopted. One appears at a funded row's index (not the one its lock
/// derives); the row registers the identity its own lock makes.
#[test]
fn a_funded_row_adopts_no_identity_its_lock_does_not_derive() {
    let f = fixture(false);
    let lib = f.fake();
    lib.w().proof_arrives = false;
    let draft = adopted_lock_row(&f, &lib, 1, LockStatus::Broadcast);
    f.drive(&lib, draft, Some(f.lease()), false);
    let row = f.row(draft);
    assert_eq!(phase(&row), Phase::ProofWaiting);
    let lock = flow::outpoint_of(&row).unwrap();
    lib.w().identities.push((1, "unproven".into()));
    lib.set_status(lock, LockStatus::ChainLocked);
    f.drive(&lib, draft, Some(f.lease()), false);
    let row = f.row(draft);
    assert_eq!(
        (phase(&row), row.identity),
        (Phase::Done, Some(flow::b58(&flow::identity_for(lock))))
    );
    assert_eq!(lib.counts(), (0, 1));
}

/// Opus-high MN-4 (R), DEC-171 (3): a row this build cannot read holds the
/// lock built for its index, which is never given to another row. A
/// readable row at that index does not adopt it as an unheld lock: it
/// takes a new index and funds its own.
#[test]
fn an_unreadable_rows_lock_is_not_unheld_for_a_row_beside_it() {
    let f = fixture(false);
    let lib = f.fake();
    let unreadable = f.insert(unreadable_row(1));
    let lock = lib.lock_at(1, LockStatus::ChainLocked);
    let readable = f.insert(prepared_row(1));
    f.drive(&lib, readable, Some(f.lease()), false);
    let row = f.row(readable);
    assert_eq!((phase(&row), row.identity_index), (Phase::Done, Some(2)));
    assert_ne!(flow::outpoint_of(&row), Some(lock));
    assert!(held_by(&f, lock).is_empty(), "{:?}", f.rows());
    assert!(f.status(&lib, unreadable).funds_committed);
    assert_eq!(lib.counts(), (1, 1));
}

/// Opus-high MN-4 (F), DEC-173: a discard judges again on the rows read in
/// its delete's own job. The tap records a lock for the row after the
/// first look found it unfunded and the discard took its claim: the
/// discard is refused and the row keeps its lock.
#[test]
fn a_discard_refuses_a_row_funded_after_its_first_look() {
    let f = fixture(false);
    let fake = f.fake();
    let draft = f.insert(prepared_row(1));
    let lib = Arc::new(Hooked::new(&fake));
    let lock = Arc::new(Mutex::new(None));
    let hook = {
        let (session, appdb, wallet, fake, lock) = (
            Arc::clone(&f.session),
            f.appdb(),
            f.wallet,
            Arc::clone(&fake),
            Arc::clone(&lock),
        );
        let first = f.row(draft).owner;
        move || {
            // Once the discard holds the claim it raised.
            let row = appdb.registration_row(&wallet.to_string(), draft);
            if row.unwrap().is_none_or(|r| r.owner == first) {
                return false;
            }
            let outpoint = fake.lock_at(1, LockStatus::Built);
            let moved = flow::lock_tracked(
                &session.platform.registrations,
                &appdb,
                &session.leases,
                wallet,
                tapped(outpoint, Some(1)),
            );
            assert_eq!(moved.unwrap(), Some(draft));
            *lock.lock().unwrap() = Some(outpoint);
            true
        }
    };
    *lib.before_locks.lock().unwrap() = Some(Box::new(hook));
    let discard = f.engine.block_on(registration::discard(
        &f.session,
        f.wallet,
        Arc::clone(&lib),
        &draft.to_string(),
    ));
    let lock = lock
        .lock()
        .unwrap()
        .expect("the tap ran inside the discard");
    assert_eq!(
        discard.map_err(|e| e.code()),
        Err("invalid_argument"),
        "the discard deleted a row funded after its first look"
    );
    let row = f.row(draft);
    assert_eq!(
        (phase(&row), flow::outpoint_of(&row)),
        (Phase::FundingSent, Some(lock))
    );
    assert!(f.status(&fake, draft).funds_committed);
}

/// One run of `draft` through `lib`, as "Finish transfers" runs it (no
/// waits).
fn run_once(f: &Fixture, lib: &impl RegistrationLib, draft: i64) -> Result<(), PlatformError> {
    let lease = f.lease();
    f.engine.block_on(async {
        let claim = f
            .session
            .platform
            .registrations
            .claim(&f.session, (f.wallet, draft))
            .await?
            .expect("the flow is free");
        Driver::new(&f.session, lib, &claim, Some(lease), false)
            .run()
            .await
    })
}

/// Sol r6 R6-01: the call's own lock gains its proof between the call's
/// error and the flow's read, at index 0 (where a proved lock's index says
/// nothing), and its outpoint never reached the row. With P2b's signed
/// record the row takes it after the call, and the registration ends.
/// Without one (the record never written: the fake breaks PA-2, as no
/// stored lock can) the call released its funding signature, so P2b r6
/// reads the step `MaybeSent` (E0-04 §2a.7): the safe reading, `Unknown`.
/// The row fails `broadcast_unknown` and waits `FundingUnknown`, the lock
/// is `Contested` (no row takes it), new starts wait, and nothing is funded
/// again. Only the wedged step contests the lock, with its release known,
/// so Finish recovers it into a recovery row (DEC-198 am.1).
#[test]
fn review_r6_own_lock_proof_race_must_not_wedge() {
    for unsigned in [false, true] {
        let f = fixture(false);
        let fake = f.fake();
        fake.w().fund_script = Some(FundScript::IsTimeout);
        fake.w().skip_tap = true;
        fake.w().skip_signed = unsigned;
        let lib = Hooked {
            proof_before_return: true,
            ..Hooked::new(&fake)
        };
        let draft = f.insert(core_row(PLAIN));
        run_once(&f, &lib, draft).unwrap();
        let lock = fake.w().locks[0].outpoint;
        let after_call = f.row(draft);
        match unsigned {
            false => assert_eq!(flow::outpoint_of(&after_call), Some(lock)),
            true => assert_eq!(
                (flow::outpoint_of(&after_call), after_call.error.as_deref()),
                (None, Some("platform.broadcast_unknown"))
            ),
        }
        let report = f
            .engine
            .block_on(registration::finish(
                &f.session,
                f.wallet,
                &lib,
                f.grant(COIN, 10 * COIN * 1000, Credential::None),
            ))
            .unwrap();
        let original = f.row(draft);
        assert_eq!(f.rows().len(), 1 + usize::from(unsigned), "{report:?}");
        let start = f.engine.block_on(registration::start(
            &f.session,
            f.wallet,
            Arc::clone(&fake),
            request("erin2"),
            f.grant(COIN, 10 * COIN * 1000, Credential::None),
        ));
        if unsigned {
            assert_eq!(flow::outpoint_of(&original), None);
            let holders = held_by(&f, lock);
            assert!(holders.len() == 1 && holders != [draft], "{:?}", f.rows());
            assert!(report.still_pending > 0, "{report:?}");
            assert_eq!(
                f.status(&fake, draft).waiting,
                Some(RegistrationWait::FundingUnknown)
            );
            assert!(
                matches!(start, Err(RegistrationError::InProgress { draft: ref d }) if *d == draft.to_string()),
                "{start:?}"
            );
            assert_eq!(fake.counts().0, 1);
            continue;
        }
        assert_eq!(flow::outpoint_of(&original), Some(lock));
        assert_eq!(phase(&original), Phase::Done);
        assert!(start.is_ok(), "the wallet stayed blocked: {start:?}");
        assert_eq!(fake.counts(), (1, 1));
    }
}

/// Sol r6 R6-03: another device's registration lock on the seed, rebuilt
/// from the mempool as `Broadcast` at index 0 with this row's amount, shows
/// up while the row's funding call runs and loses its lock. No call of the
/// row signed it, so the row does not take it; it waits for "Finish
/// transfers". The lost lock was signed, so the row's funding may be out: it fails `broadcast_unknown`, not retryable, rather than
/// funding again.
#[test]
fn review_r6_foreign_broadcast_during_a_lost_call_must_wait_for_finish() {
    let f = fixture(false);
    let fake = f.fake();
    fake.w().fund_script = Some(FundScript::Swept);
    fake.w().skip_tap = true;
    fake.w().proof_arrives = false;
    let lib = Hooked {
        foreign_after_fund: true,
        ..Hooked::new(&fake)
    };
    let draft = f.insert(core_row(PLAIN));
    run_once(&f, &lib, draft).unwrap();
    let row = f.row(draft);
    assert_eq!(
        row.asset_lock_outpoint, None,
        "another device's lock waits for Finish"
    );
    assert_eq!(
        (row.error.as_deref(), row.retryable),
        (Some("platform.broadcast_unknown"), false)
    );
    // A resume adopts nothing and funds nothing.
    let resumed = f.engine.block_on(registration::resume(
        &f.session,
        f.wallet,
        Arc::clone(&fake),
        &draft.to_string(),
        Some(f.grant(COIN, 10 * COIN * 1000, Credential::None)),
    ));
    assert!(resumed.is_err());
    assert_eq!(f.row(draft).asset_lock_outpoint, None);
    assert_eq!(fake.counts(), (1, 0));
}

/// Sol r6 R6-03, the rule: a lock rebuilt from the chain as `Broadcast` at
/// index 0 says nothing of who funded it; without a signed record of the
/// row's funding call it is not the row's.
#[test]
fn review_r6_reconstructed_broadcast_during_failed_call_is_not_own() {
    let f = fixture(false);
    let draft = f.insert(prepared_row(0));
    let row = f.row(draft);
    let lock = LockInfo {
        outpoint: OutPoint::new(Txid::from_byte_array([9; 32]), 0),
        registration: true,
        identity_index: 0,
        account: 0,
        amount: flow::LOCK_DUFFS,
        status: LockStatus::Broadcast,
    };
    let ledger = Ledger::new(vec![lock], vec![], vec![row.clone()], vec![], vec![]);
    assert!(ledger.own_lock(&row).is_none());
    // Its index is lost: the row waits for "Finish transfers".
    assert_eq!(ledger.index_owner(&row, 0), IndexOwner::Unknown);
}

/// Sol r6 R6-02: the SDK's `ExecutionNotProved` (a proof of the affected
/// state, not of the transition's execution) and `IdentityNonceNotFound`
/// (a lagging node) map to `internal`, which says nothing of a refusal: a
/// profile put that fails so waits, it never settles the row.
#[test]
fn review_r6_real_sdk_proof_and_nonce_errors_must_not_settle() {
    for sdk_error in [
        dash_sdk::Error::ExecutionNotProved("affected state only".into()),
        dash_sdk::Error::IdentityNonceNotFound("node has not indexed this identity yet".into()),
    ] {
        let kind = format!("{sdk_error:?}");
        let mapped = PlatformError::from(sdk_error);
        let f = fixture(false);
        let fake = f.fake();
        fake.w().profile_error = Some(mapped.clone());
        let draft = f.insert(core_row(PLAIN));
        f.drive(&fake, draft, Some(f.lease()), false);
        let row = f.row(draft);
        assert_ne!(phase(&row), Phase::Done, "{kind} ({mapped:?}) settled");
        assert_eq!(row.profile_error, None, "{kind}");
    }
}

/// Sol r6 R6-02: platform-wallet flattens every SDK error of
/// `register_dpns_name` into `InvalidIdentityData` (a timeout after the
/// preorder too), and DP1-03 returns it when its reconciliation lookup is
/// inconclusive: the name step waits, it never settles.
#[test]
fn review_r6_flattened_name_network_error_must_not_settle() {
    let f = fixture(false);
    let fake = f.fake();
    let error = platform_wallet::PlatformWalletError::InvalidIdentityData(
        "Failed to register DPNS name 'alice2': SDK operation timeout 1 secs reached: domain"
            .into(),
    );
    fake.w().name_error = Some(NameError::Platform(PlatformError::from(error)));
    let draft = f.insert(core_row(PLAIN));
    f.drive(&fake, draft, Some(f.lease()), false);
    let row = f.row(draft);
    assert_eq!(phase(&row), Phase::NameRequested);
    assert_eq!(row.name_error, None);
}

#[test]
fn session_off_waits_for_network_without_failing_registration() {
    let f = fixture(false);
    let lib = f.fake();
    let draft = f.insert(core_row(PLAIN));
    lib.w().replay = Some(PlatformError::SessionOff);
    let g = f.grant(COIN, 10 * COIN * 1000, Credential::None);
    let lease = f
        .engine
        .block_on(
            f.session
                .begin_lease(f.wallet, FlowKind::Registration, &[g]),
        )
        .unwrap();
    f.spawn(&lib, draft, Some(lease));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while f.status(&lib, draft).waiting != Some(RegistrationWait::Network)
        && f.row(draft).error.is_none()
        && std::time::Instant::now() < deadline
    {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(f.row(draft).error, None, "SessionOff must not fail the row");
    assert_eq!(
        f.status(&lib, draft).waiting,
        Some(RegistrationWait::Network)
    );
    lib.w().replay = None;
    f.settle(draft);
    assert_eq!(phase(&f.row(draft)), Phase::Done);
}

/// Sol r6 R6-04: after a refused put, a recheck that fails decides nothing:
/// proof, trust and network failures wait, a storage error ends the run, a
/// closed session stops it, and none settles the row.
#[test]
fn review_r6_refused_profile_recheck_must_preserve_errors() {
    for error in [
        PlatformError::ProofInvalid,
        PlatformError::TrustMismatch,
        PlatformError::Unavailable,
        PlatformError::Storage {
            detail: "read store".into(),
        },
        PlatformError::NetworkNotOpen,
    ] {
        let f = fixture(false);
        let fake = f.fake();
        fake.w().profile_error = Some(PlatformError::InvalidArgument {
            detail: "refused put".into(),
        });
        let lib = Hooked::new(&fake);
        lib.profile_reads
            .lock()
            .unwrap()
            .extend([Ok(None), Err(error.clone())]);
        let draft = f.insert(core_row(PLAIN));
        let run = run_once(&f, &lib, draft);
        let row = f.row(draft);
        assert_ne!(phase(&row), Phase::Done, "{error:?}");
        assert_eq!(row.profile_error, None, "{error:?}");
        if matches!(error, PlatformError::Storage { .. }) {
            assert_eq!(run, Err(error));
        }
    }
}

/// Sol r6 R6-04: two reads that say "no profile" (authentic, but older than
/// the put that landed) and a put refused as a duplicate: the step waits
/// for a read that reconciles it, which publishes the profile, unsettled.
#[test]
fn review_r6_stale_absence_must_not_settle_duplicate_profile() {
    let f = fixture(false);
    let fake = f.fake();
    let lock = OutPoint::new(Txid::from_byte_array([1; 32]), 0);
    let id = flow::b58(&flow::identity_for(lock));
    fake.w().profiles.insert(
        id,
        ProfileRecord {
            display_name: Some("Alice".into()),
            ..Default::default()
        },
    );
    let lib = Hooked::new(&fake);
    lib.profile_reads
        .lock()
        .unwrap()
        .extend([Ok(None), Ok(None)]);
    let draft = f.insert(core_row(PLAIN));
    run_once(&f, &lib, draft).unwrap();
    assert_ne!(phase(&f.row(draft)), Phase::Done);
    run_once(&f, &lib, draft).unwrap();
    let row = f.row(draft);
    assert_eq!((phase(&row), row.profile_error), (Phase::Done, None));
}

/// "Finish transfers" once under a fresh grant.
fn finish_once(f: &Fixture, lib: &Fake) -> registration::FinishReport {
    finish_over(f, lib)
}

fn finish_over(f: &Fixture, lib: &impl RegistrationLib) -> registration::FinishReport {
    f.engine
        .block_on(registration::finish(
            &f.session,
            f.wallet,
            lib,
            f.grant(COIN, 10 * COIN * 1000, Credential::None),
        ))
        .unwrap()
}

/// A registration lock of account 0 at `index`.
pub(super) fn registration_lock(outpoint: OutPoint, index: u32, status: LockStatus) -> LockInfo {
    LockInfo {
        outpoint,
        registration: true,
        identity_index: index,
        account: 0,
        amount: flow::LOCK_DUFFS,
        status,
    }
}

/// A row whose funding call signed its lock, which the library then
/// untracked before the tap recorded it, its outcome unknown:
/// `broadcast_unknown`, reserved for that lock.
/// Returns the draft and the signed lock.
fn signed_then_rejected(f: &Fixture, lib: &Fake, row: NewRegistration) -> (i64, OutPoint) {
    lib.w().fund_script = Some(FundScript::Swept);
    lib.w().skip_tap = true;
    let draft = f.insert(row);
    f.drive(lib, draft, Some(f.lease()), false);
    lib.w().fund_script = None;
    lib.w().skip_tap = false;
    let signed = f
        .session
        .leases
        .signed_lock_txids(f.wallet, &flow::funding_step(draft));
    assert_eq!(signed.len(), 1);
    let row = f.row(draft);
    assert_eq!(
        (phase(&row), row.error.as_deref()),
        (Phase::KeysPrepared, Some("platform.broadcast_unknown"))
    );
    (draft, OutPoint::new(signed[0], 0))
}

/// Sol r7 R7-01: a row whose signed lock is away is reserved for it.
/// "Finish transfers" gives another lock of the seed a row of its own, not
/// this one; when the signed lock returns (proved after all), it goes to
/// its row, which completes with it.
#[test]
fn review_r7_finish_substitution_must_not_orphan_a_signed_lock() {
    let f = fixture(false);
    let lib = f.fake();
    let (draft, original) = signed_then_rejected(&f, &lib, core_row(PLAIN));
    let foreign = OutPoint::new(Txid::from_byte_array([99; 32]), 0);
    lib.w().locks.push(registration_lock(
        foreign,
        0,
        LockStatus::RecoveredFromChain,
    ));
    let first = finish_once(&f, &lib);
    let row = f.row(draft);
    assert_eq!(
        (phase(&row), flow::outpoint_of(&row)),
        (Phase::KeysPrepared, None)
    );
    let holders = held_by(&f, foreign);
    assert_eq!(holders.len(), 1);
    assert_ne!(holders, [draft], "the reserved row took another lock");
    assert!(
        first.still_pending >= 1,
        "the reserved row is pending: {first:?}"
    );
    // The rejected lock was relayed after all: a recovery scan brings it
    // back with a proof, its index lost.
    lib.w().locks.push(registration_lock(
        original,
        0,
        LockStatus::RecoveredFromChain,
    ));
    finish_once(&f, &lib);
    assert_eq!(held_by(&f, original), [draft]);
    assert_eq!(phase(&f.row(draft)), Phase::Done);
    let last = finish_once(&f, &lib);
    assert_eq!(last.still_pending, 0, "{last:?}");
    assert_eq!(lib.counts(), (1, 2), "one funding, an identity per lock");
}

/// Sol r7 R7-02: the identity a row's signed lock created is that row's.
/// Another row restored at the same index moves to a new one rather than
/// adopt it, and the signed owner completes with its lock at its own key.
#[test]
fn review_r7_identity_restore_must_respect_another_rows_signed_lock() {
    let f = fixture(false);
    let (lib, signer, lock) = lock_record_failed(&f);
    lib.set_status(lock, LockStatus::Consumed);
    lib.w()
        .identities
        .push((0, flow::b58(&flow::identity_for(lock))));
    let mut stale = prepared_row(0);
    stale.label = "erin2".into();
    let other = f.insert(stale);
    f.drive(&lib, other, Some(f.lease()), false);
    let row = f.row(other);
    assert_ne!(flow::outpoint_of(&row), Some(lock), "took the signed lock");
    assert_ne!(row.identity_index, Some(0), "kept the signed owner's index");
    let funds = lib.counts().0;
    f.drive(&lib, signer, Some(f.lease()), false);
    let row = f.row(signer);
    assert_eq!(
        (flow::outpoint_of(&row), row.identity_index, phase(&row)),
        (Some(lock), Some(0), Phase::Done)
    );
    assert_eq!(lib.counts().0, funds, "the signed owner funded again");
    assert_eq!(held_by(&f, lock), [signer]);
}

/// Sol r7 rule 4, under Q1 (§5.1, §13): a row an earlier build gave another
/// lock while its own signed lock was away (a208764's Finish) is `Closed`.
/// The signed lock, back and unspent, is no other row's: "Finish transfers"
/// gives it to a recovery row, never to the row waiting at its index or at
/// a lost one, and the signer keeps what it holds.
#[test]
fn a_signed_lock_its_row_cannot_take_goes_to_a_recovery_row() {
    for (status, index) in [
        (LockStatus::RecoveredFromChain, 0),
        (LockStatus::ChainLocked, 5),
    ] {
        let f = fixture(false);
        let lib = f.fake();
        let (draft, original) = signed_then_rejected(&f, &lib, core_row(PLAIN));
        let other = OutPoint::new(Txid::from_byte_array([99; 32]), 0);
        lib.w()
            .locks
            .push(registration_lock(other, 0, LockStatus::Consumed));
        let moved = f
            .appdb()
            .update_registration(
                &f.wallet.to_string(),
                draft,
                f.row(draft).owner,
                Phase::KeysPrepared.as_str(),
                true,
                &RegistrationChange {
                    phase: Some(Phase::Done.as_str().into()),
                    outpoint: Some(flow::canonical(other)),
                    failure: Some(None),
                    ..Default::default()
                },
                2,
            )
            .unwrap();
        assert_eq!(moved, dw_appdb::RegistrationUpdate::Applied);
        let waiting = f.insert(prepared_row(5));
        // Index 0 is lost (any row waiting may take it); index 5 is the
        // waiting row's.
        lib.w()
            .locks
            .push(registration_lock(original, index, status));
        finish_once(&f, &lib);
        let holders = held_by(&f, original);
        assert_eq!(holders.len(), 1, "{status:?} {index}: {:?}", f.rows());
        assert!(
            !holders.contains(&draft) && !holders.contains(&waiting),
            "{status:?} {index}: {holders:?}"
        );
        assert_eq!(f.row(holders[0]).label, "", "a recovery row");
        assert_eq!(flow::outpoint_of(&f.row(draft)), Some(other));
        assert_eq!(phase(&f.row(waiting)), Phase::KeysPrepared);
    }
}

/// Sol r7: every path that gives a row a lock decides by the one rule
/// ([`flow::Provenance::may_take`]), both ways. A lock row A's call signed
/// is A's alone; A, its signed lock away, takes no other. Each case below
/// is a path that took the wrong lock when it bypassed the rule.
#[test]
fn every_adoption_path_follows_the_one_ownership_rule() {
    // The tap: A's signed lock, tracked again, goes to A, not to the
    // unfailed row B at the same index.
    let f = fixture(false);
    let lib = f.fake();
    let (a, signed) = signed_then_rejected(&f, &lib, core_row(PLAIN));
    let b = f.insert(prepared_row(0));
    lib.w()
        .locks
        .push(registration_lock(signed, 0, LockStatus::Built));
    assert_eq!(tap(&f, signed, 0), Some(a), "the tap");
    assert_eq!(held_by(&f, signed), [a]);
    let _ = b;

    // The tap and "Finish transfers": A, reserved, takes no unsigned lock
    // at its index; Finish gives it a new row.
    let f = fixture(false);
    let lib = f.fake();
    let (a, _) = signed_then_rejected(&f, &lib, core_row(PLAIN));
    let unsigned = OutPoint::new(Txid::from_byte_array([98; 32]), 0);
    lib.w()
        .locks
        .push(registration_lock(unsigned, 0, LockStatus::Built));
    assert_eq!(tap(&f, unsigned, 0), None, "the tap");
    let report = finish_once(&f, &lib);
    let holders = held_by(&f, unsigned);
    assert_eq!(holders.len(), 1, "Finish, known index");
    assert_ne!(holders, [a], "Finish, known index");
    assert!(report.still_pending >= 1, "{report:?}");
    // ... nor one whose index is lost.
    let lost = OutPoint::new(Txid::from_byte_array([97; 32]), 0);
    lib.w()
        .locks
        .push(registration_lock(lost, 0, LockStatus::ChainLocked));
    finish_once(&f, &lib);
    assert_ne!(held_by(&f, lost), [a], "Finish, index lost");
    assert_eq!(flow::outpoint_of(&f.row(a)), None);

    // The run: A unfailed, its signed lock away and an identity at its
    // index from an unsigned lock: A neither adopts it nor moves off the
    // key it signed at; it reads as possibly sent.
    let f = fixture(false);
    let (lib, a, signed) = lock_record_failed(&f);
    lib.w().locks.retain(|l| l.outpoint != signed);
    let unsigned = OutPoint::new(Txid::from_byte_array([96; 32]), 0);
    lib.w()
        .locks
        .push(registration_lock(unsigned, 0, LockStatus::Consumed));
    lib.w()
        .identities
        .push((0, flow::b58(&flow::identity_for(unsigned))));
    assert_eq!(
        f.status(&lib, a).waiting,
        Some(RegistrationWait::ChainLock),
        "a reserved row waits for its own lock"
    );
    f.drive(&lib, a, Some(f.lease()), false);
    let row = f.row(a);
    assert_eq!(
        (
            flow::outpoint_of(&row),
            row.identity_index,
            row.error.as_deref()
        ),
        (None, Some(0), Some("platform.broadcast_unknown")),
        "the run"
    );
    assert_eq!(lib.counts().0, 1, "the run funded again");

    // The index rule: an older row that shares the index of a row reserved
    // for its signed lock (rows restored behind reality) moves to a new
    // one, leaving the reserved row its key.
    let f = fixture(false);
    let lib = f.fake();
    let older = f.insert(prepared_row(7));
    let (a, _) = signed_then_rejected(&f, &lib, core_row(PLAIN));
    let index = f.row(a).identity_index;
    let moved = f
        .appdb()
        .update_registration(
            &f.wallet.to_string(),
            older,
            f.row(older).owner,
            Phase::KeysPrepared.as_str(),
            false,
            &RegistrationChange {
                identity_index: index,
                ..Default::default()
            },
            2,
        )
        .unwrap();
    assert_eq!(moved, dw_appdb::RegistrationUpdate::Applied);
    f.drive(&lib, older, Some(f.lease()), false);
    assert_ne!(f.row(older).identity_index, index, "the index rule");
    assert_eq!(f.row(a).identity_index, index);

    // The funding call's outcome and the index rule, by the ledger.
    let f = fixture(false);
    let a = f.row(f.insert(prepared_row(0)));
    let b = f.row(f.insert(prepared_row(0)));
    let mine = OutPoint::new(Txid::from_byte_array([95; 32]), 0);
    let away = Txid::from_byte_array([94; 32]);
    let step = |status, signed: Txid| FundingStepView {
        draft: a.id,
        key: FundingKey {
            funding_type: platform_wallet::AssetLockFundingType::IdentityRegistration,
            identity_index: 0,
            account: 0,
        },
        status: Some(status),
        signed: vec![signed],
        dead: vec![],
        durable_record: false,
        recording: false,
        released_at: None,
    };
    let ledger = |lock: LockInfo, steps| {
        Ledger::new(
            vec![lock],
            vec![],
            vec![a.clone(), b.clone()],
            steps,
            vec![],
        )
    };
    let built = registration_lock(mine, 0, LockStatus::Built);
    let l = ledger(
        built.clone(),
        vec![step(DispatchState::WillBeSent, mine.txid)],
    );
    assert_eq!(l.own_lock(&a).map(|l| l.outpoint), Some(mine));
    assert!(l.own_lock(&b).is_none(), "another row's signed lock");
    assert_eq!(l.index_owner(&b, 0), IndexOwner::Taken);
    // A's signed lock is away: A waits for it (`Awaiting`, committed), and
    // the lock at the index is no step's, so B may take it.
    let l = ledger(built.clone(), vec![step(DispatchState::WillBeSent, away)]);
    assert!(l.own_lock(&a).is_none(), "a row awaiting its own lock");
    assert_eq!(l.standing(&a), Standing::Awaiting);
    assert!(l.committed(&a));
    assert_eq!(l.index_owner(&b, 0), IndexOwner::Lock(mine));
    // The library lost the lock's index: B is not committed by it (§7: no
    // destined lock).
    let lost = registration_lock(mine, 0, LockStatus::ChainLocked);
    let l = ledger(lost, vec![step(DispatchState::WillBeSent, away)]);
    assert!(!l.committed(&b));
    assert_eq!(l.standing(&b), Standing::Unfunded);

    // P2b resolved A's signed funding `NotSent` (a ChainLocked spend of its
    // inputs) and the marker stands: A's step is cancelled, so A closes
    // (§3.3 row 8, I12) and takes no `Free` lock.
    let l = Ledger::new(
        vec![built.clone()],
        vec![],
        vec![a.clone()],
        vec![step(DispatchState::NotSent, away)],
        vec![],
    );
    assert_eq!(
        l.standing(&a),
        Standing::Cancelled(crate::platform::registration_ledger::funding_cancelled())
    );
    assert!(!l.may_take(Taker::Row(a.id), &built));
    // H12: a `NotSent` that superseded the marker (the step left the view):
    // A is free again, and may take the lock at its index.
    let l = Ledger::new(vec![built], vec![], vec![a.clone()], vec![], vec![]);
    assert_eq!(l.standing(&a), Standing::Unfunded);
    assert_eq!(l.index_owner(&a, 0), IndexOwner::Lock(mine));
}

#[test]
fn a_discard_after_wallet_close_does_not_restart_the_run() {
    let f = fixture(false);
    let fake = f.fake();
    fake.ready.store(false, Ordering::SeqCst);
    let draft = f.insert(prepared_row(1));
    let running = f.claim(draft);
    let lib = Arc::new(Hooked::new(&fake));
    lib.identities_results
        .lock()
        .unwrap()
        .extend([None, Some(PlatformError::WalletNotFound)]);

    let err = f
        .engine
        .block_on(registration::discard(
            &f.session,
            f.wallet,
            lib,
            &draft.to_string(),
        ))
        .unwrap_err();

    assert_eq!(err.code(), "wallet_not_found");
    assert_eq!(
        f.row(draft).owner,
        running.owner() + 1,
        "discard must be the last claim"
    );
    assert!(
        !f.session
            .platform
            .registrations
            .get((f.wallet, draft))
            .running()
    );
}

/// "Finish transfers" and a listed registration over the real library's
/// check of the lock.
mod library;

/// The look for an identity made elsewhere, before one is paid for.
mod look;

/// DP1-02 §11.2: the r8 regressions on the ledger.
mod r8;

/// DP1-02 rev2 §11.2: OD-03 to OD-06, C1, C4.
mod rev2;

/// DEC-197 (Q15): the start override past a wedged step, its only exit
/// (DEC-198).
mod dec197;
