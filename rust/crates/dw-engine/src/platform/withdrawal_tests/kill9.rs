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
