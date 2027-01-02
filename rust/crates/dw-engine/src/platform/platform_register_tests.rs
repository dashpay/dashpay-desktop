//! A registration from the Platform addresses (C-funding F8–F10, F22): the
//! quote over one proved read, then the create under the move lock, against
//! a scripted network: recorded before it is signed, and settled by
//! evidence alone wherever the process stopped.

use super::*;
use crate::platform::lease::Lease;
use crate::platform::registration_platform::{RegisterPlan, register_quote};
use crate::platform::registration_rows::PlatformPlan;

impl World {
    fn register_quote(&self, funding: u64) -> Result<RegisterPlan, CreditsError> {
        self.call(
            move |net, s, w, id| async move { register_quote(&*net, &s, &w, id, funding).await },
        )
    }
}

const FUNDING: u64 = 25_000_000;

/// Each input signs at the nonce the proved read shows, plus one; a send
/// failed by height may still execute, so it refuses the plan; once its
/// nonces are taken the quote plans again, at the next nonce.
#[test]
fn the_register_quote_signs_at_platforms_nonces_and_refuses_beside_a_hold() {
    let w = World::new();
    w.net.fund(w.address(0), 5 * DASH);
    let p = w.register_quote(FUNDING).unwrap();
    assert_eq!(p.inputs, [(w.address(0), (1, FUNDING))].into());
    let (_, to) = w.theirs(9);
    let held = w.held_send(WithdrawAmount::Credits { credits: DASH }, &to);
    match w.register_quote(FUNDING) {
        Err(CreditsError::MovePending { id }) => assert_eq!(id, held.id),
        other => panic!("{other:?}"),
    }
    w.lands(0);
    let p = w.register_quote(FUNDING).unwrap();
    assert_eq!(p.inputs, [(w.address(0), (2, FUNDING))].into());
}

/// #643: the quote refuses a read behind a done move, as the registration does,
/// after one more read.
#[test]
fn the_register_quote_refuses_a_read_behind_a_done_move() {
    let (w, a) = moved_before();
    w.net.lag(a, true);
    let refused = w.register_quote(FUNDING).unwrap_err();
    assert_eq!(refused.code(), "platform.unavailable");
    (w.net.after_reads.lock().unwrap()).push_back(Box::new(move |net| net.lag(a, false)));
    let p = w.register_quote(FUNDING).unwrap();
    assert_eq!(p.inputs, [(a, (2, FUNDING))].into());
}

/// A move whose outcome is unknown refuses the plan.
#[test]
fn the_register_quote_refuses_beside_a_pending_move() {
    let w = World::new();
    w.net.fund(w.address(0), 5 * DASH);
    w.net.then(Act::Lost);
    let one = WithdrawAmount::Credits { credits: DASH };
    let pending = w.move_to(one, &w.to, &w.f.grant(2 * DASH)).unwrap();
    assert_eq!(pending.state, PlatformActivityState::Pending);
    match w.register_quote(FUNDING) {
        Err(CreditsError::MovePending { id }) => assert_eq!(id, pending.id),
        other => panic!("{other:?}"),
    }
}

/// A concurrent registration quote waits on the wallet's move lock while an
/// in-flight move has not recorded its hold yet, and then refuses with
/// `credits.move_pending` naming that move once the move finishes pending.
#[test]
fn the_register_quote_waits_for_the_move_lock() {
    let w = World::new();
    w.net.fund(w.address(0), 5 * DASH);
    w.net.then(Act::Lost);
    w.net.block_next_read();
    let one = WithdrawAmount::Credits { credits: DASH };
    let to = w.to.clone();
    let grant = w.f.grant(2 * DASH);
    let (moved, quoted) = w
        .call(move |net, s, wallet, id| async move {
            let moving = move_to_core(
                &*net,
                &s,
                &wallet,
                id,
                (one, (&to, crate::platform::MovePurpose::Own), None),
                &grant,
            );
            let quoting = async {
                net.read_entered.notified().await;
                let quote = register_quote(&*net, &s, &wallet, id, FUNDING);
                tokio::pin!(quote);
                let early = tokio::time::timeout(Duration::from_millis(500), &mut quote).await;
                assert!(early.is_err(), "register_quote ran past the move lock");
                net.read_release.notify_one();
                quote.await
            };
            Ok(tokio::join!(moving, quoting))
        })
        .unwrap();
    let pending = moved.unwrap();
    assert_eq!(pending.state, PlatformActivityState::Pending);
    match quoted {
        Err(CreditsError::MovePending { id }) => assert_eq!(id, pending.id),
        other => panic!("{other:?}"),
    }
}

/// One registration row as the funding step sees it: its stored plan and
/// its lease.
pub(super) struct Row {
    plan: Option<PlatformPlan>,
    lease: Option<Lease>,
    draft: i64,
    /// The identity's funding the row asks for.
    pub(super) funding: u64,
    /// The quote's reserve the row asks for.
    reserve: u64,
}

impl World {
    /// A registration lease of `credits`; `from_platform`: it carries the
    /// addresses' signer.
    fn register_lease(&self, credits: u64, from_platform: bool) -> Lease {
        let grant = self.f.grant(credits);
        let (s, id) = (Arc::clone(&self.f.s), self.f.wallet);
        (self.f.engine)
            .block_on(async move {
                s.begin_registration_lease(id, &[grant], from_platform)
                    .await
            })
            .unwrap()
    }

    pub(super) fn row(&self, draft: i64) -> Row {
        Row {
            plan: None,
            lease: Some(self.register_lease(20 * DASH, true)),
            draft,
            funding: FUNDING,
            reserve: self.reserve(),
        }
    }

    /// One funding pass of `row`; a plan it writes is the row's, and one
    /// cleared (`Replan`) is gone.
    pub(super) fn pass(
        &self,
        row: &mut Row,
        resign: bool,
    ) -> Result<RegisterOutcome, CreditsError> {
        let written = Arc::new(Mutex::new(None));
        let ask = RegisterAsk {
            draft: row.draft,
            index: 0,
            funding_credits: row.funding,
            fee_reserve_credits: row.reserve,
            plan: row.plan.clone(),
            resign,
        };
        let (lease, into) = (row.lease.clone(), Arc::clone(&written));
        let out = self.call(move |net, s, w, id| async move {
            let write = move |plan: PlatformPlan| -> PlanWrite<'static> {
                *into.lock().unwrap() = Some(plan);
                Box::pin(async { Ok(()) })
            };
            register_fund(&*net, &s, &w, id, (ask, lease.as_ref()), write).await
        });
        if let Some(plan) = written.lock().unwrap().take() {
            row.plan = Some(plan);
        }
        if let Ok(RegisterOutcome::Replan(_)) = &out {
            row.plan = None;
        }
        out
    }

    /// The reserve the quote gives for one input, as the network's version
    /// prices it (a quote would refuse beside a pending create): the
    /// create's fee bound (#2276).
    fn reserve(&self) -> u64 {
        let keys = crate::platform::keys_policy::registration_specs().len();
        crate::platform::registration_platform::register_metered(self.net.version(), 1, keys)
    }

    fn registers(&self) -> Vec<MoveRecord> {
        (self.moves().into_iter())
            .filter(|m| m.kind == MoveKind::Register)
            .collect()
    }

    fn created(&self, plan: &PlatformPlan) -> bool {
        let id = Identifier::from_string(&plan.identity, Encoding::Base58).unwrap();
        self.net.identities.lock().unwrap().contains(&id)
    }
}

/// F9, F10: the plan is written into the row first, then the `Register`
/// record, read back, then the create is signed at Platform's nonce + 1;
/// the SDK's proved result registers the planned identity, the record is
/// done and the history shows it as a move to an identity.
#[test]
fn a_registration_is_planned_recorded_signed_and_proved() {
    let w = World::new();
    w.net.fund(w.address(0), 5 * DASH);
    let reserve = w.reserve();
    let mut row = w.row(1);
    let out = w.pass(&mut row, true).unwrap();
    let plan = row.plan.clone().unwrap();
    assert_eq!(out, RegisterOutcome::Registered(plan.identity.clone()));
    assert_eq!(
        plan.inputs,
        vec![(bech32m(&w.address(0), w.network()), 1, FUNDING)]
    );
    assert!(w.created(&plan));
    assert_eq!(*w.net.recorded_before_signing.lock().unwrap(), [true]);
    let records = w.registers();
    assert_eq!(records.len(), 1);
    let r = &records[0];
    assert_eq!(
        (
            r.state,
            r.can_land,
            r.signed,
            r.answered,
            r.credits,
            r.to.as_str()
        ),
        (
            PlatformActivityState::Done,
            true,
            true,
            true,
            FUNDING + reserve,
            plan.identity.as_str()
        )
    );
    let row = find(&w.activity(), PlatformActivityKind::ToIdentity).clone();
    assert_eq!(row.state, PlatformActivityState::Done);
}

/// Funds packet: a submit that fails after signing. The answer is lost
/// whether or not the create executed: the pass is `Unknown` and the row
/// keeps its plan; the next pass settles it by evidence, signing nothing
/// (the nonces taken and the identity proved), or, when it never executed,
/// holds it once failed by height, and only a re-sign signs again, at the
/// same nonce, giving the same identity.
#[test]
fn a_submit_failing_after_signing_is_settled_by_evidence() {
    for executed in [true, false] {
        let w = World::new();
        w.net.fund(w.address(0), 5 * DASH);
        let mut row = w.row(1);
        w.net.then(if executed {
            Act::ExecutesUnanswered
        } else {
            Act::Lost
        });
        assert_eq!(w.pass(&mut row, true).unwrap(), RegisterOutcome::Unknown);
        let plan = row.plan.clone().unwrap();
        if executed {
            let out = w.pass(&mut row, true).unwrap();
            assert_eq!(out, RegisterOutcome::Registered(plan.identity.clone()));
            assert_eq!(w.net.sent.lock().unwrap().len(), 1, "nothing signed again");
            continue;
        }
        // Pending at the same height: waits, signs nothing.
        assert_eq!(w.registers()[0].state, PlatformActivityState::Pending);
        assert_eq!(w.pass(&mut row, true).unwrap(), RegisterOutcome::Unknown);
        w.net.tick();
        assert_eq!(w.pass(&mut row, false).unwrap(), RegisterOutcome::Held);
        assert_eq!(w.net.sent.lock().unwrap().len(), 1);
        let out = w.pass(&mut row, true).unwrap();
        assert_eq!(out, RegisterOutcome::Registered(plan.identity.clone()));
        let sent = w.net.sent.lock().unwrap().clone();
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[0], sent[1], "the same inputs at the same nonces");
        assert_eq!(row.plan, Some(plan));
    }
}

/// A submit whose wait ends unconfirmed is `Unknown`, whatever its
/// diagnostic: the row keeps its plan and the next pass at the same height
/// signs nothing.
#[test]
fn an_unconfirmed_submit_is_unknown() {
    let w = World::new();
    w.net.fund(w.address(0), 5 * DASH);
    let mut row = w.row(1);
    w.net.then(Act::Unconfirmed);
    assert_eq!(w.pass(&mut row, true).unwrap(), RegisterOutcome::Unknown);
    assert!(row.plan.is_some());
    assert_eq!(w.registers()[0].state, PlatformActivityState::Pending);
    assert_eq!(w.pass(&mut row, true).unwrap(), RegisterOutcome::Unknown);
    assert_eq!(w.net.sent.lock().unwrap().len(), 1);
}

/// Funds packet: a crash at each step. Stopped after the plan was written
/// but before its record, before signing, after signing, after the
/// broadcast, or before the outcome was stored, the restarted row settles
/// by evidence alone and registers the planned identity once, at the
/// plan's nonces.
#[test]
fn a_registration_stopped_at_each_step_settles_after_a_restart() {
    // After the plan, before the record: the write "fails" as a crash would
    // end the pass.
    let mut w = World::new();
    w.net.fund(w.address(0), 5 * DASH);
    let mut row = w.row(1);
    let planned = {
        let written = Arc::new(Mutex::new(None));
        let ask = RegisterAsk {
            draft: 1,
            index: 0,
            funding_credits: FUNDING,
            fee_reserve_credits: w.reserve(),
            plan: None,
            resign: true,
        };
        let (lease, into) = (row.lease.clone(), Arc::clone(&written));
        let out = w.call(move |net, s, wallet, id| async move {
            let write = move |plan: PlatformPlan| -> PlanWrite<'static> {
                *into.lock().unwrap() = Some(plan);
                Box::pin(async {
                    Err(PlatformError::Storage {
                        detail: "the process stops".into(),
                    })
                })
            };
            register_fund(&*net, &s, &wallet, id, (ask, lease.as_ref()), write).await
        });
        assert!(out.is_err());
        written.lock().unwrap().take().unwrap()
    };
    assert!(w.registers().is_empty(), "no record, nothing signed");
    assert!(w.net.sent.lock().unwrap().is_empty());
    w.reopen();
    row.lease = Some(w.register_lease(20 * DASH, true));
    row.plan = Some(planned.clone());
    let out = w.pass(&mut row, true).unwrap();
    assert_eq!(out, RegisterOutcome::Registered(planned.identity.clone()));
    for (stop, executed) in [
        (Act::StopsBeforeSigning, false),
        (Act::StopsAfterSigning, false),
        (Act::StopsAfterBroadcast, true),
        (Act::StopsBeforeOutcome, true),
    ] {
        let mut w = World::new();
        w.net.fund(w.address(0), 5 * DASH);
        let mut row = w.row(1);
        w.net.then(stop);
        assert!(w.pass(&mut row, true).is_err(), "{stop:?}");
        let plan = row.plan.clone().expect("written before the record");
        assert_eq!(w.registers()[0].state, PlatformActivityState::Pending);
        w.reopen();
        row.lease = Some(w.register_lease(20 * DASH, true));
        let out = w.pass(&mut row, true).unwrap();
        if executed {
            assert_eq!(
                out,
                RegisterOutcome::Registered(plan.identity.clone()),
                "{stop:?}"
            );
            continue;
        }
        // Maybe signed, never sent: it waits, then holds, then the re-sign
        // at the recorded nonces registers it.
        assert_eq!(out, RegisterOutcome::Unknown, "{stop:?}");
        w.net.tick();
        assert_eq!(
            w.pass(&mut row, false).unwrap(),
            RegisterOutcome::Held,
            "{stop:?}"
        );
        let out = w.pass(&mut row, true).unwrap();
        assert_eq!(
            out,
            RegisterOutcome::Registered(plan.identity.clone()),
            "{stop:?}"
        );
        let sent = w.net.sent.lock().unwrap().clone();
        assert_eq!(sent.last().unwrap()[&w.address(0)].0, 1, "{stop:?}");
    }
}

/// A held create's re-sign keeps the rule it was written under: a crash
/// after the pre-sign write leaves a legacy record at rule 0.
#[test]
fn a_held_creates_resign_keeps_its_rule_through_a_restart() {
    let mut w = World::new();
    w.net.fund(w.address(0), 5 * DASH);
    let mut row = w.row(1);
    w.net.then(Act::Lost);
    assert_eq!(w.pass(&mut row, true).unwrap(), RegisterOutcome::Unknown);
    w.net.tick();
    assert_eq!(w.pass(&mut row, false).unwrap(), RegisterOutcome::Held);
    let id = w.registers()[0].id.clone();
    let (db, scope) = w.net.store.lock().unwrap().clone().unwrap();
    let key = format!("{MOVE_PREFIX}{id}");
    let mut stored: serde_json::Value =
        serde_json::from_str(&db.setting(&scope, &key).unwrap().unwrap()).unwrap();
    stored.as_object_mut().unwrap().remove("rule");
    db.set_setting_durable(&scope, &key, Some(&stored.to_string()))
        .unwrap();
    drop(db);
    w.reopen();
    row.lease = Some(w.register_lease(20 * DASH, true));
    assert_eq!(w.registers()[0].rule, 0);

    w.net.then(Act::StopsBeforeSigning);
    assert!(w.pass(&mut row, true).is_err());
    w.reopen();
    let held = w.registers();
    assert_eq!((held.len(), held[0].id.as_str()), (1, id.as_str()));
    assert_eq!(held[0].rule, 0, "the pre-sign write kept the held rule");

    row.lease = Some(w.register_lease(20 * DASH, true));
    let plan = row.plan.clone().unwrap();
    assert_eq!(w.pass(&mut row, true).unwrap(), RegisterOutcome::Unknown);
    w.net.tick();
    assert_eq!(w.pass(&mut row, false).unwrap(), RegisterOutcome::Held);
    assert_eq!(w.registers()[0].rule, 0);
    assert_eq!(
        w.pass(&mut row, true).unwrap(),
        RegisterOutcome::Registered(plan.identity.clone())
    );
    w.reopen();
    let done = w.registers();
    assert_eq!((done.len(), done[0].id.as_str()), (1, id.as_str()));
    assert_eq!(done[0].state, PlatformActivityState::Done);
    assert_eq!(done[0].rule, FALL_RULE, "settled now");

    let w = World::new();
    w.net.fund(w.address(0), 5 * DASH);
    let mut row = w.row(1);
    w.pass(&mut row, true).unwrap();
    assert_eq!(w.registers()[0].rule, FALL_RULE, "a new create");
}

/// Funds packet: a double submit. A second pass of a registered row, a
/// pass beside a pending create, and a second registration while the first
/// holds sign nothing new.
#[test]
fn a_double_submit_signs_nothing_new() {
    let w = World::new();
    w.net.fund(w.address(0), 5 * DASH);
    let mut row = w.row(1);
    let first = w.pass(&mut row, true).unwrap();
    assert_eq!(w.pass(&mut row, true).unwrap(), first);
    assert_eq!(w.net.sent.lock().unwrap().len(), 1);

    let w = World::new();
    w.net.fund(w.address(0), 5 * DASH);
    let mut row = w.row(1);
    w.net.then(Act::Lost);
    assert_eq!(w.pass(&mut row, true).unwrap(), RegisterOutcome::Unknown);
    assert_eq!(w.pass(&mut row, true).unwrap(), RegisterOutcome::Unknown);
    let mut other = w.row(2);
    match w.pass(&mut other, true) {
        Err(CreditsError::MovePending { id }) => assert_eq!(id, w.registers()[0].id),
        other => panic!("{other:?}"),
    }
    assert!(other.plan.is_none(), "refused before its plan is written");
    assert_eq!(w.net.sent.lock().unwrap().len(), 1);
}

/// F22: a re-sign of a held create that releases no signature says
/// nothing about the first: its record still holds, the row keeps its plan
/// and waits, and the first create executing registers the identity.
#[test]
fn a_re_sign_that_signs_nothing_keeps_the_held_create() {
    let w = World::new();
    w.net.fund(w.address(0), 5 * DASH);
    let mut row = w.row(1);
    w.net.then(Act::Lost);
    assert_eq!(w.pass(&mut row, true).unwrap(), RegisterOutcome::Unknown);
    let plan = row.plan.clone().unwrap();
    w.net.tick();
    assert_eq!(w.pass(&mut row, false).unwrap(), RegisterOutcome::Held);
    w.net.then(Act::Unsigned);
    assert_eq!(w.pass(&mut row, true).unwrap(), RegisterOutcome::Held);
    assert_eq!(row.plan, Some(plan.clone()));
    let r = &w.registers()[0];
    assert_eq!((r.state, r.can_land), (PlatformActivityState::Failed, true));
    w.net.execute_sent(0);
    let out = w.pass(&mut row, false).unwrap();
    assert_eq!(out, RegisterOutcome::Registered(plan.identity));
}

/// F10: a plan written but never recorded (its signing refused) leaves its
/// nonces to another draft, whose create gives the same identity; once
/// that create takes them, the first row plans again rather than claim
/// the other draft's identity.
#[test]
fn another_drafts_create_of_the_same_identity_is_not_this_rows() {
    let w = World::new();
    w.net.fund(w.address(0), 5 * DASH);
    let mut first = w.row(1);
    first.lease = Some(w.register_lease(FUNDING, true));
    assert!(w.pass(&mut first, true).is_err(), "over the lease's budget");
    let planned = first.plan.clone().expect("written before the permit");
    assert!(w.registers().is_empty());
    let mut second = w.row(2);
    let out = w.pass(&mut second, true).unwrap();
    assert_eq!(out, RegisterOutcome::Registered(planned.identity.clone()));
    first.lease = Some(w.register_lease(20 * DASH, true));
    assert_eq!(
        w.pass(&mut first, true).unwrap(),
        RegisterOutcome::Replan(None)
    );
    assert!(first.plan.is_none());
    assert_eq!(w.net.sent.lock().unwrap().len(), 1);
}

/// A create a node refused after its signature left keeps its hold: the
/// answer cannot prove it never reached another node. A restored plan
/// (no record here) that releases nothing holds too: another install may
/// have signed it.
#[test]
fn a_released_or_restored_create_keeps_its_hold() {
    let w = World::new();
    w.net.fund(w.address(0), 5 * DASH);
    let mut row = w.row(1);
    w.net.then(Act::Invalid);
    assert_eq!(w.pass(&mut row, true).unwrap(), RegisterOutcome::Unknown);
    assert!(row.plan.is_some());
    let r = &w.registers()[0];
    assert_eq!(
        (r.state, r.can_land),
        (PlatformActivityState::Pending, true)
    );

    let w = World::new();
    w.net.fund(w.address(0), 5 * DASH);
    let mut first = w.row(1);
    first.lease = Some(w.register_lease(FUNDING, true));
    assert!(w.pass(&mut first, true).is_err(), "over the lease's budget");
    let mut restored = w.row(1);
    restored.plan = first.plan.clone();
    w.net.then(Act::Unsigned);
    assert_eq!(
        w.pass(&mut restored, true).unwrap(),
        RegisterOutcome::Unknown
    );
    assert_eq!(restored.plan, first.plan, "kept");
    let r = &w.registers()[0];
    assert_eq!(
        (r.state, r.can_land),
        (PlatformActivityState::Pending, true)
    );
}

/// A stored plan signs only as it was made: one that repeats an address,
/// claims nothing, names nonce 0 or claims more than its funding is refused
/// before anything is recorded or signed.
#[test]
fn a_tampered_plan_signs_nothing() {
    let w = World::new();
    w.net.fund(w.address(0), 5 * DASH);
    let mut row = w.row(1);
    w.pass(&mut row, true).unwrap();
    let good = row.plan.clone().unwrap();
    let w = World::new();
    w.net.fund(w.address(0), 5 * DASH);
    let first = good.inputs[0].clone();
    for inputs in [
        vec![first.clone(), first.clone()],
        vec![(first.0.clone(), first.1, 0)],
        vec![(first.0.clone(), 0, first.2)],
        vec![(first.0.clone(), first.1, first.2 + 1)],
    ] {
        let mut row = w.row(1);
        row.plan = Some(PlatformPlan {
            inputs,
            ..good.clone()
        });
        assert!(matches!(
            w.pass(&mut row, true),
            Err(CreditsError::Platform(_))
        ));
    }
    assert!(w.registers().is_empty());
    assert!(w.net.sent.lock().unwrap().is_empty());
}

/// A row whose plan is stored, with nothing signed yet.
fn stored_plan(w: &World) -> Row {
    let planned = w.register_quote(FUNDING).unwrap();
    let identity = dpp::state_transition::identity_id_from_input_addresses(&planned.inputs);
    let mut row = w.row(1);
    row.plan = Some(PlatformPlan {
        inputs: (planned.inputs.iter())
            .map(|(a, (n, c))| (bech32m(a, w.network()), *n, *c))
            .collect(),
        identity: identity.unwrap().to_string(Encoding::Base58),
    });
    row
}

/// #643: a stored plan whose nonce a done move took is not signed on reads that
/// show it free again: refused after one more, with nothing recorded. A current
/// read gives the plan up, as the nonce is taken and its identity absent.
#[test]
fn a_stored_plan_is_not_signed_on_a_read_behind_a_done_move() {
    let (w, a) = moved_before();
    let mut row = stored_plan(&w);
    let part = WithdrawAmount::Credits { credits: DASH };
    let moved = w.move_to(part, &w.to.clone(), &w.f.grant(2 * DASH));
    assert_eq!(moved.unwrap().state, PlatformActivityState::Done);
    let sent = w.net.sent.lock().unwrap().len();

    w.net.lag(a, true);
    let refused = w.pass(&mut row, true).unwrap_err();
    assert_eq!(refused.code(), "platform.unavailable");
    assert!(row.plan.is_some() && w.registers().is_empty());
    assert_eq!(w.net.sent.lock().unwrap().len(), sent, "nothing signed");

    w.net.lag(a, false);
    let current = w.pass(&mut row, true).unwrap();
    assert_eq!(current, RegisterOutcome::PaidFailure);
    assert_eq!(w.net.sent.lock().unwrap().len(), sent);
}

/// A world on `network` where an identity can be paid for from Platform addresses,
/// which mainnet asks for first.
fn registering_on(network: crate::DashNetwork) -> World {
    let w = World::on(network);
    let mut on = crate::ExperimentalOverrides::default();
    on.set(crate::ExperimentalFeature::PlatformRegistration, true);
    w.f.s.set_experimental_overrides(on);
    w
}

/// A plan stored at nonce 2 after a done move, and the network then at height 10
/// with the address's nonce at 0.
fn stored_plan_started_over(network: crate::DashNetwork) -> (World, Row) {
    let (w, a) = moved_before_in(registering_on(network));
    w.net.height.store(5_000, Ordering::SeqCst);
    w.activity();
    let row = stored_plan(&w);
    assert_eq!(row.plan.as_ref().unwrap().inputs[0].1, 2);
    w.net.height.store(10, Ordering::SeqCst);
    w.net.state.lock().unwrap().get_mut(&a).unwrap().0 = 0;
    (w, row)
}

/// A pass of `row` is refused, with its plan kept and nothing signed or recorded.
fn keeps_its_plan(w: &World, row: &mut Row) {
    let before = (row.plan.clone(), w.registers(), w.net.sent().len());
    let refused = w.pass(row, true).unwrap_err();
    assert_eq!(refused.code(), "platform.unavailable");
    let after = (row.plan.clone(), w.registers(), w.net.sent().len());
    assert_eq!(after, before);
}

/// #643: a stored plan is kept whatever else shows its nonce too high: a read behind
/// on mainnet, reads that did not verify, a record of it that can't be read, and a
/// plan this install did not make, which may have been signed elsewhere.
#[test]
fn only_a_plan_made_here_and_never_signed_is_given_up() {
    use crate::DashNetwork::{Mainnet, Regtest};
    let (w, mut row) = stored_plan_started_over(Mainnet);
    w.activity();
    keeps_its_plan(&w, &mut row);

    let (w, mut row) = stored_plan_started_over(Regtest);
    w.f.s
        .trust
        .set_mode(crate::platform::trust::TrustMode::Degraded);
    let provenance = w.f.s.live().unwrap().provenance;
    provenance.fallback_in_use().unwrap();
    w.net.set_unverified(true);
    w.activity();
    keeps_its_plan(&w, &mut row);
    w.net.set_unverified(false);
    w.activity();
    w.net.set_unverified(true);
    keeps_its_plan(&w, &mut row);

    let (w, mut row) = stored_plan_started_over(Regtest);
    w.activity();
    let made = row.plan.clone().unwrap();
    row.plan.as_mut().unwrap().inputs[0].1 = 3;
    keeps_its_plan(&w, &mut row);
    row.plan = Some(made);
    let identity = &row.plan.as_ref().unwrap().identity;
    let key = format!("{MOVE_PREFIX}register-1-{identity}");
    w.call(move |_, s, _, id| async move {
        let scope = dw_appdb::local_scope(&id.to_string());
        let write = s.appdb_op(move |db| db.set_setting_durable(&scope, &key, Some("{")));
        write.await.map_err(PlatformError::from)?;
        Ok(())
    })
    .unwrap();
    keeps_its_plan(&w, &mut row);
}

/// #643: nor is one given up while the records can't be read at all.
#[test]
fn a_stored_plan_is_kept_while_the_records_cannot_be_read() {
    let (w, mut row) = stored_plan_started_over(crate::DashNetwork::Regtest);
    w.activity();
    let plan = row.plan.clone();
    let file = w.f.s.data_dir().join("app.sqlite");
    let db = rusqlite::Connection::open(file).unwrap();
    db.execute_batch("ALTER TABLE settings_kv RENAME TO hidden")
        .unwrap();
    let refused = w.pass(&mut row, true).unwrap_err();
    db.execute_batch("ALTER TABLE hidden RENAME TO settings_kv")
        .unwrap();
    let why = matches!(
        refused,
        CreditsError::Platform(PlatformError::Storage { .. })
    );
    assert!(why, "{refused:?}");
    assert_eq!(row.plan, plan);
    let out = w.pass(&mut row, true).unwrap();
    assert_eq!(out, RegisterOutcome::Replan(None));
}

/// On mainnet too a stored plan waits for a read as current as the one it was made
/// on: refused before an approval is asked for, with nothing recorded, and signed as
/// it is, under the same approval, at the next current read.
#[test]
fn a_stored_plan_waits_for_a_current_read_on_mainnet() {
    let w = registering_on(crate::DashNetwork::Mainnet);
    let a = w.address(0);
    w.net.fund(a, 5 * DASH);
    w.net.state.lock().unwrap().get_mut(&a).unwrap().0 = 3;
    let mut row = stored_plan(&w);
    let plan = row.plan.clone().unwrap();
    assert_eq!(plan.inputs[0].1, 4);
    w.net.lag(a, true);
    let approved = row.lease.take();
    keeps_its_plan(&w, &mut row);
    row.lease = approved;
    keeps_its_plan(&w, &mut row);

    w.net.lag(a, false);
    let out = w.pass(&mut row, true).unwrap();
    assert_eq!(out, RegisterOutcome::Registered(plan.identity.clone()));
    assert_eq!(row.plan, Some(plan));
}

/// #643: nor is a registration given up that was signed before the network started
/// over: it goes on holding.
#[test]
fn a_registration_signed_before_the_network_started_over_stays() {
    let (w, a) = moved_before();
    w.net.height.store(5_000, Ordering::SeqCst);
    w.activity();
    let mut row = w.row(1);
    w.net.then(Act::Lost);
    w.pass(&mut row, true).unwrap();
    let plan = row.plan.clone();
    w.net.height.store(10, Ordering::SeqCst);
    w.net.state.lock().unwrap().get_mut(&a).unwrap().0 = 0;
    w.activity();
    let out = w.pass(&mut row, false).unwrap();
    assert!(!matches!(out, RegisterOutcome::Replan(_)), "{out:?}");
    assert_eq!(row.plan, plan);
    assert!(w.registers()[0].can_land);
}

/// #643: a stored plan of a test network that was started over doesn't hold its
/// registration for good: refused while the old chain's moves still count, it is
/// dropped once they don't, unsigned. The next pass registers on a new one, for no
/// more than was approved.
#[test]
fn a_stored_plan_of_a_network_started_over_is_made_again() {
    let (w, mut row) = stored_plan_started_over(crate::DashNetwork::Regtest);
    let old = row.plan.clone().unwrap();
    let sent = w.net.sent.lock().unwrap().len();

    let refused = w.pass(&mut row, true).unwrap_err();
    assert_eq!(refused.code(), "platform.unavailable");
    w.activity();
    assert_eq!(
        w.pass(&mut row, true).unwrap(),
        RegisterOutcome::Replan(None)
    );
    assert!(w.registers().is_empty());
    row.reserve -= 1;
    let dearer = w.pass(&mut row, true).unwrap_err();
    assert_eq!(dearer, CreditsError::QuoteChanged, "asked for again");
    assert!(row.plan.is_none());
    assert_eq!(w.net.sent.lock().unwrap().len(), sent, "nothing signed");
    row.reserve += 1;

    let out = w.pass(&mut row, true).unwrap();
    let new = row.plan.clone().unwrap();
    assert_eq!(new.inputs[0].1, 1, "its first nonce");
    assert_ne!(new.identity, old.identity);
    assert_eq!(out, RegisterOutcome::Registered(new.identity));
}

/// #643: the registration made again executes and its answer is lost: what the old
/// chain's move did with the same nonce says nothing of it.
#[test]
fn a_registration_after_a_restart_is_not_taken_for_an_old_move() {
    let (w, mut row) = stored_plan_started_over(crate::DashNetwork::Regtest);
    w.activity();
    let again = w.pass(&mut row, true).unwrap();
    assert_eq!(again, RegisterOutcome::Replan(None));
    w.net.then(Act::ExecutesUnanswered);
    let first = w.pass(&mut row, true).unwrap();
    let identity = row.plan.clone().unwrap().identity;
    let out = match first {
        RegisterOutcome::Unknown => w.pass(&mut row, true).unwrap(),
        first => first,
    };
    assert_eq!(out, RegisterOutcome::Registered(identity));
}

/// #643: a plan of two addresses is made again too while only the one that shows
/// the restart is funded again.
#[test]
fn a_plan_with_an_address_the_new_network_does_not_know_is_made_again() {
    let (w, mut row) = stored_plan_started_over(crate::DashNetwork::Regtest);
    let b = bech32m(&w.address(1), w.network());
    let plan = row.plan.as_mut().unwrap();
    plan.inputs[0].2 -= 1;
    plan.inputs.push((b, 1, 1));
    let before = w.pass(&mut row, true);
    assert_ne!(before.ok(), Some(RegisterOutcome::Replan(None)));
    w.activity();
    assert_eq!(
        w.pass(&mut row, true).unwrap(),
        RegisterOutcome::Replan(None)
    );
    assert!(w.registers().is_empty());
}

/// A payout of two inputs that executed unseen, the nonce of its first, `a`,
/// one behind: the next read settles the payout by its document, and shows the
/// nonce it used on `a` free.
fn a_payout_read_behind(w: &World, a: PlatformAddress) {
    let b = w.address(1);
    w.net.fund(b, 2 * DASH);
    w.net.then(Act::Lost);
    let most = WithdrawAmount::Credits { credits: 10 * DASH };
    w.move_to(most, &w.to.clone(), &w.f.grant(12 * DASH))
        .unwrap();
    let mut payout = w.moves().into_iter().find(MoveRecord::holds).unwrap();
    assert_eq!(payout.inputs.len(), 2);
    payout.kind = MoveKind::ToContact;
    w.store(&[payout]);
    assert!(w.net.execute_sent(w.net.sent().len() - 1));
    w.net.fund(a, 5 * DASH);
    w.net.lag(a, true);
}

/// A payout its document settles in the same pass as a registration plans: on
/// a read that shows one of its nonces free again, nothing is planned, recorded
/// or signed, neither anew nor by a stored plan. A current read goes on. Mutant:
/// look for done moves before the pass settles them.
#[test]
fn a_registration_beside_a_payout_settled_by_the_same_read_waits_for_a_current_one() {
    for stored in [false, true] {
        let (w, a) = moved_before();
        let mut row = w.row(1);
        if stored {
            let planned = w.register_quote(FUNDING).unwrap();
            assert_eq!(planned.inputs.keys().collect::<Vec<_>>(), [&a]);
            let identity = dpp::state_transition::identity_id_from_input_addresses(&planned.inputs);
            row.plan = Some(PlatformPlan {
                inputs: (planned.inputs.iter())
                    .map(|(a, (n, c))| (bech32m(a, w.network()), *n, *c))
                    .collect(),
                identity: identity.unwrap().to_string(Encoding::Base58),
            });
        }
        a_payout_read_behind(&w, a);
        let sent = w.net.sent().len();

        let refused = w.pass(&mut row, true).unwrap_err();
        assert_eq!(refused.code(), "platform.unavailable", "stored: {stored}");
        assert!(
            !w.moves().iter().any(MoveRecord::holds),
            "the payout is done"
        );
        assert_eq!(row.plan.is_some(), stored, "no plan written");
        assert!(w.registers().is_empty());
        assert_eq!(w.net.sent().len(), sent, "nothing signed");

        w.net.lag(a, false);
        let current = w.pass(&mut row, true).unwrap();
        if stored {
            assert_eq!(current, RegisterOutcome::PaidFailure);
            assert_eq!(w.net.sent().len(), sent);
        } else {
            let plan = row.plan.clone().unwrap();
            assert_eq!(current, RegisterOutcome::Registered(plan.identity));
        }
    }
}

/// F10, F22: beside a held create, "Move to Dash wallet" signs exactly its
/// inputs at its nonces; its document present says the exit won and the
/// row goes back to Confirm. Absent, with the nonces taken and no identity,
/// the create failed inside its block (paid).
#[test]
fn the_way_out_and_a_paid_failure_settle_by_their_documents() {
    let w = World::new();
    w.net.fund(w.address(0), 5 * DASH);
    let mut row = w.row(1);
    w.net.then(Act::Lost);
    assert_eq!(w.pass(&mut row, true).unwrap(), RegisterOutcome::Unknown);
    w.net.tick();
    assert_eq!(w.pass(&mut row, false).unwrap(), RegisterOutcome::Held);
    let exit = w.move_all(&w.f.grant(20 * DASH)).unwrap();
    let sent = w.net.sent.lock().unwrap().clone();
    assert_eq!(
        sent[1].keys().collect::<Vec<_>>(),
        sent[0].keys().collect::<Vec<_>>()
    );
    assert_eq!(sent[1][&w.address(0)].0, sent[0][&w.address(0)].0);
    assert_eq!(exit.state, PlatformActivityState::Done);
    assert_eq!(w.pass(&mut row, true).unwrap(), RegisterOutcome::Exited);
    assert!(!w.created(row.plan.as_ref().unwrap()));

    let w = World::new();
    w.net.fund(w.address(0), 5 * DASH);
    w.net.create_fails.store(true, Ordering::SeqCst);
    let mut row = w.row(1);
    w.net.then(Act::ExecutesUnanswered);
    assert_eq!(w.pass(&mut row, true).unwrap(), RegisterOutcome::Unknown);
    assert_eq!(
        w.pass(&mut row, true).unwrap(),
        RegisterOutcome::PaidFailure
    );
    // An identity read that fails decides nothing.
    w.net.documents_down.store(true, Ordering::SeqCst);
    assert_eq!(w.pass(&mut row, true).unwrap(), RegisterOutcome::Unknown);
}

/// A create that failed in its block took its fee alone: beside a fund
/// being applied, its funding is not added back to what came before it.
#[test]
fn a_paid_failure_beside_a_fund_does_not_add_its_funding_back() {
    let mut w = World::generated();
    let BesideAFund { a, hold } = w.beside_a_fund();
    w.net.create_fails.store(true, Ordering::SeqCst);
    let mut row = w.row(1);
    row.funding = DASH;
    w.net.then(Act::ExecutesUnanswered);
    assert_eq!(w.pass(&mut row, true).unwrap(), RegisterOutcome::Unknown);
    assert_eq!(
        w.pass(&mut row, true).unwrap(),
        RegisterOutcome::PaidFailure
    );
    let left = w.net.credits(a);
    assert_eq!(left, 3 * DASH - w.net.fee());
    w.fund_lands(a);
    w.fund_proved(a);
    drop(hold);
    // What a create took whose identity wasn't proved doesn't fit either.
    w.waits_a_block(true);
    w.stays_received(a, &[left - beside_short()], "a failed create");
}

/// A create that succeeded took its funding and its fee: both are added back
/// to what came before it, but the fee when the fund lands while it runs: the
/// balances show it only together with what the fund added.
#[test]
fn a_create_beside_a_fund_adds_its_funding_back() {
    for during in [false, true] {
        for restart in [false, true] {
            let mut w = World::generated();
            let BesideAFund { a, hold } = w.beside_a_fund();
            let mut row = w.row(1);
            row.funding = DASH;
            if during {
                w.net
                    .then(Act::FeeSourceFundedThenExecutes(beside_adds().1));
            }
            let out = w.pass(&mut row, true).unwrap();
            assert!(matches!(out, RegisterOutcome::Registered(_)), "{out:?}");
            assert_eq!(w.registers()[0].fee_taken.is_none(), during);
            if !during {
                w.fund_lands(a);
            }
            w.fund_proved(a);
            drop(hold);
            if restart {
                w.reopen();
            }
            let case = format!("lands during it: {during}, restart: {restart}");
            let short = if during {
                w.net.fee() + beside_short()
            } else {
                0
            };
            w.stays_received(a, &[3 * DASH - short], &case);
        }
    }
}

/// What a create took whose identity wasn't proved is not known: of an address
/// listed before, its fall stays the create's, and no `outgoing` row.
#[test]
fn an_unproved_create_from_a_listed_address_is_no_outgoing_row() {
    let w = World::generated();
    let a = w.address(0);
    w.net.fund(a, 10 * DASH);
    assert_eq!(w.received(), [10 * DASH]);
    w.net.tick();
    let hold = w.held_for_a_fund(a);
    w.net.fund(a, 3 * DASH);
    let mut row = w.row(1);
    row.funding = 8 * DASH;
    w.net.then(Act::ExecutesUnanswered);
    assert_eq!(w.pass(&mut row, true).unwrap(), RegisterOutcome::Unknown);
    // With this no balance shows what the create took.
    w.net.fund(a, DASH);
    drop(hold);
    w.net.tick();
    let rows = w.activity();
    assert!(
        (rows.iter()).all(|r| r.kind != PlatformActivityKind::Outgoing),
        "{rows:?}"
    );
}

/// What arrives before that create is compared is listed whole: the balances
/// its own call read show what it took.
#[test]
fn what_arrives_beside_an_unproved_create_is_listed() {
    for arrives in [3 * DASH, DASH, 0] {
        let w = World::generated();
        let a = w.address(0);
        w.net.fund(a, 10 * DASH);
        assert_eq!(w.received(), [10 * DASH]);
        w.net.tick();
        let hold = w.held_for_a_fund(a);
        let mut row = w.row(1);
        row.funding = DASH;
        w.net.then(Act::ExecutesUnanswered);
        assert_eq!(w.pass(&mut row, true).unwrap(), RegisterOutcome::Unknown);
        w.net.fund(a, arrives);
        drop(hold);
        let listed = 10 * DASH + arrives;
        for _ in 0..3 {
            w.net.tick();
            let rows = w.activity();
            assert!(
                (rows.iter()).all(|r| r.kind != PlatformActivityKind::Outgoing),
                "{arrives}: {rows:?}"
            );
            assert_eq!(w.received().iter().sum::<u64>(), listed, "{arrives}");
        }
        w.net.fund(a, DASH);
        let later = w.received().iter().sum::<u64>();
        assert_eq!(later, listed + DASH, "{arrives}, later");
    }
}

/// Beside a fund applied to that address, and a move of what the create left:
/// no row for any of them, and what comes later is listed as it came.
#[test]
fn an_unproved_create_beside_a_fund_to_a_listed_address_lists_nothing() {
    for then_moved in [false, true] {
        let w = World::generated();
        let (a, (estimate, adds)) = (w.address(0), beside_adds());
        w.net.fund(a, 10 * DASH);
        assert_eq!(w.received(), [10 * DASH]);
        w.net.tick();
        let hold = w.fund_of_estimate(1, a, 2 * DASH, estimate);
        let mut row = w.row(1);
        row.funding = 5 * DASH;
        w.net.then(Act::ExecutesUnanswered);
        assert_eq!(w.pass(&mut row, true).unwrap(), RegisterOutcome::Unknown);
        w.net.fund(a, adds);
        if then_moved {
            w.net.tick();
            let amount = WithdrawAmount::Credits { credits: 3 * DASH };
            w.move_to(amount, &w.to, &w.f.grant(4 * DASH)).unwrap();
        }
        let gained = w.net.credits(a).saturating_sub(10 * DASH);
        w.fund_adds(1, a, 2 * DASH, gained);
        drop(hold);
        for _ in 0..3 {
            w.net.tick();
            let rows = w.activity();
            assert!(
                (rows.iter()).all(|r| r.kind != PlatformActivityKind::Outgoing),
                "{then_moved}: {rows:?}"
            );
            assert_eq!(w.received(), [10 * DASH], "{then_moved}");
        }
        w.net.fund(a, DASH);
        assert_eq!(w.received(), [DASH, 10 * DASH], "{then_moved}, later");
    }
}

/// F22: beside a held create and another funded address, "Move to Dash
/// wallet" quotes only the create's inputs, and a typed amount moves from
/// them at the create's nonces, as the move plans it.
#[test]
fn the_way_out_quotes_only_the_held_creates_inputs() {
    let w = World::new();
    w.net.fund(w.address(0), 5 * DASH);
    w.net.fund(w.address(1), 3 * DASH);
    w.net.fee.store(1, Ordering::SeqCst);
    let mut row = w.row(1);
    w.net.then(Act::Lost);
    assert_eq!(w.pass(&mut row, true).unwrap(), RegisterOutcome::Unknown);
    w.net.tick();
    assert_eq!(w.pass(&mut row, false).unwrap(), RegisterOutcome::Held);
    let create = w.net.sent.lock().unwrap()[0].clone();
    let held: u64 = {
        let state = w.net.state.lock().unwrap();
        create.keys().map(|a| state[a].1).sum()
    };
    assert!(held < 8 * DASH);

    assert_eq!(w.quote(WithdrawAmount::All).unwrap().credits, held);
    let amount = WithdrawAmount::Credits { credits: DASH / 2 };
    let q = w.quote(amount).unwrap();
    let out = w
        .move_to(amount, &w.to.clone(), &w.f.grant(q.grant.max_credits))
        .unwrap();
    assert_eq!(out.state, PlatformActivityState::Done);
    let exit = w.net.sent.lock().unwrap().last().unwrap().clone();
    assert_eq!(
        exit.keys().collect::<Vec<_>>(),
        create.keys().collect::<Vec<_>>()
    );
    for (a, (nonce, _)) in &exit {
        assert_eq!(*nonce, create[a].0);
    }
}

/// F10: in the process that made the call, a create that released no
/// signature can never execute: its record fails unable to land, the plan
/// is cleared with the refusal, and the next plan signs at the same nonces.
/// A lease without the addresses' signer plans nothing.
#[test]
fn a_create_that_released_nothing_plans_again() {
    let w = World::new();
    w.net.fund(w.address(0), 5 * DASH);
    let mut row = w.row(1);
    w.net.then(Act::Unsigned);
    match w.pass(&mut row, true).unwrap() {
        RegisterOutcome::Replan(Some(_)) => {}
        other => panic!("{other:?}"),
    }
    assert!(row.plan.is_none());
    let r = &w.registers()[0];
    assert_eq!(
        (r.state, r.can_land),
        (PlatformActivityState::Failed, false)
    );
    let out = w.pass(&mut row, true).unwrap();
    assert!(matches!(out, RegisterOutcome::Registered(_)), "{out:?}");

    let w = World::new();
    w.net.fund(w.address(0), 5 * DASH);
    let mut row = w.row(1);
    row.lease = Some(w.register_lease(20 * DASH, false));
    let e = w.pass(&mut row, true).unwrap_err();
    assert_eq!(e.code(), "platform.needs_grant", "{e:?}");
    assert!(row.plan.is_none() && w.registers().is_empty());
    row.lease = None;
    let e = w.pass(&mut row, true).unwrap_err();
    assert_eq!(e.code(), "platform.needs_grant", "{e:?}");
}

impl World {
    /// The quote's move as the host confirms it: the exit of its `exit_of`
    /// at its planned withdrawal, a move of no record `All`.
    fn way_out(&self, q: &MoveToCoreQuote, grant: &str) -> Result<MoveToCoreOutcome, CreditsError> {
        let (to, exit_of, grant) = (q.to.clone(), q.exit_of.clone(), grant.to_owned());
        let amount = match exit_of {
            Some(_) => WithdrawAmount::Credits {
                credits: q.credits - q.fee_credits,
            },
            None => WithdrawAmount::All,
        };
        self.call(move |net, s, w, id| async move {
            let to = (to.as_str(), crate::platform::MovePurpose::Own);
            let ask = (amount, to, exit_of.as_deref());
            move_to_core(&*net, &s, &w, id, ask, &grant).await
        })
    }
}

/// A create failed by height and able to land, at nonce 4 of "a".
fn held_register(id: &str, at: u64) -> MoveRecord {
    let mut m = record(id, at, &[("a", 4)]);
    m.kind = MoveKind::Register;
    m.state = PlatformActivityState::Failed;
    m.seen_at = Some(5);
    m
}

/// N1: a create that lost to an identical one at its nonces failed and can
/// no longer land; a move is never `replaced`, as a send's retry is.
#[test]
fn a_create_beside_its_identical_one_fails_unable_to_land() {
    let mut moves = vec![held_register("r1", 1), held_register("r2", 2)];
    moves[1].answered = true;
    settle_with(&mut moves, &seen(20, &[("a", Some(4))]), &Exits::new());
    assert_eq!(
        moves.iter().map(|m| m.state).collect::<Vec<_>>(),
        [PlatformActivityState::Failed, PlatformActivityState::Done]
    );
    assert!(!moves[0].can_land);
    assert!(moves.iter().all(|m| !m.holds()));
}

/// N1: an amount out of range for a create reads as a send's, never a
/// withdrawal's.
#[test]
fn a_create_out_of_range_is_a_send_out_of_range() {
    let l = limits();
    let e = Refused::OutOfRange.error(MoveKind::Register, &l);
    assert!(
        matches!(e, CreditsError::SendOutOfRange { min } if min == l.min),
        "{e:?}"
    );
    let e = Refused::OutOfRange.error(MoveKind::ToCore, &l);
    assert!(
        matches!(e, CreditsError::WithdrawalOutOfRange { .. }),
        "{e:?}"
    );
}

/// N1, F10, F22: a held create and the "Move to Dash wallet" at its key
/// settle by the exit's document, as a held top-up and its exit do: unread,
/// both hold; present, the exit is done and the create failed; absent, the
/// create is done and the exit failed. None is replaced.
#[test]
fn a_held_create_and_its_exit_settle_by_the_exit_document() {
    let pair = || vec![held_register("r", 1), record("x", 2, &[("a", 4)])];
    let landed = seen(20, &[("a", Some(4))]);
    let mut moves = pair();
    settle_with(&mut moves, &landed, &Exits::new());
    assert!(moves.iter().all(MoveRecord::holds));

    let mut moves = pair();
    settle_with(&mut moves, &landed, &[("x".to_owned(), true)].into());
    assert_eq!(
        [
            (moves[0].state, moves[0].can_land),
            (moves[1].state, moves[1].can_land)
        ],
        [
            (PlatformActivityState::Failed, false),
            (PlatformActivityState::Done, true)
        ]
    );

    let mut moves = pair();
    settle_with(&mut moves, &landed, &[("x".to_owned(), false)].into());
    assert_eq!(
        [
            (moves[0].state, moves[0].can_land),
            (moves[1].state, moves[1].can_land)
        ],
        [
            (PlatformActivityState::Done, true),
            (PlatformActivityState::Failed, false)
        ]
    );
}

/// N1, F22: the Core quote beside a held create names it (`exit_of`), and
/// the exit it confirms signs the create's inputs at its nonces; the row
/// then goes back to Confirm. An `exit_of` naming no held create is
/// `credits.quote_changed`, nothing signed and the grant kept.
#[test]
fn the_exit_of_a_held_create_names_it() {
    let w = World::new();
    w.net.fund(w.address(0), 5 * DASH);
    let mut row = w.row(1);
    w.net.then(Act::Lost);
    assert_eq!(w.pass(&mut row, true).unwrap(), RegisterOutcome::Unknown);
    w.net.tick();
    assert_eq!(w.pass(&mut row, false).unwrap(), RegisterOutcome::Held);
    let create = w.registers()[0].clone();
    let q = w.quote(WithdrawAmount::All).unwrap();
    assert_eq!(q.exit_of, Some(create.id.clone()));

    let mut other = q.clone();
    other.exit_of = Some("move-0-9".into());
    let grant = w.f.grant(q.credits);
    assert_eq!(
        w.way_out(&other, &grant).unwrap_err().code(),
        "credits.quote_changed"
    );
    assert!(w.f.unused(&grant), "the grant kept");
    assert_eq!(w.net.sent.lock().unwrap().len(), 1, "nothing signed");

    let exit = w.way_out(&q, &grant).unwrap();
    assert_eq!(exit.state, PlatformActivityState::Done);
    let sent = w.net.sent.lock().unwrap().clone();
    assert_eq!(
        sent[1].keys().collect::<Vec<_>>(),
        sent[0].keys().collect::<Vec<_>>()
    );
    for (a, (nonce, _)) in &sent[1] {
        assert_eq!(*nonce, sent[0][a].0);
    }
    assert_eq!(w.pass(&mut row, true).unwrap(), RegisterOutcome::Exited);
    assert!(!w.created(row.plan.as_ref().unwrap()));
}

/// A create held by height, its record read back.
fn held_create(w: &World) -> Row {
    let mut row = w.row(1);
    w.net.then(Act::Lost);
    assert_eq!(w.pass(&mut row, true).unwrap(), RegisterOutcome::Unknown);
    w.net.tick();
    assert_eq!(w.pass(&mut row, false).unwrap(), RegisterOutcome::Held);
    row
}

/// F10, F22: the create executes instead of its exit. The exit's document
/// is read absent, so the create is done and the exit failed, unable to
/// land; the next pass registers the planned identity.
#[test]
fn a_create_that_executes_beside_its_exit_registers() {
    let w = World::new();
    w.net.fund(w.address(0), 5 * DASH);
    let mut row = held_create(&w);
    let q = w.quote(WithdrawAmount::All).unwrap();
    assert_eq!(q.exit_of, Some(w.registers()[0].id.clone()));
    w.net.then(Act::EarlierExecutes(0));
    let exit = w.way_out(&q, &w.f.grant(q.credits)).unwrap();
    assert_eq!(exit.state, PlatformActivityState::Failed);
    let out = w.pass(&mut row, true).unwrap();
    assert!(matches!(out, RegisterOutcome::Registered(_)), "{out:?}");
    assert!(w.created(row.plan.as_ref().unwrap()));
    let exit = (w.moves().into_iter())
        .find(|m| m.kind == MoveKind::ToCore)
        .unwrap();
    assert_eq!(
        (exit.state, exit.can_land),
        (PlatformActivityState::Failed, false)
    );
}

/// F10: the exit executed and its document cannot be read. Nothing says
/// which of the two took the nonces, so the exit is pending and a pass
/// that may re-sign neither registers nor signs: the create is unknown.
#[test]
fn a_pass_beside_an_unread_exit_signs_nothing() {
    let w = World::new();
    w.net.fund(w.address(0), 5 * DASH);
    let mut row = held_create(&w);
    let q = w.quote(WithdrawAmount::All).unwrap();
    w.net.documents_down.store(true, Ordering::SeqCst);
    w.net.then(Act::ExecutesUnanswered);
    let exit = w.way_out(&q, &w.f.grant(q.credits)).unwrap();
    assert_eq!(exit.state, PlatformActivityState::Pending);
    let sent = w.net.sent.lock().unwrap().len();
    let out = w.pass(&mut row, true).unwrap();
    assert_eq!(out, RegisterOutcome::Unknown);
    assert_eq!(w.net.sent.lock().unwrap().len(), sent, "nothing signed");
    assert!(!w.created(row.plan.as_ref().unwrap()));
}

/// F22: the exit of a two-input create signs both its inputs: a quote of
/// an amount input 0 covers alone is refused as the move would refuse it,
/// and the quote of all of them names the create.
#[test]
fn a_partial_exit_of_a_two_input_create_is_refused_at_the_quote() {
    let w = World::new();
    let (a, b) = (w.address(0), w.address(1));
    let (first, second) = if a < b { (a, b) } else { (b, a) };
    let keys = crate::platform::keys_policy::registration_specs().len();
    // Input 0 keeps the band for two inputs; the grant covers their bound.
    let band = crate::platform::registration_platform::REGISTER_FEE_BAND
        * crate::platform::registration_platform::register_fee(w.net.version(), 2, keys);
    let reserve =
        crate::platform::registration_platform::register_metered(w.net.version(), 2, keys);
    let funding = 2 * DASH;
    w.net.fund(first, band + funding / 2);
    w.net.fund(second, funding);
    let mut row = w.row(1);
    (row.funding, row.reserve) = (funding, reserve);
    w.net.then(Act::Lost);
    assert_eq!(w.pass(&mut row, true).unwrap(), RegisterOutcome::Unknown);
    w.net.tick();
    assert_eq!(w.pass(&mut row, false).unwrap(), RegisterOutcome::Held);
    let create = w.registers()[0].clone();
    assert_eq!(create.inputs.len(), 2);
    assert_eq!(
        w.quote(WithdrawAmount::Credits {
            credits: funding / 4
        })
        .unwrap_err()
        .code(),
        "credits.move_pending"
    );
    let all = w.quote(WithdrawAmount::All).unwrap();
    assert_eq!(all.exit_of, Some(create.id.clone()));
    let exit = w.way_out(&all, &w.f.grant(all.credits)).unwrap();
    assert_eq!(exit.state, PlatformActivityState::Done);
    assert_eq!(w.net.sent.lock().unwrap().len(), 2);
}
