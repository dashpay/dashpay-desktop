//! An asset unlock paying the wallet: the Core side of every move out of
//! Platform (Shielded or the Platform addresses to the Dash wallet, an
//! identity's withdrawal). Platform signs it and Core relays it; it has no
//! inputs, so no InstantSend lock settles it and it reads unconfirmed until
//! a block mines it (#1967). Abandon is never offered while a block may
//! still mine it, across a restart too; once mined, its row confirms and the
//! history change is announced to every open view.

use dashcore::blockdata::transaction::special_transaction::asset_unlock::qualified_asset_unlock::AssetUnlockPayload;
use dashcore::blockdata::transaction::special_transaction::asset_unlock::request_info::AssetUnlockRequestInfo;
use dashcore::blockdata::transaction::special_transaction::asset_unlock::unqualified_asset_unlock::AssetUnlockBasePayload;
use dashcore::blockdata::transaction::special_transaction::{TransactionPayload, TransactionType};
use dashcore::bls_sig_utils::BLSSignature;
use dashcore::{QuorumHash, ScriptBuf, TxOut};

use super::*;

const UNLOCKED: u64 = 349_999_810;
/// Core's fee an unlock of the engine's Shielded withdrawal carries: its
/// fixed size at 1 duff a byte.
const CORE_FEE: u32 = 190;
/// The request height Platform signed the unlock at.
const REQUESTED: u32 = BIRTH + 5;

fn asset_unlock(to: &Address) -> Transaction {
    signed_unlock(to, 1, REQUESTED, 0)
}

/// An unlock of payload `version`, signed for `request_height` (`sig`: the
/// quorum's signature, which differs between signings).
fn signed_unlock(to: &Address, version: u8, request_height: u32, sig: u8) -> Transaction {
    Transaction {
        version: 3,
        lock_time: 0,
        input: Vec::new(),
        output: vec![TxOut {
            value: UNLOCKED,
            script_pubkey: to.script_pubkey(),
        }],
        special_transaction_payload: Some(TransactionPayload::AssetUnlockPayloadType(
            AssetUnlockPayload {
                base: AssetUnlockBasePayload {
                    version,
                    index: 42,
                    fee: CORE_FEE,
                },
                request_info: AssetUnlockRequestInfo {
                    request_height,
                    quorum_hash: QuorumHash::all_zeros(),
                },
                quorum_sig: BLSSignature::from([sig; 96]),
            },
        )),
    }
}

/// A transaction of someone else's, to carry a block that moves the tip.
fn unrelated(n: u8) -> Transaction {
    Transaction {
        version: 2,
        lock_time: 0,
        input: vec![TxIn {
            previous_output: OutPoint::new(Txid::from_byte_array([n; 32]), 0),
            ..Default::default()
        }],
        output: vec![TxOut {
            value: 1_000,
            script_pubkey: ScriptBuf::new(),
        }],
        special_transaction_payload: None,
    }
}

fn status_of(engine: &Engine, session: &Arc<NetworkSession>, id: WalletId) -> TxStatusKind {
    let rows = rows(engine, session, id);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].3, UNLOCKED as i64);
    rows[0].1
}

fn can_abandon(engine: &Engine, session: &Arc<NetworkSession>, id: WalletId, txid: Txid) -> bool {
    engine
        .block_on(session.tx_detail_extras(id, txid))
        .unwrap()
        .can_abandon
}

/// Relayed, it reads unconfirmed and Abandon is not offered, before and
/// after a restart. Mined, it reads confirmed: the history change names it,
/// and a restart keeps it confirmed with no Abandon.
#[test]
fn an_asset_unlock_offers_no_abandon_while_it_waits_and_confirms_with_its_block() {
    let (_dir, engine, session, id, recorder) = engine_wallet_recorded();
    let to = receive_address(&engine, &session, id);
    let tx = asset_unlock(&to);
    let txid = tx.txid();

    mempool(&engine, &session, id, &tx);
    assert_eq!(status_of(&engine, &session, id), TxStatusKind::Unconfirmed);
    assert!(
        !can_abandon(&engine, &session, id, txid),
        "Abandon offered on an asset unlock a block may still mine"
    );

    let session = reopen(&engine, session);
    assert_eq!(status_of(&engine, &session, id), TxStatusKind::Unconfirmed);
    assert!(!can_abandon(&engine, &session, id, txid), "after a restart");

    let from = recorder.len();
    mined(&engine, &session, id, REQUESTED + 1, vec![tx]);
    assert_ne!(status_of(&engine, &session, id), TxStatusKind::Unconfirmed);
    assert!(!can_abandon(&engine, &session, id, txid));
    assert!(
        recorder.wait_for(from, |e| matches!(
            e,
            crate::EngineEvent::HistoryChanged { wallet_id, txids, .. }
                if *wallet_id == id && (txids.is_empty() || txids.contains(&txid))
        )),
        "the block's history change names the unlock"
    );

    let session = reopen(&engine, session);
    assert_ne!(status_of(&engine, &session, id), TxStatusKind::Unconfirmed);
    assert!(
        !can_abandon(&engine, &session, id, txid),
        "mined, after a restart"
    );
}

/// Past its expiry window no block can mine a version 1 unlock (Platform
/// signs the withdrawal again, under another txid): Abandon is offered for
/// it as for any payment.
#[test]
fn an_asset_unlock_past_its_expiry_window_offers_abandon() {
    let (_dir, engine, session, id) = engine_wallet();
    let to = receive_address(&engine, &session, id);
    let tx = asset_unlock(&to);
    let txid = tx.txid();
    mempool(&engine, &session, id, &tx);

    // The last block that may mine it.
    mined(&engine, &session, id, REQUESTED + 47, vec![unrelated(1)]);
    assert!(!can_abandon(&engine, &session, id, txid));
    mined(&engine, &session, id, REQUESTED + 48, vec![unrelated(2)]);
    assert_eq!(status_of(&engine, &session, id), TxStatusKind::Unconfirmed);
    assert!(can_abandon(&engine, &session, id, txid));
}

/// A version 2 unlock keeps its txid when Platform signs the withdrawal
/// again after its request expires: past the window it may still mine, so
/// Abandon stays refused, and the instance signed again confirms its row.
#[test]
fn a_stable_txid_asset_unlock_offers_no_abandon_past_its_expiry_window() {
    let (_dir, engine, session, id) = engine_wallet();
    let to = receive_address(&engine, &session, id);
    let version = AssetUnlockPayload::STABLE_TXID_VERSION;
    let tx = signed_unlock(&to, version, REQUESTED, 0);
    let txid = tx.txid();
    mempool(&engine, &session, id, &tx);

    mined(&engine, &session, id, REQUESTED + 48, vec![unrelated(1)]);
    assert_eq!(status_of(&engine, &session, id), TxStatusKind::Unconfirmed);
    assert!(
        !can_abandon(&engine, &session, id, txid),
        "Abandon offered on a stable-txid unlock past its first request's window"
    );

    // Platform signs it again for a later request: the same txid, another
    // instance, which the wallet keeps only the first of.
    let resigned = signed_unlock(&to, version, REQUESTED + 50, 7);
    assert_eq!(resigned.txid(), txid, "signed again under the same txid");
    assert_ne!(resigned.instance_hash(), tx.instance_hash());
    relay(&engine, &session, id, &resigned);
    mined(&engine, &session, id, REQUESTED + 49, vec![unrelated(2)]);
    assert_eq!(status_of(&engine, &session, id), TxStatusKind::Unconfirmed);
    assert!(!can_abandon(&engine, &session, id, txid), "signed again");

    let session = reopen(&engine, session);
    assert_eq!(status_of(&engine, &session, id), TxStatusKind::Unconfirmed);
    assert!(!can_abandon(&engine, &session, id, txid), "after a reopen");

    mined(&engine, &session, id, REQUESTED + 52, vec![resigned]);
    assert_ne!(status_of(&engine, &session, id), TxStatusKind::Unconfirmed);
    assert!(!can_abandon(&engine, &session, id, txid));
}

/// An unlock whose payload the decoder keeps as raw bytes (a layout this
/// build doesn't know) is still an unlock by its type: its request height is
/// unknown, so Abandon stays refused, across a reopen too.
#[test]
fn an_asset_unlock_whose_payload_stays_raw_offers_no_abandon_across_a_reopen() {
    use dashcore::consensus::encode::serialize;
    let (_dir, engine, session, id) = engine_wallet();
    let to = receive_address(&engine, &session, id);
    let mut tx = asset_unlock(&to);
    let mut bytes = serialize(tx.special_transaction_payload.as_ref().unwrap());
    bytes.push(0);
    tx.special_transaction_payload = Some(TransactionPayload::RawPayloadType(
        TransactionType::AssetUnlock.to_u16(),
        bytes,
    ));
    assert_eq!(tx.tx_type(), TransactionType::AssetUnlock);
    let txid = tx.txid();
    mempool(&engine, &session, id, &tx);

    mined(&engine, &session, id, REQUESTED + 48, vec![unrelated(1)]);
    assert_eq!(status_of(&engine, &session, id), TxStatusKind::Unconfirmed);
    assert!(
        !can_abandon(&engine, &session, id, txid),
        "Abandon offered on an unlock of unknown request height"
    );

    let session = reopen(&engine, session);
    assert_eq!(status_of(&engine, &session, id), TxStatusKind::Unconfirmed);
    assert!(!can_abandon(&engine, &session, id, txid), "after a reopen");
}

/// Offered past its window, an Abandon is held before the lock that applies
/// it while a rollback brings the tip back inside the window: the abandon
/// checks again under that lock and refuses.
#[test]
fn an_abandon_refuses_an_unlock_a_rollback_made_minable_since_the_offer() {
    use platform_wallet::key_wallet_manager::WalletInterface;
    let (_dir, engine, session, id) = engine_wallet();
    let to = receive_address(&engine, &session, id);
    let tx = asset_unlock(&to);
    let txid = tx.txid();
    mempool(&engine, &session, id, &tx);
    mined(&engine, &session, id, REQUESTED + 48, vec![unrelated(1)]);
    assert!(can_abandon(&engine, &session, id, txid), "past its window");
    super::own_spend_disk_tests::start_offline_spv(&engine, &session);

    let pause = Arc::new(crate::coins::TestPause::default());
    *session.hub.pause_abandon.lock().unwrap() = Some(Arc::clone(&pause));
    let abandoning = {
        let s = Arc::clone(&session);
        session
            .rt
            .spawn(async move { s.abandon_transaction(id, txid).await })
    };
    assert!(
        pause.wait_reached(std::time::Duration::from_secs(60)),
        "the abandon reached its lock"
    );
    deliver(&engine, &session, id, |wm| {
        Box::pin(async move {
            wm.truncate_above(REQUESTED + 40).unwrap();
        })
    });
    pause.release.notify_one();
    let outcome = engine.block_on(abandoning).unwrap();
    assert!(
        matches!(
            outcome,
            Err(crate::EngineError::TxActionRefused(
                crate::tx_actions::TxActionRefusal::InMempool
            ))
        ),
        "{outcome:?}"
    );
    assert_eq!(status_of(&engine, &session, id), TxStatusKind::Unconfirmed);
}

/// What a withdrawal took for [`UNLOCKED`]: Core's 190-duff unlock fee on
/// top.
const WITHDRAWN: u64 = UNLOCKED + CORE_FEE as u64;

/// The second wallet of the install, from its own recovery phrase.
fn other_wallet(engine: &Engine, session: &Arc<NetworkSession>) -> WalletId {
    const OTHER: &[u8] =
        b"legal winner thank year wave sausage worth useful legal winner thank yellow";
    engine
        .block_on(session.import_wallet(
            zeroize::Zeroizing::new(OTHER.to_vec()),
            zeroize::Zeroizing::new(Vec::new()),
            crate::ImportOptions {
                birth_height: Some(BIRTH),
                ..Default::default()
            },
        ))
        .unwrap()
}

/// `wallet`'s Shielded spend of `duffs` to `to`, as the engine keeps it.
pub(super) fn kept_withdrawal(
    session: &NetworkSession,
    wallet: WalletId,
    id: u8,
    to: &Address,
    duffs: u64,
    status: platform_wallet::wallet::shielded::ShieldedActivityStatus,
) {
    use platform_wallet::wallet::shielded::{
        ShieldedActivityEntry, ShieldedActivityKind, ShieldedDirection,
    };
    let row = ShieldedActivityEntry {
        id: [id; 32],
        kind: ShieldedActivityKind::Withdrawal,
        direction: ShieldedDirection::Out,
        amount: duffs * 1_000,
        fee: Some(1_900_000),
        counterparty: Some(to.script_pubkey().to_bytes()),
        memo: None,
        block_height: None,
        status,
        created_at_ms: 1_796_400_000_000,
        min_note_position: None,
        note_cmxs: Vec::new(),
        spent_nullifiers: vec![[id; 32]],
    };
    let appdb = &session.live().unwrap().appdb;
    crate::platform::shielded_kept::write(appdb, session.vault(), wallet, &[row]).unwrap();
}

/// The type and category of the wallet's one history row, its amount
/// checked.
fn kind_of(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
) -> (crate::history::TxType, crate::history::TxCategory) {
    let page = engine
        .block_on(session.history_page(
            id,
            HistoryQuery {
                filter: HistoryFilter::default(),
                sort: HistorySort::NewestFirst,
                cursor: None,
                limit: 100,
            },
        ))
        .unwrap();
    assert_eq!(page.records.len(), 1, "{:?}", page.records);
    assert_eq!(page.records[0].amount, UNLOCKED as i64);
    (page.records[0].tx_type, page.records[0].category)
}

/// The journal's artifact of `wallet`'s spend `id`: the hook let it go.
fn let_go(engine: &Engine, session: &Arc<NetworkSession>, wallet: WalletId, id: u8) {
    use dw_appdb::dispatch::{ArtifactKind, ArtifactOrigin, NewShieldedArtifact};
    let recorded = engine
        .block_on(session.leases.record_shielded_artifact(
            wallet,
            NewShieldedArtifact {
                source_account: 0,
                activity: [id; 32],
                origin: ArtifactOrigin::Dispatched,
                st_hash: Some([id; 32]),
                kind: Some(ArtifactKind::Withdraw),
                anchor: Some([7; 32]),
                identity_id: None,
                selected: vec![[id; 32]],
                published: vec![[id; 32]],
            },
        ))
        .unwrap();
    assert!(recorded);
}

/// Issue 2090: Shielded → Core from another wallet of this install to this
/// wallet's address is a payment received here, in the list, the
/// transaction's details and its notice, not an internal transfer. A read
/// of the kept rows that fails leaves it as it was, and the history reads.
#[test]
fn an_unshield_from_another_wallet_of_the_install_reads_as_received() {
    use crate::history::{TxCategory, TxType};
    use platform_wallet::wallet::shielded::ShieldedActivityStatus as Status;
    let (_dir, engine, session, id) = engine_wallet();
    let sender = other_wallet(&engine, &session);
    let to = receive_address(&engine, &session, id);
    kept_withdrawal(&session, sender, 1, &to, WITHDRAWN, Status::Confirmed);
    let tx = asset_unlock(&to);
    mempool(&engine, &session, id, &tx);

    let path = session.data_dir().join(dw_appdb::APP_DB_FILE);
    dw_appdb::fault::arm(
        &path,
        "local_settings.read_shielded.history_row.",
        dw_appdb::fault::Stage::Before,
    );
    let unread = kind_of(&engine, &session, id);
    dw_appdb::fault::disarm(&path);
    assert_eq!(
        unread,
        (TxType::PlatformTransfer, TxCategory::Platform),
        "unread"
    );

    assert_eq!(
        kind_of(&engine, &session, id),
        (TxType::RecvWithAddress, TxCategory::Received)
    );
    let detail = engine
        .block_on(session.tx_detail(id, tx.txid().to_string()))
        .unwrap();
    assert!(
        (detail.records.iter()).all(|r| r.tx_type == TxType::RecvWithAddress),
        "{:?}",
        detail.records
    );
    let notices = engine
        .block_on(session.tx_notices(id, vec![tx.txid()]))
        .unwrap();
    assert!(
        !notices.is_empty() && notices.iter().all(|n| n.tx_type == TxType::RecvWithAddress),
        "{notices:?}"
    );
}

/// Another wallet's pending withdrawal counts only once its spend was let
/// go: a row kept for a spend the hook never sent, or one the journal
/// settled unexecuted, pays nothing.
#[test]
fn a_pending_unshield_from_another_wallet_reads_as_received_once_sent() {
    use crate::history::{TxCategory, TxType};
    use platform_wallet::wallet::shielded::ShieldedActivityStatus as Status;
    let (_dir, engine, session, id) = engine_wallet();
    let sender = other_wallet(&engine, &session);
    let to = receive_address(&engine, &session, id);
    kept_withdrawal(&session, sender, 1, &to, WITHDRAWN, Status::Pending);
    mempool(&engine, &session, id, &asset_unlock(&to));
    assert_eq!(
        kind_of(&engine, &session, id),
        (TxType::PlatformTransfer, TxCategory::Platform),
        "never let go"
    );

    let_go(&engine, &session, sender, 1);
    let settled = engine
        .block_on(session.leases.settle_shielded_artifact(
            sender,
            [1; 32],
            dw_appdb::dispatch::ArtifactStatus::NotExecuted,
            Some(("not_executed", Some("refused"))),
            false,
        ))
        .unwrap();
    assert!(matches!(
        settled,
        dw_appdb::dispatch::ArtifactSettled::Settled
    ));
    assert_eq!(
        kind_of(&engine, &session, id),
        (TxType::PlatformTransfer, TxCategory::Platform),
        "settled unexecuted"
    );

    kept_withdrawal(&session, sender, 2, &to, WITHDRAWN, Status::Pending);
    let_go(&engine, &session, sender, 2);
    assert_eq!(
        kind_of(&engine, &session, id),
        (TxType::RecvWithAddress, TxCategory::Received)
    );
}

/// An unlock no wallet here recorded reads as before; so does one to an
/// address another wallet of the install withdrew another amount to (this
/// wallet's own move to the address it gave out, Core's fee off by one
/// duff too), and the wallet's own Shielded → Core move, even when another
/// wallet withdrew the same.
#[test]
fn an_own_unshield_stays_an_internal_transfer() {
    use crate::history::{TxCategory, TxType};
    use platform_wallet::wallet::shielded::ShieldedActivityStatus as Status;
    let internal = (TxType::PlatformTransfer, TxCategory::Platform);
    let (_dir, engine, session, id) = engine_wallet();
    let other = other_wallet(&engine, &session);
    let to = receive_address(&engine, &session, id);
    mempool(&engine, &session, id, &asset_unlock(&to));
    assert_eq!(kind_of(&engine, &session, id), internal, "no record");

    kept_withdrawal(&session, other, 2, &to, WITHDRAWN * 2, Status::Confirmed);
    kept_withdrawal(&session, other, 3, &to, WITHDRAWN + 1, Status::Confirmed);
    kept_withdrawal(&session, other, 5, &to, WITHDRAWN - 1, Status::Confirmed);
    assert_eq!(
        kind_of(&engine, &session, id),
        internal,
        "another wallet's other amount"
    );
    kept_withdrawal(&session, other, 6, &to, WITHDRAWN, Status::Confirmed);
    kept_withdrawal(&session, id, 4, &to, WITHDRAWN, Status::Pending);
    assert_eq!(kind_of(&engine, &session, id), internal, "its own as well");
}

/// An unlock of [`UNLOCKED`] to `to` of withdrawal `index` whose payload
/// names Core's fee `fee`.
fn unlock_paying(to: &Address, index: u8, fee: u32) -> Transaction {
    let mut tx = signed_unlock(to, 1, REQUESTED, index);
    if let Some(TransactionPayload::AssetUnlockPayloadType(p)) = &mut tx.special_transaction_payload
    {
        p.base.index = u64::from(index);
        p.base.fee = fee;
    }
    tx
}

/// The type of each of the wallet's history rows, by txid.
fn kinds(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
) -> std::collections::HashMap<Txid, crate::history::TxType> {
    let page = engine
        .block_on(session.history_page(
            id,
            HistoryQuery {
                filter: HistoryFilter::default(),
                sort: HistorySort::NewestFirst,
                cursor: None,
                limit: 100,
            },
        ))
        .unwrap();
    (page.records.into_iter())
        .map(|r| (r.txid.parse().unwrap(), r.tx_type))
        .collect()
}

/// Issue 2098: a kept withdrawal pays at most one unlock, never one older
/// than the withdrawal. The wallet's own move to the address it gave out,
/// mined before another wallet of the install withdrew the same amount to
/// it, stays an internal transfer, and of two later unlocks the one
/// withdrawal could pay, one reads as received.
#[test]
fn a_kept_withdrawal_pays_one_unlock_and_none_before_it() {
    use crate::history::TxType;
    use platform_wallet::wallet::shielded::ShieldedActivityStatus as Status;
    let (_dir, engine, session, id) = engine_wallet();
    let sender = other_wallet(&engine, &session);
    let to = receive_address(&engine, &session, id);
    let own = unlock_paying(&to, 1, CORE_FEE);
    mined(&engine, &session, id, REQUESTED + 1, vec![own.clone()]);
    kept_withdrawal(&session, sender, 1, &to, WITHDRAWN, Status::Confirmed);
    mempool(&engine, &session, id, &unlock_paying(&to, 2, CORE_FEE));
    mempool(&engine, &session, id, &unlock_paying(&to, 3, CORE_FEE));

    let kinds = kinds(&engine, &session, id);
    assert_eq!(kinds.len(), 3, "{kinds:?}");
    assert_eq!(kinds[&own.txid()], TxType::PlatformTransfer, "the own move");
    let received = (kinds.values())
        .filter(|t| **t == TxType::RecvWithAddress)
        .count();
    assert_eq!(received, 1, "{kinds:?}");
}

/// Issue 2098: the wallet's own "Move to Dash wallet", recorded paying the
/// address another wallet of the install withdrew the same amount to, keeps
/// an unlock either could have paid an internal transfer.
#[test]
fn an_own_move_to_the_dash_wallet_is_never_a_receipt() {
    use crate::history::{TxCategory, TxType};
    use platform_wallet::wallet::shielded::ShieldedActivityStatus as Status;
    let (_dir, engine, session, id) = engine_wallet();
    let sender = other_wallet(&engine, &session);
    let to = receive_address(&engine, &session, id);
    kept_withdrawal(&session, sender, 1, &to, WITHDRAWN, Status::Confirmed);
    let record = serde_json::json!({
        "id": "own-move",
        "kind": "to_core",
        "inputs": [],
        "credits": WITHDRAWN * 1_000,
        "fee_credits": 0,
        "expected_duffs": UNLOCKED,
        "to": to.to_string(),
        "at": crate::events::unix_now(),
        "state": "done",
        "signed": true,
        "answered": true,
    });
    let appdb = &session.live().unwrap().appdb;
    appdb
        .set_setting_durable(
            &dw_appdb::local_scope(&id.to_string()),
            "platform_address/move/own-move",
            Some(&record.to_string()),
        )
        .unwrap();
    mempool(&engine, &session, id, &asset_unlock(&to));
    assert_eq!(
        kind_of(&engine, &session, id),
        (TxType::PlatformTransfer, TxCategory::Platform)
    );
}

/// Issue 2098: an unlock whose payload's Core fee is not the withdrawal's
/// is not its payout, whatever it pays.
#[test]
fn an_unlock_whose_fee_contradicts_the_withdrawal_is_not_a_receipt() {
    use crate::history::TxType;
    use platform_wallet::wallet::shielded::ShieldedActivityStatus as Status;
    let (_dir, engine, session, id) = engine_wallet();
    let sender = other_wallet(&engine, &session);
    let to = receive_address(&engine, &session, id);
    kept_withdrawal(&session, sender, 1, &to, WITHDRAWN, Status::Confirmed);
    let other_fee = unlock_paying(&to, 1, 1_000);
    mempool(&engine, &session, id, &other_fee);
    assert_eq!(
        kinds(&engine, &session, id)[&other_fee.txid()],
        TxType::PlatformTransfer
    );

    let paid = unlock_paying(&to, 2, CORE_FEE);
    mempool(&engine, &session, id, &paid);
    let kinds = kinds(&engine, &session, id);
    assert_eq!(kinds[&other_fee.txid()], TxType::PlatformTransfer);
    assert_eq!(kinds[&paid.txid()], TxType::RecvWithAddress);
}

/// `wallet`'s start mark of its spend `id`: the hook has not let it go.
fn start_mark(session: &NetworkSession, wallet: WalletId, id: u8, set: bool) {
    let appdb = &session.live().unwrap().appdb;
    appdb
        .set_setting_durable(
            &dw_appdb::local_scope(&wallet.to_string()),
            &format!("shielded_dispatch_started/{}", hex::encode([id; 32])),
            set.then_some("1"),
        )
        .unwrap();
}

/// Issue 2098: another wallet's pending withdrawal whose artifact stands
/// with its start mark was never let go: it pays nothing until the mark
/// goes.
#[test]
fn an_unshield_the_hook_never_let_go_is_not_a_receipt() {
    use crate::history::{TxCategory, TxType};
    use platform_wallet::wallet::shielded::ShieldedActivityStatus as Status;
    let (_dir, engine, session, id) = engine_wallet();
    let sender = other_wallet(&engine, &session);
    let to = receive_address(&engine, &session, id);
    kept_withdrawal(&session, sender, 1, &to, WITHDRAWN, Status::Pending);
    start_mark(&session, sender, 1, true);
    let_go(&engine, &session, sender, 1);
    mempool(&engine, &session, id, &asset_unlock(&to));
    assert_eq!(
        kind_of(&engine, &session, id),
        (TxType::PlatformTransfer, TxCategory::Platform),
        "start mark stands"
    );

    start_mark(&session, sender, 1, false);
    assert_eq!(
        kind_of(&engine, &session, id),
        (TxType::RecvWithAddress, TxCategory::Received)
    );
}

/// Issue 2098: the wallet's own pending withdrawal the journal settled
/// unexecuted pays nothing, so it does not hide another wallet's payment
/// as an internal transfer; while its outcome is open, it still may.
#[test]
fn an_own_unshield_settled_unexecuted_does_not_hide_a_receipt() {
    use crate::history::{TxCategory, TxType};
    use platform_wallet::wallet::shielded::ShieldedActivityStatus as Status;
    let (_dir, engine, session, id) = engine_wallet();
    let sender = other_wallet(&engine, &session);
    let to = receive_address(&engine, &session, id);
    kept_withdrawal(&session, sender, 1, &to, WITHDRAWN, Status::Confirmed);
    kept_withdrawal(&session, id, 4, &to, WITHDRAWN, Status::Pending);
    let_go(&engine, &session, id, 4);
    mempool(&engine, &session, id, &asset_unlock(&to));
    assert_eq!(
        kind_of(&engine, &session, id),
        (TxType::PlatformTransfer, TxCategory::Platform),
        "its own may still pay it"
    );

    let settled = engine
        .block_on(session.leases.settle_shielded_artifact(
            id,
            [4; 32],
            dw_appdb::dispatch::ArtifactStatus::NotExecuted,
            Some(("not_executed", Some("refused"))),
            false,
        ))
        .unwrap();
    assert!(matches!(
        settled,
        dw_appdb::dispatch::ArtifactSettled::Settled
    ));
    assert_eq!(
        kind_of(&engine, &session, id),
        (TxType::RecvWithAddress, TxCategory::Received)
    );
}
