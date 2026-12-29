//! The shell's commands (U-01): the queued deep links, Open URI's routing
//! and the state the native menus mirror. The shell's own events are in
//! `shell`.

use dw_engine::platform::TakenLink;

use crate::error::{AppCode, AppError};
use crate::ipc::commands;
use crate::shell::ShellSync;
use crate::shell::links::{self, LinkRoute, Routed, StashedLinkInfo};

pub(crate) const EXCLUDED: &[(&str, &str)] = &[
    (
        "NetworkSession::keep_rescan_progress",
        "internal: a phone's pause stores it (shell::mobile::suspended)",
    ),
    (
        "NetworkSession::stash_link",
        "internal: links reach the stash through `take_links` and `route_link` (shell::links::Inbox::intake), so a link's text never comes from the renderer as its own command",
    ),
];

commands! {
    /// Takes the queued deep links (after `linksPending`, and once at
    /// start-up), routed for `network` (a directory name: the network the
    /// window shows), in arrival order. An invitation goes into the link
    /// stash and comes as `invitation` with its stash id: its link never
    /// crosses IPC. While the network has no wallet, a payment or contact
    /// link is kept there too and comes as `saved` (DP5-01).
    #[facade()]
    fn take_links(state, network: String) -> Vec<LinkRoute> {
        let session = state.session().await.ok();
        let links = state.shell.inbox.take(session, &network).await;
        // The renderer listens now: launcher shortcuts that waited go to it.
        state.shell.renderer_ready();
        links
    }

    /// Where `text` leads, for File ▸ Open URI… (QT-019): the routing and
    /// intake a queued link gets, a text over `MAX_LINK_BYTES` included.
    #[facade()]
    fn route_link(state, network: String, text: String) -> LinkRoute {
        let session = state.session().await.ok();
        let text = zeroize::Zeroizing::new(text);
        (state.shell.inbox)
            .intake(session, &network, &text, links::LinkOrigin::Entered)
            .await
    }

    /// The links in the stash, oldest first, without their text (DP5-01):
    /// what the renderer offers after onboarding and after an unlock.
    #[facade("NetworkSession::stashed_links")]
    fn stashed_links(state) -> Vec<StashedLinkInfo> {
        let links = state.session().await?.stashed_links().await?;
        Ok(links.into_iter().map(Into::into).collect())
    }

    /// Opens a stashed link: a payment or contact link leaves the stash
    /// and comes back routed for the window's network (once: `null` when
    /// it is gone); an invitation stays and comes back as `invitation`.
    /// A locked vault is `platform.signer_unavailable` and keeps the link.
    #[facade("NetworkSession::take_stashed_link")]
    fn open_stashed_link(state, link_id: String) -> Option<LinkRoute> {
        let session = state.session().await?;
        // The vault checks the kind under its lock: an invitation is
        // neither opened nor deleted (review r1 #6).
        let text = match session.take_stashed_link(link_id.clone()).await? {
            None => return Ok(None),
            Some(TakenLink::Invitation) => return Ok(Some(LinkRoute::Invitation { link_id })),
            Some(TakenLink::Link(text)) => text,
        };
        let network = session.network().dir_name();
        Ok(Some(match links::route_text(&network, text.expose())? {
            Routed::Route(route) => route,
            // Not stashed as a payment or contact link: nothing to open.
            Routed::Invitation | Routed::Connect(_) | Routed::Sign(_) => return Ok(None),
        }))
    }

    /// Drops a stashed link unread: the user dismissed it. Works locked;
    /// gone already is not an error.
    #[facade("NetworkSession::forget_stashed_link")]
    fn dismiss_stashed_link(state, link_id: String) -> () {
        Ok(state.session().await?.forget_stashed_link(link_id).await?)
    }

    /// What the native menus and the tray mirror: Discreet Mode's check
    /// and whether Lock Wallet is enabled; and whether a secret is on
    /// screen (the window's content protection). Answers once the
    /// protection change has run on the window (U-02 D27);
    /// `app.screen_capture_unavailable` when the platform has no capture
    /// exclusion (Linux); `app.screen_protection` on other failures.
    #[facade()]
    fn shell_sync(state, sync: ShellSync) -> () {
        state.shell.sync(sync);
        state
            .shell
            .protect(sync.secret_shown)
            .await
            .map_err(|e| {
                let code = if e.starts_with("unsupported") {
                    AppCode::ScreenCaptureUnavailable
                } else {
                    AppCode::ScreenProtection
                };
                AppError::new(code, e)
            })
    }
}
