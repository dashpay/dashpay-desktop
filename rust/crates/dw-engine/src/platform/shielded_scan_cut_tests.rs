//! #3242: a close stops the library's scan of the Shielded pool when it can
//! settle no payment. What the cut scan read is not published, a payment
//! that waited for it still holds the close, a pass over a payment of
//! unknown result is waited for as before, and the next start finds
//! everything once.

use std::sync::atomic::Ordering;

#[cfg(unix)]
use dash_sdk::query_types::{
    NoParamQuery, ShieldedAnchors, ShieldedEncryptedNote, ShieldedEncryptedNotes,
    ShieldedEncryptedNotesQuery, ShieldedNotesCount,
};
use tokio::sync::oneshot;

#[cfg(unix)]
use super::fundraising_tests::{HEIGHT, VALUE, payment_with, wallet_keys};
use super::pool::{PassOutcome, ShieldedLib};
use super::*;

/// Where the child process keeps its data root, and how its launch ends
/// ([`launch_that_ends_in_a_scan_child`]).
#[cfg(unix)]
const CHILD_ROOT: &str = "DW_SCAN_CUT_ROOT";
#[cfg(unix)]
const CHILD_MODE: &str = "DW_SCAN_CUT_MODE";

/// Far under a scan's own end: the stand-ins and the paused scan run until
/// they are stopped.
const AT_ONCE: Duration = Duration::from_secs(20);

/// A note nobody owns at tree position `at`.
#[cfg(unix)]
fn strangers(at: u64) -> ShieldedEncryptedNote {
    let mut cmx = [0u8; 32];
    cmx[..8].copy_from_slice(&at.to_le_bytes());
    cmx[8] = 1;
    ShieldedEncryptedNote {
        cmx: cmx.to_vec(),
        nullifier: vec![0xAA; 32],
        cv_net: Vec::new(),
        encrypted_note: Vec::new(),
    }
}

/// A pool of two chunks: a full one that opens with a payment to the wallet,
/// and one that holds a second payment alone.
#[cfg(unix)]
fn two_chunks() -> dash_sdk::Sdk {
    let to = wallet_keys().default_address;
    let [first, second] = [0xF1, 0xF2].map(|seed| payment_with(to, seed).0);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async move {
        let mut sdk = dash_sdk::Sdk::new_mock();
        let chunks = (sdk.version().drive_abci.query.shielded_queries).max_query_chunks;
        let count = 2048 * u64::from(chunks);
        let total = count + 1;
        let mut full = vec![first];
        full.extend((1..count).map(strangers));
        let mut chunks = [full, vec![second]].into_iter();
        for chunk in 0..64 {
            sdk.mock()
                .expect_fetch(
                    ShieldedEncryptedNotesQuery {
                        start_index: count * chunk,
                        count: count as u32,
                    },
                    Some(ShieldedEncryptedNotes {
                        notes: chunks.next().unwrap_or_default(),
                        total_count: total,
                    }),
                )
                .await
                .unwrap();
        }
        sdk.mock()
            .expect_fetch(NoParamQuery {}, Some(ShieldedAnchors(vec![[0xa7; 32]])))
            .await
            .unwrap();
        sdk.mock()
            .expect_fetch(NoParamQuery {}, Some(ShieldedNotesCount(total)))
            .await
            .unwrap();
        sdk.mock()
            .set_response_height_of::<ShieldedAnchors>(HEIGHT)
            .set_response_height_of::<ShieldedNotesCount>(HEIGHT)
            .set_response_height_of::<ShieldedEncryptedNotes>(HEIGHT);
        sdk
    })
}

/// The next pass's scan, in place of the library's: reports that it runs,
/// then goes on until `ended`.
fn scan_until<F>(session: &NetworkSession, ended: F) -> oneshot::Receiver<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    let (scanning, in_scan) = oneshot::channel();
    *session.platform.scan_stand_in.lock().unwrap() = Some(Box::new(move || {
        Box::pin(async move {
            let _ = scanning.send(());
            ended.await;
        })
    }));
    in_scan
}

/// [`scan_until`] the pass stops it, as upstream's stop does.
fn scan_until_stopped(session: &Arc<NetworkSession>) -> oneshot::Receiver<()> {
    let s = Arc::clone(session);
    scan_until(session, async move {
        s.platform.scan_stopped.notified().await;
    })
}

fn pass(session: &Arc<NetworkSession>, force: bool) -> tokio::task::JoinHandle<bool> {
    let (s, m) = (Arc::clone(session), session.manager().unwrap());
    (session.rt).spawn(async move { pool::guarded_pass(&s, &m, force).await })
}

fn closing(session: &Arc<NetworkSession>) -> tokio::task::JoinHandle<()> {
    let s = Arc::clone(session);
    session.rt.spawn(async move { s.close().await })
}

/// The user's pass and a background one: neither is waited for, though no
/// call asks a user's pass for its turn (#2295).
#[test]
fn a_close_stops_a_scan_that_settles_no_payment() {
    for force in [true, false] {
        let dir = dw_testutil::private_tempdir();
        let engine = engine_at(dir.path());
        let (session, _) = first_launch(&engine);
        let in_scan = scan_until_stopped(&session);
        let pass = pass(&session, force);
        engine.block_on(async {
            in_scan.await.unwrap();
            tokio::time::timeout(AT_ONCE, closing(&session))
                .await
                .expect("the close waits for the scan")
                .unwrap();
            assert!(pass.await.unwrap());
        });
    }
}

/// A pass of `session` is in its scan when the close comes: the close waits
/// for the scan's own end.
pub(super) fn a_close_waits_for_the_scan(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    settles: &str,
) {
    let (go, gone) = oneshot::channel::<()>();
    let in_scan = scan_until(session, async move {
        let _ = gone.await;
    });
    let pass = pass(session, false);
    engine.block_on(async {
        in_scan.await.unwrap();
        let mut closing = closing(session);
        let early = tokio::time::timeout(Duration::from_secs(3), &mut closing).await;
        assert!(early.is_err(), "{settles}: the close ran past the scan");
        let stopped = session.platform.scan_stopped.notified();
        let stopped = tokio::time::timeout(Duration::from_millis(50), stopped).await;
        assert!(stopped.is_err(), "{settles}: the scan was stopped");
        go.send(()).unwrap();
        assert!(pass.await.unwrap());
        (tokio::time::timeout(AT_ONCE, closing).await)
            .expect("the close ends once the scan has")
            .unwrap();
    });
}

/// The journal's open record of a spend the library kept nothing of; the
/// notes it spends.
fn lost_dispatch(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    wallet: WalletId,
) -> Vec<[u8; 32]> {
    let r = spends().remove(0);
    let spend = NewShieldedArtifact {
        source_account: 0,
        activity: r.activity_id,
        origin: ArtifactOrigin::Dispatched,
        st_hash: Some(Sha256::digest(&r.st_bytes).into()),
        kind: Some(ArtifactKind::Transfer),
        anchor: Some(r.anchor),
        identity_id: None,
        selected: r.nullifiers.clone(),
        published: r.nullifiers.clone(),
    };
    engine
        .block_on(session.leases.record_shielded_artifact(wallet, spend))
        .unwrap();
    r.nullifiers
}

/// While the result of a spend is not known, or not settled yet, the pass
/// may settle it. (A payment proved before the app ended:
/// `quit_tests::a_close_waits_for_the_scan_that_settles_a_proved_payment`.)
#[test]
fn a_close_waits_for_the_scan_over_a_payment_of_unknown_result() {
    type Left = fn(&Engine, &Arc<NetworkSession>, WalletId);
    let left: [(&str, Left); 4] = [
        ("a stored spend", store_spends),
        ("a dispatch the library lost", |engine, session, wallet| {
            lost_dispatch(engine, session, wallet);
        }),
        // Neither a stored spend nor an orphaned dispatch: the journal alone
        // says that it is open.
        (
            "a dispatch whose notes read spent",
            |engine, session, wallet| {
                let spent = lost_dispatch(engine, session, wallet);
                engine.block_on((session.leases).note_spent_nullifiers_off_thread(wallet, spent));
            },
        ),
        ("a spend marked unrecorded", |_, session, wallet| {
            (session.leases).hold_fork_wallets(Some([wallet].into()));
        }),
    ];
    for (settles, leave) in left {
        let dir = dw_testutil::private_tempdir();
        let engine = engine_at(dir.path());
        let (session, wallet) = first_launch(&engine);
        leave(&engine, &session, wallet);
        a_close_waits_for_the_scan(&engine, &session, settles);
    }
}

/// A payment writes nothing while a pass scans, so what the pass read of the
/// wallet's payments before its scan holds until its end. One that waits for
/// the scan takes its turn when the close stops it, and the close waits for
/// the payment.
#[test]
fn a_payment_that_waits_for_the_scan_still_holds_the_close() {
    let dir = dw_testutil::private_tempdir();
    let engine = engine_at(dir.path());
    let (session, _) = first_launch(&engine);
    let in_scan = scan_until_stopped(&session);
    let pass = pass(&session, true);
    let (held, mut holds) = oneshot::channel();
    let (done, finish) = oneshot::channel::<()>();
    engine.block_on(async {
        in_scan.await.unwrap();
        let s = Arc::clone(&session);
        let paying = session.rt.spawn(async move {
            let _op = s.enter().await.unwrap();
            let hold = pool::hold_passes(&s).await.unwrap();
            let _ = held.send(());
            let _ = finish.await;
            drop(hold);
        });
        let early = tokio::time::timeout(Duration::from_secs(1), &mut holds).await;
        assert!(early.is_err(), "a payment wrote while a pass scanned");
        let mut closing = closing(&session);
        tokio::time::timeout(AT_ONCE, &mut holds)
            .await
            .expect("the close stops the scan the payment waits for")
            .unwrap();
        assert!(pass.await.unwrap());
        let early = tokio::time::timeout(Duration::from_secs(3), &mut closing).await;
        assert!(early.is_err(), "the close ran past the payment");
        done.send(()).unwrap();
        paying.await.unwrap();
        tokio::time::timeout(AT_ONCE, closing)
            .await
            .unwrap()
            .unwrap();
    });
}

/// A caller that waits for a finished pass (a payment's check, Abandon) gets
/// no finished pass from a stopped one, and no new one starts.
#[test]
fn a_stopped_scan_reads_as_no_finished_pass() {
    for (asks_again, outcome) in [
        (false, PassOutcome::RanUnscanned),
        (true, PassOutcome::Stopped),
    ] {
        let dir = dw_testutil::private_tempdir();
        let engine = engine_at(dir.path());
        let (session, wallet) = first_launch(&engine);
        let ask = || {
            let s = Arc::clone(&session);
            session.rt.spawn(async move {
                on_pool(&s, wallet, move |_, lib| async move {
                    Ok(match asks_again {
                        true => lib.sync_within(Duration::from_secs(120)).await,
                        false => lib.sync_now().await,
                    })
                })
                .await
                .unwrap()
            })
        };
        let in_scan = scan_until_stopped(&session);
        engine.block_on(async {
            let asked = ask();
            in_scan.await.unwrap();
            pool::end_scans_at_close(&session);
            let asked = tokio::time::timeout(AT_ONCE, asked).await;
            assert_eq!(asked.expect("it asked on").unwrap(), outcome);

            let before = session.platform.passes_run.load(Ordering::SeqCst);
            assert_eq!(ask().await.unwrap(), PassOutcome::Stopped);
            assert!(!pass(&session, false).await.unwrap());
            let after = session.platform.passes_run.load(Ordering::SeqCst);
            assert_eq!(after, before, "no pass starts once the session closes");
        });
    }
}

/// The first launch, in a child process: the library's own scan of
/// [`two_chunks`] stands between its chunks when the close comes. By
/// [`CHILD_MODE`]: `close` quits; `kill` is killed as soon as the stopped
/// scan has ended; `whole` lets the scan finish, then quits.
#[cfg(unix)]
#[test]
#[ignore = "the child process of the cut scan's tests"]
fn launch_that_ends_in_a_scan_child() {
    let (Some(root), Ok(mode)) = (std::env::var_os(CHILD_ROOT), std::env::var(CHILD_MODE)) else {
        return;
    };
    let engine = engine_at(Path::new(&root));
    let options = crate::SessionOptions {
        sdk: Some(two_chunks()),
        ..options()
    };
    let (session, wallet) = unbound_launch_with(&engine, options);
    assert!(bind(&engine, &session, wallet));
    std::fs::write(Path::new(&root).join("wallet"), wallet.to_string()).unwrap();
    if mode == "whole" {
        assert!(engine.block_on(pass(&session, true)).unwrap());
        assert_eq!(found(&engine, &session, wallet), (2 * VALUE, 2));
        engine.block_on(engine.shutdown()).unwrap();
        std::process::exit(0);
    }
    let (between, reached) = std::sync::mpsc::channel();
    let s = Arc::clone(&session);
    *session.hub.shielded_batch_probe.lock().unwrap() = Some(Box::new(move || {
        between.send(()).unwrap();
        let stopped = tokio::task::block_in_place(|| {
            s.rt.block_on(tokio::time::timeout(
                AT_ONCE,
                s.platform.scan_stopped.notified(),
            ))
        });
        if stopped.is_err() {
            eprintln!("the close did not stop the scan");
            std::process::exit(3);
        }
    }));
    // The library's pass on a task of its own, so the pass can stop it
    // between its chunks: this SDK answers without ever yielding.
    let (m, kill) = (session.manager().unwrap(), mode == "kill");
    *session.platform.scan_stand_in.lock().unwrap() = Some(Box::new(move || {
        Box::pin(async move {
            let scan = tokio::spawn(async move { m.shielded_sync().sync_now(true).await });
            assert!(scan.await.unwrap().is_empty(), "a cut scan reports nothing");
            if kill {
                unsafe { libc::kill(libc::getpid(), libc::SIGKILL) };
            }
        })
    }));
    let _pass = pass(&session, true);
    reached.recv_timeout(Duration::from_secs(60)).unwrap();
    engine.block_on(engine.shutdown()).unwrap();
    assert_eq!(session.hub.shielded_batches(), 1, "one chunk of two");
    std::process::exit(0);
}

/// The Shielded balance and how many rows the history has.
#[cfg(unix)]
fn found(engine: &Engine, session: &Arc<NetworkSession>, wallet: WalletId) -> (u64, usize) {
    let dashpay = session.dashpay(wallet);
    let status = engine.block_on(dashpay.shielded_status()).unwrap();
    let history = engine.block_on(dashpay.shielded_history(0, 50)).unwrap();
    (status.balance, history.len())
}

/// The app started again after [`launch_that_ends_in_a_scan_child`] ended
/// by `mode`: nothing of the scan is shown, as after a whole one (the
/// library keeps the notes for its process only), and the next pass finds
/// both payments, once. Only a whole one counts as a look through the
/// account.
#[cfg(unix)]
fn start_again_after(mode: &str) {
    use std::os::unix::process::ExitStatusExt;
    let dir = dw_testutil::private_tempdir();
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "platform::shielded_close_tests::scan_cut_tests::launch_that_ends_in_a_scan_child",
            "--exact",
            "--ignored",
            "--test-threads=1",
        ])
        .env(CHILD_ROOT, dir.path())
        .env(CHILD_MODE, mode)
        .output()
        .unwrap();
    let ended = match mode {
        "kill" => child.status.signal() == Some(libc::SIGKILL),
        _ => child.status.success(),
    };
    assert!(
        ended && dir.path().join("wallet").exists(),
        "{mode}: {}\n{}",
        String::from_utf8_lossy(&child.stdout),
        String::from_utf8_lossy(&child.stderr)
    );

    let engine = engine_at(dir.path());
    let session = engine
        .block_on(engine.open_network(
            DashNetwork::Regtest,
            crate::SessionOptions {
                sdk: Some(two_chunks()),
                ..options()
            },
        ))
        .unwrap();
    let wallet: WalletId = (std::fs::read_to_string(dir.path().join("wallet")).unwrap())
        .parse()
        .unwrap();
    engine
        .block_on(session.vault_op(|v| v.unlock(PASS, UnlockScope::Full)))
        .unwrap();
    assert!(bind(&engine, &session, wallet));
    let looked = || {
        let info = engine.block_on(session.dashpay(wallet).shielded_sync_info());
        let info = info.unwrap();
        (info.looked_before, info.used)
    };
    let whole = Some(mode == "whole");
    assert_eq!(looked(), (whole, whole), "{mode}: a cut scan is no look");
    let status = (engine.block_on(session.dashpay(wallet).shielded_status())).unwrap();
    assert_eq!(
        (status.ready, status.synced_index, status.balance),
        (false, None, 0),
        "{mode}: not known yet"
    );
    for _ in 0..2 {
        assert!(engine.block_on(pass(&session, true)).unwrap());
        assert_eq!(found(&engine, &session, wallet), (2 * VALUE, 2), "{mode}");
        assert_eq!(looked(), (Some(true), Some(true)), "{mode}");
    }
    engine.block_on(engine.shutdown()).unwrap();
}

#[cfg(unix)]
#[test]
fn a_scan_cut_between_its_chunks_is_found_once_by_the_next_start() {
    start_again_after("close");
}

#[cfg(unix)]
#[test]
fn a_kill_right_after_the_cut_loses_nothing() {
    start_again_after("kill");
}

#[cfg(unix)]
#[test]
fn a_whole_scan_is_read_again_by_the_next_start_too() {
    start_again_after("whole");
}

/// The library's first scan of the session, silent once it has read one of its
/// two chunks, or both with only requests left that nobody answers, while the
/// balance is read every few moments. No read ends it: the balance has no
/// reading before it, and nothing may say that Shielded was looked through.
/// Once it gets on it finds everything once.
#[cfg(unix)]
#[test]
fn no_read_ends_the_first_scan_of_a_session() {
    for chunks in [1, 2] {
        let dir = dw_testutil::private_tempdir();
        let engine = engine_at(dir.path());
        let options = crate::SessionOptions {
            sdk: Some(two_chunks()),
            ..options()
        };
        let (session, wallet) = unbound_launch_with(&engine, options);
        assert!(bind(&engine, &session, wallet));
        *session.platform.scan_stalls.lock().unwrap() = Some(Duration::from_millis(100));
        let (silent, reached) = std::sync::mpsc::channel();
        let (go, gone) = std::sync::mpsc::channel::<()>();
        stands_after(&session, chunks, silent, gone);
        let m = session.manager().unwrap();
        *session.platform.scan_stand_in.lock().unwrap() = Some(Box::new(move || {
            Box::pin(async move {
                let scan = tokio::spawn(async move { m.shielded_sync().sync_now(true).await });
                assert!(!scan.await.unwrap().is_empty(), "the scan was cut");
            })
        }));
        let scan = pass(&session, false);
        reached.recv_timeout(Duration::from_secs(60)).unwrap();
        let dashpay = session.dashpay(wallet);
        let reads: Vec<_> = (0..3)
            .map(|_| {
                let s = Arc::clone(&session);
                (session.rt).spawn(async move { s.dashpay(wallet).shielded_status().await })
            })
            .collect();
        std::thread::sleep(Duration::from_millis(600));
        // One that answers meanwhile says that the balance isn't read yet.
        let (early, reads): (Vec<_>, Vec<_>) = (reads.into_iter()).partition(|r| r.is_finished());
        for read in early {
            let status = engine.block_on(read).unwrap();
            println!("{chunks} chunks, early: {status:?}");
            assert!(!status.as_ref().unwrap().ready, "{status:?}");
        }
        // What every quote, Max and spend asks first refuses.
        let refused = engine.block_on(async {
            let lib = pool::PwShielded::open(&session, wallet).await.unwrap();
            pool::ready_ledger(&lib).await.map(drop)
        });
        assert_eq!(refused.unwrap_err().code(), "shielded.not_synced");
        let info = engine.block_on(dashpay.shielded_sync_info()).unwrap();
        assert_eq!((info.established, info.used), (false, Some(false)));
        let appdb = session.live().unwrap().appdb;
        assert!(!pool::read_rest_clock(&appdb, wallet).unwrap().scanned);
        go.send(()).unwrap();
        for read in reads {
            let status = engine.block_on(read).unwrap().unwrap();
            assert_eq!((status.ready, status.balance), (true, 2 * VALUE));
        }
        engine.block_on(scan).unwrap();
        // A whole scan is what ends the state after a cut: the balance is up to
        // date again, and a read may end a later scan.
        pool::set_cut_for_a_read(&session, true);
        (session.platform.shielded_behind).store(true, Ordering::SeqCst);
        assert!(engine.block_on(pass(&session, true)).unwrap());
        assert!(!pool::set_cut_for_a_read(&session, false));
        assert!(!(session.platform.shielded_behind).load(Ordering::SeqCst));
        assert_eq!(found(&engine, &session, wallet), (2 * VALUE, 2));
        engine.block_on(engine.shutdown()).unwrap();
    }
}

/// The library's scan says on `silent` that it has read `chunks` of them, and
/// stands until `gone`.
#[cfg(unix)]
fn stands_after(
    session: &Arc<NetworkSession>,
    chunks: u64,
    silent: std::sync::mpsc::Sender<()>,
    gone: std::sync::mpsc::Receiver<()>,
) {
    let s = Arc::clone(session);
    *session.hub.shielded_batch_probe.lock().unwrap() = Some(Box::new(move || {
        if chunks > 1 {
            return stands_after(&s, chunks - 1, silent, gone);
        }
        silent.send(()).unwrap();
        tokio::task::block_in_place(|| gone.recv_timeout(AT_ONCE)).unwrap();
    }));
}

/// A wallet is removed with its last balances on hand, a move of it still
/// listed: every call for it is refused from then on. None answers with the
/// old figures, nor with a zero or a balance not read yet.
#[cfg(unix)]
#[test]
fn a_removed_wallet_gets_none_of_its_last_balances() {
    use super::super::shielded::move_progress;
    use super::super::shielded_move::ShieldedSpendKind;
    use crate::HomePools;
    let dir = dw_testutil::private_tempdir();
    let engine = engine_at(dir.path());
    let options = crate::SessionOptions {
        sdk: Some(two_chunks()),
        ..options()
    };
    let (session, wallet) = unbound_launch_with(&engine, options);
    assert!(bind(&engine, &session, wallet));
    assert!(engine.block_on(pass(&session, true)).unwrap());
    assert_eq!(found(&engine, &session, wallet), (2 * VALUE, 2));
    let last = HomePools {
        shielded: Some(2 * VALUE),
        platform: Some(1),
    };
    engine
        .block_on(session.set_home_pools(wallet, last))
        .unwrap();
    assert_eq!(engine.block_on(session.home_pools(wallet)).unwrap(), last);
    let (s, (listed, runs)) = (Arc::clone(&session), oneshot::channel());
    let _move = session.rt.spawn(async move {
        let stands = async {
            listed.send(()).unwrap();
            std::future::pending::<Result<(), crate::platform::ShieldedError>>().await
        };
        move_progress::report_move(&s, wallet, Some(7), stands, |()| None).await
    });
    engine.block_on(runs).unwrap();

    let wipe = (session.vault)
        .authorize(
            dw_vault::GrantPurpose::Wipe,
            Some(&wallet.0),
            dw_vault::Credential::Passphrase(PASS),
        )
        .unwrap()
        .id;
    engine
        .block_on(session.remove_wallet(wallet, wipe))
        .unwrap();

    let dashpay = session.dashpay(wallet);
    let gone = "wallet_not_found";
    assert_eq!(session.balances(&wallet).unwrap_err().code(), gone);
    assert_eq!(dashpay.cancel_move_check(7).unwrap_err().code(), gone);
    engine.block_on(async {
        for refused in [
            session.home_pools(wallet).await.map(drop),
            session.set_home_pools(wallet, last).await,
        ] {
            assert_eq!(refused.unwrap_err().code(), gone);
        }
        for refused in [
            dashpay.shielded_status().await.map(drop),
            dashpay.shielded_sync_info().await.map(drop),
            dashpay.shielded_sync().await.map(drop),
            dashpay.shielded_history(0, 50).await.map(drop),
            (dashpay.shielded_most(ShieldedSpendKind::Core).await).map(drop),
        ] {
            assert_eq!(refused.unwrap_err().code(), gone);
        }
        let platform = dashpay.platform_addresses().await;
        assert_eq!(platform.unwrap_err().code(), gone);
    });
    engine.block_on(engine.shutdown()).unwrap();
}
