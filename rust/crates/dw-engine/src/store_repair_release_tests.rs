//! The repair on the folder of a 1.0 release as this build converts it.

use super::store_repair_tests::{repair_closed, stored, swap_in};
use super::*;
use crate::session::WALLET_DB_FILE;
use crate::store_upgrade::tests::{engine as engine_on, fixture_root, open as open_on};
use crate::store_upgrade::{persister_config, prepare_and_reconcile};

/// The v1.0.1 folder's payment no block has, with its signature taken out as
/// the builds before key-wallet refused such spends could record one. The
/// repair runs on the converted store, before the library migrates it, drops
/// the claim and gives its coin back; the open after it offers the coin.
#[test]
fn a_claim_in_a_1_0_folder_is_dropped_from_the_converted_store() {
    const SENT: &str = "8b5aa901484c37e60c3448b6dc1bfdc27ec0fd5912462ddbd93f0fec2a71b6e6";
    let id: WalletId = "7b36ef1982f8d7489d60511ddb05fdf29f8b7813e5f98c1c6c5026f74b602dbb"
        .parse()
        .unwrap();
    let (_tmp, root) = fixture_root("v1.0.1");
    let net = root.join("regtest");
    let twin: Txid = SENT.parse().unwrap();
    let blob: Vec<u8> = rusqlite::Connection::open(net.join(WALLET_DB_FILE))
        .unwrap()
        .query_row(
            "SELECT record_blob FROM core_transactions WHERE wallet_id = ?1 AND txid = ?2",
            rusqlite::params![id.0.as_slice(), twin.as_byte_array().as_slice()],
            |r| r.get(0),
        )
        .unwrap();
    let twin = crate::history_ops::decode_record(&blob)
        .unwrap()
        .transaction;
    let mut claim = twin.clone();
    claim.input[0].script_sig = dashcore::ScriptBuf::new();
    let coin = claim.input[0].previous_output;
    swap_in(&net, &twin, &claim);
    // The app keeps no mark of a payment it did not make.
    rusqlite::Connection::open(net.join(dw_appdb::APP_DB_FILE))
        .unwrap()
        .execute("DELETE FROM settings_kv WHERE key LIKE '%' || ?1", [SENT])
        .unwrap();

    let engine = engine_on(&root);
    prepare_and_reconcile(&net, &persister_config(&net)).unwrap();
    assert!(stored(&net, id, claim.txid()));
    let outcome = repair_closed(&net);
    assert_eq!(outcome.schema, Some(23));
    assert_eq!(
        outcome.dropped,
        [(id, vec![claim.txid()])].into_iter().collect()
    );
    assert!(!stored(&net, id, claim.txid()));

    let session = open_on(&engine).unwrap();
    let filter = crate::CoinFilter {
        include_locked: true,
        fully_mixed_only: false,
        min_confirmations: None,
    };
    let coins = engine.block_on(session.utxos(id, filter)).unwrap();
    assert!(
        (coins.iter()).any(|c| c.outpoint == coin && c.spendable),
        "{coins:?}"
    );
    assert_eq!(coins.len(), 3, "each coin once: {coins:?}");
    let net = super::store_repair_tests::close(&engine, session);
    let again = repair_closed(&net);
    assert!(again.dropped.is_empty() && again.restored.is_empty());
}
