//! What is stored of a withdrawal or a transfer whose outcome is not known, and
//! how it is decided after a restart.

use super::super::super::credits::WithdrawToPlatformOutcome;
use super::super::super::platform_moves::parse;
use super::super::super::requests::tests::keys;
use super::super::super::unconfirmed;
use super::*;

const HOUR: i64 = 60 * 60;
const ASK: WithdrawAmount = WithdrawAmount::Credits { credits: DASH };

fn code<T: std::fmt::Debug>(r: Result<T, CreditsError>) -> &'static str {
    r.unwrap_err().code()
}

impl World {
    fn ask(&self) -> Result<WithdrawOutcome, CreditsError> {
        self.withdraw(ASK, &self.f.grant(4 * DASH))
    }

    fn rows(&self) -> Vec<(String, String)> {
        stored(&self.f.s, self.f.wallet)
    }

    /// The one row that is stored.
    fn only_row(&self) -> Row {
        let rows = unconfirmed::rows(&self.f.s, self.f.wallet, id(ME));
        let mut rows = self.f.engine.block_on(rows).unwrap();
        assert_eq!(rows.len(), 1);
        rows.remove(0)
    }

    /// What is decided of it now.
    fn decided(&self) -> Decided {
        let (row, read) = (self.only_row(), self.net.snapshot());
        let decided = executed(&*self.net, &self.f.s, &row, id(ME), read);
        self.f.engine.block_on(decided).unwrap()
    }

    pub(super) fn age(&self, secs: i64) {
        age(&self.f.s, self.f.wallet, secs);
    }

    /// Writes `sql` into the wallet's database, past the app.
    pub(super) fn sql(&self, sql: &str) {
        let path = self.f.s.data_dir().join(dw_appdb::APP_DB_FILE);
        rusqlite::Connection::open(path)
            .unwrap()
            .execute_batch(sql)
            .unwrap();
    }
}

/// A withdrawal of unknown outcome asked again signs at the first one's nonce, in
/// the same session and after a restart.
#[test]
fn a_withdrawal_asked_again_after_a_restart_executes_once() {
    for restarts in [false, true] {
        let w = World::new(10 * DASH);
        w.net.answer(Answer::Pending);
        assert_eq!(code(w.ask()), "platform.broadcast_unknown");
        let k = nonce_of(&w.net.sent()[0]);
        w.net.other_write(k + 1);
        if restarts {
            restart(&w);
        }
        assert_eq!(code(w.ask()), "platform.broadcast_unknown");
        assert_eq!(nonce_of(&w.net.sent()[1]), k);
        w.net.execute_pending();
        assert_eq!(w.net.landed(), 1);

        restart(&w);
        w.net.answer(Answer::Applied { fee: FEE });
        assert_eq!(w.ask().unwrap_err(), went_through(&w, k));
        w.ask().unwrap();
        assert_eq!(nonce_of(&w.net.sent()[2]), k + 2);
        assert!(w.rows().is_empty());
    }
}

/// The same with a transfer, which waits for the first one a while.
#[test]
fn a_transfer_asked_again_after_a_restart_executes_once() {
    let w = World::new(10 * DASH);
    w.net.answer(Answer::Pending);
    assert_eq!(code(w.send(DASH)), "platform.broadcast_unknown");
    let k = nonce_of(&w.net.sent()[0]);
    w.net.other_write(k + 1);
    restart(&w);
    w.age(10 * 60 - 30);
    assert_eq!(code(w.send(DASH)), "credits.move_pending");
    assert_eq!(w.net.sent().len(), 1);
    w.age(30);
    assert_eq!(code(w.send(DASH)), "platform.broadcast_unknown");
    assert_eq!(nonce_of(&w.net.sent()[1]), k);
    w.net.execute_pending();
    assert_eq!(w.executed(), 1);
}

/// Nothing is sent that is not stored, and the answer says so.
#[test]
fn nothing_is_sent_that_could_not_be_stored() {
    let w = World::new(10 * DASH);
    w.sql(
        "CREATE TRIGGER refuse BEFORE INSERT ON settings_kv
         WHEN new.key LIKE 'platform_identity/unconfirmed/%'
         BEGIN SELECT RAISE(ABORT, 'refused'); END;",
    );
    assert_eq!(code(w.ask()), "storage");
    assert_eq!(code(w.send(DASH)), "storage");
    assert!(w.net.sent().is_empty());
    w.sql("DROP TRIGGER refuse;");
    w.ask().unwrap();
    assert!(w.rows().is_empty());
}

/// Where the record could not be saved, the approval of that try covers the next one:
/// nothing of it was sent. Mutant: count it as spent.
#[test]
fn what_was_not_stored_spends_nothing() {
    use super::super::super::flows::FlowKind;
    for transfer in [false, true] {
        let w = World::new(10 * DASH);
        let credits = WithdrawAmount::Credits { credits: DASH };
        let own = w.own();
        let lease = (w.f).flow(FlowKind::Withdraw, vec![w.f.grant(DASH + DASH / 2)]);
        let ask = || match transfer {
            true => w.transfer_to(&own, credits, &lease).map(|_| ()),
            false => w.withdraw(credits, &lease).map(|_| ()),
        };
        w.sql(
            "CREATE TRIGGER refuse BEFORE INSERT ON settings_kv
             WHEN new.key LIKE 'platform_identity/unconfirmed/%'
             BEGIN SELECT RAISE(ABORT, 'refused'); END;",
        );
        assert_eq!(code(ask()), "storage");
        w.sql("DROP TRIGGER refuse;");
        w.net.answer(Answer::Applied { fee: FEE });
        ask().unwrap();
    }
}

/// What came of an earlier withdrawal is told by every start until a later one is
/// stored, which then is the one to tell of. Mutants: delete the row once told; keep
/// it beside the later one's.
#[test]
fn an_earlier_one_is_told_until_a_later_one_is_stored() {
    let w = World::new(10 * DASH);
    w.net.answer(Answer::Pending);
    let landed = |r: Result<WithdrawOutcome, CreditsError>| match r {
        Err(CreditsError::WithdrawalLanded { artifact }) => artifact,
        other => panic!("{other:?}"),
    };
    let lost = |r: Result<WithdrawOutcome, CreditsError>| match r {
        Err(CreditsError::Platform(PlatformError::BroadcastUnknown { artifact })) => artifact,
        other => panic!("{other:?}"),
    };
    let first = lost(w.ask());
    w.net.execute_pending();
    for _ in 0..2 {
        restart(&w);
        assert_eq!(landed(w.ask()), first);
        assert_eq!(w.rows().len(), 1);
    }
    let second = lost(w.ask());
    assert_eq!(w.rows().len(), 1);
    w.net.execute_pending();
    restart(&w);
    assert_eq!(landed(w.ask()), second);
}

/// A row that says what it holds: nothing of a key or a signature.
#[test]
fn a_row_is_version_one() {
    let w = World::new(10 * DASH);
    w.net.answer(Answer::Pending);
    w.send(DASH).unwrap_err();
    w.ask().unwrap_err();
    let (key, value) = w.rows().remove(0);
    let me = id(ME).to_string(Encoding::Base58);
    let sent = w.net.sent();
    let k = nonce_of(&sent[0]);
    assert_eq!(key, format!("platform_identity/unconfirmed/{me}/{k}"));
    let mut row: serde_json::Value = serde_json::from_str(&value).unwrap();
    for write in row["writes"].as_array_mut().unwrap() {
        assert!(write["at"].as_u64().unwrap() > 0);
        write["at"] = 7.into();
    }
    let to = parse(&w.own()).unwrap();
    assert_eq!(
        row,
        serde_json::json!({
            "v": 1,
            "unread": false,
            "writes": [
                {
                    "kind": "transfer",
                    "transition": hex::encode(sent[0].transaction_id().unwrap()),
                    "to": hex::encode(to.to_bytes()),
                    "credits": DASH,
                    "to_nonce": 0,
                    "to_before": 0,
                    "identity_before": 10 * DASH,
                    "at": 7,
                },
                {
                    "kind": "withdrawal",
                    "document": document_id(&id(ME), k, &w.script).to_string(Encoding::Base58),
                    "credits": DASH,
                    "at": 7,
                },
            ],
        })
    );
}

/// A nonce another device used, with no document: nobody can tell later whether the
/// withdrawal ran and its document was deleted. Said once in a session, with the grant
/// unused; the next one goes on, and the row with it. Mutant: take it for not run.
#[test]
fn a_missing_document_is_no_proof_later() {
    for secs in [0, 30, HOUR, -60] {
        let w = World::new(10 * DASH);
        w.net.answer(Answer::Pending);
        w.ask().unwrap_err();
        let k = nonce_of(&w.net.sent()[0]);
        w.net.other_write(k);
        w.age(secs);
        w.net.answer(Answer::Applied { fee: FEE });
        let grant = w.f.grant(4 * DASH);
        for _ in 0..2 {
            restart(&w);
            let refused = w.withdraw(ASK, &grant);
            assert_eq!(code(refused), "credits.earlier_withdrawal_unknown");
        }
        assert!(w.f.unused(&grant));
        assert_eq!(w.net.sent().len(), 1);
        w.ask().unwrap();
        assert_eq!(nonce_of(&w.net.sent()[1]), k + 1);
        assert!(w.rows().is_empty());
        restart(&w);
        w.ask().unwrap();
    }
}

/// Of two writes at a used nonce one is named only if nothing else can have run there:
/// every pair of what two transfers' addresses show, each to its own, and a withdrawal
/// beside a transfer. Of the same amount to the same address either may be named.
/// Mutants: name the one that shows beside an unclear one; name the exact one.
#[test]
fn of_two_writes_at_a_nonce_only_a_sure_one_is_named() {
    /// What a transfer's address shows of its `DASH * n`.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Shows {
        Exact,
        More,
        Nothing,
        Unclear,
    }
    use Shows::{Exact, More, Nothing, Unclear};
    let all = [Exact, More, Nothing, Unclear];
    let to = |n: u8| PlatformAddress::P2pkh([n; 20]);
    let show = |w: &World, n: u8, credits: u64, shows: Shows| {
        let (now, spent) = match shows {
            Exact => (credits, 0),
            More => (credits + 1, 0),
            Nothing => (0, 0),
            Unclear => (0, 1),
        };
        w.net.addresses.lock().unwrap().insert(to(n), now);
        w.net.address_nonces.lock().unwrap().insert(to(n), spent);
    };
    // A transfer to address `n`, signed at nonce `k`.
    let sign = |w: &World, k: u64, n: u8, credits: u64, hash: u8| {
        let effect = Effect {
            to: to(n),
            credits,
            to_nonce: 0,
            to_before: 0,
            identity_before: 10 * DASH,
        };
        let signed = Signed::Transfer {
            st_hash: [hash; 32],
            effect,
        };
        let stored = unconfirmed::store(&w.f.s, w.f.wallet, id(ME), k, signed);
        w.f.engine.block_on(stored).unwrap();
        signed
    };
    let used = |k: u64| {
        let w = World::new(10 * DASH);
        w.net.other_write(k);
        *w.net.balance.lock().unwrap() = Some(DASH);
        w
    };
    let k = (World::new(0).net.snapshot().0 & IDENTITY_NONCE_VALUE_FILTER) + 1;
    for a in all {
        for b in all {
            let w = used(k);
            let first = sign(&w, k, 1, DASH, 1);
            let second = sign(&w, k, 2, 2 * DASH, 2);
            show(&w, 1, DASH, a);
            show(&w, 2, 2 * DASH, b);
            let did = |s: Shows| matches!(s, Exact | More);
            let want = match (a, b) {
                (Nothing, Nothing) => Decided::Never,
                (a, Nothing) if did(a) => Decided::Landed(first),
                (Nothing, b) if did(b) => Decided::Landed(second),
                _ => Decided::Unknown,
            };
            assert_eq!(w.decided(), want, "{a:?} {b:?}");
        }

        let w = used(k);
        let first = sign(&w, k, 1, DASH, 1);
        sign(&w, k, 1, DASH, 2);
        show(&w, 1, DASH, a);
        let want = match a {
            Exact | More => Decided::Landed(first),
            Nothing => Decided::Never,
            Unclear => Decided::Unknown,
        };
        assert_eq!(w.decided(), want, "twice the same, {a:?}");

        for ran in [false, true] {
            let w = World::new(10 * DASH);
            w.net.answer(Answer::Pending);
            w.ask().unwrap_err();
            let k = nonce_of(&w.net.sent()[0]);
            let withdrawal = w.only_row().writes[0].signed;
            sign(&w, k, 1, DASH, 1);
            if ran {
                w.net.execute_pending();
            } else {
                w.net.other_write(k);
                *w.net.balance.lock().unwrap() = Some(DASH);
            }
            show(&w, 1, DASH, a);
            let want = match ran {
                true => Decided::Landed(withdrawal),
                false => Decided::Unknown,
            };
            assert_eq!(w.decided(), want, "beside a withdrawal, {a:?}");
        }
    }
}

/// A withdrawal whose nonce is free 24 below the newest can't run any more: storing
/// the nonce is refused. Said once that it can't be told, the next one goes on at the
/// next nonce; at 23 below they still share it. Mutant: share it at 24.
#[test]
fn a_withdrawal_at_the_end_of_the_window_holds_nothing_back() {
    for (below, shares) in [(23, true), (24, false)] {
        let w = World::new(10 * DASH);
        w.net.answer(Answer::Pending);
        w.ask().unwrap_err();
        let k = nonce_of(&w.net.sent()[0]);
        (k + 1..=k + below).for_each(|n| w.net.other_write(n));
        restart(&w);
        w.net.answer(Answer::Applied { fee: FEE });
        if !shares {
            assert_eq!(code(w.ask()), "credits.earlier_withdrawal_unknown");
        }
        w.ask().unwrap();
        let at = if shares { k } else { k + below + 1 };
        assert_eq!(nonce_of(&w.net.sent()[1]), at, "{below} below");
        w.net.execute_pending();
        assert_eq!(w.net.landed(), 1, "{below} below");
        assert!(w.rows().is_empty());
    }
}

/// A withdrawal refused at its execution, whose nonce is used and whose document is
/// missing: the refusal is said, and the next one says first that it may have run,
/// also in the same session, as another device can have deleted the document. Mutant:
/// take the missing document for proof in the call that signed it.
#[test]
fn a_refused_withdrawal_may_still_have_run() {
    let w = World::new(10 * DASH);
    w.net.answer(Answer::Refused);
    assert_eq!(code(w.ask()), "platform.insufficient_credits");
    assert_eq!(w.rows().len(), 1);
    w.net.answer(Answer::Applied { fee: FEE });
    assert_eq!(code(w.ask()), "credits.earlier_withdrawal_unknown");
    assert_eq!(w.net.sent().len(), 1);
    w.ask().unwrap();
    assert!(w.rows().is_empty());
}

/// A nonce another device used, and a transfer whose effect does not show: it
/// did not run if nothing left its address since, and else it can't be told.
#[test]
fn a_transfer_did_not_run_only_if_nothing_left_its_address() {
    for spent in [false, true] {
        let w = World::new(10 * DASH);
        let to = parse(&w.own()).unwrap();
        w.net.deposit(to, DASH);
        w.net.answer(Answer::Pending);
        w.send(DASH).unwrap_err();
        let k = nonce_of(&w.net.sent()[0]);
        w.net.other_write(k);
        if spent {
            w.net.spend(to, DASH / 2);
        }
        restart(&w);
        w.net.answer(Answer::Applied { fee: FEE });
        if spent {
            assert_eq!(code(w.ask()), "credits.earlier_unknown");
        }
        w.ask().unwrap();
        assert_eq!(nonce_of(&w.net.sent()[1]), k + 1);
    }
}

/// A row that can't be read still holds its nonce: the next one takes it, and
/// once it is used nobody knows by which.
#[test]
fn a_row_that_cannot_be_read_still_holds_its_nonce() {
    for value in [
        "",
        "{}",
        r#"{"v":2,"unread":false,"writes":[]}"#,
        r#"{"v":1,"unread":false,"writes":[{"kind":"withdrawal","document":"?","credits":1,"at":1}]}"#,
    ] {
        let w = World::new(10 * DASH);
        w.net.answer(Answer::Pending);
        w.ask().unwrap_err();
        let k = nonce_of(&w.net.sent()[0]);
        let (key, _) = w.rows().remove(0);
        let scope = dw_appdb::local_scope(&w.f.wallet.to_string());
        let db = w.f.s.live().unwrap().appdb;
        db.set_setting(&scope, &key, Some(value)).unwrap();
        w.net.other_write(k + 1);
        restart(&w);
        assert_eq!(code(w.ask()), "platform.broadcast_unknown");
        assert_eq!(nonce_of(&w.net.sent()[1]), k);
        w.net.other_write(k);
        w.net.answer(Answer::Applied { fee: FEE });
        restart(&w);
        assert_eq!(code(w.ask()), "credits.earlier_unknown");
        w.ask().unwrap();
        assert_eq!(nonce_of(&w.net.sent()[2]), k + 2);
    }
}

/// A test network that was started over counts from the start: what was signed
/// before says nothing of it. On mainnet, and for an answer that can be from just
/// before the withdrawal, such a nonce is refused.
#[test]
fn a_restarted_test_network_forgets_what_was_signed_before() {
    use crate::DashNetwork::{Mainnet, Testnet};
    for (network, secs, goes) in [
        (Testnet, HOUR, true),
        (Testnet, HOUR - 60, false),
        (Mainnet, HOUR, false),
    ] {
        let w = World::on(network, 10 * DASH);
        for n in 5..=40 {
            w.net.other_write(n);
        }
        w.net.answer(Answer::Pending);
        w.ask().unwrap_err();
        assert_eq!(nonce_of(&w.net.sent()[0]), 41);
        w.age(secs);
        restart(&w);
        *w.net.used.lock().unwrap() = (1..=2).collect();
        w.net.answer(Answer::Applied { fee: FEE });
        if goes {
            w.ask().unwrap();
            assert_eq!(nonce_of(&w.net.sent()[1]), 3);
            assert!(w.rows().is_empty());
        } else {
            assert_eq!(code(w.ask()), "platform.unavailable");
            assert_eq!(w.rows().len(), 1);
            let (key, _) = w.rows().remove(0);
            let scope = dw_appdb::local_scope(&w.f.wallet.to_string());
            let db = w.f.s.live().unwrap().appdb;
            w.age(-secs - 60);
            assert_eq!(code(w.ask()), "platform.unavailable", "a time to come");
            db.set_setting(&scope, &key, Some("{}")).unwrap();
            assert_eq!(code(w.ask()), "platform.unavailable", "no time to read");
            assert_eq!(w.rows().len(), 1);
        }
    }
}

/// Enabling keys waits for a withdrawal of unknown outcome, over a restart too,
/// and then takes its nonce, also where another write took a later one: the
/// withdrawal never runs, and the next one goes on. Mutant: sign at the next nonce.
#[test]
fn enabling_keys_waits_for_a_withdrawal_and_then_takes_its_nonce() {
    for later in [false, true] {
        let credits = 1_000 * DASH;
        let w = World::of(Fixture::with_keys(keys(false), credits), credits);
        w.net.answer(Answer::Pending);
        w.ask().unwrap_err();
        let k = nonce_of(&w.net.sent()[0]);
        if later {
            w.net.other_write(k + 1);
        }
        restart(&w);
        let read = (w.net.state(), 1);
        w.f.net.nonces.lock().unwrap().insert(id(ME), read);
        let grant = w.f.grant(super::super::super::flows::KEY_UPDATE_CREDITS);
        w.age(10 * 60 - 30);
        assert_eq!(
            w.f.enable_keys(&grant).unwrap_err().code(),
            "credits.move_pending"
        );
        assert!(w.f.unused(&grant));
        w.age(30);
        w.f.enable_keys(&grant).unwrap();
        assert_eq!(*w.f.net.add_keys_nonces.lock().unwrap(), [k]);
        w.net.other_write(k);
        w.net.execute_pending();
        assert_eq!(w.net.landed(), 0);
        w.net.answer(Answer::Applied { fee: FEE });
        assert_eq!(code(w.ask()), "credits.earlier_withdrawal_unknown");
        w.ask().unwrap();
        assert_eq!(nonce_of(&w.net.sent()[1]), k + 1 + u64::from(later));
    }
}

/// Keys that are there don't say that our update used the nonce: another device can
/// have added the same. A withdrawal stored at it, which ran, is told before the next
/// one goes on. Mutant: delete what is stored with the keys.
#[test]
fn enabling_keys_deletes_no_stored_withdrawal() {
    let credits = 1_000 * DASH;
    let w = World::of(Fixture::with_keys(keys(false), credits), credits);
    w.net.answer(Answer::Pending);
    w.ask().unwrap_err();
    w.age(10 * 60);
    let read = (w.net.state(), 1);
    w.f.net.nonces.lock().unwrap().insert(id(ME), read);
    let grant = w.f.grant(super::super::super::flows::KEY_UPDATE_CREDITS);
    w.f.enable_keys(&grant).unwrap();
    assert_eq!(w.rows().len(), 1);
    w.net.execute_pending();
    assert_eq!(code(w.ask()), "credits.withdrawal_landed");
    assert_eq!(w.net.sent().len(), 1);
}

/// A transfer that can't be told is asked about before the next one in the same
/// session too. Mutant: take it for decided.
#[test]
fn a_transfer_that_cannot_be_told_is_said_before_the_next() {
    let w = World::new(10 * DASH);
    let own = super::super::super::platform_moves::parse(&w.own()).unwrap();
    let net = Arc::downgrade(&w.net);
    *w.net.before_send.lock().unwrap() = Some(Box::new(move |t: &StateTransition| {
        let net = net.upgrade().unwrap();
        net.other_write(nonce_of(t));
        net.address_nonces.lock().unwrap().insert(own, 1);
    }));
    w.net.answer(Answer::Unknown);
    assert_eq!(code(w.send(DASH)), "platform.broadcast_unknown");
    *w.net.before_send.lock().unwrap() = None;
    w.net.answer(Answer::Applied { fee: FEE });
    assert_eq!(code(w.send(DASH)), "credits.earlier_unknown");
    assert_eq!(w.net.sent().len(), 1);
    w.send(DASH).unwrap();
}

/// A transfer waits for the earlier transfer by that one's own time, not for a later
/// withdrawal at the same nonce. Mutant: go by the latest write.
#[test]
fn a_transfer_waits_for_a_transfer_only() {
    let w = World::new(10 * DASH);
    w.net.answer(Answer::Pending);
    w.send(DASH).unwrap_err();
    assert_eq!(code(w.send(DASH)), "credits.move_pending");
    w.age(10 * 60);
    w.ask().unwrap_err();
    assert_eq!(code(w.send(DASH)), "platform.broadcast_unknown");
    let sent = w.net.sent();
    assert_eq!(sent.len(), 3);
    assert_eq!(nonce_of(&sent[2]), nonce_of(&sent[0]));
}

/// However often the same withdrawal is tried, its first and its last signing are
/// kept. Mutants: keep every one; keep the last alone.
#[test]
fn of_several_alike_the_first_and_the_last_are_kept() {
    let w = World::new(10 * DASH);
    w.net.answer(Answer::Unknown);
    for _ in 0..4 {
        w.ask().unwrap_err();
        w.age(20);
    }
    let (_, value) = w.rows().remove(0);
    let value: serde_json::Value = serde_json::from_str(&value).unwrap();
    let writes = value["writes"].as_array().unwrap();
    let at = |n: usize| writes[n]["at"].as_u64().unwrap();
    assert_eq!(writes.len(), 2);
    assert!((60..=63).contains(&(at(1) - at(0))), "{writes:?}");
}

/// What one wallet decides of a nonce says nothing of another wallet's write at
/// it, of the same identity.
#[test]
fn another_wallets_row_is_its_own() {
    let w = World::new(10 * DASH);
    let other = WalletId([9; 32]);
    let signed = Signed::Withdrawal {
        document: id(8),
        credits: DASH,
    };
    (w.f.engine)
        .block_on(unconfirmed::store(&w.f.s, other, id(ME), 5, signed))
        .unwrap();
    w.ask().unwrap();
    assert_eq!(nonce_of(&w.net.sent()[0]), 5);
    let rows = |wallet| {
        let rows = unconfirmed::rows(&w.f.s, wallet, id(ME));
        w.f.engine.block_on(rows).unwrap().len()
    };
    assert_eq!((rows(w.f.wallet), rows(other)), (0, 1));
}

/// An older version signs without reading or changing the row. Back in this one,
/// the row is decided by what became of its own withdrawal, whichever ran.
#[test]
fn an_older_version_leaves_the_row_as_it_is() {
    for older_ran in [false, true] {
        let w = World::new(10 * DASH);
        w.net.answer(Answer::Pending);
        w.ask().unwrap_err();
        let k = nonce_of(&w.net.sent()[0]);
        let (key, row) = w.rows().remove(0);
        let half = WithdrawAmount::Credits { credits: DASH / 2 };
        w.withdraw(half, &w.f.grant(4 * DASH)).unwrap_err();
        assert_eq!(nonce_of(&w.net.sent()[1]), k);
        let scope = dw_appdb::local_scope(&w.f.wallet.to_string());
        let db = w.f.s.live().unwrap().appdb;
        db.set_setting(&scope, &key, Some(&row)).unwrap();
        if older_ran {
            w.net.pending.lock().unwrap().remove(0);
        }
        w.net.execute_pending();
        restart(&w);
        w.net.answer(Answer::Applied { fee: FEE });
        let told = match older_ran {
            false => went_through(&w, k),
            true => CreditsError::EarlierWithdrawalUnknown,
        };
        assert_eq!(w.ask().unwrap_err(), told);
        w.ask().unwrap();
        assert_eq!(nonce_of(&w.net.sent()[2]), k + 1);
        assert_eq!(w.net.landed(), 2);
        assert!(w.rows().is_empty());
    }
}

/// A restore from a backup over what is left of a wallet that is not in the list any
/// more keeps what was signed: asked again, the withdrawal signs at the same nonce,
/// and one of the two executes. Mutant: delete all of the wallet's rows.
#[test]
fn a_restore_over_the_wallets_rows_keeps_what_was_signed() {
    let w = World::new(10 * DASH);
    w.net.answer(Answer::Pending);
    w.ask().unwrap_err();
    let rows = w.rows();
    let wallet = w.f.wallet.to_string();
    let local = dw_appdb::local_scope(&wallet);
    let db = w.f.s.live().unwrap().appdb;
    for scope in [&wallet, &local] {
        db.set_setting(scope, "left", Some("behind")).unwrap();
    }
    let backup = dw_appdb::BackupRows {
        tables: &[],
        replace: true,
    };
    let keep_new = |_: &str, _: &str, new: &str| new.to_owned();
    db.write_settings_and_locks(&wallet, &[], &keep_new, &[], 9, Some(backup))
        .unwrap();
    for scope in [&wallet, &local] {
        assert_eq!(db.setting(scope, "left").unwrap(), None);
    }
    assert_eq!(w.rows(), rows);

    restart(&w);
    w.net.other_write(nonce_of(&w.net.sent()[0]) + 1);
    w.ask().unwrap_err();
    let sent = w.net.sent();
    assert_eq!(nonce_of(&sent[1]), nonce_of(&sent[0]));
    w.net.execute_pending();
    assert_eq!(w.net.landed(), 1);
}

/// The rows go with the wallet, and another wallet's stay.
#[test]
fn a_removed_wallet_leaves_no_row() {
    let w = World::new(10 * DASH);
    w.net.answer(Answer::Pending);
    w.ask().unwrap_err();
    let other = WalletId([9; 32]);
    let signed = Signed::Withdrawal {
        document: id(8),
        credits: DASH,
    };
    (w.f.engine)
        .block_on(unconfirmed::store(&w.f.s, other, id(ME), 5, signed))
        .unwrap();
    let db = w.f.s.live().unwrap().appdb;
    db.delete_wallet(&w.f.wallet.to_string()).unwrap();
    assert!(w.rows().is_empty());
    assert_eq!(stored(&w.f.s, other).len(), 1);
}

/// What a withdrawal or a transfer that went through answered, and what it is called.
enum Out {
    Withdrawal(Undelivered<WithdrawOutcome>),
    Transfer(Undelivered<WithdrawToPlatformOutcome>),
}

impl Out {
    fn name(&self) -> String {
        match self {
            Self::Withdrawal(o) => o.outcome().withdrawal.clone(),
            Self::Transfer(o) => o.outcome().transition.clone(),
        }
    }
}

impl World {
    /// One of [`DASH`] that goes through, its answer not delivered yet.
    fn undelivered(&self, transfer: bool) -> Out {
        let grant = self.f.grant(4 * DASH);
        match transfer {
            true => Out::Transfer(
                self.undelivered_transfer_to(&self.own(), ASK, &grant)
                    .unwrap(),
            ),
            false => Out::Withdrawal(self.undelivered_to(&self.to, ASK, &grant).unwrap()),
        }
    }

    fn deliver(&self, out: Out) {
        match out {
            Out::Withdrawal(o) => drop(self.f.engine.block_on(o.delivered())),
            Out::Transfer(o) => drop(self.f.engine.block_on(o.delivered())),
        }
    }

    /// Whether each stored row says that it went through.
    fn done(&self) -> Vec<bool> {
        let done = |value: &str| value.contains(r#""done":true"#);
        self.rows().iter().map(|(_, value)| done(value)).collect()
    }

    /// Refuses the writes into the wallet's settings that `when` names.
    fn refuse(&self, when: &str) {
        self.sql(&format!(
            "CREATE TRIGGER refuse BEFORE {when}
             BEGIN SELECT RAISE(ABORT, 'refused'); END;"
        ));
    }
}

const MARK: &str = r#"INSERT ON settings_kv WHEN new.value LIKE '%"done":true%'"#;
const REMOVAL: &str = "DELETE ON settings_kv WHEN old.key LIKE 'platform_identity/unconfirmed/%'";

fn landed_name<T: std::fmt::Debug>(r: Result<T, CreditsError>) -> String {
    match r.unwrap_err() {
        CreditsError::WithdrawalLanded { artifact } => artifact,
        e => panic!("{e:?}"),
    }
}

/// A process that ends before it delivered the answer of one that went through: the
/// next start tells it once, whatever is asked for, with nothing sent. In the session
/// that saw it, it is over. Mutants: no mark and the row gone with the success; tell it
/// only where the same is asked again.
#[test]
fn an_answer_nobody_had_is_told_by_the_next_start() {
    for (first, next) in [(false, false), (false, true), (true, false), (true, true)] {
        let w = World::new(20 * DASH);
        let out = w.undelivered(first);
        let (name, k) = (out.name(), nonce_of(&w.net.sent()[0]));
        drop(out);
        assert_eq!(w.done(), [true]);
        let ask = || match next {
            true => w.send(2 * DASH).map(|_| ()),
            false => {
                let to = address(w.f.s.vault.network(), &CoreScript::new_p2pkh([8; 20]));
                let amount = WithdrawAmount::Credits { credits: 2 * DASH };
                (w.withdraw_to(&to, amount, &w.f.grant(4 * DASH))).map(|_| ())
            }
        };
        for _ in 0..2 {
            restart(&w);
            assert_eq!(landed_name(ask()), name);
            assert_eq!(w.net.sent().len(), 1);
        }
        ask().unwrap();
        assert_eq!(nonce_of(&w.net.sent()[1]), k + 1);
        assert!(w.rows().is_empty());
        restart(&w);
        ask().unwrap();
    }
}

/// The same paid again and again, each time by a new process, as `dwcli` does: none is
/// refused. Mutant: keep the row of an answer that was delivered.
#[test]
fn ten_equal_ones_by_ten_processes_all_go_through() {
    for transfer in [false, true] {
        let w = World::new(40 * DASH);
        for n in 1..=10 {
            let out = w.undelivered(transfer);
            assert_eq!(w.done(), [true]);
            w.deliver(out);
            assert!(w.rows().is_empty());
            assert_eq!(w.net.sent().len(), n);
            restart(&w);
        }
        let nonces: BTreeSet<_> = w.net.sent().iter().map(nonce_of).collect();
        assert_eq!(nonces.len(), 10);
    }
}

/// A second one of the session while the first one's answer is on its way: it goes
/// through, the first stays stored until its own answer is out, and each goes by
/// itself. Mutants: the second's record takes the first's with it; one answer clears
/// both.
#[test]
fn a_second_one_leaves_the_firsts_answer_to_tell() {
    for (transfer, second_first) in [(false, false), (false, true), (true, false), (true, true)] {
        let w = World::new(20 * DASH);
        let (first, second) = (w.undelivered(transfer), w.undelivered(false));
        let names = [first.name(), second.name()];
        assert_eq!(w.done(), [true, true]);
        let (now, left, name) = match second_first {
            true => (second, first, &names[0]),
            false => (first, second, &names[1]),
        };
        w.deliver(now);
        assert_eq!(w.done(), [true]);
        drop(left);
        restart(&w);
        assert_eq!(landed_name(w.ask()), *name);
        w.ask().unwrap();
        assert!(w.rows().is_empty());
    }
}

/// A success that can't be marked is a success, and its row stays as it was, also once
/// the answer is out: nothing says that it went through, so the next start looks it up
/// and tells it. Mutants: answer the failure; remove a row that isn't marked.
#[test]
fn a_success_that_can_not_be_marked_is_one() {
    for (transfer, delivered) in [(false, false), (false, true), (true, false), (true, true)] {
        let w = World::new(20 * DASH);
        w.refuse(MARK);
        let out = w.undelivered(transfer);
        let name = out.name();
        if delivered {
            w.deliver(out);
        }
        assert_eq!(w.done(), [false]);
        w.sql("DROP TRIGGER refuse;");
        restart(&w);
        assert_eq!(landed_name(w.ask()), name);
        w.ask().unwrap();
        assert!(w.rows().is_empty());
    }
}

/// A delivered answer whose row can't be removed is a success, told once more by the
/// next start; in the same session the next one takes the row with it. Mutant: keep it
/// as one still on its way.
#[test]
fn a_row_that_can_not_be_removed_is_told_once_more() {
    for restarts in [false, true] {
        let w = World::new(20 * DASH);
        let out = w.undelivered(false);
        let name = out.name();
        w.refuse(REMOVAL);
        w.deliver(out);
        assert_eq!(w.done(), [true]);
        w.sql("DROP TRIGGER refuse;");
        if restarts {
            restart(&w);
            assert_eq!(landed_name(w.ask()), name);
        }
        let out = w.undelivered(false);
        assert_eq!(w.done(), [true], "its own alone");
        w.deliver(out);
        assert!(w.rows().is_empty());
    }
}

/// On an answer of Platform from before one that went through, whose number that shows
/// open, what is stored wins: nothing is signed, the approval is unused and the first
/// one's success is told, and a key change waits. Mutant: go by the answer.
#[test]
fn a_saved_success_wins_over_an_answer_from_before_it() {
    for first in [false, true] {
        for transfer in [false, true] {
            let w = World::new(20 * DASH);
            let before = w.net.snapshot();
            let out = w.undelivered(first);
            let (name, k) = (out.name(), nonce_of(&w.net.sent()[0]));
            drop(out);
            restart(&w);
            let owner = ownership(&w.f.s, w.f.wallet, id(ME), before.0);
            assert_eq!(w.f.engine.block_on(owner).unwrap(), NonceOwner::Behind);
            w.net.lag_for(before, 1);
            *w.net.stale_reads.lock().unwrap() = 1;
            let grant = w.f.grant(4 * DASH);
            let asked = match transfer {
                true => w.transfer_to(&w.own(), ASK, &grant).map(drop),
                false => w.withdraw(ASK, &grant).map(drop),
            };
            assert_eq!(landed_name(asked), name);
            assert!(w.f.unused(&grant));
            assert_eq!(w.net.sent().len(), 1);
            *w.net.stale_reads.lock().unwrap() = 0;
            w.ask().unwrap();
            assert_eq!(nonce_of(&w.net.sent()[1]), k + 1);
        }
    }
}

/// A key change waits for that no longer than an answer can be old: where Platform still
/// shows the number open after an hour, it takes it. Mutant: wait for good.
#[test]
fn a_saved_success_holds_a_key_change_an_hour_at_most() {
    for network in [crate::DashNetwork::Mainnet, crate::DashNetwork::Testnet] {
        for (secs, waits) in [(HOUR - 60, true), (HOUR, false)] {
            let w = World::on(network.clone(), 20 * DASH);
            let before = w.net.snapshot();
            drop(w.undelivered(false));
            let k = nonce_of(&w.net.sent()[0]);
            w.age(secs);
            // An app that kept no used nonces wrote it.
            w.sql("DELETE FROM settings_kv WHERE key LIKE 'platform_identity/used_nonce/%';");
            restart(&w);
            let owner = ownership(&w.f.s, w.f.wallet, id(ME), before.0);
            let want = if waits {
                NonceOwner::Behind
            } else {
                NonceOwner::Open(k)
            };
            assert_eq!(
                w.f.engine.block_on(owner).unwrap(),
                want,
                "{network:?} {secs}"
            );
        }
    }
}

/// One that went through on a test network that was started over since is forgotten, and
/// nothing is told of it; on mainnet, and where it may only be an old answer, it is told.
/// Mutant: tell it always.
#[test]
fn a_saved_success_of_a_network_started_over_is_forgotten() {
    use crate::DashNetwork::{Mainnet, Testnet};
    for (network, secs, told) in [
        (Testnet, HOUR, false),
        (Testnet, HOUR - 60, true),
        (Mainnet, HOUR, true),
    ] {
        let case = format!("{network:?} {secs}");
        let w = World::on(network, 20 * DASH);
        let out = w.undelivered(false);
        let name = out.name();
        drop(out);
        w.age(secs);
        w.sql("DELETE FROM settings_kv WHERE key LIKE 'platform_identity/used_nonce/%';");
        restart(&w);
        w.net.used.lock().unwrap().clear();
        w.net.documents.lock().unwrap().clear();
        match told {
            true => assert_eq!(landed_name(w.ask()), name, "{case}"),
            false => drop(w.ask().unwrap()),
        }
    }
}

/// An answer that comes out after something else was signed at its nonce leaves the row.
/// Mutant: remove whatever is stored at the nonce.
#[test]
fn a_late_delivery_leaves_what_was_signed_since() {
    let w = World::new(20 * DASH);
    let first = w.undelivered(false);
    let k = nonce_of(&w.net.sent()[0]);
    let later = Signed::Withdrawal {
        document: id(9),
        credits: 1,
    };
    (w.f.engine)
        .block_on(unconfirmed::store(&w.f.s, w.f.wallet, id(ME), k, later))
        .unwrap();
    w.deliver(first);
    assert_eq!(w.rows().len(), 1);
}

/// A key change after a restart goes by Platform's nonce alone past one that went
/// through.
#[test]
fn one_that_went_through_holds_no_key_change() {
    for transfer in [false, true] {
        let w = World::new(20 * DASH);
        drop(w.undelivered(transfer));
        restart(&w);
        let (state, _) = w.net.snapshot();
        let owner = ownership(&w.f.s, w.f.wallet, id(ME), state);
        assert_eq!(w.f.engine.block_on(owner).unwrap(), NonceOwner::Free);
    }
}

/// A version that knows nothing of the record writes past it: it is told as before, and
/// the next one signs past both.
#[test]
fn a_row_of_one_that_went_through_outlasts_a_version_without_the_record() {
    let w = World::new(20 * DASH);
    let out = w.undelivered(false);
    let (name, k) = (out.name(), nonce_of(&w.net.sent()[0]));
    drop(out);
    restart(&w);
    w.net.other_write(k + 1);
    assert_eq!(landed_name(w.ask()), name);
    w.ask().unwrap();
    assert_eq!(nonce_of(&w.net.sent()[1]), k + 2);
}

/// The mark is a field of its own, left out where it says nothing: a row without it
/// reads as before.
#[test]
fn the_mark_is_one_more_field() {
    for transfer in [false, true] {
        let w = World::new(20 * DASH);
        w.net.answer(Answer::Pending);
        match transfer {
            true => drop(w.send(DASH).unwrap_err()),
            false => drop(w.ask().unwrap_err()),
        }
        let open = w.rows().remove(0).1;
        assert!(!open.contains("done"), "{open}");
        let w = World::new(20 * DASH);
        drop(w.undelivered(transfer));
        let row: serde_json::Value = serde_json::from_str(&w.rows()[0].1).unwrap();
        assert_eq!(
            (&row["v"], &row["writes"][0]["done"]),
            (&1.into(), &true.into())
        );
    }
}

/// What the page sends back names one write: its own record goes, once, and nothing
/// else ever does: not that of another write, number, identity or wallet, and not an open
/// one. Mutants: delete what is stored at the number; delete one that isn't marked.
#[test]
fn a_receipt_removes_its_own_record_alone() {
    for transfer in [false, true] {
        let w = World::new(20 * DASH);
        let dp = w.f.s.dashpay(w.f.wallet);
        let receive = |receipt: &str| {
            let received = dp.withdrawal_delivered(receipt.to_owned());
            w.f.engine.block_on(received)
        };
        let receipt = match w.undelivered(transfer) {
            Out::Withdrawal(o) => o.with_receipt().1,
            Out::Transfer(o) => o.with_receipt().1,
        };
        let second = match w.undelivered(false) {
            Out::Withdrawal(o) => o.with_receipt().1,
            Out::Transfer(_) => unreachable!(),
        };
        assert_ne!(receipt, second);
        let parts: Vec<_> = receipt.split('/').collect();
        let other = id(9).to_string(Encoding::Base58);
        for wrong in [
            format!("{}/{}/{other}", parts[0], parts[1]),
            format!("{}/99/{}", parts[0], parts[2]),
            format!("{other}/{}/{}", parts[1], parts[2]),
        ] {
            receive(&wrong).unwrap();
            assert_eq!(w.done(), [true, true], "{wrong}");
        }
        for text in ["", "a/b/c", "//", &format!("{receipt}/1"), parts[0]] {
            assert_eq!(receive(text).unwrap_err().code(), "invalid_argument");
        }
        let elsewhere = w.f.s.dashpay(crate::session::WalletId([7; 32]));
        let received = elsewhere.withdrawal_delivered(receipt.clone());
        w.f.engine.block_on(received).unwrap();
        assert_eq!(w.done(), [true, true]);

        for _ in 0..2 {
            receive(&receipt).unwrap();
            assert_eq!(w.done(), [true], "the second one's stays");
        }
        restart(&w);
        assert!(second.ends_with(&landed_name(w.ask())));
    }
}

/// One whose result isn't known is no success, whatever the page sends.
#[test]
fn a_receipt_removes_no_open_record() {
    let w = World::new(20 * DASH);
    w.net.answer(Answer::Pending);
    w.ask().unwrap_err();
    let k = nonce_of(&w.net.sent()[0]);
    let (me, document) = (id(ME), document_id(&id(ME), k, &w.script));
    let (me, document) = [me, document].map(|i| i.to_string(Encoding::Base58)).into();
    let dp = w.f.s.dashpay(w.f.wallet);
    let received = dp.withdrawal_delivered(format!("{me}/{k}/{document}"));
    w.f.engine.block_on(received).unwrap();
    assert_eq!(w.done(), [false]);
}

/// The page's answer late or never: a second one of the session goes through as ever, past
/// the first one's number, also on an answer that shows that one open still, and the record
/// of the first waits for the next start. Mutants: tell the first one again in its own
/// session; sign where the answer shows room.
#[test]
fn a_late_or_lost_receipt_stops_no_second_one() {
    for (late, older) in [(false, false), (true, false), (false, true), (true, true)] {
        let w = World::new(20 * DASH);
        let before = w.net.snapshot();
        let Out::Withdrawal(first) = w.undelivered(false) else {
            unreachable!()
        };
        let (_, receipt) = first.with_receipt();
        if older {
            w.net.lag_for(before, 1);
        }
        w.ask().unwrap();
        w.ask().unwrap();
        let at: Vec<_> = w.net.sent().iter().map(nonce_of).collect();
        assert_eq!(at, [at[0], at[0] + 1, at[0] + 2]);
        assert_eq!(w.done(), [true]);
        if late {
            let dp = w.f.s.dashpay(w.f.wallet);
            (w.f.engine)
                .block_on(dp.withdrawal_delivered(receipt))
                .unwrap();
        }
        restart(&w);
        assert_eq!(w.ask().is_ok(), late);
    }
}
