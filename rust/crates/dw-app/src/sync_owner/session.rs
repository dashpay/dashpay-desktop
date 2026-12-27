//! An open network's session, as the owner of its sync sees it.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use dw_engine::platform::LeaseView;
use dw_engine::{NetworkSession, SpvState};

use super::{Chain, Doing, Holding, Seen};

/// A block's share of what a scan downloads, as the page counts it before it
/// asks (`BYTES_PER_BLOCK`, onboarding/birthHeight.ts).
const BYTES_PER_BLOCK: u64 = 680;

pub(crate) struct Session {
    pub session: Arc<NetworkSession>,
    /// Broadcasts that have not returned (`AppState::broadcasting`).
    pub broadcasts: Arc<AtomicUsize>,
}

impl Session {
    /// A broadcast that has not returned, a Shielded call that signs, or a call
    /// of a registration, a top-up or a withdrawal. By the calls and not by the
    /// flows: one that waits for the user has nothing on its way, and one whose
    /// lease a lock has ended still does until its call returns. A read that
    /// fails says that something may be.
    fn calls(&self) -> bool {
        let calls = |leases: Vec<LeaseView>| {
            (leases.iter()).any(|lease| lease.call_running || lease.in_flight > 0)
        };
        self.broadcasts.load(Ordering::SeqCst) > 0
            || self.session.shielded_call_runs()
            || self.session.leases().map_or(true, calls)
    }
}

impl Chain for Session {
    fn see(&self) -> Option<Seen> {
        let on = self.session.spv_state().ok()? != SpvState::Stopped;
        let wallets = self.session.wallet_load_states().ok();
        let blocks = self.session.blocks_to_scan();
        Some(Seen {
            network: self.session.network().dir_name(),
            on,
            busy: self.calls() || self.session.payment_is_waiting(),
            wallets: wallets.map(|w| w.iter().map(|w| w.wallet_id.to_string()).collect()),
            scanned: blocks == Some(0),
            left: blocks.map(|blocks| u64::from(blocks) * BYTES_PER_BLOCK),
        })
    }

    fn start(&self) -> Doing<'_> {
        Box::pin(async { Ok(self.session.start_spv().await?) })
    }

    fn stop(&self) -> Doing<'_> {
        Box::pin(async { Ok(self.session.stop_spv().await?) })
    }

    fn hold(&self) -> Holding<'_> {
        let busy = Self {
            session: Arc::clone(&self.session),
            broadcasts: Arc::clone(&self.broadcasts),
        };
        Box::pin(async move { Ok(self.session.hold_sync(move || busy.calls()).await?) })
    }

    fn held(&self, on: bool) {
        self.session.set_sync_on_hold(on);
    }

    fn reset(&self) -> Doing<'_> {
        Box::pin(async {
            // Off already, maybe because it failed: the engine would start it
            // again. A loop that did not end in time is no reason: the reset
            // looks itself whether the sync is off.
            if let Err(error) = self.session.stop_spv().await {
                tracing::warn!(%error, "stopping the sync before a reset");
            }
            crate::api::chain::reset_chain_data_of(&self.session).await
        })
    }
}
