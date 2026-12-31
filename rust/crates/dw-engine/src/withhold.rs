//! Coins the engine keeps out of spending and out of every balance, each
//! with its reason ([`ExclusionReason`]). One map per wallet,
//! [`SessionHub::excluded_coins`], recomputed from key-wallet and the
//! history on every read, never stored: the balance read
//! ([`Excluded::of`], subtracted in `WalletState::balances`) and the coin
//! snapshot (`NetworkSession::coin_snapshot`) consume only it.
//!
//! [`ExclusionReason::PendingUnproven`] (#818's insurance): the outputs of
//! an unmined payment one of whose coins no evidence holds spent
//! ([`pending_unproven`]), and of every unmined transaction built on them.
//! A block that mines the payment, or an InstantSend lock, brings them back
//! at the next read; a reorg that takes it out of its block withholds them
//! again. Nothing is dropped, freed or abandoned here.
//!
//! The same holds a stored record a fork replaced the block of, after a
//! restart (`crate::fork_marks`, #1219), until a block holds it again.
//!
//! [`ExclusionReason::ForkKeptLock`]: inputs a fork gave back while a verified
//! InstantSend lock still holds them, or while a lock may have been evicted
//! from the session's buffer ([`fork_kept_inputs`]), and the coins a
//! verified lock stored with no record spends ([`recordless_lock_inputs`]).
//!
//! [`ExclusionReason::Defeated`]: the outputs of an unmined payment a
//! ChainLocked block's spend beat, and of what is built on them
//! ([`defeated_outputs`]).
//!
//! Apart from the map, [`Excluded::spent_in_block`] keeps out of the
//! displayed balance the coins key-wallet holds unspent though a
//! transaction of the history in a block spends them ([`spent_in_block`]).
//! Spending already leaves them out: the coin snapshot reserves every coin
//! such a transaction spends (`NetworkSession::coin_snapshot`).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use dashcore::{Address, OutPoint, Txid};
use key_wallet::account::AccountType;
use key_wallet::managed_account::managed_account_trait::ManagedAccountTrait;
use key_wallet::wallet::balance::WalletCoreBalance;
use key_wallet::wallet::managed_wallet_info::ManagedWalletInfo;
use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;

use crate::events::SessionHub;
use crate::history::{EarlyInstantLocks, TxEntry, WalletHistory, instant_locked};
use crate::{EngineError, WalletId};

/// Why a coin is kept out of spending and every balance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ExclusionReason {
    /// An output of a payment that may never confirm, or of a transaction
    /// built on one ([`pending_unproven`]): shown as pending.
    PendingUnproven,
    /// A coin an abandon or a drop gave back with no evidence that it is
    /// unspent, waiting for that rewind's rescan (`crate::rescan_hold`):
    /// not listed at all.
    RescanHold,
    /// A coin a fork gave back that may still be spent by an InstantSend
    /// payment. Left out of the coin list.
    ForkKeptLock,
    /// An output of a payment a ChainLocked block's spend beat, or of a
    /// transaction built on one: it can never confirm. Left out of the coin
    /// list.
    Defeated,
}

impl ExclusionReason {
    /// Whether the coin is still listed (with its reason) rather than
    /// left out of the coin list altogether.
    pub(crate) fn listed(self) -> bool {
        match self {
            Self::PendingUnproven => true,
            Self::RescanHold | Self::ForkKeptLock | Self::Defeated => false,
        }
    }
}

/// A wallet's excluded coins, each with its reason.
pub(crate) type Exclusions = BTreeMap<OutPoint, ExclusionReason>;

/// [`SessionHub::coin_exclusions`]: the excluded coins, the scan start a
/// fork restore of unknown extent needs, and the coins excluded only by a
/// verified lock of a transaction the wallet has not seen.
struct CoinExclusions {
    coins: Exclusions,
    unknown: Option<u32>,
    lock_only: BTreeSet<OutPoint>,
    /// Held only by the payment sent again, and so not among `coins`.
    free: BTreeSet<OutPoint>,
}

/// A signed payment that is sent again: a coin only it holds, as one a fork took out of
/// its block, does not keep it back.
#[derive(Clone, Copy)]
pub(crate) struct SentAgain<'a> {
    pub tx: &'a dashcore::Transaction,
    /// Nor does one held only because a payment it comes from is out of its block.
    pub origins: bool,
}

impl SentAgain<'_> {
    /// The payments out of their block that do not keep it back.
    fn replaced(self, h: &WalletHistory) -> BTreeSet<Txid> {
        let mut its = BTreeSet::from([self.tx.txid()]);
        if self.origins {
            its.extend(replaced_origins(h, self.tx));
        }
        let shares = |t: &Txid| h.shared_coins.iter().any(|(_, other)| other == t);
        its.retain(|t| h.fork_replaced.contains_key(t) || shares(t));
        its
    }
}

/// What the excluded coins add to key-wallet's balances: the wallet's
/// buckets and each account's, by key-wallet's own bucket rule, so that
/// subtracting them leaves the balances without those coins.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Excluded {
    pub balance: WalletCoreBalance,
    pub accounts: BTreeMap<AccountType, WalletCoreBalance>,
    /// The value of those shown as held ([`ExclusionReason::listed`], and the coins of a
    /// payment on its way that no row shows): a coin waiting for its rescan is kept out
    /// without being shown.
    pub pending: u64,
    pub fork_restores_unknown: bool,
    /// Each coin's share, with its account and why it is excluded: a coin
    /// released before the next read leaves at once ([`Self::release_rescan`]).
    pub coins: BTreeMap<OutPoint, (AccountType, WalletCoreBalance, ExclusionReason)>,
    /// Of `balance`, the coins this wallet signed into a CoinJoin round
    /// whose transaction the network locked before the wallet saw it
    /// ([`SessionHub::signed_round_inputs`]). They stay excluded from
    /// spending but count in the displayed balance until the round's
    /// transaction replaces them with its outputs (#1682).
    pub in_round: WalletCoreBalance,
    /// Of the confirmed bucket, the coins key-wallet trusts only on the
    /// strength of an unmined transaction with no inputs
    /// ([`crate::coins::trust_on_unlock`]): pending until mined or locked.
    pub unproven_trust: u64,
    /// Coins key-wallet holds unspent though a transaction of the history in
    /// a block spends them, each with its account and share
    /// ([`spent_in_block`]). Kept out of the displayed balance; the coin
    /// snapshot reserves them for spending (`NetworkSession::coin_snapshot`).
    pub spent_in_block: BTreeMap<OutPoint, (AccountType, WalletCoreBalance)>,
}

/// A coin's share in key-wallet's balances, by its `update_balance` rule.
fn share_of(u: &key_wallet::Utxo, height: u32) -> WalletCoreBalance {
    let value = u.txout.value;
    if u.is_locked {
        WalletCoreBalance::new(0, 0, 0, value)
    } else if !u.is_mature(height) {
        WalletCoreBalance::new(0, 0, value, 0)
    } else if u.is_confirmed || u.is_instantlocked || u.is_trusted {
        WalletCoreBalance::new(value, 0, 0, 0)
    } else {
        WalletCoreBalance::new(0, value, 0, 0)
    }
}

impl Excluded {
    /// The share of `coins` in `core`'s balances. Buckets as key-wallet's
    /// `update_balance` fills them: locked, then immature, then confirmed
    /// (confirmed, InstantSend-locked or trusted), else unconfirmed.
    pub(crate) fn of(core: &ManagedWalletInfo, coins: &Exclusions) -> Self {
        let mut out = Self::default();
        if coins.is_empty() {
            return out;
        }
        let height = core.last_processed_height();
        for account in core.accounts.all_funding_accounts() {
            let t = account.managed_account_type().to_account_type();
            for u in account.utxos.values() {
                let Some(&reason) = coins.get(&u.outpoint) else {
                    continue;
                };
                if reason.listed() {
                    out.pending += u.txout.value;
                }
                let share = share_of(u, height);
                if share.total() > 0 {
                    out.balance += share;
                    *out.accounts.entry(t).or_default() += share;
                    out.coins.insert(u.outpoint, (t, share, reason));
                }
            }
        }
        out
    }

    pub(crate) fn rescan_share(&self, o: &OutPoint) -> Option<WalletCoreBalance> {
        self.coins.get(o).and_then(|(_, share, reason)| {
            (*reason == ExclusionReason::RescanHold).then_some(*share)
        })
    }

    /// Releases settled rescan holds. A later read may already have
    /// recorded another reason for excluding a coin.
    pub(crate) fn release_rescan(&mut self, gone: &BTreeSet<OutPoint>) {
        for o in gone {
            let std::collections::btree_map::Entry::Occupied(entry) = self.coins.entry(*o) else {
                continue;
            };
            if entry.get().2 != ExclusionReason::RescanHold {
                continue;
            }
            let (t, share, _) = entry.remove();
            self.balance = Self::subtract(&self.balance, Some(&share));
            if let Some(a) = self.accounts.get_mut(&t) {
                *a = Self::subtract(a, Some(&share));
            }
        }
    }

    /// The coins kept out while they wait for their rescan.
    pub(crate) fn waiting(&self) -> BTreeSet<OutPoint> {
        (self.coins.iter())
            .filter(|(_, (_, _, r))| *r == ExclusionReason::RescanHold)
            .map(|(o, _)| *o)
            .collect()
    }

    /// The excluded coins' value.
    pub(crate) fn total(&self) -> u64 {
        self.balance.total()
    }

    /// What the displayed balance leaves out: the excluded coins but those
    /// [`Self::in_round`], and [`Self::spent_in_block`].
    pub(crate) fn shown_out(&self) -> WalletCoreBalance {
        let mut out = Self::subtract(&self.balance, Some(&self.in_round));
        for (_, share) in self.spent_in_block.values() {
            out += *share;
        }
        out
    }

    /// What account `t`'s displayed balance leaves out: its excluded coins
    /// and those of [`Self::spent_in_block`].
    pub(crate) fn account_shown_out(&self, t: &AccountType) -> WalletCoreBalance {
        let mut out = self.accounts.get(t).copied().unwrap_or_default();
        for (_, share) in self.spent_in_block.values().filter(|(a, _)| a == t) {
            out += *share;
        }
        out
    }

    /// `balance` without `share` (`None`: nothing), bucket by bucket. What
    /// a bucket can't cover comes out of the others (locked, unconfirmed,
    /// confirmed, immature): key-wallet's cached buckets may predate
    /// a flag the share was read with (a funding's temporary lock), and the
    /// excluded coins are counted in none of them either way.
    pub(crate) fn subtract(
        balance: &WalletCoreBalance,
        share: Option<&WalletCoreBalance>,
    ) -> WalletCoreBalance {
        let Some(s) = share else {
            return *balance;
        };
        let mut left = [
            balance.locked(),
            balance.unconfirmed(),
            balance.confirmed(),
            balance.immature(),
        ];
        let want = [s.locked(), s.unconfirmed(), s.confirmed(), s.immature()];
        let mut owed = 0u64;
        for (b, w) in left.iter_mut().zip(want) {
            let taken = w.min(*b);
            *b -= taken;
            owed += w - taken;
        }
        for b in &mut left {
            let taken = owed.min(*b);
            *b -= taken;
            owed -= taken;
        }
        let [locked, unconfirmed, confirmed, immature] = left;
        WalletCoreBalance::new(confirmed, unconfirmed, immature, locked)
    }
}

impl SessionHub {
    /// Wallet `wallet`'s excluded coins as `core` (read under the manager's
    /// lock) and the history hold them now. Every surface that counts or
    /// offers coins reads this map and nothing else.
    pub(crate) fn excluded_coins(&self, wallet: WalletId, core: &ManagedWalletInfo) -> Exclusions {
        self.coin_exclusions(wallet, core, None).coins
    }

    pub(crate) fn recovery_exclusions(
        &self,
        wallet: WalletId,
        core: &ManagedWalletInfo,
    ) -> Exclusions {
        self.detect_truncation(wallet, core);
        self.coin_exclusions(wallet, core, None).coins
    }

    /// The inputs of `tx`, chosen earlier, that are not there any more: the change
    /// of a payment out of its block, or what is built on that, or a coin another such
    /// payment spends.
    pub(crate) fn inputs_gone(
        &self,
        wallet: WalletId,
        core: &ManagedWalletInfo,
        tx: &dashcore::Transaction,
    ) -> Vec<OutPoint> {
        self.detect_truncation(wallet, core);
        self.history.read_wallet(&wallet, |h| {
            if h.fork_replaced.is_empty() {
                return Vec::new();
            }
            let accounts = core.accounts.all_accounts();
            let recorded = |t: &Txid| accounts.iter().any(|a| a.has_transaction(t));
            let gone = |coin: &OutPoint| {
                let (mut todo, mut seen) = (vec![coin.txid], HashSet::new());
                while let Some(t) = todo.pop() {
                    let Some(e) = h.txs.get(&t).filter(|_| seen.insert(t)) else {
                        continue;
                    };
                    let locked = instant_locked(e) || core.instant_send_locks().contains(&t);
                    let out =
                        |replaced| e.is_abandoned() || still_out(e, replaced, recorded(&t), locked);
                    if h.fork_replaced.get(&t).is_some_and(out) {
                        return true;
                    }
                    if e.context.block_info().is_none() && !locked {
                        todo.extend(e.tx.input.iter().map(|i| i.previous_output.txid));
                    }
                }
                false
            };
            let txid = tx.txid();
            let of_another: HashSet<OutPoint> = (h.fork_replaced.keys())
                .filter(|t| **t != txid)
                .filter_map(|t| h.txs.get(t))
                .filter(|e| e.context.block_info().is_none() && !e.is_abandoned())
                .flat_map(|e| e.tx.input.iter().map(|i| i.previous_output))
                .collect();
            (tx.input.iter().map(|i| i.previous_output))
                .filter(|coin| gone(coin) || of_another.contains(coin))
                .collect()
        })
    }

    pub(crate) fn check_fork_spend(&self, wallet: WalletId) -> Result<(), EngineError> {
        let unknown = self
            .history
            .read_wallet(&wallet, |h| h.fork_restores.rescan_start_for_unknown());
        unknown.map_or(Ok(()), |start| Err(EngineError::RescanFirst(start)))
    }

    pub(crate) fn spend_exclusions(
        &self,
        wallet: WalletId,
        core: &ManagedWalletInfo,
    ) -> Result<Exclusions, EngineError> {
        let read = self.coin_exclusions(wallet, core, None);
        read.unknown
            .map_or(Ok(read.coins), |start| Err(EngineError::RescanFirst(start)))
    }

    /// [`Self::spend_exclusions`] without the coins that only the payment `again` holds, the
    /// coins [`Self::round_candidates`] names, for a caller that reads their handoff
    /// records itself, and those only `again` holds.
    pub(crate) fn spend_exclusions_in_round(
        &self,
        wallet: WalletId,
        core: &ManagedWalletInfo,
        again: Option<SentAgain<'_>>,
    ) -> Result<(Exclusions, BTreeSet<OutPoint>, BTreeSet<OutPoint>), EngineError> {
        let read = self.coin_exclusions(wallet, core, again);
        if let Some(start) = read.unknown {
            return Err(EngineError::RescanFirst(start));
        }
        let candidates = self.round_candidates(wallet, core, &read.lock_only);
        Ok((read.coins, candidates, read.free))
    }

    /// Of `lock_only` (coins excluded only because a verified lock spends
    /// them in a transaction the wallet has not seen), the CoinJoin
    /// account's coins no restore or rebroadcast hold keeps. Those with a
    /// final-inputs handoff record ([`crate::coinjoin::signed_into_round`])
    /// count in the displayed balances (#1682): the wallet signed them into
    /// a round, and that signature commits to the round's outputs, so the
    /// coin's value comes back in them once the wallet sees the transaction,
    /// which spends the coin in the same read. The lock is taken as the
    /// round's: a spend of the same coin by another install of the same
    /// seed would count too until the wallet sees it. Display only: nothing
    /// here frees a coin.
    fn round_candidates(
        &self,
        wallet: WalletId,
        core: &ManagedWalletInfo,
        lock_only: &BTreeSet<OutPoint>,
    ) -> BTreeSet<OutPoint> {
        if lock_only.is_empty() {
            return BTreeSet::new();
        }
        let mut coins: BTreeSet<OutPoint> = (core.accounts.coinjoin_accounts.values())
            .flat_map(|a| a.utxos.keys())
            .filter(|o| lock_only.contains(o))
            .copied()
            .collect();
        if coins.is_empty() {
            return coins;
        }
        let (txids, inputs) = self
            .history
            .read_wallet(&wallet, |h| h.restore_held_coins());
        let rebroadcast = self.rebroadcast_held(&wallet);
        coins.retain(|o| {
            !inputs.contains(o) && !txids.contains(&o.txid) && !rebroadcast.contains(o)
        });
        coins
    }

    /// [`Self::round_candidates`] with a final-inputs handoff record, read
    /// from the app database: point reads, only while a round's lock is
    /// ahead of its transaction.
    fn signed_round_inputs(
        &self,
        wallet: WalletId,
        core: &ManagedWalletInfo,
        lock_only: &BTreeSet<OutPoint>,
    ) -> BTreeSet<OutPoint> {
        let coins = self.round_candidates(wallet, core, lock_only);
        if coins.is_empty() {
            return coins;
        }
        let Some(db) = self.appdb.get().and_then(std::sync::Weak::upgrade) else {
            return BTreeSet::new();
        };
        let scope = dw_appdb::local_scope(&wallet.to_string());
        crate::coinjoin::signed_into_round(&db, &scope, coins).unwrap_or_else(|e| {
            tracing::warn!(error = %e, "could not read CoinJoin handoff records");
            BTreeSet::new()
        })
    }

    /// [`Self::recovery_exclusions`] for the payment of `again`, which is sent again: the
    /// coins only it holds are not among them.
    pub(crate) fn recovery_exclusions_again(
        &self,
        wallet: WalletId,
        core: &ManagedWalletInfo,
        again: SentAgain<'_>,
    ) -> Exclusions {
        self.detect_truncation(wallet, core);
        self.coin_exclusions(wallet, core, Some(again)).coins
    }

    /// Without the coins that only the payment of `again` holds. All of it is of one read
    /// of the history and the locks.
    fn coin_exclusions(
        &self,
        wallet: WalletId,
        core: &ManagedWalletInfo,
        again: Option<SentAgain<'_>>,
    ) -> CoinExclusions {
        self.observe_coins(wallet, core);
        #[cfg(test)]
        let skip = (self.skip_withhold).load(std::sync::atomic::Ordering::SeqCst);
        #[cfg(not(test))]
        let skip = false;
        let ((withheld, kept, defeated, unknown), all) =
            self.history.read_wallets_with_locks(|histories, locks| {
                let retired = self.retired_invalid(histories);
                let holds = |without: &BTreeSet<Txid>| {
                    let mut withheld = pending_invalid_outputs(core, histories, retired.clone());
                    let Some(h) = histories.get(&wallet) else {
                        return (withheld, LockHolds::default(), BTreeSet::new(), None);
                    };
                    if !skip {
                        withheld.extend(pending_unproven(core, h, without));
                    }
                    let mut kept = fork_kept_inputs(core, h, locks, without);
                    kept.extend(recordless_lock_inputs(core, h));
                    let unknown = h.fork_restores.rescan_start_for_unknown();
                    (
                        withheld,
                        kept,
                        defeated_outputs(core, h, histories),
                        unknown,
                    )
                };
                let its = (again.zip(histories.get(&wallet)))
                    .map_or(BTreeSet::new(), |(again, h)| again.replaced(h));
                let all = (!its.is_empty()).then(|| holds(&BTreeSet::new()));
                (holds(&its), all)
            });
        let rescan = self.rescan_held_but(&wallet, again.map(|a| a.tx.txid()).as_ref());
        let lock_only = if unknown.is_some() {
            BTreeSet::new()
        } else {
            let mut only = kept.only_unrecorded();
            only.retain(|o| !withheld.contains(o) && !rescan.contains(o) && !defeated.contains(o));
            only
        };
        let mut out: Exclusions = (withheld.into_iter())
            .map(|o| (o, ExclusionReason::PendingUnproven))
            .collect();
        out.extend((rescan.into_iter()).map(|o| (o, ExclusionReason::RescanHold)));
        out.extend(kept.all().map(|o| (o, ExclusionReason::ForkKeptLock)));
        out.extend(defeated.into_iter().map(|o| (o, ExclusionReason::Defeated)));
        if unknown.is_some() {
            out.extend(
                core.accounts
                    .all_funding_accounts()
                    .into_iter()
                    .flat_map(|a| a.utxos.keys().map(|o| (*o, ExclusionReason::ForkKeptLock))),
            );
        }
        let free = all.map_or(BTreeSet::new(), |(withheld, kept, ..)| {
            (withheld.into_iter().chain(kept.all()))
                .filter(|coin| !out.contains_key(coin))
                .collect()
        });
        CoinExclusions {
            coins: out,
            unknown,
            lock_only,
            free,
        }
    }

    /// The share of wallet `wallet`'s excluded coins in `core`'s balances.
    pub(crate) fn excluded_share(&self, wallet: WalletId, core: &ManagedWalletInfo) -> Excluded {
        let read = self.coin_exclusions(wallet, core, None);
        let mut excluded = Excluded::of(core, &read.coins);
        if read.unknown.is_some() {
            excluded.pending = excluded.total();
            excluded.fork_restores_unknown = true;
        } else {
            // No row shows what these are held for.
            let held = self.held_unlisted(&wallet);
            excluded.pending += (held.iter().filter_map(|o| excluded.coins.get(o)))
                .filter(|(_, _, reason)| !reason.listed())
                .map(|(_, share, _)| share.total())
                .sum::<u64>();
        }
        for o in self.signed_round_inputs(wallet, core, &read.lock_only) {
            if let Some((_, share, _)) = excluded.coins.get(&o) {
                excluded.in_round += *share;
            }
        }
        let tainted =
            (self.history).read_wallet(&wallet, |h| crate::coins::trust_on_unlock(&h.txs));
        excluded.unproven_trust =
            crate::coins::unproven_trust_value(core, &excluded.coins, &tainted);
        excluded.spent_in_block =
            (self.history).read_wallet(&wallet, |h| spent_in_block(core, h, &excluded.coins));
        excluded
    }

    /// Whether wallet `id` may hold withheld coins now or after its next
    /// change: some are, or its history holds an unmined transaction,
    /// neither abandoned nor InstantSend-locked, that spends a coin the
    /// history knows as the wallet's (its own input, claim or mark, or an
    /// output of a stored transaction), or it holds a verified lock, or the
    /// lock buffer has evicted one ([`fork_kept_inputs`]), or coins spent in
    /// a block are kept out of its balance ([`spent_in_block`]), or a block
    /// came again since its last read (`WalletState::reread_due`). A wallet
    /// event's balance is then read again with the excluded coins, not
    /// applied (an event's snapshot comes without them).
    pub(crate) fn may_withhold(&self, id: &WalletId) -> bool {
        let excluded = (self.wallet_state(id)).is_some_and(|s| {
            s.excluded.total() > 0
                || s.excluded.unproven_trust > 0
                || !s.excluded.spent_in_block.is_empty()
                || s.reread_due
        });
        excluded
            || (self.history).read_wallet(id, |h| {
                h.txs.values().any(crate::coins::unsettled_without_inputs)
            })
            || self.history.lock_buffer_overflowed()
            || !self.rescan_held(id).is_empty()
            || self.history.read_wallets_with_locks(|histories, locks| {
                locks.overflow
                    || histories
                        .values()
                        .any(|h| invalid_txids(h).next().is_some())
                    || !self.retired_invalid(histories).is_empty()
                    || histories.get(id).is_some_and(|h| {
                        !h.rescan_holds.is_empty()
                            || !h.session_locks.is_empty()
                            || !h.fork_kept_locks.is_empty()
                            || !h.fork_replaced.is_empty()
                            || !h.fork_kept_ancestor_inputs.is_empty()
                            || !h.uncertain_fork_spends.is_empty()
                            || !h.restored_fork_inputs.is_empty()
                            || h.shares_a_coin()
                            || h.fork_restores.holding()
                            || !h.lock_inputs.is_empty()
                            || (histories.values())
                                .flat_map(|o| o.defeats.keys())
                                .any(|t| {
                                    (h.txs.get(t)).is_some_and(|e| {
                                        e.context.block_info().is_none() && !e.is_abandoned()
                                    })
                                })
                            || (h.txs.iter()).any(|(t, e)| {
                                withholding_candidate(e) && spends_known_coin(h, t, e)
                            })
                    })
            })
    }
}

impl SessionHub {
    /// Keeps `id`'s invalid verdicts as it unloads, for the wallets still
    /// loaded. Only a history its load filled in full replaces those kept
    /// before; any other (a failed open's) adds to them.
    pub(crate) fn retire_invalid(&self, id: &WalletId, h: &WalletHistory) {
        let verdicts = invalid_txids(h);
        let mut retired = self
            .retired_invalid
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if h.loaded && !h.load_incomplete {
            retired.insert(*id, verdicts.collect());
        } else {
            retired.entry(*id).or_default().extend(verdicts);
        }
    }

    /// Keeps the invalid verdicts of the wallets `closed`, which this start
    /// leaves closed, as their durable drop marks name them (#1209): a
    /// verdict kept at an unload lives only as long as the session, and
    /// these wallets have no history to read until they are opened. A
    /// wallet whose marks do not read keeps none.
    pub(crate) fn retire_closed_invalid(
        &self,
        appdb: &dw_appdb::AppDb,
        closed: impl IntoIterator<Item = WalletId>,
    ) {
        for id in closed {
            let (dropped, read) = crate::tx_actions::load_dropped(appdb, id);
            if !read {
                tracing::warn!(wallet = %id, "a closed wallet's invalid verdicts do not read");
            }
            let invalid = (dropped.into_iter())
                .filter(|(_, cause)| {
                    matches!(
                        cause,
                        crate::history::DropCause::InvalidClaim
                            | crate::history::DropCause::InvalidSource
                    )
                })
                .map(|(t, _)| t);
            (self
                .retired_invalid
                .lock()
                .unwrap_or_else(|p| p.into_inner()))
            .entry(id)
            .or_default()
            .extend(invalid);
        }
    }

    /// The retired verdicts of the wallets whose history is not loaded in
    /// full.
    fn retired_invalid(&self, histories: &HashMap<WalletId, WalletHistory>) -> Vec<Txid> {
        let retired = self
            .retired_invalid
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        (retired.iter())
            .filter(|(w, _)| {
                !histories
                    .get(*w)
                    .is_some_and(|h| h.loaded && !h.load_incomplete)
            })
            .flat_map(|(_, t)| t.iter().copied())
            .collect()
    }
}

fn invalid_txids(h: &WalletHistory) -> impl Iterator<Item = Txid> + '_ {
    h.drops
        .keys()
        .filter(|t| h.dead_claim(t).is_some())
        .copied()
        .chain(h.checking_claims.iter().copied())
}

fn pending_invalid_outputs(
    core: &ManagedWalletInfo,
    histories: &HashMap<WalletId, WalletHistory>,
    retired: Vec<Txid>,
) -> BTreeSet<OutPoint> {
    let mut invalid: HashSet<Txid> = (histories.values().flat_map(invalid_txids))
        .chain(retired)
        .collect();
    if invalid.is_empty() {
        return BTreeSet::new();
    }
    let accounts = core.accounts.all_accounts();
    let locks = core.instant_send_locks();
    let settled: HashSet<Txid> = accounts
        .iter()
        .flat_map(|a| a.transactions().iter())
        .filter(|(_, r)| {
            !matches!(
                r.context,
                key_wallet::transaction_checking::TransactionContext::Mempool
            )
        })
        .map(|(t, _)| *t)
        .chain(locks.iter().copied())
        .chain(
            histories
                .values()
                .flat_map(|h| {
                    h.txs.iter().filter(|(t, e)| {
                        e.context.block_info().is_some() || h.knows_instant_lock(t, e)
                    })
                })
                .map(|(t, _)| *t),
        )
        .chain(
            histories
                .values()
                .flat_map(|h| h.lock_parents.keys().copied()),
        )
        .collect();
    let settled =
        |t: &Txid| settled.contains(t) || accounts.iter().any(|a| a.transaction_is_finalized(t));
    invalid.retain(|t| !settled(t));
    let transactions = histories
        .values()
        .flat_map(|h| h.txs.iter().map(|(t, e)| (t, &e.tx)))
        .chain(
            accounts
                .iter()
                .flat_map(|a| a.transactions().iter().map(|(t, r)| (t, &r.transaction))),
        );
    let mut children: HashMap<Txid, Vec<Txid>> = HashMap::new();
    for (t, tx) in transactions.filter(|(t, _)| !settled(t)) {
        for i in &tx.input {
            children.entry(i.previous_output.txid).or_default().push(*t);
        }
    }
    let mut todo: Vec<_> = invalid.iter().copied().collect();
    while let Some(t) = todo.pop() {
        for c in children.get(&t).into_iter().flatten() {
            if invalid.insert(*c) {
                todo.push(*c);
            }
        }
    }
    core.accounts
        .all_funding_accounts()
        .into_iter()
        .flat_map(|a| a.utxos.keys())
        .filter(|o| invalid.contains(&o.txid))
        .copied()
        .collect()
}

/// Whether what `e` pays is not there as long as `replaced`, its mark, names the block it
/// was in: until key-wallet records it again in a block, or `locked`.
fn still_out(
    e: &TxEntry,
    replaced: &crate::fork_marks::ForkMark,
    recorded: bool,
    locked: bool,
) -> bool {
    let block = e.context.block_info().map(|b| b.block_hash());
    crate::fork_marks::still_replaced(replaced.block, block)
        && !(recorded && (block.is_some() || locked))
}

/// Unmined, neither abandoned nor InstantSend-locked as the history holds
/// it.
fn withholding_candidate(e: &TxEntry) -> bool {
    e.context.block_info().is_none() && !e.abandoned && !instant_locked(e)
}

/// Whether the history holds `o`, input `n` of `t`, as the wallet's: an
/// own input of `e`, or claimed or marked by `t`.
fn history_owns(h: &WalletHistory, t: &Txid, n: u32, o: &OutPoint, e: &TxEntry) -> bool {
    e.own_inputs.contains_key(&n)
        || h.claimed.get(o) == Some(t)
        || h.marked.get(t).is_some_and(|m| m.contains(o))
}

/// Whether `e` spends a coin the history alone knows as the wallet's,
/// as [`pending_unproven`]'s ownership test can find it without key-wallet.
fn spends_known_coin(h: &WalletHistory, t: &Txid, e: &TxEntry) -> bool {
    (e.tx.input.iter().zip(0u32..)).any(|(i, n)| {
        let o = &i.previous_output;
        history_owns(h, t, n, o, e) || h.txs.contains_key(&o.txid)
    })
}

/// The coins of `core` that a payment of [`WalletHistory::fork_kept_locks`]
/// spends, which key-wallet holds unspent: a fork gave them back when it
/// removed that payment. Held while the history keeps the payment out of a
/// block and key-wallet holds no record of it. Its block, or its record seen
/// again, ends the hold: key-wallet then spends them itself. So does a
/// winner's block that spends them (key-wallet no longer holds them), an
/// abandon the ChainLock exception lets through, and the end of the session.
/// Also includes restored inputs from removed ancestors and from spends
/// whose lock may have been evicted.
///
/// With the session's lock buffer, it also holds what a truncation the
/// history has not applied yet (or an unrecorded lock) would: coins a
/// buffered verified lock spends whose spender key-wallet does not record
/// (even one the history abandoned: the lock outranks it), inputs of a
/// verified session lock whose spender key-wallet holds no record of (not
/// yet processed, or still in a block in the history that key-wallet no
/// longer holds), and, once the lock buffer has evicted evidence, inputs of
/// any spend the history holds in a block that key-wallet does not record.
/// Key-wallet recording the spender ends the hold.
///
/// Returns the held coins in two sets: those held for any other reason,
/// and those a verified lock holds whose transaction neither key-wallet
/// nor the history records ([`LockHolds`]).
fn fork_kept_inputs(
    core: &ManagedWalletInfo,
    h: &WalletHistory,
    locks: &EarlyInstantLocks,
    without: &BTreeSet<Txid>,
) -> LockHolds {
    if h.fork_kept_locks.is_empty()
        && h.fork_replaced.is_empty()
        && h.fork_kept_ancestor_inputs.is_empty()
        && h.uncertain_fork_spends.is_empty()
        && h.restored_fork_inputs.is_empty()
        && !h.shares_a_coin()
        && !h.fork_restores.holding()
        && h.session_locks.is_empty()
        && locks.spends.is_empty()
        && !locks.overflow
    {
        return LockHolds::default();
    }
    let accounts = core.accounts.all_accounts();
    let recorded = |t: &Txid| {
        accounts.iter().any(|a| {
            !a.managed_account_type()
                .to_account_type()
                .is_contact_owned()
                && a.has_transaction(t)
        })
    };
    let funding = core.accounts.all_funding_accounts();
    let unspent = |o: &OutPoint| funding.iter().any(|a| a.utxos.contains_key(o));
    let inputs = |e: &TxEntry| e.tx.input.iter().map(|i| i.previous_output).collect();
    // Key-wallet keeps the coins of a payment a fork took out of its block, and so
    // knows the payment when a block has it again.
    let replaced = h.fork_replaced.keys().filter(|t| !without.contains(*t));
    let kept = (h.fork_kept_locks.iter().chain(replaced))
        .filter(|t| !recorded(t))
        .filter_map(|t| h.txs.get(t))
        .filter(|e| e.context.block_info().is_none() && !e.is_abandoned())
        .map(inputs);
    // Only one payment claims a coin that several spend.
    let waits = |t: &Txid| !without.contains(t) && !recorded(t) && h.may_wait(t);
    let shared = (h.shared_coins.iter())
        .filter(|(_, t)| waits(t))
        .map(|(coin, _)| *coin);
    let locked = (h.session_locks.iter())
        .filter(|t| !recorded(t))
        .filter_map(|t| h.txs.get(t))
        .filter(|e| !e.is_abandoned())
        .map(inputs);
    let locked_unrecorded = (h.session_locks.iter())
        .filter(|&t| !recorded(t) && !h.txs.contains_key(t))
        .filter_map(|t| locks.inputs.get(t).cloned())
        .flatten();
    let evicted = (h.txs.iter())
        .filter(|_| locks.overflow)
        .filter(|(_, e)| e.context.block_info().is_some() && !e.is_abandoned())
        .filter(|(_, e)| e.tx.input.iter().any(|i| unspent(&i.previous_output)))
        .filter(|(t, _)| !recorded(t))
        .map(|(_, e)| inputs(e));
    let buffered = |in_history: bool| {
        let spent = move |o: &&OutPoint| {
            locks.spends.get(*o).is_some_and(|by| {
                by.iter()
                    .any(|t| !recorded(t) && h.txs.contains_key(t) == in_history)
            })
        };
        (funding.iter())
            .flat_map(|a| a.utxos.keys())
            .filter(spent)
            .copied()
            .collect::<Vec<_>>()
    };
    LockHolds {
        other: kept
            .chain(locked)
            .chain(evicted)
            .flat_map(|i: Vec<OutPoint>| i)
            .chain(buffered(true))
            .chain(h.fork_kept_ancestor_inputs.values().flatten().copied())
            .chain(h.uncertain_fork_spends.values().flatten().copied())
            .chain(h.restored_fork_inputs.iter().copied())
            .chain(shared)
            .chain(h.fork_restores.held())
            .filter(unspent)
            .collect(),
        unrecorded: locked_unrecorded
            .chain(buffered(false))
            .filter(unspent)
            .collect(),
    }
}

/// Coins a verified InstantSend lock holds, split by what else the wallet
/// knows of the locked transaction.
#[derive(Debug, Default)]
struct LockHolds {
    /// Held for a fork, an evicted lock, or a locked transaction the
    /// history holds but key-wallet does not record.
    other: BTreeSet<OutPoint>,
    /// Held by a verified lock whose transaction neither key-wallet nor the
    /// history has seen yet: the network spent them in a transaction the
    /// wallet will see in the mempool or a block.
    unrecorded: BTreeSet<OutPoint>,
}

impl LockHolds {
    fn extend(&mut self, more: Self) {
        self.other.extend(more.other);
        self.unrecorded.extend(more.unrecorded);
    }

    fn all(&self) -> impl Iterator<Item = OutPoint> + '_ {
        self.other.union(&self.unrecorded).copied()
    }

    /// The coins held only by a lock of an unseen transaction.
    fn only_unrecorded(&self) -> BTreeSet<OutPoint> {
        self.unrecorded.difference(&self.other).copied().collect()
    }
}

/// The coins of `core` that a verified InstantSend lock stored with no
/// record names (#611): key-wallet holds them unspent, as no record of
/// the locked transaction spends them, while the network holds them spent.
/// Held while key-wallet holds them and no record of that transaction; its
/// block, a winner's block spending them, its record seen again or an
/// abandon of it the ChainLock exception lets through ends the hold, and so
/// does the next load once the store no longer holds the lock without a
/// record.
fn recordless_lock_inputs(core: &ManagedWalletInfo, h: &WalletHistory) -> LockHolds {
    if h.lock_inputs.is_empty() {
        return LockHolds::default();
    }
    let accounts = core.accounts.all_accounts();
    let recorded = |t: &Txid| {
        accounts.iter().any(|a| {
            !a.managed_account_type()
                .to_account_type()
                .is_contact_owned()
                && a.has_transaction(t)
        })
    };
    let funding = core.accounts.all_funding_accounts();
    let unspent = |o: &OutPoint| funding.iter().any(|a| a.utxos.contains_key(o));
    let held = |in_history: bool| {
        (h.lock_inputs.iter())
            .filter(|&(t, _)| !recorded(t))
            .filter(move |&(t, _)| match h.txs.get(t) {
                Some(e) => in_history && !e.is_abandoned(),
                None => !in_history,
            })
            .flat_map(|(_, inputs)| inputs.iter().copied())
            .filter(unspent)
            .collect()
    };
    LockHolds {
        other: held(true),
        unrecorded: held(false),
    }
}

/// The coins of `core` that an unmined payment of a loaded wallet's
/// [`WalletHistory::defeats`] pays, and those of every unmined transaction
/// of `h` or `core` built on one: a ChainLocked block spends the payment's
/// input, so no lock makes it confirm (DIP-10, #1567). key-wallet can hold
/// such a payment again whether or not its abandon's sweep ended (a cut
/// abandon, or a store that gave back what an older build's sweep took).
/// Nothing is swept, marked or freed here: the payment in a block, or its
/// defeat voided or cleared, brings them back at the next read.
fn defeated_outputs(
    core: &ManagedWalletInfo,
    h: &WalletHistory,
    histories: &HashMap<WalletId, WalletHistory>,
) -> BTreeSet<OutPoint> {
    let accounts = core.accounts.all_accounts();
    let mined = |t: &Txid| {
        (histories.values())
            .any(|h| (h.txs.get(t)).is_some_and(|e| e.context.block_info().is_some()))
            || (accounts.iter()).any(|a| {
                (a.transactions().get(t)).is_some_and(|r| r.context.block_info().is_some())
            })
    };
    let mut dead: HashSet<Txid> = (histories.values())
        .flat_map(|h| h.defeats.keys())
        .filter(|t| !mined(t))
        .copied()
        .collect();
    if dead.is_empty() {
        return BTreeSet::new();
    }
    let records = (accounts.iter())
        .flat_map(|a| a.transactions().iter())
        .map(|(t, r)| (t, &r.transaction));
    let mut children: HashMap<Txid, HashSet<Txid>> = HashMap::new();
    for (t, tx) in records.chain(h.txs.iter().map(|(t, e)| (t, &e.tx))) {
        if !mined(t) {
            for i in &tx.input {
                children
                    .entry(i.previous_output.txid)
                    .or_default()
                    .insert(*t);
            }
        }
    }
    let mut todo: Vec<Txid> = dead.iter().copied().collect();
    while let Some(t) = todo.pop() {
        for c in children.get(&t).into_iter().flatten() {
            if dead.insert(*c) {
                todo.push(*c);
            }
        }
    }
    (core.accounts.all_funding_accounts().into_iter())
        .flat_map(|a| a.utxos.keys())
        .filter(|o| dead.contains(&o.txid))
        .copied()
        .collect()
}

/// The coins of `core`, but those `excluded` keeps out already, that a
/// transaction of the history in a block spends, each with
/// its account and share. A scan below the wallet's checkpoint after a
/// restart delivers a block again: key-wallet credits the coins its outputs
/// paid when the spender's record went at its ChainLock (the spent marks a
/// load rebuilds come from the records it keeps), and holds them until the
/// spender's block comes again.
fn spent_in_block(
    core: &ManagedWalletInfo,
    h: &WalletHistory,
    excluded: &BTreeMap<OutPoint, (AccountType, WalletCoreBalance, ExclusionReason)>,
) -> BTreeMap<OutPoint, (AccountType, WalletCoreBalance)> {
    let height = core.last_processed_height();
    let mut held: HashMap<OutPoint, (AccountType, WalletCoreBalance)> = HashMap::new();
    for account in core.accounts.all_funding_accounts() {
        let t = account.managed_account_type().to_account_type();
        for u in (account.utxos.values()).filter(|u| !excluded.contains_key(&u.outpoint)) {
            let share = share_of(u, height);
            if share.total() > 0 {
                held.insert(u.outpoint, (t, share));
            }
        }
    }
    let mut out = BTreeMap::new();
    for e in (h.txs.values()).filter(|e| e.context.block_info().is_some()) {
        if held.is_empty() {
            break;
        }
        for i in &e.tx.input {
            if let Some(coin) = held.remove(&i.previous_output) {
                out.insert(i.previous_output, coin);
            }
        }
    }
    out
}

/// The payments of `h` out of their block that the coins of `tx` come from.
fn replaced_origins(h: &WalletHistory, tx: &dashcore::Transaction) -> BTreeSet<Txid> {
    let parents = |tx: &dashcore::Transaction| -> Vec<Txid> {
        tx.input.iter().map(|i| i.previous_output.txid).collect()
    };
    let (mut todo, mut seen) = (parents(tx), BTreeSet::new());
    while let Some(t) = todo.pop() {
        let open = |e: &&TxEntry| e.context.block_info().is_none() && !e.is_abandoned();
        if let Some(e) = h.txs.get(&t).filter(open).filter(|_| seen.insert(t)) {
            todo.extend(parents(&e.tx));
        }
    }
    seen.retain(|t| h.fork_replaced.contains_key(t));
    seen
}

/// E1 (Q100): the coins of `core` withheld because a payment they descend
/// from may never confirm. A root is a payment of the history that is
/// unmined, not abandoned, not InstantSend-locked (by the history or by
/// key-wallet's locks), that key-wallet holds no record of, and that
/// spends a coin of the wallet which nothing else holds spent: not in
/// key-wallet's observed spends, spent by no other transaction of the
/// history that is not abandoned, and not an unspent coin of key-wallet's
/// (only the payment's own claim holds it). A claim the store's repair put
/// back pending is no such other spender: a peer's spend it could not
/// judge proves nothing about the coin. When the load could not read
/// those claims, no other spender counts. The root's outputs that
/// key-wallet holds unspent are withheld, and so is every output of an
/// unmined transaction built on a withheld one that is neither abandoned
/// nor InstantSend-locked (a lock on it proves its inputs). A stored record
/// a fork replaced the block of (`crate::fork_marks`, #1219) is a root too
/// while it is still in that block or out of one, whatever it spends: only
/// a block or a lock ends that once key-wallet records it again.
/// Payments of `without` are none.
fn pending_unproven(
    core: &ManagedWalletInfo,
    h: &WalletHistory,
    without: &BTreeSet<Txid>,
) -> BTreeSet<OutPoint> {
    let txs = &h.txs;
    if !txs.values().any(withholding_candidate) && h.fork_replaced.is_empty() {
        return BTreeSet::new();
    }
    let funding = core.accounts.all_funding_accounts();
    let unspent = |o: &OutPoint| funding.iter().any(|a| a.utxos.contains_key(o));
    let accounts = core.accounts.all_accounts();
    let recorded = |t: &Txid| accounts.iter().any(|a| a.has_transaction(t));
    let observed = core.observed_spent_outpoints();
    let locks = core.instant_send_locks();
    let network = core.network();
    let proves = |t: &Txid| !h.put_back_unread && !h.put_back.contains(t);
    let mut spenders: HashMap<OutPoint, Vec<Txid>> = HashMap::new();
    for (t, e) in txs.iter().filter(|(t, e)| !e.is_abandoned() && proves(t)) {
        for i in &e.tx.input {
            spenders.entry(i.previous_output).or_default().push(*t);
        }
    }
    let owns = |o: &OutPoint, t: &Txid, index: u32, e: &TxEntry| {
        history_owns(h, t, index, o, e)
            || (txs.get(&o.txid))
                .and_then(|p| p.tx.output.get(o.vout as usize))
                .and_then(|out| Address::from_script(&out.script_pubkey, network).ok())
                .is_some_and(|a| crate::coins::wallet_owns(core, &a))
    };
    let unproven = |o: &OutPoint, t: &Txid, index: u32, e: &TxEntry| {
        !observed.contains_key(o)
            && !unspent(o)
            && (spenders.get(o)).is_none_or(|s| s.iter().all(|s| s == t))
            && owns(o, t, index, e)
    };
    let mut withheld: HashSet<Txid> = (txs.iter())
        .filter(|(t, e)| withholding_candidate(e) && !locks.contains(*t) && !recorded(t))
        .filter(|(t, e)| {
            (e.tx.input.iter().zip(0u32..)).any(|(i, n)| unproven(&i.previous_output, t, n, e))
        })
        .map(|(t, _)| *t)
        .collect();
    withheld.extend((h.fork_replaced.iter()).filter_map(|(t, replaced)| {
        let e = txs.get(t)?;
        let locked = instant_locked(e) || locks.contains(t);
        (!e.is_abandoned() && still_out(e, replaced, recorded(t), locked)).then_some(*t)
    }));
    withheld.retain(|t| !without.contains(t));
    if withheld.is_empty() {
        return BTreeSet::new();
    }
    let mut todo: Vec<Txid> = withheld.iter().copied().collect();
    let mut children: HashMap<Txid, Vec<Txid>> = HashMap::new();
    for (t, e) in txs.iter() {
        if withholding_candidate(e) && !locks.contains(t) {
            for i in &e.tx.input {
                children.entry(i.previous_output.txid).or_default().push(*t);
            }
        }
    }
    while let Some(t) = todo.pop() {
        for c in children.get(&t).into_iter().flatten() {
            if !without.contains(c) && withheld.insert(*c) {
                todo.push(*c);
            }
        }
    }
    (funding.iter())
        .flat_map(|a| a.utxos.keys())
        .filter(|o| withheld.contains(&o.txid))
        .copied()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(confirmed: u64, unconfirmed: u64, immature: u64, locked: u64) -> WalletCoreBalance {
        WalletCoreBalance::new(confirmed, unconfirmed, immature, locked)
    }

    #[test]
    fn a_share_comes_out_of_its_own_buckets() {
        let got = Excluded::subtract(&b(10, 7, 3, 2), Some(&b(4, 5, 0, 2)));
        assert_eq!(got, b(6, 2, 3, 0));
    }

    #[test]
    fn a_coin_read_locked_while_its_bucket_counts_it_unlocked_is_still_taken_out() {
        let got = Excluded::subtract(&b(10, 5, 0, 0), Some(&b(0, 0, 0, 5)));
        assert_eq!(got.total(), 10);
        assert_eq!(got, b(10, 0, 0, 0));
    }

    #[test]
    fn a_coin_read_unlocked_while_its_bucket_counts_it_locked_is_still_taken_out() {
        let got = Excluded::subtract(&b(10, 0, 0, 5), Some(&b(0, 5, 0, 0)));
        assert_eq!(got, b(10, 0, 0, 0));
    }

    #[test]
    fn nothing_goes_below_zero() {
        let got = Excluded::subtract(&b(1, 1, 0, 0), Some(&b(5, 5, 0, 0)));
        assert_eq!(got, b(0, 0, 0, 0));
    }

    /// The balance is read again while a payment is out of its block, also one that
    /// spends no coin of the wallet, and while two payments share a coin.
    #[test]
    fn a_payment_out_of_its_block_and_a_shared_coin_can_withhold() {
        struct NoEvents;
        impl crate::EventSink for NoEvents {
            fn emit(&self, _event: crate::EngineEvent) {}
        }
        let network = crate::DashNetwork::Regtest;
        let hub = SessionHub::new(network, std::sync::Arc::new(NoEvents));
        let id = WalletId([1; 32]);
        assert!(!hub.may_withhold(&id));
        let mark = crate::fork_marks::ForkMark {
            block: None,
            locked: false,
        };
        (hub.history).with_wallet(id, |h| {
            h.fork_replaced.insert(Txid::from_byte_array([2; 32]), mark);
        });
        assert!(hub.may_withhold(&id));
        let other = WalletId([2; 32]);
        assert!(!hub.may_withhold(&other));
        (hub.history).with_wallet(other, |h| {
            (h.shared_coins).insert((OutPoint::null(), Txid::from_byte_array([2; 32])));
        });
        assert!(hub.may_withhold(&other));
    }

    /// A shared coin has the balance read again only while one of its payments waits: one the
    /// history doesn't list may, one abandoned or in a block doesn't, until it waits again.
    #[test]
    fn a_shared_coin_can_withhold_only_while_a_payment_of_it_waits() {
        use key_wallet::transaction_checking::TransactionContext;
        struct NoEvents;
        impl crate::EventSink for NoEvents {
            fn emit(&self, _event: crate::EngineEvent) {}
        }
        let network = crate::DashNetwork::Regtest;
        let hub = SessionHub::new(network, std::sync::Arc::new(NoEvents));
        let id = WalletId([1; 32]);
        let entry = TxEntry {
            tx: dashcore::Transaction {
                version: 2,
                lock_time: 0,
                input: Vec::new(),
                output: Vec::new(),
                special_transaction_payload: None,
            },
            context: TransactionContext::Mempool,
            instant_locked: false,
            first_seen: None,
            own_inputs: Default::default(),
            abandoned: true,
        };
        let txid = entry.tx.txid();
        let may = |change: &dyn Fn(&mut WalletHistory)| {
            (hub.history).with_wallet(id, |h| change(h));
            hub.may_withhold(&id)
        };
        assert!(may(&|h| {
            h.shared_coins.insert((OutPoint::null(), txid));
        }));
        assert!(!may(&|h| {
            h.txs.insert(txid, entry.clone());
        }));
        assert!(may(&|h| h.txs.get_mut(&txid).unwrap().abandoned = false));
        let block = key_wallet::transaction_checking::BlockInfo::new(
            9,
            dashcore::BlockHash::from_byte_array([9; 32]),
            0,
        );
        let mined = TransactionContext::InBlock(block);
        assert!(!may(
            &|h| h.txs.get_mut(&txid).unwrap().context = mined.clone()
        ));
        let out = TransactionContext::Mempool;
        assert!(may(&|h| h.txs.get_mut(&txid).unwrap().context = out.clone()));
    }
}
