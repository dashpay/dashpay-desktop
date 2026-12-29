//! Against dashd's PSBTs (testdata/compat/psbt, from
//! testdata/oracle/dashd/gen_compat_vectors.py): a 2-input PSBT made by
//! `walletcreatefundedpsbt`, signed by `walletprocesspsbt` and finalized by
//! `finalizepsbt`. RFC 6979 makes ECDSA deterministic, so our signatures
//! over the same sighashes must equal dashd's byte for byte.

use super::*;
use async_trait::async_trait;
use dashcore::ecdsa::EcdsaSignature;
use key_wallet::SignerMethod;
use key_wallet::bip32::ExtendedPrivKey;

fn vector(name: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../testdata/compat")
        .join(name);
    std::fs::read_to_string(path).unwrap()
}

fn manifest() -> serde_json::Value {
    serde_json::from_str(&vector("manifest.json")).unwrap()
}

struct SeedSigner(ExtendedPrivKey);

#[async_trait]
impl Signer for SeedSigner {
    type Error = String;

    fn supported_methods(&self) -> &[SignerMethod] {
        &[SignerMethod::Digest]
    }

    async fn sign_ecdsa(
        &self,
        path: &DerivationPath,
        sighash: [u8; 32],
    ) -> Result<(EcdsaSignature, EcdsaPublicKey), String> {
        let k = self.0.derive_priv(path).map_err(|e| e.to_string())?;
        Ok((k.private_key.sign(&sighash), k.private_key.public_key()))
    }

    async fn public_key(&self, path: &DerivationPath) -> Result<EcdsaPublicKey, String> {
        let k = self.0.derive_priv(path).map_err(|e| e.to_string())?;
        Ok(k.private_key.public_key())
    }
}

fn signer() -> SeedSigner {
    let m = manifest();
    let phrase = m["psbt"]["mnemonic"].as_str().unwrap();
    let seed = dw_compat::bip39core::core_seed(phrase.as_bytes(), b"");
    SeedSigner(ExtendedPrivKey::new_master(Network::Regtest, &seed[..]).unwrap())
}

/// Paths from the PSBT's own BIP32 derivations, as the engine would find
/// them for its wallet's keys.
fn paths(psbt: &PartiallySignedTransaction) -> KeyPaths {
    psbt.inputs
        .iter()
        .enumerate()
        .filter_map(|(i, input)| {
            input
                .bip32_derivation
                .values()
                .next()
                .map(|(_, p)| (i, p.clone()))
        })
        .collect()
}

/// A PSBT of a special transaction is written with its payload's length
/// prefix, a type this build does not know keeps its payload raw, and a
/// version 2 transaction's type bytes carry no payload (as Core reads
/// them). Each holds the transaction's own consensus bytes and reads back
/// as written.
#[test]
fn special_transaction_psbts_read_back() {
    use dashcore::consensus::encode;
    use dashcore::transaction::special_transaction::TransactionPayload;
    let base = parse(vector("psbt/unsigned.b64").as_bytes()).unwrap();
    let cases = [
        (3, TransactionPayload::RawPayloadType(10, vec![1, 2, 3])),
        (3, TransactionPayload::RawPayloadType(13, vec![0x42])),
        (
            2,
            TransactionPayload::ClassicalWithNonStandardVersionTypeBytesPayloadType(10),
        ),
    ];
    for (version, payload) in cases {
        let mut psbt = base.clone();
        psbt.unsigned_tx.version = version;
        psbt.unsigned_tx.special_transaction_payload = Some(payload);
        let bytes = to_bytes(&psbt);
        let tx = encode::serialize(&psbt.unsigned_tx);
        assert!(
            bytes.windows(tx.len()).any(|w| w == tx),
            "version {version}: the PSBT does not hold the transaction's consensus bytes"
        );
        let again = parse(&bytes);
        assert_eq!(again.as_ref().ok(), Some(&psbt), "{again:?}");
    }
}

#[test]
fn test_qt_078_parses_dashd_psbts_and_writes_them_back() {
    for name in ["psbt/unsigned.b64", "psbt/signed.b64"] {
        let text = vector(name);
        let psbt = parse(text.as_bytes()).unwrap();
        assert_eq!(to_base64(&psbt), text.trim(), "{name}");
        let again = parse(&to_bytes(&psbt)).unwrap();
        assert_eq!(again, psbt);
    }
    assert!(matches!(parse(b"not a psbt"), Err(PsbtError::Invalid(_))));
    assert!(matches!(
        parse(&vec![b'A'; MAX_PSBT_BYTES]),
        Err(PsbtError::TooLarge(_))
    ));
}

#[test]
fn test_qt_079_analysis_matches_dashd() {
    let m = manifest();
    let unsigned = parse(vector("psbt/unsigned.b64").as_bytes()).unwrap();
    let a = analyze(&unsigned, Network::Regtest);
    assert_eq!(a.fee, Some(m["psbt"]["fee"].as_u64().unwrap()));
    assert_eq!(a.status, Status::NeedsSignatures);
    assert_eq!(a.unsigned_inputs, 2);
    assert_eq!(
        a.outputs[0].address.as_deref(),
        m["psbt"]["destination"].as_str()
    );
    assert_eq!(a.total, Some(a.outputs.iter().map(|o| o.amount).sum()));
    // dashd's analyzepsbt estimate for the signed transaction.
    assert_eq!(
        a.estimated_size as u64,
        m["psbt"]["analyze_unsigned"]["estimated_vsize"]
            .as_u64()
            .unwrap()
    );

    let signed = parse(vector("psbt/signed.b64").as_bytes()).unwrap();
    let a = analyze(&signed, Network::Regtest);
    assert_eq!(a.status, Status::Complete);
    // Partially signed, not finalized: dash-qt still counts them unsigned.
    assert_eq!(a.unsigned_inputs, 2);
}

#[tokio::test]
async fn test_qt_079_signatures_equal_walletprocesspsbt() {
    let mut psbt = parse(vector("psbt/unsigned.b64").as_bytes()).unwrap();
    let dashd = parse(vector("psbt/signed.b64").as_bytes()).unwrap();
    let p = paths(&psbt);
    assert_eq!(p.len(), 2);
    assert_eq!(sign(&mut psbt, &p, &signer()).await.unwrap(), 2);
    for (ours, theirs) in psbt.inputs.iter().zip(&dashd.inputs) {
        assert_eq!(ours.partial_sigs, theirs.partial_sigs);
    }
    // A second pass signs nothing: every input is complete.
    assert_eq!(sign(&mut psbt, &p, &signer()).await.unwrap(), 0);

    assert!(finalize(&mut psbt));
    assert_eq!(analyze(&psbt, Network::Regtest).unsigned_inputs, 0);
    let tx = extract(&psbt).unwrap();
    assert_eq!(
        dashcore::consensus::encode::serialize_hex(&tx),
        vector("psbt/final.hex").trim()
    );
    assert_eq!(
        tx.txid().to_string(),
        manifest()["psbt"]["final_txid"].as_str().unwrap()
    );
    let rate = fee_rate_per_kb(&psbt, &tx).unwrap();
    assert!(rate < MAX_BROADCAST_FEE_PER_KB);
}

/// A special transaction's sighash commits to its payload, which the review
/// does not show: nothing of one is signed, whatever its type.
#[tokio::test]
async fn special_transactions_are_not_signed() {
    use dashcore::transaction::special_transaction::TransactionPayload;
    let base = parse(vector("psbt/unsigned.b64").as_bytes()).unwrap();
    let p = paths(&base);
    let cases = [
        (3, TransactionPayload::RawPayloadType(1, vec![1, 2, 3])),
        (3, TransactionPayload::RawPayloadType(8, vec![0x42])),
        (
            2,
            TransactionPayload::ClassicalWithNonStandardVersionTypeBytesPayloadType(1),
        ),
    ];
    for (version, payload) in cases {
        let mut psbt = base.clone();
        psbt.unsigned_tx.version = version;
        psbt.unsigned_tx.special_transaction_payload = Some(payload);
        let signed = sign(&mut psbt, &p, &signer()).await;
        assert_eq!(
            signed,
            Err(PsbtError::SpecialTransaction),
            "version {version}"
        );
        assert!(psbt.inputs.iter().all(|i| i.partial_sigs.is_empty()));
        assert!(is_special(&psbt));
    }
    let mut plain = base.clone();
    plain.unsigned_tx.version = 3;
    assert!(!is_special(&plain));
    assert_eq!(sign(&mut plain, &p, &signer()).await.unwrap(), 2);
}

#[tokio::test]
async fn signing_with_a_wrong_key_is_refused() {
    let mut psbt = parse(vector("psbt/unsigned.b64").as_bytes()).unwrap();
    let mut p = paths(&psbt);
    p.insert(0, "m/44'/1'/0'/0/77".parse().unwrap());
    let err = sign(&mut psbt, &p, &signer()).await.unwrap_err();
    assert!(matches!(err, PsbtError::Signing { index: 0, .. }), "{err}");
    assert!(extract(&psbt).is_err());
}

#[test]
fn create_unsigned_round_trips_dashd_inputs() {
    let dashd = parse(vector("psbt/unsigned.b64").as_bytes()).unwrap();
    let inputs = dashd
        .inputs
        .iter()
        .map(|i| InputData {
            prev_tx: i.non_witness_utxo.clone().unwrap(),
            derivation: i
                .bip32_derivation
                .iter()
                .next()
                .map(|(pk, (fp, path))| ((*pk).into(), *fp, path.clone())),
        })
        .collect();
    let outputs = dashd
        .outputs
        .iter()
        .map(|o| {
            o.bip32_derivation
                .iter()
                .next()
                .map(|(pk, (fp, path))| ((*pk).into(), *fp, path.clone()))
        })
        .collect();
    let ours = create_unsigned(dashd.unsigned_tx.clone(), inputs, outputs).unwrap();
    assert_eq!(to_base64(&ours), vector("psbt/unsigned.b64").trim());
}

#[tokio::test]
async fn sighash_types_other_than_all_are_refused() {
    let mut psbt = parse(vector("psbt/unsigned.b64").as_bytes()).unwrap();
    psbt.inputs[1].sighash_type = Some(PsbtSighashType::from(
        EcdsaSighashType::NonePlusAnyoneCanPay,
    ));
    let p = paths(&psbt);
    let err = sign(&mut psbt, &p, &signer()).await.unwrap_err();
    assert!(matches!(err, PsbtError::Signing { index: 1, .. }), "{err}");
    let mut all = parse(vector("psbt/unsigned.b64").as_bytes()).unwrap();
    all.inputs[0].sighash_type = Some(PsbtSighashType::from(EcdsaSighashType::All));
    let p = paths(&all);
    assert_eq!(sign(&mut all, &p, &signer()).await.unwrap(), 2);
}

/// Values that are no standard sighash type at all are refused too, not
/// signed as `SIGHASH_ALL`.
#[tokio::test]
async fn non_standard_sighash_types_are_refused() {
    for raw in [0x00, 0x04, 0x80, 0x101, 0xdddd_dddd] {
        let mut psbt = parse(vector("psbt/unsigned.b64").as_bytes()).unwrap();
        psbt.inputs[0].sighash_type = Some(PsbtSighashType::from_u32(raw));
        let p = paths(&psbt);
        let err = sign(&mut psbt, &p, &signer()).await.unwrap_err();
        assert!(
            matches!(err, PsbtError::Signing { index: 0, .. }),
            "{raw:#x}: {err}"
        );
        assert!(psbt.inputs[0].partial_sigs.is_empty());
    }
}

/// Review H1: a `witness_utxo` (no segwit on Dash, value not committed to)
/// never stands in for the previous transaction, so it can neither feed the
/// fee nor make an input signable.
#[tokio::test]
async fn witness_utxo_is_ignored_and_witness_only_inputs_are_not_signed() {
    let mut psbt = parse(vector("psbt/unsigned.b64").as_bytes()).unwrap();
    assert!(analyze(&psbt, Network::Regtest).fee.is_some());
    let real = spent_output(&psbt, 0).unwrap().clone();
    // Same script, made-up small value, previous transaction dropped.
    psbt.inputs[0].witness_utxo = Some(dashcore::TxOut {
        value: 1,
        script_pubkey: real.script_pubkey,
    });
    psbt.inputs[0].non_witness_utxo = None;
    assert_eq!(spent_output(&psbt, 0), None);
    let a = analyze(&psbt, Network::Regtest);
    assert_eq!(a.fee, None);
    assert_eq!(a.total, None);
    assert_eq!(a.status, Status::MissingInputInfo);
    let p = paths(&psbt);
    assert_eq!(
        sign(&mut psbt, &p, &signer()).await.unwrap_err(),
        PsbtError::MissingUtxo(0)
    );
}

/// Review H1: a previous transaction whose txid is not the input's is not
/// used, even when the PSBT was built without `parse`'s check.
#[test]
fn unverified_previous_transactions_are_not_used() {
    let mut psbt = parse(vector("psbt/unsigned.b64").as_bytes()).unwrap();
    psbt.inputs[0].non_witness_utxo = psbt.inputs[1].non_witness_utxo.clone();
    assert_eq!(spent_output(&psbt, 0), None);
    assert!(spent_output(&psbt, 1).is_some());
    assert_eq!(analyze(&psbt, Network::Regtest).fee, None);
}
