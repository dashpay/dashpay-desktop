//! Profiles behind the facade calls of `profile.rs` (DP4-01,
//! `docs/design/DP4-01-profile.md`). Not part of the facade.
//!
//! - The limits are the DashPay contract's (`limits`).
//! - `profile` reads what `identities()` and the contacts read model show:
//!   own identities from the identity read, other users from the contacts
//!   model ([`NetworkSession::profile_of`]).
//! - `update_profile` replaces Platform's document with the whole profile
//!   the edit describes ([`update`]): the library's own update merges and
//!   cannot clear a field (D1). It refuses what it can before it redeems a
//!   grant, as every DashPay write (`requests.rs`): an edit made against a
//!   profile that has changed since (D23), and a write Platform's contract
//!   has fields for that this version would drop (D21).
//! - The library refreshes a contact's profile at most once an hour; the
//!   engine expires that cache at session open and after every pass that
//!   fetched, so each pass fetches the contacts' profiles again (D12,
//!   [`NetworkSession::expire_contact_profiles`]).

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use dpp::data_contract::accessors::v0::DataContractV0Getters;
use dpp::data_contract::document_type::accessors::DocumentTypeV0Getters;
use dpp::data_contract::document_type::{DocumentProperty, DocumentPropertyType};
use dpp::identity::accessors::IdentityGettersV0;
use dpp::identity::signer::Signer;
use dpp::identity::{Identity, IdentityPublicKey};
use dpp::platform_value::Value;
use dpp::platform_value::string_encoding::Encoding;
use dpp::prelude::Identifier;
use platform_wallet::wallet::identity::{DashPayProfile, normalize_persisted_profile};
use platform_wallet::{PlatformWallet, ProfilePaymentAddressKind};

use super::avatar::Published;
use super::contacts_model::identifier;
use super::errors::{ContactError, IdentityError, PlatformError, ProfileError};
use super::flows::{DOCUMENT_10K_CREDITS, FlowKind};
use super::identity::KeyPurpose;
use super::identity_writes::identity_locks;
use super::lease::FlowOutcome;
use super::profile::{
    AvatarChange, Profile, ProfileBaseline, ProfileEdit, ProfileField, ProfileLimits,
};
use super::recovery::profile_of;
use super::registration_flow::dashpay_contract;
use super::requests::{RequestNet, leased, not_found, prepare_signer};
use crate::session::Manager;
use crate::{NetworkSession, WalletId};

/// A profile document's properties, as Platform holds them.
pub(crate) type ProfileProperties = BTreeMap<String, Value>;

/// The type of each property of a contract's `profile` document type.
pub(crate) type ProfileSchema = BTreeMap<String, DocumentPropertyType>;

/// An identity's `profile` document on Platform.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ProfileDocument {
    pub(crate) id: Identifier,
    pub(crate) revision: u64,
    pub(crate) properties: ProfileProperties,
}

/// The DashPay contract's profile document type.
pub(super) const PROFILE: &str = "profile";
const DISPLAY_NAME: &str = "displayName";
const PUBLIC_MESSAGE: &str = "publicMessage";
const AVATAR_URL: &str = "avatarUrl";
const AVATAR_HASH: &str = "avatarHash";
const AVATAR_FINGERPRINT: &str = "avatarFingerprint";
/// The avatar fields, all or none (the contract's `dependentRequired`).
const AVATAR: [&str; 3] = [AVATAR_URL, AVATAR_HASH, AVATAR_FINGERPRINT];
/// The longest avatar URL the library caches (its `MAX_AVATAR_URL_LEN`).
const MAX_AVATAR_URL_LEN: usize = 2048;
/// A check time no clock comes near, in the range the wallet store holds.
pub(super) const PROFILE_EXPIRED_MS: u64 = i64::MAX as u64;

/// The limits if the contract lacked them (D3): DIP-15's.
pub(super) const BUILT_IN_LIMITS: ProfileLimits = ProfileLimits {
    display_name_max: 25,
    public_message_max: 140,
};

/// The `maxLength` of the profile's display name and public message in the
/// DashPay contract the library bundles (D3), read once.
pub(super) fn limits() -> ProfileLimits {
    static LIMITS: OnceLock<ProfileLimits> = OnceLock::new();
    *LIMITS.get_or_init(|| {
        contract_limits().unwrap_or_else(|e| {
            tracing::warn!("the DashPay contract gives no profile limits ({e}); using 25 / 140");
            BUILT_IN_LIMITS
        })
    })
}

/// The bundled contract's [`ProfileSchema`], read once; empty if it has
/// none (then every write is `profile.unsupported_contract`).
pub(crate) fn bundled_schema() -> &'static ProfileSchema {
    static SCHEMA: OnceLock<ProfileSchema> = OnceLock::new();
    SCHEMA.get_or_init(|| {
        let contract = dashpay_contract().ok();
        let profile = contract
            .as_ref()
            .and_then(|c| c.document_type_for_name(PROFILE).ok());
        profile.map_or_else(ProfileSchema::new, |t| schema_of(t.properties()))
    })
}

/// The [`ProfileSchema`] of a `profile` document type's `properties`.
pub(crate) fn schema_of<'a>(
    properties: impl IntoIterator<Item = (&'a String, &'a DocumentProperty)>,
) -> ProfileSchema {
    (properties.into_iter())
        .map(|(name, p)| (name.clone(), p.property_type.clone()))
        .collect()
}

/// Refuses a write when Platform's `profile` type (`live`; `None`: the
/// network has none) has a property the bundled contract lacks or types
/// otherwise: the document the edit read was parsed with the bundled type,
/// so the replacement would drop or reshape that field (D21). A property
/// only the bundled contract has is no loss.
pub(super) fn check_contract(live: Option<&ProfileSchema>) -> Result<(), ProfileError> {
    let bundled = bundled_schema();
    let unknown = match live {
        None => Some("the profile document type"),
        Some(live) => (live.iter())
            .find(|(name, ty)| bundled.get(*name) != Some(*ty))
            .map(|(name, _)| name.as_str()),
    };
    match unknown {
        None => Ok(()),
        Some(field) => {
            tracing::warn!("Platform's DashPay contract differs at {field}; no profile write");
            Err(ProfileError::UnsupportedContract)
        }
    }
}

pub(super) fn contract_limits() -> Result<ProfileLimits, String> {
    let contract = dashpay_contract().map_err(|e| e.to_string())?;
    let profile = (contract.document_type_for_name(PROFILE)).map_err(|e| e.to_string())?;
    let max = |field: &str| match profile.properties().get(field).map(|p| &p.property_type) {
        Some(DocumentPropertyType::String(sizes)) => {
            (sizes.max_length.map(u32::from)).ok_or_else(|| format!("{field} has no maxLength"))
        }
        _ => Err(format!("{field} is not a string property")),
    };
    Ok(ProfileLimits {
        display_name_max: max(DISPLAY_NAME)?,
        public_message_max: max(PUBLIC_MESSAGE)?,
    })
}

/// `edit` with each text trimmed, an empty one cleared (D4), and refused
/// past its limit, counted in Unicode scalar values as the contract's
/// `maxLength` is.
pub(super) fn normalized(
    edit: ProfileEdit,
    limits: ProfileLimits,
) -> Result<ProfileEdit, ProfileError> {
    let ProfileEdit {
        display_name,
        public_message,
        avatar,
        baseline,
    } = edit;
    let text = |(value, field, max): (Option<String>, ProfileField, u32)| {
        let Some(value) = value.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty()) else {
            return Ok(None);
        };
        let length = u32::try_from(value.chars().count()).unwrap_or(u32::MAX);
        if length > max {
            return Err(ProfileError::TooLong { field, length, max });
        }
        Ok(Some(value))
    };
    use ProfileField::{DisplayName, PublicMessage};
    Ok(ProfileEdit {
        display_name: text((display_name, DisplayName, limits.display_name_max))?,
        public_message: text((public_message, PublicMessage, limits.public_message_max))?,
        avatar,
        baseline,
    })
}

/// The document `edit` makes of Platform's `current` properties: the texts
/// set or removed, the avatar kept or removed, and every field the edit
/// does not own carried over (D2).
pub(super) fn merged(current: Option<&ProfileProperties>, edit: &ProfileEdit) -> ProfileProperties {
    let mut properties = current.cloned().unwrap_or_default();
    for (key, value) in [
        (DISPLAY_NAME, &edit.display_name),
        (PUBLIC_MESSAGE, &edit.public_message),
    ] {
        match value {
            Some(text) => properties.insert(key.to_owned(), Value::Text(text.clone())),
            None => properties.remove(key),
        };
    }
    if edit.avatar == AvatarChange::Remove {
        for key in AVATAR {
            properties.remove(key);
        }
    }
    properties
}

/// The avatar fields of a `Set` (DP4-02), all three together as the
/// contract requires, typed as the library writes them.
pub(super) fn set_avatar(properties: &mut ProfileProperties, avatar: Published) {
    properties.insert(AVATAR_URL.to_owned(), Value::Text(avatar.url));
    properties.insert(AVATAR_HASH.to_owned(), Value::Bytes32(avatar.sha));
    properties.insert(
        AVATAR_FINGERPRINT.to_owned(),
        Value::Bytes(avatar.dhash.to_vec()),
    );
}

/// The profile the library caches for a document of `properties`, as its
/// own fetch parses one (`fetch_contact_profiles_chunk`): an avatar URL it
/// would not trust dropped, and `None` when no field is left.
pub(super) fn library_profile(properties: &ProfileProperties) -> Option<DashPayProfile> {
    let text = |key: &str| {
        (properties.get(key).and_then(Value::as_str))
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    let bytes = |key: &str| properties.get(key).and_then(|v| v.as_bytes_slice().ok());
    let public_message = text(PUBLIC_MESSAGE);
    let address = |kind| super::tips::published(properties, kind).map(<[u8]>::to_vec);
    let profile = normalize_persisted_profile(DashPayProfile {
        display_name: text(DISPLAY_NAME),
        bio: public_message.clone(),
        avatar_url: text(AVATAR_URL)
            .filter(|u| u.len() <= MAX_AVATAR_URL_LEN && u.starts_with("https://")),
        avatar_hash: bytes(AVATAR_HASH).and_then(|b| b.try_into().ok()),
        avatar_fingerprint: bytes(AVATAR_FINGERPRINT).and_then(|b| b.try_into().ok()),
        public_message,
        core_payment_address: address(ProfilePaymentAddressKind::Core),
        platform_payment_address: address(ProfilePaymentAddressKind::Platform),
        shielded_address: address(ProfilePaymentAddressKind::Shielded),
    });
    (profile != DashPayProfile::default()).then_some(profile)
}

/// What `profile` shows of a document of `properties`: the profile the
/// library caches for it.
pub(super) fn shown(properties: &ProfileProperties) -> Option<Profile> {
    library_profile(properties).as_ref().map(profile_of)
}

/// Whether `baseline` is what `profile` shows of Platform's document now
/// (`shown`); no baseline, no check. `updated_at` is never shown, so it is
/// not compared; the avatar hashes are compared in lower case, as shown.
fn matches(baseline: Option<&ProfileBaseline>, shown: Option<&Profile>) -> bool {
    let lower = |h: &Option<String>| h.as_ref().map(|h| h.to_ascii_lowercase());
    let without_time = |p: &Profile| Profile {
        avatar_hash: lower(&p.avatar_hash),
        avatar_fingerprint: lower(&p.avatar_fingerprint),
        updated_at: None,
        ..p.clone()
    };
    baseline.is_none_or(|b| b.profile.as_ref().map(without_time).as_ref() == shown)
}

/// Sets the library's cached own profile to `properties` (D10): its store
/// signals `Platform{Identities}`. Nothing when it already says so.
pub(super) async fn remember(
    wallet: &PlatformWallet,
    identity: Identifier,
    properties: &ProfileProperties,
) {
    let profile = library_profile(properties);
    let Ok(mut state) = crate::wallet_read::info_mut_of(wallet).await else {
        return;
    };
    let Some(m) = state.identity_manager.managed_identity_mut(&identity) else {
        return;
    };
    if m.dashpay().profile != profile {
        m.set_dashpay_profile(profile, wallet.persister());
    }
}

/// A document write's refusal as the `PlatformError` it wraps.
pub(super) fn platform(e: ContactError) -> PlatformError {
    e.platform()
        .cloned()
        .unwrap_or_else(|| PlatformError::Internal {
            detail: e.to_string(),
        })
}

pub(super) enum Change {
    Profile(ProfileEdit),
    Tips(Vec<super::TipChange>),
}

impl From<ProfileEdit> for Change {
    fn from(edit: ProfileEdit) -> Self {
        Self::Profile(edit)
    }
}

impl From<super::TipChange> for Change {
    fn from(change: super::TipChange) -> Self {
        Self::Tips(vec![change])
    }
}

impl From<Vec<super::TipChange>> for Change {
    fn from(changes: Vec<super::TipChange>) -> Self {
        Self::Tips(changes)
    }
}

/// `DashPay::update_profile` (m4 §2.7; the steps of the design's "Update").
pub(super) async fn update(
    net: &impl RequestNet,
    session: &Arc<NetworkSession>,
    wallet: &PlatformWallet,
    (wallet_id, identity): (WalletId, &str),
    change: impl Into<Change>,
    grant: String,
) -> Result<(), PlatformError> {
    let identity = identifier(identity).map_err(platform)?;
    let (edit, avatar) = match change.into() {
        Change::Profile(edit) => {
            let edit = normalized(edit, limits())?;
            let avatar = match &edit.avatar {
                AvatarChange::Set { candidate } => {
                    Some(session.platform.avatars.published(wallet_id, candidate)?)
                }
                _ => None,
            };
            (Change::Profile(edit), avatar)
        }
        tip => (tip, None),
    };
    // Refreshes the spent balance once the write lock is released.
    let _refresh = session.after_spend(wallet_id, identity);
    let locks = identity_locks(wallet_id, identity);
    let _write = locks.write.lock().await;
    let (index, me) = {
        let state = crate::wallet_read::info_of(wallet).await?;
        let m = (state.identity_manager.managed_identity(&identity))
            .filter(|m| m.wallet_id == Some(wallet.wallet_id()))
            .ok_or_else(not_found)?;
        (m.identity_index, m.identity.clone())
    };
    let index = index.ok_or_else(|| PlatformError::InvalidArgument {
        detail: "the wallet only watches this identity; it cannot publish".into(),
    })?;
    let (current, scope) = super::trust::scoped(net.profile_document(identity)).await;
    let current = current?;
    let held = (current.as_ref())
        .map(|d| d.properties.clone())
        .unwrap_or_default();
    let needs_proof = matches!(edit, Change::Tips(_))
        || super::tips::PAYMENT_FIELDS
            .iter()
            .any(|field| super::tips::published(&held, *field).is_some());
    if needs_proof && !scope.verified() {
        return Err(PlatformError::ProofInvalid);
    }
    let (mut wanted, baseline) = match &edit {
        Change::Profile(edit) => (merged(Some(&held), edit), edit.baseline.as_ref()),
        Change::Tips(changes) => {
            super::tips::supported(net.profile_schema().await?.as_ref())?;
            let mut wanted = held.clone();
            for change in changes {
                wanted = change
                    .apply(
                        session,
                        wallet,
                        wallet_id,
                        (index, &me),
                        current.as_ref(),
                        wanted,
                    )
                    .await?;
            }
            (wanted, None)
        }
    };
    if let Some(avatar) = avatar {
        set_avatar(&mut wanted, avatar);
    }
    // Nothing to send (D7), whatever the baseline: Platform's document (or
    // none) is the edit's already. The cache follows Platform.
    if held == wanted {
        remember(wallet, identity, &wanted).await;
        return Ok(());
    }
    // Changed since it was read (D23): the cache follows Platform, and the
    // caller gets what it now shows.
    let now = shown(&held);
    if !matches(baseline, now.as_ref()) {
        remember(wallet, identity, &held).await;
        return Err(ProfileError::Conflict {
            current: now.map(Box::new),
        }
        .into());
    }
    // Only a document can be emptied: none, with nothing to set, was a no-op.
    if wanted.is_empty() {
        return Err(ProfileError::Empty.into());
    }
    if matches!(edit, Change::Profile(_)) {
        check_contract(net.profile_schema().await?.as_ref())?;
    }
    let open = |session: &NetworkSession| match &edit {
        Change::Tips(changes) => changes.iter().try_for_each(|c| c.open(session)),
        Change::Profile(_) => Ok(()),
    };
    open(session)?;
    if matches!(&edit, Change::Tips(changes) if changes.iter().any(|c| c.sets_platform())) {
        session.answered_protocol_version().await?;
    }
    let (lease, permit, signer) = prepare_signer(
        net,
        session,
        (index, &me),
        (wallet_id, &grant),
        (
            &[FlowKind::ProfileEdit],
            DOCUMENT_10K_CREDITS,
            "put_profile",
        ),
        || Ok(open(session)?),
    )
    .await
    .map_err(platform)?;
    let key = signing_key(&me, &signer)?;
    if let Change::Tips(changes) = &edit {
        for change in changes {
            change.reserve(session, wallet, wallet_id).await?;
        }
    }
    let at = current.as_ref().map(|d| (d.id, d.revision));
    let written = leased(
        &lease,
        net.put_profile(identity, at, wanted.clone(), &key, &signer),
    )
    .await;
    drop(signer);
    let outcome = permit.finish(written.is_ok());
    let e = match written {
        Ok(()) => {
            remember(wallet, identity, &wanted).await;
            return Ok(());
        }
        // Nothing signed, so nothing went out.
        Err(e) if outcome == FlowOutcome::Cancelled => return Err(e),
        Err(e) => e,
    };
    // Signed, so it may have landed (D9): Platform's document decides, and a
    // failed read decides nothing.
    tracing::info!(identity = %identity.to_string(Encoding::Base58), "profile write failed: {e}");
    let (read, scope) = super::trust::scoped(net.profile_document(identity)).await;
    match read {
        Ok(Some(d)) if d.properties == wanted && (!needs_proof || scope.verified()) => {
            remember(wallet, identity, &wanted).await;
            Ok(())
        }
        read => {
            if let Err(again) = read {
                tracing::info!("after the failure: {again}");
            }
            Err(e)
        }
    }
}

/// The one key `signer` signs the document with (`requests::flow_keys`
/// narrowed it to the flow's key).
fn signing_key(
    identity: &Identity,
    signer: &impl Signer<IdentityPublicKey>,
) -> Result<IdentityPublicKey, PlatformError> {
    (identity.public_keys().values())
        .find(|k| signer.can_sign_with(k))
        .cloned()
        .ok_or_else(|| {
            IdentityError::KeysMissing {
                purpose: KeyPurpose::Authentication,
            }
            .into()
        })
}

impl NetworkSession {
    /// `DashPay::profile` (D11): an own identity's from the identity read,
    /// another user's from the contacts read model under the main identity
    /// first, then the others by index. A stale read with nothing to answer
    /// from is `platform.unavailable`.
    pub(super) fn profile_of(
        &self,
        id: WalletId,
        identity: &str,
    ) -> Result<Option<Profile>, PlatformError> {
        let user = identifier(identity).map_err(platform)?;
        let read = self.identity_read(id)?;
        let user_b58 = user.to_string(Encoding::Base58);
        if let Some(own) = read.summaries.iter().find(|s| s.identity == user_b58) {
            return Ok(own.profile.clone());
        }
        let mut owners: Vec<_> = read.summaries.iter().collect();
        owners.sort_by_key(|s| !s.is_main);
        let owners: Vec<Identifier> = (owners.into_iter())
            .filter_map(|s| Identifier::from_string(&s.identity, Encoding::Base58).ok())
            .collect();
        let _op = self.try_enter()?;
        match self.shown_profile(id, &user, &owners)? {
            Some(profile) if profile.is_some() || read.live || !read.summaries.is_empty() => {
                Ok(profile)
            }
            _ => Err(PlatformError::Unavailable),
        }
    }

    /// Expires every contact profile the library caches for the wallet's
    /// identities, in its memory only, so its next DashPay pass fetches them
    /// all again (D12). Waits for the library's lock. Identities the wallet
    /// only watches keep theirs, as the contacts model shows none of them.
    pub(crate) async fn expire_contact_profiles(&self, manager: &Manager, id: WalletId) {
        let Some(wallet) = manager.get_wallet(&id.0).await else {
            return;
        };
        let Ok(mut state) = crate::wallet_read::info_mut_of(&wallet).await else {
            return;
        };
        let owners: Vec<Identifier> = (state.identity_manager.wallet_managed_identities(&id.0))
            .map(|m| m.identity.id())
            .collect();
        for owner in owners {
            if let Some(m) = state.identity_manager.managed_identity_mut(&owner) {
                let cached = m.dashpay().contact_profiles.clone();
                for (contact, mut entry) in cached {
                    // The library reads a check stamped far in the future
                    // again, and a restore keeps the later stamp.
                    entry.checked_at_ms = PROFILE_EXPIRED_MS;
                    m.restore_dashpay_contact_profile(contact, entry);
                }
            }
        }
    }

    /// [`Self::expire_contact_profiles`] in the background: the tap's hook,
    /// called inside the library's store, where its lock is held.
    pub(crate) fn expire_contact_profiles_soon(self: &Arc<Self>, id: WalletId) {
        let weak = Arc::downgrade(self);
        let task = async move {
            let Some(this) = weak.upgrade() else { return };
            let Ok(manager) = this.manager() else { return };
            this.expire_contact_profiles(&manager, id).await;
        };
        self.platform.contacts.spawn(&self.rt, task);
    }
}

#[cfg(test)]
mod gone_tests {
    use super::super::journal_tests::id;
    use super::super::registration_flow::b58;
    use super::super::requests::tests::Fixture;
    use super::*;

    #[test]
    fn a_payment_address_only_profile_keeps_each_valid_address() {
        let mut core = vec![7; 21];
        core[0] = 0;
        let platform = dpp::address_funds::PlatformAddress::P2pkh([8; 20]).to_bytes();
        let orchard = dpp::address_funds::OrchardAddress::from_bech32m_string(
            super::super::shielded_tests::ABANDON_MAINNET,
        )
        .unwrap()
        .to_raw_bytes()
        .to_vec();
        let props = ProfileProperties::from_iter([
            (
                ProfilePaymentAddressKind::Core.property_names()[0].into(),
                Value::Bytes(core.clone()),
            ),
            (
                ProfilePaymentAddressKind::Platform
                    .property_name_of(&platform)
                    .into(),
                Value::Bytes(platform.clone()),
            ),
            (
                ProfilePaymentAddressKind::Shielded.property_names()[0].into(),
                Value::Bytes(orchard.clone()),
            ),
        ]);
        let cached = library_profile(&props).unwrap();
        assert_eq!(cached.core_payment_address, Some(core));
        assert_eq!(cached.platform_payment_address, Some(platform));
        assert_eq!(cached.shielded_address, Some(orchard));

        let document = ProfileDocument {
            id: id(2),
            revision: 1,
            properties: props,
        };
        let read = super::super::tips::addresses(Some(&document), dashcore::Network::Testnet);
        assert!(
            read.core.is_some() && read.platform.is_some() && read.shielded.is_some(),
            "someone who is no contact is paid at these: {read:?}"
        );
    }

    /// #263: a profile update, for a wallet gone from the manager, fails; no
    /// panic.
    #[test]
    fn a_profile_update_of_a_wallet_gone_from_the_manager_does_not_panic() {
        let f = Fixture::new(u64::MAX / 2);
        let w = f.detach();
        let edit = ProfileEdit {
            display_name: Some("Me".into()),
            public_message: None,
            avatar: AvatarChange::Keep,
            baseline: None,
        };
        let me = (f.wallet, b58(&id(1)));
        let r = (f.engine).block_on(update(&*f.net, &f.s, &w, (me.0, &me.1), edit, "g".into()));
        assert!(matches!(r, Err(PlatformError::WalletNotFound)), "{r:?}");
    }

    /// #263: the cached own profile's record, for a wallet gone from the
    /// manager, is skipped; no panic.
    #[test]
    fn the_profile_of_a_wallet_gone_from_the_manager_is_not_remembered() {
        let f = Fixture::new(u64::MAX / 2);
        let w = f.detach();
        (f.engine).block_on(remember(&w, id(1), &ProfileProperties::new()));
    }

    /// #263: the contact profiles' expiry, for a wallet gone from the
    /// manager, is skipped; no panic.
    #[test]
    fn contact_profiles_of_a_wallet_gone_from_the_manager_do_not_expire() {
        let f = Fixture::new(u64::MAX / 2);
        f.detach();
        let manager = f.s.manager().unwrap();
        (f.engine).block_on(f.s.expire_contact_profiles(&manager, f.wallet));
    }
}
