//! H-03 row: a credit withdrawal killed with SIGKILL in a child process as it
//! hands its signed transition to Platform. The wallet has stored it by then, so
//! a repeat after the relaunch signs at the same identity nonce, and Platform
//! executes one of the two.

use dpp::serialization::{PlatformDeserializableTrusted, PlatformSerializable};

use super::*;
use crate::kill9;
use crate::platform::requests::tests::kill9 as requests;

const ROW: &str = "withdrawal";
const CHILD: &str = "platform::withdrawal::tests::kill9::withdrawal_child";
const POINT: &str = "handed_off";
/// The balance of the requests rows' identity.
const BALANCE: u64 = u64::MAX / 2;

fn world(dir: tempfile::TempDir, root: &std::path::Path, first: bool) -> World {
    World::of(requests::fixture_at(dir, root, first, false), BALANCE)
}

/// Run by the row in a child process: a withdrawal of 1 DASH held as it is
/// handed to Platform, reported with its transition.
#[test]
#[ignore = "a child process of the H-03 kill -9 matrix"]
fn withdrawal_child() {
    let Some(child) = kill9::child(ROW) else {
        return;
    };
    assert_eq!(child.point, POINT);
    let w = world(kill9::scratch(&child), &child.root, true);
    let at = child.root.clone();
    *w.net.before_send.lock().unwrap() = Some(Box::new(move |transition| {
        let bytes = PlatformSerializable::serialize_to_bytes(transition).unwrap();
        let child = kill9::Child {
            root: at.clone(),
            point: POINT.into(),
        };
        kill9::reached(&child, &hex::encode(bytes));
    }));
    let grant = requests::grant(&w.f.s, w.f.wallet);
    let _ = w.withdraw(WithdrawAmount::Credits { credits: DASH }, &grant);
    unreachable!("killed at the hand-off");
}

#[test]
#[ignore = "H-03 kill -9 matrix (nightly): cargo test -p dw-engine --lib kill9 -- --ignored --skip kill9_finding"]
fn kill9_a_withdrawal_killed_at_its_hand_off_withdraws_once() {
    let (dir, sent) = kill9::killed_at(CHILD, ROW, POINT);
    let first =
        StateTransition::deserialize_from_bytes_trusted(&hex::decode(sent).unwrap()).unwrap();
    let root = dir.path().to_path_buf();
    let w = world(dir, &root, false);
    // Platform still has the first one to execute.
    w.net.pending.lock().unwrap().push(first.clone());
    w.net.other_write(nonce_of(&first) + 1);
    w.net.answer(Answer::Pending);
    let grant = requests::grant(&w.f.s, w.f.wallet);
    let repeat = w.withdraw(WithdrawAmount::Credits { credits: DASH }, &grant);
    assert!(repeat.is_err(), "unanswered: {repeat:?}");
    assert_eq!(nonce_of(&w.net.sent()[0]), nonce_of(&first), "one nonce");
    w.net.execute_pending();
    assert_eq!(w.net.landed(), 1, "one of the two executed");
    assert_eq!(w.net.balance_now(), BALANCE - DASH - FEE);

    // Once it executed, that is said, and a further one is a second withdrawal
    // of its own.
    restart(&w);
    w.net.answer(Answer::Applied { fee: FEE });
    let grant = requests::grant(&w.f.s, w.f.wallet);
    let told = w.withdraw(WithdrawAmount::Credits { credits: DASH }, &grant);
    assert_eq!(told.unwrap_err().code(), "credits.withdrawal_landed");
    let grant = requests::grant(&w.f.s, w.f.wallet);
    w.withdraw(WithdrawAmount::Credits { credits: DASH }, &grant)
        .unwrap();
    assert!(nonce_of(&w.net.sent()[1]) > nonce_of(&first));
    assert_eq!(w.net.landed(), 2);
}

const ANSWERED: &str = "withdrawal_answered";
const ANSWERED_CHILD: &str = "platform::withdrawal::tests::kill9::answered_child";

/// Run by the rows below in a child process: a withdrawal, or a transfer, of 1 DASH that
/// goes through, held with its answer not delivered yet or delivered. The app's command
/// returns, and `dwcli` has its line written and flushed, between the two.
#[test]
#[ignore = "a child process of the H-03 kill -9 matrix"]
fn answered_child() {
    let Some(child) = kill9::child(ANSWERED) else {
        return;
    };
    let w = world(kill9::scratch(&child), &child.root, true);
    let grant = requests::grant(&w.f.s, w.f.wallet);
    let amount = WithdrawAmount::Credits { credits: DASH };
    let (transfer, delivered) = child.point.split_once('_').unwrap();
    let sent = || {
        let bytes = PlatformSerializable::serialize_to_bytes(&w.net.sent()[0]).unwrap();
        hex::encode(bytes)
    };
    macro_rules! hold {
        ($out:expr) => {{
            let out = $out.unwrap();
            if delivered == "delivered" {
                w.f.engine.block_on(out.delivered());
            }
            kill9::reached(&child, &sent());
        }};
    }
    match transfer {
        "transfer" => hold!(w.undelivered_transfer_to(&w.own(), amount, &grant)),
        _ => hold!(w.undelivered_to(&w.to, amount, &grant)),
    }
    unreachable!("killed after the success");
}

/// Killed after one went through: until its answer is delivered the next start tells it
/// once, and nothing after that. The next one goes through either way.
#[test]
#[ignore = "H-03 kill -9 matrix (nightly): cargo test -p dw-engine --lib kill9 -- --ignored --skip kill9_finding"]
fn kill9_an_answer_is_told_again_unless_it_was_delivered() {
    for point in [
        "withdrawal_marked",
        "withdrawal_delivered",
        "transfer_marked",
        "transfer_delivered",
    ] {
        let (dir, sent) = kill9::killed_at(ANSWERED_CHILD, ANSWERED, point);
        let first =
            StateTransition::deserialize_from_bytes_trusted(&hex::decode(sent).unwrap()).unwrap();
        let root = dir.path().to_path_buf();
        let w = world(dir, &root, false);
        w.net.pending.lock().unwrap().push(first.clone());
        w.net.execute_pending();
        let amount = WithdrawAmount::Credits { credits: DASH };
        let ask = || w.withdraw(amount, &requests::grant(&w.f.s, w.f.wallet));
        if point.ends_with("marked") {
            let told = ask().unwrap_err();
            assert_eq!(told.code(), "credits.withdrawal_landed", "{point}");
            assert!(w.net.sent().is_empty(), "{point}");
        }
        ask().unwrap();
        assert!(nonce_of(&w.net.sent()[0]) > nonce_of(&first), "{point}");
    }
}
