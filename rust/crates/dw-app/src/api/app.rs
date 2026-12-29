//! The binding's own commands: launch facts, the start-up marks (G-02's U5),
//! the renderer's display settings (U-04 D2) and the refusal probe. The
//! self-test's commands are in `selftest`.

use crate::bridge::{HeldTransaction, RecentNotice};
use crate::dto::LaunchInfo;
use crate::error::{AppCode, AppError, ErrorData};
use crate::ipc::commands;
use crate::settings::{self, UiSettings};

pub(crate) const EXCLUDED: &[(&str, &str)] = &[];

/// The repository's GitHub releases page, built in Rust so the renderer has
/// no opener or shell grant (`open_releases_page`).
pub(crate) const RELEASES_URL: &str = "https://github.com/dashpay/dashpay-desktop/releases";

/// The project pages Settings ▸ About links to, and the Play Store page the
/// Android System WebView update screen opens (apps/desktop/public/webview-floor.js).
/// The renderer names one; the URL is fixed here, so it cannot open anything
/// else (`open_project_link`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
pub enum ProjectLinkName {
    /// The source code.
    SourceCode,
    /// Where problems are reported (support).
    Issues,
    /// Dash's website.
    Website,
    /// Android System WebView in the Play Store (the app's Android WebView is
    /// too old to run it). The Play Store app takes the link where it is
    /// installed; elsewhere it opens in the browser.
    WebViewUpdate,
}

impl ProjectLinkName {
    pub(crate) fn url(self) -> &'static str {
        match self {
            Self::SourceCode => "https://github.com/dashpay/dashpay-desktop",
            Self::Issues => "https://github.com/dashpay/dashpay-desktop/issues",
            Self::Website => "https://www.dash.org",
            Self::WebViewUpdate => {
                "https://play.google.com/store/apps/details?id=com.google.android.webview"
            }
        }
    }
}

/// The folder of the app's log files and whether the file manager took it
/// (`open_logs_directory`). A failed open still names the folder, so the
/// renderer can show its path to copy.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
pub struct LogsFolder {
    pub path: String,
    pub opened: bool,
}

/// Opens `url`, a page under [`RELEASES_URL`], in the system browser.
pub(crate) async fn open_official(url: String) -> Result<(), AppError> {
    if url != RELEASES_URL && !url.starts_with(&format!("{RELEASES_URL}/")) {
        return Err(AppError::app(
            AppCode::BrowserOpen,
            format!("not a release page: {url}"),
        ));
    }
    tauri::async_runtime::spawn_blocking(move || crate::shell::open_detached(url))
        .await
        .map_err(|e| AppError::app(AppCode::BrowserOpen, e.to_string()))?
        .map_err(|e| AppError::app(AppCode::BrowserOpen, e.to_string()))
}

commands! {
    /// How the app was launched: the self-test, the forced theme, and the
    /// network `openNetwork` opens by default: the window's, which
    /// `switchNetwork` changes.
    #[facade()]
    fn launch_info(state) -> LaunchInfo {
        Ok(LaunchInfo::new(
            &state.launch,
            &state.window_network(),
            state.updates.current_version(),
        ))
    }

    /// Of the last 64 engine notices, oldest first, those of the window's
    /// network and those of none, kept apart from the event queue: after
    /// `eventsOverflowed`, the notices it may have dropped. A network the
    /// window left (`switchNetwork`) keeps its notices out, as its events.
    #[facade()]
    fn recent_notices(state) -> Vec<RecentNotice> {
        let window = state.window_network().dir_name();
        let mut notices = state.memory.recent_notices();
        notices.retain(|n| n.network.as_deref().is_none_or(|network| network == window));
        Ok(notices)
    }

    /// Payments the native bridge withheld during lock, oldest first. Each
    /// read drains the active network's pending list after unlock.
    #[facade()]
    fn take_held_transactions(state, network: String) -> Vec<HeldTransaction> {
        let session = state.session().await?;
        if session.network().dir_name() != network {
            return Ok(Vec::new());
        }
        crate::locked::take_held_transactions(&state, &session)
    }

    /// A start-up milestone of the renderer (`shell`: the window's first
    /// frame; `lock`: the lock screen's; `ready`: the first frame worth
    /// showing, when a phone's launch screen comes down; `first-paint`: the
    /// first Overview frame with data). Returns milliseconds since the top of
    /// `main` and logs them (U5 cold start).
    #[facade()]
    fn startup_mark(state, mark: String) -> u64 {
        let ms = state.started.elapsed().as_millis() as u64;
        if mark == "shell" {
            crate::shell::webview_health::renderer_drew();
        }
        // The launch screen a phone keeps up comes down; the native call waits
        // for the main thread, so not on this one.
        if mark == "ready" {
            let device = state.shell.device();
            std::thread::spawn(move || device.launch_done());
        }
        // Escaped: the harness reads these lines, so a mark cannot forge one.
        eprintln!("dw-app: startup {} {ms}", mark.escape_debug());
        Ok(ms)
    }

    /// The display settings in `<data root>/settings.json` (U-04 D2); the
    /// defaults when there is no readable file.
    #[facade()]
    fn ui_settings(state) -> UiSettings {
        Ok(settings::read(&state.data_root))
    }

    /// Checks and saves the display settings (decimal digits 2-8, auto lock
    /// 1 s to 24 hours, a BCP 47 language tag; `invalid_argument`
    /// otherwise), and gives the main
    /// window the chosen appearance unless `--theme` forced one (U-04 D3).
    #[facade(
        "NetworkSession::vault",
        "NetworkSession::set_retain_block_filters",
        "NetworkSession::set_experimental_overrides"
    )]
    fn set_ui_settings(state, settings: UiSettings) -> UiSettings {
        let mut settings = settings;
        settings
            .wallet_connect_networks
            .retain(|n| n == "mainnet" || n == "testnet");
        {
            let slot = state.session_slot().await;
            let mut rollback_on_lock: Option<(UiSettings, bool)> = None;
            if let Some(session) = slot.as_ref() {
                let next = settings.engine_experimental_overrides(session.network());
                let next_cj = next.is_enabled(
                    dw_engine::ExperimentalFeature::CoinJoinConversions,
                    session.network(),
                );
                let current_cj =
                    session.feature_enabled(dw_engine::ExperimentalFeature::CoinJoinConversions);
                if next_cj != current_cj {
                    if session.vault().mixing_continues() {
                        return Err(AppError::from(dw_engine::CoinJoinFailure::VaultLocked));
                    }
                    rollback_on_lock = Some((settings::read(&state.data_root), next_cj));
                }
            }
            settings::write(&state.data_root, &settings)?;
            if let Some(session) = slot.as_ref() {
                session.set_experimental_overrides(
                    settings.engine_experimental_overrides(session.network()),
                );
                if let Some((previous, expected_cj)) = rollback_on_lock
                    && session.feature_enabled(dw_engine::ExperimentalFeature::CoinJoinConversions)
                        != expected_cj
                {
                    let _ = settings::write(&state.data_root, &previous);
                    session.set_experimental_overrides(
                        previous.engine_experimental_overrides(session.network()),
                    );
                    return Err(AppError::from(dw_engine::CoinJoinFailure::VaultLocked));
                }
                session.set_retain_block_filters(settings.retain_block_filters);
            }
        }
        if state.launch.theme.is_none() {
            (state.apply_theme)(settings.theme);
        }
        state.walletconnect.sync_settings(&state).await;
        Ok(settings)
    }

    /// Opens this repository's GitHub releases page in the system browser
    /// (the protocol-compatibility advisory banner). Only [`RELEASES_URL`]
    /// may be opened.
    #[facade()]
    fn open_releases_page(state) -> () {
        let _ = state;
        open_official(RELEASES_URL.into()).await
    }

    /// Opens one of the project pages About links to, in the system browser.
    /// The renderer names the page; its URL is fixed in Rust.
    #[facade()]
    fn open_project_link(state, link: ProjectLinkName) -> () {
        let _ = state;
        let url = link.url();
        let failed = |e: String| AppError::app(AppCode::BrowserOpen, e).with(ErrorData::Link { url: url.into() });
        tauri::async_runtime::spawn_blocking(move || crate::shell::open_detached(url))
            .await
            .map_err(|e| failed(e.to_string()))?
            .map_err(|e| failed(e.to_string()))
    }

    /// Shows the folder of the app's log files in the system file manager
    /// (Settings ▸ About ▸ Open logs folder), for a person to attach them
    /// to a report. The folder is the data root's own, never an argument;
    /// it is made when missing. A phone has no file manager and keeps no
    /// log file: `app.folder_open`.
    #[facade()]
    fn open_logs_directory(state) -> LogsFolder {
        if cfg!(mobile) {
            return Err(AppError::app(AppCode::FolderOpen, "no file manager".to_string()));
        }
        let root = state.data_root.clone();
        let failed = |e: String| AppError::app(AppCode::FolderOpen, e);
        // The folder and the opener both touch the disk: off the async runtime.
        tauri::async_runtime::spawn_blocking(move || {
            let dir = crate::logfile::ensure(&root).map_err(|e| failed(e.to_string()))?;
            // Detached: the file manager can outlive this command.
            let opened = crate::shell::open_detached(&dir).is_ok();
            Ok(LogsFolder { path: dir.to_string_lossy().into_owned(), opened })
        })
        .await
        .map_err(|e| failed(e.to_string()))?
    }

    /// Quits the app through its normal exit path: the engine flushes and
    /// closes, as the menu's Quit does. A refused open's screen offers it.
    #[facade()]
    fn quit_app(state) -> () {
        state.exit(0);
        Ok(())
    }

    /// Quits through the normal exit path, as `quit_app`, and starts the
    /// app again: the restart `storage_in_use` asks for when the wallet
    /// store is held until the process ends.
    #[facade()]
    fn restart_app(state) -> () {
        state.restart();
        Ok(())
    }

    /// Registered but granted by no capability: the U6 probe that the ACL
    /// refuses an unlisted command (`api::UNGRANTED`).
    #[facade()]
    fn probe_unlisted(state) -> String {
        Ok("reached".into())
    }
}

#[cfg(test)]
mod tests {
    use super::ProjectLinkName;

    /// The renderer's fixture answers a failed open with these URLs; they must stay this table's.
    #[test]
    fn the_fixture_names_the_same_project_urls() {
        let fixture = include_str!("../../../../../apps/desktop/src/fixture/handlers.ts");
        for (name, link) in [
            ("sourceCode", ProjectLinkName::SourceCode),
            ("issues", ProjectLinkName::Issues),
            ("website", ProjectLinkName::Website),
            ("webViewUpdate", ProjectLinkName::WebViewUpdate),
        ] {
            let line = format!("{name}: \"{}\",", link.url());
            assert!(
                fixture.contains(&line),
                "fixture PROJECT_LINKS is missing `{line}`"
            );
        }
    }
}
