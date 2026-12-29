//! Keeps SPV going while it is wanted. A start that failed, a restart that
//! failed and a sync loop that ended by itself would otherwise leave the
//! balance as it was until the next launch. Being offline is none of these:
//! dash-spv runs without peers and dials again by itself. Nor is a start that
//! still looks through the stored chain data (`chain_gaps`): it is on its way
//! up, however long that takes, and hosts are told for how long it has not
//! moved ([`crate::sync::SyncSnapshot::seconds_since_progress`]).

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use tokio::time::Instant;

use crate::session::{Manager, NetworkSession};
use crate::{EngineError, SpvState};

/// How often it looks.
const LOOK: Duration = Duration::from_millis(if cfg!(test) { 20 } else { 5_000 });
/// The pause before the first try, doubled after each up to [`PAUSE_MAX`].
const PAUSE_MIN: Duration = Duration::from_millis(if cfg!(test) { 200 } else { 5_000 });
const PAUSE_MAX: Duration = Duration::from_secs(300);
/// The least pause while a client is there: its loop also ends for a moment
/// when dash-spv itself recovers from a fork or a damaged store.
const OWN_RECOVERY: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 60 });
/// Having run for this long, the next failure is a new one.
const STEADY: Duration = Duration::from_secs(60);

impl NetworkSession {
    pub(crate) fn attach_spv_watch(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        self.rt.spawn(async move {
            let mut pause = PAUSE_MIN;
            let (mut up, mut down) = (None, None);
            loop {
                tokio::time::sleep(LOOK).await;
                let Some(session) = weak.upgrade() else {
                    return;
                };
                let Ok(op) = session.enter().await else {
                    return;
                };
                let Ok(manager) = session.manager() else {
                    return;
                };
                if !session.spv_is_down(&manager) {
                    down = None;
                    if !session.spv_wanted.load(Ordering::SeqCst) {
                        pause = PAUSE_MIN;
                    }
                    // Not while it starts: that may take long and fail.
                    if session.platform_spv_state(&manager) != SpvState::Running {
                        up = None;
                    } else if up.get_or_insert_with(Instant::now).elapsed() >= STEADY {
                        pause = PAUSE_MIN;
                    }
                    continue;
                }
                up = None;
                let least = if manager.spv().is_started() {
                    OWN_RECOVERY
                } else {
                    Duration::ZERO
                };
                if down.get_or_insert_with(Instant::now).elapsed() < pause.max(least) {
                    continue;
                }
                down = None;
                pause = (pause * 2).min(PAUSE_MAX);
                // The start enters by itself: a switch or a close waits for
                // this guard, and the start would wait for them. A close then
                // waits for the manager's last holder too.
                drop(manager);
                drop(op);
                #[cfg(test)]
                crate::coins::pause_at(&session.pause_revive).await;
                if let Err(error) = session.revive_spv().await {
                    tracing::warn!(%error, "SPV was not started again");
                }
            }
        });
    }

    /// Started and not stopped since, nor held by its host, which waits for a
    /// connection that costs nothing: that host finds a sync that failed off
    /// already, and stops nothing. A payment between its two steps needs it all
    /// the same.
    pub(crate) fn spv_is_wanted(&self) -> bool {
        self.spv_wanted.load(Ordering::SeqCst)
            && (!self.sync_on_hold() || self.payment_is_waiting())
    }

    /// Wanted, not on its way up, and not running.
    fn spv_is_down(&self, manager: &Manager) -> bool {
        #[cfg(test)]
        let ended = self.spv_ended.load(Ordering::SeqCst);
        #[cfg(not(test))]
        let ended = false;
        self.spv_is_wanted()
            && self.platform_spv_state(manager) != SpvState::Starting
            && (ended || !manager.spv().is_running())
    }

    async fn revive_spv(self: &Arc<Self>) -> Result<(), EngineError> {
        {
            let _op = self.enter().await?;
            let manager = self.manager()?;
            let _lifecycle = self.platform.lifecycle.lock().await;
            if !self.spv_is_down(&manager) {
                return Ok(());
            }
            #[cfg(test)]
            self.spv_revived.fetch_add(1, Ordering::SeqCst);
            tracing::warn!("SPV is down: starting it again");
            // Only a stop joins what an earlier run left, the client of one that
            // ended too, and nothing starts before that. One that takes too long
            // is joined the next time.
            self.stop_spv_inner(&manager).await?;
        }
        // As any start: a stop, a hold and a quit can cancel it.
        self.schedule_spv(true).await
    }
}
