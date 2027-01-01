//! A payment that is handed to its seller, as a payment request asks, in step with Abandon.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::str::FromStr;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use dashcore::{OutPoint, Txid};
use tokio::sync::watch;

use crate::{EngineError, NetworkSession, TxActionRefusal, WalletId};

/// How long an abandon waits for a seller's answer: a little more than the app does for one.
#[cfg(not(test))]
const LONGEST: Duration = Duration::from_secs(40);
#[cfg(test)]
const LONGEST: Duration = Duration::from_secs(15);

pub(crate) type Payment = (WalletId, Txid);

#[derive(Default)]
struct Posts {
    /// The payments being handed over. Whoever waits for one hears it go from here.
    running: HashMap<Payment, watch::Sender<()>>,
    /// How often this session a seller confirmed one.
    confirmed: HashMap<Payment, u32>,
}

/// The payments of a session handed to their sellers.
#[derive(Default)]
pub(crate) struct SellerPosts(Mutex<Posts>);

/// The moment a person chose Abandon or Remove unconfirmed, which can wait for a seller.
pub(crate) struct Press {
    confirmed: HashMap<Payment, u32>,
    /// What each abandon that had to wait would have taken then.
    plans: Mutex<HashMap<Payment, HashSet<Txid>>>,
}

impl SellerPosts {
    fn posts(&self) -> std::sync::MutexGuard<'_, Posts> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(crate) fn press(&self) -> Press {
        Press {
            confirmed: self.posts().confirmed.clone(),
            plans: Mutex::default(),
        }
    }

    /// Begins to hand `payment` over, one at a time: an abandon waits as long as one post can
    /// take. Returns whether it was not being handed over yet.
    fn begin(&self, payment: Payment) -> bool {
        let mut posts = self.posts();
        let Entry::Vacant(running) = posts.running.entry(payment) else {
            return false;
        };
        running.insert(watch::Sender::new(()));
        true
    }

    /// Returns whether an abandon still waited for it.
    fn end(&self, payment: Payment, confirmed: bool) -> bool {
        let mut posts = self.posts();
        if confirmed {
            *posts.confirmed.entry(payment).or_default() += 1;
        }
        posts.running.remove(&payment).is_some()
    }

    /// Whether an abandon of `root`, chosen at `press`, may take `plan`: none of them is being
    /// handed to its seller, was confirmed since, or was made while one was waited for. The
    /// caller holds the wallet's abandon gate.
    pub(crate) fn judge(
        &self,
        wallet: WalletId,
        root: Txid,
        plan: HashSet<Txid>,
        press: Option<&Press>,
    ) -> Result<(), TxActionRefusal> {
        let posts = self.posts();
        let running = |t: &&Txid| posts.running.contains_key(&(wallet, **t));
        if let Some(posted) = plan.iter().find(running).copied() {
            if let Some(press) = press {
                let mut plans = press.plans.lock().unwrap_or_else(|p| p.into_inner());
                plans.entry((wallet, root)).or_insert(plan);
            }
            return Err(TxActionRefusal::WithSeller(posted));
        }
        let Some(press) = press else { return Ok(()) };
        let confirmed = |t: &&Txid| press.confirmed_since(&posts, (wallet, **t));
        if let Some(posted) = plan.iter().find(confirmed) {
            return Err(TxActionRefusal::WithSeller(*posted));
        }
        let plans = press.plans.lock().unwrap_or_else(|p| p.into_inner());
        match plans.get(&(wallet, root)) {
            Some(first) if !plan.is_subset(first) => Err(TxActionRefusal::Changed),
            _ => Ok(()),
        }
    }

    /// Returns once `payment` is no longer being handed over, at the latest after [`LONGEST`]:
    /// it holds no abandon up any more then.
    async fn answered(&self, payment: Payment) {
        let answer = self.posts().running.get(&payment).map(|r| r.subscribe());
        let Some(mut answer) = answer else { return };
        let ended = tokio::time::timeout(LONGEST, answer.changed()).await;
        if ended.is_err() {
            self.posts().running.remove(&payment);
        }
    }
}

impl Press {
    fn confirmed_since(&self, posts: &Posts, payment: Payment) -> bool {
        posts.confirmed.get(&payment) != self.confirmed.get(&payment)
    }
}

/// A payment being handed to its seller: an abandon of it waits until this ends.
pub struct SellerPost {
    session: Weak<NetworkSession>,
    payment: Payment,
    /// It was abandoned before the network had it, and is marked so.
    marked: bool,
    ended: bool,
}

impl SellerPost {
    /// The seller answered: `confirmed` the payment, or not.
    pub async fn end(mut self, confirmed: bool) {
        self.ended = true;
        let Some(session) = self.session.upgrade() else {
            return;
        };
        let waited_for = session.seller_posts.end(self.payment, confirmed);
        if confirmed && (self.marked || !waited_for) {
            session.seller_has(self.payment).await;
        }
    }
}

impl Drop for SellerPost {
    fn drop(&mut self) {
        if !self.ended
            && let Some(session) = self.session.upgrade()
        {
            session.seller_posts.end(self.payment, false);
        }
    }
}

impl NetworkSession {
    /// Begins to hand the payment `txid` of `wallet` to its seller, unless it is abandoned or is
    /// being handed over already. One step with the abandon's own: it is marked before this
    /// looks, or it waits. It ends with what this returns, also when that is dropped.
    pub async fn hand_to_seller(
        self: &Arc<Self>,
        wallet: WalletId,
        txid: &str,
    ) -> Result<Option<SellerPost>, EngineError> {
        let txid = Txid::from_str(txid)
            .map_err(|e| EngineError::InvalidArgument(format!("transaction id: {e}")))?;
        let _op = self.enter().await?;
        let _abandon = self.abandon_gate(wallet).read_owned().await;
        let marked = self.read_abandon_mark(wallet, txid).await?;
        if marked && !self.network_has(wallet, &txid) {
            return Ok(None);
        }
        if !self.seller_posts.begin((wallet, txid)) {
            return Ok(None);
        }
        Ok(Some(SellerPost {
            session: Arc::downgrade(self),
            payment: (wallet, txid),
            marked,
            ended: false,
        }))
    }

    /// Whether the network has `txid` although it is marked abandoned: its seller gets it then.
    /// One the history does not list stays abandoned, and so does one whose lock only an
    /// unverified row has or a ChainLocked payment beat. This may be stricter than what Activity
    /// shows, never looser.
    pub(crate) fn network_has(&self, wallet: WalletId, txid: &Txid) -> bool {
        (self.hub.history).read_wallet(&wallet, |h| {
            let doubted = h.fork_unverified.contains(txid) || h.defeats.contains_key(txid);
            (h.txs.get(txid))
                .is_some_and(|e| e.context.block_info().is_some() || (e.network_has() && !doubted))
        })
    }

    /// Whether [`Self::network_has`] `txid` for good.
    pub(crate) fn network_settled(&self, wallet: WalletId, txid: &Txid) -> bool {
        self.network_has(wallet, txid)
            && (self.hub.history).read_wallet(&wallet, |h| {
                let doubted = h.fork_unverified.contains(txid) || h.defeats.contains_key(txid);
                (h.txs.get(txid)).is_some_and(|e| {
                    e.context.is_chain_locked() || (e.network_settled() && !doubted)
                })
            })
    }

    /// The ids of the payments of `wallet` that were abandoned, each with whether the network
    /// has it all the same: it is abandoned no longer then.
    pub async fn abandoned_payments(
        &self,
        wallet: WalletId,
    ) -> Result<HashMap<String, bool>, EngineError> {
        let abandoned = self
            .appdb_op(move |db| crate::tx_actions::abandoned_txids(db, wallet))
            .await?;
        Ok((abandoned.iter())
            .map(|txid| (txid.to_string(), self.network_has(wallet, txid)))
            .collect())
    }

    /// The seller confirmed the payment `txid` after its abandon, or after one no longer waited
    /// for that: it waits again if it is abandoned, or once that abandon has it. No other abandon
    /// begins before the payment is stored and shows so.
    async fn seller_has(self: &Arc<Self>, (wallet, txid): Payment) {
        let _abandon = self.abandon_gate(wallet).write_owned().await;
        match self.ends_its_abandon(wallet, txid).await {
            Ok(Some(again)) => self.waits_again(wallet, again).await,
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(%wallet, %txid, %error, "a payment its seller confirmed stays abandoned");
            }
        }
    }

    /// Stores the payment `txid` of `wallet` as sent where it is abandoned, and no longer so.
    async fn ends_its_abandon(
        &self,
        wallet: WalletId,
        txid: Txid,
    ) -> Result<Option<crate::tx_actions::SentAgain>, EngineError> {
        let listed = self.hub.history.get(&wallet, &txid);
        let mark = (self.appdb_op(move |db| Ok(crate::tx_actions::load_sent(db, wallet).0)))
            .await?
            .remove(&txid)
            .unwrap_or_default();
        let mut own: HashMap<OutPoint, Option<(u64, String)>> = (mark.coins.iter())
            .map(|coin| (*coin, mark.inputs.get(coin).cloned()))
            .collect();
        if let Some(e) = &listed {
            let its = (e.own_inputs.iter())
                .filter_map(|(n, of)| Some((e.tx.input.get(*n as usize)?.previous_output, of)));
            own.extend(its.map(|(coin, (value, a))| (coin, Some((*value, a.to_string())))));
        }
        let Some(tx) = listed.map(|e| e.tx).or(mark.tx) else {
            return Ok(None);
        };
        let own = own.into_iter().collect();
        let (_, again, stored) = self.store_sent(wallet, tx, own, true).await?;
        // It is on its way, stored or not.
        if let Err(error) = stored {
            tracing::warn!(%wallet, %txid, %error, "a payment its seller confirmed is not stored as sent");
        }
        Ok(again)
    }

    /// Whether the abandon that ended with `done` is to be tried again: it had to wait for a
    /// seller, who has answered now and did not confirm the payment.
    pub(crate) async fn seller_answered(
        &self,
        wallet: WalletId,
        press: &Press,
        done: &Result<(), EngineError>,
    ) -> Result<bool, EngineError> {
        let Err(EngineError::TxActionRefused(TxActionRefusal::WithSeller(posted))) = done else {
            return Ok(false);
        };
        let payment = (wallet, *posted);
        self.seller_posts.answered(payment).await;
        if press.confirmed_since(&self.seller_posts.posts(), payment) {
            return Ok(false);
        }
        self.still_unlocked().map(|()| true)
    }

    /// Waits for the sellers' answers to `posted`.
    pub(crate) async fn sellers_answer(&self, posted: impl Iterator<Item = &Payment>) {
        futures_util::future::join_all(posted.map(|p| self.seller_posts.answered(*p))).await;
    }

    /// Nothing is abandoned for a person who locked the wallet meanwhile.
    pub(crate) fn still_unlocked(&self) -> Result<(), EngineError> {
        match self.vault().lock_state() {
            dw_vault::LockState::Locked | dw_vault::LockState::UnlockedMixingOnly => {
                Err(dw_vault::VaultError::Locked.into())
            }
            _ => Ok(()),
        }
    }
}
