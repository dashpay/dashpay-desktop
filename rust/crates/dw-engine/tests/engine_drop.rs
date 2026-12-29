//! A dropped engine ends its runtime's threads itself (glibc bug 19951). Kept
//! apart from the other tests: it looks at the process's threads by name.
#![cfg(target_os = "linux")]

use std::sync::Arc;
use std::time::{Duration, Instant};

use dw_engine::{Engine, EngineConfig, EngineEvent, EventSink};

struct NullSink;
impl EventSink for NullSink {
    fn emit(&self, _event: EngineEvent) {}
}

fn threads(name: &str) -> usize {
    let tasks = std::fs::read_dir("/proc/self/task").unwrap();
    tasks
        .filter_map(|task| std::fs::read_to_string(task.unwrap().path().join("comm")).ok())
        .filter(|comm| comm.trim_end() == name)
        .count()
}

fn until(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(30), "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The drop returns at once. Its own thread stays while a thread of the
/// runtime still works, and goes only once they all have ended.
#[test]
fn a_dropped_engine_waits_for_its_threads_in_the_background() {
    let dir = dw_testutil::private_tempdir();
    let engine = Engine::new(
        EngineConfig {
            data_root: dir.path().join("data"),
            worker_threads: Some(2),
            vault: dw_vault::VaultConfig::default(),
        },
        Arc::new(NullSink),
    )
    .unwrap();
    let (working, works) = std::sync::mpsc::channel();
    let (finish, finished) = std::sync::mpsc::channel::<()>();
    engine.block_on(async move {
        tokio::task::spawn_blocking(move || {
            working.send(()).unwrap();
            let _ = finished.recv();
        });
    });
    works.recv().unwrap();

    let start = Instant::now();
    drop(engine);
    assert!(start.elapsed() < Duration::from_secs(5), "the drop waited");
    until("the drop has its thread", || threads("dw-engine-drop") == 1);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(threads("dw-engine-drop"), 1, "it left a working thread");

    finish.send(()).unwrap();
    until("the drop's thread ends", || threads("dw-engine-drop") == 0);
    // A joined thread may stay listed for a moment.
    until("every thread ends", || threads("dw-engine") == 0);
}
