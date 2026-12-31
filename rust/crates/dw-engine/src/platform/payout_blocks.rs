//! The blocks of the payouts to contacts from the Platform and the Shielded
//! balance. The scan watches the contacts' addresses, but the history keeps no
//! record that pays only them: the block is noted on the payout when it comes.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::str::FromStr;
use std::sync::Arc;

use dashcore::{BlockHash, ScriptBuf};
use dw_appdb::{AppDb, AppDbError, local_scope};
use platform_wallet::events::WalletEvent;

use super::payment_locks::row_address;
use crate::{NetworkSession, WalletId};

/// Setting (scope [`local_scope`]): the block of the payout this names, as
/// `height:hash`.
const BLOCK_PREFIX: &str = "payout_block:";
/// Setting (scope [`local_scope`]): the time of the chain's tip when the payout
/// this names was first looked at as sent and in no block.
const SEEN_PREFIX: &str = "payout_seen:";

/// An output to a contact, in a block.
pub(crate) type PaidInBlock = (ScriptBuf, u32, BlockHash);

/// The outputs of `event`'s blocks that pay a contact.
pub(crate) fn paid_in_blocks(event: &WalletEvent) -> Vec<PaidInBlock> {
    let records = match event {
        WalletEvent::TransactionDetected { record, .. } => vec![&**record],
        WalletEvent::BlockProcessed {
            inserted, updated, ..
        } => inserted.iter().chain(updated).collect(),
        _ => return Vec::new(),
    };
    (records.into_iter())
        .filter(|r| r.account_type.is_contact_owned())
        .filter_map(|r| Some((r, r.context.block_info()?)))
        .flat_map(|(r, block)| {
            let at = (block.height(), block.block_hash());
            (r.transaction.output.iter()).map(move |o| (o.script_pubkey.clone(), at.0, at.1))
        })
        .collect()
}

/// The block noted on each payout of the wallet, by its reference.
pub(super) fn noted(
    db: &AppDb,
    wallet: &str,
) -> Result<HashMap<String, (u32, BlockHash)>, AppDbError> {
    let rows = db.settings_with_prefix(&local_scope(wallet), BLOCK_PREFIX)?;
    Ok((rows.into_iter())
        .filter_map(|(key, value)| {
            let (height, hash) = value.split_once(':')?;
            let block = (height.parse().ok()?, BlockHash::from_str(hash).ok()?);
            Some((key.strip_prefix(BLOCK_PREFIX)?.to_owned(), block))
        })
        .collect())
}

/// The chain's time since which each payout of `open`, sent and in no block, is
/// known as such: noted now, at `tip`, for one that is new to it.
pub(super) fn sent_since(
    db: &AppDb,
    wallet: &str,
    open: Vec<String>,
    tip: Option<u64>,
) -> Result<HashMap<String, u64>, AppDbError> {
    let scope = local_scope(wallet);
    let known: HashMap<String, String> = db
        .settings_with_prefix(&scope, SEEN_PREFIX)?
        .into_iter()
        .collect();
    let mut since = HashMap::new();
    for reference in open {
        let key = format!("{SEEN_PREFIX}{reference}");
        let seen = known.get(&key).and_then(|at| at.parse().ok());
        if let (None, Some(tip)) = (seen, tip) {
            db.set_setting(&scope, &key, Some(&tip.to_string()))?;
        }
        if let Some(at) = seen.or(tip) {
            since.insert(reference, at);
        }
    }
    Ok(since)
}

impl NetworkSession {
    /// Hands the hub what notes the blocks of payouts, on the runtime.
    pub(crate) fn attach_payout_blocks(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        let rt = self.rt.clone();
        self.hub.attach_payout_blocks(Box::new(move |id, paid| {
            let weak = weak.clone();
            #[cfg(test)]
            let running = weak.upgrade().map(|s| s.hub.reread_started());
            rt.spawn(async move {
                if let Some(session) = weak.upgrade() {
                    session.note_payout_blocks(id, paid).await;
                }
                #[cfg(test)]
                drop(running);
            });
        }));
    }

    /// Notes the blocks of `paid` on the payouts they pay. A block noted
    /// earlier stays while the chain has it.
    async fn note_payout_blocks(&self, id: WalletId, paid: Vec<PaidInBlock>) {
        let network = self.network.core_network();
        let wallet = id.to_string();
        let read = self.appdb_op({
            let wallet = wallet.clone();
            move |db| {
                let rows = db.dp_contact_payouts(&wallet)?;
                let blocks: Vec<(String, String)> = (rows.iter())
                    .filter_map(|row| {
                        let script = row_address(row, network)?.script_pubkey();
                        let (_, height, hash) = paid.iter().find(|(s, ..)| *s == script)?;
                        Some((row.reference.clone(), format!("{height}:{hash}")))
                    })
                    .collect();
                let noted = match blocks.is_empty() {
                    true => HashMap::new(),
                    false => noted(db, &wallet)?,
                };
                Ok((blocks, noted))
            }
        });
        let written = async {
            let (blocks, noted) = read.await?;
            if blocks.is_empty() {
                return Ok(());
            }
            let stays = self.noted_where(noted, |now, hash| now == Some(hash)).await;
            self.appdb_op(move |db| {
                for (reference, block) in blocks {
                    if !stays.contains(&reference) {
                        let key = format!("{BLOCK_PREFIX}{reference}");
                        db.set_setting(&local_scope(&wallet), &key, Some(&block))?;
                    }
                }
                Ok(())
            })
            .await
        };
        if let Err(error) = written.await {
            tracing::warn!(wallet_id = %id, %error, "a payout's block was not noted");
        }
    }

    /// Those of `noted` whose block the header chain has, or whose header
    /// isn't read yet.
    pub(super) async fn still_in_blocks(
        &self,
        noted: HashMap<String, (u32, BlockHash)>,
    ) -> HashSet<String> {
        self.noted_where(noted, |now, hash| now.is_none_or(|now| now == hash))
            .await
    }

    /// Those of `noted` of which `keep` says so, asked with the header the
    /// chain has at that height and the block noted.
    async fn noted_where(
        &self,
        noted: HashMap<String, (u32, BlockHash)>,
        keep: impl Fn(Option<&BlockHash>, &BlockHash) -> bool,
    ) -> HashSet<String> {
        let heights: BTreeSet<u32> = noted.values().map(|(height, _)| *height).collect();
        let headers = self.hub.header_hashes(heights).await;
        (noted.into_iter())
            .filter(|(_, (height, hash))| keep(headers.get(height), hash))
            .map(|(reference, _)| reference)
            .collect()
    }
}
