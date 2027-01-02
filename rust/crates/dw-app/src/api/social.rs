//! DashPay: contacts, contact payments, the notification bell, profiles and
//! avatars (`DashPay`, DP2–DP4).
//!
//! Every command takes the wallet id first and acts on one of the wallet's
//! identities (Base58). The writes that cost credits take a `grant`: a lease
//! id (`beginFlow`, in the identity domain) or a vault grant id, as every
//! DashPay write does (m4 §1).

mod contacts;
mod events;
mod payments;
mod profile;

use dw_engine::platform::BearerSecret;

use self::contacts::{
    ContactDetailInfo, ContactList, ContactQueryArgs, ContactRequestOutcome, ContactSummaryInfo,
    PrivateContactDetails, PublishStateName, ScannedContactInfo,
};
pub(crate) use self::events::{DashPayEventInfo, EventKindName};
use self::events::DashPayEventPage;
pub(crate) use self::payments::PaymentSourceName;
use self::payments::{
    ActivityFilterName, ContactActivityPage, ContactPayArgs, ContactPayOutcomeInfo, ContactPayQuoteInfo,
    LockResolutionName, PaymentLockInfo,
};
use self::profile::{
    AvatarCandidateInfo, AvatarSizeName, AvatarSourceArgs, AvatarThumbnail, DashPayProfile,
    DashPayProfileLimits, ProfileEditArgs, TipAddresses, TipChange, TipKindName,
};
use crate::dto::platform::EligibilityName;
use crate::ipc::commands;

pub(crate) const EXCLUDED: &[(&str, &str)] = &[];

/// The public names `contact` goes by for `identity` (an OS notification,
/// `shell::notices`, which the lock screen may show): the display name and
/// the username, never the user's own alias, which stays inside the app.
/// `None` for an unknown contact. From local data only; the read asks for a
/// username not known yet.
pub(crate) fn contact_names(
    dashpay: &dw_engine::platform::DashPay,
    identity: &str,
    contact: &str,
) -> Option<(Option<String>, Option<String>)> {
    let summary = dashpay
        .contact(identity.to_owned(), contact.to_owned())
        .ok()??
        .summary;
    Some((summary.display_name, summary.username))
}

commands! {
    /// The contacts of `identity` in the sections `query` selects.
    #[facade("DashPay::contacts")]
    fn dashpay_contacts(
        state,
        wallet_id: String,
        identity: String,
        query: ContactQueryArgs,
    ) -> ContactList {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.contacts(identity, query.into())?.into())
    }

    /// One contact with its profile and private details; `null` when
    /// `contact` has no relation to `identity`.
    #[facade("DashPay::contact")]
    fn dashpay_contact(
        state,
        wallet_id: String,
        identity: String,
        contact: String,
    ) -> Option<ContactDetailInfo> {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.contact(identity, contact)?.map(Into::into))
    }

    /// How many contacts wait for an unlock to finish their crypto.
    #[facade("DashPay::pending_setup_count")]
    fn dashpay_pending_setup_count(state, wallet_id: String) -> u32 {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.pending_setup_count()?)
    }

    /// Whether `identity` may send a contact request to `contact`.
    #[facade("DashPay::eligibility")]
    fn dashpay_eligibility(
        state,
        wallet_id: String,
        identity: String,
        contact: String,
    ) -> EligibilityName {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.eligibility(identity, contact).await?.into())
    }

    /// Sends a contact request to `to` under `grant` (a `contactRequest`
    /// flow). `scan` is the proof id of `dashpayVerifyScanned`, when the
    /// request answers a scanned code. `username` is the name the user
    /// added `to` by (the search hit or the link's name): `to` shows by it
    /// from then on, if `to` holds it.
    #[facade("DashPay::send_request")]
    fn dashpay_send_request(
        state,
        wallet_id: String,
        identity: String,
        to: String,
        scan: Option<String>,
        username: Option<String>,
        grant: String,
    ) -> ContactRequestOutcome {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.send_request(identity, to, scan, username, grant).await?.into())
    }

    /// Accepts the request `from` sent, under `grant` (an `accept` or
    /// `acceptAndPay` flow).
    #[facade("DashPay::accept_request")]
    fn dashpay_accept_request(
        state,
        wallet_id: String,
        identity: String,
        from: String,
        grant: String,
    ) -> ContactRequestOutcome {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.accept_request(identity, from, grant).await?.into())
    }

    /// Ignores `contact` (moves it to the hidden section).
    #[facade("DashPay::ignore")]
    fn dashpay_ignore_contact(
        state,
        wallet_id: String,
        identity: String,
        contact: String,
    ) -> () {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.ignore(identity, contact).await?)
    }

    /// Undoes `dashpayIgnoreContact`.
    #[facade("DashPay::unignore")]
    fn dashpay_unignore_contact(
        state,
        wallet_id: String,
        identity: String,
        contact: String,
    ) -> () {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.unignore(identity, contact).await?)
    }

    /// Sets the alias, note and hidden flag only `identity` sees. With a
    /// `grant` (a `privateDetails` flow) they are published; the result says
    /// whether they were.
    #[facade("DashPay::set_private_details")]
    fn dashpay_set_private_details(
        state,
        wallet_id: String,
        identity: String,
        contact: String,
        details: PrivateContactDetails,
        grant: Option<String>,
    ) -> PublishStateName {
        let dashpay = state.dashpay(&wallet_id).await?;
        let published = dashpay
            .set_private_details(identity, contact, details.into(), grant)
            .await?;
        Ok(published.into())
    }

    /// Adds the DashPay keys to `identity`, under `grant` (an
    /// `enableDashPayKeys` flow).
    #[facade("DashPay::enable_dashpay_keys")]
    fn dashpay_enable_keys(state, wallet_id: String, identity: String, grant: String) -> () {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.enable_dashpay_keys(identity, grant).await?)
    }

    /// The user link of `identity`, which others scan or paste to add it.
    #[facade("DashPay::my_user_link")]
    fn dashpay_my_user_link(state, wallet_id: String, identity: String) -> String {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.my_user_link(identity)?)
    }

    /// Verifies a scanned or pasted contact payload against Platform. The
    /// payload may carry an auto-accept proof, so it is held as a secret.
    #[facade("DashPay::verify_scanned")]
    fn dashpay_verify_scanned(state, wallet_id: String, text: String) -> ScannedContactInfo {
        let text = BearerSecret::new(text);
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.verify_scanned(text).await?.into())
    }

    /// The send lock `contact` is under after an ambiguous payment; `null`
    /// when none.
    #[facade("DashPay::payment_lock")]
    fn contact_payment_lock(
        state,
        wallet_id: String,
        identity: String,
        contact: String,
    ) -> Option<PaymentLockInfo> {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.payment_lock(identity, contact)?.map(Into::into))
    }

    /// Resolves `contact`'s payment lock from the evidence the engine has;
    /// the lock is cleared when the result is `sent` or `notSent`.
    #[facade("DashPay::resolve_payment_lock")]
    fn resolve_contact_payment_lock(
        state,
        wallet_id: String,
        identity: String,
        contact: String,
    ) -> LockResolutionName {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.resolve_payment_lock(identity, contact).await?.into())
    }

    /// What paying `credits` to `contact` from the Shielded or Platform
    /// balance takes and pays; `core` is a send draft's.
    #[facade("DashPay::contact_pay_quote")]
    fn contact_pay_quote(
        state,
        wallet_id: String,
        identity: String,
        contact: String,
        credits: String,
        source: PaymentSourceName,
    ) -> ContactPayQuoteInfo {
        let credits = parse_credits(&credits)?;
        let dashpay = state.dashpay(&wallet_id).await?;
        let quote = dashpay
            .contact_pay_quote(identity, contact, credits, source.into())
            .await?;
        Ok(quote.into())
    }

    /// Pays `credits` to `contact` from the Shielded or Platform balance
    /// under `grant`, a `platformOp` grant or a `contactPayFromBalance`
    /// lease; `note` stays in this wallet.
    #[facade("DashPay::contact_pay")]
    fn contact_pay(
        state,
        wallet_id: String,
        identity: String,
        contact: String,
        payment: ContactPayArgs,
        grant: String,
    ) -> ContactPayOutcomeInfo {
        let ContactPayArgs {
            credits,
            source,
            note,
            confirm_unrecorded,
            payee,
            accept_earlier,
        } = payment;
        let dashpay = state.dashpay(&wallet_id).await?;
        let _in_flight = state.broadcasting();
        let paid = dashpay
            .contact_pay(
                identity,
                contact,
                credits,
                source.into(),
                note,
                grant,
                confirm_unrecorded,
                Some(payee.into()),
                accept_earlier,
            )
            .await?;
        Ok(paid.into())
    }

    /// The payments with `contact`, newest first; `cursor` is the previous
    /// page's `nextCursor`.
    #[facade("DashPay::contact_activity")]
    fn contact_activity(
        state,
        wallet_id: String,
        identity: String,
        contact: String,
        cursor: Option<String>,
        filter: ActivityFilterName,
    ) -> ContactActivityPage {
        let dashpay = state.dashpay(&wallet_id).await?;
        let page = dashpay
            .contact_activity(identity, contact, cursor, filter.into())
            .await?;
        Ok(page.into())
    }

    /// At most `limit` contacts `identity` pays often.
    #[facade("DashPay::frequent_contacts")]
    fn frequent_contacts(
        state,
        wallet_id: String,
        identity: String,
        limit: u32,
    ) -> Vec<ContactSummaryInfo> {
        let dashpay = state.dashpay(&wallet_id).await?;
        let rows = dashpay.frequent_contacts(identity, limit)?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    /// The bell: pending requests, then unread and read events, `limit` per
    /// page; `cursor` is the previous page's `nextCursor`.
    #[facade("DashPay::events")]
    fn dashpay_events(
        state,
        wallet_id: String,
        identity: String,
        cursor: Option<u64>,
        limit: u32,
    ) -> DashPayEventPage {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.events(identity, cursor, limit).await?.into())
    }

    /// Marks the events up to id `upTo` read.
    #[facade("DashPay::mark_read")]
    fn dashpay_mark_read(state, wallet_id: String, identity: String, up_to: u64) -> () {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.mark_read(identity, up_to).await?)
    }

    /// Unread events of `identity`, for the bell's badge.
    #[facade("DashPay::unread_count")]
    fn dashpay_unread_count(state, wallet_id: String, identity: String) -> u32 {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.unread_count(identity)?)
    }

    /// The profile of `identity` (the wallet's own or a contact's);
    /// `null` when it has none.
    #[facade("DashPay::profile")]
    fn dashpay_profile(
        state,
        wallet_id: String,
        identity: String,
    ) -> Option<DashPayProfile> {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.profile(identity)?.map(Into::into))
    }

    /// Read the live profile, checking the name against the expected owner.
    #[facade("DashPay::tip_addresses")]
    fn dashpay_tip_addresses(state, wallet_id: String, identity: String, username: Option<String>) -> TipAddresses {
        let dashpay = state.dashpay(&wallet_id).await?;
        let tips: TipAddresses = dashpay.tip_addresses(identity, username.clone()).await?.into();
        if let (Some(address), Some(username)) = (&tips.core, username) {
            state.proved_names.note_address(address, &username);
        }
        Ok(tips)
    }

    /// Preview a dedicated tip address without reserving it.
    #[facade("DashPay::preview_tip_address")]
    fn dashpay_preview_tip_address(state, wallet_id: String, identity: String, kind: TipKindName) -> String {
        Ok(state.dashpay(&wallet_id).await?.preview_tip_address(identity, kind.into()).await?)
    }

    /// Set or remove one address at the revision the user confirmed.
    #[facade("DashPay::update_tip_address")]
    fn dashpay_update_tip_address(state, wallet_id: String, identity: String, change: TipChange, grant: String) -> () {
        Ok(state.dashpay(&wallet_id).await?.update_tip_address(identity, change.into(), grant).await?)
    }

    /// The payment addresses the wallet's own `identity` publishes that are
    /// not this wallet's; all `null` when every one is.
    #[facade("DashPay::unowned_tip_addresses")]
    fn dashpay_unowned_tip_addresses(state, wallet_id: String, identity: String) -> TipAddresses {
        Ok(state.dashpay(&wallet_id).await?.unowned_tip_addresses(identity).await?.into())
    }

    /// Publish several of the wallet's own addresses in one profile update.
    #[facade("DashPay::replace_tip_addresses")]
    fn dashpay_replace_tip_addresses(state, wallet_id: String, identity: String, changes: Vec<TipChange>, grant: String) -> () {
        let changes = changes.into_iter().map(Into::into).collect();
        Ok(state.dashpay(&wallet_id).await?.replace_tip_addresses(identity, changes, grant).await?)
    }

    /// The contract's character limits for a profile.
    #[facade("DashPay::profile_limits")]
    fn dashpay_profile_limits(state, wallet_id: String) -> DashPayProfileLimits {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.profile_limits()?.into())
    }

    /// Publishes the whole new profile under `grant` (a `profileEdit`
    /// flow); `null` fields are cleared.
    #[facade("DashPay::update_profile")]
    fn dashpay_update_profile(
        state,
        wallet_id: String,
        identity: String,
        edit: ProfileEditArgs,
        grant: String,
    ) -> () {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.update_profile(identity, edit.into(), grant).await?)
    }

    /// Turns a file, URL or Gravatar into an avatar candidate. The engine
    /// enforces the size limits and re-encodes the image.
    #[facade("DashPay::prepare_avatar")]
    fn dashpay_prepare_avatar(
        state,
        wallet_id: String,
        source: AvatarSourceArgs,
    ) -> AvatarCandidateInfo {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.prepare_avatar(source.into()).await?.into())
    }

    /// Whether `dashpayUploadAvatar` can run (an upload host is configured).
    #[facade("DashPay::avatar_upload_available")]
    fn dashpay_avatar_upload_available(state, wallet_id: String) -> bool {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.avatar_upload_available()?)
    }

    /// Uploads a `file` candidate; returns the URL to publish.
    #[facade("DashPay::upload_avatar")]
    fn dashpay_upload_avatar(state, wallet_id: String, candidate: String) -> String {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.upload_avatar(candidate).await?)
    }

    /// The avatar of `identity` at `size`; `null` when it has none.
    #[facade("DashPay::avatar")]
    fn dashpay_avatar(
        state,
        wallet_id: String,
        identity: String,
        size: AvatarSizeName,
    ) -> Option<AvatarThumbnail> {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.avatar(identity, size.into()).await?.map(Into::into))
    }

    /// "Load contact pictures" for the active network: on unless turned
    /// off.
    #[facade("NetworkSession::load_contact_pictures")]
    fn load_contact_pictures(state) -> bool {
        Ok(state.session().await?.load_contact_pictures()?)
    }

    /// Turns "Load contact pictures" on or off for the active network.
    /// Off, no other user's avatar is fetched or shown.
    #[facade("NetworkSession::set_load_contact_pictures")]
    fn set_load_contact_pictures(state, on: bool) -> () {
        Ok(state.session().await?.set_load_contact_pictures(on).await?)
    }
}

/// A credits amount as the renderer sends it (a decimal string).
fn parse_credits(credits: &str) -> Result<u64, crate::error::AppError> {
    credits.trim().parse().map_err(|_| {
        crate::error::AppError::from(dw_engine::platform::PlatformError::InvalidArgument {
            detail: "credits is not a whole number".into(),
        })
    })
}

#[cfg(test)]
mod tests {
    use dw_engine::platform::{
        AvatarChange, AvatarSource, ContactQuery, ContactSection, ContactSort, PrivateDetails,
        RequestOutcome,
    };
    use serde_json::json;

    use super::contacts::*;
    use super::profile::*;

    #[test]
    fn a_contact_query_parses_camel_case_and_maps_every_field() {
        let q: ContactQueryArgs = serde_json::from_value(json!({
            "sections": ["requests", "hidden"],
            "sort": "lastActivity",
            "text": "ann",
        }))
        .unwrap();
        assert_eq!(
            ContactQuery::from(q),
            ContactQuery {
                sections: vec![ContactSection::Requests, ContactSection::Hidden],
                sort: ContactSort::LastActivity,
                text: Some("ann".into()),
            }
        );
    }

    #[test]
    fn a_request_outcome_is_a_tagged_object() {
        let o = ContactRequestOutcome::from(RequestOutcome::Established {
            request: "r1".into(),
        });
        assert_eq!(
            serde_json::to_value(o).unwrap(),
            json!({ "kind": "established", "request": "r1" })
        );
    }

    #[test]
    fn private_details_round_trip() {
        let d = PrivateDetails {
            alias: Some("Ann".into()),
            note: None,
            hidden: true,
        };
        let dto = PrivateContactDetails::from(d.clone());
        assert_eq!(
            serde_json::to_value(&dto).unwrap(),
            json!({ "alias": "Ann", "note": null, "hidden": true })
        );
        assert_eq!(PrivateDetails::from(dto), d);
    }

    #[test]
    fn avatar_sources_carry_file_bytes_as_base64() {
        let s: AvatarSourceArgs = serde_json::from_value(json!({
            "kind": "file",
            "bytes": "AQID",
            "crop": { "x": 1, "y": 2, "width": 3, "height": 4 },
        }))
        .unwrap();
        assert_eq!(format!("{s:?}"), "File { bytes: 3, crop: Some(CropArgs { x: 1, y: 2, width: 3, height: 4 }) }");
        match AvatarSource::from(s) {
            AvatarSource::File { bytes, crop } => {
                assert_eq!(bytes, [1, 2, 3]);
                assert_eq!(crop.map(|c| (c.x, c.y, c.width, c.height)), Some((1, 2, 3, 4)));
            }
            other => panic!("{other:?}"),
        }
        let g: AvatarSourceArgs =
            serde_json::from_value(json!({ "kind": "gravatar", "email": "a@b.c" })).unwrap();
        assert_eq!(format!("{g:?}"), "Gravatar { .. }");
        assert!(serde_json::from_value::<AvatarSourceArgs>(json!({ "kind": "file", "bytes": "!" })).is_err());
    }

    #[test]
    fn a_profile_edit_maps_the_avatar_change() {
        let e: ProfileEditArgs = serde_json::from_value(json!({
            "displayName": "Ann",
            "publicMessage": null,
            "avatar": { "kind": "set", "candidate": "c1" },
        }))
        .unwrap();
        let e = dw_engine::platform::ProfileEdit::from(e);
        assert_eq!(e.display_name.as_deref(), Some("Ann"));
        assert_eq!(e.public_message, None);
        assert_eq!(e.avatar, AvatarChange::Set { candidate: "c1".into() });
        assert_eq!(e.baseline, None);
        let e: ProfileEditArgs = serde_json::from_value(json!({
            "displayName": "Ann",
            "publicMessage": null,
            "avatar": { "kind": "keep" },
            "baseline": { "profile": null },
        }))
        .unwrap();
        let e = dw_engine::platform::ProfileEdit::from(e);
        assert_eq!(e.baseline.map(|b| b.profile), Some(None));
    }

    #[test]
    fn a_thumbnail_serialises_png_as_base64() {
        let t = AvatarThumbnail::from(dw_engine::platform::AvatarImage {
            png: vec![1, 2, 3],
            size: dw_engine::platform::AvatarSize::Large,
        });
        assert_eq!(
            serde_json::to_value(t).unwrap(),
            json!({ "png": "AQID", "size": "large" })
        );
    }
}
