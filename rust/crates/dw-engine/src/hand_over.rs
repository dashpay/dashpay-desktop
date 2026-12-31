//! Handing a transaction to the network again. An SPV client that got one
//! sends it again by itself only, so what hands it over anew has the client
//! run anew first: Resume of a two-step payment ([`crate::send`]) and
//! Activity's Resend.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use dashcore::Txid;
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
    /// The run of the SPV client that got each transaction last.
    runs: Mutex<HashMap<Txid, u64>>,
    /// One at a time: another's restart of the client would end the wait for an
    /// answer.
    pub(crate) one: Arc<tokio::sync::Mutex<()>>,
    /// How many transactions are being handed over again, or are with the network
    /// and somebody waits for the answer. Send counts its own
    /// ([`NetworkSession::payment_broadcasts`]).
    again: Arc<AtomicUsize>,
    /// Tests: how long to wait for what else is being sent.
    #[cfg(test)]
    pub(crate) waits: Mutex<Option<Duration>>,
}

/// Counts as a transaction that is being sent until dropped.
pub(crate) struct Again(Arc<AtomicUsize>);

impl Drop for Again {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl HandOver {
    fn runs(&self) -> MutexGuard<'_, HashMap<Txid, u64>> {
        self.runs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The run of the SPV client that got `txid` last, in this session.
    pub(crate) fn run_of(&self, txid: &Txid) -> Option<u64> {
        self.runs().get(txid).copied()
    }

    /// Notes that the run `run` got `txid`; `None`: none did.
    pub(crate) fn note(&self, txid: Txid, run: Option<u64>) {
        match run {
            Some(run) => self.runs().insert(txid, run),
            None => self.runs().remove(&txid),
        };
    }

    pub(crate) fn again(&self) -> Again {
        self.again.fetch_add(1, Ordering::SeqCst);
        Again(Arc::clone(&self.again))
    }

    pub(crate) fn runs_again(&self) -> bool {
        self.again.load(Ordering::SeqCst) > 0
    }
}

impl NetworkSession {
    /// Notes that the SPV client that runs now gets `txid`.
    pub(crate) fn note_handed(&self, txid: Txid) {
        if let Ok(manager) = self.manager() {
            self.hand_over.note(txid, Some(manager.spv().run_session()));
        }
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
}
