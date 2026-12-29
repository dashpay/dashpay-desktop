//! The app's log file, for support: `<data root>/logs/app.log`, which
//! Settings ▸ About ▸ Open logs folder shows. `dw_desktop::logs::export`
//! collects the same folder. A phone has no folder to show: Help & support
//! shares the files as one ([`report`]). What an event may write there is
//! `log_line`'s to say.
//!
//! A file that cannot be written ends the logging; opening the folder
//! from the app begins it again.
//!
//! The logger is installed before the data root is known and before the
//! instance lock is held, so events wait in memory ([`PENDING_MAX`]) until
//! [`open`] names the file. The file is the owner's alone (0600 in a 0700
//! folder). It is bounded: past [`MAX_BYTES`] it becomes `app.1.log`
//! and the older files move up, [`KEPT`] of them at most.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The folder under the data root.
pub const DIR: &str = "logs";
const NAME: &str = "app.log";
/// What a version before `log_line` wrote: it names payments.
const OLD: [&str; 4] = [
    "dashpay.log",
    "dashpay.1.log",
    "dashpay.2.log",
    "dashpay.3.log",
];
/// The size at which the file is set aside and a new one begun. A phone's
/// files go out in one message.
pub const MAX_BYTES: u64 = if cfg!(mobile) { 1 } else { 8 } * 1024 * 1024;
/// Files set aside that are kept: `app.1.log` (newest) to `app.3.log`.
pub const KEPT: u32 = 3;
/// Events kept in memory before [`open`]; later ones are dropped.
const PENDING_MAX: usize = 256 * 1024;

enum Sink {
    Pending(Vec<u8>),
    Open(Rotating),
    /// The file could not be opened: nothing is kept.
    Closed,
}

static SINK: Mutex<Sink> = Mutex::new(Sink::Pending(Vec::new()));

thread_local! {
    /// This thread is inside [`with_sink`].
    static BUSY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `f` on the sink; `None` when this thread is already inside one.
/// Making the file logs too (dw-fs says which permissions it tightened):
/// such an event is dropped, since waiting for the sink would never end.
fn with_sink<T>(f: impl FnOnce(&mut Sink) -> T) -> Option<T> {
    struct Leave;
    impl Drop for Leave {
        fn drop(&mut self) {
            BUSY.set(false);
        }
    }
    if BUSY.replace(true) {
        return None;
    }
    let _leave = Leave;
    Some(f(&mut SINK.lock().unwrap_or_else(|e| e.into_inner())))
}

/// The folder of the log files of the data root `root`.
pub fn dir(root: &Path) -> PathBuf {
    root.join(DIR)
}

fn set_aside(dir: &Path, n: u32) -> PathBuf {
    dir.join(format!("app.{n}.log"))
}

struct Rotating {
    root: PathBuf,
    file: Option<File>,
    len: u64,
    max: u64,
}

impl Rotating {
    fn new(root: &Path, max: u64) -> io::Result<Self> {
        let mut log = Self {
            root: root.to_path_buf(),
            file: None,
            len: 0,
            max,
        };
        log.reopen()?;
        Ok(log)
    }

    fn reopen(&mut self) -> io::Result<()> {
        let name = Path::new(DIR).join(NAME);
        dw_fs::create_owned_file(&self.root, &name)?;
        let file = OpenOptions::new()
            .append(true)
            .open(self.root.join(&name))?;
        self.len = file.metadata()?.len();
        self.file = Some(file);
        Ok(())
    }

    /// Sets the file aside. It is closed first: Windows renames no open
    /// file. A file that cannot be set aside is emptied instead, so the
    /// log stays bounded and goes on.
    fn rotate(&mut self) -> io::Result<()> {
        self.file = None;
        let dir = dir(&self.root);
        let _ = std::fs::remove_file(set_aside(&dir, KEPT));
        for n in (1..KEPT).rev() {
            let _ = std::fs::rename(set_aside(&dir, n), set_aside(&dir, n + 1));
        }
        if std::fs::rename(dir.join(NAME), set_aside(&dir, 1)).is_err() {
            let _ = OpenOptions::new()
                .write(true)
                .truncate(true)
                .open(dir.join(NAME));
        }
        self.reopen()
    }

    fn write(&mut self, event: &[u8]) -> io::Result<()> {
        if self.len > 0 && self.len + event.len() as u64 > self.max {
            self.rotate()?;
        }
        if self.file.is_none() {
            self.reopen()?;
        }
        if let Some(file) = &mut self.file {
            file.write_all(event)?;
            self.len += event.len() as u64;
        }
        Ok(())
    }
}

/// Begins writing to the log file of the data root `root`, the events since
/// the launch first. Called once the instance lock is held, so one process
/// writes a root's file. A file that cannot be opened ends the logging to
/// it; the app runs on.
pub fn open(root: &Path) -> io::Result<()> {
    if let Err(e) = delete_old(root) {
        tracing::warn!(error = %e, "an earlier version's log stays until the next start");
    }
    open_with(root, MAX_BYTES)
}

/// Deletes the log files of an earlier version ([`OLD`]), as people send the
/// folder's files on. At every start: it may have run again since.
fn delete_old(root: &Path) -> io::Result<()> {
    let gone = OLD.map(|name| match std::fs::remove_file(dir(root).join(name)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    });
    gone.into_iter().collect()
}

/// The log folder of `root`, with its file: both are made again when they
/// were deleted while the app ran (the open file would otherwise keep
/// taking the events, unseen).
pub fn ensure(root: &Path) -> io::Result<PathBuf> {
    let dir = dir(root);
    let (open, max) = with_sink(|sink| match sink {
        Sink::Open(log) => (true, log.max),
        Sink::Pending(_) | Sink::Closed => (false, MAX_BYTES),
    })
    .unwrap_or((true, MAX_BYTES));
    if !open || !dir.join(NAME).exists() {
        open_with(root, max)?;
    }
    Ok(dir)
}

fn open_with(root: &Path, max: u64) -> io::Result<()> {
    with_sink(|sink| {
        let pending = match sink {
            Sink::Pending(pending) => std::mem::take(pending),
            Sink::Open(_) | Sink::Closed => Vec::new(),
        };
        match Rotating::new(root, max).and_then(|mut log| log.write(&pending).map(|()| log)) {
            Ok(log) => {
                *sink = Sink::Open(log);
                Ok(())
            }
            Err(e) => {
                *sink = Sink::Closed;
                Err(e)
            }
        }
    })
    .unwrap_or(Ok(()))
}

/// The logger's writer: one `write` is one whole event (the redacting
/// writer hands each over at once).
pub struct LogFile;

impl Write for LogFile {
    fn write(&mut self, event: &[u8]) -> io::Result<usize> {
        with_sink(|sink| match sink {
            Sink::Pending(pending) => {
                if pending.len() + event.len() <= PENDING_MAX {
                    pending.extend_from_slice(event);
                }
            }
            Sink::Open(log) => {
                // A file that cannot be written (a full disk, a folder made
                // read-only) ends the logging rather than being tried for
                // every event; `ensure` begins it again.
                if log.write(event).is_err() {
                    *sink = Sink::Closed;
                }
            }
            Sink::Closed => {}
        });
        Ok(event.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// `head`, then the log files of `root`, oldest first: what a phone hands
/// the share sheet. A file that is missing or unreadable is left out. None is
/// set aside meanwhile.
pub(crate) fn report(root: &Path, head: &str) -> Vec<u8> {
    let dir = dir(root);
    let mut out = format!("{head}\n").into_bytes();
    let files = (1..=KEPT).rev().map(|n| set_aside(&dir, n));
    with_sink(|_| {
        for file in files.chain([dir.join(NAME)]) {
            if let Ok(log) = std::fs::read(file) {
                out.push(b'\n');
                out.extend(log);
            }
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_earlier_versions_files_go_and_no_other() {
        let root = dw_testutil::private_tempdir();
        let root = root.path();
        delete_old(root).unwrap();
        std::fs::create_dir(dir(root)).unwrap();
        let kept = [NAME, "app.1.log", "dashpay.4.log", "mine.txt"];
        let there = |name: &str| dir(root).join(name).exists();
        // One that cannot go (a folder has its name) keeps no other.
        std::fs::create_dir(dir(root).join(OLD[1])).unwrap();
        for name in OLD.into_iter().chain(kept).filter(|n| *n != OLD[1]) {
            std::fs::write(dir(root).join(name), name).unwrap();
        }
        assert!(delete_old(root).is_err());
        assert_eq!(OLD.map(there), [false, true, false, false]);
        std::fs::remove_dir(dir(root).join(OLD[1])).unwrap();
        delete_old(root).unwrap();
        assert!(!OLD.into_iter().any(there));
        assert!(kept.into_iter().all(there));
    }

    #[test]
    fn a_report_holds_every_file_oldest_first() {
        let root = dw_testutil::private_tempdir();
        let root = root.path();
        assert_eq!(report(root, "App: DashPay"), b"App: DashPay\n");
        std::fs::create_dir(dir(root)).unwrap();
        for (name, text) in [
            (NAME, "now\n"),
            ("app.1.log", "before\n"),
            ("app.3.log", "first\n"),
            ("other.txt", "not ours\n"),
        ] {
            std::fs::write(dir(root).join(name), text).unwrap();
        }
        assert_eq!(
            String::from_utf8(report(root, "App: DashPay")).unwrap(),
            "App: DashPay\n\nfirst\n\nbefore\n\nnow\n"
        );
    }

    fn read(root: &Path, name: &str) -> String {
        std::fs::read_to_string(dir(root).join(name)).unwrap_or_default()
    }

    /// One test: the sink is the process's.
    #[test]
    fn the_file_takes_the_events_since_launch_and_stays_bounded() {
        let root = dw_testutil::private_tempdir();
        let root = root.path();
        LogFile.write_all(b"before the root is known\n").unwrap();
        open_with(root, 64).unwrap();
        LogFile.write_all(b"after\n").unwrap();
        assert_eq!(
            read(root, NAME),
            "before the root is known\nafter\n",
            "the events from before the file was named come first"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: PathBuf| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(dir(root)), 0o700);
            assert_eq!(mode(dir(root).join(NAME)), 0o600);
        }

        // Past the limit the file is set aside whole; an event is never split.
        let line = |n: u32| format!("event {n} {}\n", "x".repeat(40));
        for n in 0..6 {
            LogFile.write_all(line(n).as_bytes()).unwrap();
        }
        assert_eq!(read(root, NAME), line(5));
        assert_eq!(read(root, "app.1.log"), line(4));
        assert_eq!(read(root, "app.2.log"), line(3));
        assert_eq!(read(root, "app.3.log"), line(2));
        let mut names: Vec<_> = std::fs::read_dir(dir(root))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(
            names,
            ["app.1.log", "app.2.log", "app.3.log", "app.log"],
            "the oldest files go"
        );

        // A file that cannot be set aside (folders hold every older name)
        // is emptied: the log stays bounded and goes on.
        for n in 1..=KEPT {
            let held = set_aside(&dir(root), n);
            std::fs::remove_file(&held).unwrap();
            std::fs::create_dir(&held).unwrap();
            std::fs::write(held.join("held"), b"").unwrap();
        }
        LogFile.write_all(line(6).as_bytes()).unwrap();
        assert_eq!(read(root, NAME), line(6));
        for n in 1..=KEPT {
            std::fs::remove_dir_all(set_aside(&dir(root), n)).unwrap();
        }
        LogFile.write_all(line(7).as_bytes()).unwrap();
        assert_eq!(read(root, "app.1.log"), line(6));
        assert_eq!(read(root, NAME), line(7));

        // An event logged from inside the sink is dropped, not waited for.
        with_sink(|_| LogFile.write_all(b"nested\n").unwrap()).unwrap();
        assert_eq!(read(root, NAME), line(7));

        // A later launch appends to the file it finds.
        open_with(root, 64).unwrap();
        LogFile.write_all(b"next launch\n").unwrap();
        assert_eq!(read(root, NAME), format!("{}next launch\n", line(7)));

        // A folder deleted while the app runs is made again when asked for.
        std::fs::remove_dir_all(dir(root)).unwrap();
        ensure(root).unwrap();
        LogFile.write_all(b"kept\n").unwrap();
        assert_eq!(read(root, NAME), "kept\n");

        // A file that cannot be written ends the logging (here its folder
        // became a file), and asking for the folder begins it again.
        std::fs::remove_dir_all(dir(root)).unwrap();
        std::fs::write(dir(root), b"in the way").unwrap();
        LogFile.write_all(line(8).as_bytes()).unwrap();
        LogFile.write_all(line(9).as_bytes()).unwrap();
        assert!(ensure(root).is_err());
        std::fs::remove_file(dir(root)).unwrap();
        LogFile.write_all(b"dropped\n").unwrap();
        ensure(root).unwrap();
        LogFile.write_all(b"again\n").unwrap();
        assert_eq!(read(root, NAME), "again\n");
    }
}
