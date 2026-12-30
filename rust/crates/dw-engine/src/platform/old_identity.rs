//! Moving a username off an identity the wallet does not hold, with one of
//! that identity's private keys: for a user who kept a raw key and lost the
//! wallet that owned the name.
//!
//! - The key is looked up on Platform by its hash, so the user never needs
//!   the old identity's id. A unique key is found first; an `ECDSA_HASH160`
//!   key, which several identities may share, after it.
//! - Only the DPNS name moves. The old identity signs and pays the fee; its
//!   balance, profile and contacts stay where they are.
//! - The recipient is always an identity of this wallet, so a name cannot be
//!   sent to a stranger from here, and the wallet must hold its seed, so the
//!   name can be managed where it arrives.
//! - The key is used for the call it arrives with and is never stored.

use std::future::Future;
use std::sync::Arc;

use async_trait::async_trait;
use dash_sdk::platform::documents::transitions::DocumentTransferTransitionBuilder;
use dash_sdk::platform::types::identity::{NonUniquePublicKeyHashQuery, PublicKeyHash};
use dash_sdk::platform::{DocumentQuery, Fetch};
use dashcore::ecdsa::EcdsaSecretKey;
use dashcore::hashes::hash160;
use dashcore::{Network, PrivateKey};
use dpp::ProtocolError;
use dpp::address_funds::AddressWitness;
use dpp::data_contract::DataContract;
use dpp::document::document_methods::DocumentMethodsV0;
use dpp::document::{Document, DocumentV0Getters};
use dpp::identity::accessors::IdentityGettersV0;
use dpp::identity::identity_public_key::accessors::v0::IdentityPublicKeyGettersV0;
use dpp::identity::identity_public_key::accessors::v1::IdentityPublicKeyGettersV1;
use dpp::identity::identity_public_key::contract_bounds::ContractBounds;
use dpp::identity::signer::Signer;
use dpp::identity::{Identity, IdentityPublicKey, KeyType, Purpose, SecurityLevel};
use dpp::platform_value::BinaryData;
use dpp::platform_value::string_encoding::Encoding;
use dpp::prelude::Identifier;
use dpp::state_transition::errors::InvalidIdentityPublicKeyTypeError;
use dpp::system_data_contracts::SystemDataContract;
use platform_wallet::wallet::identity::network::DpnsDomainState;
use platform_wallet::{PlatformWallet, PlatformWalletError};
use zeroize::Zeroizing;

use super::dashpay::{BearerSecret, DashPay};
use super::errors::{NameError, PlatformError};
use super::names::platform_wallet;
use super::registration_flow::parse_identity;
use crate::WalletId;
use crate::bounded_read::{abortable, bounded, read_budget, read_handles};
use crate::session::Manager;

const DOMAIN: &str = "domain";
/// Identities asked for one shared `ECDSA_HASH160` key.
const MAX_SHARED: usize = 16;

/// What a pasted private key can do for the username of its identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OldIdentityCheck {
    /// Neither a WIF nor 64 hex characters.
    NotAKey,
    /// A WIF of the other network.
    WrongNetwork,
    /// No identity on Platform has this key.
    NoIdentity,
    /// The key is of the identity the name would move to.
    SameIdentity,
    /// The identity's MASTER key: Platform takes no document signed with it.
    MasterKey { identity: String },
    /// A key that cannot sign for a username: another purpose or level,
    /// disabled, expired, or bound to another contract.
    KeyCannotSign { identity: String },
    /// The identity owns no username.
    NoUsernames { identity: String },
    /// `names` (labels as spelled, at least one) can move with this key.
    Ready {
        identity: String,
        names: Vec<String>,
    },
}

/// One private key, signing only as the identity key it is.
pub(super) struct RawKey {
    secret: Zeroizing<[u8; 32]>,
    public: [u8; 33],
    pub(super) hash: [u8; 20],
}

impl std::fmt::Debug for RawKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RawKey(..)")
    }
}

impl RawKey {
    /// The key of a WIF of `network`'s kind, or of 64 hex characters.
    pub(super) fn parse(text: &str, network: Network) -> Result<Self, OldIdentityCheck> {
        let text = text.trim();
        let secret = if text.len() == 64 {
            let mut bytes = Zeroizing::new([0u8; 32]);
            hex::decode_to_slice(text, &mut bytes[..]).map_err(|_| OldIdentityCheck::NotAKey)?;
            EcdsaSecretKey::from_bytes(&bytes).map_err(|_| OldIdentityCheck::NotAKey)?
        } else {
            let wif = PrivateKey::from_wif(text).map_err(|_| OldIdentityCheck::NotAKey)?;
            // A WIF's prefix tells mainnet from the test networks only.
            if (wif.network == Network::Mainnet) != (network == Network::Mainnet) {
                return Err(OldIdentityCheck::WrongNetwork);
            }
            wif.inner
        };
        // Identity keys are compressed whatever the WIF says.
        let bytes = secret.to_bytes();
        let public = PrivateKey::new(secret, network).public_key().to_bytes();
        let hash = hash160::Hash::hash(&public).to_byte_array();
        Ok(Self {
            secret: bytes,
            public: public.try_into().map_err(|_| OldIdentityCheck::NotAKey)?,
            hash,
        })
    }

    pub(super) fn is(&self, key: &IdentityPublicKey) -> bool {
        match key.key_type() {
            KeyType::ECDSA_SECP256K1 => key.data().as_slice() == self.public,
            KeyType::ECDSA_HASH160 => key.data().as_slice() == self.hash,
            _ => false,
        }
    }

    /// `identity`'s key this is, if Platform would take a username transfer
    /// signed with it at `now_ms`.
    fn signing_key<'a>(
        &self,
        identity: &'a Identity,
        now_ms: u64,
    ) -> Option<&'a IdentityPublicKey> {
        let levels = SecurityLevel::HIGH.document_signing_levels();
        (identity.public_keys().values()).find(|key| {
            self.is(key)
                && key.purpose() == Purpose::AUTHENTICATION
                && levels.contains(&key.security_level())
                && !key.is_disabled()
                && !key.is_expired_at(now_ms)
                && covers_usernames(key.contract_bounds())
        })
    }

    fn is_master(&self, identity: &Identity) -> bool {
        (identity.public_keys().values())
            .any(|key| self.is(key) && key.security_level() == SecurityLevel::MASTER)
    }
}

/// Whether `bounds` let a key sign for DPNS domains. A contract group's
/// members are not known here, so its key is not taken.
fn covers_usernames(bounds: Option<&ContractBounds>) -> bool {
    let dpns = SystemDataContract::DPNS.id();
    match bounds {
        None => true,
        Some(ContractBounds::SingleContract { id }) => *id == dpns,
        Some(ContractBounds::SingleContractDocumentType {
            id,
            document_type_name,
        }) => *id == dpns && document_type_name == DOMAIN,
        Some(ContractBounds::ContractGroup { .. }) => false,
    }
}

#[async_trait]
impl Signer<IdentityPublicKey> for RawKey {
    async fn sign(
        &self,
        key: &IdentityPublicKey,
        data: &[u8],
    ) -> Result<BinaryData, ProtocolError> {
        if !self.is(key) {
            return Err(ProtocolError::ExternalSignerError(format!(
                "key {} is not the key given",
                key.id()
            )));
        }
        let signature = dashcore::signer::sign(data, &self.secret[..])
            .map_err(|_| ProtocolError::ExternalSignerError("signing failed".into()))?;
        Ok(signature.to_vec().into())
    }

    async fn sign_create_witness(
        &self,
        key: &IdentityPublicKey,
        _data: &[u8],
    ) -> Result<AddressWitness, ProtocolError> {
        Err(ProtocolError::InvalidIdentityPublicKeyTypeError(
            InvalidIdentityPublicKeyTypeError::new(key.key_type()),
        ))
    }

    fn can_sign_with(&self, key: &IdentityPublicKey) -> bool {
        self.is(key)
    }
}

/// What the move asks of Platform: the SDK, or a test's script.
pub(super) trait OldIdentityNet: Send + Sync {
    /// The identities holding the key of `hash`, disabled keys included.
    fn holders(
        &self,
        hash: [u8; 20],
    ) -> impl Future<Output = Result<Vec<Identity>, PlatformError>> + Send;
    /// The names whose record points at `identity`.
    fn names(
        &self,
        identity: Identifier,
    ) -> impl Future<Output = Result<Vec<DpnsDomainState>, PlatformError>> + Send;
    /// The name's domain as Platform holds it now.
    fn domain(
        &self,
        name: &str,
    ) -> impl Future<Output = Result<Option<DpnsDomainState>, PlatformError>> + Send;
    /// Signs `document_id`'s transfer from one identity to the other with
    /// `key` and waits for the proof that it executed.
    fn transfer(
        &self,
        document_id: Identifier,
        from_to: (Identifier, Identifier),
        key: &IdentityPublicKey,
        signer: &RawKey,
    ) -> impl Future<Output = Result<(), PlatformError>> + Send;
}

pub(super) struct SdkNet {
    pub(super) sdk: Arc<dash_sdk::Sdk>,
    wallet: Arc<PlatformWallet>,
}

impl SdkNet {
    pub(super) async fn new(manager: &Manager, wallet: WalletId) -> Result<Self, PlatformError> {
        Ok(Self {
            sdk: manager.sdk_arc(),
            wallet: platform_wallet(manager, wallet).await?,
        })
    }
}

impl OldIdentityNet for SdkNet {
    async fn holders(&self, hash: [u8; 20]) -> Result<Vec<Identity>, PlatformError> {
        if let Some(identity) = Identity::fetch(&self.sdk, PublicKeyHash(hash)).await? {
            return Ok(vec![identity]);
        }
        let mut found: Vec<Identity> = Vec::new();
        while found.len() < MAX_SHARED {
            let query = NonUniquePublicKeyHashQuery {
                key_hash: hash,
                after: found.last().map(|i| i.id().to_buffer()),
            };
            match Identity::fetch(&self.sdk, query).await? {
                Some(identity) => found.push(identity),
                None => break,
            }
        }
        Ok(found)
    }

    async fn names(&self, identity: Identifier) -> Result<Vec<DpnsDomainState>, PlatformError> {
        let identities = self.wallet.identity();
        (identities
            .dpns_domain_states_for_identity(&identity, None)
            .await)
            .map_err(unread)
    }

    async fn domain(&self, name: &str) -> Result<Option<DpnsDomainState>, PlatformError> {
        (self.wallet.identity().dpns_name_state(name).await).map_err(unread)
    }

    async fn transfer(
        &self,
        document_id: Identifier,
        (owner, recipient): (Identifier, Identifier),
        key: &IdentityPublicKey,
        signer: &RawKey,
    ) -> Result<(), PlatformError> {
        let contract = DataContract::fetch(&self.sdk, SystemDataContract::DPNS.id())
            .await?
            .ok_or(PlatformError::Unavailable)?;
        let contract = Arc::new(contract);
        let query = DocumentQuery::new(Arc::clone(&contract), DOMAIN)
            .map_err(dash_sdk::Error::from)?
            .with_document_id(&document_id);
        let mut document = Document::fetch(&self.sdk, query)
            .await?
            .ok_or(PlatformError::Unavailable)?;
        if document.owner_id() != owner {
            return Err(PlatformError::InvalidArgument {
                detail: "the username changed hands".into(),
            });
        }
        document
            .increment_revision()
            .map_err(dash_sdk::Error::from)?;
        let builder = DocumentTransferTransitionBuilder::new(
            contract,
            DOMAIN.to_owned(),
            document,
            recipient,
        );
        let sent = self.sdk.document_transfer(builder, key, signer).await;
        if sent.is_err() {
            // A refused transition leaves the cached nonce ahead of Platform's.
            self.sdk.refresh_identity_nonce(&owner).await;
        }
        sent?;
        Ok(())
    }
}

/// The library reports a read of names that failed, for the network or
/// whatever else, as `InvalidIdentityData`: nothing the key is to blame for.
fn unread(e: PlatformWalletError) -> PlatformError {
    match e {
        PlatformWalletError::InvalidIdentityData(_) => PlatformError::Unavailable,
        e => e.into(),
    }
}

fn now_ms() -> u64 {
    (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH))
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// The identities of `holders` other than `recipient` whose key `key` is and
/// may sign for usernames, each with that key (at least one); or why none may.
fn signing_identities(
    key: &RawKey,
    holders: Vec<Identity>,
    recipient: Identifier,
    now_ms: u64,
) -> Result<Vec<(Identifier, IdentityPublicKey)>, OldIdentityCheck> {
    let (own, holders): (Vec<_>, Vec<_>) = holders.into_iter().partition(|i| i.id() == recipient);
    if holders.is_empty() && !own.is_empty() {
        return Err(OldIdentityCheck::SameIdentity);
    }
    let signing: Vec<_> = (holders.iter())
        .filter_map(|identity| Some((identity.id(), key.signing_key(identity, now_ms)?.clone())))
        .collect();
    if !signing.is_empty() {
        return Ok(signing);
    }
    let shown = |identity: &Identity| identity.id().to_string(Encoding::Base58);
    if let Some(identity) = holders.iter().find(|i| key.is_master(i)) {
        return Err(OldIdentityCheck::MasterKey {
            identity: shown(identity),
        });
    }
    Err(match holders.first() {
        Some(identity) => OldIdentityCheck::KeyCannotSign {
            identity: shown(identity),
        },
        None => OldIdentityCheck::NoIdentity,
    })
}

async fn check(
    net: &impl OldIdentityNet,
    network: Network,
    recipient: Identifier,
    key: &BearerSecret,
) -> Result<OldIdentityCheck, PlatformError> {
    let key = match RawKey::parse(key.expose(), network) {
        Ok(key) => key,
        Err(refused) => return Ok(refused),
    };
    let holders = net.holders(key.hash).await?;
    let signing = match signing_identities(&key, holders, recipient, now_ms()) {
        Ok(signing) => signing,
        Err(refused) => return Ok(refused),
    };
    let shown = |id: Identifier| id.to_string(Encoding::Base58);
    for (old, _) in &signing {
        let names: Vec<String> = (net.names(*old).await?.into_iter())
            // The move finds a name under `dash` only.
            .filter(|n| n.owner_id == *old && n.normalized_parent_domain_name == "dash")
            .map(|name| name.label)
            .collect();
        if !names.is_empty() {
            let identity = shown(*old);
            return Ok(OldIdentityCheck::Ready { identity, names });
        }
    }
    Ok(match signing.first() {
        Some((old, _)) => OldIdentityCheck::NoUsernames {
            identity: shown(*old),
        },
        None => OldIdentityCheck::NoIdentity,
    })
}

async fn transfer(
    net: &impl OldIdentityNet,
    network: Network,
    (from, recipient): (Identifier, Identifier),
    name: &str,
    key: &BearerSecret,
) -> Result<(), PlatformError> {
    let refused = |detail: &str| PlatformError::InvalidArgument {
        detail: detail.into(),
    };
    let key = RawKey::parse(key.expose(), network).map_err(|_| refused("not a usable key"))?;
    let domain = (net.domain(name).await?).ok_or_else(|| refused("no such username"))?;
    // A try whose answer was lost may have moved it already.
    if domain.owner_id == recipient {
        return Ok(());
    }
    // Another identity sharing the key may own it by now: not the one shown.
    if domain.owner_id != from {
        return Err(refused("the username changed hands"));
    }
    let holders = net.holders(key.hash).await?;
    let signing = signing_identities(&key, holders, recipient, now_ms())
        .map_err(|_| refused("the key cannot sign for a username"))?;
    let (_, public) = (signing.into_iter())
        .find(|(old, _)| *old == from)
        .ok_or_else(|| refused("the key is not of the identity that owns this username"))?;
    let ends = (from, recipient);
    let Err(failed) = net.transfer(domain.document_id, ends, &public, &key).await else {
        return Ok(());
    };
    // Platform's own record decides a failure that may have executed.
    match net.domain(name).await {
        Ok(Some(now)) if now.owner_id == recipient => Ok(()),
        // An `internal` failure is a refusal only once the owner is read.
        Err(_) if matches!(failed, PlatformError::Internal { .. }) => {
            Err(PlatformError::BroadcastUnknown {
                artifact: String::new(),
            })
        }
        _ => Err(failed),
    }
}

impl DashPay {
    /// Refuses a wallet without its seed: a name moved to its identity could
    /// not be managed from here.
    pub(super) fn holds_recipient_seed(&self) -> Result<(), PlatformError> {
        if self.session.vault.has_wallet_secret(&self.wallet_id.0) {
            Ok(())
        } else {
            Err(PlatformError::SignerUnavailable)
        }
    }

    /// What `key`, a private key (WIF or 64 hex) of an identity the wallet
    /// need not hold, can do for that identity's usernames, before they
    /// move to `identity`, one of this wallet's. Ends within `READ_BUDGET`
    /// (`platform.timeout`). `platform.signer_unavailable` for a wallet
    /// without its seed.
    pub async fn old_identity_check(
        &self,
        identity: String,
        key: BearerSecret,
    ) -> Result<OldIdentityCheck, NameError> {
        let recipient = parse_identity(&identity)?;
        self.holds_recipient_seed()?;
        let (cancel, start) = read_handles();
        let read = self.on_wallet(move |session, manager, wallet| {
            abortable(start, async move {
                super::withdrawal::own(&wallet, recipient).await?;
                let network = session.network.core_network();
                let net = SdkNet {
                    sdk: manager.sdk_arc(),
                    wallet,
                };
                Ok(check(&net, network, recipient, &key).await?)
            })
        });
        bounded(read_budget(&self.session), &cancel, read).await
    }

    /// Moves the username `name` to `identity`, one of this wallet's, from
    /// `from`, the identity `old_identity_check` named, which signs with `key`
    /// and pays the fee. `invalid_argument` when `from` no longer owns it.
    /// No grant: the wallet signs and spends nothing. A name `identity`
    /// already owns is a success, so an unknown outcome can be tried again.
    /// `platform.signer_unavailable` for a wallet without its seed.
    pub async fn old_identity_transfer(
        &self,
        identity: String,
        from: String,
        name: String,
        key: BearerSecret,
    ) -> Result<(), NameError> {
        self.session.refuse_platform_funds(self.wallet_id)?;
        let recipient = parse_identity(&identity)?;
        let from = parse_identity(&from)?;
        self.holds_recipient_seed()?;
        self.on_wallet(move |session, manager, wallet| async move {
            super::withdrawal::own(&wallet, recipient).await?;
            let network = session.network.core_network();
            let net = SdkNet {
                sdk: manager.sdk_arc(),
                wallet,
            };
            Ok(transfer(&net, network, (from, recipient), &name, &key).await?)
        })
        .await
    }
}

#[cfg(test)]
#[path = "old_identity_tests.rs"]
mod tests;
