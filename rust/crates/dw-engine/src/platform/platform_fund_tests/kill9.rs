//! H-03 row: "Add from Dash wallet" on mainnet killed with SIGKILL in a
//! child process once its lock is signed and tracked, before the apply;
//! after the relaunch the lock is listed pending, "Check again" applies it
//! once, and nothing applies it again.

use zeroize::Zeroizing;

use super::*;
use crate::{Engine, ImportOptions, kill9};

const ROW: &str = "platform_fund";
const CHILD: &str = "platform::platform_fund_tests::kill9::fund_child";
const POINT: &str = "lock_tracked";
/// Encrypted: an unencrypted vault's key is in an OS store the relaunch
/// would not have.
const PASS: &[u8] = b"kill9 platform fund";
const DUFFS: u64 = 1_000_000;

/// A `PlatformOp` grant of `max_duffs`.
fn grant(s: &NetworkSession, wallet: WalletId, max_duffs: u64) -> String {
    let purpose = dw_vault::GrantPurpose::PlatformOp {
        max_duffs,
        max_credits: 0,
    };
    (s.vault.authorize(
        purpose,
        Some(&wallet.0),
        dw_vault::Credential::Passphrase(PASS),
    ))
    .unwrap()
    .id
}

/// The engine on `root`, its wallet imported on the first launch and
/// opened as stored on the relaunch, and a mainnet library over it.
fn opened(root: &std::path::Path, first: bool) -> (Engine, Arc<NetworkSession>, Arc<FakeFund>) {
    let (engine, s) = kill9::engine_at(root, PASS, true);
    let wallet = if first {
        let phrase = Zeroizing::new(super::super::journal_tests::ABANDON_12.to_vec());
        let options = ImportOptions::default();
        (engine.block_on(s.import_wallet(phrase, Zeroizing::new(Vec::new()), options))).unwrap()
    } else {
        let wallets = s.wallet_infos().unwrap();
        assert_eq!(wallets.len(), 1);
        wallets[0].wallet_id
    };
    assert!(engine.block_on(s.leases.refresh_funding(wallet)));
    let script = lock_script_of(&engine, &s, wallet, grant(&s, wallet, 1));
    let mut lib = FakeFund::of(&s, wallet, script);
    lib.network = Network::Mainnet;
    (engine, s, Arc::new(lib))
}

/// Run by the row in a child process: a fund on mainnet held once its lock
/// is tracked, at its apply, reported with the lock.
#[test]
#[ignore = "a child process of the H-03 kill -9 matrix"]
fn fund_child() {
    let Some(child) = kill9::child(ROW) else {
        return;
    };
    assert_eq!(child.point, POINT);
    let _scratch = kill9::scratch(&child);
    let (engine, s, lib) = opened(&child.root, true);
    let wallet = lib.wallet;
    let (waiting, release) = (Arc::new(tokio::sync::Notify::new()), Arc::default());
    *lib.apply_gate.lock().unwrap() = Some((Arc::clone(&waiting), release));
    let bound = (engine.block_on(s.fee_bound_worst(wallet, DUFFS))).unwrap();
    let g = grant(&s, wallet, DUFFS + bound);
    let (session, run) = (Arc::clone(&s), Arc::clone(&lib));
    let _task = s.rt.spawn(async move {
        let amount = FundAmount::Duffs { duffs: DUFFS };
        fund::fund(&session, wallet, &*run, amount, &g).await
    });
    engine.block_on(waiting.notified());
    assert_eq!(lib.funds.load(Ordering::SeqCst), 1);
    assert!(lib.applied().is_empty());
    let report = serde_json::json!({ "txid": lib.outpoint(0).txid.to_string() });
    kill9::reached(&child, &report.to_string());
}

#[test]
#[ignore = "H-03 kill -9 matrix (nightly): cargo test -p dw-engine --lib kill9 -- --ignored --skip kill9_finding"]
fn kill9_fund_killed_with_its_lock_tracked_before_the_apply_applies_once_after_relaunch() {
    let (dir, report) = kill9::killed_at(CHILD, ROW, POINT);
    let report: serde_json::Value = serde_json::from_str(&report).unwrap();
    let (engine, s, lib) = opened(dir.path(), false);
    let wallet = lib.wallet;
    // The library's store kept the lock it tracked, proved.
    lib.track(lib.lock(0x70, DUFFS, AssetLockStatus::InstantSendLocked, true));
    let outpoint = lib.outpoint(0);
    let txid = outpoint.txid.to_string();
    assert_eq!(report["txid"], txid.as_str());
    assert!(lib.applied().is_empty());

    let pending = |lib: &Arc<FakeFund>| {
        let (s, lib) = (Arc::clone(&s), Arc::clone(lib));
        let listed = engine.block_on(async move { fund::pending(&s, wallet, &*lib).await });
        (listed.unwrap().into_iter())
            .map(|p| (p.txid, p.proved))
            .collect::<Vec<_>>()
    };
    let resume = |lib: &Arc<FakeFund>| {
        let (s, lib, txid) = (Arc::clone(&s), Arc::clone(lib), txid.clone());
        let g = grant(&s, wallet, 1);
        engine.block_on(async move { fund::resume(&s, wallet, &*lib, &txid, &g).await })
    };
    assert_eq!(pending(&lib), [(txid.clone(), true)], "listed pending");
    // No second lock while it is open.
    let quoted = {
        let (s, lib) = (Arc::clone(&s), Arc::clone(&lib));
        let amount = FundAmount::Duffs { duffs: DUFFS };
        engine.block_on(async move { fund::quote(&s, wallet, &*lib, amount).await })
    };
    assert_eq!(
        quoted.unwrap_err(),
        CreditsError::FundPending { txid: txid.clone() }
    );

    lib.answer(Answer::Done(None));
    let state = resume(&lib).unwrap().state;
    assert_eq!(
        state,
        PlatformFundState::Applied {
            credits: DUFFS * 1000 - fee()
        }
    );
    assert_eq!(*lib.applied.lock().unwrap(), [(outpoint, lib.receive)]);
    assert!(pending(&lib).is_empty(), "settled");
    assert_eq!(resume(&lib).unwrap_err().code(), "invalid_argument");
    assert_eq!(lib.applied().len(), 1, "applied once");
    drop(s);
    kill9::close(engine);
}
