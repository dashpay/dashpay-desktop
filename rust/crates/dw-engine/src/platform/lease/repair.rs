//! Repair's "Resolve stuck funding" (E0-04 §6.5, §2a.5, §16.10 C9; the
//! renderer's label still reads "send all coins to yourself"): Mode B's way
//! out of a funding that stays `MaybeSent` (or `WillBeSent` with no proof)
//! with no time bound, such as a lock whose row a power loss lost and that
//! a peer withholds.
//!
//! The self-spend is an engine `TxDraft` that spends coins of the funding
//! accounts (BIP44, BIP32, DashPay receiving: the accounts the library's
//! asset-lock builds fund from), "Which coins" below, among them an input
//! of every tracked `Built` and `Broadcast` asset lock of the step, to one
//! fresh receive address of the wallet, under the caller's `Spend` grant or
//! lease as any `TxDraft`. A lost lock spent some of those coins, so once
//! the self-spend is ChainLocked the lock can no longer confirm, and the
//! step's status derives `NotSent` ([`super::mode_b::derive_funding`]'s
//! first row), which emits `DispatchResolved(NotSent)`. Nothing here
//! declares `NotSent`: negative evidence (unspent inputs, a transaction
//! the wallet never saw) proves nothing (§6.5).
//!
//! **Order.** The draft is prepared (signed, its inputs reserved), then
//! its txid is recorded against the step's standing marker in the
//! journal's append-only `self_spend` table, with the input the signed
//! transaction spends of each lock a call of the step signed (its
//! provenance: without it the ChainLocked self-spend shows nothing, review
//! P2b r3 R3-01)
//! ([`LeaseTable::record_self_spend`](super::LeaseTable::record_self_spend)),
//! and only then broadcast. A record that fails releases the draft unsent.
//! After a restart the row loads with its marker and the wallet's ChainLock
//! is read again, so the step derives the same status; no `NotSent` row is
//! written, and the step's marker keeps standing (a new funding needs a
//! new draft, as for any resolved marker).
//!
//! **Which coins.** Coins of the funding accounts that consensus lets the
//! self-spend spend (mature, not frozen by key-wallet), picked by the
//! step's own lock rows:
//! - While one of them spent an unmixed coin: one unmixed coin of each lock
//!   (the one an earlier self-spend of the step took, if any), none for a
//!   lock another's already conflicts, and while those don't pay
//!   the fee, more of the wallet's unmixed coins, the largest first. No
//!   counted denomination (the mixed coins a restored wallet holds there):
//!   no funding of this app selects one, and joining one to unmixed coins
//!   would link them. A lock that also spent a denomination is conflicted
//!   through its unmixed input.
//! - When every one of them spent only denominations: one denomination of
//!   each lock, none for a lock another's already conflicts, and no unmixed
//!   coin. One input conflicts with a lock, and the smallest denomination
//!   pays the fee; the self-spend links the denominations it spends (one per
//!   lock at most) and turns them into one ordinary coin.
//! - A step with locks of both kinds, which only an older build leaves:
//!   the live inputs of its locks.
//!   The one transaction links the mixed coins to the unmixed ones;
//!   refusing would hold them for good. A repair with only denominations
//!   left is refused.
//!
//! The inputs of tracked `Built`/`Broadcast` locks are reserved for every
//! other build (`coins.rs`); this draft names exactly them as exempt. Of a
//! lock's coins, one the user locked or a pending payment of the engine
//! reserves comes last, and the draft refuses it
//! (`send.outpoint_unavailable`): the user unlocks it (or waits for the
//! payment) and repairs again.
//!
//! **A drain's step.** A shield step whose lock drained the CoinJoin
//! account (`shield_drain.rs`) spent no coin of the funding accounts: the
//! self-spend takes exactly the CoinJoin coins its locks' records name
//! that are still unspent, never pooled with other coins (that would link
//! them), and signs them as a CoinJoin payment is. It is refused while the
//! wallet mixes, and holds the wallet's claim on its CoinJoin account
//! (`CoinJoinRuntime::claim_sweep`) from the draft's prepare through its
//! broadcast, so no move of the account runs meanwhile; a coin a move's
//! record holds is refused as any reserved coin.
//!
//! **When.** A coin a wallet transaction spends is no coin of the
//! self-spend, so the self-spend beats a lost lock only if every such
//! transaction is settled. The repair is refused while a transaction of
//! the funding accounts that spends the wallet's coins is not ChainLocked
//! (an earlier self-spend or a payment): it waits for that ChainLock, or
//! the user abandons the transaction, whose coins come back to the next
//! repair. The step's own lock is not the user's to abandon: Resolve does
//! that itself (below). It
//! is refused unless it spends an input of every tracked `Built` and
//! `Broadcast` row of the step, so it conflicts with each. And it is
//! refused while an unattributed row of the step's funding type stands (a
//! lock re-added from the chain at an identity index that may not be its
//! own, `mode_b`'s "Unattributed rows"): that lock may be the step's, on
//! the chain whatever the self-spend does.
//!
//! **The lock the wallet recorded.** The step's own lock may stand in the
//! wallet as a payment that is not ChainLocked (dash-spv records what it
//! sends; after a restart the history alone may hold it), and the "When" refusal would then wait for it forever if no
//! peer took it. While it is only in the mempool (one mined or
//! InstantSend-locked waits for its ChainLock as any other), Resolve
//! abandons it first, as an Activity Abandon would, for the step's own
//! locks only and nothing that spends them (Activity refuses it,
//! `PlatformFunding`; an abandon that would take anything else is refused
//! `SpendUnsettled`), and signs nothing: the stop of its rebroadcast is
//! asked (the pinned dash-spv has none, and keeps sending it until a
//! restart), and the coins it spent wait for the rescan every abandon runs
//! (`crate::rescan_hold`), so it is refused `LockAbandoned`. Once they are
//! back, Resolve again builds the self-spend from them. A resume of the
//! lock in between sends it again; the wallet keeps it abandoned, and the
//! next Resolve has the client that got it replaced and waits for a peer of
//! the new one ([`NetworkSession::lock_is_out_of_the_client`]). The preview
//! prices nothing for such a step: it is refused `OwnLockUnconfirmed`, which
//! says that Resolve abandons.
//!
//! The facade call under Tools ▸ Repair is DP1-02's (m4 contract,
//! "Tools ▸ Repair ... gets a facade call; engine-internal until then").

use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;

use dashcore::{OutPoint, Txid};
use key_wallet::wallet::managed_wallet_info::fee::FeeRate;

use super::ArtifactId;
use super::mode_b::StuckFundingRefusal;
use crate::coinjoin::CoinJoinFailure;
use crate::coins::UnsettledSpend;
use crate::platform::flows::is_funding_step;
use crate::send::plan::{dust_threshold, whole_fee};
use crate::send::{
    BroadcastOutcome, CoinSource, FeeMode, RECOMMENDED_FEE_PER_KB, Recipient, SendFailure, TxDraft,
};
use crate::{EngineError, NetworkSession, WalletId};

/// The script of the wallet's own address, which the self-spend pays.
const P2PKH_SCRIPT: usize = 25;

impl From<StuckFundingRefusal> for EngineError {
    fn from(r: StuckFundingRefusal) -> Self {
        EngineError::StuckFunding(r)
    }
}

impl NetworkSession {
    /// Repair's "Resolve stuck funding" for the Mode B funding `step` of `wallet_id` (`registration/<draft>/funding`,
    /// `topup/<id>/funding` or `shield/<k>/funding`; module doc).
    /// `grant_id` is a `Spend` grant or a lease with a Spend budget, as for
    /// [`TxDraft::prepare`]: the self-spend's outflow is its fee.
    ///
    /// Refused (`stuck_funding`, the [`StuckFundingRefusal`] itself) unless
    /// the step reads `MaybeSent` or `WillBeSent` now with its marker
    /// standing and no call running under it, while a spend of the wallet's
    /// coins awaits its ChainLock or an unattributed row may be the step's
    /// lock, when the self-spend would miss every input of one of the
    /// step's locks (module doc, "When"), and when the journal cannot
    /// record the self-spend ([`StuckFundingRefusal::retry_later`] tells
    /// the passing refusals from the lasting ones). A drain's step is also
    /// refused `coinjoin.mixing_active` while the wallet mixes and
    /// `coinjoin.move_running` while a move of its CoinJoin coins runs.
    /// The draft's own errors are `TxDraft`'s. On success the self-spend is
    /// recorded and broadcast; the step keeps reading `MaybeSent` (or
    /// `WillBeSent`) until the wallet sees the self-spend ChainLocked.
    pub async fn resolve_stuck_funding(
        self: &Arc<Self>,
        wallet_id: WalletId,
        step: String,
        grant_id: String,
    ) -> Result<BroadcastOutcome, EngineError> {
        let (this, of) = (Arc::clone(self), step.clone());
        // Dropped with this call, which ends the wait.
        let (_asked, gone) = tokio::sync::oneshot::channel::<()>();
        // Before anything is read: what the draft is made of can change meanwhile.
        let _one = self
            .on_runtime(async move {
                tokio::select! {
                    out = this.lock_is_out_of_the_client(wallet_id, &of) => out,
                    _ = gone => Err(SendFailure::NoPeers.into()),
                }
            })
            .await?;
        let draft = self.stuck_funding_draft_as(wallet_id, &step, true).await?;
        self.send_self_spend(&draft, &step, grant_id).await
    }

    /// The self-spend's draft (module doc): the funding accounts' coins
    /// [`funding_repair_coins`] picks to a fresh receive address, the fee
    /// subtracted, with the tracked locks' inputs exempt. Abandons nothing:
    /// a step whose own lock the wallet recorded in no block is refused
    /// `OwnLockUnconfirmed` here.
    pub(crate) async fn stuck_funding_draft(
        self: &Arc<Self>,
        wallet_id: WalletId,
        step: &str,
    ) -> Result<Arc<TxDraft>, EngineError> {
        self.stuck_funding_draft_as(wallet_id, step, false).await
    }

    /// [`Self::stuck_funding_draft`]; `resolve`: for Resolve itself, which
    /// abandons the step's own locks the wallet recorded unsettled (module
    /// doc, "The lock the wallet recorded") and is refused `LockAbandoned`.
    pub(crate) async fn stuck_funding_draft_as(
        self: &Arc<Self>,
        wallet_id: WalletId,
        step: &str,
        resolve: bool,
    ) -> Result<Arc<TxDraft>, EngineError> {
        let drafted = self.stuck_draft(wallet_id, step, resolve).await;
        if let Err(EngineError::StuckFunding(StuckFundingRefusal::SpendUnsettled(spend))) = &drafted
            && self.offers_abandon(wallet_id, *spend).await
        {
            return Err(StuckFundingRefusal::SpendAbandonable(*spend).into());
        }
        let Err(EngineError::StuckFunding(StuckFundingRefusal::LockInputsSpent(lock))) = &drafted
        else {
            return drafted;
        };
        let lock = *lock;
        match self.coins_uncounted(wallet_id, step, lock).await {
            Some(true) => Err(StuckFundingRefusal::LockCoinsUncounted(lock).into()),
            Some(false) => drafted,
            None => Err(StuckFundingRefusal::RowsUnknown.into()),
        }
    }

    /// Whether the network has nothing of `spend` and Activity offers its Abandon now.
    async fn offers_abandon(self: &Arc<Self>, wallet_id: WalletId, spend: Txid) -> bool {
        let this = Arc::clone(self);
        let offered = self.on_runtime(async move {
            let _op = this.enter().await?;
            let listed = this.hub.history.get(&wallet_id, &spend);
            if listed.is_none_or(|e| e.network_has()) {
                return Ok(false);
            }
            let running = this.manager()?.spv().is_started();
            let exits = this.activity_exits(wallet_id, spend, running, 0).await?;
            Ok(exits.is_some_and(|e| e.abandon.is_none()))
        });
        offered.await.unwrap_or(false)
    }

    /// Whether `lock` of `step` was stopped and the wallet only doesn't count one
    /// of its coins yet: it knows the payment that made it, in a block, and no
    /// spend of it. One by another device that pays nothing back is not recorded
    /// while the coin is not counted. `None` where that can't be told now.
    async fn coins_uncounted(
        self: &Arc<Self>,
        wallet_id: WalletId,
        step: &str,
        lock: Txid,
    ) -> Option<bool> {
        let Ok(check) = (self.leases).check_stuck_funding_for_repair(wallet_id, step) else {
            return Some(false);
        };
        let coins: HashSet<OutPoint> = (check.locks.into_iter())
            .filter(|(txid, _)| *txid == lock)
            .flat_map(|(_, inputs)| inputs)
            .collect();
        let mut coins = self.hub.history.read(&wallet_id, |txs| {
            if !txs.get(&lock).is_some_and(|e| e.is_abandoned()) {
                return HashSet::new();
            }
            let taken: HashSet<OutPoint> = (txs.values().filter(|e| !e.is_abandoned()))
                .flat_map(|e| e.tx.input.iter().map(|i| i.previous_output))
                .collect();
            let mined = |t: &Txid| txs.get(t).is_some_and(|e| e.context.block_info().is_some());
            (coins.into_iter())
                .filter(|c| mined(&c.txid) && !taken.contains(c))
                .collect()
        });
        if coins.is_empty() {
            return Some(false);
        }
        let this = Arc::clone(self);
        let uncounted = self.on_runtime(async move {
            let _op = this.enter().await?;
            let wallet = this.wallet(&wallet_id).await?;
            {
                let info = crate::wallet_read::info_of(&wallet).await?;
                let accounts = info.core_wallet.accounts.all_funding_accounts();
                coins.retain(|c| !(accounts.iter()).any(|a| a.utxos.contains_key(c)));
            }
            let spent = this.finally_spent(wallet_id, &wallet, &coins).await;
            let left = coins.iter().any(|c| !spent.by.contains_key(c));
            Ok((spent.complete || !left).then_some(left))
        });
        uncounted.await.ok().flatten()
    }

    async fn stuck_draft(
        self: &Arc<Self>,
        wallet_id: WalletId,
        step: &str,
        resolve: bool,
    ) -> Result<Arc<TxDraft>, EngineError> {
        if !is_funding_step(step) {
            return Err(EngineError::InvalidArgument(format!(
                "{step} is not a funding step"
            )));
        }
        let this = Arc::clone(self);
        let step = step.to_owned();
        self.on_runtime(async move {
            let _op = this.enter().await?;
            // Resolve abandons and sends: behind the restore's money gate,
            // as an Activity Abandon and a send are.
            if resolve {
                this.refuse_while_restored()?;
            }
            // Not while a wallet loads, as an Activity Abandon.
            let _lifecycle = match resolve {
                true => Some(this.wallet_lifecycle.hold().await),
                false => None,
            };
            if !this.leases.refresh_funding(wallet_id).await {
                return Err(StuckFundingRefusal::RowsUnknown.into());
            }
            let check = this
                .leases
                .check_stuck_funding_for_repair(wallet_id, &step)?;
            let (rows, other_lock_inputs) = (check.locks, check.other_lock_inputs);
            let mut paid_back = check.paid_back;
            let wallet = this.wallet(&wallet_id).await?;
            // The coins are read under the fence; the draft's prepare reads
            // them again under its own, so a coin locked in between is
            // refused there (`send.outpoint_unavailable`).
            let fence = this.coin_fence(wallet_id).await?;
            let own: BTreeSet<Txid> = rows.iter().map(|(t, _)| *t).collect();
            let info = crate::wallet_read::info_of(&wallet).await?;
            let mut unsettled = crate::coins::unsettled_spends(&info.core_wallet);
            // key-wallet holds none of the unconfirmed ones an earlier session
            // recorded, the history does.
            for lock in &own {
                let held = this.hub.history.get(&wallet_id, lock);
                if let Some(state) = held.and_then(|e| e.unsettled_spend())
                    && !crate::coins::tx_chain_locked(&info.core_wallet, lock)
                {
                    unsettled.entry(*lock).or_insert(state);
                }
            }
            drop(info);
            if let Some((&txid, &state)) = (unsettled.iter())
                .find(|(t, state)| **state != UnsettledSpend::Mempool || !own.contains(*t))
            {
                let reason = if !resolve && state == UnsettledSpend::Mined && own.contains(&txid) {
                    StuckFundingRefusal::OwnLockUnfinalized(txid)
                } else {
                    StuckFundingRefusal::SpendUnsettled(txid)
                };
                return Err(reason.into());
            }
            let locks: BTreeSet<Txid> = unsettled.into_keys().collect();
            if let Some(lock) = locks.first().copied() {
                if !resolve {
                    return Err(StuckFundingRefusal::OwnLockUnconfirmed(lock).into());
                }
                // Refused under the write lock (it settled meanwhile, its
                // blocks are scanned again, or something else of the wallet
                // spends it): wait as for any unsettled spend.
                match this.abandon_own_locks(wallet_id, &locks, &own).await {
                    Err(EngineError::TxActionRefused(_) | EngineError::RescanInProgress) => {
                        return Err(StuckFundingRefusal::SpendUnsettled(lock).into());
                    }
                    other => other?,
                }
                return Err(StuckFundingRefusal::LockAbandoned(lock).into());
            }
            // An own lock abandoned before: its coins wait for the rescan.
            let held = this.hub.rescan_held(&wallet_id);
            if let Some((txid, _)) = (rows.iter()).find(|(_, i)| i.iter().any(|o| held.contains(o)))
            {
                return Err(StuckFundingRefusal::LockAbandoned(*txid).into());
            }
            let snapshot = this.coin_snapshot(&fence, &wallet).await?;
            drop(fence);
            // Spent for good by another transaction, a coin of an earlier
            // self-spend ended that one too.
            let gone: HashSet<OutPoint> = (paid_back.iter().copied())
                .filter(|o| !snapshot.coins.iter().any(|c| c.utxo.outpoint == *o))
                .collect();
            if !gone.is_empty() {
                let spent = this.finally_spent(wallet_id, &wallet, &gone).await.by;
                paid_back.retain(|o| !spent.contains_key(o));
            }
            // A drain's lock spent CoinJoin coins and none of the funding
            // accounts' (module doc); any other lock conflicts through a
            // funding account's coin.
            let recorded: HashSet<OutPoint> = (rows.iter())
                .flat_map(|(_, inputs)| inputs.iter().copied())
                .collect();
            let spends = |of: fn(&crate::coins::WalletCoin) -> bool| {
                (snapshot.coins.iter()).any(|c| of(c) && recorded.contains(&c.utxo.outpoint))
            };
            let coinjoin = spends(|c| c.coinjoin_account) && !spends(|c| c.send_account);
            if coinjoin && this.mixing(wallet_id) {
                return Err(CoinJoinFailure::MixingActive.into());
            }
            // A coin another step's lock spends stays out: the self-spend
            // would conflict with that funding too.
            let spendable = (snapshot.coins.iter()).filter(|c| {
                c.utxo.is_spendable(snapshot.height)
                    && !other_lock_inputs.contains(&c.utxo.outpoint)
                    && (!c.lock_input || recorded.contains(&c.utxo.outpoint))
            });
            let coins: Vec<_> = if coinjoin {
                spendable
                    .filter(|c| c.coinjoin_account && recorded.contains(&c.utxo.outpoint))
                    .collect()
            } else {
                let coins = spendable.filter(|c| c.send_account).collect();
                funding_repair_coins(coins, &rows, &paid_back)?
            };
            let outpoints: HashSet<OutPoint> = coins.iter().map(|c| c.utxo.outpoint).collect();
            if let Some((txid, _)) = rows
                .iter()
                .find(|(_, inputs)| !inputs.iter().any(|o| outpoints.contains(o)))
            {
                return Err(StuckFundingRefusal::LockInputsSpent(*txid).into());
            }
            if coins.is_empty() {
                return Err(EngineError::InvalidArgument(
                    "the wallet holds no coin to spend to itself".into(),
                ));
            }
            let exempt: HashSet<OutPoint> = coins
                .iter()
                .filter(|c| c.lock_input && recorded.contains(&c.utxo.outpoint))
                .map(|c| c.utxo.outpoint)
                .collect();
            let total: u64 = coins.iter().map(|c| c.utxo.value()).sum();
            let outpoints = outpoints.into_iter().collect();
            let address = wallet.core().next_receive_address_for_account(0).await?;
            let draft = this.new_draft(wallet_id, exempt, coinjoin)?;
            // Also for a lock an older version built at a lower rate.
            draft.set_fee(FeeMode::PerKb(RECOMMENDED_FEE_PER_KB))?;
            draft.set_source(CoinSource::Outpoints(outpoints))?;
            draft.set_recipients(vec![Recipient {
                address: address.to_string(),
                amount: total,
                subtract_fee_from_amount: true,
                label: None,
                message: None,
            }])?;
            Ok(draft)
        })
        .await
    }

    /// Abandons `locks`, the stuck step's own locks the wallet recorded as
    /// unsettled spends, as an Activity Abandon would but past its
    /// `PlatformFunding` refusal for the step's locks `own` alone: their
    /// rebroadcast stops, and the coins they spent wait for the rescan
    /// (`crate::rescan_hold`). Nothing is signed.
    async fn abandon_own_locks(
        &self,
        wallet_id: WalletId,
        locks: &BTreeSet<Txid>,
        own: &BTreeSet<Txid>,
    ) -> Result<(), EngineError> {
        let manager = self.manager()?;
        if !manager.spv().is_started() {
            return Err(EngineError::SpvNotRunning);
        }
        let _batch = self.hub.abandon_batch(wallet_id);
        let mut done = BTreeSet::new();
        for lock in locks {
            if !done.contains(lock) {
                done.extend(
                    (self.abandon_inner_funding(&manager, wallet_id, *lock, own, None, None))
                        .await?,
                );
            }
        }
        Ok(())
    }

    /// Waits until no SPV client runs that may still send one of the step's own
    /// abandoned locks: one that ran when the lock was abandoned, or got it since, runs
    /// anew ([`NetworkSession::client_runs_anew`]). After a client was replaced for
    /// them, the self-spend needs a peer of the new one. `None` where neither is so. The
    /// guard keeps another's restart out until the self-spend is sent.
    pub(crate) async fn lock_is_out_of_the_client(
        &self,
        wallet_id: WalletId,
        step: &str,
    ) -> Result<Option<tokio::sync::OwnedMutexGuard<()>>, EngineError> {
        let _op = self.enter().await?;
        if !is_funding_step(step) {
            return Ok(None);
        }
        // In the draft's order, and each its refusal: a lock that the client may still send
        // can't be seen from here then, and the draft may read the step right after.
        self.refuse_while_restored()?;
        if !self.leases.refresh_funding(wallet_id).await {
            return Err(StuckFundingRefusal::RowsUnknown.into());
        }
        let check = (self.leases).check_stuck_funding_for_repair(wallet_id, step)?;
        let abandoned = |lock: &Txid| {
            let held = self.hub.history.get(&wallet_id, lock);
            held.is_some_and(|e| e.is_abandoned())
        };
        let had = (check.locks.iter().map(|(lock, _)| lock))
            .filter(|lock| abandoned(lock))
            .filter_map(|lock| self.hand_over.may_have_run(lock))
            .max();
        let Some(had) = had else {
            return Ok(None);
        };
        if !self.spv_can_abandon(&*self.manager()?) {
            return Err(SendFailure::NoPeers.into());
        }
        let one = self.hand_over_turn().await?;
        self.client_runs_anew(Some(had)).await?;
        self.has_a_peer().await?;
        Ok(Some(one))
    }

    /// Prepares `draft`, records its txid against `step`'s marker, then
    /// broadcasts it (module doc, "Order").
    pub(crate) async fn send_self_spend(
        self: &Arc<Self>,
        draft: &Arc<TxDraft>,
        step: &str,
        grant_id: String,
    ) -> Result<BroadcastOutcome, EngineError> {
        // A drain's self-spend: no mixing starts and no move of the CoinJoin
        // account runs until it is out (module doc).
        let _claim = (draft.spends_coinjoin())
            .then(|| self.coinjoin.claim_sweep(draft.wallet_id()))
            .transpose()?;
        let prepared = draft.prepare(grant_id).await?;
        // The inputs of the transaction that will be broadcast: its record
        // names the one it spends of each signed lock (review P2b r3).
        let signed = prepared
            .raw()
            .and_then(|raw| dashcore::consensus::deserialize::<dashcore::Transaction>(&raw).ok());
        let Some(signed) = signed.filter(|tx| {
            ArtifactId::parse(&prepared.summary().txid) == Some(ArtifactId::from_txid(&tx.txid()))
        }) else {
            let _ = draft.abandon(prepared).await;
            return Err(EngineError::Internal(
                "the self-spend's transaction does not parse".into(),
            ));
        };
        let txid = ArtifactId::from_txid(&signed.txid());
        let inputs: Vec<OutPoint> = signed.input.iter().map(|i| i.previous_output).collect();
        let this = Arc::clone(self);
        let (wallet_id, owned) = (draft.wallet_id(), step.to_owned());
        let recorded = self
            .on_runtime(async move {
                let _op = this.enter().await?;
                Ok(this
                    .leases
                    .record_self_spend(wallet_id, &owned, txid.0, &inputs)
                    .await?)
            })
            .await;
        if let Err(e) = recorded {
            // The record's error is the answer; a failed release only
            // leaves the inputs reserved until the draft is dropped.
            if let Err(abandon) = draft.abandon(prepared).await {
                tracing::warn!(step, error = %abandon, "releasing an unrecorded self-spend failed");
            }
            return Err(e);
        }
        draft.broadcast(prepared).await
    }
}

/// The funding accounts' coins (`send`, spendable) a self-spend takes for
/// the step's locks `rows` (module doc, "Which coins"): one unmixed coin of
/// each lock not already conflicted, and more unmixed coins while those don't
/// pay the fee; or one denomination of each such lock; or every live input
/// of a step whose locks are of both kinds. The locks with the fewest coins to
/// choose from come first, and a coin that conflicts with more of them is taken
/// before another: whatever the order of `rows`, a coin the step can't do
/// without is there before one it could. One that the others make superfluous
/// goes again. A lock none of whose inputs is
/// left is refused. Of `paid_back`, the coins an earlier self-spend of the
/// step took, a lock's is taken again: an abandoned one may still confirm,
/// and then not both.
fn funding_repair_coins<'a>(
    send: Vec<&'a crate::coins::WalletCoin>,
    rows: &[(dashcore::Txid, Vec<OutPoint>)],
    paid_back: &HashSet<OutPoint>,
) -> Result<Vec<&'a crate::coins::WalletCoin>, EngineError> {
    let coin = |o: &OutPoint| send.iter().find(|c| c.utxo.outpoint == *o);
    let mut unmixed: Vec<&crate::coins::WalletCoin> = Vec::new();
    let mut denominations = HashSet::new();
    let settles = |c: &crate::coins::WalletCoin| {
        let of = |(_, inputs): &&(_, Vec<OutPoint>)| inputs.contains(&c.utxo.outpoint);
        rows.iter().filter(of).count()
    };
    let mut rows: Vec<_> = rows.iter().collect();
    rows.sort_by_key(|(txid, inputs)| {
        let choices = (inputs.iter().filter_map(coin))
            .filter(|c| usable(c))
            .count();
        let again = inputs.iter().any(|o| paid_back.contains(o));
        (!again, choices, *txid)
    });
    for (txid, inputs) in &rows {
        let live: Vec<_> = inputs.iter().filter_map(coin).collect();
        let again: Vec<_> = (inputs.iter().filter(|o| paid_back.contains(o))).collect();
        if live.is_empty() || again.iter().any(|o| coin(o).is_none()) {
            return Err(StuckFundingRefusal::LockInputsSpent(*txid).into());
        }
        let choice: Vec<&crate::coins::WalletCoin> =
            match live.iter().any(|c| !c.counted_denomination) {
                _ if !again.is_empty() => again.into_iter().filter_map(coin).copied().collect(),
                true => (live.iter().filter(|c| !c.counted_denomination))
                    .max_by_key(|c| (usable(c), settles(c), c.utxo.value()))
                    .map(|c| **c)
                    .into_iter()
                    .collect(),
                false => (live.iter().rev())
                    .max_by_key(|c| (usable(c), settles(c)))
                    .map(|c| **c)
                    .into_iter()
                    .collect(),
            };
        let conflicted = (unmixed.iter().map(|c| &c.utxo.outpoint))
            .chain(&denominations)
            .any(|o| inputs.contains(o));
        for c in choice {
            let of_first = paid_back.contains(&c.utxo.outpoint);
            if c.counted_denomination && (of_first || !conflicted) {
                denominations.insert(c.utxo.outpoint);
            } else if !c.counted_denomination
                && (of_first || !conflicted)
                && !unmixed.iter().any(|u| u.utxo.outpoint == c.utxo.outpoint)
            {
                unmixed.push(c);
            }
        }
    }
    // A later choice can settle the locks an earlier one was taken for.
    let mut picks: Vec<OutPoint> = unmixed.iter().map(|c| c.utxo.outpoint).collect();
    picks.extend(denominations.iter().copied());
    picks.sort_unstable_by_key(|o| (coin(o).map(|c| c.utxo.value()), *o));
    for pick in picks.clone() {
        let settled = |(_, inputs): &&(_, Vec<OutPoint>)| {
            let another = |o: &&OutPoint| **o != pick && picks.contains(o);
            (inputs.iter().filter(another)).any(|o| coin(o).is_some_and(|c| usable(c)))
        };
        if !paid_back.contains(&pick) && rows.iter().all(settled) {
            picks.retain(|o| *o != pick);
        }
    }
    unmixed.retain(|c| picks.contains(&c.utxo.outpoint));
    denominations.retain(|o| picks.contains(o));
    if denominations.is_empty() {
        if !send.is_empty() && send.iter().all(|c| c.counted_denomination) {
            return Err(EngineError::InvalidArgument(
                "the wallet holds only mixed coins here, and the repair does not spend them".into(),
            ));
        }
        let mut more: Vec<_> = (send.into_iter())
            .filter(|c| !c.counted_denomination && usable(c) && !c.costs_a_lock())
            .filter(|c| c.utxo.is_confirmed || c.utxo.is_instantlocked)
            .filter(|c| !unmixed.iter().any(|u| u.utxo.outpoint == c.utxo.outpoint))
            .collect();
        more.sort_by_key(|c| c.utxo.value());
        while !pays_its_fee(&unmixed)
            && let Some(largest) = more.pop()
        {
            unmixed.push(largest);
        }
        return Ok(unmixed);
    }
    // Locks of both kinds (an older build's): the step's locks' live
    // inputs, linking the mixed coins to the others.
    if !unmixed.is_empty() {
        let inputs: HashSet<&OutPoint> = rows.iter().flat_map(|(_, i)| i).collect();
        return Ok((send.into_iter())
            .filter(|c| inputs.contains(&c.utxo.outpoint))
            .filter(|c| !c.user_locked || paid_back.contains(&c.utxo.outpoint))
            .collect());
    }
    Ok(send
        .into_iter()
        .filter(|c| denominations.contains(&c.utxo.outpoint))
        .collect())
}

/// Whether the draft can take `c`: the user didn't lock it, and nothing but a
/// tracked lock reserves it.
fn usable(c: &crate::coins::WalletCoin) -> bool {
    !c.user_locked && (!c.reserved || c.lock_input)
}

/// What the self-spend of `inputs` coins pays.
fn fee_of(inputs: usize) -> Option<u64> {
    whole_fee(
        FeeRate::new(RECOMMENDED_FEE_PER_KB),
        &[P2PKH_SCRIPT],
        inputs,
    )
}

/// Whether `coins` leave an output above dust when they pay their own fee.
fn pays_its_fee(coins: &[&crate::coins::WalletCoin]) -> bool {
    let total: u64 = coins.iter().map(|c| c.utxo.value()).sum();
    fee_of(coins.len()).is_some_and(|fee| total > fee.saturating_add(dust_threshold(P2PKH_SCRIPT)))
}

#[cfg(test)]
mod tests {
    use dashcore::{Address, OutPoint, TxOut, Txid};

    use super::funding_repair_coins;
    use crate::EngineError;
    use crate::coins::WalletCoin;
    use crate::platform::lease::mode_b::StuckFundingRefusal;

    fn coin(seed: u8, denomination: bool) -> WalletCoin {
        let address = Address::new(
            dashcore::Network::Regtest,
            dashcore::address::Payload::PubkeyHash(dashcore::PubkeyHash::from_byte_array(
                [seed; 20],
            )),
        );
        let txout = TxOut {
            value: if denomination {
                100_001_000
            } else {
                50_000_000
            },
            script_pubkey: address.script_pubkey(),
        };
        let outpoint = OutPoint::new(Txid::from_byte_array([seed; 32]), 0);
        let mut utxo = key_wallet::Utxo::new(outpoint, txout, address, 1, false);
        utxo.is_confirmed = true;
        WalletCoin {
            utxo,
            send_account: true,
            coinjoin_account: false,
            counted_denomination: denomination,
            is_change: false,
            block_time: None,
            chain_locked: false,
            foreign_incoming: false,
            own_unconfirmed: false,
            user_locked: false,
            dust_locked: false,
            reserved: false,
            mixing_held: false,
            coinjoin_handoff: None,
            lock_input: false,
            unresolved_lock: false,
            awaiting_history: false,
            excluded: None,
        }
    }

    fn op(seed: u8) -> OutPoint {
        OutPoint::new(Txid::from_byte_array([seed; 32]), 0)
    }

    fn row(seed: u8, inputs: &[u8]) -> (Txid, Vec<OutPoint>) {
        (
            Txid::from_byte_array([seed + 100; 32]),
            inputs.iter().map(|s| op(*s)).collect(),
        )
    }

    fn picked(
        coins: &[WalletCoin],
        rows: &[(Txid, Vec<OutPoint>)],
    ) -> Result<Vec<u8>, EngineError> {
        picked_again(coins, rows, &[])
    }

    /// [`picked`] after a self-spend that took `paid_back`.
    fn picked_again(
        coins: &[WalletCoin],
        rows: &[(Txid, Vec<OutPoint>)],
        paid_back: &[u8],
    ) -> Result<Vec<u8>, EngineError> {
        let paid_back = paid_back.iter().map(|s| op(*s)).collect();
        let picked = funding_repair_coins(coins.iter().collect(), rows, &paid_back)?;
        Ok(picked.iter().map(|c| c.utxo.outpoint.txid[0]).collect())
    }

    /// A, B unmixed; D, E counted denominations.
    fn wallet() -> Vec<WalletCoin> {
        vec![coin(1, false), coin(2, false), coin(4, true), coin(5, true)]
    }

    #[test]
    fn a_lock_of_unmixed_coins_takes_its_largest_coin_alone() {
        assert_eq!(picked(&wallet(), &[row(1, &[1])]).unwrap(), [1]);
        let mut coins = wallet();
        coins[1].utxo.txout.value += 1;
        assert_eq!(picked(&coins, &[row(1, &[1, 2])]).unwrap(), [2]);
        assert_eq!(
            picked(&coins, &[row(1, &[1, 2]), row(2, &[2])]).unwrap(),
            [2],
            "one coin conflicts with both"
        );
        assert_eq!(
            picked(&coins, &[row(1, &[1]), row(2, &[2])]).unwrap(),
            [1, 2]
        );
    }

    /// A second way back spends the coin the first one did, whatever else the
    /// lock has: of the two only one can confirm.
    #[test]
    fn a_second_way_back_takes_the_coin_of_the_first() {
        let mut coins = wallet();
        coins[1].utxo.txout.value += 1;
        let rows = [row(1, &[1, 2])];
        assert_eq!(picked(&coins, &rows).unwrap(), [2]);
        assert_eq!(picked_again(&coins, &rows, &[1]).unwrap(), [1]);
        coins[0].user_locked = true;
        assert_eq!(
            picked_again(&coins, &rows, &[1]).unwrap(),
            [1],
            "the draft refuses it until the user unlocks it"
        );
        // Not in the wallet again yet: no other coin stands in for it.
        let refused = picked_again(&coins[1..], &rows, &[1]);
        assert!(
            matches!(
                refused,
                Err(EngineError::StuckFunding(
                    StuckFundingRefusal::LockInputsSpent(_)
                ))
            ),
            "{refused:?}"
        );
        assert_eq!(
            picked_again(&wallet(), &[row(1, &[4, 5])], &[5]).unwrap(),
            [5]
        );
    }

    /// A coin the user locked, or a payment holds, is the last choice; where
    /// the lock has no other, the draft refuses it.
    #[test]
    fn a_coin_held_elsewhere_is_taken_last() {
        let mut coins = wallet();
        coins[0].user_locked = true;
        assert_eq!(picked(&coins, &[row(1, &[1, 2])]).unwrap(), [2]);
        assert_eq!(picked(&coins, &[row(1, &[1])]).unwrap(), [1]);
        coins[0].user_locked = false;
        coins[0].reserved = true;
        assert_eq!(picked(&coins, &[row(1, &[1, 2])]).unwrap(), [2]);
        coins[0].lock_input = true;
        coins[1].user_locked = true;
        assert_eq!(picked(&coins, &[row(1, &[1, 2])]).unwrap(), [1]);
    }

    /// Coins that don't pay the fee get others to help, the largest first,
    /// but none that costs as much as it brings, and none that is held.
    #[test]
    fn a_small_coin_gets_as_many_others_as_the_fee_needs() {
        let mut coins: Vec<WalletCoin> = (1..=6).map(|seed| coin(seed, false)).collect();
        for (c, value) in coins
            .iter_mut()
            .zip([5_000, 16_000, 17_000, 14_900, 60_000, 50_000])
        {
            c.utxo.txout.value = value;
        }
        coins[4].user_locked = true;
        coins[5].dust_locked = true;
        coins[5].user_locked = true;
        assert_eq!(picked(&coins, &[row(1, &[1])]).unwrap(), [1, 3, 2]);
        coins[4].user_locked = false;
        assert_eq!(picked(&coins, &[row(1, &[1])]).unwrap(), [1, 5]);
        coins[4].utxo.is_confirmed = false;
        assert_eq!(picked(&coins, &[row(1, &[1])]).unwrap(), [1, 3, 2]);
    }

    /// The largest way back a draft builds pays less than the most a payment
    /// may: the fee never stands in its way.
    #[test]
    fn the_largest_way_back_stays_below_the_highest_fee() {
        let n = crate::send::plan::MAX_INPUTS;
        let fee = super::fee_of(n).unwrap();
        assert_eq!((n, fee), (500, 7_404_400));
        assert!(fee < crate::MAX_TX_FEE);
    }

    #[test]
    fn a_lock_that_spent_an_unmixed_coin_and_a_denomination_conflicts_through_the_unmixed_one() {
        assert_eq!(picked(&wallet(), &[row(1, &[1, 4])]).unwrap(), [1]);
    }

    #[test]
    fn a_lock_of_denominations_alone_takes_those_denominations_alone() {
        assert_eq!(picked(&wallet(), &[row(1, &[4])]).unwrap(), [4]);
    }

    /// One denomination is enough to conflict with a lock and pay the fee:
    /// the other is not spent with it, which would link the two.
    #[test]
    fn a_lock_of_two_denominations_takes_one_of_them() {
        assert_eq!(picked(&wallet(), &[row(1, &[4, 5])]).unwrap(), [4]);
    }

    /// A lock already conflicted through a denomination another lock's
    /// repair spends adds none of its own.
    #[test]
    fn locks_sharing_a_denomination_take_it_alone() {
        assert_eq!(
            picked(&wallet(), &[row(1, &[4]), row(2, &[5, 4])]).unwrap(),
            [4]
        );
    }

    /// F-D: an older build's locks of both kinds are repaired through the
    /// live inputs of the step's locks.
    #[test]
    fn locks_of_both_kinds_take_their_inputs() {
        let rows = [row(1, &[1]), row(2, &[4])];
        assert_eq!(picked(&wallet(), &rows).unwrap(), [1, 4]);
    }

    /// Where one coin conflicts with every lock it goes alone, whichever lock
    /// comes first (#3396).
    #[test]
    fn a_coin_that_every_lock_spent_goes_alone() {
        for (rows, only) in [
            ([row(1, &[1, 4]), row(2, &[4])], 4),
            ([row(1, &[1, 2]), row(2, &[1])], 1),
            ([row(1, &[4, 5]), row(2, &[5])], 5),
            // Neither has only one, and the larger coin settles one.
            ([row(1, &[1, 2]), row(2, &[1, 3])], 1),
        ] {
            let mut coins = [wallet(), vec![coin(3, false)]].concat();
            coins[1].utxo.txout.value += 1;
            let turned = [rows[1].clone(), rows[0].clone()];
            assert_eq!(picked(&coins, &rows).unwrap(), [only], "{rows:?}");
            assert_eq!(picked(&coins, &turned).unwrap(), [only], "{turned:?}");
        }
    }

    /// Whatever the locks, their order changes nothing, and every one of them
    /// loses a coin it can't confirm without, or the user locked all it has: the
    /// caller refuses that.
    #[test]
    fn the_order_of_the_locks_changes_nothing() {
        let mut seed = 5u64;
        let mut next = |below: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) % below
        };
        for _ in 0..2_000 {
            let coins: Vec<WalletCoin> = (1..=6)
                .map(|n| {
                    let mut coin = coin(n, next(2) == 0);
                    coin.utxo.txout.value += next(50) * 1_000;
                    coin.user_locked = next(6) == 0;
                    coin
                })
                .collect();
            let mut rows: Vec<_> = (1..=2 + next(3) as u8)
                .map(|n| {
                    let inputs: Vec<u8> = (1..=6).filter(|_| next(3) == 0).collect();
                    row(n, if inputs.is_empty() { &[1] } else { &inputs })
                })
                .collect();
            let sorted = |rows: &[(Txid, Vec<OutPoint>)]| {
                let mut taken = picked(&coins, rows).unwrap();
                taken.sort_unstable();
                taken
            };
            let taken = sorted(&rows);
            for (_, inputs) in &rows {
                let locked = |o: &OutPoint| coins[usize::from(o.txid[0]) - 1].user_locked;
                assert!(
                    inputs.iter().any(|o| taken.contains(&o.txid[0])) || inputs.iter().all(locked),
                    "{taken:?} leaves {inputs:?}"
                );
            }
            rows.reverse();
            assert_eq!(sorted(&rows), taken, "{rows:?}");
            rows.rotate_left(1);
            assert_eq!(sorted(&rows), taken, "{rows:?}");
        }
    }

    /// A coin taken for one lock goes again once the others settle it, unless
    /// the user locked what would be left for it.
    #[test]
    fn a_coin_the_others_make_superfluous_is_not_taken() {
        let mut coins: Vec<WalletCoin> = (1..=4).map(|n| coin(n, false)).collect();
        coins[2].utxo.txout.value += 1;
        let rows = [
            row(1, &[1]),
            row(2, &[1, 3]),
            row(3, &[2, 3]),
            row(4, &[2, 4]),
        ];
        let sorted = |coins: &[WalletCoin]| {
            let mut taken = picked(coins, &rows).unwrap();
            taken.sort_unstable();
            taken
        };
        assert_eq!(sorted(&coins), [1, 2]);
        coins[1].user_locked = true;
        assert_eq!(sorted(&coins), [1, 3, 4]);
    }

    /// F-D: the fallback takes no spent and no user-locked input.
    #[test]
    fn locks_of_both_kinds_take_no_spent_or_user_locked_input() {
        let mut coins = wallet();
        coins[0].user_locked = true;
        let rows = [row(1, &[1, 2, 9]), row(2, &[4])];
        assert_eq!(picked(&coins, &rows).unwrap(), [2, 4]);
    }

    #[test]
    fn a_lock_with_no_input_left_is_refused() {
        let refused = picked(&wallet(), &[row(1, &[9])]);
        assert!(
            matches!(
                refused,
                Err(EngineError::StuckFunding(
                    StuckFundingRefusal::LockInputsSpent(_)
                ))
            ),
            "{refused:?}"
        );
    }

    #[test]
    fn only_denominations_left_says_so() {
        let refused = picked(&[coin(4, true)], &[]);
        assert!(
            matches!(&refused, Err(EngineError::InvalidArgument(m)) if m.contains("only mixed coins")),
            "{refused:?}"
        );
    }
}
