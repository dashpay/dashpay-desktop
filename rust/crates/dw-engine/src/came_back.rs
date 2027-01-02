//! The payments of a wallet that comes back while the app runs: restored from a
//! backup, or from its phrase or its key while the app still has its rows. One of
//! them may not have been mined yet. The wallet knows them at once, as an open
//! wallet does, not only once the app starts again.

use std::sync::Arc;

use crate::history_ops::StoredSpends;
use crate::session::WALLET_DB_FILE;
use crate::tx_actions::DroppedHolds;
use crate::{EngineError, NetworkSession, WalletId};

/// Tests: in a session on one of these data directories, the next wallet that
/// comes back gets no further than being registered.
#[cfg(test)]
pub(crate) static STOP_BEFORE_HISTORY_IN: std::sync::Mutex<Vec<std::path::PathBuf>> =
    std::sync::Mutex::new(Vec::new());

/// The payments the app has of a wallet that isn't registered yet.
pub(crate) struct Left {
    spends: StoredSpends,
    holds: DroppedHolds,
}

impl NetworkSession {
    /// What the app has of the payments of wallet `id`, before it is registered.
    /// `None` where it has nothing, as of any wallet that is new here. As an
    /// open reads them, and fails where they don't read: their coins would be
    /// offered again.
    pub(crate) async fn payments_left(&self, id: WalletId) -> Result<Option<Left>, EngineError> {
        use crate::tx_actions as marks;
        let wallet = id.to_string();
        let any = self.appdb_op(move |db| {
            for prefix in [
                marks::SENT_PREFIX,
                marks::ABANDONED_PREFIX,
                marks::DROPPED_PREFIX,
                marks::DROP_HOLDS_PREFIX,
                crate::restore_gate::RESTORE_HOLD_PREFIX,
            ] {
                if !db.settings_with_prefix_lossy(&wallet, prefix)?.is_empty() {
                    return Ok(true);
                }
            }
            Ok(!db.dp_payment_locks(&wallet)?.is_empty()
                || !db.dp_contact_payouts(&wallet)?.is_empty())
        });
        if !any.await? {
            return Ok(None);
        }
        let live = self.live()?;
        let (persister, appdb) = (Arc::clone(&live.persister), Arc::clone(&live.appdb));
        let store = self.data_dir().join(WALLET_DB_FILE);
        let holds = tokio::task::spawn_blocking(move || {
            marks::finish_marked_abandons(&persister, &appdb, &store, &[id])
        })
        .await??;
        let spends = self.spends_without_store(id).await?;
        Ok(Some(Left { spends, holds }))
    }

    /// Before wallet `id`, which the app has payments of, is registered: no spend of
    /// it starts until they are loaded, as in an open.
    pub(crate) fn wait_for_payments(&self, id: WalletId) {
        self.hub.update_wallet_state(id, |s| s.loading = true);
    }

    /// It was not registered: ends that wait.
    pub(crate) async fn end_wait_for_payments(
        &self,
        manager: &crate::session::Manager,
        id: WalletId,
    ) {
        if manager.get_wallet(&id.0).await.is_some() {
            self.hub.note_opened(id);
        } else {
            self.hub.drop_wallet_state(&id);
        }
        self.drain_deferred_drops(manager).await;
    }

    /// Once wallet `id` is registered: holds the coins of those payments, before a
    /// block is matched for it.
    pub(crate) async fn hold_payments_left(
        &self,
        manager: &crate::session::Manager,
        id: WalletId,
        left: Left,
    ) {
        #[cfg(test)]
        let pause = self.hub.pause_claims.lock().unwrap().take();
        #[cfg(test)]
        if let Some(pause) = pause {
            (pause.reached).store(true, std::sync::atomic::Ordering::SeqCst);
            pause.release.notified().await;
        }
        self.hub.note_dropped_holds(left.holds);
        self.apply_stored_spends(manager, id, left.spends).await;
    }

    /// After that: lists those payments, holds the contacts whose payment's result
    /// isn't known, and lets spends in, as an open does.
    pub(crate) async fn load_payments_left(
        self: &Arc<Self>,
        manager: &crate::session::Manager,
        id: WalletId,
    ) {
        #[cfg(test)]
        if crate::keys::take_test_failure(&STOP_BEFORE_HISTORY_IN, self.data_dir()) {
            self.hub.note_opened(id);
            return;
        }
        if let Err(e) = self.load_history_for(vec![id]).await {
            tracing::warn!(wallet_id = %id, error = %e, "the history of an added wallet did not load");
            self.hub.history.with_wallet(id, |h| {
                h.load_incomplete = true;
                h.abandoned_unread = true;
            });
        }
        self.refresh_wallet_state(manager, id).await;
        self.load_identity_choices(id).await;
        self.load_payment_locks(id).await;
        self.hub.note_opened(id);
        self.drain_deferred_drops(manager).await;
    }
}
