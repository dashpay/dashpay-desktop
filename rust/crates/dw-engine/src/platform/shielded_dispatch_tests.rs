//! The engine's dispatch hook (`shielded_pool::EngineDispatch`) over the
//! real library's coordinator and the real dispatch journal: what it
//! accepts before a spend's first broadcast, what a pass may re-send, the
//! hook's place on every open of the shielded store, and the refusals
//! while it is not set. No network: each test stages what the library
//! holds when it asks the hook (the account's notes and the stored, unsent
//! spend) and calls a hook built as [`pool::coordinator`] builds the one it
//! sets.

use std::sync::Arc;
use std::time::Duration;

use dw_appdb::dispatch::{
    ArtifactKind, ArtifactOrigin, ArtifactStatus, NewShieldedArtifact, ShieldedArtifact,
};
use dw_vault::SHIELDED_ACCOUNT;
use platform_wallet::wallet::shielded::store::PendingRedrive;
use platform_wallet::wallet::shielded::{
    DispatchedNote, NetworkShieldedCoordinator, ShieldedActivityEntry, ShieldedActivityKind,
    ShieldedActivityStatus, ShieldedDirection, ShieldedDispatch, ShieldedDispatchKind,
    ShieldedDispatchPayload, ShieldedStore, SubwalletId,
};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use super::super::shielded_pool::{self as pool, EngineDispatch, ShieldedLib, on_pool};
use super::super::topup_tests::{self, PASS, options};
use super::{NOTE, bound_address, core_address, note, signed_spend};
use crate::{DashNetwork, EngineError, ImportOptions, NetworkSession};

#[path = "shielded_tests/open_sends.rs"]
mod open_sends;

/// A nullifier no note of the account has: a padding action's.
const PADDING: [u8; 32] = [0xee; 32];

/// A second wallet's recovery phrase (BIP-39's test vector).
const OTHER_PHRASE: &str =
    "legal winner thank year wave sausage worth useful legal winner thank yellow";

fn wait_until(what: impl Fn() -> bool, why: &str) {
    for _ in 0..4_000 {
        if what() {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("{why}");
}

/// A real session, its wallet bound through the facade's open (which
/// configures the coordinator and sets the hook), with a hook over the
/// same session and coordinator.
struct Hooked {
    account: u32,
    f: topup_tests::Fixture,
    coordinator: Arc<NetworkShieldedCoordinator>,
    hook: Arc<EngineDispatch>,
    /// The notes each spend `n` last took and its kind, which its signed
    /// bytes spend.
    signed: std::sync::Mutex<std::collections::HashMap<u8, (Vec<u64>, ShieldedDispatchKind)>>,
}

impl Hooked {
    fn new() -> Self {
        Self::over(topup_tests::fixture(true))
    }

    fn over(f: topup_tests::Fixture) -> Self {
        assert!(bound_address(&f.engine, &f.session, f.wallet).0.is_bound());
        let manager = f.session.manager().unwrap();
        let coordinator = (f.engine.block_on(manager.shielded_coordinator())).unwrap();
        let hook = Arc::new(EngineDispatch::new(&f.session, &coordinator));
        Self {
            account: SHIELDED_ACCOUNT,
            f,
            coordinator,
            hook,
            signed: Default::default(),
        }
    }

    fn subwallet(&self) -> SubwalletId {
        SubwalletId::new(self.f.wallet.0, self.account)
    }

    /// Gives the account the notes at `positions`.
    fn hold_notes(&self, positions: &[u64]) {
        let (coordinator, id) = (Arc::clone(&self.coordinator), self.subwallet());
        let notes: Vec<_> = positions.iter().map(|p| note(*p, NOTE)).collect();
        self.f.engine.block_on(async move {
            let mut store = coordinator.store().write().await;
            for n in &notes {
                store.save_note(id, n).unwrap();
            }
        });
    }

    /// Stores spend `n` unsent, as the library does before it asks the
    /// hook, reserving the notes at `positions`.
    fn store_unsent(&self, n: u8, positions: &[u64]) {
        self.store_unsent_as(n, positions, ShieldedDispatchKind::Transfer);
    }

    /// [`Self::store_unsent`] of a spend of `kind`.
    fn store_unsent_as(&self, n: u8, positions: &[u64], kind: ShieldedDispatchKind) {
        self.sign(n, positions, kind);
        let (coordinator, id) = (Arc::clone(&self.coordinator), self.subwallet());
        let redrive = PendingRedrive {
            spend_context: None,
            activity_id: [n; 32],
            anchor: [0xa0; 32],
            nullifiers: positions.iter().map(|p| note(*p, NOTE).nullifier).collect(),
            st_bytes: self.st_bytes(n),
            attempts: 0,
            identity_nonce_finalized: false,
            identity_user_abandoned: false,
            anchor_height: Some(ANCHOR_HEIGHT),
        };
        self.f.engine.block_on(async move {
            (coordinator.store().write().await)
                .arm_redrive(id, redrive)
                .unwrap();
        });
    }

    /// The payload the library hands the hook for spend `n` selecting the
    /// notes at `positions`: one note is padded to two actions.
    fn payload(&self, n: u8, positions: &[u64]) -> ShieldedDispatchPayload {
        self.payload_as(n, positions, ShieldedDispatchKind::Transfer)
    }

    /// [`Self::payload`] of a spend of `kind`.
    fn payload_as(
        &self,
        n: u8,
        positions: &[u64],
        kind: ShieldedDispatchKind,
    ) -> ShieldedDispatchPayload {
        let selected_notes: Vec<_> = (positions.iter())
            .map(|p| note(*p, NOTE))
            .map(|n| DispatchedNote {
                nullifier: n.nullifier,
                cmx: n.cmx,
                value: n.value,
                position: n.position,
            })
            .collect();
        self.sign(n, positions, kind);
        ShieldedDispatchPayload {
            token_spend: None,
            kind,
            wallet_id: self.f.wallet.0,
            account_index: self.account,
            activity_id: [n; 32],
            st_hash: self.st_hash(n),
            st_bytes: self.st_bytes(n),
            anchor: [0xa0; 32],
            selected_notes,
            published_nullifiers: published(positions),
        }
    }

    /// Notes, the stored spend and the payload of spend `n` taking the
    /// notes at `positions`, all consistent.
    fn staged(&self, n: u8, positions: &[u64]) -> ShieldedDispatchPayload {
        self.staged_as(n, positions, ShieldedDispatchKind::Transfer)
    }

    /// [`Self::staged`] of a spend of `kind`.
    fn staged_as(
        &self,
        n: u8,
        positions: &[u64],
        kind: ShieldedDispatchKind,
    ) -> ShieldedDispatchPayload {
        self.hold_notes(positions);
        self.store_unsent_as(n, positions, kind);
        self.payload_as(n, positions, kind)
    }

    fn dispatch(&self, payload: ShieldedDispatchPayload) -> Result<(), String> {
        let hook = Arc::clone(&self.hook);
        (self.f.engine)
            .block_on(async move { hook.dispatch(payload).await })
            .map_err(|e| e.reason)
    }

    fn admit(&self, account: u32, n: u8, hash: [u8; 32]) -> Result<(), String> {
        let (hook, wallet) = (Arc::clone(&self.hook), self.f.wallet.0);
        (self.f.engine)
            .block_on(async move { hook.admit(wallet, account, [n; 32], hash).await })
            .map_err(|e| e.reason)
    }

    fn artifact(&self, n: u8) -> Option<ShieldedArtifact> {
        artifact(&self.f, n)
    }

    /// The signed bytes of spend `n`, of the notes it last took (none if
    /// it took none).
    fn st_bytes(&self, n: u8) -> Vec<u8> {
        let signed = self.signed.lock().unwrap().get(&n).cloned();
        let (positions, kind) = signed.unwrap_or((Vec::new(), ShieldedDispatchKind::Transfer));
        signed_spend(n, &kind, [0xa0; 32], &published(&positions))
    }

    fn st_hash(&self, n: u8) -> [u8; 32] {
        Sha256::digest(self.st_bytes(n)).into()
    }

    fn sign(&self, n: u8, positions: &[u64], kind: ShieldedDispatchKind) {
        (self.signed.lock().unwrap()).insert(n, (positions.to_vec(), kind));
    }

    /// Rewrites the journal row of spend `n` in place, as a later writer
    /// of its state would leave it: `set` is the SQL after `SET`.
    fn rewrite(&self, n: u8, set: &str) {
        self.rewriter(n, set)();
    }

    /// [`Self::rewrite`], to run later (from a library's pass).
    fn rewriter(&self, n: u8, set: &str) -> impl FnOnce() + Send + 'static {
        let path = (self.f.session.data_dir()).join(dw_appdb::dispatch::DISPATCH_DB_FILE);
        let (wallet, set) = (self.f.wallet.0, set.to_owned());
        move || {
            let changed = rusqlite::Connection::open(path)
                .unwrap()
                .execute(
                    &format!(
                        "UPDATE shielded_artifact SET {set} WHERE wallet = ?1 AND activity = ?2"
                    ),
                    rusqlite::params![&wallet[..], &[n; 32][..]],
                )
                .unwrap();
            assert_eq!(changed, 1, "one artifact row");
        }
    }

    /// The wallet's background lease, created while the vault is unlocked.
    fn lease(&self) {
        let (s, wallet) = (Arc::clone(&self.f.session), self.f.wallet);
        self.f.engine.block_on(async move {
            s.ensure_background().await;
            assert!(s.leases.background(&wallet).is_some());
        });
    }

    /// Runs `during` while a quit (`Engine::shutdown`) has begun and is held
    /// after its lock, before the session closes: the Platform supervisor's
    /// task, which the close cancels and awaits first
    /// (`PlatformRuntime::deactivate`), waits until `during` returns. The
    /// quit then completes.
    fn during_a_held_quit<T>(&self, during: impl FnOnce() -> T) -> T {
        use super::super::runtime::{Supervisor, guard};
        let (reached_tx, reached) = std::sync::mpsc::channel();
        let release = Arc::new(tokio::sync::Notify::new());
        let (cancel, mut cancelled) = tokio::sync::watch::channel(false);
        let (signals, _signals) = tokio::sync::mpsc::unbounded_channel();
        let task = {
            let release = Arc::clone(&release);
            self.f.session.rt.spawn(async move {
                let _ = cancelled.changed().await;
                let _ = reached_tx.send(());
                release.notified().await;
            })
        };
        *guard(&self.f.session.platform.supervisor) = Some(Supervisor {
            cancel,
            signals,
            task: Some(task),
            running: true,
        });
        std::thread::scope(|scope| {
            let quit = scope.spawn(|| self.f.engine.block_on(self.f.engine.shutdown()));
            reached
                .recv_timeout(Duration::from_secs(30))
                .expect("the quit never began");
            struct Release(Arc<tokio::sync::Notify>);
            impl Drop for Release {
                fn drop(&mut self) {
                    self.0.notify_one();
                }
            }
            let out = {
                let _release = Release(release);
                during()
            };
            quit.join().unwrap().unwrap();
            out
        })
    }

    /// The attempts of the stored spend `n`; `None` once it is gone.
    fn attempts(&self, n: u8) -> Option<u32> {
        let (coordinator, wallet) = (Arc::clone(&self.coordinator), self.f.wallet.0);
        (self.f.engine)
            .block_on(async move { stored_spends(&coordinator, wallet).await })
            .unwrap()
            .into_iter()
            .find(|(_, r)| r.activity_id == [n; 32])
            .map(|(_, r)| r.attempts)
    }
}

/// The proved height at which a test spend's anchor was in Platform's
/// recorded set, as the library keeps it with each record.
const ANCHOR_HEIGHT: u64 = 1_000;

/// `wallet`'s stored spend records, as the library holds them.
async fn stored_spends(
    coordinator: &NetworkShieldedCoordinator,
    wallet: [u8; 32],
) -> Result<Vec<(SubwalletId, PendingRedrive)>, String> {
    (coordinator.store().read().await)
        .pending_redrives_for_wallet(wallet)
        .map_err(|e| e.to_string())
}

/// What the library does with stored spend `n` the hook refused before its
/// first broadcast (operations.rs `settle_failed_spend`): its record retired
/// and its notes released, its history row failed.
fn refuse_undelivered<S: ShieldedStore>(store: &mut S, id: SubwalletId, n: u8)
where
    S::Error: std::fmt::Debug,
{
    let record = (store.pending_redrives(id).unwrap().into_iter())
        .find(|r| r.activity_id == [n; 32])
        .expect("the stored spend");
    assert!(store.retire_undelivered_spend(id, &[n; 32], &[]).unwrap());
    for nullifier in &record.nullifiers {
        store.clear_pending(id, nullifier).unwrap();
    }
    let entry = ShieldedActivityEntry {
        id: [n; 32],
        kind: ShieldedActivityKind::Sent,
        direction: ShieldedDirection::Out,
        amount: 1_000,
        fee: None,
        counterparty: None,
        memo: None,
        block_height: None,
        status: ShieldedActivityStatus::Failed,
        created_at_ms: 0,
        min_note_position: None,
        note_cmxs: Vec::new(),
        spent_nullifiers: record.nullifiers,
    };
    store.save_activity(id, &entry).unwrap();
}

/// #1178 item 7: the dispatch hook stages only the amount and fee of the
/// library's row in app.sqlite, never its recipient or memo, and the
/// journal's settlement of the spend deletes that staging record. The
/// confirmed row keeps its recipient and memo in shielded storage.
#[test]
fn shielded_metadata_dispatch_encrypts_and_settlement_deletes() {
    let h = Hooked::new();
    let payload = h.staged(1, &[1, 2]);
    let key = pool::dispatch_activity_key(payload.st_hash);
    let spent = nullifiers(&[1, 2]);
    let row = |status, block_height| ShieldedActivityEntry {
        id: [1; 32],
        kind: ShieldedActivityKind::Sent,
        direction: ShieldedDirection::Out,
        amount: 123,
        fee: Some(7),
        counterparty: Some(b"zs1fixture-recipient".to_vec()),
        memo: Some(b"fixture memo".to_vec()),
        block_height,
        status,
        created_at_ms: 1_797_000_000_000,
        min_note_position: None,
        note_cmxs: Vec::new(),
        spent_nullifiers: spent.clone(),
    };
    let (coordinator, subwallet) = (Arc::clone(&h.coordinator), h.subwallet());
    let pending = row(ShieldedActivityStatus::Pending, None);
    h.f.engine.block_on(async move {
        (coordinator.store().write().await)
            .save_activity(subwallet, &pending)
            .unwrap();
    });

    assert_eq!(h.dispatch(payload), Ok(()));
    let staged = h.setting(key.clone()).expect("a staged row");
    assert!(staged.starts_with("v1:"));
    let staged: serde_json::Value = super::super::shielded_metadata::open(
        h.f.session.vault(),
        &h.f.wallet.to_string(),
        &key,
        &staged,
    )
    .unwrap();
    assert_eq!(staged, serde_json::json!({"amount":123,"fee":7}));

    let (coordinator, confirmed) = (
        Arc::clone(&h.coordinator),
        row(ShieldedActivityStatus::Confirmed, Some(101)),
    );
    h.f.engine.block_on(async move {
        let mut store = coordinator.store().write().await;
        for nullifier in &confirmed.spent_nullifiers {
            store.clear_pending(subwallet, nullifier).unwrap();
        }
        store.clear_redrive(subwallet, &[1; 32]).unwrap();
        store.save_activity(subwallet, &confirmed).unwrap();
    });
    let (session, coordinator, wallet) = (
        Arc::clone(&h.f.session),
        Arc::clone(&h.coordinator),
        h.f.wallet,
    );
    h.f.engine.block_on(async move {
        pool::settle_outcomes(&session, &coordinator, wallet).await;
    });
    assert_eq!(h.artifact(1).unwrap().status, ArtifactStatus::Executed);
    assert_eq!(
        h.setting(key.clone()),
        None,
        "settlement deletes the staging record"
    );

    // An older build may have stopped between settling the artifact and
    // deleting its plaintext dispatch details.
    let db = &h.f.session.live().unwrap().appdb;
    let scope = dw_appdb::local_scope(&h.f.wallet.to_string());
    db.set_setting_durable(
        dw_appdb::GLOBAL_SCOPE,
        super::super::shielded_metadata::MIGRATED,
        None,
    )
    .unwrap();
    db.set_setting_durable(&scope, &key, Some(r#"{"amount":123,"fee":7}"#))
        .unwrap();
    h.f.session.vault().lock();
    h.f.engine
        .block_on(
            h.f.session
                .vault_op(|vault| vault.unlock(PASS, dw_vault::UnlockScope::Full)),
        )
        .unwrap();
    assert_eq!(
        h.setting(key),
        None,
        "migration drops stale staging once executed"
    );

    let coordinator = Arc::clone(&h.coordinator);
    let kept = h.f.engine.block_on(async move {
        (coordinator.store().read().await)
            .get_activity_by_entry_id(subwallet, &[1; 32])
            .unwrap()
            .expect("the confirmed row")
    });
    assert_eq!(kept.status, ShieldedActivityStatus::Confirmed);
    assert_eq!(
        kept.counterparty.as_deref(),
        Some(&b"zs1fixture-recipient"[..])
    );
    assert_eq!(kept.memo.as_deref(), Some(&b"fixture memo"[..]));
}

#[test]
fn shielded_metadata_locked_dispatch_keeps_commitments_and_hydrates_on_unlock() {
    use super::super::{shielded_metadata, shielded_release};

    let h = Hooked::new();
    let payload = h.staged(1, &[1, 2]);
    let activity = payload.activity_id;
    let key = pool::dispatch_activity_key(payload.st_hash);
    let cmxs = shielded_release::spend_output_commitments(&payload.st_bytes);
    assert!(!cmxs.is_empty());
    assert_eq!(h.dispatch(payload), Ok(()));
    let session = &h.f.session;
    let wallet = h.f.wallet;
    let sealed = shielded_metadata::seal(
        session.vault(),
        &wallet.to_string(),
        &key,
        &serde_json::json!({"amount": 123, "fee": 7}),
    )
    .unwrap();
    session
        .live()
        .unwrap()
        .appdb
        .set_setting_durable(
            &dw_appdb::local_scope(&wallet.to_string()),
            &key,
            Some(&sealed),
        )
        .unwrap();

    let read = || {
        h.f.engine.block_on(async {
            assert!(pool::keep_spend_rows(session, &h.coordinator, wallet).await);
            h.coordinator
                .store()
                .read()
                .await
                .get_activity_by_entry_id(h.subwallet(), &activity)
                .unwrap()
                .unwrap()
        })
    };
    session.vault().lock();
    let locked = read();
    assert_eq!((locked.amount, locked.fee), (0, None));
    assert_eq!(locked.note_cmxs, cmxs);

    h.f.engine
        .block_on(session.vault_op(|vault| vault.unlock(PASS, dw_vault::UnlockScope::Full)))
        .unwrap();
    assert_eq!(
        read(),
        ShieldedActivityEntry {
            amount: 123,
            fee: Some(7),
            ..locked
        }
    );
}

/// The library keeps Activity rows in memory only, and after a restart a
/// failed dispatched spend's row is rebuilt from its staging record. So a
/// spend the journal settles not executed keeps the record: its amount and
/// fee, never a recipient or memo. A sync pass settles it, or a failed
/// invoice payment does at once, and either frees its invoice.
#[test]
fn a_spend_settled_not_executed_keeps_its_staged_amount_and_fee() {
    settled_not_executed(false);
    settled_not_executed(true);
}

fn settled_not_executed(at_once: bool) {
    let h = Hooked::new();
    let payload = h.staged(1, &[1, 2]);
    let key = pool::dispatch_activity_key(payload.st_hash);
    let row = |status| ShieldedActivityEntry {
        id: [1; 32],
        kind: ShieldedActivityKind::Sent,
        direction: ShieldedDirection::Out,
        amount: 123,
        fee: Some(7),
        counterparty: Some(b"zs1fixture-recipient".to_vec()),
        memo: Some(b"fixture memo".to_vec()),
        block_height: None,
        status,
        created_at_ms: 0,
        min_note_position: None,
        note_cmxs: Vec::new(),
        spent_nullifiers: nullifiers(&[1, 2]),
    };
    let (coordinator, subwallet) = (Arc::clone(&h.coordinator), h.subwallet());
    let pending = row(ShieldedActivityStatus::Pending);
    h.f.engine.block_on(async move {
        (coordinator.store().write().await)
            .save_activity(subwallet, &pending)
            .unwrap();
    });
    let paying = h.paying(Duration::from_secs(600));
    assert_eq!(h.dispatch(payload), Ok(()));
    drop(paying);
    let settle = || {
        let (session, wallet) = (Arc::clone(&h.f.session), h.f.wallet);
        let coordinator = Arc::clone(&h.coordinator);
        h.f.engine.block_on(async move {
            if at_once {
                super::super::shielded_invoice::settle_failed(&session, wallet, INVOICE).await;
            } else {
                pool::settle_outcomes(&session, &coordinator, wallet).await;
            }
        });
    };
    settle();
    assert!(h.paid().is_some(), "a pending send still pays its invoice");

    let (coordinator, failed) = (
        Arc::clone(&h.coordinator),
        row(ShieldedActivityStatus::Failed),
    );
    h.f.engine.block_on(async move {
        let mut store = coordinator.store().write().await;
        for nullifier in &failed.spent_nullifiers {
            store.clear_pending(subwallet, nullifier).unwrap();
        }
        store.clear_redrive(subwallet, &[1; 32]).unwrap();
        store.save_activity(subwallet, &failed).unwrap();
    });
    settle();
    assert_eq!(h.artifact(1).unwrap().status, ArtifactStatus::NotExecuted);
    assert_eq!(
        h.paid(),
        None,
        "the invoice of a send that never left is payable"
    );
    let staged = h
        .setting(key.clone())
        .expect("the failed row is rebuilt from it after a restart");
    let staged: serde_json::Value = super::super::shielded_metadata::open(
        h.f.session.vault(),
        &h.f.wallet.to_string(),
        &key,
        &staged,
    )
    .unwrap();
    assert_eq!(staged, serde_json::json!({"amount":123,"fee":7}));
}

/// The nullifiers spend `n` taking the notes at `positions` publishes: a
/// one-note spend is padded to two actions.
fn published(positions: &[u64]) -> Vec<[u8; 32]> {
    let mut published = nullifiers(positions);
    if published.len() == 1 {
        published.push(PADDING);
    }
    published
}

fn artifact(f: &topup_tests::Fixture, n: u8) -> Option<ShieldedArtifact> {
    (f.engine)
        .block_on(f.session.leases.shielded_artifact(f.wallet, [n; 32]))
        .unwrap()
}

fn nullifiers(positions: &[u64]) -> Vec<[u8; 32]> {
    positions.iter().map(|p| note(*p, NOTE).nullifier).collect()
}

/// An artifact's selected notes at `positions`, none seen spent.
fn unspent(positions: &[u64]) -> Vec<([u8; 32], bool)> {
    (nullifiers(positions).into_iter())
        .map(|n| (n, false))
        .collect()
}

/// Whether the engine set its dispatch hook on `coordinator`: the library
/// does not say.
fn recording(session: &NetworkSession, coordinator: &Arc<NetworkShieldedCoordinator>) -> bool {
    pool::hooked(session, coordinator)
}

/// The hook checks each selected note against the account's notes: a spend
/// taking a nullifier that is no note of the account (here the only one it
/// names, then one beside a real note) is refused, and nothing is written.
#[test]
fn h1_checks_real_notes_against_get_all_notes() {
    let h = Hooked::new();
    h.hold_notes(&[1]);
    // The library reserved what the payload names; only the account's
    // notes tell it apart.
    h.store_unsent(1, &[2]);
    let refused = h.dispatch(h.payload(1, &[2])).unwrap_err();
    assert!(refused.contains("does not hold"), "{refused}");
    assert_eq!(h.artifact(1), None);

    h.store_unsent(2, &[1, 3]);
    let refused = h.dispatch(h.payload(2, &[1, 3])).unwrap_err();
    assert!(refused.contains("does not hold"), "{refused}");
    assert_eq!(h.artifact(2), None);

    // The same spends once the account holds the notes.
    h.hold_notes(&[2, 3]);
    assert_eq!(h.dispatch(h.payload(1, &[2])), Ok(()));
    assert_eq!(h.dispatch(h.payload(2, &[1, 3])), Ok(()));
}

/// The selected notes must be exactly those the library reserved for the
/// spend: another note of the account in place of one (the same count), a
/// note more, a note fewer, another activity's spend and no stored spend
/// are refused, and nothing is written.
#[test]
fn h1_refuses_when_selected_differs_from_redrive() {
    let h = Hooked::new();
    h.hold_notes(&[1, 2, 3]);
    h.store_unsent(1, &[1, 2]);
    for selected in [&[1u64, 3][..], &[1, 2, 3], &[1]] {
        let refused = h.dispatch(h.payload(1, selected)).unwrap_err();
        assert!(
            refused.contains("not the one the library stored"),
            "{refused}"
        );
    }
    // The library stored nothing for activity 2.
    let refused = h.dispatch(h.payload(2, &[1, 2])).unwrap_err();
    assert!(refused.contains("stored no spend"), "{refused}");
    // The stored transition is another one: other bytes, with the same
    // anchor and nullifiers, so only the stored hash tells them apart.
    let mut other = h.payload(1, &[1, 2]);
    other.st_bytes = signed_spend(
        9,
        &ShieldedDispatchKind::Transfer,
        [0xa0; 32],
        &published(&[1, 2]),
    );
    other.st_hash = Sha256::digest(&other.st_bytes).into();
    assert_ne!(other.st_hash, h.st_hash(1));
    let refused = h.dispatch(other).unwrap_err();
    assert!(
        refused.contains("not the one the library stored"),
        "{refused}"
    );
    // The hash is not that of the bytes.
    let mut forged = h.payload(1, &[1, 2]);
    forged.st_hash = h.st_hash(9);
    let refused = h.dispatch(forged).unwrap_err();
    assert!(refused.contains("not that of its bytes"), "{refused}");
    // Another account than the engine's.
    let mut account = h.payload(1, &[1, 2]);
    account.account_index = SHIELDED_ACCOUNT + 1;
    assert!(h.dispatch(account).is_err());
    assert_eq!((h.artifact(1), h.artifact(2)), (None, None));

    assert_eq!(h.dispatch(h.payload(1, &[1, 2])), Ok(()));
}

/// A one-note spend publishes a padding action's nullifier beside its
/// note's. The artifact keeps the two apart: the notes it holds are the
/// real ones only. A padding nullifier named as a selected note is
/// refused, and one reported spent settles and clears nothing.
#[test]
fn settle_evidence_reads_real_note_nullifiers_only() {
    use platform_wallet::changeset::{
        PlatformWalletChangeSet, PlatformWalletPersistence, ShieldedChangeSet,
    };
    let h = Hooked::new();
    let payload = h.staged(1, &[1]);
    assert_eq!(payload.published_nullifiers, [nullifiers(&[1])[0], PADDING]);

    // Padding named as a note: the account holds no such note.
    let mut padded = payload.clone();
    padded.selected_notes.push(DispatchedNote {
        nullifier: PADDING,
        cmx: [0; 32],
        value: 0,
        position: 99,
    });
    assert!(h.dispatch(padded).is_err());
    assert_eq!(h.artifact(1), None);

    assert_eq!(h.dispatch(payload), Ok(()));
    let written = h.artifact(1).unwrap();
    assert_eq!(written.selected, unspent(&[1]));
    assert_eq!(written.published, [nullifiers(&[1])[0], PADDING]);

    // The padding nullifier seen spent, through the store's tap.
    let mut shielded = ShieldedChangeSet::default();
    shielded
        .nullifiers_spent
        .insert(h.subwallet(), vec![PADDING]);
    let changeset = PlatformWalletChangeSet {
        shielded: Some(shielded),
        ..Default::default()
    };
    (h.f.session.live().unwrap().store)
        .store(h.f.wallet.0, changeset)
        .unwrap();
    assert_eq!(h.artifact(1), Some(written));
    assert_eq!(h.attempts(1), Some(0), "the stored spend stands");
    h.lease();
    assert_eq!(h.admit(SHIELDED_ACCOUNT, 1, h.st_hash(1)), Ok(()));
}

/// The artifact is in the journal when the hook returns `Ok`, never after:
/// while its write is held the hook has not answered and the journal has
/// no row; released, the hook answers `Ok` with the row written, as the
/// library handed it over. A second spend of the same activity is refused.
#[test]
fn h1_writes_the_artifact_before_returning_ok() {
    let h = Hooked::new();
    let payload = h.staged(1, &[1, 2]);
    let pause = Arc::new(crate::coins::TestPause::default());
    *h.f.session.leases.hold_artifact_write.lock().unwrap() = Some(Arc::clone(&pause));
    let (hook, held, s, wallet) = (
        Arc::clone(&h.hook),
        Arc::clone(&pause),
        Arc::clone(&h.f.session),
        h.f.wallet,
    );
    let answered = h.f.engine.block_on(async move {
        let call = tokio::spawn(async move { hook.dispatch(payload).await });
        let reached = async {
            while !held.reached.load(std::sync::atomic::Ordering::SeqCst) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        (tokio::time::timeout(Duration::from_secs(30), reached).await)
            .expect("the hook never wrote the artifact");
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(
            !call.is_finished(),
            "the hook answered before the artifact was written"
        );
        assert_eq!(s.leases.shielded_artifact(wallet, [1; 32]).await, Ok(None));
        held.release.notify_one();
        call.await.unwrap()
    });
    assert_eq!(answered, Ok(()));
    let written = h.artifact(1).unwrap();
    assert_eq!(
        (
            written.origin,
            written.st_hash,
            written.kind,
            written.anchor
        ),
        (
            ArtifactOrigin::Dispatched,
            Some(h.st_hash(1)),
            Some(ArtifactKind::Transfer),
            Some([0xa0; 32])
        )
    );
    assert_eq!(
        (written.status, written.disposition, written.acked),
        (ArtifactStatus::Registered, None, false)
    );
    assert_eq!(written.selected, unspent(&[1, 2]));
    assert_eq!(written.published, nullifiers(&[1, 2]));
    assert_eq!(h.f.session.leases.journal_synchronous(), Some(2), "FULL");

    // The first record stands: the same activity is not accepted twice.
    let refused = h.dispatch(h.payload(1, &[1, 2])).unwrap_err();
    assert!(refused.contains("held by an earlier dispatch"), "{refused}");

    // No journal, no send.
    let unwritten = h.staged(2, &[3]);
    let journal = h.f.session.leases.journal.get();
    h.f.session.leases.journal.set(None);
    assert!(h.dispatch(unwritten).is_err());
    h.f.session.leases.journal.set(journal);
    assert_eq!(h.artifact(2), None);
}

/// The invoice the wallet's running send pays, as [`pool::send`] sets it.
const INVOICE: [u8; 32] = [0x1c; 32];

impl Hooked {
    fn paying(&self, left: Duration) -> super::super::shielded_invoice::InvoiceSlot<'_> {
        super::super::shielded_invoice::InvoiceSlot::set(
            &self.f.session,
            self.f.wallet,
            super::super::ShieldedInvoice {
                key: INVOICE,
                deadline: tokio::time::Instant::now() + left,
            },
        )
    }

    fn paid(&self) -> Option<String> {
        let s = Arc::clone(&self.f.session);
        (self.f.engine).block_on(async move {
            let one = s.invoice_payment(INVOICE).await.unwrap();
            let batch = s.invoice_payments(&[INVOICE]).await.unwrap();
            assert_eq!(batch.get(&INVOICE), one.as_ref());
            one
        })
    }

    fn settle(&self, n: u8, status: ArtifactStatus) {
        let (s, wallet, hash) = (Arc::clone(&self.f.session), self.f.wallet, self.st_hash(n));
        (self.f.engine)
            .block_on(async move {
                (s.leases)
                    .settle_shielded_artifact(wallet, hash, status, None, false)
                    .await
            })
            .unwrap();
    }
}

/// An invoice paid from Shielded is bound to its transition before the
/// transition can leave, takes no second payment while the first may still go
/// through, and is payable again only once the first is proved not executed.
#[test]
fn an_invoice_takes_one_shielded_payment() {
    let h = Hooked::new();
    let first = h.staged(1, &[1]);
    let second = h.staged(2, &[2]);
    let slot = h.paying(Duration::from_secs(600));
    assert_eq!(h.paid(), None);
    assert_eq!(h.dispatch(first), Ok(()));
    assert_eq!(h.paid(), Some(hex::encode(h.st_hash(1))));
    let refused = h.dispatch(second).unwrap_err();
    assert!(refused.contains("already has a payment"), "{refused}");
    assert_eq!(h.artifact(2), None);
    assert_eq!(h.paid(), Some(hex::encode(h.st_hash(1))));

    h.settle(1, ArtifactStatus::Unresolved { unrecorded: false });
    assert_eq!(
        h.paid(),
        Some(hex::encode(h.st_hash(1))),
        "it may still go through"
    );
    h.settle(1, ArtifactStatus::NotExecuted);
    assert_eq!(h.paid(), None);
    assert_eq!(h.dispatch(h.staged(3, &[3])), Ok(()));
    assert_eq!(h.paid(), Some(hex::encode(h.st_hash(3))));
    drop(slot);

    // A send that pays no invoice binds none.
    assert_eq!(h.dispatch(h.staged(4, &[4])), Ok(()));
    assert_eq!(h.paid(), Some(hex::encode(h.st_hash(3))));
}

/// A payment the hook refuses leaves the invoice payable: past its quote, and
/// when its artifact is not written.
#[test]
fn a_refused_shielded_payment_leaves_its_invoice_payable() {
    let h = Hooked::new();
    let late = h.staged(1, &[1]);
    let slot = h.paying(Duration::ZERO);
    let refused = h.dispatch(late).unwrap_err();
    assert!(refused.contains("quote closed"), "{refused}");
    assert_eq!((h.artifact(1), h.paid()), (None, None));
    drop(slot);

    let _slot = h.paying(Duration::from_secs(600));
    let unwritten = h.staged(2, &[2]);
    h.f.session
        .leases
        .fail_artifact_write
        .store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(h.dispatch(unwritten).is_err());
    assert_eq!((h.artifact(2), h.paid()), (None, None));
}

/// The hook asks for a rescan last of all, for the withdrawal a payment waits
/// for alone: one that began since the move was let go refuses it unsent, and
/// says why.
#[test]
fn the_hook_refuses_a_payments_withdrawal_once_a_rescan_began() {
    use super::super::PaymentSync;
    use super::super::payment_sync::MoveSlot;
    let h = Hooked::new();
    let (s, wallet) = (&h.f.session, h.f.wallet);
    let withdrawal = |n: u8| h.staged_as(n, &[u64::from(n)], ShieldedDispatchKind::Withdraw);
    let scanned = NetworkSession::SCANNED;
    s.rescan_in_tests(wallet, PaymentSync::Ready);
    let slot = MoveSlot::set(s, wallet, scanned);
    assert_eq!(h.dispatch(withdrawal(1)), Ok(()));
    assert_eq!(slot.refused(), None);
    s.scan_height_in_tests(wallet, scanned - 600);
    assert!(h.dispatch(withdrawal(2)).is_err());
    assert_eq!(slot.refused(), Some(PaymentSync::Rescanning));
    // Asked after the artifact was written: it stands as not executed, and no pass
    // sends it.
    assert_eq!(h.artifact(2).unwrap().status, ArtifactStatus::NotExecuted);
    assert!(h.admit(0, 2, h.st_hash(2)).is_err());
    drop(slot);

    assert_eq!(h.dispatch(withdrawal(3)), Ok(()), "the user's own");
}

/// A binding whose transition this journal does not know (a wallet restored
/// on another computer) counts as paid.
#[test]
fn an_unknown_shielded_payment_counts_as_paid() {
    let h = Hooked::new();
    let hash = "ab".repeat(32);
    let bound = format!("shielded:{hash}");
    let s = Arc::clone(&h.f.session);
    (h.f.engine)
        .block_on(async move {
            s.appdb_op(move |db| {
                db.set_setting_durable(
                    crate::send::INVOICE_SCOPE,
                    &hex::encode(INVOICE),
                    Some(&bound),
                )
            })
            .await
        })
        .unwrap();
    assert_eq!(h.paid(), Some(hash));
}

/// Platform's anchors as the hook reads them: `None`, the read fails.
struct Anchors {
    read: Option<(Vec<[u8; 32]>, u64)>,
    verified: bool,
}

impl super::super::shielded_release::ReleaseNet for Anchors {
    fn anchors(
        &self,
    ) -> super::super::trust::BoxFuture<Option<super::super::shielded_release::Proved<Vec<[u8; 32]>>>>
    {
        let read =
            (self.read.clone()).map(|(value, height)| super::super::shielded_release::Proved {
                value,
                height,
                time_ms: 0,
                verified: false,
            });
        let verified = self.verified;
        Box::pin(async move {
            super::super::trust::note_lookup(verified);
            read
        })
    }
}

/// Q80 R1: before anything of a spend is written or sent, the hook reads
/// Platform's anchors. A read that fails, or finds the spend's anchor not
/// recorded, refuses it with no artifact; one that finds it keeps that
/// height for the spend (its Hp, the release's chain order) when its proof
/// is SPV-verified, and an unverified one sends with no Hp kept, so a
/// refusal of it stays held.
#[test]
fn the_hook_proves_the_anchor_recorded_before_the_artifact() {
    let h = Hooked::new();
    let reads = |read: Option<(Vec<[u8; 32]>, u64)>, verified: bool| {
        let net: Arc<dyn super::super::shielded_release::ReleaseNet> =
            Arc::new(Anchors { read, verified });
        *h.f.session.platform.release_net.lock().unwrap() = Some(net);
    };
    let presence = |n: u8| {
        let (s, w, st_hash) = (Arc::clone(&h.f.session), h.f.wallet, h.st_hash(n));
        (h.f.engine)
            .block_on(async move { super::super::shielded_release::presence(&s, w, st_hash).await })
            .unwrap()
    };
    let payload = h.staged(1, &[1, 2]);

    reads(None, true);
    let refused = h.dispatch(payload.clone()).unwrap_err();
    assert!(refused.contains("could not be read"), "{refused}");
    assert_eq!(h.artifact(1), None);

    reads(Some((vec![[0xbb; 32]], 40)), true);
    let refused = h.dispatch(payload.clone()).unwrap_err();
    assert!(refused.contains("not recorded"), "{refused}");
    assert_eq!(h.artifact(1), None);
    assert_eq!(presence(1), None);

    reads(Some((vec![[0xbb; 32], [0xa0; 32]], 40)), true);
    assert_eq!(h.dispatch(payload), Ok(()));
    assert!(h.artifact(1).is_some());
    assert_eq!(presence(1), Some(40));

    let unverified = h.staged(2, &[3]);
    reads(Some((vec![[0xa0; 32]], 41)), false);
    assert_eq!(h.dispatch(unverified), Ok(()));
    assert!(h.artifact(2).is_some());
    assert_eq!(presence(2), None, "unverified: no Hp");

    h.f.session.trust.set_trusted_only(true);
    let trusted_only = h.staged(3, &[4]);
    reads(Some((vec![[0xa0; 32]], 42)), false);
    assert_eq!(h.dispatch(trusted_only), Ok(()));
    assert_eq!(
        presence(3),
        None,
        "unverified under the trusted-only toggle: no Hp"
    );
    h.f.session.trust.set_trusted_only(false);
}

/// A pass may re-send only what the hook accepted: the artifact's wallet,
/// activity and hash. Another hash, an activity with no artifact, another
/// account and a journal that cannot be read are refused, and the stored
/// spend is left as it was.
#[test]
fn admit_refuses_an_unknown_st_hash() {
    let h = Hooked::new();
    h.lease();
    assert_eq!(h.dispatch(h.staged(1, &[1])), Ok(()));
    assert_eq!(h.admit(SHIELDED_ACCOUNT, 1, h.st_hash(1)), Ok(()));

    assert!(h.admit(SHIELDED_ACCOUNT, 1, h.st_hash(2)).is_err());
    let unknown = h.admit(SHIELDED_ACCOUNT, 2, h.st_hash(1)).unwrap_err();
    assert!(unknown.contains("no artifact"), "{unknown}");
    assert!(h.admit(SHIELDED_ACCOUNT + 1, 1, h.st_hash(1)).is_err());
    // A spend the library stored and the hook never accepted.
    h.hold_notes(&[2]);
    h.store_unsent(3, &[2]);
    assert!(h.admit(SHIELDED_ACCOUNT, 3, h.st_hash(3)).is_err());

    let journal = h.f.session.leases.journal.get();
    h.f.session.leases.journal.set(None);
    let unread = h.admit(SHIELDED_ACCOUNT, 1, h.st_hash(1)).unwrap_err();
    assert!(unread.contains("could not be read"), "{unread}");
    h.f.session.leases.journal.set(journal);

    assert_eq!(h.admit(SHIELDED_ACCOUNT, 1, h.st_hash(1)), Ok(()));
    assert_eq!((h.attempts(1), h.attempts(3)), (Some(0), Some(0)));
}

/// A row imported from the 0.1 journal is never a reason to send: with the
/// wallet, the activity and the hash all matching, `admit` refuses it.
#[test]
fn admit_refuses_an_imported_row() {
    let h = Hooked::new();
    h.lease();
    let journal = h.f.session.leases.journal.get().unwrap();
    for (n, origin) in [
        (1, ArtifactOrigin::ImportedRedrive),
        (2, ArtifactOrigin::ImportedMarker),
    ] {
        let imported = NewShieldedArtifact {
            source_account: 0,
            activity: [n; 32],
            origin,
            st_hash: Some(h.st_hash(n)),
            kind: None,
            anchor: Some([0xa0; 32]),
            identity_id: None,
            selected: nullifiers(&[1]),
            published: Vec::new(),
        };
        assert_eq!(
            journal.record_shielded_artifact(&h.f.wallet.0, &imported),
            Ok(true)
        );
        // Classified, as the session's load leaves an imported spend: the
        // state a dispatched artifact is re-sent from.
        h.rewrite(n, "status = 'unresolved', status_reason = NULL");
        let row = h.artifact(n).unwrap();
        assert_eq!(
            (row.origin, row.status, row.st_hash, row.disposition),
            (
                origin,
                ArtifactStatus::Unresolved { unrecorded: false },
                Some(h.st_hash(n)),
                None
            )
        );
        let refused = h.admit(SHIELDED_ACCOUNT, n, h.st_hash(n)).unwrap_err();
        assert!(refused.contains("does not allow"), "{refused}");
    }
    // The same state written by the hook is re-sent.
    assert_eq!(h.dispatch(h.staged(3, &[3])), Ok(()));
    h.rewrite(3, "status = 'unresolved', status_reason = NULL");
    assert_eq!(h.admit(SHIELDED_ACCOUNT, 3, h.st_hash(3)), Ok(()));
}

/// An artifact the library's verdict is written on is never re-sent,
/// whatever the verdict: executed, not executed or unresolved. Without one
/// the same artifact is.
#[test]
fn admit_refuses_an_artifact_with_a_disposition() {
    let h = Hooked::new();
    h.lease();
    assert_eq!(h.dispatch(h.staged(1, &[1])), Ok(()));
    for (kind, reason) in [
        ("'unresolved'", "'cancelled'"),
        ("'unresolved'", "'unattributable'"),
        ("'not_executed'", "'refused'"),
        ("'executed'", "NULL"),
    ] {
        h.rewrite(
            1,
            &format!("disposition_kind = {kind}, disposition_reason = {reason}"),
        );
        let row = h.artifact(1).unwrap();
        assert_eq!(row.status, ArtifactStatus::Registered);
        assert!(row.disposition.is_some());
        let refused = h.admit(SHIELDED_ACCOUNT, 1, h.st_hash(1)).unwrap_err();
        assert!(refused.contains("does not allow"), "{kind}: {refused}");
    }
    h.rewrite(1, "disposition_kind = NULL, disposition_reason = NULL");
    assert_eq!(h.admit(SHIELDED_ACCOUNT, 1, h.st_hash(1)), Ok(()));
    assert_eq!(h.attempts(1), Some(0));
}

/// Only a registered artifact and one whose result is not known are
/// re-sent: an archived one (its wallet was erased), a settled one, one not
/// classified and one marked unrecorded are refused.
#[test]
fn admit_refuses_an_archived_or_settled_artifact() {
    let h = Hooked::new();
    h.lease();
    assert_eq!(h.dispatch(h.staged(1, &[1])), Ok(()));
    for (set, status) in [
        ("status = 'archived'", ArtifactStatus::Archived),
        ("status = 'executed'", ArtifactStatus::Executed),
        ("status = 'not_executed'", ArtifactStatus::NotExecuted),
        ("status = 'unclassified'", ArtifactStatus::Unclassified),
        (
            "status = 'unresolved', status_reason = 'unrecorded'",
            ArtifactStatus::Unresolved { unrecorded: true },
        ),
    ] {
        h.rewrite(1, "status = 'registered', status_reason = NULL");
        h.rewrite(1, set);
        let row = h.artifact(1).unwrap();
        assert_eq!(
            (row.origin, row.status, row.disposition),
            (ArtifactOrigin::Dispatched, status, None)
        );
        let refused = h.admit(SHIELDED_ACCOUNT, 1, h.st_hash(1)).unwrap_err();
        assert!(refused.contains("does not allow"), "{status:?}: {refused}");
    }
    for set in [
        "status = 'unresolved', status_reason = NULL",
        "status = 'registered', status_reason = NULL",
    ] {
        h.rewrite(1, set);
        assert_eq!(h.admit(SHIELDED_ACCOUNT, 1, h.st_hash(1)), Ok(()));
    }
    assert_eq!(h.attempts(1), Some(0));
}

/// A note named twice, or no note at all, is refused: the reserved set
/// would otherwise match a selection that is not the one named.
#[test]
fn h1_refuses_a_note_selected_twice() {
    let h = Hooked::new();
    h.hold_notes(&[1]);
    h.store_unsent(1, &[1]);
    let refused = h.dispatch(h.payload(1, &[1, 1])).unwrap_err();
    assert!(refused.contains("one twice"), "{refused}");
    let refused = h.dispatch(h.payload(1, &[])).unwrap_err();
    assert!(refused.contains("names no notes"), "{refused}");
    assert_eq!(h.artifact(1), None);
    assert_eq!(h.dispatch(h.payload(1, &[1])), Ok(()));
}

/// `admit` needs the wallet's background lease: refused once a lock drops
/// it, allowed again after the unlock brings it back.
#[test]
fn admit_refuses_without_the_wallets_lease() {
    let h = Hooked::new();
    assert_eq!(h.dispatch(h.staged(1, &[1])), Ok(()));
    h.lease();
    assert_eq!(h.admit(SHIELDED_ACCOUNT, 1, h.st_hash(1)), Ok(()));

    h.f.engine.block_on(h.f.session.lock_vault()).unwrap();
    assert!(h.f.session.leases.background(&h.f.wallet).is_none());
    let refused = h.admit(SHIELDED_ACCOUNT, 1, h.st_hash(1)).unwrap_err();
    assert!(refused.contains("background lease"), "{refused}");
    assert_eq!(h.attempts(1), Some(0));

    (h.f.engine)
        .block_on(
            h.f.session
                .vault_op(|v| v.unlock(PASS, dw_vault::UnlockScope::Full)),
        )
        .unwrap();
    h.lease();
    assert_eq!(h.admit(SHIELDED_ACCOUNT, 1, h.st_hash(1)), Ok(()));
}

/// A marked spend can let the pass scan while the vault is locked, but its
/// re-send is refused by `admit` until the background lease exists again.
#[test]
fn a_pass_runs_without_the_lease_when_every_stored_spend_asks_the_hook() {
    let h = Hooked::new();
    assert_eq!(h.dispatch(h.staged(8, &[1])), Ok(()));
    h.f.engine.block_on(h.f.session.lock_vault()).unwrap();
    let manager = h.f.session.manager().unwrap();
    let s = Arc::clone(&h.f.session);
    h.f.engine.block_on(async move {
        assert!(pool::admit_pass(&s, &manager).await.is_ok());
    });
    let refused = h.admit(SHIELDED_ACCOUNT, 8, h.st_hash(8)).unwrap_err();
    assert!(refused.contains("background lease"), "{refused}");
    // No pass runs here: this pins only that `admit` itself sends nothing.
    assert_eq!(h.attempts(8), Some(0));

    h.f.engine
        .block_on(
            h.f.session
                .vault_op(|v| v.unlock(PASS, dw_vault::UnlockScope::Full)),
        )
        .unwrap();
    h.lease();
    let manager = h.f.session.manager().unwrap();
    let s = Arc::clone(&h.f.session);
    h.f.engine.block_on(async move {
        assert!(pool::admit_pass(&s, &manager).await.is_ok());
    });
    assert_eq!(h.admit(SHIELDED_ACCOUNT, 8, h.st_hash(8)), Ok(()));
}

/// The fork held a pass without the wallet's lease while a record armed
/// before the hook was set (re-sent without asking it) stood beside a hooked
/// one. Upstream asks `admit` before every re-send, records stored before
/// the hook included, and `admit` requires the lease
/// (`a_pass_runs_without_the_lease_when_every_stored_spend_asks_the_hook`):
/// no record is re-sent without asking. The fork's body is kept below, not
/// compiled.
#[test]
#[ignore = "P13b: every stored spend asks admit, so no record predates the hook and no pass is held for one"]
fn a_pass_is_held_without_the_lease_while_a_spend_predates_the_hook() {
    panic!("P13b: no hookless record on upstream");
}

#[cfg(any())]
/// Any unmarked (pre-hook) record keeps the wallet-wide lease hold, including
/// when a marked hooked record is present beside it.
#[test]
fn a_pass_is_held_without_the_lease_while_a_spend_predates_the_hook() {
    let f = topup_tests::fixture(true);
    let manager = f.session.manager().unwrap();
    let wallet = f.wallet;
    let s = Arc::clone(&f.session);
    f.engine.block_on(async move {
        manager
            .configure_shielded(s.data_dir().join(pool::SHIELDED_DB_FILE))
            .await
            .unwrap();
        let c = manager.shielded_coordinator().await.unwrap();
        c.store()
            .write()
            .await
            .arm_redrive(
                SubwalletId::new(wallet.0, SHIELDED_ACCOUNT),
                PendingRedrive {
                    activity_id: [9; 32],
                    anchor: [0xa0; 32],
                    nullifiers: vec![[101; 32]],
                    st_bytes: b"pre-hook".to_vec(),
                    attempts: 0,
                    identity_nonce_finalized: false,
                    identity_user_abandoned: false,
                },
            )
            .unwrap();
        pool::coordinator(&s, &manager, None).await.unwrap();
        c.store()
            .write()
            .await
            .arm_unsent_redrive(
                SubwalletId::new(wallet.0, SHIELDED_ACCOUNT),
                PendingRedrive {
                    activity_id: [10; 32],
                    anchor: [0xa1; 32],
                    nullifiers: vec![[102; 32]],
                    st_bytes: b"hooked transition".to_vec(),
                    attempts: 0,
                    identity_nonce_finalized: false,
                    identity_user_abandoned: false,
                },
            )
            .unwrap();
        s.leases
            .record_shielded_artifact(
                wallet,
                NewShieldedArtifact {
                    source_account: 0,
                    activity: [10; 32],
                    origin: ArtifactOrigin::Dispatched,
                    st_hash: Some(Sha256::digest(b"hooked transition").into()),
                    kind: Some(ArtifactKind::Transfer),
                    anchor: Some([0xa1; 32]),
                    identity_id: None,
                    selected: vec![[102; 32]],
                    published: vec![[102; 32]],
                },
            )
            .await
            .unwrap();
        s.lock_vault().await.unwrap();
        assert_eq!(
            pool::admit_pass(&s, &manager).await.err(),
            Some(pool::PassHeld::NoLease(wallet))
        );
    });
}

/// Once a quit has begun (it locked; held here before the session closes)
/// the hook refuses both ways, as closing: a pass in flight re-sends
/// nothing more (the stored spend keeps its attempts) and no new spend is
/// accepted or written. So it does once the close has ended.
#[test]
fn close_during_redrive_pass_admit_refuses_without_attempt_bump() {
    let h = Hooked::new();
    h.lease();
    assert_eq!(h.dispatch(h.staged(1, &[1])), Ok(()));
    let unsent = h.staged(2, &[2]);
    assert_eq!(h.admit(SHIELDED_ACCOUNT, 1, h.st_hash(1)), Ok(()));

    h.during_a_held_quit(|| {
        assert!(h.f.session.leases.background(&h.f.wallet).is_none());
        let refused = h.admit(SHIELDED_ACCOUNT, 1, h.st_hash(1)).unwrap_err();
        assert!(refused.contains("closing"), "{refused}");
        let refused = h.dispatch(unsent).unwrap_err();
        assert!(refused.contains("closing"), "{refused}");
        assert_eq!((h.attempts(1), h.attempts(2)), (Some(0), Some(0)));
        assert_eq!(h.artifact(2), None);
    });
    assert!(!h.f.session.is_open());
    let refused = h.admit(SHIELDED_ACCOUNT, 1, h.st_hash(1)).unwrap_err();
    assert!(refused.contains("closing"), "{refused}");
}

/// A quit begun between the library's store of a spend (unsent, its note
/// reserved) and the hook's answer: the hook refuses it and writes nothing. The library then retires its record,
/// frees its note and fails its history row ([`refuse_undelivered`], staged
/// here: no spend built in a test reaches the network's hook), so nothing
/// was sent and nothing of it holds the wallet.
#[test]
fn quit_between_h2_and_h1_refuses_and_settles_not_sent() {
    let h = Hooked::new();
    h.lease();
    let payload = h.staged(1, &[1]);
    // The library's selection reserved the note for the spend.
    let (coordinator, id) = (Arc::clone(&h.coordinator), h.subwallet());
    h.f.engine.block_on(async move {
        let mut store = coordinator.store().write().await;
        let n = note(1, NOTE).nullifier;
        assert!(store.mark_pending(id, &n).unwrap());
        (store.set_pending_spend(id, &n, [0xa0; 32], [1; 32], Some(ANCHOR_HEIGHT))).unwrap();
    });
    h.during_a_held_quit(|| {
        assert!(h.f.session.leases.background(&h.f.wallet).is_none());
        let refused = h.dispatch(payload).unwrap_err();
        assert!(refused.contains("closing"), "{refused}");
        assert_eq!(h.artifact(1), None);

        let (coordinator, id, wallet) = (Arc::clone(&h.coordinator), h.subwallet(), h.f.wallet);
        let manager = h.f.session.manager().unwrap();
        h.f.engine.block_on(async move {
            let mut store = coordinator.store().write().await;
            assert!(store.get_unspent_notes(id).unwrap().is_empty(), "reserved");
            refuse_undelivered(&mut *store, id, 1);
            assert_eq!(store.get_unspent_notes(id).unwrap().len(), 1, "freed");
            assert!(store.stale_pending_spends(id).unwrap().is_empty());
            drop(store);
            assert!(
                stored_spends(&coordinator, wallet.0)
                    .await
                    .unwrap()
                    .is_empty()
            );
            assert!(!pool::holds_stored_spends(&manager, wallet).await);
        });
    });
}

/// While a revocation drains the passes (here another wallet's Close
/// Wallet, waiting for a pass in flight) the hook refuses for every wallet,
/// one that holds its lease too, and writes nothing; once the drain has
/// ended it answers again.
#[test]
fn a_drain_of_the_passes_refuses_the_hook() {
    let h = Hooked::new();
    let other = (h.f.engine)
        .block_on(h.f.session.import_wallet(
            Zeroizing::new(OTHER_PHRASE.as_bytes().to_vec()),
            Zeroizing::new(Vec::new()),
            ImportOptions {
                birth_height: Some(0),
                ..Default::default()
            },
        ))
        .unwrap();
    h.lease();
    assert_eq!(h.dispatch(h.staged(1, &[1])), Ok(()));
    h.hold_notes(&[2]);
    h.store_unsent(2, &[2]);
    let passes = Arc::clone(&h.f.session.platform.shielded_passes);
    let in_flight = h.f.engine.block_on(passes.clone().read_owned());
    std::thread::scope(|scope| {
        let close = scope.spawn(|| h.f.engine.block_on(h.f.session.unload_wallet(other)));
        // The drain's write is queued behind the pass.
        wait_until(|| passes.try_read().is_err(), "the drain never began");
        assert!(h.f.session.leases.background(&h.f.wallet).is_some());
        let refused = h.admit(SHIELDED_ACCOUNT, 1, h.st_hash(1)).unwrap_err();
        assert!(refused.contains("drain"), "{refused}");
        let refused = h.dispatch(h.payload(2, &[2])).unwrap_err();
        assert!(refused.contains("drain"), "{refused}");
        assert_eq!(h.artifact(2), None);
        drop(in_flight);
        close.join().unwrap().unwrap();
    });
    assert_eq!(h.admit(SHIELDED_ACCOUNT, 1, h.st_hash(1)), Ok(()));
    assert_eq!(h.dispatch(h.payload(2, &[2])), Ok(()));
}

/// An in-app close (the network switch's) is refused while a signing call
/// runs (`close_preflight`), so a dispatch in it is never cut: here the
/// close is asked while the hook waits to read the account's notes, and
/// the hook then accepts the spend and writes its artifact. The refused
/// close leaves the hook answering and the session open.
#[test]
fn close_during_dispatch_is_refused_and_dispatch_completes() {
    let h = Hooked::new();
    h.lease();
    let payload = h.staged(1, &[1]);
    let (entered_tx, entered) = std::sync::mpsc::channel();
    let (go, go_rx) = tokio::sync::oneshot::channel::<()>();
    let hook = Arc::clone(&h.hook);
    let call = pool::on_pool_signing(&h.f.session, h.f.wallet, move |_, _| async move {
        let _ = entered_tx.send(());
        let _ = go_rx.await;
        Ok(hook.dispatch(payload).await)
    });
    let (store_held_tx, store_held) = std::sync::mpsc::channel();
    let (release_store, release_rx) = tokio::sync::oneshot::channel::<()>();
    let coordinator = Arc::clone(&h.coordinator);
    std::thread::scope(|scope| {
        let call = scope.spawn(|| h.f.engine.block_on(call));
        entered.recv_timeout(Duration::from_secs(30)).unwrap();
        // The account's notes are not readable until the close was asked.
        h.f.session.rt.spawn(async move {
            let _store = coordinator.store().write().await;
            let _ = store_held_tx.send(());
            let _ = release_rx.await;
        });
        store_held.recv_timeout(Duration::from_secs(30)).unwrap();
        let _ = go.send(());
        std::thread::sleep(Duration::from_millis(50));
        let closed =
            h.f.engine
                .block_on(h.f.engine.close_network(DashNetwork::Regtest));
        assert!(
            matches!(closed, Err(EngineError::ShieldedSpendUnresolved)),
            "{closed:?}"
        );
        let _ = release_store.send(());
        assert_eq!(call.join().unwrap().unwrap(), Ok(()));
    });
    assert!(h.f.session.is_open());
    assert_eq!(
        h.artifact(1).map(|a| (a.origin, a.st_hash)),
        Some((ArtifactOrigin::Dispatched, Some(h.st_hash(1))))
    );
    assert_eq!(h.admit(SHIELDED_ACCOUNT, 1, h.st_hash(1)), Ok(()));
}

/// A quit begun while a dispatch is past its first check (here waiting to
/// read the account's notes) still refuses the spend: the hook checks again
/// before it writes the artifact, so none is written and nothing is sent.
#[test]
fn a_quit_begun_mid_dispatch_refuses_it_before_the_artifact() {
    let h = Hooked::new();
    h.lease();
    let payload = h.staged(1, &[1]);
    let store = h.f.engine.block_on(h.coordinator.store().write());
    let hook = Arc::clone(&h.hook);
    let mut dispatch = Box::pin(async move { hook.dispatch(payload).await });
    let waiting = h.f.engine.block_on(std::future::poll_fn(|cx| {
        std::task::Poll::Ready(dispatch.as_mut().poll(cx).is_pending())
    }));
    assert!(waiting, "the dispatch waits for the account's notes");
    h.during_a_held_quit(|| {
        drop(store);
        let refused = h.f.engine.block_on(dispatch).unwrap_err().reason;
        assert!(refused.contains("closing"), "{refused}");
        assert_eq!(h.artifact(1), None);
    });
}

/// A quit fences every open network's hook before it closes the first: with
/// two networks open and the first close held at its first step, both hooks
/// already refuse.
#[test]
fn a_quit_fences_every_network_before_it_closes_the_first() {
    use super::super::runtime::{Supervisor, guard};
    let f = topup_tests::fixture(true);
    let testnet = (f.engine)
        .block_on(f.engine.open_network(DashNetwork::Testnet, options()))
        .unwrap();
    let sessions = [Arc::clone(&f.session), testnet];
    let (reached_tx, reached) = std::sync::mpsc::channel();
    let mut receivers = Vec::new();
    let releases: Vec<_> = (sessions.iter())
        .map(|s| {
            let release = Arc::new(tokio::sync::Notify::new());
            let (cancel, mut cancelled) = tokio::sync::watch::channel(false);
            let (signals, receiver) = tokio::sync::mpsc::unbounded_channel();
            receivers.push(receiver);
            let (reached_tx, wait) = (reached_tx.clone(), Arc::clone(&release));
            let task = s.rt.spawn(async move {
                let _ = cancelled.changed().await;
                let _ = reached_tx.send(());
                wait.notified().await;
            });
            *guard(&s.platform.supervisor) = Some(Supervisor {
                cancel,
                signals,
                task: Some(task),
                running: true,
            });
            release
        })
        .collect();
    let fenced = std::thread::scope(|scope| {
        let quit = scope.spawn(|| f.engine.block_on(f.engine.shutdown()));
        let began = reached.recv_timeout(Duration::from_secs(30));
        let fenced: Vec<_> = (sessions.iter())
            .map(|s| s.platform.hook_fence.refusal())
            .collect();
        for release in &releases {
            release.notify_one();
        }
        quit.join().unwrap().unwrap();
        began.expect("the quit never began");
        fenced
    });
    assert_eq!(fenced, [Some("the network session is closing"); 2]);
}

/// The hook is set by every open of the shielded store, before the
/// coordinator is handed out: the facade's first shielded call, the
/// Platform start, and each again after the session was closed and
/// reopened (the library keeps no hook across an open).
#[test]
fn the_hook_is_set_on_every_open_path() {
    // The facade's open.
    let mut f = topup_tests::fixture(true);
    let manager = f.session.manager().unwrap();
    assert!(f.engine.block_on(manager.shielded_coordinator()).is_none());
    let hooked = (f.engine)
        .block_on(on_pool(&f.session, f.wallet, |_, lib| async move {
            Ok(lib.hooked().await)
        }))
        .unwrap();
    assert!(hooked);
    // Bound, so the reopened session (its vault locked) binds from storage.
    assert!(bound_address(&f.engine, &f.session, f.wallet).0.is_bound());
    let coordinator = (f.engine.block_on(manager.shielded_coordinator())).unwrap();
    assert!(recording(&f.session, &coordinator));
    drop((coordinator, manager));

    // A reopened session has a new store: the hook again, by the same call.
    (f.engine)
        .block_on(f.engine.close_network(DashNetwork::Regtest))
        .unwrap();
    f.session = (f.engine)
        .block_on(f.engine.open_network(DashNetwork::Regtest, options()))
        .unwrap();
    let manager = f.session.manager().unwrap();
    assert!(f.engine.block_on(manager.shielded_coordinator()).is_none());
    assert!(bound_address(&f.engine, &f.session, f.wallet).0.is_bound());
    let coordinator = (f.engine.block_on(manager.shielded_coordinator())).unwrap();
    assert!(recording(&f.session, &coordinator));

    // The Platform start.
    let started = topup_tests::fixture(true);
    let manager = started.session.manager().unwrap();
    assert!(
        (started.engine)
            .block_on(manager.shielded_coordinator())
            .is_none()
    );
    let (s, m, wallet) = (
        Arc::clone(&started.session),
        Arc::clone(&manager),
        started.wallet,
    );
    started.engine.block_on(async move {
        let (_cancel, cancelled) = tokio::sync::watch::channel(false);
        pool::start(&s, &m, &[wallet], &cancelled).await;
        let coordinator = (m.shielded_coordinator().await)
            .expect("the start opens the store on an active network");
        assert!(recording(&s, &coordinator));
        assert!(pool::admit_pass(&s, &m).await.is_ok());
    });
}

/// A coordinator without the hook runs no pass, and is never handed out:
/// the next open sets the hook first.
#[test]
fn a_pass_is_held_while_the_hook_is_not_set_and_the_next_open_sets_it() {
    let f = topup_tests::fixture(true);
    let manager = f.session.manager().unwrap();
    let (s, m): (Arc<NetworkSession>, _) = (Arc::clone(&f.session), Arc::clone(&manager));
    f.engine.block_on(async move {
        // The store opened with no hook, as a failed set would leave it.
        m.configure_shielded(s.data_dir().join(pool::SHIELDED_DB_FILE))
            .await
            .unwrap();
        let bare = m.shielded_coordinator().await.unwrap();
        assert!(!recording(&s, &bare));
        assert_eq!(
            pool::admit_pass(&s, &m).await.err(),
            Some(pool::PassHeld::NoHook)
        );
        assert!(!pool::guarded_pass(&s, &m, true).await);

        let opened = pool::coordinator(&s, &m, None).await.unwrap();
        assert!(Arc::ptr_eq(&opened, &bare));
        assert!(recording(&s, &bare));
        assert!(pool::admit_pass(&s, &m).await.is_ok());
        // Set once: a later open leaves it.
        pool::coordinator(&s, &m, None).await.unwrap();
        assert!(recording(&s, &bare));
    });
}

/// The library refuses a key set that is not the account's before it
/// selects, builds, stores or asks the hook anything, on a send and an
/// unshield to Core or to a Platform address, and the engine reads that as
/// a refusal with nothing sent.
#[test]
fn a_spend_with_a_mismatched_keyset_is_refused_and_sends_nothing() {
    use platform_wallet::PlatformWalletError;
    use platform_wallet::wallet::shielded::{CachedOrchardProver, OrchardKeySet};
    let h = Hooked::new();
    h.hold_notes(&[1, 2]);
    // Another wallet's key set (the payee's fixed test seed).
    let other = OrchardKeySet::from_seed(&[7; 64], dashcore::Network::Regtest, 0).unwrap();
    let (s, coordinator, wallet) = (
        Arc::clone(&h.f.session),
        Arc::clone(&h.coordinator),
        h.f.wallet,
    );
    let refusals = h.f.engine.block_on(async move {
        let pw = (s.manager().unwrap().get_wallet(&wallet.0).await).unwrap();
        let prover = CachedOrchardProver::new();
        let transfer = pw
            .shielded_transfer_to_with_keyset(
                &coordinator,
                &other,
                SHIELDED_ACCOUNT,
                &super::payee().to_raw_bytes(),
                NOTE / 2,
                [0; 36],
                &prover,
            )
            .await
            .unwrap_err();
        let withdraw = pw
            .shielded_withdraw_to_with_keyset(
                &coordinator,
                &other,
                SHIELDED_ACCOUNT,
                &core_address(1).to_string(),
                NOTE / 2,
                1,
                &prover,
            )
            .await
            .unwrap_err();
        let unshield = pw
            .shielded_unshield_to_with_keyset(
                &coordinator,
                &other,
                SHIELDED_ACCOUNT,
                &super::platform_text(dpp::address_funds::PlatformAddress::P2pkh([0x51; 20])),
                NOTE / 2,
                &prover,
            )
            .await
            .unwrap_err();
        // Nothing reserved, stored or resolved.
        let store = coordinator.store().read().await;
        let id = SubwalletId::new(wallet.0, SHIELDED_ACCOUNT);
        assert!(store.stale_pending_spends(id).unwrap().is_empty());
        assert!(store.pending_redrives(id).unwrap().is_empty());
        assert_eq!(store.get_unspent_notes(id).unwrap().len(), 2);
        assert!(
            (store.get_activity(id, 0, 10).unwrap()).is_empty(),
            "no history row"
        );
        [transfer, withdraw, unshield]
    });
    let artifacts = (h.f.engine)
        .block_on(h.f.session.leases.shielded_artifacts(h.f.wallet))
        .unwrap();
    assert!(artifacts.is_empty());
    for refused in refusals {
        assert!(
            matches!(
                refused,
                PlatformWalletError::ShieldedKeysetMismatch {
                    account: SHIELDED_ACCOUNT
                }
            ),
            "{refused}"
        );
        assert_eq!(pool::spend_error(refused).code(), "shielded.spend_refused");
    }
}

/// A pending shielded payout's row for spend tests of `f`'s wallet.
fn payout_row(f: &topup_tests::Fixture, reference: &str) {
    let row = dw_appdb::DpContactPayoutRow {
        reference: reference.into(),
        identity: "6B8Dtk3Ut7cvQqSvK1Ys4fRqmDQEuoqCv5QrsrQAsh2j".into(),
        contact: "8iuLe3Ufbo8r9RNjN5dgK38fbQq5ZrQvEoyqEx6bBrph".into(),
        source: "shielded".into(),
        st_hash: None,
        address: core_address(4).to_string(),
        credits: NOTE,
        expected_duffs: 1_000,
        note: None,
        state: "pending".into(),
        since: 1,
    };
    let w = f.wallet.to_string();
    let written = (f.engine)
        .block_on(
            f.session
                .appdb_op(move |db| db.insert_dp_contact_payout_durable(&w, &row)),
        )
        .unwrap();
    assert_eq!(written, None);
}

/// The `st_hash` a payout's row names.
fn payout_hash(f: &topup_tests::Fixture, reference: &str) -> Option<String> {
    let w = f.wallet.to_string();
    (f.engine)
        .block_on(f.session.appdb_op(move |db| db.dp_contact_payouts(&w)))
        .unwrap()
        .into_iter()
        .find(|r| r.reference == reference)
        .and_then(|r| r.st_hash)
}

/// Whether the hook recorded the dispatch of payout `reference`.
fn dispatched(f: &topup_tests::Fixture, reference: &str) -> bool {
    let scope = dw_appdb::local_scope(&f.wallet.to_string());
    let key = dw_appdb::dp_payout_dispatched(reference);
    (f.engine)
        .block_on(f.session.appdb_op(move |db| db.setting(&scope, &key)))
        .unwrap()
        .is_some()
}

/// C-funding P6: with a contact payout armed, the hook names the spend's
/// transition in the payout's row, durably, before it writes the spend's
/// artifact, and records its dispatch once the artifact exists, before it
/// lets the library send; a spend that is not a withdrawal, or whose row
/// it cannot name, is refused with no artifact written, so nothing is
/// sent. Mutants: write the artifact first (the held write finds it);
/// skip the dispatch record.
#[test]
fn a_payout_spend_is_named_in_its_row_before_its_artifact() {
    let h = Hooked::new();
    let (session, wallet) = (Arc::clone(&h.f.session), h.f.wallet);
    payout_row(&h.f, "sh-a");
    let arm = session.arm_payout(wallet, "sh-a");

    let transfer = h.staged(1, &[1]);
    let refused = h.dispatch(transfer).unwrap_err();
    assert!(refused.contains("withdrawal"), "{refused}");
    assert!(h.artifact(1).is_none());
    assert_eq!(payout_hash(&h.f, "sh-a"), None);

    let withdrawal = h.staged_as(2, &[2], ShieldedDispatchKind::Withdraw);
    let pause = Arc::new(crate::coins::TestPause::default());
    *session.platform.payments.hold_st_hash.lock().unwrap() = Some(Arc::clone(&pause));
    let hook = Arc::clone(&h.hook);
    let accepted = session
        .rt
        .spawn(async move { hook.dispatch(withdrawal).await });
    assert!(pause.wait_reached(Duration::from_secs(30)));
    assert!(
        h.artifact(2).is_none(),
        "no artifact before the row names it"
    );
    assert!(!dispatched(&h.f, "sh-a"));
    pause.release.notify_one();
    h.f.engine.block_on(accepted).unwrap().unwrap();
    assert!(
        dispatched(&h.f, "sh-a"),
        "recorded before the hook returned"
    );
    assert_eq!(payout_hash(&h.f, "sh-a"), Some(hex::encode(h.st_hash(2))));
    assert_eq!(h.artifact(2).unwrap().st_hash, Some(h.st_hash(2)));

    let again = h.staged_as(3, &[3], ShieldedDispatchKind::Withdraw);
    assert!(h.dispatch(again).unwrap_err().contains("accepted already"));
    assert!(h.artifact(3).is_none());
    drop(arm);

    let settle = |reference: &'static str, state: &'static str| {
        let w = wallet.to_string();
        (h.f.engine)
            .block_on(session.appdb_op(move |db| db.settle_dp_contact_payout(&w, reference, state)))
            .unwrap();
    };
    settle("sh-a", "sent");
    payout_row(&h.f, "sh-b");
    settle("sh-b", "not_sent");
    let _arm = session.arm_payout(wallet, "sh-b");
    let settled = h.staged_as(4, &[4], ShieldedDispatchKind::Withdraw);
    assert!(h.dispatch(settled).unwrap_err().contains("not pending"));
    assert!(
        h.artifact(4).is_none(),
        "a refused accept writes no artifact"
    );
    assert_eq!(payout_hash(&h.f, "sh-b"), None);
}

/// P6: when the hook cannot record a payout's dispatch after writing its
/// artifact, it settles the artifact `not_executed` and refuses the spend,
/// so the library sends nothing and the journal proves it unsent.
#[test]
fn a_payout_spend_whose_dispatch_is_not_recorded_is_refused_unsent() {
    let h = Hooked::new();
    let (session, wallet) = (Arc::clone(&h.f.session), h.f.wallet);
    payout_row(&h.f, "sh-c");
    let _arm = session.arm_payout(wallet, "sh-c");
    (session.platform.payments.fail_dispatch_record)
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let withdrawal = h.staged_as(5, &[5], ShieldedDispatchKind::Withdraw);
    let refused = h.dispatch(withdrawal).unwrap_err();
    assert!(refused.contains("dispatch was not recorded"), "{refused}");
    assert_eq!(h.artifact(5).unwrap().status, ArtifactStatus::NotExecuted);
    assert!(!dispatched(&h.f, "sh-c"));
    assert_eq!(payout_hash(&h.f, "sh-c"), Some(hex::encode(h.st_hash(5))));
}

/// P6 at a re-send: a payout spend the hook accepted, whose recorded
/// dispatch is gone (a restart after a refusal whose artifact could not be
/// settled), is never re-sent; with its dispatch recorded it is.
#[test]
fn a_payout_spend_is_re_sent_only_with_its_dispatch_recorded() {
    let h = Hooked::new();
    h.lease();
    let (session, wallet) = (Arc::clone(&h.f.session), h.f.wallet);
    payout_row(&h.f, "sh-d");
    let arm = session.arm_payout(wallet, "sh-d");
    let withdrawal = h.staged_as(6, &[6], ShieldedDispatchKind::Withdraw);
    assert_eq!(h.dispatch(withdrawal), Ok(()));
    drop(arm);
    assert!(dispatched(&h.f, "sh-d"));
    assert_eq!(h.admit(SHIELDED_ACCOUNT, 6, h.st_hash(6)), Ok(()));

    let set = |value: Option<&'static str>| {
        let scope = dw_appdb::local_scope(&wallet.to_string());
        let key = dw_appdb::dp_payout_dispatched("sh-d");
        (h.f.engine)
            .block_on(session.appdb_op(move |db| db.set_setting_durable(&scope, &key, value)))
            .unwrap();
    };
    set(None);
    let refused = h.admit(SHIELDED_ACCOUNT, 6, h.st_hash(6)).unwrap_err();
    assert!(refused.contains("dispatch was not recorded"), "{refused}");
    set(Some("1"));
    assert_eq!(h.admit(SHIELDED_ACCOUNT, 6, h.st_hash(6)), Ok(()));
}

/// While key set spends are off, through the real library a send, a
/// withdrawal and an unshield are `platform.unavailable` before the grant
/// is read, and nothing is stored, reserved or written to the journal.
#[test]
fn every_spend_through_the_library_is_unavailable_while_key_set_spends_are_off() {
    let h = Hooked::new();
    pool::force_keyset_spends(&h.f.session, false);
    h.lease();
    h.hold_notes(&[1, 2]);
    let (s, wallet) = (Arc::clone(&h.f.session), h.f.wallet);
    for route in ["send", "withdraw", "unshield"] {
        let refused = (h.f.engine)
            .block_on(on_pool(&s, wallet, move |s, lib| async move {
                let code = match route {
                    "send" => {
                        let to = (super::payee_text(), NOTE);
                        (pool::send(
                            &s,
                            wallet,
                            &lib,
                            (&to.0, to.1),
                            None,
                            "unknown",
                            Default::default(),
                        )
                        .await)
                            .map(|_| ())
                    }
                    "withdraw" => (pool::unshield(
                        &s,
                        wallet,
                        &lib,
                        NOTE,
                        None,
                        "unknown",
                        (false, crate::platform::MovePurpose::Own),
                    )
                    .await)
                        .map(|_| ()),
                    _ => {
                        (pool::unshield_to_platform(&s, wallet, &lib, NOTE, None, "unknown", false)
                            .await)
                            .map(|_| ())
                    }
                };
                Ok(code.unwrap_err().code())
            }))
            .unwrap();
        assert_eq!(refused, "platform.unavailable", "{route}");
    }
    let (coordinator, id) = (Arc::clone(&h.coordinator), h.subwallet());
    h.f.engine.block_on(async move {
        let store = coordinator.store().read().await;
        assert!(store.pending_redrives(id).unwrap().is_empty());
        assert!(store.stale_pending_spends(id).unwrap().is_empty());
        assert_eq!(store.get_unspent_notes(id).unwrap().len(), 2);
    });
    let artifacts = (h.f.engine)
        .block_on(s.leases.shielded_artifacts(wallet))
        .unwrap();
    assert!(artifacts.is_empty());
}

/// With key set spends on, a send through the real library spends with the
/// key set the vault derives from the wallet's own seed for that call: the
/// library takes it as the account's spend authority (no
/// `ShieldedKeysetMismatch`) and goes on past its notes' selection to the
/// network, where it fails offline before anything is stored or sent. The
/// notes it reserved are released and nothing is recorded or asked of the
/// hook.
#[test]
fn a_send_through_the_library_spends_with_the_wallets_own_key_set() {
    for account in [
        SHIELDED_ACCOUNT,
        platform_wallet::SHIELDED_IDENTITY_ACCOUNT_BASE,
    ] {
        spend_from_bound_account(account);
    }
}

fn spend_from_bound_account(account: u32) {
    use platform_wallet::PlatformWalletError;
    let mut h = Hooked::new();
    pool::force_keyset_spends(&h.f.session, true);
    super::add_identity(&h.f, h.f.wallet, 0);
    assert!(
        bound_address(&h.f.engine, &h.f.session, h.f.wallet)
            .0
            .is_bound()
    );
    h.lease();
    h.account = account;
    h.hold_notes(&[1, 2]);
    let (coordinator, id) = (Arc::clone(&h.coordinator), h.subwallet());
    let main = SubwalletId::new(h.f.wallet.0, SHIELDED_ACCOUNT);
    h.f.engine.block_on(async move {
        let mut store = coordinator.store().write().await;
        store.set_last_synced_note_index(main, 3).unwrap();
        store.set_last_synced_note_index(id, 3).unwrap();
    });
    let grant = (h.f.session.vault())
        .authorize(
            dw_vault::GrantPurpose::PlatformOp {
                max_duffs: 0,
                max_credits: 2 * NOTE,
            },
            Some(&h.f.wallet.0),
            dw_vault::Credential::Passphrase(PASS),
        )
        .unwrap()
        .id;
    let (s, wallet) = (Arc::clone(&h.f.session), h.f.wallet);
    let failed = (h.f.engine)
        .block_on(on_pool(&s, wallet, move |s, lib| async move {
            let to = super::payee_text();
            let quoting = (NOTE / 2, pool::Quoting::Send(&to));
            let flow = super::super::flows::FlowKind::ShieldedSpend;
            let armed = pool::arm(&s, wallet, &lib, quoting, &grant, flow).await?;
            assert_eq!(armed.account, account);
            let permit = super::super::requests::write_permit(
                &armed.lease,
                "transfer",
                armed.quote.total_credits,
            )?;
            let sent = super::super::requests::leased(
                &armed.lease,
                lib.transfer(&permit, armed.account, &super::payee(), NOTE / 2, [0; 36]),
            )
            .await;
            permit.finish(sent.is_ok());
            Ok(sent)
        }))
        .unwrap();
    let Err(pool::SpendError::Library(e)) = failed else {
        panic!("{failed:?}");
    };
    // Past the key set check and the notes' selection, the first network
    // call (the recorded anchors) finds no node.
    assert!(matches!(*e, PlatformWalletError::Sdk(_)), "{e:?}");
    let (coordinator, id) = (Arc::clone(&h.coordinator), h.subwallet());
    h.f.engine.block_on(async move {
        let store = coordinator.store().read().await;
        assert!(store.pending_redrives(id).unwrap().is_empty());
        assert!(store.stale_pending_spends(id).unwrap().is_empty());
        assert_eq!(store.get_unspent_notes(id).unwrap().len(), 2);
    });
    let artifacts = (h.f.engine)
        .block_on(s.leases.shielded_artifacts(wallet))
        .unwrap();
    assert!(artifacts.is_empty());
}

/// The balance the desktop shows is the library's reservation-aware sum.
/// With three notes scanned and one reserved by a spend in flight (its
/// record saved and its reservation anchored, as before the first
/// broadcast), the status reads two notes spendable and a spend may select
/// only those two; once the reservation is released, all three.
#[test]
fn a_reserved_note_is_not_counted_spendable() {
    let h = Hooked::new();
    h.hold_notes(&[1, 2, 3]);
    h.store_unsent(1, &[2]);
    let reserved = note(2, NOTE).nullifier;
    let (coordinator, id) = (Arc::clone(&h.coordinator), h.subwallet());
    h.f.engine.block_on(async move {
        let mut store = coordinator.store().write().await;
        store.set_last_synced_note_index(id, 4).unwrap();
        assert!(store.mark_pending(id, &reserved).unwrap());
        (store.set_pending_spend(id, &reserved, [0xa0; 32], [1; 32], Some(ANCHOR_HEIGHT))).unwrap();
    });
    let read = || {
        let (s, wallet) = (Arc::clone(&h.f.session), h.f.wallet);
        (h.f.engine)
            .block_on(on_pool(&s, wallet, |_, lib| async move {
                let status = pool::status(&lib).await?;
                let mut selectable: Vec<u64> =
                    (lib.unspent().await?.iter()).map(|n| n.position).collect();
                selectable.sort_unstable();
                Ok((status.active, status.ready, status.balance, selectable))
            }))
            .unwrap()
    };
    assert_eq!(read(), (true, true, 2 * NOTE, vec![1, 3]));

    let (coordinator, id) = (Arc::clone(&h.coordinator), h.subwallet());
    h.f.engine.block_on(async move {
        let mut store = coordinator.store().write().await;
        assert!(store.clear_pending(id, &reserved).unwrap());
    });
    assert_eq!(read(), (true, true, 3 * NOTE, vec![1, 2, 3]));
}

// ---- C-routes C1b-2: the unshield's FromShielded record ----

/// What unshield `n` taking the notes at `positions` signs: `to` credited
/// `amount` (the transition carries the fee on top).
fn unshield_bytes(
    n: u8,
    positions: &[u64],
    to: dpp::address_funds::PlatformAddress,
    amount: u64,
) -> Vec<u8> {
    use dpp::serialization::PlatformSerializable;
    use dpp::shielded::SerializedAction;
    use dpp::state_transition::StateTransition;
    use dpp::state_transition::unshield_transition::UnshieldTransition;
    use dpp::state_transition::unshield_transition::v0::UnshieldTransitionV0;
    let mut published = nullifiers(positions);
    if published.len() == 1 {
        published.push(PADDING);
    }
    let actions = (published.into_iter())
        .map(|nullifier| SerializedAction {
            nullifier,
            rk: [n; 32],
            cmx: [0x30 + n; 32],
            encrypted_note: vec![0x40 + n; 216],
            cv_net: [0x50 + n; 32],
            spend_auth_sig: [0x60 + n; 64],
        })
        .collect();
    let st = StateTransition::Unshield(UnshieldTransition::V0(UnshieldTransitionV0 {
        output_address: to,
        actions,
        unshielding_amount: amount,
        anchor: [0xa0; 32],
        proof: vec![0x70; 512],
        binding_signature: [0x71; 64],
    }));
    st.serialize_to_bytes().unwrap()
}

/// The identity top-up these tests' unshields are made for.
fn top_up() -> super::super::platform_addresses::TopUpIntent {
    super::super::platform_addresses::TopUpIntent {
        identity: "an identity".into(),
        credits: NOTE / 4,
    }
}

/// The fee these tests' unshields quote.
const UNSHIELD_FEE: u64 = 20_000_000;

/// A Platform address of the wallet's (in these tests, any one).
fn own_platform() -> dpp::address_funds::PlatformAddress {
    dpp::address_funds::PlatformAddress::P2pkh([0x51; 20])
}

impl Hooked {
    /// Notes, the stored unsent unshield and its payload: `to` credited
    /// `amount` with the fee, `bytes` its signed transition.
    fn staged_unshield(&self, n: u8, positions: &[u64], bytes: Vec<u8>) -> ShieldedDispatchPayload {
        self.hold_notes(positions);
        let (coordinator, id) = (Arc::clone(&self.coordinator), self.subwallet());
        let redrive = PendingRedrive {
            spend_context: None,
            activity_id: [n; 32],
            anchor: [0xa0; 32],
            nullifiers: nullifiers(positions),
            st_bytes: bytes.clone(),
            attempts: 0,
            identity_nonce_finalized: false,
            identity_user_abandoned: false,
            anchor_height: Some(ANCHOR_HEIGHT),
        };
        self.f.engine.block_on(async move {
            (coordinator.store().write().await)
                .arm_redrive(id, redrive)
                .unwrap();
        });
        ShieldedDispatchPayload {
            kind: ShieldedDispatchKind::Unshield,
            st_hash: Sha256::digest(&bytes).into(),
            st_bytes: bytes,
            ..self.payload(n, positions)
        }
    }

    /// The wallet's unshield intent: `to`, the quoted credits, and the
    /// quoted total with [`UNSHIELD_FEE`].
    fn intend(&self, to: dpp::address_funds::PlatformAddress, credits: u64) {
        self.intend_total(to, credits, credits + UNSHIELD_FEE);
    }

    /// The wallet's unshield intent: `to`, `credits`, and the quoted
    /// `total`.
    fn intend_total(&self, to: dpp::address_funds::PlatformAddress, credits: u64, total: u64) {
        let intent = pool::UnshieldIntent {
            to,
            credits,
            total,
            top_up: Some(top_up()),
            record: None,
        };
        (self.f.session.platform.unshield_intents.lock().unwrap()).insert(self.f.wallet, intent);
    }

    fn intended_record(&self) -> Option<String> {
        (self.f.session.platform.unshield_intents.lock().unwrap())
            .get(&self.f.wallet)
            .and_then(|i| i.record.clone())
    }

    fn records(&self) -> Vec<super::super::platform_moves::FromShieldedRecord> {
        let (s, wallet) = (Arc::clone(&self.f.session), self.f.wallet);
        (self.f.engine).block_on(async move {
            super::super::platform_moves::from_shielded_records(&s, wallet).await
        })
    }
}

/// The hook's accept of an unshield writes its artifact, then its
/// `FromShielded` record armed (what the signed transition credits, as
/// the engine quoted it), before it answers; the record's row is noted
/// for the call's outcome.
#[test]
fn unshield_hook_arms_its_record_after_the_artifact() {
    use super::super::platform_moves::FromShieldedSource;
    let h = Hooked::new();
    let fee = UNSHIELD_FEE;
    let payload = h.staged_unshield(
        1,
        &[1],
        unshield_bytes(1, &[1], own_platform(), NOTE / 2 + fee),
    );
    let hash = payload.st_hash;
    h.intend(own_platform(), NOTE / 2);
    let again = payload.clone();
    assert_eq!(h.dispatch(payload), Ok(()));
    let artifact = h.artifact(1).unwrap();
    assert_eq!(
        (artifact.kind, artifact.st_hash),
        (Some(ArtifactKind::Unshield), Some(hash))
    );
    let records = h.records();
    assert_eq!(records.len(), 1);
    let r = &records[0];
    assert_eq!(
        (
            r.activity.as_str(),
            r.st_hash.as_str(),
            &r.source,
            r.credits,
            r.armed
        ),
        (
            hex::encode([1u8; 32]).as_str(),
            hex::encode(hash).as_str(),
            &FromShieldedSource::Unshield,
            NOTE / 2,
            true
        )
    );
    assert_eq!(
        r.to,
        own_platform().to_bech32m_string(dashcore::Network::Regtest)
    );
    assert_eq!(h.intended_record(), Some(r.id()));
    assert_eq!(r.top_up, Some(top_up()), "kept from before the send");

    // The same unshield handed to the hook again: refused before accepting
    // its notes a second time. The payout record is unchanged.
    let refused = h.dispatch(again).unwrap_err();
    assert!(refused.contains("held by an earlier dispatch"), "{refused}");
    assert_eq!(h.records(), records);
}

/// No intent (an unshield the engine did not start), another address, or
/// a signed amount other than the quoted total: refused before the
/// artifact, nothing written, nothing sent.
#[test]
fn unshield_hook_refuses_without_or_against_its_intent() {
    let h = Hooked::new();
    let fee = UNSHIELD_FEE;
    use dpp::address_funds::PlatformAddress;
    let other = PlatformAddress::P2pkh([0x77; 20]);
    type Case = (Option<(PlatformAddress, u64)>, PlatformAddress, u64);
    let cases: [Case; 6] = [
        (None, own_platform(), NOTE / 2 + fee),
        (Some((own_platform(), NOTE / 2)), other, NOTE / 2 + fee),
        (Some((own_platform(), NOTE / 2)), own_platform(), NOTE / 2),
        (Some((own_platform(), NOTE)), own_platform(), NOTE / 2 + fee),
        // A signed total one credit off the quoted total, either way,
        // though still above the credits.
        (
            Some((own_platform(), NOTE / 2)),
            own_platform(),
            NOTE / 2 + fee + 1,
        ),
        (
            Some((own_platform(), NOTE / 2)),
            own_platform(),
            NOTE / 2 + fee - 1,
        ),
    ];
    for (n, (intent, to, amount)) in (1u8..).zip(cases) {
        (h.f.session.platform.unshield_intents.lock().unwrap()).clear();
        if let Some((to, credits)) = intent {
            h.intend(to, credits);
        }
        let payload = h.staged_unshield(
            n,
            &[u64::from(n)],
            unshield_bytes(n, &[u64::from(n)], to, amount),
        );
        assert!(h.dispatch(payload).is_err(), "case {n}");
        assert_eq!(h.artifact(n), None, "case {n}");
    }
    assert!(h.records().is_empty());
    // Bytes that are no unshield: refused too.
    h.intend(own_platform(), NOTE / 2);
    let payload = h.staged_unshield(9, &[9], h.st_bytes(9));
    assert!(h.dispatch(payload).is_err());
    assert_eq!(h.artifact(9), None);
}

/// A record that cannot be written refuses the send before its artifact:
/// nothing leaves unattributed (the library settles the spend not sent).
#[test]
fn unshield_hook_refuses_when_its_record_is_not_written() {
    let h = Hooked::new();
    let fee = UNSHIELD_FEE;
    let payload = h.staged_unshield(
        1,
        &[1],
        unshield_bytes(1, &[1], own_platform(), NOTE / 2 + fee),
    );
    h.intend(own_platform(), NOTE / 2);
    super::super::platform_moves::tests::fail_next_outcome_write_of(&h.f.session);
    let refused = h.dispatch(payload).unwrap_err();
    assert!(refused.contains("FromShielded record"), "{refused}");
    assert_eq!(h.artifact(1), None);
    assert!(h.records().is_empty());
    assert_eq!(h.intended_record(), None);
}

/// **A refusal between the artifact and the arming:** the record is
/// written before the artifact, so it is there unarmed (no row); the send
/// is refused and the artifact settled `not_executed` (the library retires
/// its record), so no re-send is admitted. **A stop between the artifact
/// and the arming** leaves both open: the pass's re-send is admitted only
/// once the hook armed the record. An unshield artifact with no record is
/// refused, as `dispatch` refuses one whose record is gone.
#[test]
fn an_unshield_refused_before_its_arming_is_settled_and_a_stopped_one_is_armed_at_re_send() {
    let h = Hooked::new();
    let fee = UNSHIELD_FEE;
    let payload = h.staged_unshield(
        1,
        &[1],
        unshield_bytes(1, &[1], own_platform(), NOTE / 2 + fee),
    );
    let hash = payload.st_hash;
    h.intend(own_platform(), NOTE / 2);
    super::super::platform_moves::tests::fail_next_arm_of(&h.f.session);
    let refused = h.dispatch(payload).unwrap_err();
    assert!(refused.contains("not armed"), "{refused}");
    assert_eq!(h.artifact(1).unwrap().status, ArtifactStatus::NotExecuted);
    let records = h.records();
    assert_eq!((records.len(), records[0].armed), (1, false));
    assert_eq!(h.intended_record(), None);
    h.lease();
    let refused = h.admit(SHIELDED_ACCOUNT, 1, hash).unwrap_err();
    assert!(refused.contains("does not allow a send"), "{refused}");
    assert!(!h.records()[0].armed);

    let (s, wallet) = (Arc::clone(&h.f.session), h.f.wallet);
    let stopped_hash = [0x33; 32];
    let record = super::super::platform_moves::FromShieldedRecord {
        activity: hex::encode([3; 32]),
        st_hash: hex::encode(stopped_hash),
        ..records[0].clone()
    };
    let stopped = dw_appdb::dispatch::NewShieldedArtifact {
        source_account: 0,
        activity: [3; 32],
        origin: dw_appdb::dispatch::ArtifactOrigin::Dispatched,
        st_hash: Some(stopped_hash),
        kind: Some(ArtifactKind::Unshield),
        anchor: Some([0xa0; 32]),
        identity_id: None,
        selected: vec![[0x93; 32]],
        published: vec![[0x93; 32], [0xee; 32]],
    };
    let wrote = (h.f.engine).block_on(async move {
        super::super::platform_moves::stage_from_shielded(&s, wallet, record)
            .await
            .unwrap();
        s.leases.record_shielded_artifact(wallet, stopped).await
    });
    assert_eq!(wrote, Ok(true));
    let armed = |n: u8| {
        (h.records().into_iter())
            .find(|r| r.activity == hex::encode([n; 32]))
            .unwrap()
            .armed
    };
    assert!(!armed(3));
    super::super::platform_moves::tests::fail_next_arm_of(&h.f.session);
    let refused = h.admit(SHIELDED_ACCOUNT, 3, stopped_hash).unwrap_err();
    assert!(refused.contains("not armed"), "{refused}");
    assert!(!armed(3));
    assert_eq!(h.admit(SHIELDED_ACCOUNT, 3, stopped_hash), Ok(()));
    assert!(armed(3), "armed before the re-send");

    let before = h.records().len();
    let (s, wallet) = (Arc::clone(&h.f.session), h.f.wallet);
    let legacy = dw_appdb::dispatch::NewShieldedArtifact {
        source_account: 0,
        activity: [2; 32],
        origin: dw_appdb::dispatch::ArtifactOrigin::Dispatched,
        st_hash: Some([0x22; 32]),
        kind: Some(ArtifactKind::Unshield),
        anchor: Some([0xa0; 32]),
        identity_id: None,
        selected: vec![[0x92; 32]],
        published: vec![[0x92; 32], [0xee; 32]],
    };
    let wrote = (h.f.engine)
        .block_on(async move { s.leases.record_shielded_artifact(wallet, legacy).await });
    assert_eq!(wrote, Ok(true));
    let refused = h.admit(SHIELDED_ACCOUNT, 2, [0x22; 32]).unwrap_err();
    assert!(refused.contains("it is gone"), "{refused}");
    assert_eq!(h.records().len(), before);
}

/// A re-send whose `FromShielded` record is settled (failed or done) while
/// its artifact is still open is refused: nothing arms a settled record.
#[test]
fn an_unshield_whose_record_is_settled_is_not_admitted() {
    use super::super::platform_addresses::PlatformActivityState;
    let h = Hooked::new();
    let fee = UNSHIELD_FEE;
    for (n, state) in [
        (1u8, PlatformActivityState::Failed),
        (2, PlatformActivityState::Done),
    ] {
        let payload = h.staged_unshield(
            n,
            &[u64::from(n)],
            unshield_bytes(n, &[u64::from(n)], own_platform(), NOTE / 2 + fee),
        );
        let hash = payload.st_hash;
        h.intend(own_platform(), NOTE / 2);
        assert_eq!(h.dispatch(payload), Ok(()));
        h.lease();
        assert_eq!(h.admit(SHIELDED_ACCOUNT, n, hash), Ok(()));
        let (s, wallet) = (Arc::clone(&h.f.session), h.f.wallet);
        (h.f.engine).block_on(async move {
            super::super::platform_moves::tests::set_record_state(&s, wallet, [n; 32], state).await
        });
        let refused = h.admit(SHIELDED_ACCOUNT, n, hash).unwrap_err();
        assert!(refused.contains("it is gone"), "{state:?}: {refused}");
        assert_eq!(h.artifact(n).unwrap().status, ArtifactStatus::Registered);
    }
}

/// **A stop between the artifact and the arming:** the record is written
/// before the artifact, so it is there unarmed (no row); the send is
/// refused, and the pass's re-send is admitted only once the hook armed
/// the record. An unshield artifact with no record (dispatched before
/// records were kept) is admitted as before.
#[test]
#[ignore = "P13a placement ruling: a refusal after the artifact settles it not_executed and upstream retires the record, so a refused unshield is never re-sent (ported: an_unshield_refused_before_its_arming_is_settled_and_a_stopped_one_is_armed_at_re_send)"]
fn unshield_resend_is_admitted_only_once_its_record_is_armed() {
    let h = Hooked::new();
    let fee = UNSHIELD_FEE;
    let payload = h.staged_unshield(
        1,
        &[1],
        unshield_bytes(1, &[1], own_platform(), NOTE / 2 + fee),
    );
    let hash = payload.st_hash;
    h.intend(own_platform(), NOTE / 2);
    super::super::platform_moves::tests::fail_next_arm_of(&h.f.session);
    let refused = h.dispatch(payload).unwrap_err();
    assert!(refused.contains("not armed"), "{refused}");
    assert!(h.artifact(1).is_some());
    let records = h.records();
    assert_eq!((records.len(), records[0].armed), (1, false));
    assert_eq!(h.intended_record(), None);

    h.lease();
    super::super::platform_moves::tests::fail_next_arm_of(&h.f.session);
    let refused = h.admit(SHIELDED_ACCOUNT, 1, hash).unwrap_err();
    assert!(refused.contains("not armed"), "{refused}");
    assert!(!h.records()[0].armed);
    assert_eq!(h.admit(SHIELDED_ACCOUNT, 1, hash), Ok(()));
    assert!(h.records()[0].armed, "armed before the re-send");

    let (s, wallet) = (Arc::clone(&h.f.session), h.f.wallet);
    let legacy = dw_appdb::dispatch::NewShieldedArtifact {
        source_account: 0,
        activity: [2; 32],
        origin: dw_appdb::dispatch::ArtifactOrigin::Dispatched,
        st_hash: Some([0x22; 32]),
        kind: Some(ArtifactKind::Unshield),
        anchor: Some([0xa0; 32]),
        identity_id: None,
        selected: vec![[0x92; 32]],
        published: vec![[0x92; 32], [0xee; 32]],
    };
    let wrote = (h.f.engine)
        .block_on(async move { s.leases.record_shielded_artifact(wallet, legacy).await });
    assert_eq!(wrote, Ok(true));
    assert_eq!(h.admit(SHIELDED_ACCOUNT, 2, [0x22; 32]), Ok(()));
    assert_eq!(h.records().len(), 1);
}

/// An unshield signed by dpp's own builder (`build_unshield_transition`,
/// the one `shielded_unshield_to_with_keyset` signs with, and the real
/// Orchard prover) for the engine's quote is admitted by the hook: the
/// builder signs the credits plus the fee the quote priced, which is the
/// quote's total, and the hook arms the record with the quoted credits.
#[test]
fn an_unshield_the_library_builds_for_the_quote_is_admitted() {
    use dpp::address_funds::OrchardAddress;
    use dpp::serialization::PlatformSerializable;
    use dpp::shielded::builder::{SpendableNote, build_unshield_transition};
    use dpp::version::PlatformVersion;
    use grovedb_commitment_tree::{
        ExtractedNoteCommitment, FullViewingKey, Hashable, MerkleHashOrchard, MerklePath,
        NOTE_COMMITMENT_TREE_DEPTH, Note, NoteValue, RandomSeed, Rho, Scope, SpendAuthorizingKey,
        SpendingKey,
    };
    let h = Hooked::new();
    let credits = NOTE / 2;
    let lib = super::FakeShielded::default();
    let quote = (h.f.engine)
        .block_on(async { pool::unshield_to_platform_quote(&lib, credits, None).await })
        .unwrap();
    assert_eq!(quote.total_credits, credits + quote.fee_credits);

    let sk = SpendingKey::from_bytes([42; 32]).unwrap();
    let fvk = FullViewingKey::from(&sk);
    let address = fvk.address_at(0u32, Scope::External);
    let rho: Rho = Option::from(Rho::from_bytes(&[0; 32])).unwrap();
    let rseed: RandomSeed = Option::from(RandomSeed::from_bytes([1; 32], &rho)).unwrap();
    let note: Note = Option::from(Note::from_parts(
        address,
        NoteValue::from_raw(NOTE),
        rho,
        rseed,
    ))
    .unwrap();
    let merkle_path = MerklePath::from_parts(
        0,
        [MerkleHashOrchard::empty_leaf(); NOTE_COMMITMENT_TREE_DEPTH],
    );
    let anchor = merkle_path.root(ExtractedNoteCommitment::from(note.commitment()));
    let spend = SpendableNote { note, merkle_path };
    let change = OrchardAddress::from_raw_bytes(&address.to_raw_address_bytes()).unwrap();
    let prover = platform_wallet::wallet::shielded::CachedOrchardProver;
    let (st, fee) = build_unshield_transition(
        vec![spend],
        own_platform(),
        credits,
        &change,
        &fvk,
        &SpendAuthorizingKey::from(&sk),
        anchor,
        &&prover,
        [0; 36],
        PlatformVersion::get(lib.version).unwrap(),
    )
    .unwrap();
    assert_eq!(fee, quote.fee_credits, "the builder's fee is the quote's");

    h.intend_total(own_platform(), quote.credits, quote.total_credits);
    let mut payload = h.staged_unshield(1, &[1], st.serialize_to_bytes().unwrap());
    // As the library hands them: the bundle's anchor and action nullifiers.
    payload.anchor = anchor.to_bytes();
    payload.published_nullifiers = {
        use dpp::state_transition::StateTransition;
        use dpp::state_transition::unshield_transition::accessors::UnshieldTransitionAccessorsV0;
        let StateTransition::Unshield(unshield) = &st else {
            panic!("an unshield")
        };
        unshield.actions().iter().map(|a| a.nullifier).collect()
    };
    assert_eq!(h.dispatch(payload), Ok(()));
    let records = h.records();
    assert_eq!(
        (records.len(), records[0].credits, records[0].armed),
        (1, credits, true)
    );
}

// ---- C-funding C4b-2: a Shielded-funded registration's create ----

const DENOMINATION: u64 = 3_000_000_000;

/// What create `n` taking the notes at `positions` signs: `denomination`,
/// refunded to `fallback` on failure, its id derived from its actions
/// unless `id` says otherwise.
fn create_bytes(
    n: u8,
    positions: &[u64],
    (denomination, fallback): (u64, dpp::address_funds::PlatformAddress),
    id: Option<dpp::prelude::Identifier>,
) -> (Vec<u8>, [u8; 32]) {
    use dpp::serialization::PlatformSerializable;
    use dpp::shielded::SerializedAction;
    use dpp::state_transition::StateTransition;
    use dpp::state_transition::state_transitions::shielded::identity_create_from_shielded_pool_transition::{
        IdentityCreateFromShieldedPoolTransition, derive_identity_id_from_actions,
        v0::IdentityCreateFromShieldedPoolTransitionV0,
    };
    let mut published = nullifiers(positions);
    if published.len() == 1 {
        published.push(PADDING);
    }
    let actions: Vec<_> = (published.into_iter())
        .map(|nullifier| SerializedAction {
            nullifier,
            rk: [n; 32],
            cmx: [0x30 + n; 32],
            encrypted_note: vec![0x40 + n; 216],
            cv_net: [0x50 + n; 32],
            spend_auth_sig: [0x60 + n; 64],
        })
        .collect();
    let derived = derive_identity_id_from_actions(&actions);
    let identity_id = id.unwrap_or(derived);
    let st = StateTransition::IdentityCreateFromShieldedPool(
        IdentityCreateFromShieldedPoolTransition::V0(IdentityCreateFromShieldedPoolTransitionV0 {
            public_keys: Vec::new(),
            denomination,
            actions,
            anchor: [0xa0; 32],
            proof: vec![0x70; 512],
            binding_signature: [0x71; 64],
            send_to_address_on_creation_failure: fallback,
            identity_id,
        }),
    );
    (st.serialize_to_bytes().unwrap(), derived.to_buffer())
}

fn shielded_funding(identity: Option<String>) -> String {
    super::super::registration_rows::Funding::Shielded {
        denomination: DENOMINATION,
        fallback: own_platform().to_bech32m_string(dashcore::Network::Testnet),
        identity,
    }
    .encode()
}

impl Hooked {
    /// A `keys_prepared` Shielded-funded row of the wallet; its draft.
    fn shielded_row(&self) -> i64 {
        let row = dw_appdb::NewRegistration {
            identity_index: Some(0),
            identity: None,
            label: "alice2".into(),
            temp_label: None,
            funding: shielded_funding(None),
            initial_profile: None,
            phase: "keys_prepared".into(),
        };
        let w = self.f.wallet.to_string();
        (self.f.engine)
            .block_on(
                self.f
                    .session
                    .appdb_op(move |db| db.insert_registration(&w, &row, 1)),
            )
            .unwrap()
    }

    fn row_funding(&self, draft: i64) -> String {
        let w = self.f.wallet.to_string();
        (self.f.engine)
            .block_on(
                self.f
                    .session
                    .appdb_op(move |db| db.registration_row(&w, draft)),
            )
            .unwrap()
            .unwrap()
            .funding
    }

    /// Whether the journal marks the create of `st_hash` consumed.
    fn marked_consumed(&self, st_hash: [u8; 32]) -> bool {
        let leases = &self.f.session.leases;
        (self.f.engine)
            .block_on(leases.consumed_creates(self.f.wallet, vec![st_hash]))
            .unwrap()
            .contains(&st_hash)
    }

    fn setting(&self, key: String) -> Option<String> {
        let scope = dw_appdb::local_scope(&self.f.wallet.to_string());
        (self.f.engine)
            .block_on(self.f.session.appdb_op(move |db| db.setting(&scope, &key)))
            .unwrap()
    }

    /// Arms the wallet's create intent for row `draft`.
    fn intend_create(&self, draft: i64, denomination: u64) {
        let intent = super::super::registration_shielded::CreateIntent::new(
            (draft, 0),
            denomination,
            own_platform(),
            shielded_funding(None),
        );
        (self.f.session.platform.registration_intents.lock().unwrap())
            .insert(self.f.wallet, intent);
    }

    /// Notes, the stored unsent create and its payload.
    fn staged_create(
        &self,
        n: u8,
        positions: &[u64],
        bytes: Vec<u8>,
        id: [u8; 32],
    ) -> ShieldedDispatchPayload {
        ShieldedDispatchPayload {
            kind: ShieldedDispatchKind::IdentityCreate { identity_id: id },
            ..self.staged_unshield(n, positions, bytes)
        }
    }
}

/// C-funding F11: the hook names the identity a Shielded-funded create
/// makes in its row, durably and with the activity's height, before the
/// artifact exists (the artifact names it too), then records the dispatch
/// before the library may send; its fallback is marked published first.
/// Mutants: write the artifact without the identity (dw-appdb refuses it,
/// so nothing is sent); leave the fallback unmarked.
#[test]
fn a_create_is_named_in_its_row_before_its_artifact() {
    let h = Hooked::new();
    let draft = h.shielded_row();
    h.intend_create(draft, DENOMINATION);
    let (bytes, id) = create_bytes(1, &[1], (DENOMINATION, own_platform()), None);
    let payload = h.staged_create(1, &[1], bytes, id);
    assert_eq!(h.dispatch(payload), Ok(()));
    let name = super::super::registration_flow::b58(&dpp::prelude::Identifier::new(id));
    assert_eq!(h.row_funding(draft), shielded_funding(Some(name.clone())));
    assert_eq!(
        h.setting(dw_appdb::dp_registration_named(&name)).as_deref(),
        Some("0")
    );
    assert!(
        h.setting(dw_appdb::dp_registration_dispatched(&name))
            .is_some()
    );
    // Its fallback left with it: never given to a registration again.
    let fallback = own_platform().to_bech32m_string(dashcore::Network::Testnet);
    assert!(
        h.setting(dw_appdb::dp_registration_published(&fallback))
            .is_some()
    );
    let artifact = h.artifact(1).unwrap();
    assert_eq!(
        (artifact.kind, artifact.identity_id),
        (Some(ArtifactKind::IdentityCreate), Some(id))
    );
    let named = (h.f.session.platform.registration_intents.lock().unwrap())
        .get(&h.f.wallet)
        .and_then(|i| i.named());
    assert_eq!(named, Some(id));
}

/// F11: no intent, no create; with one armed, no other spend, no second
/// create, and no create of another denomination, fallback or id: each
/// refused before anything is written, the row unnamed.
#[test]
fn only_the_armed_create_is_accepted() {
    let h = Hooked::new();
    let draft = h.shielded_row();
    let (bytes, id) = create_bytes(1, &[1], (DENOMINATION, own_platform()), None);
    let refused = h
        .dispatch(h.staged_create(1, &[1], bytes.clone(), id))
        .unwrap_err();
    assert!(refused.contains("did not start"), "{refused}");
    h.intend_create(draft, DENOMINATION);
    let refused = h.dispatch(h.staged(2, &[2])).unwrap_err();
    assert!(refused.contains("only it"), "{refused}");
    let other = dpp::address_funds::PlatformAddress::P2pkh([0x52; 20]);
    let forged = dpp::prelude::Identifier::from([0x77; 32]);
    for (n, (bytes, id)) in [
        (
            3,
            create_bytes(3, &[3], (DENOMINATION + 1, own_platform()), None),
        ),
        (4, create_bytes(4, &[4], (DENOMINATION, other), None)),
        (
            5,
            create_bytes(5, &[5], (DENOMINATION, own_platform()), Some(forged)),
        ),
    ] {
        let refused = h
            .dispatch(h.staged_create(n, &[n as u64], bytes, id))
            .unwrap_err();
        assert!(refused.contains("not the one"), "{n}: {refused}");
        assert!(h.artifact(n).is_none());
    }
    assert_eq!(h.row_funding(draft), shielded_funding(None));
    assert!(h.artifact(1).is_none() && h.artifact(2).is_none());
}

/// F12: when the hook cannot record the create's dispatch after writing its
/// artifact, it settles the artifact `not_executed` and refuses the spend:
/// the row stays named, and its evidence reads unsent.
#[test]
fn a_create_whose_dispatch_is_not_recorded_is_refused_unsent() {
    let h = Hooked::new();
    let draft = h.shielded_row();
    h.intend_create(draft, DENOMINATION);
    (h.f.session.platform.registration_faults.lock().unwrap()).dispatch_record = true;
    let (bytes, id) = create_bytes(6, &[6], (DENOMINATION, own_platform()), None);
    let refused = h.dispatch(h.staged_create(6, &[6], bytes, id)).unwrap_err();
    assert!(refused.contains("dispatch was not recorded"), "{refused}");
    assert_eq!(h.artifact(6).unwrap().status, ArtifactStatus::NotExecuted);
    let name = super::super::registration_flow::b58(&dpp::prelude::Identifier::new(id));
    assert!(
        h.setting(dw_appdb::dp_registration_dispatched(&name))
            .is_none()
    );
    assert_eq!(h.row_funding(draft), shielded_funding(Some(name)));
}

/// When the tests' rows were named, in Unix seconds.
const NAMED_BY: u64 = 1_700_000_000;

/// Platform's proved reads, scripted: the height every nullifier reads
/// spent at (`None`: none is, read at `unspent_at`), the height the anchor
/// reads pruned at (`None`: still recorded), and the identity read; each
/// read noted.
#[derive(Default)]
struct Evidence {
    spent: std::sync::Mutex<Option<u64>>,
    /// Some are, at this height.
    partly_spent: std::sync::Mutex<Option<u64>>,
    nullifiers_fail: std::sync::Mutex<bool>,
    fail_nullifiers_after: std::sync::Mutex<Option<usize>>,
    unspent_at: std::sync::Mutex<u64>,
    pruned: std::sync::Mutex<Option<u64>>,
    recorded_at: std::sync::Mutex<u64>,
    identity: std::sync::Mutex<(bool, u64)>,
    identity_fails: std::sync::Mutex<bool>,
    /// The identity holds other keys than the row's.
    wrong_index: std::sync::Mutex<bool>,
    /// Whose keys it holds cannot be told.
    unproved_index: std::sync::Mutex<bool>,
    /// The anchors Platform holds, the read's height and its block's time.
    anchors: std::sync::Mutex<AnchorsRead>,
    /// Whether Platform holds the fallback address, and the read's height.
    fallback: std::sync::Mutex<(bool, u64)>,
    unverified: std::sync::Mutex<bool>,
    /// The read that never answers: `identity`, or `index` (whose keys it
    /// holds).
    hangs: std::sync::Mutex<Option<&'static str>>,
    reads: std::sync::Mutex<Vec<&'static str>>,
}

impl Evidence {
    async fn hang_at(&self, read: &str) {
        let hangs = *self.hangs.lock().unwrap() == Some(read);
        if hangs {
            std::future::pending::<()>().await;
        }
    }
}

impl super::super::registration_shielded::CreateEvidence for Evidence {
    async fn nullifiers(
        &self,
        _: &[[u8; 32]],
    ) -> Result<NullifierRead, crate::platform::PlatformError> {
        let seen = {
            let mut reads = self.reads.lock().unwrap();
            reads.push("spent");
            reads.iter().filter(|&&r| r == "spent").count()
        };
        super::super::trust::note_lookup(!*self.unverified.lock().unwrap());
        if *self.nullifiers_fail.lock().unwrap()
            || self
                .fail_nullifiers_after
                .lock()
                .unwrap()
                .is_some_and(|after| seen > after)
        {
            return Err(crate::platform::PlatformError::Unavailable);
        }
        if let Some(at) = *self.partly_spent.lock().unwrap() {
            return Ok(NullifierRead::Partly(at));
        }
        Ok(match *self.spent.lock().unwrap() {
            Some(at) => NullifierRead::Spent(at),
            None => NullifierRead::Unspent(*self.unspent_at.lock().unwrap()),
        })
    }

    async fn anchors(&self) -> Result<AnchorsRead, crate::platform::PlatformError> {
        super::super::trust::note_lookup(!*self.unverified.lock().unwrap());
        Ok(self.anchors.lock().unwrap().clone())
    }

    async fn address_exists(
        &self,
        address: &str,
    ) -> Result<(bool, u64), crate::platform::PlatformError> {
        assert_eq!(
            address,
            own_platform().to_bech32m_string(dashcore::Network::Testnet)
        );
        super::super::trust::note_lookup(!*self.unverified.lock().unwrap());
        Ok(*self.fallback.lock().unwrap())
    }

    async fn anchor_recorded(
        &self,
        _: [u8; 32],
    ) -> Result<(bool, u64), crate::platform::PlatformError> {
        self.reads.lock().unwrap().push("anchor");
        super::super::trust::note_lookup(!*self.unverified.lock().unwrap());
        Ok(match *self.pruned.lock().unwrap() {
            Some(at) => (false, at),
            None => (true, *self.recorded_at.lock().unwrap()),
        })
    }

    async fn identity(
        &self,
        _: dpp::prelude::Identifier,
    ) -> Result<(bool, u64), crate::platform::PlatformError> {
        self.reads.lock().unwrap().push("identity");
        self.hang_at("identity").await;
        super::super::trust::note_lookup(!*self.unverified.lock().unwrap());
        if *self.identity_fails.lock().unwrap() {
            return Err(crate::platform::PlatformError::Unavailable);
        }
        Ok(*self.identity.lock().unwrap())
    }

    async fn identity_matches_index(
        &self,
        _: (&crate::NetworkSession, crate::WalletId),
        _: &ShieldedAsk,
        _: &str,
        _: Option<&crate::platform::lease::Lease>,
    ) -> Result<IndexMatch, crate::platform::PlatformError> {
        self.hang_at("index").await;
        Ok(if *self.unproved_index.lock().unwrap() {
            IndexMatch::Unproved
        } else if *self.wrong_index.lock().unwrap() {
            IndexMatch::Other
        } else {
            IndexMatch::Ours
        })
    }
}

use super::super::registration_shielded::{
    AnchorsRead, IndexMatch, NullifierRead, ShieldedAsk, ShieldedOutcome,
};

impl Hooked {
    /// A Shielded-funded row whose create `n` the hook accepted: its draft
    /// and the identity it named.
    fn dispatched_create(&self, n: u8) -> (i64, String) {
        self.dispatched_create_of(n, &[n as u64])
    }

    /// [`Self::dispatched_create`] of the notes at `positions`: two or more
    /// publish no padding.
    fn dispatched_create_of(&self, n: u8, positions: &[u64]) -> (i64, String) {
        let draft = self.shielded_row();
        self.intend_create(draft, DENOMINATION);
        let (bytes, id) = create_bytes(n, positions, (DENOMINATION, own_platform()), None);
        assert_eq!(
            self.dispatch(self.staged_create(n, positions, bytes, id)),
            Ok(())
        );
        (self.f.session.platform.registration_intents.lock().unwrap()).remove(&self.f.wallet);
        (
            draft,
            super::super::registration_flow::b58(&dpp::prelude::Identifier::new(id)),
        )
    }

    /// One evidence pass of row `draft` named `identity`.
    fn evidence(&self, draft: i64, identity: &str, ev: &Evidence) -> ShieldedOutcome {
        self.evidence_with(draft, identity, ev, &super::FakeShielded::default())
    }

    /// [`Self::evidence`] over library `lib`.
    fn evidence_with(
        &self,
        draft: i64,
        identity: &str,
        ev: &Evidence,
        lib: &super::FakeShielded,
    ) -> ShieldedOutcome {
        let ask = ShieldedAsk {
            named_by: NAMED_BY,
            draft,
            owner: 0,
            index: 0,
            denomination: DENOMINATION,
            fallback: own_platform().to_bech32m_string(dashcore::Network::Testnet),
            identity: Some(identity.to_owned()),
        };
        let version = dpp::version::PlatformVersion::latest();
        let (s, wallet) = (Arc::clone(&self.f.session), self.f.wallet);
        (self.f.engine)
            .block_on(super::super::registration_shielded::fund(
                &s,
                wallet,
                (lib, ev, version),
                ask,
                None,
            ))
            .unwrap()
    }

    /// Marks a note create `n` selected as spent in the journal.
    fn mark_spent(&self, n: u8) {
        let journal = (self.f.session.data_dir()).join(dw_appdb::dispatch::DISPATCH_DB_FILE);
        let changed = rusqlite::Connection::open(journal)
            .unwrap()
            .execute(
                "UPDATE shielded_artifact_note SET spent = 1
                 WHERE wallet = ?1 AND activity = ?2 AND nullifier = (SELECT min(nullifier)
                 FROM shielded_artifact_note WHERE wallet = ?1 AND activity = ?2)",
                rusqlite::params![&self.f.wallet.0[..], &[n; 32][..]],
            )
            .unwrap();
        assert_eq!(changed, 1);
    }

    /// Writes `key` in the wallet's local scope.
    fn set(&self, key: String, value: &str) {
        let scope = dw_appdb::local_scope(&self.f.wallet.to_string());
        let value = value.to_owned();
        (self.f.engine)
            .block_on(
                self.f
                    .session
                    .appdb_op(move |db| db.set_setting_durable(&scope, &key, Some(&value))),
            )
            .unwrap();
    }

    /// The process killed during an evidence pass, as `ev` never answers its
    /// next read: the wallet as another process finds it.
    fn killed_in_evidence(&self, draft: i64, identity: &str, ev: &Evidence) -> Self {
        let ask = ShieldedAsk {
            named_by: NAMED_BY,
            draft,
            owner: 0,
            index: 0,
            denomination: DENOMINATION,
            fallback: own_platform().to_bech32m_string(dashcore::Network::Testnet),
            identity: Some(identity.to_owned()),
        };
        let version = dpp::version::PlatformVersion::latest();
        let (s, wallet) = (Arc::clone(&self.f.session), self.f.wallet);
        let lib = super::FakeShielded::default();
        let pass =
            super::super::registration_shielded::fund(&s, wallet, (&lib, ev, version), ask, None);
        let ended = self.f.engine.block_on(async {
            tokio::time::timeout(std::time::Duration::from_secs(2), pass).await
        });
        assert!(ended.is_err(), "the pass was still waiting");
        Self::over(self.f.crashed())
    }

    /// Drops what earlier passes proved for good of the create naming
    /// `identity`, for a scenario where they had not.
    fn forget_reads(&self, identity: &str) {
        let scope = dw_appdb::local_scope(&self.f.wallet.to_string());
        for fact in ["notes_spent", "identity_present"] {
            let (scope, key) = (scope.clone(), format!("dp_registration_{fact}/{identity}"));
            (self.f.engine)
                .block_on(
                    (self.f.session).appdb_op(move |db| db.set_setting_durable(&scope, &key, None)),
                )
                .unwrap();
        }
    }

    fn refunds(&self) -> Vec<super::super::platform_moves::FromShieldedRecord> {
        use super::super::platform_moves::FromShieldedSource;
        (self.records().into_iter())
            .filter(|r| matches!(r.source, FromShieldedSource::Registration { .. }))
            .collect()
    }

    /// Stores the Platform activity's baseline at `height`.
    fn baseline_at(&self, height: u64, covers_refund: bool) {
        let scope = dw_appdb::local_scope(&self.f.wallet.to_string());
        let mut balances = std::collections::BTreeMap::new();
        if covers_refund {
            let address = own_platform().to_bech32m_string(dashcore::Network::Testnet);
            balances.insert(address, DENOMINATION);
        }
        let value = serde_json::json!({"height": height, "balances": balances}).to_string();
        (self.f.engine)
            .block_on(self.f.session.appdb_op(move |db| {
                db.set_setting_durable(&scope, "platform_address/baseline", Some(&value))
            }))
            .unwrap();
    }
}

/// F12: a create the journal holds that is not executed yet waits, unless
/// its identity is proved present; one that reads not executed is unsent.
/// No create is made either way.
#[test]
fn an_unsettled_create_waits_and_an_unsent_one_is_cleared() {
    let h = Hooked::new();
    let (draft, id) = h.dispatched_create(1);
    let ev = Evidence::default();
    assert_eq!(h.evidence(draft, &id, &ev), ShieldedOutcome::Unknown);
    h.rewrite(1, "status = 'unresolved'");
    assert_eq!(h.evidence(draft, &id, &ev), ShieldedOutcome::Unknown);
    ev.reads.lock().unwrap().clear();
    *ev.identity.lock().unwrap() = (true, 5);
    assert_eq!(
        h.evidence(draft, &id, &ev),
        ShieldedOutcome::Registered(id.clone())
    );
    assert!(
        !ev.reads.lock().unwrap().contains(&"anchor"),
        "present first"
    );
    h.rewrite(1, "status = 'not_executed'");
    assert_eq!(h.evidence(draft, &id, &ev), ShieldedOutcome::Unsent);
    assert!(h.refunds().is_empty());
}

/// F12: no artifact for the named identity: never sent while the row was
/// named here and no dispatch was recorded; with the dispatch recorded the
/// journal is lost or older, so it waits; named on another install (a
/// restore), only the identity's proved presence settles it.
#[test]
fn a_missing_artifact_proves_unsent_only_with_the_markers() {
    let h = Hooked::new();
    let draft = h.shielded_row();
    let name = super::super::registration_flow::b58(&dpp::prelude::Identifier::new([0x44; 32]));
    let ev = Evidence::default();
    assert_eq!(
        h.evidence(draft, &name, &ev),
        ShieldedOutcome::Unknown,
        "restored"
    );
    *ev.identity.lock().unwrap() = (true, 1);
    assert_eq!(
        h.evidence(draft, &name, &ev),
        ShieldedOutcome::Registered(name.clone())
    );
    h.forget_reads(&name);
    *ev.identity.lock().unwrap() = (false, 1);
    let scope = dw_appdb::local_scope(&h.f.wallet.to_string());
    let set = |key: String| {
        let scope = scope.clone();
        (h.f.engine)
            .block_on(
                h.f.session
                    .appdb_op(move |db| db.set_setting_durable(&scope, &key, Some("0"))),
            )
            .unwrap()
    };
    set(dw_appdb::dp_registration_named(&name));
    assert_eq!(h.evidence(draft, &name, &ev), ShieldedOutcome::Cleared);
    set(dw_appdb::dp_registration_dispatched(&name));
    assert_eq!(h.evidence(draft, &name, &ev), ShieldedOutcome::Unknown);
    *ev.identity.lock().unwrap() = (true, 2);
    assert_eq!(
        h.evidence(draft, &name, &ev),
        ShieldedOutcome::Registered(name.clone()),
        "a lost journal does not hide a proved identity"
    );
    *ev.unproved_index.lock().unwrap() = true;
    assert_eq!(h.evidence(draft, &name, &ev), ShieldedOutcome::Unknown);
    *ev.unproved_index.lock().unwrap() = false;
    *ev.wrong_index.lock().unwrap() = true;
    assert_eq!(
        h.evidence(draft, &name, &ev),
        ShieldedOutcome::Elsewhere(name)
    );
}

/// F12, F13: an executed create whose nullifiers are proved spent at h and
/// whose identity is proved absent at or above h ran as Platform's
/// fallback: its refund record is written once, done and armed, at most the
/// denomination of the fallback address's rise still to read. Absence read
/// below h (a node behind) proves nothing and arms nothing; nor do
/// nullifiers not yet spent. Mutant: drop the height check.
#[test]
fn an_executed_create_absent_above_its_spend_is_the_fallback() {
    use super::super::platform_moves::FromShieldedSource;
    let h = Hooked::new();
    let (draft, id) = h.dispatched_create(2);
    h.rewrite(2, "status = 'executed'");
    let ev = Evidence::default();
    assert_eq!(
        h.evidence(draft, &id, &ev),
        ShieldedOutcome::Unknown,
        "not spent"
    );
    *ev.spent.lock().unwrap() = Some(100);
    *ev.identity.lock().unwrap() = (false, 99);
    assert_eq!(
        h.evidence(draft, &id, &ev),
        ShieldedOutcome::Unknown,
        "stale absence"
    );
    assert!(h.refunds().is_empty());
    assert_eq!(
        ev.reads.lock().unwrap()[1..],
        ["spent", "identity"],
        "the spend first, then the identity at or above it"
    );
    *ev.identity.lock().unwrap() = (false, 100);
    assert_eq!(
        h.evidence(draft, &id, &ev),
        ShieldedOutcome::Fallback(id.clone())
    );
    assert_eq!(
        h.evidence(draft, &id, &ev),
        ShieldedOutcome::Fallback(id.clone())
    );
    let refunds = h.refunds();
    assert_eq!(refunds.len(), 1, "one record per create");
    let r = &refunds[0];
    assert_eq!(r.source, FromShieldedSource::Registration { draft });
    assert_eq!(
        (r.credits, r.unseen, r.done_height, r.armed),
        (DENOMINATION, DENOMINATION, 99, true)
    );
    *ev.identity.lock().unwrap() = (true, 101);
    assert_eq!(h.evidence(draft, &id, &ev), ShieldedOutcome::Registered(id));
}

/// F13: a read of the Platform activity since the hook named the create
/// may have shown the refund as `incoming` already: the record claims
/// nothing, and lists no row. Mutant: absorb whatever the baseline.
#[test]
fn a_read_after_naming_claims_nothing_only_if_it_saw_the_refund() {
    for (covers_refund, expected) in [(true, 0), (false, DENOMINATION)] {
        let h = Hooked::new();
        let (draft, id) = h.dispatched_create(3);
        h.rewrite(3, "status = 'executed'");
        h.baseline_at(80, covers_refund);
        let ev = Evidence::default();
        *ev.spent.lock().unwrap() = Some(100);
        *ev.identity.lock().unwrap() = (false, 100);
        assert_eq!(
            h.evidence(draft, &id, &ev),
            ShieldedOutcome::Fallback(id.clone())
        );
        let refunds = h.refunds();
        assert_eq!(
            (refunds.len(), refunds[0].credits, refunds[0].unseen),
            (1, expected, expected),
            "refund was in the read: {covers_refund}"
        );
    }
}

/// The lock order (C-routes §0): a Shielded-funded create's pass holds the
/// shielded wallet lock, then takes the Platform move lock to write its
/// refund record; with the move lock held elsewhere it waits holding the
/// shielded lock, and completes once the move lock is let go. No holder
/// takes them the other way, so nothing deadlocks.
#[test]
fn lock_order_shielded_register() {
    let h = Hooked::new();
    let (draft, id) = h.dispatched_create(4);
    h.rewrite(4, "status = 'executed'");
    let (s, wallet) = (Arc::clone(&h.f.session), h.f.wallet);
    let moves = super::super::platform_moves::wallet_lock(wallet);
    let held = h.f.engine.block_on(Arc::clone(&moves).lock_owned());
    let pass = {
        let s = Arc::clone(&s);
        let ask = ShieldedAsk {
            named_by: NAMED_BY,
            draft,
            owner: 0,
            index: 0,
            denomination: DENOMINATION,
            fallback: own_platform().to_bech32m_string(dashcore::Network::Testnet),
            identity: Some(id.clone()),
        };
        s.rt.clone().spawn(async move {
            let ev = Evidence::default();
            *ev.spent.lock().unwrap() = Some(10);
            *ev.identity.lock().unwrap() = (false, 10);
            let lib = super::FakeShielded::default();
            let version = dpp::version::PlatformVersion::latest();
            super::super::registration_shielded::fund(&s, wallet, (&lib, &ev, version), ask, None)
                .await
        })
    };
    wait_until(
        || pool::wallet_lock(&s, wallet).try_lock().is_err(),
        "the pass holds the shielded lock",
    );
    std::thread::sleep(Duration::from_millis(300));
    assert!(!pass.is_finished(), "it waits for the move lock");
    drop(held);
    let outcome =
        h.f.engine
            .block_on(async { tokio::time::timeout(Duration::from_secs(60), pass).await });
    assert_eq!(
        outcome.unwrap().unwrap().unwrap(),
        ShieldedOutcome::Fallback(id)
    );
}

impl Hooked {
    /// A Shielded registration lease of the wallet, under a grant of
    /// `credits`.
    fn registration_lease(&self, credits: u64) -> crate::platform::lease::Lease {
        let wallet = self.f.wallet;
        let grant = (self.f.session.vault())
            .authorize(
                dw_vault::GrantPurpose::PlatformOp {
                    max_duffs: 0,
                    max_credits: credits,
                },
                Some(&wallet.0),
                dw_vault::Credential::Passphrase(PASS),
            )
            .unwrap()
            .id;
        let s = Arc::clone(&self.f.session);
        (self.f.engine)
            .block_on(async move { s.begin_shielded_registration_lease(wallet, &[grant]).await })
            .unwrap()
    }

    /// One create pass of row `draft` with `lib` under `lease`.
    fn create(
        &self,
        draft: i64,
        lib: &super::FakeShielded,
        ev: &Evidence,
        lease: &crate::platform::lease::Lease,
    ) -> Result<ShieldedOutcome, crate::platform::PlatformError> {
        let ask = ShieldedAsk {
            named_by: NAMED_BY,
            draft,
            owner: 0,
            index: 0,
            denomination: DENOMINATION,
            fallback: own_platform().to_bech32m_string(dashcore::Network::Testnet),
            identity: None,
        };
        let version = dpp::version::PlatformVersion::latest();
        let (s, wallet) = (Arc::clone(&self.f.session), self.f.wallet);
        (self.f.engine).block_on(super::super::registration_shielded::fund(
            &s,
            wallet,
            (lib, ev, version),
            ask,
            Some(lease),
        ))
    }
}

/// A library whose notes pay the denomination, rested, the pool's count
/// unknown, its creates asking the hook `hook`.
fn paying(hook: Option<super::CreateHook>) -> super::FakeShielded {
    let lib = super::FakeShielded {
        notes: vec![note(1, 2 * DENOMINATION)],
        rest: std::sync::Mutex::new(Some(pool::RestClock {
            scanned: true,
            seen: [(note(1, 2 * DENOMINATION).cmx, 0)].into(),
        })),
        ..Default::default()
    };
    *lib.create_hook.lock().unwrap() = hook;
    lib
}

/// The hook answering a create with `payload`.
fn hook_of(h: &Hooked, payload: ShieldedDispatchPayload) -> super::CreateHook {
    let hook = Arc::clone(&h.hook);
    Arc::new(move || {
        let (hook, payload) = (Arc::clone(&hook), payload.clone());
        Box::pin(async move { hook.dispatch(payload).await.map_err(|e| e.reason) })
    })
}

/// F11, F12: the create runs through the hook, which names the row before
/// the library signs; a proved identity then registers it and settles its
/// artifact executed with the engine's proof. The library got
/// the keyset create of the row's slot at the denomination, refunding to
/// the row's fallback, never the seed path (the fake has none).
#[test]
fn a_create_through_the_hook_registers_its_proved_identity() {
    let h = Hooked::new();
    let draft = h.shielded_row();
    let (bytes, id) = create_bytes(7, &[7], (DENOMINATION, own_platform()), None);
    let payload = h.staged_create(7, &[7], bytes, id);
    let lib = paying(Some(hook_of(&h, payload)));
    let ev = Evidence::default();
    *ev.identity.lock().unwrap() = (true, 3);
    let lease = h.registration_lease(2 * DENOMINATION);
    let name = super::super::registration_flow::b58(&dpp::prelude::Identifier::new(id));
    assert_eq!(
        h.create(draft, &lib, &ev, &lease),
        Ok(ShieldedOutcome::Registered(name.clone()))
    );
    assert_eq!(h.row_funding(draft), shielded_funding(Some(name)));
    let artifact = h.artifact(7).unwrap();
    assert_eq!(
        (
            artifact.status,
            h.setting(dw_appdb::dp_registration_proved(&hex::encode(
                artifact.st_hash.unwrap()
            ))),
        ),
        (ArtifactStatus::Executed, Some("executed".into())),
        "proved executed, so an unresolved outcome of it is acknowledged later"
    );
    let spent = lib.spent.lock().unwrap().clone();
    assert_eq!(spent.len(), 1);
    assert_eq!(
        (spent[0].operation, spent[0].credits),
        ("identity_create", DENOMINATION)
    );
    assert!(
        h.f.session
            .platform
            .registration_intents
            .lock()
            .unwrap()
            .is_empty()
    );
}

/// F16: Platform's pool-floor refusal of a create the hook named leaves it
/// unknown: its artifact is not settled unsent, so no second create, and
/// the row waits. A hook refusal before naming refuses the create, nothing
/// named; a create the hook never saw is never retried.
#[test]
fn a_named_create_refused_by_the_pool_floor_stays_unknown() {
    use platform_wallet::PlatformWalletError;
    let h = Hooked::new();
    let draft = h.shielded_row();
    let (bytes, id) = create_bytes(8, &[8], (DENOMINATION, own_platform()), None);
    let payload = h.staged_create(8, &[8], bytes, id);
    let lib = paying(Some(hook_of(&h, payload)));
    *lib.fails.lock().unwrap() = Some(PlatformWalletError::ShieldedBroadcastFailed(
        "Shielded pool has insufficient notes: pool has 10 notes but minimum 250 required".into(),
    ));
    let ev = Evidence::default();
    let lease = h.registration_lease(2 * DENOMINATION);
    assert_eq!(
        h.create(draft, &lib, &ev, &lease),
        Ok(ShieldedOutcome::Unknown)
    );
    let name = super::super::registration_flow::b58(&dpp::prelude::Identifier::new(id));
    assert_eq!(h.row_funding(draft), shielded_funding(Some(name)));

    let draft = h.shielded_row();
    let refuse: super::CreateHook = Arc::new(|| Box::pin(async { Err("closing".to_owned()) }));
    let lib = paying(Some(refuse));
    let lease = h.registration_lease(2 * DENOMINATION);
    let refused = h.create(draft, &lib, &ev, &lease).unwrap();
    assert!(
        matches!(refused, ShieldedOutcome::Refused(ref e) if e.code() == "shielded.spend_refused"),
        "{refused:?}"
    );
    assert_eq!(h.row_funding(draft), shielded_funding(None));

    let lib = paying(None);
    let lease = h.registration_lease(2 * DENOMINATION);
    assert_eq!(
        h.create(draft, &lib, &ev, &lease),
        Ok(ShieldedOutcome::Unaccepted)
    );
}

/// F16: a check that does not pass at the call refuses before anything is
/// signed: an unsettled spend (no second create while one may still go
/// through), and the pool's proved count below Platform's floor.
#[test]
fn a_create_signs_nothing_while_a_check_fails() {
    let h = Hooked::new();
    let draft = h.shielded_row();
    let ev = Evidence::default();
    let lib = paying(None);
    *lib.pool_notes.lock().unwrap() = Some(10);
    let lease = h.registration_lease(2 * DENOMINATION);
    assert_eq!(
        h.create(draft, &lib, &ev, &lease),
        Ok(ShieldedOutcome::NotReady(
            crate::platform::ShieldedCheck::PoolSize,
            None
        ))
    );
    let lib = paying(None);
    lib.held.lock().unwrap().insert([9; 32]);
    let lease = h.registration_lease(2 * DENOMINATION);
    assert_eq!(
        h.create(draft, &lib, &ev, &lease),
        Ok(ShieldedOutcome::NotReady(
            crate::platform::ShieldedCheck::NoUnsettledSpend,
            None
        ))
    );
    assert!(lib.spent.lock().unwrap().is_empty());
    assert_eq!(h.row_funding(draft), shielded_funding(None));
}

/// While the library cannot spend from a lease's key set, a new create is
/// refused before its readiness is read (a pool below the floor would
/// answer `PoolSize` there), so before any hold, permit or intent: nothing
/// signed, the row unnamed. A named row still settles by evidence: its
/// fallback is proved, settled and its refund armed.
#[test]
fn without_keyset_spends_a_new_create_is_refused_and_a_named_one_settles() {
    let h = Hooked::new();
    let draft = h.shielded_row();
    let lib = paying(None);
    lib.no_keyset_spends
        .store(true, std::sync::atomic::Ordering::SeqCst);
    *lib.pool_notes.lock().unwrap() = Some(10);
    let ev = Evidence::default();
    let lease = h.registration_lease(2 * DENOMINATION);
    assert_eq!(
        h.create(draft, &lib, &ev, &lease),
        Err(crate::platform::PlatformError::Unavailable)
    );
    assert!(lib.spent.lock().unwrap().is_empty());
    assert_eq!(h.row_funding(draft), shielded_funding(None));
    assert!(
        h.f.session
            .platform
            .registration_intents
            .lock()
            .unwrap()
            .is_empty()
    );

    let (named, id) = h.dispatched_create(5);
    h.rewrite(
        5,
        "status = 'unresolved', disposition_kind = 'unresolved', disposition_reason = 'cancelled'",
    );
    *ev.spent.lock().unwrap() = Some(100);
    *ev.identity.lock().unwrap() = (false, 100);
    let lib = super::FakeShielded::default();
    lib.no_keyset_spends
        .store(true, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(
        h.evidence_with(named, &id, &ev, &lib),
        ShieldedOutcome::Fallback(id)
    );
    assert_eq!(h.refunds().len(), 1);
    assert_eq!(h.artifact(5).unwrap().status, ArtifactStatus::Executed);
}

/// Turned off in Settings (flag `shielded_registration`): a new create is refused before
/// its readiness is read, so before any hold, permit or intent: nothing
/// signed, the row unnamed. A named row still settles by evidence: its
/// fallback is proved, settled and its refund armed.
#[test]
fn switched_off_a_new_create_is_refused_and_a_named_one_settles() {
    let h = Hooked::new();
    let draft = h.shielded_row();
    let mut lib = paying(None);
    lib.registration_off = true;
    let ev = Evidence::default();
    let lease = h.registration_lease(2 * DENOMINATION);
    let off = Err(crate::platform::PlatformError::FeatureOff {
        feature: "shielded_registration".into(),
    });
    assert_eq!(h.create(draft, &lib, &ev, &lease), off);
    assert!(lib.spent.lock().unwrap().is_empty());
    assert_eq!(h.row_funding(draft), shielded_funding(None));
    assert!(
        h.f.session
            .platform
            .registration_intents
            .lock()
            .unwrap()
            .is_empty()
    );

    let (named, id) = h.dispatched_create(5);
    h.rewrite(
        5,
        "status = 'unresolved', disposition_kind = 'unresolved', disposition_reason = 'cancelled'",
    );
    *ev.spent.lock().unwrap() = Some(100);
    *ev.identity.lock().unwrap() = (false, 100);
    let lib = super::FakeShielded {
        registration_off: true,
        ..Default::default()
    };
    assert_eq!(
        h.evidence_with(named, &id, &ev, &lib),
        ShieldedOutcome::Fallback(id)
    );
    assert_eq!(h.refunds().len(), 1);
    assert_eq!(h.artifact(5).unwrap().status, ArtifactStatus::Executed);
}

/// F12: the library resolves every failure of a create after its dispatch
/// `unresolved` (`Cancelled`, operations.rs `settle_failed_spend`), a paid
/// fallback included: every published nullifier proved spent, the bundle's
/// padding included, which only this create spends, attributes the spend
/// to it, so an unresolved create settles as an executed one does.
#[test]
fn an_unresolved_create_spent_and_absent_above_is_the_fallback() {
    let h = Hooked::new();
    let (draft, id) = h.dispatched_create(4);
    h.rewrite(
        4,
        "status = 'unresolved', disposition_kind = 'unresolved', disposition_reason = 'cancelled'",
    );
    let ev = Evidence::default();
    *ev.spent.lock().unwrap() = Some(100);
    *ev.identity.lock().unwrap() = (false, 100);
    assert_eq!(
        h.evidence(draft, &id, &ev),
        ShieldedOutcome::Fallback(id.clone()),
        "padded: no hold needed"
    );
    assert_eq!(h.refunds().len(), 1);
    let artifact = h.artifact(4).unwrap();
    assert_eq!(
        (artifact.status, artifact.acked),
        (ArtifactStatus::Executed, false),
        "settled for the consume step to acknowledge once its notes read spent"
    );
    let st_hash = hex::encode(artifact.st_hash.unwrap());
    assert_eq!(
        h.setting(dw_appdb::dp_registration_proved(&st_hash))
            .as_deref(),
        Some("executed"),
        "the engine's proof, beside the library's strings"
    );
    assert!(
        !h.marked_consumed(artifact.st_hash.unwrap()),
        "a padded create is never marked consumed"
    );
    *ev.identity.lock().unwrap() = (true, 101);
    assert_eq!(h.evidence(draft, &id, &ev), ShieldedOutcome::Registered(id));
}

/// F12 (as #860's R4): a create of two or more notes publishes no padding,
/// so its nullifiers read spent may be another spend's of the same notes
/// (another install of the seed): held or not, they never claim a refund.
/// Its identity present registers it; absent at or above the spent read,
/// the notes are gone whoever spent them: its proof is written consumed
/// and the journal marks it so, its artifact stays unresolved and the row
/// is told so; absent below it
/// decides nothing. Mutants: refund it as a fallback; consume it on an
/// absence read below the spend.
#[test]
fn an_unpadded_create_spent_never_claims_the_fallback() {
    let h = Hooked::new();
    let (draft, id) = h.dispatched_create_of(12, &[12, 13]);
    h.rewrite(
        12,
        "status = 'unresolved', disposition_kind = 'unresolved', disposition_reason = 'cancelled'",
    );
    let artifact = h.artifact(12).unwrap();
    assert_eq!(artifact.published.len(), 2, "no padding");
    let proved = || {
        h.setting(dw_appdb::dp_registration_proved(&hex::encode(
            artifact.st_hash.unwrap(),
        )))
    };
    let ev = Evidence::default();
    *ev.spent.lock().unwrap() = Some(100);
    *ev.identity.lock().unwrap() = (false, 99);
    let lib = super::FakeShielded::default();
    for held in [false, true] {
        if held {
            lib.held.lock().unwrap().insert(artifact.st_hash.unwrap());
        }
        assert_eq!(
            h.evidence_with(draft, &id, &ev, &lib),
            ShieldedOutcome::Unknown,
            "absent below the spend, held: {held}"
        );
        assert_eq!(proved(), None);
        assert!(!h.marked_consumed(artifact.st_hash.unwrap()));
    }
    *ev.identity.lock().unwrap() = (false, 100);
    assert_eq!(
        h.evidence_with(draft, &id, &ev, &lib),
        ShieldedOutcome::Consumed(id.clone())
    );
    assert!(h.refunds().is_empty(), "no refund is claimed");
    assert_eq!(proved().as_deref(), Some("consumed"));
    assert!(
        h.marked_consumed(artifact.st_hash.unwrap()),
        "marked in the journal too, which outlives the app rows"
    );
    let artifact = h.artifact(12).unwrap();
    assert_eq!(
        (artifact.status, artifact.acked),
        (ArtifactStatus::Unresolved { unrecorded: false }, false),
        "acknowledged by the next read of the outcomes once its notes read spent"
    );
}

#[test]
fn a_restored_create_only_accepts_its_proved_seed_index() {
    use super::super::registration_shielded::{keys_match_index, unattended_index_matches};
    use dpp::identity::identity_public_key::accessors::v0::IdentityPublicKeyGettersV0;

    let h = Hooked::new();
    let lease = h.registration_lease(2 * DENOMINATION);
    let signer = lease.identity_signer(&[7]).unwrap();
    h.f.engine.block_on(async {
        let specs = super::super::keys_policy::registration_specs();
        let public = signer.derive_public_keys(7, &specs).await.unwrap();
        let hashes: Vec<_> = public
            .values()
            .map(|key| dpp::util::hash::ripemd160_sha256(key.data().as_slice()))
            .collect();
        let (s, wallet) = (&h.f.session, h.f.wallet);
        assert_eq!(
            unattended_index_matches(s, wallet, 7, hashes.clone()).await,
            Some(true)
        );
        assert_eq!(
            unattended_index_matches(s, wallet, 0, hashes.clone()).await,
            Some(false)
        );
        let at = |keys| keys_match_index(s, wallet, (1, "restored"), 7, None, keys);
        assert_eq!(at(Some(hashes)).await, Ok(IndexMatch::Ours));
        assert_eq!(at(Some(vec![[1; 20]; 6])).await, Ok(IndexMatch::Other));
        assert_eq!(
            at(None).await,
            Ok(IndexMatch::Other),
            "another app's set of keys"
        );
    });
}

#[test]
fn an_unpadded_create_spent_elsewhere_reads_its_identity() {
    let h = Hooked::new();
    let (draft, id) = h.dispatched_create_of(12, &[12, 13]);
    h.rewrite(12, "status = 'not_executed'");
    let ev = Evidence::default();
    *ev.spent.lock().unwrap() = Some(100);
    *ev.nullifiers_fail.lock().unwrap() = true;
    *ev.identity.lock().unwrap() = (true, 101);
    assert_eq!(
        h.evidence(draft, &id, &ev),
        ShieldedOutcome::Registered(id.clone())
    );
    assert_eq!(*ev.reads.lock().unwrap(), ["identity"]);
    assert!(h.refunds().is_empty());
    assert_eq!(
        h.artifact(12).unwrap().status,
        ArtifactStatus::NotExecuted,
        "the library's settlement stands"
    );
    *ev.identity_fails.lock().unwrap() = true;
    assert_eq!(
        h.evidence(draft, &id, &ev),
        ShieldedOutcome::Unknown,
        "read failed"
    );
    h.forget_reads(&id);
    *ev.identity_fails.lock().unwrap() = false;
    *ev.identity.lock().unwrap() = (false, 100);
    assert_eq!(
        h.evidence(draft, &id, &ev),
        ShieldedOutcome::Unknown,
        "the spend height could not be checked"
    );
    *ev.nullifiers_fail.lock().unwrap() = false;
    *ev.identity.lock().unwrap() = (false, 99);
    assert_eq!(
        h.evidence(draft, &id, &ev),
        ShieldedOutcome::Unknown,
        "absence below the spend"
    );
    *ev.identity.lock().unwrap() = (false, 100);
    assert_eq!(h.evidence(draft, &id, &ev), ShieldedOutcome::Unsent);
    h.forget_reads(&id);
    *ev.spent.lock().unwrap() = None;
    *ev.unspent_at.lock().unwrap() = 90;
    *ev.identity.lock().unwrap() = (false, 99);
    assert_eq!(
        h.evidence(draft, &id, &ev),
        ShieldedOutcome::Unknown,
        "its anchor is still recorded, so nothing says it cannot execute"
    );
    *ev.partly_spent.lock().unwrap() = Some(100);
    assert_eq!(
        h.evidence(draft, &id, &ev),
        ShieldedOutcome::Unknown,
        "absence below the read that saw one note spent"
    );
    *ev.identity.lock().unwrap() = (false, 100);
    assert_eq!(
        h.evidence(draft, &id, &ev),
        ShieldedOutcome::Unsent,
        "one note is another spend's: no create of both executes"
    );
    assert!(h.refunds().is_empty());

    let (draft, id) = h.dispatched_create(14);
    h.rewrite(14, "status = 'not_executed'");
    *ev.identity.lock().unwrap() = (true, 101);
    ev.reads.lock().unwrap().clear();
    assert_eq!(h.evidence(draft, &id, &ev), ShieldedOutcome::Unsent);
    let reads = ev.reads.lock().unwrap().clone();
    assert!(
        !reads.contains(&"identity") && !reads.contains(&"spent"),
        "padded: {reads:?}"
    );
}

/// F12: the identity the create named holds other keys: another install of
/// the seed spent the same notes at an index of its own. The row is told so
/// once the notes read spent and the create's proof is written consumed, so
/// neither they nor the wallet stay held; no refund is claimed. Until the
/// keys are proved, or the notes read spent, it waits. Mutant: read a
/// mismatch as unknown for good.
#[test]
fn an_identity_another_install_made_of_the_same_notes_ends_the_create() {
    for (status, consumed) in [
        ("unresolved", true),
        ("registered", true),
        ("not_executed", false),
        ("executed", false),
    ] {
        let h = Hooked::new();
        let (draft, id) = h.dispatched_create_of(12, &[12, 13]);
        h.rewrite(12, &format!("status = '{status}'"));
        let hash = h.artifact(12).unwrap().st_hash.unwrap();
        let before = h.artifact(12).unwrap().status;
        let ev = Evidence::default();
        *ev.identity.lock().unwrap() = (true, 101);
        *ev.unproved_index.lock().unwrap() = true;
        *ev.spent.lock().unwrap() = Some(100);
        assert_eq!(
            h.evidence(draft, &id, &ev),
            ShieldedOutcome::Unknown,
            "{status}: whose keys is not proved"
        );
        assert_eq!(h.artifact(12).unwrap().status, before, "{status}");
        *ev.unproved_index.lock().unwrap() = false;
        *ev.wrong_index.lock().unwrap() = true;
        if consumed {
            *ev.spent.lock().unwrap() = None;
            *ev.unspent_at.lock().unwrap() = 99;
            assert_eq!(
                h.evidence(draft, &id, &ev),
                ShieldedOutcome::Unknown,
                "{status}: a node behind"
            );
            *ev.spent.lock().unwrap() = Some(100);
        }
        assert_eq!(
            h.evidence(draft, &id, &ev),
            ShieldedOutcome::Elsewhere(id),
            "{status}"
        );
        assert_eq!(h.marked_consumed(hash), consumed, "{status}");
        assert_eq!(
            h.setting(dw_appdb::dp_registration_proved(&hex::encode(hash)))
                .as_deref(),
            consumed.then_some("consumed"),
            "{status}"
        );
        assert!(h.refunds().is_empty(), "{status}");
    }
}

/// F12: the padding of a one-note create is its own, so no other install
/// makes its identity: keys that differ are not believed, and it waits.
#[test]
fn a_padded_create_is_never_another_installs() {
    let h = Hooked::new();
    let (draft, id) = h.dispatched_create(12);
    h.rewrite(12, "status = 'unresolved'");
    let ev = Evidence::default();
    *ev.spent.lock().unwrap() = Some(100);
    *ev.identity.lock().unwrap() = (true, 101);
    *ev.wrong_index.lock().unwrap() = true;
    assert_eq!(h.evidence(draft, &id, &ev), ShieldedOutcome::Unknown);
}

/// #1119: a create of two notes that is proved never to execute frees the
/// row though its notes are still unspent: the hook refused it before its
/// dispatch was recorded, the journal holds the refusal or the prune, or the
/// engine's own proof is on file (a restart between the proof and the row).
/// Its identity is read first: present, it answers instead. A bare
/// `not_executed` with none of them waits. Mutants: trust the bare status;
/// skip the identity.
#[test]
fn a_two_note_create_that_never_executes_frees_its_row() {
    let unspent = || {
        let ev = Evidence::default();
        *ev.unspent_at.lock().unwrap() = 100;
        *ev.identity.lock().unwrap() = (false, 100);
        ev
    };
    let proofs: [(&str, Option<&str>); 4] = [
        (
            "disposition_kind = 'not_executed', disposition_reason = 'refused'",
            None,
        ),
        (
            "disposition_kind = 'not_executed', disposition_reason = 'pruned'",
            None,
        ),
        ("disposition_kind = NULL", Some("pruned")),
        ("disposition_kind = NULL", Some("failed")),
    ];
    for (disposition, proof) in proofs {
        let h = Hooked::new();
        let (draft, id) = h.dispatched_create_of(12, &[12, 13]);
        h.rewrite(12, "status = 'not_executed'");
        let ev = unspent();
        assert_eq!(
            h.evidence(draft, &id, &ev),
            ShieldedOutcome::Unknown,
            "bare"
        );
        h.rewrite(12, disposition);
        if let Some(proof) = proof {
            let hash = h.artifact(12).unwrap().st_hash.unwrap();
            h.set(dw_appdb::dp_registration_proved(&hex::encode(hash)), proof);
        }
        *ev.identity.lock().unwrap() = (true, 100);
        assert_eq!(
            h.evidence(draft, &id, &ev),
            ShieldedOutcome::Registered(id.clone()),
            "{disposition} {proof:?}"
        );
        h.forget_reads(&id);
        *ev.identity.lock().unwrap() = (false, 100);
        ev.reads.lock().unwrap().clear();
        assert_eq!(
            h.evidence(draft, &id, &ev),
            ShieldedOutcome::Unsent,
            "{disposition} {proof:?}"
        );
        assert_eq!(*ev.reads.lock().unwrap(), ["identity", "spent"]);
        assert!(h.refunds().is_empty());
    }

    let h = Hooked::new();
    let draft = h.shielded_row();
    h.intend_create(draft, DENOMINATION);
    (h.f.session.platform.registration_faults.lock().unwrap()).dispatch_record = true;
    let (bytes, id) = create_bytes(6, &[6, 7], (DENOMINATION, own_platform()), None);
    h.dispatch(h.staged_create(6, &[6, 7], bytes, id))
        .unwrap_err();
    h.rewrite(6, "disposition_kind = NULL, disposition_reason = NULL");
    let name = super::super::registration_flow::b58(&dpp::prelude::Identifier::new(id));
    assert_eq!(
        h.evidence(draft, &name, &unspent()),
        ShieldedOutcome::Unsent,
        "no dispatch was recorded, so nothing left the wallet"
    );
}

/// A proof that this create never executes says nothing of another install's
/// create of the same notes, which makes the same identity: an absence read
/// below the height one of the notes was spent at decides nothing, however
/// the proof reads, nor does a read of none spent once the journal, the
/// library's scan (`conflicted`) or an earlier pass saw one taken. Else the
/// row would pay for a second identity. Mutants: skip the nullifiers; ignore
/// their height; ignore the taken note; forget what an earlier pass read.
#[test]
fn a_stale_absence_never_frees_a_row_whose_notes_another_install_spent() {
    for proof in ["failed", "conflicted", "pruned"] {
        let h = Hooked::new();
        let (draft, id) = h.dispatched_create_of(12, &[12, 13]);
        h.rewrite(12, "status = 'not_executed'");
        let hash = h.artifact(12).unwrap().st_hash.unwrap();
        h.set(dw_appdb::dp_registration_proved(&hex::encode(hash)), proof);
        let ev = Evidence::default();
        *ev.identity.lock().unwrap() = (false, 99);
        *ev.spent.lock().unwrap() = Some(100);
        assert_eq!(
            h.evidence(draft, &id, &ev),
            ShieldedOutcome::Unknown,
            "{proof}: all spent above the absence"
        );
        *ev.spent.lock().unwrap() = None;
        *ev.unspent_at.lock().unwrap() = 99;
        assert_eq!(
            h.evidence(draft, &id, &ev),
            ShieldedOutcome::Unknown,
            "{proof}: a node behind what the last pass read"
        );
        *ev.partly_spent.lock().unwrap() = Some(100);
        assert_eq!(
            h.evidence(draft, &id, &ev),
            ShieldedOutcome::Unknown,
            "{proof}: one spent above the absence"
        );
        *ev.identity.lock().unwrap() = (false, 100);
        assert_eq!(
            h.evidence(draft, &id, &ev),
            ShieldedOutcome::Unsent,
            "{proof}"
        );

        let h = Hooked::new();
        let (draft, id) = h.dispatched_create_of(12, &[12, 13]);
        h.rewrite(12, "status = 'not_executed'");
        let hash = h.artifact(12).unwrap().st_hash.unwrap();
        h.set(dw_appdb::dp_registration_proved(&hex::encode(hash)), proof);
        *ev.partly_spent.lock().unwrap() = None;
        *ev.unspent_at.lock().unwrap() = 100;
        if proof == "conflicted" {
            assert_eq!(
                h.evidence(draft, &id, &ev),
                ShieldedOutcome::Unknown,
                "the scan saw a note taken: the node is behind"
            );
            continue;
        }
        assert_eq!(h.evidence(draft, &id, &ev), ShieldedOutcome::Unsent);
        h.mark_spent(12);
        assert_eq!(
            h.evidence(draft, &id, &ev),
            ShieldedOutcome::Unknown,
            "{proof}: the journal saw a note taken"
        );
    }
}

/// The same of a create still unresolved: once its notes read spent above its
/// identity's absence, a node behind both, whose pool no longer records its
/// anchor, does not prove that it never executes. A read at their height
/// settles it. Mutant: forget what an earlier pass read.
#[test]
fn a_node_behind_never_releases_an_unresolved_create_whose_notes_were_read_spent() {
    let h = Hooked::new();
    let (draft, id) = h.dispatched_create_of(12, &[12, 13]);
    h.rewrite(12, "status = 'unresolved'");
    let ev = Evidence::default();
    *ev.spent.lock().unwrap() = Some(210);
    *ev.identity.lock().unwrap() = (false, 200);
    assert_eq!(h.evidence(draft, &id, &ev), ShieldedOutcome::Unknown);
    *ev.spent.lock().unwrap() = None;
    *ev.unspent_at.lock().unwrap() = 200;
    *ev.pruned.lock().unwrap() = Some(200);
    assert_eq!(h.evidence(draft, &id, &ev), ShieldedOutcome::Unknown);
    assert_eq!(
        h.artifact(12).unwrap().status,
        ArtifactStatus::Unresolved { unrecorded: false }
    );
    *ev.spent.lock().unwrap() = Some(210);
    *ev.identity.lock().unwrap() = (false, 210);
    assert_eq!(h.evidence(draft, &id, &ev), ShieldedOutcome::Consumed(id));
}

/// The process killed right after a pass kept what it read, before it acted
/// on it: the next start still holds it, so a node behind that answers then,
/// with the identity absent and the notes unspent at a height below, frees
/// nothing, though the create is proved never to execute. A read at the kept
/// height settles the row. Mutant: keep it in memory only.
#[test]
fn a_kill_after_a_read_was_kept_leaves_it_kept() {
    let unresolved = ArtifactStatus::Unresolved { unrecorded: false };
    for (status, hangs) in [
        ("unresolved", "identity"),
        ("unresolved", "index"),
        ("not_executed", "index"),
    ] {
        let what = format!("{status}, killed at {hangs}");
        let h = Hooked::new();
        let (draft, id) = h.dispatched_create_of(12, &[12, 13]);
        h.rewrite(12, &format!("status = '{status}'"));
        if status == "not_executed" {
            let hash = h.artifact(12).unwrap().st_hash.unwrap();
            h.set(
                dw_appdb::dp_registration_proved(&hex::encode(hash)),
                "failed",
            );
        }
        let ev = Evidence::default();
        *ev.hangs.lock().unwrap() = Some(hangs);
        *ev.identity.lock().unwrap() = (true, 210);
        if hangs == "identity" {
            *ev.spent.lock().unwrap() = Some(210);
        }
        let h = h.killed_in_evidence(draft, &id, &ev);

        let behind = Evidence::default();
        *behind.unspent_at.lock().unwrap() = 200;
        *behind.pruned.lock().unwrap() = Some(200);
        *behind.identity.lock().unwrap() = (false, 200);
        let before = h.artifact(12).unwrap().status;
        for _ in 0..2 {
            assert_eq!(
                h.evidence(draft, &id, &behind),
                ShieldedOutcome::Unknown,
                "{what}"
            );
        }
        assert_eq!(h.artifact(12).unwrap().status, before, "{what}");

        let now = Evidence::default();
        *now.spent.lock().unwrap() = Some(210);
        *now.identity.lock().unwrap() = (hangs == "index", 210);
        let settled = h.evidence(draft, &id, &now);
        match hangs {
            "index" => assert_eq!(settled, ShieldedOutcome::Registered(id), "{what}"),
            _ => {
                assert_eq!(before, unresolved);
                assert_eq!(settled, ShieldedOutcome::Consumed(id), "{what}");
            }
        }
    }
}

/// A row an earlier build named, with nothing kept of its passes' reads,
/// opened by this one: it keeps them from its first pass on, and settles on
/// the same proofs as before.
#[test]
fn a_row_of_an_earlier_build_is_kept_to_what_its_next_reads_prove() {
    let h = Hooked::new();
    let (draft, id) = h.dispatched_create_of(12, &[12, 13]);
    h.rewrite(12, "status = 'unresolved'");
    let kept = |h: &Hooked, fact: &str| h.setting(format!("dp_registration_{fact}/{id}"));
    let h = Hooked::over(h.f.crashed());
    assert_eq!(kept(&h, "notes_spent"), None);
    assert_eq!(kept(&h, "identity_present"), None);
    let ev = Evidence::default();
    *ev.unspent_at.lock().unwrap() = 100;
    *ev.identity.lock().unwrap() = (false, 100);
    assert_eq!(h.evidence(draft, &id, &ev), ShieldedOutcome::Unknown);
    assert_eq!(kept(&h, "notes_spent"), None, "nothing lasting was read");
    *ev.spent.lock().unwrap() = Some(210);
    assert_eq!(h.evidence(draft, &id, &ev), ShieldedOutcome::Unknown);
    assert_eq!(kept(&h, "notes_spent").as_deref(), Some("210"));
    *ev.spent.lock().unwrap() = None;
    *ev.pruned.lock().unwrap() = Some(200);
    *ev.unspent_at.lock().unwrap() = 200;
    assert_eq!(h.evidence(draft, &id, &ev), ShieldedOutcome::Unknown);
    *ev.spent.lock().unwrap() = Some(210);
    *ev.identity.lock().unwrap() = (false, 210);
    assert_eq!(h.evidence(draft, &id, &ev), ShieldedOutcome::Consumed(id));
}

/// An identity once proved present stays so. While the row's keys cannot be
/// derived nothing says whose it is, so the row waits; a node behind that then
/// reads it absent, its notes unspent and its anchor gone, does not free the
/// row, whatever its artifact reads. Mutant: forget that it was present; take
/// such a read for its absence.
#[test]
fn a_node_behind_never_undoes_an_identity_read_present() {
    for status in ["not_executed", "unresolved", "archived"] {
        let h = Hooked::new();
        let (draft, id) = h.dispatched_create_of(12, &[12, 13]);
        h.rewrite(12, &format!("status = '{status}'"));
        if status == "not_executed" {
            let hash = h.artifact(12).unwrap().st_hash.unwrap();
            h.set(
                dw_appdb::dp_registration_proved(&hex::encode(hash)),
                "failed",
            );
        }
        let ev = Evidence::default();
        let look = |anchor: u8, height: u64, present: bool| {
            *ev.anchors.lock().unwrap() = AnchorsRead {
                anchors: vec![[anchor; 32]],
                height,
                time: NAMED_BY + 3_600,
            };
            *ev.identity.lock().unwrap() = (present, height);
            *ev.fallback.lock().unwrap() = (false, height);
            *ev.unspent_at.lock().unwrap() = height;
            h.evidence(draft, &id, &ev)
        };
        if status == "archived" {
            assert_eq!(look(1, 90, false), ShieldedOutcome::Unknown, "kept");
        }
        *ev.unproved_index.lock().unwrap() = true;
        assert_eq!(look(2, 100, true), ShieldedOutcome::Unknown);
        *ev.pruned.lock().unwrap() = Some(99);
        assert_eq!(look(2, 99, false), ShieldedOutcome::Unknown, "{status}");
        *ev.unproved_index.lock().unwrap() = false;
        *ev.spent.lock().unwrap() = Some(100);
        assert_eq!(look(2, 100, true), ShieldedOutcome::Registered(id));
    }
}

/// F12: a wallet removed and restored here leaves the artifact of its create
/// behind: archived, or as it was settled, though the proof it was settled by
/// went with the wallet. Nothing settles either any more, so the restored row
/// ends as one with no artifact does. F13: its fallback, whose mark went too,
/// is marked published again before the row can lose its name. Mutants: read
/// the artifact left behind; mark nothing.
#[test]
fn a_restored_row_whose_create_was_left_behind_still_ends() {
    for (status, disposition) in [
        ("archived", "NULL, disposition_reason = NULL"),
        ("not_executed", "NULL, disposition_reason = NULL"),
        (
            "not_executed",
            "'not_executed', disposition_reason = 'refused'",
        ),
    ] {
        a_restored_row_ends(status, disposition);
    }
}

fn a_restored_row_ends(status: &str, disposition: &str) {
    let h = Hooked::new();
    let (draft, id) = h.dispatched_create_of(12, &[12, 13]);
    h.rewrite(
        12,
        &format!("status = '{status}', disposition_kind = {disposition}"),
    );
    let published = dw_appdb::dp_registration_published(
        &own_platform().to_bech32m_string(dashcore::Network::Testnet),
    );
    for key in [
        dw_appdb::dp_registration_named(&id),
        dw_appdb::dp_registration_dispatched(&id),
        published.clone(),
    ] {
        assert!(h.setting(key.clone()).is_some(), "{key}");
        let scope = dw_appdb::local_scope(&h.f.wallet.to_string());
        (h.f.engine)
            .block_on((h.f.session).appdb_op(move |db| db.set_setting_durable(&scope, &key, None)))
            .unwrap();
    }
    let ev = Evidence::default();
    let look = |anchor: u8, height| {
        *ev.anchors.lock().unwrap() = AnchorsRead {
            anchors: vec![[anchor; 32]],
            height,
            time: NAMED_BY + 3_600,
        };
        *ev.identity.lock().unwrap() = (false, height);
        *ev.fallback.lock().unwrap() = (false, height);
        h.evidence(draft, &id, &ev)
    };
    *ev.pruned.lock().unwrap() = Some(100);
    *ev.unspent_at.lock().unwrap() = 110;
    assert_eq!(look(1, 100), ShieldedOutcome::Unknown, "{status}");
    assert!(h.setting(published).is_some(), "marked by the first pass");
    assert_eq!(look(2, 110), ShieldedOutcome::Unsent, "{status}");
}

/// The journal lost after a pass read the notes spent: the row has no artifact
/// any more, but what was read stands, so an absence below that height ends
/// nothing, though every anchor is gone. One at that height does. Mutant: end it
/// by the anchors alone.
#[test]
fn a_lost_journal_does_not_undo_a_note_read_spent() {
    let h = Hooked::new();
    let (draft, id) = h.dispatched_create_of(12, &[12, 13]);
    h.rewrite(12, "status = 'unresolved'");
    let ev = Evidence::default();
    *ev.spent.lock().unwrap() = Some(210);
    *ev.identity.lock().unwrap() = (false, 200);
    assert_eq!(h.evidence(draft, &id, &ev), ShieldedOutcome::Unknown);
    h.rewrite(12, "status = 'archived'");
    let look = |anchor: u8, height| {
        *ev.anchors.lock().unwrap() = AnchorsRead {
            anchors: vec![[anchor; 32]],
            height,
            time: NAMED_BY + 3_600,
        };
        *ev.identity.lock().unwrap() = (false, height);
        *ev.fallback.lock().unwrap() = (false, height);
        h.evidence(draft, &id, &ev)
    };
    assert_eq!(look(1, 190), ShieldedOutcome::Unknown);
    assert_eq!(
        look(1, 210),
        ShieldedOutcome::Unknown,
        "its anchors are kept"
    );
    assert_eq!(look(2, 211), ShieldedOutcome::Unsent);
    h.set(format!("dp_registration_notes_spent/{id}"), "212");
    assert_eq!(look(2, 211), ShieldedOutcome::Unknown, "below the spend");
    assert_eq!(look(2, 212), ShieldedOutcome::Unsent);
}

/// A create named here and never sent clears its row, unless its identity was
/// once proved present or a note of it spent: another install's create of the
/// same notes made it, or may have, so no second one is paid for, whatever a
/// later read says. Mutant: look at one of the two only.
#[test]
fn a_create_never_sent_does_not_clear_a_row_whose_notes_were_taken() {
    let h = Hooked::new();
    let draft = h.shielded_row();
    let name = super::super::registration_flow::b58(&dpp::prelude::Identifier::new([0x44; 32]));
    h.set(dw_appdb::dp_registration_named(&name), "0");
    let ev = Evidence::default();
    assert_eq!(h.evidence(draft, &name, &ev), ShieldedOutcome::Cleared);
    h.set(format!("dp_registration_notes_spent/{name}"), "7");
    assert_eq!(h.evidence(draft, &name, &ev), ShieldedOutcome::Unknown);
    h.forget_reads(&name);
    h.set(format!("dp_registration_identity_present/{name}"), "7");
    assert_eq!(h.evidence(draft, &name, &ev), ShieldedOutcome::Unknown);
    *ev.identity.lock().unwrap() = (true, 8);
    *ev.wrong_index.lock().unwrap() = true;
    assert_eq!(
        h.evidence(draft, &name, &ev),
        ShieldedOutcome::Elsewhere(name)
    );
}

/// F12: a row restored from a backup, or whose journal is lost, has no
/// artifact here, so nothing says its create was never sent. It ends once no
/// anchor that Platform held when it could have been signed is left, and its
/// identity is absent at or above that: until then it waits. The anchors are
/// kept from a verified read an hour past the row's naming only. Mutants:
/// keep an unverified or an earlier read's anchors; drop the identity's
/// height.
#[test]
fn a_named_row_with_no_artifact_ends_once_its_anchors_are_pruned() {
    let anchors = |anchors: &[u8], height, after| AnchorsRead {
        anchors: anchors.iter().map(|&a| [a; 32]).collect(),
        height,
        time: NAMED_BY + after,
    };
    let h = Hooked::new();
    let draft = h.shielded_row();
    let name = super::super::registration_flow::b58(&dpp::prelude::Identifier::new([0x44; 32]));
    let ev = Evidence::default();
    let look = |read: AnchorsRead, absent_at: u64| {
        *ev.anchors.lock().unwrap() = read;
        *ev.identity.lock().unwrap() = (false, absent_at);
        h.evidence(draft, &name, &ev)
    };
    let wait = ShieldedOutcome::Unknown;
    let kept = || h.setting(format!("dp_registration_anchors_seen/{name}"));
    assert_eq!(look(anchors(&[1, 2], 100, 3_599), 100), wait);
    assert_eq!(kept(), None, "its anchor may be newer than this read");
    *ev.unverified.lock().unwrap() = true;
    assert_eq!(look(anchors(&[1, 2], 110, 3_600), 110), wait);
    assert_eq!(kept(), None, "an unverified read");
    *ev.unverified.lock().unwrap() = false;
    assert_eq!(look(anchors(&[1, 2], 120, 3_600), 120), wait);
    assert!(kept().is_some());
    assert_eq!(look(anchors(&[2, 3], 130, 9_000), 130), wait, "one is left");
    assert_eq!(look(anchors(&[3], 119, 9_000), 130), wait, "a node behind");
    *ev.unverified.lock().unwrap() = true;
    assert_eq!(look(anchors(&[3], 140, 9_000), 140), wait, "unverified");
    *ev.unverified.lock().unwrap() = false;
    assert_eq!(look(anchors(&[3], 140, 9_000), 139), wait, "absent below");
    *ev.fallback.lock().unwrap() = (false, 139);
    let ended = || look(anchors(&[3], 140, 9_000), 140);
    assert_eq!(ended(), wait, "an older read of its fallback");
    *ev.fallback.lock().unwrap() = (true, 1);
    assert_eq!(
        ended(),
        ShieldedOutcome::Fallback(name.clone()),
        "Platform refunded it before its anchor went"
    );
    assert!(h.refunds().is_empty(), "nothing here says how much is its");
    *ev.fallback.lock().unwrap() = (false, 140);
    assert_eq!(ended(), ShieldedOutcome::Unsent);

    let earlier = kept().unwrap().replace(
        &format!("\"named_by\":{NAMED_BY}"),
        &format!("\"named_by\":{}", NAMED_BY - 1),
    );
    h.set(format!("dp_registration_anchors_seen/{name}"), &earlier);
    assert_eq!(
        ended(),
        wait,
        "kept for an earlier create of the same notes"
    );
    assert_ne!(kept().unwrap(), earlier, "its own are kept instead");
}

/// #1119: a two-note create an earlier build settled `not_executed` with no
/// proof on file still ends: its anchor, read recorded at its dispatch, is
/// pruned and neither note is spent at or above that.
#[test]
fn a_two_note_create_settled_without_a_proof_ends_at_its_anchors_prune() {
    let h = Hooked::new();
    let (draft, id) = h.dispatched_create_of(12, &[12, 13]);
    h.rewrite(12, "status = 'not_executed'");
    let hash = h.artifact(12).unwrap().st_hash.unwrap();
    let ev = Evidence::default();
    *ev.identity.lock().unwrap() = (false, 200);
    *ev.pruned.lock().unwrap() = Some(200);
    *ev.unspent_at.lock().unwrap() = 199;
    assert_eq!(h.evidence(draft, &id, &ev), ShieldedOutcome::Unknown);
    *ev.unspent_at.lock().unwrap() = 200;
    assert_eq!(h.evidence(draft, &id, &ev), ShieldedOutcome::Unsent);
    assert_eq!(
        h.setting(dw_appdb::dp_registration_proved(&hex::encode(hash)))
            .as_deref(),
        Some("pruned")
    );
}

/// #1119: one note of an unresolved create reads spent and the other does
/// not, in one proof: another transition took it, so this create never
/// executes. With its identity absent at or above that read its artifact
/// settles not executed and the row is free.
#[test]
fn an_unresolved_create_with_one_note_taken_is_unsent() {
    let h = Hooked::new();
    let (draft, id) = h.dispatched_create_of(12, &[12, 13]);
    h.rewrite(12, "status = 'unresolved'");
    let hash = h.artifact(12).unwrap().st_hash.unwrap();
    let ev = Evidence::default();
    *ev.partly_spent.lock().unwrap() = Some(100);
    *ev.identity.lock().unwrap() = (false, 99);
    assert_eq!(h.evidence(draft, &id, &ev), ShieldedOutcome::Unknown);
    assert_eq!(
        h.artifact(12).unwrap().status,
        ArtifactStatus::Unresolved { unrecorded: false }
    );
    *ev.identity.lock().unwrap() = (false, 100);
    assert_eq!(h.evidence(draft, &id, &ev), ShieldedOutcome::Unsent);
    assert_eq!(h.artifact(12).unwrap().status, ArtifactStatus::NotExecuted);
    assert_eq!(
        h.setting(dw_appdb::dp_registration_proved(&hex::encode(hash)))
            .as_deref(),
        Some("conflicted")
    );
    assert_eq!(
        h.evidence(draft, &id, &ev),
        ShieldedOutcome::Unsent,
        "and stays so after a restart before the row is written"
    );
}

/// #1119 (6b): a two-note create settled executed that no proof ties to its
/// own transition arms no refund at this wallet's fallback: another
/// install's create of the same notes may be the one that executed.
#[test]
fn an_unattributed_executed_two_note_create_claims_no_refund() {
    let h = Hooked::new();
    let (draft, id) = h.dispatched_create_of(12, &[12, 13]);
    h.rewrite(12, "status = 'executed'");
    let ev = Evidence::default();
    *ev.spent.lock().unwrap() = Some(100);
    *ev.identity.lock().unwrap() = (false, 100);
    assert_eq!(
        h.evidence(draft, &id, &ev),
        ShieldedOutcome::Consumed(id.clone())
    );
    assert!(h.refunds().is_empty());
    h.rewrite(12, "disposition_kind = 'executed'");
    assert_eq!(h.evidence(draft, &id, &ev), ShieldedOutcome::Fallback(id));
    assert_eq!(h.refunds().len(), 1, "its own transition is proved");
}

/// #1119: the library fails a two-note create that never left the wallet,
/// notes unspent. The pass that reads the failure writes the engine's proof
/// before the journal settles, so the row is free at once and the wallet is
/// not held. A proof that cannot be written leaves the artifact open for the
/// next pass. Mutant: settle without the proof.
#[test]
fn a_create_the_library_failed_leaves_its_proof_and_frees_its_row() {
    let h = Hooked::new();
    let (draft, id) = h.dispatched_create_of(12, &[12, 13]);
    let hash = h.artifact(12).unwrap().st_hash.unwrap();
    let (coordinator, subwallet) = (Arc::clone(&h.coordinator), h.subwallet());
    h.f.engine.block_on(async move {
        let mut store = coordinator.store().write().await;
        for nullifier in &nullifiers(&[12, 13]) {
            store.clear_pending(subwallet, nullifier).unwrap();
        }
        store.clear_redrive(subwallet, &[12; 32]).unwrap();
        let entry = ShieldedActivityEntry {
            id: [12; 32],
            kind: ShieldedActivityKind::Sent,
            direction: ShieldedDirection::Out,
            amount: DENOMINATION,
            fee: None,
            counterparty: None,
            memo: None,
            block_height: None,
            status: ShieldedActivityStatus::Failed,
            created_at_ms: 0,
            min_note_position: None,
            note_cmxs: Vec::new(),
            spent_nullifiers: nullifiers(&[12, 13]),
        };
        store.save_activity(subwallet, &entry).unwrap();
    });
    let settle = || {
        let (s, c, w) = (
            Arc::clone(&h.f.session),
            Arc::clone(&h.coordinator),
            h.f.wallet,
        );
        (h.f.engine).block_on(async move { pool::settle_outcomes(&s, &c, w).await });
    };
    let ev = Evidence::default();
    *ev.unspent_at.lock().unwrap() = 100;
    *ev.identity.lock().unwrap() = (false, 100);

    (h.f.session.platform.registration_faults.lock().unwrap()).proof_write = true;
    settle();
    assert_eq!(h.artifact(12).unwrap().status, ArtifactStatus::Registered);
    assert_eq!(h.evidence(draft, &id, &ev), ShieldedOutcome::Unknown);

    (h.f.session.platform.registration_faults.lock().unwrap()).proof_write = false;
    settle();
    assert_eq!(h.artifact(12).unwrap().status, ArtifactStatus::NotExecuted);
    assert_eq!(
        h.setting(dw_appdb::dp_registration_proved(&hex::encode(hash)))
            .as_deref(),
        Some("failed")
    );
    assert_eq!(h.evidence(draft, &id, &ev), ShieldedOutcome::Unsent);
    let (session, manager, wallet) = (
        Arc::clone(&h.f.session),
        h.f.session.manager().unwrap(),
        h.f.wallet,
    );
    let held = h.f.engine.block_on(async move {
        let appdb = session.live().unwrap().appdb;
        pool::holds_unresolved(&session.leases, &manager, &appdb, wallet).await
    });
    assert!(!held, "the wallet can be closed or removed");
}

#[test]
fn a_same_index_winner_does_not_settle_the_losing_transition_as_executed() {
    let h = Hooked::new();
    let (draft, id) = h.dispatched_create_of(12, &[12, 13]);
    let (winner, winner_id) = create_bytes(
        13,
        &[12, 13],
        (
            DENOMINATION,
            dpp::address_funds::PlatformAddress::P2pkh([41; 20]),
        ),
        None,
    );
    let (_, local_id) = create_bytes(12, &[12, 13], (DENOMINATION, own_platform()), None);
    assert_eq!(winner_id, local_id);
    let winner_hash: [u8; 32] = Sha256::digest(&winner).into();
    assert_ne!(winner_hash, h.artifact(12).unwrap().st_hash.unwrap());
    h.rewrite(
        12,
        "status = 'unresolved', disposition_kind = 'unresolved', disposition_reason = 'cancelled'",
    );
    let ev = Evidence::default();
    *ev.spent.lock().unwrap() = Some(100);
    *ev.identity.lock().unwrap() = (true, 101);
    let lib = super::FakeShielded::default();
    assert_eq!(
        h.evidence_with(draft, &id, &ev, &lib),
        ShieldedOutcome::Registered(id)
    );
    assert!(h.refunds().is_empty());
    let artifact = h.artifact(12).unwrap();
    assert_eq!(
        artifact.status,
        ArtifactStatus::Unresolved { unrecorded: false }
    );
    assert!(!artifact.acked);
    assert_eq!(
        h.setting(dw_appdb::dp_registration_proved(&hex::encode(
            artifact.st_hash.unwrap()
        )))
        .as_deref(),
        Some("consumed")
    );
}

#[test]
fn a_fresh_unpadded_create_uses_the_index_without_inferring_execution() {
    let h = Hooked::new();
    let draft = h.shielded_row();
    let (bytes, id) = create_bytes(12, &[12, 13], (DENOMINATION, own_platform()), None);
    let lib = paying(Some(hook_of(&h, h.staged_create(12, &[12, 13], bytes, id))));
    let ev = Evidence::default();
    *ev.identity.lock().unwrap() = (true, 101);
    *ev.spent.lock().unwrap() = Some(100);
    let lease = h.registration_lease(2 * DENOMINATION);
    let name = super::super::registration_flow::b58(&dpp::prelude::Identifier::new(id));
    assert_eq!(
        h.create(draft, &lib, &ev, &lease),
        Ok(ShieldedOutcome::Registered(name))
    );
    let artifact = h.artifact(12).unwrap();
    assert_eq!(
        artifact.status,
        ArtifactStatus::Unresolved { unrecorded: false }
    );
    let st_hash = artifact.st_hash.unwrap();
    assert_eq!(
        h.setting(dw_appdb::dp_registration_proved(&hex::encode(st_hash)))
            .as_deref(),
        Some("consumed")
    );
    assert!(h.marked_consumed(st_hash));
}

#[test]
fn a_fresh_two_note_create_allows_close_and_removal_after_confirmation() {
    let h = Hooked::new();
    let draft = h.shielded_row();
    let (bytes, id) = create_bytes(12, &[12, 13], (DENOMINATION, own_platform()), None);
    let lib = paying(Some(hook_of(&h, h.staged_create(12, &[12, 13], bytes, id))));
    let ev = Evidence::default();
    *ev.identity.lock().unwrap() = (true, 101);
    *ev.spent.lock().unwrap() = Some(100);
    let lease = h.registration_lease(2 * DENOMINATION);
    let name = super::super::registration_flow::b58(&dpp::prelude::Identifier::new(id));
    assert_eq!(
        h.create(draft, &lib, &ev, &lease),
        Ok(ShieldedOutcome::Registered(name))
    );
    drop(lease);

    let spent_nullifiers = nullifiers(&[12, 13]);
    let (coordinator, subwallet) = (Arc::clone(&h.coordinator), h.subwallet());
    h.f.engine.block_on(async move {
        let mut store = coordinator.store().write().await;
        for nullifier in &spent_nullifiers {
            store.clear_pending(subwallet, nullifier).unwrap();
        }
        store.clear_redrive(subwallet, &[12; 32]).unwrap();
        let entry = ShieldedActivityEntry {
            id: [12; 32],
            kind: ShieldedActivityKind::Sent,
            direction: ShieldedDirection::Out,
            amount: DENOMINATION,
            fee: None,
            counterparty: None,
            memo: None,
            block_height: Some(101),
            status: ShieldedActivityStatus::Confirmed,
            created_at_ms: 0,
            min_note_position: None,
            note_cmxs: Vec::new(),
            spent_nullifiers,
        };
        store.save_activity(subwallet, &entry).unwrap();
    });

    let (session, coordinator, wallet) = (
        Arc::clone(&h.f.session),
        Arc::clone(&h.coordinator),
        h.f.wallet,
    );
    h.f.engine.block_on(async move {
        pool::settle_outcomes(&session, &coordinator, wallet).await;
    });
    assert_eq!(
        h.artifact(12).unwrap().status,
        ArtifactStatus::Unresolved { unrecorded: false }
    );

    let (session, manager, wallet) = (
        Arc::clone(&h.f.session),
        h.f.session.manager().unwrap(),
        h.f.wallet,
    );
    let (unresolved, network_hold, removal_hold) = h.f.engine.block_on(async move {
        let appdb = session.live().unwrap().appdb;
        (
            pool::holds_unresolved(&session.leases, &manager, &appdb, wallet).await,
            session.holds_shielded_spends().await,
            pool::removal_hold(&session, &manager, &appdb, wallet).await,
        )
    });
    assert!(!unresolved, "holds_unresolved must be false");
    assert!(!network_hold, "in-app network close must not be held");
    assert_eq!(removal_hold, None, "removal_hold must be None");

    h.f.engine
        .block_on(h.f.session.unload_wallet(h.f.wallet))
        .expect("Close Wallet must succeed");
    h.f.engine
        .block_on(h.f.session.load_wallet(h.f.wallet))
        .expect("reloading the wallet before removal");
    let grant =
        h.f.session
            .vault
            .authorize(
                dw_vault::GrantPurpose::Wipe,
                Some(&h.f.wallet.0),
                dw_vault::Credential::Passphrase(PASS),
            )
            .unwrap()
            .id;
    h.f.engine
        .block_on(h.f.session.remove_wallet(h.f.wallet, grant))
        .expect("wallet removal must succeed");
}

#[test]
fn an_unpadded_create_waits_when_nullifier_read_errors_or_is_not_spent() {
    // Immediate fresh two-note create must stay Unknown if nullifiers fail or are unspent.
    let h = Hooked::new();
    let draft = h.shielded_row();
    let (bytes, id) = create_bytes(12, &[12, 13], (DENOMINATION, own_platform()), None);
    let lib = paying(Some(hook_of(&h, h.staged_create(12, &[12, 13], bytes, id))));
    let ev = Evidence::default();
    *ev.identity.lock().unwrap() = (true, 101);
    *ev.nullifiers_fail.lock().unwrap() = true;
    let lease = h.registration_lease(2 * DENOMINATION);
    let name = super::super::registration_flow::b58(&dpp::prelude::Identifier::new(id));
    assert_eq!(
        h.create(draft, &lib, &ev, &lease),
        Ok(ShieldedOutcome::Unknown)
    );
    let st_hash = h.artifact(12).unwrap().st_hash.unwrap();
    assert_eq!(
        h.setting(dw_appdb::dp_registration_proved(&hex::encode(st_hash))),
        None
    );
    assert!(!h.marked_consumed(st_hash));

    // Unspent nullifiers also keep it Unknown while Registered.
    *ev.nullifiers_fail.lock().unwrap() = false;
    *ev.spent.lock().unwrap() = None;
    *ev.unspent_at.lock().unwrap() = 102;
    assert_eq!(h.evidence(draft, &name, &ev), ShieldedOutcome::Unknown);
    assert!(!h.marked_consumed(st_hash));

    // Recovery branch on Unresolved: if the second nullifier read errors, it must return Unknown.
    h.rewrite(12, "status = 'unresolved'");
    *ev.spent.lock().unwrap() = Some(100);
    ev.reads.lock().unwrap().clear();
    *ev.fail_nullifiers_after.lock().unwrap() = Some(1);
    assert_eq!(h.evidence(draft, &name, &ev), ShieldedOutcome::Unknown);
    assert_eq!(
        h.setting(dw_appdb::dp_registration_proved(&hex::encode(st_hash))),
        None
    );
    assert!(!h.marked_consumed(st_hash));

    // Once nullifiers read Spent cleanly, recovery writes "consumed" and returns Registered.
    *ev.fail_nullifiers_after.lock().unwrap() = None;
    assert_eq!(
        h.evidence(draft, &name, &ev),
        ShieldedOutcome::Registered(name)
    );
    assert_eq!(
        h.setting(dw_appdb::dp_registration_proved(&hex::encode(st_hash)))
            .as_deref(),
        Some("consumed")
    );
    assert!(h.marked_consumed(st_hash));
}

#[test]
fn a_create_stays_pending_on_trusted_service_evidence() {
    let h = Hooked::new();
    let (draft, id) = h.dispatched_create(5);
    let st_hash = h.artifact(5).unwrap().st_hash.unwrap();
    let ev = Evidence::default();
    *ev.identity.lock().unwrap() = (true, 101);
    *ev.unverified.lock().unwrap() = true;
    assert_eq!(h.evidence(draft, &id, &ev), ShieldedOutcome::Unknown);
    assert_eq!(
        h.setting(dw_appdb::dp_registration_proved(&hex::encode(st_hash))),
        None
    );
    assert!(h.refunds().is_empty());
}

#[test]
fn a_create_can_use_its_dispatch_anchor_observation() {
    let h = Hooked::new();
    let (draft, id) = h.dispatched_create(5);
    h.rewrite(5, "status = 'unresolved'");
    let ev = Evidence::default();
    *ev.pruned.lock().unwrap() = Some(200);
    *ev.unspent_at.lock().unwrap() = 200;
    assert_eq!(h.evidence(draft, &id, &ev), ShieldedOutcome::Unsent);
    assert_eq!(h.artifact(5).unwrap().status, ArtifactStatus::NotExecuted);
}

/// F12: an unresolved create none of whose nullifiers is spent may still
/// execute while its anchor is recorded, and so does one whose unspent
/// read is below the height its anchor read pruned at (a node behind).
/// Read at or above it, it never executed and never can: its artifact
/// settles `not_executed` (pruned), the library's hold on its notes is
/// acknowledged, and it reads unsent. The prune counts only from a read
/// above the highest that saw the anchor recorded, so a node behind it
/// proves nothing. Mutant: drop either height check.
#[test]
fn an_unresolved_create_whose_anchor_is_pruned_and_nothing_spent_is_unsent() {
    let h = Hooked::new();
    *h.f.session.platform.release_net.lock().unwrap() = Some(Arc::new(Anchors {
        read: Some((vec![[0xa0; 32]], 1)),
        verified: false,
    }));
    let (draft, id) = h.dispatched_create(5);
    h.rewrite(
        5,
        "status = 'unresolved', disposition_kind = 'unresolved', disposition_reason = 'cancelled'",
    );
    let st_hash = h.artifact(5).unwrap().st_hash.unwrap();
    let lib = super::FakeShielded::default();
    lib.held.lock().unwrap().insert(st_hash);
    let ev = Evidence::default();
    *ev.pruned.lock().unwrap() = Some(200);
    *ev.unspent_at.lock().unwrap() = 200;
    assert_eq!(
        h.evidence_with(draft, &id, &ev, &lib),
        ShieldedOutcome::Unknown,
        "never read recorded: no height the prune must be above"
    );
    *ev.pruned.lock().unwrap() = None;
    *ev.recorded_at.lock().unwrap() = 120;
    assert_eq!(
        h.evidence_with(draft, &id, &ev, &lib),
        ShieldedOutcome::Unknown,
        "anchor recorded"
    );
    *ev.pruned.lock().unwrap() = Some(110);
    assert_eq!(
        h.evidence_with(draft, &id, &ev, &lib),
        ShieldedOutcome::Unknown,
        "a node behind the read that saw it recorded"
    );
    *ev.pruned.lock().unwrap() = Some(200);
    *ev.unspent_at.lock().unwrap() = 150;
    assert_eq!(
        h.evidence_with(draft, &id, &ev, &lib),
        ShieldedOutcome::Unknown,
        "unspent read below the prune"
    );
    assert!(lib.acks.lock().unwrap().is_empty());
    assert_eq!(
        h.artifact(5).unwrap().status,
        ArtifactStatus::Unresolved { unrecorded: false }
    );
    ev.reads.lock().unwrap().clear();
    *ev.unspent_at.lock().unwrap() = 200;
    assert_eq!(
        h.evidence_with(draft, &id, &ev, &lib),
        ShieldedOutcome::Unsent
    );
    assert_eq!(
        ev.reads.lock().unwrap()[..],
        ["spent", "identity", "anchor", "spent"],
        "the prune first, then the nullifiers at or above it"
    );
    let artifact = h.artifact(5).unwrap();
    assert_eq!(
        (artifact.status, artifact.acked),
        (ArtifactStatus::NotExecuted, true)
    );
    assert_eq!(
        h.setting(dw_appdb::dp_registration_proved(&hex::encode(st_hash)))
            .as_deref(),
        Some("pruned")
    );
    assert_eq!(lib.acks.lock().unwrap()[..], [st_hash]);
    assert!(lib.held.lock().unwrap().is_empty(), "its notes are free");
    assert_eq!(
        h.evidence_with(draft, &id, &ev, &lib),
        ShieldedOutcome::Unsent
    );
    assert_eq!(lib.acks.lock().unwrap().len(), 1, "settled: not read again");
    assert!(h.refunds().is_empty());
}

/// F12: the same notes signed again name the same identity. The create
/// that may still execute answers, not the earlier one that never did, and
/// its anchor's prune counts only above a read that saw its own anchor
/// recorded: the earlier create's height proves nothing of it.
#[test]
fn a_create_signed_again_over_the_same_notes_answers_for_its_identity() {
    let h = Hooked::new();
    *h.f.session.platform.release_net.lock().unwrap() = Some(Arc::new(Anchors {
        read: Some((vec![[0xa0; 32]], 1)),
        verified: false,
    }));
    let (draft, id) = h.dispatched_create(5);
    let _ = h.dispatched_create(6);
    let identity = super::super::registration_flow::parse_identity(&id).unwrap();
    let unresolved =
        "status = 'unresolved', disposition_kind = 'unresolved', disposition_reason = 'cancelled'";
    h.rewrite(5, unresolved);
    let lib = super::FakeShielded::default();
    let ev = Evidence::default();
    *ev.recorded_at.lock().unwrap() = 100;
    assert_eq!(
        h.evidence_with(draft, &id, &ev, &lib),
        ShieldedOutcome::Unknown,
        "the earlier create's anchor read recorded at 100"
    );
    h.rewrite(5, "status = 'not_executed'");
    h.rewrite(
        6,
        &format!(
            "{unresolved}, identity_id = X'{}'",
            hex::encode(identity.to_buffer())
        ),
    );
    let st_hash = h.artifact(6).unwrap().st_hash.unwrap();
    lib.held.lock().unwrap().insert(st_hash);
    *ev.pruned.lock().unwrap() = Some(200);
    *ev.unspent_at.lock().unwrap() = 200;
    assert_eq!(
        h.evidence_with(draft, &id, &ev, &lib),
        ShieldedOutcome::Unknown,
        "the later create's anchor never read recorded; the earlier one's height is not its"
    );
    *ev.pruned.lock().unwrap() = None;
    *ev.recorded_at.lock().unwrap() = 150;
    assert_eq!(
        h.evidence_with(draft, &id, &ev, &lib),
        ShieldedOutcome::Unknown
    );
    *ev.pruned.lock().unwrap() = Some(200);
    assert_eq!(
        h.evidence_with(draft, &id, &ev, &lib),
        ShieldedOutcome::Unsent
    );
    assert_eq!(h.artifact(6).unwrap().status, ArtifactStatus::NotExecuted);
    assert_eq!(lib.acks.lock().unwrap()[..], [st_hash]);
}

/// F12: a create the hook named and then refused (its artifact could not
/// be written) clears its name and fails retryable, unsent: it is not
/// signed again at once, in a loop.
#[test]
fn a_create_refused_after_its_naming_is_unsent_not_signed_again() {
    let h = Hooked::new();
    let draft = h.shielded_row();
    let (bytes, id) = create_bytes(10, &[10], (DENOMINATION, own_platform()), None);
    let payload = h.staged_create(10, &[10], bytes, id);
    let (s, wallet) = (Arc::clone(&h.f.session), h.f.wallet);
    let earlier = dw_appdb::dispatch::NewShieldedArtifact {
        source_account: 0,
        activity: payload.activity_id,
        origin: dw_appdb::dispatch::ArtifactOrigin::Dispatched,
        st_hash: Some([0x33; 32]),
        kind: Some(ArtifactKind::Transfer),
        anchor: Some([0xa0; 32]),
        identity_id: None,
        selected: vec![[0x93; 32]],
        published: vec![[0x93; 32], [0xee; 32]],
    };
    let wrote = (h.f.engine)
        .block_on(async move { s.leases.record_shielded_artifact(wallet, earlier).await });
    assert_eq!(wrote, Ok(true));
    let lib = paying(Some(hook_of(&h, payload)));
    let ev = Evidence::default();
    let lease = h.registration_lease(2 * DENOMINATION);
    assert_eq!(
        h.create(draft, &lib, &ev, &lease),
        Ok(ShieldedOutcome::Unsent)
    );
    assert!(lib.spent.lock().unwrap().is_empty());
}

/// F12: a create that succeeds is resolved unattributable by the library
/// (its success marks the notes spent with no action read), which the pass
/// `sync_now` runs settles `executed` with no proof before the identity is
/// read. The proved identity still records the engine's proof (upstream
/// keeps the notes until its own scan reads them spent). A proof that cannot be written leaves the row on evidence, not
/// registered; the next pass records it. Mutants: prove only in-flight
/// artifacts; register without the proof.
#[test]
fn a_create_settled_executed_before_its_proof_is_still_proved() {
    let h = Hooked::new();
    let draft = h.shielded_row();
    let (bytes, id) = create_bytes(7, &[7], (DENOMINATION, own_platform()), None);
    let payload = h.staged_create(7, &[7], bytes, id);
    let lib = paying(Some(hook_of(&h, payload)));
    *lib.on_sync.lock().unwrap() = Some(Box::new(h.rewriter(
        7,
        "status = 'executed', disposition_kind = 'unresolved', disposition_reason = 'unattributable'",
    )));
    let ev = Evidence::default();
    *ev.identity.lock().unwrap() = (true, 3);
    (h.f.session.platform.registration_faults.lock().unwrap()).proof_write = true;
    let lease = h.registration_lease(2 * DENOMINATION);
    assert_eq!(
        h.create(draft, &lib, &ev, &lease),
        Ok(ShieldedOutcome::Unknown),
        "no proof written, so not registered"
    );
    let st_hash = h.artifact(7).unwrap().st_hash.unwrap();
    let proved = || h.setting(dw_appdb::dp_registration_proved(&hex::encode(st_hash)));
    assert_eq!(proved(), None);
    assert_eq!(h.artifact(7).unwrap().status, ArtifactStatus::Executed);

    (h.f.session.platform.registration_faults.lock().unwrap()).proof_write = false;
    *ev.spent.lock().unwrap() = Some(3);
    let name = super::super::registration_flow::b58(&dpp::prelude::Identifier::new(id));
    assert_eq!(
        h.evidence(draft, &name, &ev),
        ShieldedOutcome::Registered(name.clone())
    );
    assert_eq!(proved().as_deref(), Some("executed"));
    let artifact = h.artifact(7).unwrap();
    assert_eq!(
        (artifact.status, artifact.acked),
        (ArtifactStatus::Executed, false)
    );
}

/// F17: a pass in flight when a create starts may find a note; the create
/// reads its notes and their rest only once no pass runs, so a note just
/// found makes it wait instead of paying from that note. Mutant: hold the
/// passes after the readiness read.
#[test]
fn a_create_reads_its_notes_only_once_no_pass_runs() {
    let h = Hooked::new();
    let draft = h.shielded_row();
    let (bytes, id) = create_bytes(9, &[9], (DENOMINATION, own_platform()), None);
    let payload = h.staged_create(9, &[9], bytes, id);
    let lib = Arc::new(paying(Some(hook_of(&h, payload))));
    let lease = h.registration_lease(2 * DENOMINATION);
    let (s, wallet) = (Arc::clone(&h.f.session), h.f.wallet);
    let pass = h.f.engine.block_on(s.platform.shielded_spends.read());
    let create = {
        let (s, lib) = (Arc::clone(&s), Arc::clone(&lib));
        let ask = ShieldedAsk {
            named_by: NAMED_BY,
            draft,
            owner: 0,
            index: 0,
            denomination: DENOMINATION,
            fallback: own_platform().to_bech32m_string(dashcore::Network::Testnet),
            identity: None,
        };
        s.rt.clone().spawn(async move {
            let ev = Evidence::default();
            let version = dpp::version::PlatformVersion::latest();
            super::super::registration_shielded::fund(
                &s,
                wallet,
                (&*lib, &ev, version),
                ask,
                Some(&lease),
            )
            .await
        })
    };
    wait_until(
        || pool::wallet_lock(&s, wallet).try_lock().is_err(),
        "the create holds the shielded lock",
    );
    std::thread::sleep(Duration::from_millis(300));
    // The pass finds a larger note, just now.
    *lib.notes_now.lock().unwrap() =
        Some(vec![note(1, 2 * DENOMINATION), note(2, 3 * DENOMINATION)]);
    drop(pass);
    let outcome =
        h.f.engine
            .block_on(async { tokio::time::timeout(Duration::from_secs(60), create).await });
    let outcome = outcome.unwrap().unwrap().unwrap();
    assert!(
        matches!(
            outcome,
            ShieldedOutcome::NotReady(crate::platform::ShieldedCheck::Rested, Some(_))
        ),
        "{outcome:?}"
    );
    assert!(lib.spent.lock().unwrap().is_empty(), "nothing signed");
    assert_eq!(h.row_funding(draft), shielded_funding(None));
}

/// F11: a stop between a create's artifact and its dispatch record leaves
/// the library's stored create, which a pass may re-send: the re-send is
/// admitted only once the dispatch is recorded, so a send never goes out
/// without it; one whose record cannot be written is refused. Mutant:
/// admit a create without its record.
#[test]
fn a_create_resent_by_a_pass_records_its_dispatch_first() {
    let h = Hooked::new();
    h.lease();
    let (_, name) = h.dispatched_create(11);
    let st_hash = h.artifact(11).unwrap().st_hash.unwrap();
    let key = dw_appdb::dp_registration_dispatched(&name);
    let unrecord = || {
        let (scope, key) = (dw_appdb::local_scope(&h.f.wallet.to_string()), key.clone());
        (h.f.engine)
            .block_on((h.f.session).appdb_op(move |db| db.set_setting_durable(&scope, &key, None)))
            .unwrap();
    };
    unrecord();
    assert_eq!(h.setting(key.clone()), None, "stopped before the record");

    (h.f.session.platform.registration_faults.lock().unwrap()).dispatch_record = true;
    let refused = h.admit(SHIELDED_ACCOUNT, 11, st_hash).unwrap_err();
    assert!(refused.contains("dispatch was not recorded"), "{refused}");
    assert_eq!(h.setting(key.clone()), None);

    (h.f.session.platform.registration_faults.lock().unwrap()).dispatch_record = false;
    assert_eq!(h.admit(SHIELDED_ACCOUNT, 11, st_hash), Ok(()));
    assert!(h.setting(key).is_some());
}

// ---- #444 D1: the signed bytes carry the anchor and the nullifiers ----

/// Each family the engine sends is accepted when its signed bytes decode
/// to the anchor and the nullifiers the library hands the hook: a transfer,
/// a withdrawal (a contact payout's family too) and an identity top-up. (An
/// unshield's acceptance is `unshield_hook_arms_its_record_after_the_artifact`,
/// an identity create's `a_create_is_named_in_its_row_before_its_artifact`:
/// the hook accepts only the create the engine started.)
#[test]
fn each_family_whose_bytes_match_is_accepted() {
    let h = Hooked::new();
    let kinds = [
        ShieldedDispatchKind::Transfer,
        ShieldedDispatchKind::Withdraw,
        ShieldedDispatchKind::IdentityTopUp {
            identity_id: [0x41; 32],
        },
    ];
    for (i, kind) in kinds.into_iter().enumerate() {
        let n = 1 + i as u8;
        let payload = h.staged_as(n, &[u64::from(n)], kind);
        assert!(pool_bundle_matches(&payload), "case {n}");
        assert_eq!(h.dispatch(payload), Ok(()), "case {n}");
        assert_eq!(h.artifact(n).unwrap().st_hash, Some(h.st_hash(n)));
    }
}

fn pool_bundle_matches(payload: &ShieldedDispatchPayload) -> bool {
    super::super::shielded_release::bundle_matches(payload)
}

/// Bytes whose bundle is another anchor, other nullifiers (another order
/// included), another family, or that do not decode, are refused before
/// anything is written.
#[test]
fn bytes_whose_bundle_differs_are_refused() {
    let h = Hooked::new();
    h.hold_notes(&[1, 2]);
    h.store_unsent(1, &[1, 2]);
    type Tamper = (&'static str, fn(&mut ShieldedDispatchPayload));
    let cases: [Tamper; 5] = [
        ("anchor", |p| p.anchor = [0xa9; 32]),
        ("nullifiers", |p| p.published_nullifiers[1] = [0x99; 32]),
        ("order", |p| p.published_nullifiers.reverse()),
        ("family", |p| p.kind = ShieldedDispatchKind::Withdraw),
        ("bytes", |p| {
            p.st_bytes = b"not a transition".to_vec();
            p.st_hash = Sha256::digest(&p.st_bytes).into();
        }),
    ];
    for (case, change) in cases {
        let mut payload = h.payload(1, &[1, 2]);
        change(&mut payload);
        let refused = h.dispatch(payload).unwrap_err();
        assert!(refused.contains("bundle"), "{case}: {refused}");
        assert_eq!(h.artifact(1), None, "{case}");
    }
    assert_eq!(h.dispatch(h.payload(1, &[1, 2])), Ok(()));
}

/// #1716: the hook marks a spend started before anything else and removes
/// the mark once its artifact is written, before `Ok`. A refusal before the
/// artifact removes the mark and the staged details again. A mark a stop
/// left after the artifact is removed before a re-send is admitted.
#[test]
fn the_start_mark_stands_only_until_the_artifact_is_written() {
    let h = Hooked::new();
    let payload = h.staged(1, &[1]);
    let mark = format!("shielded_dispatch_started/{}", hex::encode(payload.st_hash));
    let details = pool::dispatch_activity_key(payload.st_hash);
    let (coordinator, subwallet) = (Arc::clone(&h.coordinator), h.subwallet());
    h.f.engine.block_on(async move {
        (coordinator.store().write().await)
            .save_activity(
                subwallet,
                &ShieldedActivityEntry {
                    id: [1; 32],
                    kind: ShieldedActivityKind::Sent,
                    direction: ShieldedDirection::Out,
                    amount: 123,
                    fee: Some(7),
                    counterparty: None,
                    memo: None,
                    block_height: None,
                    status: ShieldedActivityStatus::Pending,
                    created_at_ms: 0,
                    min_note_position: None,
                    note_cmxs: Vec::new(),
                    spent_nullifiers: nullifiers(&[1]),
                },
            )
            .unwrap();
    });

    let mut padded = payload.clone();
    padded.selected_notes.push(DispatchedNote {
        nullifier: PADDING,
        cmx: [0; 32],
        value: 0,
        position: 99,
    });
    assert!(h.dispatch(padded).is_err());
    assert_eq!(h.artifact(1), None);
    assert_eq!(h.setting(mark.clone()), None, "a refusal removes the mark");
    assert_eq!(h.setting(details.clone()), None, "and the staged details");

    assert_eq!(h.dispatch(payload.clone()), Ok(()));
    assert!(h.artifact(1).is_some());
    assert_eq!(
        h.setting(mark.clone()),
        None,
        "gone before the spend may leave"
    );
    assert!(h.setting(details).is_some());

    h.lease();
    assert_eq!(h.admit(SHIELDED_ACCOUNT, 1, payload.st_hash), Ok(()));
    let set = |value: Option<&'static str>| {
        let (scope, key) = (dw_appdb::local_scope(&h.f.wallet.to_string()), mark.clone());
        (h.f.engine)
            .block_on((h.f.session).appdb_op(move |db| db.set_setting_durable(&scope, &key, value)))
            .unwrap();
    };
    set(Some("1"));
    assert_eq!(h.admit(SHIELDED_ACCOUNT, 1, payload.st_hash), Ok(()));
    assert_eq!(h.setting(mark), None, "gone before the re-send");
}

#[test]
fn a_collected_tip_is_a_receipt_in_main_history() {
    let mut h = Hooked::new();
    h.account = platform_wallet::SHIELDED_IDENTITY_ACCOUNT_BASE;
    h.lease();
    let wallet = h.f.wallet;
    let account = h.account;
    let payload = h.staged(1, &[1]);
    let details = pool::dispatch_activity_key(payload.st_hash);
    let from = h.subwallet();
    let main = SubwalletId::new(wallet.0, SHIELDED_ACCOUNT);
    let coordinator = &h.coordinator;
    let session = &h.f.session;
    let receipt = note(2, NOTE - 7);
    let mut outgoing = ShieldedActivityEntry {
        id: [1; 32],
        fee: Some(7),
        spent_nullifiers: nullifiers(&[1]),
        note_cmxs: vec![receipt.cmx],
        created_at_ms: 123,
        ..super::entry(
            ShieldedActivityKind::Sent,
            receipt.value,
            ShieldedActivityStatus::Pending,
        )
    };
    h.f.engine.block_on(async {
        coordinator
            .store()
            .write()
            .await
            .save_activity(from, &outgoing)
            .unwrap();
    });
    assert_eq!(h.dispatch(payload), Ok(()));
    assert!(h.setting(details).is_some());
    h.f.engine.block_on(async {
        let mut store = coordinator.store().write().await;
        store.clear_redrive(from, &outgoing.id).unwrap();
        store
            .clear_pending(from, &outgoing.spent_nullifiers[0])
            .unwrap();
        drop(store);
        assert!(pool::journal_pending(session, wallet).await.unwrap());
        // The library let go of it: the journal alone still holds a second
        // payment to a username.
        let refused = pool::send(
            session,
            wallet,
            &super::FakeShielded::default(),
            (&super::payee_text(), 1),
            None,
            "",
            crate::platform::ShieldedSendOptions {
                confirm_unrecorded: true,
                tip: Some(super::username_payee()),
                invoice: None,
                accept_earlier: Vec::new(),
            },
        )
        .await;
        assert_eq!(super::code(refused), "shielded.tip_pending");
        let holds = session
            .leases
            .shielded_dispatch_holds(wallet)
            .await
            .unwrap();
        assert!(holds[&account].contains(&outgoing.spent_nullifiers[0]));
        assert!(!holds.contains_key(&SHIELDED_ACCOUNT));
        outgoing.status = ShieldedActivityStatus::Confirmed;
        outgoing.block_height = Some(101);
        let mut store = coordinator.store().write().await;
        store.save_activity(from, &outgoing).unwrap();
        store.save_note(main, &receipt).unwrap();
        store
            .save_activity(
                main,
                &ShieldedActivityEntry {
                    id: [2; 32],
                    direction: ShieldedDirection::In,
                    note_cmxs: vec![receipt.cmx],
                    ..super::entry(
                        ShieldedActivityKind::Received,
                        receipt.value,
                        ShieldedActivityStatus::Confirmed,
                    )
                },
            )
            .unwrap();
        drop(store);
        pool::settle_outcomes(session, coordinator, wallet).await;
        assert!(!pool::journal_pending(session, wallet).await.unwrap());
    });
    assert_eq!(h.artifact(1).unwrap().status, ArtifactStatus::Executed);
}

/// A send to a username keeps who it paid with its activity, sealed, and the
/// history names them; a send to an address alone names no one.
#[test]
fn a_send_to_a_username_is_named_in_history() {
    let h = Hooked::new();
    h.lease();
    let (session, wallet) = (&h.f.session, h.f.wallet);
    let payee = super::username_payee();
    let slot = pool::PayeeSlot::set(session, wallet, payee.clone());
    assert_eq!(h.dispatch(h.staged(1, &[1])), Ok(()));
    drop(slot);
    assert_eq!(h.dispatch(h.staged(2, &[2])), Ok(()));
    let key = format!("shielded_payee/{}", hex::encode([1u8; 32]));
    let prefix = key.clone();
    let stored = (h.f.engine)
        .block_on(session.appdb_op(move |db| {
            let marks = db.settings_with_prefix(&format!("shield-dispatch:{wallet}"), &prefix)?;
            assert_eq!(
                db.setting(&dw_appdb::local_scope(&wallet.to_string()), &prefix)?,
                None
            );
            Ok(marks)
        }))
        .unwrap();
    assert_eq!(stored.len(), 1);
    let stored = &stored[0].1;
    assert!(!stored.contains("alice") && !stored.contains(&payee.identity));
    let row = |n: u8| {
        let entry = ShieldedActivityEntry {
            id: [n; 32],
            ..super::entry(
                ShieldedActivityKind::Sent,
                NOTE,
                ShieldedActivityStatus::Confirmed,
            )
        };
        pool::activity(entry, dashcore::Network::Regtest)
    };
    let mut rows = vec![row(1), row(2)];
    h.f.engine
        .block_on(pool::name_sends(session, wallet, &mut rows));
    assert_eq!(rows[0].contact, Some(payee.clone().counterparty()));
    assert_eq!(rows[1].contact, None);

    // As versions up to 1.0.2 kept it.
    let kept = stored.clone();
    (h.f.engine)
        .block_on(session.appdb_op(move |db| {
            db.set_setting_durable(&format!("shield-dispatch:{wallet}"), &key, None)?;
            let own = dw_appdb::local_scope(&wallet.to_string());
            db.set_setting_durable(&own, &key, Some(&kept))
        }))
        .unwrap();
    let mut rows = vec![row(1)];
    h.f.engine
        .block_on(pool::name_sends(session, wallet, &mut rows));
    assert_eq!(rows[0].contact, Some(payee.counterparty()));

    let vault = session.vault();
    vault.lock();
    assert!((h.f.engine.block_on(pool::kept_payees(session, wallet))).is_err());
    vault
        .unlock(PASS, dw_vault::UnlockScope::MixingOnly)
        .unwrap();
    let mut rows = vec![row(1)];
    h.f.engine
        .block_on(pool::name_sends(session, wallet, &mut rows));
    assert_eq!(rows[0].contact, None, "private while only mixing is open");
}

#[test]
fn a_tip_spend_only_redrives_from_its_own_account() {
    let mut h = Hooked::new();
    h.account = platform_wallet::SHIELDED_IDENTITY_ACCOUNT_BASE;
    h.lease();
    assert_eq!(h.dispatch(h.staged(1, &[1])), Ok(()));
    assert_eq!(h.artifact(1).unwrap().source_account, h.account);
    assert_eq!(h.admit(h.account, 1, h.st_hash(1)), Ok(()));
    assert!(h.admit(SHIELDED_ACCOUNT, 1, h.st_hash(1)).is_err());
    assert!(h.admit(h.account + 1, 1, h.st_hash(1)).is_err());
    assert_eq!(
        h.dispatch(h.staged_as(2, &[2], ShieldedDispatchKind::Withdraw)),
        Ok(())
    );
    assert_eq!(h.artifact(2).unwrap().source_account, h.account);
    let top_up = ShieldedDispatchKind::IdentityTopUp {
        identity_id: [0x41; 32],
    };
    assert!(h.dispatch(h.staged_as(3, &[3], top_up)).is_err());
}

/// A tip account's spend the library holds without a record, and its rows,
/// read as account 0's do: the hold is held (`held_spends`, so a failed
/// tip transition stays pending), its rows are known before a spend
/// (`activity_ids`, so a move never takes an earlier tip row for its own),
/// a registration from Shielded waits and the close refuses; once the
/// library releases the notes, as for account 0's, both go on.
#[test]
fn a_tip_accounts_hold_and_rows_read_as_account_0s() {
    let mut h = Hooked::new();
    pool::force_keyset_spends(&h.f.session, true);
    super::add_identity(&h.f, h.f.wallet, 0);
    assert!(
        bound_address(&h.f.engine, &h.f.session, h.f.wallet)
            .0
            .is_bound()
    );
    h.account = platform_wallet::SHIELDED_IDENTITY_ACCOUNT_BASE;
    h.hold_notes(&[1, 2]);
    let (coordinator, tip, wallet) = (Arc::clone(&h.coordinator), h.subwallet(), h.f.wallet);
    let held = note(1, NOTE).nullifier;
    let row = ShieldedActivityEntry {
        id: [9; 32],
        ..super::entry(
            ShieldedActivityKind::Received,
            NOTE,
            ShieldedActivityStatus::Confirmed,
        )
    };
    let main = SubwalletId::new(wallet.0, SHIELDED_ACCOUNT);
    h.f.engine.block_on(async {
        let mut store = coordinator.store().write().await;
        store.set_last_synced_note_index(main, 3).unwrap();
        store.set_last_synced_note_index(tip, 3).unwrap();
        assert!(store.mark_pending(tip, &held).unwrap());
        (store.set_pending_spend(tip, &held, [0xa0; 32], [7; 32], None)).unwrap();
        store.save_activity(tip, &row).unwrap();
    });
    let read = || {
        let (s, manager) = (Arc::clone(&h.f.session), h.f.session.manager().unwrap());
        h.f.engine.block_on(async move {
            let lib = pool::PwShielded::open(&s, wallet).await.unwrap();
            let mut facts = super::super::registration::ShieldedFacts::default();
            pool::registration_facts(&s, wallet, &lib, &mut facts)
                .await
                .unwrap();
            (
                lib.held_spends().await.unwrap().contains(&[7; 32]),
                lib.activity_ids().await.unwrap().contains(&[9; 32]),
                facts.unsettled,
                pool::holds_stored_spends(&manager, wallet).await,
            )
        })
    };
    assert_eq!(
        read(),
        (true, true, true, true),
        "held, known, waits, refuses"
    );
    h.f.engine.block_on(async {
        let mut store = coordinator.store().write().await;
        store.clear_pending(tip, &held).unwrap();
    });
    assert_eq!(read(), (false, true, false, false), "released");
}

/// The fundraising count is what account 0's viewing key shows: a tip
/// account's notes, whose key is another one, are not in it.
#[test]
fn the_fundraising_count_leaves_out_a_tip_accounts_notes() {
    let mut h = Hooked::new();
    super::add_identity(&h.f, h.f.wallet, 0);
    assert!(
        bound_address(&h.f.engine, &h.f.session, h.f.wallet)
            .0
            .is_bound()
    );
    h.hold_notes(&[3]);
    let main = h.subwallet();
    h.account = platform_wallet::SHIELDED_IDENTITY_ACCOUNT_BASE;
    h.hold_notes(&[1, 2]);
    let (coordinator, tip, wallet) = (Arc::clone(&h.coordinator), h.subwallet(), h.f.wallet);
    let session = Arc::clone(&h.f.session);
    let (all, counted) = h.f.engine.block_on(async move {
        {
            let mut store = coordinator.store().write().await;
            store.set_last_synced_note_index(main, 4).unwrap();
            store.set_last_synced_note_index(tip, 4).unwrap();
        }
        let lib = pool::PwShielded::open(&session, wallet).await.unwrap();
        (
            lib.all_notes().await.unwrap().len(),
            super::super::shielded_fundraising::received_notes(&lib)
                .await
                .unwrap(),
        )
    });
    assert_eq!((all, counted), (3, Some(1)));
}

/// #2688: a move to the Dash wallet made for a gift card payment.
mod purchase_links {
    use super::super::super::incoming::{
        PurchaseIntent, PurchaseMove, PurchaseSlot, named_by_records, note_purchase,
    };
    use super::*;
    use crate::kill9;

    const PAYMENT: u64 = 12_345_678;

    fn purchase(provider: &str, order: &str) -> PurchaseIntent {
        PurchaseIntent {
            provider: provider.into(),
            order: order.into(),
            duffs: PAYMENT,
        }
    }

    impl Hooked {
        /// The library hands the hook withdrawal `n`, made for `purchase`.
        fn withdraw_for(&self, n: u8, purchase: Option<PurchaseIntent>) -> Result<(), String> {
            let position = u64::from(n);
            let payload = self.staged_as(n, &[position], ShieldedDispatchKind::Withdraw);
            let _slot = purchase.map(|p| {
                let pays = (&core_address(n), NOTE);
                PurchaseSlot::set(&self.f.session, self.f.wallet, &p.into(), pays).unwrap()
            });
            self.dispatch(payload)
        }
    }

    fn moves(f: &topup_tests::Fixture, provider: &str, order: &str) -> Vec<PurchaseMove> {
        moves_of(&f.engine, &f.session, f.wallet, provider, order)
    }

    fn moves_of(
        engine: &crate::Engine,
        session: &Arc<NetworkSession>,
        wallet: crate::WalletId,
        provider: &str,
        order: &str,
    ) -> Vec<PurchaseMove> {
        let dashpay = session.dashpay(wallet);
        (engine.block_on(dashpay.purchase_moves(provider.into(), order.into()))).unwrap()
    }

    const ROW: &str = "purchase_move";
    const CHILD: &str =
        "platform::shielded_tests::dispatch_tests::purchase_links::purchase_move_child";

    /// Run by [`a_killed_app_finds_the_move_of_an_order_and_of_no_other`] in
    /// a child process: a move for an order and a plain withdrawal may each
    /// have been sent, and their results are not known.
    #[test]
    #[ignore = "a child process of the H-03 kill -9 harness"]
    fn purchase_move_child() {
        let Some(child) = kill9::child(ROW) else {
            return;
        };
        let f = topup_tests::fixture_in(kill9::scratch(&child), true, options());
        let h = Hooked::over(f);
        assert_eq!(h.withdraw_for(1, Some(purchase("piggy", "7"))), Ok(()));
        assert_eq!(h.withdraw_for(2, None), Ok(()));
        assert_eq!(moves(&h.f, "piggy", "7").len(), 1);
        let folder = h.f.dir.path().file_name().unwrap().to_str().unwrap();
        kill9::reached(&child, folder);
    }

    /// The app is killed once the move may have been sent: the relaunch finds
    /// it by its order alone. The library's row was never kept here: the link
    /// is enough.
    #[test]
    fn a_killed_app_finds_the_move_of_an_order_and_of_no_other() {
        let before = crate::coins::now_secs();
        let (dir, folder) = kill9::killed_at(CHILD, ROW, "sent");
        let made_in = before..=crate::coins::now_secs();
        let (engine, session) = kill9::engine_at(&dir.path().join(folder), PASS, false);
        let wallet = session.wallet_infos().unwrap()[0].wallet_id;
        let read = |provider, order| moves_of(&engine, &session, wallet, provider, order);
        let [made] = &read("piggy", "7")[..] else {
            panic!("one move")
        };
        let want = PurchaseMove {
            id: hex::encode([1; 32]),
            address: core_address(1).to_string(),
            at: made.at,
            duffs: PAYMENT,
            brings: NOTE / 1000 - 190,
            arriving: true,
            maybe_paid: false,
        };
        assert_eq!(*made, want);
        assert!(made_in.contains(&made.at), "{} not in {made_in:?}", made.at);
        assert!(read("ctx", "7").is_empty(), "another seller's");
        assert!(read("piggy", "8").is_empty(), "of the same amount");
        let scope = dw_appdb::local_scope(&wallet.to_string());
        let links = engine
            .block_on(
                session.appdb_op(move |db| db.settings_with_prefix(&scope, "shielded-purchase:")),
            )
            .unwrap();
        assert_eq!(links.len(), 1, "a plain withdrawal has no link");
        assert!(!links[0].1.contains("piggy"), "{}", links[0].1);
    }

    /// A kept row that names no address is no row: the move is followed by its
    /// link, and with that damaged too it stops its payment.
    #[test]
    fn a_damaged_row_gives_way_to_the_link() {
        use platform_wallet::wallet::shielded::{
            ShieldedActivityEntry, ShieldedActivityKind, ShieldedActivityStatus, ShieldedDirection,
        };
        let h = Hooked::new();
        assert_eq!(h.withdraw_for(1, Some(purchase("piggy", "7"))), Ok(()));
        let row = |counterparty: Vec<u8>| {
            let row = ShieldedActivityEntry {
                id: [1; 32],
                kind: ShieldedActivityKind::Withdrawal,
                direction: ShieldedDirection::Out,
                amount: NOTE,
                fee: Some(1),
                counterparty: Some(counterparty),
                memo: None,
                block_height: None,
                status: ShieldedActivityStatus::Confirmed,
                created_at_ms: crate::events::unix_now() * 1_000,
                min_note_position: None,
                note_cmxs: Vec::new(),
                spent_nullifiers: vec![[1; 32]],
            };
            let (session, wallet) = (&h.f.session, h.f.wallet);
            let appdb = &session.live().unwrap().appdb;
            crate::platform::shielded_kept::write(appdb, session.vault(), wallet, &[row]).unwrap();
        };
        let dashpay = h.f.session.dashpay(h.f.wallet);
        let read = || (h.f.engine).block_on(dashpay.purchase_moves("piggy".into(), "7".into()));
        let address =
            |read: Vec<PurchaseMove>| read.into_iter().map(|m| m.address).collect::<Vec<_>>();
        let to = core_address(1);
        row(to.script_pubkey().to_bytes());
        assert_eq!(address(read().unwrap()), [to.to_string()]);
        row(vec![0x6a]);
        assert_eq!(address(read().unwrap()), [to.to_string()], "by its link");

        let path = h.f.session.data_dir().join(dw_appdb::APP_DB_FILE);
        let db = rusqlite::Connection::open(path).unwrap();
        let script = hex::encode(to.script_pubkey().as_bytes());
        let sql = format!(
            "UPDATE settings_kv SET value = replace(value, '{script}', '6a') \
             WHERE key LIKE 'shielded-purchase:%'"
        );
        assert_eq!(db.execute(&sql, []).unwrap(), 1);
        let refused = read().unwrap_err();
        assert!(refused.to_string().contains("unreadable"), "{refused}");
        row(to.script_pubkey().to_bytes());
        assert_eq!(address(read().unwrap()), [to.to_string()], "by its row");
    }

    /// With its row damaged, a move's payout is the wallet's own by the link
    /// while the journal says its spend may still pay, whatever of the row
    /// reads, and unless the row says it failed.
    #[test]
    fn a_damaged_row_names_its_payout_while_the_spend_may_pay() {
        let h = Hooked::new();
        assert_eq!(h.withdraw_for(1, Some(purchase("piggy", "7"))), Ok(()));
        let (session, wallet) = (&h.f.session, h.f.wallet);
        let scope = dw_appdb::local_scope(&wallet.to_string());
        let key = format!("shielded.history_row.{}", hex::encode([1; 32]));
        let row = |value: Option<&str>| {
            let appdb = &session.live().unwrap().appdb;
            appdb.set_setting_durable(&scope, &key, value).unwrap();
        };
        let named = || {
            let own = crate::platform::shielded_kept::own_payouts(session, wallet);
            (h.f.engine.block_on(own).into_iter())
                .map(|(a, _)| (a.script, a.duffs, a.at))
                .collect::<Vec<_>>()
        };
        let by_link = [(core_address(1).script_pubkey(), NOTE / 1_000, None)];
        let pending = format!(r#"{{"kind":5,"amount":{NOTE},"status":0,"counterparty":"6a"}}"#);
        let failed = pending.replace(r#""status":0"#, r#""status":2"#);
        let no_amount = |row: &str| row.replace(&format!("{NOTE}"), "null");
        for damaged in [&*pending, "{}", ""] {
            row(Some(damaged));
            assert_eq!(named(), by_link, "{damaged}");
        }
        for failed in [&failed, &no_amount(&failed)] {
            row(Some(failed));
            assert_eq!(named(), [], "it failed: {failed}");
        }
        row(Some(&pending));
        h.rewrite(1, "status = 'not_executed'");
        assert_eq!(named(), [], "it never went");
        h.rewrite(1, "status = 'executed'");
        assert_eq!(named(), by_link, "it was paid");
        row(None);
        assert_eq!(named(), [], "no row at all");
        row(Some(&pending));
        h.f.engine.block_on(session.leases.close_journal());
        assert_eq!(named(), [], "the journal can't be read");
        let confirmed = pending.replace(r#""status":0"#, r#""status":1"#);
        row(Some(&no_amount(&confirmed)));
        assert_eq!(named(), by_link, "its row says that it went");
    }

    /// A link that does not read fails the read of its own order, unless its
    /// withdrawal never went, and of no other.
    #[test]
    fn a_damaged_link_fails_its_own_order_alone() {
        let h = Hooked::new();
        assert_eq!(h.withdraw_for(1, Some(purchase("piggy", "7"))), Ok(()));
        assert_eq!(h.withdraw_for(2, Some(purchase("piggy", "8"))), Ok(()));
        let read = |order: &str| {
            let dashpay = h.f.session.dashpay(h.f.wallet);
            (h.f.engine).block_on(dashpay.purchase_moves("piggy".into(), order.into()))
        };
        let path = h.f.session.data_dir().join(dw_appdb::APP_DB_FILE);
        let db = rusqlite::Connection::open(path).unwrap();
        let id = hex::encode([1; 32]);
        let damage = |set: &str| {
            let sql =
                format!("UPDATE settings_kv SET {set} WHERE key LIKE 'shielded-purchase:%:{id}'");
            assert_eq!(db.execute(&sql, []).unwrap(), 1, "{set}");
        };
        let whole: String = db
            .query_row(
                &format!("SELECT value FROM settings_kv WHERE key LIKE 'shielded-purchase:%:{id}'"),
                [],
                |r| r.get(0),
            )
            .unwrap();
        for set in [
            "value = ''",
            "value = '{}'",
            "value = CAST(X'FF' AS TEXT)",
            &format!(
                "value = '{}'",
                whole.replace("\"script\":\"", "\"script\":\"?")
            ),
            &format!(
                "value = '{}'",
                whole.replace("\"order\":\"", "\"order\":\"0")
            ),
        ] {
            damage(set);
            let refused = read("7").unwrap_err();
            assert!(refused.to_string().contains("unreadable"), "{refused}");
            assert_eq!(read("8").unwrap().len(), 1, "another order: {set}");
            assert!(read("9").unwrap().is_empty(), "a new order: {set}");
        }
        assert_eq!(h.withdraw_for(3, Some(purchase("piggy", "9"))), Ok(()));
        assert_eq!(h.withdraw_for(4, None), Ok(()), "an ordinary move goes");
        h.rewrite(1, "status = 'not_executed'");
        assert!(read("7").unwrap().is_empty(), "it never went");
        h.rewrite(1, "status = 'executed'");
        assert!(read("7").is_err(), "it was paid");
        // A day on it stops the order no more.
        let day = 24 * 3_600;
        let recorded =
            |ago: u64| h.rewrite(1, &format!("at = {}", crate::events::unix_now() - ago));
        recorded(day + 60);
        assert!(read("7").unwrap().is_empty());
        recorded(day - 60);
        assert!(read("7").is_err());
        damage(&format!("value = '{whole}'"));
        assert_eq!(read("7").unwrap().len(), 1, "a whole link reads");
    }

    /// A move that never went leaves nothing to go on with: settled not
    /// executed, or killed between its link and its artifact.
    #[test]
    fn a_move_that_never_went_is_not_found() {
        let h = Hooked::new();
        assert_eq!(h.withdraw_for(1, Some(purchase("piggy", "7"))), Ok(()));
        h.rewrite(1, "status = 'not_executed'");
        assert!(moves(&h.f, "piggy", "7").is_empty());

        let (s, wallet) = (Arc::clone(&h.f.session), h.f.wallet);
        h.f.engine
            .block_on(async move {
                let pays = (&core_address(2), NOTE);
                let _slot =
                    PurchaseSlot::set(&s, wallet, &purchase("piggy", "8").into(), pays).unwrap();
                note_purchase(&s, wallet, [2; 32]).await
            })
            .unwrap();
        assert!(moves(&h.f, "piggy", "8").is_empty());
    }

    /// An older app finishes a cut off move with no link: its transition is
    /// found by the move's own record, by the notes it took or by its row.
    /// One that never went is not, nor is another spend of notes the move
    /// gave up; one that went and that nothing names fails the read.
    #[test]
    fn a_transition_an_older_app_ran_is_found_by_its_move() {
        use super::super::super::shielded_move::plan_tests::{write, write_raw};
        use super::super::super::shielded_move::{
            MoveRecord, MoveStep, RECORD_V, ShieldedMoveTo, StepNote,
        };
        let refused = StepNote::Refused { code: "x".into() };
        for (noted, sent, row, found) in [
            (StepNote::Done, true, false, Some(2)),
            (StepNote::Pending, true, false, Some(2)),
            (StepNote::Sending, true, false, Some(2)),
            (StepNote::Done, true, true, Some(2)),
            (StepNote::Sending, false, false, Some(1)),
            (StepNote::Planned, true, false, Some(1)),
            (refused, true, false, Some(1)),
            (StepNote::Done, false, false, None),
        ] {
            let h = Hooked::new();
            assert_eq!(h.withdraw_for(1, Some(purchase("piggy", "7"))), Ok(()));
            if sent {
                assert_eq!(h.withdraw_for(2, None), Ok(()));
            }
            let step = |n: u8, noted: StepNote, row: bool| MoveStep {
                account: 0,
                credits: NOTE,
                fee: 1,
                notes: nullifiers(&[u64::from(n)])
                    .iter()
                    .map(hex::encode)
                    .collect(),
                noted,
                activity: row.then(|| hex::encode([n; 32])),
            };
            let record = MoveRecord {
                v: RECORD_V,
                id: "feed".into(),
                to: ShieldedMoveTo::Core,
                address: core_address(1).to_string(),
                created_at: crate::events::unix_now(),
                steps: vec![step(1, StepNote::Done, true), step(2, noted.clone(), row)],
                dismissed: false,
                opening: false,
                tag: Some("00".into()),
                purchase: Some(purchase("piggy", "7").into()),
            };
            let (s, wallet) = (Arc::clone(&h.f.session), h.f.wallet);
            (h.f.engine).block_on(async move { write(&s, wallet, &record).await });
            let dashpay = h.f.session.dashpay(h.f.wallet);
            let read = |order: &str| {
                (h.f.engine).block_on(dashpay.purchase_moves("piggy".into(), order.into()))
            };
            let why = format!("{noted:?}, sent {sent}, row {row}");
            assert_eq!(read("7").ok().map(|m| m.len()), found, "{why}");
            assert!(read("8").unwrap().is_empty(), "another order: {why}");
            let session = &h.f.session;
            let named = named_by_records(session, wallet);
            let named = h.f.engine.block_on(named).unwrap();
            let mut parts = vec![[1; 32]];
            parts.extend((found == Some(2)).then_some([2; 32]));
            assert_eq!(named, parts.into_iter().collect(), "Home's: {why}");
            if found == Some(2) {
                h.rewrite(2, "status = 'not_executed'");
                assert_eq!(read("7").unwrap().len(), 1, "it never went: {why}");
            }
            let s = Arc::clone(&h.f.session);
            (h.f.engine).block_on(async move { write_raw(&s, wallet, "feed", "{}").await });
            assert!(read("7").is_err(), "the record does not read: {why}");
            let named = named_by_records(&h.f.session, wallet);
            let named = h.f.engine.block_on(named).unwrap();
            assert!(named.is_empty(), "Home goes on without it: {why}");
            let old = r#"{"createdAt":1}"#;
            let s = Arc::clone(&h.f.session);
            (h.f.engine).block_on(async move { write_raw(&s, wallet, "feed", old).await });
            assert!(
                read("7").is_ok(),
                "nor an old one, which stops nothing: {why}"
            );
            assert!(read("8").unwrap().is_empty(), "another order: {why}");
        }
    }

    /// A withdrawal's payment stands until its own slot goes: a second one
    /// is refused, and takes nothing with it.
    #[test]
    fn a_second_purchase_does_not_take_the_place_of_the_first() {
        let f = topup_tests::fixture(true);
        let set = |order: &str| {
            let pays = (&core_address(1), NOTE);
            PurchaseSlot::set(&f.session, f.wallet, &purchase("piggy", order).into(), pays)
        };
        let named = || {
            let intents = f.session.platform.purchase_intents.lock().unwrap();
            (intents.get(&f.wallet)).map(|l| l.purchase.is_for("piggy", "7"))
        };
        let first = set("7").unwrap();
        assert!(set("8").is_err());
        assert_eq!(named(), Some(true));
        drop(first);
        assert_eq!(named(), None);
        assert!(set("8").is_ok());
    }

    /// A link that cannot be written refuses the send before its artifact.
    #[test]
    fn a_move_whose_link_is_not_written_is_not_sent() {
        let h = Hooked::new();
        let path = h.f.session.data_dir().join(dw_appdb::APP_DB_FILE);
        rusqlite::Connection::open(path)
            .unwrap()
            .execute_batch(
                "CREATE TRIGGER no_links BEFORE INSERT ON settings_kv
                 WHEN NEW.key LIKE 'shielded-purchase:%'
                 BEGIN SELECT RAISE(ABORT, 'injected'); END",
            )
            .unwrap();
        let refused = h.withdraw_for(1, Some(purchase("piggy", "7"))).unwrap_err();
        assert!(refused.contains("purchase"), "{refused}");
        assert_eq!(h.artifact(1), None);
        assert_eq!(h.withdraw_for(2, None), Ok(()), "another withdrawal goes");
    }
}
