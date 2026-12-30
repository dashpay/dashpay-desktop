//! #1218: a coin stored unspent that a block already beat. key-wallet names
//! such a coin in a batch's credit verdicts (`ObservedSpent`: a block spent
//! it before it was seen; `Doomed`: a block spent an input of its
//! transaction). The store used to only leave it out of the batch's new
//! coins, so a row an earlier credit or an older build wrote stayed unspent
//! and loaded as spendable at every start. Both verdicts now store it
//! spent; `Uncredited`, which names no evidence, writes no row.

use std::collections::BTreeSet;
use std::sync::Arc;

use dashcore::OutPoint;
use platform_wallet::changeset::changeset::UtxoCreditVerdict;
use platform_wallet::changeset::{
    CoreChangeSet, PlatformWalletChangeSet, PlatformWalletPersistence,
};

use super::own_spend_disk_tests::{
    COIN, FUNDED_AT, assert_holds, fresh_address, funding, spendable, store_raw,
};
use super::{engine_wallet, reopen};
use crate::session::NetworkSession;
use crate::{Engine, WalletId};

/// A wallet and one coin of [`COIN`] it does not hold yet.
fn wallet_and_coin() -> (
    tempfile::TempDir,
    Engine,
    Arc<NetworkSession>,
    WalletId,
    key_wallet::Utxo,
) {
    let (dir, engine, session, id) = engine_wallet();
    let to = fresh_address(&engine, &session, id);
    let paid = funding(9, std::slice::from_ref(&to), COIN);
    let x = key_wallet::Utxo::new(
        OutPoint::new(paid.txid(), 0),
        paid.output[0].clone(),
        to,
        FUNDED_AT,
        false,
    );
    (dir, engine, session, id, x)
}

/// Hands the engine's store `core`, as platform-wallet does.
fn store(session: &NetworkSession, id: WalletId, core: CoreChangeSet) {
    let store = Arc::clone(&session.live().unwrap().store);
    let changeset = PlatformWalletChangeSet {
        core: Some(core),
        ..Default::default()
    };
    store.store(id.0, changeset).unwrap();
}

/// A batch carrying `x` as a new coin with `verdict`, as the bridge
/// projects a record whose output key-wallet did not credit.
fn verdict(
    session: &NetworkSession,
    id: WalletId,
    x: &key_wallet::Utxo,
    verdict: UtxoCreditVerdict,
) {
    store(
        session,
        id,
        CoreChangeSet {
            new_utxos: vec![x.clone()],
            utxo_credit_verdicts: [(x.outpoint, verdict)].into(),
            ..Default::default()
        },
    );
}

/// A batch crediting `x`.
fn credit(session: &NetworkSession, id: WalletId, x: &key_wallet::Utxo) {
    store(
        session,
        id,
        CoreChangeSet {
            new_utxos: vec![x.clone()],
            ..Default::default()
        },
    );
}

/// The coins the store loads unspent.
fn stored(session: &NetworkSession, id: WalletId) -> BTreeSet<OutPoint> {
    let store = Arc::clone(&session.live().unwrap().store);
    (store.load().unwrap().wallets[&id.0].wallet_info.accounts)
        .all_funding_accounts()
        .into_iter()
        .flat_map(|a| a.utxos.keys().copied().collect::<Vec<_>>())
        .collect()
}

/// `x` is not loaded, held, counted or offered.
fn assert_beaten(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    x: &key_wallet::Utxo,
    state: &str,
) {
    assert!(
        !stored(session, id).contains(&x.outpoint),
        "{state}: stored unspent"
    );
    let b = assert_holds(engine, session, id, &BTreeSet::new(), state);
    assert_eq!(b.total, 0, "{state}: counted");
    assert!(
        !spendable(engine, session, id, x.outpoint),
        "{state}: offered"
    );
}

/// The bare persister holds `x` unspent, as an earlier credit or an older
/// build wrote it; then a batch names it with `beat`.
fn stored_then_beaten(beat: UtxoCreditVerdict) {
    let (_dir, engine, session, id, x) = wallet_and_coin();
    store_raw(
        &session,
        id,
        CoreChangeSet {
            new_utxos: vec![x.clone()],
            ..Default::default()
        },
    );
    let session = reopen(&engine, session);
    assert_holds(
        &engine,
        &session,
        id,
        &BTreeSet::from([x.outpoint]),
        "stored unspent",
    );
    verdict(&session, id, &x, beat);
    assert!(
        !stored(&session, id).contains(&x.outpoint),
        "{beat:?}: stored unspent"
    );
    let session = reopen(&engine, session);
    assert_beaten(&engine, &session, id, &x, &format!("{beat:?}, a restart"));
    let session = reopen(&engine, session);
    assert_beaten(
        &engine,
        &session,
        id,
        &x,
        &format!("{beat:?}, another restart"),
    );
}

#[test]
fn a_stored_unspent_coin_a_doomed_verdict_names_is_not_loaded_after_a_restart() {
    stored_then_beaten(UtxoCreditVerdict::Doomed);
}

#[test]
fn a_stored_unspent_coin_an_observed_spend_names_is_not_loaded_after_a_restart() {
    stored_then_beaten(UtxoCreditVerdict::ObservedSpent {
        height: FUNDED_AT + 1,
    });
}

/// The two orders against a credit of the same coin: the later word wins.
/// A credit after the verdict (a reorg undid the beating block, and the
/// scan credits the coin again) stores it unspent; a verdict after the
/// credit stores it spent.
#[test]
fn a_verdict_and_a_credit_of_the_same_coin_end_as_the_later_one_says() {
    for beat in [
        UtxoCreditVerdict::Doomed,
        UtxoCreditVerdict::ObservedSpent {
            height: FUNDED_AT + 1,
        },
    ] {
        let (_dir, engine, session, id, x) = wallet_and_coin();
        verdict(&session, id, &x, beat);
        credit(&session, id, &x);
        let session = reopen(&engine, session);
        let b = assert_holds(
            &engine,
            &session,
            id,
            &BTreeSet::from([x.outpoint]),
            &format!("{beat:?} then a credit"),
        );
        assert_eq!(b.total, COIN, "{beat:?} then a credit");

        credit(&session, id, &x);
        verdict(&session, id, &x, beat);
        let session = reopen(&engine, session);
        assert_beaten(
            &engine,
            &session,
            id,
            &x,
            &format!("{beat:?}: a credit then it"),
        );
    }
}

/// A reorg between the verdict and the restart takes the beating block's
/// stored block spends above the fork, and nothing credits the coin again:
/// it stays spent, held rather than freed.
#[test]
fn a_reorg_after_the_verdict_keeps_the_coin_spent_across_a_restart() {
    let (_dir, engine, session, id, x) = wallet_and_coin();
    credit(&session, id, &x);
    verdict(
        &session,
        id,
        &x,
        UtxoCreditVerdict::ObservedSpent {
            height: FUNDED_AT + 1,
        },
    );
    super::deliver(&engine, &session, id, move |wm| {
        Box::pin(async move {
            use platform_wallet::key_wallet_manager::WalletInterface;
            wm.truncate_above(FUNDED_AT).unwrap();
        })
    });
    let session = reopen(&engine, session);
    assert_beaten(&engine, &session, id, &x, "a reorg, then a restart");
}

/// `Uncredited` names no evidence: a coin stored unspent stays so, and one
/// with no row gets none, so a coin a later re-scan credits is still
/// stored unspent.
#[test]
fn an_uncredited_verdict_alone_writes_no_spent_row() {
    let (_dir, engine, session, id, x) = wallet_and_coin();
    credit(&session, id, &x);
    verdict(&session, id, &x, UtxoCreditVerdict::Uncredited);
    let session = reopen(&engine, session);
    assert_holds(
        &engine,
        &session,
        id,
        &BTreeSet::from([x.outpoint]),
        "stored, then Uncredited",
    );

    let (_dir, engine, session, id, y) = wallet_and_coin();
    verdict(&session, id, &y, UtxoCreditVerdict::Uncredited);
    assert!(
        !stored(&session, id).contains(&y.outpoint),
        "Uncredited stores no coin"
    );
    store(
        &session,
        id,
        CoreChangeSet {
            new_utxos: vec![y.clone()],
            ..Default::default()
        },
    );
    let session = reopen(&engine, session);
    assert_holds(
        &engine,
        &session,
        id,
        &BTreeSet::from([y.outpoint]),
        "Uncredited, then a re-scan's credit",
    );
}
