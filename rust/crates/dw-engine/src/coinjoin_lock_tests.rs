//! Auto-lock while mixing (`NetworkSession::auto_lock_vault`) against a real
//! session and encrypted vault: mixing goes on with the vault locked for
//! everything else, each other key use is refused, and a manual lock, the
//! end of mixing, an unlock or a restart end the state.

use std::time::Duration;

use dashcore::{OutPoint, Transaction, TxIn, TxOut, Txid};
use dw_psbt::PartiallySignedTransaction;
use dw_vault::{Credential, GrantPurpose, LockState, UnlockScope, VaultError};

use crate::EngineError;
use crate::backup::BackupFailure;
use crate::coinjoin::{CoinJoinFailure, CoinJoinSettings, CoinJoinStatus, MixingState, StopReason};
use crate::platform::FlowKind;
use crate::platform::lease::session_tests::{Fixture, fixture};
use crate::send::SendFailure;

const COIN: u64 = 100_000_000;
const PASS: &[u8] = b"pass phrase";

fn auto_lock(f: &Fixture) {
    f.engine.block_on(f.session.auto_lock_vault()).unwrap();
}

fn status(f: &Fixture) -> dw_vault::VaultStatus {
    f.session.vault().status()
}

/// Waits up to `secs` for `cond`.
fn within_secs(secs: u64, what: &str, mut cond: impl FnMut() -> bool) {
    let start = std::time::Instant::now();
    while start.elapsed() < Duration::from_secs(secs) {
        if cond() {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("timed out waiting for {what}");
}

fn refused<T: std::fmt::Debug>(name: &str, r: Result<T, EngineError>) {
    assert!(
        matches!(
            r,
            Err(
                EngineError::Vault(VaultError::Locked | VaultError::GrantInvalid)
                    | EngineError::Send(SendFailure::VaultLocked)
                    | EngineError::Backup(BackupFailure::VaultLocked)
            )
        ),
        "{name}: {r:?}"
    );
}

/// A one-input PSBT paying elsewhere: `sign_psbt` checks its grant first.
fn psbt() -> PartiallySignedTransaction {
    let unsigned = Transaction {
        version: 2,
        lock_time: 0,
        input: vec![TxIn {
            previous_output: OutPoint::new(Txid::from_byte_array([9; 32]), 0),
            ..Default::default()
        }],
        output: vec![TxOut {
            value: 1_000,
            script_pubkey: dashcore::ScriptBuf::new(),
        }],
        special_transaction_payload: None,
    };
    PartiallySignedTransaction::from_unsigned_tx(unsigned).unwrap()
}

#[test]
fn auto_lock_while_mixing_keeps_mixing_keys_and_refuses_every_other_key_use() {
    let f = fixture(true);
    f.enable_coinjoin();
    f.credit(1, 10 * COIN);
    let w = f.wallet;
    let spend = GrantPurpose::Spend {
        max_duffs: 5 * COIN,
    };
    // What the app holds when auto-lock fires (with the passphrase: the
    // signing window caps what it issues).
    let pass = Credential::Passphrase(PASS);
    let send_grant = f.grant(spend, pass);
    let psbt_grant = f.grant(spend, pass);
    let message_grant = f.grant(GrantPurpose::SignMessage, pass);
    let reveal_grant = f.grant(GrantPurpose::RevealSecret, pass);
    let platform_grants: Vec<(FlowKind, String)> = [
        FlowKind::Shield,
        FlowKind::TopUp,
        FlowKind::Registration,
        FlowKind::PlatformAddressSend,
        FlowKind::ShieldedSpend,
        FlowKind::ContactRequest,
    ]
    .into_iter()
    .map(|flow| {
        let op = GrantPurpose::PlatformOp {
            max_duffs: COIN,
            max_credits: 1_000_000_000,
        };
        (flow, f.grant(op, pass))
    })
    .collect();
    let governance_grant = f.grant(GrantPurpose::Governance, pass);
    let masternode_grant = f.grant(GrantPurpose::MasternodeOp { max_duffs: COIN }, pass);

    f.session.coinjoin.set_mixing_for_test(w, true);
    auto_lock(&f);
    let s = status(&f);
    assert_eq!(s.state, LockState::Locked);
    assert!(s.mixing_continues);
    assert_eq!(f.lock_events().last(), Some(&LockState::Locked));

    // Mixing still signs.
    f.session.vault().mixing_signer(&w.0).unwrap();
    f.session.vault().mixing_funding_signer(&w.0).unwrap();

    // No key without the passphrase, on any path.
    for purpose in [
        spend,
        GrantPurpose::SignMessage,
        GrantPurpose::PlatformOp {
            max_duffs: COIN,
            max_credits: 1,
        },
        GrantPurpose::IdentityScan,
        GrantPurpose::Governance,
        GrantPurpose::MasternodeOp { max_duffs: 1 },
    ] {
        let r = (f.session.vault()).authorize(purpose, Some(&w.0), Credential::None);
        assert!(
            matches!(r, Err(VaultError::Locked | VaultError::CredentialRequired)),
            "{purpose:?}: {r:?}"
        );
    }

    // Core send.
    let d = f.draft(COIN);
    refused("Core send", f.engine.block_on(d.prepare(send_grant)));
    // PSBT signing.
    refused(
        "PSBT signing",
        f.engine
            .block_on(f.session.sign_psbt(w, psbt(), psbt_grant)),
    );
    // Message signing.
    let address = f.own_address();
    refused(
        "message signing",
        f.engine.block_on(
            f.session
                .sign_message(w, address, b"m".to_vec(), message_grant),
        ),
    );
    // Reveal and export: the grant a passphrase issued before is gone too.
    assert!(
        f.session
            .vault()
            .reveal_mnemonic(&w.0, &reveal_grant)
            .is_err()
    );
    let dir = dw_testutil::private_tempdir();
    refused(
        "backup export",
        f.engine.block_on(
            f.session
                .backup_wallet(w, dir.path().join("w.dwbackup"), None),
        ),
    );
    // Transfers to Shielded and Platform, Platform and Shielded spends,
    // identity and DashPay, masternode voting and owner signing: no lease.
    for (flow, grant) in platform_grants {
        assert!(f.lease(flow, &[grant]).is_err(), "{flow:?}");
    }
    assert!(f.lease(FlowKind::Voting, &[governance_grant]).is_err());
    assert!(
        f.lease(FlowKind::MasternodeRegistration, &[masternode_grant])
            .is_err()
    );
    // Starting mixing anew needs an unlock.
    assert!(matches!(
        f.engine.block_on(f.session.start_mixing(w)),
        Err(EngineError::CoinJoin(CoinJoinFailure::VaultLocked))
    ));

    // The passphrase restores full use.
    let s = f
        .engine
        .block_on(f.session.vault_op(|v| v.unlock(PASS, UnlockScope::Full)))
        .unwrap();
    assert_eq!(s.state, LockState::Unlocked);
    assert!(!s.mixing_continues);
    let g = f.grant(spend, pass);
    let d = f.draft(COIN);
    let p = f.engine.block_on(d.prepare(g)).unwrap();
    f.engine.block_on(d.abandon(p)).unwrap();
    f.session.coinjoin.set_mixing_for_test(w, false);
}

#[test]
fn the_mixing_target_and_settings_need_an_unlock_while_mixing_continues() {
    let f = fixture(true);
    f.enable_coinjoin();
    let w = f.wallet;
    let before = f.session.coinjoin_settings().unwrap();
    let raised = before.target_amount_dash + 1;
    let changed = CoinJoinSettings {
        rounds: before.rounds + 1,
        ..before
    };
    let set_target = || f.engine.block_on(f.session.set_mixing_target(w, raised));
    let set_settings = || f.engine.block_on(f.session.set_coinjoin_settings(changed));
    let disable = || {
        f.engine
            .block_on(f.session.set_coinjoin_settings(CoinJoinSettings {
                enabled: false,
                ..before
            }))
    };

    f.session.coinjoin.set_mixing_for_test(w, true);
    auto_lock(&f);
    assert!(status(&f).mixing_continues);
    for (name, r) in [
        ("target", set_target()),
        ("settings", set_settings()),
        ("disable", disable()),
    ] {
        assert!(
            matches!(r, Err(EngineError::CoinJoin(CoinJoinFailure::VaultLocked))),
            "{name}: {r:?}"
        );
    }
    assert_eq!(f.session.coinjoin_settings().unwrap(), before);
    assert!(status(&f).mixing_continues);

    let conv_before = f
        .session
        .feature_enabled(crate::ExperimentalFeature::CoinJoinConversions);
    let mut flip = crate::ExperimentalOverrides::default();
    flip.set(
        crate::ExperimentalFeature::CoinJoinConversions,
        !conv_before,
    );
    f.session.set_experimental_overrides(flip.clone());
    assert_eq!(
        f.session
            .feature_enabled(crate::ExperimentalFeature::CoinJoinConversions),
        conv_before
    );

    f.engine
        .block_on(f.session.vault_op(|v| v.unlock(PASS, UnlockScope::Full)))
        .unwrap();
    f.session.set_experimental_overrides(flip);
    assert_eq!(
        f.session
            .feature_enabled(crate::ExperimentalFeature::CoinJoinConversions),
        !conv_before
    );
    f.session
        .set_experimental_overrides(crate::ExperimentalOverrides::default());
    set_target().unwrap();
    set_settings().unwrap();
    let after = f.session.coinjoin_settings().unwrap();
    assert_eq!(
        (after.target_amount_dash, after.rounds),
        (before.target_amount_dash, changed.rounds)
    );
    f.session.coinjoin.set_mixing_for_test(w, false);
}

#[test]
fn auto_lock_without_mixing_locks_fully() {
    let f = fixture(true);
    auto_lock(&f);
    let s = status(&f);
    assert_eq!(s.state, LockState::Locked);
    assert!(!s.mixing_continues);
    assert_eq!(
        f.session.vault().mixing_signer(&f.wallet.0).map(|_| ()),
        Err(VaultError::Locked)
    );
}

#[test]
fn the_vault_locks_fully_once_mixing_stops() {
    let f = fixture(true);
    f.session.coinjoin.set_mixing_for_test(f.wallet, true);
    auto_lock(&f);
    assert!(status(&f).mixing_continues);
    // Still mixing a while later: still locked for mixing.
    std::thread::sleep(Duration::from_millis(2_500));
    assert!(status(&f).mixing_continues);
    let before = f.lock_events().len();

    f.session.coinjoin.set_mixing_for_test(f.wallet, false);
    within_secs(10, "the full lock", || !status(&f).mixing_continues);
    assert_eq!(status(&f).state, LockState::Locked);
    assert_eq!(
        f.session.vault().mixing_signer(&f.wallet.0).map(|_| ()),
        Err(VaultError::Locked)
    );
    // Hosts hear of it: the state reads `Locked` before and after.
    within_secs(5, "the lock event", || f.lock_events().len() > before);
    assert_eq!(f.lock_events().last(), Some(&LockState::Locked));
}

#[test]
fn the_vault_locks_fully_once_mixing_reaches_its_target() {
    let f = fixture(true);
    let w = f.wallet;
    let mut s = CoinJoinStatus {
        wallet_id: w,
        state: MixingState::Mixing,
        stop_reason: None,
        unavailable: None,
        balances: Default::default(),
        progress: Default::default(),
        amount_and_rounds: Default::default(),
        submitted_denominations: Vec::new(),
        sessions: Vec::new(),
        status: dw_coinjoin::status::StatusCode::MixingInProgress,
        queue_size: 0,
        keys_left: None,
    };
    s.amount_and_rounds.amount = COIN;
    s.balances.fully_mixed = COIN / 2;
    f.session.coinjoin.set_mixing_for_test(w, true);
    f.session.coinjoin.set_status_for_test(w, s.clone());
    assert!(f.session.mixing_toward_target());
    auto_lock(&f);
    assert!(status(&f).mixing_continues);

    s.balances.fully_mixed = COIN;
    f.session.coinjoin.set_status_for_test(w, s);
    assert!(!f.session.mixing_toward_target());
    within_secs(10, "the full lock", || !status(&f).mixing_continues);
    f.session.coinjoin.set_mixing_for_test(w, false);
}

#[test]
fn a_manual_lock_ends_it_and_the_watch_leaves_a_later_unlock_alone() {
    let f = fixture(true);
    f.session.coinjoin.set_mixing_for_test(f.wallet, true);
    auto_lock(&f);
    let s = f.engine.block_on(f.session.lock_vault()).unwrap().status;
    assert_eq!(s.state, LockState::Locked);
    assert!(!s.mixing_continues);
    assert_eq!(
        f.session.vault().mixing_signer(&f.wallet.0).map(|_| ()),
        Err(VaultError::Locked)
    );
    // Unlocked again while mixing still runs: the old watch, if it still
    // runs, never locks this unlock.
    f.engine
        .block_on(f.session.vault_op(|v| v.unlock(PASS, UnlockScope::Full)))
        .unwrap();
    f.session.coinjoin.set_mixing_for_test(f.wallet, false);
    std::thread::sleep(Duration::from_millis(2_500));
    assert_eq!(status(&f).state, LockState::Unlocked);
}

#[test]
fn a_restart_locks_fully() {
    let mut f = fixture(true);
    f.session.coinjoin.set_mixing_for_test(f.wallet, true);
    auto_lock(&f);
    assert!(status(&f).mixing_continues);
    f.reopen();
    let s = status(&f);
    assert_eq!(s.state, LockState::Locked);
    assert!(!s.mixing_continues);
    assert_eq!(
        f.session.vault().mixing_signer(&f.wallet.0).map(|_| ()),
        Err(VaultError::Locked)
    );
}

/// The mixing loop itself: it goes on through auto-lock and stops on a
/// manual lock with "the wallet was locked".
#[test]
fn the_mixing_loop_runs_through_auto_lock_and_stops_on_a_manual_lock() {
    let f = fixture(true);
    f.enable_coinjoin();
    for n in 1..=4 {
        f.credit_coinjoin(n, COIN);
    }
    let w = f.wallet;
    f.engine.block_on(f.session.start_mixing(w)).unwrap();
    assert!(f.session.coinjoin.is_mixing(&w));
    auto_lock(&f);
    assert!(status(&f).mixing_continues);
    // The loop checks the vault every tick.
    std::thread::sleep(Duration::from_millis(3_500));
    assert!(f.session.coinjoin.is_mixing(&w));
    let cj = f.session.coinjoin_status(w).unwrap();
    assert_eq!(cj.stop_reason, None);

    f.engine.block_on(f.session.lock_vault()).unwrap();
    within_secs(10, "mixing to stop", || !f.session.coinjoin.is_mixing(&w));
    let reason = f
        .session
        .coinjoin
        .mixers()
        .get(&w)
        .and_then(|m| m.stop_reason);
    assert_eq!(reason, Some(StopReason::VaultLocked));
}

/// A start over from there locks fully first, and mixing has stopped when it answers: the wallet, whose
/// keys are gone, does not mix again by itself once they are back.
#[test]
fn a_start_over_stops_mixing_that_goes_on_after_auto_lock() {
    let f = fixture(true);
    f.enable_coinjoin();
    for n in 1..=4 {
        f.credit_coinjoin(n, COIN);
    }
    let w = f.wallet;
    f.engine.block_on(f.session.start_mixing(w)).unwrap();
    auto_lock(&f);
    assert!(status(&f).mixing_continues);

    let new = zeroize::Zeroizing::new(b"another pass phrase".to_vec());
    let lost = f.engine.block_on(f.session.start_over(new)).unwrap();
    assert_eq!(lost, vec![w.0]);
    assert!(!f.session.coinjoin.is_mixing(&w));
    let after = status(&f);
    assert_eq!(after.state, LockState::Unlocked);
    assert!(!after.mixing_continues);
    assert_eq!(
        f.session.coinjoin_status(w).unwrap().stop_reason,
        Some(StopReason::VaultLocked)
    );
}
