//! The shell's own lock (a phone's Auto-Lock and its return) and the signing window's end when the
//! app leaves or the machine sleeps. Both reach the vault through
//! [`AppState::session_for_lock`], so a command holding the session slot never makes them wait or
//! give up, and the lock fails closed ([`away::lock_closed`]).

use std::sync::Arc;

use dw_engine::NetworkSession;
use tauri::{AppHandle, Manager, Runtime};

use super::away;
use crate::error::AppError;
use crate::state::AppState;

/// How long the signing window lasts in `session`'s vault: on a phone until the wallet locks or
/// the user leaves the app ([`window_after_presence`]), with no deadline, so two payments under
/// the limit a few minutes apart are treated alike; on a computer the vault's own deadline.
/// Called for every session the app opens, before commands can reach it.
pub(crate) fn window_lasts(session: &NetworkSession, phone: bool) {
    if phone {
        session.vault().keep_signing_window_until_locked();
    }
}

/// Ends the signing window of the active session's vault now.
pub(crate) fn end_signing_window(state: &AppState) {
    if let Some(session) = state.session_for_lock() {
        session.vault().end_signing_window();
    }
}

/// A phone's pause (Android `onPause`, iOS `willResignActive`): the app's own prompts and the
/// system surfaces opened from inside it (the biometric prompt, a permission alert, the share
/// sheet, Paste, the photo picker, the camera) pause it too, so a pause alone does not end the
/// signing window. Without the plugin's presence events nothing tells those apart from leaving:
/// then every pause ends it.
pub(crate) fn window_after_pause(state: &AppState, presence_events: bool) {
    if !presence_events {
        end_signing_window(state);
    }
}

/// A phone's presence change: leaving the app (`away`) ends the signing window. Being covered
/// (`covered`, the in-app browser) does not until the cover's own allowance passes, whatever the
/// Auto-Lock setting; the lock waits for its own bound ([`away::Absence::window_due`]).
pub(crate) fn window_after_presence(state: &AppState, presence: super::Presence) {
    if presence == super::Presence::Away {
        end_signing_window(state);
    }
}

/// The screen held bright and on for someone else to read (a gift card's code at a till) ends the
/// signing window: the phone is in their hands. Turning it off opens none.
pub(crate) fn window_after_screen_bright(state: &AppState, on: bool) {
    if on {
        end_signing_window(state);
    }
}

fn reads_unlocked(vault: &dw_vault::Vault) -> bool {
    let status = vault.status();
    status.encrypted
        && matches!(
            status.state,
            dw_vault::LockState::Unlocked | dw_vault::LockState::UnlockedMixingOnly
        )
}

/// Locks the active session's vault for Auto-Lock; whether it reads locked after (`true` with no
/// vault to lock). The engine's auto-lock runs first: it keeps the key for mixing toward a target,
/// revokes the leases and emits the lock. If it fails, or the vault does not read locked within
/// [`away::ENGINE_LOCK_WITHIN`], the session locks without admission
/// ([`NetworkSession::lock_vault_unadmitted`]: a full lock, mixing included, that still revokes
/// the leases and emits the lock, so the renderer hears it). The engine's
/// drain finishes in the background; what follows a lock (WalletConnect's relay, gift-card
/// sign-ins) starts once the vault reads locked, not after that drain.
pub(crate) async fn lock_fail_closed<R: Runtime>(app: &AppHandle<R>, why: &str) -> bool {
    lock_using(app, why, away::ENGINE_LOCK_WITHIN, |session| async move {
        session.auto_lock_vault().await?;
        Ok(())
    })
    .await
}

/// [`lock_fail_closed`] with the engine's lock and its bound given (tests).
async fn lock_using<R: Runtime, F>(
    app: &AppHandle<R>,
    why: &str,
    within: std::time::Duration,
    engine_lock: impl FnOnce(Arc<NetworkSession>) -> F,
) -> bool
where
    F: std::future::Future<Output = Result<(), AppError>> + Send + 'static,
{
    let Some(state) = app.try_state::<AppState>() else {
        return true;
    };
    let Some(session) = state.session_for_lock() else {
        return true;
    };
    let vault = session.vault().clone();
    if !reads_unlocked(&vault) {
        return true;
    }
    let started = std::time::Instant::now();
    let why = why.to_owned();
    let fallback = Arc::clone(&session);
    // The engine's end is logged after the vault's: a fast lock ends first, but its line would
    // read as if it ended before the vault read locked.
    let (said, heard) = tokio::sync::oneshot::channel::<()>();
    let engine = {
        let why = why.clone();
        let locking = engine_lock(session);
        async move {
            let result = locking.await;
            let ms = started.elapsed().as_millis();
            // Its own task: the engine's end (a failure most of all) must reach `lock_closed` now.
            tokio::spawn(async move {
                let _ = heard.await;
                match result {
                    Ok(()) => eprintln!("dw-lifecycle: lock finished in {ms} ms ({why})"),
                    Err(e) => eprintln!(
                        "dw-lifecycle: lock failed after {ms} ms ({why}): {:?}",
                        e.code
                    ),
                }
            });
        }
    };
    let here = {
        let why = why.clone();
        move || {
            eprintln!("dw-lifecycle: the vault locks without the engine's admission ({why})");
            fallback.lock_vault_unadmitted();
        }
    };
    let locked = away::lock_closed(engine, move || !reads_unlocked(&vault), here, within).await;
    // Not after the engine's drain, which can take half a minute (a shielded pass in flight).
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Some(state) = app.try_state::<AppState>() {
            crate::api::vault::after_lock(&state).await;
        }
    });
    if locked {
        eprintln!(
            "dw-lifecycle: vault reads locked after {} ms ({why})",
            started.elapsed().as_millis()
        );
    } else {
        eprintln!("dw-lifecycle: vault still reads unlocked ({why})");
    }
    let _ = said.send(());
    locked
}

#[cfg(test)]
#[path = "vault_lock_tests.rs"]
mod tests;
