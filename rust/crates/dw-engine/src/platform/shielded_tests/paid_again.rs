//! Finishing a payment whose recipient was paid again since
//! (`earlier_payment.rs`): what its status says, what an approval covers, and
//! that a refusal sends nothing and keeps it.

use dw_appdb::dispatch::ArtifactStatus;

use super::super::earlier_payment::{GLANCE, LOOK};
use super::super::errors::ShieldedError;
use super::super::shielded::{
    EarlierState, FinishReview, PaidSince, PaymentArrival, PendingShield, ShieldOutcome,
    ShieldPayee,
};
use super::earlier::{AMOUNT, BOTH, By, answer, journaled, pay, standing, unanswered};
use super::*;

/// The open payment by `at` as the status lists it.
pub(super) fn listed(fx: &Fixture, lib: &Arc<FakeShielded>, at: OutPoint) -> PendingShield {
    let wallet = fx.wallet;
    let status = run(fx, lib, move |s, lib| async move {
        let status = pool::status(&*lib).await.unwrap();
        pool::marked_status(&s, wallet, &*lib, status).await
    });
    (status.unwrap().pending_shields.into_iter())
        .find(|p| p.txid == at.txid.to_string())
        .unwrap()
}

fn approval(fx: &Fixture, plan: Option<[u8; 32]>) -> String {
    payment_grant(&fx.s, fx.wallet, 1, plan)
}

type Finished = Result<ShieldOutcome, &'static str>;

/// Finish of the payment by `at` under `grant`; its approval is used exactly
/// when it is sent.
fn finish(fx: &Fixture, lib: &Arc<FakeShielded>, at: OutPoint, grant: &str) -> Finished {
    *lib.applies.lock().unwrap() = Some(Ok(Applied::Done));
    let sent = || lib.recipients.lock().unwrap().len();
    let (wallet, before, given) = (fx.wallet, sent(), grant.to_owned());
    let done = run(fx, lib, move |s, lib| async move {
        pool::resume(&s, wallet, &*lib, &at.txid.to_string(), &given).await
    });
    let sends = done.as_ref().is_ok_and(|done| !done.used_before);
    assert_eq!(sent() - before, usize::from(sends), "{done:?}");
    let unused = fx.s.vault.grant_was_asked(grant).is_ok();
    assert_eq!(unused, !sends, "the approval of {done:?}");
    done.map_err(|e| e.code())
}

/// The review a Finish under `grant` is refused with, which is what the status
/// says; the approval is not used.
fn refused(fx: &Fixture, lib: &Arc<FakeShielded>, at: OutPoint, grant: &str) -> FinishReview {
    let (wallet, given) = (fx.wallet, grant.to_owned());
    let done = run(fx, lib, move |s, lib| async move {
        pool::resume(&s, wallet, &*lib, &at.txid.to_string(), &given).await
    });
    assert!(fx.s.vault.grant_was_asked(grant).is_ok());
    let error = done.unwrap_err();
    let told = format!("{error} {error:?}");
    let ShieldedError::PaidSince(review) = error else {
        panic!("{told}");
    };
    assert_eq!(review.txid, at.txid.to_string());
    let left = told.replace(&review.txid, "");
    assert!(!left.contains(char::is_numeric), "for a log: {left}");
    *review
}

/// A refusal for a changed review brings the new one, exactly as the status
/// has it; approved unchanged, it goes.
fn finish_anew(fx: &Fixture, lib: &Arc<FakeShielded>, at: OutPoint, old: &str) -> Finished {
    let review = refused(fx, lib, at, old);
    let open = listed(fx, lib, at);
    assert_eq!(open.paid_since, review.paid_since);
    assert_eq!(open.payment_plan, Some(review.payment_plan));
    assert_eq!(open.delivers, review.delivers);
    finish(fx, lib, at, &approval(fx, Some(review.payment_plan)))
}

/// The recipient is paid again from either balance, by the address or the
/// username: the first payment then says so, and only an approval of that
/// review finishes it.
#[test]
fn an_approval_covers_the_payments_made_since() {
    for (by, named) in BOTH.into_iter().flat_map(|b| [(b, false), (b, true)]) {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = unanswered(&fx, &lib, named, SpentRead::Unspent);
        let first = listed(&fx, &lib, at);
        assert_eq!(first.paid_since, None);
        let before = approval(&fx, first.payment_plan);

        pay(&fx, &lib, by, false, &[at]).unwrap();
        let again = listed(&fx, &lib, at);
        let since = again.paid_since.unwrap();
        assert_eq!((since.count, since.unnamed), (1, false));
        let last = since.last.unwrap();
        let gets = match by {
            By::Dash => AMOUNT,
            By::Shielded => NOTE / 1_000,
        };
        assert_eq!(last.duffs, Some(gets), "what they get, without the fee");
        assert!(last.at >= since.made_at);
        let refused = Err("shielded.paid_since");
        assert_eq!(finish(&fx, &lib, at, &before), refused, "{by:?} {named}");

        // One more after the review, too.
        let reviewed = approval(&fx, again.payment_plan);
        pay(&fx, &lib, By::Dash, false, &[at]).unwrap();
        assert_eq!(finish(&fx, &lib, at, &reviewed), refused);

        let both = listed(&fx, &lib, at);
        assert_eq!(both.paid_since.unwrap().count, 2);
        let done = finish(&fx, &lib, at, &approval(&fx, both.payment_plan)).unwrap();
        assert!(matches!(done.state, ShieldState::Applied { .. }));
    }
}

/// The approval was of a review that said a later payment may have gone to
/// them. Once it is known that it did, or how much it was, the review says
/// more: it is shown again.
#[test]
fn an_approval_ends_when_its_review_says_more() {
    let send = |fx: &Fixture, lib: &FakeShielded| {
        journaled(fx, 1, ArtifactKind::Transfer, ArtifactStatus::Executed);
        assert!(lib.rows.lock().unwrap().is_empty());
    };
    for named in [false, true] {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = unanswered(&fx, &lib, named, SpentRead::Unspent);
        send(&fx, &lib);
        let maybe = listed(&fx, &lib, at);
        assert_eq!(said(maybe.paid_since), (0, true));
        let approved = approval(&fx, maybe.payment_plan);
        found(&lib, 1, stranger(), NOTE);
        assert_eq!(said(listed(&fx, &lib, at).paid_since), (1, false));
        finish_anew(&fx, &lib, at, &approved).unwrap();
    }

    // Its amount alone.
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, true, SpentRead::Unspent);
    send(&fx, &lib);
    let wallet = fx.wallet;
    run(&fx, &lib, move |s, _| async move {
        let _slot = pool::PayeeSlot::set(&s, wallet, alice());
        pool::keep_payee(&s, wallet, [1; 32]).await;
    });
    let open = listed(&fx, &lib, at);
    assert_eq!(open.paid_since.unwrap().last.unwrap().duffs, None);
    let approved = approval(&fx, open.payment_plan);
    found(&lib, 1, another(), NOTE);
    finish_anew(&fx, &lib, at, &approved).unwrap();
}

/// What says nothing new to the user ends no approval: a later payment that
/// went through meanwhile, by its row, its journal and its note.
#[test]
fn an_approval_stands_while_its_review_says_the_same() {
    for by in BOTH {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = unanswered(&fx, &lib, true, SpentRead::Unspent);
        pay(&fx, &lib, by, false, &[at]).unwrap();
        let open = listed(&fx, &lib, at);
        let approved = approval(&fx, open.payment_plan);
        for row in lib.rows.lock().unwrap().iter_mut() {
            row.status = Status::Confirmed;
        }
        if by == By::Shielded {
            let settled = fx.engine.block_on(fx.s.leases.settle_shielded_artifact(
                fx.wallet,
                FakeShielded::st_hash(0),
                ArtifactStatus::Executed,
                None,
                true,
            ));
            settled.unwrap();
            found(&lib, 0, stranger(), NOTE);
        } else {
            let later = lib.funded.lock().unwrap().last().unwrap().outpoint.txid;
            assert_ne!(later, at.txid);
            run(&fx, &lib, move |_, lib| async move {
                ShieldedLib::settle(&*lib, later).await.unwrap();
            });
        }
        assert_eq!(listed(&fx, &lib, at).paid_since, open.paid_since);
        finish(&fx, &lib, at, &approved).unwrap();
    }
}

/// The history takes longer than a status waits: the status says nothing of
/// what was paid since, and the refusal brings the review.
#[test]
fn a_slow_history_brings_its_review_with_the_refusal() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, true, SpentRead::Unspent);
    pay(&fx, &lib, By::Shielded, false, &[at]).unwrap();
    *lib.history_takes.lock().unwrap() = GLANCE + Duration::from_millis(100);
    let open = listed(&fx, &lib, at);
    assert_eq!(open.paid_since, None);
    let review = refused(&fx, &lib, at, &approval(&fx, open.payment_plan));
    assert_eq!(said(review.paid_since), (1, false));
    assert_eq!(review.delivers, Some(AMOUNT));
    assert_eq!(listed(&fx, &lib, at).paid_since, None, "still");
    let approved = approval(&fx, Some(review.payment_plan));
    finish(&fx, &lib, at, &approved).unwrap();
}

/// A later payment from the Dash wallet that Platform refused delivered
/// nothing: where its proof of that was kept, it is no payment since, for the
/// Finish as for the next payment, also once what was left is recovered.
#[test]
fn a_refused_later_payment_is_none() {
    use crate::platform::unfinished_locks::{LockKindId, record_remaining};
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Rest {
        Unproved,
        Proved,
        Recovered,
        Unread,
    }
    for last in [true, false] {
        for rest in [Rest::Unproved, Rest::Proved, Rest::Recovered, Rest::Unread] {
            let case = format!("last: {last}, {rest:?}");
            let fx = Fixture::new(0);
            let lib = real_rows(&fx);
            let mut at = Vec::new();
            for n in 0..if last { 3 } else { 4 } {
                // By her username first, which would hold up another.
                at.push(unanswered(&fx, &lib, n == 0, SpentRead::Unspent));
            }
            let (first, wallet, left) = (at[0], fx.wallet, at[2]);
            run(&fx, &lib, move |s, lib| async move {
                if rest != Rest::Unproved {
                    record_remaining(&s, wallet, LockKindId::Shielded, left, 5_000_000).await;
                }
                if rest == Rest::Recovered {
                    ShieldedLib::settle(&*lib, left.txid).await.unwrap();
                }
            });
            let is_none = matches!(rest, Rest::Proved | Rest::Recovered);
            if rest != Rest::Unread {
                // In Send: the last that may have arrived can be finished.
                let state = |n: usize| match n + 1 == at.len() || (last && is_none && n == 1) {
                    true => EarlierState::Finish,
                    false => EarlierState::Warn,
                };
                let open = (0..at.len()).filter(|n| !is_none || *n != 2);
                let expected: Vec<_> = open.map(|n| (at[n].txid, state(n))).collect();
                assert_eq!(standing(&fx, &lib, true), expected, "{case}");
            }
            let paid = run(&fx, &lib, move |s, lib| async move {
                if rest == Rest::Unread {
                    let key = format!("recovery.shield.remaining.{left}");
                    let scope = dw_appdb::local_scope(&wallet.to_string());
                    s.appdb_op(move |db| db.set_setting_durable(&scope, &key, Some("?")))
                        .await
                        .unwrap();
                }
                super::super::earlier_payment::payments(&s, wallet, &*lib, LOOK).await
            });
            let since = paid.unwrap().since(first.txid).unwrap().unwrap().shown;
            let count = at.len() as u64 - 1 - u64::from(is_none);
            assert_eq!((since.count, since.unnamed), (count, false), "{case}");
        }
    }
}

/// A send without a place in the journal is compared by its time, with a small
/// margin.
#[test]
fn a_send_is_compared_by_its_time() {
    for (before, counts) in [(8, true), (30, false)] {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        journaled(&fx, 1, ArtifactKind::Transfer, ArtifactStatus::Executed);
        lib.rows.lock().unwrap().push(ShieldedActivityEntry {
            id: [1; 32],
            created_at_ms: (crate::events::unix_now() - before) * 1_000,
            counterparty: Some(stranger().to_raw_bytes().to_vec()),
            ..entry(Kind::Sent, NOTE, Status::Confirmed)
        });
        let at = unanswered(&fx, &lib, true, SpentRead::Unspent);
        let since = listed(&fx, &lib, at).paid_since;
        assert_eq!(said(since), (u64::from(counts), false), "{before}");
        let state = match counts {
            true => EarlierState::Warn,
            false => EarlierState::Finish,
        };
        assert_eq!(standing(&fx, &lib, true), [(at.txid, state)], "{before}");
    }
}

/// A later one counts whatever became of it: without a result, or still being
/// sent. One known to have failed does not.
#[test]
fn a_later_payment_counts_until_it_is_known_to_have_failed() {
    for (status, count) in [
        (Status::Pending, 1),
        (Status::Confirmed, 1),
        (Status::Failed, 0),
    ] {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = unanswered(&fx, &lib, false, SpentRead::Unspent);
        journaled(
            &fx,
            0xa4,
            ArtifactKind::Transfer,
            ArtifactStatus::Registered,
        );
        lib.rows.lock().unwrap().push(ShieldedActivityEntry {
            id: [0xa4; 32],
            created_at_ms: crate::events::unix_now() * 1_000,
            counterparty: Some(stranger().to_raw_bytes().to_vec()),
            ..entry(Kind::Sent, NOTE, status)
        });
        let since = listed(&fx, &lib, at).paid_since;
        assert_eq!(since.map_or(0, |s| s.count), count, "{status:?}");
    }
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, false, SpentRead::Unspent);
    unanswered(&fx, &lib, false, SpentRead::Unspent);
    assert_eq!(listed(&fx, &lib, at).paid_since.unwrap().count, 1);
    // The last of several is the one that is shown.
    for (id, later, credits) in [(1, 20, 3 * NOTE), (2, 10, 2 * NOTE)] {
        journaled(&fx, id, ArtifactKind::Transfer, ArtifactStatus::Registered);
        lib.rows.lock().unwrap().push(ShieldedActivityEntry {
            id: [id; 32],
            created_at_ms: (crate::events::unix_now() + later) * 1_000,
            counterparty: Some(stranger().to_raw_bytes().to_vec()),
            ..entry(Kind::Sent, credits, Status::Confirmed)
        });
    }
    let since = listed(&fx, &lib, at).paid_since.unwrap();
    assert_eq!(since.count, 3);
    assert_eq!(since.last.unwrap().duffs, Some(3 * NOTE / 1_000));
}

/// A payment that starts while Finish has the approval waits for its end: it
/// can't come between the check and the hand-over.
#[test]
fn a_payment_waits_while_the_first_one_is_finished() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, false, SpentRead::Unspent);
    let grant = approval(&fx, listed(&fx, &lib, at).payment_plan);
    *lib.applies.lock().unwrap() = Some(Ok(Applied::Done));
    let hold = Arc::new(crate::coins::TestPause::default());
    *lib.apply_hold.lock().unwrap() = Some(Arc::clone(&hold));
    let (s, wallet, held) = (Arc::clone(&fx.s), fx.wallet, Arc::clone(&lib));
    let finishing = fx
        .s
        .rt
        .spawn(async move { pool::resume(&s, wallet, &*held, &at.txid.to_string(), &grant).await });
    assert!(hold.wait_reached(Duration::from_secs(30)));
    let (s, paid, credits) = (Arc::clone(&fx.s), Arc::clone(&lib), fx.grant(10 * NOTE));
    lib.hooks.store(true, Ordering::SeqCst);
    let mut paying = fx.s.rt.spawn(async move {
        let to = stranger().to_bech32m_string(Network::Regtest);
        let to = (&*to, NOTE);
        pool::send(&s, wallet, &*paid, to, None, &credits, Default::default()).await
    });
    let early = fx
        .engine
        .block_on(async { tokio::time::timeout(LOOK, &mut paying).await });
    assert!(early.is_err(), "it waits");
    assert!(lib.spent.lock().unwrap().is_empty());
    hold.release.notify_one();
    let (finished, paid) = fx
        .engine
        .block_on(async { tokio::join!(finishing, paying) });
    let state = finished.unwrap().unwrap().state;
    assert!(matches!(state, ShieldState::Applied { .. }));
    paid.unwrap().unwrap();
}

/// A Finish that was refused, failed or was dropped half-way gives the lock
/// back: the next payment goes.
#[test]
fn a_finish_that_ends_early_holds_up_no_payment() {
    #[derive(Debug, Clone, Copy)]
    enum Ends {
        Refused,
        Fails,
        Dropped,
    }
    for ends in [Ends::Refused, Ends::Fails, Ends::Dropped] {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = unanswered(&fx, &lib, false, SpentRead::Unspent);
        let grant = approval(&fx, listed(&fx, &lib, at).payment_plan);
        match ends {
            Ends::Refused => {
                pay(&fx, &lib, By::Shielded, false, &[at]).unwrap();
                finish(&fx, &lib, at, &grant).unwrap_err();
            }
            Ends::Fails | Ends::Dropped => {
                let hold = Arc::new(crate::coins::TestPause::default());
                if matches!(ends, Ends::Dropped) {
                    *lib.apply_hold.lock().unwrap() = Some(Arc::clone(&hold));
                }
                *lib.applies.lock().unwrap() = Some(Err(PlatformError::Unavailable));
                let (s, wallet, held) = (Arc::clone(&fx.s), fx.wallet, Arc::clone(&lib));
                let finishing = fx.s.rt.spawn(async move {
                    pool::resume(&s, wallet, &*held, &at.txid.to_string(), &grant).await
                });
                if matches!(ends, Ends::Dropped) {
                    assert!(hold.wait_reached(Duration::from_secs(30)));
                    finishing.abort();
                }
                let ended = fx.engine.block_on(finishing);
                assert_eq!(ended.is_ok(), matches!(ends, Ends::Fails), "{ends:?}");
            }
        }
        pay(&fx, &lib, By::Shielded, false, &[at]).unwrap();
    }
}

/// The first payment's Dash was used by the time of the approval: Finish says
/// what that shows, sends nothing and keeps the approval.
#[test]
fn a_payment_used_before_the_approval_is_not_sent() {
    for arrived in [true, false] {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = unanswered(&fx, &lib, false, SpentRead::Unspent);
        pay(&fx, &lib, By::Shielded, false, &[at]).unwrap();
        let grant = approval(&fx, listed(&fx, &lib, at).payment_plan);
        lib.spent_reads
            .lock()
            .unwrap()
            .insert(at, SpentRead::Consumed);
        if arrived {
            let note = delivered(&lib, at, 1);
            lib.sent.lock().unwrap().push(note);
        }
        let done = finish(&fx, &lib, at, &grant).unwrap();
        assert!(done.used_before);
        match arrived {
            true => assert!(matches!(done.state, ShieldState::Applied { .. })),
            false => {
                assert_eq!(done.state, ShieldState::ConsumptionUnknown);
                assert_eq!(answer(&fx, &lib, at, true), Ok(PaymentArrival::Said));
            }
        }
    }
}

/// The payment was closed while its review was open: Finish says what became
/// of it, sends nothing and keeps the approval. One with a rest did not
/// arrive, also where that was recovered and the payment is settled for it.
#[test]
fn a_payment_closed_during_its_review_is_not_sent() {
    use crate::platform::unfinished_locks::{LockKindId, record_remaining};
    for (rest, settled) in [(false, true), (true, false), (true, true)] {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = unanswered(&fx, &lib, false, SpentRead::Unspent);
        pay(&fx, &lib, By::Shielded, false, &[at]).unwrap();
        let grant = approval(&fx, listed(&fx, &lib, at).payment_plan);
        let wallet = fx.wallet;
        run(&fx, &lib, move |s, lib| async move {
            if rest {
                record_remaining(&s, wallet, LockKindId::Shielded, at, 5_000_000).await;
            }
            if settled {
                ShieldedLib::settle(&*lib, at.txid).await.unwrap();
            }
        });
        assert!(pending_of(&fx, &lib).is_empty(), "set up");
        let done = finish(&fx, &lib, at, &grant).unwrap();
        assert!(done.used_before);
        assert_eq!(done.txid, at.txid.to_string());
        match rest {
            true => assert_eq!(done.state, ShieldState::ConsumptionUnknown),
            false => assert!(matches!(done.state, ShieldState::Applied { .. })),
        }
    }
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let unknown = OutPoint::new(Txid::from_byte_array([7; 32]), 0);
    let grant = approval(&fx, Some([1; 32]));
    assert_eq!(finish(&fx, &lib, unknown, &grant), Err("invalid_argument"));
}

/// What was paid since can't be read: Finish refuses, and its status waits
/// for no scan.
#[test]
fn an_unread_history_refuses_a_finish() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, false, SpentRead::Unspent);
    let grant = approval(&fx, listed(&fx, &lib, at).payment_plan);
    lib.history_hangs.store(true, Ordering::SeqCst);
    let began = std::time::Instant::now();
    assert_eq!(listed(&fx, &lib, at).paid_since, None);
    assert!(began.elapsed() < LOOK);
    let unread = Err("shielded.paid_since_unread");
    assert_eq!(finish(&fx, &lib, at, &grant), unread);
    lib.history_hangs.store(false, Ordering::SeqCst);
    finish(&fx, &lib, at, &grant).unwrap();
}

/// An open signing window does not approve such a Finish: the user is asked.
/// It does approve one with nothing paid since.
#[test]
fn a_signing_window_finishes_nothing_paid_again() {
    const PASS: &[u8] = b"finish passphrase";
    for again in [true, false] {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = unanswered(&fx, &lib, false, SpentRead::Unspent);
        if again {
            pay(&fx, &lib, By::Shielded, false, &[at]).unwrap();
        }
        fx.engine
            .block_on(fx.s.vault_op(|v| {
                let change = v.authorize(
                    dw_vault::GrantPurpose::ChangeCredential,
                    None,
                    dw_vault::Credential::None,
                )?;
                v.encrypt(PASS, &change.id)?;
                v.unlock(PASS, dw_vault::UnlockScope::Full)?;
                v.set_signing_window_allowed(&v.vault_id().unwrap(), true);
                Ok::<_, dw_vault::VaultError>(())
            }))
            .unwrap();
        let plan = listed(&fx, &lib, at).payment_plan;
        let window = approval(&fx, plan);
        if !again {
            finish(&fx, &lib, at, &window).unwrap();
            continue;
        }
        let refused = Err("platform.needs_grant");
        assert_eq!(finish(&fx, &lib, at, &window), refused);
        let purpose = dw_vault::GrantPurpose::ShieldPayment {
            max_duffs: 1,
            plan: plan.unwrap(),
        };
        let asked = (fx.s.vault)
            .authorize(
                purpose,
                Some(&fx.wallet.0),
                dw_vault::Credential::Passphrase(PASS),
            )
            .unwrap()
            .id;
        finish(&fx, &lib, at, &asked).unwrap();
    }
}

/// The details of another send are missing. It may have gone to them too, so
/// the review says so, by address and by username, once it may be later than
/// the payment.
#[test]
fn a_send_with_missing_details_may_have_gone_to_them() {
    let mark = |fx: &Fixture, id: u8| {
        let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
        fx.engine
            .block_on(async move {
                (s.leases)
                    .record_unrecorded_spend(wallet, [id; 32], [7; 32], vec![[id; 32]])
                    .await
            })
            .unwrap();
    };
    let nothing_known = |since: Option<PaidSince>| {
        let since = since.unwrap();
        (since.count, since.last, since.unnamed) == (0, None, true)
    };
    for named in [false, true] {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = unanswered(&fx, &lib, named, SpentRead::Unspent);
        let before = approval(&fx, listed(&fx, &lib, at).payment_plan);
        mark(&fx, 1);
        let open = listed(&fx, &lib, at);
        assert!(nothing_known(open.paid_since), "{named}");
        let refused = Err("shielded.paid_since");
        assert_eq!(finish(&fx, &lib, at, &before), refused, "{named}");
        let reviewed = approval(&fx, open.payment_plan);
        mark(&fx, 2);
        assert_eq!(finish(&fx, &lib, at, &reviewed), refused, "one more");
        let plan = listed(&fx, &lib, at).payment_plan;
        finish(&fx, &lib, at, &approval(&fx, plan)).unwrap();
    }

    // Once a username is kept of it, that says enough for a username: it is
    // hers, or it is not.
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, true, SpentRead::Unspent);
    mark(&fx, 1);
    let wallet = fx.wallet;
    let keep = |who: fn() -> ShieldPayee| {
        run(&fx, &lib, move |s, _| async move {
            let _slot = pool::PayeeSlot::set(&s, wallet, who());
            pool::keep_payee(&s, wallet, [1; 32]).await;
        });
    };
    keep(|| ShieldPayee {
        identity: dpp::prelude::Identifier::new([0x42; 32])
            .to_string(dpp::platform_value::string_encoding::Encoding::Base58),
        username: Some("bob".into()),
        dash: None,
    });
    assert_eq!(listed(&fx, &lib, at).paid_since, None, "someone else's");
    keep(alice);
    let hers = listed(&fx, &lib, at).paid_since.unwrap();
    assert_eq!((hers.count, hers.unnamed), (1, false));
    assert_eq!(hers.last.unwrap().duffs, None);
}

/// A later payment from the Dash wallet whose recipient's record is gone may
/// have gone to them too: Send warns of the first one, and its Finish says so.
#[test]
fn a_dash_payment_with_missing_details_may_have_gone_to_them() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, true, SpentRead::Unspent);
    pay(&fx, &lib, By::Dash, false, &[at]).unwrap();
    let later = lib.funded.lock().unwrap().last().unwrap().outpoint;
    assert_ne!(later, at);
    let wallet = fx.wallet;
    run(&fx, &lib, move |s, _| async move {
        let step = s.leases.shield_payment_step(wallet, later.txid);
        let (scope, step) = (format!("shield-dispatch:{wallet}"), step.unwrap().unwrap());
        s.appdb_op(move |db| {
            db.set_setting_durable(&scope, &pool::payee_key(&step), None)?;
            db.set_setting_durable(&scope, &step, None)
        })
        .await
        .unwrap();
    });
    let warn = [(at.txid, EarlierState::Warn)];
    assert_eq!(standing(&fx, &lib, true), warn);
    let since = listed(&fx, &lib, at).paid_since;
    assert_eq!(said(since), (0, true));
}

/// `(count, unnamed)` of what is said to have been paid since.
fn said(since: Option<PaidSince>) -> (u64, bool) {
    since.map_or((0, false), |s| (s.count, s.unnamed))
}

/// A pass found the note that the send `id` paid `to` with.
fn found(lib: &FakeShielded, id: u8, to: OrchardAddress, credits: u64) {
    let note = ShieldedOutgoingNote {
        cmx: [id; 32],
        recipient: to.to_raw_bytes().to_vec(),
        value: credits,
        memo: vec![0; 36],
        block_height: 1,
    };
    (lib.spends.lock().unwrap()).push(([id; 32], (vec![[id; 32]], Some(note))));
}

/// Someone else.
pub(super) fn another() -> OrchardAddress {
    address_of(9)
}

/// A later send whose row was lost or is not whole is known by the journal:
/// its note says whom it paid, and where none is found the details are
/// missing.
#[test]
fn a_later_send_counts_without_a_row_of_its_own() {
    use ArtifactKind::{Transfer, Unshield};
    use ArtifactStatus::{Executed, NotExecuted, Registered};
    let row = |status| ShieldedActivityEntry {
        id: [1; 32],
        created_at_ms: (crate::events::unix_now() + 3_600) * 1_000,
        ..entry(Kind::Sent, 0, status)
    };
    let (rebuilt, failed) = (Some(row(Status::Pending)), Some(row(Status::Failed)));
    let tokens = Some(ShieldedActivityEntry {
        kind: Kind::TokenShieldedTransfer,
        ..row(Status::Confirmed)
    });
    // What the journal, the history and the notes have of it, and what is
    // said of it.
    let (missing, nothing, paid) = ((0, true), (0, false), (1, false));
    let cases = [
        (Transfer, Registered, None, None, missing),
        (Transfer, Executed, None, None, missing),
        (Transfer, NotExecuted, None, None, nothing),
        (Transfer, NotExecuted, None, Some(stranger()), paid),
        (Unshield, Executed, None, None, nothing),
        (Transfer, Registered, rebuilt.clone(), None, missing),
        (Transfer, Registered, failed.clone(), None, nothing),
        (Transfer, Executed, failed.clone(), None, missing),
        (Transfer, Registered, failed, Some(stranger()), paid),
        (Transfer, Executed, None, Some(stranger()), paid),
        (Transfer, Executed, rebuilt, Some(stranger()), paid),
        (Transfer, Executed, None, Some(another()), nothing),
        (Transfer, Executed, tokens, None, nothing),
    ];
    for (n, (kind, status, row, to, expected)) in cases.into_iter().enumerate() {
        for named in [false, true] {
            let fx = Fixture::new(0);
            let lib = real_rows(&fx);
            let at = unanswered(&fx, &lib, named, SpentRead::Unspent);
            let before = approval(&fx, listed(&fx, &lib, at).payment_plan);
            journaled(&fx, 1, kind, status);
            lib.rows.lock().unwrap().extend(row.clone());
            if let Some(to) = to {
                found(&lib, 1, to, 2 * NOTE);
            }
            let since = listed(&fx, &lib, at).paid_since;
            assert_eq!(said(since), expected, "{n} {named}");
            if expected == paid {
                let duffs = since.unwrap().last.unwrap().duffs;
                assert_eq!(duffs, Some(2 * NOTE / 1_000), "{n} {named}");
            }
            let finished = finish(&fx, &lib, at, &before);
            match expected == nothing {
                true => assert!(finished.is_ok(), "{n} {named}"),
                false => assert_eq!(finished, Err("shielded.paid_since"), "{n} {named}"),
            }
        }
    }
}

/// The row a scan makes stands for every send of a batch of blocks, by the
/// first one's recipient and the sum of them: each is named by its own note.
#[test]
fn a_row_of_several_sends_names_none_of_them() {
    for first in [stranger(), another()] {
        for named in [false, true] {
            let fx = Fixture::new(0);
            let lib = real_rows(&fx);
            let at = unanswered(&fx, &lib, named, SpentRead::Unspent);
            for (id, to) in [(1, another()), (2, stranger())] {
                journaled(&fx, id, ArtifactKind::Transfer, ArtifactStatus::Executed);
                found(&lib, id, to, u64::from(id) * NOTE);
            }
            // The first by an id of its own, the other by that of a send.
            for id in [[77; 32], [2; 32]] {
                lib.rows.lock().unwrap().push(ShieldedActivityEntry {
                    id,
                    counterparty: Some(first.to_raw_bytes().to_vec()),
                    spent_nullifiers: vec![[1; 32], [2; 32]],
                    ..entry(Kind::Sent, 3 * NOTE, Status::Confirmed)
                });
            }
            let since = listed(&fx, &lib, at).paid_since.unwrap();
            assert_eq!((since.count, since.unnamed), (1, false));
            assert_eq!(since.last.unwrap().duffs, Some(2 * NOTE / 1_000));
        }
    }
}

/// A later payment from the Dash wallet that arrived is in the history too: it
/// is one payment, whether its row is known to be its own or not.
#[test]
fn a_payment_that_arrived_counts_once() {
    for linked in [true, false] {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = unanswered(&fx, &lib, false, SpentRead::Unspent);
        pay(&fx, &lib, By::Dash, false, &[at]).unwrap();
        let later = (fx.s.leases.shield_payments(fx.wallet).iter())
            .find(|p| p.txid != at.txid)
            .unwrap()
            .txid;
        let row = ShieldedActivityEntry {
            id: [5; 32],
            created_at_ms: (crate::events::unix_now() + 3_600) * 1_000,
            counterparty: Some(stranger().to_raw_bytes().to_vec()),
            ..entry(Kind::Sent, NOTE, Status::Confirmed)
        };
        lib.rows.lock().unwrap().push(row.clone());
        if linked {
            run(&fx, &lib, move |_, lib| async move {
                lib.link_payment(later, row).await.unwrap();
            });
        }
        assert_eq!(said(listed(&fx, &lib, at).paid_since), (1, false));
    }
}

/// A scan found all outputs of a send, and none of them paid anyone: it is no
/// payment, and its details are not missing.
#[test]
fn a_send_that_paid_nobody_is_none() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, false, SpentRead::Unspent);
    journaled(&fx, 1, ArtifactKind::Transfer, ArtifactStatus::Executed);
    assert_eq!(said(listed(&fx, &lib, at).paid_since), (0, true));
    let found = ([1; 32], (vec![[1; 32]], None));
    lib.spends.lock().unwrap().push(found);
    assert_eq!(listed(&fx, &lib, at).paid_since, None);
}

/// A send that no record says the recipient of may have paid the username: its
/// earlier payment is only warned of, until the send's own note says whom it
/// paid.
#[test]
fn a_send_of_no_known_recipient_turns_finish_into_a_warning() {
    for (to, state) in [
        (payee(), EarlierState::Finish),
        (stranger(), EarlierState::Warn),
    ] {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = unanswered(&fx, &lib, true, SpentRead::Unspent);
        let finish = [(at.txid, EarlierState::Finish)];
        assert_eq!(standing(&fx, &lib, true), finish);
        journaled(&fx, 1, ArtifactKind::Transfer, ArtifactStatus::Executed);
        let warn = [(at.txid, EarlierState::Warn)];
        assert_eq!(standing(&fx, &lib, true), warn);
        found(&lib, 1, to, NOTE);
        assert_eq!(standing(&fx, &lib, true), [(at.txid, state)]);
    }
}

/// A fake over the fixture's wallet before the session's first scan.
fn unscanned(fx: &Fixture) -> Arc<FakeShielded> {
    let lib = Arc::new(FakeShielded {
        real_rows: true,
        ledger: None,
        ..FakeShielded::default()
    });
    *lib.funder.lock().unwrap() = Some((Arc::downgrade(&fx.s), fx.wallet));
    lib
}

/// Before the first scan a send of no known recipient holds up what it can
/// matter to: a payment it may be later than, not one made after it. The next
/// payment to someone whose earlier one was answered for scans first and goes.
#[test]
fn an_unknown_send_holds_up_only_a_finish_before_it() {
    let fx = Fixture::new(0);
    let lib = unscanned(&fx);
    journaled(&fx, 1, ArtifactKind::Transfer, ArtifactStatus::Executed);
    lib.rows.lock().unwrap().push(ShieldedActivityEntry {
        id: [1; 32],
        created_at_ms: (crate::events::unix_now() - 30) * 1_000,
        ..entry(Kind::Sent, NOTE, Status::Confirmed)
    });
    let at = unanswered(&fx, &lib, false, SpentRead::Unspent);
    let plan = listed(&fx, &lib, at).payment_plan;
    finish(&fx, &lib, at, &approval(&fx, plan)).unwrap();

    let fx = Fixture::new(0);
    let lib = unscanned(&fx);
    let anew = || {
        *lib.scan_ledger.lock().unwrap() = Some(Ledger {
            spendable: 2 * NOTE,
            synced_index: None,
        });
    };
    anew();
    let at = unanswered(&fx, &lib, true, SpentRead::Consumed);
    assert_eq!(answer(&fx, &lib, at, true), Ok(PaymentArrival::Said));
    journaled(&fx, 1, ArtifactKind::Transfer, ArtifactStatus::Executed);
    anew();
    lib.spent_hangs.store(true, Ordering::SeqCst);
    let syncs = lib.syncs.load(Ordering::SeqCst);
    pay(&fx, &lib, By::Dash, true, &[]).unwrap();
    assert_eq!(lib.syncs.load(Ordering::SeqCst), syncs + 1);
}

/// Removes the wallet and adds it again from its phrase, as a user does.
fn remove_and_add_again(fx: &Fixture) {
    let none = dw_vault::Credential::None;
    let wipe = dw_vault::GrantPurpose::Wipe;
    let wipe = fx.s.vault.authorize(wipe, Some(&fx.wallet.0), none);
    fx.engine
        .block_on(fx.s.remove_wallet(fx.wallet, wipe.unwrap().id))
        .unwrap();
    let again = fx.engine.block_on(fx.s.import_wallet(
        zeroize::Zeroizing::new(super::super::journal_tests::ABANDON_12.to_vec()),
        zeroize::Zeroizing::new(Vec::new()),
        crate::ImportOptions::default(),
    ));
    assert_eq!(again.unwrap(), fx.wallet);
    assert!(fx.engine.block_on(fx.s.leases.refresh_funding(fx.wallet)));
}

/// Replaces the vault by a new one from the wallet's phrase.
fn replace_vault(fx: &Fixture) {
    use zeroize::Zeroizing;
    let none = dw_vault::Credential::None;
    let change = dw_vault::GrantPurpose::ChangeCredential;
    let grant = fx.s.vault.authorize(change, None, none).unwrap();
    let forgotten = Zeroizing::new(b"forgotten passphrase".to_vec());
    fx.engine
        .block_on(fx.s.encrypt_vault(forgotten, grant.id))
        .unwrap();
    let phrase = super::super::journal_tests::ABANDON_12.to_vec();
    fx.engine
        .block_on(fx.s.recover_vault(
            fx.wallet.0,
            Zeroizing::new(phrase),
            Zeroizing::new(Vec::new()),
            Zeroizing::new(b"a new passphrase".to_vec()),
        ))
        .unwrap();
}

/// The wallet was removed and added again from its phrase: until a scan has
/// said whom a later send paid, Finish says that it couldn't check, and
/// nothing of there being none. After it the send is shown, or, to someone
/// else, the payment goes.
#[test]
fn a_wallet_added_again_checks_before_a_finish() {
    for (named, to, count) in [
        (false, stranger(), 1),
        (true, stranger(), 1),
        (false, another(), 0),
        (true, another(), 0),
    ] {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = unanswered(&fx, &lib, named, SpentRead::Unspent);
        pay(&fx, &lib, By::Shielded, false, &[at]).unwrap();
        let lock = fx.engine.block_on(lib.row(at)).unwrap();
        remove_and_add_again(&fx);

        let again = unscanned(&fx);
        // The blocks show the first payment's lock again.
        fx.engine.block_on(again.track(lock, true));
        again
            .spent_reads
            .lock()
            .unwrap()
            .insert(at, SpentRead::Unspent);
        let open = listed(&fx, &again, at);
        assert_eq!(open.paid_since, None);
        let approved = approval(&fx, open.payment_plan);
        let unread = Err("shielded.paid_since_unread");
        assert_eq!(finish(&fx, &again, at, &approved), unread);

        found(&again, 0, to, NOTE);
        *again.scan_ledger.lock().unwrap() = Some(Ledger {
            spendable: 0,
            synced_index: Some(1),
        });
        let since = listed(&fx, &again, at).paid_since;
        assert_eq!(said(since), (count, false));
        let finished = finish(&fx, &again, at, &approved);
        match count {
            0 => assert!(finished.is_ok(), "{finished:?}"),
            _ => assert_eq!(finished, Err("shielded.paid_since")),
        }
    }
}

/// Whom a send paid by username is still known once the wallet was removed and
/// added again, also where they receive somewhere else by then, and also where
/// a version up to 1.0.2 kept it.
#[test]
fn a_wallet_added_again_knows_whom_it_paid_by_username() {
    for (as_before, lost) in [(false, false), (true, false), (false, true)] {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = unanswered(&fx, &lib, true, SpentRead::Unspent);
        journaled(&fx, 1, ArtifactKind::Transfer, ArtifactStatus::Executed);
        let wallet = fx.wallet;
        run(&fx, &lib, move |s, _| async move {
            let _slot = pool::PayeeSlot::set(&s, wallet, alice());
            pool::keep_payee(&s, wallet, [1; 32]).await;
            if !as_before {
                return;
            }
            s.appdb_op(move |db| {
                let id = wallet.to_string();
                let (now, old) = (dw_appdb::dispatch_scope(&id), dw_appdb::local_scope(&id));
                let prefix = dw_appdb::SHIELDED_PAYEE_PREFIX;
                let kept = db.settings_with_prefix(&now, prefix)?;
                let [(key, value)] = &kept[..] else {
                    panic!("one send");
                };
                db.set_setting_durable(&old, key, Some(value))?;
                db.set_setting_durable(&now, key, None)
            })
            .await
            .unwrap();
        });
        let lock = fx.engine.block_on(lib.row(at)).unwrap();
        remove_and_add_again(&fx);
        if lost {
            replace_vault(&fx);
        }
        let again = unscanned(&fx);
        fx.engine.block_on(again.track(lock, true));
        (again.spent_reads.lock().unwrap()).insert(at, SpentRead::Unspent);
        found(&again, 1, another(), NOTE);
        *again.scan_ledger.lock().unwrap() = Some(Ledger {
            spendable: 0,
            synced_index: Some(1),
        });
        let since = listed(&fx, &again, at).paid_since;
        let says = if lost { (0, true) } else { (1, false) };
        assert_eq!(said(since), says, "as before: {as_before}, lost: {lost}");
    }
}

/// Whom a send paid by username can't be told any more. It counts as one whose
/// details are missing for a username that receives somewhere else now, in the
/// review before a Finish and in Send. To the same address it is still known,
/// and for an address alone nothing changes.
#[test]
fn a_payment_whose_username_is_lost_counts_as_one_with_no_details() {
    for (named, to, count, unnamed) in [
        (true, stranger(), 1, false),
        (true, another(), 0, true),
        (false, stranger(), 1, false),
        (false, another(), 0, false),
    ] {
        let case = format!("named: {named}, same address: {}", to == stranger());
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = unanswered(&fx, &lib, named, SpentRead::Unspent);
        journaled(&fx, 1, ArtifactKind::Transfer, ArtifactStatus::Executed);
        let wallet = fx.wallet;
        run(&fx, &lib, move |s, _| async move {
            let _slot = pool::PayeeSlot::set(&s, wallet, alice());
            pool::keep_payee(&s, wallet, [1; 32]).await;
        });
        found(&lib, 1, to, NOTE);
        let before = listed(&fx, &lib, at).paid_since;
        let known = u64::from(named || count == 1);
        assert_eq!(said(before), (known, false), "{case}");
        replace_vault(&fx);
        assert_eq!(
            said(listed(&fx, &lib, at).paid_since),
            (count, unnamed),
            "{case}"
        );
        let warns = [(at.txid, EarlierState::Warn)];
        assert_eq!(standing(&fx, &lib, named), warns, "{case}");
    }
}

/// A status with nothing but the wallet's own transfers reads no history of
/// payments to someone.
#[test]
fn a_status_of_own_transfers_reads_no_payments() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    unanswered(&fx, &lib, false, SpentRead::Unspent);
    let wallet = fx.wallet;
    let status = |own: bool| {
        run(&fx, &lib, move |s, lib| async move {
            let mut status = pool::status(&*lib).await.unwrap();
            if own {
                status.pending_shields[0].txid = Txid::from_byte_array([9; 32]).to_string();
            }
            pool::marked_status(&s, wallet, &*lib, status)
                .await
                .unwrap()
        })
    };
    lib.history_reads.store(0, Ordering::SeqCst);
    status(true);
    assert_eq!(lib.history_reads.load(Ordering::SeqCst), 0);
    status(false);
    assert_eq!(lib.history_reads.load(Ordering::SeqCst), 1);
}

/// A send with a row, a record in the journal and a mark is one payment, also
/// where only its username is known; an amount of 0 is none.
#[test]
fn a_later_send_counts_once() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, true, SpentRead::Unspent);
    journaled(&fx, 1, ArtifactKind::Transfer, ArtifactStatus::Registered);
    let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
    fx.engine
        .block_on(async move {
            (s.leases)
                .record_unrecorded_spend(wallet, [1; 32], [7; 32], vec![[1; 32]])
                .await
        })
        .unwrap();
    run(&fx, &lib, move |s, _| async move {
        let _slot = pool::PayeeSlot::set(&s, wallet, alice());
        pool::keep_payee(&s, wallet, [1; 32]).await;
    });
    lib.rows.lock().unwrap().push(ShieldedActivityEntry {
        id: [1; 32],
        created_at_ms: crate::events::unix_now() * 1_000,
        ..entry(Kind::Sent, 0, Status::Pending)
    });
    let since = listed(&fx, &lib, at).paid_since.unwrap();
    assert_eq!((since.count, since.unnamed), (1, false));
    assert_eq!(since.last.unwrap().duffs, None);
}

/// An approval that is none says so, also where the recipient was paid since.
#[test]
fn an_invalid_approval_is_no_changed_review() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, false, SpentRead::Unspent);
    pay(&fx, &lib, By::Shielded, false, &[at]).unwrap();
    let (wallet, before) = (fx.wallet, lib.recipients.lock().unwrap().len());
    let refused = run(&fx, &lib, move |s, lib| async move {
        pool::resume(&s, wallet, &*lib, &at.txid.to_string(), "gone").await
    });
    assert_eq!(refused.unwrap_err().code(), "platform.grant_invalid");
    assert_eq!(lib.recipients.lock().unwrap().len(), before);
}

/// Only what came after it counts.
#[test]
fn an_older_payment_is_no_later_one() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let older = unanswered(&fx, &lib, false, SpentRead::Unspent);
    let at = unanswered(&fx, &lib, false, SpentRead::Unspent);
    assert_eq!(listed(&fx, &lib, at).paid_since, None);
    assert_eq!(listed(&fx, &lib, older).paid_since.unwrap().count, 1);
}
