//! What sets a saved abandon of an asset lock aside: the network's word on that very
//! transaction. Either its InstantSend lock, heard in this session or stored as verified,
//! or a ChainLock that the SPV header chain proves for its own block. A stored context, a
//! height or what a fork left noted never does.
//!
//! Evidence that is missing (no header, no ChainLock applied yet, a store that did not
//! read) is not taken for an answer: the abandon stands for now, and the wallet's attempts
//! run again once more is known ([`SessionHub::evidence_may_come`]) or a peer connects.

use std::collections::BTreeSet;
use std::sync::{Mutex, PoisonError};

use dashcore::{BlockHash, Txid};

use crate::events::SessionHub;
use crate::{EngineError, NetworkSession, WalletId};

/// The wallets with an abandoned asset lock whose evidence is missing.
#[derive(Default)]
pub(crate) struct AwaitsEvidence {
    wallets: Mutex<BTreeSet<WalletId>>,
    /// Tests: holds the next look once it knows a lock, before it accepts it.
    #[cfg(test)]
    pub(crate) pause: Mutex<Option<std::sync::Arc<crate::coins::TestPause>>>,
}

impl AwaitsEvidence {
    fn wallets(&self) -> std::sync::MutexGuard<'_, BTreeSet<WalletId>> {
        self.wallets.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn note(&self, wallet: WalletId) {
        self.wallets().insert(wallet);
    }
}

impl SessionHub {
    /// More is known of the chain of `wallet`, or of every wallet's (`None`): an attempt
    /// that missed evidence runs again.
    pub(crate) fn evidence_may_come(&self, wallet: Option<WalletId>) {
        let Some(leases) = self.lease_table() else {
            return;
        };
        let wallets = {
            let mut waits = self.awaits_evidence.wallets();
            match wallet {
                Some(wallet) => waits.take(&wallet).into_iter().collect(),
                None => std::mem::take(&mut *waits),
            }
        };
        for wallet in wallets {
            leases.request_resume(Some(wallet));
        }
    }
}

impl NetworkSession {
    /// Whether the network settled the transaction `txid` of `wallet` (module doc).
    /// Where evidence is missing, [`SessionHub::evidence_may_come`] has it asked again.
    pub(crate) async fn network_settled(&self, wallet: WalletId, txid: Txid) -> bool {
        self.settled_by(wallet, txid).await.unwrap_or_else(|e| {
            tracing::warn!(wallet_id = %wallet, %txid, error = %e, "whether an asset lock is settled is read again later");
            self.hub.awaits_evidence.note(wallet);
            false
        })
    }

    async fn settled_by(&self, wallet: WalletId, txid: Txid) -> Result<bool, EngineError> {
        // One that a ChainLocked payment beat leaves the history, its lock stays heard.
        let listed = self.hub.history.read_wallet(&wallet, |h| {
            let entry = h.txs.get(&txid)?;
            if h.defeats.contains_key(&txid) {
                return None;
            }
            let block = (entry.context.is_chain_locked())
                .then(|| entry.context.block_info())
                .flatten()
                .map(|b| (b.height(), b.block_hash()));
            Some((h.session_locks.contains(&txid), block))
        });
        let Some((heard, block)) = listed else {
            return Ok(false);
        };
        if let Some(block) = block
            && self.in_its_chain(wallet, block).await?
        {
            return Ok(true);
        }
        if !heard && !self.lock_is_stored(wallet, txid).await? {
            return Ok(false);
        }
        #[cfg(test)]
        crate::coins::pause_at(&self.hub.awaits_evidence.pause).await;
        // Read only now: the looks above take time, and another payment can have its
        // coin by then.
        let (stands, taken) = self.hub.history.read_wallet(&wallet, |h| {
            let stands = h.txs.contains_key(&txid) && !h.defeats.contains_key(&txid);
            (stands, stands && h.spent_by_another(&txid))
        });
        if taken {
            // Only its own block tells which of the two counts.
            self.hub.awaits_evidence.note(wallet);
        }
        Ok(stands && !taken)
    }

    /// Whether the store holds a verified InstantSend lock of `txid`.
    async fn lock_is_stored(&self, wallet: WalletId, txid: Txid) -> Result<bool, EngineError> {
        let path = self.data_dir().join(crate::session::WALLET_DB_FILE);
        let read = move || crate::history_ops::verified_lock(&path, wallet, &txid);
        (tokio::task::spawn_blocking(read).await?)
            .map_err(|e| EngineError::Storage(format!("the lock of an asset lock: {e}")))
    }

    /// Whether the headers hold `block` at or below the wallet's ChainLock, which they
    /// hold too.
    async fn in_its_chain(
        &self,
        wallet: WalletId,
        block: (u32, BlockHash),
    ) -> Result<bool, EngineError> {
        let manager = self.manager()?;
        // Looked at once more after the note: the headers can come in between.
        for noted in [false, true] {
            let (proven, _) = self.block_proven_final(&manager, wallet, block).await;
            if proven.is_some() {
                return Ok(true);
            }
            let header = self.hub.header_hash(block.0).await;
            if header.is_some_and(|hash| hash != block.1) {
                break;
            }
            if !noted {
                self.hub.awaits_evidence.note(wallet);
            }
        }
        Ok(false)
    }
}
