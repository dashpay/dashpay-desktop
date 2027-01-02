//! DEC-110 through the `dwcli` binary: the engine's shutdown runs under a
//! deadline, so an engine that stalls with no panic at all (nothing marks
//! it poisoned, nothing probes it) still ends the process, with status 1,
//! its line written and the passphrase wiped; a healthy engine shuts down
//! as before, well within the deadline.
//!
//! The stall is the debug-build fault hook `DWCLI_FAULT_INJECT=stall`: it
//! parks every engine worker after the DashPay command. Its own process: no
//! other test's panic marks the engine poisoned.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

const WIPED: &str = "dwcli: forced exit, passphrase wiped";

fn dwcli(dir: &Path, args: &[&str], env: &[(&str, &str)], stdin: &[u8]) -> (Output, Duration) {
    let start = Instant::now();
    let mut child = Command::new(env!("CARGO_BIN_EXE_dwcli"))
        .arg("--datadir")
        .arg(dir.join("data"))
        .args(["--dapi", "http://127.0.0.1:1", "--passphrase-file"])
        .arg(dir.join("pass"))
        .args(args)
        .env("TOKIO_WORKER_THREADS", "2")
        .envs(env.iter().copied())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let _ = child.stdin.take().unwrap().write_all(stdin);
    let out = child.wait_with_output().unwrap();
    (out, start.elapsed())
}

fn lines(out: &Output) -> Vec<Value> {
    String::from_utf8(out.stdout.clone())
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{l:?}: {e}")))
        .collect()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// An encrypted vault with one wallet, unlocked by `pass`.
fn vault(dir: &Path) {
    std::fs::write(dir.join("pass"), "dwcli r5 passphrase\n").unwrap();
    for args in [&["init-vault"][..], &["create"]] {
        let (out, _) = dwcli(dir, args, &[], b"");
        assert!(out.status.success(), "{args:?}: {out:?}");
    }
}

/// The one-shot line `dashpay status` prints for the new, offline wallet.
fn status_line() -> Value {
    json!({"ok": true, "result": {"kind": "no_identity", "reason": "waiting_for_sync"}})
}

/// A stalled engine misses the shutdown deadline (`--shutdown-timeout`, or
/// `DWCLI_SHUTDOWN_TIMEOUT`): exit 1 soon after it, the command's own line,
/// the passphrase wiped, and no shutdown (no `SessionClosed`).
#[test]
fn a_stalled_engine_misses_the_shutdown_deadline() {
    let dir = dw_testutil::private_tempdir();
    vault(dir.path());
    let stall = ("DWCLI_FAULT_INJECT", "stall");
    // Vault and engine start-up, about a second to park the workers, then
    // 2 s of deadline; the bound leaves room for a loaded machine (Sol r6
    // measured up to 16 s for such runs). The deadline is checked by the
    // message, and no panic triggers the health probe here.
    let bound = Duration::from_secs(25);

    let args = [
        "--verbose-events",
        "--shutdown-timeout",
        "2",
        "dashpay",
        "status",
    ];
    let (out, elapsed) = dwcli(dir.path(), &args, &[stall], b"");
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert_eq!(lines(&out), [status_line()]);
    let err = stderr(&out);
    assert!(
        err.contains("the engine's shutdown missed its 2s deadline"),
        "{err}"
    );
    assert!(err.contains(WIPED), "{err}");
    assert!(!err.contains("SessionClosed"), "{err}");
    assert!(!err.contains("health probe"), "{err}");
    assert!(elapsed < bound, "{elapsed:?}");

    let timeout = ("DWCLI_SHUTDOWN_TIMEOUT", "2");
    let args = ["--verbose-events", "dashpay", "session"];
    let (out, elapsed) = dwcli(dir.path(), &args, &[stall, timeout], b"");
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert_eq!(
        lines(&out),
        [json!({"ok": true, "result": {"requests": 0}})]
    );
    let err = stderr(&out);
    assert!(err.contains("missed its 2s deadline"), "{err}");
    assert!(err.contains(WIPED), "{err}");
    assert!(!err.contains("SessionClosed"), "{err}");
    assert!(elapsed < bound, "{elapsed:?}");
}

/// A healthy engine shuts down as before: the session closes, the exit
/// status is the command's, and it takes far less than the deadline.
#[test]
fn a_healthy_engine_shuts_down_within_the_deadline() {
    let dir = dw_testutil::private_tempdir();
    vault(dir.path());
    let bound = Duration::from_secs(10);

    let args = ["--verbose-events", "dashpay", "status"];
    let (out, elapsed) = dwcli(dir.path(), &args, &[], b"");
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(lines(&out), [status_line()]);
    let err = stderr(&out);
    assert!(err.contains("SessionClosed"), "{err}");
    assert!(!err.contains("deadline"), "{err}");
    assert!(elapsed < bound, "{elapsed:?}");

    let args = ["--verbose-events", "dashpay", "session"];
    let (out, elapsed) = dwcli(dir.path(), &args, &[], b"");
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(
        lines(&out),
        [json!({"ok": true, "result": {"requests": 0}})]
    );
    assert!(stderr(&out).contains("SessionClosed"), "{}", stderr(&out));
    assert!(elapsed < bound, "{elapsed:?}");
}

/// Both streams of `dwcli args` as one, in the order they were written, and its exit
/// status; stdout is `/dev/full` with `full`.
#[cfg(unix)]
fn together(dir: &Path, args: &str, fault: &str, full: bool) -> (Vec<String>, Option<i32>) {
    let both = if full { ">/dev/full" } else { "2>&1" };
    let script = format!(
        r#"exec "$0" --datadir "$1/data" --dapi http://127.0.0.1:1 --passphrase-file "$1/pass" \
           --verbose-events --shutdown-timeout 2 {args} {both}"#
    );
    let out = Command::new("sh")
        .args(["-c", &script, env!("CARGO_BIN_EXE_dwcli")])
        .arg(dir)
        .env("TOKIO_WORKER_THREADS", "2")
        .env("DWCLI_FAULT_INJECT", fault)
        .output()
        .unwrap();
    let said = if full { &out.stderr } else { &out.stdout };
    let said = String::from_utf8_lossy(said);
    let told = |l: &&str| {
        ["{", "dwcli: told", "error: "]
            .iter()
            .any(|p| l.starts_with(p))
            || l.contains("SessionClosed")
    };
    let said = said.lines().filter(told).map(String::from).collect();
    (said, out.status.code())
}

/// A withdrawal that went through is answered before the engine shuts down, which is
/// told once the line is out; the line of any other command comes after the shutdown.
/// Where the engine then misses its deadline, or that of being told, the exit status
/// stays the answer's: a script must not take it for not sent. With a broken stdout
/// nothing is told. Mutants: exit with 1; answer after the shutdown; tell it always.
#[cfg(unix)]
#[test]
fn a_withdrawal_is_answered_before_the_shutdown() {
    const WITHDRAW: &str =
        "identity withdraw --credits 1000000000 --to yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
    const LINE: &str = r#"{"ok":true,"result":{"outcome":{}}}"#;
    let dir = dw_testutil::private_tempdir();
    vault(dir.path());
    let dir = dir.path();

    let (said, status) = together(dir, WITHDRAW, "withdrawn", false);
    assert_eq!(status, Some(0), "{said:?}");
    assert_eq!(said[..2], [LINE, "dwcli: told"], "{said:?}");
    assert!(said[2].contains("SessionClosed"), "{said:?}");
    assert_eq!(said.len(), 3, "{said:?}");

    let (said, status) = together(dir, WITHDRAW, "withdrawn-stall", false);
    assert_eq!(status, Some(0), "{said:?}");
    assert_eq!(said[0], LINE);
    assert!(said[1].contains("missed its 2s deadline"), "{said:?}");
    assert_eq!(said.len(), 2, "{said:?}");

    #[cfg(target_os = "linux")]
    {
        let (said, _) = together(dir, WITHDRAW, "withdrawn", true);
        assert!(!said.iter().any(|l| l == "dwcli: told"), "{said:?}");
    }

    let (said, status) = together(dir, "dashpay status", "", false);
    assert_eq!(status, Some(0), "{said:?}");
    assert!(said[0].contains("SessionClosed"), "{said:?}");
    assert!(said[1].starts_with(r#"{"ok":true"#), "{said:?}");
    let (said, status) = together(dir, "dashpay status", "stall", false);
    assert_eq!(status, Some(1), "{said:?}");
}
