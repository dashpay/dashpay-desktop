//! Fundings that signed and never sent a lock (E0-04 §2a.5 row 4).
//!
//! A released signature leaves a funding step `MaybeSent`: its lock's
//! coins are held, and the wallet's next funding is refused. Two pieces of
//! evidence settle such a step `NotSent` with no self-spend:
//!
//! - **The library's definite refusal, as the call ends**
//!   ([`CallPermit::finish_funded`]). `TransactionBroadcast` means the
//!   broadcaster took nothing (at the pin: SPV not started, or no peer
//!   connected, both checked before any hand-off), the lock's row is
//!   deleted and its inputs are free (platform-wallet `build.rs`, "the
//!   definite-rejection contract"). It counts only when the wallet, read
//!   again, tracks none of the step's locks, in memory or on disk: a row
//!   left behind would be sent by the next catch-up.
//! - **The chain, later** ([`NetworkSession::settle_unsent_fundings`]), for
//!   a step an earlier process left: refused by a build that did not read
//!   the refusal, or killed between the lock's record and its row. The
//!   wallet tracks no such lock and never saw its transaction, every coin
//!   it spends is still unspent, and the synced chain is a day past the
//!   signature ([`UNTRACKED_FOR`]). A lock any peer took is mined within
//!   minutes, and the wallet, whose scan has reached the tip, would have
//!   found it. Or another ChainLocked transaction spent one of its coins, so
//!   it can never confirm: one the history holds, or one that pays nothing to
//!   the wallet, which only the store's block spends name.
//!
//! A step whose call was killed between its first signature and its lock's
//! record names no lock, so it holds no coin, but it too refuses every
//! later funding of its kind, and Repair has nothing to settle it with.
//! The library sends a lock after it stored it, which records it, so
//! nothing of such a call was sent, but for one path at the pin: a wallet
//! that leaves the library between the two (E0-04 §2a.7, "The release
//! boundary"). So the next funding passes the step once the synced chain
//! is an hour past the signature ([`UNRECORDED_FOR`]), DEC-197's rule for a
//! registration without its question: a lock sent that way is mined by
//! then and found by the scan, which lists an add or a shield as unfinished,
//! and a top-up once Platform proves it unused (`restored_locks.rs`).
//!
//! The chain settles no registration's lock, which has its own rules
//! (DEC-197, DP1-02 §8.1): its row names it, and the user starts past it. A
//! top-up's it settles only by a ChainLocked spend of its coins, which leaves
//! Repair nothing to spend either; time alone leaves it to Repair.
//!
//! The wait is measured in block times from the release's own, which is
//! bounded by the tip's when it is written (`LeaseTable::release_time`). A
//! release an older build wrote is the device clock's alone.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use dashcore::blockdata::transaction::special_transaction::TransactionPayload;
use dashcore::{OutPoint, TxIn, Txid};
use key_wallet::wallet::ManagedWalletInfo;
use platform_wallet::changeset::{
    AssetLockChangeSet, PlatformWalletChangeSet, PlatformWalletPersistence,
};
use platform_wallet::{AssetLockFundingType, AssetLockStatus, TrackedAssetLock};

use super::FlowOutcome;
use super::call::CallPermit;
use super::fence::{CallStepStatus, JournalState};
use super::mode_b::funding_status;
use super::table::{Inner, LeaseTable};
use crate::coins::UnsettledSpend;
use crate::platform::flows::DispatchState;
use crate::platform::registration_flow::{FundError, wallet_synced};
use crate::tx_actions::waits_for_a_start;
use crate::{EngineError, NetworkSession, PlatformChange, WalletId};

/// How long the synced chain has to be past the signature of a lock the
/// wallet neither tracks nor saw before its coins are free.
const UNTRACKED_FOR: u64 = 24 * 60 * 60;

/// The same for a call that recorded no lock, which holds no coin.
const UNRECORDED_FOR: u64 = 60 * 60;

/// How often [`NetworkSession::watch_unsent_fundings`] looks for such a
/// step, an in-memory read, and the longest it leaves one it could not
/// settle before it asks the chain again.
const LOOK: Duration = Duration::from_secs(60);
const ASK_AGAIN: Duration = Duration::from_secs(60 * 60);

/// Whether `spent` names another spender of one of `inputs`, the coins of `lock`.
fn overtaken<'a>(
    spent: &HashMap<OutPoint, Txid>,
    lock: Txid,
    inputs: impl IntoIterator<Item = &'a OutPoint>,
) -> bool {
    (inputs.into_iter()).any(|i| spent.get(i).is_some_and(|by| *by != lock))
}

/// A funding step that may read `NotSent` on the evidence of the module
/// doc, as the journal holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UnsentStep {
    pub(crate) step: String,
    /// When its call was about to release its first signature (UNIX
    /// seconds).
    released_at: u64,
    /// The locks it signed, with their inputs; none when its call was cut
    /// short before the record.
    locks: Vec<(Txid, Vec<OutPoint>)>,
    /// Its call ended definitely unsent, and the journal's `NotSent` row
    /// failed: only the write is missing.
    owed: bool,
}

impl CallPermit {
    /// The locks this funding call signed, when the library refused to send
    /// (`funded`) and nothing of them is left to send (module doc).
    pub(crate) async fn refused_locks<T>(
        &self,
        funded: &Result<T, FundError>,
    ) -> Option<Vec<Txid>> {
        if !matches!(funded, Err(FundError::Rejected(_))) {
            return None;
        }
        let (table, wallet, step) = self.funding_step()?;
        let locks = table.signed_lock_txids(wallet, step);
        (!locks.is_empty() && table.untracked(wallet, &locks).await).then_some(locks)
    }

    /// Ends a funding call whose library call returned `funded`: definitely
    /// unsent, its coins free, when [`Self::refused_locks`] says so.
    pub(crate) async fn finish_funded<T>(self, funded: &Result<T, FundError>) -> FlowOutcome {
        if self.refused_locks(funded).await.is_some() {
            self.abort_unsent();
        }
        self.finish(funded.is_ok())
    }
}

/// `step` of `wallet` as an [`UnsentStep`] (J).
fn unsent_step(i: &Inner, wallet: WalletId, step: &str) -> Option<UnsentStep> {
    let key = (wallet, step.to_owned());
    let info = i.fence.call_step_info(&wallet, step);
    if !matches!(info.status, CallStepStatus::Marked { .. }) || i.fence.call_busy(&key) {
        return None;
    }
    let locks = i.fence.signed_locks(&wallet, step);
    let found = UnsentStep {
        step: step.to_owned(),
        released_at: info.released?,
        locks: locks.iter().map(|l| (l.txid, l.inputs.clone())).collect(),
        owed: i.fence.call_ended_unsent(&key),
    };
    if found.owed {
        return Some(found);
    }
    // A call of this process may have outlived its permit, a self-spend is
    // Repair's to settle, and an unflagged marker names no lock.
    let ended = (i.fence.ended_funding.iter()).any(|f| f.wallet == wallet && f.step == step);
    (info.durable_record
        && !step.starts_with("registration/")
        && !ended
        && info.self_spends.is_empty()
        && locks.iter().all(|l| l.durable)
        && funding_status(i, wallet, step) == Some(DispatchState::MaybeSent))
    .then_some(found)
}

impl LeaseTable {
    /// Whether the wallet tracks none of `locks`, in memory (read again)
    /// or on disk; `false` when either cannot be read.
    async fn untracked(self: &Arc<Self>, wallet: WalletId, locks: &[Txid]) -> bool {
        let Some(source) = self.tracked.get().cloned() else {
            return false;
        };
        if !self.refresh_funding(wallet).await || self.tracks_any(wallet, locks) {
            return false;
        }
        for lock in locks {
            if source.stored(wallet, *lock).await != Some(false) {
                return false;
            }
        }
        true
    }

    /// The wallet's funding steps that may turn out unsent.
    pub(crate) fn unsent_steps(&self, wallet: WalletId) -> Vec<UnsentStep> {
        self.with_j(|i, _| {
            if i.fence.journal != JournalState::Ready {
                return Vec::new();
            }
            (i.fence.funding_steps_of(&wallet).iter())
                .filter_map(|s| unsent_step(i, wallet, s))
                .collect()
        })
    }

    /// Resolves `found` `NotSent`, unless it changed since it was read.
    async fn settle_unsent(self: &Arc<Self>, wallet: WalletId, found: &UnsentStep) -> bool {
        let begun = self.with_j(|i, _| {
            unsent_step(i, wallet, &found.step).as_ref() == Some(found)
                && i.fence.begin_unsent(wallet, &found.step)
        });
        if !begun {
            return false;
        }
        let (table, step) = (Arc::clone(self), found.step.clone());
        self.rt
            .spawn_blocking(move || table.resolve_call_not_sent(wallet, &step))
            .await
            .unwrap_or(false)
    }
}

impl NetworkSession {
    /// Settles the wallet's fundings an earlier process left possibly sent
    /// that the synced chain shows were not (module doc), so their coins
    /// come back and the next funding goes through.
    pub(crate) async fn settle_unsent_fundings(&self, wallet: WalletId) {
        // The library may have dropped a step's lock since the last read.
        let standing = (self.leases).with_j(|i, _| !i.fence.funding_steps_of(&wallet).is_empty());
        if !standing {
            return;
        }
        if let Err(e) = self.drop_overtaken_locks(wallet).await {
            tracing::warn!(wallet_id = %wallet, error = %e, "could not check the locks another payment may have overtaken");
        }
        if !self.leases.refresh_funding(wallet).await {
            return;
        }
        for found in self.leases.unsent_steps(wallet) {
            let unsent = found.owed
                || self.never_sent(wallet, &found).await.unwrap_or_else(|e| {
                    tracing::warn!(step = found.step, error = %e, "could not check a funding of unknown outcome");
                    false
                });
            if unsent && self.leases.settle_unsent(wallet, &found).await {
                tracing::info!(wallet_id = %wallet, step = found.step, "a funding was never sent: its coins are free");
                self.hub.pump.mark_platform(
                    wallet,
                    [PlatformChange::PlatformAddresses, PlatformChange::Shielded],
                );
            }
        }
    }

    /// Drops each unproved lock one of whose coins another final transaction
    /// spent, as the library does while it holds the lock's payment
    /// (`remove_tracked_asset_locks_for_swept`). It no longer holds a stopped
    /// one, or one of an earlier run, and would keep the lock, which refuses
    /// the next, for good.
    pub(crate) async fn drop_overtaken_locks(&self, wallet: WalletId) -> Result<(), EngineError> {
        let unproved = |l: &TrackedAssetLock| {
            l.proof.is_none()
                && matches!(
                    l.status,
                    AssetLockStatus::Built | AssetLockStatus::Broadcast
                )
                && matches!(
                    l.funding_type,
                    AssetLockFundingType::IdentityTopUp
                        | AssetLockFundingType::AssetLockAddressTopUp
                        | AssetLockFundingType::AssetLockShieldedAddressTopUp
                )
        };
        let handle = self.wallet(&wallet).await?;
        let coins: HashSet<OutPoint> = {
            let info = crate::wallet_read::info_of(&handle).await?;
            let locks = info.tracked_asset_locks.values().filter(|l| unproved(l));
            (locks.flat_map(|l| &l.transaction.input))
                .map(|i| i.previous_output)
                .collect()
        };
        if coins.is_empty() {
            return Ok(());
        }
        let spent = self.finally_spent(wallet, &handle, &coins).await.by;
        if spent.is_empty() {
            return Ok(());
        }
        // The store takes a removal while another funding call has signed and
        // not recorded its lock for that lock lost: such a call holds the fence.
        let Some(_fence) = self.try_coin_fence(wallet).await? else {
            return Ok(());
        };
        let store = Arc::clone(&self.live()?.store);
        let manager = self.manager()?;
        // It is looked at again at the next funding.
        let Ok(_writes) = self.event_writes(&manager).await else {
            return Ok(());
        };
        let mut info = crate::wallet_read::info_mut_of(&handle).await?;
        let removed: BTreeSet<OutPoint> = (info.tracked_asset_locks.values())
            .filter(|l| {
                let inputs = l.transaction.input.iter().map(|i| &i.previous_output);
                unproved(l) && overtaken(&spent, l.out_point.txid, inputs)
            })
            .map(|l| l.out_point)
            .collect();
        if removed.is_empty() {
            return Ok(());
        }
        tracing::info!(wallet_id = %wallet, ?removed, "another payment spent these locks' coins");
        let changes = PlatformWalletChangeSet {
            asset_locks: Some(AssetLockChangeSet {
                removed: removed.clone(),
                ..Default::default()
            }),
            ..Default::default()
        };
        (store.store(wallet.0, changes)).map_err(|e| EngineError::Storage(e.to_string()))?;
        (info.tracked_asset_locks).retain(|at, _| !removed.contains(at));
        Ok(())
    }

    /// The chain's evidence that no lock of `found` was sent, or that none
    /// can confirm (module doc).
    async fn never_sent(&self, wallet: WalletId, found: &UnsentStep) -> Result<bool, EngineError> {
        if !wallet_synced(self, wallet) || self.replay_guard(wallet, 0).await.is_err() {
            return Ok(false);
        }
        // The headers run ahead of the wallet's scan after a sleep: its coins
        // are then as old as the scan.
        let scanned = (self.hub.wallet_state(&wallet)).map_or(0, |s| s.synced_height);
        let tip = {
            let tracker = self.hub.tracker();
            tracker.tip_height().zip(tracker.current_tip_time())
        };
        let Some((_, tip_time)) = tip.filter(|(height, _)| scanned >= *height) else {
            return Ok(false);
        };
        let past = |wait: u64| {
            let due = found.released_at.saturating_add(wait);
            crate::events::unix_now() >= due && tip_time >= due
        };
        if found.locks.is_empty() {
            return Ok(past(UNRECORDED_FOR));
        }
        let txids: Vec<Txid> = found.locks.iter().map(|(t, _)| *t).collect();
        if !self.leases.untracked(wallet, &txids).await {
            return Ok(false);
        }
        let handle = self.wallet(&wallet).await?;
        let coins = (found.locks.iter())
            .flat_map(|(_, inputs)| inputs.iter().copied())
            .collect();
        let spent = self.finally_spent(wallet, &handle, &coins).await.by;
        let open: Vec<_> = (found.locks.iter())
            .filter(|(lock, inputs)| !overtaken(&spent, *lock, inputs))
            .collect();
        if open.is_empty() {
            return Ok(true);
        }
        let seen = |lock: &Txid| self.hub.history.get(&wallet, lock).is_some();
        if found.step.starts_with("topup/")
            || !past(UNTRACKED_FOR)
            || open.iter().any(|(lock, _)| seen(lock))
        {
            return Ok(false);
        }
        let fence = self.coin_fence(wallet).await?;
        let snapshot = self.coin_snapshot(&fence, &handle).await?;
        drop(fence);
        let unspent = |o: &OutPoint| {
            (snapshot.coins.iter()).any(|c| c.utxo.outpoint == *o && c.utxo.is_confirmed)
        };
        Ok(open.iter().all(|(_, inputs)| inputs.iter().all(unspent)))
    }

    /// Whether giving up `lock` frees a coin that then stays out of the balance
    /// until the next start ([`waits_for_a_start`]). What is built on its change
    /// goes too.
    fn frees_uncounted_coin(
        &self,
        wallet: WalletId,
        core: &ManagedWalletInfo,
        spent: &HashMap<OutPoint, Txid>,
        lock: Txid,
    ) -> bool {
        self.hub.history.read(&wallet, |txs| {
            let mut going = HashSet::from([lock]);
            loop {
                let built = |i: &TxIn| going.contains(&i.previous_output.txid);
                let more: Vec<Txid> = (txs.iter())
                    .filter(|(t, e)| !going.contains(*t) && !e.is_abandoned())
                    .filter(|(_, e)| e.tx.input.iter().any(built))
                    .map(|(t, _)| *t)
                    .collect();
                if more.is_empty() {
                    break;
                }
                going.extend(more);
            }
            let freed = (going.iter().filter_map(|t| txs.get(t)))
                .flat_map(|e| e.tx.input.iter().map(|i| i.previous_output))
                .filter(|c| !spent.contains_key(c));
            waits_for_a_start(core, freed)
        })
    }

    /// Abandons each asset lock payment one of whose coins another final
    /// transaction spent: it can never confirm, and the coins the other one left
    /// come back. Activity's own abandon decides and does it, so a payment that
    /// is mined, InstantSend-locked or funds a lock still tracked stays. So does
    /// one whose freed coin would not be counted before the next start, which
    /// gives it up then ([`Self::frees_uncounted_coin`]). The caller holds the
    /// session's guard. What is built on its change goes with it, as with any
    /// abandon: it can't confirm either.
    async fn abandon_overtaken_payments(self: &Arc<Self>, wallet: WalletId) {
        let mut locks: Vec<(Txid, Vec<OutPoint>)> = self.hub.history.read(&wallet, |txs| {
            (txs.iter())
                .filter(|(_, e)| {
                    matches!(
                        e.tx.special_transaction_payload,
                        Some(TransactionPayload::AssetLockPayloadType(_))
                    ) && e.unsettled_spend() == Some(UnsettledSpend::Mempool)
                })
                .map(|(txid, e)| {
                    (
                        *txid,
                        e.tx.input.iter().map(|i| i.previous_output).collect(),
                    )
                })
                .collect()
        });
        if locks.is_empty() {
            return;
        }
        let unread = |error: EngineError| {
            tracing::warn!(wallet_id = %wallet, %error, "could not look for overtaken payments");
        };
        let handle = match self.wallet(&wallet).await {
            Ok(handle) => handle,
            Err(e) => return unread(e),
        };
        let tip = match self.live() {
            Ok(live) => match crate::tx_actions::chain_tip(&handle, &live.store).await {
                Ok(tip) => tip,
                Err(e) => return unread(e),
            },
            Err(e) => return unread(e),
        };
        let Some(tip) = tip else {
            return;
        };
        {
            let refused = crate::platform::runtime::guard(&self.hub.refused_abandons);
            if let Some((at, refused)) = refused.get(&wallet)
                && *at == tip
            {
                locks.retain(|(txid, _)| !refused.contains(txid));
            }
        }
        match crate::wallet_read::info_of(&handle).await {
            Ok(info) => locks
                .retain(|(txid, _)| !(info.tracked_asset_locks.keys()).any(|at| at.txid == *txid)),
            Err(e) => return unread(e),
        }
        if locks.is_empty() {
            return;
        }
        let coins = (locks.iter())
            .flat_map(|(_, inputs)| inputs.iter().copied())
            .collect();
        let spent = self.finally_spent(wallet, &handle, &coins).await.by;
        match crate::wallet_read::info_of(&handle).await {
            Ok(info) => locks.retain(|(txid, inputs)| {
                overtaken(&spent, *txid, inputs)
                    && !self.frees_uncounted_coin(wallet, &info.core_wallet, &spent, *txid)
            }),
            Err(e) => return unread(e),
        }
        // Asked for again only once the chain has moved on.
        let stays = |txid: Txid| {
            let mut refused = crate::platform::runtime::guard(&self.hub.refused_abandons);
            let kept = (refused.remove(&wallet)).filter(|(at, _)| *at == tip);
            let mut kept = kept.map_or_else(HashSet::new, |(_, kept)| kept);
            kept.insert(txid);
            refused.insert(wallet, (tip, kept));
        };
        for (txid, _) in locks {
            // Checked again under the lock that applies it.
            match self.abandon_or_wait(wallet, txid, Some(&spent), None).await {
                Ok(false) => stays(txid),
                Ok(true) => {
                    tracing::info!(wallet_id = %wallet, %txid, "a payment another one overtook is abandoned");
                }
                Err(
                    e @ (EngineError::TxActionRefused(_)
                    | EngineError::RescanInProgress
                    | EngineError::StoreBehind
                    | EngineError::SpvNotRunning),
                ) => {
                    if matches!(e, EngineError::TxActionRefused(_)) {
                        stays(txid);
                    }
                    tracing::debug!(wallet_id = %wallet, %txid, error = %e, "an overtaken payment stays");
                }
                Err(e) => {
                    tracing::warn!(wallet_id = %wallet, %txid, error = %e, "could not abandon an overtaken payment");
                }
            }
        }
    }

    /// Runs [`Self::settle_unsent_fundings`] on every loaded wallet while the
    /// session lives, so the coins come back with nothing asked of the user.
    pub(crate) fn watch_unsent_fundings(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        self.rt.spawn(async move {
            let mut wait = LOOK;
            loop {
                tokio::time::sleep(wait).await;
                let Some(session) = weak.upgrade() else {
                    return;
                };
                let Ok(_op) = session.enter().await else {
                    return;
                };
                wait = match session.settle_every_unsent().await {
                    true => LOOK,
                    false => (wait * 2).min(ASK_AGAIN),
                };
            }
        });
    }

    /// Settles what it can on every loaded wallet, and gives up the payments
    /// that can never confirm; whether no step is left.
    /// The caller holds the session's guard ([`Self::enter`]).
    pub(crate) async fn settle_every_unsent(self: &Arc<Self>) -> bool {
        let Ok(manager) = self.manager() else {
            return true;
        };
        let mut none_left = self.leases.journal_ready();
        for id in manager.wallet_ids().await.into_iter().map(WalletId) {
            self.settle_unsent_fundings(id).await;
            self.abandon_overtaken_payments(id).await;
            none_left &= self.leases.unsent_steps(id).is_empty();
        }
        none_left
    }
}
