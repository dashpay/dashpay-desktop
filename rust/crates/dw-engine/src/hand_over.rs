//! Handing a transaction to the network again. An SPV client that got one
//! sends it again by itself only, so what hands it over anew has the client
//! run anew first: Resume of a two-step payment ([`crate::send`]) and
//! Activity's Resend.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use dashcore::Txid;
use platform_wallet::PlatformWalletError;
use tokio::sync::OwnedMutexGuard;
use tokio::time::Instant;

use crate::error::EngineError;
use crate::send::SendFailure;
use crate::session::NetworkSession;

/// How long to wait for a peer once the SPV client runs anew.
const PEER_WAIT: Duration = Duration::from_secs(if cfg!(test) { 20 } else { 60 });
/// How long to wait for whatever else is being sent: longer than any hand-off
/// waits for its answer.
const SEND_WAIT: Duration = Duration::from_secs(75);
/// How often a wait looks whether it is over.
const LOOK: Duration = Duration::from_millis(100);

#[derive(Default)]
pub(crate) struct HandOver {
    /// The run of the SPV client that got each transaction last, and which
    /// hand-off noted it.
    runs: Mutex<HashMap<Txid, (u64, u64)>>,
    hand_offs: AtomicU64,
    /// The last run of the SPV client that may have each asset lock that was
    /// resumed, and each transaction that was abandoned, in this session.
    may_have: Mutex<HashMap<Txid, u64>>,
    /// One at a time: another's restart of the client would end the wait for an
    /// answer.
    pub(crate) one: Arc<tokio::sync::Mutex<()>>,
    /// How many transactions are being handed over again, or are with the network
    /// and somebody waits for the answer. Send counts its own
    /// ([`NetworkSession::payment_broadcasts`]).
    again: Arc<AtomicUsize>,
    /// How many two-step payments were handed over and wait for their answer: the
    /// sync goes on for them ([`NetworkSession::payment_is_waiting`]).
    answers: Arc<AtomicUsize>,
    /// Tests: what the next hand-off comes back with at once, sending nothing.
    #[cfg(test)]
    pub(crate) library_says: Mutex<Option<Result<(), PlatformWalletError>>>,
    /// Tests: how long to wait for what else is being sent.
    #[cfg(test)]
    pub(crate) waits: Mutex<Option<Duration>>,
    /// Tests: the next replacement of the client fails, with the old one running on.
    #[cfg(test)]
    pub(crate) rebuild_fails: std::sync::atomic::AtomicBool,
}

/// A hand-off that began: its own note, and the one before it.
pub(crate) struct Began {
    own: u64,
    had: Option<(u64, u64)>,
}

/// Counts as a transaction that is being sent, or as a payment that waits for its
/// answer, until dropped.
pub(crate) struct Again(Arc<AtomicUsize>);

impl Drop for Again {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl HandOver {
    fn runs(&self) -> MutexGuard<'_, HashMap<Txid, (u64, u64)>> {
        self.runs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn may_have(&self) -> MutexGuard<'_, HashMap<Txid, u64>> {
        self.may_have.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Notes that the client of the run `run` may have `txids`: they are resumed
    /// through it, or it ran when they were abandoned.
    pub(crate) fn may_get<'a>(&self, txids: impl IntoIterator<Item = &'a Txid>, run: u64) {
        (self.may_have()).extend(txids.into_iter().map(|txid| (*txid, run)));
    }

    /// The last run whose client may have `txid`, as far as this session noted one.
    pub(crate) fn may_have_run(&self, txid: &Txid) -> Option<u64> {
        self.may_have().get(txid).copied()
    }

    /// The run of the SPV client that got `txid` last, in this session.
    pub(crate) fn run_of(&self, txid: &Txid) -> Option<u64> {
        self.runs().get(txid).map(|(run, _)| *run)
    }

    #[cfg(test)]
    pub(crate) fn noted(&self) -> HashMap<Txid, u64> {
        (self.runs().iter())
            .map(|(txid, (run, _))| (*txid, *run))
            .collect()
    }

    /// Notes that the run `run` gets `txid`.
    pub(crate) fn begins(&self, txid: Txid, run: u64) -> Began {
        let own = self.hand_offs.fetch_add(1, Ordering::SeqCst);
        let had = self.runs().insert(txid, (run, own));
        Began { own, had }
    }

    /// `began` certainly did not go out: what was noted before it counts again,
    /// unless another hand-off of `txid` began since.
    pub(crate) fn refused(&self, txid: Txid, began: Began) {
        let mut runs = self.runs();
        if runs.get(&txid).is_some_and(|(_, own)| *own == began.own) {
            match began.had {
                Some(had) => runs.insert(txid, had),
                None => runs.remove(&txid),
            };
        }
    }

    #[cfg(test)]
    pub(crate) fn note(&self, txid: Txid, run: Option<u64>) {
        self.runs().remove(&txid);
        if let Some(run) = run {
            self.begins(txid, run);
        }
    }

    pub(crate) fn again(&self) -> Again {
        counted(&self.again)
    }

    pub(crate) fn answer(&self) -> Again {
        counted(&self.answers)
    }

    pub(crate) fn answer_is_awaited(&self) -> bool {
        self.answers.load(Ordering::SeqCst) > 0
    }

    pub(crate) fn runs_again(&self) -> bool {
        self.again.load(Ordering::SeqCst) > 0
    }
}

fn counted(of: &Arc<AtomicUsize>) -> Again {
    of.fetch_add(1, Ordering::SeqCst);
    Again(Arc::clone(of))
}

impl NetworkSession {
    /// Hands `txid` over with `send` and notes that the SPV client that runs now
    /// got it, unless it certainly did not.
    #[expect(clippy::result_large_err, reason = "the library's own answer")]
    pub(crate) async fn handing(
        &self,
        txid: Txid,
        send: impl Future<Output = Result<Txid, PlatformWalletError>>,
    ) -> Result<Txid, PlatformWalletError> {
        let run = self.manager().map(|manager| manager.spv().run_session());
        let began = (run.ok()).map(|run| self.hand_over.begins(txid, run));
        #[cfg(test)]
        let says = self.hand_over.library_says.lock().unwrap().take();
        #[cfg(test)]
        let sent = match says {
            Some(says) => says.map(|()| txid),
            None => send.await,
        };
        #[cfg(not(test))]
        let sent = send.await;
        if let (Some(began), Err(PlatformWalletError::TransactionBroadcast(_))) = (began, &sent) {
            self.hand_over.refused(txid, began);
        }
        sent
    }

    /// Waits for its turn to have the client run anew. Ends when the session
    /// closes, which waits for whoever asks.
    pub(crate) async fn hand_over_turn(&self) -> Result<OwnedMutexGuard<()>, EngineError> {
        (self.while_open(Arc::clone(&self.hand_over.one).lock_owned())).await
    }

    /// Waits for `what`, or until the session closes.
    pub(crate) async fn while_open<T>(
        &self,
        what: impl Future<Output = T>,
    ) -> Result<T, EngineError> {
        let mut what = std::pin::pin!(what);
        loop {
            tokio::select! {
                what = &mut what => return Ok(what),
                () = tokio::time::sleep(LOOK) => self.require_open()?,
            }
        }
    }

    fn require_open(&self) -> Result<(), EngineError> {
        match self.is_open() {
            true => Ok(()),
            false => Err(self.not_open()),
        }
    }

    /// Until when a wait for what is being sent goes on that begins now.
    pub(crate) fn send_limit(&self) -> Instant {
        #[cfg(test)]
        let wait = self.hand_over.waits.lock().unwrap().unwrap_or(SEND_WAIT);
        #[cfg(not(test))]
        let wait = SEND_WAIT;
        Instant::now() + wait
    }

    /// Waits until nothing else is on its way, until `limit` and while the
    /// session is open: whether that is so.
    pub(crate) async fn others_are_sent(&self, limit: Instant) -> bool {
        while self.something_is_being_sent() {
            if Instant::now() >= limit || !self.is_open() {
                return false;
            }
            tokio::time::sleep(LOOK).await;
        }
        true
    }

    /// Has the SPV client run anew where the run `had` still goes on, and waits
    /// for its first peer. Waits before that until nothing else is on its way,
    /// whose answer or proof can come through the client. The caller holds
    /// [`HandOver::one`].
    pub(crate) async fn client_runs_anew(&self, had: Option<u64>) -> Result<(), EngineError> {
        let runs = || Ok::<_, EngineError>(self.manager()?.spv().run_session());
        let run = runs()?;
        if had != Some(run) {
            return Ok(());
        }
        if !self.others_are_sent(self.send_limit()).await {
            self.require_open()?;
            return Err(crate::send::route::busy());
        }
        if runs()? == run {
            self.request_rebroadcast_rebuild();
        }
        // The stop can take as long as a hand-off waits for its answer.
        let stopped = Instant::now() + SEND_WAIT;
        let mut limit = None;
        while runs()? == run || self.hub.tracker().snapshot().connected_peers == 0 {
            self.require_open()?;
            let now = Instant::now();
            if runs()? != run {
                limit.get_or_insert(now + PEER_WAIT);
            }
            if now >= limit.unwrap_or(stopped) {
                return Err(SendFailure::NoPeers.into());
            }
            tokio::time::sleep(LOOK).await;
        }
        Ok(())
    }

    /// Waits for a peer of the SPV client that runs, which can be new.
    pub(crate) async fn has_a_peer(&self) -> Result<(), EngineError> {
        let limit = Instant::now() + PEER_WAIT;
        while self.hub.tracker().snapshot().connected_peers == 0 {
            self.require_open()?;
            if Instant::now() >= limit {
                return Err(SendFailure::NoPeers.into());
            }
            tokio::time::sleep(LOOK).await;
        }
        Ok(())
    }
}
