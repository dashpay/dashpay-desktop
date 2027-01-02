//! The quote of a move from the Platform addresses into Shielded
//! (C-routes C1a-1).

use std::time::Duration;

use super::*;
use crate::platform::{ShieldedError, ShieldedSyncWait};

impl World {
    fn shield_quote(&self, amount: WithdrawAmount) -> Result<PlatformShieldQuote, CreditsError> {
        self.call(move |net, s, w, id| async move {
            shield_quote(&*net, &s, &w, id, (PlatformVersion::latest(), amount)).await
        })
    }

    fn bech32m(&self, n: usize) -> String {
        bech32m(&self.address(n), self.network())
    }
}

fn reserve() -> u64 {
    platform_wallet::shield_fee_reserve_credits(PlatformVersion::latest()).unwrap()
}

pub(super) fn pool_fee() -> u64 {
    shielded_pool::platform_shield_fee(PlatformVersion::latest()).unwrap()
}

/// The quote plans on the proved balances: input 0 is the first address in
/// `PlatformAddress` order above the reserve and keeps it, its claim carries
/// the pool fee, and no claim exceeds what its address holds. Max is the
/// usable balance less the reserve.
#[test]
fn a_shield_quote_never_exceeds_the_proved_balances() {
    let w = World::new();
    let mut by_order: Vec<usize> = (0..3).collect();
    by_order.sort_by_key(|n| w.address(*n));
    let (first, second, third) = (by_order[0], by_order[1], by_order[2]);
    // The first in order holds only the reserve: it is left out.
    w.net.fund(w.address(first), reserve());
    w.net.fund(w.address(second), 2 * DASH);
    w.net.fund(w.address(third), 5 * DASH);
    let (fee, reserve) = (pool_fee(), reserve());
    assert!(fee > 0 && reserve >= fee);

    let max = w.shield_quote(WithdrawAmount::All).unwrap();
    assert_eq!(max.credits, 7 * DASH - reserve);
    assert_eq!(
        max.inputs,
        [
            PlatformAddressRow {
                address: w.bech32m(second),
                credits: 2 * DASH - reserve + fee,
            },
            PlatformAddressRow {
                address: w.bech32m(third),
                credits: 5 * DASH,
            },
        ]
    );
    let some = w
        .shield_quote(WithdrawAmount::Credits { credits: DASH })
        .unwrap();
    assert_eq!(
        some.inputs,
        [PlatformAddressRow {
            address: w.bech32m(second),
            credits: DASH + fee,
        }]
    );
    for q in [&max, &some] {
        assert_eq!((q.pool_fee_credits, q.fee_reserve_credits), (fee, reserve));
        assert_eq!(q.debit_credits, q.credits + fee + reserve);
        assert_eq!(
            (q.grant.max_duffs, q.grant.max_credits),
            (0, q.debit_credits)
        );
        for row in &q.inputs {
            let n = (0..3).find(|n| w.bech32m(*n) == row.address).unwrap();
            assert!(row.credits <= w.net.credits(w.address(n)));
        }
        assert!(w.net.credits(w.address(second)) - q.inputs[0].credits >= reserve - fee);
    }

    match w.shield_quote(WithdrawAmount::Credits {
        credits: max.credits + 1,
    }) {
        Err(CreditsError::Platform(PlatformError::InsufficientCredits { needed, available })) => {
            assert_eq!((needed, available), (max.credits + 1 + reserve, 7 * DASH));
        }
        other => panic!("{other:?}"),
    }
    // The pool fee clears the input minimum, so one credit shields.
    let one = (w.shield_quote(WithdrawAmount::Credits { credits: 1 })).unwrap();
    assert_eq!(one.inputs[0].credits, 1 + fee);
    assert_eq!(
        w.shield_quote(WithdrawAmount::Credits { credits: 0 })
            .unwrap_err()
            .code(),
        "credits.send_out_of_range"
    );
}

/// With nothing above the reserve there is nothing to shield, and the
/// shortfall is against the largest address (input 0 is one address), so
/// it always reads as short.
#[test]
fn a_shield_quote_without_an_address_above_the_reserve_is_refused() {
    let w = World::new();
    w.net.fund(w.address(0), reserve());
    w.net.fund(w.address(1), reserve() / 2);
    match w.shield_quote(WithdrawAmount::All) {
        Err(CreditsError::Platform(PlatformError::InsufficientCredits { needed, available })) => {
            assert_eq!((needed, available), (1 + reserve(), reserve()));
        }
        other => panic!("{other:?}"),
    }
}

/// A pending move (its outcome unknown) refuses the shield.
#[test]
fn the_shield_quote_refuses_beside_a_pending_move() {
    let w = World::new();
    w.net.fund(w.address(0), 5 * DASH);
    w.net.then(Act::Lost);
    let one = WithdrawAmount::Credits { credits: DASH };
    let pending = w.move_to(one, &w.to, &w.f.grant(2 * DASH)).unwrap();
    assert_eq!(pending.state, PlatformActivityState::Pending);
    match w.shield_quote(WithdrawAmount::All) {
        Err(CreditsError::MovePending { id }) => assert_eq!(id, pending.id),
        other => panic!("{other:?}"),
    }
}

/// A send failed by height may still execute, so it refuses the shield;
/// once its nonces are taken the quote plans again.
#[test]
fn the_shield_quote_refuses_beside_a_hold() {
    let w = World::new();
    w.net.fund(w.address(0), 5 * DASH);
    let (_, to) = w.theirs(9);
    let held = w.held_send(WithdrawAmount::Credits { credits: DASH }, &to);
    match w.shield_quote(WithdrawAmount::All) {
        Err(CreditsError::MovePending { id }) => assert_eq!(id, held.id),
        other => panic!("{other:?}"),
    }
    w.lands(0);
    w.shield_quote(WithdrawAmount::All).unwrap();
}

/// Under an enforcing mode with the latch set, an unverified read quotes
/// nothing.
#[test]
fn an_unverified_read_quotes_no_shield() {
    let w = World::new();
    w.net.fund(w.address(0), 3 * DASH);
    gate_session(
        &w.f.s,
        TrustMode::Enforcing,
        FakePlatform::new(Proof::Verified),
    );
    w.net.unverified.store(true, Ordering::SeqCst);
    assert_eq!(
        w.shield_quote(WithdrawAmount::All).unwrap_err().code(),
        "platform.context_unavailable"
    );
    w.net.unverified.store(false, Ordering::SeqCst);
    w.shield_quote(WithdrawAmount::All).unwrap();
}

/// The pool's refusals reach the caller with the pool's codes, and its
/// `Platform` variant as the credits' own.
#[test]
fn the_pools_refusals_keep_their_codes() {
    let e = CreditsError::from(ShieldedError::not_synced(ShieldedSyncWait::Account));
    assert_eq!(e.code(), "shielded.not_synced");
    assert!(matches!(e, CreditsError::Shielded(_)));
    let e = CreditsError::from(ShieldedError::Platform(PlatformError::Timeout));
    assert_eq!(e, CreditsError::Platform(PlatformError::Timeout));
    assert_eq!(e.platform(), Some(&PlatformError::Timeout));
}

/// The wallet's own shielded payment address, as the facade reads it.
fn own() -> [u8; 43] {
    use platform_wallet::wallet::shielded::OrchardKeySet;
    let keys = OrchardKeySet::from_seed(&[9; 64], Network::Regtest, 0).unwrap();
    keys.viewing_keys().default_address.to_raw_address_bytes()
}

/// A world whose fake meters a shield's fee: half the flat fee.
fn world(w: World) -> World {
    w.net.fee.store(pool_fee() / 2, Ordering::SeqCst);
    w
}

fn credits(credits: u64) -> WithdrawAmount {
    WithdrawAmount::Credits { credits }
}

impl World {
    fn shield_as(
        &self,
        amount: WithdrawAmount,
        grant: &str,
    ) -> Result<PlatformShieldOutcome, CreditsError> {
        let grant = grant.to_owned();
        self.call(move |net, s, w, id| async move {
            shield(&*net, &s, &w, id, (amount, own()), &grant).await
        })
    }

    pub(super) fn shield_now(
        &self,
        amount: WithdrawAmount,
    ) -> Result<PlatformShieldOutcome, CreditsError> {
        self.shield_as(amount, &self.f.grant(100 * DASH))
    }

    fn shielded_in(&self) -> u64 {
        self.net.shielded_in.load(Ordering::SeqCst)
    }

    fn proved(&self) -> Vec<(u64, Claims)> {
        self.net.proved.lock().unwrap().clone()
    }
}

/// #1882: one direct Shield from the Platform addresses, no Core hop and no
/// asset lock. It proves and signs the quote's plan: the note's value, the
/// pool fee claimed on input 0 besides, the fee from input 0 at the nonces
/// recorded before signing. The pool gains the amount; the address loses
/// the amount and the fee Platform metered, and the review's figures
/// reconcile exactly: taken = received + fee.
#[test]
fn a_platform_shield_moves_its_amount_in_one_step() {
    let w = world(World::new());
    let a = w.address(0);
    w.net.fund(a, 5 * DASH);
    let (fee, reserve) = (pool_fee(), reserve());

    let q = w.shield_quote(credits(DASH)).unwrap();
    assert_eq!((q.credits, q.pool_fee_credits), (DASH, fee));
    let out = w
        .shield_as(credits(DASH), &w.f.grant(q.debit_credits))
        .unwrap();
    assert_eq!(out.state, PlatformActivityState::Done);
    assert_eq!(out.credits, q.credits, "the quoted amount is the note");

    let proved = w.proved();
    assert_eq!(proved.len(), 1);
    let (value, claims) = &proved[0];
    assert_eq!(*value, DASH);
    assert_eq!(claims.len(), 1);
    assert_eq!(
        claims[&a],
        (1, DASH + fee),
        "input 0 claims the pool fee too"
    );
    assert_eq!(
        w.net.sent(),
        vec![claims.clone()],
        "one transition, signed once"
    );
    assert_eq!(*w.net.recorded_before_signing.lock().unwrap(), vec![true]);
    assert!(
        (w.net.effects.lock().unwrap().iter()).all(|e| *e == Effect::Shield(DASH)),
        "no withdrawal to the Dash wallet"
    );

    assert_eq!(w.shielded_in(), DASH, "the pool gained the amount");
    let metered = w.net.fee();
    assert_eq!(w.net.credits(a), 5 * DASH - DASH - metered);
    let record = &w.moves()[0];
    assert_eq!(record.kind, MoveKind::ToShielded);
    assert_eq!(record.fee_credits, fee);
    let row = find(&w.activity(), PlatformActivityKind::ToShielded).clone();
    assert_eq!(row.state, PlatformActivityState::Done);
    assert_eq!(row.credits, DASH + metered, "taken: the amount and the fee");
    assert_eq!(row.fee_credits, Some(metered));
    assert_eq!(row.credits - row.fee_credits.unwrap(), out.credits);
    assert!(
        !(w.activity().iter()).any(|r| r.kind == PlatformActivityKind::Outgoing),
        "its own debit is no outgoing row"
    );
    assert!(q.debit_credits >= q.credits + q.pool_fee_credits + reserve);
}

/// Max is the movable balance less the fee reserve input 0 keeps: the note
/// takes it all, and only what the metered fee left of the reserve stays.
#[test]
fn platform_shield_max_moves_the_balance_less_the_fee() {
    let w = world(World::new());
    let a = w.address(0);
    w.net.fund(a, 3 * DASH);
    let max = w.shield_quote(WithdrawAmount::All).unwrap();
    assert_eq!(max.credits, 3 * DASH - reserve());
    let out = w.shield_now(WithdrawAmount::All).unwrap();
    assert_eq!(out.state, PlatformActivityState::Done);
    assert_eq!(out.credits, max.credits);
    assert_eq!(w.shielded_in(), max.credits);
    assert_eq!(w.net.credits(a), reserve() - w.net.fee());
}

/// The least a shield moves is one credit; nothing above the fee reserve,
/// or more than the movable balance, is refused before anything is proved,
/// recorded, redeemed or signed.
#[test]
fn platform_shield_minimum_is_refused_before_anything_is_signed() {
    let w = world(World::new());
    w.net.fund(w.address(0), 2 * DASH);
    let grant = w.f.grant(10 * DASH);
    match w.shield_as(credits(0), &grant) {
        Err(CreditsError::SendOutOfRange { min }) => assert_eq!(min, 1),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        w.shield_as(credits(2 * DASH), &grant).unwrap_err().code(),
        "platform.insufficient_credits"
    );
    assert!(w.f.unused(&grant));
    assert!(w.proved().is_empty() && w.net.sent().is_empty() && w.moves().is_empty());

    let one = w.shield_as(credits(1), &grant).unwrap();
    assert_eq!((one.state, one.credits), (PlatformActivityState::Done, 1));

    let poor = world(World::new());
    poor.net.fund(poor.address(0), reserve());
    assert_eq!(
        poor.shield_now(credits(1)).unwrap_err().code(),
        "platform.insufficient_credits"
    );
}

/// Platform's structure check refuses the proved bundle: nothing is
/// recorded, signed or sent, and the grant is kept.
#[test]
fn a_refused_shield_bundle_keeps_the_grant() {
    let w = world(World::new());
    w.net.fund(w.address(0), 3 * DASH);
    let grant = w.f.grant(3 * DASH);
    w.net.shield_refused.store(true, Ordering::SeqCst);
    assert_eq!(
        w.shield_as(credits(DASH), &grant).unwrap_err().code(),
        "credits.preflight_refused"
    );
    assert!(w.f.unused(&grant));
    assert!(w.net.sent().is_empty() && w.moves().is_empty());
    let small = w.f.grant(DASH);
    assert_eq!(
        w.shield_as(credits(DASH), &small).unwrap_err().code(),
        "platform.grant_exceeded"
    );
    assert!(w.f.unused(&small));
    let other = w.f.flow(FlowKind::ProfileEdit, vec![w.f.grant(3 * DASH)]);
    assert_eq!(
        w.shield_as(credits(DASH), &other).unwrap_err().code(),
        "platform.grant_invalid"
    );
    assert!(w.net.sent().is_empty() && w.moves().is_empty());
    w.shield_as(credits(DASH), &grant).unwrap();
}

/// An unknown outcome holds what it may still spend: the next shield,
/// quote, move or send is `credits.move_pending`, and nothing is retried.
#[test]
fn a_platform_shield_unknown_holds_the_next_move() {
    let w = world(World::new());
    w.net.fund(w.address(0), 5 * DASH);
    w.net.then(Act::Lost);
    let out = w.shield_now(credits(DASH)).unwrap();
    assert_eq!(
        (out.state, out.may_land),
        (PlatformActivityState::Pending, true)
    );
    let held = |code: &str| assert_eq!(code, "credits.move_pending");
    held(w.shield_now(credits(DASH)).unwrap_err().code());
    held(w.shield_quote(WithdrawAmount::All).unwrap_err().code());
    held(w.move_all(&w.f.grant(5 * DASH)).unwrap_err().code());
    let (_, to) = w.theirs(9);
    held(w.send_quote(credits(DASH), &to).unwrap_err().code());
    assert_eq!(w.net.sent().len(), 1, "signed once");
    let row = find(&w.activity(), PlatformActivityKind::ToShielded).clone();
    assert_eq!(
        (row.state, row.may_land),
        (PlatformActivityState::Pending, true)
    );
}

/// A crash anywhere between the record and the outcome converges after the
/// restart's first read: executed, it is done and the pool gained the note
/// once; not executed, it stays held until a higher proof shows its nonces
/// unused, then only a "Move to Dash wallet" at its key exits it, and a new
/// shield is still refused while it holds.
#[test]
fn a_platform_shield_stopped_anywhere_is_settled_after_a_restart() {
    for (stop, executed) in [
        (Act::StopsBeforeSigning, false),
        (Act::StopsAfterSigning, false),
        (Act::StopsAfterBroadcast, true),
        (Act::StopsBeforeOutcome, true),
    ] {
        let w = world(World::new());
        let (a, b) = (w.address(0), w.address(1));
        w.net.fund(a, 3 * DASH);
        w.net.then(stop);
        assert!(w.shield_now(credits(DASH)).is_err(), "{stop:?}");
        let state = |w: &World| w.moves()[0].state;
        assert_eq!(state(&w), PlatformActivityState::Pending, "{stop:?}");
        // The restart: the first read.
        w.activity();
        if executed {
            assert_eq!(state(&w), PlatformActivityState::Done, "{stop:?}");
            assert_eq!(w.shielded_in(), DASH, "{stop:?}");
            let next = w.shield_now(credits(DASH / 10)).unwrap();
            assert_eq!(next.state, PlatformActivityState::Done, "{stop:?}");
            assert_eq!(w.shielded_in(), DASH + DASH / 10, "once each");
            continue;
        }
        assert_eq!(state(&w), PlatformActivityState::Pending, "{stop:?}");
        let grant = w.f.grant(10 * DASH);
        assert_eq!(
            w.shield_as(credits(DASH), &grant).unwrap_err().code(),
            "credits.move_pending",
            "{stop:?}"
        );
        assert!(w.f.unused(&grant));
        w.net.fund(b, 9 * DASH);
        w.activity();
        assert_eq!(state(&w), PlatformActivityState::Failed, "{stop:?}");
        assert_eq!(
            w.shield_as(credits(DASH), &grant).unwrap_err().code(),
            "credits.move_pending",
            "no retry of a shield: {stop:?}"
        );
        let exit = w.move_all(&grant).unwrap();
        assert_eq!(exit.state, PlatformActivityState::Done, "{stop:?}");
        let moves = w.moves();
        assert_eq!(
            (moves[0].state, moves[0].can_land),
            (PlatformActivityState::Failed, false),
            "{stop:?}"
        );
        let sent = w.net.sent();
        let last = sent.last().unwrap();
        assert_eq!(last.keys().collect::<Vec<_>>(), vec![&a], "{stop:?}");
        assert_eq!(last[&a].0, 1, "the nonce the stopped shield recorded");
        assert_eq!(w.shielded_in(), 0, "{stop:?}");
    }
}

/// #1882: gated by Platform's protocol version only, on every network
/// mainnet included: on from the version with both address funds and the
/// shielded pool, refused below with nothing read, redeemed or signed.
#[test]
fn the_platform_shield_is_gated_by_protocol_version_only() {
    use dpp::version::feature_initial_protocol_versions::{
        ADDRESS_FUNDS_INITIAL_PROTOCOL_VERSION as FUNDS,
        SHIELDED_POOL_INITIAL_PROTOCOL_VERSION as POOL,
    };
    let at = |v: u32| shield_open(PlatformVersion::get(v).unwrap()).map_err(|e| e.code());
    assert_eq!(at(POOL), Ok(()));
    assert_eq!(at(PlatformVersion::latest().protocol_version), Ok(()));
    assert_eq!(at(POOL - 1), Err("shielded.not_active"));
    assert_eq!(at(FUNDS - 1), Err("platform.feature_off"));

    for network in [crate::DashNetwork::Mainnet, crate::DashNetwork::Testnet] {
        let w = world(World::on(network.clone()));
        w.net.fund(w.address(0), 3 * DASH);
        let grant = w.f.grant(3 * DASH);
        *w.net.version.lock().unwrap() = PlatformVersion::get(POOL - 1).unwrap();
        assert_eq!(
            w.shield_as(credits(DASH), &grant).unwrap_err().code(),
            "shielded.not_active",
            "{network:?}"
        );
        assert!(w.f.unused(&grant) && w.moves().is_empty() && w.proved().is_empty());
        *w.net.version.lock().unwrap() = PlatformVersion::get(POOL).unwrap();
        let out = w.shield_as(credits(DASH), &grant).unwrap();
        assert_eq!(out.state, PlatformActivityState::Done, "{network:?}");
    }
}

/// Everything into Shielded: as its quote showed it, or not at all. The
/// shield's fee is flat, so the same total on other addresses is the same
/// review.
#[test]
fn everything_shielded_is_what_was_approved_or_nothing() {
    everything_as_approved(
        || world(World::new()),
        |w| {
            let q = w.shield_quote(WithdrawAmount::All).unwrap();
            let amount = all_of(q.credits, q.grant);
            let sign = move |w: &World, grant: &str| w.shield_as(amount, grant).map(drop);
            (q.grant.max_credits, Box::new(sign))
        },
        false,
    );
}

/// A shield whose proof takes longer than its check may is no check that got
/// no answer: it goes.
#[test]
fn a_long_proof_ends_no_shield() {
    use crate::platform::shielded::move_progress;
    let w = world(World::new());
    w.net.fund(w.address(0), 5 * DASH);
    *w.f.s.platform.move_checks.limit.lock().unwrap() = Some(Duration::from_secs(6));
    *w.net.proves_for.lock().unwrap() = Some(Duration::from_secs(7));
    let (wallet, grant) = (w.f.wallet, w.f.grant(100 * DASH));
    let moved = w.call(move |net, s, w, id| async move {
        let ask = (credits(DASH), own());
        let call = shield(&*net, &s, &w, id, ask, &grant);
        let call = move_progress::limited(&s, call);
        move_progress::report_credits(&s, wallet, Some(7), call, |_| {
            crate::MoveProgressStatus::Done
        })
        .await
    });
    assert_eq!(moved.unwrap().state, PlatformActivityState::Done);
}

/// A real proof blocks its thread. The clock of its check is looked at where the
/// app waits for the call, a runtime of its own (`tauri::async_runtime`): not
/// even with every thread of the engine busy does such a proof count as the app
/// standing still.
#[test]
fn a_proof_that_blocks_its_thread_ends_no_shield() {
    use crate::platform::shielded::move_progress;
    let w = world(World::new());
    w.net.fund(w.address(0), 5 * DASH);
    *w.f.s.platform.move_checks.limit.lock().unwrap() = Some(Duration::from_secs(6));
    *w.net.proves_for.lock().unwrap() = Some(Duration::from_secs(7));
    w.net.proof_blocks.store(true, Ordering::SeqCst);
    let (s, net, wallet) = (Arc::clone(&w.f.s), Arc::clone(&w.net), w.f.wallet);
    let grant = w.f.grant(100 * DASH);
    let app = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let call = app.spawn(async move {
        let dp = s.dashpay(wallet);
        let call = dp.on_wallet(move |s, _, w| async move {
            shield(&*net, &s, &w, wallet, (credits(DASH), own()), &grant).await
        });
        let call = move_progress::limited(&s, call);
        move_progress::report_credits(&s, wallet, Some(7), call, |_| {
            crate::MoveProgressStatus::Done
        })
        .await
    });
    let until = std::time::Instant::now() + Duration::from_secs(30);
    while !w.f.s.platform.move_checks.proves(wallet, 7) {
        assert!(std::time::Instant::now() < until, "the proof began");
        std::thread::sleep(Duration::from_millis(5));
    }
    for _ in 0..w.f.s.rt.metrics().num_workers() {
        (w.f.s.rt).spawn(async { std::thread::sleep(Duration::from_secs(6)) });
    }
    let moved = app.block_on(call).unwrap();
    assert_eq!(moved.unwrap().state, PlatformActivityState::Done);
}

/// A shield as the facade runs it, its progress named 7.
fn shielding(
    w: &World,
    grant: String,
) -> tokio::task::JoinHandle<Result<PlatformShieldOutcome, CreditsError>> {
    use crate::platform::shielded::move_progress;
    let (net, s, wallet) = (Arc::clone(&w.net), Arc::clone(&w.f.s), w.f.wallet);
    w.f.s.rt.spawn(async move {
        let dp = s.dashpay(wallet);
        let call = dp.on_wallet(move |s, _, w| async move {
            shield(&*net, &s, &w, wallet, (credits(DASH), own()), &grant).await
        });
        move_progress::report_credits(&s, wallet, Some(7), call, |_| {
            crate::MoveProgressStatus::Done
        })
        .await
    })
}

/// A shield goes from its check to Platform with no stage between: the host
/// still hears when its Cancel ends.
#[test]
fn the_host_hears_when_a_shield_can_be_cancelled_no_more() {
    use crate::{MoveProgressStatus as Status, MoveStage};
    let w = world(World::new());
    w.net.fund(w.address(0), 5 * DASH);
    let call = shielding(&w, w.f.grant(100 * DASH));
    w.f.engine.block_on(call).unwrap().unwrap();
    let told: Vec<_> = (w.f.events.0.lock().unwrap().iter())
        .filter_map(|event| match event {
            crate::EngineEvent::MoveProgress {
                stage,
                status,
                can_cancel,
                ..
            } => Some((*stage, status.clone(), *can_cancel)),
            _ => None,
        })
        .collect();
    let check = MoveStage::CheckTransfer;
    assert_eq!(
        told,
        [
            (check, Status::Running, true),
            (check, Status::Running, false),
            (check, Status::Done, false),
        ]
    );
}

/// A cancelled move that Platform keeps waiting holds up no other of the
/// wallet, and what it was waiting for signs nothing later.
#[test]
fn a_cancelled_shield_lets_go_of_the_wallet() {
    let w = world(World::new());
    w.net.fund(w.address(0), 5 * DASH);
    w.net.block_read.store(true, Ordering::SeqCst);
    let (wallet, grant) = (w.f.wallet, w.f.grant(100 * DASH));
    let call = shielding(&w, grant.clone());
    w.f.engine.block_on(async {
        w.net.read_entered.notified().await;
        assert!(w.f.s.dashpay(wallet).cancel_move_check(7).unwrap());
        let ended = call.await.unwrap();
        assert_eq!(ended.unwrap_err().code(), "platform.cancelled");
        let lock = wallet_lock(wallet);
        let next = tokio::time::timeout(Duration::from_secs(20), lock.lock()).await;
        assert!(next.is_ok(), "the wallet's next move goes ahead");
    });
    assert!(w.net.sent().is_empty() && w.moves().is_empty());
    assert!(w.f.unused(&grant));
}

/// The app stood still while this device worked on a shield's proof. The time
/// of the proof is not the check's, that pause is: the finished proof is not
/// signed, and the approval stays unused.
#[test]
fn a_shield_whose_app_stood_still_in_its_proof_signs_nothing() {
    use crate::platform::shielded::move_progress;
    let w = world(World::new());
    w.net.fund(w.address(0), 5 * DASH);
    *w.net.proves_for.lock().unwrap() = Some(Duration::from_millis(900));
    let (wallet, grant) = (w.f.wallet, w.f.grant(100 * DASH));
    let (net, s, asked) = (Arc::clone(&w.net), Arc::clone(&w.f.s), grant.clone());
    let call = w.f.s.rt.spawn(async move {
        let dp = s.dashpay(wallet);
        let call = dp.on_wallet(move |s, _, w| async move {
            shield(&*net, &s, &w, wallet, (credits(DASH), own()), &asked).await
        });
        let call = move_progress::limited(&s, call);
        move_progress::report_credits(&s, wallet, Some(7), call, |_| {
            crate::MoveProgressStatus::Done
        })
        .await
    });
    let checks = &w.f.s.platform.move_checks;
    let until = std::time::Instant::now() + Duration::from_secs(30);
    while !checks.proves(wallet, 7) {
        assert!(std::time::Instant::now() < until, "the proof began");
        std::thread::sleep(Duration::from_millis(5));
    }
    checks.stood_still(wallet, 7, Duration::from_secs(65));
    let ended = w.f.engine.block_on(call).unwrap();
    assert_eq!(ended.unwrap_err().code(), "platform.cancelled");
    assert!(w.net.sent().is_empty() && w.moves().is_empty());
    assert!(w.f.unused(&grant));
}

/// #643: a move to Shielded is quoted on one read more when the first is behind a done
/// move, and on none when both are.
#[test]
fn the_shield_quote_refuses_a_second_read_behind_a_done_move() {
    let (w, a) = moved_before();
    w.net.lag(a, true);
    assert_eq!(
        w.shield_quote(WithdrawAmount::All).unwrap_err().code(),
        "platform.unavailable"
    );
    (w.net.after_reads.lock().unwrap()).push_back(Box::new(move |net| net.lag(a, false)));
    w.shield_quote(WithdrawAmount::All).unwrap();
}
