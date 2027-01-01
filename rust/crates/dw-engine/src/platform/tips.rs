use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};

use dpp::identity::accessors::IdentityGettersV0;
use dpp::identity::identity_public_key::accessors::v0::IdentityPublicKeyGettersV0;
use dpp::identity::identity_public_key::methods::hash::IdentityPublicKeyHashMethodsV0;
use dpp::identity::{Identity, KeyType, Purpose, SecurityLevel};
use dpp::platform_value::Value;
use dpp::prelude::Identifier;
use platform_wallet::wallet::identity::DashPayProfile;
use platform_wallet::{
    PlatformWallet, ProfilePaymentAddressKind as Kind, profile_payment_address_from_string,
    profile_payment_address_to_string,
};
use serde::{Deserialize, Serialize};

use super::contacts_model::identifier;
use super::dashpay::DashPay;
use super::errors::{PlatformError, ProfileError, ShieldedError};
use super::profiles::{self, ProfileDocument, ProfileProperties, ProfileSchema};
use super::requests::{RequestNet, SdkRequests};
use super::shielded_pool as pool;
use super::{platform_moves, trust};
use crate::bounded_read::{bounded_unaborted, interactive, read_budget};
use crate::{NetworkSession, WalletId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TipKind {
    Core,
    Platform,
    Shielded,
}

impl TipKind {
    fn field(self) -> Kind {
        match self {
            Self::Core => Kind::Core,
            Self::Platform => Kind::Platform,
            Self::Shielded => Kind::Shielded,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TipAddresses {
    pub revision: String,
    pub core: Option<String>,
    pub platform: Option<String>,
    pub shielded: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TipChange {
    pub revision: String,
    pub kind: TipKind,
    pub address: Option<String>,
}

fn revision(current: Option<&ProfileDocument>) -> String {
    current
        .map(|doc| format!("{}:{}", hex::encode(doc.id.as_bytes()), doc.revision))
        .unwrap_or_default()
}

pub(super) fn addresses(
    current: Option<&ProfileDocument>,
    network: dashcore::Network,
) -> TipAddresses {
    let read = |kind: Kind| {
        let bytes = published(&current?.properties, kind)?;
        profile_payment_address_to_string(kind, bytes, network)
    };
    TipAddresses {
        revision: revision(current),
        core: read(Kind::Core),
        platform: read(Kind::Platform),
        shielded: read(Kind::Shielded),
    }
}

/// The address of `kind` a profile publishes, from whichever of the kind's
/// properties holds one.
pub(super) fn published(properties: &ProfileProperties, kind: Kind) -> Option<&[u8]> {
    (kind.property_names().iter())
        .filter_map(|name| properties.get(*name))
        .find_map(|value| value.as_bytes_slice().ok())
}

pub(super) const PAYMENT_FIELDS: [Kind; 3] = [Kind::Core, Kind::Platform, Kind::Shielded];

pub(super) fn supported(schema: Option<&ProfileSchema>) -> Result<(), PlatformError> {
    profiles::check_contract(schema)?;
    if !schema.is_some_and(|s| {
        PAYMENT_FIELDS
            .iter()
            .all(|k| k.property_names().iter().any(|name| s.contains_key(*name)))
    }) {
        return Err(ProfileError::UnsupportedContract.into());
    }
    Ok(())
}

pub(super) fn tip_key(
    session: &NetworkSession,
    wallet: WalletId,
    index: u32,
    me: &Identity,
) -> Result<[u8; 43], PlatformError> {
    let (hash, address) = session.vault.shielded_tip_address(&wallet.0, index)?;
    if !me.public_keys().values().any(|k| {
        k.key_type() == KeyType::ECDSA_SECP256K1
            && k.purpose() == Purpose::AUTHENTICATION
            && k.security_level() == SecurityLevel::MASTER
            && k.public_key_hash().ok() == Some(hash)
    }) {
        return Err(PlatformError::SeedMismatch);
    }
    Ok(address)
}

/// The addresses this session judged not a wallet's, so a moment in which the
/// wallet cannot tell (a new block being fetched) does not take one back.
#[derive(Default)]
pub(crate) struct NotOwn(Mutex<HashSet<(WalletId, String)>>);

impl NotOwn {
    /// `verdict`, or the one this session reached before when it is `None`.
    fn settle(&self, wallet: WalletId, address: &str, verdict: Option<bool>) -> Option<bool> {
        let mut judged = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let key = (wallet, address.to_owned());
        match verdict {
            Some(true) => {
                judged.remove(&key);
            }
            Some(false) => {
                judged.insert(key);
            }
            None => return judged.contains(&key).then_some(false),
        }
        verdict
    }

    pub(crate) fn clear_wallet(&self, wallet: WalletId) {
        let mut judged = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        judged.retain(|(w, _)| *w != wallet);
    }
}

/// Whether `address`, published for `kind`, belongs to the wallet; `None`
/// while the wallet cannot tell (locked, or its accounts not caught up with
/// the network). Every address the wallet's keys give counts, one another
/// device with the same recovery phrase handed out included.
async fn is_own(
    session: &Arc<NetworkSession>,
    wallet: &PlatformWallet,
    wallet_id: WalletId,
    kind: TipKind,
    address: &str,
) -> Result<Option<bool>, PlatformError> {
    match kind {
        TipKind::Core => Ok(session.owns_core_address(wallet_id, address).await?),
        TipKind::Platform => platform_moves::owns_platform_address(wallet, address)
            .await
            .map(Some),
        TipKind::Shielded => {
            let Ok(raw) =
                profile_payment_address_from_string(kind.field(), address, session.vault.network())
            else {
                return Ok(None);
            };
            let indices: Vec<u32> = {
                let info = crate::wallet_read::info_of(wallet).await?;
                (info
                    .identity_manager
                    .wallet_managed_identities(&wallet_id.0))
                .filter_map(|m| m.identity_index)
                .collect()
            };
            pool::owns_shielded_address(session, wallet_id, &indices, raw).await
        }
    }
}

/// The addresses of `published` that are not the wallet's.
async fn not_own(
    session: &Arc<NetworkSession>,
    wallet: &PlatformWallet,
    wallet_id: WalletId,
    published: TipAddresses,
) -> TipAddresses {
    let mut found = TipAddresses {
        revision: published.revision,
        core: None,
        platform: None,
        shielded: None,
    };
    for (kind, address, slot) in [
        (TipKind::Core, published.core, &mut found.core),
        (TipKind::Platform, published.platform, &mut found.platform),
        (TipKind::Shielded, published.shielded, &mut found.shielded),
    ] {
        if let Some(address) = address
            && {
                // One kind the wallet cannot check does not hide another.
                let verdict = is_own(session, wallet, wallet_id, kind, &address)
                    .await
                    .unwrap_or_else(|e| {
                        tracing::info!(?kind, "could not check a published address: {e}");
                        None
                    });
                let judged = &session.platform.not_own;
                judged.settle(wallet_id, &address, verdict) == Some(false)
            }
        {
            *slot = Some(address);
        }
    }
    found
}

impl TipAddresses {
    fn is_empty(&self) -> bool {
        self.core.is_none() && self.platform.is_none() && self.shielded.is_none()
    }

    /// What a profile the library caches publishes.
    fn cached(profile: Option<&DashPayProfile>, network: dashcore::Network) -> Self {
        let read = |kind: Kind, bytes: Option<&Vec<u8>>| {
            bytes.and_then(|b| profile_payment_address_to_string(kind, b, network))
        };
        Self {
            revision: String::new(),
            core: read(
                Kind::Core,
                profile.and_then(|p| p.core_payment_address.as_ref()),
            ),
            platform: read(
                Kind::Platform,
                profile.and_then(|p| p.platform_payment_address.as_ref()),
            ),
            shielded: read(
                Kind::Shielded,
                profile.and_then(|p| p.shielded_address.as_ref()),
            ),
        }
    }
}

/// The addresses the wallet's own `identity` publishes that are not this
/// wallet's: none unless a proved read of the profile shows them now, so a
/// profile the last sync left behind is never reported.
pub(super) async fn others(
    net: &impl RequestNet,
    session: &Arc<NetworkSession>,
    wallet: &PlatformWallet,
    wallet_id: WalletId,
    identity: Identifier,
) -> Result<TipAddresses, PlatformError> {
    let network = session.vault.network();
    let cached = {
        let info = crate::wallet_read::info_of(wallet).await?;
        let mine = (info.identity_manager.managed_identity(&identity))
            .filter(|m| m.wallet_id == Some(wallet_id.0) && m.identity_index.is_some());
        TipAddresses::cached(mine.and_then(|m| m.dashpay().profile.as_ref()), network)
    };
    let suspect = not_own(session, wallet, wallet_id, cached).await;
    if suspect.is_empty() {
        return Ok(suspect);
    }
    let (doc, scope) = trust::scoped(net.profile_document(identity)).await;
    let doc = doc?;
    if !scope.verified() {
        return Err(PlatformError::ProofInvalid);
    }
    let live = addresses(doc.as_ref(), network);
    Ok(not_own(session, wallet, wallet_id, live).await)
}

impl TipChange {
    /// Whether the change publishes one of the wallet's Platform addresses.
    pub(super) fn sets_platform(&self) -> bool {
        self.kind == TipKind::Platform && self.address.is_some()
    }

    /// Refuses an address that [`Self::reserve`] would refuse at this version
    /// of Platform, before the approval is used.
    pub(super) fn open(&self, session: &NetworkSession) -> Result<(), PlatformError> {
        match (self.kind, &self.address) {
            (TipKind::Platform, Some(_)) => platform_moves::tip_address_open(session),
            _ => Ok(()),
        }
    }

    pub(super) async fn reserve(
        &self,
        session: &NetworkSession,
        wallet: &PlatformWallet,
        wallet_id: WalletId,
    ) -> Result<(), PlatformError> {
        let Some(address) = self.address.as_deref() else {
            return Ok(());
        };
        let current = match self.kind {
            TipKind::Core => session.core_tip_address(wallet_id, Some(address)).await?,
            TipKind::Platform => {
                platform_moves::platform_tip_address(session, wallet, Some(address)).await?
            }
            TipKind::Shielded => return Ok(()),
        };
        if current != address {
            return Err(PlatformError::InvalidArgument {
                detail: "receive address changed".into(),
            });
        }
        Ok(())
    }

    pub(super) async fn apply(
        &self,
        session: &Arc<NetworkSession>,
        wallet: &PlatformWallet,
        wallet_id: WalletId,
        owner: (u32, &Identity),
        current: Option<&ProfileDocument>,
        mut properties: ProfileProperties,
    ) -> Result<ProfileProperties, PlatformError> {
        if self.revision != revision(current) {
            return Err(ProfileError::Conflict {
                current: current
                    .and_then(|doc| profiles::shown(&doc.properties))
                    .map(Box::new),
            }
            .into());
        }
        let field = self.kind.field();
        if let Some(address) = &self.address {
            let network = session.vault.network();
            let bytes =
                profile_payment_address_from_string(field, address, network).map_err(|_| {
                    PlatformError::InvalidArgument {
                        detail: "invalid tip address".into(),
                    }
                })?;
            if self.kind == TipKind::Shielded {
                pool::session_keyset_closed(session).map_err(|_| PlatformError::Unavailable)?;
                let expected = tip_key(session, wallet_id, owner.0, owner.1)?;
                let account = platform_wallet::shielded_identity_account_index(owner.0)?;
                if bytes != expected
                    || wallet.shielded_default_address(account).await != Some(expected)
                {
                    return Err(PlatformError::InvalidArgument {
                        detail: "receive address changed".into(),
                    });
                }
            }
            let name = field.property_name_of(&bytes);
            properties.retain(|key, _| !field.property_names().contains(&key.as_str()));
            properties.insert(name.into(), Value::Bytes(bytes));
        } else {
            properties.retain(|key, _| !field.property_names().contains(&key.as_str()));
        }
        Ok(properties)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TipBinding {
    pub identity: String,
    pub username: Option<String>,
}

impl TipBinding {
    pub(super) async fn resolve(
        &self,
        session: &NetworkSession,
        net: &SdkRequests,
    ) -> Result<TipAddresses, PlatformError> {
        let id = identifier(&self.identity).map_err(profiles::platform)?;
        if let Some(name) = &self.username {
            session.verify_tip_name(name, id).await?;
        }
        supported(net.profile_schema().await?.as_ref())?;
        let (doc, scope) = trust::scoped(net.profile_document(id)).await;
        let doc = doc?;
        if !scope.verified() {
            return Err(PlatformError::ProofInvalid);
        }
        Ok(addresses(doc.as_ref(), session.vault.network()))
    }
}

impl DashPay {
    /// Live profile payment addresses. When a name was selected, also prove it still belongs to this identity.
    pub async fn tip_addresses(
        &self,
        identity: String,
        username: Option<String>,
    ) -> Result<TipAddresses, PlatformError> {
        let read = self.on_wallet(move |session, manager, _| async move {
            TipBinding { identity, username }
                .resolve(&session, &SdkRequests(manager.sdk_arc()))
                .await
        });
        interactive(read_budget(&self.session), read).await
    }

    pub async fn update_tip_address(
        &self,
        identity: String,
        change: TipChange,
        grant: String,
    ) -> Result<(), PlatformError> {
        let id = self.wallet_id();
        self.on_wallet(move |session, manager, wallet| async move {
            let net = SdkRequests(manager.sdk_arc());
            profiles::update(&net, &session, &wallet, (id, &identity), change, grant).await
        })
        .await
    }

    /// The addresses the wallet's own `identity` publishes that are not this
    /// wallet's (tips.rs `others`); all `None` when every one is, or while the
    /// wallet cannot tell.
    pub async fn unowned_tip_addresses(
        &self,
        identity: String,
    ) -> Result<TipAddresses, PlatformError> {
        let wallet_id = self.wallet_id();
        let read = self.on_wallet(move |session, manager, wallet| async move {
            let id = identifier(&identity).map_err(profiles::platform)?;
            others(
                &SdkRequests(manager.sdk_arc()),
                &session,
                &wallet,
                wallet_id,
                id,
            )
            .await
        });
        interactive(read_budget(&self.session), read).await
    }

    /// Publishes several of the wallet's own addresses in one profile update.
    pub async fn replace_tip_addresses(
        &self,
        identity: String,
        changes: Vec<TipChange>,
        grant: String,
    ) -> Result<(), PlatformError> {
        if changes.is_empty() {
            return Err(PlatformError::InvalidArgument {
                detail: "no address to publish".into(),
            });
        }
        let id = self.wallet_id();
        self.on_wallet(move |session, manager, wallet| async move {
            let net = SdkRequests(manager.sdk_arc());
            profiles::update(&net, &session, &wallet, (id, &identity), changes, grant).await
        })
        .await
    }

    pub async fn preview_tip_address(
        &self,
        identity: String,
        kind: TipKind,
    ) -> Result<String, ShieldedError> {
        let id = self.wallet_id();
        match kind {
            TipKind::Shielded => {
                bounded_unaborted(
                    read_budget(&self.session),
                    pool::on_pool_keyset(&self.session, id, move |_, mut lib| async move {
                        lib.tip_address(&identity).await
                    }),
                )
                .await
            }
            TipKind::Core | TipKind::Platform => {
                self.on_wallet(move |session, _manager, wallet| async move {
                    if kind == TipKind::Core {
                        Ok(session
                            .core_tip_address(id, None)
                            .await
                            .map_err(PlatformError::from)?)
                    } else {
                        Ok(platform_moves::platform_tip_address(&session, &wallet, None).await?)
                    }
                })
                .await
            }
        }
    }
}
