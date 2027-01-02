//! What is stored of a withdrawal or a transfer whose outcome is not known, and
//! how it is decided after a restart.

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

    fn age(&self, secs: i64) {
        age(&self.f.s, self.f.wallet, secs);
    }

    /// Writes `sql` into the wallet's database, past the app.
    fn sql(&self, sql: &str) {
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

/// A nonce another device used, with no document: the withdrawal did not run
/// while no document can be gone yet, and the next one goes on. Later, or with a
/// time the clock has not reached, it can't be told: refused once in a session,
/// with the grant unused.
#[test]
fn a_missing_document_is_proof_for_an_hour() {
    for (secs, told) in [(HOUR - 60, true), (HOUR, false), (-60, false)] {
        let w = World::new(10 * DASH);
        w.net.answer(Answer::Pending);
        w.ask().unwrap_err();
        let k = nonce_of(&w.net.sent()[0]);
        w.net.other_write(k);
        w.age(secs);
        w.net.answer(Answer::Applied { fee: FEE });
        if !told {
            let grant = w.f.grant(4 * DASH);
            for _ in 0..2 {
                restart(&w);
                let refused = w.withdraw(ASK, &grant);
                assert_eq!(code(refused), "credits.earlier_withdrawal_unknown");
            }
            assert!(w.f.unused(&grant));
            assert_eq!(w.net.sent().len(), 1);
        }
        w.ask().unwrap();
        assert_eq!(nonce_of(&w.net.sent()[1]), k + 1);
        assert!(w.rows().is_empty());
    }
}

/// A withdrawal whose nonce is free 24 below the newest can't run any more: storing
/// the nonce is refused. It is decided then, and the next one goes on at the next
/// nonce; at 23 below they still share it. Mutant: share it at 24.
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
        w.ask().unwrap();
        let at = if shares { k } else { k + below + 1 };
        assert_eq!(nonce_of(&w.net.sent()[1]), at, "{below} below");
        w.net.execute_pending();
        assert_eq!(w.net.landed(), 1, "{below} below");
        assert!(w.rows().is_empty());
    }
}

/// A withdrawal Platform refused at its execution is decided at once, not asked
/// about later.
#[test]
fn a_refused_withdrawal_leaves_nothing_stored() {
    let w = World::new(10 * DASH);
    w.net.answer(Answer::Refused);
    assert_eq!(code(w.ask()), "platform.insufficient_credits");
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

/// Two transfers at one nonce: the larger one's effect shows the smaller one's
/// too, and only the one that ran is named.
#[test]
fn of_two_transfers_at_a_nonce_the_one_that_ran_is_named() {
    for larger in [false, true] {
        let w = World::new(10 * DASH);
        w.net.answer(Answer::Pending);
        let to = w.own();
        for credits in [DASH, 2 * DASH] {
            let amount = WithdrawAmount::Credits { credits };
            w.transfer_to(&to, amount, &w.f.grant(4 * DASH))
                .unwrap_err();
            w.age(10 * 60);
        }
        let sent = w.net.sent();
        if larger {
            w.net.pending.lock().unwrap().remove(0);
        }
        w.net.execute_pending();
        restart(&w);
        let ran = sent[usize::from(larger)].transaction_id().unwrap();
        assert_eq!(
            w.ask().unwrap_err(),
            CreditsError::WithdrawalLanded {
                artifact: hex::encode(ran)
            }
        );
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
        w.ask().unwrap();
        assert_eq!(nonce_of(&w.net.sent()[1]), k + 1 + u64::from(later));
    }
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
        if !older_ran {
            assert_eq!(w.ask().unwrap_err(), went_through(&w, k));
        }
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
