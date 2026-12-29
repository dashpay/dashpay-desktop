//! Ending this process when its normal end is stuck.

use std::time::Duration;

/// The exit code of a process [`end_within`] ended.
pub const STUCK_EXIT: i32 = 70;

/// Ends the process `limit` from now, if it is still there: a plain thread, so neither a blocked event
/// loop nor a blocked async runtime holds it up. Nothing runs at that end (no destructor, no exit
/// handler, no library's detach), as any of it may be what is stuck, and nothing is printed: that fails
/// or waits when nobody reads it.
pub fn end_within(limit: Duration) {
    let started = std::thread::Builder::new()
        .name("quit-limit".into())
        .spawn(move || {
            std::thread::sleep(limit);
            end_now(STUCK_EXIT)
        });
    if let Err(e) = started {
        tracing::warn!(error = %e, "no thread to bound the quit");
    }
}

#[cfg(unix)]
fn end_now(code: i32) -> ! {
    // SAFETY: ends the process at once and touches no memory of ours.
    unsafe { libc::_exit(code) }
}

#[cfg(windows)]
fn end_now(code: i32) -> ! {
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
    // SAFETY: the pseudo handle of this process is always valid.
    unsafe { TerminateProcess(GetCurrentProcess(), code as u32) };
    std::process::abort()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROBE: &str = "DW_END_WITHIN_PROBE";

    /// Run by the test below in a process of its own: its main work never ends.
    #[test]
    fn stuck_probe() {
        if std::env::var_os(PROBE).is_none() {
            return;
        }
        end_within(Duration::from_millis(200));
        loop {
            std::thread::park();
        }
    }

    /// How `child` ended; `None` when it had not after `limit`, and it is killed.
    fn wait_or_kill(child: &mut std::process::Child, limit: Duration) -> Option<i32> {
        let started = std::time::Instant::now();
        while started.elapsed() < limit {
            if let Some(status) = child.try_wait().unwrap() {
                return status.code();
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        child.kill().unwrap();
        child.wait().unwrap();
        None
    }

    /// Also when what read its error output has gone.
    #[test]
    fn a_stuck_process_ends_at_its_limit() {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "process::tests::stuck_probe",
                "--test-threads=1",
                "--nocapture",
            ])
            .env(PROBE, "1")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        drop(child.stderr.take());
        let code = wait_or_kill(&mut child, Duration::from_secs(60));
        assert_eq!(code, Some(STUCK_EXIT));
    }
}
