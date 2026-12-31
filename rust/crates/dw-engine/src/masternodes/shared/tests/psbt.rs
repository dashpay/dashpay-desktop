//! A PSBT never spends a coin a shared session reserves; discarded, the
//! session holds nothing and the coin signs.

use std::str::FromStr;

use super::*;
use crate::{EngineError, PsbtFailure};

/// A confirmed coin of wallet `w` worth `value`, its funding transaction
/// `seed` returned for a PSBT to name.
fn psbt_coin(f: &Fx, w: usize, seed: u8, value: u64) -> Transaction {
    let (session, id) = (Arc::clone(&f.session), f.wallets[w]);
    let inner = Arc::clone(&session);
    f.run(session.on_runtime(async move {
        let wallet = inner.wallet(&id).await?;
        let address = wallet.core().next_receive_address_for_account(0).await?;
        let prev = Transaction {
            version: 2,
            lock_time: 0,
            input: vec![dashcore::TxIn {
                previous_output: OutPoint::new(Txid::from_byte_array([seed; 32]), 0),
                ..Default::default()
            }],
            output: vec![TxOut {
                value,
                script_pubkey: address.script_pubkey(),
            }],
            special_transaction_payload: None,
        };
        let outpoint = OutPoint::new(prev.txid(), 0);
        let mut utxo = Utxo::new(outpoint, prev.output[0].clone(), address, 1, false);
        utxo.is_confirmed = true;
        wallet
            .state_mut()
            .await
            .core_wallet
            .accounts
            .standard_bip44_accounts
            .get_mut(&key_wallet::ChildIndex::ZERO)
            .expect("BIP44 account 0")
            .utxos
            .insert(outpoint, utxo);
        inner.hub.history.hold_funding(id, outpoint.txid);
        Ok(prev)
    }))
    .unwrap()
}

/// Wallet `w` signs a PSBT paying `prev`'s output 0, less a fee, to
/// another wallet.
fn sign_spending(
    f: &Fx,
    w: usize,
    prev: &Transaction,
) -> Result<dw_psbt::PartiallySignedTransaction, EngineError> {
    let tx = Transaction {
        version: 2,
        lock_time: 0,
        input: vec![dashcore::TxIn {
            previous_output: OutPoint::new(prev.txid(), 0),
            sequence: u32::MAX,
            ..Default::default()
        }],
        output: vec![TxOut {
            value: prev.output[0].value - 10_000,
            script_pubkey: dashcore::Address::from_str(crate::send::test_support::FOREIGN)
                .unwrap()
                .assume_checked()
                .script_pubkey(),
        }],
        special_transaction_payload: None,
    };
    let mut psbt = dw_psbt::PartiallySignedTransaction::from_unsigned_tx(tx).unwrap();
    psbt.inputs[0].non_witness_utxo = Some(prev.clone());
    let grant = (f.session.vault())
        .authorize(
            GrantPurpose::Spend {
                max_duffs: prev.output[0].value,
            },
            Some(&f.wallets[w].0),
            Credential::None,
        )
        .unwrap()
        .id;
    f.run(f.session.sign_psbt(f.wallets[w], psbt, grant))
}

#[test]
fn psbt_never_spends_a_coin_a_shared_session_reserves() {
    let f = fx(3, true);
    let prev = psbt_coin(&f, 0, 0x41, 401 * COIN);
    let coin = OutPoint::new(prev.txid(), 0);
    let inv = start(&f, 0, request(&[("A", 400), ("B", 300), ("C", 300)], FEE)).unwrap();
    let id = inv.session.id.clone();
    assert_eq!(f.locked(0), HashSet::from([coin]));

    match sign_spending(&f, 0, &prev) {
        Err(EngineError::Psbt(PsbtFailure::CoinHeld(why))) => assert!(
            why.contains(&coin.to_string()) && why.contains("masternode"),
            "{why}"
        ),
        other => panic!("expected {coin} held for a masternode, got {other:?}"),
    }

    f.run(f.mn().discard_shared_session(f.wallets[0], id))
        .unwrap();
    assert!(f.locked(0).is_empty());
    sign_spending(&f, 0, &prev).unwrap();
}
