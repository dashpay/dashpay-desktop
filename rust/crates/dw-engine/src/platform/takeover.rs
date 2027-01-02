//! Taking over an identity the wallet does not hold, with its MASTER key:
//! for a user whose username lives in another app.
//!
//! - One IdentityUpdate, signed by the old MASTER key, adds this wallet's
//!   six keys ([`keys_policy::takeover_specs`]) and disables every key the
//!   identity had. The identity keeps its id, usernames, balance, profile
//!   and tokens, and the wallet's recovery phrase restores it from then on.
//!   Its balance pays the fee.
//! - The new MASTER key is the one of slot 0, whatever id Platform gives it:
//!   that is the key a search for the phrase's identities asks for.
//! - The old key is used for the call it arrives with and is never stored.
//! - Contacts do not come along: their payment addresses were agreed with
//!   the old wallet's keys. The check says whether there are any.

use std::collections::BTreeMap;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use dash_sdk::dpp::state_transition::proof_result::StateTransitionProofResult;
use dash_sdk::drive::query::{WhereClause, WhereOperator};
use dash_sdk::platform::transition::broadcast::BroadcastStateTransition;
use dash_sdk::platform::{DocumentQuery, Fetch, FetchMany};
use dashcore::Network;
use dpp::ProtocolError;
use dpp::address_funds::AddressWitness;
use dpp::document::Document;
use dpp::identity::accessors::{IdentityGettersV0, IdentitySettersV0};
use dpp::identity::identity_public_key::accessors::v0::IdentityPublicKeyGettersV0;
use dpp::identity::identity_public_key::methods::hash::IdentityPublicKeyHashMethodsV0;
use dpp::identity::signer::Signer;
use dpp::identity::{Identity, IdentityPublicKey, KeyID, Purpose, SecurityLevel};
use dpp::platform_value::string_encoding::Encoding;
use dpp::platform_value::{BinaryData, platform_value};
use dpp::prelude::Identifier;
use dpp::state_transition::identity_update_transition::IdentityUpdateTransition;
use dpp::state_transition::identity_update_transition::methods::IdentityUpdateTransitionMethodsV0;

use super::dashpay::{BearerSecret, DashPay};
use super::errors::{PlatformError, RegistrationError};
use super::flows::FlowKind;
use super::identity_writes::identity_locks;
use super::keys_policy::{self, CONTACT_REQUEST};
use super::lease::{CallPermit, Lease};
use super::names::{NameAuthority, check_credit_cap};
use super::old_identity::{OldIdentityCheck, OldIdentityNet, RawKey, SdkNet};
use super::registration_flow::{PwLib, RegistrationLib, dashpay_contract, parse_identity};
use super::registration_ledger::Ledger;
use super::requests::{leased, write_permit};
use super::signers::VaultIdentitySigner;
use super::{credit_costs, registration_look};
use crate::bounded_read::{abortable, bounded, read_budget, read_handles};
use crate::{NetworkSession, WalletId};

/// Platform's `MAX_KEYS_TO_DISABLE` of one IdentityUpdate.
pub(super) const MAX_DISABLED: usize = 10;
/// How often the wallet looks for the identity it took over: a node may be a
/// block behind the one that confirmed the update.
const ADOPT_TRIES: u32 = 4;
const ADOPT_PAUSE: Duration = Duration::from_secs(2);

/// What a pasted private key can do to bring its identity into this wallet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TakeoverCheck {
    /// Neither a WIF nor 64 hex characters.
    NotAKey,
    /// A WIF of the other network.
    WrongNetwork,
    /// No identity on Platform has this key.
    NoIdentity,
    /// The identity is one of this wallet's already.
    AlreadyHere { identity: String },
    /// The identity was this wallet's until its keys were replaced, by a
    /// takeover elsewhere. The wallet still knows it by its first keys, which
    /// Platform does not take again, so it cannot come back.
    LeftWallet { identity: String },
    /// A key of the identity, but not its MASTER key.
    NotMaster { identity: String },
    /// The identity's MASTER key once, disabled since.
    KeyOff { identity: String },
    /// More enabled keys than one update can disable.
    TooManyKeys { identity: String },
    Ready {
        identity: String,
        /// The labels it owns, as spelled; may be empty.
        names: Vec<String>,
        /// Credits.
        balance: u64,
        /// The most the update costs, in credits, from that balance.
        max_fee: u64,
        /// It sent contact requests, which the old wallet's keys belong to.
        has_contacts: bool,
    },
}

/// The key changes of one takeover.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Plan {
    /// The old MASTER key, which signs.
    master: KeyID,
    /// Every enabled key, `master` included.
    disable: Vec<KeyID>,
    /// The id of the first key added.
    first: KeyID,
}

/// Why `key` cannot take `identity` over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unfit {
    NotMaster,
    KeyOff,
    TooManyKeys,
}

fn plan(identity: &Identity, key: &RawKey) -> Result<Plan, Unfit> {
    let keys = identity.public_keys();
    let mut masters = (keys.values()).filter(|k| {
        key.is(k)
            && k.purpose() == Purpose::AUTHENTICATION
            && k.security_level() == SecurityLevel::MASTER
    });
    let master = match masters.clone().find(|k| !k.is_disabled()) {
        Some(master) => master.id(),
        None if masters.next().is_some() => return Err(Unfit::KeyOff),
        None => return Err(Unfit::NotMaster),
    };
    let disable: Vec<KeyID> = (keys.values())
        .filter(|k| !k.is_disabled())
        .map(|k| k.id())
        .collect();
    if disable.len() > MAX_DISABLED {
        return Err(Unfit::TooManyKeys);
    }
    let first = (keys.keys().max()).map_or(0, |last| last.saturating_add(1));
    Ok(Plan {
        master,
        disable,
        first,
    })
}

/// The update's signer: the old MASTER key for the transition, the wallet's
/// for each added key's proof of possession.
struct TakeoverSigner<'a, S> {
    old: &'a RawKey,
    new: &'a S,
}

impl<S> std::fmt::Debug for TakeoverSigner<'_, S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TakeoverSigner(..)")
    }
}

#[async_trait]
impl<S: Signer<IdentityPublicKey>> Signer<IdentityPublicKey> for TakeoverSigner<'_, S> {
    async fn sign(
        &self,
        key: &IdentityPublicKey,
        data: &[u8],
    ) -> Result<BinaryData, ProtocolError> {
        if self.old.is(key) {
            self.old.sign(key, data).await
        } else {
            self.new.sign(key, data).await
        }
    }

    async fn sign_create_witness(
        &self,
        key: &IdentityPublicKey,
        data: &[u8],
    ) -> Result<AddressWitness, ProtocolError> {
        self.old.sign_create_witness(key, data).await
    }

    fn can_sign_with(&self, key: &IdentityPublicKey) -> bool {
        self.old.is(key) || self.new.can_sign_with(key)
    }
}

/// What a takeover asks of Platform besides [`OldIdentityNet`].
trait TakeoverNet: OldIdentityNet {
    fn identity(
        &self,
        id: Identifier,
    ) -> impl Future<Output = Result<Option<Identity>, PlatformError>> + Send;
    fn has_contacts(
        &self,
        id: Identifier,
    ) -> impl Future<Output = Result<bool, PlatformError>> + Send;
    /// The most the update costs, in credits.
    fn max_fee(&self) -> u64;
    /// Signs `identity`'s update, adding `keys`, and waits for the proof
    /// that it executed.
    fn update<S: Signer<IdentityPublicKey>>(
        &self,
        identity: &Identity,
        plan: &Plan,
        keys: Vec<IdentityPublicKey>,
        signer: &TakeoverSigner<'_, S>,
    ) -> impl Future<Output = Result<(), PlatformError>> + Send;
}

impl TakeoverNet for SdkNet {
    async fn identity(&self, id: Identifier) -> Result<Option<Identity>, PlatformError> {
        Ok(Identity::fetch(&self.sdk, id).await?)
    }

    async fn has_contacts(&self, id: Identifier) -> Result<bool, PlatformError> {
        let query = DocumentQuery::new(dashpay_contract()?, CONTACT_REQUEST)
            .map_err(dash_sdk::Error::from)?
            .with_where(WhereClause {
                field: "$ownerId".into(),
                operator: WhereOperator::Equal,
                value: platform_value!(id),
            })
            .with_limit(1);
        let sent = Document::fetch_many(&self.sdk, query).await?;
        Ok(sent.into_values().flatten().next().is_some())
    }

    fn max_fee(&self) -> u64 {
        credit_costs::takeover_metered_bound(self.sdk.version())
    }

    async fn update<S: Signer<IdentityPublicKey>>(
        &self,
        identity: &Identity,
        plan: &Plan,
        keys: Vec<IdentityPublicKey>,
        signer: &TakeoverSigner<'_, S>,
    ) -> Result<(), PlatformError> {
        let id = identity.id();
        let mut updated = identity.clone();
        updated.set_revision(identity.revision().saturating_add(1));
        let nonce = self.sdk.get_identity_nonce(id, true, None).await?;
        let sent = async {
            IdentityUpdateTransition::try_from_identity_with_signer(
                &updated,
                &plan.master,
                keys,
                plan.disable.clone(),
                nonce,
                0,
                signer,
                self.sdk.version(),
                None,
            )
            .await
            // Not the signer's words: they may name the key.
            .map_err(|_| PlatformError::Internal {
                detail: "the identity update could not be signed".into(),
            })?
            .broadcast_and_wait::<StateTransitionProofResult>(&self.sdk, None)
            .await?;
            Ok(())
        }
        .await;
        if sent.is_err() {
            // A refused transition leaves the cached nonce ahead of Platform's.
            self.sdk.refresh_identity_nonce(&id).await;
        }
        sent
    }
}

/// The wallet's side of a takeover: the session, or a test's script.
trait TakeoverWallet: Send + Sync {
    type Signer: Signer<IdentityPublicKey>;
    /// The HASH160 of the wallet's own MASTER key for `id`, when `id` is one
    /// of its identities.
    fn master_of(
        &self,
        id: Identifier,
    ) -> impl Future<Output = Result<Option<[u8; 20]>, PlatformError>> + Send;
    /// Searches Platform for the phrase's identities and stores those found.
    fn search(&self) -> impl Future<Output = Result<(), PlatformError>> + Send;
    /// The wallet's keys for the next free identity slot, the first with id
    /// `first`, and what signs with them.
    fn keys(
        &self,
        first: KeyID,
    ) -> impl Future<Output = Result<(Vec<IdentityPublicKey>, Self::Signer), PlatformError>> + Send;
    /// Runs the call that signs and sends.
    fn send<F: Future<Output = Result<(), PlatformError>> + Send>(
        &self,
        call: F,
    ) -> impl Future<Output = Result<(), PlatformError>> + Send;
}

fn shown(id: Identifier) -> String {
    id.to_string(Encoding::Base58)
}

/// Whether `identity`'s enabled MASTER key is the one of `hash`.
fn has_master(identity: &Identity, hash: [u8; 20]) -> bool {
    (identity.public_keys().values()).any(|k| {
        k.security_level() == SecurityLevel::MASTER
            && !k.is_disabled()
            && k.public_key_hash().ok() == Some(hash)
    })
}

/// What `identity` is to a wallet that holds it; `None` when it is none of its.
async fn held(
    identity: &Identity,
    wallet: &impl TakeoverWallet,
) -> Result<Option<TakeoverCheck>, PlatformError> {
    let master = wallet.master_of(identity.id()).await?;
    let id = shown(identity.id());
    Ok(master.map(|master| match has_master(identity, master) {
        true => TakeoverCheck::AlreadyHere { identity: id },
        false => TakeoverCheck::LeftWallet { identity: id },
    }))
}

async fn check(
    net: &impl TakeoverNet,
    wallet: &impl TakeoverWallet,
    network: Network,
    key: &BearerSecret,
) -> Result<TakeoverCheck, PlatformError> {
    let key = match RawKey::parse(key.expose(), network) {
        Ok(key) => key,
        Err(OldIdentityCheck::WrongNetwork) => return Ok(TakeoverCheck::WrongNetwork),
        Err(_) => return Ok(TakeoverCheck::NotAKey),
    };
    let holders = net.holders(key.hash).await?;
    let mut ours: Option<TakeoverCheck> = None;
    let mut ready: Option<TakeoverCheck> = None;
    let mut unfit: Option<(&Identity, Unfit)> = None;
    for holder in &holders {
        let id = holder.id();
        if let Some(held) = held(holder, wallet).await? {
            ours.get_or_insert(held);
            continue;
        }
        if let Err(why) = plan(holder, &key) {
            // Says most: a key that was the MASTER key, or is but cannot do it.
            if unfit.is_none_or(|(_, w)| w == Unfit::NotMaster) {
                unfit = Some((holder, why));
            }
            continue;
        }
        let names: Vec<String> = (net.names(id).await?.into_iter())
            .filter(|n| n.owner_id == id && n.normalized_parent_domain_name == "dash")
            .map(|n| n.label)
            .collect();
        // Several identities may share a hash key: the one with a name.
        if ready.is_some() && names.is_empty() {
            continue;
        }
        let named = !names.is_empty();
        ready = Some(TakeoverCheck::Ready {
            identity: shown(id),
            names,
            balance: holder.balance(),
            max_fee: net.max_fee(),
            has_contacts: net.has_contacts(id).await?,
        });
        if named {
            break;
        }
    }
    if let Some(known) = ready.or(ours) {
        return Ok(known);
    }
    let Some((holder, why)) = unfit else {
        return Ok(TakeoverCheck::NoIdentity);
    };
    let identity = shown(holder.id());
    Ok(match why {
        // An earlier try may have landed without the wallet hearing of it.
        Unfit::KeyOff => {
            wallet.search().await?;
            (held(holder, wallet).await?).unwrap_or(TakeoverCheck::KeyOff { identity })
        }
        Unfit::NotMaster => TakeoverCheck::NotMaster { identity },
        Unfit::TooManyKeys => TakeoverCheck::TooManyKeys { identity },
    })
}

/// Whether `identity` has the added keys `keys`, all enabled.
fn has_keys(identity: &Identity, keys: &[IdentityPublicKey]) -> bool {
    keys.iter().all(|k| {
        (identity.public_keys().get(&k.id()))
            .is_some_and(|there| there.data() == k.data() && !there.is_disabled())
    })
}

fn unknown() -> PlatformError {
    PlatformError::BroadcastUnknown {
        artifact: String::new(),
    }
}

async fn take_over(
    net: &impl TakeoverNet,
    wallet: &impl TakeoverWallet,
    network: Network,
    from: Identifier,
    key: &BearerSecret,
) -> Result<(), PlatformError> {
    let refused = |detail: &str| PlatformError::InvalidArgument {
        detail: detail.into(),
    };
    let key = RawKey::parse(key.expose(), network).map_err(|_| refused("not a usable key"))?;
    // Finds an earlier try that landed, and any identity of the phrase that
    // the next free slot must not collide with.
    wallet.search().await?;
    let identity = (net.holders(key.hash).await?.into_iter())
        .find(|i| i.id() == from)
        .ok_or_else(|| refused("the key is not of the identity shown"))?;
    if let Some(master) = wallet.master_of(from).await? {
        return match has_master(&identity, master) {
            true => Ok(()),
            false => Err(refused("the identity left this wallet")),
        };
    }
    let plan = plan(&identity, &key).map_err(|_| refused("the key cannot change the identity"))?;
    let (keys, new) = wallet.keys(plan.first).await?;
    let signer = TakeoverSigner {
        old: &key,
        new: &new,
    };
    let sent = wallet
        .send(net.update(&identity, &plan, keys.clone(), &signer))
        .await;
    if let Err(failed) = sent {
        // Platform's own record decides a failure that may have executed.
        match net.identity(from).await {
            Ok(Some(now)) if has_keys(&now, &keys) => {}
            // An `internal` failure is a refusal only once the keys are read.
            Err(_) if matches!(failed, PlatformError::Internal { .. }) => return Err(unknown()),
            _ => return Err(failed),
        }
    }
    for tried in 1..=ADOPT_TRIES {
        let searched = wallet.search().await;
        // It landed: a wallet that locked meanwhile has it all the same.
        if matches!(wallet.master_of(from).await, Ok(Some(_))) {
            return Ok(());
        }
        if let Err(e) = searched {
            tracing::info!("looking for the identity taken over: {e}");
        }
        if tried < ADOPT_TRIES {
            tokio::time::sleep(ADOPT_PAUSE).await;
        }
    }
    // It landed, and the next search finds it: trying again sends nothing.
    Err(unknown())
}

/// Whether a restore, whose search ends after
/// [`registration_look::NEAR_GAP`] empty indexes, finds an identity at
/// `index` besides those at `held`: it gets from each to the next.
fn restorable(index: u32, held: impl Iterator<Item = u32>) -> bool {
    let mut at: Vec<u32> = held.filter(|held| *held < index).collect();
    at.push(index);
    at.sort_unstable();
    let mut searched = 0u32;
    at.into_iter().all(|at| {
        let near = at.saturating_sub(searched) < registration_look::NEAR_GAP;
        searched = at.saturating_add(1);
        near
    })
}

/// Whether a restore finds one of the identities at `indexes`.
pub(crate) fn any_restorable(indexes: impl Iterator<Item = u32>) -> bool {
    indexes
        .min()
        .is_some_and(|first| restorable(first, std::iter::empty()))
}

/// Before an update is sent: a search that found the phrase unused is out of
/// date from here on, also for the next start, as the app may end before the
/// wallet has the identity.
pub(super) async fn search_again(
    session: &NetworkSession,
    wallet: WalletId,
) -> Result<(), PlatformError> {
    session.platform.identity_checks.forget_search(wallet);
    let noted = session.look_again(wallet).await;
    // Nothing went out: `internal` says so to the user, a storage code not.
    noted.map_err(|e| PlatformError::Internal {
        detail: format!("the search at the next start could not be noted: {e}"),
    })
}

/// The session's wallet, for one check or takeover.
struct SessionWallet {
    session: Arc<NetworkSession>,
    lib: Arc<PwLib>,
    wallet: WalletId,
    /// The grant and what it must cover, for a takeover.
    grant: Option<(String, u64)>,
    writing: tokio::sync::Mutex<Option<(Lease, CallPermit)>>,
}

impl SessionWallet {
    fn new(
        session: Arc<NetworkSession>,
        lib: Arc<PwLib>,
        wallet: WalletId,
        grant: Option<(String, u64)>,
    ) -> Self {
        Self {
            session,
            lib,
            wallet,
            grant,
            writing: tokio::sync::Mutex::default(),
        }
    }

    async fn next_index(&self) -> Result<u32, PlatformError> {
        (Ledger::load(&self.session, self.wallet, &*self.lib).await?)
            .next_index()
            .map_err(|_| PlatformError::Internal {
                detail: "no free identity index".into(),
            })
    }
}

impl TakeoverWallet for SessionWallet {
    type Signer = VaultIdentitySigner;

    async fn master_of(&self, id: Identifier) -> Result<Option<[u8; 20]>, PlatformError> {
        let id = shown(id);
        let held = self.lib.identities().await?;
        let Some((index, _)) = held.into_iter().find(|(_, held)| *held == id) else {
            return Ok(None);
        };
        let vault = &self.session.vault;
        let (master, _) = vault.shielded_tip_address(&self.wallet.0, index)?;
        Ok(Some(master))
    }

    async fn search(&self) -> Result<(), PlatformError> {
        let gap = registration_look::NEAR_GAP.max(self.next_index().await?.saturating_add(1));
        self.lib.search_identities(gap).await.map(drop)
    }

    async fn keys(
        &self,
        first: KeyID,
    ) -> Result<(Vec<IdentityPublicKey>, VaultIdentitySigner), PlatformError> {
        let (grant, quote) = self.grant.clone().ok_or(PlatformError::GrantInvalid)?;
        let index = self.next_index().await?;
        let held = self.lib.identities().await?;
        if !restorable(index, held.iter().map(|(i, _)| *i)) {
            return Err(PlatformError::InvalidArgument {
                detail: "a restore would not search as far as the next free index".into(),
            });
        }
        let authority = NameAuthority::Grant(grant.clone());
        check_credit_cap(&self.session, self.wallet, &authority, quote).await?;
        let lease = (self.session)
            .begin_lease(self.wallet, FlowKind::EnableDashPayKeys, &[grant])
            .await?;
        let permit = write_permit(&lease, "take_over_identity", quote)?;
        let signer = permit.identity_signer(&[index])?;
        let keys: BTreeMap<_, _> = signer
            .derive_public_keys(index, &keys_policy::takeover_specs(first))
            .await?;
        let signer = signer.only_keys(keys.keys().copied());
        *self.writing.lock().await = Some((lease, permit));
        Ok((keys.into_values().collect(), signer))
    }

    async fn send<F: Future<Output = Result<(), PlatformError>> + Send>(
        &self,
        call: F,
    ) -> Result<(), PlatformError> {
        let Some((lease, permit)) = self.writing.lock().await.take() else {
            return Err(PlatformError::GrantInvalid);
        };
        search_again(&self.session, self.wallet).await?;
        let sent = leased(&lease, call).await;
        permit.finish(sent.is_ok());
        sent
    }
}

impl DashPay {
    /// What `key`, a private key (WIF or 64 hex) of an identity the wallet
    /// need not hold, can do to bring that identity into this wallet
    /// ([`Self::take_over_identity`]). Nothing is signed. Ends within
    /// `READ_BUDGET` (`platform.timeout`). `platform.signer_unavailable` for
    /// a wallet without its seed.
    pub async fn takeover_check(
        &self,
        key: BearerSecret,
    ) -> Result<TakeoverCheck, RegistrationError> {
        self.holds_recipient_seed()?;
        let wallet_id = self.wallet_id;
        let (cancel, start) = read_handles();
        let read = self.on_lib(move |session, manager, lib| {
            abortable(start, async move {
                let net = SdkNet::new(&manager, wallet_id).await?;
                let network = session.network.core_network();
                let wallet = SessionWallet::new(session, lib, wallet_id, None);
                Ok(check(&net, &wallet, network, &key).await?)
            })
        });
        bounded(read_budget(&self.session), &cancel, read).await
    }

    /// Makes `identity`, which [`Self::takeover_check`] named, this
    /// wallet's: one IdentityUpdate signed with `key`, its MASTER key, adds
    /// the wallet's keys and disables the old ones. The identity's own
    /// balance pays. `grant` is a `PlatformOp` grant covering the check's
    /// `max_fee`, for the wallet's keys. An identity already here is a
    /// success, so an unknown outcome (`platform.broadcast_unknown`) can be
    /// tried again. `platform.signer_unavailable` for a wallet without its
    /// seed.
    pub async fn take_over_identity(
        &self,
        identity: String,
        key: BearerSecret,
        grant: String,
    ) -> Result<(), RegistrationError> {
        self.session.refuse_platform_funds(self.wallet_id)?;
        let from = parse_identity(&identity)?;
        self.holds_recipient_seed()?;
        let wallet_id = self.wallet_id;
        self.run_lib(true, move |session, manager, lib| async move {
            let net = SdkNet::new(&manager, wallet_id).await?;
            let network = session.network.core_network();
            // No registration looks for the phrase's identities meanwhile,
            // and no second takeover picks the same slot.
            let searching = session.platform.identity_checks.searching(wallet_id);
            let _one = searching.lock().await;
            let locks = identity_locks(wallet_id, from);
            let _write = locks.write.lock().await;
            let grant = Some((grant, net.max_fee()));
            let wallet = SessionWallet::new(session, lib, wallet_id, grant);
            Ok(take_over(&net, &wallet, network, from, &key).await?)
        })
        .await
    }
}

#[cfg(test)]
#[path = "takeover_tests.rs"]
mod tests;
