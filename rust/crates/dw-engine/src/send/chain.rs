//! Dash Core's mempool chain limits for a payment that spends unconfirmed
//! coins (owner ruling 2026-12-12). A node refuses a transaction with more
//! than [`ANCESTOR_LIMIT`] unconfirmed ancestors counting itself, or whose
//! ancestors' unconfirmed descendants would pass [`DESCENDANT_LIMIT`], or
//! either set's size past 101 kvB (Dash Core policy/policy.h
//! `DEFAULT_ANCESTOR_LIMIT`, `DEFAULT_DESCENDANT_LIMIT`,
//! `DEFAULT_ANCESTOR_SIZE_LIMIT_KVB`, `DEFAULT_DESCENDANT_SIZE_LIMIT_KVB`).
//! Core's wallet checks the same before it broadcasts
//! (`-walletrejectlongchains`, wallet/spend.cpp `CreateTransactionInternal`).
//!
//! SPV sees no mempool: the chain is counted over the wallet's history, its
//! transactions in no block and not abandoned. An unconfirmed ancestor that
//! is not the wallet's (a sender's own unconfirmed parents) is not seen, so
//! the count is a lower bound for coins received from others.

use std::collections::{BTreeSet, HashMap};

use dashcore::Txid;

use crate::history::TxEntry;

/// Dash Core `DEFAULT_ANCESTOR_LIMIT`: a transaction and its unconfirmed
/// ancestors.
pub(crate) const ANCESTOR_LIMIT: usize = 25;
/// Dash Core `DEFAULT_DESCENDANT_LIMIT`: an unconfirmed transaction and its
/// unconfirmed descendants.
const DESCENDANT_LIMIT: usize = 25;
/// Dash Core `DEFAULT_ANCESTOR_SIZE_LIMIT_KVB` and
/// `DEFAULT_DESCENDANT_SIZE_LIMIT_KVB`, in bytes.
const CHAIN_SIZE_LIMIT: usize = 101_000;
/// The smallest payment a coin can fund: one P2PKH input, one output.
pub(crate) const SMALLEST_SPEND: usize = 8 + 1 + 148 + 1 + 34;

/// The wallet's transactions that are in no block and not abandoned, with
/// their sizes and children: what a node's mempool holds of the wallet's.
pub(crate) struct Unmined {
    size: HashMap<Txid, usize>,
    parents: HashMap<Txid, BTreeSet<Txid>>,
    children: HashMap<Txid, BTreeSet<Txid>>,
}

impl Unmined {
    pub(crate) fn of(txs: &HashMap<Txid, TxEntry>) -> Self {
        let live = |e: &TxEntry| e.context.block_info().is_none() && !e.is_abandoned();
        let size: HashMap<Txid, usize> = (txs.iter())
            .filter(|(_, e)| live(e))
            .map(|(t, e)| (*t, dashcore::consensus::encode::serialize(&e.tx).len()))
            .collect();
        let mut parents: HashMap<Txid, BTreeSet<Txid>> = HashMap::new();
        let mut children: HashMap<Txid, BTreeSet<Txid>> = HashMap::new();
        for t in size.keys() {
            for i in &txs[t].tx.input {
                let p = i.previous_output.txid;
                if size.contains_key(&p) {
                    parents.entry(*t).or_default().insert(p);
                    children.entry(p).or_default().insert(*t);
                }
            }
        }
        Self {
            size,
            parents,
            children,
        }
    }

    /// `from` and every unmined transaction reachable from it through
    /// `next` (parents or children), of those the wallet holds.
    fn closure(
        &self,
        from: impl IntoIterator<Item = Txid>,
        next: &HashMap<Txid, BTreeSet<Txid>>,
    ) -> BTreeSet<Txid> {
        let mut seen = BTreeSet::new();
        let mut todo: Vec<Txid> = from
            .into_iter()
            .filter(|t| self.size.contains_key(t))
            .collect();
        while let Some(t) = todo.pop() {
            if seen.insert(t) {
                todo.extend(next.get(&t).into_iter().flatten().copied());
            }
        }
        seen
    }

    /// The unmined transactions no block can ever mine: an asset unlock
    /// past its expiry window ([`crate::tx_actions::unlock_minable`] at
    /// `tip`), and every unmined transaction built on one. A payment built
    /// on them could never confirm either.
    pub(crate) fn never_minable(&self, txs: &HashMap<Txid, TxEntry>, tip: u32) -> BTreeSet<Txid> {
        use dashcore::blockdata::transaction::special_transaction::TransactionType;
        let roots = (self.size.keys()).filter(|t| {
            let tx = &txs[*t].tx;
            tx.tx_type() == TransactionType::AssetUnlock
                && !crate::tx_actions::unlock_minable(tx, false, tip)
        });
        self.closure(roots.copied(), &self.children)
    }

    fn total(&self, set: &BTreeSet<Txid>) -> usize {
        set.iter().map(|t| self.size[t]).sum()
    }

    /// Whether a transaction of `size` bytes spending outputs of `parents`
    /// stays within the mempool's chain limits.
    pub(crate) fn fits(&self, parents: impl IntoIterator<Item = Txid>, size: usize) -> bool {
        let ancestors = self.closure(parents, &self.parents);
        if ancestors.len() + 1 > ANCESTOR_LIMIT || self.total(&ancestors) + size > CHAIN_SIZE_LIMIT
        {
            return false;
        }
        ancestors.iter().all(|a| {
            let descendants = self.closure([*a], &self.children);
            descendants.len() < DESCENDANT_LIMIT
                && self.total(&descendants) + size <= CHAIN_SIZE_LIMIT
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dashcore::{OutPoint, Transaction, TxIn, TxOut};
    use key_wallet::transaction_checking::TransactionContext;

    fn entry(parent: Option<Txid>, seed: u8) -> (Txid, TxEntry) {
        let tx = Transaction {
            version: 2,
            lock_time: 0,
            input: vec![TxIn {
                previous_output: OutPoint::new(
                    parent.unwrap_or(Txid::from_byte_array([seed; 32])),
                    0,
                ),
                ..Default::default()
            }],
            output: vec![TxOut {
                value: 1_000 + u64::from(seed),
                script_pubkey: dashcore::ScriptBuf::new(),
            }],
            special_transaction_payload: None,
        };
        (
            tx.txid(),
            TxEntry {
                tx,
                context: TransactionContext::Mempool,
                instant_locked: false,
                first_seen: None,
                own_inputs: Default::default(),
                abandoned: false,
            },
        )
    }

    /// A chain of `n` unmined transactions, each spending the last; returns
    /// them and the txids in order.
    fn chain(n: usize) -> (HashMap<Txid, TxEntry>, Vec<Txid>) {
        let mut txs = HashMap::new();
        let mut order = Vec::new();
        for i in 0..n {
            let (t, e) = entry(order.last().copied(), i as u8);
            txs.insert(t, e);
            order.push(t);
        }
        (txs, order)
    }

    #[test]
    fn a_spend_at_the_end_of_24_unmined_transactions_fits_and_of_25_does_not() {
        let (txs, order) = chain(24);
        let unmined = Unmined::of(&txs);
        assert!(
            unmined.fits([order[23]], SMALLEST_SPEND),
            "24 ancestors and itself"
        );
        assert!(
            unmined.fits([Txid::from_byte_array([0xee; 32])], SMALLEST_SPEND),
            "a mined parent"
        );
        let (txs, order) = chain(25);
        assert!(
            !Unmined::of(&txs).fits([order[24]], SMALLEST_SPEND),
            "25 ancestors and itself"
        );
    }

    #[test]
    fn a_mined_or_abandoned_ancestor_does_not_count() {
        let (mut txs, order) = chain(26);
        let unmined = Unmined::of(&txs);
        assert!(!unmined.fits([order[25]], SMALLEST_SPEND));
        txs.get_mut(&order[0]).unwrap().abandoned = true;
        txs.get_mut(&order[1]).unwrap().abandoned = true;
        assert!(
            Unmined::of(&txs).fits([order[25]], SMALLEST_SPEND),
            "two abandoned"
        );
        txs.get_mut(&order[0]).unwrap().abandoned = false;
        txs.get_mut(&order[1]).unwrap().abandoned = false;
        txs.get_mut(&order[0]).unwrap().context =
            TransactionContext::InBlock(key_wallet::transaction_checking::BlockInfo::new(
                10,
                dashcore::BlockHash::from_byte_array([1; 32]),
                0,
            ));
        assert!(
            !Unmined::of(&txs).fits([order[25]], SMALLEST_SPEND),
            "one mined: 25 left"
        );
    }

    /// A transaction spending output `vout` of `parent`.
    fn child(parent: Txid, vout: u32) -> (Txid, TxEntry) {
        let (_, mut e) = entry(Some(parent), vout as u8);
        e.tx.input[0].previous_output.vout = vout;
        (e.tx.txid(), e)
    }

    #[test]
    fn an_ancestor_with_too_many_descendants_refuses() {
        // A root with 23 children, then a 24th: a spend of the root's
        // output would give it 25, then 26, in its descendant set.
        let (root, root_entry) = entry(None, 200);
        let mut txs = HashMap::from([(root, root_entry)]);
        txs.extend((1..=23).map(|v| child(root, v)));
        assert!(
            Unmined::of(&txs).fits([root], SMALLEST_SPEND),
            "root, 23 children and this"
        );
        txs.extend([child(root, 24)]);
        assert!(
            !Unmined::of(&txs).fits([root], SMALLEST_SPEND),
            "root, 24 children and this"
        );
    }

    #[test]
    fn the_size_limit_counts_the_new_transaction() {
        let (txs, order) = chain(1);
        let unmined = Unmined::of(&txs);
        assert!(unmined.fits([order[0]], CHAIN_SIZE_LIMIT - 200));
        assert!(!unmined.fits([order[0]], CHAIN_SIZE_LIMIT));
    }
}
