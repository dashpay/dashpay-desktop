use std::collections::{BTreeMap, HashSet};

use dashcore::blockdata::transaction::special_transaction::asset_unlock::qualified_asset_unlock::AssetUnlockPayload;
use dashcore::consensus::encode::serialize;
use dashcore::crypto::ecdsa;
use dashcore::sighash::{EcdsaSighashType, SighashCache};
use dashcore::{Address, PublicKey, Transaction, TxIn, Txid};
use dw_psbt::{KeyPaths, PartiallySignedTransaction as Psbt, SigKey, spent_output};
use key_wallet::bip32::DerivationPath;
use secp256k1::{Message, ecdsa::Signature};

use crate::{Account, Error, Link, Result, Wire, coin, derive, on_account, proto};

#[cfg(test)]
pub(crate) mod tests;

fn wire_hash(txid: Txid) -> Vec<u8> {
    let mut bytes = txid.to_byte_array();
    bytes.reverse();
    bytes.to_vec()
}

fn input(source: &TxIn) -> proto::Input {
    proto::Input {
        prev_hash: wire_hash(source.previous_output.txid),
        prev_index: source.previous_output.vout,
        sequence: source.sequence,
        ..Default::default()
    }
}

struct Previous<'tx> {
    tx: &'tx Transaction,
    version: u32,
    extra: Vec<u8>,
}

impl<'tx> Previous<'tx> {
    fn new(tx: &'tx Transaction) -> Self {
        let mut bytes = serialize(tx);
        let version = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        let extra = if tx.special_transaction_payload.is_some() {
            if tx.txid() != tx.instance_hash() {
                let quorum = bytes.len() - AssetUnlockPayload::QUORUM_INFO_SIZE;
                bytes[quorum..].fill(0);
            }
            let offset = 8 + serialize(&tx.input).len() + serialize(&tx.output).len();
            bytes.split_off(offset)
        } else {
            Vec::new()
        };
        Self { tx, version, extra }
    }

    fn answer(&self, kind: u32, details: &proto::Details) -> Result<proto::Transaction> {
        let mut reply = proto::Transaction::default();
        let index = || {
            details
                .request_index
                .map(|value| value as usize)
                .ok_or(Error::Protocol)
        };
        match kind {
            0 => {
                let source = self.tx.input.get(index()?).ok_or(Error::Protocol)?;
                reply.inputs.push(proto::Input {
                    script_sig: Some(source.script_sig.to_bytes()),
                    ..input(source)
                });
            }
            1 => {
                let source = self.tx.output.get(index()?).ok_or(Error::Protocol)?;
                reply.bin_outputs.push(proto::BinaryOutput {
                    amount: source.value,
                    script_pubkey: source.script_pubkey.to_bytes(),
                });
            }
            2 => {
                reply.version = Some(self.version);
                reply.lock_time = Some(self.tx.lock_time);
                reply.inputs_cnt = Some(self.tx.input.len() as u32);
                reply.outputs_cnt = Some(self.tx.output.len() as u32);
                reply.extra_data_len = Some(self.extra.len() as u32);
            }
            4 => {
                let start = details.extra_data_offset.ok_or(Error::Protocol)? as usize;
                let len = details.extra_data_len.ok_or(Error::Protocol)? as usize;
                let end = start.checked_add(len).ok_or(Error::Protocol)?;
                reply.extra_data =
                    Some(self.extra.get(start..end).ok_or(Error::Protocol)?.to_vec());
            }
            _ => return Err(Error::Protocol),
        }
        Ok(reply)
    }
}

struct Payment<'tx> {
    request: proto::SignTx,
    inputs: Vec<proto::Input>,
    outputs: Vec<proto::Output>,
    previous: BTreeMap<Vec<u8>, Previous<'tx>>,
    keys: Vec<PublicKey>,
}

pub fn validate_shape(psbt: &Psbt) -> Result<()> {
    let tx = &psbt.unsigned_tx;
    if tx.special_transaction_payload.is_some()
        || !(1..=3).contains(&tx.version)
        || !(1..=128).contains(&tx.input.len())
        || !(1..=128).contains(&tx.output.len())
        || tx.input.len() != psbt.inputs.len()
        || tx.output.len() != psbt.outputs.len()
        || tx.output.iter().any(|output| {
            output.value == 0
                || !(output.script_pubkey.is_p2pkh() || output.script_pubkey.is_p2sh())
        })
    {
        return Err(Error::Unsupported);
    }
    let mut seen = HashSet::new();
    for (index, source) in tx.input.iter().enumerate() {
        let data = &psbt.inputs[index];
        if !source.script_sig.is_empty()
            || !source.witness.is_empty()
            || !seen.insert(source.previous_output)
            || !data.partial_sigs.is_empty()
            || data.final_script_sig.is_some()
            || data.final_script_witness.is_some()
            || data.witness_utxo.is_some()
            || data.redeem_script.is_some()
            || data.witness_script.is_some()
            || data.sighash_type.is_some_and(|ty| ty.to_u32() != 1)
        {
            return Err(Error::Unsupported);
        }
        let prev = data.non_witness_utxo.as_ref().ok_or(Error::Unsupported)?;
        if prev.input.iter().any(|item| !item.witness.is_empty()) {
            return Err(Error::Unsupported);
        }
    }
    Ok(())
}

pub fn validate_payment(
    account: &Account,
    psbt: &Psbt,
    paths: &KeyPaths,
    change: Option<(usize, DerivationPath)>,
) -> Result<()> {
    checked_inputs(account, psbt, paths)?;
    checked_change(account, &psbt.unsigned_tx, change)?;
    Ok(())
}

struct CheckedInput {
    address_n: Vec<u32>,
    public: PublicKey,
    amount: u64,
}

fn checked_inputs(account: &Account, psbt: &Psbt, paths: &KeyPaths) -> Result<Vec<CheckedInput>> {
    validate_shape(psbt)?;
    if paths.len() != psbt.inputs.len() {
        return Err(Error::Unsupported);
    }
    let mut inputs = Vec::with_capacity(paths.len());
    let mut available = 0u64;
    for index in 0..psbt.inputs.len() {
        let spent = spent_output(psbt, index).ok_or(Error::Unsupported)?;
        let (address_n, public) = derive(account, paths.get(&index).ok_or(Error::Unsupported)?)?;
        if Address::p2pkh(&public, account.network()).script_pubkey() != spent.script_pubkey {
            return Err(Error::Mismatch);
        }
        available = available
            .checked_add(spent.value)
            .ok_or(Error::Unsupported)?;
        inputs.push(CheckedInput {
            address_n,
            public,
            amount: spent.value,
        });
    }
    for output in &psbt.unsigned_tx.output {
        available = available
            .checked_sub(output.value)
            .ok_or(Error::Unsupported)?;
    }
    Ok(inputs)
}

fn checked_change(
    account: &Account,
    tx: &Transaction,
    change: Option<(usize, DerivationPath)>,
) -> Result<Option<(usize, Vec<u32>)>> {
    let Some((index, path)) = change.filter(|_| tx.output.len() > 1) else {
        return Ok(None);
    };
    let output = tx.output.get(index).ok_or(Error::Mismatch)?;
    let (address_n, public) = derive(account, &path)?;
    if address_n[address_n.len() - 2] != 1
        || Address::p2pkh(&public, account.network()).script_pubkey() != output.script_pubkey
    {
        return Err(Error::Mismatch);
    }
    Ok(Some((index, address_n)))
}

impl<'tx> Payment<'tx> {
    fn new(
        account: &Account,
        psbt: &'tx Psbt,
        paths: &KeyPaths,
        change: Option<(usize, DerivationPath)>,
    ) -> Result<Self> {
        let tx = &psbt.unsigned_tx;
        let checked = checked_inputs(account, psbt, paths)?;
        let change = checked_change(account, tx, change)?;
        let mut previous = BTreeMap::new();
        let mut inputs = Vec::new();
        let mut keys = Vec::new();
        for (index, (source, checked)) in tx.input.iter().zip(checked).enumerate() {
            let prev = psbt.inputs[index]
                .non_witness_utxo
                .as_ref()
                .ok_or(Error::Unsupported)?;
            keys.push(checked.public);
            let item = proto::Input {
                address_n: checked.address_n,
                amount: Some(checked.amount),
                ..input(source)
            };
            previous
                .entry(item.prev_hash.clone())
                .or_insert_with(|| Previous::new(prev));
            inputs.push(item);
        }
        let mut outputs = Vec::new();
        for (index, source) in tx.output.iter().enumerate() {
            let script = &source.script_pubkey;
            let mut output = proto::Output {
                amount: source.value,
                ..Default::default()
            };
            if let Some((_, address_n)) = change.as_ref().filter(|(position, _)| *position == index)
            {
                output.address_n = address_n.clone();
            } else {
                output.address = Some(
                    Address::from_script(script, account.network())
                        .map_err(|_| Error::Unsupported)?
                        .to_string(),
                );
            }
            outputs.push(output);
        }
        let request = proto::SignTx {
            outputs_count: outputs.len() as u32,
            inputs_count: inputs.len() as u32,
            coin_name: coin(account.network())?.0.into(),
            version: tx.version.into(),
            lock_time: tx.lock_time,
        };
        Ok(Self {
            request,
            inputs,
            outputs,
            previous,
            keys,
        })
    }

    fn answer(&self, kind: u32, details: proto::Details) -> Result<proto::Transaction> {
        if let Some(hash) = &details.tx_hash {
            return self
                .previous
                .get(hash)
                .ok_or(Error::Protocol)?
                .answer(kind, &details);
        }
        let index = details.request_index.ok_or(Error::Protocol)? as usize;
        let mut reply = proto::Transaction::default();
        match kind {
            0 => reply
                .inputs
                .push(self.inputs.get(index).ok_or(Error::Protocol)?.clone()),
            1 => reply
                .outputs
                .push(self.outputs.get(index).ok_or(Error::Protocol)?.clone()),
            _ => return Err(Error::Protocol),
        }
        Ok(reply)
    }

    fn exchange(&self, device: &mut Wire<impl Link>) -> Result<Signed> {
        let mut signed = Signed {
            signatures: vec![None; self.keys.len()],
            bytes: Vec::new(),
        };
        let mut request: proto::TxRequest = device.call(15, self.request.clone(), 21)?;
        for _ in 0..100_000 {
            if let Some(chunk) = request.serialized {
                signed.bytes.extend(chunk.serialized_tx.unwrap_or_default());
                if signed.bytes.len() > 100_000 {
                    return Err(Error::Protocol);
                }
                match (chunk.signature_index, chunk.signature) {
                    (Some(index), Some(bytes)) => {
                        let slot = signed
                            .signatures
                            .get_mut(index as usize)
                            .ok_or(Error::Protocol)?;
                        if slot.replace(bytes).is_some() {
                            return Err(Error::Protocol);
                        }
                    }
                    (None, None) => {}
                    _ => return Err(Error::Protocol),
                }
            }
            let kind = request.request_type.ok_or(Error::Protocol)?;
            if kind == 3 {
                return Ok(signed);
            }
            let tx = self.answer(kind, request.details.ok_or(Error::Protocol)?)?;
            request = device.call(22, proto::TxAck { tx }, 21)?;
        }
        Err(Error::Protocol)
    }
}

struct Signed {
    signatures: Vec<Option<Vec<u8>>>,
    bytes: Vec<u8>,
}

impl Signed {
    fn verify(self, mut psbt: Psbt, keys: Vec<PublicKey>) -> Result<Psbt> {
        let cache = SighashCache::new(&psbt.unsigned_tx);
        let sighash_type = EcdsaSighashType::All;
        for (index, (public, raw)) in keys.into_iter().zip(self.signatures).enumerate() {
            let raw = raw.ok_or(Error::Protocol)?;
            let signature = Signature::from_der(&raw).map_err(|_| Error::Protocol)?;
            let script = &spent_output(&psbt, index)
                .ok_or(Error::Protocol)?
                .script_pubkey;
            let hash = cache
                .legacy_signature_hash(index, script, sighash_type.to_u32())
                .map_err(|_| Error::Protocol)?;
            secp256k1::ecdsa::verify(
                &signature,
                Message::from_digest(hash.to_byte_array()),
                &public.inner.into(),
            )
            .map_err(|_| Error::Protocol)?;
            psbt.inputs[index].partial_sigs.insert(
                SigKey(public),
                ecdsa::Signature {
                    signature,
                    sighash_type,
                },
            );
        }
        if !dw_psbt::finalize(&mut psbt)
            || serialize(&dw_psbt::extract(&psbt).map_err(|_| Error::Protocol)?) != self.bytes
        {
            return Err(Error::Protocol);
        }
        Ok(psbt)
    }
}

pub fn sign(
    account: &Account,
    psbt: Psbt,
    paths: &KeyPaths,
    change: Option<(usize, DerivationPath)>,
    interaction: crate::Interaction<'_>,
) -> Result<Psbt> {
    let payment = Payment::new(account, &psbt, paths, change)?;
    let signed = on_account(account, interaction, |device| payment.exchange(device))?;
    let keys = payment.keys;
    signed.verify(psbt, keys)
}
