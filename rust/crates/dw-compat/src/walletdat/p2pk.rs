use std::collections::{HashMap, HashSet};
use std::str::FromStr;

use dashcore::blockdata::constants::MAX_MONEY;
use dashcore::consensus::deserialize_partial;
use dashcore::ecdsa::EcdsaSecretKey;
use dashcore::{OutPoint, Transaction};
use key_wallet::bip32::{ChildIndex, ChildNumber, DerivationPath, ExtendedPrivKey, ExtendedPubKey};

use super::{HdRoot, MAX_LEGACY_CHAIN_KEYS, Reader, SqliteWallet};
use crate::descriptor::strip_checksum;

/// A P2PK omission recorded by the source wallet, as of the saved file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum P2pkOmission {
    Duffs(u64),
    UnknownAmount,
}

const MAX_TRACKED_OUTPOINTS: usize = 1_000_000;
const NO_BLOCK: [u8; 32] = [0; 32];
const ABANDONED_HASH: [u8; 32] = {
    let mut hash = [0; 32];
    hash[0] = 1;
    hash
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Confirmed,
    Uncertain,
    Inactive,
}

/// Dash Core's CWalletTx state follows the consensus transaction and legacy Merkle branch.
fn state(mut record: Reader<'_>) -> Option<State> {
    let hash = record.hash256()?;
    let branch_len = usize::try_from(record.compact_size()?).ok()?;
    record.take(branch_len.checked_mul(32)?)?;
    let index = record.i32()?;
    Some(match (hash, index) {
        (NO_BLOCK, _) => State::Uncertain,
        (_, -1) => State::Inactive,
        (ABANDONED_HASH, _) => State::Uncertain,
        (_, 0..) => State::Confirmed,
        _ => State::Uncertain,
    })
}

struct Output {
    outpoint: OutPoint,
    public_key: Vec<u8>,
    value: u64,
    confirmed: bool,
}

#[derive(Default)]
pub(super) struct History {
    outputs: Vec<Output>,
    spends: HashMap<OutPoint, bool>,
    legacy_keys: HashSet<Vec<u8>>,
    incomplete: bool,
}

impl History {
    pub(super) fn add_record(&mut self, mut key: Reader<'_>, value: &[u8]) {
        if self.record(&mut key, value).is_none() {
            self.incomplete = true;
        }
    }

    fn record(&mut self, key: &mut Reader<'_>, value: &[u8]) -> Option<()> {
        let indexed_txid = key.hash256()?;
        let (tx, consumed) = deserialize_partial::<Transaction>(value).ok()?;
        let txid = tx.txid();
        if !key.is_empty() || txid.to_byte_array() != indexed_txid {
            return None;
        }
        let state = state(Reader::new(value.get(consumed..)?))?;
        if state == State::Inactive {
            return Some(());
        }
        let confirmed = state == State::Confirmed;
        for input in &tx.input {
            let outpoint = input.previous_output;
            if outpoint.is_null() {
                continue;
            }
            if let Some(spend) = self.spends.get_mut(&outpoint) {
                *spend |= confirmed;
            } else if self.spends.len() < MAX_TRACKED_OUTPOINTS {
                self.spends.insert(outpoint, confirmed);
            } else {
                self.incomplete = true;
            }
        }
        for (vout, output) in tx.output.iter().enumerate() {
            let Some(public_key) = output.script_pubkey.p2pk_pubkey_bytes() else {
                continue;
            };
            if output.value == 0 {
                continue;
            }
            if self.outputs.len() == MAX_TRACKED_OUTPOINTS {
                self.incomplete = true;
                break;
            }
            self.outputs.push(Output {
                outpoint: OutPoint::new(txid, vout as u32),
                public_key: public_key.to_vec(),
                value: output.value,
                confirmed,
            });
        }
        Some(())
    }

    pub(super) fn mark_legacy_keys(&mut self, keys: impl IntoIterator<Item = Vec<u8>>) {
        if self.outputs.is_empty() {
            return;
        }
        let candidates: HashSet<_> = self
            .outputs
            .iter()
            .map(|output| output.public_key.as_slice())
            .collect();
        self.legacy_keys.extend(
            keys.into_iter()
                .filter(|key| candidates.contains(key.as_slice())),
        );
    }

    pub(super) fn report(&self, wallet: &SqliteWallet, root: &HdRoot) -> Option<P2pkOmission> {
        let candidates: Vec<_> = self
            .outputs
            .iter()
            .filter(|output| self.spends.get(&output.outpoint) != Some(&true))
            .collect();
        if candidates.is_empty() {
            return None;
        }
        let descriptor_keys = if wallet.is_descriptor_wallet() {
            let wanted = candidates.iter().map(|o| o.public_key.as_slice()).collect();
            descriptor_keys(wallet, root, wanted)
        } else {
            HashSet::new()
        };
        let mut owned = HashSet::new();
        let mut total = Some(0u64);
        for output in candidates {
            if !self.legacy_keys.contains(&output.public_key)
                && !descriptor_keys.contains(output.public_key.as_slice())
            {
                continue;
            }
            if !owned.insert(output.outpoint)
                || !output.confirmed
                || self.spends.contains_key(&output.outpoint)
            {
                return Some(P2pkOmission::UnknownAmount);
            }
            total = total
                .and_then(|sum| sum.checked_add(output.value))
                .filter(|&sum| sum <= MAX_MONEY);
        }
        if owned.is_empty() {
            return None;
        }
        Some(match total {
            Some(duffs) if !self.incomplete => P2pkOmission::Duffs(duffs),
            _ => P2pkOmission::UnknownAmount,
        })
    }
}

fn descriptor_keys<'a>(
    wallet: &SqliteWallet,
    root: &HdRoot,
    mut wanted: HashSet<&'a [u8]>,
) -> HashSet<&'a [u8]> {
    let mut matched = HashSet::new();
    for descriptor in &wallet.descriptors {
        if wanted.is_empty() {
            break;
        }
        let Ok(body) = strip_checksum(&descriptor.descriptor) else {
            continue;
        };
        let Some(key_path) = body
            .strip_prefix("pk(")
            .or_else(|| body.strip_prefix("combo("))
            .and_then(|body| body.strip_suffix(')'))
        else {
            continue;
        };
        let key_path = key_path
            .strip_prefix('[')
            .and_then(|path| path.split_once(']'))
            .map_or(key_path, |(_, key)| key);
        let Some(key) = wallet
            .keys
            .iter()
            .find(|key| key.descriptor_id == descriptor.id)
        else {
            continue;
        };
        if dashcore::PublicKey::from_str(key_path).is_ok_and(|pk| pk.to_bytes() == key.pubkey) {
            matched.extend(wanted.take(key.pubkey.as_slice()));
        } else if key.pubkey == root.master_pubkey {
            let Some(chain) = descriptor_chain(root, key_path) else {
                continue;
            };
            let Ok(start) = u32::try_from(descriptor.range_start) else {
                continue;
            };
            let end = u32::try_from(descriptor.range_end)
                .unwrap_or(0)
                .min(MAX_LEGACY_CHAIN_KEYS);
            for index in start..end {
                let Ok(child) = ChildIndex::new(index)
                    .and_then(|index| chain.derive_pub(&[ChildNumber::Normal(index)]))
                else {
                    continue;
                };
                matched.extend(wanted.take(child.public_key.to_compressed().as_slice()));
                if wanted.is_empty() {
                    break;
                }
            }
        }
    }
    matched
}

fn descriptor_chain(root: &HdRoot, key_path: &str) -> Option<ExtendedPubKey> {
    let (key, path) = key_path.strip_suffix("/*")?.split_once('/')?;
    if key != root.external.key.as_str() {
        return None;
    }
    let xpub = ExtendedPubKey::from_str(key).ok()?;
    let path = DerivationPath::from_str(&format!("m/{}", path.replace('h', "'"))).ok()?;
    let master = ExtendedPrivKey {
        network: xpub.network,
        depth: xpub.depth,
        parent_fingerprint: xpub.parent_fingerprint,
        child_number: xpub.child_number,
        private_key: EcdsaSecretKey::from_bytes(&root.master_secret).ok()?,
        chain_code: xpub.chain_code,
    };
    master
        .derive_priv(&path)
        .ok()
        .map(|chain| ExtendedPubKey::from_priv(&chain))
}

#[cfg(test)]
mod tests {
    use dashcore::consensus::serialize;
    use dashcore::{PublicKey, ScriptBuf, TxIn, TxOut};

    use super::*;
    use crate::walletdat::read_bdb;

    fn add(history: &mut History, transaction: &Transaction, block: [u8; 32], index: i32) {
        let mut value = serialize(transaction);
        value.extend(block);
        value.push(0);
        value.extend(index.to_le_bytes());
        history.add_record(Reader::new(transaction.txid().as_byte_array()), &value);
    }

    #[test]
    fn reads_p2pk_spends_from_dash_core_regtest_backups() {
        for (kind, amount) in [
            ("ordinary", None),
            ("unspent", Some(50_000_000_000)),
            ("spent", None),
        ] {
            let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
                "../../../testdata/compat/walletdat/bdb_core24_p2pk_{kind}.dat"
            ));
            let wallet =
                crate::walletdat::read_for_import(&file, crate::walletdat::Container::BerkeleyDb)
                    .unwrap();
            let root = wallet.hd_root(None).unwrap();
            assert_eq!(
                wallet.p2pk_omission(&root),
                amount.map(P2pkOmission::Duffs),
                "{kind}"
            );
        }
    }

    #[test]
    fn supports_both_key_encodings_and_only_counts_live_unspent_outputs() {
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../testdata/compat/walletdat/bdb_core24_hd_plain.dat");
        let wallet = read_bdb(&file).unwrap();
        let root = wallet.hd_root(None).unwrap();
        let first = EcdsaSecretKey::from_bytes(&[1; 32]).unwrap().public_key();
        let second = EcdsaSecretKey::from_bytes(&[2; 32]).unwrap().public_key();
        let keys = [PublicKey::new(first), PublicKey::new_uncompressed(second)];
        let funding = Transaction {
            version: 1,
            lock_time: 0,
            input: vec![TxIn::default()],
            output: keys
                .iter()
                .enumerate()
                .map(|(index, key)| TxOut {
                    value: (index as u64 + 1) * 42,
                    script_pubkey: ScriptBuf::new_p2pk(key),
                })
                .collect(),
            special_transaction_payload: None,
        };
        let spend = Transaction {
            input: vec![TxIn {
                previous_output: OutPoint::new(funding.txid(), 1),
                ..Default::default()
            }],
            output: vec![TxOut {
                value: 83,
                script_pubkey: ScriptBuf::new(),
            }],
            ..funding.clone()
        };
        for (block, index, expected) in [
            ([3; 32], 1, P2pkOmission::Duffs(42)),
            ([3; 32], -1, P2pkOmission::Duffs(126)),
            (ABANDONED_HASH, -1, P2pkOmission::Duffs(126)),
            (NO_BLOCK, 0, P2pkOmission::UnknownAmount),
        ] {
            let mut history = History::default();
            add(&mut history, &spend, block, index);
            add(&mut history, &funding, [2; 32], 0);
            history.mark_legacy_keys(keys.iter().map(|key| key.to_bytes()));
            assert_eq!(history.report(&wallet, &root), Some(expected));
        }
        for (block, index, expected) in [
            ([2; 32], -1, None),
            (ABANDONED_HASH, -1, None),
            (NO_BLOCK, 0, Some(P2pkOmission::UnknownAmount)),
        ] {
            let mut history = History::default();
            add(&mut history, &funding, block, index);
            history.mark_legacy_keys(keys.iter().map(|key| key.to_bytes()));
            assert_eq!(history.report(&wallet, &root), expected);
        }
        let mut history = History::default();
        add(&mut history, &funding, [2; 32], 0);
        history.add_record(Reader::new(&[0; 32]), &[]);
        history.mark_legacy_keys(keys.iter().map(|key| key.to_bytes()));
        assert_eq!(
            history.report(&wallet, &root),
            Some(P2pkOmission::UnknownAmount)
        );
    }
}
