//! Core → Shielded locks as unfinished transfers ([`ShieldLocks`]): listed
//! and finished through the shield flow's own apply, on the same outpoint,
//! with nothing funded.

use std::collections::HashMap;
use std::str::FromStr;

use key_wallet::bip32::DerivationPath;

use super::*;
use crate::platform::lease::{ArtifactId, FlowOutcome, FundingBlock};
use crate::platform::unfinished_auto as auto;
use crate::platform::unfinished_conformance::{self as conformance, End, Rig};
use crate::platform::unfinished_locks::{
    self as locks, KindLock, LockFinish, LockKind, LockKindId, LockOrigin, Mark, Marks, Minimum,
    SpentRead, UnfinishedLock, UnfinishedState,
};
use crate::platform::unfinished_shields::ShieldLocks;

/// A lease of `grant` for the shield flow, noting in `begun` that it was
/// asked for.
fn lease_of(
    s: &Arc<NetworkSession>,
    wallet: crate::WalletId,
    grant: String,
    begun: Arc<AtomicBool>,
) -> impl FnOnce() -> std::pin::Pin<
    Box<dyn std::future::Future<Output = Result<Lease, PlatformError>> + Send>,
> {
    let s = Arc::clone(s);
    move || {
        Box::pin(async move {
            begun.store(true, Ordering::SeqCst);
            Ok(s.begin_lease(wallet, FlowKind::Shield, &[grant]).await?)
        })
    }
}

/// Finishes the lock at `outpoint` under a lease of a new grant, and
/// whether that lease was asked for.
fn finish(
    fx: &Fixture,
    lib: &Arc<FakeShielded>,
    outpoint: OutPoint,
) -> (Result<LockFinish, PlatformError>, bool) {
    let (wallet, grant) = (fx.wallet, shield_grant(fx, 1));
    let begun = Arc::new(AtomicBool::new(false));
    let asked = Arc::clone(&begun);
    let finished = run(fx, lib, move |s, lib| async move {
        let kind = ShieldLocks::new(&s, wallet, &*lib);
        locks::finish(&kind, outpoint, lease_of(&s, wallet, grant, asked)).await
    });
    (finished, begun.load(Ordering::SeqCst))
}

fn listed(fx: &Fixture, lib: &Arc<FakeShielded>) -> Result<Vec<UnfinishedLock>, PlatformError> {
    let wallet = fx.wallet;
    run(fx, lib, move |s, lib| async move {
        locks::detect(&ShieldLocks::new(&s, wallet, &*lib)).await
    })
}

fn state_of(fx: &Fixture, lib: &Arc<FakeShielded>) -> Vec<(LockOrigin, UnfinishedState)> {
    (listed(fx, lib).unwrap().into_iter())
        .map(|l| (l.origin, l.state))
        .collect()
}

fn answer(lib: &FakeShielded, answer: Result<Applied, PlatformError>) {
    *lib.applies.lock().unwrap() = Some(answer);
}

/// A lock no shield step here signed (a restore's, read back from the
/// chain) is history to 0.1's pending shields, and an unfinished transfer
/// here: finishing it applies the same outpoint, funds nothing, and only
/// the proved apply settles it, once.
#[test]
fn a_restored_shield_lock_is_listed_and_finished_on_its_outpoint() {
    let fx = Fixture::new(0);
    let restored = lock(1, LockStatus::RecoveredFromChain);
    let lib = Arc::new(FakeShielded {
        locks: vec![restored.clone()],
        ..FakeShielded::default()
    });
    assert!(pending_of(&fx, &lib).is_empty(), "0.1 shows it as history");
    let wallet = fx.wallet;
    run(&fx, &lib, move |session, lib| async move {
        let kind = ShieldLocks::new(&session, wallet, &*lib);
        assert!(kind.deposits_only().locks().await.is_empty());
    });
    let mut row = listed(&fx, &lib).unwrap().remove(0);
    let plan = row.shield_recovery_plan().unwrap();
    row.vout += 1;
    assert_ne!(row.shield_recovery_plan(), Some(plan));
    assert_eq!(
        listed(&fx, &lib).unwrap(),
        [UnfinishedLock {
            txid: restored.outpoint.txid.to_string(),
            vout: 0,
            kind: LockKindId::Shielded,
            duffs: restored.amount,
            origin: LockOrigin::Restored,
            state: UnfinishedState::Checking,
            remaining_credits: None,
        }]
    );

    answer(&lib, Ok(Applied::Done));
    let before = funding_counts(&lib);
    let (finished, begun) = finish(&fx, &lib, restored.outpoint);
    assert_eq!(finished.unwrap(), LockFinish::Applied);
    assert!(begun);
    assert_eq!(*lib.applied.lock().unwrap(), [restored.outpoint]);
    assert_eq!(*lib.settles.lock().unwrap(), [restored.outpoint.txid]);
    assert_no_funding(&lib, before);
    assert!(listed(&fx, &lib).unwrap().is_empty());

    let (again, begun) = finish(&fx, &lib, restored.outpoint);
    assert_eq!(again.unwrap(), LockFinish::Applied);
    assert!(!begun, "a finished lock asks for no lease");
    assert_eq!(lib.applied.lock().unwrap().len(), 1, "applied once");
}

#[cfg(debug_assertions)]
#[test]
fn an_unreadable_remainder_refuses_the_grant_and_both_lists() {
    let fx = Fixture::new(0);
    let own = lock(1, LockStatus::ChainLocked);
    let at = own.outpoint;
    let wallet = fx.wallet;
    let lib = Arc::new(FakeShielded {
        locks: vec![own],
        own: Some(HashSet::from([at.txid])),
        ..FakeShielded::default()
    });
    *lib.funder.lock().unwrap() = Some((Arc::downgrade(&fx.s), wallet));
    run(&fx, &lib, move |s, _| async move {
        locks::record_remaining(&s, wallet, LockKindId::Shielded, at, 600_000_000).await;
    });
    let path = fx.s.data_dir().join(dw_appdb::APP_DB_FILE);
    let inject = || {
        dw_appdb::fault::arm(
            &path,
            "settings.read_recovery.shield.remaining.",
            dw_appdb::fault::Stage::Before,
        );
    };
    let grant = shield_grant(&fx, 1);
    let begun = Arc::new(AtomicBool::new(false));
    let (used, asked) = (grant.clone(), Arc::clone(&begun));
    inject();
    let result = run(&fx, &lib, move |s, lib| async move {
        let kind = ShieldLocks::new(&s, wallet, &*lib);
        locks::finish(&kind, at, lease_of(&s, wallet, used, asked)).await
    });
    assert!(matches!(result, Err(PlatformError::Storage { .. })));
    assert!(!begun.load(Ordering::SeqCst));
    assert!(lib.applied.lock().unwrap().is_empty());
    assert!(run(&fx, &lib, move |s, _| async move {
        s.begin_lease(wallet, FlowKind::Shield, &[grant])
            .await
            .is_ok()
    }));
    inject();
    assert!(matches!(
        listed(&fx, &lib),
        Err(PlatformError::Storage { .. })
    ));
    inject();
    assert!(run(&fx, &lib, |_, lib| async move {
        pool::open_shields(&*lib).await.is_err()
    }));
    let write_malformed = |value| {
        fx.engine
            .block_on(fx.s.appdb_op(move |db| {
                db.set_setting_durable(
                    &dw_appdb::local_scope(&wallet.to_string()),
                    "recovery.shield.remaining.invalid-outpoint",
                    value,
                )
            }))
            .unwrap();
    };
    write_malformed(Some("123"));
    assert!(matches!(
        listed(&fx, &lib),
        Err(PlatformError::Storage { .. })
    ));
    write_malformed(None);
    assert_eq!(
        state_of(&fx, &lib),
        [(LockOrigin::ThisDevice, UnfinishedState::Recoverable)]
    );
}

#[test]
fn a_restored_partial_shield_is_proved_before_taking_a_lease() {
    let fx = Fixture::new(0);
    let restored = lock(1, LockStatus::RecoveredFromChain);
    let at = restored.outpoint;
    let lib = Arc::new(FakeShielded {
        locks: vec![restored],
        ..FakeShielded::default()
    });
    lib.spent_reads
        .lock()
        .unwrap()
        .insert(at, SpentRead::Unread);
    let (result, begun) = finish(&fx, &lib, at);
    assert_eq!(result.unwrap(), LockFinish::Checking);
    assert!(!begun);
    assert!(lib.applied.lock().unwrap().is_empty());

    lib.spent_reads.lock().unwrap().insert(
        at,
        SpentRead::Remaining {
            credits: 600_000_000,
        },
    );
    assert_eq!(
        state_of(&fx, &lib),
        [(LockOrigin::Restored, UnfinishedState::Checking)]
    );
    let (result, begun) = finish(&fx, &lib, at);
    assert_eq!(
        result.unwrap(),
        LockFinish::NotApplied {
            error: locks::PARTLY_USED.into()
        }
    );
    assert!(!begun);
    assert!(lib.applied.lock().unwrap().is_empty());
    assert_eq!(
        state_of(&fx, &lib),
        [(LockOrigin::Restored, UnfinishedState::Recoverable)]
    );
}

#[test]
fn an_old_zero_remainder_leaves_the_lists() {
    let fx = Fixture::new(0);
    let own = lock(1, LockStatus::ChainLocked);
    let at = own.outpoint;
    let wallet = fx.wallet;
    let lib = Arc::new(FakeShielded {
        locks: vec![own],
        own: Some(HashSet::from([at.txid])),
        ..FakeShielded::default()
    });
    *lib.funder.lock().unwrap() = Some((Arc::downgrade(&fx.s), wallet));
    run(&fx, &lib, move |s, _| async move {
        locks::record_remaining(&s, wallet, LockKindId::Shielded, at, 0).await;
    });
    assert!(listed(&fx, &lib).unwrap().is_empty());
    let (result, begun) = finish(&fx, &lib, at);
    assert_eq!(result.unwrap(), LockFinish::ReportedUsed);
    assert!(!begun);
    assert!(lib.applied.lock().unwrap().is_empty());
}

/// Tools ▸ Repair ▸ Finish transfers still finishes a stuck move into
/// Shielded while the library cannot spend from the key set: the lock is
/// already committed, so it lists and applies on its outpoint as before,
/// once, funding nothing.
#[test]
fn a_stuck_shield_finishes_while_the_library_cannot_spend_from_the_key_set() {
    let fx = Fixture::new(0);
    let restored = lock(1, LockStatus::RecoveredFromChain);
    let lib = Arc::new(FakeShielded {
        locks: vec![restored.clone()],
        no_keyset_spends: AtomicBool::new(true),
        ..FakeShielded::default()
    });
    assert_eq!(
        state_of(&fx, &lib),
        [(LockOrigin::Restored, UnfinishedState::Checking)]
    );

    answer(&lib, Ok(Applied::Done));
    let before = funding_counts(&lib);
    let (finished, begun) = finish(&fx, &lib, restored.outpoint);
    assert_eq!(finished.unwrap(), LockFinish::Applied);
    assert!(begun);
    assert_eq!(*lib.applied.lock().unwrap(), [restored.outpoint]);
    assert_eq!(*lib.settles.lock().unwrap(), [restored.outpoint.txid]);
    assert_no_funding(&lib, before);
    assert!(listed(&fx, &lib).unwrap().is_empty());
}

/// Platform's unproved "already consumed" and a failure after the lock's
/// key signed both leave the lock unfinished, "Checking", with no settle
/// (SR1).
#[test]
fn an_unproved_answer_leaves_the_lock_checking() {
    let fx = Fixture::new(0);
    let own = lock(1, LockStatus::InstantSendLocked);
    let restored = lock(2, LockStatus::RecoveredFromChain);
    let lib = Arc::new(FakeShielded {
        locks: vec![own.clone(), restored.clone()],
        own: Some(HashSet::from([own.outpoint.txid])),
        ..FakeShielded::default()
    });

    lib.consumed.store(true, Ordering::SeqCst);
    assert_eq!(
        finish(&fx, &lib, own.outpoint).0.unwrap(),
        LockFinish::Checking
    );
    answer(&lib, Ok(Applied::Unknown));
    assert_eq!(
        finish(&fx, &lib, restored.outpoint).0.unwrap(),
        LockFinish::Checking
    );

    assert!(lib.settles.lock().unwrap().is_empty(), "no settle");
    assert_eq!(
        *lib.unknown.lock().unwrap(),
        HashSet::from([own.outpoint.txid, restored.outpoint.txid])
    );
    assert_eq!(
        state_of(&fx, &lib),
        [
            (LockOrigin::ThisDevice, UnfinishedState::Checking),
            (LockOrigin::Restored, UnfinishedState::Checking),
        ]
    );
}

/// A finish cut after its signature resumes on the same outpoint: no new
/// lock, no funding, and the later proved apply settles it.
#[test]
fn an_interrupted_finish_resumes_on_the_same_outpoint() {
    let fx = Fixture::new(0);
    let own = lock(1, LockStatus::ChainLocked);
    let lib = Arc::new(FakeShielded {
        locks: vec![own.clone()],
        own: Some(HashSet::from([own.outpoint.txid])),
        ..FakeShielded::default()
    });
    let before = funding_counts(&lib);
    answer(&lib, Ok(Applied::Unknown));
    assert_eq!(
        finish(&fx, &lib, own.outpoint).0.unwrap(),
        LockFinish::Checking
    );
    answer(&lib, Ok(Applied::Done));
    assert_eq!(
        finish(&fx, &lib, own.outpoint).0.unwrap(),
        LockFinish::Applied
    );

    assert_eq!(*lib.applied.lock().unwrap(), [own.outpoint, own.outpoint]);
    assert_eq!(*lib.settles.lock().unwrap(), [own.outpoint.txid]);
    assert_no_funding(&lib, before);
    assert!(listed(&fx, &lib).unwrap().is_empty());
}

/// Below the activation the lock lists "not active", and a finish refuses
/// before asking for a lease: the grant is kept and nothing is applied.
#[test]
fn an_inactive_network_keeps_the_grant() {
    let fx = Fixture::new(0);
    let restored = lock(1, LockStatus::RecoveredFromChain);
    let lib = Arc::new(FakeShielded {
        version: 11,
        refreshed: 11,
        locks: vec![restored.clone()],
        ..FakeShielded::default()
    });
    assert_eq!(
        state_of(&fx, &lib),
        [(LockOrigin::Restored, UnfinishedState::NotActive)]
    );
    let (finished, begun) = finish(&fx, &lib, restored.outpoint);
    assert_eq!(
        finished.unwrap(),
        LockFinish::NotApplied {
            error: "shielded.not_active".into()
        }
    );
    assert!(!begun, "no lease, the grant kept");
    assert!(lib.applied.lock().unwrap().is_empty());
}

/// A lock with no proof yet waits: no lease, no apply. This device's own
/// lists Confirming and Platform is not read for it; a restored one lists
/// Checking (Platform may already have used it, #1717), and a finish reads
/// Platform, then waits for its proof.
#[test]
fn a_lock_without_a_proof_waits() {
    let fx = Fixture::new(0);
    let unproved = lock(1, LockStatus::Broadcast);
    let own = Arc::new(FakeShielded {
        locks: vec![unproved.clone()],
        own: Some(HashSet::from([unproved.outpoint.txid])),
        ..FakeShielded::default()
    });
    let restored = Arc::new(FakeShielded {
        locks: vec![unproved.clone()],
        ..FakeShielded::default()
    });
    for (lib, origin, state) in [
        (own, LockOrigin::ThisDevice, UnfinishedState::Confirming),
        (restored, LockOrigin::Restored, UnfinishedState::Checking),
    ] {
        assert_eq!(state_of(&fx, &lib), [(origin, state)]);
        let (finished, begun) = finish(&fx, &lib, unproved.outpoint);
        assert_eq!(finished.unwrap(), LockFinish::ProofWaiting);
        assert!(!begun);
        assert!(lib.applied.lock().unwrap().is_empty());
        let read = lib.spent_asked.lock().unwrap().len();
        let waited = lib.proof_waits.load(Ordering::SeqCst);
        assert_eq!(
            (read, waited),
            if origin == LockOrigin::Restored {
                (1, 1)
            } else {
                (0, 0)
            }
        );
    }
}

/// A refusal before the lock's key signed reached nothing: not applied,
/// not marked, still ready.
#[test]
fn a_finish_refused_before_its_signature_is_not_applied() {
    let fx = Fixture::new(0);
    let restored = lock(1, LockStatus::ChainLocked);
    let lib = Arc::new(FakeShielded {
        locks: vec![restored.clone()],
        ..FakeShielded::default()
    });
    check_all(&fx, &lib);
    answer(&lib, Err(PlatformError::Unavailable));
    assert_eq!(
        finish(&fx, &lib, restored.outpoint).0.unwrap(),
        LockFinish::NotApplied {
            error: "platform.unavailable".into()
        }
    );
    assert!(lib.unknown.lock().unwrap().is_empty());
    assert_eq!(
        state_of(&fx, &lib),
        [(LockOrigin::Restored, UnfinishedState::Ready)]
    );
}

/// Two finishes of one lock at once apply it once: the second reads it
/// settled under the wallet's shield lock.
#[test]
fn two_finishes_of_one_lock_apply_once() {
    let fx = Fixture::new(0);
    let restored = lock(1, LockStatus::RecoveredFromChain);
    let lib = Arc::new(FakeShielded {
        locks: vec![restored.clone()],
        ..FakeShielded::default()
    });
    answer(&lib, Ok(Applied::Done));
    let wallet = fx.wallet;
    let (g1, g2) = (shield_grant(&fx, 1), shield_grant(&fx, 1));
    let begun = Arc::new(AtomicBool::new(false));
    let outpoint = restored.outpoint;
    let (a, b) = run(&fx, &lib, move |s, lib| async move {
        let kind = ShieldLocks::new(&s, wallet, &*lib);
        tokio::join!(
            locks::finish(
                &kind,
                outpoint,
                lease_of(&s, wallet, g1, Arc::clone(&begun))
            ),
            locks::finish(&kind, outpoint, lease_of(&s, wallet, g2, begun)),
        )
    });
    assert_eq!(
        (a.unwrap(), b.unwrap()),
        (LockFinish::Applied, LockFinish::Applied)
    );
    assert_eq!(lib.applied.lock().unwrap().len(), 1);
    assert_eq!(lib.settles.lock().unwrap().len(), 1);
}

/// Nothing is told apart before the dispatch journal is read, and a lock
/// the wallet does not track is no transfer of it.
#[test]
fn an_unread_journal_or_an_unknown_lock_is_refused() {
    let fx = Fixture::new(0);
    let restored = lock(1, LockStatus::RecoveredFromChain);
    let unread = Arc::new(FakeShielded {
        locks: vec![restored.clone()],
        own: None,
        ..FakeShielded::default()
    });
    assert_eq!(
        listed(&fx, &unread).unwrap_err(),
        PlatformError::Unavailable
    );
    let (finished, begun) = finish(&fx, &unread, restored.outpoint);
    assert_eq!(finished.unwrap_err(), PlatformError::Unavailable);
    assert!(!begun);

    let lib = Arc::new(FakeShielded {
        locks: vec![restored.clone()],
        ..FakeShielded::default()
    });
    let other = OutPoint::new(restored.outpoint.txid, 1);
    let (finished, begun) = finish(&fx, &lib, other);
    assert!(
        matches!(finished, Err(PlatformError::InvalidArgument { .. })),
        "{finished:?}"
    );
    assert!(!begun);
    assert!(lib.applied.lock().unwrap().is_empty());
}

/// The library's own rows: a restored shield lock the restore scan
/// rebuilt (`RecoveredFromChain`, ChainLock proof) lists as a restored
/// transfer, and its credit script, which the finish's signer is narrowed
/// to, is the lock payload's credit output of that outpoint and no other.
#[test]
fn a_restored_library_row_lists_with_its_credit_script() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let transaction = lock_transaction(5);
    let outpoint = OutPoint::new(transaction.txid(), 0);
    let row = TrackedAssetLock {
        operation_id: None,
        shielded_recipient: None,
        out_point: outpoint,
        proof: Some(AssetLockProof::Chain(ChainAssetLockProof::new(
            100,
            outpoint.into(),
        ))),
        transaction,
        account_index: 0,
        funding_type: AssetLockFundingType::AssetLockShieldedAddressTopUp,
        identity_index: 0,
        amount: 1_000_000,
        status: AssetLockStatus::RecoveredFromChain,
    };
    fx.engine.block_on(lib.track(row, true));

    assert_eq!(
        listed(&fx, &lib).unwrap(),
        [UnfinishedLock {
            txid: outpoint.txid.to_string(),
            vout: 0,
            kind: LockKindId::Shielded,
            duffs: 1_000_000,
            origin: LockOrigin::Restored,
            state: UnfinishedState::Checking,
            remaining_credits: None,
        }]
    );
    let scripts = fx.engine.block_on(async {
        let real = lib.real().await;
        (
            real.credit_script(outpoint).await,
            real.credit_script(OutPoint::new(outpoint.txid, 1)).await,
            real.credit_script(lock(5, LockStatus::Broadcast).outpoint)
                .await,
        )
    });
    assert_eq!(scripts, (Some(core_address(5).script_pubkey()), None, None));
}

/// Two credit outputs of one lock transaction are two locks: a proved
/// apply of the first records its outpoint, nothing by txid (0.1's records
/// would speak for the second), and the second stays listed, as an output
/// this version can't finish.
#[test]
fn finishing_one_output_of_a_lock_leaves_its_other_output_listed() {
    let fx = Fixture::new(0);
    let first = lock(1, LockStatus::RecoveredFromChain);
    let second = LockInfo {
        outpoint: OutPoint::new(first.outpoint.txid, 1),
        ..first.clone()
    };
    let lib = Arc::new(FakeShielded {
        locks: vec![first.clone(), second.clone()],
        ..FakeShielded::default()
    });
    answer(&lib, Ok(Applied::Done));
    assert_eq!(
        finish(&fx, &lib, first.outpoint).0.unwrap(),
        LockFinish::Applied
    );
    assert!(lib.settles.lock().unwrap().is_empty(), "no settle by txid");
    let (settled, _) = marks(&fx, &lib);
    assert_eq!(settled.outpoints, HashSet::from([first.outpoint]));
    assert_eq!(
        state_of(&fx, &lib),
        [(LockOrigin::Restored, UnfinishedState::Unsupported)]
    );
    assert_eq!(listed(&fx, &lib).unwrap()[0].vout, 1);
}

/// This device's own lock, used by an apply Platform gave no proof of, is
/// settled by what Platform then proves.
#[test]
fn an_own_lock_its_finish_used_is_settled() {
    let fx = Fixture::new(0);
    let own = lock(1, LockStatus::InstantSendLocked);
    let lib = Arc::new(FakeShielded {
        locks: vec![own.clone()],
        own: Some(HashSet::from([own.outpoint.txid])),
        ..FakeShielded::default()
    });
    *lib.script.lock().unwrap() = Some(lock_script(&fx));
    *lib.sign_next.lock().unwrap() = vec![DerivationPath::from_str(LOCK_KEY).unwrap()];
    lib.uses_locks.store(true, Ordering::SeqCst);
    answer(&lib, Ok(Applied::Unknown));
    let (finished, _) = finish(&fx, &lib, own.outpoint);
    assert_eq!(finished.unwrap(), LockFinish::Applied);
    assert!(lib.settles.lock().unwrap().contains(&own.outpoint.txid));
    assert!(pending_of(&fx, &lib).is_empty());
}

/// The kind's records, as a finish reads them.
fn marks(fx: &Fixture, lib: &Arc<FakeShielded>) -> (Marks, Marks) {
    let wallet = fx.wallet;
    run(fx, lib, move |s, lib| async move {
        let kind = ShieldLocks::new(&s, wallet, &*lib);
        (kind.settled_locks().await, kind.unknown_locks().await)
    })
}

/// The credit key the rigs' locks pay, and its P2PKH script as the vault's
/// `Shield` lease derives it.
const LOCK_KEY: &str = "m/9'/1'/5'/5'/0";

fn lock_script(fx: &Fixture) -> dashcore::ScriptBuf {
    let (s, wallet, grant) = (Arc::clone(&fx.s), fx.wallet, shield_grant(fx, 1));
    fx.engine.block_on(async move {
        let lease = (s.begin_lease(wallet, FlowKind::Shield, &[grant]).await).unwrap();
        let funding = lease.uncounted_funding_signer().unwrap();
        let path = DerivationPath::from_str(LOCK_KEY).unwrap();
        let key = key_wallet::Signer::public_key(&funding, &path)
            .await
            .unwrap();
        dashcore::ScriptBuf::new_p2pkh(&dashcore::PublicKey::new(key).pubkey_hash())
    })
}

/// `ShieldLocks` over the library's own tracked rows (`real_rows`: the
/// funder's wallet, read through the real `PwShielded`, which builds the
/// kind's rows), its apply scripted, its records the session's own
/// `app.sqlite` and journal.
struct ShieldRig {
    fx: Fixture,
    lib: Arc<FakeShielded>,
    script: dashcore::ScriptBuf,
    outcomes: Mutex<Vec<FlowOutcome>>,
    spent_after_apply: Mutex<HashMap<OutPoint, SpentRead>>,
}

impl ShieldRig {
    fn new() -> Self {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let script = lock_script(&fx);
        Self {
            fx,
            lib,
            script,
            outcomes: Mutex::default(),
            spent_after_apply: Mutex::default(),
        }
    }
}

impl Rig for ShieldRig {
    fn funding_type(&self) -> AssetLockFundingType {
        AssetLockFundingType::AssetLockShieldedAddressTopUp
    }

    fn credit_script(&self) -> dashcore::ScriptBuf {
        self.script.clone()
    }

    fn track(&self, rows: Vec<TrackedAssetLock>) {
        for row in rows {
            self.fx.engine.block_on(self.lib.track(row, true));
        }
    }

    fn record_txid(&self, mark: Mark, txid: Txid) {
        run(&self.fx, &self.lib, move |_, lib| async move {
            match mark {
                Mark::Settled => lib.settle(txid).await.unwrap(),
                Mark::Unknown => lib.mark_unknown(txid).await,
                Mark::Used | Mark::Remaining => {
                    unreachable!("no record by txid of a proved read")
                }
            }
        });
    }

    fn next(&self, end: End) {
        let key = DerivationPath::from_str(LOCK_KEY).unwrap();
        if end != End::RefusedUnsigned {
            *self.lib.sign_next.lock().unwrap() = vec![key];
        }
        match end {
            End::Done => answer(&self.lib, Ok(Applied::Done)),
            End::AlreadyConsumed => self.lib.consumed.store(true, Ordering::SeqCst),
            End::Unknown => answer(&self.lib, Ok(Applied::Unknown)),
            End::RefusedUnsigned => answer(&self.lib, Err(PlatformError::Unavailable)),
            End::SignedThenFailed => answer(
                &self.lib,
                Err(PlatformError::Internal {
                    detail: "broadcast failed".into(),
                }),
            ),
        }
    }

    fn applies(&self) -> usize {
        self.lib.applied.lock().unwrap().len()
    }

    fn list(&self) -> Result<Vec<UnfinishedLock>, PlatformError> {
        listed(&self.fx, &self.lib)
    }

    fn finish(&self, outpoint: OutPoint) -> (Result<LockFinish, PlatformError>, bool) {
        let (wallet, grant) = (self.fx.wallet, shield_grant(&self.fx, 1));
        let (kept, begun) = (Arc::new(Mutex::new(None)), Arc::new(AtomicBool::new(false)));
        let (keep, asked) = (Arc::clone(&kept), Arc::clone(&begun));
        let read = self.spent_after_apply.lock().unwrap().remove(&outpoint);
        let finished = run(&self.fx, &self.lib, move |s, lib| async move {
            let lib = &*lib;
            let kind = ShieldLocks::new(&s, wallet, lib);
            let leases = Arc::clone(&s);
            let lease_of = || async move {
                asked.store(true, Ordering::SeqCst);
                if let Some(read) = read {
                    lib.spent_reads.lock().unwrap().insert(outpoint, read);
                }
                let lease = leases
                    .begin_lease(wallet, FlowKind::Shield, &[grant])
                    .await?;
                *keep.lock().unwrap() = Some(lease.clone());
                Ok::<_, PlatformError>(lease)
            };
            locks::finish(&kind, outpoint, lease_of).await
        });
        let kept: Option<Lease> = kept.lock().unwrap().take();
        *self.outcomes.lock().unwrap() =
            (kept.as_ref()).map_or_else(Vec::new, conformance::call_outcomes);
        (finished, begun.load(Ordering::SeqCst))
    }

    fn outcomes(&self) -> Vec<FlowOutcome> {
        self.outcomes.lock().unwrap().clone()
    }

    fn marks(&self) -> (Marks, Marks) {
        marks(&self.fx, &self.lib)
    }

    fn minimum(&self) -> Option<Minimum> {
        let wallet = self.fx.wallet;
        run(&self.fx, &self.lib, move |s, lib| async move {
            ShieldLocks::new(&s, wallet, &*lib).minimum()
        })
    }

    /// The conformance run's locks are restored ones.
    fn reports_used(&self) -> bool {
        true
    }

    fn recovers_remaining(&self) -> bool {
        true
    }

    fn prove_spent(&self, outpoint: OutPoint, read: SpentRead) {
        self.spent_after_apply
            .lock()
            .unwrap()
            .insert(outpoint, read);
    }
}

/// #402: a shield refused after a penalty, its apply failed after the
/// lock key signed, is read again from Platform's proved state. Partly used
/// with at least Platform's fee for moving the rest, it lists Recoverable
/// with what is left; below that fee, too small; never Checking, and never
/// applied as a shield again. A failure Platform does not prove partly used
/// stays Checking. A partly used lock is no longer a pending shield (whose
/// Check again would shield it again).
#[test]
fn a_shield_refused_after_a_penalty_lists_what_is_left() {
    let rig = ShieldRig::new();
    let floor = {
        let rules = dpp::version::PlatformVersion::latest();
        crate::platform::platform_fund::fee_credits(rules)
    };
    let tx = |n| conformance::transaction(n, 1, 1_000_000, &rig.script);
    let row = |n| {
        let row = conformance::tracked(
            &tx(n),
            0,
            AssetLockFundingType::AssetLockShieldedAddressTopUp,
            AssetLockStatus::ChainLocked,
            true,
        );
        rig.track(vec![row.clone()]);
        row.out_point
    };
    let (left, small, plain) = (row(0xC1), row(0xC2), row(0xC3));
    rig.prove_spent(
        left,
        SpentRead::Remaining {
            credits: 600_000_000,
        },
    );
    rig.prove_spent(small, SpentRead::Remaining { credits: floor - 1 });
    for at in [left, small, plain] {
        rig.next(End::SignedThenFailed);
        assert_eq!(rig.finish(at).0.unwrap(), LockFinish::Checking);
    }
    let listed = rig.list().unwrap();
    let of = |at: OutPoint| {
        let l = (listed.iter())
            .find(|l| l.txid == at.txid.to_string())
            .unwrap();
        (l.state, l.remaining_credits)
    };
    assert_eq!(of(left), (UnfinishedState::Recoverable, Some(600_000_000)));
    assert_eq!(of(small), (UnfinishedState::TooSmall, Some(floor - 1)));
    assert_eq!(of(plain), (UnfinishedState::Checking, None));
    let open = run(&rig.fx, &rig.lib, |_, lib| async move {
        crate::platform::shielded_pool::open_shields(&*lib).await
    })
    .unwrap();
    let open: Vec<_> = open.iter().map(|o| o.lock.outpoint).collect();
    assert!(
        open.is_empty(),
        "a restored lock, partly used or not, is no pending shield: {open:?}"
    );

    let applies = rig.applies();
    for at in [left, small] {
        let (again, asked) = rig.finish(at);
        let refused = LockFinish::NotApplied {
            error: locks::PARTLY_USED.into(),
        };
        assert_eq!(again.unwrap(), refused);
        assert!(!asked, "refused before the lease");
    }
    assert_eq!(rig.applies(), applies, "never applied as a shield again");
}

/// Type 5 holds the contract every kind does (`unfinished_conformance`).
#[test]
fn shield_locks_conform() {
    let rig = ShieldRig::new();
    conformance::conformance(&rig);
    assert!(
        rig.lib.signed.lock().unwrap().iter().all(|s| *s),
        "every signature the rig asked for was the lock key's"
    );
}

/// A lock transaction of two credit outputs paying `n` and `n + 1`, for
/// the real library's rows.
fn two_output_transaction(n: u8) -> dashcore::Transaction {
    use dashcore::transaction::special_transaction::TransactionPayload;
    let mut transaction = lock_transaction(n);
    if let Some(TransactionPayload::AssetLockPayloadType(payload)) =
        &mut transaction.special_transaction_payload
    {
        payload.credit_outputs.push(dashcore::TxOut {
            value: 1_000_000,
            script_pubkey: core_address(n + 1).script_pubkey(),
        });
    }
    transaction
}

/// The real library's restored row of `transaction`'s output `vout`.
fn restored_row(transaction: &dashcore::Transaction, vout: u32) -> TrackedAssetLock {
    let outpoint = OutPoint::new(transaction.txid(), vout);
    TrackedAssetLock {
        operation_id: None,
        shielded_recipient: None,
        out_point: outpoint,
        proof: Some(AssetLockProof::Chain(ChainAssetLockProof::new(
            100,
            outpoint.into(),
        ))),
        transaction: transaction.clone(),
        account_index: 0,
        funding_type: AssetLockFundingType::AssetLockShieldedAddressTopUp,
        identity_index: 0,
        amount: 1_000_000,
        status: AssetLockStatus::RecoveredFromChain,
    }
}

/// Closes the fixture's session and opens it again over the same
/// `app.sqlite`, `wallet.sqlite` and journal (a restart).
pub(super) fn reopen(fx: &mut Fixture, lib: &Arc<FakeShielded>) {
    (fx.engine)
        .block_on(fx.engine.close_network(DashNetwork::Regtest))
        .unwrap();
    let options = crate::SessionOptions {
        dapi_addresses: vec!["http://127.0.0.1:1".into()],
        quorum_url: Some("http://127.0.0.1:1".into()),
        spv_peers: vec!["127.0.0.1:1".into()],
        no_platform: true,
        ..Default::default()
    };
    fx.s = (fx.engine)
        .block_on(fx.engine.open_network(DashNetwork::Regtest, options))
        .unwrap();
    *lib.funder.lock().unwrap() = Some((Arc::downgrade(&fx.s), fx.wallet));
    assert!(fx.engine.block_on(fx.s.leases.refresh_funding(fx.wallet)));
}

/// Design test 12: Checking and Done of an output of a shared transaction
/// survive a restart (a new session over the same `app.sqlite` and
/// `wallet.sqlite`), the library's row unchanged as it is when SPV sees
/// the lock transaction again; the untouched sibling keeps its own state.
#[test]
fn a_shared_transactions_outputs_keep_their_state_across_a_restart() {
    let mut fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let (checking, done) = (two_output_transaction(5), two_output_transaction(7));
    for transaction in [&checking, &done] {
        for vout in [0, 1] {
            fx.engine
                .block_on(lib.track(restored_row(transaction, vout), true));
        }
    }
    let at = |t: &dashcore::Transaction, vout| OutPoint::new(t.txid(), vout);
    answer(&lib, Ok(Applied::Unknown));
    assert_eq!(
        finish(&fx, &lib, at(&checking, 0)).0.unwrap(),
        LockFinish::Checking
    );
    answer(&lib, Ok(Applied::Done));
    assert_eq!(
        finish(&fx, &lib, at(&done, 0)).0.unwrap(),
        LockFinish::Applied
    );
    let states = |fx: &Fixture| {
        let mut got: Vec<_> = (listed(fx, &lib).unwrap().into_iter())
            .map(|l| (l.txid, l.vout, l.state))
            .collect();
        got.sort_by(|a, b| (&a.0, a.1).cmp(&(&b.0, b.1)));
        got
    };
    let mut expected = vec![
        (checking.txid().to_string(), 0, UnfinishedState::Checking),
        (checking.txid().to_string(), 1, UnfinishedState::Unsupported),
        (done.txid().to_string(), 1, UnfinishedState::Unsupported),
    ];
    expected.sort_by(|a, b| (&a.0, a.1).cmp(&(&b.0, b.1)));
    assert_eq!(states(&fx), expected, "before the restart");
    reopen(&mut fx, &lib);
    assert_eq!(states(&fx), expected, "after the restart");
}

/// Q2 end to end on type 5: a restored library row whose credit output
/// pays the vault's lock key, finished through `ShieldLocks`, the
/// library's own credit script (`PwShielded::credit_script`) and the
/// shield's `Witnessed` signer: only the lock key signs; a Core address
/// key and another lock's credit key are refused by the narrowing, an
/// identity authentication key and an operator key by the `Shield` lease's
/// vault scope. (The library's apply itself needs Platform;
/// the fake signs where it would.)
#[test]
fn a_type_5_finish_signs_with_the_lock_key_only() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let mut transaction = lock_transaction(9);
    if let Some(
        dashcore::transaction::special_transaction::TransactionPayload::AssetLockPayloadType(
            payload,
        ),
    ) = &mut transaction.special_transaction_payload
    {
        payload.credit_outputs[0].script_pubkey = lock_script(&fx);
    }
    let row = restored_row(&transaction, 0);
    let outpoint = row.out_point;
    fx.engine.block_on(lib.track(row, true));
    let path = |p: &str| DerivationPath::from_str(p).unwrap();
    *lib.sign_next.lock().unwrap() = vec![
        path("m/44'/1'/0'/0/0"),
        path("m/9'/1'/5'/5'/1"),
        path("m/9'/1'/5'/0'/0'/0'/0'"),
        path("m/9'/1'/3'/3'/0'"),
        path(LOCK_KEY),
    ];
    answer(&lib, Ok(Applied::Done));
    assert_eq!(finish(&fx, &lib, outpoint).0.unwrap(), LockFinish::Applied);
    assert_eq!(
        *lib.signed.lock().unwrap(),
        [false, false, false, false, true]
    );
}

/// MIX-SHIELD's drain lock: funded under the shield's own step
/// (`shield/<k>/funding`, the funding permit and `record_signed_locks`
/// path) from up to 50 CoinJoin-account outpoints, its credit output paying
/// the 5'/5' lock key. Its journal row counts it as this device's, it is
/// listed once, and a finish signs with its own credit key only.
#[test]
fn a_drain_lock_lists_once_as_this_devices_and_finishes_with_its_own_key() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let coinjoin: Vec<OutPoint> = (0..50)
        .map(|i| OutPoint::new(Txid::from_byte_array([0xC7; 32]), i))
        .collect();
    *lib.funds_next.lock().unwrap() = Some((coinjoin, lock_script(&fx)));
    *lib.applies.lock().unwrap() = Some(Ok(Applied::Unknown));
    let (outpoint, state) = shield_on(&fx, &lib);
    assert_eq!(state, ShieldState::ConsumptionUnknown);

    let own = fx.s.leases.shield_lock_txids(fx.wallet).unwrap();
    assert!(
        own.contains(&outpoint.txid),
        "the shield step's signed lock"
    );
    let rows = listed(&fx, &lib).unwrap();
    assert_eq!(rows.len(), 1, "listed once: {rows:?}");
    assert_eq!(
        (rows[0].txid.clone(), rows[0].vout, rows[0].origin),
        (outpoint.txid.to_string(), 0, LockOrigin::ThisDevice)
    );
    assert_eq!(rows[0].state, UnfinishedState::Checking);
    let appdb = fx.s.live().unwrap().appdb;
    assert_eq!(
        fx.engine
            .block_on(fx.s.labels(&appdb, fx.wallet))
            .unwrap()
            .purpose
            .get(&outpoint.txid.to_string()),
        None
    );

    let path = |p: &str| DerivationPath::from_str(p).unwrap();
    *lib.sign_next.lock().unwrap() = vec![
        path("m/44'/1'/0'/0/0"),
        path("m/9'/1'/5'/5'/1"),
        path(LOCK_KEY),
    ];
    answer(&lib, Ok(Applied::Done));
    assert_eq!(finish(&fx, &lib, outpoint).0.unwrap(), LockFinish::Applied);
    assert_eq!(*lib.signed.lock().unwrap(), [false, false, true]);
    assert!(listed(&fx, &lib).unwrap().is_empty());
    assert_eq!(
        fx.engine
            .block_on(fx.s.labels(&appdb, fx.wallet))
            .unwrap()
            .purpose
            .get(&outpoint.txid.to_string()),
        Some(&crate::history::TxPurpose::Shield)
    );
}

/// A restored library row of another device's lock still in flight
/// (`InstantSendLocked`, no proof) lists Checking until Platform is read;
/// its finish asks for no lease while the proof does not come.
#[test]
fn a_restored_instant_send_row_without_a_proof_lists_checking() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let mut row = restored_row(&lock_transaction(6), 0);
    row.status = AssetLockStatus::InstantSendLocked;
    row.proof = None;
    let outpoint = row.out_point;
    fx.engine.block_on(lib.track(row, true));
    assert_eq!(
        state_of(&fx, &lib),
        [(LockOrigin::Restored, UnfinishedState::Checking)]
    );
    let (finished, begun) = finish(&fx, &lib, outpoint);
    assert_eq!(finished.unwrap(), LockFinish::ProofWaiting);
    assert!(!begun);
}

/// A lock below the shield's pool fee lists apart, too small to finish,
/// and a finish of it is refused before the lease, so the same grant then
/// finishes another lock.
#[test]
fn a_lock_below_the_fee_is_too_small_and_keeps_the_grant() {
    let fx = Fixture::new(0);
    let dust = LockInfo {
        amount: 1,
        ..lock(1, LockStatus::RecoveredFromChain)
    };
    let normal = lock(2, LockStatus::RecoveredFromChain);
    let lib = Arc::new(FakeShielded {
        locks: vec![dust.clone(), normal.clone()],
        ..FakeShielded::default()
    });
    assert_eq!(
        state_of(&fx, &lib),
        [
            (LockOrigin::Restored, UnfinishedState::TooSmall),
            (LockOrigin::Restored, UnfinishedState::Checking),
        ]
    );
    let (wallet, grant) = (fx.wallet, shield_grant(&fx, 1));
    let begun = Arc::new(AtomicBool::new(false));
    let finish_with = |outpoint, grant: String| {
        let begun = Arc::clone(&begun);
        run(&fx, &lib, move |s, lib| async move {
            let kind = ShieldLocks::new(&s, wallet, &*lib);
            locks::finish(&kind, outpoint, lease_of(&s, wallet, grant, begun)).await
        })
    };
    let refused = finish_with(dust.outpoint, grant.clone()).unwrap();
    let min = pool::shield_pool_fee(version(LATEST)).unwrap() / 1_000 + 1;
    assert_eq!(
        refused,
        LockFinish::NotApplied {
            error: ShieldedError::BelowMinimum { min, max: None }.code().into()
        }
    );
    assert!(!begun.load(Ordering::SeqCst), "the grant is not redeemed");
    answer(&lib, Ok(Applied::Done));
    assert_eq!(
        finish_with(normal.outpoint, grant).unwrap(),
        LockFinish::Applied,
        "the same grant still works"
    );
    assert_eq!(*lib.applied.lock().unwrap(), [normal.outpoint]);
}

/// A grant with no funding budget is refused before it is redeemed (the
/// finish's funding signer needs one): it is still unredeemed after, and
/// still begins a lease.
#[test]
fn a_grant_without_a_funding_budget_is_kept() {
    let fx = Fixture::new(0);
    let restored = lock(1, LockStatus::RecoveredFromChain);
    let lib = Arc::new(FakeShielded {
        locks: vec![restored.clone()],
        ..FakeShielded::default()
    });
    let purpose = dw_vault::GrantPurpose::PlatformOp {
        max_duffs: 0,
        max_credits: 1,
    };
    let granted = (fx.s.vault).authorize(purpose, Some(&fx.wallet.0), dw_vault::Credential::None);
    let (wallet, grant) = (fx.wallet, granted.unwrap().id);
    let outpoint = restored.outpoint;
    let kept = grant.clone();
    let finished = run(&fx, &lib, move |s, lib| async move {
        let kind = ShieldLocks::new(&s, wallet, &*lib);
        let lease = || crate::platform::unfinished::authority(&s, wallet, &grant, FlowKind::Shield);
        locks::finish(&kind, outpoint, lease).await
    });
    assert_eq!(
        finished.unwrap_err(),
        PlatformError::NeedsGrant {
            purpose: crate::platform::flows::BudgetPurpose::Funding
        }
    );
    assert!(lib.applied.lock().unwrap().is_empty());
    let s = Arc::clone(&fx.s);
    let again = fx
        .engine
        .block_on(async move { s.begin_lease(wallet, FlowKind::Shield, &[kept]).await });
    assert!(again.is_ok(), "the grant is still unredeemed: {again:?}");
}

/// Finish transfers' counts over the outpoint evidence: a lock already
/// settled counts in no field; one this version can't finish and one too
/// small are pending, not tried; a restored one with no proof is read and,
/// unused, waits for its proof, pending; the finishable
/// output of a shared transaction is tried and completed.
#[test]
fn finish_transfers_counts_by_outpoint() {
    let fx = Fixture::new(0);
    let first = lock(1, LockStatus::RecoveredFromChain);
    let second = LockInfo {
        outpoint: OutPoint::new(first.outpoint.txid, 1),
        ..first.clone()
    };
    let settled = lock(2, LockStatus::RecoveredFromChain);
    let unproved = KindLock {
        info: lock(3, LockStatus::InstantSendLocked),
        proof: false,
        credit_outputs: 1,
    };
    let shared = |info: &LockInfo| KindLock {
        info: info.clone(),
        proof: true,
        credit_outputs: 2,
    };
    let lib = Arc::new(FakeShielded::default());
    *lib.lock_rows.lock().unwrap() = Some(vec![
        shared(&first),
        shared(&second),
        KindLock {
            info: settled.clone(),
            proof: true,
            credit_outputs: 1,
        },
        unproved,
        KindLock {
            info: LockInfo {
                amount: 1,
                ..lock(4, LockStatus::RecoveredFromChain)
            },
            proof: true,
            credit_outputs: 1,
        },
    ]);
    answer(&lib, Ok(Applied::Done));
    assert_eq!(
        finish(&fx, &lib, settled.outpoint).0.unwrap(),
        LockFinish::Applied
    );
    answer(&lib, Ok(Applied::Done));
    let report = finish_transfers(&fx, &lib);
    assert_eq!(
        report.by_kind,
        [locks::TransfersReport {
            kind: LockKindId::Shielded,
            resumed: 1,
            completed: 1,
            still_pending: 3,
        }]
    );
    assert_eq!(totals(&report), (1, 1, 3));
    assert_eq!(
        *lib.applied.lock().unwrap(),
        [settled.outpoint, first.outpoint]
    );
}

/// Repair's "Finish transfers" under its one lease: each unfinished lock
/// once, in order, a restored lock Platform reports used counted as such
/// while the next runs; a restored one with no proof is read and, unused,
/// stays pending until its proof comes.
#[test]
fn finish_transfers_runs_each_lock_once_and_reports_the_kind() {
    let fx = Fixture::new(0);
    let (used, applied, unproved) = (
        lock(1, LockStatus::RecoveredFromChain),
        lock(2, LockStatus::RecoveredFromChain),
        lock(3, LockStatus::Broadcast),
    );
    let lib = Arc::new(FakeShielded {
        locks: vec![unproved.clone(), applied.clone(), used.clone()],
        ..FakeShielded::default()
    });
    // The first lock already has a proved consumption. Only the second
    // lock reaches the apply.
    lib.spent_reads
        .lock()
        .unwrap()
        .insert(used.outpoint, SpentRead::Consumed);
    answer(&lib, Ok(Applied::Done));
    let before = funding_counts(&lib);
    let (wallet, grant) = (fx.wallet, shield_grant(&fx, 1));
    let report = run(&fx, &lib, move |s, lib| async move {
        let lease = (s
            .begin_lease(wallet, FlowKind::Registration, &[grant])
            .await)
            .unwrap();
        let mut report = super::super::FinishReport::default();
        locks::finish_kind(&ShieldLocks::new(&s, wallet, &*lib), &lease, &mut report).await;
        report
    });
    assert_eq!(
        report,
        super::super::FinishReport {
            resumed: 2,
            completed: 1,
            still_pending: 1,
            already_used: 1,
            by_kind: vec![locks::TransfersReport {
                kind: LockKindId::Shielded,
                resumed: 2,
                completed: 1,
                still_pending: 1,
            }],
            unread: Vec::new(),
        }
    );
    assert_eq!(*lib.applied.lock().unwrap(), [applied.outpoint]);
    assert_eq!(*lib.settles.lock().unwrap(), [applied.outpoint.txid]);
    assert_no_funding(&lib, before);
    assert_eq!(
        state_of(&fx, &lib),
        [(LockOrigin::Restored, UnfinishedState::Checking)]
    );
    assert_eq!(
        lib.proof_waits.load(Ordering::SeqCst),
        0,
        "the bulk waits for no proof"
    );
}

/// Finish all tries a Ready lock and a restore's lock read back from the
/// chain (Checking: Platform may already have taken it); this device's
/// lock already Checking before the bulk (an earlier apply may have
/// executed) is pending, not tried; its own "Check again"
/// (`finish_transfer`) still runs it.
#[test]
fn finish_transfers_leaves_a_checking_lock_to_check_again() {
    let fx = Fixture::new(0);
    let (ready, restored, checking) = (
        lock(1, LockStatus::ChainLocked),
        lock(2, LockStatus::RecoveredFromChain),
        lock(3, LockStatus::ChainLocked),
    );
    let lib = Arc::new(FakeShielded {
        locks: vec![ready.clone(), restored.clone(), checking.clone()],
        own: Some(HashSet::from([checking.outpoint.txid])),
        ..FakeShielded::default()
    });
    lib.unknown.lock().unwrap().insert(checking.outpoint.txid);
    (lib.spent_reads.lock().unwrap()).insert(restored.outpoint, SpentRead::Unread);
    check_all(&fx, &lib);
    lib.spent_reads.lock().unwrap().clear();
    assert_eq!(
        state_of(&fx, &lib),
        [
            (LockOrigin::Restored, UnfinishedState::Ready),
            (LockOrigin::Restored, UnfinishedState::Checking),
            (LockOrigin::ThisDevice, UnfinishedState::Checking),
        ]
    );
    answer(&lib, Ok(Applied::Done));
    lib.queued.lock().unwrap().push_back(Ok(Applied::Done));
    let report = finish_transfers(&fx, &lib);
    assert_eq!(totals(&report), (2, 2, 1));
    assert_eq!(
        report.by_kind,
        [locks::TransfersReport {
            kind: LockKindId::Shielded,
            resumed: 2,
            completed: 2,
            still_pending: 1,
        }]
    );
    assert_eq!(
        *lib.applied.lock().unwrap(),
        [ready.outpoint, restored.outpoint]
    );
    assert_eq!(
        state_of(&fx, &lib),
        [(LockOrigin::ThisDevice, UnfinishedState::Checking)]
    );

    answer(&lib, Ok(Applied::Done));
    assert_eq!(
        finish(&fx, &lib, checking.outpoint).0.unwrap(),
        LockFinish::Applied
    );
    assert_eq!(
        *lib.applied.lock().unwrap(),
        [ready.outpoint, restored.outpoint, checking.outpoint]
    );
}

/// Nothing unfinished, nothing reported: no kind row.
#[test]
fn finish_transfers_with_nothing_unfinished_reports_no_kind() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded::default());
    let (wallet, grant) = (fx.wallet, shield_grant(&fx, 1));
    let report = run(&fx, &lib, move |s, lib| async move {
        let lease = (s
            .begin_lease(wallet, FlowKind::Registration, &[grant])
            .await)
            .unwrap();
        let mut report = super::super::FinishReport::default();
        locks::finish_kind(&ShieldLocks::new(&s, wallet, &*lib), &lease, &mut report).await;
        report
    });
    assert_eq!(report, super::super::FinishReport::default());
}

/// Finish transfers over `lib` under a Registration lease, as Repair runs
/// it.
fn finish_transfers(fx: &Fixture, lib: &Arc<FakeShielded>) -> super::super::FinishReport {
    let (wallet, grant) = (fx.wallet, shield_grant(fx, 1));
    run(fx, lib, move |s, lib| async move {
        let lease = (s
            .begin_lease(wallet, FlowKind::Registration, &[grant])
            .await)
            .unwrap();
        let mut report = super::super::FinishReport::default();
        locks::finish_kind(&ShieldLocks::new(&s, wallet, &*lib), &lease, &mut report).await;
        report
    })
}

fn totals(r: &super::super::FinishReport) -> (u32, u32, u32) {
    (r.resumed, r.completed, r.still_pending)
}

/// A lock refused before its signature (this device's here) stays pending,
/// unmarked, and the next lock still runs.
#[test]
fn finish_transfers_runs_the_next_lock_after_a_refusal() {
    let fx = Fixture::new(0);
    let (own, restored) = (
        lock(1, LockStatus::InstantSendLocked),
        lock(2, LockStatus::RecoveredFromChain),
    );
    let lib = Arc::new(FakeShielded {
        locks: vec![own.clone(), restored.clone()],
        own: Some(HashSet::from([own.outpoint.txid])),
        ..FakeShielded::default()
    });
    answer(&lib, Err(PlatformError::Unavailable));
    lib.queued.lock().unwrap().push_back(Ok(Applied::Done));
    let report = finish_transfers(&fx, &lib);
    assert_eq!(totals(&report), (1, 1, 1));
    assert_eq!(
        *lib.applied.lock().unwrap(),
        [own.outpoint, restored.outpoint]
    );
    assert!(
        lib.unknown.lock().unwrap().is_empty(),
        "a refusal marks nothing"
    );
    assert_eq!(*lib.settles.lock().unwrap(), [restored.outpoint.txid]);
    assert_eq!(
        state_of(&fx, &lib),
        [(LockOrigin::ThisDevice, UnfinishedState::Ready)]
    );
}

/// Below the activation every lock is pending, none tried.
#[test]
fn finish_transfers_tries_nothing_on_an_inactive_network() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded {
        version: 11,
        refreshed: 11,
        locks: vec![lock(1, LockStatus::RecoveredFromChain)],
        ..FakeShielded::default()
    });
    let report = finish_transfers(&fx, &lib);
    assert_eq!(totals(&report), (0, 0, 1));
    assert!(lib.applied.lock().unwrap().is_empty());
}

/// Locks that cannot be read are not counted as "nothing pending": the
/// kind is reported unread.
#[test]
fn finish_transfers_reports_a_kind_it_could_not_read() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded {
        locks: vec![lock(1, LockStatus::RecoveredFromChain)],
        own: None,
        ..FakeShielded::default()
    });
    let report = finish_transfers(&fx, &lib);
    assert_eq!(
        report,
        super::super::FinishReport {
            unread: vec![LockKindId::Shielded],
            ..Default::default()
        }
    );
    assert!(lib.applied.lock().unwrap().is_empty());
}

/// The session's real persister attests the atomic tracked-lock writes the
/// library's reconciliation needs, so the library records Platform's
/// "already consumed" itself. Only a backend without them refuses, with the
/// error smoke02 logged that the tests below fake. It still attests no
/// `WALLET_RESTORE`, which reconciliation no longer asks for.
#[test]
fn the_real_persister_can_record_a_consumed_report() {
    use platform_wallet::changeset::{PersistenceCapabilities, PlatformWalletPersistence};
    let fx = Fixture::new(0);
    let capabilities = fx.s.live().unwrap().store.persistence_capabilities();
    assert!(capabilities.contains(PersistenceCapabilities::ASSET_LOCK_RECONCILIATION));
    assert!(!capabilities.contains(PersistenceCapabilities::WALLET_RESTORE));
}

/// F2: a restored lock, `RecoveredFromChain` with its proof, that Platform
/// answers "already consumed" for, the library unable to record the answer
/// (a persister that does not attest reconciliation), and Platform's proved
/// state says consumed:
/// finished elsewhere, off the list and the card, settled nowhere, and so
/// after a restart, with no second apply.
#[test]
fn a_restored_lock_platform_reports_used_leaves_the_card_across_a_restart() {
    let mut fx = Fixture::new(0);
    let restored = lock(1, LockStatus::RecoveredFromChain);
    let lib = Arc::new(FakeShielded {
        locks: vec![restored.clone()],
        ..FakeShielded::default()
    });
    (lib.lib_errors.lock().unwrap()).push_back(conformance::unrecorded_consumed());
    (lib.spent_reads.lock().unwrap()).insert(restored.outpoint, SpentRead::Consumed);
    let (finished, begun) = finish(&fx, &lib, restored.outpoint);
    assert!(!begun);
    assert_eq!(finished.unwrap(), LockFinish::ReportedUsed);
    assert!(listed(&fx, &lib).unwrap().is_empty(), "off the card");
    assert!(lib.settles.lock().unwrap().is_empty(), "settled nowhere");

    reopen(&mut fx, &lib);
    assert!(listed(&fx, &lib).unwrap().is_empty(), "after a restart");
    let (again, begun) = finish(&fx, &lib, restored.outpoint);
    assert_eq!(again.unwrap(), LockFinish::ReportedUsed);
    assert!(!begun, "no lease, so no passphrase");
    assert!(lib.applied.lock().unwrap().is_empty());
}

/// F2's "Finish all": both restored locks answered "already consumed",
/// unrecorded by the library and proved consumed, count as already used,
/// none pending.
#[test]
fn finish_transfers_counts_restored_locks_platform_reports_used() {
    let fx = Fixture::new(0);
    let (a, b) = (
        lock(1, LockStatus::RecoveredFromChain),
        lock(2, LockStatus::RecoveredFromChain),
    );
    let lib = Arc::new(FakeShielded {
        locks: vec![a.clone(), b.clone()],
        ..FakeShielded::default()
    });
    for at in [a.outpoint, b.outpoint] {
        (lib.lib_errors.lock().unwrap()).push_back(conformance::unrecorded_consumed());
        lib.spent_reads
            .lock()
            .unwrap()
            .insert(at, SpentRead::Consumed);
    }
    assert_eq!(
        finish_transfers(&fx, &lib),
        super::super::FinishReport {
            resumed: 2,
            completed: 0,
            still_pending: 0,
            already_used: 2,
            by_kind: vec![locks::TransfersReport {
                kind: LockKindId::Shielded,
                resumed: 2,
                completed: 0,
                still_pending: 0,
            }],
            unread: Vec::new(),
        }
    );
    assert!(listed(&fx, &lib).unwrap().is_empty());
    assert!(lib.settles.lock().unwrap().is_empty());
}

/// Only Platform's answer for the applied outpoint finishes a restored
/// lock: another persistence failure after the signature, or "already
/// consumed" naming another outpoint, leaves it Checking; this device's own
/// lock answered "already consumed" stays Checking (SR1); an untried lock
/// stays Ready.
#[test]
fn only_the_outpoints_own_answer_finishes_a_restored_lock() {
    let fx = Fixture::new(0);
    let own = lock(1, LockStatus::InstantSendLocked);
    let (failed, misnamed, untried) = (
        lock(2, LockStatus::ChainLocked),
        lock(3, LockStatus::ChainLocked),
        lock(4, LockStatus::ChainLocked),
    );
    let lib = Arc::new(FakeShielded {
        locks: vec![own.clone(), failed.clone(), misnamed.clone(), untried],
        own: Some(HashSet::from([own.outpoint.txid])),
        ..FakeShielded::default()
    });
    check_all(&fx, &lib);
    let elsewhere = OutPoint::new(Txid::from_byte_array([0x99; 32]), 0);
    lib.lib_errors.lock().unwrap().extend([
        conformance::unrecorded_consumed(),
        PlatformWalletError::Persistence("database is locked".into()),
        PlatformWalletError::AssetLockAlreadyConsumed(elsewhere),
    ]);
    for at in [own.outpoint, failed.outpoint, misnamed.outpoint] {
        assert_eq!(finish(&fx, &lib, at).0.unwrap(), LockFinish::Checking);
    }
    assert_eq!(
        state_of(&fx, &lib),
        [
            (LockOrigin::ThisDevice, UnfinishedState::Checking),
            (LockOrigin::Restored, UnfinishedState::Checking),
            (LockOrigin::Restored, UnfinishedState::Checking),
            (LockOrigin::Restored, UnfinishedState::Ready),
        ]
    );
    assert!(lib.settles.lock().unwrap().is_empty());
}

/// BL-921: an earlier version kept Platform's unproved "already consumed"
/// as `recovery.shield.reported.<outpoint>`. That record no longer hides
/// the lock: it lists again, and leaves the card only once Platform's
/// proof says it is consumed (the apply signing, as a real one does).
#[test]
fn an_earlier_versions_unproved_report_no_longer_hides_a_shield_lock() {
    let rig = ShieldRig::new();
    let tx = conformance::transaction(0xB1, 1, 1_000_000, &rig.script);
    let row = conformance::tracked(
        &tx,
        0,
        AssetLockFundingType::AssetLockShieldedAddressTopUp,
        AssetLockStatus::RecoveredFromChain,
        true,
    );
    let at = row.out_point;
    rig.track(vec![row]);
    let appdb = rig.fx.s.live().unwrap().appdb;
    let scope = dw_appdb::local_scope(&rig.fx.wallet.to_string());
    let key = format!("recovery.shield.reported.{at}");
    appdb.set_setting_durable(&scope, &key, Some("1")).unwrap();
    let listed = rig.list().unwrap();
    assert_eq!(listed.len(), 1, "listed again: {listed:?}");
    assert_eq!(
        listed[0].state,
        UnfinishedState::Checking,
        "a restored lock"
    );

    rig.prove_spent(at, SpentRead::Consumed);
    rig.next(End::AlreadyConsumed);
    assert_eq!(rig.finish(at).0.unwrap(), LockFinish::ReportedUsed);
    assert!(rig.list().unwrap().is_empty(), "off the card once proved");
}

/// The background check over `lib`: every due lock read, one at a time.
fn check_all(fx: &Fixture, lib: &Arc<FakeShielded>) -> Vec<(OutPoint, SpentRead)> {
    let wallet = fx.wallet;
    run(fx, lib, move |s, lib| async move {
        let checks = s.hub.auto_checks.of(wallet, LockKindId::Shielded);
        auto::check_all(&ShieldLocks::new(&s, wallet, &*lib), &checks).await
    })
}

/// The restored locks the background check would read now.
fn due(fx: &Fixture, lib: &Arc<FakeShielded>) -> Vec<OutPoint> {
    let wallet = fx.wallet;
    run(fx, lib, move |s, lib| async move {
        let checks = s.hub.auto_checks.of(wallet, LockKindId::Shielded);
        auto::due(&ShieldLocks::new(&s, wallet, &*lib), &checks).await
    })
}

fn used_marks(fx: &Fixture, lib: &Arc<FakeShielded>) -> HashSet<OutPoint> {
    let wallet = fx.wallet;
    run(fx, lib, move |s, lib| async move {
        ShieldLocks::new(&s, wallet, &*lib).reported_locks().await
    })
}

fn restored(n: u8, lib: &FakeShielded, read: SpentRead) -> OutPoint {
    let at = lock(n, LockStatus::RecoveredFromChain).outpoint;
    lib.spent_reads.lock().unwrap().insert(at, read);
    at
}

/// After a restore, every restored lock reads Checking until Platform's
/// proved state is read. When it proves them all used, the background check
/// drops every one, signing and applying nothing: nothing is left to list,
/// so Home has no card.
#[test]
fn the_background_check_drops_every_restored_lock_platform_proves_used() {
    let fx = Fixture::new(0);
    let locks: Vec<_> = (1..=6)
        .map(|n| lock(n, LockStatus::RecoveredFromChain))
        .collect();
    let lib = Arc::new(FakeShielded {
        locks: locks.clone(),
        ..FakeShielded::default()
    });
    for l in &locks {
        (lib.spent_reads.lock().unwrap()).insert(l.outpoint, SpentRead::Consumed);
    }
    assert_eq!(
        state_of(&fx, &lib),
        vec![(LockOrigin::Restored, UnfinishedState::Checking); 6]
    );
    assert_eq!(due(&fx, &lib).len(), 6);

    let read = check_all(&fx, &lib);
    assert_eq!(read.len(), 6);
    assert!(read.iter().all(|(_, r)| *r == SpentRead::Consumed));
    assert!(listed(&fx, &lib).unwrap().is_empty(), "no card");
    assert!(due(&fx, &lib).is_empty(), "nothing left to check");
    assert!(lib.applied.lock().unwrap().is_empty(), "nothing applied");
    assert!(lib.settles.lock().unwrap().is_empty(), "settled nowhere");
    assert_eq!(
        used_marks(&fx, &lib),
        locks.iter().map(|l| l.outpoint).collect::<HashSet<_>>()
    );
    assert_eq!(lib.spent_asked.lock().unwrap().len(), 6, "one read each");

    let checks = fx.s.hub.auto_checks.of(fx.wallet, LockKindId::Shielded);
    checks.age(auto::RECHECK_AFTER);
    assert!(
        checks.next_wakeup() >= auto::PACE,
        "expired remembered answers must not schedule a zero-delay pass"
    );
}

/// Used, unused and unchecked restored locks together: only the unresolved
/// ones are listed (the proved unused one Ready, to finish; the one with no
/// proved answer Checking, for Check again), and the used one never is.
/// This device's own recovered lock is not the check's: it is never read.
/// Both answers are read again once they are old.
#[test]
fn the_background_check_lists_only_what_is_unresolved() {
    let fx = Fixture::new(0);
    let own = lock(4, LockStatus::RecoveredFromChain);
    let lib = Arc::new(FakeShielded {
        locks: vec![
            lock(1, LockStatus::RecoveredFromChain),
            lock(2, LockStatus::RecoveredFromChain),
            lock(3, LockStatus::RecoveredFromChain),
            own.clone(),
        ],
        own: Some(HashSet::from([own.outpoint.txid])),
        ..FakeShielded::default()
    });
    let used = restored(1, &lib, SpentRead::Consumed);
    let unused = restored(2, &lib, SpentRead::Unspent);
    let failed = restored(3, &lib, SpentRead::Unread);

    let read = check_all(&fx, &lib);
    assert_eq!(
        read,
        [
            (used, SpentRead::Consumed),
            (unused, SpentRead::Unspent),
            (failed, SpentRead::Unread),
        ]
    );
    let listed = listed(&fx, &lib).unwrap();
    let at = |l: &UnfinishedLock| OutPoint::new(l.txid.parse().unwrap(), l.vout);
    assert_eq!(
        (listed.iter())
            .map(|l| (at(l), l.origin, l.state))
            .collect::<Vec<_>>(),
        [
            (unused, LockOrigin::Restored, UnfinishedState::Ready),
            (failed, LockOrigin::Restored, UnfinishedState::Checking),
            (
                own.outpoint,
                LockOrigin::ThisDevice,
                UnfinishedState::Checking
            ),
        ]
    );
    assert!(!lib.spent_asked.lock().unwrap().contains(&own.outpoint));
    assert!(due(&fx, &lib).is_empty(), "both answers are fresh");
    assert_eq!(used_marks(&fx, &lib), HashSet::from([used]));

    age(&fx, auto::RECHECK_AFTER);
    assert_eq!(
        due(&fx, &lib),
        [unused, failed],
        "old answers are read again"
    );
    assert_eq!(
        state_of(&fx, &lib)[0],
        (LockOrigin::Restored, UnfinishedState::Ready),
        "while it is read again"
    );
    age(&fx, Duration::from_secs(60));
    assert_eq!(
        state_of(&fx, &lib)[0],
        (LockOrigin::Restored, UnfinishedState::Checking),
        "an old unused answer no longer reads Ready"
    );
}

/// Ages what the background check remembers by `by`.
fn age(fx: &Fixture, by: Duration) {
    (fx.s.hub.auto_checks)
        .of(fx.wallet, LockKindId::Shielded)
        .age(by);
}

/// A shield another device makes arrives live, its row proved by its
/// InstantSend lock, and Platform may not have taken it when it is first
/// asked. It reads Checking until a proved answer, Ready while that says
/// unused, and it is asked about again without a restart, so it leaves the
/// list once the other device used it. Nothing is signed or applied.
#[test]
fn a_shield_another_device_makes_leaves_the_list_once_it_is_used() {
    let fx = Fixture::new(0);
    let other = lock(2, LockStatus::InstantSendLocked);
    let lib = Arc::new(FakeShielded {
        locks: vec![other.clone()],
        ..FakeShielded::default()
    });
    let at = other.outpoint;
    let proves = |read| lib.spent_reads.lock().unwrap().insert(at, read);
    let states = || state_of(&fx, &lib);
    assert_eq!(
        states(),
        [(LockOrigin::Restored, UnfinishedState::Checking)]
    );

    proves(SpentRead::Unspent);
    assert_eq!(check_all(&fx, &lib), [(at, SpentRead::Unspent)]);
    assert_eq!(states(), [(LockOrigin::Restored, UnfinishedState::Ready)]);
    assert!(due(&fx, &lib).is_empty(), "the answer is fresh");

    proves(SpentRead::Consumed);
    age(&fx, auto::PUT_OFF);
    assert_eq!(
        states(),
        [(LockOrigin::Restored, UnfinishedState::Ready)],
        "it can be finished while it is asked about again"
    );
    assert_eq!(check_all(&fx, &lib), [(at, SpentRead::Consumed)]);
    assert!(listed(&fx, &lib).unwrap().is_empty());
    assert_eq!(used_marks(&fx, &lib), HashSet::from([at]));
    assert!(lib.applied.lock().unwrap().is_empty(), "nothing applied");
    assert!(lib.settles.lock().unwrap().is_empty());
}

/// A restored lock that stays unused is asked about again and again, each
/// wait twice the last and at most [`auto::RECHECK_AFTER`], and can be
/// finished in between. Once the proof is old and Platform gives no proved
/// answer, it reads Checking.
#[test]
fn an_unused_restored_shield_is_asked_about_until_it_is_finished() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded {
        locks: vec![lock(2, LockStatus::ChainLocked)],
        ..FakeShielded::default()
    });
    let at = restored(2, &lib, SpentRead::Unspent);
    let mut wait = auto::PUT_OFF;
    for _ in 0..7 {
        assert_eq!(check_all(&fx, &lib), [(at, SpentRead::Unspent)]);
        let next = (fx.s.hub.auto_checks)
            .of(fx.wallet, LockKindId::Shielded)
            .next_wakeup();
        assert!(next <= wait, "the next pass comes by itself: {next:?}");
        age(&fx, wait - Duration::from_secs(5));
        assert!(due(&fx, &lib).is_empty(), "before {wait:?}");
        assert_eq!(
            state_of(&fx, &lib),
            [(LockOrigin::Restored, UnfinishedState::Ready)]
        );
        age(&fx, Duration::from_secs(5));
        assert_eq!(due(&fx, &lib), [at], "after {wait:?}");
        wait = (wait * 2).min(auto::RECHECK_AFTER);
    }
    assert_eq!(wait, auto::RECHECK_AFTER);

    age(&fx, Duration::from_secs(60));
    (lib.spent_reads.lock().unwrap()).insert(at, SpentRead::Unread);
    assert_eq!(check_all(&fx, &lib), [(at, SpentRead::Unread)]);
    assert_eq!(
        state_of(&fx, &lib),
        [(LockOrigin::Restored, UnfinishedState::Checking)]
    );
    age(&fx, auto::PUT_OFF);
    assert_eq!(check_all(&fx, &lib), [(at, SpentRead::Unread)]);
    age(&fx, auto::PUT_OFF);
    assert!(due(&fx, &lib).is_empty(), "only the first is asked soon");

    (lib.spent_reads.lock().unwrap()).insert(at, SpentRead::Unspent);
    answer(&lib, Ok(Applied::Done));
    assert_eq!(finish(&fx, &lib, at).0.unwrap(), LockFinish::Applied);
    assert_eq!(*lib.applied.lock().unwrap(), [at]);
    assert!(listed(&fx, &lib).unwrap().is_empty());
}

/// Platform does not answer after it proved a restored lock unused: the lock
/// stays Ready until eleven minutes after the proof, asked about less and
/// less often, and then reads Checking, which a pass of its own tells. A
/// balance that moves ends it at once.
#[test]
fn an_unused_shield_stays_ready_while_platform_is_silent() {
    for moves in [false, true] {
        let fx = Fixture::new(0);
        let lib = Arc::new(FakeShielded {
            locks: vec![lock(2, LockStatus::InstantSendLocked)],
            ..FakeShielded::default()
        });
        let at = restored(2, &lib, SpentRead::Unspent);
        assert_eq!(check_all(&fx, &lib), [(at, SpentRead::Unspent)]);
        (lib.spent_reads.lock().unwrap()).insert(at, SpentRead::Unread);
        let checks = fx.s.hub.auto_checks.of(fx.wallet, LockKindId::Shielded);
        let (ready, checking) = (UnfinishedState::Ready, UnfinishedState::Checking);
        let reads = |state, why: &str| {
            assert_eq!(
                state_of(&fx, &lib),
                [(LockOrigin::Restored, state)],
                "{why}"
            );
        };

        for wait in [30, 60, 120, 240] {
            age(&fx, Duration::from_secs(wait));
            assert_eq!(check_all(&fx, &lib), [(at, SpentRead::Unread)], "{wait}");
            reads(ready, "no answer takes nothing back");
            assert!(due(&fx, &lib).is_empty());
        }
        if moves {
            (fx.s.hub.auto_checks).balance_moved(fx.wallet, LockKindId::Shielded);
            reads(checking, "it may be what came");
            assert_eq!(due(&fx, &lib), [at], "asked about at once");
            continue;
        }
        let left = checks.next_wakeup();
        assert!(
            left <= Duration::from_secs(210) && left > Duration::from_secs(150),
            "a pass comes when the proof is too old: {left:?}"
        );
        age(&fx, Duration::from_secs(200));
        reads(ready, "650 seconds after the proof");
        age(&fx, Duration::from_secs(10));
        reads(checking, "660 seconds after the proof");
    }
}

/// Platform was away for so long that an unused lock reads Checking: the first
/// sync pass that reaches it again has the lock asked about, and it is Ready
/// without the ten minutes' wait.
#[test]
fn an_unused_shield_is_ready_again_once_platform_is_back() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded {
        locks: vec![lock(2, LockStatus::InstantSendLocked)],
        ..FakeShielded::default()
    });
    let at = restored(2, &lib, SpentRead::Unread);
    let passed = |reached| (fx.s.hub.auto_checks).passed(fx.wallet, LockKindId::Shielded, reached);
    passed(false);
    assert_eq!(check_all(&fx, &lib), [(at, SpentRead::Unread)]);
    age(&fx, Duration::from_secs(150));
    assert!(due(&fx, &lib).is_empty());

    (lib.spent_reads.lock().unwrap()).insert(at, SpentRead::Unspent);
    assert!(passed(true), "the hosts read the list again");
    assert_eq!(check_all(&fx, &lib), [(at, SpentRead::Unspent)]);
    assert_eq!(
        state_of(&fx, &lib),
        [(LockOrigin::Restored, UnfinishedState::Ready)]
    );
}

/// The other device uses its lock right after Platform said it is unused:
/// once its note is in the balance, the lock no longer counts as on its way,
/// and it is asked about at once.
#[test]
fn a_shield_that_arrived_is_asked_about_at_once() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded {
        locks: vec![lock(2, LockStatus::InstantSendLocked)],
        ..FakeShielded::default()
    });
    let at = restored(2, &lib, SpentRead::Unspent);
    for _ in 0..3 {
        check_all(&fx, &lib);
        age(&fx, auto::RECHECK_AFTER);
    }
    check_all(&fx, &lib);
    assert!(due(&fx, &lib).is_empty());

    (lib.spent_reads.lock().unwrap()).insert(at, SpentRead::Consumed);
    (fx.s.hub.auto_checks).balance_moved(fx.wallet, LockKindId::Shielded);
    assert_eq!(
        state_of(&fx, &lib),
        [(LockOrigin::Restored, UnfinishedState::Checking)]
    );
    assert_eq!(check_all(&fx, &lib), [(at, SpentRead::Consumed)]);
    assert!(listed(&fx, &lib).unwrap().is_empty());
}

/// An unrelated note, and then a read with no answer: the unused lock is
/// asked about again after [`auto::PUT_OFF`], not ten minutes later.
#[test]
fn a_failed_read_after_the_balance_moved_is_made_again_soon() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded {
        locks: vec![lock(2, LockStatus::InstantSendLocked)],
        ..FakeShielded::default()
    });
    let at = restored(2, &lib, SpentRead::Unspent);
    check_all(&fx, &lib);
    (fx.s.hub.auto_checks).balance_moved(fx.wallet, LockKindId::Shielded);
    (lib.spent_reads.lock().unwrap()).insert(at, SpentRead::Unread);
    assert_eq!(check_all(&fx, &lib), [(at, SpentRead::Unread)]);
    age(&fx, auto::PUT_OFF);
    (lib.spent_reads.lock().unwrap()).insert(at, SpentRead::Unspent);
    assert_eq!(check_all(&fx, &lib), [(at, SpentRead::Unspent)]);
    assert_eq!(
        state_of(&fx, &lib),
        [(LockOrigin::Restored, UnfinishedState::Ready)]
    );
}

/// The balance moved while Platform was asked: an "unused" from before the
/// other device's apply is not kept, and the lock is asked about again.
#[test]
fn an_unused_answer_from_before_the_balance_moved_is_not_kept() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded {
        locks: vec![lock(2, LockStatus::InstantSendLocked)],
        ..FakeShielded::default()
    });
    let at = restored(2, &lib, SpentRead::Unspent);
    let wallet = fx.wallet;
    let moves = Arc::downgrade(&fx.s);
    *lib.spent_probe.lock().unwrap() = Some(Box::new(move || {
        let s = moves.upgrade().unwrap();
        (s.hub.auto_checks).balance_moved(wallet, LockKindId::Shielded);
    }));
    let first = run(&fx, &lib, move |s, lib| async move {
        let checks = s.hub.auto_checks.of(wallet, LockKindId::Shielded);
        auto::check_next(&ShieldLocks::new(&s, wallet, &*lib), &checks).await
    });
    assert_eq!(first, Some((at, SpentRead::Unspent)));
    assert_eq!(
        state_of(&fx, &lib),
        [(LockOrigin::Restored, UnfinishedState::Checking)]
    );
    assert_eq!(due(&fx, &lib), [at]);

    (lib.spent_reads.lock().unwrap()).insert(at, SpentRead::Consumed);
    assert_eq!(check_all(&fx, &lib), [(at, SpentRead::Consumed)]);
    assert!(listed(&fx, &lib).unwrap().is_empty());
}

/// Platform is silent while the check asks it again about an unused lock: a
/// payment from Shielded and a new shield pressed meanwhile sign at once, and
/// what the check had read before a finish is not kept after it.
#[test]
fn a_payment_does_not_wait_for_the_background_check() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded {
        locks: vec![lock(2, LockStatus::ChainLocked)],
        ..FakeShielded::default()
    });
    *lib.funder.lock().unwrap() = Some((Arc::downgrade(&fx.s), fx.wallet));
    let at = restored(2, &lib, SpentRead::Unspent);
    check_all(&fx, &lib);
    age(&fx, auto::PUT_OFF);
    assert_eq!(due(&fx, &lib), [at]);

    lib.spent_hangs.store(true, Ordering::SeqCst);
    let asked = lib.spent_asked.lock().unwrap().len();
    let wallet = fx.wallet;
    let (s, silent) = (Arc::clone(&fx.s), Arc::clone(&lib));
    let repeat = fx.s.rt.spawn(async move {
        let checks = s.hub.auto_checks.of(wallet, LockKindId::Shielded);
        auto::check_next(&ShieldLocks::new(&s, wallet, &*silent), &checks).await
    });
    let began = std::time::Instant::now();
    while lib.spent_asked.lock().unwrap().len() == asked {
        assert!(began.elapsed() < Duration::from_secs(30), "no read");
        std::thread::sleep(Duration::from_millis(5));
    }

    const AT_ONCE: Duration = Duration::from_secs(10);
    let grant = fx.flow(FlowKind::ShieldedSpend, vec![fx.grant(10 * NOTE)]);
    run(&fx, &lib, move |s, lib| async move {
        let options = crate::platform::ShieldedSendOptions {
            confirm_unrecorded: false,
            tip: None,
            invoice: None,
            accept_earlier: Vec::new(),
        };
        let to = payee_text();
        let sent = pool::send(&s, wallet, &*lib, (&to, NOTE / 2), None, &grant, options);
        tokio::time::timeout(AT_ONCE, sent).await
    })
    .expect("the payment did not wait")
    .unwrap();
    answer(&lib, Ok(Applied::Done));
    let grant = shield_grant(&fx, 2_000_000);
    run(&fx, &lib, move |s, lib| async move {
        let amount = FundAmount::Duffs { duffs: 1_000_000 };
        let shield = pool::shield(&s, wallet, &*lib, amount, &grant);
        tokio::time::timeout(AT_ONCE, shield).await
    })
    .expect("the shield did not wait")
    .unwrap();
    assert!(!repeat.is_finished(), "Platform was silent all along");
    repeat.abort();
}

/// Platform's answer comes after this device finished the lock, after an
/// apply of its own that may have executed, or after the lock was proved used:
/// it is dropped, whatever it says. A finished or used lock stays off the
/// list, so nothing counts twice, and one that may have executed stays listed.
#[test]
fn an_answer_that_comes_after_a_finish_is_dropped() {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Meanwhile {
        Finished,
        MayHaveExecuted,
        ProvedUsed,
    }
    for meanwhile in [
        Meanwhile::Finished,
        Meanwhile::MayHaveExecuted,
        Meanwhile::ProvedUsed,
    ] {
        for answer_then in [SpentRead::Unspent, SpentRead::Consumed, SpentRead::Unread] {
            let case = format!("{meanwhile:?}, then {answer_then:?}");
            let fx = Fixture::new(0);
            let lib = Arc::new(FakeShielded {
                locks: vec![lock(2, LockStatus::ChainLocked)],
                ..FakeShielded::default()
            });
            let at = restored(2, &lib, SpentRead::Unspent);
            let (wallet, grant) = (fx.wallet, shield_grant(&fx, 1));
            answer(
                &lib,
                match meanwhile {
                    Meanwhile::MayHaveExecuted => Ok(Applied::Unknown),
                    _ => Ok(Applied::Done),
                },
            );
            let (s, during) = (Arc::downgrade(&fx.s), Arc::downgrade(&lib));
            *lib.spent_probe.lock().unwrap() = Some(Box::new(move || {
                let (s, lib) = (s.upgrade().unwrap(), during.upgrade().unwrap());
                let work = std::thread::spawn(move || {
                    let rt = s.rt.clone();
                    rt.block_on(async {
                        if meanwhile == Meanwhile::ProvedUsed {
                            let kind = LockKindId::Shielded;
                            locks::record(&s, wallet, kind, Mark::Used, at).await;
                        } else {
                            let begun = Arc::new(AtomicBool::new(false));
                            let lease = lease_of(&s, wallet, grant, begun);
                            let kind = ShieldLocks::new(&s, wallet, &*lib);
                            locks::finish(&kind, at, lease).await.unwrap();
                        }
                    });
                    lib.spent_reads.lock().unwrap().insert(at, answer_then);
                });
                work.join().unwrap();
            }));
            assert_eq!(check_all(&fx, &lib), [(at, answer_then)], "{case}");

            let expected = match meanwhile {
                Meanwhile::MayHaveExecuted => {
                    vec![(LockOrigin::Restored, UnfinishedState::Checking)]
                }
                _ => vec![],
            };
            assert_eq!(state_of(&fx, &lib), expected, "{case}");
            let used = match meanwhile {
                Meanwhile::ProvedUsed => HashSet::from([at]),
                _ => HashSet::new(),
            };
            assert_eq!(used_marks(&fx, &lib), used, "{case}");
            let applied = usize::from(meanwhile != Meanwhile::ProvedUsed);
            assert_eq!(lib.applied.lock().unwrap().len(), applied, "{case}");
            let checks = fx.s.hub.auto_checks.of(wallet, LockKindId::Shielded);
            assert!(checks.unspent().is_empty(), "{case}");
        }
    }
}

/// One pass waits at a time: a later one is not waited for, a sooner one
/// takes its place, and only the one that holds wakes the check.
#[test]
fn one_background_pass_is_waited_for() {
    let checks = auto::KindChecks::default();
    let now = std::time::Instant::now();
    let [soon, later] = [10, 20].map(|s| now + Duration::from_secs(s));
    assert!(checks.wakes_at(later));
    assert!(!checks.wakes_at(later), "one already waits");
    assert!(checks.wakes_at(soon));
    assert!(checks.woke(soon));
    assert!(!checks.woke(later), "its place was taken");
    assert!(checks.wakes_at(later));
}

/// A store an earlier version left with another device's shield in it, its
/// row proved and listed Ready, heals by itself: once Platform is asked, the
/// used lock leaves the list, also after a restart.
#[test]
fn a_store_that_lists_another_devices_used_shield_heals_by_itself() {
    for status in [
        AssetLockStatus::InstantSendLocked,
        AssetLockStatus::ChainLocked,
    ] {
        let mut fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let row = TrackedAssetLock {
            status: status.clone(),
            ..restored_row(&lock_transaction(6), 0)
        };
        let at = row.out_point;
        fx.engine.block_on(lib.track(row, true));
        (lib.spent_reads.lock().unwrap()).insert(at, SpentRead::Consumed);
        assert_eq!(
            state_of(&fx, &lib),
            [(LockOrigin::Restored, UnfinishedState::Checking)],
            "{status:?}"
        );
        assert_eq!(check_all(&fx, &lib), [(at, SpentRead::Consumed)]);
        assert!(listed(&fx, &lib).unwrap().is_empty(), "{status:?}");
        reopen(&mut fx, &lib);
        assert!(listed(&fx, &lib).unwrap().is_empty(), "{status:?}");
        assert!(check_all(&fx, &lib).is_empty(), "{status:?}");
    }
}

/// This device's own proved shield stays Ready, and the check never reads it.
#[test]
fn the_background_check_leaves_this_devices_proved_shield_ready() {
    let fx = Fixture::new(0);
    for status in [LockStatus::InstantSendLocked, LockStatus::ChainLocked] {
        let own = lock(3, status);
        let lib = Arc::new(FakeShielded {
            locks: vec![own.clone()],
            own: Some(HashSet::from([own.outpoint.txid])),
            ..FakeShielded::default()
        });
        assert_eq!(
            state_of(&fx, &lib),
            [(LockOrigin::ThisDevice, UnfinishedState::Ready)]
        );
        assert!(check_all(&fx, &lib).is_empty());
        assert!(lib.spent_asked.lock().unwrap().is_empty());
    }
}

/// A check with no proved answer keeps the lock held as before: Checking,
/// recorded nowhere, its value counted nowhere. Check again is its way out:
/// it reads Platform again, before any lease, and once Platform proves the
/// lock used it leaves the list.
#[test]
fn a_failed_check_keeps_the_lock_held_with_check_again() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded {
        locks: vec![lock(1, LockStatus::RecoveredFromChain)],
        ..FakeShielded::default()
    });
    let at = restored(1, &lib, SpentRead::Unread);
    assert_eq!(check_all(&fx, &lib), [(at, SpentRead::Unread)]);
    assert_eq!(
        state_of(&fx, &lib),
        [(LockOrigin::Restored, UnfinishedState::Checking)]
    );
    assert!(used_marks(&fx, &lib).is_empty());
    assert!(lib.settles.lock().unwrap().is_empty());

    let (again, begun) = finish(&fx, &lib, at);
    assert_eq!(again.unwrap(), LockFinish::Checking);
    assert!(!begun, "no lease while Platform gives no proved answer");
    assert!(lib.applied.lock().unwrap().is_empty());

    lib.spent_reads
        .lock()
        .unwrap()
        .insert(at, SpentRead::Consumed);
    let (again, begun) = finish(&fx, &lib, at);
    assert_eq!(again.unwrap(), LockFinish::ReportedUsed);
    assert!(!begun);
    assert!(listed(&fx, &lib).unwrap().is_empty());
}

/// While Platform gives no proved answer, the background check stops after
/// three reads in a row: the locks it did not read stay Checking with Check
/// again at once, instead of waiting behind a read each.
#[test]
fn the_background_check_stops_after_three_unanswered_reads() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded {
        locks: (1..=5)
            .map(|n| lock(n, LockStatus::RecoveredFromChain))
            .collect(),
        ..FakeShielded::default()
    });
    for n in 1..=5 {
        restored(n, &lib, SpentRead::Unread);
    }
    let read = check_all(&fx, &lib);
    assert_eq!(read.len(), auto::UNREAD_IN_A_ROW as usize);
    assert_eq!(lib.spent_asked.lock().unwrap().len(), 3, "two never read");
    assert!(due(&fx, &lib).is_empty());
    assert_eq!(
        state_of(&fx, &lib),
        vec![(LockOrigin::Restored, UnfinishedState::Checking); 5]
    );
    assert!(used_marks(&fx, &lib).is_empty());
}

/// A check stopped part way (the app closed) resumes after a restart with
/// what it had not read: a lock it found used is not read again, and a lock
/// finished after it is read by neither check nor applied twice.
#[test]
fn an_interrupted_check_resumes_after_a_restart_without_redoing_any() {
    let mut fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded {
        locks: (1..=3)
            .map(|n| lock(n, LockStatus::RecoveredFromChain))
            .collect(),
        ..FakeShielded::default()
    });
    let a = restored(1, &lib, SpentRead::Consumed);
    let b = restored(2, &lib, SpentRead::Consumed);
    let c = restored(3, &lib, SpentRead::Unspent);
    let wallet = fx.wallet;
    let first = run(&fx, &lib, move |s, lib| async move {
        let checks = s.hub.auto_checks.of(wallet, LockKindId::Shielded);
        auto::check_next(&ShieldLocks::new(&s, wallet, &*lib), &checks).await
    });
    assert_eq!(first, Some((a, SpentRead::Consumed)));

    reopen(&mut fx, &lib);
    assert_eq!(due(&fx, &lib), [b, c], "the used lock is kept across it");
    assert_eq!(
        check_all(&fx, &lib),
        [(b, SpentRead::Consumed), (c, SpentRead::Unspent)]
    );
    assert_eq!(*lib.spent_asked.lock().unwrap(), [a, b, c]);
    assert_eq!(
        state_of(&fx, &lib),
        [(LockOrigin::Restored, UnfinishedState::Ready)]
    );

    answer(&lib, Ok(Applied::Done));
    assert_eq!(finish(&fx, &lib, c).0.unwrap(), LockFinish::Applied);
    reopen(&mut fx, &lib);
    assert!(due(&fx, &lib).is_empty());
    assert!(check_all(&fx, &lib).is_empty());
    assert_eq!(*lib.applied.lock().unwrap(), [c], "applied once");
    assert_eq!(*lib.settles.lock().unwrap(), [c.txid]);
    assert!(listed(&fx, &lib).unwrap().is_empty());
}

/// A manual Check again racing the background check never finishes a lock
/// twice, in either order: both run under the kind's wallet lock, the check
/// reads the lock's standing again there and applies nothing, and the
/// finish reads Platform before it applies. A lock Platform proves used is
/// applied by neither.
#[test]
fn check_again_racing_the_background_check_finishes_each_lock_once() {
    let fx = Fixture::new(0);
    let rounds: Vec<_> = (1..=8)
        .map(|n| lock(n, LockStatus::RecoveredFromChain))
        .collect();
    let lib = Arc::new(FakeShielded {
        locks: rounds.clone(),
        ..FakeShielded::default()
    });
    let wallet = fx.wallet;
    for (i, l) in rounds.iter().enumerate() {
        let at = l.outpoint;
        let used = i % 4 == 3;
        let read = if used {
            SpentRead::Consumed
        } else {
            SpentRead::Unspent
        };
        lib.spent_reads.lock().unwrap().insert(at, read);
        if !used {
            answer(&lib, Ok(Applied::Done));
        }
        let grant = shield_grant(&fx, 1);
        let begun = Arc::new(AtomicBool::new(false));
        let asked = Arc::clone(&begun);
        let first_check = i % 2 == 0;
        let (finished, _) = run(&fx, &lib, move |s, lib| async move {
            let checks = s.hub.auto_checks.of(wallet, LockKindId::Shielded);
            let kind = ShieldLocks::new(&s, wallet, &*lib);
            let manual = ShieldLocks::new(&s, wallet, &*lib);
            let check = async {
                if !first_check {
                    tokio::task::yield_now().await;
                }
                auto::check_next(&kind, &checks).await
            };
            let again = async {
                if first_check {
                    tokio::task::yield_now().await;
                }
                locks::finish(&manual, at, lease_of(&s, wallet, grant, asked)).await
            };
            let (checked, finished) = tokio::join!(check, again);
            (finished, checked)
        });
        let expected = if used {
            LockFinish::ReportedUsed
        } else {
            LockFinish::Applied
        };
        assert_eq!(finished.unwrap(), expected, "round {i}");
        let applied = lib.applied.lock().unwrap().clone();
        assert_eq!(
            applied.iter().filter(|x| **x == at).count(),
            usize::from(!used),
            "round {i}: applied at most once"
        );
        assert_eq!(begun.load(Ordering::SeqCst), !used, "round {i}");
        assert!(
            !listed(&fx, &lib)
                .unwrap()
                .iter()
                .any(|x| x.txid == at.txid.to_string()),
            "round {i}: finished"
        );
    }
    assert!(due(&fx, &lib).is_empty());
    assert!(check_all(&fx, &lib).is_empty(), "nothing left to read");
    assert_eq!(
        lib.applied.lock().unwrap().len(),
        6,
        "each unused lock once"
    );
}

/// #1717: a restore reads a shield mined before its ChainLock back with no
/// proof (`Broadcast`). Platform's proved state, read with no lease and no
/// signature, shows its outpoint used: it is no pending shield (no "not
/// applied yet" card, no "Sending…" lock row, no block on a new shield) and
/// it leaves the unfinished transfers for good, applied and waited for
/// nowhere.
#[test]
fn a_restore_reads_a_shield_platform_already_applied_as_finished() {
    let fx = Fixture::new(0);
    let applied = lock(2, LockStatus::Broadcast);
    let lib = Arc::new(FakeShielded {
        locks: vec![applied.clone()],
        ..FakeShielded::default()
    });
    (lib.spent_reads.lock().unwrap()).insert(applied.outpoint, SpentRead::Consumed);
    assert!(pending_of(&fx, &lib).is_empty(), "no pending shield");
    let wallet = fx.wallet;
    run(&fx, &lib, move |s, lib| async move {
        pool::shield_quote(&s, wallet, &*lib, 1_000_000)
            .await
            .map(drop)
    })
    .unwrap();
    assert_eq!(
        state_of(&fx, &lib),
        [(LockOrigin::Restored, UnfinishedState::Checking)]
    );

    assert_eq!(
        check_all(&fx, &lib),
        [(applied.outpoint, SpentRead::Consumed)]
    );
    assert!(listed(&fx, &lib).unwrap().is_empty(), "no card");
    assert!(pending_of(&fx, &lib).is_empty());
    assert_eq!(used_marks(&fx, &lib), HashSet::from([applied.outpoint]));
    assert!(lib.applied.lock().unwrap().is_empty(), "nothing applied");
    assert!(lib.settles.lock().unwrap().is_empty(), "settled nowhere");
    assert_eq!(
        lib.proof_waits.load(Ordering::SeqCst),
        0,
        "no proof waited for"
    );

    // A later resume may give the library's row a proof (`ChainLocked`): it
    // is still no pending shield, and its used mark keeps it off the card.
    let upgraded = Arc::new(FakeShielded {
        locks: vec![LockInfo {
            status: LockStatus::ChainLocked,
            ..applied.clone()
        }],
        ..FakeShielded::default()
    });
    assert!(pending_of(&fx, &upgraded).is_empty());
    assert!(listed(&fx, &upgraded).unwrap().is_empty());
}

/// A restored shield with no proof that Platform proves unused still lists,
/// Ready, and its Finish waits for the proof and applies the same outpoint,
/// once, funding nothing.
#[test]
fn a_restored_shield_platform_has_not_applied_is_finished_once_its_proof_comes() {
    let fx = Fixture::new(0);
    let open = lock(3, LockStatus::Broadcast);
    let lib = Arc::new(FakeShielded {
        locks: vec![open.clone()],
        ..FakeShielded::default()
    });
    (lib.spent_reads.lock().unwrap()).insert(open.outpoint, SpentRead::Unspent);
    assert_eq!(check_all(&fx, &lib), [(open.outpoint, SpentRead::Unspent)]);
    assert_eq!(
        state_of(&fx, &lib),
        [(LockOrigin::Restored, UnfinishedState::Ready)]
    );

    let (waiting, begun) = finish(&fx, &lib, open.outpoint);
    assert_eq!(waiting.unwrap(), LockFinish::ProofWaiting);
    assert!(!begun, "no lease before the proof");
    assert!(lib.applied.lock().unwrap().is_empty());

    lib.proof_comes.store(true, Ordering::SeqCst);
    answer(&lib, Ok(Applied::Done));
    let before = funding_counts(&lib);
    let (finished, begun) = finish(&fx, &lib, open.outpoint);
    assert_eq!(finished.unwrap(), LockFinish::Applied);
    assert!(begun);
    assert_eq!(*lib.applied.lock().unwrap(), [open.outpoint]);
    assert_eq!(*lib.settles.lock().unwrap(), [open.outpoint.txid]);
    assert_no_funding(&lib, before);
    assert!(listed(&fx, &lib).unwrap().is_empty());
    assert!(pending_of(&fx, &lib).is_empty());
}

/// Finish (or Check again) of a restored shield Platform already used, before
/// the background check read it: Platform's proved read answers at once, the
/// lock is kept used and leaves the card, which says so ("reported used").
/// Nothing is signed, applied or waited for.
#[test]
fn finishing_a_restored_shield_platform_already_used_settles_it_without_a_resubmit() {
    let fx = Fixture::new(0);
    let used = lock(4, LockStatus::Broadcast);
    let lib = Arc::new(FakeShielded {
        locks: vec![used.clone()],
        ..FakeShielded::default()
    });
    (lib.spent_reads.lock().unwrap()).insert(used.outpoint, SpentRead::Consumed);
    lib.proof_comes.store(true, Ordering::SeqCst);
    answer(&lib, Ok(Applied::Done));

    let (finished, begun) = finish(&fx, &lib, used.outpoint);
    assert_eq!(finished.unwrap(), LockFinish::ReportedUsed);
    assert!(!begun, "no lease");
    assert!(lib.applied.lock().unwrap().is_empty(), "not applied again");
    assert_eq!(lib.proof_waits.load(Ordering::SeqCst), 0, "no proof wait");
    assert!(listed(&fx, &lib).unwrap().is_empty(), "off the card");
    assert_eq!(used_marks(&fx, &lib), HashSet::from([used.outpoint]));

    let (wallet, grant) = (fx.wallet, shield_grant(&fx, 1));
    let txid = used.outpoint.txid.to_string();
    let resumed = run(&fx, &lib, move |s, lib| async move {
        pool::resume(&s, wallet, &*lib, &txid, &grant).await
    });
    assert_eq!(
        code(resumed),
        "invalid_argument",
        "no pending shield to resume"
    );
    assert!(lib.applied.lock().unwrap().is_empty());
}

/// Platform gives no proved answer for a restored shield with no proof: it
/// stays listed Checking (Check again), and neither the background check nor
/// a finish signs, applies or waits for anything.
#[test]
fn an_unverifiable_platform_read_keeps_a_restored_shield_checking() {
    let fx = Fixture::new(0);
    let unknown = lock(5, LockStatus::Broadcast);
    let lib = Arc::new(FakeShielded {
        locks: vec![unknown.clone()],
        ..FakeShielded::default()
    });
    (lib.spent_reads.lock().unwrap()).insert(unknown.outpoint, SpentRead::Unread);
    lib.proof_comes.store(true, Ordering::SeqCst);
    answer(&lib, Ok(Applied::Done));

    assert_eq!(
        check_all(&fx, &lib),
        [(unknown.outpoint, SpentRead::Unread)]
    );
    assert_eq!(
        state_of(&fx, &lib),
        [(LockOrigin::Restored, UnfinishedState::Checking)]
    );
    let (finished, begun) = finish(&fx, &lib, unknown.outpoint);
    assert_eq!(finished.unwrap(), LockFinish::Checking);
    assert!(!begun, "no lease");
    assert!(lib.applied.lock().unwrap().is_empty(), "nothing submitted");
    assert_eq!(lib.proof_waits.load(Ordering::SeqCst), 0);
    assert!(used_marks(&fx, &lib).is_empty());
    assert_eq!(
        state_of(&fx, &lib),
        [(LockOrigin::Restored, UnfinishedState::Checking)]
    );
    assert!(pending_of(&fx, &lib).is_empty());
}

/// A shield lock of another install that a restore read back from the chain
/// before its block's ChainLock: `Broadcast` with no proof, as the library
/// reconstructs it, until a later ChainLock promotes it.
fn reconstructed_row(n: u8) -> TrackedAssetLock {
    TrackedAssetLock {
        proof: None,
        status: AssetLockStatus::Broadcast,
        ..restored_row(&lock_transaction(n), 0)
    }
}

/// A shield of 1,000,000 duffs on `lib`, under a grant of its own.
fn shield_now(fx: &Fixture, lib: &Arc<FakeShielded>) -> Result<(), ShieldedError> {
    let (wallet, grant) = (fx.wallet, shield_grant(fx, 2_000_000));
    run(fx, lib, move |s, lib| async move {
        let amount = FundAmount::Duffs { duffs: 1_000_000 };
        pool::shield(&s, wallet, &*lib, amount, &grant)
            .await
            .map(drop)
    })
}

/// What the funding gate answers the wallet's first shield step now.
fn shield_gate(fx: &Fixture) -> Option<FundingBlock> {
    fx.s.leases.funding_block(fx.wallet, "shield/0/funding")
}

/// Whether the funding gate's own snapshot admits the first shield step
/// within a few seconds, without a funding call refreshing it.
fn shield_gate_opens(fx: &Fixture, lib: &Arc<FakeShielded>) -> bool {
    let wallet = fx.wallet;
    run(fx, lib, move |s, _| async move {
        for _ in 0..500 {
            if s.leases.funding_block(wallet, "shield/0/funding").is_none() {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        false
    })
}

/// After a restore, a shield of another install that the background check
/// proved used up on Platform is final on Core: nothing is left to send
/// and its inputs are spent. It no longer holds a new shield as
/// "will be sent", also after a Core send right before the shield (the
/// wallet's next changeset reads the rows again). Before the check it does.
#[test]
fn a_restored_lock_platform_proved_used_does_not_hold_a_new_shield() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let row = reconstructed_row(6);
    let at = row.out_point;
    fx.engine.block_on(lib.track(row, true));
    assert!(fx.engine.block_on(fx.s.leases.refresh_funding(fx.wallet)));
    assert_eq!(
        shield_gate(&fx),
        Some(FundingBlock::Row(ArtifactId::from_txid(&at.txid)))
    );
    assert_eq!(code(shield_now(&fx, &lib)), "platform.will_be_sent");
    assert!(lib.funded.lock().unwrap().is_empty(), "nothing funded");

    lib.spent_reads
        .lock()
        .unwrap()
        .insert(at, SpentRead::Consumed);
    assert_eq!(check_all(&fx, &lib), [(at, SpentRead::Consumed)]);
    assert!(shield_gate_opens(&fx, &lib), "{:?}", shield_gate(&fx));

    assert!(fx.engine.block_on(fx.s.leases.refresh_funding(fx.wallet)));
    assert_eq!(shield_gate(&fx), None);
    answer(&lib, Ok(Applied::Done));
    shield_now(&fx, &lib).unwrap();
    assert_eq!(lib.funded.lock().unwrap().len(), 1, "the new shield's lock");
}

/// A restored lock with no proved answer may still be sent: it holds a new
/// shield, named, while one Platform proved used up beside it does not.
/// Once the catch-up resumed it, the shield goes ahead.
#[test]
fn a_restored_lock_with_no_proved_answer_still_holds_a_new_shield() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let (used, open) = (
        reconstructed_row(6).out_point,
        reconstructed_row(7).out_point,
    );
    for n in [6, 7] {
        fx.engine.block_on(lib.track(reconstructed_row(n), true));
    }
    lib.spent_reads
        .lock()
        .unwrap()
        .insert(used, SpentRead::Consumed);
    lib.spent_reads
        .lock()
        .unwrap()
        .insert(open, SpentRead::Unread);
    let mut read = check_all(&fx, &lib);
    read.sort_by_key(|(at, _)| *at);
    let mut expected = vec![(used, SpentRead::Consumed), (open, SpentRead::Unread)];
    expected.sort_by_key(|(at, _)| *at);
    assert_eq!(read, expected);
    assert!(fx.engine.block_on(fx.s.leases.refresh_funding(fx.wallet)));

    assert_eq!(
        shield_gate(&fx),
        Some(FundingBlock::Row(ArtifactId::from_txid(&open.txid)))
    );
    assert_eq!(code(shield_now(&fx, &lib)), "platform.will_be_sent");
    assert!(lib.funded.lock().unwrap().is_empty(), "nothing funded");

    fx.s.leases.note_resumed(fx.wallet, open.txid);
    assert_eq!(shield_gate(&fx), None);
    answer(&lib, Ok(Applied::Done));
    shield_now(&fx, &lib).unwrap();
    assert_eq!(lib.funded.lock().unwrap().len(), 1);
}

/// A restored lock proved used up by the Core → Platform address check
/// (type 4's record) holds no shield either: the gate reads both kinds.
#[test]
fn a_restored_lock_proved_used_by_the_address_check_does_not_hold_a_shield() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let row = reconstructed_row(8);
    let at = row.out_point;
    fx.engine.block_on(lib.track(row, true));
    assert!(fx.engine.block_on(fx.s.leases.refresh_funding(fx.wallet)));
    assert_eq!(
        shield_gate(&fx),
        Some(FundingBlock::Row(ArtifactId::from_txid(&at.txid)))
    );
    let wallet = fx.wallet;
    run(&fx, &lib, move |s, _| async move {
        locks::record(&s, wallet, LockKindId::PlatformAddress, Mark::Used, at).await;
    });
    assert!(shield_gate_opens(&fx, &lib), "{:?}", shield_gate(&fx));
    answer(&lib, Ok(Applied::Done));
    shield_now(&fx, &lib).unwrap();
    assert_eq!(lib.funded.lock().unwrap().len(), 1);
}
