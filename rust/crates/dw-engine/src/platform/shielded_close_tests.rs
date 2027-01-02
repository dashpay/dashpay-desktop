//! DEC-1046 (E1 review r1, R1-1): no close, unload or quit deletes a
//! shielded spend whose result is not known. At the pin, platform-wallet's
//! `remove_wallet` always purges the wallet's shielded store, its stored
//! transitions and reservations included (`wallet_lifecycle.rs:1011-1013` →
//! `coordinator.rs:1041-1068` → `file_store.rs:1734-1761`), and it has no detach.
//! So Close Wallet and an in-app network close or switch are refused while a
//! wallet holds one, and the quit keeps that wallet loaded: its rows are on
//! disk, and the next launch rehydrates them as pending.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use dw_appdb::dispatch::{ArtifactKind, ArtifactOrigin, ArtifactStatus, NewShieldedArtifact};
use dw_vault::{KdfParams, KdfPolicy, MemoryOsStore, UnlockScope, VaultConfig};
use platform_wallet::wallet::shielded::store::{PendingRedrive, StalePendingSpend};
use platform_wallet::wallet::shielded::{
    ShieldedActivityEntry, ShieldedActivityKind, ShieldedActivityStatus, ShieldedDirection,
    ShieldedStore, SubwalletId,
};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use super::grant_terms::PlatformPayment;
use super::shielded::UnresolvedSpend;
use super::shielded_pool::{self as pool, on_pool};
use super::topup_tests::{PASS, PHRASE, options};
use crate::{
    DashNetwork, Engine, EngineConfig, EngineError, ImportOptions, NetworkSession, WalletId,
};

/// A second wallet's recovery phrase (BIP-39's test vector).
const OTHER_PHRASE: &str =
    "legal winner thank year wave sausage worth useful legal winner thank yellow";

/// Where the quitting child process keeps its data root.
const QUIT_ROOT: &str = "DW_E1_QUIT_ROOT";

struct NullSink;
impl crate::EventSink for NullSink {
    fn emit(&self, _: crate::EngineEvent) {}
}

/// An engine over `root` whose passphrase vault needs no OS store, so a
/// second process opens it as the first left it.
fn engine_at(root: &Path) -> Engine {
    Engine::new(
        EngineConfig {
            data_root: root.join("data"),
            worker_threads: Some(2),
            vault: VaultConfig {
                kdf: KdfPolicy::Fixed(KdfParams::TEST),
                os_store: Arc::new(MemoryOsStore::new()),
                ..VaultConfig::default()
            },
        },
        Arc::new(NullSink),
    )
    .unwrap()
}

fn open(engine: &Engine) -> Arc<NetworkSession> {
    engine
        .block_on(engine.open_network(DashNetwork::Regtest, options()))
        .unwrap()
}

/// A new vault and the "abandon … about" wallet, its viewing key bound
/// (and so persisted in wallet.sqlite).
fn first_launch(engine: &Engine) -> (Arc<NetworkSession>, WalletId) {
    let (session, wallet) = unbound_launch(engine);
    assert!(bind(engine, &session, wallet));
    (session, wallet)
}

/// [`first_launch`] before the bind: no shielded call has run yet, so the
/// shielded store is not open (a bind opens it).
fn unbound_launch(engine: &Engine) -> (Arc<NetworkSession>, WalletId) {
    unbound_launch_with(engine, options())
}

fn unbound_launch_with(
    engine: &Engine,
    options: crate::SessionOptions,
) -> (Arc<NetworkSession>, WalletId) {
    let session = engine
        .block_on(engine.open_network(DashNetwork::Regtest, options))
        .unwrap();
    engine
        .block_on(session.vault_op(|v| v.create(Some(PASS))))
        .unwrap();
    engine
        .block_on(session.adopt_signing_window_default())
        .unwrap();
    let wallet = engine
        .block_on(session.import_wallet(
            Zeroizing::new(PHRASE.as_bytes().to_vec()),
            Zeroizing::new(Vec::new()),
            ImportOptions {
                birth_height: Some(0),
                core_compat: false,
                ..Default::default()
            },
        ))
        .unwrap();
    let manager = session.manager().unwrap();
    assert!(
        engine.block_on(manager.shielded_coordinator()).is_none(),
        "the shielded store opens on first use"
    );
    (session, wallet)
}

fn bind(engine: &Engine, session: &Arc<NetworkSession>, wallet: WalletId) -> bool {
    engine
        .block_on(on_pool(session, wallet, |_, lib| async move {
            Ok(pool::ShieldedLib::bind(&lib).await?.is_bound())
        }))
        .unwrap()
}

/// The proved height at which the test spends' anchors were in Platform's
/// recorded set, as the library keeps it with each record and reservation.
pub(super) const ANCHOR_HEIGHT: u64 = 1_000;

/// Two spends of unknown result as the library stores them (operations.rs
/// `arm_redrive_record`): a transfer's and an unshield's serialized
/// transitions (dpp `ShieldedTransfer` and `ShieldedWithdrawal`, the
/// library's `transfer` and `withdraw`), their nullifiers reserved against
/// the anchor they were built on.
fn spends() -> Vec<PendingRedrive> {
    (1u8..=2)
        .map(|n| {
            let (anchor, nullifiers) = ([0xa0 + n; 32], vec![[0x10 + n; 32], [0x20 + n; 32]]);
            PendingRedrive {
                spend_context: None,
                activity_id: [n; 32],
                st_bytes: transition(n, anchor, &nullifiers),
                anchor,
                nullifiers,
                attempts: 0,
                identity_nonce_finalized: false,
                identity_user_abandoned: false,
                anchor_height: Some(ANCHOR_HEIGHT),
            }
        })
        .collect()
}

/// The serialized transition of spend `n`: odd a shielded transfer, even an
/// unshield to a Core script, one action per nullifier.
fn transition(n: u8, anchor: [u8; 32], nullifiers: &[[u8; 32]]) -> Vec<u8> {
    use dpp::identity::core_script::CoreScript;
    use dpp::serialization::PlatformSerializable;
    use dpp::shielded::SerializedAction;
    use dpp::state_transition::StateTransition;
    use dpp::state_transition::shielded_transfer_transition::ShieldedTransferTransition;
    use dpp::state_transition::shielded_transfer_transition::v0::ShieldedTransferTransitionV0;
    use dpp::state_transition::shielded_withdrawal_transition::ShieldedWithdrawalTransition;
    use dpp::state_transition::shielded_withdrawal_transition::v0::ShieldedWithdrawalTransitionV0;
    let actions = (nullifiers.iter())
        .map(|nullifier| SerializedAction {
            nullifier: *nullifier,
            rk: [n; 32],
            cmx: [0x30 + n; 32],
            encrypted_note: vec![0x40 + n; 216],
            cv_net: [0x50 + n; 32],
            spend_auth_sig: [0x60 + n; 64],
        })
        .collect();
    let st = match n % 2 {
        1 => StateTransition::ShieldedTransfer(ShieldedTransferTransition::V0(
            ShieldedTransferTransitionV0 {
                actions,
                value_balance: 1_000,
                anchor,
                proof: vec![0x70; 512],
                binding_signature: [0x71; 64],
            },
        )),
        _ => StateTransition::ShieldedWithdrawal(ShieldedWithdrawalTransition::V0(
            ShieldedWithdrawalTransitionV0 {
                actions,
                unshielding_amount: 100_000_000,
                anchor,
                proof: vec![0x72; 512],
                binding_signature: [0x73; 64],
                core_fee_per_byte: 1,
                pooling: dpp::withdrawal::Pooling::Never,
                output_script: CoreScript::from_bytes(vec![0x76, 0xa9, 0x14]),
            },
        )),
    };
    st.serialize_to_bytes().unwrap()
}

/// What the library's re-send does first with a stored transition
/// (operations.rs:3243, `StateTransition::deserialize_from_bytes_trusted`;
/// a failure there clears the record as undecodable): it decodes, to a
/// transfer or an unshield spending the record's nullifiers against its
/// anchor, and encodes back to the same bytes.
fn assert_redrivable(redrive: &PendingRedrive) {
    use dpp::serialization::{PlatformDeserializableTrusted, PlatformSerializable};
    use dpp::state_transition::StateTransition;
    let st = StateTransition::deserialize_from_bytes_trusted(&redrive.st_bytes)
        .expect("the library would clear an undecodable record");
    let (actions, anchor) = match &st {
        StateTransition::ShieldedTransfer(t) => {
            let dpp::state_transition::shielded_transfer_transition::ShieldedTransferTransition::V0(
                v,
            ) = t;
            (&v.actions, v.anchor)
        }
        StateTransition::ShieldedWithdrawal(t) => {
            let dpp::state_transition::shielded_withdrawal_transition::ShieldedWithdrawalTransition::V0(v) = t;
            (&v.actions, v.anchor)
        }
        other => panic!("not a spend: {}", other.name()),
    };
    let spent: Vec<[u8; 32]> = actions.iter().map(|a| a.nullifier).collect();
    assert_eq!(spent, redrive.nullifiers);
    assert_eq!(anchor, redrive.anchor);
    assert_eq!(st.serialize_to_bytes().unwrap(), redrive.st_bytes);
}

fn subwallet(wallet: WalletId) -> SubwalletId {
    SubwalletId::new(wallet.0, dw_vault::SHIELDED_ACCOUNT)
}

/// Stores [`spends`] for `wallet` as the library's spend calls do.
async fn stash_spends(s: &Arc<NetworkSession>, wallet: WalletId) {
    let m = s.manager().unwrap();
    let coordinator = pool::coordinator(s, &m, None).await.unwrap();
    let mut store = coordinator.store().write().await;
    for r in spends() {
        reserve_and_record(&mut *store, subwallet(wallet), r);
    }
}

/// Reserves the notes of spend `r` against its anchor and saves its record,
/// as the library does before it asks the hook.
pub(super) fn reserve_and_record<S: ShieldedStore>(
    store: &mut S,
    id: SubwalletId,
    r: PendingRedrive,
) where
    S::Error: std::fmt::Debug,
{
    for n in &r.nullifiers {
        assert!(store.mark_pending(id, n).unwrap());
        (store.set_pending_spend(id, n, r.anchor, r.activity_id, r.anchor_height)).unwrap();
    }
    store.arm_redrive(id, r).unwrap();
}

/// What the library does with spend `r` the hook refused before its first
/// broadcast (operations.rs `settle_failed_spend`): its record retired and
/// its notes released in the store, its history row failed.
pub(super) fn refuse_undelivered<S: ShieldedStore>(
    store: &mut S,
    id: SubwalletId,
    r: &PendingRedrive,
) where
    S::Error: std::fmt::Debug,
{
    assert!(
        store
            .retire_undelivered_spend(id, &r.activity_id, &[])
            .unwrap()
    );
    for n in &r.nullifiers {
        store.clear_pending(id, n).unwrap();
    }
    history_row(store, id, r, ShieldedActivityStatus::Failed);
}

/// Saves spend `r`'s history row with `status`, as the library reports its
/// outcome.
pub(super) fn history_row<S: ShieldedStore>(
    store: &mut S,
    id: SubwalletId,
    r: &PendingRedrive,
    status: ShieldedActivityStatus,
) where
    S::Error: std::fmt::Debug,
{
    let entry = ShieldedActivityEntry {
        id: r.activity_id,
        kind: ShieldedActivityKind::Sent,
        direction: ShieldedDirection::Out,
        amount: 1_000,
        fee: None,
        counterparty: None,
        memo: None,
        block_height: None,
        status,
        created_at_ms: 0,
        min_note_position: None,
        note_cmxs: Vec::new(),
        spent_nullifiers: r.nullifiers.clone(),
    };
    store.save_activity(id, &entry).unwrap();
}

/// Stores [`spends`] for `wallet` and puts their dispatched artifacts in the
/// journal before pass admission.
fn store_spends(engine: &Engine, session: &Arc<NetworkSession>, wallet: WalletId) {
    store_spends_as(engine, session, wallet, ArtifactKind::Transfer);
}

/// [`store_spends`] with each artifact of `kind`.
fn store_spends_as(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    kind: ArtifactKind,
) {
    let (s, m) = (Arc::clone(session), session.manager().unwrap());
    engine.block_on(async move {
        stash_spends(&s, wallet).await;
        for r in spends() {
            s.leases
                .record_shielded_artifact(
                    wallet,
                    NewShieldedArtifact {
                        source_account: 0,
                        activity: r.activity_id,
                        origin: ArtifactOrigin::Dispatched,
                        st_hash: Some(Sha256::digest(&r.st_bytes).into()),
                        kind: Some(kind),
                        anchor: Some(r.anchor),
                        identity_id: matches!(
                            kind,
                            ArtifactKind::IdentityTopUp | ArtifactKind::IdentityCreate
                        )
                        .then_some([0x42; 32]),
                        selected: r.nullifiers.clone(),
                        published: r.nullifiers.clone(),
                    },
                )
                .await
                .unwrap();
        }
        s.ensure_background().await;
        assert!(pool::admit_pass(&s, &m).await.is_ok());
    });
}

/// What must outlive the close: the stored transitions, their
/// reservations, dispatched artifacts and the facade's pending rows.
#[derive(Debug, PartialEq)]
struct Kept {
    redrives: Vec<PendingRedrive>,
    reserved: Vec<StalePendingSpend>,
    artifacts: Vec<([u8; 32], [u8; 32], ArtifactStatus)>,
    unresolved: Vec<UnresolvedSpend>,
}

fn kept(engine: &Engine, session: &Arc<NetworkSession>, wallet: WalletId) -> Kept {
    let (s, m) = (Arc::clone(session), session.manager().unwrap());
    let (mut redrives, mut reserved) = engine.block_on(async move {
        let coordinator = pool::coordinator(&s, &m, None).await.unwrap();
        let store = coordinator.store().read().await;
        (
            store.pending_redrives(subwallet(wallet)).unwrap(),
            store.stale_pending_spends(subwallet(wallet)).unwrap(),
        )
    });
    redrives.sort_by_key(|r| r.activity_id);
    reserved.sort();
    let mut artifacts = engine.block_on(async {
        let mut rows = Vec::new();
        for r in spends() {
            let artifact = session
                .leases
                .shielded_artifact(wallet, r.activity_id)
                .await
                .unwrap()
                .unwrap();
            rows.push((
                artifact.activity,
                artifact.st_hash.unwrap(),
                artifact.status,
            ));
        }
        rows
    });
    artifacts.sort_by_key(|a| a.0);
    let mut unresolved = engine
        .block_on(on_pool(session, wallet, |_, lib| async move {
            Ok(pool::ShieldedLib::unresolved(&lib).await?)
        }))
        .unwrap();
    unresolved.sort_by(|a, b| a.activity_id.cmp(&b.activity_id));
    Kept {
        redrives,
        reserved,
        artifacts,
        unresolved,
    }
}

/// [`Kept`] right after [`store_spends`].
fn expected() -> Kept {
    let redrives = spends();
    let mut reserved: Vec<StalePendingSpend> = (redrives.iter())
        .flat_map(|r| {
            (r.nullifiers.iter()).map(|n| (*n, r.anchor, Some(r.activity_id), r.anchor_height))
        })
        .collect();
    reserved.sort();
    let hash = |st: &[u8]| -> [u8; 32] { Sha256::digest(st).into() };
    Kept {
        artifacts: redrives
            .iter()
            .map(|r| (r.activity_id, hash(&r.st_bytes), ArtifactStatus::Registered))
            .collect(),
        unresolved: (redrives.iter())
            .map(|r| UnresolvedSpend {
                activity_id: hex::encode(r.activity_id),
                transition: hex::encode(hash(&r.st_bytes)),
                attempts: 0,
            })
            .collect(),
        reserved,
        redrives,
    }
}

/// Close Wallet and an in-app close (the network switch's) are refused
/// while a spend is unresolved, and leave everything of it as it was; so
/// does any removal but the user's. Refused before their first broadcast
/// (the library retires each record and frees its notes), they hold
/// nothing of the library's. A spend stored under the hook and not sent
/// yet holds again; refused before its first broadcast, the failed rows
/// hold the wallet until a pass reads them into the journal.
#[test]
fn close_wallet_and_the_network_close_are_refused_while_a_spend_is_unresolved() {
    let dir = dw_testutil::private_tempdir();
    let engine = engine_at(dir.path());
    let (session, wallet) = first_launch(&engine);
    store_spends(&engine, &session, wallet);
    assert_eq!(kept(&engine, &session, wallet), expected());

    let unloaded = engine.block_on(session.unload_wallet(wallet));
    assert!(
        matches!(unloaded, Err(EngineError::ShieldedSpendUnresolved)),
        "{unloaded:?}"
    );
    assert_eq!(
        unloaded.unwrap_err().to_string(),
        "a shielded payment is still being confirmed; wait, or quit and reopen the app"
    );
    assert!(session.require_wallet(&wallet).is_ok(), "still loaded");
    let closed = engine.block_on(engine.close_network(DashNetwork::Regtest));
    assert!(
        matches!(closed, Err(EngineError::ShieldedSpendUnresolved)),
        "{closed:?}"
    );
    assert!(
        engine
            .block_on(engine.session(&DashNetwork::Regtest))
            .is_some()
    );
    assert!(session.live().is_ok(), "the session stays open");
    // The restore's rollback takes the same refusal.
    let manager = session.manager().unwrap();
    let s = Arc::clone(&session);
    let removed = engine.block_on(async move {
        (s.platform
            .remove_from_manager(&s.leases, &manager, &s.live().unwrap().appdb, wallet))
        .await
    });
    assert!(matches!(removed, Err(EngineError::ShieldedSpendUnresolved)));
    assert_eq!(kept(&engine, &session, wallet), expected());

    // The hook refuses both before their first broadcast.
    let (s, m) = (Arc::clone(&session), session.manager().unwrap());
    let coordinator = engine.block_on(pool::coordinator(&s, &m, None)).unwrap();
    let c = Arc::clone(&coordinator);
    engine.block_on(async move {
        let mut store = c.store().write().await;
        for r in spends() {
            refuse_undelivered(&mut *store, subwallet(wallet), &r);
        }
        assert!(
            store
                .pending_redrives(subwallet(wallet))
                .unwrap()
                .is_empty()
        );
        assert!(
            store
                .stale_pending_spends(subwallet(wallet))
                .unwrap()
                .is_empty()
        );
    });

    // A hooked spend, stored and not sent yet, holds until the hook's
    // refusal resolves it.
    let mut unsent = spends().remove(0);
    unsent.activity_id = [3; 32];
    unsent.nullifiers = vec![[0x13; 32]];
    let c = Arc::clone(&coordinator);
    let stored = unsent.clone();
    engine.block_on(async move {
        reserve_and_record(&mut *c.store().write().await, subwallet(wallet), stored);
    });
    let unloaded = engine.block_on(session.unload_wallet(wallet));
    assert!(
        matches!(unloaded, Err(EngineError::ShieldedSpendUnresolved)),
        "{unloaded:?}"
    );
    let c = Arc::clone(&coordinator);
    engine.block_on(async move {
        refuse_undelivered(&mut *c.store().write().await, subwallet(wallet), &unsent);
    });
    drop(coordinator);
    // The failed rows hold the wallet until a pass reads them.
    let unloaded = engine.block_on(session.unload_wallet(wallet));
    assert!(
        matches!(unloaded, Err(EngineError::ShieldedSpendUnresolved)),
        "{unloaded:?}"
    );
    let (s, m) = (Arc::clone(&session), session.manager().unwrap());
    assert!(engine.block_on(async move { pool::guarded_pass(&s, &m, true).await }));
    engine.block_on(session.unload_wallet(wallet)).unwrap();
    assert!(
        engine
            .block_on(engine.close_network(DashNetwork::Regtest))
            .unwrap()
    );
}

/// Own review r1, minors 1-3: a shielded call of the wallet in flight (here
/// its guards, as a send holds them from its quote to its record: the close
/// preflight's read side, then the wallet's lock) refuses the network close, and Close Wallet waits for it to end; a spend it stored
/// meanwhile then refuses the unload, which leaves the wallet loaded with
/// its background lease (the passes are not held back).
#[test]
fn a_close_waits_for_or_refuses_a_shielded_call_in_flight() {
    let dir = dw_testutil::private_tempdir();
    let engine = engine_at(dir.path());
    let (session, wallet) = first_launch(&engine);
    assert!(bind(&engine, &session, wallet));
    engine.block_on(session.ensure_background());
    assert!(session.leases.background(&wallet).is_some());

    let signing = engine.block_on(session.platform.close_preflight.read());
    let spending = engine.block_on(pool::wallet_lock(&session, wallet).lock_owned());
    let closed = engine.block_on(engine.close_network(DashNetwork::Regtest));
    assert!(
        matches!(closed, Err(EngineError::ShieldedSpendUnresolved)),
        "{closed:?}"
    );
    let (tx, rx) = std::sync::mpsc::channel();
    let s = Arc::clone(&session);
    session.rt.spawn(async move {
        let _ = tx.send(s.unload_wallet(wallet).await);
    });
    assert!(
        rx.recv_timeout(Duration::from_millis(300)).is_err(),
        "Close Wallet did not wait for the call"
    );
    // The call stores its spend, then ends.
    store_spends(&engine, &session, wallet);
    drop(spending);
    drop(signing);
    let unloaded = rx.recv_timeout(Duration::from_secs(30)).unwrap();
    assert!(
        matches!(unloaded, Err(EngineError::ShieldedSpendUnresolved)),
        "{unloaded:?}"
    );
    assert!(session.require_wallet(&wallet).is_ok(), "still loaded");
    assert_eq!(kept(&engine, &session, wallet), expected());
    assert!(session.leases.background(&wallet).is_some());
}

/// E1 r2 R2-3: an in-app close (a network switch's) checks the wallets,
/// then commits; no signing shielded call may start in between. With two
/// wallets the close pauses after its first wallet's check, and a send of
/// that wallet starts then (a body that stores spends as the library's
/// send does). It waits for the close and then finds the session closed:
/// the close reports success with nothing left unresolved, the network
/// reopens in this process (no wallet was kept loaded), and no spend was
/// stored. A close refused instead would have to keep the session open
/// with the spend; either way no switch reports success over a spend.
#[test]
fn a_spend_started_during_the_close_check_waits_and_finds_the_session_closed() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = dw_testutil::private_tempdir();
    let engine = engine_at(dir.path());
    let (session, first) = first_launch(&engine);
    let second = engine
        .block_on(session.import_wallet(
            Zeroizing::new(OTHER_PHRASE.as_bytes().to_vec()),
            Zeroizing::new(Vec::new()),
            ImportOptions {
                birth_height: Some(0),
                core_compat: false,
                ..Default::default()
            },
        ))
        .unwrap();
    let (reached_tx, reached) = tokio::sync::oneshot::channel();
    let (resume, resume_rx) = tokio::sync::oneshot::channel();
    *session.platform.close_check_pause.lock().unwrap() = Some(pool::CheckPause {
        reached: reached_tx,
        resume: resume_rx,
    });
    let ran = Arc::new(AtomicBool::new(false));
    let (closed, called) = std::thread::scope(|scope| {
        let closing = scope.spawn(|| engine.block_on(engine.close_network(DashNetwork::Regtest)));
        let checked = engine.block_on(reached).unwrap();
        assert!([first, second].contains(&checked));
        // The checked wallet's send starts.
        let (done, done_rx) = std::sync::mpsc::channel();
        let (s, r) = (Arc::clone(&session), Arc::clone(&ran));
        session.rt.spawn(async move {
            let called = pool::on_pool_signing(&s, checked, move |s, _| async move {
                r.store(true, Ordering::SeqCst);
                stash_spends(&s, checked).await;
                Ok(())
            })
            .await;
            let _ = done.send(called);
        });
        // Long enough for the send to run, were it admitted.
        let early = done_rx.recv_timeout(Duration::from_secs(3)).ok();
        resume.send(()).unwrap();
        let closed = closing.join().unwrap();
        let called =
            early.unwrap_or_else(|| done_rx.recv_timeout(Duration::from_secs(30)).unwrap());
        (closed, called)
    });
    assert!(matches!(closed, Ok(true)), "{closed:?}");
    assert!(
        !ran.load(Ordering::SeqCst),
        "no spend started after the check"
    );
    assert!(
        called.is_err(),
        "the send found the session closed: {called:?}"
    );

    // Nothing unresolved was left behind, and the network reopens.
    let session = open(&engine);
    let (s, m) = (Arc::clone(&session), session.manager().unwrap());
    let stored = engine.block_on(async move {
        let coordinator = pool::coordinator(&s, &m, None).await.unwrap();
        let store = coordinator.store().read().await;
        let mut stored = store.pending_redrives(subwallet(first)).unwrap();
        stored.extend(store.pending_redrives(subwallet(second)).unwrap());
        stored
    });
    assert!(stored.is_empty(), "{stored:?}");
}

/// E1 r3 m1: the shielded coordinator's first configuration rehydrates
/// every stored spend, so it is admitted as a wallet load is. Between the
/// close's check and its commit (here paused after the wallet's check) a
/// configuration, as the supervisor's start or a status call would run it,
/// is refused as `network_not_open` and leaves the coordinator
/// unconfigured; the close then commits with nothing kept, and the network
/// reopens in this process.
#[test]
fn a_coordinator_setup_during_the_close_check_is_refused() {
    let dir = dw_testutil::private_tempdir();
    let engine = engine_at(dir.path());
    // A wallet no shielded call has used yet: the coordinator is not
    // configured (a bind would configure it).
    let session = open(&engine);
    engine
        .block_on(session.vault_op(|v| v.create(Some(PASS))))
        .unwrap();
    engine
        .block_on(session.adopt_signing_window_default())
        .unwrap();
    let wallet = engine
        .block_on(session.import_wallet(
            Zeroizing::new(PHRASE.as_bytes().to_vec()),
            Zeroizing::new(Vec::new()),
            ImportOptions {
                birth_height: Some(0),
                core_compat: false,
                ..Default::default()
            },
        ))
        .unwrap();
    let manager = session.manager().unwrap();
    assert!(
        engine.block_on(manager.shielded_coordinator()).is_none(),
        "the coordinator opens on first use"
    );
    let (reached_tx, reached) = tokio::sync::oneshot::channel();
    let (resume, resume_rx) = tokio::sync::oneshot::channel();
    *session.platform.close_check_pause.lock().unwrap() = Some(pool::CheckPause {
        reached: reached_tx,
        resume: resume_rx,
    });
    let (closed, configured) = std::thread::scope(|scope| {
        let closing = scope.spawn(|| engine.block_on(engine.close_network(DashNetwork::Regtest)));
        assert_eq!(engine.block_on(reached).unwrap(), wallet);
        let (s, m) = (Arc::clone(&session), Arc::clone(&manager));
        // A close that is no switch's does not keep it waiting.
        let configured = engine.block_on(async move {
            tokio::time::timeout(Duration::from_secs(10), pool::coordinator(&s, &m, None))
                .await
                .map(|open| open.map(drop))
        });
        resume.send(()).unwrap();
        (closing.join().unwrap(), configured)
    });
    assert!(
        matches!(
            configured,
            Ok(Err(super::errors::PlatformError::NetworkNotOpen))
        ),
        "{configured:?}"
    );
    assert!(engine.block_on(manager.shielded_coordinator()).is_none());
    assert!(matches!(closed, Ok(true)), "{closed:?}");
    drop(manager);
    let session = open(&engine);
    assert!(session.require_wallet(&wallet).is_ok());
}

fn close_waits_for_load(engine: &Engine, session: &NetworkSession) {
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    loop {
        let probe = engine.block_on(async {
            tokio::time::timeout(
                Duration::from_millis(50),
                session.platform.wallet_loads.read(),
            )
            .await
        });
        if probe.is_err() {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the close never waited for the load"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// E1 r2, the owner on checkpoint 2: a wallet load in flight is no
/// shielded payment. An in-app close waits for it (here its admission,
/// held as a load holds it) up to `CLOSE_LOAD_WAIT`, then goes ahead once
/// it ends; past the bound it is refused as `wallet`, "a wallet is still
/// opening", the session left open, never `shielded_spend_unresolved`.
/// The wait holds no engine-wide lock (review m4), and a quit during it
/// leaves the close nothing to close.
#[test]
fn a_close_waits_for_a_wallet_load_and_never_calls_it_a_payment() {
    let dir = dw_testutil::private_tempdir();
    let engine = engine_at(dir.path());
    let (session, _) = first_launch(&engine);
    let close = || engine.block_on(engine.close_network(DashNetwork::Regtest));

    // A load longer than the bound.
    let loading = engine.block_on(session.platform.wallet_loads.read());
    let closed = close();
    drop(loading);
    match &closed {
        Err(e @ EngineError::Wallet(_)) => {
            assert_eq!(e.code(), "wallet");
            assert!(e.to_string().contains("a wallet is still opening"), "{e}");
        }
        other => panic!("{other:?}"),
    }
    assert!(session.live().is_ok(), "the session stays open");

    // A load that ends within it: the close waits, then goes ahead.
    *session.close_load_wait.lock().unwrap() = Some(Duration::from_secs(60));
    let loading = engine.block_on(session.platform.wallet_loads.read());
    let closed = std::thread::scope(|scope| {
        let closing = scope.spawn(close);
        close_waits_for_load(&engine, &session);
        assert!(!closing.is_finished(), "the close waits for the load");
        // The wait holds no engine-wide lock: lookups (and opens, quit)
        // go on meanwhile.
        let (found, looked_up) = std::sync::mpsc::channel();
        let engine = &engine;
        scope.spawn(move || {
            let _ = found.send(
                engine
                    .block_on(engine.session(&DashNetwork::Regtest))
                    .is_some(),
            );
        });
        assert_eq!(
            looked_up.recv_timeout(Duration::from_secs(1)),
            Ok(true),
            "the lookup waited for the close"
        );
        drop(loading);
        closing.join().unwrap()
    });
    assert!(matches!(closed, Ok(true)), "{closed:?}");

    // A quit during the wait: the close finds nothing left to close.
    let session = open(&engine);
    *session.close_load_wait.lock().unwrap() = Some(Duration::from_secs(60));
    let loading = engine.block_on(session.platform.wallet_loads.read());
    let closed = std::thread::scope(|scope| {
        let closing = scope.spawn(close);
        close_waits_for_load(&engine, &session);
        engine.block_on(engine.shutdown()).unwrap();
        drop(loading);
        closing.join().unwrap()
    });
    assert!(matches!(closed, Ok(false)), "{closed:?}");
}

/// The quitting half of the next test, run in a child process: the first
/// launch stores the spends and issues a receive address, then quits
/// (`Engine::shutdown`, the app's quit) and exits at once, so nothing is
/// dropped after the quit (the kill-after-quit check of DEC-1046 (b)).
#[test]
#[ignore = "the child process of a_quit_keeps_unresolved_spends_for_the_next_launch"]
fn quit_with_unresolved_spends_child() {
    let Some(root) = std::env::var_os(QUIT_ROOT) else {
        return;
    };
    let engine = engine_at(Path::new(&root));
    let (session, wallet) = first_launch(&engine);
    store_spends(&engine, &session, wallet);
    let other = cancelled_wallet(&engine, &session);
    std::fs::write(Path::new(&root).join("other"), other.to_string()).unwrap();
    let address = engine
        .block_on(session.next_receive_address(wallet, Some("before the quit".into())))
        .unwrap();
    std::fs::write(Path::new(&root).join("address"), &address.address).unwrap();
    std::fs::write(Path::new(&root).join("wallet"), wallet.to_string()).unwrap();
    engine.block_on(engine.shutdown()).unwrap();
    std::process::exit(0);
}

/// DEC-1046 (a) and (b): a quit with two unresolved spends (a transfer
/// and an unshield), then a relaunch. The stored transitions are byte for
/// byte the ones signed, their nullifiers are reserved again, the journal
/// still names them by hash, the facade lists them pending, and the first
/// admitted pass hands the library those identical bytes to re-send
/// (`redrive_pending_spends`, operations.rs:3212-3257, deserializes
/// `st_bytes` and broadcasts them). The re-send (coordinator.rs:1431)
/// comes after the pass scanned the notes (coordinator.rs:1381-1391),
/// which no local transport can answer, so
/// the test stops at the re-send's first step: each record decodes as
/// operations.rs:3243 does, to the signed transfer or unshield of its
/// nullifiers, and a real (offline) pass leaves every record, reservation
/// and attempt count as it was; nothing is signed or selected again.
/// What the quit left is committed in every store and outlives the
/// quitting process, which exited without dropping anything: the viewing
/// key in wallet.sqlite (bound again with the vault locked), the address
/// book in app.sqlite, the spends in the shielded store and their records
/// in the dispatch journal. A second wallet whose only spend's first send
/// failed after its record was saved is kept too: its record is still on
/// disk, not purged as a removal leaves it.
#[test]
fn a_quit_keeps_unresolved_spends_for_the_next_launch() {
    let dir = dw_testutil::private_tempdir();
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "platform::shielded_close_tests::quit_with_unresolved_spends_child",
            "--exact",
            "--ignored",
            "--test-threads=1",
        ])
        .env(QUIT_ROOT, dir.path())
        .output()
        .unwrap();
    assert!(
        child.status.success(),
        "the quitting process failed: {}",
        String::from_utf8_lossy(&child.stderr)
    );
    let address = std::fs::read_to_string(dir.path().join("address")).unwrap();
    let other: WalletId = (std::fs::read_to_string(dir.path().join("other")).unwrap())
        .parse()
        .unwrap();

    let engine = engine_at(dir.path());
    let session = open(&engine);
    assert_eq!(stored_rows(&session, other), [[5; 32]]);
    let wallet: WalletId = (std::fs::read_to_string(dir.path().join("wallet")).unwrap())
        .parse()
        .unwrap();
    assert!(session.vault.lock_state() != dw_vault::LockState::Unlocked);
    assert!(bind(&engine, &session, wallet), "bound from wallet.sqlite");
    let book = engine
        .block_on(session.address_book(wallet, Some(crate::BookPurpose::Receive), None))
        .unwrap();
    assert!(book.iter().any(|e| e.address == address), "{book:?}");
    engine
        .block_on(session.vault_op(|v| v.unlock(PASS, UnlockScope::Full)))
        .unwrap();
    assert_eq!(kept(&engine, &session, wallet), expected());

    // The first pass admitted after the relaunch carries the same bytes.
    let (s, m) = (Arc::clone(&session), session.manager().unwrap());
    engine.block_on(async move {
        s.ensure_background().await;
        let coordinator = pool::admit_pass(&s, &m).await.unwrap();
        let mut stored = (coordinator.store().read().await)
            .pending_redrives_for_wallet(wallet.0)
            .unwrap();
        stored.sort_by_key(|(_, r)| r.activity_id);
        let stored: Vec<PendingRedrive> = stored.into_iter().map(|(_, r)| r).collect();
        assert_eq!(stored, spends());
        stored.iter().for_each(assert_redrivable);
        // A real pass (offline here: the anchors' prefetch gives none,
        // coordinator.rs:1369, and the note scan fails, so the pass ends
        // at :1391, before the re-send at :1431) leaves them as they were.
        assert!(pool::guarded_pass(&s, &m, true).await, "the pass ran");
    });
    assert_eq!(kept(&engine, &session, wallet), expected());
}

/// Imports the second wallet and stores a spend of it whose first send
/// failed after its record was saved: the library keeps the record and its
/// reservations (operations.rs `settle_failed_spend`, `ShieldedSpendUnconfirmed`).
fn cancelled_wallet(engine: &Engine, session: &Arc<NetworkSession>) -> WalletId {
    let other = engine
        .block_on(session.import_wallet(
            Zeroizing::new(OTHER_PHRASE.as_bytes().to_vec()),
            Zeroizing::new(Vec::new()),
            ImportOptions {
                birth_height: Some(0),
                ..Default::default()
            },
        ))
        .unwrap();
    assert!(bind(engine, session, other));
    let (s, m) = (Arc::clone(session), session.manager().unwrap());
    engine.block_on(async move {
        let coordinator = pool::coordinator(&s, &m, None).await.unwrap();
        let mut store = coordinator.store().write().await;
        let mut r = spends().remove(0);
        r.activity_id = [5; 32];
        reserve_and_record(&mut *store, subwallet(other), r);
        assert_eq!(store.pending_redrives(subwallet(other)).unwrap().len(), 1);
    });
    other
}

/// The activities of `wallet`'s spend records on disk
/// (`shielded_pending_spends`), read raw.
fn stored_rows(session: &NetworkSession, wallet: WalletId) -> Vec<[u8; 32]> {
    let path = session.data_dir().join(pool::SHIELDED_DB_FILE);
    let db = rusqlite::Connection::open(path).unwrap();
    let mut rows = db
        .prepare("SELECT activity_id FROM shielded_pending_spends WHERE wallet_id = ?1")
        .unwrap();
    rows.query_map([&wallet.0[..]], |r| r.get::<_, [u8; 32]>(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// DEC-1057: the marker of a spend whose record the library lost: its
/// activity, anchor and two nullifiers.
pub(super) const MARKED: [u8; 32] = [9; 32];
pub(super) const MARKED_NULLIFIERS: [[u8; 32]; 2] = [[41; 32], [42; 32]];

/// Writes [`MARKED`] for `wallet` as a spend whose library record failed
/// does (`shielded_pool::mark_unrecorded`).
pub(super) fn mark(engine: &Engine, session: &Arc<NetworkSession>, wallet: WalletId) {
    engine
        .block_on(session.leases.record_unrecorded_spend(
            wallet,
            MARKED,
            [7; 32],
            MARKED_NULLIFIERS.to_vec(),
        ))
        .unwrap();
}

pub(super) fn markers(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    wallet: WalletId,
) -> Vec<[u8; 32]> {
    (engine
        .block_on(session.leases.unrecorded_spends(wallet))
        .unwrap())
    .into_iter()
    .map(|m| m.activity)
    .collect()
}

/// What the library's persister receives from a proved scan (sync.rs:761-777)
/// or a spend's proved result (operations.rs:2847-2854): `nullifiers` of
/// `wallet`'s account seen spent, through the session's store, the tap.
pub(super) fn spent_seen(session: &Arc<NetworkSession>, wallet: WalletId, nullifiers: &[[u8; 32]]) {
    use platform_wallet::changeset::{
        PlatformWalletChangeSet, PlatformWalletPersistence, ShieldedChangeSet,
    };
    let mut shielded = ShieldedChangeSet::default();
    shielded
        .nullifiers_spent
        .insert(subwallet(wallet), nullifiers.to_vec());
    let changeset = PlatformWalletChangeSet {
        shielded: Some(shielded),
        ..Default::default()
    };
    (session.live().unwrap().store)
        .store(wallet.0, changeset)
        .unwrap();
}

/// DEC-1057: a marked spend refuses Close Wallet, the network close and
/// the restore's rollback as a stored one does. Its nullifiers seen spent
/// one at a time through the store's tap: the first leaves it (a partial
/// set clears nothing), and so does another wallet's report of both; the
/// last clears it, and the wallet closes.
#[test]
fn a_marked_spend_refuses_the_close_until_a_scan_finds_all_its_notes_spent() {
    let dir = dw_testutil::private_tempdir();
    let engine = engine_at(dir.path());
    let (session, wallet) = first_launch(&engine);
    mark(&engine, &session, wallet);
    assert_eq!(markers(&engine, &session, wallet), [MARKED]);

    let unloaded = engine.block_on(session.unload_wallet(wallet));
    assert!(
        matches!(unloaded, Err(EngineError::ShieldedSpendUnresolved)),
        "{unloaded:?}"
    );
    assert!(session.require_wallet(&wallet).is_ok(), "still loaded");
    let closed = engine.block_on(engine.close_network(DashNetwork::Regtest));
    assert!(
        matches!(closed, Err(EngineError::ShieldedSpendUnresolved)),
        "{closed:?}"
    );
    assert!(session.live().is_ok(), "the session stays open");
    let manager = session.manager().unwrap();
    let s = Arc::clone(&session);
    let removed = engine.block_on(async move {
        (s.platform
            .remove_from_manager(&s.leases, &manager, &s.live().unwrap().appdb, wallet))
        .await
    });
    assert!(
        matches!(removed, Err(EngineError::ShieldedSpendUnresolved)),
        "{removed:?}"
    );

    spent_seen(&session, wallet, &MARKED_NULLIFIERS[..1]);
    assert_eq!(markers(&engine, &session, wallet), [MARKED], "partial");
    let other = WalletId([3; 32]);
    let mut changeset_of_other = MARKED_NULLIFIERS.to_vec();
    changeset_of_other.push([43; 32]);
    {
        use platform_wallet::changeset::{
            PlatformWalletChangeSet, PlatformWalletPersistence, ShieldedChangeSet,
        };
        // Keyed by the other wallet's account: not this wallet's notes.
        let mut shielded = ShieldedChangeSet::default();
        shielded
            .nullifiers_spent
            .insert(subwallet(other), changeset_of_other);
        let changeset = PlatformWalletChangeSet {
            shielded: Some(shielded),
            ..Default::default()
        };
        let _ = (session.live().unwrap().store).store(wallet.0, changeset);
    }
    assert_eq!(markers(&engine, &session, wallet), [MARKED], "another's");
    spent_seen(&session, wallet, &MARKED_NULLIFIERS[1..]);
    assert!(markers(&engine, &session, wallet).is_empty(), "all spent");

    engine.block_on(session.unload_wallet(wallet)).unwrap();
    assert!(
        engine
            .block_on(engine.close_network(DashNetwork::Regtest))
            .unwrap()
    );
}

/// DEC-1057 and Q86 Q-PURGE C2: the user's removal (under its wipe grant)
/// of a wallet with a marked spend is refused as Close Wallet is, a hold a
/// confirmation alone does not clear; the wallet and its marker stay.
#[test]
fn the_users_removal_is_refused_while_a_spend_is_marked() {
    let dir = dw_testutil::private_tempdir();
    let engine = engine_at(dir.path());
    let (session, wallet) = first_launch(&engine);
    mark(&engine, &session, wallet);
    let wipe = (session.vault).authorize(
        dw_vault::GrantPurpose::Wipe,
        Some(&wallet.0),
        dw_vault::Credential::Passphrase(PASS),
    );
    let wipe = wipe.unwrap().id;
    let removed = engine.block_on(session.remove_wallet(wallet, wipe.clone()));
    assert!(
        matches!(
            removed,
            Err(EngineError::ShieldedSpendHeld(
                crate::ShieldedHold::CarriedOver
            ))
        ),
        "{removed:?}"
    );
    assert!(session.require_wallet(&wallet).is_ok(), "still loaded");
    assert!(
        (session.vault)
            .check_grant(&wipe, dw_vault::GrantKind::Wipe, Some(&wallet.0))
            .is_ok(),
        "the grant is not redeemed"
    );
    assert!(session.vault.has_wallet_secret(&wallet.0), "its seed stays");
    assert_eq!(markers(&engine, &session, wallet), [MARKED]);
}

/// The quitting half of the next test, run in a child process: the first
/// launch marks a spend (DEC-1057), then quits and exits at once.
#[test]
#[ignore = "the child process of a_marked_spend_needs_a_confirmation_after_a_relaunch"]
fn quit_with_a_marked_spend_child() {
    let Some(root) = std::env::var_os(QUIT_ROOT) else {
        return;
    };
    let engine = engine_at(Path::new(&root));
    let (session, wallet) = first_launch(&engine);
    mark(&engine, &session, wallet);
    std::fs::write(Path::new(&root).join("wallet"), wallet.to_string()).unwrap();
    engine.block_on(engine.shutdown()).unwrap();
    std::process::exit(0);
}

/// DEC-1057 after a relaunch: the marker outlived the quitting process.
/// The status names it; Close Wallet is refused; a send and an unshield
/// are refused with `shielded.unrecorded_spend` unless confirmed, before
/// any quote (here the quotes' own refusals, an unsynced account's and an
/// amount below the withdrawal minimum, show the confirmed calls got past
/// it); a shield is not gated.
#[test]
fn a_marked_spend_needs_a_confirmation_after_a_relaunch() {
    marked_spend_after_a_relaunch(true, |confirmed| {
        if confirmed {
            // The quotes' own refusals.
            ("shielded.not_synced", "shielded.below_minimum")
        } else {
            ("shielded.unrecorded_spend", "shielded.unrecorded_spend")
        }
    });
}

/// [`a_marked_spend_needs_a_confirmation_after_a_relaunch`] while key set
/// spends are off: the status names the marker and Close Wallet is refused;
/// a send and an unshield are `platform.unavailable`, confirmed or not; a
/// shield is not gated by the marker. The receive address is read with
/// spends on, since with them off it is refused too.
#[test]
fn a_marked_spend_after_a_relaunch_holds_the_close_and_every_spend_is_unavailable() {
    marked_spend_after_a_relaunch(false, |_| ("platform.unavailable", "platform.unavailable"));
}

/// The relaunch after [`quit_with_a_marked_spend_child`], with key set
/// spends `on`, and what a send and an unshield answer, confirmed or not.
fn marked_spend_after_a_relaunch(on: bool, want: impl Fn(bool) -> (&'static str, &'static str)) {
    let dir = dw_testutil::private_tempdir();
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "platform::shielded_close_tests::quit_with_a_marked_spend_child",
            "--exact",
            "--ignored",
            "--test-threads=1",
        ])
        .env(QUIT_ROOT, dir.path())
        .output()
        .unwrap();
    assert!(
        child.status.success(),
        "the quitting process failed: {}",
        String::from_utf8_lossy(&child.stderr)
    );
    let engine = engine_at(dir.path());
    let session = open(&engine);
    pool::force_keyset_spends(&session, on);
    let wallet: WalletId = (std::fs::read_to_string(dir.path().join("wallet")).unwrap())
        .parse()
        .unwrap();
    engine
        .block_on(session.vault_op(|v| v.unlock(PASS, UnlockScope::Full)))
        .unwrap();
    assert!(bind(&engine, &session, wallet));
    let dp = session.dashpay(wallet);

    let status = engine.block_on(dp.shielded_status()).unwrap();
    assert_eq!(
        status.unrecorded_spends,
        [super::shielded::UnrecordedSpend {
            activity_id: hex::encode(MARKED),
            since: status.unrecorded_spends[0].since,
        }]
    );
    assert!(status.unrecorded_spends[0].since > 0);
    let unloaded = engine.block_on(session.unload_wallet(wallet));
    assert!(
        matches!(unloaded, Err(EngineError::ShieldedSpendUnresolved)),
        "{unloaded:?}"
    );

    pool::force_keyset_spends(&session, true);
    let to = engine
        .block_on(dp.shielded_receive_address())
        .unwrap()
        .address;
    pool::force_keyset_spends(&session, on);
    let code = |r: Result<super::shielded::ShieldedSpendOutcome, super::ShieldedError>| {
        r.unwrap_err().code()
    };
    let payment = PlatformPayment::shielded(&to, 1_000);
    session.bind_platform_grant(wallet, "sends", payment);
    for confirmed in [false, true] {
        let sent = engine.block_on(dp.shielded_send(
            to.clone(),
            1_000,
            None,
            "sends".into(),
            crate::platform::ShieldedSendOptions {
                confirm_unrecorded: confirmed,
                tip: None,
                invoice: None,
                accept_earlier: Vec::new(),
            },
            None,
        ));
        let unshielded = engine.block_on(dp.unshield_to_core(
            1_000,
            None,
            "g".into(),
            confirmed,
            crate::platform::MovePurpose::Own,
            None,
        ));
        assert_eq!((code(sent), code(unshielded)), want(confirmed));
    }
    let shield = engine
        .block_on(dp.shield_quote(crate::platform::FundAmount::Duffs { duffs: 100_000 }))
        .unwrap_err();
    assert_ne!(shield.code(), "shielded.unrecorded_spend", "{shield:?}");
}

/// #644: a payment to someone else from Shielded or from an identity takes only
/// the grant issued for it: one issued for no payment, or for another address or
/// amount, is refused unused. Its own passes that check. A move inside the wallet
/// takes none issued for a payment.
#[test]
fn a_spend_to_someone_else_takes_only_the_grant_issued_for_it() {
    use super::{MoveFor, MovePurpose, ShieldedMoveTo, WithdrawAmount};
    const PAY: u64 = 1_000;
    let dir = dw_testutil::private_tempdir();
    let engine = engine_at(dir.path());
    let (session, wallet) = first_launch(&engine);
    pool::force_keyset_spends(&session, true);
    let dp = session.dashpay(wallet);
    let pool_address = engine
        .block_on(dp.shielded_receive_address())
        .unwrap()
        .address;
    let own = || {
        let next = session.next_receive_address(wallet, None);
        engine.block_on(next).unwrap().address
    };
    let (own_core, other_own) = (own(), own());
    let core = dashcore::Address::p2pkh(
        &dashcore::PublicKey::from_slice(&[2; 33]).unwrap(),
        dashcore::Network::Regtest,
    )
    .to_string();
    let me = "4".repeat(44);
    let all = WithdrawAmount::QuotedAll {
        credits: PAY,
        max_credits: 2 * PAY,
    };
    let some = WithdrawAmount::Credits { credits: PAY };
    let other_quote = WithdrawAmount::QuotedAll {
        credits: PAY,
        max_credits: 2 * PAY + 1,
    };
    let grant = || {
        let purpose = dw_vault::GrantPurpose::PlatformOp {
            max_duffs: 0,
            max_credits: 4 * PAY,
        };
        let credential = dw_vault::Credential::Passphrase(PASS);
        (session.vault)
            .authorize(purpose, Some(&wallet.0), credential)
            .unwrap()
            .id
    };
    let unused = |grant: &str| {
        (session.vault)
            .check_grant(grant, dw_vault::GrantKind::PlatformOp, Some(&wallet.0))
            .is_ok()
    };
    let withdrawal = |to: &str, amount| PlatformPayment::withdrawal(&me, to, amount).unwrap();
    let send = |g: &str| {
        let call = dp.shielded_send(
            pool_address.clone(),
            PAY,
            None,
            g.into(),
            Default::default(),
            None,
        );
        engine.block_on(call).unwrap_err().code()
    };
    let unshield = |to: Option<&String>, g: &str| {
        let call = dp.unshield_to_core(PAY, to.cloned(), g.into(), false, MovePurpose::Own, None);
        engine.block_on(call).unwrap_err().code()
    };
    let withdraw = |g: &str| {
        let call = dp.withdraw(me.clone(), core.clone(), all, g.into());
        engine.block_on(call).unwrap_err().code()
    };
    type Spend<'a> = (&'a dyn Fn(&str) -> &'static str, PlatformPayment);
    let spends: [Spend; 3] = [
        (&send, PlatformPayment::shielded(&pool_address, PAY)),
        (
            &|g| unshield(Some(&core), g),
            PlatformPayment::core(&core, PAY),
        ),
        (&withdraw, withdrawal(&core, all)),
    ];
    let others = [
        PlatformPayment::shielded("other", PAY),
        PlatformPayment::shielded(&pool_address, PAY + 1),
        PlatformPayment::core("other", PAY),
        PlatformPayment::core(&core, PAY + 1),
        withdrawal("other", all),
        withdrawal(&core, some),
        withdrawal(&core, WithdrawAmount::All),
        withdrawal(&core, other_quote),
    ];
    for (spend, own) in &spends {
        let unnamed = grant();
        assert_eq!(spend(&unnamed), "platform.grant_invalid", "{own:?}");
        assert!(unused(&unnamed));
        for payment in others.iter().chain(spends.iter().map(|(_, p)| p)) {
            let named = grant();
            session.bind_platform_grant(wallet, &named, payment.clone());
            let refused = spend(&named) == "platform.grant_invalid";
            assert_eq!(refused, payment != own, "{payment:?} for {own:?}");
            assert!(unused(&named));
        }
    }

    let finish = |g: &str| {
        let call = dp.shielded_move_finish("none".into(), g.into(), None);
        engine.block_on(call).unwrap_err().code()
    };
    let whole = |g: &str| {
        let reviewed = crate::platform::ReviewedMove {
            total_credits: 2 * PAY,
            expected_duffs: Some(1),
            transitions: 1,
        };
        let (to, purpose) = (ShieldedMoveTo::Core, MoveFor::Own(reviewed));
        let call = dp.shielded_move(to, PAY, g.into(), false, None, purpose);
        engine.block_on(call).unwrap_err().code()
    };
    let platform = |g: &str| {
        let call = dp.unshield_to_platform(PAY, None, g.into(), false, None, None);
        engine.block_on(call).unwrap_err().code()
    };
    let own: [&dyn Fn(&str) -> &'static str; 5] = [
        &|g| unshield(None, g),
        &|g| unshield(Some(&own_core), g),
        &finish,
        &whole,
        &platform,
    ];
    let named = grant();
    session.bind_platform_grant(wallet, &named, PlatformPayment::core(&own_core, PAY));
    assert_ne!(
        unshield(Some(&own_core), &named),
        "platform.grant_invalid",
        "its own address, by name"
    );
    let named = grant();
    session.bind_platform_grant(wallet, &named, PlatformPayment::core(&own_core, PAY));
    assert_ne!(other_own, own_core);
    assert_eq!(
        unshield(Some(&other_own), &named),
        "platform.grant_invalid",
        "another of its own addresses"
    );
    assert!(unused(&named));
    for (n, spend) in own.iter().enumerate() {
        assert_ne!(spend(&grant()), "platform.grant_invalid", "{n}");
        let named = grant();
        session.bind_platform_grant(wallet, &named, PlatformPayment::core(&core, PAY));
        assert_eq!(spend(&named), "platform.grant_invalid", "{n}");
        assert!(unused(&named));
    }
}

/// #644: a wallet without its keys here, watch-only or on a hardware device, pays
/// nothing from Shielded or from an identity under the very grant issued for it:
/// it has no Shielded account to sync and no identity, so it is refused before the
/// grant is redeemed or anything stored. None of these calls takes a device
/// operation, so there is no device to ask.
#[test]
fn a_wallet_without_keys_here_is_refused_under_its_own_named_grant() {
    use super::{MovePurpose, ShieldedAccount, WithdrawAmount};
    use key_wallet::bip32::{DerivationPath, ExtendedPrivKey, ExtendedPubKey};
    const PAY: u64 = 10_000_000_000;
    let dir = dw_testutil::private_tempdir();
    let engine = engine_at(dir.path());
    let (session, seeded) = first_launch(&engine);
    pool::force_keyset_spends(&session, true);
    let to = engine
        .block_on(session.dashpay(seeded).shielded_receive_address())
        .unwrap()
        .address;
    let core = dashcore::Address::p2pkh(
        &dashcore::PublicKey::from_slice(&[2; 33]).unwrap(),
        dashcore::Network::Regtest,
    )
    .to_string();
    let master = ExtendedPrivKey::new_master(dashcore::Network::Regtest, &[21; 64]).unwrap();
    let account = |path: &str| {
        let steps: DerivationPath = path.parse().unwrap();
        ExtendedPubKey::from_priv(&master.derive_priv(&steps).unwrap())
    };
    let add = |path: &str| {
        let key = account(path).to_string();
        let added = session.import_watch_only(key, Default::default());
        engine.block_on(added).unwrap()
    };
    let (watched, device) = (add("m/44'/1'/1'"), add("m/44'/1'/0'"));
    // No device pairs on regtest: the mark a pairing stores.
    let (row, mark) = (device.to_string(), crate::multiwallet::TREZOR_SETTING);
    let pair = session.appdb_op(move |db| db.set_settings_durable(&row, &[(mark, Some("1"))]));
    engine.block_on(pair).unwrap();
    assert!(session.wallet_info(&device).unwrap().trezor);

    for wallet in [watched, device] {
        let dp = session.dashpay(wallet);
        let status = engine.block_on(dp.shielded_status()).unwrap();
        assert_eq!(status.account, Some(ShieldedAccount::WatchOnly));
        let me = "4".repeat(44);
        let rows = || {
            let w = wallet.to_string();
            let read = session.appdb_op(move |db| db.export_wallet_rows(&w));
            format!("{:?}", engine.block_on(read).unwrap())
        };
        let before = rows();
        let grant = |payment| {
            let purpose = dw_vault::GrantPurpose::PlatformOp {
                max_duffs: 0,
                max_credits: 4 * PAY,
            };
            let credential = dw_vault::Credential::Passphrase(PASS);
            let id = (session.vault)
                .authorize(purpose, Some(&wallet.0), credential)
                .unwrap()
                .id;
            session.bind_platform_grant(wallet, &id, payment);
            id
        };
        let all = WithdrawAmount::QuotedAll {
            credits: PAY,
            max_credits: 2 * PAY,
        };
        let grants = [
            grant(PlatformPayment::shielded(&to, PAY)),
            grant(PlatformPayment::core(&core, PAY)),
            grant(PlatformPayment::withdrawal(&me, &core, all).unwrap()),
        ];
        let (g, none) = (grants[0].clone(), Default::default());
        let send = dp.shielded_send(to.clone(), PAY, None, g, none, None);
        let send = engine.block_on(send).unwrap_err().code();
        let (g, own) = (grants[1].clone(), MovePurpose::Own);
        let unshield = dp.unshield_to_core(PAY, Some(core.clone()), g, false, own, None);
        let unshield = engine.block_on(unshield).unwrap_err().code();
        let withdraw = dp.withdraw(me, core.clone(), all, grants[2].clone());
        let withdraw = engine.block_on(withdraw).unwrap_err().code();
        assert_eq!(
            [send, unshield, withdraw],
            [
                "shielded.not_synced",
                "shielded.not_synced",
                "identity.not_found"
            ]
        );
        for grant in &grants {
            let kind = dw_vault::GrantKind::PlatformOp;
            let kept = (session.vault).check_grant(grant, kind, Some(&wallet.0));
            assert!(kept.is_ok());
        }
        assert_eq!(rows(), before);
    }
}

/// Row 74 r1: a network switch's close holds the load fence while it
/// drains, and may still be refused. A shielded store's first open meanwhile
/// waits for the decision instead of failing, and opens once the close is
/// refused (here: an operation still running when the drain ends).
#[test]
fn a_shielded_store_open_waits_out_a_switch_close_that_is_refused() {
    let dir = dw_testutil::private_tempdir();
    let engine = engine_at(dir.path());
    let (session, _) = first_launch(&engine);
    let manager = session.manager().unwrap();
    let (release, released) = tokio::sync::oneshot::channel::<()>();
    let (held_tx, held) = std::sync::mpsc::channel();
    let s = Arc::clone(&session);
    session.rt.spawn(async move {
        let _op = s.enter().await.unwrap();
        held_tx.send(()).unwrap();
        let _ = released.await;
    });
    held.recv().unwrap();
    let (closed, configured) = std::thread::scope(|scope| {
        let closing = scope.spawn(|| {
            engine.block_on(engine.close_network_unless_busy(
                DashNetwork::Regtest,
                Duration::from_millis(500),
                |_| None::<()>,
            ))
        });
        for _ in 0..2_000 {
            if session.gate.drains() > 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(session.gate.drains(), 1, "the close drains");
        let (s, m) = (Arc::clone(&session), Arc::clone(&manager));
        let configured =
            engine.block_on(async move { pool::coordinator(&s, &m, None).await.map(drop) });
        (closing.join().unwrap(), configured)
    });
    assert!(
        matches!(closed, Err(crate::CloseRefused::Draining)),
        "{closed:?}"
    );
    assert!(configured.is_ok(), "{configured:?}");
    assert!(engine.block_on(manager.shielded_coordinator()).is_some());
    drop(release);
    assert!(session.is_open());
}

/// Holds an operation guard of `session` until the returned sender drops.
fn hold_operation(session: &Arc<NetworkSession>) -> tokio::sync::oneshot::Sender<()> {
    let (release, released) = tokio::sync::oneshot::channel::<()>();
    let (held_tx, held) = std::sync::mpsc::channel();
    let s = Arc::clone(session);
    session.rt.spawn(async move {
        let _op = s.enter().await.unwrap();
        held_tx.send(()).unwrap();
        let _ = released.await;
    });
    held.recv().unwrap();
    release
}

fn switch_close(engine: &Engine, drain: Duration) -> Result<bool, crate::CloseRefused<()>> {
    engine.block_on(engine.close_network_unless_busy(DashNetwork::Regtest, drain, |_| None::<()>))
}

fn wait_until(what: impl Fn() -> bool, why: &str) {
    for _ in 0..4_000 {
        if what() {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("{why}");
}

/// Whoever asks whether a shielded call runs is no such call, neither to a close
/// nor to another who asks. Nor is a close.
#[test]
fn asking_for_a_shielded_call_does_not_look_like_one() {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    let dir = dw_testutil::private_tempdir();
    let engine = engine_at(dir.path());
    let (session, _) = first_launch(&engine);
    let closing = session.platform.close_preflight.try_write().unwrap();
    assert!(!session.shielded_call_runs());
    drop(closing);
    let calls = [(); 2].map(|()| engine.block_on(session.platform.close_preflight.read()));
    for call in calls {
        assert!(session.shielded_call_runs());
        drop(call);
    }
    assert!(!session.shielded_call_runs());

    let (closed, asked) = (AtomicBool::new(false), AtomicU64::new(0));
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                while !closed.load(Ordering::SeqCst) {
                    assert!(!session.shielded_call_runs());
                    asked.fetch_add(1, Ordering::SeqCst);
                }
            });
        }
        wait_until(|| asked.load(Ordering::SeqCst) > 1_000, "nobody asked");
        let done = engine.block_on(engine.close_network(DashNetwork::Regtest));
        closed.store(true, Ordering::SeqCst);
        assert!(done.unwrap());
    });
}

/// Row 74 r2 (test gap): a signing shielded call running refuses the
/// switch's close before it pauses the gate, without a drain.
#[test]
fn a_shielded_call_running_refuses_the_switch_before_its_drain() {
    let dir = dw_testutil::private_tempdir();
    let engine = engine_at(dir.path());
    let (session, _) = first_launch(&engine);
    let signing = engine.block_on(session.platform.close_preflight.read());
    let _op = hold_operation(&session);
    let closed = switch_close(&engine, Duration::from_millis(300));
    assert!(
        matches!(
            closed,
            Err(crate::CloseRefused::Engine(
                EngineError::ShieldedSpendUnresolved
            ))
        ),
        "{closed:?}"
    );
    assert_eq!(session.gate.drains(), 0, "refused before the drain");
    drop(signing);
    assert!(session.is_open());
}

/// Row 74 r2 (test gap): a signing shielded call that starts while the
/// switch drains (it holds the close preflight, then waits on the pause)
/// names the refusal once the drain runs out.
#[test]
fn a_shielded_call_starting_during_the_drain_names_the_refusal() {
    let dir = dw_testutil::private_tempdir();
    let engine = engine_at(dir.path());
    let (session, _) = first_launch(&engine);
    let op = hold_operation(&session);
    let (closed, signing) = std::thread::scope(|scope| {
        let closing = scope.spawn(|| switch_close(&engine, Duration::from_millis(500)));
        wait_until(|| session.gate.drains() == 1, "the close never drained");
        let signing = engine.block_on(session.platform.close_preflight.read());
        (closing.join().unwrap(), signing)
    });
    assert!(
        matches!(
            closed,
            Err(crate::CloseRefused::Engine(
                EngineError::ShieldedSpendUnresolved
            ))
        ),
        "{closed:?}"
    );
    drop((signing, op));
    assert!(session.is_open());
}

/// Row 74 r2 (test gap): a refused switch's close releases its load fence
/// before it resumes the gate. A shielded store's first open at that point
/// finds the fence free and opens.
#[test]
fn a_refused_switch_frees_the_load_fence_before_the_gate_resumes() {
    let dir = dw_testutil::private_tempdir();
    let engine = engine_at(dir.path());
    let (session, _) = unbound_launch(&engine);
    let manager = session.manager().unwrap();
    let op = hold_operation(&session);
    let (opened_tx, opened) = std::sync::mpsc::channel();
    {
        let (s, m) = (Arc::clone(&session), Arc::clone(&manager));
        *session.gate.on_release.lock().unwrap() = Some(Box::new(move || {
            let (tx, rx) = std::sync::mpsc::channel();
            let rt = s.rt.clone();
            rt.spawn(async move {
                let _ = tx.send(pool::coordinator(&s, &m, None).await.map(drop));
            });
            let open = tokio::task::block_in_place(|| rx.recv_timeout(Duration::from_secs(30)));
            let _ = opened_tx.send(open);
        }));
    }
    let closed = switch_close(&engine, Duration::from_millis(300));
    assert!(
        matches!(closed, Err(crate::CloseRefused::Draining)),
        "{closed:?}"
    );
    let open = opened.recv_timeout(Duration::from_secs(30)).unwrap();
    assert!(matches!(open, Ok(Ok(()))), "{open:?}");
    drop(op);
    assert!(session.is_open());
}

/// Row 74 r2 m2: a switch's close waiting for a wallet load holds the gate
/// too. A shielded store's first open meanwhile waits for the decision, and
/// opens once the close is refused (`wallet`, the load still running).
#[test]
fn a_shielded_store_open_waits_out_a_close_refused_for_a_wallet_load() {
    let dir = dw_testutil::private_tempdir();
    let engine = engine_at(dir.path());
    let (session, _) = unbound_launch(&engine);
    let manager = session.manager().unwrap();
    *session.close_load_wait.lock().unwrap() = Some(Duration::from_millis(500));
    let loading = engine.block_on(session.platform.wallet_loads.read());
    let (closed, opened) = std::thread::scope(|scope| {
        let closing = scope.spawn(|| switch_close(&engine, Duration::from_millis(300)));
        wait_until(|| session.gate.is_held(), "the close never held the gate");
        wait_until(
            || session.platform.wallet_loads.try_read().is_err(),
            "the close's write never queued behind the load",
        );
        let (s, m) = (Arc::clone(&session), Arc::clone(&manager));
        let opened =
            engine.block_on(async move { pool::coordinator(&s, &m, None).await.map(drop) });
        (closing.join().unwrap(), opened)
    });
    assert!(
        matches!(
            closed,
            Err(crate::CloseRefused::Engine(EngineError::Wallet(_)))
        ),
        "{closed:?}"
    );
    assert_eq!(session.gate.drains(), 0);
    assert!(opened.is_ok(), "{opened:?}");
    assert!(engine.block_on(manager.shielded_coordinator()).is_some());
    drop(loading);
    assert!(session.is_open());
}

/// Row 74 r2 M2: a quit while a switch's close holds the load fence and the
/// pause, with the Platform start waiting at its shielded store's first
/// open, ends. The start's cancellation ends that open, the quit closes
/// the session, and the switch then finds nothing left to close.
#[test]
fn a_quit_during_a_switch_ends_the_shielded_open_waiting_for_it() {
    use super::runtime::{Supervisor, guard};
    use super::shielded::SHIELDED_ACTIVATION_VERSION;
    use crate::coins::TestPause;
    const BOUND: Duration = Duration::from_secs(20);
    let dir = dw_testutil::private_tempdir();
    let engine = Arc::new(engine_at(dir.path()));
    let active = crate::SessionOptions {
        initial_protocol_version: Some(SHIELDED_ACTIVATION_VERSION),
        ..options()
    };
    let (session, _) = unbound_launch_with(&engine, active);
    let manager = session.manager().unwrap();
    assert!(manager.sdk_arc().protocol_version_number() >= SHIELDED_ACTIVATION_VERSION);

    // The Platform start's shielded step, held right before it begins.
    let before_open = Arc::new(TestPause::default());
    let (cancel, cancel_rx) = tokio::sync::watch::channel(false);
    let (signals, _signals) = tokio::sync::mpsc::unbounded_channel();
    let (opened_tx, opened) = std::sync::mpsc::channel();
    let task = {
        let (s, m, before_open) = (
            Arc::clone(&session),
            Arc::clone(&manager),
            Arc::clone(&before_open),
        );
        session.rt.spawn(async move {
            before_open
                .reached
                .store(true, std::sync::atomic::Ordering::SeqCst);
            before_open.release.notified().await;
            pool::start(&s, &m, &[], &cancel_rx).await;
            let _ = opened_tx.send(());
        })
    };
    *guard(&session.platform.supervisor) = Some(Supervisor {
        cancel,
        signals,
        task: Some(task),
        running: true,
    });
    wait_until(
        || {
            before_open
                .reached
                .load(std::sync::atomic::Ordering::SeqCst)
        },
        "the start never ran",
    );

    // The switch's close, checked, held right before the engine's sessions.
    let checked = Arc::new(TestPause::default());
    *session.gate.hold_before_sessions.lock().unwrap() = Some(Arc::clone(&checked));
    let (switched_tx, switched) = std::sync::mpsc::channel();
    {
        let engine = Arc::clone(&engine);
        std::thread::spawn(move || {
            // Long enough for the launch's own operations to end.
            let _ = switched_tx.send(switch_close(&engine, Duration::from_secs(10)));
        });
    }
    wait_until(
        || {
            if let Ok(switched) = switched.try_recv() {
                panic!("the switch ended before its check: {switched:?}");
            }
            checked.reached.load(std::sync::atomic::Ordering::SeqCst)
        },
        "the switch never checked",
    );
    before_open.release.notify_one();
    std::thread::sleep(Duration::from_millis(200));
    if let Ok(open) = opened.try_recv() {
        panic!("the open waits for the switch: {open:?}");
    }

    // Quit.
    let (quit_tx, quit) = std::sync::mpsc::channel();
    {
        let engine = Arc::clone(&engine);
        std::thread::spawn(move || {
            let _ = quit_tx.send(
                engine.block_on(async { tokio::time::timeout(BOUND, engine.shutdown()).await }),
            );
        });
    }
    let quit = quit
        .recv_timeout(BOUND + Duration::from_secs(10))
        .expect("the quit returns");
    assert!(matches!(quit, Ok(Ok(()))), "the quit did not end: {quit:?}");
    opened
        .recv_timeout(Duration::from_secs(5))
        .expect("the start ends");
    assert!(
        engine.block_on(manager.shielded_coordinator()).is_none(),
        "the store never opened"
    );
    assert!(!session.is_open());

    checked.release.notify_one();
    let switched = switched.recv_timeout(BOUND).expect("the switch returns");
    assert!(matches!(switched, Ok(false)), "{switched:?}");
}

/// The Platform start's first step, the invitation holds' settle, waits out
/// the switch's pause too: the quit's cancel ends the start.
#[test]
fn a_quit_during_a_switch_ends_the_invitation_settle_waiting_for_it() {
    use super::runtime::{Supervisor, guard};
    use crate::coins::TestPause;
    const BOUND: Duration = Duration::from_secs(20);
    let dir = dw_testutil::private_tempdir();
    let engine = Arc::new(engine_at(dir.path()));
    let (session, _) = first_launch(&engine);

    // The switch's close, checked, held right before the engine's sessions.
    let checked = Arc::new(TestPause::default());
    *session.gate.hold_before_sessions.lock().unwrap() = Some(Arc::clone(&checked));
    let (switched_tx, switched) = std::sync::mpsc::channel();
    {
        let engine = Arc::clone(&engine);
        std::thread::spawn(move || {
            // Long enough for the launch's own operations to end.
            let _ = switched_tx.send(switch_close(&engine, Duration::from_secs(10)));
        });
    }
    wait_until(
        || {
            if let Ok(switched) = switched.try_recv() {
                panic!("the switch ended before its check: {switched:?}");
            }
            checked.reached.load(std::sync::atomic::Ordering::SeqCst)
        },
        "the switch never checked",
    );

    // A Platform start begins under the pause.
    let manager = session.manager().unwrap();
    let (cancel, cancel_rx) = tokio::sync::watch::channel(false);
    let (signals, signals_rx) = tokio::sync::mpsc::unbounded_channel();
    let (ended_tx, ended) = std::sync::mpsc::channel();
    let task = {
        let s = Arc::clone(&session);
        session.rt.spawn(async move {
            s.supervise(
                manager,
                Vec::new(),
                (std::time::Instant::now(), 0),
                cancel_rx,
                signals_rx,
            )
            .await;
            let _ = ended_tx.send(());
        })
    };
    *guard(&session.platform.supervisor) = Some(Supervisor {
        cancel,
        signals,
        task: Some(task),
        running: true,
    });
    std::thread::sleep(Duration::from_millis(200));
    assert!(ended.try_recv().is_err(), "the start waits for the switch");

    // Quit.
    let (quit_tx, quit) = std::sync::mpsc::channel();
    {
        let engine = Arc::clone(&engine);
        std::thread::spawn(move || {
            let _ = quit_tx.send(
                engine.block_on(async { tokio::time::timeout(BOUND, engine.shutdown()).await }),
            );
        });
    }
    let quit = quit
        .recv_timeout(BOUND + Duration::from_secs(10))
        .expect("the quit returns");
    assert!(matches!(quit, Ok(Ok(()))), "the quit did not end: {quit:?}");
    ended
        .recv_timeout(Duration::from_secs(5))
        .expect("the start ends");
    assert!(!session.is_open());

    checked.release.notify_one();
    let switched = switched.recv_timeout(BOUND).expect("the switch returns");
    assert!(matches!(switched, Ok(false)), "{switched:?}");
}

/// Quits `engine` on another thread; the result within `bound`.
fn quit_within(
    engine: &Arc<Engine>,
    bound: Duration,
) -> std::sync::mpsc::Receiver<Result<Result<(), crate::EngineError>, tokio::time::error::Elapsed>>
{
    let (quit_tx, quit) = std::sync::mpsc::channel();
    let engine = Arc::clone(engine);
    std::thread::spawn(move || {
        let _ = quit_tx
            .send(engine.block_on(async { tokio::time::timeout(bound, engine.shutdown()).await }));
    });
    quit
}

/// Row 74 r3 M1: a quit while a switch drains, with a shielded quote's
/// nested protocol refresh waiting on the switch's pause, ends. The quit's
/// gate close refuses the refresh at once, so it never queues behind the
/// close's writer, which waits for the quote's own guard; the quote ends
/// with an error, and the switch then finds nothing left to close.
#[test]
fn a_quit_during_a_switch_drain_ends_a_quote_waiting_on_its_nested_refresh() {
    use crate::coins::TestPause;
    use std::sync::atomic::Ordering;
    const BOUND: Duration = Duration::from_secs(20);
    let dir = dw_testutil::private_tempdir();
    let engine = Arc::new(engine_at(dir.path()));
    let (session, wallet) = first_launch(&engine);

    // The quote, admitted, held right before its price's protocol refresh
    // asks the gate.
    let refresh = Arc::new(TestPause::default());
    *session.platform.hold_refresh.lock().unwrap() = Some(Arc::clone(&refresh));
    let (quoted_tx, quoted) = std::sync::mpsc::channel();
    {
        let dashpay = session.dashpay(wallet);
        session.rt.spawn(async move {
            let _ = quoted_tx.send(dashpay.shielded_send_quote("any".into(), 1_000).await);
        });
    }
    wait_until(
        || refresh.reached.load(Ordering::SeqCst),
        "the quote never reached its refresh",
    );

    // The switch pauses and drains, which the quote's guard keeps going.
    let (switched_tx, switched) = std::sync::mpsc::channel();
    {
        let engine = Arc::clone(&engine);
        std::thread::spawn(move || {
            let _ = switched_tx.send(switch_close(&engine, Duration::from_secs(10)));
        });
    }
    wait_until(|| session.gate.drains() == 1, "the switch never drained");
    // The refresh asks the gate and waits on the pause.
    let waiting = session.gate.waiting_on_pause();
    refresh.release.notify_one();
    wait_until(
        || session.gate.waiting_on_pause() > waiting,
        "the refresh never waited on the pause",
    );

    // Quit, while the switch still drains.
    let quit = quit_within(&engine, BOUND);
    wait_until(
        || session.gate.is_closed(),
        "the quit never closed the gate",
    );
    let quit = quit
        .recv_timeout(BOUND + Duration::from_secs(10))
        .expect("the quit returns");
    assert!(matches!(quit, Ok(Ok(()))), "the quit did not end: {quit:?}");
    let quoted = quoted
        .recv_timeout(Duration::from_secs(5))
        .expect("the quote ends");
    assert!(quoted.is_err(), "{quoted:?}");
    assert!(!session.is_open());
    let switched = switched.recv_timeout(BOUND).expect("the switch returns");
    assert!(matches!(switched, Ok(false)), "{switched:?}");
}

/// Row 74 r3 m1: a signing call that starts once a switch has drained
/// waits for the pause to end before it takes the close preflight. The
/// switch commits rather than refuse as an unresolved spend, and the call,
/// which never started, finds the session closed.
#[test]
fn a_signing_call_after_the_drain_lets_the_switch_commit() {
    use crate::coins::TestPause;
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = dw_testutil::private_tempdir();
    let engine = engine_at(dir.path());
    let (session, wallet) = first_launch(&engine);
    let checked = Arc::new(TestPause::default());
    *session.gate.hold_before_sessions.lock().unwrap() = Some(Arc::clone(&checked));
    let ran = Arc::new(AtomicBool::new(false));
    let (switched, called) = std::thread::scope(|scope| {
        let closing = scope.spawn(|| switch_close(&engine, Duration::from_secs(10)));
        wait_until(
            || checked.reached.load(Ordering::SeqCst),
            "the switch never checked",
        );
        let waiting = session.gate.waiting_on_pause();
        let (done, done_rx) = std::sync::mpsc::channel();
        let (s, r) = (Arc::clone(&session), Arc::clone(&ran));
        session.rt.spawn(async move {
            let called = pool::on_pool_signing(&s, wallet, move |_, _| async move {
                r.store(true, Ordering::SeqCst);
                Ok(())
            })
            .await;
            let _ = done.send(called);
        });
        wait_until(
            || session.gate.waiting_on_pause() > waiting,
            "the call never waited on the pause",
        );
        checked.release.notify_one();
        let switched = closing.join().unwrap();
        (
            switched,
            done_rx.recv_timeout(Duration::from_secs(30)).unwrap(),
        )
    });
    assert!(matches!(switched, Ok(true)), "{switched:?}");
    assert!(!ran.load(Ordering::SeqCst), "no spend started");
    assert!(
        matches!(
            called,
            Err(super::errors::ShieldedError::Platform(
                super::errors::PlatformError::NetworkNotOpen
            ))
        ),
        "the call found the session closed: {called:?}"
    );
}

/// Row 74 r3 (Opus N2): a shielded store's first open that found the load
/// fence taken, with the switch then refused in full (fence freed, gate let
/// go) before it looks at the hold, reads the fence again and opens. The
/// switch is refused as busy once the open has found the fence taken and
/// the operation it drains has ended.
#[test]
fn a_store_open_between_its_fence_reads_opens_after_the_refusal() {
    use crate::coins::TestPause;
    use std::sync::atomic::Ordering;
    let dir = dw_testutil::private_tempdir();
    let engine = engine_at(dir.path());
    let (session, _) = unbound_launch(&engine);
    let manager = session.manager().unwrap();
    let op = hold_operation(&session);
    let between = Arc::new(TestPause::default());
    *session.platform.hold_between_fence_reads.lock().unwrap() = Some(Arc::clone(&between));
    let (opened_tx, opened) = std::sync::mpsc::channel();
    let closed = std::thread::scope(|scope| {
        let reached = Arc::clone(&between);
        let closing = scope.spawn(|| {
            engine.block_on(engine.close_network_unless_busy(
                DashNetwork::Regtest,
                Duration::from_secs(60),
                move |_| reached.reached.load(Ordering::SeqCst).then_some(()),
            ))
        });
        wait_until(|| session.gate.drains() == 1, "the close never drained");
        let (s, m) = (Arc::clone(&session), Arc::clone(&manager));
        session.rt.spawn(async move {
            let _ = opened_tx.send(pool::coordinator(&s, &m, None).await.map(drop));
        });
        wait_until(
            || between.reached.load(Ordering::SeqCst),
            "the open never found the fence taken",
        );
        drop(op);
        closing.join().unwrap()
    });
    assert!(
        matches!(closed, Err(crate::CloseRefused::Busy(()))),
        "{closed:?}"
    );
    assert!(!session.gate.is_held());
    between.release.notify_one();
    let open = opened.recv_timeout(Duration::from_secs(30)).unwrap();
    assert!(open.is_ok(), "{open:?}");
    assert!(engine.block_on(manager.shielded_coordinator()).is_some());
    assert!(session.is_open());
}

/// Row 74 r3 (Sol): the supervisor's cancel during an invitation-hold
/// settle already admitted ends only the supervisor's wait. The settle
/// keeps its guard, and a close waits for its vault work to end.
#[test]
fn a_cancel_during_an_admitted_settle_keeps_the_close_behind_it() {
    let dir = dw_testutil::private_tempdir();
    let engine = engine_at(dir.path());
    let (session, _) = first_launch(&engine);
    let (reached_tx, reached) = std::sync::mpsc::channel();
    let (release, release_rx) = std::sync::mpsc::channel();
    *session.platform.hold_settle_retain.lock().unwrap() = Some((reached_tx, release_rx));
    let (cancel, mut cancel_rx) = tokio::sync::watch::channel(false);
    let (settled_tx, settled) = std::sync::mpsc::channel();
    {
        let s = Arc::clone(&session);
        session.rt.spawn(async move {
            let _ = settled_tx.send(s.settle_holds_unless(&mut cancel_rx).await);
        });
    }
    reached
        .recv_timeout(Duration::from_secs(30))
        .expect("the settle never reached its vault work");
    wait_until(
        || session.gate.admitted() == 1,
        "the settle is not the one operation admitted",
    );
    cancel.send(true).unwrap();
    let settled = settled.recv_timeout(Duration::from_secs(30)).unwrap();
    assert!(!settled, "the cancel ends the supervisor's wait");
    assert_eq!(
        session.gate.admitted(),
        1,
        "the admitted settle keeps its guard"
    );
    let closed = std::thread::scope(|scope| {
        let closing = scope.spawn(|| engine.block_on(engine.close_network(DashNetwork::Regtest)));
        wait_until(
            || session.gate.is_closed(),
            "the close never reached the gate",
        );
        assert!(!closing.is_finished(), "the close waits for the settle");
        release.send(()).unwrap();
        closing.join().unwrap()
    });
    assert!(matches!(closed, Ok(true)), "{closed:?}");
}

#[path = "shielded_disposition_tests.rs"]
pub(super) mod disposition_tests;

#[path = "shielded_executed_tests.rs"]
mod executed_tests;

#[path = "shielded_status_lock_tests.rs"]
mod status_lock_tests;

#[path = "shielded_history_restart_tests.rs"]
mod history_restart_tests;

#[path = "shielded_fundraising_tests.rs"]
mod fundraising_tests;

#[path = "shielded_quit_tests.rs"]
mod quit_tests;

#[path = "shielded_hook_wait_tests.rs"]
mod hook_wait_tests;

#[path = "shielded_scan_cut_tests.rs"]
mod scan_cut_tests;

/// #178: a periodic pass skips the library's note scan while Platform's
/// proved note count shows the pool unchanged (`shielded_pool::guarded_pass`).
/// The count is the test's (`PlatformRuntime::notes_count`); the passes that
/// reach the library's scan are counted (`PlatformRuntime::passes_run`).
mod idle_tests {
    use std::sync::atomic::Ordering;

    use super::*;

    /// [`scanned_unrested`], with the rest clock's first scan marked as the
    /// pass's `observe_rest` does.
    fn scanned(
        engine: &Engine,
        session: &Arc<NetworkSession>,
        wallet: WalletId,
        notes: u8,
        watermark: u64,
    ) {
        scanned_unrested(engine, session, wallet, notes, watermark);
        rested(session, wallet);
    }

    /// Marks `wallet`'s rest clock as first scanned, as `observe_rest` does.
    fn rested(session: &Arc<NetworkSession>, wallet: WalletId) {
        let now = crate::events::unix_now();
        let appdb = session.live().unwrap().appdb;
        pool::write_rest_clock(&appdb, wallet, &[], (now, now), true).unwrap();
    }

    /// Appends `notes` commitments to the shielded tree and sets `wallet`'s
    /// watermark to `watermark`, as a completed scan of this session does.
    fn scanned_unrested(
        engine: &Engine,
        session: &Arc<NetworkSession>,
        wallet: WalletId,
        notes: u8,
        watermark: u64,
    ) {
        let (s, m) = (Arc::clone(session), session.manager().unwrap());
        engine.block_on(async move {
            let coordinator = pool::coordinator(&s, &m, None).await.unwrap();
            let mut store = coordinator.store().write().await;
            for n in 0..notes {
                store.append_commitment(&[n; 32], false).unwrap();
            }
            store
                .set_last_synced_note_index(subwallet(wallet), watermark)
                .unwrap();
        });
        session.hub.forget_shielded_failures();
    }

    /// Whether one pass (`force`: the user's) with Platform's count `count`
    /// reached the library's note scan.
    fn scans(
        engine: &Engine,
        session: &Arc<NetworkSession>,
        count: Option<u64>,
        force: bool,
    ) -> bool {
        *session.platform.notes_count.lock().unwrap() = Some(count);
        let (s, m) = (Arc::clone(session), session.manager().unwrap());
        let before = session.platform.passes_run.load(Ordering::SeqCst);
        let ran = if force {
            engine.block_on(async move { pool::guarded_pass(&s, &m, true).await })
        } else {
            engine.block_on(pool::periodic_pass(s, m, |_| true))
        };
        assert!(ran, "the pass was admitted");
        // The pass failed for want of Platform: these tests pin a
        // succeeding pass's rules (a failed one is never idle).
        session.hub.forget_shielded_failures();
        session.platform.passes_run.load(Ordering::SeqCst) > before
    }

    fn periodic(engine: &Engine, session: &Arc<NetworkSession>, count: Option<u64>) -> bool {
        scans(engine, session, count, false)
    }

    /// After a completed scan, an idle periodic pass with the count unchanged
    /// fetches no notes; one more note on Platform runs it, and so does a
    /// lower count (a node behind the tree, or a reset Platform).
    #[test]
    fn an_unchanged_count_skips_the_periodic_scan_and_a_new_note_runs_it() {
        let dir = dw_testutil::private_tempdir();
        let engine = engine_at(dir.path());
        let (session, wallet) = first_launch(&engine);
        scanned(&engine, &session, wallet, 3, 3);
        assert!(!periodic(&engine, &session, Some(3)), "unchanged: no fetch");
        assert!(
            periodic(&engine, &session, Some(2)),
            "a count below the tree"
        );
        assert!(
            periodic(&engine, &session, Some(4)),
            "a new note on Platform"
        );
    }

    /// After a scan that was cut short the sync reads say that it goes on. An
    /// idle check, which proves that nothing is missing, ends it, as no scan
    /// would for as long as the pool rests. So does a scan that fails, as on a
    /// device that is offline: the reads say that it failed from then on.
    #[test]
    fn the_next_check_or_scan_ends_what_a_cut_scan_left_behind() {
        let dir = dw_testutil::private_tempdir();
        let engine = engine_at(dir.path());
        let (session, wallet) = first_launch(&engine);
        scanned(&engine, &session, wallet, 3, 3);
        let says = || {
            let info = engine.block_on(session.dashpay(wallet).shielded_sync_info());
            let info = info.unwrap();
            (info.syncing, info.last_pass_failed)
        };
        let behind = || (session.platform.shielded_behind).store(true, Ordering::SeqCst);
        assert_eq!(says(), (false, false));
        behind();
        assert_eq!(says(), (true, false));
        assert!(!periodic(&engine, &session, Some(3)), "unchanged: no fetch");
        assert_eq!(says(), (false, false));
        behind();
        *session.platform.notes_count.lock().unwrap() = Some(Some(4));
        let (s, m) = (Arc::clone(&session), session.manager().unwrap());
        assert!(engine.block_on(pool::periodic_pass(s, m, |_| true)));
        assert_eq!(says(), (false, true), "it may be old, and no sync runs");
    }

    /// An idle check says up to which proved block time the wallet has scanned; a
    /// pass that has to scan first moves it nowhere. This computer's clock
    /// changes neither, whatever it says.
    #[test]
    fn an_idle_check_says_until_when_is_scanned() {
        use pool::ShieldedLib as _;
        let dir = dw_testutil::private_tempdir();
        let engine = engine_at(dir.path());
        let (session, wallet) = first_launch(&engine);
        let lib = engine
            .block_on(pool::PwShielded::open(&session, wallet))
            .unwrap();
        scanned(&engine, &session, wallet, 3, 3);
        lib.note_missed(vec![[1; 32]]);
        assert!(lib.missed().is_empty(), "no block time proved yet");
        assert!(periodic(&engine, &session, Some(4)), "a new note: scans");
        assert_eq!(lib.scanned_until(), 0, "nothing answered the scan");
        assert!(!periodic(&engine, &session, Some(3)));
        let proved = lib.scanned_until();
        assert!(proved > 0);

        let ahead = crate::events::unix_now() + 86_400;
        let shown = pool::keep_pool_count(&session, (3, ahead));
        assert!(shown.1 < ahead, "never shown as a time to come");
        lib.note_missed(vec![[1; 32]]);
        lib.note_missed(vec![[1; 32], [2; 32]]);
        assert_eq!(lib.missed()[&[1; 32]], ahead);
        pool::keep_pool_count(&session, (3, ahead + 60));
        lib.note_missed(vec![[1; 32], [3; 32]]);
        let missed = lib.missed();
        assert_eq!((missed[&[1; 32]], missed[&[3; 32]]), (ahead, ahead + 60));
        assert!(!periodic(&engine, &session, Some(3)));
        assert_eq!(lib.scanned_until(), ahead + 60);
    }

    /// #1877: a confirmed move's background refresh scans even while the
    /// count says the pool is unchanged, where a periodic pass skips.
    #[test]
    fn a_moves_refresh_scans_where_a_periodic_pass_would_skip() {
        let dir = dw_testutil::private_tempdir();
        let engine = engine_at(dir.path());
        let (session, wallet) = first_launch(&engine);
        scanned(&engine, &session, wallet, 3, 3);
        assert!(!periodic(&engine, &session, Some(3)), "unchanged: no fetch");
        *session.platform.notes_count.lock().unwrap() = Some(Some(3));
        let (s, m) = (Arc::clone(&session), session.manager().unwrap());
        let before = session.platform.passes_run.load(Ordering::SeqCst);
        assert!(engine.block_on(pool::refresh_pass(s, m, |_| true)));
        session.hub.forget_shielded_failures();
        assert!(
            session.platform.passes_run.load(Ordering::SeqCst) > before,
            "the refresh reached the library's scan"
        );
    }

    /// #1877: from a move's ask for a refresh on, both sync reads (the
    /// status's and Home's sync info) say syncing, before any pass starts.
    /// An ask no supervisor takes ends at once (the next start's first pass
    /// refreshes), and a stop ends one still queued.
    #[test]
    fn a_refresh_ask_reads_syncing_until_it_ends() {
        use pool::ShieldedLib as _;
        let dir = dw_testutil::private_tempdir();
        let engine = engine_at(dir.path());
        let (session, wallet) = first_launch(&engine);
        let lib = engine
            .block_on(pool::PwShielded::open(&session, wallet))
            .unwrap();
        // An inactive pool reads nothing past `active`.
        let info = || {
            let info = (engine.block_on(session.dashpay(wallet).shielded_sync_info())).unwrap();
            !info.active || info.syncing
        };
        let refreshes = &session.platform.shielded_refreshes;
        let queued = refreshes.ask();
        assert!(lib.sync_state().syncing, "asked: the status syncs");
        assert!(info(), "asked: the sync info syncs");

        engine.block_on(session.platform.deactivate(false));
        assert!(!refreshes.active(), "a stop ends a queued ask");
        let later = refreshes.ask();
        refreshes.end(queued);
        assert!(
            refreshes.active(),
            "an ask from before the stop ends no later one"
        );
        refreshes.end(later);

        session.platform.refresh_shielded();
        assert!(
            !refreshes.active(),
            "no supervisor took it: it ends at once"
        );
    }

    /// #1877: overlapping refreshes keep syncing until the last one ends;
    /// each ends once.
    #[test]
    fn overlapping_refresh_asks_keep_syncing_until_the_last_ends() {
        let refreshes = super::super::runtime::ShieldedRefreshes::default();
        let (first, second) = (refreshes.ask(), refreshes.ask());
        refreshes.end(first);
        assert!(refreshes.active(), "the second still runs");
        refreshes.end(first);
        assert!(refreshes.active(), "an ask ends once");
        refreshes.end(second);
        assert!(!refreshes.active());
        refreshes.end(second);
        let third = refreshes.ask();
        assert!(refreshes.active(), "no ask ends below zero");
        refreshes.end(third);
        assert!(!refreshes.active());
    }

    /// Waits up to `secs` for `done`.
    fn eventually(secs: u64, done: impl Fn() -> bool) -> bool {
        let deadline = std::time::Instant::now() + Duration::from_secs(secs);
        while !done() {
            if std::time::Instant::now() > deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        true
    }

    /// #1877: a refresh's task ends its ask however it ends: here before any
    /// pass, the loops that would run it being stopped.
    #[test]
    fn a_refresh_task_ends_its_ask_when_the_loops_do_not_run() {
        let dir = dw_testutil::private_tempdir();
        let engine = engine_at(dir.path());
        let (session, _) = first_launch(&engine);
        let before = session.platform.passes_run.load(Ordering::SeqCst);
        let ask = session.platform.shielded_refreshes.ask();
        session.kick_shielded_refresh(&session.manager().unwrap(), 0, ask);
        assert!(
            eventually(30, || !session.platform.shielded_refreshes.active()),
            "the ask never ended"
        );
        assert_eq!(session.platform.passes_run.load(Ordering::SeqCst), before);
    }

    /// #1877: a confirmed move's refresh, kicked as the supervisor does on
    /// its signal, runs a forced pass in the background that reaches the
    /// library's scan with the pool unchanged, then ends its ask.
    #[test]
    fn a_kicked_refresh_runs_its_pass_in_the_background_and_ends_its_ask() {
        let dir = dw_testutil::private_tempdir();
        let engine = engine_at(dir.path());
        let (session, wallet) = first_launch(&engine);
        scanned(&engine, &session, wallet, 3, 3);
        *session.platform.notes_count.lock().unwrap() = Some(Some(3));
        let epoch = loops_started(&session);
        let before = session.platform.passes_run.load(Ordering::SeqCst);
        let ask = session.platform.shielded_refreshes.ask();
        session.kick_shielded_refresh(&session.manager().unwrap(), epoch, ask);
        assert!(
            eventually(60, || !session.platform.shielded_refreshes.active()),
            "the ask never ended"
        );
        assert!(session.platform.passes_run.load(Ordering::SeqCst) > before);
        let phases = session.platform.last_pass_phases.lock().unwrap().take();
        eprintln!("PASS_PHASES kicked refresh: {phases:?}");
        assert!(phases.is_some(), "the pass logged its phases");
        assert!(
            eventually(10, || session
                .platform
                .own_note_looks
                .load(Ordering::SeqCst)
                == 1),
            "the move's notes are looked for"
        );
        session.hub.forget_shielded_failures();
    }

    /// The first periodic pass of a start is followed by a look for the
    /// wallets' own notes, a later one is not.
    #[test]
    fn a_starts_first_pass_looks_for_own_notes() {
        let dir = dw_testutil::private_tempdir();
        let engine = engine_at(dir.path());
        let (session, wallet) = first_launch(&engine);
        scanned(&engine, &session, wallet, 3, 3);
        *session.platform.notes_count.lock().unwrap() = Some(Some(3));
        let epoch = loops_started(&session);
        let platform = &session.platform;
        let looks = || platform.own_note_looks.load(Ordering::SeqCst);
        platform.shielded_scanned.store(false, Ordering::SeqCst);
        session.kick_shielded_pass(&session.manager().unwrap(), epoch);
        assert!(eventually(60, || looks() == 1));
        platform.shielded_scanned.store(true, Ordering::SeqCst);
        platform.shielded_checked_at.store(0, Ordering::SeqCst);
        session.kick_shielded_pass(&session.manager().unwrap(), epoch);
        assert!(eventually(60, || {
            platform.shielded_checked_at.load(Ordering::SeqCst) > 0
        }));
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(looks(), 1);
        session.hub.forget_shielded_failures();
    }

    /// A wallet whose Shielded balance isn't set up has no notes to look for,
    /// and the look doesn't set it up.
    #[test]
    fn a_look_for_own_notes_leaves_a_wallet_without_shielded_alone() {
        let dir = dw_testutil::private_tempdir();
        let engine = engine_at(dir.path());
        let (session, wallet) = unbound_launch(&engine);
        let bound = || {
            engine.block_on(async {
                let lib = pool::PwShielded::open(&session, wallet).await.unwrap();
                lib.is_bound().await
            })
        };
        assert!(!bound());
        assert!(!engine.block_on(pool::notes_missing(&session)));
        assert!(!bound());
    }

    /// While notes are missing the looks go on, but none starts once the
    /// session closes.
    #[test]
    fn a_look_for_own_notes_ends_with_the_session() {
        let dir = dw_testutil::private_tempdir();
        let engine = engine_at(dir.path());
        let (session, wallet) = first_launch(&engine);
        scanned(&engine, &session, wallet, 3, 3);
        let row = ShieldedActivityEntry {
            id: [9; 32],
            kind: ShieldedActivityKind::Shield,
            direction: ShieldedDirection::SelfTransfer,
            amount: 500,
            fee: None,
            counterparty: None,
            memo: None,
            block_height: None,
            status: ShieldedActivityStatus::Confirmed,
            created_at_ms: crate::events::unix_now() * 1_000,
            min_note_position: None,
            note_cmxs: vec![[9; 32]],
            spent_nullifiers: vec![],
        };
        let appdb = session.live().unwrap().appdb;
        crate::platform::shielded_kept::write(&appdb, session.vault(), wallet, &[row]).unwrap();
        assert!(engine.block_on(pool::notes_missing(&session)));
        engine.block_on(async { drop(session.gate.close().await) });
        assert!(!engine.block_on(pool::notes_missing(&session)));
    }

    /// The pages read the status again once the scan first has a block time:
    /// it can end the wait for an old operation's notes.
    #[test]
    fn the_first_proved_block_time_has_the_status_read_again() {
        let dir = dw_testutil::private_tempdir();
        let engine = engine_at(dir.path());
        let (session, wallet) = first_launch(&engine);
        scanned(&engine, &session, wallet, 3, 3);
        let marked = |proved_at| {
            (session.platform.shielded_proved_at).store(proved_at, Ordering::SeqCst);
            *session.hub.pump.platform_marks.lock().unwrap() = Some(Vec::new());
            assert!(!periodic(&engine, &session, Some(3)), "idle: skipped");
            let marks = session.hub.pump.platform_marks.lock().unwrap().take();
            marks.unwrap().iter().any(|(marked, changes)| {
                *marked == wallet && changes.contains(&crate::events::PlatformChange::Shielded)
            })
        };
        session
            .platform
            .shielded_scan_began
            .store(0, Ordering::SeqCst);
        assert!(marked(7));
        assert!(!marked(8));
    }

    /// A scan covers the pool up to the block time proved as it began, once it
    /// scanned every bound wallet.
    #[test]
    fn a_scan_covers_the_pool_until_it_began() {
        use platform_wallet::manager::shielded_sync::{
            ShieldedSyncPassSummary, WalletShieldedOutcome,
        };
        let dir = dw_testutil::private_tempdir();
        let engine = engine_at(dir.path());
        let (session, _) = first_launch(&engine);
        let platform = &session.platform;
        let began = || platform.shielded_scan_began.load(Ordering::SeqCst);
        let summary = |scanned: &[bool]| {
            let mut summary = ShieldedSyncPassSummary::default();
            for (n, scanned) in scanned.iter().enumerate() {
                let mut scan = platform_wallet::wallet::shielded::ShieldedSyncSummary::default();
                if *scanned {
                    scan.balances.insert(0, 1);
                }
                (summary.wallet_results).insert([n as u8; 32], WalletShieldedOutcome::Ok(scan));
            }
            summary
        };
        assert!(!pool::scan_ended(platform, 5, &summary(&[])));
        assert!(!pool::scan_ended(platform, 5, &summary(&[false])));
        assert!(!platform.shielded_scanned.load(Ordering::SeqCst));
        assert!(!pool::scan_ended(platform, 5, &summary(&[true, false])));
        assert!(platform.shielded_scanned.load(Ordering::SeqCst));
        assert_eq!(began(), 0);
        assert!(pool::scan_ended(platform, 6, &summary(&[true, true])));
        assert_eq!(began(), 6);
        assert!(pool::scan_ended(platform, 4, &summary(&[true])));
        assert_eq!(began(), 6);
    }

    /// A move whose notes its refresh did not find is looked at again after 3,
    /// 8 and 18 seconds, no longer than they are missing, and then left to the
    /// periodic pass.
    #[test]
    fn notes_a_refresh_did_not_find_are_looked_for_again_while_missing() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .start_paused(true)
            .build()
            .unwrap();
        let looks_until = |found_after: u64| {
            rt.block_on(async {
                let started = tokio::time::Instant::now();
                let looks = std::cell::RefCell::new(Vec::new());
                let at = || started.elapsed().as_secs();
                pool::look_while(
                    || async { at() < found_after },
                    || looks.borrow_mut().push(at()),
                )
                .await;
                looks.into_inner()
            })
        };
        assert_eq!(looks_until(u64::MAX), [3, 8, 18]);
        assert_eq!(looks_until(6), [3]);
        assert!(looks_until(0).is_empty());
    }

    /// #1877: a refresh whose library pass scanned nothing (another pass
    /// held the library's slot) tries once more; one held back or stopped
    /// does not; one that scanned is done.
    #[test]
    fn a_refresh_retries_only_when_the_library_scanned_nothing() {
        use platform_wallet::manager::shielded_sync::{
            ShieldedSyncPassSummary, WalletShieldedOutcome,
        };
        use pool::{PassRun, RefreshNext, refresh_next};
        let empty = ShieldedSyncPassSummary::default();
        let mut scanned = ShieldedSyncPassSummary::default();
        (scanned.wallet_results).insert([1; 32], WalletShieldedOutcome::Ok(Default::default()));
        assert_eq!(refresh_next(&PassRun::Ran(Some(empty))), RefreshNext::Retry);
        assert_eq!(refresh_next(&PassRun::Ran(None)), RefreshNext::Retry);
        assert_eq!(
            refresh_next(&PassRun::Ran(Some(scanned))),
            RefreshNext::Scanned
        );
        assert_eq!(refresh_next(&PassRun::HeldImports), RefreshNext::Stop);
        assert_eq!(refresh_next(&PassRun::Stopped), RefreshNext::Stop);
        // With no pass in flight (or no manager) the retry waits for nothing.
        let started = std::time::Instant::now();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(pool::wait_for_running_pass(&std::sync::Weak::new()));
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    /// #1877: the per-phase timings of a pass (the background refresh's
    /// figures for where its time goes), on the fixture's store.
    #[test]
    fn a_forced_pass_logs_its_phases() {
        let dir = dw_testutil::private_tempdir();
        let engine = engine_at(dir.path());
        let (session, wallet) = first_launch(&engine);
        scanned(&engine, &session, wallet, 3, 3);
        for round in 0..3 {
            let (s, m) = (Arc::clone(&session), session.manager().unwrap());
            let _ = engine.block_on(pool::refresh_pass(s, m, |_| true));
            session.hub.forget_shielded_failures();
            let phases = session.platform.last_pass_phases.lock().unwrap().take();
            eprintln!("PASS_PHASES round {round}: {phases:?}");
            assert!(phases.is_some_and(|p| p.total_ms >= p.library_sync_ms));
        }
    }

    /// The first pass after the start, and after a wallet's bind, scans even
    /// with the count unchanged.
    #[test]
    fn the_first_pass_after_the_start_or_a_bind_scans() {
        let dir = dw_testutil::private_tempdir();
        let engine = engine_at(dir.path());
        let (session, wallet) = first_launch(&engine);
        assert!(
            periodic(&engine, &session, Some(0)),
            "nothing scanned this session"
        );
        scanned(&engine, &session, wallet, 0, 0);
        assert!(!periodic(&engine, &session, Some(0)));

        let other = engine
            .block_on(session.import_wallet(
                Zeroizing::new(OTHER_PHRASE.as_bytes().to_vec()),
                Zeroizing::new(Vec::new()),
                ImportOptions {
                    birth_height: Some(0),
                    ..Default::default()
                },
            ))
            .unwrap();
        assert!(bind(&engine, &session, other));
        rested(&session, other);
        assert!(periodic(&engine, &session, Some(0)), "a wallet bound since");
        scanned(&engine, &session, other, 0, 0);
        assert!(!periodic(&engine, &session, Some(0)));
    }

    /// A failed last pass is tried again by the next periodic pass (every
    /// minute, no user action), even with the pool unchanged; once one
    /// succeeds, the idle pool is skipped again.
    #[test]
    fn a_failed_last_pass_runs_the_next_periodic_scan() {
        use platform_wallet::PlatformEventHandler;
        use platform_wallet::manager::shielded_sync::{
            ShieldedSyncPassSummary, WalletShieldedOutcome,
        };
        let dir = dw_testutil::private_tempdir();
        let engine = engine_at(dir.path());
        let (session, wallet) = first_launch(&engine);
        assert_eq!(
            session.manager().unwrap().shielded_sync().interval(),
            Duration::from_secs(60),
            "the periodic pass runs every minute"
        );
        scanned(&engine, &session, wallet, 3, 3);
        assert!(!periodic(&engine, &session, Some(3)), "idle: skipped");
        let outcome = |o: WalletShieldedOutcome| ShieldedSyncPassSummary {
            wallet_results: [(wallet.0, o)].into_iter().collect(),
            sync_unix_seconds: 1_700_000_000,
            evidence: None,
        };
        (session.hub)
            .on_shielded_sync_completed(&outcome(WalletShieldedOutcome::Err("unreachable".into())));
        assert!(
            periodic(&engine, &session, Some(3)),
            "a failed pass runs again"
        );
        (session.hub)
            .on_shielded_sync_completed(&outcome(WalletShieldedOutcome::Ok(Default::default())));
        assert!(!session.hub.shielded_pass_failed(wallet));
        assert!(!periodic(&engine, &session, Some(3)), "idle again: skipped");
    }

    /// A count that is not read runs the pass, as the network's unreachable
    /// count does here.
    #[test]
    fn a_failed_count_runs_the_pass() {
        let dir = dw_testutil::private_tempdir();
        let engine = engine_at(dir.path());
        let (session, wallet) = first_launch(&engine);
        scanned(&engine, &session, wallet, 1, 1);
        assert!(periodic(&engine, &session, None), "the read fails");
        *session.platform.notes_count.lock().unwrap() = None;
        let (s, m) = (Arc::clone(&session), session.manager().unwrap());
        let before = session.platform.passes_run.load(Ordering::SeqCst);
        assert!(engine.block_on(pool::periodic_pass(s, m, |_| true)));
        assert_eq!(
            session.platform.passes_run.load(Ordering::SeqCst),
            before + 1,
            "the network's count is unreachable offline"
        );
        session.hub.forget_shielded_failures();
        assert!(!periodic(&engine, &session, Some(1)));
    }

    /// The user's passes (Sync, and those after a spend, a shield or a resume)
    /// always scan.
    #[test]
    fn a_user_pass_scans_with_the_count_unchanged() {
        let dir = dw_testutil::private_tempdir();
        let engine = engine_at(dir.path());
        let (session, wallet) = first_launch(&engine);
        scanned(&engine, &session, wallet, 1, 1);
        assert!(!periodic(&engine, &session, Some(1)));
        assert!(scans(&engine, &session, Some(1), true), "the user's pass");
    }

    /// A wallet whose watermark is short of the tree (a failed commit) scans.
    #[test]
    fn a_lagging_wallet_scans() {
        let dir = dw_testutil::private_tempdir();
        let engine = engine_at(dir.path());
        let (session, wallet) = first_launch(&engine);
        scanned(&engine, &session, wallet, 2, 1);
        assert!(periodic(&engine, &session, Some(2)), "watermark 1 of 2");
        scanned(&engine, &session, wallet, 0, 2);
        assert!(!periodic(&engine, &session, Some(2)));
    }

    /// A stored spend of unknown result (reserved, with its transition kept for
    /// the re-send) runs every pass until it resolves.
    #[test]
    fn an_unresolved_spend_runs_the_pass() {
        let dir = dw_testutil::private_tempdir();
        let engine = engine_at(dir.path());
        let (session, wallet) = first_launch(&engine);
        scanned(&engine, &session, wallet, 1, 1);
        assert!(!periodic(&engine, &session, Some(1)));
        store_spends(&engine, &session, wallet);
        assert!(periodic(&engine, &session, Some(1)), "a stored spend");
        let (s, m) = (Arc::clone(&session), session.manager().unwrap());
        engine.block_on(async move {
            let coordinator = pool::coordinator(&s, &m, None).await.unwrap();
            let mut store = coordinator.store().write().await;
            for r in spends() {
                refuse_undelivered(&mut *store, subwallet(wallet), &r);
            }
        });
        assert!(
            periodic(&engine, &session, Some(1)),
            "outcomes not yet consumed"
        );
        assert!(
            !periodic(&engine, &session, Some(1)),
            "consumed by the last pass"
        );
    }

    /// A spend whose library record failed (marked) runs every pass until a
    /// scan finds its notes spent.
    #[test]
    fn a_marked_spend_runs_the_pass() {
        let dir = dw_testutil::private_tempdir();
        let engine = engine_at(dir.path());
        let (session, wallet) = first_launch(&engine);
        scanned(&engine, &session, wallet, 1, 1);
        mark(&engine, &session, wallet);
        assert!(periodic(&engine, &session, Some(1)), "a marked spend");
        spent_seen(&session, wallet, &MARKED_NULLIFIERS);
        assert!(markers(&engine, &session, wallet).is_empty());
        assert!(!periodic(&engine, &session, Some(1)));
    }

    /// The first pass after a relaunch scans with the tree kept, the
    /// watermark persisted and the count unchanged (at the pin the wallet's
    /// store restores no watermark; a restored one is not this session's).
    #[test]
    fn the_first_pass_after_a_relaunch_scans() {
        use platform_wallet::changeset::{
            PlatformWalletChangeSet, PlatformWalletPersistence, ShieldedChangeSet,
        };
        let dir = dw_testutil::private_tempdir();
        let engine = engine_at(dir.path());
        let (session, wallet) = first_launch(&engine);
        scanned(&engine, &session, wallet, 1, 1);
        let mut shielded = ShieldedChangeSet::default();
        shielded.synced_indices.insert(subwallet(wallet), 1);
        let changeset = PlatformWalletChangeSet {
            shielded: Some(shielded),
            ..Default::default()
        };
        (session.live().unwrap().store)
            .store(wallet.0, changeset)
            .unwrap();
        drop(session);
        engine
            .block_on(engine.close_network(DashNetwork::Regtest))
            .unwrap();
        let session = open(&engine);
        assert!(bind(&engine, &session, wallet), "bound from wallet.sqlite");
        let (s, m) = (Arc::clone(&session), session.manager().unwrap());
        let tree = engine.block_on(async move {
            let coordinator = pool::coordinator(&s, &m, None).await.unwrap();
            coordinator.store().read().await.tree_size().unwrap()
        });
        assert_eq!(tree, 1, "the tree is kept");
        assert!(
            periodic(&engine, &session, Some(1)),
            "not scanned this session"
        );
        scanned(&engine, &session, wallet, 0, 1);
        assert!(!periodic(&engine, &session, Some(1)));
    }

    /// A skip proves the pool unchanged, so the "Last checked" the status
    /// gives moves to it.
    #[test]
    fn an_idle_skip_moves_last_checked() {
        let dir = dw_testutil::private_tempdir();
        let engine = engine_at(dir.path());
        let (session, wallet) = first_launch(&engine);
        scanned(&engine, &session, wallet, 1, 1);
        let before = crate::events::unix_now();
        assert!(!periodic(&engine, &session, Some(1)));
        let state = engine
            .block_on(on_pool(&session, wallet, |_, lib| async move {
                Ok(pool::ShieldedLib::sync_state(&lib))
            }))
            .unwrap();
        assert!(
            state.last_sync_at.is_some_and(|at| at >= before),
            "{state:?}"
        );
    }

    /// A first scan whose rest-clock mark was not written (a failed
    /// `observe_rest`) keeps the periodic pass running, so the next one
    /// writes it.
    #[test]
    fn an_unmarked_rest_clock_runs_the_pass() {
        let dir = dw_testutil::private_tempdir();
        let engine = engine_at(dir.path());
        let (session, wallet) = first_launch(&engine);
        scanned_unrested(&engine, &session, wallet, 1, 1);
        assert!(periodic(&engine, &session, Some(1)), "the mark is retried");
        scanned(&engine, &session, wallet, 0, 1);
        assert!(!periodic(&engine, &session, Some(1)));
    }

    /// A periodic pass with Platform's count `count`, started on the engine
    /// and held from its count read's return until the sender is used.
    fn stalled(
        engine: &Engine,
        session: &Arc<NetworkSession>,
        count: Option<u64>,
        runs: impl Fn(&NetworkSession) -> bool + Send + Sync + 'static,
    ) -> (
        tokio::task::JoinHandle<bool>,
        tokio::sync::oneshot::Sender<()>,
    ) {
        *session.platform.notes_count.lock().unwrap() = Some(count);
        let (reached_tx, reached) = tokio::sync::oneshot::channel();
        let (resume, resume_rx) = tokio::sync::oneshot::channel();
        *session.platform.probe_pause.lock().unwrap() = Some(pool::PassPause {
            reached: reached_tx,
            resume: resume_rx,
        });
        let pass = pool::periodic_pass(Arc::clone(session), session.manager().unwrap(), runs);
        let pass = session.rt.spawn(pass);
        engine
            .block_on(async { tokio::time::timeout(Duration::from_secs(60), reached).await })
            .expect("the count read returned")
            .unwrap();
        (pass, resume)
    }

    #[test]
    fn an_older_probe_keeps_the_newer_pool_note_count() {
        let dir = dw_testutil::private_tempdir();
        let engine = engine_at(dir.path());
        let (session, _) = first_launch(&engine);
        let (pass, resume) = stalled(&engine, &session, Some(1), |_| false);
        let newest = (300, crate::events::unix_now() + 1);
        *session.platform.pool_notes.lock().unwrap() = Some(newest);
        resume.send(()).unwrap();
        assert!(!engine.block_on(pass).unwrap());
        assert_eq!(*session.platform.pool_notes.lock().unwrap(), Some(newest));
    }

    /// The loops start as `start_loops` marks them, under a new supervisor:
    /// its epoch.
    fn loops_started(session: &NetworkSession) -> u64 {
        let epoch = session.platform.recovery.names_runs.arm();
        session.platform.loops_on.store(true, Ordering::Release);
        epoch
    }

    fn wait_for_receive_check(session: &NetworkSession) {
        let check = &session.platform.shielded_receive_check;
        assert!(eventually(60, || check.try_lock().is_ok()));
    }

    fn receive_scans(session: &Arc<NetworkSession>, count: Option<u64>) -> bool {
        *session.platform.notes_count.lock().unwrap() = Some(count);
        let before = session.platform.passes_run.load(Ordering::SeqCst);
        session.shielded_receive_check().unwrap();
        wait_for_receive_check(session);
        session.platform.passes_run.load(Ordering::SeqCst) > before
    }

    #[test]
    fn receive_scans_only_for_growth_and_never_redrives_another_wallet() {
        let dir = dw_testutil::private_tempdir();
        let engine = engine_at(dir.path());
        let (session, wallet) = first_launch(&engine);
        scanned(&engine, &session, wallet, 3, 3);
        assert!(!receive_scans(&session, Some(4)), "loops stopped");
        loops_started(&session);
        assert!(!receive_scans(&session, None));
        assert!(!receive_scans(&session, Some(3)));
        assert!(receive_scans(&session, Some(4)));
        session.hub.forget_shielded_failures();
        cancelled_wallet(&engine, &session);
        assert!(
            !receive_scans(&session, Some(5)),
            "another wallet has a pending spend"
        );
        assert!(
            periodic(&engine, &session, Some(5)),
            "scheduled retry still runs"
        );
    }

    #[test]
    fn a_failed_receive_scan_leaves_retries_to_the_periodic_pass() {
        let dir = dw_testutil::private_tempdir();
        let engine = engine_at(dir.path());
        let (session, wallet) = first_launch(&engine);
        scanned(&engine, &session, wallet, 3, 3);
        loops_started(&session);
        assert!(receive_scans(&session, Some(4)));
        assert!(session.hub.shielded_pass_failed(wallet));
        assert!(
            !receive_scans(&session, Some(4)),
            "same growth after failure"
        );
        assert!(
            !receive_scans(&session, Some(5)),
            "further growth after failure"
        );
        assert!(periodic(&engine, &session, Some(5)), "scheduled retry");
        assert!(receive_scans(&session, Some(6)), "poll after recovery");
    }

    #[test]
    fn receive_checks_coalesce_and_do_not_hold_session_admission() {
        let dir = dw_testutil::private_tempdir();
        let engine = engine_at(dir.path());
        let (session, _) = first_launch(&engine);
        loops_started(&session);
        *session.platform.notes_count.lock().unwrap() = Some(Some(1));
        let (reached_tx, reached) = tokio::sync::oneshot::channel();
        let (resume, resume_rx) = tokio::sync::oneshot::channel();
        *session.platform.pass_pause.lock().unwrap() = Some(pool::PassPause {
            reached: reached_tx,
            resume: resume_rx,
        });
        session.shielded_receive_check().unwrap();
        engine.block_on(async {
            tokio::time::timeout(Duration::from_secs(60), reached)
                .await
                .unwrap()
                .unwrap()
        });
        assert_eq!(session.gate.admitted(), 0);
        session.shielded_receive_check().unwrap();
        engine.block_on(session.platform.deactivate(false));
        loops_started(&session);
        resume.send(()).unwrap();
        wait_for_receive_check(&session);
        assert_eq!(session.platform.passes_run.load(Ordering::SeqCst), 0);
    }

    /// A count read stalled past the close, its task blocked with the SDK,
    /// holds nothing of the session: the network reopens at once, and the
    /// pass, released, starts nothing.
    #[test]
    fn a_count_read_stalled_past_the_close_holds_nothing() {
        let dir = dw_testutil::private_tempdir();
        let engine = engine_at(dir.path());
        let (session, _) = first_launch(&engine);
        let before = session.platform.passes_run.load(Ordering::SeqCst);
        let (_unblock, block) = std::sync::mpsc::channel();
        *session.platform.probe_block.lock().unwrap() = Some(block);
        let (pass, resume) = stalled(&engine, &session, None, |_| true);
        engine
            .block_on(engine.close_network(DashNetwork::Regtest))
            .unwrap();
        let reopened = engine.block_on(engine.open_network(DashNetwork::Regtest, options()));
        assert!(reopened.is_ok(), "the reopen: {:?}", reopened.err());
        resume.send(()).unwrap();
        assert!(!engine.block_on(pass).unwrap(), "no pass after the close");
        assert_eq!(session.platform.passes_run.load(Ordering::SeqCst), before);
    }

    /// A count read that returns after an SPV stop starts no pass, so no scan
    /// and no spend's re-send, and none after a start since either: that is
    /// another run of the loops.
    #[test]
    fn a_count_read_stalled_past_a_stop_starts_no_pass() {
        let dir = dw_testutil::private_tempdir();
        let engine = engine_at(dir.path());
        let (session, _) = first_launch(&engine);
        let before = session.platform.passes_run.load(Ordering::SeqCst);
        for restart in [false, true] {
            let epoch = loops_started(&session);
            let runs = move |s: &NetworkSession| s.platform.loops_run(epoch);
            let (pass, resume) = stalled(&engine, &session, None, runs);
            engine.block_on(session.platform.deactivate(false));
            if restart {
                loops_started(&session);
            }
            resume.send(()).unwrap();
            assert!(!engine.block_on(pass).unwrap(), "restart {restart}");
            assert_eq!(session.platform.passes_run.load(Ordering::SeqCst), before);
        }
    }

    /// While its loops run, a count read that returns late still runs the
    /// pass, and an unchanged count still skips it.
    #[test]
    fn a_late_count_read_on_running_loops_runs_or_skips_the_pass() {
        let dir = dw_testutil::private_tempdir();
        let engine = engine_at(dir.path());
        let (session, wallet) = first_launch(&engine);
        let epoch = loops_started(&session);
        let runs = move |s: &NetworkSession| s.platform.loops_run(epoch);
        let before = session.platform.passes_run.load(Ordering::SeqCst);
        let (pass, resume) = stalled(&engine, &session, None, runs);
        resume.send(()).unwrap();
        assert!(engine.block_on(pass).unwrap());
        assert_eq!(
            session.platform.passes_run.load(Ordering::SeqCst),
            before + 1,
            "the read failed: the pass runs"
        );
        scanned(&engine, &session, wallet, 1, 1);
        let (pass, resume) = stalled(&engine, &session, Some(1), runs);
        resume.send(()).unwrap();
        assert!(engine.block_on(pass).unwrap());
        assert_eq!(
            session.platform.passes_run.load(Ordering::SeqCst),
            before + 1,
            "unchanged: skipped"
        );
    }

    /// A count read whose verification blocks its thread past the budget is a
    /// failed read: the pass runs without waiting for it, and nothing is
    /// stamped.
    #[test]
    fn a_count_read_blocked_past_the_budget_runs_the_pass() {
        let dir = dw_testutil::private_tempdir();
        let engine = engine_at(dir.path());
        let (session, wallet) = first_launch(&engine);
        scanned(&engine, &session, wallet, 1, 1);
        *session.platform.notes_count.lock().unwrap() = Some(Some(1));
        let (unblock, block) = std::sync::mpsc::channel();
        *session.platform.probe_block.lock().unwrap() = Some(block);
        let before = session.platform.passes_run.load(Ordering::SeqCst);
        let pass = pool::periodic_pass(Arc::clone(&session), session.manager().unwrap(), |_| true);
        let pass = session.rt.spawn(pass);
        let ran =
            engine.block_on(async { tokio::time::timeout(Duration::from_secs(60), pass).await });
        assert!(ran.expect("the pass waited for the blocked read").unwrap());
        assert_eq!(
            session.platform.passes_run.load(Ordering::SeqCst),
            before + 1
        );
        assert_eq!(
            session.platform.shielded_checked_at.load(Ordering::SeqCst),
            0
        );
        drop(unblock);
    }

    /// A pass whose read returned while its loops ran, but which waited for
    /// its locks behind a spend until after an SPV stop, starts nothing.
    #[test]
    fn a_pass_queued_behind_a_spend_starts_nothing_after_a_stop() {
        let dir = dw_testutil::private_tempdir();
        let engine = engine_at(dir.path());
        let (session, _) = first_launch(&engine);
        let epoch = loops_started(&session);
        *session.platform.notes_count.lock().unwrap() = Some(None);
        let (queued_tx, queued) = tokio::sync::oneshot::channel();
        *session.platform.spends_queued.lock().unwrap() = Some(queued_tx);
        let spend = engine.block_on(session.platform.shielded_spends.write());
        let before = session.platform.passes_run.load(Ordering::SeqCst);
        let runs = move |s: &NetworkSession| s.platform.loops_run(epoch);
        let pass = pool::periodic_pass(Arc::clone(&session), session.manager().unwrap(), runs);
        let pass = session.rt.spawn(pass);
        engine
            .block_on(async { tokio::time::timeout(Duration::from_secs(60), queued).await })
            .expect("the pass waits for its locks")
            .unwrap();
        engine.block_on(session.platform.deactivate(false));
        drop(spend);
        assert!(!engine.block_on(pass).unwrap(), "no pass after the stop");
        assert_eq!(session.platform.passes_run.load(Ordering::SeqCst), before);
    }

    /// A pass admitted while its loops ran, but which waited on the shielded
    /// store behind another pass's scan (in its idle check: admission reads
    /// no store) until after an SPV stop and its quiesce, starts nothing.
    #[test]
    fn a_pass_queued_behind_a_scan_starts_nothing_after_a_stop() {
        let dir = dw_testutil::private_tempdir();
        let engine = engine_at(dir.path());
        let (session, _) = first_launch(&engine);
        let epoch = loops_started(&session);
        *session.platform.notes_count.lock().unwrap() = Some(Some(u64::MAX));
        let manager = session.manager().unwrap();
        let coordinator = engine.block_on(manager.shielded_coordinator()).unwrap();
        let (admitting_tx, admitting) = tokio::sync::oneshot::channel();
        *session.platform.admitting.lock().unwrap() = Some(admitting_tx);
        let scan = engine.block_on(coordinator.store().write());
        let before = session.platform.passes_run.load(Ordering::SeqCst);
        let runs = move |s: &NetworkSession| s.platform.loops_run(epoch);
        let pass = pool::periodic_pass(Arc::clone(&session), Arc::clone(&manager), runs);
        let pass = session.rt.spawn(pass);
        engine
            .block_on(async { tokio::time::timeout(Duration::from_secs(60), admitting).await })
            .expect("the pass is admitted")
            .unwrap();
        engine.block_on(session.platform.deactivate(false));
        assert!(engine.block_on(manager.shielded_sync().quiesce()));
        drop(scan);
        assert!(!engine.block_on(pass).unwrap(), "no pass after the stop");
        assert_eq!(session.platform.passes_run.load(Ordering::SeqCst), before);
    }
}

/// The rows of `shielded_pending_spends` for `wallet`, read from the file.
fn pending_rows(data_dir: &Path, wallet: WalletId) -> Vec<(Vec<u8>, Vec<u8>)> {
    let db = data_dir.join(pool::SHIELDED_DB_FILE);
    let conn =
        rusqlite::Connection::open_with_flags(&db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    let mut stmt = conn
        .prepare(
            "SELECT activity_id, st_bytes FROM shielded_pending_spends \
             WHERE wallet_id = ?1 ORDER BY activity_id",
        )
        .unwrap();
    stmt.query_map([wallet.0.as_slice()], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// [`pending_rows`] as [`stash_spends`] writes them.
fn stashed_rows() -> Vec<(Vec<u8>, Vec<u8>)> {
    (spends().into_iter())
        .map(|r| (r.activity_id.to_vec(), r.st_bytes))
        .collect()
}

/// Arms `data_dir`'s next open to configure shielded before it reads the
/// journal, and the journal's read to fail once on an imported row.
fn shielded_before_a_failing_journal(data_dir: &Path) {
    let journal = data_dir.join(dw_appdb::dispatch::DISPATCH_DB_FILE);
    rusqlite::Connection::open(&journal)
        .unwrap()
        .execute(
            "INSERT INTO shielded_artifact (wallet, activity, origin, st_hash, status, at) \
             VALUES (?1, ?2, 'imported_redrive', ?3, 'unclassified', 1)",
            rusqlite::params![[0x5a_u8; 32], [0x77_u8; 32], [0x88_u8; 32]],
        )
        .unwrap();
    dw_appdb::fault::arm_fault(&journal, dw_appdb::fault::Fault::ClassifyWrite);
    (crate::session::SHIELDED_BEFORE_JOURNAL.lock().unwrap()).push(data_dir.to_path_buf());
}

/// The open's error for the journal read that failed.
fn assert_journal_failed(failed: Result<Arc<NetworkSession>, EngineError>) {
    assert!(
        matches!(&failed, Err(EngineError::Storage(e)) if e.contains("imported shielded spends")),
        "{:?}",
        failed.err()
    );
}

/// The refusal of an open while a failed open keeps the database.
fn assert_refused_until_restart(retry: Result<Arc<NetworkSession>, EngineError>) {
    let refused = retry.err().expect("the retry is refused");
    assert!(
        matches!(
            &refused,
            EngineError::StorageInUse {
                retryable: false,
                ..
            }
        ),
        "{refused:?}"
    );
    assert_eq!(refused.code(), "storage_in_use");
    assert_eq!(
        refused.to_string(),
        format!(
            "wallet storage in use: {}",
            crate::session::KEPT_AFTER_FAILED_OPEN_REFUSAL
        )
    );
}

/// Q86 F1: shielded is configured only once a session exists. Were it
/// configured before a failed journal read (armed here; no open does it),
/// the open lets nothing go: its wallets stay loaded, the database stays
/// held, the retry is refused until a restart, and the stored spends' rows
/// stay as they were.
#[test]
fn a_failed_open_with_the_shielded_store_configured_keeps_its_spends() {
    let dir = dw_testutil::private_tempdir();
    let engine = engine_at(dir.path());
    let (session, wallet) = first_launch(&engine);
    let s = Arc::clone(&session);
    engine.block_on(async move { stash_spends(&s, wallet).await });
    let data_dir = session.data_dir().to_path_buf();
    let before = pending_rows(&data_dir, wallet);
    assert_eq!(before, stashed_rows());
    // A quit, since a close in the app is refused while a spend is stored.
    drop(session);
    engine.block_on(engine.shutdown()).unwrap();
    drop(engine);
    let engine = engine_at(dir.path());

    shielded_before_a_failing_journal(&data_dir);
    assert_journal_failed(engine.block_on(engine.open_network(DashNetwork::Regtest, options())));
    assert_eq!(
        crate::session::failed_open_probe::ended(&data_dir),
        [(true, false)],
        "the failed open kept its wallet loaded and its database held"
    );
    assert!(crate::session::held_after_failed_open(&data_dir));
    assert_refused_until_restart(
        engine.block_on(engine.open_network(DashNetwork::Regtest, options())),
    );
    assert_eq!(pending_rows(&data_dir, wallet), before);
}

/// Q86 F1, past the journal: an open whose shielded store was configured
/// (armed here; no open does it) and whose history load then fails lets
/// nothing go either. The close of its session keeps the wallets loaded and
/// the database held, the retry is refused until a restart, and the stored
/// spends' rows stay as they were.
#[test]
fn a_failed_history_load_with_the_shielded_store_configured_keeps_its_spends() {
    let dir = dw_testutil::private_tempdir();
    let engine = engine_at(dir.path());
    let (session, wallet) = first_launch(&engine);
    let s = Arc::clone(&session);
    engine.block_on(async move { stash_spends(&s, wallet).await });
    let data_dir = session.data_dir().to_path_buf();
    let before = pending_rows(&data_dir, wallet);
    assert_eq!(before, stashed_rows());
    // A quit, since a close in the app is refused while a spend is stored.
    drop(session);
    engine.block_on(engine.shutdown()).unwrap();
    drop(engine);
    let engine = engine_at(dir.path());

    (crate::session::SHIELDED_BEFORE_JOURNAL.lock().unwrap()).push(data_dir.clone());
    (crate::session::FAIL_HISTORY_LOAD_IN.lock().unwrap()).push(data_dir.clone());
    let failed = engine.block_on(engine.open_network(DashNetwork::Regtest, options()));
    assert!(
        matches!(&failed, Err(EngineError::Storage(e)) if e.contains("history load failed")),
        "{:?}",
        failed.err()
    );
    assert_eq!(
        crate::session::failed_open_probe::ended(&data_dir),
        [(true, false)],
        "the failed open kept its wallet loaded and its database held"
    );
    assert!(crate::session::held_after_failed_open(&data_dir));
    assert_refused_until_restart(
        engine.block_on(engine.open_network(DashNetwork::Regtest, options())),
    );
    assert_eq!(pending_rows(&data_dir, wallet), before);
}

/// Where the failed-open test's child processes keep their data root.
const FAILED_OPEN_ROOT: &str = "DW_Q86_FAILED_OPEN_ROOT";

/// Runs `test`, one of this file's ignored child tests, over `root`.
fn run_child(test: &str, root: &Path) {
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            &format!("platform::shielded_close_tests::{test}"),
            "--exact",
            "--ignored",
            "--test-threads=1",
        ])
        .env(FAILED_OPEN_ROOT, root)
        .output()
        .unwrap();
    assert!(
        child.status.success(),
        "{test} failed: {}{}",
        String::from_utf8_lossy(&child.stdout),
        String::from_utf8_lossy(&child.stderr)
    );
}

fn core_balance(session: &NetworkSession, wallet: WalletId) -> u64 {
    (session.balances(&wallet).unwrap())
        .expect("the wallet's state is read at its load")
        .total
}

/// The first launch of the next test, in a child process: a paid wallet
/// with [`spends`] stored, then a quit.
#[test]
#[ignore = "a child process of a_failed_open_with_the_store_configured_refuses_the_retry_and_relaunches_intact"]
fn failed_open_first_launch_child() {
    let Some(root) = std::env::var_os(FAILED_OPEN_ROOT) else {
        return;
    };
    let root = Path::new(&root);
    let engine = engine_at(root);
    let (session, wallet) = first_launch(&engine);
    let paid = crate::mempool_sync_tests::paid_and_stored(&engine, &session, wallet);
    assert_eq!(core_balance(&session, wallet), paid);
    let s = Arc::clone(&session);
    engine.block_on(async move { stash_spends(&s, wallet).await });
    std::fs::write(root.join("wallet"), wallet.to_string()).unwrap();
    std::fs::write(root.join("balance"), paid.to_string()).unwrap();
    std::fs::write(
        root.join("data_dir"),
        session.data_dir().as_os_str().as_encoded_bytes(),
    )
    .unwrap();
    engine.block_on(engine.shutdown()).unwrap();
    std::process::exit(0);
}

/// The relaunch of the next test, in a child process: the open succeeds,
/// with the wallet loaded, its balance and its stored spends as they were.
#[test]
#[ignore = "a child process of a_failed_open_with_the_store_configured_refuses_the_retry_and_relaunches_intact"]
fn failed_open_relaunch_child() {
    let Some(root) = std::env::var_os(FAILED_OPEN_ROOT) else {
        return;
    };
    let root = Path::new(&root);
    let read = |name: &str| std::fs::read_to_string(root.join(name)).unwrap();
    let wallet: WalletId = read("wallet").parse().unwrap();
    let engine = engine_at(root);
    let session = open(&engine);
    assert!(session.require_wallet(&wallet).is_ok(), "loaded");
    assert_eq!(core_balance(&session, wallet).to_string(), read("balance"));
    engine
        .block_on(session.vault_op(|v| v.unlock(PASS, UnlockScope::Full)))
        .unwrap();
    let (s, m) = (Arc::clone(&session), session.manager().unwrap());
    let mut stored = engine.block_on(async move {
        let coordinator = pool::coordinator(&s, &m, None).await.unwrap();
        let store = coordinator.store().read().await;
        store.pending_redrives(subwallet(wallet)).unwrap()
    });
    stored.sort_by_key(|r| r.activity_id);
    assert_eq!(stored, spends());
    std::fs::write(root.join("relaunched"), "ok").unwrap();
    engine.block_on(engine.shutdown()).unwrap();
    std::process::exit(0);
}

/// Every file under `dir`: its path, size and SHA-256. The `held` files,
/// each of which must exist, give their size alone: a live holder's
/// exclusive lock makes Windows refuse to read them (os error 33).
fn files_under(dir: &Path, held: &[&Path]) -> Vec<(std::path::PathBuf, u64, [u8; 32])> {
    for path in held {
        assert!(path.is_file(), "{} is held", path.display());
    }
    let mut files = Vec::new();
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(d) = dirs.pop() {
        for entry in std::fs::read_dir(&d).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
            } else if held.contains(&path.as_path()) {
                let len = std::fs::metadata(&path).unwrap().len();
                files.push((path, len, [0; 32]));
            } else {
                let bytes = std::fs::read(&path).unwrap();
                files.push((path, bytes.len() as u64, Sha256::digest(&bytes).into()));
            }
        }
    }
    files.sort();
    files
}

/// The second launch of the next test, in a child process: shielded is
/// configured before the journal is read (armed here; no open does it) and
/// the journal's read fails once. The open returns that error with every
/// wallet kept loaded, and a retry in this process is refused with the
/// restart message, not the persister's "already open" and not an empty or
/// missing wallet, and writes nothing under the data root. Then the
/// process exits.
#[test]
#[ignore = "a child process of a_failed_open_with_the_store_configured_refuses_the_retry_and_relaunches_intact"]
fn failed_open_and_retry_child() {
    let Some(root) = std::env::var_os(FAILED_OPEN_ROOT) else {
        return;
    };
    let root = Path::new(&root);
    let data_dir =
        std::path::PathBuf::from(std::fs::read_to_string(root.join("data_dir")).unwrap());
    shielded_before_a_failing_journal(&data_dir);

    let engine = engine_at(root);
    assert_journal_failed(engine.block_on(engine.open_network(DashNetwork::Regtest, options())));
    std::fs::write(root.join("failed"), "ok").unwrap();

    // The engine's instance lock and the shielded store's owner lock.
    let instance_lock = root.join("data").join(dw_fs::instance::InstanceLock::FILE);
    let store_lock = data_dir.join(format!("{}.lock", pool::SHIELDED_DB_FILE));
    let held = [instance_lock.as_path(), store_lock.as_path()];
    let before = files_under(&root.join("data"), &held);
    assert_refused_until_restart(
        engine.block_on(engine.open_network(DashNetwork::Regtest, options())),
    );
    assert_eq!(
        files_under(&root.join("data"), &held),
        before,
        "the refusal writes nothing"
    );
    std::fs::write(root.join("retried"), "ok").unwrap();
    std::process::exit(0);
}

/// The failed open's keep, end to end, each launch its own process: the
/// first stores a paid wallet's spends and quits; the second's open fails
/// with shielded configured before the journal read, which keeps every
/// wallet loaded, and its retry is refused until a restart; the third
/// opens with the wallet, its balance and its stored spends intact. The
/// stored spends' rows stay as they were throughout.
#[test]
fn a_failed_open_with_the_store_configured_refuses_the_retry_and_relaunches_intact() {
    let dir = dw_testutil::private_tempdir();
    let read = |name: &str| std::fs::read_to_string(dir.path().join(name)).unwrap();
    run_child("failed_open_first_launch_child", dir.path());
    let wallet: WalletId = read("wallet").parse().unwrap();
    let data_dir = std::path::PathBuf::from(read("data_dir"));
    let before = pending_rows(&data_dir, wallet);
    assert_eq!(before, stashed_rows());

    run_child("failed_open_and_retry_child", dir.path());
    assert_eq!(
        (read("failed"), read("retried")),
        ("ok".into(), "ok".into())
    );
    assert_eq!(pending_rows(&data_dir, wallet), before);

    run_child("failed_open_relaunch_child", dir.path());
    assert_eq!(read("relaunched"), "ok");
    assert_eq!(pending_rows(&data_dir, wallet), before);
}
