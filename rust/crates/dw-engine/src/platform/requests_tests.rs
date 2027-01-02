//! Tests of requests.rs (DP2-02) on a session with no network and a
//! scripted Platform ([`FakeRequests`]): eligibility, ignore and unignore,
//! the refusals before a grant is redeemed, the keys each flow signs with,
//! "Accept and pay" across a slow accept, the key upgrade, and a write that
//! failed but landed. The testnet round trip is `t2_testnet_requests`
//! (ignored).

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use dpp::identity::accessors::{IdentityGettersV0, IdentitySettersV0};
use dpp::identity::identity_public_key::accessors::v0::IdentityPublicKeyGettersV0;
use dpp::identity::identity_public_key::v0::IdentityPublicKeyV0;
use dpp::identity::signer::Signer;
use dpp::identity::v0::IdentityV0;
use dpp::identity::{Identity, IdentityPublicKey, KeyID, KeyType, Purpose, SecurityLevel};
use dpp::platform_value::string_encoding::Encoding;
use dpp::prelude::Identifier;
use dw_vault::{Credential, GrantKind, GrantPurpose};
use platform_wallet::{
    AutoAcceptProofSource, ContactInfoPublishOutcome, ContactRequest, EstablishedContact,
    PlatformWallet,
};

use super::super::contacts::{Eligibility, PrivateDetails, RequestOutcome};
use super::super::errors::{ContactError, PlatformError};
use super::super::flows::{BudgetPurpose, CONTACT_REQUEST_CREDITS, FlowKind, KEY_UPDATE_CREDITS};
use super::super::identity_writes::identity_locks;
use super::super::journal_tests::{
    Recorder, b58, engine, grant_unused, id, open_on, platform_grant, request, session_on,
};
use super::super::keys_policy::registration_specs;
use super::super::private_details_tests::FakeInfos;
use super::super::profiles::{ProfileDocument, ProfileProperties, ProfileSchema, bundled_schema};
use super::super::signers::{VaultContactCrypto, VaultIdentitySigner};
use super::super::startup::SyncLoop;
use super::*;
use crate::{Engine, EventSink, NetworkSession, WalletId};

const ME: u8 = 1;
/// Can receive requests.
const BOB: u8 = 2;
/// On Platform without DashPay keys.
const CAROL: u8 = 3;
/// Not on Platform.
const DAVE: u8 = 4;
/// A contact of ours.
const ERIN: u8 = 5;
/// Asked us.
const FRANK: u8 = 6;
/// We asked them.
const GRACE: u8 = 7;
/// Asked us privately.
const HEIDI: u8 = 8;

fn key(id: KeyID, purpose: Purpose, security_level: SecurityLevel) -> IdentityPublicKey {
    IdentityPublicKey::V0(IdentityPublicKeyV0 {
        id,
        purpose,
        security_level,
        contract_bounds: None,
        key_type: KeyType::ECDSA_SECP256K1,
        read_only: false,
        data: vec![2; 33].into(),
        disabled_at: None,
    })
}

/// Keys 0–3 (iOS's base set), and with `dashpay` the pair 4–5. Placeholder
/// key data: the fake network signs nothing.
pub(crate) fn keys(dashpay: bool) -> BTreeMap<KeyID, IdentityPublicKey> {
    let mut keys = vec![
        key(0, Purpose::AUTHENTICATION, SecurityLevel::MASTER),
        key(1, Purpose::AUTHENTICATION, SecurityLevel::CRITICAL),
        key(2, Purpose::AUTHENTICATION, SecurityLevel::HIGH),
        key(3, Purpose::TRANSFER, SecurityLevel::CRITICAL),
    ];
    if dashpay {
        keys.push(key(4, Purpose::ENCRYPTION, SecurityLevel::MEDIUM));
        keys.push(key(5, Purpose::DECRYPTION, SecurityLevel::MEDIUM));
    }
    keys.into_iter().map(|k| (k.id(), k)).collect()
}

/// The keys of `keys` as the session's vault derives them for its identity
/// at index 0 (`registration_specs`): the keys a flow's signer can sign
/// with.
pub(crate) fn vault_keys(
    engine: &Engine,
    s: &Arc<NetworkSession>,
    wallet: WalletId,
    keys: BTreeMap<KeyID, IdentityPublicKey>,
) -> BTreeMap<KeyID, IdentityPublicKey> {
    let grants = vec![platform_grant(s, wallet, 1)];
    let lease_id =
        (engine.block_on(s.begin_flow(wallet, FlowKind::EnableDashPayKeys, grants, None))).unwrap();
    let lease = s.lease_for(&wallet, &lease_id).unwrap().unwrap();
    let signer = lease.identity_signer(&[0]).unwrap();
    let real = (engine.block_on(signer.derive_public_keys(0, &registration_specs()))).unwrap();
    lease.end();
    keys.into_keys().map(|k| (k, real[&k].clone())).collect()
}

pub(crate) fn identity(n: u8, keys: BTreeMap<KeyID, IdentityPublicKey>, balance: u64) -> Identity {
    Identity::V0(IdentityV0 {
        id: id(n),
        public_keys: keys,
        balance,
        revision: 0,
    })
}

/// Platform as the writes see it: identities by id, writes recorded, and
/// a write that fails on demand.
#[derive(Default)]
pub(crate) struct FakeRequests {
    platform: Mutex<HashMap<Identifier, Identity>>,
    /// Reads fail: `platform.unavailable`.
    pub(crate) down: AtomicBool,
    /// Writes fail with this error, having landed or not as `landed` says.
    pub(crate) fails: Mutex<Option<PlatformError>>,
    /// Writes fail with this error before they sign anything.
    pub(crate) fails_unsigned: Mutex<Option<PlatformError>>,
    pub(crate) landed: AtomicBool,
    writes: AtomicU32,
    /// Runs inside each write, before it lands.
    pub(crate) during: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
    /// Runs as a failed write's request is read back, before the answer.
    pub(crate) reading: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
    /// What a key upgrade costs.
    fee: u64,
    /// The `contactInfo` documents a write publishes.
    pub(crate) infos: Arc<FakeInfos>,
    /// A `contactInfo` write takes their reads down as it lands (or not).
    pub(crate) infos_down_after: AtomicBool,
    /// The `profile` documents, by owner.
    pub(crate) profiles: Mutex<HashMap<Identifier, ProfileDocument>>,
    /// `profile_document` reads (DP4-02).
    pub(crate) profile_reads: AtomicU32,
    pub(crate) profile_unverified: std::sync::atomic::AtomicBool,
    /// The key each profile write was signed with.
    pub(crate) profile_keys: Mutex<Vec<KeyID>>,
    /// Platform's `profile` type, when not the bundled contract's.
    pub(crate) profile_schema: Mutex<Option<Option<ProfileSchema>>>,
    /// Identity nonce state & block height per identity.
    pub(crate) nonces: Mutex<HashMap<Identifier, (u64, u64)>>,
    /// What a nonce is once it was read.
    nonces_after: Mutex<Option<(u64, u64)>>,
    /// Another device's update that lands just before the next one of ours.
    lands_first: Mutex<Option<KeyChange>>,
    /// The heights the next [`RequestNet::refresh`]es answer at; the newest
    /// once none is left.
    pub(crate) identity_heights: Mutex<VecDeque<u64>>,
    /// What the next [`RequestNet::refresh`]es answer from a node that lags,
    /// once the wallet's own copy took the newest.
    lagging: Mutex<VecDeque<Identity>>,
    /// The next [`RequestNet::refresh`]es fail once a key upgrade is written.
    pub(crate) down_once_written: AtomicBool,
    /// They answer the identity as it was before that write.
    lags_once_written: AtomicBool,
    /// A key upgrade stays in flight until [`FakeRequests::land_late`].
    pub(crate) late: AtomicBool,
    pub(crate) in_flight: Mutex<Vec<KeyChange>>,
    /// How many key upgrades Platform charged for, refused ones included.
    pub(crate) charged: AtomicU32,
    /// Exact nonces passed to `add_keys`.
    pub(crate) add_keys_nonces: Mutex<Vec<u64>>,
    /// The revisions `add_keys` built on.
    add_keys_revisions: Mutex<Vec<u64>>,
}

/// A key upgrade as sent: its identity, nonce, the revision it was built on and
/// the keys.
pub(crate) type KeyChange = (Identifier, u64, u64, Vec<IdentityPublicKey>);

/// Drive's nonce state once `k` is stored at `state` (0: none stored), by its own
/// rule, or `None` where it refuses `k`: the newest, and above it a bit for each
/// older one still missing. Written out here, not taken from what it tests.
pub(crate) fn nonce_after(state: u64, k: u64) -> Option<u64> {
    const WINDOW: u64 = 24;
    let (tip, missing) = (state & 0xff_ffff_ffff, state >> 40);
    let (tip, missing) = if k > tip {
        let ahead = k - tip;
        if ahead > WINDOW || (state == 0 && k >= WINDOW) {
            return None;
        }
        (k, (missing << ahead) | ((1 << (ahead - 1)) - 1))
    } else {
        let below = tip - k;
        if k == 0 || below == 0 || below >= WINDOW || missing & (1 << (below - 1)) == 0 {
            return None;
        }
        (tip, missing & !(1 << (below - 1)))
    };
    Some(tip | ((missing & 0xff_ffff) << 40))
}

fn taken(state: u64, k: u64) -> u64 {
    nonce_after(state, k).unwrap()
}

impl FakeRequests {
    /// Platform's answer to a key upgrade, as Drive decides it: a nonce it does
    /// not take costs nothing; another revision than its own is refused with
    /// the nonce used and a fee charged. Whether it executed.
    pub(crate) fn land(&self, (id, nonce, revision, keys): KeyChange) -> bool {
        let mut nonces = self.nonces.lock().unwrap();
        let (state, height) = nonces.entry(id).or_insert((0, 1));
        let Some(after) = nonce_after(*state, nonce) else {
            return false;
        };
        *state = after;
        *height += 1;
        self.charged.fetch_add(1, Ordering::SeqCst);
        let mut platform = self.platform.lock().unwrap();
        let copy = platform.get_mut(&id).unwrap();
        if self.lags_once_written.load(Ordering::SeqCst) {
            *self.lagging.lock().unwrap() = VecDeque::from(vec![copy.clone(); 8]);
        }
        copy.set_balance(copy.balance() - self.fee);
        if copy.revision() != revision {
            return false;
        }
        for k in keys {
            copy.add_public_key(k);
        }
        copy.set_revision(revision + 1);
        true
    }

    /// `id`'s revision on Platform.
    pub(crate) fn revision(&self, id: Identifier) -> u64 {
        self.platform.lock().unwrap()[&id].revision()
    }

    /// The key upgrades in flight reach Platform; how many executed.
    fn land_late(&self) -> usize {
        let all = std::mem::take(&mut *self.in_flight.lock().unwrap());
        all.into_iter().filter(|c| self.land(c.clone())).count()
    }

    pub(crate) fn with(identities: impl IntoIterator<Item = Identity>) -> Self {
        Self {
            platform: Mutex::new(identities.into_iter().map(|i| (i.id(), i)).collect()),
            fee: 20_000_000,
            ..Self::default()
        }
    }

    fn up(&self) -> Result<(), PlatformError> {
        if self.down.load(Ordering::SeqCst) {
            return Err(PlatformError::Unavailable);
        }
        Ok(())
    }

    /// A write: the hook, then the scripted failure, if any.
    fn write(&self) -> Result<(), PlatformError> {
        self.writes.fetch_add(1, Ordering::SeqCst);
        if let Some(during) = &*self.during.lock().unwrap() {
            during();
        }
        match self.fails.lock().unwrap().clone() {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    /// Signs as rs-sdk does before it broadcasts a transition: with the
    /// first key of `id` the signer signs with, so a write that goes out has
    /// released a signature.
    async fn sign(
        &self,
        id: Identifier,
        signer: &VaultIdentitySigner,
    ) -> Result<(), PlatformError> {
        if let Some(e) = self.fails_unsigned.lock().unwrap().clone() {
            return Err(e);
        }
        let key = (self.platform.lock().unwrap()[&id].public_keys().values())
            .find(|k| signer.can_sign_with(k))
            .cloned()
            .expect("a key the flow signs with");
        signer
            .sign(&key, b"transition")
            .await
            .map_err(|_| PlatformError::SignerUnavailable)?;
        Ok(())
    }

    pub(crate) fn writes(&self) -> u32 {
        self.writes.load(Ordering::SeqCst)
    }

    fn nonce(&self, id: Identifier) -> (u64, u64) {
        let nonces = self.nonces.lock().unwrap();
        nonces.get(&id).copied().unwrap_or((0, 1))
    }

    fn platform_copy(&self, id: Identifier) -> Option<Identity> {
        self.platform.lock().unwrap().get(&id).cloned()
    }

    /// As the library records a request it sent (an incoming one from the
    /// recipient establishes the contact).
    async fn record_sent(wallet: &PlatformWallet, sent: &ContactRequest) {
        let mut state = wallet.state_mut().await;
        let managed = (state.identity_manager)
            .managed_identity_mut(&sent.sender_id)
            .unwrap();
        managed
            .add_sent_contact_request(sent.clone(), wallet.persister())
            .unwrap();
    }
}

impl RequestNet for FakeRequests {
    async fn identity(&self, id: Identifier) -> Result<Option<Identity>, PlatformError> {
        self.up()?;
        Ok(self.platform_copy(id))
    }

    async fn balance(&self, id: Identifier) -> Result<Option<u64>, PlatformError> {
        self.up()?;
        Ok(self.platform_copy(id).map(|i| i.balance()))
    }

    async fn refresh(
        &self,
        wallet: &PlatformWallet,
        id: Identifier,
    ) -> Result<(Identity, u64), PlatformError> {
        self.up()?;
        let copy = self.platform_copy(id).ok_or(PlatformError::Unavailable)?;
        let height = self.identity_heights.lock().unwrap().pop_front();
        let height = match height {
            Some(height) => height,
            None => self.nonce(id).1,
        };
        let mut lagging = self.lagging.lock().unwrap().pop_front();
        if self.lags_once_written.load(Ordering::SeqCst)
            && let Some(before) = lagging.take()
        {
            return Ok((before, height));
        }
        let mut state = wallet.state_mut().await;
        let managed = (state.identity_manager.managed_identity_mut(&id)).unwrap();
        // As the library: an older answer leaves the newer copy, and a failed
        // store leaves the copy as it was.
        if copy.revision() >= managed.identity.revision() {
            let before = std::mem::replace(&mut managed.identity, copy.clone());
            let known = before.public_keys();
            let new: Vec<_> = (copy.public_keys().iter())
                .filter(|(k, _)| !known.contains_key(k))
                .map(|(_, key)| KeyWithBreadcrumb {
                    key: key.clone(),
                    breadcrumb: None,
                })
                .collect();
            if !new.is_empty()
                && let Err(e) = managed.store_keys_with_snapshot(new, wallet.persister())
            {
                managed.identity = before;
                return Err(PlatformWalletError::PersisterStore(e).into());
            }
        }
        Ok((lagging.unwrap_or(copy), height))
    }

    async fn sent_to(
        &self,
        _: &PlatformWallet,
        sender: Identifier,
        recipient: Identifier,
    ) -> Result<Option<ContactRequest>, PlatformError> {
        self.up()?;
        if let Some(reading) = &*self.reading.lock().unwrap() {
            reading();
        }
        let landed = self.landed.load(Ordering::SeqCst);
        Ok(landed.then(|| ContactRequest::new(sender, recipient, 0, 0, 0, vec![1; 96], 1, 9_000)))
    }

    async fn send(
        &self,
        wallet: &PlatformWallet,
        sender: Identifier,
        recipient: Identifier,
        _: AutoAcceptProofSource,
        signer: &VaultIdentitySigner,
        _: &VaultContactCrypto,
    ) -> Result<ContactRequest, PlatformError> {
        self.sign(sender, signer).await?;
        self.write()?;
        let sent = ContactRequest::new(sender, recipient, 4, 5, 0, vec![1; 96], 1, 8_000);
        Self::record_sent(wallet, &sent).await;
        Ok(sent)
    }

    async fn accept(
        &self,
        wallet: &PlatformWallet,
        request: &ContactRequest,
        signer: &VaultIdentitySigner,
        _: &VaultContactCrypto,
    ) -> Result<ContactRequest, PlatformError> {
        self.sign(request.recipient_id, signer).await?;
        self.write()?;
        let ours = ContactRequest::new(
            request.recipient_id,
            request.sender_id,
            4,
            5,
            0,
            vec![1; 96],
            1,
            8_500,
        );
        Self::record_sent(wallet, &ours).await;
        Ok(ours)
    }

    async fn identity_nonce(&self, id: Identifier) -> Result<(u64, u64), PlatformError> {
        self.up()?;
        let read = self.nonce(id);
        if let Some(after) = self.nonces_after.lock().unwrap().take() {
            self.nonces.lock().unwrap().insert(id, after);
        }
        Ok(read)
    }

    async fn add_keys(
        &self,
        identity: &Identity,
        _master_key_id: KeyID,
        keys: Vec<IdentityPublicKey>,
        nonce: u64,
        signer: &VaultIdentitySigner,
    ) -> Result<(), UpdateFailed> {
        let id = identity.id();
        (self.sign(id, signer).await).map_err(UpdateFailed::NotSent)?;
        self.add_keys_nonces.lock().unwrap().push(nonce);
        (self.add_keys_revisions.lock().unwrap()).push(identity.revision());
        let answer = self.write();
        let change = (id, nonce, identity.revision(), keys);
        if let Some(theirs) = self.lands_first.lock().unwrap().take() {
            assert!(self.land(theirs));
        }
        let landed = if self.late.load(Ordering::SeqCst) {
            self.in_flight.lock().unwrap().push(change);
            true
        } else if answer.is_ok() || self.landed.load(Ordering::SeqCst) {
            self.land(change)
        } else {
            true
        };
        if self.down_once_written.load(Ordering::SeqCst) {
            self.down.store(true, Ordering::SeqCst);
        }
        if !landed {
            return Err(UpdateFailed::PossiblySent(PlatformError::Internal {
                detail: "refused by Platform".into(),
            }));
        }
        answer.map_err(UpdateFailed::PossiblySent)
    }

    /// As platform-wallet: the details saved with the contact first, the
    /// publish deferred below two contacts and skipped without an index;
    /// then signed and written, sealed into [`FakeInfos`] once landed.
    async fn set_contact_info(
        &self,
        wallet: &PlatformWallet,
        owner: Identifier,
        contact: Identifier,
        details: &PrivateDetails,
        signer: &VaultIdentitySigner,
        crypto: &VaultContactCrypto,
    ) -> Result<ContactInfoPublishOutcome, PlatformError> {
        let (contacts, index) = {
            let mut state = wallet.state_mut().await;
            let m = (state.identity_manager.managed_identity_mut(&owner)).unwrap();
            let saved = m.set_contact_metadata(&contact, details.into(), wallet.persister());
            assert!(saved.unwrap(), "an established contact");
            (m.dashpay().established_contacts().len(), m.identity_index)
        };
        if contacts < 2 {
            return Ok(ContactInfoPublishOutcome::DeferredUntilTwoContacts);
        }
        let Some(index) = index else {
            return Ok(ContactInfoPublishOutcome::SkippedWatchOnly);
        };
        self.sign(owner, signer).await?;
        let landed = self.write();
        if landed.is_ok() || self.landed.load(Ordering::SeqCst) {
            let at = (owner, index, contact);
            self.infos.seal(crypto, at, details).await;
        }
        if self.infos_down_after.load(Ordering::SeqCst) {
            self.infos.down.store(true, Ordering::SeqCst);
        }
        landed.map(|()| ContactInfoPublishOutcome::Published)
    }

    async fn profile_document(
        &self,
        owner: Identifier,
    ) -> Result<Option<ProfileDocument>, PlatformError> {
        self.up()?;
        crate::platform::trust::note_lookup(!self.profile_unverified.load(Ordering::SeqCst));
        self.profile_reads.fetch_add(1, Ordering::SeqCst);
        Ok(self.profiles.lock().unwrap().get(&owner).cloned())
    }

    async fn profile_schema(&self) -> Result<Option<ProfileSchema>, PlatformError> {
        self.up()?;
        let live = self.profile_schema.lock().unwrap().clone();
        Ok(live.unwrap_or_else(|| Some(bundled_schema().clone())))
    }

    /// As Platform: a creation draws an id, a replacement must name the
    /// document's revision; either costs the fee.
    async fn put_profile(
        &self,
        owner: Identifier,
        current: Option<(Identifier, u64)>,
        properties: ProfileProperties,
        key: &IdentityPublicKey,
        signer: &VaultIdentitySigner,
    ) -> Result<(), PlatformError> {
        assert!(signer.can_sign_with(key), "the key it signs with");
        self.sign(owner, signer).await?;
        self.profile_keys.lock().unwrap().push(key.id());
        let landed = self.write();
        if landed.is_ok() || self.landed.load(Ordering::SeqCst) {
            let mut profiles = self.profiles.lock().unwrap();
            let held = profiles.get(&owner).map(|d| (d.id, d.revision));
            assert_eq!(held, current, "the document it replaces");
            let (id, revision) =
                current.map_or((Identifier::from([9; 32]), 1), |(i, r)| (i, r + 1));
            profiles.insert(
                owner,
                ProfileDocument {
                    id,
                    revision,
                    properties,
                },
            );
            let mut platform = self.platform.lock().unwrap();
            let copy = platform.get_mut(&owner).unwrap();
            copy.set_balance(copy.balance() - self.fee);
        }
        landed
    }
}

pub(crate) struct Fixture {
    pub(crate) engine: Engine,
    pub(crate) s: Arc<NetworkSession>,
    pub(crate) wallet: WalletId,
    pub(crate) net: Arc<FakeRequests>,
    /// What the engine emitted.
    pub(crate) events: Arc<Recorder>,
    _dir: tempfile::TempDir,
}

impl Fixture {
    /// Opens the vault's signing window: the vault, and what it may sign.
    pub(crate) fn open_window(&self) -> (dw_vault::Vault, u64) {
        use dw_vault::{Credential, GrantPurpose, UnlockScope, VaultError};
        const PASS: &[u8] = b"window passphrase";
        let opened = self.s.vault_op(|v| {
            let change = v.authorize(GrantPurpose::ChangeCredential, None, Credential::None)?;
            v.encrypt(PASS, &change.id)?;
            v.unlock(PASS, UnlockScope::Full)?;
            v.set_signing_window_allowed(&v.vault_id().unwrap(), true);
            Ok::<_, VaultError>(())
        });
        self.engine.block_on(opened).unwrap();
        let vault = self.s.vault.clone();
        let full = vault.signing_window_remaining().unwrap();
        (vault, full)
    }

    /// A grant the open window issues without asking.
    pub(crate) fn window_grant(&self, max_credits: u64) -> String {
        let purpose = dw_vault::GrantPurpose::PlatformOp {
            max_duffs: 0,
            max_credits,
        };
        let none = dw_vault::Credential::None;
        let granted = self.s.vault.authorize(purpose, Some(&self.wallet.0), none);
        granted.unwrap().id
    }

    /// Our identity at index 0 with its DashPay keys and `balance` credits,
    /// Erin a contact, Frank asking, Grace asked; Bob, Carol and Dave as
    /// their consts say.
    pub(crate) fn new(balance: u64) -> Self {
        Self::with_keys(keys(true), balance)
    }

    pub(crate) fn with_keys(mine: BTreeMap<KeyID, IdentityPublicKey>, balance: u64) -> Self {
        Self::build(mine, balance, true, true, |_| {})
    }

    /// [`Self::new`] with the session on `network`.
    pub(crate) fn on(network: crate::DashNetwork, balance: u64) -> Self {
        Self::build_on(network, keys(true), balance, true, true, |_| {})
    }

    /// Our identity with `mine` as they are: keys the vault does not hold.
    pub(crate) fn foreign(mine: BTreeMap<KeyID, IdentityPublicKey>, balance: u64) -> Self {
        Self::build(mine, balance, false, true, |_| {})
    }

    /// Our identity with the keys the vault holds, then `adjust`ed (a
    /// bound, an expiry): keys it still signs with.
    pub(crate) fn with_adjusted_keys(
        balance: u64,
        adjust: impl FnOnce(&mut BTreeMap<KeyID, IdentityPublicKey>),
    ) -> Self {
        Self::build(keys(true), balance, true, true, adjust)
    }

    /// [`Self::new`] on a session with Platform on, so starting SPV runs
    /// the DashPay bring-up.
    pub(crate) fn with_platform() -> Self {
        Self::with_platform_balance(0)
    }

    pub(crate) fn with_platform_balance(balance: u64) -> Self {
        Self::build(keys(true), balance, true, false, |_| {})
    }

    fn build(
        mine: BTreeMap<KeyID, IdentityPublicKey>,
        balance: u64,
        held: bool,
        no_platform: bool,
        adjust: impl FnOnce(&mut BTreeMap<KeyID, IdentityPublicKey>),
    ) -> Self {
        Self::build_on(
            crate::DashNetwork::Regtest,
            mine,
            balance,
            held,
            no_platform,
            adjust,
        )
    }

    fn build_on(
        network: crate::DashNetwork,
        mine: BTreeMap<KeyID, IdentityPublicKey>,
        balance: u64,
        held: bool,
        no_platform: bool,
        adjust: impl FnOnce(&mut BTreeMap<KeyID, IdentityPublicKey>),
    ) -> Self {
        let dir = dw_testutil::private_tempdir();
        let events = Arc::new(Recorder::default());
        let engine = engine(dir.path(), Arc::clone(&events) as Arc<dyn EventSink>);
        let (s, wallet) = session_on(&engine, network, no_platform);
        let mut mine = if held {
            vault_keys(&engine, &s, wallet, mine)
        } else {
            mine
        };
        adjust(&mut mine);
        let me = identity(ME, mine, balance);
        let net = Arc::new(FakeRequests::with([
            me.clone(),
            identity(BOB, keys(true), 0),
            identity(CAROL, keys(false), 0),
        ]));
        let manager = s.manager().unwrap();
        engine.block_on(async move {
            let wallet = manager.get_wallet(&wallet.0).await.unwrap();
            let mut state = wallet.state_mut().await;
            let persister = wallet.persister();
            (state.identity_manager)
                .add_identity(me, 0, wallet.wallet_id(), persister)
                .unwrap();
            let m = state
                .identity_manager
                .managed_identity_mut(&id(ME))
                .unwrap();
            m.apply_established_contact(EstablishedContact::new(
                id(ERIN),
                request(ME, ERIN, 1_000),
                request(ERIN, ME, 2_000),
            ));
            m.add_incoming_contact_request(request(FRANK, ME, 3_000), persister)
                .unwrap();
            m.add_sent_contact_request(request(ME, GRACE, 4_000), persister)
                .unwrap();
        });
        Self {
            engine,
            s,
            wallet,
            net,
            events,
            _dir: dir,
        }
    }

    pub(crate) fn pair(&self, contact: u8) -> Pair {
        Pair {
            wallet: self.wallet,
            identity: id(ME),
            contact: id(contact),
        }
    }

    /// Runs `body` as a facade call of the wallet does.
    pub(crate) fn call<T: Send + 'static, Fut>(
        &self,
        body: impl FnOnce(Arc<FakeRequests>, Arc<NetworkSession>, Arc<PlatformWallet>) -> Fut
        + Send
        + 'static,
    ) -> Result<T, ContactError>
    where
        Fut: std::future::Future<Output = Result<T, ContactError>> + Send + 'static,
    {
        let net = Arc::clone(&self.net);
        let dp = self.s.dashpay(self.wallet);
        self.engine
            .block_on(dp.on_wallet(move |session, _, wallet| body(net, session, wallet)))
    }

    pub(crate) fn code<T: std::fmt::Debug>(r: Result<T, ContactError>) -> &'static str {
        r.unwrap_err().code()
    }

    fn eligibility(&self, contact: u8) -> Result<Eligibility, ContactError> {
        let pair = self.pair(contact);
        self.call(move |net, _, w| async move { eligibility(&*net, &w, pair).await })
    }

    fn send(&self, to: u8, grant: &str) -> Result<RequestOutcome, ContactError> {
        let (wallet_id, grant) = (self.wallet, grant.to_owned());
        self.call(move |net, s, w| async move {
            let ask = (b58(ME), b58(to), None);
            send(
                &*net,
                &s,
                &w,
                wallet_id,
                ask,
                grant,
                &[FlowKind::ContactRequest],
            )
            .await
        })
    }

    fn accept(&self, from: u8, grant: &str) -> Result<RequestOutcome, ContactError> {
        let (pair, grant) = (self.pair(from), grant.to_owned());
        self.call(move |net, s, w| async move { accept(&*net, &s, &w, pair, grant).await })
    }

    /// `n`'s request to us as a private sync records it: no core height.
    fn receive_privately(&self, n: u8) {
        self.call(move |_, _, w| async move {
            let mut state = w.state_mut().await;
            let me = (state.identity_manager.managed_identity_mut(&id(ME))).unwrap();
            let request = ContactRequest::new(id(n), id(ME), 0, 0, 0, vec![1; 96], 0, 5_000);
            assert!(request.came_privately());
            me.apply_incoming_contact_request(request);
            Ok(())
        })
        .unwrap();
    }

    /// The network closed and opened again, as the app's next start does it.
    fn reopen(&mut self) {
        let network = self.s.network.clone();
        (self.engine)
            .block_on(self.engine.close_network(network.clone()))
            .unwrap();
        self.s = open_on(&self.engine, network, true);
    }

    /// Raises the revision of the wallet's own copy.
    fn own_revision(&self, revision: u64) {
        self.call(move |_, _, w| async move {
            let mut state = w.state_mut().await;
            let me = (state.identity_manager.managed_identity_mut(&id(ME))).unwrap();
            me.identity.set_revision(revision);
            Ok(())
        })
        .unwrap();
    }

    fn platform_revision(&self, revision: u64) {
        let mut platform = self.net.platform.lock().unwrap();
        platform.get_mut(&id(ME)).unwrap().set_revision(revision);
    }

    pub(crate) fn enable_keys(&self, grant: &str) -> Result<(), ContactError> {
        let (wallet_id, grant) = (self.wallet, grant.to_owned());
        self.call(move |net, s, w| async move {
            enable_keys(&*net, &s, &w, wallet_id, id(ME), grant).await
        })
    }

    pub(crate) fn grant(&self, max_credits: u64) -> String {
        platform_grant(&self.s, self.wallet, max_credits)
    }

    fn spend_grant(&self, max_duffs: u64) -> String {
        self.s
            .vault
            .authorize(
                GrantPurpose::Spend { max_duffs },
                Some(&self.wallet.0),
                Credential::None,
            )
            .unwrap()
            .id
    }

    /// What the lease `lease` has spent of its credits budget.
    pub(crate) fn credits_spent(&self, lease: &str) -> u64 {
        let lease = self.s.lease_for(&self.wallet, lease).unwrap().unwrap();
        let view = lease.view().unwrap();
        (view.budgets.iter())
            .find(|b| b.purpose == BudgetPurpose::Credits)
            .unwrap()
            .spent
    }

    pub(crate) fn unused(&self, grant: &str) -> bool {
        grant_unused(&self.s, self.wallet, grant)
    }

    pub(crate) fn flow(&self, flow: FlowKind, grants: Vec<String>) -> String {
        self.engine
            .block_on(self.s.begin_flow(self.wallet, flow, grants, None))
            .unwrap()
    }

    /// Our identity as the library holds it.
    fn me(&self) -> Identity {
        let manager = self.s.manager().unwrap();
        let wallet = self.wallet;
        self.engine.block_on(async move {
            let wallet = manager.get_wallet(&wallet.0).await.unwrap();
            let state = wallet.state().await;
            state
                .identity_manager
                .managed_identity(&id(ME))
                .unwrap()
                .identity
                .clone()
        })
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.engine.block_on(self.engine.shutdown());
    }
}

/// The wallet's own state answers first, without Platform; then the
/// contact's keys on Platform, and an unknown Platform answer is an error,
/// never `Ok`.
#[test]
fn eligibility_asks_the_wallet_then_platform() {
    let f = Fixture::new(0);
    let answer = |n| f.eligibility(n).unwrap();
    f.net.down.store(true, Ordering::SeqCst);
    assert_eq!(answer(ME), Eligibility::IsSelf);
    assert_eq!(answer(ERIN), Eligibility::AlreadyContact);
    assert_eq!(answer(GRACE), Eligibility::PendingOutgoing);
    assert_eq!(answer(FRANK), Eligibility::PendingIncoming);
    assert_eq!(Fixture::code(f.eligibility(BOB)), "platform.unavailable");
    f.net.down.store(false, Ordering::SeqCst);
    assert_eq!(answer(BOB), Eligibility::Ok);
    assert_eq!(answer(CAROL), Eligibility::ContactCannotReceive);
    assert_eq!(Fixture::code(f.eligibility(DAVE)), "identity.not_found");

    // Another wallet's identity, or none.
    let pair = Pair {
        identity: id(BOB),
        ..f.pair(ERIN)
    };
    let theirs = f.call(move |net, _, w| async move { eligibility(&*net, &w, pair).await });
    assert_eq!(Fixture::code(theirs), "identity.not_found");
    assert_eq!(
        Pair::parse(f.wallet, &b58(ME), "not base58!")
            .unwrap_err()
            .code(),
        "invalid_argument"
    );

    // Without its own DashPay keys our identity is told so before Platform
    // is asked about anyone.
    let g = Fixture::with_keys(keys(false), 0);
    g.net.down.store(true, Ordering::SeqCst);
    assert_eq!(g.eligibility(BOB).unwrap(), Eligibility::NoDashPayKeys);
    assert_eq!(g.eligibility(ERIN).unwrap(), Eligibility::AlreadyContact);
}

/// A request that came privately cannot be answered with a public one,
/// which would publish what its sender kept private (#1298): eligibility
/// says so, without Platform, and an accept or a send refuses with it
/// before the grant is redeemed or anything is written. Ignoring it still
/// works.
#[test]
fn a_private_request_is_refused_before_the_grant() {
    let f = Fixture::new(u64::MAX / 2);
    f.receive_privately(HEIDI);
    let private = ContactError::Ineligible {
        reason: Eligibility::PrivateRequest,
    };
    f.net.down.store(true, Ordering::SeqCst);
    assert_eq!(f.eligibility(HEIDI).unwrap(), Eligibility::PrivateRequest);
    f.net.down.store(false, Ordering::SeqCst);
    let grant = f.grant(CONTACT_REQUEST_CREDITS);
    assert_eq!(f.accept(HEIDI, &grant).unwrap_err(), private);
    assert_eq!(f.send(HEIDI, &grant).unwrap_err(), private);
    assert!(f.unused(&grant));
    assert_eq!(f.net.writes(), 0);

    let pair = f.pair(HEIDI);
    f.call(move |_, _, w| async move { set_ignored(&w, pair, true).await })
        .unwrap();
    assert_eq!(f.net.writes(), 0);
}

/// Ignore and unignore are local, need no grant, and are idempotent.
#[test]
fn ignore_and_unignore_stay_local() {
    let f = Fixture::new(0);
    let set = |n: u8, on: bool| {
        let pair = f.pair(n);
        f.call(move |_, _, w| async move { set_ignored(&w, pair, on).await })
    };
    f.net.down.store(true, Ordering::SeqCst);
    set(FRANK, true).unwrap();
    set(FRANK, true).unwrap();
    // Frank's request is gone and he is a stranger to Platform's check.
    f.net.down.store(false, Ordering::SeqCst);
    assert_eq!(
        f.eligibility(FRANK).unwrap_err().code(),
        "identity.not_found"
    );
    set(FRANK, false).unwrap();
    set(BOB, false).unwrap();
    assert_eq!(Fixture::code(set(ME, true)), "contact.self");
    assert_eq!(f.net.writes(), 0);
}

/// Every refusal comes before the grant is redeemed or anything is sent,
/// and the quote is the line: one credit short of it refuses, the quote
/// itself passes.
#[test]
fn a_send_refuses_before_it_redeems_the_grant() {
    let quote = CONTACT_REQUEST_CREDITS;
    let f = Fixture::new(quote);
    let grant = f.grant(quote);
    for (to, code) in [
        (ME, "contact.ineligible"),
        (ERIN, "contact.ineligible"),
        (FRANK, "contact.ineligible"),
        (CAROL, "contact.ineligible"),
        (DAVE, "identity.not_found"),
    ] {
        assert_eq!(Fixture::code(f.send(to, &grant)), code, "to {to}");
    }
    assert_eq!(
        f.send(CAROL, &grant).unwrap_err(),
        ContactError::Ineligible {
            reason: Eligibility::ContactCannotReceive
        }
    );
    let short = f.grant(quote - 1);
    assert_eq!(
        Fixture::code(f.send(BOB, &short)),
        "platform.grant_exceeded"
    );
    assert!(f.unused(&short) && f.unused(&grant));
    assert_eq!(f.net.writes(), 0);

    let g = Fixture::new(quote - 1);
    let poor = g.grant(quote);
    assert_eq!(
        Fixture::code(g.send(BOB, &poor)),
        "platform.insufficient_credits"
    );
    assert!(g.unused(&poor));

    // At the quote: sent, Pending, the grant spent.
    let outcome = f.send(BOB, &grant).unwrap();
    assert_eq!(
        outcome,
        RequestOutcome::Pending {
            request: "8000".into()
        }
    );
    assert!(!f.unused(&grant));
    assert_eq!(f.eligibility(BOB).unwrap(), Eligibility::PendingOutgoing);
    assert_eq!(
        Fixture::code(f.send(BOB, &f.grant(quote))),
        "contact.ineligible"
    );
    assert_eq!(f.net.writes(), 1);
}

/// A failed write is read back: on Platform it is the request (Q6), else
/// the write's own error.
#[test]
fn a_failed_send_that_landed_is_pending() {
    let f = Fixture::new(u64::MAX / 2);
    *f.net.fails.lock().unwrap() = Some(PlatformError::Timeout);
    assert_eq!(
        Fixture::code(f.send(BOB, &f.grant(u64::MAX))),
        "platform.timeout"
    );
    f.net.landed.store(true, Ordering::SeqCst);
    assert_eq!(
        f.send(BOB, &f.grant(u64::MAX)).unwrap(),
        RequestOutcome::Pending {
            request: "9000".into()
        }
    );
    // Recorded as the library records a request it sent.
    assert_eq!(f.eligibility(BOB).unwrap(), Eligibility::PendingOutgoing);
}

/// The quote is charged to a lease id's Credits budget by the write's call
/// permit and kept once the write has signed, whatever its outcome: a
/// lease id carrying one quote pays for one write, failed or not.
#[test]
fn one_lease_pays_for_one_write() {
    let quote = CONTACT_REQUEST_CREDITS;
    let f = Fixture::new(u64::MAX / 2);
    let lease = f.flow(FlowKind::ContactRequest, vec![f.grant(quote)]);
    *f.net.fails.lock().unwrap() = Some(PlatformError::Timeout);
    assert_eq!(Fixture::code(f.send(BOB, &lease)), "platform.timeout");
    *f.net.fails.lock().unwrap() = None;
    assert_eq!(
        Fixture::code(f.send(BOB, &lease)),
        "platform.grant_exceeded"
    );
    assert_eq!(f.net.writes(), 1);
    let twice = f.flow(FlowKind::ContactRequest, vec![f.grant(2 * quote)]);
    assert!(f.send(BOB, &twice).is_ok());
}

/// A permit's identity signer gives public keys and signatures only (DP2-02
/// Sol r5): it derives a key upgrade's public keys while unnarrowed and for
/// its own identity; narrowed to a flow's keys it derives none; once the
/// permit ends it signs nothing. No raw vault signer can be had from it
/// (`signers::tests::no_vault_signer_leaves_the_module`).
#[test]
fn a_permits_signer_hands_out_public_keys_only() {
    let f = Fixture::with_keys(keys(false), u64::MAX / 2);
    let id = f.flow(
        FlowKind::EnableDashPayKeys,
        vec![f.grant(KEY_UPDATE_CREDITS)],
    );
    let lease = f.s.lease_for(&f.wallet, &id).unwrap().unwrap();
    let permit = lease.call_permit("enable_dashpay_keys", None).unwrap();
    let signer = permit.identity_signer(&[0]).unwrap();
    let derive = |signer: &VaultIdentitySigner, index| {
        f.engine
            .block_on(signer.derive_public_keys(index, &registration_specs()))
    };
    let real = derive(&signer, 0).unwrap();
    assert_eq!(real, vault_keys(&f.engine, &f.s, f.wallet, keys(true)));
    assert!(matches!(
        derive(&signer, 1),
        Err(crate::EngineError::InvalidArgument(_))
    ));
    let narrowed = signer.clone().only_keys([0]);
    assert!(matches!(
        derive(&narrowed, 0),
        Err(crate::EngineError::Internal(_))
    ));

    let master = &real[&0];
    f.engine.block_on(signer.sign(master, b"before")).unwrap();
    permit.finish(true);
    assert!(!signer.can_sign_with(master));
    assert!(f.engine.block_on(signer.sign(master, b"after")).is_err());
}

/// A write's call permit hands its quote back when the write failed
/// before signing anything (`Cancelled`), and keeps it once a signature is
/// out, whatever the write returns (E0-04 P2b, m4 item 41): per flow, on a
/// lease carrying one quote.
#[test]
fn a_quote_goes_back_only_when_nothing_was_signed() {
    type Write = fn(&Fixture, &str) -> Result<(), ContactError>;
    let flows: [(FlowKind, u64, Write); 3] = [
        (FlowKind::ContactRequest, CONTACT_REQUEST_CREDITS, |f, l| {
            f.send(BOB, l).map(drop)
        }),
        (FlowKind::Accept, CONTACT_REQUEST_CREDITS, |f, l| {
            f.accept(FRANK, l).map(drop)
        }),
        (FlowKind::EnableDashPayKeys, KEY_UPDATE_CREDITS, |f, l| {
            f.enable_keys(l)
        }),
    ];
    for (flow, quote, write) in flows {
        let keys = if flow == FlowKind::EnableDashPayKeys {
            keys(false)
        } else {
            keys(true)
        };
        let f = Fixture::with_keys(keys, u64::MAX / 2);
        let lease = f.flow(flow, vec![f.grant(quote)]);
        *f.net.fails_unsigned.lock().unwrap() = Some(PlatformError::Unavailable);
        let refused = write(&f, &lease).unwrap_err();
        assert_eq!(refused.code(), "platform.unavailable", "{flow:?}");
        assert_eq!(
            f.credits_spent(&lease),
            0,
            "{flow:?}: nothing signed, quote not returned"
        );
        *f.net.fails_unsigned.lock().unwrap() = None;

        *f.net.fails.lock().unwrap() = Some(PlatformError::Timeout);
        assert_eq!(write(&f, &lease).unwrap_err().code(), "platform.timeout");
        assert_eq!(
            f.credits_spent(&lease),
            quote,
            "{flow:?}: signed, quote not kept"
        );
        *f.net.fails.lock().unwrap() = None;
        assert_eq!(
            write(&f, &lease).unwrap_err().code(),
            "platform.grant_exceeded",
            "{flow:?}"
        );
        assert_eq!(f.net.writes(), 1, "{flow:?}");
    }
}

/// A write whose identity has no key its flow signs with is refused before
/// the grant is redeemed: no HIGH or CRITICAL key for a request or accept,
/// no master for a key upgrade.
#[test]
fn missing_flow_keys_refuse_before_the_grant() {
    let quote = CONTACT_REQUEST_CREDITS;
    let no_document_key = keys(true).into_iter().filter(|(k, _)| ![1, 2].contains(k));
    let f = Fixture::with_keys(no_document_key.collect(), u64::MAX / 2);
    let grant = f.grant(quote);
    assert_eq!(Fixture::code(f.send(BOB, &grant)), "identity.keys_missing");
    assert_eq!(
        Fixture::code(f.accept(FRANK, &grant)),
        "identity.keys_missing"
    );
    assert!(f.unused(&grant));

    let no_master = keys(false).into_iter().filter(|(k, _)| *k != 0);
    let g = Fixture::with_keys(no_master.collect(), u64::MAX / 2);
    let grant = g.grant(KEY_UPDATE_CREDITS);
    assert_eq!(
        Fixture::code(g.enable_keys(&grant)),
        "identity.keys_missing"
    );
    assert!(g.unused(&grant));
    assert_eq!(f.net.writes() + g.net.writes(), 0);
}

/// A grant stays unused when the vault holds no key the write's flow signs
/// with, and redeems afterwards (Sol r1 #1).
fn refused_before_redemption(
    f: &Fixture,
    (flow, grant): (FlowKind, String),
    write: Result<impl std::fmt::Debug, ContactError>,
) {
    assert_eq!(Fixture::code(write), "identity.keys_missing");
    assert!(f.unused(&grant));
    assert_eq!(f.net.writes(), 0);
    f.flow(flow, vec![grant]);
}

/// A send whose document key the vault does not hold.
#[test]
fn a_send_without_a_held_key_keeps_the_grant() {
    let f = Fixture::foreign(keys(true), u64::MAX / 2);
    let grant = f.grant(CONTACT_REQUEST_CREDITS);
    let send = f.send(BOB, &grant);
    refused_before_redemption(&f, (FlowKind::ContactRequest, grant), send);
}

/// An accept whose document key the vault does not hold.
#[test]
fn an_accept_without_a_held_key_keeps_the_grant() {
    let f = Fixture::foreign(keys(true), u64::MAX / 2);
    let grant = f.grant(CONTACT_REQUEST_CREDITS);
    let accept = f.accept(FRANK, &grant);
    refused_before_redemption(&f, (FlowKind::Accept, grant), accept);
}

/// A key upgrade whose master key the vault does not hold.
#[test]
fn a_key_upgrade_without_a_held_master_keeps_the_grant() {
    let f = Fixture::foreign(keys(false), u64::MAX / 2);
    let grant = f.grant(KEY_UPDATE_CREDITS);
    let upgrade = f.enable_keys(&grant);
    refused_before_redemption(&f, (FlowKind::EnableDashPayKeys, grant), upgrade);
}

/// A wallet removal that lands after the key check and before the
/// redemption (Sol r2 #1): the redemption asks again under the vault's
/// record-write guard, so the grant stays unused and nothing is written.
#[test]
fn a_removal_after_the_key_check_keeps_the_grant() {
    let f = Fixture::new(u64::MAX / 2);
    let grant = f.grant(CONTACT_REQUEST_CREDITS);
    let (me, vault, wallet) = (f.me(), f.s.vault.clone(), f.wallet);
    // `ready` runs between the two, as wallets.rs removes a wallet.
    let remove = move || {
        let wipe = (vault.authorize(GrantPurpose::Wipe, Some(&wallet.0), Credential::None))
            .unwrap()
            .id;
        let token = (vault.redeem_grant(&wipe, GrantKind::Wipe, Some(&wallet.0))).unwrap();
        assert!(vault.wipe_wallet_secret(&wallet.0, &token).unwrap());
        Ok(())
    };
    let flows = (&[FlowKind::ContactRequest][..], CONTACT_REQUEST_CREDITS);
    let lease = (f.engine).block_on(write_lease(&f.s, wallet, &grant, flows, (0, &me), remove));
    assert_eq!(Fixture::code(lease.map(drop)), "identity.keys_missing");
    assert!(f.unused(&grant));
    assert_eq!(f.net.writes(), 0);
}

/// A lease id is not charged for a write the vault cannot sign: its
/// signer's key check comes before the charge.
#[test]
fn a_lease_is_not_charged_without_a_held_key() {
    let f = Fixture::foreign(keys(true), u64::MAX / 2);
    let id = f.flow(
        FlowKind::ContactRequest,
        vec![f.grant(CONTACT_REQUEST_CREDITS)],
    );
    assert_eq!(Fixture::code(f.send(BOB, &id)), "identity.keys_missing");
    let lease = f.s.lease_for(&f.wallet, &id).unwrap().unwrap();
    let view = lease.view().unwrap();
    let credits = (view.budgets.iter())
        .find(|b| b.purpose == BudgetPurpose::Credits)
        .unwrap();
    assert_eq!(
        (credits.ceiling, credits.spent),
        (CONTACT_REQUEST_CREDITS, 0)
    );
    assert_eq!(f.net.writes(), 0);
}

/// A lease must be one of the write's flows and carry its quote.
#[test]
fn a_lease_of_another_flow_or_too_small_is_refused() {
    let quote = CONTACT_REQUEST_CREDITS;
    let f = Fixture::new(u64::MAX / 2);
    let profile = f.flow(FlowKind::ProfileEdit, vec![f.grant(quote)]);
    assert_eq!(
        Fixture::code(f.send(BOB, &profile)),
        "platform.grant_invalid"
    );
    let small = f.flow(FlowKind::ContactRequest, vec![f.grant(quote - 1)]);
    assert_eq!(
        Fixture::code(f.send(BOB, &small)),
        "platform.grant_exceeded"
    );
    let crypto_only = f.flow(FlowKind::ContactRequest, vec![f.grant(0)]);
    assert_eq!(
        Fixture::code(f.send(BOB, &crypto_only)),
        "platform.needs_grant"
    );
    assert_eq!(f.net.writes(), 0);
    let lease = f.flow(FlowKind::ContactRequest, vec![f.grant(quote)]);
    assert!(f.send(BOB, &lease).is_ok());
}

/// Accept refuses itself, a contact, no request and missing keys; then
/// establishes.
#[test]
fn accept_establishes_from_their_request() {
    let f = Fixture::new(u64::MAX / 2);
    let grant = f.grant(CONTACT_REQUEST_CREDITS);
    assert_eq!(Fixture::code(f.accept(ME, &grant)), "contact.self");
    assert_eq!(
        Fixture::code(f.accept(ERIN, &grant)),
        "contact.already_contact"
    );
    assert_eq!(Fixture::code(f.accept(BOB, &grant)), "invalid_argument");
    let send_lease = f.flow(
        FlowKind::ContactRequest,
        vec![f.grant(CONTACT_REQUEST_CREDITS)],
    );
    assert_eq!(
        Fixture::code(f.accept(FRANK, &send_lease)),
        "platform.grant_invalid"
    );
    assert!(f.unused(&grant));
    assert_eq!(
        f.accept(FRANK, &grant).unwrap(),
        RequestOutcome::Established {
            request: "8500".into()
        }
    );
    assert_eq!(f.eligibility(FRANK).unwrap(), Eligibility::AlreadyContact);

    let g = Fixture::with_keys(keys(false), u64::MAX / 2);
    assert_eq!(
        g.accept(FRANK, &g.grant(CONTACT_REQUEST_CREDITS))
            .unwrap_err(),
        ContactError::Ineligible {
            reason: Eligibility::NoDashPayKeys
        }
    );
}

/// A failed accept is read back as a send is: our request on Platform
/// establishes the contact, else the write's own error.
#[test]
fn a_failed_accept_that_landed_is_established() {
    let f = Fixture::new(u64::MAX / 2);
    *f.net.fails.lock().unwrap() = Some(PlatformError::Timeout);
    assert_eq!(
        Fixture::code(f.accept(FRANK, &f.grant(CONTACT_REQUEST_CREDITS))),
        "platform.timeout"
    );
    assert_eq!(f.eligibility(FRANK).unwrap(), Eligibility::PendingIncoming);
    f.net.landed.store(true, Ordering::SeqCst);
    assert_eq!(
        f.accept(FRANK, &f.grant(CONTACT_REQUEST_CREDITS)).unwrap(),
        RequestOutcome::Established {
            request: "9000".into()
        }
    );
    assert_eq!(f.eligibility(FRANK).unwrap(), Eligibility::AlreadyContact);
}

/// "Accept and pay" (E0-04 §16 test row): the accept runs as a call of the
/// lease, so however long it takes the payment's `prepare` still finds the
/// Spend part.
#[test]
fn accept_and_pay_keeps_its_spend_part_across_the_accept() {
    let f = Fixture::new(u64::MAX / 2);
    let lease_id = f.flow(
        FlowKind::AcceptAndPay,
        vec![f.grant(CONTACT_REQUEST_CREDITS), f.spend_grant(100_000)],
    );
    let running = Arc::new(AtomicBool::new(false));
    let (seen, s) = (Arc::clone(&running), Arc::clone(&f.s));
    *f.net.during.lock().unwrap() = Some(Box::new(move || {
        let views = s.leases().unwrap();
        seen.store(views.iter().any(|v| v.call_running), Ordering::SeqCst);
    }));
    f.accept(FRANK, &lease_id).unwrap();
    assert!(
        running.load(Ordering::SeqCst),
        "the accept ran as a lease call"
    );
    let lease = f.s.lease_for(&f.wallet, &lease_id).unwrap().unwrap();
    assert!(lease.has_spend());
    lease.check_tx_signer(BudgetPurpose::Spend).unwrap();
}

/// A document flow's key is one that may sign its DashPay document now, as
/// platform-wallet picks one (D22): a key bound to another document type,
/// or expired, is passed over, and a key with no limits comes first. The
/// key upgrade's master is bound by no document.
#[test]
fn a_document_key_may_sign_its_document() {
    use dpp::identity::identity_public_key::contract_bounds::ContractBounds;
    use dpp::identity::identity_public_key::v1::IdentityPublicKeyV1;
    use dpp::system_data_contracts::dashpay_contract;
    let to = |document: &str| ContractBounds::SingleContractDocumentType {
        id: dashpay_contract::ID,
        document_type_name: document.into(),
    };
    let v0 = |k: &IdentityPublicKey| match k {
        IdentityPublicKey::V0(k) => k.clone(),
        IdentityPublicKey::V1(_) => unreachable!(),
    };
    let bound = |k: &IdentityPublicKey, b: ContractBounds| {
        IdentityPublicKey::V0(IdentityPublicKeyV0 {
            contract_bounds: Some(b),
            ..v0(k)
        })
    };
    let expiring = |k: &IdentityPublicKey, at: u64| {
        IdentityPublicKey::V1(IdentityPublicKeyV1::from_v0_with_limits(
            v0(k),
            None,
            Some(at),
        ))
    };
    let first = |keys: &BTreeMap<KeyID, IdentityPublicKey>, flow| {
        let me = identity(ME, keys.clone(), 0);
        flow_keys(flow, &me, &[], |_| true).map_err(|e| e.code())
    };
    let document_flows = [
        FlowKind::ContactRequest,
        FlowKind::Accept,
        FlowKind::AcceptAndPay,
        FlowKind::PrivateDetails,
        FlowKind::ProfileEdit,
    ];
    for (document, takes) in [
        ("contactRequest", &document_flows[..3]),
        ("contactInfo", &document_flows[3..4]),
        ("profile", &document_flows[4..]),
    ] {
        let mut set = keys(true);
        set.insert(1, bound(&set[&1], to(document)));
        for flow in document_flows {
            let want = if takes.contains(&flow) { 1 } else { 2 };
            assert_eq!(first(&set, flow), Ok(vec![want]), "{document} {flow:?}");
        }
    }
    let mut set = keys(true);
    set.insert(1, expiring(&set[&1], 1));
    for flow in document_flows {
        assert_eq!(first(&set, flow), Ok(vec![2]), "expired {flow:?}");
    }
    set.insert(1, expiring(&keys(true)[&1], u64::MAX));
    for flow in document_flows {
        assert_eq!(first(&set, flow), Ok(vec![2]), "limited {flow:?}");
    }
    let budget = IdentityPublicKeyV1::from_v0_with_limits(v0(&keys(true)[&1]), Some(1_000), None);
    let mut budgeted = keys(true);
    budgeted.insert(1, IdentityPublicKey::V1(budget));
    let group = ContractBounds::ContractGroup {
        id: dashpay_contract::ID,
    };
    let mut grouped = keys(true);
    grouped.insert(1, bound(&grouped[&1], group));
    for flow in document_flows {
        assert_eq!(first(&budgeted, flow), Ok(vec![2]), "budget {flow:?}");
        assert_eq!(first(&grouped, flow), Ok(vec![2]), "group-bound {flow:?}");
    }
    set.insert(2, bound(&set[&2], to("contactInfo")));
    assert_eq!(first(&set, FlowKind::ContactRequest), Ok(vec![1]));
    set.insert(1, expiring(&keys(true)[&1], 1));
    assert_eq!(
        first(&set, FlowKind::ContactRequest),
        Err("identity.keys_missing")
    );
    // The master signs an IdentityUpdate; no document bounds it.
    let mut set = keys(true);
    set.insert(0, bound(&set[&0], to("contactInfo")));
    assert_eq!(first(&set, FlowKind::EnableDashPayKeys), Ok(vec![0]));
}

/// Each flow's signer signs with its transition's keys only: a contact
/// request never with the master key, a key upgrade with the master and
/// the added keys.
#[test]
fn each_flow_signs_with_its_own_keys_only() {
    let f = Fixture::new(0);
    let lease_of = |flow| {
        let id = f.flow(flow, vec![f.grant(KEY_UPDATE_CREDITS)]);
        f.s.lease_for(&f.wallet, &id).unwrap().unwrap()
    };
    let permit = |lease: &Lease| lease.call_permit("test", None).unwrap();
    let request = lease_of(FlowKind::ContactRequest);
    // Our identity's real keys at index 0.
    let unrestricted = request.identity_signer(&[0]).unwrap();
    let real = f
        .engine
        .block_on(unrestricted.derive_public_keys(0, &registration_specs()))
        .unwrap();
    let me = identity(ME, real.clone(), 0);
    let sign = |signer: &VaultIdentitySigner, k: KeyID| {
        f.engine
            .block_on(signer.sign(&real[&k], b"transition"))
            .map(|_| ())
            .map_err(|e| e.to_string())
    };
    // The vault could sign with the master key; the flow's signer refuses.
    sign(&unrestricted, 0).unwrap();
    let doc_permit = permit(&request);
    let doc = flow_signer(&doc_permit, 0, &me, &[]).unwrap();
    assert!(!doc.can_sign_with(&real[&0]));
    let refused = sign(&doc, 0).unwrap_err().to_string();
    assert!(
        refused.contains("not a key this flow signs with"),
        "{refused}"
    );
    assert!(doc.can_sign_with(&real[&1]));
    sign(&doc, 1).unwrap();
    assert!(sign(&doc, 4).is_err(), "the DashPay keys only do ECDH");
    let document_key = flow_keys(FlowKind::ContactRequest, &me, &[], |_| true).unwrap();
    for flow in [
        FlowKind::Accept,
        FlowKind::AcceptAndPay,
        FlowKind::PrivateDetails,
        FlowKind::ProfileEdit,
    ] {
        let keys = flow_keys(flow, &me, &[], |_| true).unwrap();
        assert_eq!(keys, document_key, "{flow:?}");
    }

    let upgrade_permit = permit(&lease_of(FlowKind::EnableDashPayKeys));
    let upgrade = flow_signer(&upgrade_permit, 0, &me, &[4, 5]).unwrap();
    sign(&upgrade, 0).unwrap();
    sign(&upgrade, 4).unwrap();
    assert!(sign(&upgrade, 1).is_err() && sign(&upgrade, 2).is_err());

    let other = lease_of(FlowKind::NameRegistration);
    assert_eq!(
        flow_signer(&permit(&other), 0, &me, &[])
            .unwrap_err()
            .code(),
        "platform.grant_invalid"
    );
    // No HIGH or CRITICAL key: nothing to sign a document with.
    let master_only = identity(ME, real.into_iter().filter(|(k, _)| *k == 0).collect(), 0);
    assert_eq!(
        flow_keys(FlowKind::ContactRequest, &master_only, &[], |_| true)
            .unwrap_err()
            .code(),
        "identity.keys_missing"
    );
}

/// The upgrade adds the missing pair after the highest id, against the
/// quote, and is a no-op once the keys are there.
#[test]
fn enable_dashpay_keys_adds_the_missing_pair_once() {
    let quote = KEY_UPDATE_CREDITS;
    let f = Fixture::with_keys(keys(false), quote);
    assert_eq!(f.eligibility(BOB).unwrap(), Eligibility::NoDashPayKeys);
    let short = f.grant(quote - 1);
    assert_eq!(
        Fixture::code(f.enable_keys(&short)),
        "platform.grant_exceeded"
    );
    let wrong = f.flow(FlowKind::ContactRequest, vec![f.grant(quote)]);
    assert_eq!(
        Fixture::code(f.enable_keys(&wrong)),
        "platform.grant_invalid"
    );
    assert!(f.unused(&short));
    assert_eq!(f.net.writes(), 0);

    let grant = f.grant(quote);
    f.enable_keys(&grant).unwrap();
    let me = f.me();
    let added: Vec<(KeyID, Purpose)> = (me.public_keys().values())
        .filter(|k| k.id() >= 4)
        .map(|k| (k.id(), k.purpose()))
        .collect();
    assert_eq!(added, [(4, Purpose::ENCRYPTION), (5, Purpose::DECRYPTION)]);
    // Derived through the permit's signer as registration derives them.
    let registered = vault_keys(&f.engine, &f.s, f.wallet, keys(true));
    for id in [4, 5] {
        assert_eq!(
            me.public_keys()[&id].data(),
            registered[&id].data(),
            "key {id}"
        );
    }
    assert_eq!(
        me.balance(),
        quote - f.net.fee,
        "the library's copy refreshed"
    );
    assert_eq!(f.eligibility(BOB).unwrap(), Eligibility::Ok);

    // Nothing missing: nothing sent, the grant left.
    let again = f.grant(quote);
    f.enable_keys(&again).unwrap();
    assert!(f.unused(&again));
    assert_eq!(f.net.writes(), 1);

    let g = Fixture::with_keys(keys(false), quote - 1);
    let grant = g.grant(quote);
    assert_eq!(
        Fixture::code(g.enable_keys(&grant)),
        "platform.insufficient_credits"
    );
    assert!(g.unused(&grant));
}

/// An upgrade whose write failed but whose keys are on Platform is done;
/// one that did not land is the write's error.
#[test]
fn a_failed_upgrade_is_read_back() {
    let f = Fixture::with_keys(keys(false), u64::MAX / 2);
    *f.net.fails.lock().unwrap() = Some(PlatformError::Timeout);
    assert_eq!(
        Fixture::code(f.enable_keys(&f.grant(u64::MAX))),
        "platform.timeout"
    );
    assert_eq!(f.eligibility(BOB).unwrap(), Eligibility::NoDashPayKeys);
    f.net.landed.store(true, Ordering::SeqCst);
    f.enable_keys(&f.grant(u64::MAX)).unwrap();
    assert_eq!(f.eligibility(BOB).unwrap(), Eligibility::Ok);
}

/// A send, an accept or a key upgrade whose wait ends unconfirmed (the
/// SDK's `StateTransitionResultUnconfirmed`, as the library hands it back)
/// and that the read-back does not find is `platform.broadcast_unknown`,
/// not `internal` nor a timeout the user is asked to try again: it may
/// still land. Its lease paid for its one write.
#[test]
fn an_unconfirmed_write_is_unknown() {
    let unconfirmed = || {
        PlatformError::from(platform_wallet::PlatformWalletError::Sdk(
            dash_sdk::Error::StateTransitionResultUnconfirmed(Box::new(
                dash_sdk::Error::TimeoutReached(Duration::from_secs(1), "wait".into()),
            )),
        ))
    };
    let f = Fixture::new(u64::MAX / 2);
    *f.net.fails.lock().unwrap() = Some(unconfirmed());
    let lease = f.flow(
        FlowKind::ContactRequest,
        vec![f.grant(CONTACT_REQUEST_CREDITS)],
    );
    assert_eq!(
        Fixture::code(f.send(BOB, &lease)),
        "platform.broadcast_unknown"
    );
    assert_eq!(
        Fixture::code(f.accept(FRANK, &f.grant(CONTACT_REQUEST_CREDITS))),
        "platform.broadcast_unknown"
    );
    assert_eq!(f.net.writes(), 2);
    *f.net.fails.lock().unwrap() = None;
    assert_eq!(
        Fixture::code(f.send(BOB, &lease)),
        "platform.grant_exceeded"
    );

    let g = Fixture::with_keys(keys(false), u64::MAX / 2);
    *g.net.fails.lock().unwrap() = Some(unconfirmed());
    assert_eq!(
        Fixture::code(g.enable_keys(&g.grant(u64::MAX))),
        "platform.broadcast_unknown"
    );
    assert_eq!(g.eligibility(BOB).unwrap(), Eligibility::NoDashPayKeys);
}

/// One write of an identity at a time, whatever the feature: a send waits
/// for the identity's write lock, which names.rs takes too.
#[test]
fn a_write_waits_for_the_identity_write_lock() {
    let f = Fixture::new(u64::MAX / 2);
    let grant = f.grant(CONTACT_REQUEST_CREDITS);
    let locks = identity_locks(f.wallet, id(ME));
    let held = f.engine.block_on(locks.write.lock());
    let (net, dp, wallet_id) = (Arc::clone(&f.net), f.s.dashpay(f.wallet), f.wallet);
    let sending = f.s.rt.spawn(async move {
        dp.on_wallet(move |s, _, w| async move {
            send(
                &*net,
                &s,
                &w,
                wallet_id,
                (b58(ME), b58(BOB), None),
                grant,
                &[FlowKind::ContactRequest],
            )
            .await
        })
        .await
    });
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(f.net.writes(), 0, "the send waits for the lock");
    drop(held);
    assert!(f.engine.block_on(sending).unwrap().is_ok());
    assert_eq!(f.net.writes(), 1);
}

/// The dashpay sync passes `dp` has seen finish.
pub(crate) fn passes(dp: &crate::platform::DashPay) -> Option<u64> {
    let status = dp.sync_status().ok()?;
    let pass = status
        .loops
        .iter()
        .find(|l| l.sync_loop == SyncLoop::DashPaySync)?;
    pass.last_run_at
}

pub(crate) fn wait_until(what: &str, timeout: Duration, mut done: impl FnMut() -> bool) {
    let started = std::time::Instant::now();
    while !done() {
        assert!(started.elapsed() < timeout, "no {what} within {timeout:?}");
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// DP2-02's acceptance on the public testnet (T2), with wallets A and C of
/// the fixture (DW_DP202_TESTNET_FIXTURE: `A.mnemonic`, `C.mnemonic`).
/// C's identity was registered without DashPay keys: the first run enables
/// them (charged ≤ quote, measured as the proved balance before less after,
/// DEC-195), sends A a request, A ignores and unignores C, accepts, and both
/// see the contact within 2 passes. Later runs find the keys and the
/// contact there: the upgrade is "already enabled: Ok, nothing sent", and
/// the contact is checked both ways. Prints the T2 numbers.
#[test]
#[ignore = "public testnet; set DW_DP202_TESTNET_FIXTURE"]
fn t2_testnet_requests() {
    use super::super::recovery_tests;
    use crate::{DashNetwork, ImportOptions, SessionOptions};
    use zeroize::Zeroizing;

    let fixture = std::path::PathBuf::from(
        std::env::var("DW_DP202_TESTNET_FIXTURE").expect("DW_DP202_TESTNET_FIXTURE"),
    );
    let meta: serde_json::Value =
        serde_json::from_slice(&std::fs::read(fixture.join("fixture.json")).unwrap()).unwrap();
    let birth = meta["funding"]["birth_height_hint"].as_u64().unwrap() as u32;
    let a_id = meta["A"]["identity_id"].as_str().unwrap().to_owned();

    let dir = dw_testutil::private_tempdir();
    let engine = recovery_tests::engine(dir.path());
    let s = engine
        .block_on(engine.open_network(DashNetwork::Testnet, SessionOptions::default()))
        .unwrap();
    engine.block_on(s.vault_op(|v| v.create(None))).unwrap();
    let import = |who: &str| {
        let phrase = Zeroizing::new(
            std::fs::read_to_string(fixture.join(format!("{who}.mnemonic"))).unwrap(),
        );
        let options = ImportOptions {
            birth_height: Some(birth),
            ..ImportOptions::default()
        };
        let words = Zeroizing::new(phrase.trim().as_bytes().to_vec());
        engine
            .block_on(s.import_wallet(words, Zeroizing::new(Vec::new()), options))
            .unwrap()
    };
    let (a, c) = (import("A"), import("C"));
    engine.block_on(s.start_spv()).unwrap();
    let (dp_a, dp_c) = (s.dashpay(a), s.dashpay(c));
    let mut c_id = String::new();
    wait_until("C's identity", Duration::from_secs(180), || {
        let found = dp_c.identities().unwrap_or_default();
        found.first().map(|i| c_id = i.identity.clone()).is_some()
    });
    wait_until("A's identity", Duration::from_secs(180), || {
        dp_a.identities()
            .is_ok_and(|ids| ids.iter().any(|i| i.identity == a_id))
    });
    eprintln!("C is {c_id}");
    // A fresh engine learns each wallet's requests and contacts in its
    // first DashPay pass.
    wait_until(
        "a DashPay pass of A and C",
        Duration::from_secs(180),
        || passes(&dp_a).is_some() && passes(&dp_c).is_some(),
    );

    let grant = |wallet: WalletId, max_credits: u64| platform_grant(&s, wallet, max_credits);
    let unused = |wallet: WalletId, grant: &str| grant_unused(&s, wallet, grant);
    let net = SdkRequests(s.manager().unwrap().sdk_arc());
    let balance = |id: &str| {
        let id = Identifier::from_string(id, Encoding::Base58).unwrap();
        engine.block_on(net.balance(id)).unwrap().unwrap()
    };
    let charged = |what: &str, quote: u64, before: u64, after: u64| {
        let charged = before.checked_sub(after).expect("the balance grew");
        eprintln!("T2 {what}: quote {quote} before {before} after {after} charged {charged}");
        assert!(
            charged <= quote,
            "{what} charged {charged} over its quote {quote}"
        );
        assert!(charged > 0, "{what} charged nothing");
    };
    let eligibility = |dp: &crate::platform::DashPay, me: &str, them: &str| {
        engine
            .block_on(dp.eligibility(me.into(), them.into()))
            .unwrap()
    };

    // 1. The key upgrade, refused before any prompt until it is done.
    if eligibility(&dp_c, &c_id, &a_id) == Eligibility::NoDashPayKeys {
        let before = balance(&c_id);
        let g = grant(c, KEY_UPDATE_CREDITS);
        engine
            .block_on(dp_c.enable_dashpay_keys(c_id.clone(), g.clone()))
            .unwrap();
        charged(
            "enable_dashpay_keys",
            KEY_UPDATE_CREDITS,
            before,
            balance(&c_id),
        );
        assert!(!unused(c, &g));
    }
    let before = balance(&c_id);
    let g = grant(c, KEY_UPDATE_CREDITS);
    engine
        .block_on(dp_c.enable_dashpay_keys(c_id.clone(), g.clone()))
        .unwrap();
    assert!(unused(c, &g), "already enabled: Ok, nothing sent");
    assert_eq!(balance(&c_id), before);
    eprintln!("T2 enable_dashpay_keys again: already enabled, nothing sent");

    match eligibility(&dp_c, &c_id, &a_id) {
        Eligibility::AlreadyContact => {
            assert_eq!(
                eligibility(&dp_a, &a_id, &c_id),
                Eligibility::AlreadyContact
            );
            eprintln!("T2 rerun: C and A are contacts both ways; nothing sent");
            return;
        }
        Eligibility::Ok => {}
        other => panic!("C → A is {other:?}: finish or reset the fixture by hand"),
    }

    // 2. C asks A.
    let before = balance(&c_id);
    let sent = engine
        .block_on(dp_c.send_request(
            c_id.clone(),
            a_id.clone(),
            None,
            None,
            grant(c, CONTACT_REQUEST_CREDITS),
        ))
        .unwrap();
    charged(
        "send_request",
        CONTACT_REQUEST_CREDITS,
        before,
        balance(&c_id),
    );
    assert!(matches!(sent, RequestOutcome::Pending { .. }), "{sent:?}");
    assert_eq!(
        eligibility(&dp_c, &c_id, &a_id),
        Eligibility::PendingOutgoing
    );

    // 3. A sees it, ignores C, unignores, and sees it again.
    wait_until("C's request at A", Duration::from_secs(300), || {
        eligibility(&dp_a, &a_id, &c_id) == Eligibility::PendingIncoming
    });
    engine
        .block_on(dp_a.ignore(a_id.clone(), c_id.clone()))
        .unwrap();
    assert_eq!(eligibility(&dp_a, &a_id, &c_id), Eligibility::Ok);
    engine
        .block_on(dp_a.unignore(a_id.clone(), c_id.clone()))
        .unwrap();
    wait_until("C's request at A again", Duration::from_secs(300), || {
        eligibility(&dp_a, &a_id, &c_id) == Eligibility::PendingIncoming
    });

    // 4. A accepts; both see the contact within 2 passes.
    let before = balance(&a_id);
    let accepted = engine
        .block_on(dp_a.accept_request(
            a_id.clone(),
            c_id.clone(),
            grant(a, CONTACT_REQUEST_CREDITS),
        ))
        .unwrap();
    charged(
        "accept_request",
        CONTACT_REQUEST_CREDITS,
        before,
        balance(&a_id),
    );
    assert!(
        matches!(accepted, RequestOutcome::Established { .. }),
        "{accepted:?}"
    );
    let start = (passes(&dp_a), passes(&dp_c));
    let mut seen = (0, 0);
    let mut last = start;
    wait_until("the contact at A and C", Duration::from_secs(300), || {
        let now = (passes(&dp_a), passes(&dp_c));
        seen.0 += usize::from(now.0 != last.0);
        seen.1 += usize::from(now.1 != last.1);
        last = now;
        assert!(
            seen.0 <= 2 && seen.1 <= 2,
            "not established within 2 passes"
        );
        eligibility(&dp_a, &a_id, &c_id) == Eligibility::AlreadyContact
            && eligibility(&dp_c, &c_id, &a_id) == Eligibility::AlreadyContact
    });
    eprintln!("T2 established after {seen:?} passes (A, C)");
    engine.block_on(engine.shutdown()).unwrap();
}

#[cfg(unix)]
#[path = "requests_tests/kill9.rs"]
pub(crate) mod kill9;

/// The contract vector of `dashpay_accept_request`'s grant rules (U-07, Sol
/// r1 #3), in the step language `apps/desktop/src/fixture/accept.test.ts`
/// replays against the fixture backend. Each case runs on a fresh
/// [`Fixture`]; the file is compared with what the engine does here, and
/// `DW_UPDATE_VECTORS=1` rewrites it.
mod accept_vectors {
    use dw_vault::UnlockScope;
    use serde_json::{Value, json};

    use super::super::super::flows::{LeaseStateView, LeaseView, RevokeCause};
    use super::*;

    const REGENERATE: &str = "DW_UPDATE_VECTORS=1 cargo test -p dw-engine accept_grant_vectors";
    /// What the fake Platform stamps on the request Frank sent and on the
    /// reverse request an accept writes (`FakeRequests::accept`).
    const INCOMING_CREATED_AT: &str = "3000";
    const ACCEPT_CREATED_AT: &str = "8500";
    const UNKNOWN_VAULT: &str = "0123456789abcdef0123456789abcdef";
    const UNKNOWN_LEASE: &str = "lease-0123456789abcdef0123456789abcdef";
    const OTHER_WALLET: [u8; 32] = [0xee; 32];
    /// The vault's passphrase: every case runs on an encrypted vault,
    /// unlocked, as the fixture backend's world (`FIXTURE_PASSPHRASE`).
    const PASSPHRASE: &[u8] = b"demo";

    fn path() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../apps/desktop/src/fixture/vectors/accept.json")
    }

    fn purpose_name(p: BudgetPurpose) -> &'static str {
        match p {
            BudgetPurpose::Funding => "funding",
            BudgetPurpose::Credits => "credits",
            BudgetPurpose::Spend => "spend",
            BudgetPurpose::Crypto => "crypto",
            BudgetPurpose::Masternode => "masternode",
            BudgetPurpose::Voting => "voting",
        }
    }

    /// dw-app's `ErrorData` for `e`, written out by hand (dw-engine cannot
    /// build an `AppError`). dw-app's `accept_vector_errors_are_dw_apps`
    /// converts the same values and checks every error recorded here.
    fn data(e: &ContactError) -> Value {
        use PlatformError as P;
        match e {
            ContactError::Ineligible {
                reason: Eligibility::NoDashPayKeys,
            } => json!({ "kind": "ineligible", "reason": "noDashPayKeys" }),
            ContactError::IsSelf | ContactError::AlreadyContact => Value::Null,
            ContactError::Platform(p) => match p {
                P::GrantInvalid
                | P::LeaseExpired
                | P::InvalidArgument { .. }
                | P::SignerUnavailable => Value::Null,
                P::InsufficientCredits { needed, available } => json!({
                    "kind": "credits",
                    "needed": needed.to_string(),
                    "available": available.to_string(),
                }),
                P::GrantExceeded {
                    purpose,
                    needed,
                    remaining,
                } => json!({
                    "kind": "budget",
                    "purpose": purpose_name(*purpose),
                    "needed": needed.to_string(),
                    "remaining": remaining.to_string(),
                }),
                P::NeedsGrant { purpose } => {
                    json!({ "kind": "needsGrant", "purpose": purpose_name(*purpose) })
                }
                P::LeaseRevoked { cause } => {
                    json!({ "kind": "revoked", "cause": cause_name(*cause) })
                }
                other => panic!("no vector data mapping for {other:?}: add one"),
            },
            other => panic!("no vector data mapping for {other:?}: add one"),
        }
    }

    fn cause_name(c: RevokeCause) -> &'static str {
        match c {
            RevokeCause::Lock => "lock",
            RevokeCause::Close => "close",
            RevokeCause::PassphraseChange => "passphraseChange",
            RevokeCause::WalletRemoved => "walletRemoved",
            RevokeCause::WalletClosed => "walletClosed",
        }
    }

    /// dw-app's `Lease` of `l`, by hand as [`data`], less what depends on
    /// the run (`id`, `walletId`, `keyExpiresInSecs`).
    fn lease_json(l: &LeaseView) -> Value {
        let flow = match l.flow {
            FlowKind::Accept => "accept",
            FlowKind::AcceptAndPay => "acceptAndPay",
            FlowKind::ContactRequest => "contactRequest",
            FlowKind::ProfileEdit => "profileEdit",
            other => panic!("no vector name for {other:?}: add one"),
        };
        let state = match l.state {
            LeaseStateView::Active => json!({ "kind": "active" }),
            LeaseStateView::AwaitingProof => json!({ "kind": "awaitingProof" }),
            LeaseStateView::Parked { .. } => json!({ "kind": "parked" }),
            LeaseStateView::NeedsGrant => json!({ "kind": "needsGrant" }),
            LeaseStateView::Revoked { cause } => {
                json!({ "kind": "revoked", "cause": cause_name(cause) })
            }
            LeaseStateView::Ended => json!({ "kind": "ended" }),
        };
        let budgets: Vec<Value> = (l.budgets.iter())
            .map(|b| {
                json!({
                    "purpose": purpose_name(b.purpose),
                    "ceiling": b.ceiling.to_string(),
                    "spent": b.spent.to_string(),
                })
            })
            .collect();
        json!({
            "flow": flow,
            "state": state,
            "ownKey": l.own_key,
            "fundsCommitted": l.funds_committed,
            "budgets": budgets,
            "inFlight": l.in_flight,
            "callRunning": l.call_running,
        })
    }

    fn result<T>(r: Result<T, ContactError>, ok: impl FnOnce(T) -> Value) -> Value {
        match r {
            Ok(v) => json!({ "ok": ok(v) }),
            Err(e) => json!({ "error": { "code": e.code(), "data": data(&e) } }),
        }
    }

    fn flow_kind(name: &str) -> FlowKind {
        match name {
            "accept" => FlowKind::Accept,
            "acceptAndPay" => FlowKind::AcceptAndPay,
            "contactRequest" => FlowKind::ContactRequest,
            "profileEdit" => FlowKind::ProfileEdit,
            other => panic!("unknown flow {other}"),
        }
    }

    fn who(name: &str) -> u8 {
        match name {
            "incoming" => FRANK,
            "self" => ME,
            "contact" => ERIN,
            "stranger" => BOB,
            other => panic!("unknown party {other}"),
        }
    }

    /// Runs one case's steps; returns each step's result. `ids[i]` is the
    /// grant or lease id step `i` returned.
    fn run(case: &Value) -> Vec<Value> {
        let balance = case["balance"]
            .as_str()
            .map_or(u64::MAX / 2, |b| b.parse().unwrap());
        let f = if case["dashpayKeys"] == json!(false) {
            Fixture::with_keys(keys(false), balance)
        } else {
            Fixture::new(balance)
        };
        // Through the session, so its leases see the epoch the encryption
        // ends.
        let encrypt = f.s.vault_op(|v| {
            let change = v.authorize(GrantPurpose::ChangeCredential, None, Credential::None)?;
            v.encrypt(PASSPHRASE, &change.id)?;
            v.unlock(PASSPHRASE, UnlockScope::Full)
        });
        f.engine.block_on(encrypt).unwrap();
        let vault = f.s.vault.clone();
        let mut events_seen = f.events.0.lock().unwrap().len();
        // The harness's own lease (`vault_keys`) is no lease of the case.
        let before: Vec<String> = (f.s.leases().unwrap().into_iter()).map(|l| l.id).collect();
        let mut ids: Vec<Option<String>> = Vec::new();
        let mut results = Vec::new();
        let id_of = |ids: &[Option<String>], r: &Value| -> String {
            match r {
                Value::Number(n) => ids[n.as_u64().unwrap() as usize].clone().unwrap(),
                Value::String(s) if s == "unknownVault" => UNKNOWN_VAULT.into(),
                Value::String(s) if s == "unknownLease" => UNKNOWN_LEASE.into(),
                Value::String(s) if s.is_empty() => String::new(),
                other => panic!("bad grant ref {other}"),
            }
        };
        for step in case["steps"].as_array().unwrap() {
            let (name, arg) = step.as_object().unwrap().iter().next().unwrap();
            let mut id = None;
            let r = match name.as_str() {
                "authorize" => {
                    let purpose = match arg["purpose"].as_str().unwrap() {
                        "platformOp" => GrantPurpose::PlatformOp {
                            max_duffs: 0,
                            max_credits: arg["maxCredits"].as_str().unwrap().parse().unwrap(),
                        },
                        "spend" => GrantPurpose::Spend {
                            max_duffs: arg["maxDuffs"].as_u64().unwrap(),
                        },
                        other => panic!("unknown purpose {other}"),
                    };
                    let wallet = match arg["wallet"].as_str().unwrap() {
                        "own" => f.wallet.0,
                        "other" => OTHER_WALLET,
                        other => panic!("unknown wallet {other}"),
                    };
                    let credential = Credential::Passphrase(PASSPHRASE);
                    let g = (vault.authorize(purpose, Some(&wallet), credential))
                        .unwrap()
                        .id;
                    assert!(g.len() == 32 && g.bytes().all(|b| b.is_ascii_hexdigit()));
                    id = Some(g);
                    json!({ "ok": "grant" })
                }
                "beginFlow" => {
                    let grants = (arg["grants"].as_array().unwrap().iter())
                        .map(|r| id_of(&ids, r))
                        .collect();
                    let kind = flow_kind(arg["flow"].as_str().unwrap());
                    let begun = f
                        .engine
                        .block_on(f.s.begin_flow(f.wallet, kind, grants, None));
                    result(begun.map_err(ContactError::from), |lease| {
                        assert!(lease.starts_with("lease-") && lease.len() == 38);
                        id = Some(lease);
                        json!("lease")
                    })
                }
                "endFlow" => {
                    let ended = f.s.end_flow(id_of(&ids, arg));
                    result(ended.map_err(ContactError::from), |()| Value::Null)
                }
                "accept" => {
                    let from = who(arg["from"].as_str().unwrap());
                    result(f.accept(from, &id_of(&ids, &arg["grant"])), |o| match o {
                        RequestOutcome::Established { request } => {
                            json!({ "kind": "established", "request": request })
                        }
                        RequestOutcome::Pending { request } => {
                            json!({ "kind": "pending", "request": request })
                        }
                    })
                }
                "credits" => {
                    let lease = id_of(&ids, arg);
                    let lease = f.s.lease_for(&f.wallet, &lease).unwrap().unwrap();
                    let view = lease.view().unwrap();
                    let b = (view.budgets.iter())
                        .find(|b| b.purpose == BudgetPurpose::Credits)
                        .unwrap();
                    json!({ "ok": { "ceiling": b.ceiling.to_string(), "spent": b.spent.to_string() } })
                }
                "lock" => {
                    f.engine.block_on(f.s.lock_vault()).unwrap();
                    json!({ "ok": null })
                }
                "unlock" => {
                    let unlock = f.s.vault_op(|v| v.unlock(PASSPHRASE, UnlockScope::Full));
                    f.engine.block_on(unlock).unwrap();
                    json!({ "ok": null })
                }
                // Every lease `leases` lists, in a stable order.
                "leases" => {
                    let mut leases: Vec<Value> = (f.s.leases().unwrap().iter())
                        .filter(|l| !before.contains(&l.id))
                        .map(lease_json)
                        .collect();
                    leases.sort_by_key(Value::to_string);
                    json!({ "ok": leases })
                }
                // The `leaseChanged` events since the case began or the last
                // `leaseEvents` step, in order.
                "leaseEvents" => {
                    let events = f.events.0.lock().unwrap();
                    let changed: Vec<Value> = (events[events_seen..].iter())
                        .filter_map(|e| match e {
                            crate::EngineEvent::LeaseChanged { lease, .. }
                                if !before.contains(&lease.id) =>
                            {
                                Some(lease_json(lease))
                            }
                            _ => None,
                        })
                        .collect();
                    events_seen = events.len();
                    json!({ "ok": changed })
                }
                other => panic!("unknown step {other}"),
            };
            ids.push(id);
            results.push(r);
        }
        results
    }

    fn authorize(max_credits: u64) -> Value {
        json!({ "authorize": { "purpose": "platformOp", "maxCredits": max_credits.to_string(), "wallet": "own" } })
    }

    fn accept(from: &str, grant: Value) -> Value {
        json!({ "accept": { "from": from, "grant": grant } })
    }

    fn lock() -> Value {
        json!({ "lock": null })
    }

    fn unlock() -> Value {
        json!({ "unlock": null })
    }

    fn begin(flow: &str, grants: &[usize]) -> Value {
        json!({ "beginFlow": { "flow": flow, "grants": grants } })
    }

    /// Each case: its `name`, its `steps`, and optionally our identity's
    /// credit `balance` and `dashpayKeys: false`.
    fn cases() -> Vec<Value> {
        let q = CONTACT_REQUEST_CREDITS;
        let spend = json!({ "authorize": { "purpose": "spend", "maxDuffs": 100_000_000, "wallet": "own" } });
        let other = json!({ "authorize": { "purpose": "platformOp", "maxCredits": q.to_string(), "wallet": "other" } });
        let case = |name: &str, steps: Vec<Value>| json!({ "name": name, "steps": steps });
        let mut low = case(
            "an identity below the quote is refused before the grant, which stays unused",
            vec![
                authorize(q),
                accept("incoming", json!(0)),
                begin("accept", &[0]),
            ],
        );
        low["balance"] = json!((q - 1).to_string());
        let mut keyless = case(
            "an identity without DashPay keys is refused before the grant, which stays unused",
            vec![
                authorize(q),
                accept("incoming", json!(0)),
                begin("accept", &[0]),
            ],
        );
        keyless["dashpayKeys"] = json!(false);
        vec![
            case("a missing grant", vec![accept("incoming", json!(""))]),
            case(
                "an unknown vault grant",
                vec![accept("incoming", json!("unknownVault"))],
            ),
            case(
                "an unknown lease",
                vec![accept("incoming", json!("unknownLease"))],
            ),
            case(
                "a vault grant a flow already redeemed",
                vec![
                    authorize(q),
                    begin("contactRequest", &[0]),
                    accept("incoming", json!(0)),
                    begin("accept", &[0]),
                ],
            ),
            case(
                "a spend grant, for the accept or its lease",
                vec![
                    spend.clone(),
                    accept("incoming", json!(0)),
                    begin("accept", &[0]),
                ],
            ),
            case(
                "another wallet's grant",
                vec![other, accept("incoming", json!(0)), begin("accept", &[0])],
            ),
            case(
                "a vault grant below the quote stays unused",
                vec![
                    authorize(q - 1),
                    accept("incoming", json!(0)),
                    begin("accept", &[0]),
                    accept("incoming", json!(2)),
                    authorize(q),
                    accept("incoming", json!(4)),
                ],
            ),
            case(
                "a lease of another flow is refused and not charged",
                vec![
                    authorize(q),
                    begin("contactRequest", &[0]),
                    accept("incoming", json!(1)),
                    json!({ "credits": 1 }),
                ],
            ),
            case(
                "a lease without credits",
                vec![
                    authorize(0),
                    begin("accept", &[0]),
                    accept("incoming", json!(1)),
                ],
            ),
            case(
                "an ended lease",
                vec![
                    authorize(q),
                    begin("accept", &[0]),
                    json!({ "endFlow": 1 }),
                    accept("incoming", json!(1)),
                ],
            ),
            case(
                "refusals before the grant keep it",
                vec![
                    authorize(q),
                    accept("self", json!(0)),
                    accept("contact", json!(0)),
                    accept("stranger", json!(0)),
                    accept("incoming", json!(0)),
                ],
            ),
            low,
            keyless,
            case(
                "a vault grant establishes once and is spent",
                vec![
                    authorize(q),
                    accept("incoming", json!(0)),
                    accept("incoming", json!(0)),
                    begin("accept", &[0]),
                ],
            ),
            case(
                "an accept lease establishes and is charged the quote",
                vec![
                    authorize(q),
                    begin("accept", &[0]),
                    accept("incoming", json!(1)),
                    json!({ "credits": 1 }),
                    json!({ "endFlow": 1 }),
                    json!({ "leases": null }),
                    json!({ "leaseEvents": null }),
                ],
            ),
            case(
                "a vault-grant accept runs under a one-shot accept lease",
                vec![
                    authorize(q),
                    json!({ "leaseEvents": null }),
                    accept("incoming", json!(0)),
                    json!({ "leases": null }),
                    json!({ "leaseEvents": null }),
                ],
            ),
            case(
                "a lock revokes the grants issued before it",
                vec![
                    authorize(q),
                    lock(),
                    unlock(),
                    accept("incoming", json!(0)),
                    begin("accept", &[0]),
                ],
            ),
            case(
                "a grant issued before a lock, used while locked",
                vec![
                    authorize(q),
                    lock(),
                    accept("incoming", json!(0)),
                    begin("accept", &[0]),
                ],
            ),
            case(
                "unknown grants while locked",
                vec![
                    lock(),
                    accept("incoming", json!("")),
                    accept("incoming", json!("unknownVault")),
                    accept("incoming", json!("unknownLease")),
                    json!({ "beginFlow": { "flow": "accept", "grants": ["unknownVault"] } }),
                ],
            ),
            case(
                "a passphrase grant issued while locked carries its key into an accept",
                vec![
                    lock(),
                    authorize(q),
                    accept("incoming", json!(1)),
                    json!({ "leases": null }),
                ],
            ),
            case(
                "a passphrase grant issued while locked carries its key into a lease",
                vec![
                    lock(),
                    authorize(q),
                    begin("accept", &[1]),
                    accept("incoming", json!(2)),
                    json!({ "leases": null }),
                ],
            ),
            case(
                "a lock revokes the grants issued while locked",
                vec![
                    lock(),
                    authorize(q),
                    lock(),
                    accept("incoming", json!(1)),
                    begin("accept", &[1]),
                ],
            ),
            case(
                "an unlock revokes the grants issued while locked",
                vec![lock(), authorize(q), unlock(), accept("incoming", json!(1))],
            ),
            case(
                "an unlock moves a lease begun while locked to needing a grant",
                vec![
                    lock(),
                    authorize(q),
                    begin("accept", &[1]),
                    unlock(),
                    accept("incoming", json!(2)),
                    json!({ "leases": null }),
                ],
            ),
            case(
                "a lock revokes a lease that holds its own key, which keeps the flag",
                vec![
                    lock(),
                    authorize(q),
                    begin("accept", &[1]),
                    lock(),
                    json!({ "leases": null }),
                    accept("incoming", json!(2)),
                ],
            ),
            case(
                "a lock revokes a lease",
                vec![
                    authorize(q),
                    begin("accept", &[0]),
                    lock(),
                    accept("incoming", json!(1)),
                    unlock(),
                    accept("incoming", json!(1)),
                    json!({ "leases": null }),
                ],
            ),
            case(
                "an acceptAndPay lease establishes",
                vec![
                    authorize(q),
                    spend.clone(),
                    begin("acceptAndPay", &[0, 1]),
                    accept("incoming", json!(2)),
                ],
            ),
        ]
    }

    #[test]
    fn accept_grant_vectors() {
        let cases: Vec<Value> = (cases().into_iter())
            .map(|mut case| {
                let results = run(&case);
                case["results"] = Value::Array(results);
                case
            })
            .collect();
        // An accept's `request` is the `$createdAt` (ms, decimal) of the
        // reverse request it writes, not of the request it accepts.
        for case in &cases {
            for r in case["results"].as_array().unwrap() {
                if r["ok"]["kind"] == json!("established") {
                    assert_eq!(r["ok"]["request"], json!(ACCEPT_CREATED_AT));
                }
            }
        }
        let doc = json!({
            "comment": format!(
                "Generated by dw-engine (platform/requests_tests.rs, accept_vectors); do not edit. Regenerate with `{REGENERATE}`. Replayed against the fixture backend by src/fixture/accept.test.ts."
            ),
            "quote": CONTACT_REQUEST_CREDITS.to_string(),
            "unknownVault": UNKNOWN_VAULT,
            "unknownLease": UNKNOWN_LEASE,
            "otherWallet": hex::encode(OTHER_WALLET),
            "request": {
                "rule": "an accept's `request` is the decimal millisecond `$createdAt` of the reverse request it writes, not of the request it accepts",
                "incomingCreatedAt": INCOMING_CREATED_AT,
                "acceptCreatedAt": ACCEPT_CREATED_AT,
            },
            "cases": cases,
        });
        let text = serde_json::to_string_pretty(&doc).unwrap() + "\n";
        let path = path();
        if std::env::var_os("DW_UPDATE_VECTORS").is_some() {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
            return;
        }
        let committed = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("{}: {e}; regenerate with `{REGENERATE}`", path.display()));
        // Parsed, so a CRLF checkout compares equal.
        let committed: Value = serde_json::from_str(&committed).unwrap();
        assert!(
            committed == doc,
            "{} is not what the engine does; regenerate with `{REGENERATE}`",
            path.display()
        );
    }
}

impl Fixture {
    /// Takes the wallet's info out of the manager, leaving its handle
    /// (`wallet_read::gone_tests::detach`).
    pub(crate) fn detach(&self) -> Arc<PlatformWallet> {
        crate::wallet_read::gone_tests::detach(&self.engine, &self.s, self.wallet)
    }
}

/// #263: the contact pair's own read, for a wallet gone from the manager,
/// fails; no panic.
#[test]
fn a_pair_read_of_a_wallet_gone_from_the_manager_does_not_panic() {
    use crate::wallet_read::gone_tests::assert_gone;
    let f = Fixture::new(u64::MAX / 2);
    let w = f.detach();
    let r = f.engine.block_on(Own::of(&w, &f.pair(BOB)));
    assert_gone(r.map(drop).map_err(|e| e.code()));
}

/// #263: the record of a sent request that landed, for a wallet gone from
/// the manager, is skipped; no panic.
#[test]
fn a_sent_request_of_a_wallet_gone_from_the_manager_is_not_recorded() {
    let f = Fixture::new(u64::MAX / 2);
    let w = f.detach();
    (f.engine).block_on(remember_sent(&w, &request(ME, BOB, 7_000)));
}

/// A transfer of ours signed at nonce `k` and not seen executed.
fn hold_nonce(f: &Fixture, k: u64) {
    use super::super::withdrawal::{Effect, Signed};
    let effect = Effect {
        to: dpp::address_funds::PlatformAddress::P2pkh([1; 20]),
        credits: 100_000,
        to_nonce: 0,
        to_before: 0,
        identity_before: 10 * KEY_UPDATE_CREDITS,
    };
    let st_hash = [0x42; 32];
    let transfer = Signed::Transfer { st_hash, effect };
    let store = super::super::unconfirmed::store(&f.s, f.wallet, id(ME), k, transfer);
    f.engine.block_on(store).unwrap();
}

/// #1066: enabling keys never takes the nonce a transfer may still execute at,
/// nor one this session saw used: both refuse with the grant unused and nothing
/// signed, the transfer still unresolved. Once the transfer is resolved and the
/// read is current, the update signs at the nonce after it, and the next write
/// of the identity past that one. Mutants: drop the owner check; sign at the
/// SDK's own next nonce.
#[test]
fn enabling_keys_never_takes_a_pending_transfers_nonce() {
    let f = Fixture::with_keys(keys(false), 10 * KEY_UPDATE_CREDITS);
    let signed = || f.net.add_keys_nonces.lock().unwrap().clone();
    hold_nonce(&f, 1);
    let grant = f.grant(KEY_UPDATE_CREDITS);
    assert_eq!(Fixture::code(f.enable_keys(&grant)), "credits.move_pending");

    (f.s.withdrawal_nonces).learn(id(ME), 1, crate::events::unix_now());
    (f.s.withdrawal_nonces).settle(f.wallet, id(ME), 1);
    assert_eq!(
        Fixture::code(f.enable_keys(&grant)),
        "platform.unavailable",
        "a read from before the transfer"
    );
    assert!(signed().is_empty(), "nothing signed");
    assert!(f.unused(&grant));

    f.net.nonces.lock().unwrap().insert(id(ME), (1, 2));
    f.enable_keys(&grant).unwrap();
    assert_eq!(signed(), [2]);
    assert_eq!(f.s.withdrawal_nonces.floor(id(ME)), 3);
}

/// Enabling keys signs on an identity read no older than its nonce read, asks
/// again for one that is, and refuses with the grant unused when none is.
#[test]
fn enabling_keys_signs_on_an_identity_as_recent_as_its_nonce() {
    let f = Fixture::with_keys(keys(false), 10 * KEY_UPDATE_CREDITS);
    f.net.nonces.lock().unwrap().insert(id(ME), (4, 9));
    let grant = f.grant(KEY_UPDATE_CREDITS);
    *f.net.identity_heights.lock().unwrap() = VecDeque::from([8; 4]);
    assert_eq!(Fixture::code(f.enable_keys(&grant)), "platform.unavailable");
    assert!(f.net.add_keys_nonces.lock().unwrap().is_empty());
    assert!(f.unused(&grant));

    *f.net.identity_heights.lock().unwrap() = VecDeque::from([8, 9]);
    f.enable_keys(&grant).unwrap();
    assert_eq!(*f.net.add_keys_nonces.lock().unwrap(), [5]);
}

/// Each read may come from another node. The update is built on the newest
/// revision known: not on a read behind one the wallet's own copy has already
/// taken, and not at all while every read is behind that copy. Mutant: take
/// the identity as its own read answers.
#[test]
fn enabling_keys_builds_on_the_newest_revision_known() {
    let f = Fixture::with_keys(keys(false), 10 * KEY_UPDATE_CREDITS);
    let older = f.net.platform_copy(id(ME)).unwrap();
    f.platform_revision(3);
    f.net.nonces.lock().unwrap().insert(id(ME), (4, 9));
    *f.net.identity_heights.lock().unwrap() = VecDeque::from([9, 9]);
    *f.net.lagging.lock().unwrap() = VecDeque::from([older]);
    let grant = f.grant(KEY_UPDATE_CREDITS);
    f.enable_keys(&grant).unwrap();
    assert_eq!(*f.net.add_keys_revisions.lock().unwrap(), [3]);

    let g = Fixture::with_keys(keys(false), 10 * KEY_UPDATE_CREDITS);
    g.own_revision(2);
    let grant = g.grant(KEY_UPDATE_CREDITS);
    assert_eq!(Fixture::code(g.enable_keys(&grant)), "platform.unavailable");
    assert!(g.net.add_keys_revisions.lock().unwrap().is_empty());
    assert!(g.unused(&grant));
    g.platform_revision(2);
    g.enable_keys(&grant).unwrap();
    assert_eq!(*g.net.add_keys_revisions.lock().unwrap(), [2]);
}

/// A newer revision once seen stays known for the whole call: older answers that
/// agree with each other, and with the wallet's own copy, are not signed on.
/// Nothing is signed until the newer one is read again. Mutant: judge each try
/// by its own reads.
#[test]
fn enabling_keys_never_goes_back_behind_a_revision_it_has_seen() {
    let f = Fixture::with_keys(keys(false), 10 * KEY_UPDATE_CREDITS);
    let mut newer = f.net.platform_copy(id(ME)).unwrap();
    newer.set_revision(1);
    f.net.nonces.lock().unwrap().insert(id(ME), (4, 9));
    *f.net.identity_heights.lock().unwrap() = VecDeque::from([10, 9, 9, 9]);
    *f.net.lagging.lock().unwrap() = VecDeque::from([newer]);
    let grant = f.grant(KEY_UPDATE_CREDITS);
    assert_eq!(Fixture::code(f.enable_keys(&grant)), "platform.unavailable");
    assert!(f.net.add_keys_revisions.lock().unwrap().is_empty());
    assert!(f.unused(&grant));

    f.platform_revision(1);
    f.enable_keys(&grant).unwrap();
    assert_eq!(*f.net.add_keys_revisions.lock().unwrap(), [1]);
}

/// The nonce and the revision are of one state: an identity read later than
/// the nonce counts only if the nonce is still the same after it. Mutant: take
/// any identity read at the nonce's height or above.
#[test]
fn enabling_keys_reads_the_nonce_again_when_the_identity_is_newer() {
    let f = Fixture::with_keys(keys(false), 10 * KEY_UPDATE_CREDITS);
    f.net.nonces.lock().unwrap().insert(id(ME), (4, 9));
    *f.net.nonces_after.lock().unwrap() = Some((6, 12));
    *f.net.identity_heights.lock().unwrap() = VecDeque::from([11, 12]);
    let grant = f.grant(KEY_UPDATE_CREDITS);
    f.enable_keys(&grant).unwrap();
    assert_eq!(*f.net.add_keys_nonces.lock().unwrap(), [7]);
}

/// Keys of an update Platform confirmed are the wallet's from then on, whatever
/// the reads after it answer, also after a restart; asking again writes, and
/// costs, nothing. Mutant: leave them to the read after.
#[test]
fn confirmed_keys_are_kept_whatever_the_reads_after_answer() {
    for lags in [false, true] {
        let mut f = Fixture::with_keys(keys(false), 10 * KEY_UPDATE_CREDITS);
        let after = if lags {
            &f.net.lags_once_written
        } else {
            &f.net.down_once_written
        };
        after.store(true, Ordering::SeqCst);
        let grant = f.grant(KEY_UPDATE_CREDITS);
        f.enable_keys(&grant).unwrap();
        f.net.down.store(false, Ordering::SeqCst);
        let ours = |f: &Fixture| {
            let me = f.me();
            (
                me.revision(),
                missing_dashpay_purposes(me.public_keys().values()).len(),
            )
        };
        assert_eq!(ours(&f), (1, 0), "lags: {lags}");
        assert_eq!(f.eligibility(BOB).unwrap(), Eligibility::Ok);

        f.reopen();
        assert_eq!(ours(&f), (1, 0), "restarted, lags: {lags}");
        assert_eq!(f.eligibility(BOB).unwrap(), Eligibility::Ok);

        // A read from before the update is refused, a current one finds them.
        let before = Identity::V0(IdentityV0 {
            id: id(ME),
            public_keys: keys(false),
            balance: 10 * KEY_UPDATE_CREDITS,
            revision: 0,
        });
        *f.net.lagging.lock().unwrap() = VecDeque::from(vec![before; 4]);
        let again = f.grant(KEY_UPDATE_CREDITS);
        assert_eq!(Fixture::code(f.enable_keys(&again)), "platform.unavailable");
        f.net.lagging.lock().unwrap().clear();
        f.net.lags_once_written.store(false, Ordering::SeqCst);
        f.net.down_once_written.store(false, Ordering::SeqCst);
        f.enable_keys(&again).unwrap();
        assert!(f.unused(&again));
        assert_eq!(f.net.writes(), 1, "one update, lags: {lags}");
    }
}

/// Confirmed keys the disk refuses are said so, and asking again keeps them
/// without another update. Mutant: drop the store's error.
#[test]
fn confirmed_keys_that_cannot_be_stored_are_said_so() {
    let mut f = Fixture::with_keys(keys(false), 10 * KEY_UPDATE_CREDITS);
    f.net.lags_once_written.store(true, Ordering::SeqCst);
    let store = Arc::clone(&f.s.live().unwrap().store);
    *store.fail_store.lock().unwrap() = Some(Box::new(|cs| {
        (cs.identity_keys.as_ref()).is_some_and(|k| !k.upserts.is_empty())
    }));
    let grant = f.grant(KEY_UPDATE_CREDITS);
    assert_eq!(Fixture::code(f.enable_keys(&grant)), "storage");
    assert_eq!(f.me().revision(), 0, "the copy matches the disk");
    assert_eq!(f.s.withdrawal_nonces.floor(id(ME)), 0, "no read shows it");

    *store.fail_store.lock().unwrap() = None;
    f.net.lagging.lock().unwrap().clear();
    let again = f.grant(KEY_UPDATE_CREDITS);
    f.enable_keys(&again).unwrap();
    assert!(f.unused(&again));
    assert_eq!(f.net.writes(), 1);
    drop(store);
    f.reopen();
    assert_eq!(f.eligibility(BOB).unwrap(), Eligibility::Ok);
}

/// A wallet that left the manager while its update was confirmed is an error;
/// no panic.
#[test]
fn confirmed_keys_of_a_wallet_gone_from_the_manager_do_not_panic() {
    use crate::wallet_read::gone_tests::assert_gone;
    let f = Fixture::with_keys(keys(false), 0);
    let w = f.detach();
    let r = (f.engine).block_on(keep_keys(&w, &f.pair(ME), 0, 1, Vec::new()));
    assert_gone(r.map_err(|e| e.code()));
}

/// A kept key change and the update share a nonce, so one of them executes.
/// Enabling first, the kept one is refused and costs nothing. The kept one
/// first, also while the update is on its way, the keys are not enabled and the
/// update says so; asked again, it signs at the next nonce and revision.
#[test]
fn a_kept_key_change_and_the_update_execute_one_at_a_time() {
    use super::super::app_sign::HeldNonce;
    for kept_first in [false, true] {
        let f = Fixture::with_keys(keys(false), 10 * KEY_UPDATE_CREDITS);
        f.net.nonces.lock().unwrap().insert(id(ME), (4, 9));
        let kept = HeldNonce {
            transition_hash: [9; 32],
            nonce: 5,
            revision: Some(1),
        };
        f.s.platform.app_sign.keep(f.wallet, id(ME), kept);
        let lands = (id(ME), 5, 0, Vec::new());
        let grant = f.grant(KEY_UPDATE_CREDITS);
        if kept_first {
            let (net, lands) = (Arc::clone(&f.net), lands.clone());
            *f.net.during.lock().unwrap() = Some(Box::new(move || {
                net.land(lands.clone());
            }));
            f.enable_keys(&grant).unwrap_err();
            *f.net.during.lock().unwrap() = None;
            assert_eq!(f.eligibility(BOB).unwrap(), Eligibility::NoDashPayKeys);
            assert_eq!(f.net.charged.load(Ordering::SeqCst), 1, "the kept one");
            let again = f.grant(KEY_UPDATE_CREDITS);
            f.enable_keys(&again).unwrap();
            assert_eq!(*f.net.add_keys_nonces.lock().unwrap(), [5, 6]);
            assert_eq!(*f.net.add_keys_revisions.lock().unwrap(), [0, 1]);
            assert_eq!(f.net.charged.load(Ordering::SeqCst), 2);
        } else {
            f.enable_keys(&grant).unwrap();
            assert!(!f.net.land(lands));
            assert_eq!(f.net.charged.load(Ordering::SeqCst), 1);
        }
        assert_eq!(f.eligibility(BOB).unwrap(), Eligibility::Ok);
    }
}

/// An update whose outcome is not known is asked again at its own nonce, also
/// once the identity moved on by another device's update: at most one of the two
/// executes, and Platform charges for one. While a kept request holds that nonce
/// it is refused instead. One that never went out is forgotten. Mutants: forget
/// the first's nonce; keep it though nothing was sent; sign over the request.
#[test]
fn an_update_of_unknown_outcome_is_asked_again_at_its_own_nonce() {
    use super::super::app_sign::HeldNonce;
    let started = || {
        let f = Fixture::with_keys(keys(false), 10 * KEY_UPDATE_CREDITS);
        f.net.nonces.lock().unwrap().insert(id(ME), (4, 9));
        f
    };
    let unclear = |f: &Fixture| {
        *f.net.fails.lock().unwrap() = Some(PlatformError::Timeout);
        f.net.late.store(true, Ordering::SeqCst);
        let grant = f.grant(KEY_UPDATE_CREDITS);
        assert_eq!(Fixture::code(f.enable_keys(&grant)), "platform.timeout");
        *f.net.fails.lock().unwrap() = None;
        f.net.late.store(false, Ordering::SeqCst);
    };
    let again = |f: &Fixture| f.enable_keys(&f.grant(KEY_UPDATE_CREDITS));
    for moved_on in [false, true] {
        let f = started();
        unclear(&f);
        if moved_on {
            assert!(f.net.land((id(ME), 6, 0, Vec::new())));
        }
        again(&f).unwrap();
        assert_eq!(*f.net.add_keys_nonces.lock().unwrap(), [5, 5]);
        let revisions = [0, u64::from(moved_on)];
        assert_eq!(*f.net.add_keys_revisions.lock().unwrap(), revisions);
        assert_eq!(f.net.land_late(), 0);
        let charged = f.net.charged.load(Ordering::SeqCst);
        assert_eq!(charged, 1 + u32::from(moved_on), "theirs and one of ours");
    }

    let f = started();
    unclear(&f);
    let sign = &f.s.platform.app_sign;
    let kept = HeldNonce {
        transition_hash: [9; 32],
        nonce: 5,
        revision: None,
    };
    sign.keep(f.wallet, id(ME), kept);
    assert_eq!(Fixture::code(again(&f)), "credits.move_pending");
    sign.clear_wallet(f.wallet);
    again(&f).unwrap();
    assert_eq!(*f.net.add_keys_nonces.lock().unwrap(), [5, 5]);

    let f = started();
    *f.net.fails.lock().unwrap() = Some(PlatformError::SignerUnavailable);
    again(&f).unwrap_err();
    *f.net.fails.lock().unwrap() = None;
    assert!(f.net.land((id(ME), 6, 0, Vec::new())));
    again(&f).unwrap();
    assert_eq!(*f.net.add_keys_nonces.lock().unwrap(), [5, 7]);
}

/// A try of which nothing was sent changes nothing about an earlier one that may
/// still execute: the next one shares that one's nonce again. Mutant: forget it
/// with the try that was not sent.
#[test]
fn a_try_that_was_not_sent_leaves_the_earlier_one_remembered() {
    let f = Fixture::with_keys(keys(false), 10 * KEY_UPDATE_CREDITS);
    f.net.nonces.lock().unwrap().insert(id(ME), (4, 9));
    f.net.late.store(true, Ordering::SeqCst);
    *f.net.fails.lock().unwrap() = Some(PlatformError::Timeout);
    let grant = f.grant(KEY_UPDATE_CREDITS);
    assert_eq!(Fixture::code(f.enable_keys(&grant)), "platform.timeout");
    f.net.late.store(false, Ordering::SeqCst);
    *f.net.fails_unsigned.lock().unwrap() = Some(PlatformError::SignerUnavailable);
    let grant = f.grant(KEY_UPDATE_CREDITS);
    f.enable_keys(&grant).unwrap_err();
    assert!(f.net.land((id(ME), 6, 0, Vec::new())), "another device's");

    *f.net.fails_unsigned.lock().unwrap() = None;
    *f.net.fails.lock().unwrap() = None;
    let grant = f.grant(KEY_UPDATE_CREDITS);
    f.enable_keys(&grant).unwrap();
    assert_eq!(*f.net.add_keys_nonces.lock().unwrap(), [5, 5]);
    assert_eq!(f.net.land_late(), 0);
    assert_eq!(
        f.net.charged.load(Ordering::SeqCst),
        2,
        "theirs and one of ours"
    );
}

/// A transfer approved in DashPay Sign that can still be sent keeps its nonce:
/// while it holds the one the update would take, enabling is refused with
/// nothing signed and the grant unused, never signed past it. A kept key change
/// on the same revision shares its nonce, so only one of the two can execute; at a
/// later nonce it is waited for too, as both would be charged. Other requests at
/// other nonces, of other identities or used up are in nobody's way. Mutants: leave
/// either out; sign past the transfer; share with any key change; sign before the
/// later key change.
#[test]
fn enabling_keys_waits_for_a_kept_sign_request_at_its_nonce() {
    use super::super::app_sign::HeldNonce;
    let kept = |n: u8, nonce, revision| HeldNonce {
        transition_hash: [n; 32],
        nonce,
        revision,
    };
    let enable_at = |state: u64, all: &[HeldNonce]| {
        let f = Fixture::with_keys(keys(false), 10 * KEY_UPDATE_CREDITS);
        f.net.nonces.lock().unwrap().insert(id(ME), (state, 9));
        let sign = &f.s.platform.app_sign;
        sign.keep(f.wallet, id(BOB), kept(1, 5, None));
        all.iter().for_each(|k| sign.keep(f.wallet, id(ME), *k));
        let grant = f.grant(KEY_UPDATE_CREDITS);
        let done = f.enable_keys(&grant);
        let signed = f.net.add_keys_nonces.lock().unwrap().clone();
        assert_eq!(f.unused(&grant), done.is_err());
        done.map(|()| signed).map_err(|e| e.code())
    };
    let enable_beside = |all: &[HeldNonce]| enable_at(4, all);
    let pending = Err("credits.move_pending");
    assert_eq!(enable_beside(&[kept(2, 5, None)]), pending);
    assert_eq!(enable_beside(&[kept(2, 5, Some(2))]), pending);
    assert_eq!(
        enable_beside(&[kept(2, 5, None), kept(3, 5, Some(1))]),
        pending
    );

    let elsewhere = [kept(2, 4, None), kept(3, 6, None), kept(4, 7, Some(2))];
    assert_eq!(enable_beside(&elsewhere), Ok(vec![5]));
    assert_eq!(enable_beside(&[kept(2, 6, Some(1))]), pending);
    assert_eq!(enable_beside(&[kept(2, 4, Some(1))]), Ok(vec![5]), "used");
    let both = [kept(2, 5, Some(1)), kept(3, 6, Some(1))];
    assert_eq!(enable_beside(&both), Ok(vec![5]));
    assert_eq!(enable_beside(&[kept(2, 5, Some(1))]), Ok(vec![5]));
    // Another device's write left the kept change's nonce free below its own.
    let left = taken(4, 6);
    assert_eq!(enable_at(left, &[kept(2, 5, Some(1))]), Ok(vec![5]));
    assert_eq!(enable_at(left, &[kept(2, 5, None)]), Ok(vec![7]));
}

/// A key change kept for a later nonce is waited for also where the update would
/// take the nonce of a transfer signed long ago. Mutant: count that one as shared.
#[test]
fn enabling_keys_waits_for_a_later_key_change_beside_an_old_transfer() {
    use super::super::app_sign::HeldNonce;
    let f = Fixture::with_keys(keys(false), 10 * KEY_UPDATE_CREDITS);
    f.net.nonces.lock().unwrap().insert(id(ME), (4, 9));
    hold_nonce(&f, 5);
    super::super::withdrawal::tests::age(&f.s, f.wallet, 10 * 60);
    let later = HeldNonce {
        transition_hash: [2; 32],
        nonce: 6,
        revision: Some(1),
    };
    f.s.platform.app_sign.keep(f.wallet, id(ME), later);
    let grant = f.grant(KEY_UPDATE_CREDITS);
    assert_eq!(Fixture::code(f.enable_keys(&grant)), "credits.move_pending");
    assert!(f.unused(&grant));
    f.s.platform.app_sign.clear_wallet(f.wallet);
    f.enable_keys(&grant).unwrap();
    assert_eq!(*f.net.add_keys_nonces.lock().unwrap(), [5]);
}

/// What enabling does beside one request kept in DashPay Sign, by what it is (a key
/// change for the same revision, or anything else), by its nonce (below, at or
/// above the next one) and by an earlier key change of ours whose outcome is not
/// known. Trying that one again takes its nonce; else a key change for the same
/// revision is shared up to the next nonce and waited for above it, also where
/// Platform would not take it yet: once the update is there, it does. Anything else is
/// waited for at the nonce taken. Mutants: sign before the one above; wait for it
/// where one of ours is tried again; sign before the one Platform does not take yet.
#[test]
fn enabling_keys_beside_each_kept_request() {
    use super::super::app_sign::HeldNonce;
    // Platform took 4, 6 and 7, so 5 is free and 8 is next.
    let state = taken(taken(4, 6), 7);
    let (below, next, above) = (5, 8, 9);
    let (last, far) = (7 + 24, 7 + 25);
    let wait = Err("credits.move_pending");
    let table = [
        (None, Some(1), below, Ok(5)),
        (None, Some(1), next, Ok(8)),
        (None, Some(1), above, wait),
        (None, None, below, Ok(8)),
        (None, None, next, wait),
        (None, None, above, Ok(8)),
        (None, Some(1), last, wait),
        (None, Some(1), far, wait),
        (None, None, last, Ok(8)),
        (None, None, far, Ok(8)),
        (Some(8), Some(1), last, Ok(8)),
        (Some(8), Some(1), far, Ok(8)),
        (Some(5), Some(1), last, Ok(5)),
        (Some(5), Some(1), far, Ok(5)),
        (Some(8), Some(1), below, Ok(8)),
        (Some(8), Some(1), next, Ok(8)),
        (Some(8), Some(1), above, Ok(8)),
        (Some(8), None, below, Ok(8)),
        (Some(8), None, next, wait),
        (Some(8), None, above, Ok(8)),
        (Some(5), Some(1), below, Ok(5)),
        (Some(5), Some(1), next, Ok(5)),
        (Some(5), Some(1), above, Ok(5)),
        (Some(5), None, below, wait),
        (Some(5), None, next, Ok(5)),
        (Some(5), None, above, Ok(5)),
    ];
    for (ours, revision, nonce, want) in table {
        let f = Fixture::with_keys(keys(false), 10 * KEY_UPDATE_CREDITS);
        f.net.nonces.lock().unwrap().insert(id(ME), (state, 9));
        if let Some(k) = ours {
            f.s.withdrawal_nonces.key_change_signed(id(ME), k);
        }
        let kept = HeldNonce {
            transition_hash: [2; 32],
            nonce,
            revision,
        };
        f.s.platform.app_sign.keep(f.wallet, id(ME), kept);
        let grant = f.grant(KEY_UPDATE_CREDITS);
        let done = f.enable_keys(&grant).map_err(|e| e.code());
        let signed = f.net.add_keys_nonces.lock().unwrap().clone();
        let case = format!("ours {ours:?}, kept {revision:?} at {nonce}");
        assert_eq!(done.map(|()| signed[0]), want, "{case}");
        assert_eq!(signed.len(), usize::from(want.is_ok()), "{case}");
        assert_eq!(f.unused(&grant), want.is_err(), "{case}");
    }
}

/// A read too far behind an update of ours of unknown outcome to take its nonce is
/// from before it: refused with nothing signed, not signed at another nonce.
#[test]
fn enabling_keys_refuses_a_read_far_behind_an_earlier_try() {
    let f = Fixture::with_keys(keys(false), 10 * KEY_UPDATE_CREDITS);
    f.s.withdrawal_nonces.key_change_signed(id(ME), 40);
    f.net.nonces.lock().unwrap().insert(id(ME), (4, 9));
    let grant = f.grant(KEY_UPDATE_CREDITS);
    assert_eq!(Fixture::code(f.enable_keys(&grant)), "platform.unavailable");
    assert!(f.net.add_keys_nonces.lock().unwrap().is_empty());
    assert!(f.unused(&grant));
}

/// A free nonce 24 below Platform's newest is past use: it would be refused when
/// Platform stores it. Whoever holds one, enabling signs at the next; at 23 it takes
/// that one. Mutant: take it at 24.
#[test]
fn enabling_keys_takes_no_nonce_at_the_end_of_the_window() {
    use super::super::app_sign::HeldNonce;
    let at_23 = taken(4, 28);
    let at_24 = taken(at_23, 29);
    for (state, want) in [(at_23, 5), (at_24, 30)] {
        for holder in ["ours", "kept", "Disconnect"] {
            let f = Fixture::with_keys(keys(false), 10 * KEY_UPDATE_CREDITS);
            f.net.nonces.lock().unwrap().insert(id(ME), (state, 9));
            match holder {
                "ours" => drop(f.s.withdrawal_nonces.key_change_signed(id(ME), 5)),
                "kept" => {
                    let kept = HeldNonce {
                        transition_hash: [2; 32],
                        nonce: 5,
                        revision: Some(1),
                    };
                    f.s.platform.app_sign.keep(f.wallet, id(ME), kept);
                }
                _ => put_disconnect(
                    &f,
                    serde_json::Value::Null,
                    serde_json::json!({
                        "transition_hash": "", "nonce": 5, "observed_tip": 4,
                        "observed_height": 9,
                    }),
                ),
            }
            f.enable_keys(&f.grant(KEY_UPDATE_CREDITS)).unwrap();
            let signed = f.net.add_keys_nonces.lock().unwrap().clone();
            assert_eq!(signed, [want], "{holder}");
        }
    }
}

/// A failed update whose keys are there is past its nonce only where the read after
/// it shows that used: with the keys from another device's update, the next write on
/// the same read still gets it.
#[test]
fn a_failed_update_with_its_keys_there_leaves_its_nonce() {
    for ours in [true, false] {
        let f = Fixture::with_keys(keys(false), 10 * KEY_UPDATE_CREDITS);
        f.net.nonces.lock().unwrap().insert(id(ME), (4, 9));
        f.net.landed.store(ours, Ordering::SeqCst);
        if !ours {
            let keys = keys(true).into_values();
            let added =
                keys.filter(|k| matches!(k.purpose(), Purpose::ENCRYPTION | Purpose::DECRYPTION));
            let theirs = (id(ME), 6, 0, added.collect());
            *f.net.lands_first.lock().unwrap() = Some(theirs);
        }
        *f.net.fails.lock().unwrap() = Some(PlatformError::Timeout);
        f.enable_keys(&f.grant(KEY_UPDATE_CREDITS)).unwrap();
        assert_eq!(f.s.withdrawal_nonces.is_used(id(ME), 5), ours);
    }
}

/// A failed update whose nonce another write used is past: a later read behind
/// that one signs nothing and leaves the grant unused. Mutant: forget what the
/// read after it showed.
#[test]
fn a_failed_update_at_a_nonce_used_by_another_write_is_past_it() {
    let f = Fixture::with_keys(keys(false), 10 * KEY_UPDATE_CREDITS);
    f.net.nonces.lock().unwrap().insert(id(ME), (4, 9));
    *f.net.fails.lock().unwrap() = Some(PlatformError::Timeout);
    *f.net.lands_first.lock().unwrap() = Some((id(ME), 5, 0, Vec::new()));
    f.enable_keys(&f.grant(KEY_UPDATE_CREDITS)).unwrap_err();
    *f.net.fails.lock().unwrap() = None;
    let kept = super::super::used_nonce::kept(&f.s, f.wallet, id(ME));
    let newest = kept.map(super::super::used_nonce::newest);
    assert_eq!(newest, Some(5), "over a restart too");
    f.net.nonces.lock().unwrap().insert(id(ME), (4, 9));
    let grant = f.grant(KEY_UPDATE_CREDITS);
    assert_eq!(Fixture::code(f.enable_keys(&grant)), "platform.unavailable");
    assert!(f.unused(&grant));
    f.net.nonces.lock().unwrap().insert(id(ME), (5, 9));
    f.enable_keys(&grant).unwrap();
    assert_eq!(*f.net.add_keys_nonces.lock().unwrap(), [5, 6]);
}

/// A connected app's record with a Disconnect of it, `pending` or retired with a
/// `conflict`.
fn put_disconnect(f: &Fixture, pending: serde_json::Value, conflict: serde_json::Value) {
    use super::super::app_connect::{ConnectRecord, put_record};
    let record: ConnectRecord = serde_json::from_value(serde_json::json!({
        "request": "42", "app_id": b58(ME), "label": "App", "identity": b58(ME),
        "connection_id": null, "session_keys": [], "encryption_keys": [], "selection": [0],
        "funding_limit": 0, "expires_at_ms": 1, "state": "published", "created_ms": 1,
        "returns_to": null, "session_key_data": {}, "response_delivery": "delivered",
        "pending_disconnect": pending, "last_conflict": conflict,
    }))
    .unwrap();
    f.engine
        .block_on(put_record(&f.s, f.wallet, record))
        .unwrap();
}

/// Enabling keys beside a Disconnect of the same identity: refused while it
/// may still arrive; at the nonce of one that can only use its nonce up, as
/// only one of the two can, on a read as recent as the one that showed that.
#[test]
fn enabling_keys_beside_a_disconnect() {
    let f = Fixture::with_keys(keys(false), 10 * KEY_UPDATE_CREDITS);
    let record = |pending, conflict| put_disconnect(&f, pending, conflict);
    let signed = || f.net.add_keys_nonces.lock().unwrap().clone();
    let grant = f.grant(KEY_UPDATE_CREDITS);
    f.net.nonces.lock().unwrap().insert(id(ME), (4, 9));
    record(
        serde_json::json!({
            "keys": [], "revision": 1, "nonce": 5, "transition_hex": "",
            "signed_at": crate::events::unix_now(),
        }),
        serde_json::Value::Null,
    );
    assert_eq!(Fixture::code(f.enable_keys(&grant)), "credits.move_pending");

    record(
        serde_json::Value::Null,
        serde_json::json!({
            "transition_hash": "", "nonce": 5, "observed_tip": 4, "observed_height": 10,
        }),
    );
    assert_eq!(
        Fixture::code(f.enable_keys(&grant)),
        "platform.unavailable",
        "a read older than the one that retired it"
    );
    assert!(signed().is_empty(), "nothing signed");
    assert!(f.unused(&grant));

    f.net.nonces.lock().unwrap().insert(id(ME), (4, 10));
    f.enable_keys(&grant).unwrap();
    assert_eq!(signed(), [5]);
}

/// The same with a retired Disconnect, by its nonce: it gives that up to the next
/// one to a key change that shares no other's, and is in nobody's way where one
/// does. Above the next one, which no record of it is, it counts for nothing.
/// Mutants: sign at the next one; take one above it.
#[test]
fn enabling_keys_beside_a_retired_disconnect_and_a_kept_request() {
    use super::super::app_sign::HeldNonce;
    // Platform took 4, 6 and 7, so 5 is free and 8 is next.
    let state = taken(taken(4, 6), 7);
    let wait = Err("credits.move_pending");
    let (same, other) = (Some(1), None);
    let kept = [
        None,
        Some((same, 5)),
        Some((same, 8)),
        Some((same, 9)),
        Some((same, 7 + 24)),
        Some((same, 7 + 25)),
        Some((other, 5)),
        Some((other, 8)),
        Some((other, 9)),
    ];
    let table = [
        (
            None,
            5,
            [Ok(5), Ok(5), Ok(8), wait, wait, wait, wait, Ok(5), Ok(5)],
        ),
        (
            None,
            8,
            [Ok(8), Ok(5), Ok(8), wait, wait, wait, Ok(8), wait, Ok(8)],
        ),
        (
            None,
            9,
            [Ok(8), Ok(5), Ok(8), wait, wait, wait, Ok(8), wait, Ok(8)],
        ),
        (
            Some(8),
            5,
            [Ok(8), Ok(8), Ok(8), Ok(8), Ok(8), Ok(8), Ok(8), wait, Ok(8)],
        ),
        (
            Some(5),
            8,
            [Ok(5), Ok(5), Ok(5), Ok(5), Ok(5), Ok(5), wait, Ok(5), Ok(5)],
        ),
    ];
    for (ours, disconnect, row) in table {
        for (kept, want) in kept.into_iter().zip(row) {
            let f = Fixture::with_keys(keys(false), 10 * KEY_UPDATE_CREDITS);
            f.net.nonces.lock().unwrap().insert(id(ME), (state, 9));
            let conflict = serde_json::json!({
                "transition_hash": "", "nonce": disconnect, "observed_tip": 7,
                "observed_height": 9,
            });
            put_disconnect(&f, serde_json::Value::Null, conflict);
            if let Some(k) = ours {
                f.s.withdrawal_nonces.key_change_signed(id(ME), k);
            }
            if let Some((revision, nonce)) = kept {
                let kept = HeldNonce {
                    transition_hash: [2; 32],
                    nonce,
                    revision,
                };
                f.s.platform.app_sign.keep(f.wallet, id(ME), kept);
            }
            let grant = f.grant(KEY_UPDATE_CREDITS);
            let done = f.enable_keys(&grant).map_err(|e| e.code());
            let signed = f.net.add_keys_nonces.lock().unwrap().clone();
            let case = format!("ours {ours:?}, Disconnect at {disconnect}, kept {kept:?}");
            assert_eq!(done.map(|()| signed[0]), want, "{case}");
            assert_eq!(f.unused(&grant), want.is_err(), "{case}");
        }
    }
}
