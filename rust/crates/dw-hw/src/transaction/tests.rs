use super::*;
use crate::tests::{Emulator, account};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use dashcore::blockdata::transaction::special_transaction::TransactionPayload;
use dashcore::consensus::encode::deserialize;
use dashcore::{OutPoint, ScriptBuf, TxOut};
use dw_psbt::PsbtSighashType;

fn fixture() -> (Account, Psbt, KeyPaths, DerivationPath) {
    fixture_of(&account())
}

fn fixture_of(account: &Account) -> (Account, Psbt, KeyPaths, DerivationPath) {
    let at = |address: &str| -> DerivationPath {
        format!("{}/{address}", account.path()).parse().unwrap()
    };
    let change = at("1/3");
    let pay = |path, value| TxOut {
        value,
        script_pubkey: Address::p2pkh(&derive(account, path).unwrap().1, account.network())
            .script_pubkey(),
    };
    let paths = KeyPaths::from([(0, at("0/0")), (1, at("1/2"))]);
    let mut coinbase = [0; 38];
    coinbase[0] = 1;
    coinbase[2] = 42;
    let prev = Transaction {
        version: 3,
        input: vec![TxIn {
            script_sig: ScriptBuf::from(vec![1, 42]),
            ..Default::default()
        }],
        output: vec![pay(&paths[&0], 800_000)],
        lock_time: 0,
        special_transaction_payload: Some(TransactionPayload::CoinbasePayloadType(
            deserialize(&coinbase).unwrap(),
        )),
    };
    let unlock = Transaction {
        version: 3,
        input: vec![],
        output: vec![pay(&paths[&1], 300_000)],
        lock_time: 0,
        special_transaction_payload: Some(TransactionPayload::AssetUnlockPayloadType(
            deserialize(&[2; AssetUnlockPayload::SIZE]).unwrap(),
        )),
    };
    let parents = [prev, unlock];
    let tx = Transaction {
        version: 2,
        lock_time: 0,
        input: parents
            .iter()
            .map(|parent| TxIn {
                previous_output: OutPoint::new(parent.txid(), 0),
                sequence: u32::MAX,
                ..Default::default()
            })
            .collect(),
        output: vec![pay(&at("0/4"), 900_000), pay(&change, 190_000)],
        special_transaction_payload: None,
    };
    let mut psbt = Psbt::from_unsigned_tx(tx).unwrap();
    for (data, parent) in psbt.inputs.iter_mut().zip(parents) {
        data.non_witness_utxo = Some(parent);
    }
    (account.clone(), psbt, paths, change)
}

pub(crate) fn emulator_payment(account: &Account) {
    let (key, mut psbt, mut paths, change) = fixture_of(account);
    if std::env::var_os("DW_TREZOR_LOCKED_ONE").is_some() {
        for index in 2..128 {
            let mut data = psbt.inputs[0].clone();
            let prev = data.non_witness_utxo.as_mut().unwrap();
            prev.lock_time = index as u32;
            let mut input = psbt.unsigned_tx.input[0].clone();
            input.previous_output.txid = prev.txid();
            psbt.unsigned_tx.output[1].value += prev.output[0].value;
            psbt.unsigned_tx.input.push(input);
            psbt.inputs.push(data);
            paths.insert(index, paths[&0].clone());
        }
    }
    let payment = Payment::new(&key, &psbt, &paths, Some((1, change))).unwrap();
    let signed = crate::session(
        Emulator::new(true),
        key.network(),
        key.path(),
        Some(&key),
        |device, _| payment.exchange(device),
    )
    .unwrap();
    let keys = payment.keys;
    signed.verify(psbt, keys).unwrap();
}

#[test]
fn verify_model_t_payment_and_detect_substitution() {
    let (key, psbt, paths, change) = fixture();
    let psbt = dw_psbt::parse(dw_psbt::to_base64(&psbt).as_bytes()).unwrap();
    let payment = Payment::new(&key, &psbt, &paths, Some((1, change))).unwrap();
    let bytes = STANDARD.decode("AgAAAAKsGv1s/NGt0NHT532nsoar+bfpYnTf3DyTASPhXyYMBQAAAABrSDBFAiEAuM9ateq0cjTZQdmcSHf2xrScWFmT6/XmtG1yn8UB2HkCIEPZ0FCkw+zp3VhWvkEOBwUuHQGz/Qb3cQkdS41tgX1QASEDDmaaysHygNHd9EHNK6XpdBe/Jonku+yG30+DG/n3/9D/////MKATlxPdnRYorhtCsq4ZTLM0HB+0oPvDr99KweWRGZ8AAAAAa0gwRQIhAINQTkCTbMzLeZz8MizT8qD1pP4jZV9NhFaV8XqmiAJTAiAzqUGAfDiL152059cO7BJoADgZNcSkbiVUxP2TWvp8AAEhAio5hOaoaEKf2kEZ2Cs2vN/nyLkykndZTZeRDCme7yKo/////wKguw0AAAAAABl2qRRUjLgORbHTYxL+DLB15eM348VM74isMOYCAAAAAAAZdqkUr4mTz1eoqOAGk828FCdzhQO+qpOIrAAAAAA=").unwrap();
    let tx: Transaction = deserialize(&bytes).unwrap();
    let signatures = tx
        .input
        .iter()
        .map(|input| {
            let script = input.script_sig.as_bytes();
            let size = script[0] as usize;
            assert_eq!(script[size], 1);
            Some(script[1..size].to_vec())
        })
        .collect();
    let signed = Signed { signatures, bytes };
    let mut altered = psbt.clone();
    altered.unsigned_tx.output[0].value += 1;
    let copy = || Signed {
        signatures: signed.signatures.clone(),
        bytes: signed.bytes.clone(),
    };
    assert_eq!(
        copy().verify(altered, payment.keys.clone()).unwrap_err(),
        Error::Protocol
    );
    let mut bad = copy();
    bad.bytes[0] ^= 1;
    assert_eq!(
        bad.verify(psbt.clone(), payment.keys.clone()).unwrap_err(),
        Error::Protocol
    );
    let mut bad = copy();
    bad.signatures.swap(0, 1);
    assert_eq!(
        bad.verify(psbt.clone(), payment.keys.clone()).unwrap_err(),
        Error::Protocol
    );
    let keys = payment.keys;
    signed.verify(psbt, keys).unwrap();
}

#[test]
fn streamed_prevouts_and_checked_change() {
    let (key, psbt, paths, change) = fixture();
    let payment = Payment::new(&key, &psbt, &paths, Some((1, change.clone()))).unwrap();
    assert!(payment.outputs[0].address.is_some());
    assert!(payment.outputs[1].address.is_none());
    let parent = &payment.previous[&payment.inputs[0].prev_hash];
    let withdrawal = &payment.previous[&payment.inputs[1].prev_hash];
    assert_ne!(withdrawal.tx.txid(), withdrawal.tx.instance_hash());
    assert_eq!(
        &withdrawal.extra[14..],
        &[0; AssetUnlockPayload::QUORUM_INFO_SIZE]
    );
    assert_eq!(parent.version, 3 | (5 << 16));
    assert_eq!(parent.extra[0], 38);
    assert_eq!(parent.extra.len(), 39);
    assert!(
        parent
            .answer(
                4,
                &proto::Details {
                    extra_data_offset: Some(38),
                    extra_data_len: Some(u32::MAX),
                    ..Default::default()
                }
            )
            .is_err()
    );
    assert!(Payment::new(&key, &psbt, &paths, Some((0, change))).is_err());
    assert!(
        Payment::new(
            &key,
            &psbt,
            &paths,
            Some((0, "m/44'/1'/0'/0/4".parse().unwrap()))
        )
        .is_err()
    );
}

#[test]
fn reject_untrusted_inputs_before_usb() {
    let (key, psbt, mut paths, _) = fixture();
    let rejects = |mutate: fn(&mut Psbt)| {
        let mut bad = psbt.clone();
        mutate(&mut bad);
        assert!(validate_payment(&key, &bad, &paths, None).is_err());
        assert!(Payment::new(&key, &bad, &paths, None).is_err());
    };
    rejects(|bad| bad.inputs[0].sighash_type = Some(PsbtSighashType::from_u32(0x81)));
    rejects(|bad| bad.inputs[0].non_witness_utxo = None);
    rejects(|bad| bad.inputs[0].non_witness_utxo.as_mut().unwrap().output[0].value += 1);
    rejects(|bad| bad.inputs[1].final_script_sig = Some(ScriptBuf::new()));
    rejects(|bad| {
        bad.unsigned_tx.special_transaction_payload =
            Some(TransactionPayload::RawPayloadType(8, vec![]))
    });
    rejects(|bad| bad.unsigned_tx.output[0].script_pubkey = ScriptBuf::new_op_return(&[1]));
    rejects(|bad| bad.unsigned_tx.output[0].value = u64::MAX);
    paths.insert(1, paths[&0].clone());
    assert!(Payment::new(&key, &psbt, &paths, None).is_err());
}
