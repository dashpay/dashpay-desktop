//! A registration's identity create from the wallet's Shielded balance
//! (C-funding F11–F16): the library's keyset create through the engine's
//! dispatch hook, under the wallet's shielded lock. The hook's accept names
//! the identity the create makes in the row, durably, before its dispatch
//! artifact is written, and records the dispatch after it; the step reads
//! the outcome from evidence alone (F12): the artifact, the nullifiers'
//! proved spent read, then a proved read of the identity at or above it.
//! A create Platform ran as its fallback refunds the payment, less a
//! penalty, to the wallet's own Platform address (F13), whose record is
//! written only once that is proved.

use std::future::Future;
use std::sync::Arc;

use dpp::address_funds::PlatformAddress;
use dpp::identity::identity_public_key::accessors::v0::IdentityPublicKeyGettersV0;
use dpp::identity::{Identity, IdentityPublicKey, KeyType};

use dpp::prelude::Identifier;
use dpp::version::PlatformVersion;
use dw_appdb::dispatch::{ArtifactKind, ArtifactSettled, ArtifactStatus, ShieldedArtifact};
use platform_wallet::wallet::shielded::{ShieldedDispatchKind, ShieldedDispatchPayload};

use super::errors::{PlatformError, ShieldedError};
use super::lease::Lease;
use super::registration::{ShieldedCheck, ShieldedFacts, shielded_readiness};
use super::registration_flow::{b58, parse_identity};
use super::registration_rows::{Decoded, Funding};
use super::requests::{leased, write_permit};
use super::runtime::guard;
use super::shielded_pool::{self as pool, ShieldedCreate, ShieldedLib, SpendError};
use super::trust::{self, Rule5, TrustProvider};
use crate::{NetworkSession, PlatformChange, WalletId};

/// The flag of a registration paid from the Shielded balance: on for every
/// network unless Settings turns it off. A row already named still settles
/// by evidence.
pub(crate) const FEATURE: &str = "shielded_registration";

/// `platform.feature_off{feature: FEATURE}` when disabled on `lib`.
pub(crate) fn require_enabled_lib(
    lib: &impl super::registration_flow::RegistrationLib,
) -> Result<(), PlatformError> {
    if !lib.feature_enabled(crate::ExperimentalFeature::ShieldedRegistration) {
        return Err(PlatformError::FeatureOff {
            feature: FEATURE.into(),
        });
    }
    Ok(())
}

/// [`require_enabled_lib`], and refused alike where Platform credits no P2PKH
/// address: a create names the wallet's own one to refund what it takes if it
/// cannot make the identity.
pub(crate) async fn require_offered(
    lib: &impl super::registration_flow::RegistrationLib,
) -> Result<(), PlatformError> {
    require_enabled_lib(lib)?;
    if !super::platform_moves::credits_own_addresses(lib.platform_version().await) {
        return Err(PlatformError::FeatureOff {
            feature: FEATURE.into(),
        });
    }
    Ok(())
}

/// One funding step of a Shielded-funded row: its draft and claim, the
/// identity slot, what its quote fixed, and the identity a create of it
/// named, if any.
#[derive(Debug, Clone)]
pub(crate) struct ShieldedAsk {
    pub(crate) draft: i64,
    pub(crate) owner: u64,
    pub(crate) index: u32,
    pub(crate) denomination: u64,
    /// The wallet's own Platform address (bech32m) fixed at the start.
    pub(crate) fallback: String,
    /// The identity (base58) the hook named in the row.
    pub(crate) identity: Option<String>,
    /// When the row was last written (Unix seconds): a create it names was
    /// named by then.
    pub(crate) named_by: u64,
}

/// What one funding step of a Shielded-funded row ended with.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ShieldedOutcome {
    /// The named identity exists, proved (base58).
    Registered(String),
    /// The create executed and the identity it named (base58) is proved
    /// absent at or above that: Platform ran its fallback and refunded the
    /// payment, less a penalty, to the fallback address, whose record is
    /// written.
    Fallback(String),
    /// The notes a create of two or more notes selected read spent and the
    /// identity it named (base58) reads absent at or above that: they are
    /// gone, by this create's fallback or by another spend of the same
    /// notes, which no proof tells apart. Its proof is written, so the
    /// library's hold on them is acknowledged; no refund is claimed.
    Consumed(String),
    /// The identity it named (base58) is proved to hold other keys than the
    /// row's: another install of the seed spent the same notes first, for an
    /// identity at an index of its own. This create can never execute; its
    /// notes are gone, and its proof is written as for
    /// [`Self::Consumed`].
    Elsewhere(String),
    /// It may still execute and no evidence says it did: the row waits.
    Unknown,
    /// The named create never reached the journal, so it was never sent:
    /// the name is cleared and the row creates again.
    Cleared,
    /// Its artifact reads not executed: nothing was spent. The name is
    /// cleared; the row fails, retryable, so nothing loops.
    Unsent,
    /// A readiness check of F16 does not pass now; nothing was signed.
    NotReady(ShieldedCheck, Option<u64>),
    /// Refused before the hook named anything: nothing was sent.
    Refused(ShieldedError),
    /// The library reported a create the hook never accepted: impossible
    /// under the hook, and never retried.
    Unaccepted,
}

/// The wallet's Shielded-funded create the library is about to sign: what
/// the hook's accept checks the signed transition against, and the
/// identity it named.
#[derive(Debug, Clone)]
pub(crate) struct CreateIntent {
    draft: i64,
    owner: u64,
    index: u32,
    denomination: u64,
    fallback: PlatformAddress,
    /// The row's funding as the step read it: the hook replaces exactly it.
    funding: String,
    named: Option<[u8; 32]>,
}

impl CreateIntent {
    /// **Test only**: the intent of row `draft` held by `owner`.
    #[cfg(test)]
    pub(crate) fn new(
        (draft, owner): (i64, u64),
        denomination: u64,
        fallback: PlatformAddress,
        funding: String,
    ) -> Self {
        Self {
            draft,
            owner,
            index: 0,
            denomination,
            fallback,
            funding,
            named: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn named(&self) -> Option<[u8; 32]> {
        self.named
    }
}

/// The wallet's [`CreateIntent`], standing while this lives.
struct IntentSlot<'a> {
    session: &'a NetworkSession,
    wallet: WalletId,
}

impl<'a> IntentSlot<'a> {
    fn set(session: &'a NetworkSession, wallet: WalletId, intent: CreateIntent) -> Self {
        guard(&session.platform.registration_intents).insert(wallet, intent);
        Self { session, wallet }
    }

    fn named(&self) -> Option<[u8; 32]> {
        (guard(&self.session.platform.registration_intents).get(&self.wallet)).and_then(|i| i.named)
    }
}

impl Drop for IntentSlot<'_> {
    fn drop(&mut self) {
        guard(&self.session.platform.registration_intents).remove(&self.wallet);
    }
}

/// The hook's accept of a spend of `payload`'s wallet (C-funding F11): with
/// no create armed, anything but a create, which the engine did not start;
/// with one armed, only that create, and only once the identity its signed
/// transition makes is named in the row, durably, with the activity's
/// height then, its fallback marked published before
/// ([`dw_appdb::dp_registration_published`]). The identity it named. Any
/// failure refuses the spend, so nothing is sent.
pub(crate) async fn accept_create(
    session: &NetworkSession,
    payload: &ShieldedDispatchPayload,
) -> Result<Option<[u8; 32]>, String> {
    use dpp::serialization::PlatformDeserializableTrusted;
    use dpp::state_transition::StateTransition;
    use dpp::state_transition::state_transitions::shielded::identity_create_from_shielded_pool_transition::accessors::IdentityCreateFromShieldedPoolTransitionAccessorsV0;
    use dpp::state_transition::state_transitions::shielded::identity_create_from_shielded_pool_transition::derive_identity_id_from_actions;
    let wallet = WalletId(payload.wallet_id);
    let intent = guard(&session.platform.registration_intents)
        .get(&wallet)
        .cloned();
    let (identity, intent) = match (&payload.kind, intent) {
        (ShieldedDispatchKind::IdentityCreate { .. }, None) => {
            return Err("an identity create the engine did not start".into());
        }
        (_, None) => return Ok(None),
        (_, Some(intent)) if intent.named.is_some() => {
            return Err("the registration's create was accepted already".into());
        }
        (ShieldedDispatchKind::IdentityCreate { identity_id }, Some(intent)) => {
            (*identity_id, intent)
        }
        (_, Some(_)) => return Err("a registration's create is armed: only it is sent".into()),
    };
    let st = StateTransition::deserialize_from_bytes_trusted(&payload.st_bytes)
        .map_err(|e| format!("the create does not decode: {e}"))?;
    let StateTransition::IdentityCreateFromShieldedPool(create) = st else {
        return Err("the create's transition is not an identity create".into());
    };
    let id = create.identity_id();
    if create.denomination() != intent.denomination
        || *create.send_to_address_on_creation_failure() != intent.fallback
        || id.to_buffer() != identity
        || derive_identity_id_from_actions(create.actions()) != id
    {
        return Err("the create is not the one the engine accepted".into());
    }
    let Decoded::Known(Funding::Shielded {
        denomination,
        fallback,
        identity: None,
    }) = Funding::decode(&intent.funding)
    else {
        return Err("the registration's funding is not an unnamed Shielded one".into());
    };
    let activity_lock = super::platform_moves::wallet_lock(wallet);
    let _activity = activity_lock.lock().await;
    let scope = dw_appdb::local_scope(&wallet.to_string());
    let published = fallback.clone();
    (session.appdb_op(move |db| mark_published(db, &scope, &published)))
        .await
        .map_err(|e| format!("the registration's fallback was not marked published: {e}"))?;
    let name = b58(&id);
    let funding = Funding::Shielded {
        denomination,
        fallback,
        identity: Some(name.clone()),
    }
    .encode();
    let named_at = (super::platform_moves::activity_height(session, wallet).await)
        .map_err(|e| format!("the Platform activity's height could not be read: {e}"))?;
    let (w, expected, marker) = (
        wallet.to_string(),
        intent.funding.clone(),
        dw_appdb::dp_registration_named(&name),
    );
    let public_keys: Vec<_> = create
        .public_keys()
        .iter()
        .map(IdentityPublicKey::from)
        .collect();
    let (draft, owner, now) = (intent.draft, intent.owner, crate::events::unix_now());
    let marker_keys = create_keys_key(draft, &name);
    let saved_keys = registration_key_data(public_keys.iter())
        .map(|keys| {
            serde_json::to_string(&CreateKeys {
                index: intent.index,
                keys,
            })
        })
        .transpose()
        .map_err(|error| error.to_string())?;
    let named_at = named_at.to_string();
    let written = session
        .appdb_op(move |db| {
            let mut markers = vec![(marker.as_str(), named_at.as_str())];
            if let Some(keys) = saved_keys.as_deref() {
                markers.push((&marker_keys, keys));
            }
            db.set_registration_funding_durable(
                (&w, draft, owner),
                (&expected, &funding),
                &markers,
                now,
            )
        })
        .await;
    match written {
        Ok(true) => {}
        Ok(false) => return Err("the registration moved before its create was named".into()),
        Err(e) => return Err(format!("the registration's create was not named: {e}")),
    }
    if let Some(armed) = guard(&session.platform.registration_intents).get_mut(&wallet) {
        armed.named = Some(identity);
    }
    Ok(Some(identity))
}

/// Marks `fallback` published ([`dw_appdb::dp_registration_published`]),
/// durably, unless it is.
fn mark_published(db: &dw_appdb::AppDb, scope: &str, fallback: &str) -> dw_appdb::Result<()> {
    let key = dw_appdb::dp_registration_published(fallback);
    match db.setting(scope, &key)? {
        Some(_) => Ok(()),
        None => db.set_setting_durable(scope, &key, Some("1")),
    }
}

/// The fallback of the row of `funding` if a create may have published it: the
/// row names an identity, or this install did not give it (`given`, by
/// [`dw_appdb::dp_registration_fallback`]). A restored row brings no such
/// record, and its create may have gone out after the backup was made.
pub(super) fn may_be_published(funding: &str, given: impl Fn(&str) -> bool) -> Option<String> {
    match Funding::decode(funding) {
        Decoded::Known(Funding::Shielded {
            fallback, identity, ..
        }) if identity.is_some() || !given(&fallback) => Some(fallback),
        _ => None,
    }
}

/// Marks the fallback of the row of `funding` published if it may be, before
/// the row is deleted or changes it.
pub(super) fn keep_published(
    db: &dw_appdb::AppDb,
    wallet: &str,
    funding: &str,
) -> dw_appdb::Result<()> {
    let scope = dw_appdb::local_scope(wallet);
    let given = db.settings_with_prefix(&scope, dw_appdb::DP_REGISTRATION_FALLBACK_PREFIX)?;
    let given = |address: &str| {
        let key = dw_appdb::dp_registration_fallback(address);
        given.iter().any(|(k, _)| *k == key)
    };
    match may_be_published(funding, given) {
        Some(fallback) => mark_published(db, &scope, &fallback),
        None => Ok(()),
    }
}

/// Whether the fallback of an unnamed row was given by another install, whose
/// create may have published it, so this one's must name another. It is marked
/// published then.
pub(super) async fn given_elsewhere(
    session: &NetworkSession,
    wallet: WalletId,
    fallback: &str,
) -> Result<bool, PlatformError> {
    let (scope, address) = (
        dw_appdb::local_scope(&wallet.to_string()),
        fallback.to_owned(),
    );
    (session.appdb_op(move |db| {
        let given = db.setting(&scope, &dw_appdb::dp_registration_fallback(&address))?;
        if given.is_none() {
            mark_published(db, &scope, &address)?;
        }
        Ok(given.is_none())
    }))
    .await
    .map_err(PlatformError::from)
}

/// After the hook wrote the artifact of the create `st_hash` whose identity
/// [`accept_create`] named: records, durably, that the library may now send
/// it ([`dw_appdb::dp_registration_dispatched`]). A failure settles the
/// artifact `not_executed` and refuses the spend. Nothing to do for no
/// create.
pub(crate) async fn confirm_create(
    session: &NetworkSession,
    wallet: WalletId,
    named: Option<[u8; 32]>,
    st_hash: [u8; 32],
) -> Result<(), String> {
    let Some(identity) = named else {
        return Ok(());
    };
    let Err(e) = record_dispatch(session, wallet, identity).await else {
        return Ok(());
    };
    let settled = (session.leases)
        .settle_shielded_artifact(
            wallet,
            st_hash,
            ArtifactStatus::NotExecuted,
            Some(("not_executed", Some("refused"))),
            false,
        )
        .await;
    if let Err(e) = settled {
        tracing::warn!(wallet_id = %wallet, error = %e, "a refused create's artifact was not settled");
    }
    Err(format!(
        "the registration's create dispatch was not recorded: {e}"
    ))
}

/// Records, durably, that the create naming `identity` may leave
/// ([`dw_appdb::dp_registration_dispatched`]): by the hook's dispatch
/// ([`confirm_create`]) and again before a pass re-sends it, so a stop
/// between the artifact and the dispatch's record leaves no send without
/// it.
pub(crate) async fn record_dispatch(
    session: &NetworkSession,
    wallet: WalletId,
    identity: [u8; 32],
) -> Result<(), String> {
    let scope = dw_appdb::local_scope(&wallet.to_string());
    let key = dw_appdb::dp_registration_dispatched(&b58(&Identifier::new(identity)));
    #[cfg(test)]
    if guard(&session.platform.registration_faults).dispatch_record {
        return Err("injected".to_owned());
    }
    (session.appdb_op(move |db| db.set_setting_durable(&scope, &key, Some("1"))))
        .await
        .map_err(|e| e.to_string())
}

/// A proved read of a create's published nullifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NullifierRead {
    /// Every one is spent, at the read's height.
    Spent(u64),
    /// None is, at the read's height.
    Unspent(u64),
    /// Some are, at the read's height: another transition spent them, and a
    /// create that spends all of them can no longer execute.
    Partly(u64),
}

/// Whose keys the identity a create named holds, proved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IndexMatch {
    /// The registration keys at the row's index.
    Ours,
    /// Others: another install's create of the same notes made it.
    Other,
    /// Not proved either way: the identity was not read, or the vault could
    /// not derive the row's keys.
    Unproved,
}

/// The anchors Platform holds for the pool, proved, at the read's height and
/// block time (Unix seconds).
#[derive(Debug, Clone, Default)]
pub(crate) struct AnchorsRead {
    pub(crate) anchors: Vec<[u8; 32]>,
    pub(crate) height: u64,
    pub(crate) time: u64,
}

/// Platform's proved reads a Shielded-funded create is settled by.
pub(crate) trait CreateEvidence: Send + Sync {
    fn anchors(&self) -> impl Future<Output = Result<AnchorsRead, PlatformError>> + Send;
    /// Whether Platform holds the address (bech32m), and the read's height.
    fn address_exists(
        &self,
        address: &str,
    ) -> impl Future<Output = Result<(bool, u64), PlatformError>> + Send;
    /// Whether `nullifiers` are spent, by one proved read.
    fn nullifiers(
        &self,
        nullifiers: &[[u8; 32]],
    ) -> impl Future<Output = Result<NullifierRead, PlatformError>> + Send;
    /// Whether `anchor` is among the anchors Platform's pool still records,
    /// by a proved read, with its height. A pruned anchor never returns.
    fn anchor_recorded(
        &self,
        anchor: [u8; 32],
    ) -> impl Future<Output = Result<(bool, u64), PlatformError>> + Send;
    /// Whether identity `id` exists, by a proved read, with its height.
    fn identity(
        &self,
        id: Identifier,
    ) -> impl Future<Output = Result<(bool, u64), PlatformError>> + Send;

    fn identity_matches_index(
        &self,
        wallet: (&NetworkSession, WalletId),
        ask: &ShieldedAsk,
        identity: &str,
        lease: Option<&Lease>,
    ) -> impl Future<Output = Result<IndexMatch, PlatformError>> + Send;
}

struct CheckedEvidence<'a, N> {
    net: &'a N,
    trust: &'a TrustProvider,
}

async fn checked_read<T>(
    trust: &TrustProvider,
    read: impl Future<Output = Result<T, PlatformError>>,
) -> Result<T, PlatformError> {
    let (result, tally) = trust::scoped(read).await;
    if trust.strict_rule_5() == Rule5::Enforce && !tally.verified() {
        return Err(PlatformError::Unavailable);
    }
    result
}

impl<N: CreateEvidence> CreateEvidence for CheckedEvidence<'_, N> {
    async fn anchors(&self) -> Result<AnchorsRead, PlatformError> {
        checked_read(self.trust, self.net.anchors()).await
    }

    async fn address_exists(&self, address: &str) -> Result<(bool, u64), PlatformError> {
        checked_read(self.trust, self.net.address_exists(address)).await
    }

    async fn nullifiers(&self, nullifiers: &[[u8; 32]]) -> Result<NullifierRead, PlatformError> {
        checked_read(self.trust, self.net.nullifiers(nullifiers)).await
    }

    async fn anchor_recorded(&self, anchor: [u8; 32]) -> Result<(bool, u64), PlatformError> {
        checked_read(self.trust, self.net.anchor_recorded(anchor)).await
    }

    async fn identity(&self, id: Identifier) -> Result<(bool, u64), PlatformError> {
        checked_read(self.trust, self.net.identity(id)).await
    }

    async fn identity_matches_index(
        &self,
        wallet: (&NetworkSession, WalletId),
        ask: &ShieldedAsk,
        identity: &str,
        lease: Option<&Lease>,
    ) -> Result<IndexMatch, PlatformError> {
        match self
            .net
            .identity_matches_index(wallet, ask, identity, lease)
            .await
        {
            Ok(matches) => Ok(matches),
            Err(error @ PlatformError::Storage { .. }) => Err(error),
            Err(_) => Ok(IndexMatch::Unproved),
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct CreateKeys {
    index: u32,
    keys: Vec<[u8; 20]>,
}

fn create_keys_key(draft: i64, identity: &str) -> String {
    format!("dp_registration_create_keys/{draft}/{identity}")
}

fn registration_key_data<'a>(
    keys: impl IntoIterator<Item = &'a IdentityPublicKey>,
) -> Option<Vec<[u8; 20]>> {
    let keys: std::collections::BTreeMap<_, _> =
        keys.into_iter().map(|key| (key.id(), key)).collect();
    super::keys_policy::registration_specs()
        .into_iter()
        .map(|spec| {
            let key = keys.get(&spec.id)?;
            (key.key_type() == KeyType::ECDSA_SECP256K1
                && key.purpose() == spec.purpose
                && key.security_level() == spec.security_level
                && key.contract_bounds() == spec.contract_bounds.as_ref())
            .then(|| dpp::util::hash::ripemd160_sha256(key.data().as_slice()))
        })
        .collect()
}

/// Resolve the proved public keys against the signed create or the keys of
/// the wallet's discovered slot. The library can cache a winner at a losing
/// create's slot, so the local identity id alone is insufficient.
pub(super) async fn identity_matches_index(
    session: &NetworkSession,
    wallet: WalletId,
    sdk: &dash_sdk::Sdk,
    (draft, identity): (i64, &str),
    index: u32,
    lease: Option<&Lease>,
) -> Result<IndexMatch, PlatformError> {
    use dash_sdk::platform::Fetch;
    use dpp::identity::accessors::IdentityGettersV0;

    if !sdk.prove() {
        return Ok(IndexMatch::Unproved);
    }
    let id = parse_identity(identity)?;
    let (proved, _) = checked_read(&session.trust, async {
        Ok(Identity::fetch_with_metadata(sdk, id, None).await?)
    })
    .await?;
    let Some(proved) = proved else {
        return Ok(IndexMatch::Unproved);
    };
    let keys = registration_key_data(proved.public_keys().values());
    keys_match_index(session, wallet, (draft, identity), index, lease, keys).await
}

/// Whether `keys`, the registration keys of the identity a create named, are
/// the ones at `index`: `None` when it holds no such set, as one another app
/// registered may. The keys the create was signed with decide when this
/// install kept them, else those the vault derives.
pub(super) async fn keys_match_index(
    session: &NetworkSession,
    wallet: WalletId,
    (draft, identity): (i64, &str),
    index: u32,
    lease: Option<&Lease>,
    keys: Option<Vec<[u8; 20]>>,
) -> Result<IndexMatch, PlatformError> {
    let decided = |ours: bool| match ours {
        true => IndexMatch::Ours,
        false => IndexMatch::Other,
    };
    let Some(keys) = keys else {
        return Ok(IndexMatch::Other);
    };
    let scope = dw_appdb::local_scope(&wallet.to_string());
    let marker = create_keys_key(draft, identity);
    let marker = session
        .appdb_op(move |db| db.setting(&scope, &marker))
        .await?;
    if let Some(create) = marker
        .as_deref()
        .and_then(|text| serde_json::from_str::<CreateKeys>(text).ok())
        .filter(|create| create.index == index)
    {
        return Ok(decided(create.keys == keys));
    }

    if let Some(signer) = lease.and_then(|lease| lease.call_identity_signer(&[index]).ok()) {
        let specs = super::keys_policy::registration_specs();
        let owned = signer.derive_public_keys(index, &specs).await?;
        return Ok(match registration_key_data(owned.values()) {
            Some(owned) => decided(owned == keys),
            None => IndexMatch::Unproved,
        });
    }
    Ok(unattended_index_matches(session, wallet, index, keys)
        .await
        .map_or(IndexMatch::Unproved, decided))
}

/// Whether `keys` are the registration keys at `index`, by the key the vault
/// serves unattended; `None` when it serves none or a key does not derive.
pub(super) async fn unattended_index_matches(
    session: &NetworkSession,
    wallet: WalletId,
    index: u32,
    keys: Vec<[u8; 20]>,
) -> Option<bool> {
    use platform_wallet::wallet::identity::network::derive_identity_auth_key_hash_from_master;

    let specs = super::keys_policy::registration_specs();
    if specs.len() != keys.len() {
        return Some(false);
    }
    session
        .platform
        .key_work
        .run(session.vault.clone(), move |vault| {
            let scan = super::bringup::unattended_scan_key(vault, wallet)?;
            let Ok(master) = scan.master() else {
                return Ok(None);
            };
            Ok((specs.into_iter().zip(keys))
                .map(|(spec, proved)| {
                    derive_identity_auth_key_hash_from_master(
                        &master,
                        vault.network(),
                        index,
                        spec.id,
                    )
                    .ok()
                    .map(|derived| derived == proved)
                })
                .try_fold(true, |all, one| one.map(|one| all && one)))
        })
        .await
        .unwrap_or(None)
}

/// [`CreateEvidence`] from Platform through the SDK, proved.
pub(crate) struct SdkEvidence(pub(crate) Arc<dash_sdk::Sdk>);

impl CreateEvidence for SdkEvidence {
    async fn identity_matches_index(
        &self,
        (session, wallet): (&NetworkSession, WalletId),
        ask: &ShieldedAsk,
        identity: &str,
        lease: Option<&Lease>,
    ) -> Result<IndexMatch, PlatformError> {
        identity_matches_index(
            session,
            wallet,
            &self.0,
            (ask.draft, identity),
            ask.index,
            lease,
        )
        .await
    }

    async fn nullifiers(&self, nullifiers: &[[u8; 32]]) -> Result<NullifierRead, PlatformError> {
        use dash_sdk::platform::Fetch;
        use dash_sdk::query_types::{ShieldedNullifierStatuses, ShieldedNullifiersQuery};
        if !self.0.prove() {
            return Err(PlatformError::Unavailable);
        }
        if nullifiers.is_empty() {
            return Err(PlatformError::Internal {
                detail: "a create with no published nullifier".into(),
            });
        }
        let query = ShieldedNullifiersQuery(nullifiers.to_vec());
        let (statuses, at) =
            ShieldedNullifierStatuses::fetch_with_metadata(&self.0, query, None).await?;
        let spent: std::collections::HashSet<[u8; 32]> = (statuses.unwrap_or_default().0)
            .into_iter()
            .filter(|s| s.is_spent)
            .map(|s| s.nullifier)
            .collect();
        Ok(
            match nullifiers.iter().filter(|n| spent.contains(*n)).count() {
                0 => NullifierRead::Unspent(at.height),
                n if n == nullifiers.len() => NullifierRead::Spent(at.height),
                _ => NullifierRead::Partly(at.height),
            },
        )
    }

    async fn anchors(&self) -> Result<AnchorsRead, PlatformError> {
        use dash_sdk::platform::fetch_current_no_parameters::FetchCurrent;
        use dash_sdk::query_types::ShieldedAnchors;
        if !self.0.prove() {
            return Err(PlatformError::Unavailable);
        }
        let (ShieldedAnchors(anchors), at) =
            ShieldedAnchors::fetch_current_with_metadata(&self.0).await?;
        Ok(AnchorsRead {
            anchors,
            height: at.height,
            time: at.time_ms / 1000,
        })
    }

    async fn address_exists(&self, address: &str) -> Result<(bool, u64), PlatformError> {
        use dash_sdk::platform::FetchMany;
        use dash_sdk::query_types::AddressInfo;
        if !self.0.prove() {
            return Err(PlatformError::Unavailable);
        }
        let address =
            super::platform_moves::parse(address).ok_or_else(|| PlatformError::Internal {
                detail: "the registration's fallback address does not parse".into(),
            })?;
        let asked = std::collections::BTreeSet::from([address]);
        let (infos, at) = AddressInfo::fetch_many_with_metadata(&self.0, asked, None).await?;
        Ok((infos.into_iter().any(|(_, info)| info.is_some()), at.height))
    }

    async fn anchor_recorded(&self, anchor: [u8; 32]) -> Result<(bool, u64), PlatformError> {
        let read = self.anchors().await?;
        Ok((read.anchors.contains(&anchor), read.height))
    }

    async fn identity(&self, id: Identifier) -> Result<(bool, u64), PlatformError> {
        use dash_sdk::platform::Fetch;
        use dpp::identity::Identity;
        if !self.0.prove() {
            return Err(PlatformError::Unavailable);
        }
        let (identity, at) = Identity::fetch_with_metadata(&self.0, id, None).await?;
        Ok((identity.is_some(), at.height))
    }
}

/// A [`ShieldedError`] as the registration's error.
fn platform_error(e: ShieldedError) -> PlatformError {
    match e {
        ShieldedError::Platform(e) => e,
        _ => PlatformError::Unavailable,
    }
}

/// One funding step of `ask`'s row (C-funding F11, F12, F16), under the
/// wallet's shielded lock: a named row is settled by evidence alone; an
/// unnamed one checks readiness again, holds the passes and creates
/// through the hook, which names it. Signs only under `lease`.
pub(crate) async fn fund(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    (lib, net, version): (&impl ShieldedLib, &impl CreateEvidence, &PlatformVersion),
    ask: ShieldedAsk,
    lease: Option<&Lease>,
) -> Result<ShieldedOutcome, PlatformError> {
    let lock = pool::wallet_lock(session, wallet);
    let _spending = lock.lock().await;
    let net = &CheckedEvidence {
        net,
        trust: &session.trust,
    };
    if let Some(identity) = &ask.identity {
        // A restored row has no mark, and what settles it clears its name.
        let scope = dw_appdb::local_scope(&wallet.to_string());
        let published = ask.fallback.clone();
        (session.appdb_op(move |db| mark_published(db, &scope, &published))).await?;
        return evidence(session, wallet, (lib, net), &ask, identity, lease).await;
    }
    if !lib.feature_enabled(crate::ExperimentalFeature::ShieldedRegistration) {
        return Err(PlatformError::FeatureOff {
            feature: FEATURE.into(),
        });
    }
    let Some(lease) = lease else {
        return Err(PlatformError::SignerUnavailable);
    };
    pool::unhooked(lib).await.map_err(platform_error)?;
    // No pass runs from here until the call's outcome is read (`pool::arm`):
    // the notes and the rest clock read below are the ones the create
    // selects from.
    let hold = pool::hold_passes(session).await.map_err(platform_error)?;
    super::shielded_move::settle_for_spend(session, wallet, lib)
        .await
        .map_err(platform_error)?;
    let mut facts = ShieldedFacts {
        platform_enabled: session.platform.enabled(),
        ..ShieldedFacts::default()
    };
    pool::registration_facts(session, wallet, lib, &mut facts).await?;
    let set = (version.drive_abci.validation_and_processing.event_constants)
        .shielded_identity_create_denominations;
    let denomination = set.contains(&ask.denomination).then_some(ask.denomination);
    let readiness = shielded_readiness(version, &facts, denomination, crate::events::unix_now());
    if let Some(check) = readiness.checks.iter().find(|c| !c.ready) {
        let ready_at = readiness
            .ready_at
            .filter(|_| check.check == ShieldedCheck::Rested);
        return Ok(ShieldedOutcome::NotReady(check.check, ready_at));
    }
    let fallback =
        super::platform_moves::parse(&ask.fallback).ok_or_else(|| PlatformError::Internal {
            detail: "the registration's fallback address does not parse".into(),
        })?;
    let expected = Funding::Shielded {
        denomination: ask.denomination,
        fallback: ask.fallback.clone(),
        identity: None,
    }
    .encode();
    let permit = write_permit(lease, "identity_create", ask.denomination)?;
    let slot = IntentSlot::set(
        session,
        wallet,
        CreateIntent {
            draft: ask.draft,
            owner: ask.owner,
            index: ask.index,
            denomination: ask.denomination,
            fallback,
            funding: expected,
            named: None,
        },
    );
    let create = ShieldedCreate {
        index: ask.index,
        denomination: ask.denomination,
        fallback,
    };
    let sent = leased(lease, lib.identity_create(&permit, &create)).await;
    let named = slot.named();
    drop(slot);
    permit.finish(sent.is_ok());
    session
        .hub
        .pump
        .mark_platform(wallet, [PlatformChange::Shielded]);
    let Some(identity) = named else {
        return match sent {
            Err(SpendError::Lease(e)) => Err(e.into()),
            Err(SpendError::Library(e)) => Ok(ShieldedOutcome::Refused(pool::spend_error(*e))),
            Ok(()) => {
                tracing::error!(
                    draft = ask.draft,
                    "a Shielded-funded create returned unaccepted"
                );
                Ok(ShieldedOutcome::Unaccepted)
            }
        };
    };
    drop(hold);
    if sent.is_ok() {
        lib.sync_now().await;
    }
    let id = Identifier::new(identity);
    let name = b58(&id);
    if let Some((true, _)) = identity_read(session, wallet, net, (&name, id)).await
        && let Ok(artifacts) = session.leases.unarchived_shielded_artifacts(wallet).await
    {
        let artifact = create_artifact(&artifacts, &id);
        let outcome =
            present_identity((session, wallet), net, &ask, &name, Some(lease), artifact).await?;
        if outcome != ShieldedOutcome::Unknown {
            return Ok(outcome);
        }
    }
    // A create the hook named and then refused is not signed again at once.
    match evidence(session, wallet, (lib, net), &ask, &name, Some(lease)).await? {
        ShieldedOutcome::Cleared if sent.is_err() => Ok(ShieldedOutcome::Unsent),
        outcome => Ok(outcome),
    }
}

/// What the evidence proves of the create that named `identity` in `ask`'s
/// row (C-funding F12). Its artifact first, but one left from before the wallet
/// was restored here is none ([`left_behind`]): none means never sent, but
/// only while the row was named on this install and the hook never
/// recorded the dispatch (else the journal is lost or older); not executed
/// means nothing was spent. An executed or unresolved one (the library
/// resolves every failure after the dispatch `unresolved`), every published
/// nullifier proved spent, then the identity: present, registered; absent
/// at or above that height, Platform's fallback, its refund's record
/// written. An unresolved one none of whose nullifiers is spent may be
/// proved never to execute ([`never_executes`]); one proved executed is
/// settled so in the journal; the library keeps its notes until its own
/// scan reads them spent ([`pool::settle_outcomes`]). Anything else, a read
/// failure included, is unknown.
async fn evidence(
    session: &NetworkSession,
    wallet: WalletId,
    (lib, net): (&impl ShieldedLib, &impl CreateEvidence),
    ask: &ShieldedAsk,
    identity: &str,
    lease: Option<&Lease>,
) -> Result<ShieldedOutcome, PlatformError> {
    let id = parse_identity(identity)?;
    let Ok(artifacts) = session.leases.unarchived_shielded_artifacts(wallet).await else {
        return Ok(ShieldedOutcome::Unknown);
    };
    let scope = dw_appdb::local_scope(&wallet.to_string());
    let keys = (
        dw_appdb::dp_registration_named(identity),
        dw_appdb::dp_registration_dispatched(identity),
        [identity_present_key(identity), notes_spent_key(identity)],
    );
    let read = session
        .appdb_op(move |db| {
            let mut kept = false;
            for key in &keys.2 {
                kept |= db.setting(&scope, key)?.is_some();
            }
            Ok((
                (db.setting(&scope, &keys.0)?, db.setting(&scope, &keys.1)?),
                kept,
            ))
        })
        .await;
    let taken = matches!(read, Ok((_, true)));
    let markers = read.map(|(markers, _)| markers);
    let restored = matches!(markers, Ok((None, _)));
    let artifact = create_artifact(&artifacts, &id).filter(|a| !(restored && left_behind(a)));
    let Some(artifact) = artifact else {
        return match markers {
            // Not sent from here, but once its identity was read present or a
            // note spent, another install's create of the same notes may have
            // made the identity.
            Ok((Some(_), None)) if !taken => Ok(ShieldedOutcome::Cleared),
            // Named on another install (a restore), or sent by a journal
            // that is lost: only the identity says.
            Ok(_) => without_artifact(session, wallet, net, ask, (identity, id), lease).await,
            Err(_) => Ok(ShieldedOutcome::Unknown),
        };
    };
    let unsent = matches!(markers, Ok((Some(_), None)));
    let named_at = match markers {
        Ok((Some(at), _)) => at.parse().unwrap_or(0),
        _ => 0,
    };
    let outcome = by_artifact(
        session,
        wallet,
        (lib, net),
        ask,
        (identity, id),
        (artifact, named_at, unsent),
    )
    .await?;
    match outcome {
        ShieldedOutcome::Registered(_) => {
            present_identity((session, wallet), net, ask, identity, lease, Some(artifact)).await
        }
        ShieldedOutcome::Fallback(_) if !proved_executed(session, wallet, artifact).await => {
            Ok(ShieldedOutcome::Unknown)
        }
        outcome => Ok(outcome),
    }
}

/// Whether `artifact`, of a row this install did not name (a restored one), is
/// a create of two or more notes settled not executed: one from before the
/// wallet was removed, whose proof went with it, and not the only one its notes
/// may have had. It says nothing of the row, which is judged as one with no
/// artifact.
fn left_behind(artifact: &ShieldedArtifact) -> bool {
    artifact.status == ArtifactStatus::NotExecuted && unpadded(artifact)
}

/// The `local:` keys of the heights a pass first proved a note of the create
/// naming `identity` spent at ([`notes_read`]), and that identity present
/// ([`identity_read`]).
fn notes_spent_key(identity: &str) -> String {
    format!("dp_registration_notes_spent/{identity}")
}

fn identity_present_key(identity: &str) -> String {
    format!("dp_registration_identity_present/{identity}")
}

/// `read`, held against what an earlier pass proved of the same create, across
/// restarts. `lasting` gives the height at which it proves what stays so for
/// good: a verified one is kept durably under `key`, and a read that says
/// otherwise after it comes from a node behind. Such a read is no answer, nor
/// is one that fails or cannot be kept or compared.
async fn lasting_read<T>(
    session: &NetworkSession,
    wallet: WalletId,
    key: String,
    read: impl Future<Output = Result<T, PlatformError>>,
    lasting: impl FnOnce(&T) -> Option<u64>,
) -> Option<T> {
    let (read, tally) = trust::scoped(read).await;
    let read = read.ok()?;
    let at = lasting(&read);
    let keep = at.filter(|_| tally.verified()).map(|at| at.to_string());
    let scope = dw_appdb::local_scope(&wallet.to_string());
    let seen = session
        .appdb_op(move |db| {
            let seen = db.setting(&scope, &key)?.is_some();
            if !seen && let Some(at) = keep {
                db.set_setting_durable(&scope, &key, Some(&at))?;
            }
            Ok(seen)
        })
        .await;
    match seen {
        Ok(seen) => (at.is_some() || !seen).then_some(read),
        Err(error) => {
            tracing::warn!(%error, "a read of a Shielded-funded create was not kept");
            None
        }
    }
}

/// Whether the nullifiers of `artifact`, whose create named `identity`, are
/// spent ([`lasting_read`]).
async fn notes_read(
    session: &NetworkSession,
    wallet: WalletId,
    net: &impl CreateEvidence,
    (identity, artifact): (&str, &ShieldedArtifact),
) -> Option<NullifierRead> {
    let key = notes_spent_key(identity);
    let read = net.nullifiers(&artifact.published);
    lasting_read(session, wallet, key, read, |read| match *read {
        NullifierRead::Spent(at) | NullifierRead::Partly(at) => Some(at),
        NullifierRead::Unspent(_) => None,
    })
    .await
}

/// Whether `identity`, which a create named, exists ([`lasting_read`]).
async fn identity_read(
    session: &NetworkSession,
    wallet: WalletId,
    net: &impl CreateEvidence,
    (identity, id): (&str, Identifier),
) -> Option<(bool, u64)> {
    let key = identity_present_key(identity);
    lasting_read(session, wallet, key, net.identity(id), |&(present, at)| {
        present.then_some(at)
    })
    .await
}

/// The anchors Platform held when a create with no artifact here was first
/// looked at ([`without_artifact`]), each cut to its first bytes.
#[derive(serde::Serialize, serde::Deserialize)]
struct AnchorsSeen {
    /// [`ShieldedAsk::named_by`] of the create they were kept for: a retry
    /// with the same notes names the same identity again.
    named_by: u64,
    height: u64,
    anchors: std::collections::BTreeSet<String>,
}

fn anchors_seen_key(identity: &str) -> String {
    format!("dp_registration_anchors_seen/{identity}")
}

/// How far a block's time must be past the naming of a create, in seconds,
/// for its anchors to include the create's: another device may have named
/// it, by its own clock.
const NAMED_MARGIN: u64 = 60 * 60;

/// What the evidence proves of a create this install holds no artifact of: a
/// row restored from a backup, or a lost journal. Its identity present
/// settles it. Absent, it still ends: a create spends against an anchor
/// Platform holds when it is signed, and Platform prunes them. The anchors
/// held an hour after the row was named, which include the create's unless
/// it is pruned already, are kept from an SPV-verified read. Once a later
/// one shows none of them, the create can never execute any more, and its
/// identity absent at or above that read, no create of the same notes made it
/// either. It may have executed as Platform's fallback before: the row's own
/// fallback, never handed out, is then on Platform. The absence must also cover
/// the height an earlier pass read one of its notes spent at ([`notes_read`]).
async fn without_artifact(
    session: &NetworkSession,
    wallet: WalletId,
    net: &impl CreateEvidence,
    ask: &ShieldedAsk,
    (identity, id): (&str, Identifier),
    lease: Option<&Lease>,
) -> Result<ShieldedOutcome, PlatformError> {
    let (read, tally) = trust::scoped(net.anchors()).await;
    match identity_read(session, wallet, net, (identity, id)).await {
        Some((true, _)) => {
            return present_identity((session, wallet), net, ask, identity, lease, None).await;
        }
        Some((false, absent_at)) => {
            let Ok(now) = read else {
                return Ok(ShieldedOutcome::Unknown);
            };
            if !tally.verified() {
                return Ok(ShieldedOutcome::Unknown);
            }
            let scope = dw_appdb::local_scope(&wallet.to_string());
            let key = anchors_seen_key(identity);
            let held: std::collections::BTreeSet<String> =
                now.anchors.iter().map(|a| hex::encode(&a[..8])).collect();
            let (at, seen_key, spent_key) = (scope.clone(), key.clone(), notes_spent_key(identity));
            let (seen, spent) = (session.appdb_op(move |db| {
                Ok((db.setting(&at, &seen_key)?, db.setting(&at, &spent_key)?))
            }))
            .await?;
            // A journal lost since a pass read a note spent: an absence below
            // that says nothing of the create that may have spent it.
            if spent.is_some_and(|at| !at.parse().is_ok_and(|at: u64| absent_at >= at)) {
                return Ok(ShieldedOutcome::Unknown);
            }
            let seen = seen
                .and_then(|text| serde_json::from_str::<AnchorsSeen>(&text).ok())
                .filter(|seen| seen.named_by == ask.named_by);
            match seen {
                Some(seen) => {
                    let pruned = now.height > seen.height && seen.anchors.is_disjoint(&held);
                    if pruned && absent_at >= now.height {
                        return Ok(match net.address_exists(&ask.fallback).await {
                            Ok((true, _)) => ShieldedOutcome::Fallback(identity.to_owned()),
                            Ok((false, at)) if at >= now.height => ShieldedOutcome::Unsent,
                            _ => ShieldedOutcome::Unknown,
                        });
                    }
                }
                None if now.time >= ask.named_by.saturating_add(NAMED_MARGIN) => {
                    let seen = AnchorsSeen {
                        named_by: ask.named_by,
                        height: now.height,
                        anchors: held,
                    };
                    let text =
                        serde_json::to_string(&seen).map_err(|e| PlatformError::Internal {
                            detail: e.to_string(),
                        })?;
                    (session.appdb_op(move |db| db.set_setting_durable(&scope, &key, Some(&text))))
                        .await?;
                }
                None => {}
            }
        }
        None => {}
    }
    Ok(ShieldedOutcome::Unknown)
}

/// What the identity a create named, proved present, makes of the row: its
/// own once the identity holds the keys at the row's index, another
/// install's once it holds others. The latter only of a create with no
/// padding, whose id another spend of the same notes derives too, and which
/// is not itself proved executed. Either is reported once `artifact`'s proof
/// is written ([`settle_registered`]).
async fn present_identity(
    (session, wallet): (&NetworkSession, WalletId),
    net: &impl CreateEvidence,
    ask: &ShieldedAsk,
    identity: &str,
    lease: Option<&Lease>,
    artifact: Option<&ShieldedArtifact>,
) -> Result<ShieldedOutcome, PlatformError> {
    let outcome = match net
        .identity_matches_index((session, wallet), ask, identity, lease)
        .await?
    {
        IndexMatch::Ours => ShieldedOutcome::Registered(identity.to_owned()),
        IndexMatch::Other if artifact.is_none_or(|a| !attributed(a)) => {
            ShieldedOutcome::Elsewhere(identity.to_owned())
        }
        IndexMatch::Other | IndexMatch::Unproved => return Ok(ShieldedOutcome::Unknown),
    };
    let settled = match artifact {
        Some(artifact) => settle_registered(session, wallet, net, artifact).await,
        None => true,
    };
    Ok(match settled {
        true => outcome,
        false => ShieldedOutcome::Unknown,
    })
}

/// Whether `artifact`'s nullifiers read spent, or its settlement, are its own
/// create's: it published padding, which nothing else spends, or its exact
/// transition is proved executed.
fn attributed(artifact: &ShieldedArtifact) -> bool {
    !unpadded(artifact) || super::shielded_release::proves_execution(artifact)
}

/// Whether `artifact` published only its own notes' nullifiers: no padding.
fn unpadded(artifact: &ShieldedArtifact) -> bool {
    artifact.published.len() >= 2
        && (artifact.published.iter()).all(|n| artifact.selected.iter().any(|(s, _)| s == n))
}

/// The artifact of the create naming identity `id`. The same notes signed
/// again (a bundle of two or more, which has no padding) name the same
/// identity: one that may still execute answers before any that never did.
fn create_artifact<'a>(
    artifacts: &'a [ShieldedArtifact],
    id: &Identifier,
) -> Option<&'a ShieldedArtifact> {
    let ours = |a: &&ShieldedArtifact| {
        a.kind == Some(ArtifactKind::IdentityCreate) && a.identity_id == Some(id.to_buffer())
    };
    let held = |a: &&ShieldedArtifact| ours(a) && a.status != ArtifactStatus::NotExecuted;
    (artifacts.iter().find(held)).or_else(|| artifacts.iter().find(ours))
}

/// Matching keys prove which identity to adopt. Only padding or proof of
/// the exact transition lets that identity settle a local payment as executed.
/// A held create of two or more notes settles only once its notes read
/// spent and its consumed proof is written; until then the row waits.
async fn settle_registered(
    session: &NetworkSession,
    wallet: WalletId,
    net: &impl CreateEvidence,
    artifact: &ShieldedArtifact,
) -> bool {
    if attributed(artifact) {
        return proved_executed(session, wallet, artifact).await;
    }
    let unresolved = ArtifactStatus::Unresolved { unrecorded: false };
    let held = !artifact.acked
        && matches!(
            artifact.status,
            ArtifactStatus::Registered | ArtifactStatus::Unresolved { unrecorded: false }
        );
    let Some(hash) = artifact.st_hash.filter(|_| held) else {
        return true;
    };
    if !matches!(
        net.nullifiers(&artifact.published).await,
        Ok(NullifierRead::Spent(_))
    ) {
        return false;
    }
    if artifact.status == ArtifactStatus::Registered {
        let settled = (session.leases)
            .settle_shielded_artifact(wallet, hash, unresolved, None, false)
            .await;
        if !matches!(settled, Ok(ArtifactSettled::Settled)) {
            tracing::warn!(?settled, "a spent Shielded-funded create was not settled");
            return false;
        }
    }
    settle_proved(session, wallet, hash, unresolved, false).await
}

/// Records the proof that `artifact`'s create executed ([`settle_proved`])
/// while its outcome is not acknowledged: in flight, unresolved, or settled
/// executed with no proof (a success the library resolves unattributable),
/// so the library's hold on its notes is acknowledged once they read spent
/// whatever the library resolves. `true` when it is written or nothing is
/// left to prove (acknowledged, settled not executed, or no transition
/// hash); `false` when the write failed: the row then waits on evidence.
async fn proved_executed(
    session: &NetworkSession,
    wallet: WalletId,
    artifact: &ShieldedArtifact,
) -> bool {
    let unacked = !artifact.acked
        && matches!(
            artifact.status,
            ArtifactStatus::Registered
                | ArtifactStatus::Unresolved { unrecorded: false }
                | ArtifactStatus::Executed
        );
    match (unacked, artifact.st_hash) {
        (true, Some(st_hash)) => {
            settle_proved(session, wallet, st_hash, ArtifactStatus::Executed, false).await
        }
        _ => true,
    }
}

/// [`evidence`] from the create's artifact.
async fn by_artifact(
    session: &NetworkSession,
    wallet: WalletId,
    (lib, net): (&impl ShieldedLib, &impl CreateEvidence),
    ask: &ShieldedAsk,
    (identity, id): (&str, Identifier),
    (artifact, named_at, unsent): (&ShieldedArtifact, u64, bool),
) -> Result<ShieldedOutcome, PlatformError> {
    let present = async || match identity_read(session, wallet, net, (identity, id)).await {
        Some((true, _)) => ShieldedOutcome::Registered(identity.to_owned()),
        _ => ShieldedOutcome::Unknown,
    };
    let unresolved = match artifact.status {
        ArtifactStatus::NotExecuted if unpadded(artifact) => {
            return Ok(not_executed(
                session,
                wallet,
                (lib, net),
                (identity, id),
                artifact,
                unsent,
            )
            .await);
        }
        ArtifactStatus::NotExecuted => return Ok(ShieldedOutcome::Unsent),
        ArtifactStatus::Executed => false,
        ArtifactStatus::Unresolved { unrecorded: false } => true,
        _ => return Ok(present().await),
    };
    let executed_by = match notes_read(session, wallet, net, (identity, artifact)).await {
        // A bundle's padding is spent by this create alone. A bundle of two
        // or more notes has none: its nullifiers spent may be another
        // spend's of the same notes (another install of the seed), so they
        // prove nothing of this create; only its identity does.
        Some(NullifierRead::Spent(at)) if unresolved && unpadded(artifact) => {
            return Ok(consumed(session, wallet, net, (identity, id), (artifact, at)).await);
        }
        Some(NullifierRead::Spent(at)) => at,
        Some(NullifierRead::Unspent(_)) if unresolved => {
            return Ok(
                match identity_read(session, wallet, net, (identity, id)).await {
                    Some((true, _)) => ShieldedOutcome::Registered(identity.to_owned()),
                    Some((false, _)) => {
                        never_executes(session, wallet, (lib, net), (identity, artifact)).await
                    }
                    None => ShieldedOutcome::Unknown,
                },
            );
        }
        Some(NullifierRead::Partly(at)) if unresolved => {
            return Ok(
                match identity_read(session, wallet, net, (identity, id)).await {
                    Some((true, _)) => ShieldedOutcome::Registered(identity.to_owned()),
                    Some((false, absent)) if absent >= at => match artifact.st_hash {
                        Some(st_hash) => released(session, wallet, lib, st_hash, CONFLICTED).await,
                        None => ShieldedOutcome::Unknown,
                    },
                    _ => ShieldedOutcome::Unknown,
                },
            );
        }
        _ if unresolved => return Ok(present().await),
        _ => return Ok(ShieldedOutcome::Unknown),
    };
    match identity_read(session, wallet, net, (identity, id)).await {
        Some((true, _)) => Ok(ShieldedOutcome::Registered(identity.to_owned())),
        // Another spend of the same notes may have been the one that
        // executed: its refund, if any, is not at this row's fallback.
        Some((false, at)) if at >= executed_by && !attributed(artifact) => {
            Ok(ShieldedOutcome::Consumed(identity.to_owned()))
        }
        Some((false, at)) if at >= executed_by => {
            let Some(st_hash) = artifact.st_hash else {
                return Ok(ShieldedOutcome::Unknown);
            };
            super::platform_moves::arm_registration_refund(
                session,
                wallet,
                (artifact.activity, st_hash),
                (ask.draft, ask.fallback.clone(), ask.denomination),
                (named_at, executed_by),
            )
            .await?;
            Ok(ShieldedOutcome::Fallback(identity.to_owned()))
        }
        _ => Ok(ShieldedOutcome::Unknown),
    }
}

/// A create of two or more notes whose artifact reads not executed. Another
/// install spending the same notes makes the same identity, so its presence
/// is read first. Absent, the row may pay again once two things are proved:
///
/// - this create never executes: it never left the wallet (`unsent`: the
///   hook refused it before its dispatch was recorded), its terminal proof
///   is on file ([`never_leaves`]), or one of its notes reads spent, all of
///   which it needs;
/// - no other create of the same notes made the identity since the absence
///   read: a note that reads spent must do so at or below that read, and a
///   read of none spent counts only while nothing here saw one taken, an
///   earlier pass included ([`notes_read`]).
///
/// With no proof on file (an artifact an earlier build settled) and no note
/// spent, its anchor's prune decides as for an unresolved create
/// ([`never_executes`]).
async fn not_executed(
    session: &NetworkSession,
    wallet: WalletId,
    (lib, net): (&impl ShieldedLib, &impl CreateEvidence),
    (identity, id): (&str, Identifier),
    artifact: &ShieldedArtifact,
    unsent: bool,
) -> ShieldedOutcome {
    let absent_at = match identity_read(session, wallet, net, (identity, id)).await {
        Some((true, _)) => return ShieldedOutcome::Registered(identity.to_owned()),
        Some((false, at)) => at,
        None => return ShieldedOutcome::Unknown,
    };
    let Some(proof) = proof_on_file(session, wallet, artifact).await else {
        return ShieldedOutcome::Unknown;
    };
    let taken = proof == Some(CONFLICTED) || artifact.selected.iter().any(|&(_, spent)| spent);
    match notes_read(session, wallet, net, (identity, artifact)).await {
        Some(NullifierRead::Spent(at) | NullifierRead::Partly(at)) if at <= absent_at => {
            ShieldedOutcome::Unsent
        }
        Some(NullifierRead::Unspent(_)) if taken => ShieldedOutcome::Unknown,
        Some(NullifierRead::Unspent(_)) if unsent || never_leaves(artifact, proof) => {
            ShieldedOutcome::Unsent
        }
        Some(NullifierRead::Unspent(_)) => {
            never_executes(session, wallet, (lib, net), (identity, artifact)).await
        }
        _ => ShieldedOutcome::Unknown,
    }
}

/// The engine's proof of what `artifact`'s create did
/// ([`dw_appdb::dp_registration_proved`]), if any; `None` when it cannot be
/// read.
async fn proof_on_file(
    session: &NetworkSession,
    wallet: WalletId,
    artifact: &ShieldedArtifact,
) -> Option<Option<&'static str>> {
    let Some(st_hash) = artifact.st_hash else {
        return Some(None);
    };
    let scope = dw_appdb::local_scope(&wallet.to_string());
    let key = dw_appdb::dp_registration_proved(&hex::encode(st_hash));
    let proof = (session.appdb_op(move |db| db.setting(&scope, &key)).await).ok()?;
    Some(proof.and_then(|value| PROOFS.into_iter().find(|known| *known == value)))
}

/// Whether a proof on file says `artifact`'s create never executes: the
/// journal's own, of a send the hook refused or an anchor a covering scan
/// proved pruned, or the engine's `proof`.
fn never_leaves(artifact: &ShieldedArtifact, proof: Option<&str>) -> bool {
    let reason = (artifact.disposition.as_ref())
        .filter(|(kind, _)| kind == "not_executed")
        .and_then(|(_, reason)| reason.as_deref());
    matches!(reason, Some("refused" | "pruned"))
        || matches!(proof, Some(PRUNED | CONFLICTED | FAILED))
}

/// Records, durably, that the library failed the create `st_hash`: its row
/// reads failed only of a transition that can never execute (it was never
/// delivered, the hook refused it, its anchor was proved pruned, or another
/// transition took one of its notes). Written before the journal settles it
/// with no reason of its own ([`super::shielded_pool::settle_outcomes`]).
/// `taken`: the library's scan reads one of the notes it selected spent, so
/// another create of them may have made its identity.
pub(super) async fn record_failed(
    session: &NetworkSession,
    wallet: WalletId,
    st_hash: [u8; 32],
    taken: bool,
) -> bool {
    let proof = if taken { CONFLICTED } else { FAILED };
    write_proof(session, wallet, st_hash, proof).await
}

/// An unresolved create of two or more notes whose notes read spent at
/// `spent_at`: its identity present is [`ShieldedOutcome::Registered`];
/// read absent at or above `spent_at`, the notes are gone whoever spent
/// them, so its proof is written as consumed (its artifact stays
/// unresolved) and the library's hold is acknowledged once they read spent
/// ([`ShieldedOutcome::Consumed`]). Anything else waits.
async fn consumed(
    session: &NetworkSession,
    wallet: WalletId,
    net: &impl CreateEvidence,
    (identity, id): (&str, Identifier),
    (artifact, spent_at): (&ShieldedArtifact, u64),
) -> ShieldedOutcome {
    match identity_read(session, wallet, net, (identity, id)).await {
        Some((true, _)) => ShieldedOutcome::Registered(identity.to_owned()),
        Some((false, at)) if at >= spent_at => {
            let unresolved = ArtifactStatus::Unresolved { unrecorded: false };
            match artifact.st_hash {
                Some(st_hash)
                    if settle_proved(session, wallet, st_hash, unresolved, false).await =>
                {
                    ShieldedOutcome::Consumed(identity.to_owned())
                }
                _ => ShieldedOutcome::Unknown,
            }
        }
        _ => ShieldedOutcome::Unknown,
    }
}

pub(super) async fn show_released_creates(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &pool::PwShielded,
    rows: &mut [super::shielded::ShieldedActivity],
) {
    use super::shielded::{ShieldedActivityStatus, ShieldedRefusal};

    let failed: std::collections::HashSet<_> = rows
        .iter()
        .filter_map(|row| (row.status == ShieldedActivityStatus::Failed).then_some(row.id.as_str()))
        .collect();
    if failed.is_empty() {
        return;
    }
    let Ok(artifacts) = session.leases.shielded_artifacts(wallet).await else {
        return;
    };
    let creates: Vec<_> = artifacts
        .into_iter()
        .filter(|artifact| {
            artifact.kind == Some(ArtifactKind::IdentityCreate)
                && artifact.status == ArtifactStatus::NotExecuted
        })
        .filter_map(|artifact| {
            let activity = hex::encode(artifact.activity);
            failed.contains(activity.as_str()).then_some((
                activity,
                artifact.activity,
                artifact.st_hash?,
            ))
        })
        .collect();
    if creates.is_empty() {
        return;
    }
    let scope = dw_appdb::local_scope(&wallet.to_string());
    let released = session
        .appdb_op(move |db| {
            let mut released = std::collections::HashMap::new();
            for (id, activity, hash) in creates {
                let key = dw_appdb::dp_registration_proved(&hex::encode(hash));
                if db.setting(&scope, &key)?.as_deref() == Some(PRUNED) {
                    released.insert(id, activity);
                }
            }
            Ok(released)
        })
        .await;
    if let Ok(released) = released {
        for row in rows {
            if let Some(activity) = released.get(&row.id)
                && lib.activity_is_unheld(activity).await
            {
                row.refusal = Some(ShieldedRefusal::Released);
            }
        }
    }
}

pub(crate) async fn preserve_consumed_proofs(
    session: &NetworkSession,
    wallet: WalletId,
) -> Result<(), crate::EngineError> {
    let hashes: Vec<_> = session
        .leases
        .shielded_artifacts(wallet)
        .await
        .map_err(crate::EngineError::Storage)?
        .into_iter()
        .filter(|artifact| {
            artifact.kind == Some(ArtifactKind::IdentityCreate)
                && artifact.status == (ArtifactStatus::Unresolved { unrecorded: false })
        })
        .filter_map(|artifact| artifact.st_hash)
        .collect();
    if hashes.is_empty() {
        return Ok(());
    }
    let marked = session
        .leases
        .consumed_creates(wallet, hashes.clone())
        .await
        .map_err(crate::EngineError::Storage)?;
    let scope = dw_appdb::local_scope(&wallet.to_string());
    let legacy = session
        .appdb_op(move |db| {
            let mut legacy = Vec::new();
            for hash in hashes.into_iter().filter(|hash| !marked.contains(hash)) {
                let key = dw_appdb::dp_registration_proved(&hex::encode(hash));
                if db.setting(&scope, &key)?.as_deref() == Some(CONSUMED) {
                    legacy.push(hash);
                }
            }
            Ok(legacy)
        })
        .await?;
    for hash in legacy {
        if session.leases.mark_create_consumed(wallet, hash).await != Ok(true) {
            return Err(crate::EngineError::Storage(
                "could not preserve a consumed Shielded registration proof".into(),
            ));
        }
    }
    Ok(())
}

/// The engine's proof of what a create did, as the value of
/// [`dw_appdb::dp_registration_proved`]: it executed; its notes are spent
/// without proof of the exact transition (it stays unresolved); or it never
/// executes, as its anchor is pruned, another transition took one of its
/// notes, or the library failed it.
const EXECUTED: &str = "executed";
const CONSUMED: &str = "consumed";
const PRUNED: &str = "pruned";
const CONFLICTED: &str = "conflicted";
const FAILED: &str = "failed";
const PROOFS: [&str; 5] = [EXECUTED, CONSUMED, PRUNED, CONFLICTED, FAILED];

/// Writes the engine's proof that create `st_hash` settles as `status`
/// durably, then settles its artifact so in the journal (`acked` when its
/// notes may go at once). The proof is the marker: the journal's
/// disposition columns hold only the library's strings, empty until the
/// next read of its outcomes writes them back. A consumed proof is marked
/// in the journal too, before the settle: the removal of the wallet
/// deletes the proof before it archives the artifact, and the mark
/// outlives both. `false` when any write failed.
pub(crate) async fn settle_proved(
    session: &NetworkSession,
    wallet: WalletId,
    st_hash: [u8; 32],
    status: ArtifactStatus,
    acked: bool,
) -> bool {
    let value = match status {
        ArtifactStatus::Executed => EXECUTED,
        ArtifactStatus::Unresolved { unrecorded: false } => CONSUMED,
        _ => return false,
    };
    settle_with(session, wallet, st_hash, (status, value), acked).await
}

/// Writes `value` as the engine's proof of create `st_hash`, durably.
async fn write_proof(
    session: &NetworkSession,
    wallet: WalletId,
    st_hash: [u8; 32],
    value: &'static str,
) -> bool {
    let scope = dw_appdb::local_scope(&wallet.to_string());
    let key = dw_appdb::dp_registration_proved(&hex::encode(st_hash));
    #[cfg(test)]
    if guard(&session.platform.registration_faults).proof_write {
        tracing::warn!("a Shielded-funded create's proof was not written (injected)");
        return false;
    }
    let marked = session
        .appdb_op(move |db| db.set_setting_durable(&scope, &key, Some(value)))
        .await;
    if let Err(e) = &marked {
        tracing::warn!(error = %e, "a Shielded-funded create's proof was not written");
    }
    marked.is_ok()
}

/// [`settle_proved`] with the proof's `value` named.
async fn settle_with(
    session: &NetworkSession,
    wallet: WalletId,
    st_hash: [u8; 32],
    (status, value): (ArtifactStatus, &'static str),
    acked: bool,
) -> bool {
    if !write_proof(session, wallet, st_hash, value).await {
        return false;
    }
    if value == CONSUMED {
        let consumed = (session.leases).mark_create_consumed(wallet, st_hash).await;
        if consumed != Ok(true) {
            tracing::warn!(
                ?consumed,
                "a consumed Shielded-funded create was not marked"
            );
            return false;
        }
    }
    let settled = (session.leases)
        .settle_shielded_artifact(wallet, st_hash, status, None, acked)
        .await;
    if status == ArtifactStatus::Executed && matches!(&settled, Ok(ArtifactSettled::Settled)) {
        super::shielded_pool::clear_dispatch_activity(session, wallet, st_hash).await;
    }
    let written = matches!(settled, Ok(ArtifactSettled::Settled));
    if !written {
        tracing::warn!(?settled, "a Shielded-funded create's proof was not settled");
    }
    written
}

/// An unresolved create none of whose published nullifiers is spent and
/// whose identity is absent. Its anchor read still recorded at height q
/// raises the height kept for it; read absent at p above the highest such
/// q (a node behind q proves nothing), then a proved read at or above p of
/// none spent, means it never executed and never can: a pruned anchor never
/// returns, and a create that executed did so below p, spending them. Its
/// artifact is settled not executed and the library's hold on its notes
/// lifted ([`released`]); otherwise it may still execute.
async fn never_executes(
    session: &NetworkSession,
    wallet: WalletId,
    (lib, net): (&impl ShieldedLib, &impl CreateEvidence),
    (identity, artifact): (&str, &ShieldedArtifact),
) -> ShieldedOutcome {
    let (Some(anchor), Some(st_hash)) = (artifact.anchor, artifact.st_hash) else {
        return ShieldedOutcome::Unknown;
    };
    let (read, tally) = trust::scoped(net.anchor_recorded(anchor)).await;
    let Ok((recorded, read_at)) = read else {
        return ShieldedOutcome::Unknown;
    };
    if recorded {
        if tally.verified()
            && let Err(error) =
                super::shielded_release::record_presence(session, wallet, st_hash, read_at).await
        {
            tracing::warn!(%error, "the registration's anchor height was not stored");
        }
        return ShieldedOutcome::Unknown;
    }
    let seen = super::shielded_release::presence(session, wallet, st_hash).await;
    if !matches!(seen, Some(Some(seen)) if read_at > seen) {
        return ShieldedOutcome::Unknown;
    }
    match notes_read(session, wallet, net, (identity, artifact)).await {
        Some(NullifierRead::Unspent(at)) if at >= read_at => {}
        _ => return ShieldedOutcome::Unknown,
    }
    released(session, wallet, lib, st_hash, PRUNED).await
}

/// Settles the create not executed in the journal on `proof`, then asks the library to
/// acknowledge its outcome: unsent once the journal holds it, else unknown.
/// Upstream keeps no outcome to acknowledge ([`ShieldedLib::ack_spend`]):
/// its notes stay reserved until the library releases them itself.
async fn released(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    st_hash: [u8; 32],
    proof: &'static str,
) -> ShieldedOutcome {
    let status = (ArtifactStatus::NotExecuted, proof);
    if !settle_with(session, wallet, st_hash, status, true).await {
        return ShieldedOutcome::Unknown;
    }
    if let Err(e) = lib.ack_spend(st_hash).await {
        tracing::warn!(error = %e, "a Shielded-funded create's notes stay held until the next read");
    }
    ShieldedOutcome::Unsent
}

/// Test faults of the create's hook steps.
#[cfg(test)]
#[derive(Debug, Default)]
pub(crate) struct RegistrationFaults {
    /// The dispatch record after the artifact fails to write.
    pub(crate) dispatch_record: bool,
    /// The engine's proof of a create fails to write.
    pub(crate) proof_write: bool,
}
