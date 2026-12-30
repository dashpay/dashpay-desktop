//! #1716: a spend the library saved (its notes held) and the engine never
//! sent, the app killed between the library's record and the dispatch
//! journal's artifact. After a restart it shows as a held row with its
//! held amount, and its notes come back only once a completed pass reads
//! every one of them unspent.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use platform_wallet::wallet::shielded::store::PendingRedrive;
use platform_wallet::wallet::shielded::{
    ShieldedActivityEntry, ShieldedActivityKind as Kind, ShieldedActivityStatus as Status,
    ShieldedDirection as Direction,
};

use super::super::super::shielded::{
    ShieldedActivity, ShieldedActivityKind, ShieldedActivityStatus, ShieldedRefusal, ShieldedStatus,
};
use super::super::super::shielded_release::{Proved, ReleaseNet};
use super::super::super::trust::BoxFuture;
use super::*;

/// The staged amount and fee of the withdrawal the kill interrupts.
const AMOUNT: u64 = 79_381_100;
const FEE: u64 = 1_200_000;

/// The signed spend `n` of `kind` over the test notes at `positions`, its
/// transition's hash, and its record as the library saves it before it asks
/// the hook.
fn spend(
    n: u8,
    kind: &ShieldedDispatchKind,
    positions: &[u64],
    attempts: u32,
) -> ([u8; 32], PendingRedrive) {
    let nullifiers: Vec<_> = positions.iter().map(|p| nf(*p)).collect();
    let mut published = nullifiers.clone();
    published.push([0xee; 32]);
    let st_bytes = super::super::signed_spend(n, kind, ANCHOR, &published);
    let hash = sha2::Sha256::digest(&st_bytes).into();
    let record = PendingRedrive {
        spend_context: None,
        activity_id: [n; 32],
        anchor: ANCHOR,
        nullifiers,
        st_bytes,
        attempts,
        anchor_height: Some(SET_HEIGHT),
        identity_nonce_finalized: false,
        identity_user_abandoned: false,
    };
    (hash, record)
}

impl Opened {
    /// Saves `record` as the library does before it asks the hook.
    fn save_record(&self, c: &Arc<NetworkShieldedCoordinator>, record: &PendingRedrive) {
        let (c, record) = (Arc::clone(c), record.clone());
        self.engine.block_on(async move {
            let mut store = c.store().write().await;
            for n in &record.nullifiers {
                store.mark_pending(subwallet(), n).unwrap();
            }
            store.arm_redrive(subwallet(), record).unwrap();
        });
    }

    fn status(&self) -> ShieldedStatus {
        let s = Arc::clone(&self.session);
        self.engine
            .block_on(async move {
                on_pool(&s, main_wallet(), |_, lib| async move {
                    pool::status(&lib).await
                })
                .await
            })
            .unwrap()
    }

    fn row(&self, n: u8) -> Option<ShieldedActivity> {
        (self.engine)
            .block_on(self.session.dashpay(main_wallet()).shielded_history(0, 10))
            .unwrap()
            .into_iter()
            .find(|row| row.id == hex::encode([n; 32]))
    }

    /// The activities of the library's saved spends.
    fn records(&self, c: &Arc<NetworkShieldedCoordinator>) -> Vec<[u8; 32]> {
        let c = Arc::clone(c);
        self.engine.block_on(async move {
            let store = c.store().read().await;
            (store.pending_redrives(subwallet()).unwrap().into_iter())
                .map(|r| r.activity_id)
                .collect()
        })
    }

    /// Marks the spend of `hash` started, as the hook does first.
    fn mark_started(&self, hash: [u8; 32]) {
        let s = Arc::clone(&self.session);
        self.engine
            .block_on(super::super::super::shielded_unsent::mark_started(
                &s,
                main_wallet(),
                hash,
            ))
            .unwrap();
    }

    fn started(&self, hash: [u8; 32]) -> bool {
        let s = Arc::clone(&self.session);
        self.engine
            .block_on(super::super::super::shielded_unsent::started(
                &s,
                main_wallet(),
                vec![hash],
            ))
            .unwrap()
            .contains(&hash)
    }

    fn staged(&self, hash: [u8; 32]) -> Option<String> {
        let scope = dw_appdb::local_scope(&main_wallet().to_string());
        let key = pool::dispatch_activity_key(hash);
        let s = Arc::clone(&self.session);
        self.engine
            .block_on(s.appdb_op(move |db| db.setting(&scope, &key)))
            .unwrap()
    }
}

/// Holds and status of spend `n` as shown: held, the held amount its unspent
/// notes `held` carry, nothing counted pending.
fn assert_held(o: &Opened, n: u8, hash: [u8; 32], held: u64) {
    let status = o.status();
    assert_eq!(
        status
            .held_spends
            .iter()
            .map(|h| (h.activity_id.clone(), h.transition.clone(), h.credits))
            .collect::<Vec<_>>(),
        vec![(hex::encode([n; 32]), hex::encode(hash), held)]
    );
    assert_eq!(status.held, held);
    assert_eq!(status.pending, 0, "a held spend is not counted pending too");
    let row = o.row(n).expect("the held spend has a row");
    assert_eq!(
        (row.status, row.refusal),
        (ShieldedActivityStatus::Pending, Some(ShieldedRefusal::Held))
    );
}

/// The kill lands while the hook waits on Platform's anchors, after the
/// library saved the record and before the journal's artifact. The hook
/// staged the row's details first, so the restart shows the withdrawal as
/// held with its amount and fee, and its notes stay out of the balance.
#[test]
fn a_kill_between_the_hold_and_the_artifact_shows_a_held_row_after_restart() {
    struct Stuck(Arc<AtomicBool>);
    impl ReleaseNet for Stuck {
        fn anchors(&self) -> BoxFuture<Option<Proved<Vec<[u8; 32]>>>> {
            let reached = Arc::clone(&self.0);
            Box::pin(async move {
                reached.store(true, Ordering::SeqCst);
                std::future::pending().await
            })
        }
    }

    let root = Root::new(&[]).with_tree(TREE);
    let o = root.open();
    let c = o.bound();
    o.save_notes(&c, &[1, 2]);
    let (hash, record) = spend(7, &ShieldedDispatchKind::Withdraw, &[1], 0);
    o.engine.block_on({
        let c = Arc::clone(&c);
        async move {
            c.store()
                .write()
                .await
                .save_activity(
                    subwallet(),
                    &ShieldedActivityEntry {
                        id: [7; 32],
                        kind: Kind::Withdrawal,
                        direction: Direction::Out,
                        amount: AMOUNT,
                        fee: Some(FEE),
                        counterparty: None,
                        memo: None,
                        block_height: None,
                        status: Status::Pending,
                        created_at_ms: 0,
                        min_note_position: None,
                        note_cmxs: Vec::new(),
                        spent_nullifiers: vec![nf(1)],
                    },
                )
                .unwrap();
        }
    });
    o.save_record(&c, &record);
    let reached = Arc::new(AtomicBool::new(false));
    *o.session.platform.release_net.lock().unwrap() = Some(Arc::new(Stuck(Arc::clone(&reached))));
    let note = note(1, NOTE);
    let payload = ShieldedDispatchPayload {
        token_spend: None,
        kind: ShieldedDispatchKind::Withdraw,
        wallet_id: main_wallet().0,
        account_index: SHIELDED_ACCOUNT,
        activity_id: [7; 32],
        st_hash: hash,
        st_bytes: record.st_bytes.clone(),
        anchor: ANCHOR,
        selected_notes: vec![DispatchedNote {
            nullifier: note.nullifier,
            cmx: note.cmx,
            value: note.value,
            position: note.position,
        }],
        published_nullifiers: vec![note.nullifier, [0xee; 32]],
    };
    let hook = EngineDispatch::new(&o.session, &c);
    let s = Arc::clone(&o.session);
    o.engine.block_on(async move {
        let call = tokio::spawn(async move { hook.dispatch(payload).await });
        let waited = async {
            while !reached.load(Ordering::SeqCst) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        (tokio::time::timeout(Duration::from_secs(30), waited).await)
            .expect("the hook reads the anchors");
        let shown = on_pool(&s, main_wallet(), |_, lib| async move {
            pool::status(&lib).await
        })
        .await
        .unwrap();
        assert!(
            shown.held_spends.is_empty(),
            "a spend the hook is answering for is not held"
        );
        // The app is killed here: nothing after this point of the hook runs.
        call.abort();
        assert!(call.await.unwrap_err().is_cancelled());
    });
    assert_eq!(
        o.engine
            .block_on(o.session.leases.shielded_artifact(main_wallet(), [7; 32])),
        Ok(None),
        "the kill came before the artifact"
    );
    assert!(o.started(hash), "the spend was marked started first");
    assert!(o.staged(hash).is_some(), "and its details staged");
    drop(c);
    o.close();

    let o = root.open_answering(pass_sdk(TREE, &[ANCHOR]));
    let c = o.bound();
    o.save_notes(&c, &[1, 2]);
    assert_eq!(o.selectable(&c), (vec![nf(2)], NOTE));
    assert_held(&o, 7, hash, NOTE);
    let row = o.row(7).unwrap();
    assert_eq!(
        (row.kind, row.credits, row.fee_credits),
        (ShieldedActivityKind::Withdrawal, AMOUNT, Some(FEE))
    );

    // The mark proves the hook never let it go: a pass that reads its note
    // unspent releases it.
    assert!(o.pass());
    assert_eq!(o.records(&c), Vec::<[u8; 32]>::new());
    assert_eq!(o.selectable(&c), (vec![nf(1), nf(2)], 2 * NOTE));
    assert!(o.status().held_spends.is_empty());
    assert_eq!(
        o.row(7).map(|r| (r.status, r.refusal)),
        Some((ShieldedActivityStatus::Failed, None))
    );
    assert!(!o.started(hash) && o.staged(hash).is_none());
    drop(c);
    o.close();
}

/// An install already in this state (rc.9 or a 0.1 store: the record and
/// nothing else of the spend) shows the held row after each restart, from
/// the signed transition's public amount, and its held amount in the
/// status. Nothing proves it was never sent, so a pass that reads its note
/// unspent still holds it.
#[test]
fn a_restart_shows_the_held_row_of_a_record_with_nothing_staged() {
    let root = Root::new(&[]).with_tree(TREE);
    let o = root.open();
    let c = o.bound();
    let (hash, record) = spend(8, &ShieldedDispatchKind::Withdraw, &[1], 0);
    o.save_record(&c, &record);
    drop(c);
    o.close();

    for pass in [false, true] {
        let o = root.open_answering(pass_sdk(TREE, &[ANCHOR]));
        let c = o.bound();
        o.save_notes(&c, &[1, 2]);
        if pass {
            assert!(o.pass());
            assert_eq!(o.records(&c), vec![[8; 32]], "no start mark, no release");
        }
        assert_eq!(o.selectable(&c), (vec![nf(2)], NOTE));
        assert_held(&o, 8, hash, NOTE);
        let row = o.row(8).unwrap();
        assert_eq!(
            (row.kind, row.credits),
            (ShieldedActivityKind::Withdrawal, 100_000_008)
        );
        drop(c);
        o.close();
    }
}

#[test]
fn a_locked_unsent_row_recovers_its_details_after_unlock() {
    use super::super::super::{shielded_metadata, shielded_unsent};

    let root = Root::new(&[]).with_tree(TREE);
    let o = root.open();
    let c = o.bound();
    let wallet = main_wallet();
    let (hash, record) = spend(8, &ShieldedDispatchKind::Transfer, &[1], 0);
    o.save_notes(&c, &[1, 2]);
    o.save_record(&c, &record);
    let key = pool::dispatch_activity_key(hash);
    let sealed = shielded_metadata::seal(
        o.session.vault(),
        &wallet.to_string(),
        &key,
        &serde_json::json!({"amount": AMOUNT, "fee": FEE}),
    )
    .unwrap();
    o.session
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
        o.engine.block_on(async {
            shielded_unsent::keep_rows(&o.session, &c, wallet).await;
            c.store()
                .read()
                .await
                .get_activity_by_entry_id(subwallet(), &record.activity_id)
                .unwrap()
                .unwrap()
        })
    };
    o.session.vault().lock();
    let locked = read();
    assert_eq!((locked.amount, locked.fee), (0, None));

    o.engine
        .block_on(
            o.session
                .vault_op(|vault| vault.unlock(PASS, UnlockScope::Full)),
        )
        .unwrap();
    assert_eq!(
        read(),
        ShieldedActivityEntry {
            amount: AMOUNT,
            fee: Some(FEE),
            ..locked
        }
    );
    drop(c);
    o.close();
}

/// A completed pass that reads every note of a spend the hook marked
/// started, and never let go of, unspent releases them: the record retired,
/// the notes spendable, the row failed, the mark gone; a restart finds
/// nothing held.
#[test]
fn an_unsent_spend_is_released_after_a_pass_proves_its_notes_unspent() {
    for kind in [
        ShieldedDispatchKind::Transfer,
        ShieldedDispatchKind::Withdraw,
    ] {
        let root = Root::new(&[]).with_tree(TREE);
        let o = root.open();
        let c = o.bound();
        let (hash, record) = spend(9, &kind, &[1, 2], 0);
        o.save_record(&c, &record);
        o.mark_started(hash);
        drop(c);
        o.close();

        let o = root.open_answering(pass_sdk(TREE, &[ANCHOR]));
        let c = o.bound();
        o.save_notes(&c, &[1, 2, 3]);
        assert_held(&o, 9, hash, 2 * NOTE);
        assert!(o.pass());
        assert_eq!(o.records(&c), Vec::<[u8; 32]>::new(), "{kind:?}");
        assert_eq!(
            o.selectable(&c),
            (sorted(vec![nf(1), nf(2), nf(3)]), 3 * NOTE),
            "{kind:?}"
        );
        let status = o.status();
        assert!(
            status.held_spends.is_empty() && status.held == 0,
            "{kind:?}"
        );
        let row = o.row(9).unwrap();
        assert_eq!(
            (row.status, row.refusal),
            (ShieldedActivityStatus::Failed, None),
            "{kind:?}"
        );
        assert!(!o.started(hash), "{kind:?}");
        drop(c);
        o.close();

        let o = root.open();
        let c = o.bound();
        o.save_notes(&c, &[1, 2, 3]);
        assert_eq!(o.selectable(&c).0, sorted(vec![nf(1), nf(2), nf(3)]));
        assert!(o.status().held_spends.is_empty());
        assert!(
            o.row(9).is_none(),
            "nothing rebuilds a released spend's row"
        );
        drop(c);
        o.close();
    }
}

/// Nothing is released short of the proof: a note the pass cannot read
/// (the store does not hold it), a record that claimed a re-send, a kind
/// other than a transfer or a withdrawal, or a spend the journal holds an
/// artifact of. Each stays held and shown.
#[test]
fn an_unsent_spend_stays_held_while_its_release_is_not_proven() {
    let identity = ShieldedDispatchKind::IdentityTopUp {
        identity_id: [0x44; 32],
    };
    let cases: [(&str, ShieldedDispatchKind, &[u64], u32, bool); 4] = [
        (
            "a note not read",
            ShieldedDispatchKind::Transfer,
            &[1, 4],
            0,
            false,
        ),
        (
            "a re-send claimed",
            ShieldedDispatchKind::Transfer,
            &[1],
            1,
            false,
        ),
        ("an identity top-up", identity, &[1], 0, false),
        (
            "an artifact written",
            ShieldedDispatchKind::Transfer,
            &[1],
            0,
            true,
        ),
    ];
    for (case, kind, positions, attempts, journaled) in cases {
        let root = Root::new(&[]).with_tree(TREE);
        let o = root.open();
        let c = o.bound();
        let (hash, record) = spend(10, &kind, positions, attempts);
        o.save_record(&c, &record);
        o.mark_started(hash);
        if journaled {
            o.journal()
                .execute(
                    "INSERT INTO shielded_artifact (wallet, activity, origin, st_hash, kind, \
                     anchor, status, at) VALUES (?1, ?2, 'dispatched', ?3, 'transfer', ?4, \
                     'registered', 1)",
                    rusqlite::params![
                        &main_wallet().0[..],
                        &[10u8; 32][..],
                        &hash[..],
                        &ANCHOR[..]
                    ],
                )
                .unwrap();
        }
        drop(c);
        o.close();

        let o = root.open_answering(pass_sdk(TREE, &[ANCHOR]));
        let c = o.bound();
        o.save_notes(&c, &[1, 2]);
        assert!(o.pass(), "{case}");
        assert_eq!(o.records(&c), vec![[10; 32]], "{case}");
        assert_eq!(o.selectable(&c), (vec![nf(2)], NOTE), "{case}");
        if journaled {
            assert!(
                o.status().held_spends.is_empty(),
                "{case}: pending, not held"
            );
            assert_eq!(
                o.row(10).map(|r| r.status),
                Some(ShieldedActivityStatus::Pending),
                "{case}"
            );
        } else {
            assert_held(&o, 10, hash, NOTE);
        }
        drop(c);
        o.close();
    }
}

/// A spend whose notes the pass reads spent did land: nothing is released,
/// so its notes never come back to be spent again, and its row never reads
/// failed.
#[test]
fn a_landed_spend_is_never_released_or_spent_twice() {
    let root = Root::new(&[]).with_tree(TREE);
    let o = root.open();
    let c = o.bound();
    let (hash, record) = spend(11, &ShieldedDispatchKind::Withdraw, &[1], 0);
    o.save_record(&c, &record);
    o.mark_started(hash);
    drop(c);
    o.close();

    let o = root.open_answering(pass_sdk(TREE, &[ANCHOR]));
    let c = o.bound();
    o.save_notes(&c, &[1, 2]);
    assert!(o.row(11).is_some());
    o.engine.block_on({
        let c = Arc::clone(&c);
        async move {
            let mut store = c.store().write().await;
            assert!(store.mark_spent(subwallet(), &nf(1)).unwrap());
        }
    });
    assert!(o.pass());
    assert_eq!(o.selectable(&c), (vec![nf(2)], NOTE));
    assert_ne!(
        o.row(11).map(|r| r.status),
        Some(ShieldedActivityStatus::Failed)
    );
    assert_eq!(o.status().held, 0, "a spent note is held by nothing");
    drop(c);
    o.close();
}
