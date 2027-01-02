//! The nonces of an identity that are known to be used, kept over a restart (#994).

use super::super::super::platform_moves::parse;
use super::super::super::used_nonce;
use super::*;

const HOUR: u64 = 60 * 60;
const LATE: &str = "platform.unavailable";
const TRANSFER_FEE: u64 = 10_000_000;
/// How often one try asks for the nonce while the answers are from before.
const ASKS: u32 = READ_BACK_TRIES as u32;

impl World {
    fn scope_and_key(&self) -> (String, String) {
        let me = id(ME).to_string(Encoding::Base58);
        let scope = dw_appdb::local_scope(&self.f.wallet.to_string());
        (scope, format!("platform_identity/used_nonce/{me}"))
    }

    /// What is kept, as Platform's nonce state says it, if it can be read.
    fn kept(&self) -> Option<u64> {
        used_nonce::kept(&self.f.s, self.f.wallet, id(ME))
    }

    /// The newest nonce that is kept.
    fn kept_nonce(&self) -> Option<u64> {
        self.kept().map(nonce_of_state)
    }

    fn put(&self, value: &str) {
        let (scope, key) = self.scope_and_key();
        let db = self.f.s.live().unwrap().appdb;
        db.set_setting(&scope, &key, Some(value)).unwrap();
    }

    /// Platform proves that our nonce state is `state` at a block of time `at`.
    fn answers(&self, state: u64, at: u64) {
        let answers = &self.f.s.withdrawal_nonces.answers;
        (answers.lock().unwrap()).insert(id(ME), [(state, at)].into());
    }

    /// Whether `state` of `who` is from before what is known.
    fn is_behind(&self, who: u8, state: u64) -> Result<bool, &'static str> {
        let behind = used_nonce::is_behind(&self.f.s, self.f.wallet, id(who), state);
        (self.f.engine.block_on(behind)).map_err(|e| e.code())
    }

    pub(super) fn learn(&self, state: u64) {
        let learn = used_nonce::learn(&self.f.s, self.f.wallet, id(ME), state);
        self.f.engine.block_on(learn);
    }

    /// A payment of one DASH to another's Dash address, or to an own Platform address.
    fn pay(&self, transfer: bool, grant: &str) -> Result<(), CreditsError> {
        let ask = WithdrawAmount::Credits { credits: DASH };
        match transfer {
            true => self.transfer_to(&self.own(), ask, grant).map(|_| ()),
            false => self.withdraw(ask, grant).map(|_| ()),
        }
    }

    /// The next payment of that kind is applied.
    fn applies(&self, transfer: bool) {
        let fee = if transfer { TRANSFER_FEE } else { FEE };
        self.net.answer(Answer::Applied { fee });
    }
}

fn late<T: std::fmt::Debug>(r: Result<T, CreditsError>) {
    assert_eq!(r.unwrap_err().code(), LATE);
}

/// After a restart a first answer from before the last transfer signs nothing, for
/// the same amount to the same address too, and tells nothing as done. The next
/// current one goes on. Mutants: keep nothing; sign on that answer.
#[test]
fn a_restart_and_an_answer_from_before_sign_nothing() {
    let w = World::new(10 * DASH);
    let before = w.net.snapshot();
    w.net.answer(Answer::Applied { fee: TRANSFER_FEE });
    let to = parse(&w.own()).unwrap();
    w.send(DASH).unwrap();
    let k = nonce_of(&w.net.sent()[0]);
    assert_eq!(w.kept_nonce(), Some(k));
    restart(&w);
    w.net.lag_for(before, ASKS);
    let grant = w.f.grant(4 * DASH);
    let ask = WithdrawAmount::Credits { credits: DASH };
    late(w.transfer_to(&w.own(), ask, &grant));
    assert!(w.f.unused(&grant));
    assert_eq!(w.net.sent().len(), 1);
    assert_eq!(w.net.address_credits_now(to), DASH);

    w.transfer_to(&w.own(), ask, &grant).unwrap();
    assert_eq!(nonce_of(&w.net.sent()[1]), k + 1);
    assert_eq!(w.net.address_credits_now(to), 2 * DASH);
    assert_eq!(w.kept_nonce(), Some(k + 1));
}

/// An older answer alone is asked again, and the person sees nothing of it. Mutant: ask
/// once.
#[test]
fn an_older_answer_is_asked_again() {
    let w = World::new(10 * DASH);
    let before = w.net.snapshot();
    w.net.answer(Answer::Applied { fee: TRANSFER_FEE });
    w.send(DASH).unwrap();
    restart(&w);
    w.net.lag_for(before, ASKS - 1);
    w.send(DASH).unwrap();
    assert_eq!(nonce_of(&w.net.sent()[1]), nonce_of(&w.net.sent()[0]) + 1);
}

/// While Platform doesn't answer a withdrawal, what a payment from the Dash wallet or
/// from the Shielded balance needs is free: the wallet, its approvals and the database.
/// Mutant: hold the wallet's state across the question.
#[test]
fn a_silent_platform_holds_up_no_payment() {
    use dw_vault::{Credential, GrantPurpose};
    let w = World::new(10 * DASH);
    *w.net.silent.lock().unwrap() = true;
    let grant = w.f.grant(2 * DASH);
    let (wallet, to) = (w.f.wallet, w.to.clone());
    let me = id(ME).to_string(Encoding::Base58);
    let free = w.call(move |net, s, pw| async move {
        let ask = WithdrawAmount::Credits { credits: DASH };
        let asking = withdraw(&*net, &s, &pw, (wallet, &me), (&to, ask), &grant);
        let others = async {
            let locks = identity_locks(wallet, id(ME));
            while locks.write.try_lock().is_ok() {
                tokio::task::yield_now().await;
            }
            drop(pw.state_mut().await);
            for purpose in [
                GrantPurpose::Spend { max_duffs: 1 },
                GrantPurpose::ShieldPayment {
                    max_duffs: 1,
                    plan: [0; 32],
                },
            ] {
                let granted = s
                    .vault
                    .authorize(purpose, Some(&wallet.0), Credential::None);
                granted.unwrap();
            }
            let scope = dw_appdb::local_scope(&wallet.to_string());
            let written = s.appdb_op(move |db| db.set_setting_durable(&scope, "any", Some("1")));
            written.await.unwrap();
        };
        let others = tokio::time::timeout(std::time::Duration::from_secs(30), others);
        tokio::select! {
            answered = asking => panic!("{answered:?}"),
            free = others => Ok(free.is_ok()),
        }
    });
    assert!(free.unwrap());
}

/// A withdrawal, which its own document decides, goes on past what is kept.
#[test]
fn a_withdrawal_after_a_restart_signs_past_what_is_kept() {
    let w = World::new(10 * DASH);
    let before = w.net.snapshot();
    w.net.answer(Answer::Applied { fee: FEE });
    let ask = WithdrawAmount::Credits { credits: DASH };
    w.withdraw(ask, &w.f.grant(2 * DASH)).unwrap();
    let k = nonce_of(&w.net.sent()[0]);
    assert_eq!(w.kept_nonce(), Some(k));
    restart(&w);
    w.net.lag_for(before, ASKS);
    w.withdraw(ask, &w.f.grant(2 * DASH)).unwrap();
    assert_eq!(nonce_of(&w.net.sent()[1]), k + 1);
    assert_eq!(w.net.landed(), 2);
}

/// The row of a withdrawal that was told as gone through stays until the next start.
/// On an answer from before it, which shows its nonce open, nothing is signed there
/// again: Platform would refuse that one, and the first one's document would pass for
/// it. Mutant: sign at the open nonce.
#[test]
fn a_told_withdrawal_is_not_open_again_after_a_restart() {
    let w = World::new(10 * DASH);
    let before = w.net.snapshot();
    let ask = WithdrawAmount::Credits { credits: DASH };
    w.net.answer(Answer::Pending);
    w.withdraw(ask, &w.f.grant(2 * DASH)).unwrap_err();
    w.net.execute_pending();
    let told = w.withdraw(ask, &w.f.grant(2 * DASH)).unwrap_err();
    assert!(matches!(told, CreditsError::WithdrawalLanded { .. }));
    restart(&w);
    w.net.lag_for(before, ASKS);
    w.net.answer(Answer::Applied { fee: FEE });
    *w.net.stale_reads.lock().unwrap() = 1;
    *w.net.stale_height.lock().unwrap() = before.1;
    let grant = w.f.grant(2 * DASH);
    late(w.withdraw(ask, &grant));
    assert!(w.f.unused(&grant));
    assert_eq!(*w.net.stale_reads.lock().unwrap(), 0);
    assert_eq!(w.withdraw(ask, &grant).unwrap_err(), told);
    w.withdraw(ask, &grant).unwrap();
    assert_eq!(w.net.landed(), 2);
}

/// A withdrawal, or a transfer, told as gone through at a nonce below one used before
/// it, also where only its document showed it, as the nonce came from a node behind.
/// After a restart the answer between the two has the newest nonce and shows the other
/// one open: nothing is signed on it. Mutants: keep the newest nonce alone; keep what
/// the nonce state says without the document's.
#[test]
fn a_nonce_used_after_a_later_one_is_not_open_again() {
    for (transfer, told_by_document) in [(false, false), (true, false), (false, true)] {
        let w = World::new(10 * DASH);
        w.net.answer(Answer::Pending);
        w.pay(transfer, &w.f.grant(2 * DASH)).unwrap_err();
        let k = nonce_of(&w.net.sent()[0]);
        w.net.other_write(k + 1);
        let between = w.net.snapshot();
        w.net.execute_pending();
        if told_by_document {
            w.net.lag_for(between, 1);
        }
        let told = w.pay(transfer, &w.f.grant(2 * DASH)).unwrap_err();
        assert!(told_landed(&told), "{told:?}");
        assert!(shows_used(w.kept().unwrap(), k, id(ME)));
        restart(&w);
        w.net.caught_up();
        w.net.lag_for(between, ASKS);
        *w.net.stale_reads.lock().unwrap() = 1;
        *w.net.stale_height.lock().unwrap() = between.1;
        w.applies(transfer);
        let grant = w.f.grant(2 * DASH);
        late(w.pay(transfer, &grant));
        assert!(w.f.unused(&grant));
        assert_eq!(w.net.sent().len(), 1);

        *w.net.stale_reads.lock().unwrap() = 0;
        assert_eq!(w.pay(transfer, &grant).unwrap_err(), told);
        w.pay(transfer, &grant).unwrap();
        assert_eq!(nonce_of(&w.net.sent()[1]), k + 2);
    }
}

/// A withdrawal that went through while no answer showed its nonce used: its nonce, the
/// answer from before it, and its own, not delivered yet.
fn unseen(w: &World) -> (u64, (u64, u64), Undelivered<WithdrawOutcome>) {
    let before = w.net.snapshot();
    let net = Arc::downgrade(&w.net);
    *w.net.before_send.lock().unwrap() = Some(Box::new(move |_: &StateTransition| {
        net.upgrade().unwrap().lag_for(before, ASKS);
    }));
    w.applies(false);
    let ask = WithdrawAmount::Credits { credits: DASH };
    let first = (w.undelivered_to(&w.to, ask, &w.f.grant(2 * DASH))).unwrap();
    *w.net.before_send.lock().unwrap() = None;
    w.net.caught_up();
    let k = nonce_of(w.net.sent().last().unwrap());
    assert!(w.kept().is_none_or(|kept| !shows_used(kept, k, id(ME))));
    (k, before, first)
}

/// The same, told as done: its row stays, and says so. Mutants: keep the nonce without
/// an answer; delete the row.
fn told_unseen(w: &World) -> (u64, (u64, u64), String) {
    let (k, before, first) = unseen(w);
    let first = w.f.engine.block_on(first.delivered());
    assert_eq!(super::stored(&w.f.s, w.f.wallet).len(), 1);
    (k, before, first.withdrawal)
}

/// Where its answer was not delivered the next start tells it once, whether it has seen
/// the nonce used or only the document. Mutant: take it for told.
#[test]
fn an_unseen_withdrawal_nobody_was_told_of_is_told() {
    for behind in [false, true] {
        let w = World::new(10 * DASH);
        let (k, before, first) = unseen(&w);
        let artifact = first.outcome().withdrawal.clone();
        drop(first);
        restart(&w);
        if behind {
            w.net.lag_for(before, 1);
        }
        let grant = w.f.grant(2 * DASH);
        let told = w.pay(false, &grant).unwrap_err();
        assert_eq!(told, CreditsError::WithdrawalLanded { artifact });
        assert!(w.f.unused(&grant));
        w.pay(false, &grant).unwrap();
        assert_eq!(nonce_of(&w.net.sent()[1]), k + 1);
        assert!(super::stored(&w.f.s, w.f.wallet).is_empty());
    }
}

/// While its answer is on its way, a second one of the session goes through past it,
/// and its row stays until it is told. Mutant: tell the second one of it.
#[test]
fn a_second_one_passes_an_unseen_withdrawals_answer() {
    let w = World::new(10 * DASH);
    let (k, _, first) = unseen(&w);
    w.pay(false, &w.f.grant(2 * DASH)).unwrap();
    assert_eq!(nonce_of(&w.net.sent()[1]), k + 1);
    assert_eq!(super::stored(&w.f.s, w.f.wallet).len(), 1);
    w.f.engine.block_on(first.delivered());
    assert!(super::stored(&w.f.s, w.f.wallet).is_empty());
}

/// On a current answer nothing more is said of it, also where its document is deleted
/// by then, and the next one goes on. Mutant: tell it once more.
#[test]
fn a_withdrawal_told_as_done_is_not_told_again() {
    for (restarts, deleted) in [(false, false), (true, false), (true, true)] {
        let w = World::new(10 * DASH);
        let (k, ..) = told_unseen(&w);
        if restarts {
            restart(&w);
        }
        if deleted {
            w.net.documents.lock().unwrap().clear();
        }
        w.pay(false, &w.f.grant(2 * DASH)).unwrap();
        assert_eq!(nonce_of(&w.net.sent()[1]), k + 1);
        assert_eq!(w.kept_nonce(), Some(k + 1));
        assert!(super::stored(&w.f.s, w.f.wallet).is_empty());
    }
}

/// On an answer from before it, which shows its number open, the next withdrawal goes past
/// it: the saved success says more than that answer. Both run, for the same amount and
/// address and for others, with something kept before and without. A transfer waits, as
/// what its recipient had is from before too. Mutant: go by the answer.
#[test]
fn what_follows_a_withdrawal_told_as_done_goes_past_it() {
    for (kept_before, alike) in [(false, true), (true, true), (false, false), (true, false)] {
        let w = World::new(10 * DASH);
        if kept_before {
            w.learn(w.net.state());
        }
        let (k, before, _) = told_unseen(&w);
        restart(&w);
        w.net.lag_for(before, 1);
        let grant = w.f.grant(4 * DASH);
        late(w.pay(true, &grant));
        assert!(w.f.unused(&grant));
        w.net.lag_for(before, 1);
        let credits = if alike { DASH } else { 2 * DASH };
        w.withdraw(WithdrawAmount::Credits { credits }, &grant)
            .unwrap();
        assert_eq!(nonce_of(&w.net.sent()[1]), k + 1);
        assert_eq!(w.net.landed(), 2);
        // The next one knows both numbers as used.
        w.withdraw(WithdrawAmount::Credits { credits }, &w.f.grant(4 * DASH))
            .unwrap();
        assert_eq!(nonce_of(&w.net.sent()[2]), k + 2);
        assert!(super::stored(&w.f.s, w.f.wallet).is_empty());
    }
}

/// A key change waits as well, also once the next start has told the success: an answer
/// from before it shows its number open. After an hour no answer can be from before it.
/// Mutants: go by the rows alone; wait for good.
#[test]
fn a_key_change_waits_for_a_success_that_was_told() {
    use crate::DashNetwork::{Mainnet, Testnet};
    for (network, secs, waits) in [
        (Mainnet, 0, true),
        (Testnet, 0, true),
        (Mainnet, HOUR as i64, false),
    ] {
        let name = format!("{network:?} {secs}");
        let w = World::on(network, 10 * DASH);
        let (_, before, first) = unseen(&w);
        let artifact = first.outcome().withdrawal.clone();
        drop(first);
        w.age(secs);
        restart(&w);
        w.net.lag_for(before, ASKS);
        let told = w.pay(false, &w.f.grant(2 * DASH)).unwrap_err();
        assert_eq!(told, CreditsError::WithdrawalLanded { artifact }, "{name}");
        let owner = withdrawal_owner(&w, before.0);
        assert_eq!(owner == NonceOwner::Behind, waits, "{name}");
        let current = withdrawal_owner(&w, w.net.state());
        assert_eq!(current, NonceOwner::Free, "{name}");
    }
}

/// The same with a retired Disconnect whose number that withdrawal took, and with one of
/// ours still open below it: the answer shows both open, and nothing is signed there, for
/// another amount too. On a current answer the Disconnect's is passed, and the open one's
/// taken. Mutant: compare with what was known before the rows were read.
#[test]
fn an_answer_from_before_opens_no_held_number() {
    for disconnect in [true, false] {
        let mut sim = super::nonces::Sim::new();
        let first = sim.next();
        if disconnect {
            sim.disconnect();
        } else {
            sim.w.net.other_write(first + 1);
        }
        let w = &sim.w;
        let (k, before, told) = unseen(w);
        drop(w.f.engine.block_on(told.delivered()));
        assert_eq!(k, if disconnect { first } else { first + 2 });
        if !disconnect {
            let open = Signed::Withdrawal {
                document: id(9),
                credits: 1,
            };
            let stored =
                super::super::super::unconfirmed::store(&w.f.s, w.f.wallet, id(ME), first, open);
            w.f.engine.block_on(stored).unwrap();
        }
        for restarts in [false, true] {
            if restarts {
                restart(w);
            }
            w.net.lag_for(before, 1);
            let grant = w.f.grant(4 * DASH);
            let other = WithdrawAmount::Credits { credits: 2 * DASH };
            late(w.withdraw(other, &grant));
            assert!(w.f.unused(&grant));
            assert_eq!(w.net.sent().len(), 1);
        }
        w.net.answer(Answer::Applied { fee: FEE });
        let other = WithdrawAmount::Credits { credits: 2 * DASH };
        w.withdraw(other, &w.f.grant(4 * DASH)).unwrap();
        let at = if disconnect { k + 1 } else { first };
        assert_eq!(nonce_of(&w.net.sent()[1]), at);
    }
}

/// A change of the keys takes the nonce of a stored write that is still open, but not on
/// an answer from before that was used, in this session or an earlier one. Mutant: ask
/// only for the newest nonce.
#[test]
fn a_key_change_takes_no_used_nonce_back() {
    let w = World::new(10 * DASH);
    w.net.answer(Answer::Pending);
    w.pay(false, &w.f.grant(2 * DASH)).unwrap_err();
    let k = nonce_of(&w.net.sent()[0]);
    w.net.other_write(k + 1);
    w.age(11 * 60);
    let between = w.net.state();
    restart(&w);
    assert_eq!(withdrawal_owner(&w, between), NonceOwner::Open(k));
    w.net.execute_pending();
    assert!(told_landed(
        &w.pay(false, &w.f.grant(2 * DASH)).unwrap_err()
    ));
    for _ in 0..2 {
        assert_eq!(withdrawal_owner(&w, between), NonceOwner::Behind);
        assert_eq!(withdrawal_owner(&w, w.net.state()), NonceOwner::Free);
        restart(&w);
    }
}

fn told_landed(e: &CreditsError) -> bool {
    matches!(e, CreditsError::WithdrawalLanded { .. })
}

/// Where the used nonce can't be written, the row it was to take the place of stays,
/// and is decided once more after a restart. Mutant: delete it alone.
#[test]
fn a_used_nonce_that_is_not_kept_leaves_its_row() {
    let w = World::new(10 * DASH);
    w.sql(
        "CREATE TRIGGER refuse BEFORE INSERT ON settings_kv
         WHEN new.key LIKE 'platform_identity/used_nonce/%'
         BEGIN SELECT RAISE(ABORT, 'refused'); END;",
    );
    let ask = WithdrawAmount::Credits { credits: DASH };
    w.net.answer(Answer::Applied { fee: FEE });
    w.withdraw(ask, &w.f.grant(2 * DASH)).unwrap();
    assert_eq!(w.kept_nonce(), None);
    w.sql("DROP TRIGGER refuse;");
    restart(&w);
    let told = w.withdraw(ask, &w.f.grant(2 * DASH)).unwrap_err();
    assert!(matches!(told, CreditsError::WithdrawalLanded { .. }));
    assert_eq!(w.kept_nonce(), Some(nonce_of(&w.net.sent()[0])));
}

/// A restore over what is left of the wallet keeps it, and a removal deletes it.
#[test]
fn a_restore_keeps_the_used_nonce_and_a_removal_deletes_it() {
    let w = World::new(DASH);
    w.learn(7);
    let wallet = w.f.wallet.to_string();
    let db = w.f.s.live().unwrap().appdb;
    let backup = dw_appdb::BackupRows {
        tables: &[],
        replace: true,
    };
    let keep_new = |_: &str, _: &str, new: &str| new.to_owned();
    db.write_settings_and_locks(&wallet, &[], &keep_new, &[], 9, Some(backup))
        .unwrap();
    assert_eq!(w.kept_nonce(), Some(7));
    db.delete_wallet(&wallet).unwrap();
    assert_eq!(w.kept_nonce(), None);
}

/// What is kept is merged with what is known, whichever is newer, also where a session
/// didn't read it first. Mutant: write what is known over it.
#[test]
fn what_is_kept_is_merged() {
    let w = World::new(DASH);
    for (state, kept) in [(7, 7), (5, 7), (9 | 1 << 40, 9 | 1 << 40), (9, 9), (8, 9)] {
        restart(&w);
        w.learn(state);
        assert_eq!(w.kept(), Some(kept), "{state}");
    }
}

/// What can't be read, or is of a later version, counts as unknown: nothing is signed
/// on an answer from before that was noticed, however often, nor on one that a clock
/// being off could put there. One from five minutes after goes on and is kept.
/// Mutants: take the value for none; go on with any answer.
#[test]
fn an_unreadable_value_waits_for_an_answer_from_after() {
    let other = World::new(DASH);
    let damaged = used_nonce::value(&other.f.s, &other.f.wallet.to_string(), id(ME), (9, 1))
        .replace("\"state\":9", "\"state\":900000");
    for value in ["", "{}", r#"{"v":2,"state":1,"at":1,"sum":""}"#, &damaged] {
        let w = World::new(10 * DASH);
        let newest = nonce_of_state(w.net.state()) + 3;
        (1..=3).for_each(|n| w.net.other_write(newest - 3 + n));
        w.put(value);
        w.net.answer(Answer::Applied { fee: TRANSFER_FEE });
        let grant = w.f.grant(4 * DASH);
        let ask = WithdrawAmount::Credits { credits: DASH };
        let now = crate::events::unix_now();
        for (nonce, at) in [
            (newest - 3, now - 60),
            (newest, now),
            (newest, now + 4 * 60),
        ] {
            w.answers(nonce, at);
            for _ in 0..4 {
                late(w.transfer_to(&w.own(), ask, &grant));
            }
        }
        // A restart starts the wait anew.
        restart(&w);
        w.answers(newest, now);
        late(w.transfer_to(&w.own(), ask, &grant));
        assert_eq!(w.kept_nonce(), None);
        w.answers(newest, now + 6 * 60);
        w.transfer_to(&w.own(), ask, &grant).unwrap();
        assert_eq!(nonce_of(&w.net.sent()[0]), newest + 1, "{value:?}");
        assert_eq!(w.net.sent().len(), 1);
        assert_eq!(w.kept_nonce(), Some(newest + 1));
    }
}

/// With a slow clock the wait starts at the time of the block that was proved when the
/// value was noticed. Mutant: start it at the clock's.
#[test]
fn a_slow_clock_waits_from_the_block_it_has_seen() {
    let w = World::new(DASH);
    w.put("");
    let block = crate::events::unix_now() + 20 * 60;
    w.answers(3, block);
    assert_eq!(w.is_behind(ME, 3), Err(LATE));
    w.answers(3, block + 4 * 60);
    assert_eq!(w.is_behind(ME, 3), Err(LATE));
    w.answers(3, block + 5 * 60);
    assert_eq!(w.is_behind(ME, 2), Ok(true));
    assert_eq!(w.is_behind(ME, 3), Ok(false));
}

/// What the session saw used while the value could not be read is in the new one too.
/// Mutant: write Platform's alone.
#[test]
fn what_was_seen_used_meanwhile_is_kept_too() {
    let w = World::new(DASH);
    w.put("");
    let now = crate::events::unix_now();
    w.answers(3, now);
    assert_eq!(w.is_behind(ME, 5), Err(LATE));
    w.learn(5);
    assert_eq!(w.kept(), None, "not over what can't be read");
    w.answers(3, now + 6 * 60);
    assert_eq!(w.is_behind(ME, 4), Ok(true));
    assert_eq!(w.kept(), Some(5));
}

/// Only the identity whose value can't be read waits.
#[test]
fn another_identity_goes_on_beside_an_unreadable_value() {
    let w = World::new(DASH);
    w.put("");
    w.answers(3, crate::events::unix_now());
    assert_eq!(w.is_behind(ME, 3), Err(LATE));
    assert_eq!(w.is_behind(9, 0), Ok(false));
    assert_eq!(w.is_behind(ME, 3), Err(LATE));
}

/// Where the new value can't be written it stays unknown: nothing goes on, and the
/// next try writes it. Mutant: go on without it.
#[test]
fn an_unreadable_value_stays_unknown_until_the_new_one_is_written() {
    let w = World::new(DASH);
    w.put("");
    let now = crate::events::unix_now();
    w.answers(3, now);
    assert_eq!(w.is_behind(ME, 3), Err(LATE));
    w.sql(
        "CREATE TRIGGER refuse BEFORE UPDATE ON settings_kv
         WHEN new.key LIKE 'platform_identity/used_nonce/%'
         BEGIN SELECT RAISE(ABORT, 'refused'); END;
         CREATE TRIGGER refuse_new BEFORE INSERT ON settings_kv
         WHEN new.key LIKE 'platform_identity/used_nonce/%'
         BEGIN SELECT RAISE(ABORT, 'refused'); END;",
    );
    w.answers(3, now + 6 * 60);
    for _ in 0..2 {
        assert_eq!(w.is_behind(ME, 3), Err("storage"));
        assert_eq!(w.kept_nonce(), None);
    }
    w.sql("DROP TRIGGER refuse; DROP TRIGGER refuse_new;");
    assert_eq!(w.is_behind(ME, 3), Ok(false));
    assert_eq!(w.kept_nonce(), Some(3));
}

fn nonce_of_state(state: u64) -> u64 {
    state & IDENTITY_NONCE_VALUE_FILTER
}

/// On a test network that was started over what is kept falls with the old chain, an
/// hour after the last of it was learned. On mainnet, for an answer that can be from just
/// before, and where the clock was ahead then, it stays. Mutants: keep it for good; drop
/// it on mainnet; take a time to come for long ago.
#[test]
fn a_restarted_test_network_drops_what_is_kept() {
    use crate::DashNetwork::{Mainnet, Testnet};
    let hour = HOUR as i64;
    for (network, ago, goes) in [
        (Testnet, hour, true),
        (Testnet, hour - 60, false),
        (Testnet, -60, false),
        (Testnet, -2 * hour, false),
        (Mainnet, hour, false),
    ] {
        let name = format!("{network:?} {ago}");
        let w = World::on(network, 10 * DASH);
        let at = crate::events::unix_now().saturating_add_signed(-ago);
        w.put(&used_nonce::value(
            &w.f.s,
            &w.f.wallet.to_string(),
            id(ME),
            (40, at),
        ));
        let owner = withdrawal_owner(&w, 2);
        assert_eq!(owner == NonceOwner::Free, goes, "{name}");
        assert_eq!(owner == NonceOwner::Behind, !goes, "{name}");
        assert_eq!(w.kept_nonce(), (!goes).then_some(40), "{name}");
    }
}

/// What another wallet of the app kept of the identity goes with it, or the next start
/// would learn it from there. Mutant: drop this wallet's alone.
#[test]
fn a_restarted_test_network_drops_what_every_wallet_keeps() {
    let w = World::on(crate::DashNetwork::Testnet, 10 * DASH);
    let (scope, key) = w.scope_and_key();
    let (own, other) = (w.f.wallet.to_string(), "22".repeat(32));
    let at = crate::events::unix_now() - HOUR;
    let db = w.f.s.live().unwrap().appdb;
    for (wallet, scope) in [(&own, scope), (&other, dw_appdb::local_scope(&other))] {
        let value = used_nonce::value(&w.f.s, wallet, id(ME), (40, at));
        db.set_setting_durable(&scope, &key, Some(&value)).unwrap();
    }
    assert_eq!(withdrawal_owner(&w, 2), NonceOwner::Free);
    assert!(db.local_settings_of_key(&key).unwrap().is_empty());
}

fn withdrawal_owner(w: &World, state: u64) -> NonceOwner {
    let owner = ownership(&w.f.s, w.f.wallet, id(ME), state);
    w.f.engine.block_on(owner).unwrap()
}

/// Enabling keys after a restart signs nothing on an answer from before either.
#[test]
fn enabling_keys_after_a_restart_waits_for_a_current_answer() {
    use super::super::super::flows::KEY_UPDATE_CREDITS;
    let w = World::of(Fixture::with_keys(keys(false), 10 * DASH), 10 * DASH);
    w.learn(5);
    w.f.net.nonces.lock().unwrap().insert(id(ME), (4, 9));
    let grant = w.f.grant(KEY_UPDATE_CREDITS);
    assert_eq!(w.f.enable_keys(&grant).unwrap_err().code(), LATE);
    assert!(w.f.unused(&grant));
    w.f.net.nonces.lock().unwrap().insert(id(ME), (5, 9));
    w.f.enable_keys(&grant).unwrap();
    assert_eq!(w.kept_nonce(), Some(6));
}

/// One that never ran and whose nonce is 24 below the newest: Platform goes on showing
/// that nonce open and refuses it. Said once that it can't be told, transfers, key
/// changes and withdrawals go on, also after a restart. Mutant: keep that nonce as used.
#[test]
fn a_nonce_at_the_end_of_the_window_locks_nothing() {
    for (transfer, restarts) in [(false, false), (false, true), (true, false), (true, true)] {
        let w = World::new(10 * DASH);
        w.net.answer(Answer::Pending);
        w.pay(transfer, &w.f.grant(2 * DASH)).unwrap_err();
        let k = nonce_of(&w.net.sent()[0]);
        (k + 1..=k + 24).for_each(|n| w.net.other_write(n));
        w.age(HOUR as i64);
        let state = w.net.state();
        if !transfer {
            let said = w.pay(true, &w.f.grant(2 * DASH)).unwrap_err();
            assert_eq!(said.code(), "credits.earlier_withdrawal_unknown");
        }
        if restarts && transfer {
            restart(&w);
        }
        w.applies(true);
        w.pay(true, &w.f.grant(2 * DASH)).unwrap();
        assert_eq!(nonce_of(&w.net.sent()[1]), k + 25, "{transfer} {restarts}");
        if restarts {
            restart(&w);
        }
        assert_eq!(withdrawal_owner(&w, w.net.state()), NonceOwner::Free);
        assert_ne!(w.net.state(), state);
    }
}

/// The same before anything else is signed: an answer that shows that nonce open is a
/// current one. Mutant: the same.
#[test]
fn a_current_answer_with_such_a_nonce_is_not_from_before() {
    let w = World::new(10 * DASH);
    w.net.answer(Answer::Pending);
    w.pay(false, &w.f.grant(2 * DASH)).unwrap_err();
    let k = nonce_of(&w.net.sent()[0]);
    (k + 1..=k + 24).for_each(|n| w.net.other_write(n));
    w.pay(true, &w.f.grant(2 * DASH)).unwrap_err();
    for _ in 0..2 {
        assert_eq!(w.is_behind(ME, w.net.state()), Ok(false));
        restart(&w);
    }
}

/// An equal withdrawal by another device, or by this one before all it knew was lost,
/// that an older answer doesn't show: its document is found before anything is signed,
/// and this one is a second one past it. Mutant: sign at the nonce of that answer.
#[test]
fn an_equal_withdrawal_elsewhere_is_not_taken_for_this_one() {
    let w = World::new(10 * DASH);
    let before = w.net.snapshot();
    w.applies(false);
    w.pay(false, &w.f.grant(2 * DASH)).unwrap();
    let k = nonce_of(&w.net.sent()[0]);
    w.sql("DELETE FROM settings_kv WHERE key LIKE 'platform_identity/%';");
    restart(&w);
    w.net.lag_for(before, ASKS);
    w.pay(false, &w.f.grant(2 * DASH)).unwrap();
    assert_eq!(nonce_of(&w.net.sent()[1]), k + 1);
    assert_eq!(w.net.landed(), 2);
}

/// What another wallet of the app keeps of the same identity counts for this one too.
/// Mutant: read only its own.
#[test]
fn what_another_wallet_knows_of_the_identity_counts() {
    let w = World::new(DASH);
    let (_, key) = w.scope_and_key();
    let wallet = "22".repeat(32);
    let other = dw_appdb::local_scope(&wallet);
    let db = w.f.s.live().unwrap().appdb;
    let now = crate::events::unix_now();
    let value = used_nonce::value(&w.f.s, &wallet, id(ME), (7, now));
    db.set_setting(&other, &key, Some(&value)).unwrap();
    assert_eq!(w.is_behind(ME, 6), Ok(true));
    assert_eq!(w.is_behind(ME, 7), Ok(false));
    w.learn(8);
    assert_eq!(w.kept(), Some(8));
}

/// Something signed at the nonce of one whose answer is on its way, before anything
/// showed it used: the next one is told that the first went through, as the other
/// didn't. Mutant: pass over the whole row.
#[test]
fn a_later_one_at_the_nonce_of_an_answer_on_its_way_is_told_of() {
    use super::super::super::unconfirmed;
    let w = World::new(10 * DASH);
    let (k, _, first) = unseen(&w);
    let later = Signed::Withdrawal {
        document: id(9),
        credits: 1,
    };
    (w.f.engine)
        .block_on(unconfirmed::store(&w.f.s, w.f.wallet, id(ME), k, later))
        .unwrap();
    let artifact = first.outcome().withdrawal.clone();
    let told = w.pay(false, &w.f.grant(2 * DASH)).unwrap_err();
    assert_eq!(told, CreditsError::WithdrawalLanded { artifact });
    assert_eq!(w.net.sent().len(), 1);
    w.pay(false, &w.f.grant(2 * DASH)).unwrap();
}

/// How far a number is from the newest, for each kind of write. One of ours that never
/// showed, `below` the newest by now: up to 23 it can still run, so the next one of each
/// kind takes its number; from 24 on it can't, which is said, and the next number is
/// taken. Nothing is refused for longer than that.
#[test]
fn the_window_below_for_each_kind_of_write() {
    for below in [22, 23, 24, 25] {
        for transfer in [false, true] {
            let w = World::new(10 * DASH);
            w.net.answer(Answer::Pending);
            w.pay(false, &w.f.grant(2 * DASH)).unwrap_err();
            let k = nonce_of(&w.net.sent()[0]);
            (k + 1..=k + below).for_each(|n| w.net.other_write(n));
            w.age(11 * 60);
            restart(&w);
            let open = below < 24;
            let owner = match open {
                true => NonceOwner::Open(k),
                false => NonceOwner::Free,
            };
            assert_eq!(withdrawal_owner(&w, w.net.state()), owner, "{below} below");
            w.applies(transfer);
            if !open {
                let said = w.pay(transfer, &w.f.grant(2 * DASH)).unwrap_err();
                assert_eq!(said.code(), "credits.earlier_withdrawal_unknown");
            }
            let paid = w.pay(transfer, &w.f.grant(2 * DASH));
            // Beside a withdrawal at the same number nobody can tell that a transfer ran.
            assert!(paid.is_ok() || open && transfer, "{below} below: {paid:?}");
            let at = if open { k } else { k + below + 1 };
            assert_eq!(nonce_of(&w.net.sent()[1]), at, "{below} below, {transfer}");
            assert_eq!(withdrawal_owner(&w, w.net.state()), NonceOwner::Free);
        }
    }
}

/// An answer that is `behind` what is known to be used: a transfer and a key change wait
/// for a current one. A withdrawal, which its own document decides, takes the number past
/// what is known, up to 24 ahead of the answer, as far as Platform goes.
#[test]
fn the_window_ahead_for_each_kind_of_write() {
    for behind in [22, 23, 24, 25] {
        let w = World::new(10 * DASH);
        let before = w.net.snapshot();
        let newest = nonce_of_state(before.0) + behind;
        (nonce_of_state(before.0) + 1..=newest).for_each(|n| w.net.other_write(n));
        w.learn(w.net.state());
        w.net.lag_for(before, 2 * ASKS);
        assert_eq!(withdrawal_owner(&w, before.0), NonceOwner::Behind);
        late(w.pay(true, &w.f.grant(2 * DASH)));
        w.applies(false);
        let withdrawn = w.pay(false, &w.f.grant(2 * DASH));
        if behind + 1 > 24 {
            late(withdrawn);
            assert!(w.net.sent().is_empty(), "{behind} behind");
        } else {
            withdrawn.unwrap();
            assert_eq!(nonce_of(&w.net.sent()[0]), newest + 1, "{behind} behind");
        }
    }
}

/// Equal withdrawals elsewhere, `n` of them one after the other, and an answer from
/// before them all, which every read of the number gives.
fn equal_ones_elsewhere(n: u64) -> (World, u64) {
    let w = World::new(20 * DASH);
    let before = w.net.snapshot();
    w.applies(false);
    for _ in 0..n {
        w.pay(false, &w.f.grant(2 * DASH)).unwrap();
    }
    let first = nonce_of(&w.net.sent()[0]);
    w.net.sent.lock().unwrap().clear();
    w.sql("DELETE FROM settings_kv WHERE key LIKE 'platform_identity/%';");
    restart(&w);
    w.net.lag(before);
    (w, first)
}

/// Each document found moves this withdrawal on by its own number alone, so that none is
/// left out: what Platform shows in the end has no number open below the newest. After
/// three the try ends as if Platform didn't answer, the approval unused, and the next
/// one goes on from there. Mutants: step on without a document; by two.
#[test]
fn each_equal_withdrawal_found_is_one_step() {
    for n in [1, 2, 3, 4] {
        let (w, first) = equal_ones_elsewhere(n);
        let state = w.net.state();
        let grant = w.f.grant(2 * DASH);
        if n >= 3 {
            late(w.pay(false, &grant));
            assert!(w.f.unused(&grant) && w.net.sent().is_empty(), "{n}");
            assert_eq!(w.kept_nonce(), Some(first + 2), "{n}");
        }
        w.pay(false, &grant).unwrap();
        assert_eq!(nonce_of(&w.net.sent()[0]), first + n, "{n}");
        let open = |state: u64| state >> 40;
        assert_eq!(
            open(w.net.state()),
            (open(state) << 1) & ((1 << 24) - 1),
            "{n}"
        );
        assert_eq!(w.net.landed() as u64, n + 1);
    }
}

/// Beside one of ours that is open at the number, to another address or of another amount
/// to the same one, an equal withdrawal elsewhere is looked for too: on an answer from
/// before it nothing is signed there, as its document would pass for this one's. Mutant:
/// look only where nothing is stored.
#[test]
fn an_equal_one_elsewhere_is_found_beside_an_open_row() {
    for same_address in [false, true] {
        let (w, first) = equal_ones_elsewhere(1);
        let script = destination(w.f.s.vault.network(), &w.to).unwrap();
        let document = match same_address {
            true => document_id(&id(ME), first, &script),
            false => id(9),
        };
        let credits = 5 * DASH;
        let ours = Signed::Withdrawal { document, credits };
        let stored =
            super::super::super::unconfirmed::store(&w.f.s, w.f.wallet, id(ME), first, ours);
        w.f.engine.block_on(stored).unwrap();
        let grant = w.f.grant(2 * DASH);
        late(w.pay(false, &grant));
        w.net.caught_up();
        let unknown = w.pay(false, &grant).unwrap_err();
        assert_eq!(unknown, CreditsError::EarlierWithdrawalUnknown);
        assert!(w.f.unused(&grant) && w.net.sent().is_empty());
        w.pay(false, &grant).unwrap();
        assert_eq!(nonce_of(&w.net.sent()[0]), first + 1);
        assert_eq!(w.net.landed(), 2);
    }
}

/// A document found and no answer about the next number: nothing is signed, the approval
/// is unused, and only the number found is known to be used. The next try goes on with
/// the one after it. Mutant: keep the number that was asked about.
#[test]
fn a_failed_read_after_an_equal_one_leaves_no_number_out() {
    let (w, first) = equal_ones_elsewhere(1);
    *w.net.reads_left.lock().unwrap() = Some(1);
    let grant = w.f.grant(2 * DASH);
    late(w.pay(false, &grant));
    assert!(w.f.unused(&grant));
    assert!(w.net.sent().is_empty());
    assert_eq!(w.kept_nonce(), Some(first));
    *w.net.reads_left.lock().unwrap() = None;
    for restarts in [false, true] {
        if restarts {
            restart(&w);
        }
        w.pay(false, &w.f.grant(2 * DASH)).unwrap();
    }
    let sent: Vec<_> = w.net.sent().iter().map(nonce_of).collect();
    assert_eq!(sent, [first + 1, first + 2]);
}
