//! Repair's "Resolve stuck funding" of a step whose own asset lock the
//! wallet recorded as a payment that never settled
//! (`platform/lease/repair.rs`, "The lock the wallet recorded"): the first
//! Resolve abandons that payment and signs nothing, and once the rescan
//! gives its coins back, the next one sends them to the wallet.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::task::Poll;
use std::time::Duration;

use dashcore::{OutPoint, Transaction, Txid};
use dw_vault::{Credential, GrantPurpose};
use platform_wallet::key_wallet_manager::WalletInterface;

use super::own_spend_disk_tests::{
    Accept, COIN, FUNDED_AT, TIP, assert_funding_refused, chain_lock, eventually, foreign,
    fresh_address, header_chain, own_scripts, send, spendable, start_spv, wait_stored,
    wallet_funded_unmined,
};
use super::{block_with, mempool, mined};
use crate::platform::lease::{FlowOutcome, FundingKey, StoredLock, StuckFundingRefusal};
use crate::platform::{DispatchState, FlowKind};
use crate::send::{CoinSource, SendFailure};
use crate::session::NetworkSession;
use crate::{Engine, EngineError, WalletId};

#[path = "never_sent_lock_tests.rs"]
mod never_sent;
#[path = "overtaken_older_coins_tests.rs"]
mod older_coins;
#[path = "taken_back_lock_tests.rs"]
mod taken_back_lock_tests;

/// A registration's funding step whose call signed `lock` and failed: its
/// marker stands, and the wallet tracks `lock` as `Broadcast` with no
/// proof. Returns the step.
fn stuck_on(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    lock: &Transaction,
) -> String {
    use dw_appdb::{SqlValue, TableRows};
    let w = id.to_string();
    let draft = engine
        .block_on(session.appdb_op(move |db| {
            let text = |t: &str| SqlValue::Text(t.to_owned());
            let columns = [
                "wallet_id",
                "identity_index",
                "label",
                "funding",
                "phase",
                "created_at",
                "updated_at",
            ];
            db.import_wallet_rows(
                &w,
                &[TableRows {
                    table: "dp_registration".into(),
                    columns: columns.map(String::from).to_vec(),
                    rows: vec![vec![
                        text(&w),
                        SqlValue::Integer(0),
                        text("alice"),
                        text("{}"),
                        text("draft"),
                        SqlValue::Integer(1),
                        SqlValue::Integer(1),
                    ]],
                }],
            )?;
            Ok(db.registration_identity_indices(&w)?[0].0)
        }))
        .unwrap();
    let step = format!("registration/{draft}/funding");
    signed_by(
        engine,
        session,
        id,
        lock,
        (
            &step,
            FlowKind::Registration,
            platform_wallet::AssetLockFundingType::IdentityRegistration,
        ),
    );
    let row = platform_wallet::TrackedAssetLock {
        operation_id: None,
        shielded_recipient: None,
        out_point: OutPoint::new(lock.txid(), 0),
        transaction: lock.clone(),
        account_index: 0,
        funding_type: platform_wallet::AssetLockFundingType::IdentityRegistration,
        identity_index: 0,
        amount: lock.output[0].value,
        status: platform_wallet::AssetLockStatus::Broadcast,
        proof: None,
    };
    let s = Arc::clone(session);
    (engine.block_on(session.on_runtime(async move {
        let w = s.wallet(&id).await?;
        w.state_mut()
            .await
            .tracked_asset_locks
            .insert(row.out_point, row);
        Ok(())
    })))
    .unwrap();
    refresh(engine, session, id);
    step
}

/// A call of funding `step`, of `flow`, signed `lock` and failed.
fn signed_by(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    lock: &Transaction,
    (step, flow, funding_type): (&str, FlowKind, platform_wallet::AssetLockFundingType),
) {
    let credential = match session.vault.lock_state() {
        dw_vault::LockState::Unencrypted => Credential::None,
        _ => Credential::Passphrase(older_coins::PASS),
    };
    let grant = (session.vault())
        .authorize(
            GrantPurpose::PlatformOp {
                max_duffs: 10_000_000,
                max_credits: 0,
            },
            Some(&id.0),
            credential,
        )
        .unwrap()
        .id;
    let lease = (engine.block_on(session.begin_lease(id, flow, &[grant]))).unwrap();
    let fence = engine.block_on(session.coin_fence(id)).unwrap();
    let key = FundingKey {
        funding_type,
        identity_index: 0,
        account: 0,
    };
    let permit = engine
        .block_on(session.funding_call_permit(
            &lease,
            "create_funded_asset_lock_proof",
            1_000_000,
            step.to_owned(),
            key,
            fence,
        ))
        .unwrap();
    let sighash = [0x42; 32];
    permit.note_signed(sighash);
    session.leases.record_signed_locks(
        id,
        &[StoredLock {
            txid: lock.txid(),
            inputs: lock.input.iter().map(|i| i.previous_output).collect(),
            sighashes: Some(vec![sighash]),
            built: true,
        }],
    );
    assert_eq!(permit.finish(false), FlowOutcome::MaybeSent);
}

fn refresh(engine: &Engine, session: &Arc<NetworkSession>, id: WalletId) {
    let leases = Arc::clone(&session.leases);
    let refreshed = session.on_runtime(async move { Ok(leases.refresh_funding(id).await) });
    assert!(engine.block_on(refreshed).unwrap());
}

fn status(session: &NetworkSession, id: WalletId, step: &str) -> Option<DispatchState> {
    session.leases.funding_status(id, step)
}

/// The wallet's change of `tx`, duffs.
fn change(engine: &Engine, session: &Arc<NetworkSession>, id: WalletId, tx: &Transaction) -> u64 {
    let own = own_scripts(engine, session, id);
    (tx.output.iter())
        .filter(|o| own.contains(&o.script_pubkey))
        .map(|o| o.value)
        .sum()
}

/// A wallet whose stuck registration funding's lock, A's payment, the
/// wallet recorded unsettled, with SPV started. Returns the step, the lock,
/// A and A's payment, not mined yet.
fn recorded_stuck_lock() -> (
    tempfile::TempDir,
    Engine,
    Arc<NetworkSession>,
    WalletId,
    String,
    Transaction,
    OutPoint,
    Transaction,
) {
    let (dir, engine, session, id, paid) = wallet_funded_unmined();
    let a = OutPoint::new(paid.txid(), 0);
    let lock = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![a]),
        COIN / 2,
        false,
    );
    mempool(&engine, &session, id, &lock);
    wait_stored(&session, id, &[lock.txid()]);
    start_spv(&engine, &session);
    let step = stuck_on(&engine, &session, id, &lock);
    assert!(
        matches!(
            status(&session, id, &step),
            Some(DispatchState::MaybeSent | DispatchState::WillBeSent)
        ),
        "{:?}",
        status(&session, id, &step)
    );
    (dir, engine, session, id, step, lock, a, paid)
}

/// Resolve, as Tools ▸ Repair runs it: its self-spend, if it builds one,
/// handed to the test instead of the network.
fn resolve(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    step: &str,
) -> Result<Transaction, EngineError> {
    let draft = engine.block_on(session.stuck_funding_draft_as(id, step, true))?;
    let seen = Arc::new(Accept::default());
    *draft.broadcaster.lock().unwrap() = Some(seen.clone());
    let grant = (session.vault())
        .authorize(
            GrantPurpose::Spend { max_duffs: 100_000 },
            Some(&id.0),
            Credential::None,
        )
        .unwrap()
        .id;
    engine.block_on(session.send_self_spend(&draft, step, grant))?;
    let tx = seen.0.lock().unwrap().pop().expect("broadcast");
    Ok(tx)
}

fn phase_one(engine: &Engine, session: &Arc<NetworkSession>, id: WalletId, step: &str, lock: Txid) {
    match resolve(engine, session, id, step) {
        Err(EngineError::StuckFunding(StuckFundingRefusal::LockAbandoned(t))) => {
            assert_eq!(t, lock)
        }
        other => panic!("not phase 1: {other:?}"),
    }
}

fn stopped(session: &NetworkSession, engine: &Engine, txid: Txid) -> bool {
    let _ = engine;
    crate::tx_actions::rebroadcast_stop_asked(session, txid)
}

/// The pinned dash-spv keeps no stop (`tx_actions::stop_rebroadcast`), so
/// the asks recorded so far stand for what a restarted SPV no longer holds.
fn spv_forgot_its_stops(session: &NetworkSession) {
    session.hub.stopped_rebroadcasts.lock().unwrap().clear();
}

/// The rescan the abandon scheduled reaches the tip, finding A's payment
/// `paid` mined on its way: the holds go.
fn rescan_back(engine: &Engine, session: &Arc<NetworkSession>, id: WalletId, paid: &Transaction) {
    for height in FUNDED_AT..=TIP {
        let txs = if height == FUNDED_AT + 1 {
            vec![paid.clone()]
        } else {
            vec![foreign()]
        };
        mined(engine, session, id, height, txs);
    }
    assert!(session.hub.rescan_held(&id).is_empty(), "still held");
}

/// What Repair waits for before it reads anything.
fn waits(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    step: &str,
) -> Result<(), EngineError> {
    let (s, step) = (Arc::clone(session), step.to_owned());
    let waited = async move { s.lock_is_out_of_the_client(id, &step).await.map(drop) };
    engine.block_on(session.on_runtime(waited))
}

/// Each SPV client that runs finds a peer `after` it has none, until this is dropped.
struct Peers(tokio::task::JoinHandle<()>);

impl Drop for Peers {
    fn drop(&mut self) {
        self.0.abort();
    }
}

fn peers(session: &Arc<NetworkSession>, after: Duration) -> Peers {
    let weak = Arc::downgrade(session);
    Peers(session.rt.spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(5)).await;
            let Some(session) = weak.upgrade() else {
                return;
            };
            // The run of a client that has none.
            let without = || {
                let none = session.hub.tracker().snapshot().connected_peers == 0;
                let manager = session.manager().ok()?;
                let spv = manager.spv();
                (none && spv.is_started()).then(|| spv.run_session())
            };
            let Some(run) = without() else {
                continue;
            };
            tokio::time::sleep(after).await;
            if without() == Some(run) {
                let peer = "127.0.0.1:9".parse().unwrap();
                (session.hub.tracker())
                    .on_network_event(&dash_spv::network::NetworkEvent::PeerConnected(peer));
            }
        }
    }))
}

/// However often Repair is pressed, the client that may still send the stopped lock is
/// replaced once, and once more where the lock was resumed since.
#[test]
fn a_stopped_lock_has_the_client_replaced_once() {
    let (_dir, engine, session, id, step, lock, _a, _paid) = recorded_stuck_lock();
    let run = || session.manager().unwrap().spv().run_session();
    let _peers = peers(&session, Duration::ZERO);
    let before = run();
    phase_one(&engine, &session, id, &step, lock.txid());
    for _ in 0..10 {
        waits(&engine, &session, id, &step).unwrap();
        assert_eq!(run(), before + 1);
    }
    session.hand_over.may_get([&lock.txid()], run());
    for _ in 0..10 {
        waits(&engine, &session, id, &step).unwrap();
        assert_eq!(run(), before + 2);
    }
}

/// The steps don't read as Repair begins, and would right after: it prepares nothing and has
/// no client replaced. The next press does both.
#[test]
fn a_failed_first_read_prepares_nothing() {
    let (_dir, engine, session, id, step, lock, _a, paid) = recorded_stuck_lock();
    let run = || session.manager().unwrap().spv().run_session();
    let _peers = peers(&session, Duration::ZERO);
    phase_one(&engine, &session, id, &step, lock.txid());
    rescan_back(&engine, &session, id, &paid);
    let before = run();
    (session.leases.test_rows_unread).store(true, std::sync::atomic::Ordering::SeqCst);
    let grant = String::new();
    let refused = engine.block_on(session.resolve_stuck_funding(id, step.clone(), grant));
    assert!(
        matches!(
            refused,
            Err(EngineError::StuckFunding(StuckFundingRefusal::RowsUnknown))
        ),
        "{refused:?}"
    );
    assert_eq!(run(), before);
    waits(&engine, &session, id, &step).unwrap();
    assert_eq!(run(), before + 1);
    let back = resolve(&engine, &session, id, &step).unwrap();
    let spends = |tx: &Transaction| -> BTreeSet<OutPoint> {
        tx.input.iter().map(|i| i.previous_output).collect()
    };
    assert!(!spends(&back).is_disjoint(&spends(&lock)));
}

/// A step with two stopped locks, an older one and one the client got since: it is
/// replaced once for both.
#[test]
fn two_stopped_locks_have_the_client_replaced_once() {
    let (_dir, engine, session, id, step, lock, _a, _paid) = recorded_stuck_lock();
    let run = || session.manager().unwrap().spv().run_session();
    let _peers = peers(&session, Duration::ZERO);
    let before = run();
    phase_one(&engine, &session, id, &step, lock.txid());
    let mut other = lock.clone();
    other.lock_time += 1;
    let mark = format!("{}{}", crate::tx_actions::ABANDONED_PREFIX, other.txid());
    let bytes = Some(dashcore::consensus::encode::serialize_hex(&other));
    (engine.block_on(session.write_marks(id, vec![(mark, bytes)]))).unwrap();
    let funding_type = platform_wallet::AssetLockFundingType::IdentityRegistration;
    track(&engine, &session, id, &other, funding_type);
    refresh(&engine, &session, id);
    let own = session.leases.check_stuck_funding_for_repair(id, &step);
    assert_eq!(own.unwrap().locks.len(), 2, "both are the step's");
    (session.hub.history).with_wallet(id, |h| {
        let mut entry = h.txs[&lock.txid()].clone();
        entry.tx = other.clone();
        h.txs.insert(other.txid(), entry);
    });
    waits(&engine, &session, id, &step).unwrap();
    assert_eq!(run(), before + 1);
    session.hand_over.may_get([&other.txid()], run());
    for _ in 0..10 {
        waits(&engine, &session, id, &step).unwrap();
        assert_eq!(run(), before + 2);
    }
}

/// The client could not be replaced and runs on: the next Repair asks again.
#[test]
fn a_replacement_that_failed_is_asked_for_again() {
    let (_dir, engine, session, id, step, lock, _a, _paid) = recorded_stuck_lock();
    let run = || session.manager().unwrap().spv().run_session();
    let _peers = peers(&session, Duration::ZERO);
    let before = run();
    let fails = &session.hand_over.rebuild_fails;
    fails.store(true, std::sync::atomic::Ordering::SeqCst);
    phase_one(&engine, &session, id, &step, lock.txid());
    eventually("the replacement failed", || {
        !fails.load(std::sync::atomic::Ordering::SeqCst)
    });
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(run(), before);
    waits(&engine, &session, id, &step).unwrap();
    assert_eq!(run(), before + 1);
}

/// What could hand a stopped lock over later: the catch-up and a resume pass it by, and
/// the client of the next start has never had it.
#[test]
fn a_stopped_lock_is_handed_to_no_later_client() {
    let (_dir, engine, session, id, step, lock, _a, _paid) = recorded_stuck_lock();
    let lock = lock.txid();
    let first = peers(&session, Duration::ZERO);
    phase_one(&engine, &session, id, &step, lock);
    waits(&engine, &session, id, &step).unwrap();
    let noted = session.hand_over.may_have_run(&lock);
    let s = Arc::clone(&session);
    let resumed = session.on_runtime(async move {
        let wallet = s.wallet(&id).await?;
        let gate = s.asset_lock_resume_gate(&wallet, lock).await?;
        Ok(gate.is_some())
    });
    assert!(!engine.block_on(resumed).unwrap());
    assert_eq!(session.hand_over.may_have_run(&lock), noted);

    drop(first);
    let session = super::reopen(&engine, session);
    refresh(&engine, &session, id);
    start_spv(&engine, &session);
    assert_eq!(session.hand_over.may_have_run(&lock), None);
    let run = || session.manager().unwrap().spv().run_session();
    let started = run();
    waits(&engine, &session, id, &step).unwrap();
    assert_eq!(run(), started);
}

/// The lock confirms while Repair waits for a peer: nothing is sent back.
#[test]
fn a_lock_that_confirms_while_repair_waits_is_not_sent_back() {
    let (_dir, engine, session, id, step, lock, _a, paid) = recorded_stuck_lock();
    phase_one(&engine, &session, id, &step, lock.txid());
    rescan_back(&engine, &session, id, &paid);
    let grant = (session.vault())
        .authorize(
            GrantPurpose::Spend { max_duffs: 100_000 },
            Some(&id.0),
            Credential::None,
        )
        .unwrap()
        .id;
    let (s, of) = (Arc::clone(&session), step.clone());
    let repair = (session.rt).spawn(async move { s.resolve_stuck_funding(id, of, grant).await });
    std::thread::sleep(Duration::from_secs(1));
    assert!(!repair.is_finished(), "it waits");
    let block = block_with(vec![lock.clone()]);
    mined(&engine, &session, id, TIP + 1, vec![lock]);
    chain_lock(&engine, &session, id, TIP + 1, block.block_hash());
    refresh(&engine, &session, id);
    let _peers = peers(&session, Duration::ZERO);
    let said = engine.block_on(repair).unwrap();
    assert!(
        matches!(said, Err(EngineError::StuckFunding(_))),
        "{said:?}"
    );
    assert!(session.leases.call_step(id, &step).self_spends.is_empty());
}

/// While the new client has no peer Repair waits, holds no coins and signs nothing.
#[test]
fn repair_waits_for_a_peer_of_the_new_client() {
    let (_dir, engine, session, id, step, lock, _a, _paid) = recorded_stuck_lock();
    phase_one(&engine, &session, id, &step, lock.txid());
    let late = Duration::from_secs(4);
    let _peers = peers(&session, late);
    let (began, s, of) = (
        std::time::Instant::now(),
        Arc::clone(&session),
        step.clone(),
    );
    let waiting =
        (session.rt).spawn(async move { s.lock_is_out_of_the_client(id, &of).await.map(drop) });
    std::thread::sleep(Duration::from_secs(1));
    assert!(!waiting.is_finished());
    let fence =
        async { tokio::time::timeout(Duration::from_secs(1), session.coin_fence(id)).await };
    drop(engine.block_on(fence).expect("its coins are free"));
    engine.block_on(waiting).unwrap().unwrap();
    assert!(began.elapsed() >= late);
    assert!(session.leases.call_step(id, &step).self_spends.is_empty());
}

/// No peer comes: the answer is that there is no connection, and nothing is signed.
#[test]
fn repair_without_a_peer_says_so() {
    let (_dir, engine, session, id, step, lock, _a, _paid) = recorded_stuck_lock();
    phase_one(&engine, &session, id, &step, lock.txid());
    let grant = (session.vault())
        .authorize(
            GrantPurpose::Spend { max_duffs: 100_000 },
            Some(&id.0),
            Credential::None,
        )
        .unwrap()
        .id;
    let refused = engine.block_on(session.resolve_stuck_funding(id, step.clone(), grant));
    assert!(
        matches!(refused, Err(EngineError::Send(SendFailure::NoPeers))),
        "{refused:?}"
    );
    assert!(session.leases.call_step(id, &step).self_spends.is_empty());
}

/// Whoever pressed Repair is gone: the wait ends and holds up no other payment.
#[test]
fn a_repair_nobody_waits_for_holds_up_nothing() {
    let (_dir, engine, session, id, step, lock, _a, _paid) = recorded_stuck_lock();
    phase_one(&engine, &session, id, &step, lock.txid());
    let s = Arc::clone(&session);
    let repair =
        (session.rt).spawn(async move { s.resolve_stuck_funding(id, step, "none".into()).await });
    let waits = || session.hand_over.one.try_lock().is_err();
    eventually("it waits", waits);
    repair.abort();
    std::thread::sleep(Duration::from_secs(1));
    assert!(!waits(), "it goes on");
}

/// The app closes meanwhile: the wait ends at once.
#[test]
fn closing_the_app_ends_repairs_wait_for_a_peer() {
    let (_dir, engine, session, id, step, lock, _a, _paid) = recorded_stuck_lock();
    phase_one(&engine, &session, id, &step, lock.txid());
    let (s, of) = (Arc::clone(&session), step.clone());
    let waiting =
        (session.rt).spawn(async move { s.lock_is_out_of_the_client(id, &of).await.map(drop) });
    std::thread::sleep(Duration::from_secs(1));
    let began = std::time::Instant::now();
    drop(session);
    engine.block_on(engine.shutdown()).unwrap();
    assert!(engine.block_on(waiting).unwrap().is_err());
    assert!(began.elapsed() < Duration::from_secs(15));
}

/// Another payment in the way of Repair: it is named as one to abandon while it is
/// in no block, not locked, and Activity offers that.
#[test]
fn repair_names_a_payment_to_abandon_only_where_activity_offers_it() {
    let (_dir, engine, session, id, step, lock, _, paid) = recorded_stuck_lock();
    let spv = || session.manager().unwrap().spv_arc();
    let run = spv().run_session();
    phase_one(&engine, &session, id, &step, lock.txid());
    eventually("a new client runs", || {
        spv().run_session() > run && spv().is_started()
    });
    rescan_back(&engine, &session, id, &paid);
    let own = own_scripts(&engine, &session, id);
    let coin = (0..paid.output.len() as u32)
        .map(|vout| OutPoint::new(paid.txid(), vout))
        .find(|coin| !lock.input.iter().any(|i| i.previous_output == *coin))
        .unwrap();
    let from = CoinSource::Outpoints(vec![coin]);
    let other = send(&engine, &session, id, from, COIN / 2, false);
    mempool(&engine, &session, id, &other);
    wait_stored(&session, id, &[other.txid()]);
    let blocked = || match engine.block_on(session.stuck_funding_draft(id, &step)) {
        Err(EngineError::StuckFunding(refusal)) => refusal,
        other => panic!("{:?}", other.map(drop)),
    };
    let to_abandon = StuckFundingRefusal::SpendAbandonable(other.txid());
    let to_wait_for = StuckFundingRefusal::SpendUnsettled(other.txid());
    assert_eq!(blocked(), to_abandon);

    // A lock that may still go out spends from it: its Abandon is refused.
    let script = own.iter().next().unwrap().clone();
    let change = super::own_spend_disk_tests::change_of(&other, &own);
    let pending = super::spend_of(change, vec![(script, COIN / 4)]);
    let top_up = platform_wallet::AssetLockFundingType::IdentityTopUp;
    track(&engine, &session, id, &pending, top_up);
    assert_eq!(blocked(), to_wait_for);
    let s = Arc::clone(&session);
    let untracked = session.on_runtime(async move {
        let wallet = s.wallet(&id).await?;
        let mut state = wallet.state_mut().await;
        (state.tracked_asset_locks).retain(|at, _| at.txid != pending.txid());
        Ok(())
    });
    engine.block_on(untracked).unwrap();
    assert_eq!(blocked(), to_abandon);

    super::instant_lock(&engine, &session, id, &other);
    assert_eq!(blocked(), to_wait_for);
}

/// Phase 1: Resolve abandons the lock the wallet recorded, refused
/// `LockAbandoned`. The lock's rebroadcast stops, its coin is neither
/// counted nor offered while it waits for the rescan, nothing is signed,
/// and Activity still refuses an Abandon of the lock.
#[test]
fn resolve_abandons_the_recorded_lock_and_signs_nothing() {
    let (_dir, engine, session, id, step, lock, a, _paid) = recorded_stuck_lock();
    assert_funding_refused(&engine, &session, id, lock.txid());
    let before = super::balances(&session, id);
    // The listing says that Resolve will abandon it, and abandons nothing.
    let listed = || match engine.block_on(session.stuck_funding_draft(id, &step)) {
        Err(EngineError::StuckFunding(refusal)) => refusal,
        other => panic!("{:?}", other.map(drop)),
    };
    let own = StuckFundingRefusal::OwnLockUnconfirmed(lock.txid());
    assert_eq!([listed(), listed()], [own, own]);
    assert!(
        !(session.hub.history.get(&id, &lock.txid()))
            .unwrap()
            .is_abandoned()
    );

    phase_one(&engine, &session, id, &step, lock.txid());
    assert_eq!(listed(), StuckFundingRefusal::LockAbandoned(lock.txid()));
    assert!(
        (session.hub.history.get(&id, &lock.txid())).is_some_and(|e| e.is_abandoned()),
        "the lock is abandoned"
    );
    assert!(stopped(&session, &engine, lock.txid()), "not stopped");
    assert_eq!(session.hub.rescan_held(&id), BTreeSet::from([a]));
    assert!(!spendable(&engine, &session, id, a), "A is offered");
    assert_eq!(
        super::balances(&session, id).total,
        before.total - change(&engine, &session, id, &lock),
        "A is counted, or the lock's change"
    );
    assert!(
        session.leases.call_step(id, &step).self_spends.is_empty(),
        "a self-spend was recorded"
    );
    assert!(
        matches!(
            status(&session, id, &step),
            Some(DispatchState::MaybeSent | DispatchState::WillBeSent)
        ),
        "the step moved"
    );
    // Before the rescan, Resolve again builds nothing.
    phase_one(&engine, &session, id, &step, lock.txid());
}

#[test]
fn reopening_during_repair_keeps_unrelated_funding_available() {
    use platform_wallet::changeset::{
        AssetLockChangeSet, PlatformWalletChangeSet, PlatformWalletPersistence,
    };

    let (_dir, engine, session, id, step, lock, a, _paid) = recorded_stuck_lock();
    let outpoint = OutPoint::new(lock.txid(), 0);
    let wallet = engine.block_on(session.wallet(&id)).unwrap();
    let tracked = engine.block_on(wallet.asset_locks().list_tracked_locks());
    let row = tracked
        .iter()
        .find(|row| row.out_point == outpoint)
        .unwrap();
    let mut changes = AssetLockChangeSet::default();
    changes.asset_locks.insert(outpoint, row.into());
    let persister = session.live().unwrap().persister;
    persister
        .store(
            id.0,
            PlatformWalletChangeSet {
                asset_locks: Some(changes),
                ..Default::default()
            },
        )
        .unwrap();
    persister.flush(id.0).unwrap();
    drop(persister);
    drop(wallet);
    phase_one(&engine, &session, id, &step, lock.txid());

    let session = super::reopen(&engine, session);
    assert!(engine.block_on(session.abandon_marked(id, lock.txid())));
    let wallet = engine.block_on(session.wallet(&id)).unwrap();
    assert!(
        engine
            .block_on(wallet.asset_locks().list_tracked_locks())
            .iter()
            .any(|row| row.out_point == outpoint)
    );
    super::own_spend_disk_tests::start_offline_spv(&engine, &session);
    refresh(&engine, &session, id);
    super::own_spend_disk_tests::eventually("an unrelated funding step is available", || {
        session
            .leases
            .funding_block(id, "topup/0-1/funding")
            .is_none()
    });
    assert!(session.leases.funding_block(id, &step).is_some());
    assert!(!spendable(&engine, &session, id, a));
}

#[test]
fn an_unrelated_abandon_can_finish_during_an_asset_lock_proof_wait() {
    let (_dir, engine, session, id, _step, lock, _a, paid) = recorded_stuck_lock();
    let payment = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![OutPoint::new(paid.txid(), 1)]),
        COIN / 2,
        false,
    );
    mempool(&engine, &session, id, &payment);
    wait_stored(&session, id, &[payment.txid()]);
    let s = Arc::clone(&session);
    engine
        .block_on(session.on_runtime(async move {
            let wallet = s.wallet(&id).await?;
            let _proof_wait = (s.asset_lock_resume_gate(&wallet, lock.txid()).await?).unwrap();
            tokio::time::timeout(
                std::time::Duration::from_secs(5),
                s.abandon_transaction(id, payment.txid()),
            )
            .await
            .expect("an unrelated Abandon is blocked by the asset-lock proof wait")?;
            assert!(s.abandon_marked(id, payment.txid()).await);
            Ok(())
        }))
        .unwrap();
}

/// Phase 2: once the rescan gives A back, Resolve's self-spend spends it;
/// once that is ChainLocked the step reads not sent.
#[test]
fn resolve_after_the_rescan_sends_the_locks_coins_back() {
    let (_dir, engine, session, id, step, lock, a, paid) = recorded_stuck_lock();
    phase_one(&engine, &session, id, &step, lock.txid());
    rescan_back(&engine, &session, id, &paid);

    let spend = resolve(&engine, &session, id, &step).unwrap();
    assert!(
        spend.input.iter().any(|i| i.previous_output == a),
        "{spend:?}"
    );
    assert!(!spendable(&engine, &session, id, a), "A is offered");

    let block = block_with(vec![spend.clone()]);
    mined(&engine, &session, id, TIP + 1, vec![spend.clone()]);
    chain_lock(&engine, &session, id, TIP + 1, block.block_hash());
    refresh(&engine, &session, id);
    assert_eq!(status(&session, id, &step), Some(DispatchState::NotSent));
    let closed = resolve(&engine, &session, id, &step);
    assert!(
        matches!(
            closed,
            Err(EngineError::StuckFunding(StuckFundingRefusal::NotStuck(
                Some(DispatchState::NotSent)
            )))
        ),
        "{closed:?}"
    );
}

/// A move whose own payment was stopped may still go through, so no other of
/// its kind is let through in its place: not right after the stop, nor once
/// its coins are back for Repair, which nothing else may spend, nor after a
/// restart and any time, which would show that one the wallet never saw was
/// not sent. Repair's payment of the coins to the wallet is what ends it, as
/// only one of the two can confirm.
#[test]
fn a_stopped_move_is_not_made_again_while_its_payment_may_go_through() {
    use crate::platform::{platform_fund, shielded_pool};
    use platform_wallet::AssetLockFundingType as T;
    for (step, flow, funding_type) in [
        (
            "paddr/0/funding",
            FlowKind::PlatformAddressFund,
            T::AssetLockAddressTopUp,
        ),
        (
            "shield/0/funding",
            FlowKind::Shield,
            T::AssetLockShieldedAddressTopUp,
        ),
    ] {
        let (_dir, engine, session, id, paid) = wallet_funded_unmined();
        let a = OutPoint::new(paid.txid(), 0);
        let lock = send(
            &engine,
            &session,
            id,
            CoinSource::Outpoints(vec![a]),
            COIN / 2,
            false,
        );
        mempool(&engine, &session, id, &lock);
        wait_stored(&session, id, &[lock.txid()]);
        start_spv(&engine, &session);
        signed_by(&engine, &session, id, &lock, (step, flow, funding_type));
        refresh(&engine, &session, id);
        let refused = |session: &NetworkSession, when: &str| {
            let next = match flow {
                FlowKind::Shield => shielded_pool::next_step(session, id),
                _ => platform_fund::next_step(session, id),
            };
            let code = next.map_err(|e| e.code());
            assert_eq!(code, Err("platform.broadcast_unknown"), "{step} {when}");
        };
        phase_one(&engine, &session, id, step, lock.txid());
        refused(&session, "right after the stop");
        rescan_back(&engine, &session, id, &paid);
        let repair = engine.block_on(session.stuck_funding_draft(id, step));
        assert!(repair.is_ok(), "Repair can send its coin back");
        assert!(!spendable(&engine, &session, id, a), "nothing else can");
        refused(&session, "with its coin back");

        let session = super::reopen(&engine, session);
        refresh(&engine, &session, id);
        let now = crate::events::unix_now();
        session.leases.set_release_at(id, step, now - 30 * 86_400);
        {
            let mut tracker = session.hub.tracker();
            tracker.set_tip_height(TIP);
            tracker.set_tip_time(TIP, Some(now));
        }
        engine.block_on(session.settle_unsent_fundings(id));
        refused(&session, "a month after a restart");
        assert!(!spendable(&engine, &session, id, a), "still Repair's");
    }
}

/// A lock an earlier session recorded, which only the history still holds, is
/// stopped like any other.
#[test]
fn a_recorded_lock_can_be_stopped_after_a_restart() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let a = OutPoint::new(paid.txid(), 0);
    let coins = CoinSource::Outpoints(vec![a]);
    let lock = send(&engine, &session, id, coins, COIN / 2, false);
    mempool(&engine, &session, id, &lock);
    wait_stored(&session, id, &[lock.txid()]);
    let step = "paddr/0/funding";
    let funding_type = platform_wallet::AssetLockFundingType::AssetLockAddressTopUp;
    let call = (step, FlowKind::PlatformAddressFund, funding_type);
    signed_by(&engine, &session, id, &lock, call);

    let session = super::reopen(&engine, session);
    refresh(&engine, &session, id);
    start_spv(&engine, &session);
    let listed = engine.block_on(session.stuck_funding_draft(id, step));
    assert!(
        matches!(
            &listed,
            Err(EngineError::StuckFunding(StuckFundingRefusal::OwnLockUnconfirmed(t)))
                if *t == lock.txid()
        ),
        "{:?}",
        listed.map(drop)
    );
    phase_one(&engine, &session, id, step, lock.txid());
    let stopped = session.hub.history.get(&id, &lock.txid());
    assert!(stopped.is_some_and(|e| e.is_abandoned()));
}

/// The stop asks for a grant of one duff, less than any fee: should the coins
/// be back already, nothing is sent, and the next Repair works.
#[test]
fn a_stop_that_comes_late_pays_nothing() {
    let (_dir, engine, session, id, step, lock, _a, paid) = recorded_stuck_lock();
    phase_one(&engine, &session, id, &step, lock.txid());
    rescan_back(&engine, &session, id, &paid);
    let _peers = peers(&session, Duration::ZERO);
    let grant = (session.vault())
        .authorize(
            GrantPurpose::Spend { max_duffs: 1 },
            Some(&id.0),
            Credential::None,
        )
        .unwrap()
        .id;
    let refused = engine.block_on(session.resolve_stuck_funding(id, step.clone(), grant));
    assert!(
        matches!(
            &refused,
            Err(EngineError::Send(SendFailure::GrantExceeded { .. }))
        ),
        "{refused:?}"
    );
    assert!(session.leases.call_step(id, &step).self_spends.is_empty());
    resolve(&engine, &session, id, &step).unwrap();
}

/// A resume of the lock between the phases: the catch-up resends it,
/// which lifts its stop (here SPV's restart: the pinned dash-spv keeps no
/// stop, [`spv_forgot_its_stops`]), and
/// the wallet sees it again unconfirmed. It stays abandoned and A is
/// counted once; the next Resolve stops its rebroadcast again rather than
/// wedging, and after the rescan sends A back.
#[test]
fn a_lock_resent_between_the_phases_is_stopped_again() {
    let (_dir, engine, session, id, step, lock, a, paid) = recorded_stuck_lock();
    phase_one(&engine, &session, id, &step, lock.txid());
    let abandoned = super::balances(&session, id).total;
    let first = peers(&session, Duration::ZERO);
    waits(&engine, &session, id, &step).unwrap();
    drop(first);

    let tx = lock.clone();
    super::deliver(&engine, &session, id, move |wm| {
        Box::pin(async move {
            wm.process_mempool_transaction(&tx, None).await;
        })
    });
    let manager = session.manager().unwrap();
    engine.block_on(async move { manager.spv().stop().await.unwrap() });
    start_spv(&engine, &session);
    spv_forgot_its_stops(&session);
    assert!(
        (session.hub.history.get(&id, &lock.txid())).is_some_and(|e| e.is_abandoned()),
        "the lock is no longer abandoned"
    );
    assert_eq!(super::balances(&session, id).total, abandoned);

    let run = || session.manager().unwrap().spv().run_session();
    let (resent, _peers) = (run(), peers(&session, Duration::ZERO));
    session.hand_over.may_get([&lock.txid()], resent);
    waits(&engine, &session, id, &step).unwrap();
    assert_eq!(run(), resent + 1, "the client that got it is gone");
    phase_one(&engine, &session, id, &step, lock.txid());
    assert_eq!(super::balances(&session, id).total, abandoned);
    assert_eq!(session.hub.rescan_held(&id), BTreeSet::from([a]));

    rescan_back(&engine, &session, id, &paid);
    let spend = resolve(&engine, &session, id, &step).unwrap();
    assert!(
        spend.input.iter().any(|i| i.previous_output == a),
        "{spend:?}"
    );
}

/// The abandoned lock confirms after phase 1 after all: no later Resolve
/// sends anything back. Mined, it waits for its ChainLock as any unsettled
/// spend (an abandon would refuse it); ChainLocked, the step is not stuck.
#[test]
fn a_lock_that_confirms_after_phase_one_is_never_sent_back() {
    let (_dir, engine, session, id, step, lock, _a, paid) = recorded_stuck_lock();
    phase_one(&engine, &session, id, &step, lock.txid());
    rescan_back(&engine, &session, id, &paid);
    let block = block_with(vec![lock.clone()]);
    mined(&engine, &session, id, TIP + 1, vec![lock.clone()]);
    refresh(&engine, &session, id);
    let preview = engine.block_on(session.stuck_funding_draft(id, &step));
    assert!(matches!(
        preview,
        Err(EngineError::StuckFunding(StuckFundingRefusal::OwnLockUnfinalized(t))) if t == lock.txid()
    ));
    let mined_only = resolve(&engine, &session, id, &step);
    assert!(
        matches!(
            &mined_only,
            Err(EngineError::StuckFunding(StuckFundingRefusal::SpendUnsettled(t))) if *t == lock.txid()
        ),
        "{mined_only:?}"
    );

    chain_lock(&engine, &session, id, TIP + 1, block.block_hash());
    refresh(&engine, &session, id);
    let locked = resolve(&engine, &session, id, &step);
    assert!(
        matches!(
            locked,
            Err(EngineError::StuckFunding(
                StuckFundingRefusal::NotStuck(_) | StuckFundingRefusal::LockInputsSpent(_)
            ))
        ),
        "{locked:?}"
    );
    assert!(
        session.leases.call_step(id, &step).self_spends.is_empty(),
        "a self-spend was recorded"
    );
}

#[test]
fn stuck_funding_repair_excludes_inputs_held_by_another_pending_lock() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let a = OutPoint::new(paid.txid(), 0);
    let b = OutPoint::new(paid.txid(), 1);
    let dummy_lock = |lock_time: u32, inputs: &[OutPoint], value: u64| Transaction {
        version: 2,
        lock_time,
        input: inputs
            .iter()
            .copied()
            .map(|previous_output| dashcore::TxIn {
                previous_output,
                ..Default::default()
            })
            .collect(),
        output: vec![dashcore::TxOut {
            value,
            script_pubkey: dashcore::ScriptBuf::new_op_return(&[lock_time as u8]),
        }],
        special_transaction_payload: None,
    };
    let lock_ab = dummy_lock(1, &[a, b], (3 * COIN) / 2);
    let lock_a_other = dummy_lock(2, &[a], COIN / 2);
    let lock_a_only = dummy_lock(3, &[a], COIN / 3);

    let add_step = |step: &str, key: FundingKey, lock: &Transaction, sighash: [u8; 32]| {
        let grant = (session.vault())
            .authorize(
                GrantPurpose::PlatformOp {
                    max_duffs: 10_000_000,
                    max_credits: 0,
                },
                Some(&id.0),
                Credential::None,
            )
            .unwrap()
            .id;
        let lease = (engine.block_on(session.begin_lease(id, FlowKind::TopUp, &[grant]))).unwrap();
        let fence = engine.block_on(session.coin_fence(id)).unwrap();
        let permit = engine
            .block_on(session.funding_call_permit(
                &lease,
                "create_funded_asset_lock_proof",
                1_000_000,
                step.to_owned(),
                key,
                fence,
            ))
            .unwrap();
        permit.note_signed(sighash);
        session.leases.record_signed_locks(
            id,
            &[StoredLock {
                txid: lock.txid(),
                inputs: lock.input.iter().map(|i| i.previous_output).collect(),
                sighashes: Some(vec![sighash]),
                built: true,
            }],
        );
        assert_eq!(permit.finish(false), FlowOutcome::MaybeSent);
        platform_wallet::TrackedAssetLock {
            operation_id: None,
            shielded_recipient: None,
            out_point: OutPoint::new(lock.txid(), 0),
            transaction: lock.clone(),
            account_index: key.account,
            funding_type: key.funding_type,
            identity_index: key.identity_index,
            amount: lock.output[0].value,
            status: platform_wallet::AssetLockStatus::Broadcast,
            proof: None,
        }
    };

    let step_ab = "topup/0-0/funding";
    let step_other = "topup/1-0/funding";
    let step_a_only = "topup/2-0/funding";
    let rows = vec![
        add_step(
            step_ab,
            FundingKey {
                funding_type: platform_wallet::AssetLockFundingType::IdentityTopUp,
                identity_index: 0,
                account: 0,
            },
            &lock_ab,
            [0x11; 32],
        ),
        add_step(
            step_other,
            FundingKey {
                funding_type: platform_wallet::AssetLockFundingType::IdentityTopUp,
                identity_index: 1,
                account: 0,
            },
            &lock_a_other,
            [0x22; 32],
        ),
        add_step(
            step_a_only,
            FundingKey {
                funding_type: platform_wallet::AssetLockFundingType::IdentityTopUp,
                identity_index: 2,
                account: 0,
            },
            &lock_a_only,
            [0x33; 32],
        ),
    ];
    let s = Arc::clone(&session);
    engine
        .block_on(session.on_runtime(async move {
            let w = s.wallet(&id).await?;
            let mut state = w.state_mut().await;
            for row in rows {
                state.tracked_asset_locks.insert(row.out_point, row);
            }
            Ok(())
        }))
        .unwrap();
    refresh(&engine, &session, id);

    // Case 1: target lock [A, B] + other pending lock [A] spends B, not A.
    let spend = resolve(&engine, &session, id, step_ab).unwrap();
    let spent: BTreeSet<OutPoint> = spend.input.iter().map(|i| i.previous_output).collect();
    assert!(spent.contains(&b), "self-spend must spend B: {spent:?}");
    assert!(
        !spent.contains(&a),
        "self-spend must not spend A held by another pending lock: {spent:?}"
    );

    // Case 2: target lock [A] + other pending lock [A] has no usable input and refuses.
    let refused = engine.block_on(session.stuck_funding_draft_as(id, step_a_only, true));
    assert!(
        matches!(
            &refused,
            Err(EngineError::StuckFunding(StuckFundingRefusal::LockInputsSpent(t)))
                if *t == lock_a_only.txid()
        ),
        "expected LockInputsSpent when only shared input remains, got {refused:?}"
    );
}

/// Tracks `lock` as `Broadcast`, unproved, in the wallet's state and its store.
fn track(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    lock: &Transaction,
    funding_type: platform_wallet::AssetLockFundingType,
) {
    let status = platform_wallet::AssetLockStatus::Broadcast;
    track_at(engine, session, id, lock, (funding_type, status));
}

/// [`track`] at `status`.
fn track_at(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    lock: &Transaction,
    (funding_type, status): (
        platform_wallet::AssetLockFundingType,
        platform_wallet::AssetLockStatus,
    ),
) {
    use platform_wallet::changeset::{
        AssetLockChangeSet, AssetLockEntry, PlatformWalletChangeSet, PlatformWalletPersistence,
    };
    let row = platform_wallet::TrackedAssetLock {
        operation_id: None,
        shielded_recipient: None,
        out_point: OutPoint::new(lock.txid(), 0),
        transaction: lock.clone(),
        account_index: 0,
        funding_type,
        identity_index: 0,
        amount: lock.output[0].value,
        status,
        proof: None,
    };
    let changes = PlatformWalletChangeSet {
        asset_locks: Some(AssetLockChangeSet {
            asset_locks: [(row.out_point, AssetLockEntry::from(&row))].into(),
            removed: Default::default(),
        }),
        ..Default::default()
    };
    (session.live().unwrap().store)
        .store(id.0, changes)
        .unwrap();
    let s = Arc::clone(session);
    let tracked = session.on_runtime(async move {
        let w = s.wallet(&id).await?;
        (w.state_mut().await.tracked_asset_locks).insert(row.out_point, row);
        Ok(())
    });
    engine.block_on(tracked).unwrap();
}

fn tracked(engine: &Engine, session: &Arc<NetworkSession>, id: WalletId, lock: Txid) -> bool {
    let s = Arc::clone(session);
    let read = session.on_runtime(async move {
        let w = s.wallet(&id).await?;
        let state = w.state().await;
        Ok((state.tracked_asset_locks).contains_key(&OutPoint::new(lock, 0)))
    });
    engine.block_on(read).unwrap()
}

/// A top-up whose lock the wallet tracks, in memory and on disk, and whose only
/// coin another device of the same phrase spends after a restart, with change or
/// without: once that is ChainLocked its row is gone and the step reads not sent,
/// so the next top-up is let through. `stopped`: Repair stopped it first.
fn overtaken(with_change: bool, stopped: bool) {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let a = OutPoint::new(paid.txid(), 0);
    let coins = CoinSource::Outpoints(vec![a]);
    let lock = send(&engine, &session, id, coins, COIN / 2, false);
    mempool(&engine, &session, id, &lock);
    wait_stored(&session, id, &[lock.txid()]);
    let step = "topup/0-0/funding";
    let funding_type = platform_wallet::AssetLockFundingType::IdentityTopUp;
    let call = (step, FlowKind::TopUp, funding_type);
    signed_by(&engine, &session, id, &lock, call);
    track(&engine, &session, id, &lock, funding_type);
    refresh(&engine, &session, id);
    assert_eq!(status(&session, id, step), Some(DispatchState::WillBeSent));
    if stopped {
        start_spv(&engine, &session);
        phase_one(&engine, &session, id, step, lock.txid());
    }
    let session = super::reopen(&engine, session);
    refresh(&engine, &session, id);
    assert!(tracked(&engine, &session, id, lock.txid()));

    let to = match with_change {
        true => fresh_address(&engine, &session, id).script_pubkey(),
        false => foreign().output[0].script_pubkey.clone(),
    };
    let other = Transaction {
        input: vec![dashcore::TxIn {
            previous_output: a,
            ..Default::default()
        }],
        output: vec![dashcore::TxOut {
            value: COIN - 1_000,
            script_pubkey: to,
        }],
        ..foreign()
    };
    let txs = vec![paid, other];
    let block = block_with(txs.clone()).block_hash();
    let [before, after, replaced] =
        [1, 2, 3].map(|n| dashcore::BlockHash::from_byte_array([n; 32]));
    let headers = |spent| {
        header_chain(
            &session,
            &[(TIP, before), (TIP + 1, spent), (TIP + 2, after)],
        )
    };
    headers(block);
    chain_lock(&engine, &session, id, TIP, before);
    mined(&engine, &session, id, TIP + 1, txs);
    mined(&engine, &session, id, TIP + 2, vec![foreign()]);
    let settled = || {
        settle_at_tip(&engine, &session, id, TIP + 2);
        status(&session, id, step)
    };
    let open = Some(DispatchState::WillBeSent);
    assert_eq!(settled(), open, "mined, not ChainLocked");

    if !with_change {
        headers(replaced);
    }
    chain_lock(&engine, &session, id, TIP + 2, after);
    if !with_change {
        assert_eq!(
            settled(),
            open,
            "its block is on no chain the wallet follows"
        );
        headers(block);
    }
    let signing = engine.block_on(session.coin_fence(id)).unwrap();
    assert_eq!(settled(), open, "another payment may be signed now");
    drop(signing);
    assert_eq!(settled(), Some(DispatchState::NotSent));
    assert!(!tracked(&engine, &session, id, lock.txid()));
}

/// Settles what the chain settles, with the wallet caught up at `tip`, now.
fn settle_at_tip(engine: &Engine, session: &Arc<NetworkSession>, id: WalletId, tip: u32) {
    {
        let mut tracker = session.hub.tracker();
        tracker.set_tip_height(tip);
        tracker.set_tip_time(tip, Some(crate::events::unix_now()));
    }
    (session.hub).update_wallet_state(id, |s| (s.synced_height, s.scan_target) = (tip, tip));
    engine.block_on(session.settle_unsent_fundings(id));
}

/// The block that spent the coin may be the lock's own.
#[test]
fn a_top_up_whose_own_lock_spent_its_coin_is_never_read_as_not_sent() {
    for row in [true, false] {
        let (_dir, engine, session, id, paid) = wallet_funded_unmined();
        let coins = CoinSource::Outpoints(vec![OutPoint::new(paid.txid(), 0)]);
        let lock = send(&engine, &session, id, coins, COIN / 2, false);
        mempool(&engine, &session, id, &lock);
        wait_stored(&session, id, &[lock.txid()]);
        let step = "topup/0-0/funding";
        let funding_type = platform_wallet::AssetLockFundingType::IdentityTopUp;
        let call = (step, FlowKind::TopUp, funding_type);
        signed_by(&engine, &session, id, &lock, call);
        if row {
            track(&engine, &session, id, &lock, funding_type);
        }
        let session = super::reopen(&engine, session);
        let (txid, txs) = (lock.txid(), vec![paid, lock]);
        let block = block_with(txs.clone()).block_hash();
        header_chain(&session, &[(TIP + 1, block)]);
        mined(&engine, &session, id, TIP + 1, txs);
        chain_lock(&engine, &session, id, TIP + 1, block);
        settle_at_tip(&engine, &session, id, TIP + 1);
        assert_eq!(tracked(&engine, &session, id, txid), row);
        let open = match row {
            true => DispatchState::WillBeSent,
            false => DispatchState::MaybeSent,
        };
        assert_eq!(status(&session, id, step), Some(open));
    }
}

#[test]
fn a_tracked_top_up_whose_coin_was_spent_elsewhere_ends_by_itself() {
    overtaken(true, false);
}

/// The same while the app runs: the library drops the lock with its payment and
/// records nothing of the other one. After a restart only the store's block
/// spends say what became of the coin.
#[test]
fn a_top_up_overtaken_before_the_restart_ends_after_it() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let a = OutPoint::new(paid.txid(), 0);
    let coins = CoinSource::Outpoints(vec![a]);
    let lock = send(&engine, &session, id, coins, COIN / 2, false);
    mempool(&engine, &session, id, &lock);
    wait_stored(&session, id, &[lock.txid()]);
    let step = "topup/0-0/funding";
    let funding_type = platform_wallet::AssetLockFundingType::IdentityTopUp;
    let call = (step, FlowKind::TopUp, funding_type);
    signed_by(&engine, &session, id, &lock, call);
    track(&engine, &session, id, &lock, funding_type);

    let other = Transaction {
        input: vec![dashcore::TxIn {
            previous_output: a,
            ..Default::default()
        }],
        ..foreign()
    };
    let other_id = other.txid();
    let txs = vec![paid, other];
    let block = block_with(txs.clone()).block_hash();
    header_chain(&session, &[(TIP + 1, block)]);
    mined(&engine, &session, id, TIP + 1, txs);
    eventually("the lock's row goes", || {
        !tracked(&engine, &session, id, lock.txid())
    });
    chain_lock(&engine, &session, id, TIP + 1, block);

    let session = super::reopen(&engine, session);
    header_chain(&session, &[(TIP + 1, block)]);
    assert!(session.hub.history.get(&id, &other_id).is_none());
    settle_at_tip(&engine, &session, id, TIP + 1);
    assert_eq!(status(&session, id, step), Some(DispatchState::NotSent));
}

/// The other payment took the whole coin and pays nothing back to the wallet.
#[test]
fn a_tracked_top_up_whose_whole_coin_was_sent_elsewhere_ends_by_itself() {
    overtaken(false, false);
}

#[test]
fn a_stopped_top_up_whose_coin_was_spent_elsewhere_ends_by_itself() {
    overtaken(false, true);
}

/// A registration's lock is its row's to settle, never dropped here.
#[test]
fn a_registrations_overtaken_lock_is_kept() {
    let (_dir, engine, session, id, _step, lock, a, paid) = recorded_stuck_lock();
    let session = super::reopen(&engine, session);
    let funding_type = platform_wallet::AssetLockFundingType::IdentityRegistration;
    track(&engine, &session, id, &lock, funding_type);
    sent_elsewhere(&engine, &session, id, paid, a);
    assert!(tracked(&engine, &session, id, lock.txid()));
}

/// Repair takes one coin of a registration's lock back. The lock's other coin
/// stays held while the lock may still confirm, and is free once the way back
/// is ChainLocked: then and after a restart, though the wallet keeps tracking
/// the lock.
#[test]
fn a_registrations_other_coin_is_free_once_its_way_back_is_chain_locked() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let [a, b] = [0, 1].map(|vout| OutPoint::new(paid.txid(), vout));
    let coins = CoinSource::Outpoints(vec![a, b]);
    let lock = send(&engine, &session, id, coins, COIN * 3 / 2, false);
    mempool(&engine, &session, id, &lock);
    wait_stored(&session, id, &[lock.txid()]);
    start_spv(&engine, &session);
    let step = stuck_on(&engine, &session, id, &lock);
    let funding_type = platform_wallet::AssetLockFundingType::IdentityRegistration;
    track(&engine, &session, id, &lock, funding_type);
    phase_one(&engine, &session, id, &step, lock.txid());
    rescan_back(&engine, &session, id, &paid);

    let back = resolve(&engine, &session, id, &step).unwrap();
    let spent: Vec<OutPoint> = back.input.iter().map(|i| i.previous_output).collect();
    assert_eq!(spent.len(), 1);
    let other = if spent[0] == a { b } else { a };
    assert!(lock.input.iter().any(|i| i.previous_output == other));
    let free = |session: &Arc<NetworkSession>| {
        refresh(&engine, session, id);
        spendable(&engine, session, id, other)
    };
    assert!(!free(&session), "sent");
    mempool(&engine, &session, id, &back);
    assert!(!free(&session), "in the mempool");
    let txs = vec![back];
    let block = block_with(txs.clone()).block_hash();
    header_chain(&session, &[(TIP + 1, block)]);
    mined(&engine, &session, id, TIP + 1, txs);
    assert!(!free(&session), "mined");

    chain_lock(&engine, &session, id, TIP + 1, block);
    assert!(free(&session), "ChainLocked");
    assert_eq!(status(&session, id, &step), Some(DispatchState::NotSent));
    assert!(tracked(&engine, &session, id, lock.txid()));
    let session = super::reopen(&engine, session);
    assert!(tracked(&engine, &session, id, lock.txid()));
    assert!(free(&session), "after a restart");

    // A later lock of the coin that gets stuck too can be repaired in turn.
    let mut later = lock.clone();
    later.input.retain(|i| i.previous_output == other);
    let step = "topup/0-0/funding";
    let funding_type = platform_wallet::AssetLockFundingType::IdentityTopUp;
    let call = (step, FlowKind::TopUp, funding_type);
    // As the catch-up's pass after a start notes it.
    session.leases.note_resumed(id, lock.txid());
    signed_by(&engine, &session, id, &later, call);
    track(&engine, &session, id, &later, funding_type);
    refresh(&engine, &session, id);
    let back = resolve(&engine, &session, id, step).unwrap();
    let spent: Vec<OutPoint> = back.input.iter().map(|i| i.previous_output).collect();
    assert_eq!(spent, [other]);
}

/// The other coin of an overtaken lock stays with the payment, which the
/// session keeps (`drop_dead_unmined`: its drop would free a coin). Once the
/// lock is dropped, Activity can abandon it, and the coin comes back.
#[test]
fn the_other_coin_of_an_overtaken_top_up_comes_back() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let [a, b] = [0, 1].map(|vout| OutPoint::new(paid.txid(), vout));
    let coins = CoinSource::Outpoints(vec![a, b]);
    let lock = send(&engine, &session, id, coins, COIN * 3 / 2, false);
    mempool(&engine, &session, id, &lock);
    wait_stored(&session, id, &[lock.txid()]);
    let step = "topup/0-0/funding";
    let funding_type = platform_wallet::AssetLockFundingType::IdentityTopUp;
    let call = (step, FlowKind::TopUp, funding_type);
    signed_by(&engine, &session, id, &lock, call);
    track(&engine, &session, id, &lock, funding_type);
    let session = super::reopen(&engine, session);
    start_spv(&engine, &session);
    assert_funding_refused(&engine, &session, id, lock.txid());
    let txs = sent_elsewhere(&engine, &session, id, paid, a);
    assert_eq!(status(&session, id, step), Some(DispatchState::NotSent));
    assert!(!spendable(&engine, &session, id, b), "B is offered");

    engine
        .block_on(session.abandon_transaction(id, lock.txid()))
        .unwrap();
    for height in FUNDED_AT..=TIP {
        mined(&engine, &session, id, height, vec![foreign()]);
    }
    mined(&engine, &session, id, TIP + 1, txs);
    assert!(session.hub.rescan_held(&id).is_empty(), "still held");
    // key-wallet credits a coin that became final in this session only at a load.
    let session = super::reopen(&engine, session);
    assert!(spendable(&engine, &session, id, b), "B is not offered");
    assert!(!spendable(&engine, &session, id, a), "A was spent");
}

/// A signed asset lock of `coins` for half of them, change back to the wallet.
fn asset_lock(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    coins: &[OutPoint],
    funding_type: platform_wallet::AssetLockFundingType,
) -> Transaction {
    let credit = foreign().output[0].script_pubkey.clone();
    asset_lock_to(engine, session, id, coins, (funding_type, credit))
}

/// [`asset_lock`] whose credit goes to `credit`.
fn asset_lock_to(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    coins: &[OutPoint],
    (funding_type, credit): (platform_wallet::AssetLockFundingType, dashcore::ScriptBuf),
) -> Transaction {
    use key_wallet::wallet::managed_wallet_info::asset_lock_builder::CreditOutputFunding;
    use key_wallet::wallet::managed_wallet_info::transaction_building::AccountTypePreference;
    let phrase = std::str::from_utf8(super::PHRASE).unwrap();
    let keys = key_wallet::Wallet::from_mnemonic(
        key_wallet::Mnemonic::from_phrase(phrase).unwrap(),
        dashcore::Network::Regtest,
        key_wallet::wallet::initialization::WalletAccountCreationOptions::Default,
    )
    .unwrap();
    let (s, taken) = (Arc::clone(session), coins.to_vec());
    let core = session.on_runtime(async move {
        let w = s.wallet(&id).await?;
        let mut core = w.state().await.core_wallet.clone();
        let accounts = &mut core.accounts.standard_bip44_accounts;
        (accounts.get_mut(&0).unwrap().utxos).retain(|at, _| taken.contains(at));
        Ok(core)
    });
    let mut core = engine.block_on(core).unwrap();
    let credit = CreditOutputFunding {
        output: dashcore::TxOut {
            value: COIN * coins.len() as u64 - COIN / 2,
            script_pubkey: credit,
        },
        funding_type,
        identity_index: 0,
    };
    let built = core.build_asset_lock(
        &keys,
        &[AccountTypePreference::BIP44],
        0,
        vec![credit],
        1000,
        false,
    );
    let lock = engine.block_on(built).unwrap().transaction;
    let spent: BTreeSet<OutPoint> = lock.input.iter().map(|i| i.previous_output).collect();
    assert_eq!(spent, coins.iter().copied().collect());
    lock
}

/// `txs` in the block at `TIP`, ChainLocked. Returns them and the block's hash.
fn final_at_tip(
    engine: &Engine,
    session: &NetworkSession,
    id: WalletId,
    txs: Vec<Transaction>,
) -> (Vec<Transaction>, dashcore::BlockHash) {
    let block = block_with(txs.clone()).block_hash();
    header_chain(session, &[(TIP, block)]);
    mined(engine, session, id, TIP, txs.clone());
    chain_lock(engine, session, id, TIP, block);
    (txs, block)
}

/// The rescan an abandon starts reaches `last`, the blocks from `TIP` on.
fn rescanned(engine: &Engine, session: &NetworkSession, id: WalletId, last: Vec<Vec<Transaction>>) {
    let old = (FUNDED_AT..TIP).map(|_| vec![foreign()]);
    for (height, txs) in (FUNDED_AT..).zip(old.chain(last)) {
        mined(engine, session, id, height, txs);
    }
}

/// The session gives an overtaken add's payment up by itself, on the same
/// proof that ends its step and not before it is ChainLocked, and its other
/// coin comes back with nothing asked of the user, whether the library still
/// tracks its lock or not. An ordinary payment beaten the same way stays the
/// user's to abandon.
#[test]
fn an_overtaken_adds_payment_is_given_up_by_itself() {
    for (ordinary, row) in [(false, true), (false, false), (true, false)] {
        let (_dir, engine, session, id, paid) = wallet_funded_unmined();
        let [a, b] = [0, 1].map(|vout| OutPoint::new(paid.txid(), vout));
        let funded = final_at_tip(&engine, &session, id, vec![paid]);
        let funding_type = platform_wallet::AssetLockFundingType::AssetLockAddressTopUp;
        let lock = match ordinary {
            false => asset_lock(&engine, &session, id, &[a, b], funding_type),
            true => {
                let coins = CoinSource::Outpoints(vec![a, b]);
                send(&engine, &session, id, coins, COIN * 3 / 2, false)
            }
        };
        mempool(&engine, &session, id, &lock);
        wait_stored(&session, id, &[lock.txid()]);
        let step = "paddr/0/funding";
        if !ordinary {
            let call = (step, FlowKind::PlatformAddressFund, funding_type);
            signed_by(&engine, &session, id, &lock, call);
            if row {
                track(&engine, &session, id, &lock, funding_type);
            }
        }
        let session = super::reopen(&engine, session);
        start_spv(&engine, &session);
        let given_up = || {
            settle_at_tip(&engine, &session, id, TIP + 1);
            // As the watcher does, admitted, while a network switch waits for it.
            engine.block_on(async {
                let _op = session.enter().await.unwrap();
                let _switch = session.gate.pause();
                let look = session.settle_every_unsent();
                let limit = std::time::Duration::from_secs(20);
                let ended = tokio::time::timeout(limit, look).await;
                assert!(ended.is_ok(), "the look waits for the switch");
            });
            (session.hub.history.get(&id, &lock.txid())).is_some_and(|e| e.is_abandoned())
        };
        assert!(!given_up(), "nothing took its coin");

        let other = Transaction {
            input: vec![dashcore::TxIn {
                previous_output: a,
                ..Default::default()
            }],
            output: vec![dashcore::TxOut {
                value: COIN - 1_000,
                script_pubkey: fresh_address(&engine, &session, id).script_pubkey(),
            }],
            ..foreign()
        };
        let txs = vec![other];
        let block = block_with(txs.clone()).block_hash();
        header_chain(&session, &[(TIP, funded.1), (TIP + 1, block)]);
        mined(&engine, &session, id, TIP + 1, txs.clone());
        assert!(!given_up(), "mined, not ChainLocked");
        chain_lock(&engine, &session, id, TIP + 1, block);
        assert_eq!(given_up(), !ordinary);
        if ordinary {
            continue;
        }
        rescanned(&engine, &session, id, vec![funded.0, txs]);
        settle_at_tip(&engine, &session, id, TIP + 1);
        assert_eq!(status(&session, id, step), Some(DispatchState::NotSent));
        assert!(spendable(&engine, &session, id, b), "B is not offered");
        assert!(!spendable(&engine, &session, id, a), "A was spent");
    }
}

/// A stopped payment's coin that became final in this session is not counted
/// until the next start: Repair says that, not that the coin is spent.
#[test]
fn a_stopped_payments_uncounted_coin_is_not_called_spent() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let a = OutPoint::new(paid.txid(), 0);
    let txs = vec![paid];
    let block = block_with(txs.clone()).block_hash();
    header_chain(&session, &[(TIP + 1, block)]);
    mined(&engine, &session, id, TIP + 1, txs.clone());
    chain_lock(&engine, &session, id, TIP + 1, block);
    let coins = CoinSource::Outpoints(vec![a]);
    let lock = send(&engine, &session, id, coins, COIN / 2, false);
    mempool(&engine, &session, id, &lock);
    wait_stored(&session, id, &[lock.txid()]);
    let step = "paddr/0/funding";
    let funding_type = platform_wallet::AssetLockFundingType::AssetLockAddressTopUp;
    let call = (step, FlowKind::PlatformAddressFund, funding_type);
    signed_by(&engine, &session, id, &lock, call);
    refresh(&engine, &session, id);
    start_spv(&engine, &session);
    phase_one(&engine, &session, id, step, lock.txid());
    for height in FUNDED_AT..=TIP {
        mined(&engine, &session, id, height, vec![foreign()]);
    }
    mined(&engine, &session, id, TIP + 1, txs);
    let listed = || match engine.block_on(session.stuck_funding_draft(id, step)) {
        Err(EngineError::StuckFunding(refusal)) => refusal,
        other => panic!("{:?}", other.map(drop)),
    };
    let uncounted = StuckFundingRefusal::LockCoinsUncounted(lock.txid());
    // Not while the store can't be asked: the coin may be spent.
    let db = store_db(&session);
    db.execute_batch("ALTER TABLE core_block_spends RENAME TO away")
        .unwrap();
    session.hub.final_spends.lock().unwrap().clear();
    assert_eq!(listed(), StuckFundingRefusal::RowsUnknown);
    db.execute_batch("ALTER TABLE away RENAME TO core_block_spends")
        .unwrap();
    assert_eq!(listed(), uncounted);
    // Said only of a stopped payment, and of a coin the wallet knows.
    for missing in [lock.txid(), a.txid] {
        let take = |h: &mut crate::history::WalletHistory| h.txs.remove(&missing).unwrap();
        let entry = session.hub.history.with_wallet(id, take);
        assert_eq!(listed(), StuckFundingRefusal::LockInputsSpent(lock.txid()));
        (session.hub.history).with_wallet(id, |h| h.txs.insert(missing, entry));
    }

    let session = super::reopen(&engine, session);
    refresh(&engine, &session, id);
    let listed = engine.block_on(session.stuck_funding_draft(id, step));
    assert!(listed.is_ok(), "{:?}", listed.map(drop));
}

/// One coin of a stopped payment spent elsewhere does not hide another that
/// only is not counted yet, whether the wallet knows the spender or not.
#[test]
fn a_stopped_payments_coin_spent_elsewhere_does_not_hide_an_uncounted_one() {
    for with_change in [false, true] {
        let (_dir, engine, session, id, paid) = wallet_funded_unmined();
        let [a, b] = [0, 1].map(|vout| OutPoint::new(paid.txid(), vout));
        let before = dashcore::BlockHash::from_byte_array([1; 32]);
        let block = block_with(vec![paid.clone()]).block_hash();
        header_chain(&session, &[(TIP, before), (TIP + 1, block)]);
        mined(&engine, &session, id, TIP + 1, vec![paid.clone()]);
        chain_lock(&engine, &session, id, TIP + 1, block);
        let coins = CoinSource::Outpoints(vec![a, b]);
        let lock = send(&engine, &session, id, coins, COIN * 3 / 2, false);
        mempool(&engine, &session, id, &lock);
        wait_stored(&session, id, &[lock.txid()]);
        let step = "paddr/0/funding";
        let funding_type = platform_wallet::AssetLockFundingType::AssetLockAddressTopUp;
        let call = (step, FlowKind::PlatformAddressFund, funding_type);
        signed_by(&engine, &session, id, &lock, call);
        refresh(&engine, &session, id);
        start_spv(&engine, &session);
        phase_one(&engine, &session, id, step, lock.txid());
        rescanned(&engine, &session, id, vec![vec![foreign()], vec![paid]]);
        let to = match with_change {
            true => fresh_address(&engine, &session, id).script_pubkey(),
            false => foreign().output[0].script_pubkey.clone(),
        };
        let spend = |coin: OutPoint| Transaction {
            input: vec![dashcore::TxIn {
                previous_output: coin,
                ..Default::default()
            }],
            output: vec![dashcore::TxOut {
                value: COIN - 1_000,
                script_pubkey: to.clone(),
            }],
            ..foreign()
        };
        let listed = || match engine.block_on(session.stuck_funding_draft(id, step)) {
            Err(EngineError::StuckFunding(refusal)) => refusal,
            other => panic!("{:?}", other.map(drop)),
        };
        let uncounted = StuckFundingRefusal::LockCoinsUncounted(lock.txid());
        let spent = StuckFundingRefusal::LockInputsSpent(lock.txid());
        let blocks = [a, b].map(|coin| vec![spend(coin)]);
        let hashes = [0, 1].map(|n: usize| block_with(blocks[n].clone()).block_hash());
        let chain = [(TIP + 1, block), (TIP + 2, hashes[0]), (TIP + 3, hashes[1])];
        header_chain(&session, &chain);
        for (n, refusal) in [(0, uncounted), (1, spent)] {
            let height = TIP + 2 + n as u32;
            mined(&engine, &session, id, height, blocks[n].clone());
            if !with_change {
                note_spend(
                    &session,
                    id,
                    [a, b][n],
                    (height, hashes[n]),
                    blocks[n][0].txid(),
                );
            }
            chain_lock(&engine, &session, id, height, hashes[n]);
            assert_eq!(listed(), refusal, "{with_change} {n}");
        }
    }
}

/// A stopped payment's coin that another payment spent is called spent, from its
/// block on, with change or without, also after a restart: no restart helps.
#[test]
fn a_stopped_payments_coin_spent_elsewhere_is_called_spent() {
    for with_change in [false, true] {
        let (_dir, engine, session, id, paid) = wallet_funded_unmined();
        let a = OutPoint::new(paid.txid(), 0);
        let coins = CoinSource::Outpoints(vec![a]);
        let lock = send(&engine, &session, id, coins, COIN / 2, false);
        mempool(&engine, &session, id, &lock);
        wait_stored(&session, id, &[lock.txid()]);
        let step = "paddr/0/funding";
        let funding_type = platform_wallet::AssetLockFundingType::AssetLockAddressTopUp;
        let call = (step, FlowKind::PlatformAddressFund, funding_type);
        signed_by(&engine, &session, id, &lock, call);
        refresh(&engine, &session, id);
        start_spv(&engine, &session);
        phase_one(&engine, &session, id, step, lock.txid());

        let to = match with_change {
            true => fresh_address(&engine, &session, id).script_pubkey(),
            false => foreign().output[0].script_pubkey.clone(),
        };
        let other = Transaction {
            input: vec![dashcore::TxIn {
                previous_output: a,
                ..Default::default()
            }],
            output: vec![dashcore::TxOut {
                value: COIN - 1_000,
                script_pubkey: to,
            }],
            ..foreign()
        };
        let txs = vec![paid, other];
        let block = block_with(txs.clone()).block_hash();
        let before = dashcore::BlockHash::from_byte_array([1; 32]);
        let headers = [(TIP, before), (TIP + 1, block)];
        header_chain(&session, &headers);
        chain_lock(&engine, &session, id, TIP, before);
        for height in FUNDED_AT..=TIP {
            mined(&engine, &session, id, height, vec![foreign()]);
        }
        mined(&engine, &session, id, TIP + 1, txs);
        let listed = |session: &Arc<NetworkSession>, when: &str| match engine
            .block_on(session.stuck_funding_draft(id, step))
        {
            Err(EngineError::StuckFunding(StuckFundingRefusal::LockCoinsUncounted(_))) => {
                panic!("{when}, change {with_change}: called uncounted")
            }
            Err(EngineError::StuckFunding(refusal)) => refusal,
            other => panic!("{when}: {:?}", other.map(drop)),
        };
        listed(&session, "in a block");
        let session = super::reopen(&engine, session);
        refresh(&engine, &session, id);
        header_chain(&session, &headers);
        listed(&session, "after a restart");
        chain_lock(&engine, &session, id, TIP + 1, block);
        let spent = StuckFundingRefusal::LockInputsSpent(lock.txid());
        assert_eq!(listed(&session, "ChainLocked"), spent, "{with_change}");
    }
}

/// The background look leaves an overtaken registration's payment alone, as its
/// lock is still tracked: its row settles it. With two coins, as the session
/// drops one that leaves no coin over anyway (`drop_dead_unmined`).
#[test]
fn an_overtaken_registrations_payment_is_not_given_up() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let [a, b] = [0, 1].map(|vout| OutPoint::new(paid.txid(), vout));
    let built = platform_wallet::AssetLockFundingType::AssetLockAddressTopUp;
    let lock = asset_lock(&engine, &session, id, &[a, b], built);
    mempool(&engine, &session, id, &lock);
    wait_stored(&session, id, &[lock.txid()]);
    let registration = platform_wallet::AssetLockFundingType::IdentityRegistration;
    track(&engine, &session, id, &lock, registration);
    let session = super::reopen(&engine, session);
    start_spv(&engine, &session);
    sent_elsewhere(&engine, &session, id, paid, a);
    engine.block_on(session.settle_every_unsent());
    assert!(tracked(&engine, &session, id, lock.txid()));
    let held = session.hub.history.get(&id, &lock.txid());
    assert!(held.is_some_and(|e| !e.is_abandoned()));
}

/// While a lock stays unproved, quotes and looks read the store's block spends
/// once per block, not each time, and a spend that comes with a block is seen.
#[test]
fn the_stores_block_spends_are_read_once_per_block() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let a = OutPoint::new(paid.txid(), 0);
    let coins = CoinSource::Outpoints(vec![a]);
    let lock = send(&engine, &session, id, coins, COIN / 2, false);
    mempool(&engine, &session, id, &lock);
    wait_stored(&session, id, &[lock.txid()]);
    let step = "topup/0-0/funding";
    let funding_type = platform_wallet::AssetLockFundingType::IdentityTopUp;
    let call = (step, FlowKind::TopUp, funding_type);
    signed_by(&engine, &session, id, &lock, call);
    track(&engine, &session, id, &lock, funding_type);
    let session = super::reopen(&engine, session);
    let before = dashcore::BlockHash::from_byte_array([1; 32]);
    header_chain(&session, &[(TIP, before)]);
    chain_lock(&engine, &session, id, TIP, before);
    let reads = || store_reads(&session);
    settle_at_tip(&engine, &session, id, TIP);
    let first = reads();
    assert!(first > 0, "never read");
    for _ in 0..3 {
        settle_at_tip(&engine, &session, id, TIP);
    }
    assert_eq!(reads(), first, "read again with no new block");
    assert_eq!(status(&session, id, step), Some(DispatchState::WillBeSent));
    sent_elsewhere(&engine, &session, id, paid, a);
    assert!(reads() > first);
    assert_eq!(status(&session, id, step), Some(DispatchState::NotSent));
}

/// The store writes a block's spends in its own task.
fn wait_spend_stored(session: &NetworkSession, id: WalletId, coin: OutPoint) {
    use platform_wallet::changeset::PlatformWalletPersistence;
    let persister = Arc::clone(&session.live().unwrap().persister);
    eventually("the store holds the spend", || {
        persister.flush(id.0).unwrap();
        (persister.block_spent_outpoints(&id.0).unwrap()).contains_key(&coin)
    });
}

/// Stores the spend of `coin` by `by` in `block`, as the library notes one of a
/// coin the wallet holds.
fn note_spend(
    session: &NetworkSession,
    id: WalletId,
    coin: OutPoint,
    block: (u32, dashcore::BlockHash),
    by: Txid,
) {
    use platform_wallet::changeset::{
        BlockSpend, CoreChangeSet, PlatformWalletChangeSet, PlatformWalletPersistence,
    };
    let spend = BlockSpend {
        outpoint: coin,
        height: block.0,
        block_hash: block.1,
        spender_txid: by,
    };
    let core = CoreChangeSet {
        block_spends: vec![spend],
        ..Default::default()
    };
    let changes = PlatformWalletChangeSet {
        core: Some(core),
        ..Default::default()
    };
    (session.live().unwrap().store)
        .store(id.0, changes)
        .unwrap();
}

fn store_db(session: &NetworkSession) -> rusqlite::Connection {
    let path = session.data_dir().join(crate::session::WALLET_DB_FILE);
    rusqlite::Connection::open(path).unwrap()
}

fn store_reads(session: &NetworkSession) -> usize {
    (session.hub.final_spend_reads).load(std::sync::atomic::Ordering::SeqCst)
}

async fn finally_spent(
    session: &Arc<NetworkSession>,
    id: WalletId,
    coins: &[OutPoint],
) -> Vec<OutPoint> {
    let wallet = session.wallet(&id).await.unwrap();
    let coins = coins.iter().copied().collect();
    let spent = session.finally_spent(id, &wallet, &coins).await;
    spent.by.into_keys().collect()
}

/// Whether a look at `coins` could tell for each.
fn told(engine: &Engine, session: &Arc<NetworkSession>, id: WalletId, coins: &[OutPoint]) -> bool {
    engine.block_on(async {
        let wallet = session.wallet(&id).await.unwrap();
        let coins = coins.iter().copied().collect();
        session.finally_spent(id, &wallet, &coins).await.complete
    })
}

/// A wallet whose coin `a` another device sent away in the block at `TIP + 1`,
/// under a ChainLock at `TIP + 2`, with that block's header still missing.
/// `before` runs once the ChainLock is in and that block is not. Returns the
/// chain with the header.
fn spent_with_no_header(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    paid: Transaction,
    before: impl FnOnce(),
) -> [(u32, dashcore::BlockHash); 3] {
    let coin = OutPoint::new(paid.txid(), 0);
    let other = Transaction {
        input: vec![dashcore::TxIn {
            previous_output: coin,
            ..Default::default()
        }],
        ..foreign()
    };
    let txs = vec![paid, other];
    let first = dashcore::BlockHash::from_byte_array([1; 32]);
    let spend = (TIP + 1, block_with(txs.clone()).block_hash());
    let last = (TIP + 2, block_with(vec![foreign()]).block_hash());
    header_chain(session, &[(TIP, first), last]);
    chain_lock(engine, session, id, TIP, first);
    mined(engine, session, id, TIP + 2, vec![foreign()]);
    chain_lock(engine, session, id, TIP + 2, last.1);
    before();
    mined(engine, session, id, TIP + 1, txs);
    wait_spend_stored(session, id, coin);
    [(TIP, first), spend, last]
}

/// A spend whose block's header is not there yet settles nothing and is asked
/// about again: the header alone, with no new block, then settles it.
#[test]
fn a_spend_is_asked_about_again_until_its_blocks_header_comes() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let a = OutPoint::new(paid.txid(), 0);
    let coins = CoinSource::Outpoints(vec![a]);
    let lock = send(&engine, &session, id, coins, COIN / 2, false);
    mempool(&engine, &session, id, &lock);
    wait_stored(&session, id, &[lock.txid()]);
    let step = "topup/0-0/funding";
    let funding_type = platform_wallet::AssetLockFundingType::IdentityTopUp;
    let call = (step, FlowKind::TopUp, funding_type);
    signed_by(&engine, &session, id, &lock, call);
    track(&engine, &session, id, &lock, funding_type);
    let session = super::reopen(&engine, session);
    let chain = spent_with_no_header(&engine, &session, id, paid, || ());
    for _ in 0..2 {
        let reads = store_reads(&session);
        settle_at_tip(&engine, &session, id, TIP + 2);
        assert!(store_reads(&session) > reads, "not asked again");
        assert_eq!(status(&session, id, step), Some(DispatchState::WillBeSent));
    }
    header_chain(&session, &chain);
    settle_at_tip(&engine, &session, id, TIP + 2);
    assert_eq!(status(&session, id, step), Some(DispatchState::NotSent));
}

/// The same for a coin an earlier look at the same tip found not spent, its
/// block then coming with a rescan.
#[test]
fn an_earlier_answer_at_the_tip_does_not_hide_a_spend_with_no_header() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let [a, b] = [0, 1].map(|vout| OutPoint::new(paid.txid(), vout));
    let look = |coins: &[OutPoint]| engine.block_on(finally_spent(&session, id, coins));
    let chain = spent_with_no_header(&engine, &session, id, paid, || {
        assert!(look(&[a]).is_empty());
    });
    let reads = store_reads(&session);
    assert!(look(&[a]).is_empty());
    assert!(store_reads(&session) > reads, "the old answer stands");
    assert!(look(&[a, b]).is_empty());
    let told = |coins: &[OutPoint]| told(&engine, &session, id, coins);
    assert!(!told(&[a]) && !told(&[a, b]) && told(&[b]));
    header_chain(&session, &chain);
    assert_eq!(look(&[a]), [a]);
    assert!(told(&[a, b]));
}

/// A coin not spent when the ChainLock came, before the scan reached the block
/// that spends it, is asked about again once it has.
#[test]
fn a_spend_below_a_chainlock_is_seen_once_its_block_is_scanned() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let a = OutPoint::new(paid.txid(), 0);
    let look = || engine.block_on(finally_spent(&session, id, &[a]));
    let other = Transaction {
        input: vec![dashcore::TxIn {
            previous_output: a,
            ..Default::default()
        }],
        ..foreign()
    };
    let txs = vec![paid, other];
    let last = (TIP + 2, dashcore::BlockHash::from_byte_array([2; 32]));
    let spend = (TIP + 1, block_with(txs.clone()).block_hash());
    header_chain(&session, &[spend, last]);
    chain_lock(&engine, &session, id, last.0, last.1);
    assert!(look().is_empty());
    mined(&engine, &session, id, TIP + 1, txs);
    wait_spend_stored(&session, id, a);
    assert_eq!(look(), [a]);
}

/// A spend stored with no new block, as in a rescan, is seen at once: an earlier
/// "not spent" of the same tip does not stand.
#[test]
fn a_spend_stored_at_the_same_tip_is_seen() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let a = OutPoint::new(paid.txid(), 0);
    let block = (TIP, dashcore::BlockHash::from_byte_array([1; 32]));
    header_chain(&session, &[block]);
    chain_lock(&engine, &session, id, block.0, block.1);
    let look = || engine.block_on(finally_spent(&session, id, &[a]));
    assert!(look().is_empty());
    // Above the ChainLock it is not final, and nothing says it is not spent.
    let next = (TIP + 1, dashcore::BlockHash::from_byte_array([2; 32]));
    note_spend(&session, id, a, next, foreign().txid());
    assert!(!told(&engine, &session, id, &[a]));
    let reads = store_reads(&session);
    assert!(look().is_empty());
    assert!(!told(&engine, &session, id, &[a]));
    assert_eq!(store_reads(&session), reads, "read again for it");
    note_spend(&session, id, a, block, foreign().txid());
    assert_eq!(look(), [a]);
}

/// Two looks at once each keep what the other read.
#[test]
fn looks_at_the_same_time_keep_each_others_answers() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let [a, b] = [0, 1].map(|vout| OutPoint::new(paid.txid(), vout));
    sent_elsewhere(&engine, &session, id, paid, a);
    let first = store_reads(&session);
    let (only_a, only_b) = ([a], [b]);
    engine.block_on(async {
        let (x, y) = tokio::join!(
            finally_spent(&session, id, &only_a),
            finally_spent(&session, id, &only_b),
        );
        assert_eq!((x, y), (vec![a], vec![]));
    });
    let reads = store_reads(&session);
    assert_eq!(reads, first + 2);
    let both = engine.block_on(finally_spent(&session, id, &[a, b]));
    assert_eq!((both, store_reads(&session)), (vec![a], reads));
}

/// A look that a block overtakes does not replace the answer read after it.
#[test]
fn a_slow_look_does_not_replace_a_newer_answer() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let a = OutPoint::new(paid.txid(), 0);
    let txs = sent_elsewhere(&engine, &session, id, paid, a);
    let before = dashcore::BlockHash::from_byte_array([1; 32]);
    let chain = [(TIP, before), (TIP + 1, block_with(txs).block_hash())];
    let headers = Arc::new(tokio::sync::Semaphore::new(0));
    let held = Arc::clone(&headers);
    session.hub.attach_headers(Arc::new(move |height| {
        let hash = chain
            .iter()
            .find(|(h, _)| *h == height)
            .map(|(_, hash)| *hash);
        let held = Arc::clone(&held);
        Box::pin(async move {
            let _open = held.acquire().await;
            hash
        })
    }));
    let coins = [a];
    let mut slow = Box::pin(finally_spent(&session, id, &coins));
    let reads = store_reads(&session);
    engine.block_on(async {
        let reading = async {
            while store_reads(&session) == reads {
                let polled = std::future::poll_fn(|cx| Poll::Ready(slow.as_mut().poll(cx))).await;
                assert!(polled.is_pending());
                tokio::task::yield_now().await;
            }
        };
        let limit = std::time::Duration::from_secs(20);
        let started = tokio::time::timeout(limit, reading).await;
        assert!(started.is_ok(), "the slow look never read the store");
    });
    header_chain(&session, &chain);
    mined(&engine, &session, id, TIP + 2, vec![foreign()]);
    let look = || engine.block_on(finally_spent(&session, id, &coins));
    assert_eq!(look(), [a]);
    let reads = store_reads(&session);
    headers.add_permits(1);
    assert_eq!(engine.block_on(slow), [a]);
    assert_eq!((look(), store_reads(&session)), (vec![a], reads));
}

/// Another device sends the whole of `coin`, an output of `paid`, away, in a
/// block that is then ChainLocked, not the wallet's first. Returns the block's
/// transactions.
fn sent_elsewhere(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    paid: Transaction,
    coin: OutPoint,
) -> Vec<Transaction> {
    let other = Transaction {
        input: vec![dashcore::TxIn {
            previous_output: coin,
            ..Default::default()
        }],
        ..foreign()
    };
    let txs = vec![paid, other];
    let block = block_with(txs.clone()).block_hash();
    let before = dashcore::BlockHash::from_byte_array([1; 32]);
    header_chain(session, &[(TIP, before), (TIP + 1, block)]);
    chain_lock(engine, session, id, TIP, before);
    mined(engine, session, id, TIP + 1, txs.clone());
    wait_spend_stored(session, id, coin);
    chain_lock(engine, session, id, TIP + 1, block);
    settle_at_tip(engine, session, id, TIP + 1);
    txs
}
