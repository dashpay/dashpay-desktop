//! What a locked wallet answers (issue 139). While the open network's vault is locked, every command is
//! refused before it runs, but the ones [`ALLOWED`] lists with their reason. A new command is refused
//! until it is listed there.
//!
//! The page keeps its own, narrower list (`api/lockGate.ts`), so it asks for nothing else while it shows
//! the lock screen; this one holds whatever the page asks. A vault that is unlocked for mixing only, one
//! without a passphrase and a network without a vault are not locked.
//!
//! The wallet's data on disk is not encrypted (only the vault is): this is about the window, not the files.

use std::cell::{Cell, RefCell};
use std::sync::{Arc, Weak};
use std::time::Duration;

use dw_engine::NetworkSession;
use dw_vault::LockState;
use tauri::ipc::Invoke;
use tauri::{Manager, Runtime};

use crate::bridge::AppEvent;
use crate::error::{AppError, ErrorData, VaultCode};
use crate::state::AppState;

/// The commands a locked wallet answers, by why it does.
pub(crate) const ALLOWED: &[(&str, &[&str])] = &[
    (
        "the window itself: its start, its settings, its end and the project's own pages",
        &[
            "launch_info",
            "startup_mark",
            "ui_settings",
            "set_ui_settings",
            "open_releases_page",
            "open_project_link",
            "quit_app",
            "restart_app",
        ],
    ),
    (
        "opening and choosing a network, whose vault opens locked, and what is offered when its data can't be opened",
        &[
            "open_network",
            "active_network",
            "get_network_choice",
            "switch_network",
            "restore_available",
            "request_restore",
            "keep_current_files",
            "cancel_restore",
            "finish_without_platform",
            "recover_in_fresh_folder",
        ],
    ),
    (
        "the lock, and every way to open it",
        &[
            "lock_status",
            "lock",
            "auto_lock",
            "unlock",
            "unlock_mixing_only",
            "unlock_with_pin",
            "unlock_with_device",
            "unlock_with_biometrics",
            "quick_unlock_provider",
            "quick_unlock",
            "device_unlock_status",
            "device_unlock_pin_probe",
            "reset_pin_with_biometric",
        ],
    ),
    (
        "Forgot passphrase: the wallets' names to choose from, the phrase, and the new passphrase or PIN",
        &[
            "wallet_names",
            "check_mnemonic",
            "recover_with_mnemonic",
            "recover_with_pin",
            "start_over_with_pin",
            "recover_with_device",
        ],
    ),
    (
        "what the lock cut short: the lock's report, and the calls that end a flow, a grant, a draft, a Trezor's prompt, a recovery phrase's check or an import, whose copy of the picked file goes",
        &[
            "forget_picked_file",
            "drop_phrase_check",
            "last_lock_report",
            "leases",
            "dispatch_status",
            "end_flow",
            "revoke_grant",
            "draft_abandon",
            "close_draft",
            "trezor_cancel",
            "bitrefill_gift_card_cancel_sign_in",
        ],
    ),
    (
        "sync goes on: a chain reset under way starts it again, and a restore's answer about its download holds or is taken back, even if the wallet locked meanwhile",
        &["start_spv", "sync_wait", "answer_wifi", "wifi_import_ended"],
    ),
    (
        "links and the menus: a link is held until the unlock",
        &["take_links", "route_link", "shell_sync"],
    ),
    (
        "the lock screen's Receive and Scan to pay: the current address, its QR code, and what a scanned code is",
        &[
            "current_receive_address",
            "build_payment_uri",
            "qr_matrix",
            "scan_qr_image",
            "classify_address",
        ],
    ),
    (
        "the device's own functions, Scan to pay's camera and what the connection costs among them, which answer nothing of a wallet: a shared log goes to the phone's share sheet",
        &[
            "device_info",
            "device_metered",
            "device_haptic",
            "device_share",
            "device_set_status_bar",
            "device_open_maps",
            "device_notifications",
            "device_notify",
            "device_paste_text",
            "device_paste_hint",
            "device_paste_button",
            "device_copy_secret",
            "device_open_app_settings",
            "device_open_location_settings",
            "device_set_screen_bright",
            "device_locate",
            "device_scanner_start",
            "device_scanner_stop",
            "device_scanner_torch",
            "device_uncover",
            "device_page_loaded",
            "device_set_texts",
        ],
    ),
    (
        "the self-test, in builds made for it only",
        &[
            "selftest_report",
            "selftest_checkpoint",
            "selftest_unlock",
            "selftest_link_routed",
        ],
    ),
];

pub(crate) fn allowed(command: &str) -> bool {
    ALLOWED.iter().any(|(_, names)| names.contains(&command))
}

/// How long a refusal waits. The wallet locks a moment before the page hears of it, and the page may ask
/// in between: by the time it reads the refusal the lock screen is up, and no screen shows it as an error.
const REFUSED_AFTER: Duration = Duration::from_secs(if cfg!(test) { 0 } else { 2 });

fn refused() -> AppError {
    AppError::new(VaultCode::Locked, "the wallet is locked").with(ErrorData::LockGate)
}

fn locked(state: &AppState, session: &NetworkSession) -> bool {
    #[cfg(test)]
    if state
        .lock_gate_off
        .load(std::sync::atomic::Ordering::SeqCst)
    {
        return false;
    }
    let _ = state;
    session.vault().lock_state() == LockState::Locked
}

fn locked_now(state: &AppState) -> bool {
    let session = state.session_for_lock();
    session.is_some_and(|session| locked(state, &session))
}

/// `invoke`, or nothing when the wallet is locked and does not answer it: it is then refused, and its
/// command never ran.
pub(crate) fn admit<R: Runtime>(invoke: Invoke<R>) -> Option<Invoke<R>> {
    let state = invoke.message.webview_ref().try_state::<AppState>();
    if allowed(invoke.message.command()) || !state.is_some_and(|state| locked_now(&state)) {
        return Some(invoke);
    }
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(REFUSED_AFTER).await;
        invoke.resolver.reject(refused());
    });
    None
}

/// The session of an unlisted command: the one it was admitted under, then the last open one it reached.
struct Admitted {
    session: RefCell<Option<Weak<NetworkSession>>>,
    /// The command has had a session since.
    reached: Cell<bool>,
}

tokio::task_local! {
    static ADMITTED: Admitted;
}

/// Runs an admitted command, judged once more as it starts: the wallet may have locked, or another
/// network opened, since [`admit`]. One that waits for a network being opened or switched is judged again
/// by the session it then gets ([`check`]).
pub(crate) async fn run<T>(
    state: &AppState,
    command: &str,
    body: impl Future<Output = Result<T, AppError>>,
) -> Result<T, AppError> {
    if allowed(command) {
        return body.await;
    }
    let session = state.session_for_lock();
    if session
        .as_ref()
        .is_some_and(|session| locked(state, session))
    {
        tokio::time::sleep(REFUSED_AFTER).await;
        return Err(refused());
    }
    let admitted = Admitted {
        session: RefCell::new(session.as_ref().map(Arc::downgrade)),
        reached: Cell::new(false),
    };
    ADMITTED.scope(admitted, body).await
}

/// Refuses `session` to a command of another one, or of none, when its wallet is locked. A command that
/// already had it goes on, as any command under way at a lock.
pub(crate) async fn check(state: &AppState, session: &Arc<NetworkSession>) -> Result<(), AppError> {
    match judge(state, session) {
        Some(refusal) => Err(refusal.answer().await),
        None => Ok(()),
    }
}

/// A command refused by [`judge`]; `answer` waits, so nothing others need may be held over it.
pub(crate) struct Refusal {
    first: bool,
}

impl Refusal {
    pub(crate) async fn answer(self) -> AppError {
        tokio::time::sleep(REFUSED_AFTER).await;
        if self.first {
            refused()
        } else {
            AppError::new(VaultCode::Locked, "the wallet is locked")
        }
    }
}

/// [`check`], decided at once.
pub(crate) fn judge(state: &AppState, session: &Arc<NetworkSession>) -> Option<Refusal> {
    let first = ADMITTED.try_with(|admitted| {
        let first = !admitted.reached.replace(true);
        let mut own = admitted.session.borrow_mut();
        let session_ref = Arc::downgrade(session);
        if own.as_ref().is_some_and(|own| own.ptr_eq(&session_ref)) {
            return None;
        }
        if locked(state, session) {
            return Some(first);
        }
        *own = Some(session_ref);
        None
    });
    first.ok().flatten().map(|first| Refusal { first })
}

/// An event for the page. Its amounts and its news go only to the window whose wallet it is about, open
/// and not locked: any other learns that something changed, and the page reads it after the unlock.
pub(crate) fn event<R: Runtime>(app: &impl Manager<R>, mut event: AppEvent) -> AppEvent {
    let (AppEvent::Balances { network, .. } | AppEvent::DashPayNews { network, .. }) = &event
    else {
        return event;
    };
    let open = app.try_state::<AppState>().is_some_and(|state| {
        let session = state.session_for_lock();
        session.is_some_and(|s| s.network().dir_name() == *network && !locked(&state, &s))
    });
    if open {
        return event;
    }
    match &mut event {
        AppEvent::Balances { balances, .. } => *balances = None,
        AppEvent::DashPayNews { events, more, .. } => {
            *more = more.saturating_add(u32::try_from(events.len()).unwrap_or(u32::MAX));
            events.clear();
        }
        _ => {}
    }
    event
}
