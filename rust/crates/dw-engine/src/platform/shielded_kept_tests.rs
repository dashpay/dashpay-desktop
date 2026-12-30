//! Issue 1963: the rows this device recorded read the same after a restart.
//! The amounts are the testnet report's: 0.3 shielded, 0.05 paid to the
//! wallet's own shielded address with a memo (fee 0.0011414), then 0.05
//! paid to an outside Dash address (fee 0.0022648).

use std::collections::HashSet;

use platform_wallet::wallet::shielded::{
    ScanDeriveInput, ShieldedActivityEntry, ShieldedActivityKind as Kind,
    ShieldedActivityStatus as Status, ShieldedDirection as Direction, ShieldedNote,
    ShieldedOutgoingNote, compute_activity_id, derive_activity_from_scan_data,
};

use super::shielded_kept::{kept_withdrawal_rows, merge, read, sort_kept, to_keep, write};
use super::shielded_pool::mark_sends_to_self;
use crate::WalletId;

const SHIELDED: u64 = 29_835_860_000;
const SELF_PAID: u64 = 5_000_000_000;
const SELF_FEE: u64 = 114_140_000;
const OUT_PAID: u64 = 5_000_000_000;
const OUT_FEE: u64 = 226_480_000;
const SELF_AT: u64 = 1_796_400_000_000;
const OUT_AT: u64 = 1_796_400_060_000;

fn nf(n: u8) -> [u8; 32] {
    [n + 100; 32]
}

fn note(n: u8, value: u64, spent: bool) -> ShieldedNote {
    ShieldedNote {
        position: u64::from(n),
        cmx: [n; 32],
        nullifier: nf(n),
        block_height: 9,
        is_spent: spent,
        value,
        note_data: vec![0; 115],
    }
}

/// A (the shield), B (paid to self), C (its change, spent by the outside
/// payment) and D (that payment's change).
fn notes() -> Vec<ShieldedNote> {
    let change = SHIELDED - SELF_PAID - SELF_FEE;
    vec![
        note(1, SHIELDED, true),
        note(2, SELF_PAID, false),
        note(3, change, true),
        note(4, change - OUT_PAID - OUT_FEE, false),
    ]
}

fn memo() -> Vec<u8> {
    let mut memo = b"rent".to_vec();
    memo.resize(36, 0);
    memo
}

/// The rows the library recorded as the payments went through.
fn recorded() -> Vec<ShieldedActivityEntry> {
    vec![
        ShieldedActivityEntry {
            id: [0xa1; 32],
            kind: Kind::Sent,
            direction: Direction::Out,
            amount: SELF_PAID,
            fee: Some(SELF_FEE),
            counterparty: Some(vec![7; 43]),
            memo: Some(memo()),
            block_height: None,
            status: Status::Confirmed,
            created_at_ms: SELF_AT,
            min_note_position: None,
            note_cmxs: vec![[2; 32], [3; 32]],
            spent_nullifiers: vec![nf(1)],
        },
        ShieldedActivityEntry {
            id: [0xa2; 32],
            kind: Kind::Withdrawal,
            direction: Direction::Out,
            amount: OUT_PAID,
            fee: Some(OUT_FEE),
            counterparty: Some(vec![0x76, 0xa9, 0x14, 9, 9, 9]),
            memo: None,
            block_height: None,
            status: Status::Confirmed,
            created_at_ms: OUT_AT,
            min_note_position: None,
            note_cmxs: vec![[4; 32]],
            spent_nullifiers: vec![nf(3)],
        },
    ]
}

/// What the scan derives after a restart when one batch found both
/// payments: one undated spend whose change outweighs what it spent.
fn scanned_merge() -> ShieldedActivityEntry {
    ShieldedActivityEntry {
        id: [0xb0; 32],
        kind: Kind::ShieldedSpend,
        direction: Direction::Out,
        amount: 0,
        fee: None,
        counterparty: None,
        memo: None,
        block_height: None,
        status: Status::Confirmed,
        created_at_ms: 0,
        min_note_position: Some(2),
        note_cmxs: vec![[2; 32], [3; 32], [4; 32]],
        spent_nullifiers: vec![nf(1)],
    }
}

/// A received row the scan found in another batch: no recorded row holds
/// its note.
fn scanned_receipt() -> ShieldedActivityEntry {
    ShieldedActivityEntry {
        id: [0xb1; 32],
        kind: Kind::Received,
        direction: Direction::In,
        amount: 7,
        note_cmxs: vec![[9; 32]],
        spent_nullifiers: Vec::new(),
        min_note_position: Some(9),
        ..scanned_merge()
    }
}

fn ids(rows: &[ShieldedActivityEntry]) -> Vec<[u8; 32]> {
    rows.iter().map(|r| r.id).collect()
}

#[test]
fn a_receipt_survives_a_restart_beside_a_kept_payment_in_the_same_scan() {
    let incoming = note(9, 7_000, false);
    let change = note(4, 3_000, false);
    let own = vec![7; 43];
    let input = ScanDeriveInput {
        received_memos: Default::default(),
        outgoing: vec![ShieldedOutgoingNote {
            cmx: change.cmx,
            recipient: own.clone(),
            value: change.value,
            memo: Vec::new(),
            block_height: change.block_height,
        }],
        own_addresses: vec![own],
        notes: vec![change, incoming.clone()],
    };
    let scan = derive_activity_from_scan_data(&input, &Default::default());
    let rows = merge(scan.new_entries, recorded(), &HashSet::new());
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0], recorded()[1]);
    assert_eq!(rows[1], recorded()[0]);
    assert_eq!(rows[2].kind, Kind::Received);
    assert_eq!(rows[2].id, compute_activity_id(&[incoming.cmx]));
    assert_eq!(rows[2].amount, incoming.value);
    assert_eq!(rows[2].created_at_ms, 0);
}

#[test]
fn both_payments_read_as_recorded_after_a_restart() {
    let after = merge(
        vec![scanned_merge(), scanned_receipt()],
        recorded(),
        &HashSet::new(),
    );
    assert_eq!(ids(&after), [[0xa2; 32], [0xa1; 32], [0xb1; 32]]);
    assert_eq!(after[0], recorded()[1]);
    assert_eq!(after[1], recorded()[0]);
}

#[test]
fn the_librarys_rows_win_over_kept_ones() {
    let mut live = recorded();
    live[0].block_height = Some(77);
    let rows = merge(live.clone(), recorded(), &HashSet::new());
    assert_eq!(rows, [live[1].clone(), live[0].clone()]);
}

/// A payment the scan found on its own: the scan's row has the recorded
/// row's id (both hash the same output notes), and is the recorded one's.
#[test]
fn a_payment_the_scan_found_on_its_own_reads_as_recorded() {
    let scanned_alone = |r: &ShieldedActivityEntry| ShieldedActivityEntry {
        id: r.id,
        note_cmxs: r.note_cmxs.clone(),
        spent_nullifiers: r.spent_nullifiers.clone(),
        ..scanned_merge()
    };
    let rows = merge(
        recorded().iter().map(scanned_alone).collect(),
        recorded(),
        &HashSet::new(),
    );
    assert_eq!(rows, [recorded()[1].clone(), recorded()[0].clone()]);
}

/// After a restart the engine rebuilds an open spend's row with no kind,
/// recipient or memo of its own: it reads as kept, in the library's status,
/// and settles kept as confirmed once the library confirms it.
#[test]
fn a_rebuilt_row_keeps_what_was_kept_of_it() {
    let mut kept = recorded()[0].clone();
    kept.status = Status::Pending;
    let rebuilt = ShieldedActivityEntry {
        kind: Kind::ShieldedSpend,
        counterparty: None,
        memo: None,
        fee: None,
        created_at_ms: SELF_AT + 99_000,
        note_cmxs: Vec::new(),
        status: Status::Pending,
        ..kept.clone()
    };
    let rows = merge(vec![rebuilt.clone()], vec![kept.clone()], &HashSet::new());
    assert_eq!(rows, [kept.clone()]);
    assert!(to_keep(std::slice::from_ref(&rebuilt), std::slice::from_ref(&kept)).is_empty());
    let confirmed = ShieldedActivityEntry {
        status: Status::Confirmed,
        ..rebuilt
    };
    assert_eq!(to_keep(&[confirmed], &[kept]), [recorded()[0].clone()]);
}

/// A pending row put back confirmed is kept confirmed, so the journal is
/// not read for it again.
#[test]
fn a_row_put_back_confirmed_is_kept_confirmed() {
    let mut kept = recorded();
    kept[0].status = Status::Pending;
    let rows = merge(Vec::new(), kept.clone(), &HashSet::from([[0xa1; 32]]));
    assert_eq!(to_keep(&rows, &kept), [recorded()[0].clone()]);
}

/// A payment of this device's that failed, or that nothing proved yet, hides
/// no payment the scan found: another device of the same wallet may have
/// spent the note it took.
#[test]
fn a_payment_not_proved_hides_none_that_spent_its_note() {
    let other = ShieldedActivityEntry {
        id: [0xb2; 32],
        note_cmxs: vec![[8; 32]],
        ..scanned_merge()
    };
    for status in [Status::Failed, Status::Pending] {
        let ours = ShieldedActivityEntry {
            status,
            ..recorded()[0].clone()
        };
        let rows = merge(
            vec![ours.clone(), other.clone()],
            vec![ours],
            &HashSet::new(),
        );
        let ids: HashSet<_> = ids(&rows).into_iter().collect();
        assert_eq!(ids, HashSet::from([[0xa1; 32], [0xb2; 32]]), "{status:?}");
    }
}

/// A kept pending row comes back only once its spend executed, confirmed;
/// one the journal has not settled is the open spend's (the engine rebuilds
/// that row itself), and a failed or unknown one never comes back.
#[test]
fn a_kept_pending_row_comes_back_only_once_its_spend_executed() {
    let mut pending = recorded();
    pending[0].status = Status::Pending;
    pending[1].status = Status::Pending;
    let executed = HashSet::from([[0xa1; 32]]);
    let rows = merge(vec![scanned_receipt()], pending, &executed);
    assert_eq!(ids(&rows), [[0xa1; 32], [0xb1; 32]]);
    assert_eq!(rows[0].status, Status::Confirmed);

    let mut failed = recorded();
    failed[0].status = Status::Failed;
    failed[1].status = Status::Unknown;
    assert!(merge(Vec::new(), failed, &executed).is_empty());
}

#[test]
fn only_recorded_rows_are_kept_and_a_confirmed_one_stays_confirmed() {
    let kept = recorded();
    assert!(to_keep(&[scanned_merge(), scanned_receipt()], &[]).is_empty());
    assert_eq!(to_keep(&kept, &[]), kept);
    assert!(to_keep(&kept, &kept).is_empty());

    let mut pending = kept.clone();
    pending[0].status = Status::Pending;
    assert!(to_keep(&pending, &kept).is_empty(), "confirmed stays");
    assert_eq!(to_keep(&kept, &pending), [kept[0].clone()]);
    let mut failed = pending.clone();
    failed[0].status = Status::Failed;
    assert_eq!(to_keep(&failed, &pending), [failed[0].clone()]);
}

#[test]
fn kept_rows_survive_the_database() {
    let db = dw_appdb::AppDb::open_in_memory().unwrap();
    let dir = dw_testutil::private_tempdir();
    let vault = super::shielded_metadata::test_vault(dir.path());
    let wallet = WalletId([5; 32]);
    let mut rows = recorded();
    rows.push(ShieldedActivityEntry {
        id: [0xa3; 32],
        kind: Kind::IdentityCreate {
            identity_id: [6; 32],
        },
        status: Status::Pending,
        ..recorded()[1].clone()
    });
    rows.push(ShieldedActivityEntry {
        id: [0xa4; 32],
        kind: Kind::TokenUnshield { identity_id: None },
        ..recorded()[1].clone()
    });
    write(&db, &vault, wallet, &rows).unwrap();
    let mut back = read(&db, &vault, wallet).unwrap();
    back.sort_by_key(|r| r.id);
    assert_eq!(back, rows);
    assert!(read(&db, &vault, WalletId([6; 32])).unwrap().is_empty());
}

const PRIVATE_RECIPIENT: &[u8] = b"fixture-wallet-shielded-recipient-57a9";
const PRIVATE_MEMO: &[u8] = b"fixture-wallet-shielded-memo-491f";

fn private_row() -> ShieldedActivityEntry {
    ShieldedActivityEntry {
        counterparty: Some(PRIVATE_RECIPIENT.to_vec()),
        memo: Some(PRIVATE_MEMO.to_vec()),
        ..recorded().remove(0)
    }
}

fn assert_no_plaintext(dir: &std::path::Path) {
    for name in ["app.sqlite", "app.sqlite-wal"] {
        let bytes = match std::fs::read(dir.join(name)) {
            Ok(bytes) => bytes,
            Err(e) if name.ends_with("-wal") && e.kind() == std::io::ErrorKind::NotFound => {
                continue;
            }
            Err(e) => panic!("could not read {name}: {e}"),
        };
        for secret in [PRIVATE_RECIPIENT, PRIVATE_MEMO] {
            let hex = hex::encode(secret);
            for needle in [secret, hex.as_bytes()] {
                assert!(
                    !bytes.windows(needle.len()).any(|window| window == needle),
                    "private details found in {name}",
                );
            }
        }
    }
}

#[test]
fn shielded_metadata_kept_rows_are_private_and_survive_locked_writes() {
    use dw_vault::UnlockScope;
    const PASS: &[u8] = b"shielded metadata fixture";

    let dir = dw_testutil::private_tempdir();
    let db = dw_appdb::AppDb::open(&dir.path().join("app.sqlite")).unwrap();
    let vault = super::shielded_metadata::test_vault(dir.path());
    let wallet = WalletId([5; 32]);
    let row = private_row();
    vault.lock();
    write(&db, &vault, wallet, std::slice::from_ref(&row)).unwrap();
    db.checkpoint_full().unwrap();
    assert_no_plaintext(dir.path());

    let mut generic = row.clone();
    generic.counterparty = None;
    generic.memo = None;
    assert_eq!(read(&db, &vault, wallet).unwrap(), [generic.clone()]);

    vault.unlock(PASS, UnlockScope::MixingOnly).unwrap();
    assert_eq!(read(&db, &vault, wallet).unwrap(), [generic.clone()]);
    generic.block_height = Some(120);
    write(&db, &vault, wallet, &[generic]).unwrap();

    vault.unlock(PASS, UnlockScope::Full).unwrap();
    assert_eq!(
        read(&db, &vault, wallet).unwrap(),
        [ShieldedActivityEntry {
            block_height: Some(120),
            ..row
        }],
    );
}

#[test]
fn shielded_metadata_wrong_vault_or_tampering_hides_only_private_fields() {
    let dir = dw_testutil::private_tempdir();
    let other = dw_testutil::private_tempdir();
    let db = dw_appdb::AppDb::open_in_memory().unwrap();
    let vault = super::shielded_metadata::test_vault(dir.path());
    let wrong_vault = super::shielded_metadata::test_vault(other.path());
    let wallet = WalletId([5; 32]);
    let row = private_row();
    write(&db, &vault, wallet, std::slice::from_ref(&row)).unwrap();

    let mut generic = row.clone();
    generic.counterparty = None;
    generic.memo = None;
    assert_eq!(read(&db, &wrong_vault, wallet).unwrap(), [generic.clone()]);

    let scope = dw_appdb::local_scope(&wallet.to_string());
    let key = format!("shielded.history_row.{}", hex::encode(row.id));
    let value = db.setting(&scope, &key).unwrap().unwrap();
    let mut value: serde_json::Value = serde_json::from_str(&value).unwrap();
    let seal = value["private"]
        .as_str()
        .unwrap()
        .strip_prefix("v1:")
        .unwrap();
    let mut seal: serde_json::Value = serde_json::from_str(seal).unwrap();
    let mut ct = hex::decode(seal["ct"].as_str().unwrap()).unwrap();
    ct[0] ^= 1;
    seal["ct"] = serde_json::Value::String(hex::encode(ct));
    value["private"] = serde_json::Value::String(format!("v1:{seal}"));
    db.set_setting_durable(&scope, &key, Some(&value.to_string()))
        .unwrap();
    assert_eq!(read(&db, &vault, wallet).unwrap(), [generic]);
}

/// A vault that cannot open a value now, locked or its OS store away, is told
/// from a value that never opens: only the second is given up on.
#[test]
fn shielded_metadata_that_may_open_later_is_an_error() {
    use std::sync::Arc;

    use super::shielded_metadata::{seal, test_vault, try_open};
    use dw_vault::{MemoryOsStore, OsSecretStore, UnlockScope, Vault, VaultError};

    let open = |vault: &Vault, value: &str| try_open::<u64>(vault, "wallet", "row", value);
    let dir = dw_testutil::private_tempdir();
    let vault = test_vault(dir.path());
    let value = seal(&vault, "wallet", "row", &7u64).unwrap();
    vault.lock();
    assert_eq!(open(&vault, &value), Err(VaultError::Locked));
    (vault.unlock(b"shielded metadata fixture", UnlockScope::MixingOnly)).unwrap();
    assert_eq!(open(&vault, &value), Err(VaultError::MixingOnly));
    (vault.unlock(b"shielded metadata fixture", UnlockScope::Full)).unwrap();
    assert_eq!(open(&vault, &value), Ok(Some(7)));

    let other = dw_testutil::private_tempdir();
    let keyring: Arc<dyn OsSecretStore> = Arc::new(MemoryOsStore::new());
    let no_passphrase = |os_store: Arc<dyn OsSecretStore>| {
        let config = dw_vault::VaultConfig {
            os_store,
            ..Default::default()
        };
        Vault::open(other.path(), dashcore::Network::Regtest, "regtest", config).unwrap()
    };
    let vault = no_passphrase(Arc::clone(&keyring));
    vault.create(None).unwrap();
    assert_eq!(open(&vault, &value), Ok(None), "another vault's");
    assert_eq!(open(&vault, "{}"), Ok(None), "not sealed");
    let value = seal(&vault, "wallet", "row", &8u64).unwrap();
    drop(vault);
    let away = no_passphrase(Arc::new(MemoryOsStore::unavailable()));
    assert!(matches!(
        open(&away, &value),
        Err(VaultError::OsStoreUnavailable(_))
    ));
    drop(away);
    assert_eq!(open(&no_passphrase(keyring), &value), Ok(Some(8)));
}

#[test]
fn shielded_metadata_unlock_migrates_pending_and_kept_rows() {
    use super::shielded_pool::{dispatch_activity, dispatch_activity_key};
    use crate::platform::topup_tests::{PASS, fixture};

    let f = fixture(true);
    let dir = f.session.data_dir();
    let db = &f.session.live().unwrap().appdb;
    let row = private_row();
    let scope = dw_appdb::local_scope(&f.wallet.to_string());
    let name = format!("shielded.history_row.{}", hex::encode(row.id));
    let hash = [0x63; 32];
    let dispatch = dispatch_activity_key(hash);
    let mut legacy = serde_json::json!({
        "kind": row.kind.tag(),
        "direction": 1,
        "amount": row.amount,
        "fee": row.fee,
        "counterparty": hex::encode(PRIVATE_RECIPIENT),
        "memo": hex::encode(PRIVATE_MEMO),
        "block_height": row.block_height,
        "status": 1,
        "created_at_ms": row.created_at_ms,
        "note_cmxs": row.note_cmxs.iter().map(hex::encode).collect::<Vec<_>>(),
        "spent_nullifiers": row.spent_nullifiers.iter().map(hex::encode).collect::<Vec<_>>(),
    });
    db.set_setting_durable(
        dw_appdb::GLOBAL_SCOPE,
        super::shielded_metadata::MIGRATED,
        None,
    )
    .unwrap();
    db.set_setting_durable(&scope, &name, Some(&legacy.to_string()))
        .unwrap();
    legacy = serde_json::json!({
        "amount": row.amount,
        "fee": row.fee,
        "counterparty": PRIVATE_RECIPIENT,
        "memo": PRIVATE_MEMO,
    });
    db.set_setting_durable(&scope, &dispatch, Some(&legacy.to_string()))
        .unwrap();
    db.checkpoint_full().unwrap();
    let before = std::fs::read(dir.join("app.sqlite")).unwrap();
    let needle = hex::encode(PRIVATE_MEMO);
    assert!(
        before
            .windows(needle.len())
            .any(|window| window == needle.as_bytes())
    );

    f.session.vault().lock();
    assert_eq!(read(db, f.session.vault(), f.wallet).unwrap()[0].memo, None);
    assert!(
        f.engine
            .block_on(dispatch_activity(&f.session, f.wallet, vec![hash]))
            .is_empty()
    );
    f.engine
        .block_on(
            f.session
                .vault_op(|v| v.unlock(PASS, dw_vault::UnlockScope::Full)),
        )
        .unwrap();

    assert_no_plaintext(dir);
    assert_eq!(
        read(db, f.session.vault(), f.wallet).unwrap().as_slice(),
        std::slice::from_ref(&row)
    );
    let details = f
        .engine
        .block_on(dispatch_activity(&f.session, f.wallet, vec![hash]));
    assert_eq!(
        details[&hash].counterparty.as_deref(),
        Some(PRIVATE_RECIPIENT)
    );
    assert_eq!(details[&hash].memo.as_deref(), Some(PRIVATE_MEMO));
    assert_eq!(details[&hash].amount, row.amount);
}

/// Issues 2090 and 2098: an unlock another wallet of the install withdrew
/// from Shielded is that wallet's payment, matched by its script, its exact
/// amount (what was withdrawn, or that less Core's 190-duff unlock fee) and
/// that fee in its payload, never before the withdrawal was recorded, and
/// once. One the wallet withdrew itself, one a failed spend named, one of
/// another amount or fee, and a pending one whose spend was never let go
/// are not; the wallet's own pending one settled unexecuted pays nothing.
#[test]
fn kept_withdrawals_name_another_wallets_unlock_once() {
    use std::collections::HashMap;

    use dashcore::{OutPoint, PubkeyHash, ScriptBuf, Txid};

    use super::shielded_kept::{Outcomes, Unlock};
    const DUFFS: u64 = 200_000_000;
    const FEE: u64 = 190;
    const AT: u64 = OUT_AT / 1_000;
    let db = dw_appdb::AppDb::open_in_memory().unwrap();
    let dir = dw_testutil::private_tempdir();
    let vault = super::shielded_metadata::test_vault(dir.path());
    let (a, b, c) = (WalletId([5; 32]), WalletId([6; 32]), WalletId([7; 32]));
    let to = |n: u8| ScriptBuf::new_p2pkh(&PubkeyHash::from_byte_array([n; 20]));
    let withdrawal = |id: u8, n: u8, status: Status| ShieldedActivityEntry {
        id: [id; 32],
        amount: DUFFS * 1_000,
        status,
        counterparty: Some(to(n).to_bytes()),
        ..recorded()[1].clone()
    };
    write(
        &db,
        &vault,
        a,
        &[
            withdrawal(1, 1, Status::Confirmed),
            withdrawal(2, 2, Status::Confirmed),
            withdrawal(4, 4, Status::Failed),
            withdrawal(5, 5, Status::Pending),
            withdrawal(6, 6, Status::Pending),
            withdrawal(9, 9, Status::Confirmed),
            recorded()[0].clone(),
        ],
    )
    .unwrap();
    write(
        &db,
        &vault,
        b,
        &[
            withdrawal(3, 2, Status::Confirmed),
            withdrawal(8, 9, Status::Pending),
        ],
    )
    .unwrap();
    let outcomes = |unexecuted: &[u8]| {
        HashMap::from([
            (
                a.to_string(),
                Outcomes {
                    let_go: HashSet::from([[6; 32]]),
                    ..Outcomes::default()
                },
            ),
            (
                b.to_string(),
                Outcomes {
                    not_executed: unexecuted.iter().map(|&id| [id; 32]).collect(),
                    ..Outcomes::default()
                },
            ),
        ])
    };
    let unlock = |tx: u8, n: u8, value: u64, fee: u64, time: u64| Unlock {
        outpoint: OutPoint::new(Txid::from_byte_array([tx; 32]), 0),
        index: u64::from(tx),
        script: to(n),
        value,
        fee,
        time: Some(time),
    };
    let later = AT + 600;
    let paid = |w: WalletId, unexecuted: &[u8], unlocks: Vec<Unlock>| {
        let kept = sort_kept(kept_withdrawal_rows(&db).unwrap(), w, &outcomes(unexecuted));
        let mut paid: Vec<u8> = (kept.received(unlocks).into_iter())
            .map(|o| o.txid.to_byte_array()[0])
            .collect();
        paid.sort();
        paid
    };
    let one = |w: WalletId, u: Unlock| !paid(w, &[], vec![u]).is_empty();

    assert!(one(b, unlock(1, 1, DUFFS, FEE, later)));
    assert!(one(b, unlock(1, 1, DUFFS - FEE, FEE, later)));
    for off_by in [
        DUFFS + 1,
        DUFFS - 1,
        DUFFS - FEE + 1,
        DUFFS - FEE - 1,
        DUFFS - 2 * FEE,
    ] {
        assert!(!one(b, unlock(1, 1, off_by, FEE, later)), "{off_by}");
    }
    for fee in [0, FEE - 1, FEE + 1, 1_000] {
        assert!(!one(b, unlock(1, 1, DUFFS - FEE, fee, later)), "fee {fee}");
    }
    assert!(!one(b, unlock(1, 1, DUFFS, FEE, AT - 7_201)), "before it");
    assert!(
        one(b, unlock(1, 1, DUFFS, FEE, AT - 7_200)),
        "a block's time"
    );
    assert_eq!(
        paid(
            b,
            &[],
            vec![
                unlock(1, 1, DUFFS, FEE, AT - 86_400),
                unlock(2, 1, DUFFS, FEE, later + 1),
                unlock(3, 1, DUFFS - FEE, FEE, later),
            ]
        ),
        [3],
        "one unlock, the oldest it may pay"
    );
    let signed_again = Unlock {
        index: 1,
        ..unlock(2, 1, DUFFS, FEE, later + 900)
    };
    assert_eq!(
        paid(b, &[], vec![signed_again, unlock(1, 1, DUFFS, FEE, later)]),
        [1, 2],
        "one withdrawal signed again"
    );
    assert!(!one(b, unlock(1, 2, DUFFS, FEE, later)), "its own as well");
    assert!(!one(b, unlock(1, 4, DUFFS, FEE, later)), "a failed spend");
    assert!(!one(b, unlock(1, 5, DUFFS, FEE, later)), "never let go");
    assert!(one(b, unlock(1, 6, DUFFS, FEE, later)), "let go");
    assert!(!one(b, unlock(1, 7, DUFFS, FEE, later)), "no row");
    assert!(!one(a, unlock(1, 1, DUFFS, FEE, later)), "its own");
    assert_eq!(
        paid(
            c,
            &[],
            vec![
                unlock(1, 2, DUFFS, FEE, later),
                unlock(2, 2, DUFFS, FEE, later),
                unlock(3, 2, DUFFS, FEE, later),
            ]
        ),
        [1, 2],
        "two withdrawals, two unlocks"
    );
    assert!(
        !one(b, unlock(1, 9, DUFFS, FEE, later)),
        "its own may pay it"
    );
    assert_eq!(
        paid(b, &[8], vec![unlock(1, 9, DUFFS, FEE, later)]),
        [1],
        "its own settled unexecuted"
    );
}

/// What the journal says of a wallet's spends: one whose start mark stands
/// was not let go, whatever its artifact; one settled unexecuted never was.
#[test]
fn outcomes_let_go_only_a_spend_with_no_start_mark() {
    use dw_appdb::dispatch::{ArtifactOrigin, ArtifactStatus, ShieldedArtifact};

    use super::shielded_kept::Outcomes;
    let artifact = |id: u8, status: ArtifactStatus| ShieldedArtifact {
        source_account: 0,
        activity: [id; 32],
        origin: ArtifactOrigin::Dispatched,
        st_hash: Some([id + 50; 32]),
        kind: None,
        anchor: None,
        identity_id: None,
        status,
        disposition: None,
        acked: false,
        at: 0,
        selected: Vec::new(),
        published: Vec::new(),
    };
    let outcomes = Outcomes::of(
        &[
            artifact(1, ArtifactStatus::Registered),
            artifact(2, ArtifactStatus::Registered),
            artifact(3, ArtifactStatus::NotExecuted),
            artifact(4, ArtifactStatus::Executed),
        ],
        &HashSet::from([[52; 32]]),
    );
    assert_eq!(outcomes.let_go, HashSet::from([[1; 32], [4; 32]]));
    assert_eq!(outcomes.not_executed, HashSet::from([[3; 32]]));
}

/// A send to the wallet's own address (one the keys know, or one whose
/// outputs are all the wallet's notes) is a self-transfer: only its fee
/// left the balance. A send with an output the wallet does not hold is a
/// payment out.
#[test]
fn a_send_to_the_wallets_own_address_is_a_self_transfer() {
    let notes = notes();
    let own = HashSet::from([[7; 43]]);
    let sent = |to: u8, cmxs: Vec<[u8; 32]>| ShieldedActivityEntry {
        counterparty: Some(vec![to; 43]),
        note_cmxs: cmxs,
        ..recorded()[0].clone()
    };
    let mut rows = vec![
        sent(7, vec![[2; 32], [0x55; 32]]),
        sent(8, vec![[2; 32], [3; 32]]),
        sent(8, vec![[3; 32], [0x55; 32]]),
        sent(8, Vec::new()),
        recorded()[1].clone(),
    ];
    mark_sends_to_self(&mut rows, &own, Some(&notes));
    let directions: Vec<_> = rows.iter().map(|r| r.direction).collect();
    assert_eq!(
        directions,
        [
            Direction::SelfTransfer,
            Direction::SelfTransfer,
            Direction::Out,
            Direction::Out,
            Direction::Out,
        ]
    );
    let scan = |cmxs| ShieldedActivityEntry {
        created_at_ms: 0,
        ..sent(7, cmxs)
    };
    let mut merged = vec![
        scan(vec![[2; 32], [3; 32]]),
        scan(vec![[2; 32], [0x55; 32]]),
    ];
    mark_sends_to_self(&mut merged, &own, Some(&notes));
    assert_eq!(merged[0].direction, Direction::SelfTransfer);
    assert_eq!(merged[1].direction, Direction::Out);
    let mut unread = vec![sent(8, vec![[2; 32], [3; 32]])];
    mark_sends_to_self(&mut unread, &HashSet::new(), None);
    assert_eq!(unread[0].direction, Direction::Out);
}
