//! A PSBT never spends a coin the wallet holds for a masternode: a live
//! collateral, or an input of a ProTx operation still pending. Released or
//! discarded, the coin signs as any other; a coin the user locked by hand
//! signs as it did (`send::flow_tests`).

use std::str::FromStr;

use super::*;
use crate::{EngineError, PsbtFailure};

/// A PSBT paying `prev`'s output `vout`, less a fee, to another wallet.
fn spending(prev: &Transaction, vout: u32) -> dw_psbt::PartiallySignedTransaction {
    let tx = Transaction {
        version: 2,
        lock_time: 0,
        input: vec![dashcore::TxIn {
            previous_output: OutPoint::new(prev.txid(), vout),
            sequence: u32::MAX,
            ..Default::default()
        }],
        output: vec![TxOut {
            value: prev.output[vout as usize].value - 10_000,
            script_pubkey: dashcore::Address::from_str(FOREIGN)
                .unwrap()
                .assume_checked()
                .script_pubkey(),
        }],
        special_transaction_payload: None,
    };
    let mut psbt = dw_psbt::PartiallySignedTransaction::from_unsigned_tx(tx).unwrap();
    psbt.inputs[0].non_witness_utxo = Some(prev.clone());
    psbt
}

/// The refusal of a PSBT spending `coin` as one the wallet holds for a
/// masternode.
fn assert_masternode_held<T: std::fmt::Debug>(result: Result<T, EngineError>, coin: OutPoint) {
    match result {
        Err(EngineError::Psbt(PsbtFailure::CoinHeld(why))) => assert!(
            why.contains(&coin.to_string()) && why.contains("masternode"),
            "{why}"
        ),
        other => panic!("expected {coin} held for a masternode, got {other:?}"),
    }
}

impl Fx {
    /// A confirmed coin `seed` of `value` at a fresh receive address, its
    /// funding transaction in the history, for a PSBT to name.
    fn psbt_coin(&self, seed: u8, value: u64) -> Transaction {
        let (s, id) = (Arc::clone(&self.session), self.wallet);
        let address = self
            .engine
            .block_on(self.session.on_runtime(async move {
                let wallet = s.wallet(&id).await?;
                Ok(wallet.core().next_receive_address_for_account(0).await?)
            }))
            .unwrap();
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
        self.hold(OutPoint::new(prev.txid(), 0), prev.output[0].clone());
        self.confirm(prev.clone(), 2);
        prev
    }

    fn sign_psbt(
        &self,
        psbt: dw_psbt::PartiallySignedTransaction,
    ) -> Result<dw_psbt::PartiallySignedTransaction, EngineError> {
        let grant = self.spend_grant(MASTERNODE_COLLATERAL + COIN);
        self.engine
            .block_on(self.session.sign_psbt(self.wallet, psbt, grant))
    }

    fn broadcast_psbt(
        &self,
        psbt: dw_psbt::PartiallySignedTransaction,
    ) -> Result<Txid, EngineError> {
        self.engine.block_on(self.session.broadcast_psbt(psbt))
    }
}

/// A confirmed registration's collateral is neither signed nor broadcast
/// from a PSBT; released, it signs, and locked again, the signed PSBT is
/// not broadcast.
#[test]
fn psbt_never_spends_a_live_collateral() {
    let f = fx(Library::Accept);
    let funding = f.credit(1, MASTERNODE_COLLATERAL + COIN);
    let op = f
        .register(request(CollateralChoice::FundNew), f.grant(COIN))
        .unwrap();
    let tx = f.lib.sent().pop().unwrap();
    let vout = payload(&tx).collateral_outpoint.vout;
    let collateral = OutPoint::new(tx.txid(), vout);
    f.spend(funding);
    f.hold(collateral, tx.output[vout as usize].clone());
    f.confirm(tx.clone(), 7);
    assert_eq!(
        f.operations()[0].state,
        ProTxOperationState::Confirmed { height: 7 }
    );
    assert_eq!(f.locked(), HashSet::from([collateral]), "inputs settled");

    assert_masternode_held(f.sign_psbt(spending(&tx, vout)), collateral);
    // Coin selection lists it as locked, and as the masternode's.
    let listed = f.session.utxos(
        f.wallet,
        crate::coins::CoinFilter {
            include_locked: true,
            ..Default::default()
        },
    );
    let listed = f.engine.block_on(listed).unwrap();
    let row = listed.iter().find(|c| c.outpoint == collateral).unwrap();
    assert!(row.user_locked && row.masternode_held);

    let hash = op.pro_tx_hash.unwrap();
    f.engine
        .block_on(f.mn().release_collateral(f.wallet, hash.clone()))
        .unwrap();
    let mut signed = f.sign_psbt(spending(&tx, vout)).unwrap();
    assert!(dw_psbt::finalize(&mut signed));

    f.engine
        .block_on(f.mn().lock_collateral(f.wallet, hash))
        .unwrap();
    assert_masternode_held(f.broadcast_psbt(signed), collateral);
}

/// The input of a registration not sent yet is neither signed nor
/// broadcast from a PSBT; once the operation is discarded it signs.
#[test]
fn psbt_never_spends_a_pending_protx_operations_input() {
    let f = fx(Library::NoPeers);
    let prev = f.psbt_coin(0x51, MASTERNODE_COLLATERAL + COIN);
    let funding = OutPoint::new(prev.txid(), 0);
    let op = f
        .register(request(CollateralChoice::FundNew), f.grant(COIN))
        .unwrap();
    assert_eq!(op.state, ProTxOperationState::NotSent);
    assert_eq!(f.lib.sent()[0].input[0].previous_output, funding);
    assert!(f.locked().contains(&funding));

    assert_masternode_held(f.sign_psbt(spending(&prev, 0)), funding);

    let row = f.rows().pop().unwrap();
    f.engine
        .block_on(f.mn().discard_operation(f.wallet, op.id))
        .unwrap();
    let mut signed = f.sign_psbt(spending(&prev, 0)).unwrap();
    assert!(dw_psbt::finalize(&mut signed));

    // The operation saved again holds its input from the broadcast too.
    let key = (funding.txid.to_string(), funding.vout);
    (f.db())
        .insert_masternode_op_durable(&f.wallet.to_string(), &row, &[key], 1)
        .unwrap();
    assert_masternode_held(f.broadcast_psbt(signed), funding);
}
