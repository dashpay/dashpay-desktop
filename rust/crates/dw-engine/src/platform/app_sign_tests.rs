//! Unit and scripted-Platform integration tests for `dashpay://sign`
//! (DIP pasta-app-connect "Transition Signing").

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use dpp::data_contract::DataContract;
use dpp::document::{Document, DocumentV0};
use dpp::identity::accessors::IdentityGettersV0;
use dpp::identity::contract_bounds::ContractBounds;
use dpp::identity::identity_public_key::accessors::v0::{
    IdentityPublicKeyGettersV0, IdentityPublicKeySettersV0,
};
use dpp::identity::identity_public_key::v1::IdentityPublicKeyV1;
use dpp::identity::{Identity, IdentityPublicKey, KeyType, Purpose, SecurityLevel};
use dpp::platform_value::BinaryData;
use dpp::prelude::Identifier;
use dpp::serialization::{PlatformDeserializableTrusted, PlatformSerializable, Signable};
use dpp::state_transition::StateTransition;
use dpp::state_transition::batch_transition::BatchTransition;
use dpp::state_transition::batch_transition::BatchTransitionV1;
use dpp::state_transition::batch_transition::batched_transition::BatchedTransition;
use dpp::state_transition::batch_transition::batched_transition::document_base_transition::DocumentBaseTransition;
use dpp::state_transition::batch_transition::batched_transition::document_base_transition::v0::DocumentBaseTransitionV0;
use dpp::state_transition::batch_transition::batched_transition::document_create_transition::DocumentCreateTransition;
use dpp::state_transition::batch_transition::batched_transition::document_create_transition::v0::DocumentCreateTransitionV0;
use dpp::state_transition::batch_transition::batched_transition::document_transition::DocumentTransition;
use dpp::state_transition::identity_credit_transfer_transition::IdentityCreditTransferTransition;
use dpp::state_transition::identity_credit_transfer_transition::v0::IdentityCreditTransferTransitionV0;
use dpp::state_transition::identity_topup_transition::IdentityTopUpTransition;
use dpp::state_transition::identity_update_transition::IdentityUpdateTransition;
use dpp::state_transition::identity_update_transition::v0::IdentityUpdateTransitionV0;
use dpp::state_transition::public_key_in_creation::IdentityPublicKeyInCreation;
use dpp::state_transition::public_key_in_creation::v0::IdentityPublicKeyInCreationV0;
use dw_uri::connect::{NetworkSel, Status};
use dw_uri::sign::SignUri;
use dw_vault::{Credential, GrantKind, GrantPurpose};
use platform_wallet::DpnsNameInfo;

use super::super::app_sign_describe::{self, SignWarning, TransitionDescription};
use super::super::app_sign_net::{SignBroadcastError, SignNet};
use super::super::app_sign_tokens;
use super::super::errors::{PlatformError, SignError};
use super::super::journal_tests::{engine, id, session};
use super::super::requests::tests::{identity, keys, vault_keys};
use super::*;
use crate::{DashNetwork, Engine, EventSink, NetworkSession, WalletId};

const ME: u8 = 1;
const RECIPIENT: u8 = 2;
const NOW_SECS: u64 = 1_800_000_000;
const BALANCE: u64 = 20_000_000_000;

/// [`app_sign_describe::describe_transition`] with no documents read.
fn describe_transition(
    st: &StateTransition,
    identity: &Identity,
    signing_key: &IdentityPublicKey,
    contracts: &BTreeMap<Identifier, DataContract>,
    network: DashNetwork,
) -> TransitionDescription {
    let none = BTreeMap::new();
    app_sign_describe::describe_transition(st, identity, signing_key, contracts, &none, network)
}

struct FakeSignNet {
    protocol: AtomicU32,
    now_secs: Mutex<u64>,
    block_time_ms: Mutex<u64>,
    identities: Mutex<HashMap<Identifier, Identity>>,
    contracts: Mutex<HashMap<Identifier, DataContract>>,
    documents: Mutex<HashMap<Identifier, Document>>,
    registered: Mutex<Vec<Identifier>>,
    /// How many contracts were registered when each broadcast began.
    registered_at_broadcast: Mutex<Vec<usize>>,
    reads: Mutex<Vec<&'static str>>,
    broadcasts: Mutex<Vec<Vec<u8>>>,
    next_broadcast: Mutex<Vec<Result<(), SignBroadcastError>>>,
    next_wait: Mutex<Vec<Result<(), SignBroadcastError>>>,
}

impl FakeSignNet {
    fn new(me: Identity) -> Self {
        let mut identities = HashMap::new();
        identities.insert(me.id(), me);
        Self {
            protocol: AtomicU32::new(14),
            now_secs: Mutex::new(NOW_SECS),
            block_time_ms: Mutex::new(NOW_SECS * 1000),
            identities: Mutex::new(identities),
            contracts: Mutex::new(HashMap::new()),
            documents: Mutex::new(HashMap::new()),
            registered: Mutex::new(Vec::new()),
            registered_at_broadcast: Mutex::new(Vec::new()),
            reads: Mutex::new(Vec::new()),
            broadcasts: Mutex::new(Vec::new()),
            next_broadcast: Mutex::new(Vec::new()),
            next_wait: Mutex::new(Vec::new()),
        }
    }

    fn queue_broadcast(&self, result: Result<(), SignBroadcastError>) {
        self.next_broadcast.lock().unwrap().push(result);
    }

    fn queue_wait(&self, result: Result<(), SignBroadcastError>) {
        self.next_wait.lock().unwrap().push(result);
    }

    fn broadcasts(&self) -> Vec<Vec<u8>> {
        self.broadcasts.lock().unwrap().clone()
    }

    fn reads(&self) -> Vec<&'static str> {
        self.reads.lock().unwrap().clone()
    }
}

impl SignNet for FakeSignNet {
    async fn protocol_version(&self) -> Result<u32, PlatformError> {
        self.reads.lock().unwrap().push("protocol_version");
        Ok(self.protocol.load(Ordering::SeqCst))
    }

    async fn identity(
        &self,
        id: Identifier,
    ) -> Result<(Option<Identity>, u64, u64), PlatformError> {
        self.reads.lock().unwrap().push("identity");
        let found = self.identities.lock().unwrap().get(&id).cloned();
        let time = *self.block_time_ms.lock().unwrap();
        Ok((found, time, 100))
    }

    async fn data_contract(&self, id: Identifier) -> Result<Option<DataContract>, PlatformError> {
        self.reads.lock().unwrap().push("data_contract");
        Ok(self.contracts.lock().unwrap().get(&id).cloned())
    }

    async fn document(
        &self,
        _contract: &DataContract,
        _doc_type: &str,
        id: Identifier,
    ) -> Result<Option<Document>, PlatformError> {
        self.reads.lock().unwrap().push("document");
        Ok(self.documents.lock().unwrap().get(&id).cloned())
    }

    fn register_contracts(&self, contracts: &BTreeMap<Identifier, DataContract>) {
        self.registered
            .lock()
            .unwrap()
            .extend(contracts.keys().copied());
    }

    fn wallet_now_secs(&self) -> Option<u64> {
        Some(*self.now_secs.lock().unwrap())
    }

    async fn broadcast_signed(
        &self,
        _owner: Identifier,
        signed_bytes: &[u8],
    ) -> Result<(), SignBroadcastError> {
        let registered = self.registered.lock().unwrap().len();
        self.registered_at_broadcast
            .lock()
            .unwrap()
            .push(registered);
        self.broadcasts.lock().unwrap().push(signed_bytes.to_vec());
        let mut queue = self.next_broadcast.lock().unwrap();
        if queue.is_empty() {
            Ok(())
        } else {
            queue.remove(0)
        }
    }

    async fn wait_signed(
        &self,
        _owner: Identifier,
        _signed_bytes: &[u8],
    ) -> Result<(), SignBroadcastError> {
        let mut queue = self.next_wait.lock().unwrap();
        if queue.is_empty() {
            Err(SignBroadcastError::Retryable(PlatformError::Timeout))
        } else {
            queue.remove(0)
        }
    }
}

struct SignFixture {
    engine: Engine,
    s: Arc<NetworkSession>,
    wallet: WalletId,
    net: Arc<FakeSignNet>,
    _dir: tempfile::TempDir,
}

impl SignFixture {
    fn new() -> Self {
        let dir = dw_testutil::private_tempdir();
        let rec = Arc::new(super::super::journal_tests::Recorder::default());
        let engine = engine(dir.path(), Arc::clone(&rec) as Arc<dyn EventSink>);
        let (s, wallet) = session(&engine, true);
        let mine = vault_keys(&engine, &s, wallet, keys(true));
        let me = identity(ME, mine, BALANCE);
        let manager = s.manager().unwrap();
        let added = me.clone();
        engine.block_on(async move {
            let wallet = manager.get_wallet(&wallet.0).await.unwrap();
            let mut state = wallet.state_mut().await;
            let persister = wallet.persister();
            state
                .identity_manager
                .add_identity(added, 0, wallet.wallet_id(), persister)
                .unwrap();
            let names = vec![DpnsNameInfo {
                label: "alice".into(),
                acquired_at: Some(1),
            }];
            state
                .identity_manager
                .managed_identity_mut(&id(ME))
                .unwrap()
                .set_dpns_names(names, persister);
        });
        let net = Arc::new(FakeSignNet::new(me));
        Self {
            engine,
            s,
            wallet,
            net,
            _dir: dir,
        }
    }

    fn sign_uri(&self, st: &StateTransition, exp: u64, network: NetworkSel) -> SignUri {
        SignUri {
            network,
            expires_at_secs: exp,
            transition_bytes: st.serialize_to_bytes().unwrap(),
            app_id: Some(id(40).to_buffer()),
            callback: None,
        }
    }

    fn sheet(&self, link: &SignUri) -> Result<SignSheet, SignError> {
        let (net, s, w, link) = (
            Arc::clone(&self.net),
            Arc::clone(&self.s),
            self.wallet,
            link.clone(),
        );
        self.engine
            .block_on(async move { sheet_with_net(&*net, &s, w, &link).await })
    }

    fn grant_for(&self, sheet: &SignSheet) -> String {
        self.grant(
            sheet.identity_id,
            sheet.transition_hash_bytes,
            sheet.signing_key.key_id,
        )
    }

    fn grant(&self, identity_id: [u8; 32], transition_hash: [u8; 32], key_id: u32) -> String {
        let purpose = GrantPurpose::AppSign {
            identity: identity_id,
            transition_hash,
            key_id,
        };
        self.s
            .vault
            .authorize(purpose, Some(&self.wallet.0), Credential::None)
            .unwrap()
            .id
    }

    fn approve(&self, link: &SignUri, grant: String) -> Result<SignDone, SignError> {
        let (net, s, w, link) = (
            Arc::clone(&self.net),
            Arc::clone(&self.s),
            self.wallet,
            link.clone(),
        );
        self.engine
            .block_on(async move { approve_with_net(&*net, &s, w, &link, grant).await })
    }

    fn retry(&self, link: &SignUri) -> Result<SignDone, SignError> {
        let (net, s, w, link) = (
            Arc::clone(&self.net),
            Arc::clone(&self.s),
            self.wallet,
            link.clone(),
        );
        self.engine
            .block_on(async move { retry_broadcast_with_net(&*net, &s, w, &link).await })
    }
}

fn credit_transfer_st(owner: Identifier, amount: u64, user_fee_increase: u16) -> StateTransition {
    StateTransition::IdentityCreditTransfer(IdentityCreditTransferTransition::V0(
        IdentityCreditTransferTransitionV0 {
            identity_id: owner,
            recipient_id: id(RECIPIENT),
            amount,
            nonce: 7,
            user_fee_increase,
            signature_public_key_id: 0,
            signature: BinaryData::default(),
        },
    ))
}

fn identity_update_st(owner: Identifier) -> StateTransition {
    let added = IdentityPublicKeyInCreation::V0(IdentityPublicKeyInCreationV0 {
        id: 10,
        key_type: KeyType::ECDSA_SECP256K1,
        purpose: Purpose::AUTHENTICATION,
        security_level: SecurityLevel::HIGH,
        contract_bounds: Some(ContractBounds::SingleContract { id: id(40) }),
        read_only: false,
        data: BinaryData::new(vec![0x02; 33]),
        // Proof-of-possession signature for an added key is NOT the transition's
        // own signature and MUST be allowed.
        signature: BinaryData::new(vec![0xab; 65]),
    });
    StateTransition::IdentityUpdate(IdentityUpdateTransition::V0(IdentityUpdateTransitionV0 {
        identity_id: owner,
        revision: 2,
        nonce: 8,
        add_public_keys: vec![added],
        disable_public_keys: vec![2],
        user_fee_increase: 0,
        signature_public_key_id: 0,
        signature: BinaryData::default(),
    }))
}

#[test]
fn credit_transfer_sheet_signs_with_transfer_key_and_verifies_signature() {
    let f = SignFixture::new();
    let st = credit_transfer_st(id(ME), 500_000_000, 10);
    let unsigned_signable = st.signable_bytes().unwrap();
    let link = f.sign_uri(&st, NOW_SECS + 600, NetworkSel::Devnet);

    let sheet = f.sheet(&link).unwrap();
    assert_eq!(sheet.username.as_deref(), Some("alice"));
    assert_eq!(sheet.signing_key.key_id, 3);
    assert_eq!(sheet.signing_key.purpose, "TRANSFER");
    assert_eq!(sheet.signing_key.security_level, "CRITICAL");
    assert_eq!(sheet.kind, "identity_credit_transfer");
    assert!(sheet.warnings.contains(&SignWarning::MovesFunds));
    assert!(sheet.warnings.contains(&SignWarning::FeeIncrease));
    assert!(!sheet.warnings.contains(&SignWarning::MasterKey));
    assert!(sheet.description_complete);
    assert!(sheet.raw_fields_json.contains("500000000"));

    let grant = f.grant_for(&sheet);
    let done = f.approve(&link, grant).unwrap();
    assert_eq!(done.key_id, 3);
    assert_eq!(done.identity, b58(&id(ME)));

    let sent = f.net.broadcasts();
    assert_eq!(sent.len(), 1);
    let signed = StateTransition::deserialize_from_bytes_trusted(&sent[0]).unwrap();
    // Sign as given: signable bytes are byte-identical, only signature and key id set.
    assert_eq!(signed.signable_bytes().unwrap(), unsigned_signable);
    assert_eq!(signed.signature_public_key_id(), Some(3));
    assert!(!signed.signature().unwrap().is_empty());

    // Cryptographically verify the signature against the on-chain key #3.
    let me = f
        .net
        .identities
        .lock()
        .unwrap()
        .get(&id(ME))
        .unwrap()
        .clone();
    let key3 = me.public_keys().get(&3).unwrap();
    let sig_bytes = signed.signature().unwrap().as_slice();
    dashcore::signer::verify_data_signature(&unsigned_signable, sig_bytes, key3.data().as_slice())
        .unwrap();
}

#[test]
fn identity_update_selects_master_warns_and_allows_key_in_creation_signatures() {
    let f = SignFixture::new();
    let st = identity_update_st(id(ME));
    let link = f.sign_uri(&st, NOW_SECS + 300, NetworkSel::Devnet);

    let sheet = f.sheet(&link).unwrap();
    assert_eq!(sheet.signing_key.key_id, 0);
    assert_eq!(sheet.signing_key.security_level, "MASTER");
    assert!(sheet.warnings.contains(&SignWarning::MasterKey));
    assert_eq!(sheet.items.len(), 2);
    assert!(sheet.items[0].heading.contains("Add key #10"));
    assert!(sheet.items[1].heading.contains("Disable key #2"));

    let grant = f.grant_for(&sheet);
    let done = f.approve(&link, grant).unwrap();
    assert_eq!(done.key_id, 0);
}

#[test]
fn refuses_already_signed_and_non_identity_signed_transitions() {
    let f = SignFixture::new();

    // Already signed -> Invalid (`ac=invalid`)
    let mut signed_st = credit_transfer_st(id(ME), 1_000, 0);
    signed_st.set_signature(BinaryData::new(vec![0x11; 65]));
    let link_signed = f.sign_uri(&signed_st, NOW_SECS + 300, NetworkSel::Devnet);
    let err = f.sheet(&link_signed).unwrap_err();
    assert_eq!(err, SignError::Invalid);
    assert_eq!(err.status(), Some(Status::Invalid));

    // Non-identity-signed (IdentityTopUp) -> Unsupported (`ac=unsupported`)
    let topup = StateTransition::IdentityTopUp(
        IdentityTopUpTransition::default_versioned(dpp::version::PlatformVersion::latest())
            .unwrap(),
    );
    let link_topup = f.sign_uri(&topup, NOW_SECS + 300, NetworkSel::Devnet);
    let err = f.sheet(&link_topup).unwrap_err();
    assert_eq!(err, SignError::Unsupported);
    assert_eq!(err.status(), Some(Status::Unsupported));

    // Garbage bytes -> Invalid
    let garbage = SignUri {
        network: NetworkSel::Devnet,
        expires_at_secs: NOW_SECS + 300,
        transition_bytes: vec![0xff, 0x00, 0xde, 0xad],
        app_id: None,
        callback: None,
    };
    assert_eq!(f.sheet(&garbage).unwrap_err(), SignError::Invalid);
}

#[test]
fn wrong_network_refuses_before_any_network_read() {
    let f = SignFixture::new();
    let st = credit_transfer_st(id(ME), 1_000, 0);
    // Session is Regtest (matches Devnet), request asks for Mainnet.
    let link = f.sign_uri(&st, NOW_SECS + 300, NetworkSel::Mainnet);
    let err = f.sheet(&link).unwrap_err();
    assert_eq!(err, SignError::Network);
    assert_eq!(err.status(), Some(Status::Failed));
    assert!(
        f.net.reads().is_empty(),
        "must not hit network on wrong network"
    );
}

#[test]
fn stale_exp_is_refused_at_sheet_and_again_right_before_signing() {
    let f = SignFixture::new();
    let st = credit_transfer_st(id(ME), 1_000, 0);

    // Already expired
    let expired = f.sign_uri(&st, NOW_SECS, NetworkSel::Devnet);
    assert_eq!(f.sheet(&expired).unwrap_err(), SignError::Stale);
    assert_eq!(SignError::Stale.status(), Some(Status::Stale));

    // Too far ahead (> 1h + 2m)
    let too_far = f.sign_uri(&st, NOW_SECS + 3721, NetworkSel::Devnet);
    assert_eq!(f.sheet(&too_far).unwrap_err(), SignError::Stale);

    // Fresh at sheet time, then clock advances past exp right before signing!
    let fresh = f.sign_uri(&st, NOW_SECS + 60, NetworkSel::Devnet);
    let sheet = f.sheet(&fresh).unwrap();
    let grant = f.grant_for(&sheet);
    *f.net.now_secs.lock().unwrap() = NOW_SECS + 61;
    assert_eq!(
        f.approve(&fresh, grant.clone()).unwrap_err(),
        SignError::Stale
    );
    assert!(f.net.broadcasts().is_empty());
    // Grant remains unused because expiry failed before redemption.
    assert!(
        f.s.vault
            .check_grant(&grant, GrantKind::AppSign, Some(&f.wallet.0))
            .is_ok()
    );
}

#[test]
fn key_selection_skips_disabled_bounded_and_limited_keys_and_prefers_lowest_level() {
    let f = SignFixture::new();
    let pv = dpp::version::PlatformVersion::latest();
    let dpns = dpp::system_data_contracts::load_system_data_contract(
        dpp::system_data_contracts::SystemDataContract::DPNS,
        pv,
    )
    .unwrap();
    let st = StateTransition::DataContractCreate(
        dpp::state_transition::data_contract_create_transition::DataContractCreateTransition::V0(
            dpp::state_transition::data_contract_create_transition::DataContractCreateTransitionV0 {
                data_contract: dpp::version::TryIntoPlatformVersioned::try_into_platform_versioned(
                    dpns, pv,
                )
                .unwrap(),
                identity_nonce: 1,
                user_fee_increase: 0,
                signature_public_key_id: 0,
                signature: BinaryData::default(),
            },
        ),
    );
    // DataContractCreate accepts AUTHENTICATION at [CRITICAL, HIGH].
    // Construct an identity with:
    // - key 1: AUTH/CRITICAL (unbound)
    // - key 2: AUTH/HIGH (contract-bounded -> MUST be skipped!)
    // - key 4: AUTH/HIGH (V1 with budget -> MUST be skipped!)
    // - key 5: AUTH/HIGH (disabled -> MUST be skipped!)
    // - key 6: AUTH/HIGH (unbound, unlimited -> MUST win over CRITICAL key 1!)
    // - key 7: AUTH/HIGH (unbound, unlimited -> higher id than 6, loses tie)
    let mut base = f
        .net
        .identities
        .lock()
        .unwrap()
        .get(&id(ME))
        .unwrap()
        .clone();
    let pub_bytes = base.public_keys().get(&1).unwrap().data().clone();
    let keys_map = base.public_keys_mut();
    keys_map.clear();

    let make_v0 =
        |kid: u32, level: SecurityLevel, bounds: Option<ContractBounds>, disabled: bool| {
            let mut k = IdentityPublicKey::V0(
                dpp::identity::identity_public_key::v0::IdentityPublicKeyV0 {
                    id: kid,
                    purpose: Purpose::AUTHENTICATION,
                    security_level: level,
                    contract_bounds: bounds,
                    key_type: KeyType::ECDSA_SECP256K1,
                    read_only: false,
                    data: pub_bytes.clone(),
                    disabled_at: disabled.then_some(100),
                },
            );
            if disabled {
                k.set_disabled_at(100);
            }
            k
        };
    keys_map.insert(1, make_v0(1, SecurityLevel::CRITICAL, None, false));
    keys_map.insert(
        2,
        make_v0(
            2,
            SecurityLevel::HIGH,
            Some(ContractBounds::SingleContract { id: id(40) }),
            false,
        ),
    );
    keys_map.insert(
        4,
        IdentityPublicKey::V1(IdentityPublicKeyV1 {
            id: 4,
            purpose: Purpose::AUTHENTICATION,
            security_level: SecurityLevel::HIGH,
            contract_bounds: None,
            key_type: KeyType::ECDSA_SECP256K1,
            read_only: false,
            data: pub_bytes.clone(),
            disabled_at: None,
            total_budget: Some(100_000),
            expires_at: None,
        }),
    );
    keys_map.insert(5, make_v0(5, SecurityLevel::HIGH, None, true));
    keys_map.insert(6, make_v0(6, SecurityLevel::HIGH, None, false));
    keys_map.insert(7, make_v0(7, SecurityLevel::HIGH, None, false));

    let chosen = select_signing_key(&st, &base, &BTreeMap::new()).unwrap();
    assert_eq!(
        chosen.id(),
        6,
        "must skip bounded/limited/disabled and prefer HIGH over CRITICAL, then lowest id"
    );

    // If only bounded/limited/disabled keys remain -> NoEligibleKey.
    let keys_map = base.public_keys_mut();
    keys_map.remove(&1);
    keys_map.remove(&6);
    keys_map.remove(&7);
    assert_eq!(
        select_signing_key(&st, &base, &BTreeMap::new()).unwrap_err(),
        SignError::NoEligibleKey
    );
}

#[test]
fn grant_binding_refuses_mismatched_hash_or_identity() {
    let f = SignFixture::new();
    let st = credit_transfer_st(id(ME), 500_000_000, 0);
    let link = f.sign_uri(&st, NOW_SECS + 600, NetworkSel::Devnet);
    let sheet = f.sheet(&link).unwrap();

    // Grant bound to a different transition hash is refused and left unredeemed.
    let bad_hash = f.grant(sheet.identity_id, [0x99; 32], sheet.signing_key.key_id);
    assert_eq!(
        f.approve(&link, bad_hash.clone()).unwrap_err(),
        SignError::Platform(PlatformError::GrantInvalid)
    );
    assert!(
        f.s.vault
            .check_grant(&bad_hash, GrantKind::AppSign, Some(&f.wallet.0))
            .is_ok()
    );

    // Grant bound to a wrong key_id (not eligible for TRANSFER) is refused.
    let wrong_key = f.grant(sheet.identity_id, sheet.transition_hash_bytes, 2);
    assert_eq!(
        f.approve(&link, wrong_key).unwrap_err(),
        SignError::NoEligibleKey
    );
}

/// A transition that could not be sent holds its identity nonce for as long as
/// it can be sent again; a change of the keys also holds its revision, and a
/// batch holds none.
#[test]
fn a_kept_transition_holds_its_identity_nonce() {
    let f = SignFixture::new();
    let held = || {
        let held = f.s.platform.app_sign.held_nonces(f.wallet, id(ME));
        held.iter()
            .map(|h| (h.nonce, h.revision))
            .collect::<Vec<_>>()
    };
    let st = credit_transfer_st(id(ME), 1_000, 0);
    let link = f.sign_uri(&st, NOW_SECS + 600, NetworkSel::Devnet);
    let grant = f.grant_for(&f.sheet(&link).unwrap());
    f.net
        .queue_broadcast(Err(SignBroadcastError::Retryable(PlatformError::Timeout)));
    f.approve(&link, grant).unwrap_err();
    assert_eq!(held(), [(7, None)]);
    assert!(
        f.s.platform
            .app_sign
            .held_nonces(f.wallet, id(RECIPIENT))
            .is_empty()
    );
    f.net.queue_broadcast(Ok(()));
    f.retry(&link).unwrap();
    assert!(held().is_empty(), "sent");

    let update = HeldNonce::of(&identity_update_st(id(ME)), [0; 32]).unwrap();
    assert!(update.revision.is_some());
    // One Platform never takes holds nothing back.
    for (nonce, holds) in [
        (0, false),
        (1, true),
        ((1 << 40) - 1, true),
        (1 << 40, false),
    ] {
        let mut st = identity_update_st(id(ME));
        let StateTransition::IdentityUpdate(t) = &mut st else {
            unreachable!()
        };
        t.set_nonce(nonce);
        assert_eq!(HeldNonce::of(&st, [0; 32]).is_some(), holds, "{nonce}");
    }
}

impl SignFixture {
    /// A request whose sending failed with an unknown outcome, and its sheet.
    fn unclear(&self, link: &SignUri) -> SignSheet {
        let sheet = self.sheet(link).unwrap();
        let timeout = SignBroadcastError::Retryable(PlatformError::Timeout);
        self.net.queue_broadcast(Err(timeout));
        let refused = self.approve(link, self.grant_for(&sheet)).unwrap_err();
        assert_eq!(refused, SignError::BroadcastFailed);
        sheet
    }

    fn held(&self) -> usize {
        let sign = &self.s.platform.app_sign;
        sign.held_nonces(self.wallet, id(ME)).len()
    }

    fn forget(&self, link: &SignUri) {
        (self.engine)
            .block_on(forget(&self.s, self.wallet, link))
            .unwrap();
    }

    /// Where a change of the keys would sign after Platform's nonce `state`.
    fn key_change(&self, state: u64) -> Result<u64, String> {
        use super::super::withdrawal::{KeyChangeWaits, key_change_nonce};
        let at = (state, 1);
        let chosen = key_change_nonce(&self.s, self.wallet, id(ME), 0, at, (Vec::new(), None));
        self.engine.block_on(chosen).map_err(|e| match e {
            KeyChangeWaits::For { id } => id,
            other => panic!("{other:?}"),
        })
    }
}

/// Closing the sheet of a request that could not be sent drops its signed bytes:
/// they are sent no more, and the next write signs at the next nonce, never past
/// it. A lock drops nothing. Mutants: keep the bytes; drop them at a lock.
#[test]
fn closing_the_sheet_gives_its_nonce_to_the_next_write() {
    let f = SignFixture::new();
    let st = credit_transfer_st(id(ME), 250_000_000, 0);
    let link = f.sign_uri(&st, NOW_SECS + 600, NetworkSel::Devnet);
    let sheet = f.unclear(&link);
    f.engine.block_on(f.s.lock_vault()).unwrap();
    assert_eq!(f.held(), 1, "a lock leaves it");
    let waits = f.key_change(6).unwrap_err();
    assert_eq!(waits, hex::encode(sheet.transition_hash_bytes));

    f.forget(&link);
    assert_eq!(f.held(), 0);
    assert_eq!(f.key_change(6), Ok(7), "the next one, which was its own");
    assert_eq!(f.retry(&link).unwrap_err(), SignError::NothingToRetry);
    assert_eq!(f.net.broadcasts().len(), 1);
}

impl SignFixture {
    /// Waits for the reading after a confirmed request: it holds the identity's write
    /// lock.
    fn nonce_read(&self) {
        let locks = crate::platform::identity_writes::identity_locks(self.wallet, id(ME));
        drop(self.engine.block_on(locks.write.lock()));
    }
}

/// While Platform doesn't answer that reading, the person has the answer already and the
/// identity's next write waits, for a short time only; then nothing is kept. Mutants: read
/// before the answer; let the next write in meanwhile; wait for good.
#[test]
fn a_silent_platform_holds_up_no_confirmed_request() {
    use super::super::used_nonce::{CONFIRM_TIME, kept};
    let f = SignFixture::new();
    (f.s.withdrawal_nonces.silent).store(true, std::sync::atomic::Ordering::SeqCst);
    let st = credit_transfer_st(id(ME), 250_000_000, 0);
    let link = f.sign_uri(&st, NOW_SECS + 600, NetworkSel::Devnet);
    let sheet = f.sheet(&link).unwrap();
    f.approve(&link, f.grant_for(&sheet)).unwrap();
    let locks = crate::platform::identity_writes::identity_locks(f.wallet, id(ME));
    assert!(locks.write.try_lock().is_err(), "the reading is under way");
    let since = std::time::Instant::now();
    f.nonce_read();
    assert!(since.elapsed() < CONFIRM_TIME + std::time::Duration::from_secs(20));
    assert_eq!(kept(&f.s, f.wallet, id(ME)), None);
}

/// That reading holds up no close: it ends with the session. Mutant: read on.
#[test]
fn a_close_ends_the_reading_after_a_confirmed_request() {
    use super::super::used_nonce::CONFIRM_TIME;
    let f = SignFixture::new();
    (f.s.withdrawal_nonces.silent).store(true, std::sync::atomic::Ordering::SeqCst);
    let st = credit_transfer_st(id(ME), 250_000_000, 0);
    let link = f.sign_uri(&st, NOW_SECS + 600, NetworkSel::Devnet);
    let sheet = f.sheet(&link).unwrap();
    f.approve(&link, f.grant_for(&sheet)).unwrap();
    let since = std::time::Instant::now();
    let closed = f.engine.close_network(f.s.network().clone());
    f.engine.block_on(closed).unwrap();
    f.nonce_read();
    assert!(since.elapsed() < CONFIRM_TIME);
}

/// A confirmed request's nonce is kept as used once Platform shows it, also where the
/// first answer is from before it; while none does, nothing is claimed. Mutants: keep
/// nothing; ask once; keep it without an answer.
#[test]
fn a_confirmed_request_keeps_that_its_nonce_was_used() {
    use super::super::used_nonce::{kept, newest};
    for (waits, answers, used) in [
        (false, vec![(7, 1)], Some(7)),
        (true, vec![(7, 1)], Some(7)),
        (false, vec![(6, 1), (7, 2)], Some(7)),
        (false, vec![(6, 1)], None),
        (false, vec![], None),
    ] {
        let f = SignFixture::new();
        let st = credit_transfer_st(id(ME), 250_000_000, 0);
        let link = f.sign_uri(&st, NOW_SECS + 600, NetworkSel::Devnet);
        let states = &f.s.withdrawal_nonces.answers;
        (states.lock().unwrap()).insert(id(ME), answers.into());
        if waits {
            f.unclear(&link);
            f.net.queue_broadcast(Err(SignBroadcastError::Stale));
            f.net.queue_wait(Ok(()));
            f.retry(&link).unwrap();
        } else {
            let sheet = f.sheet(&link).unwrap();
            f.approve(&link, f.grant_for(&sheet)).unwrap();
        }
        f.nonce_read();
        assert_eq!(kept(&f.s, f.wallet, id(ME)).map(newest), used);
        let floor = f.s.withdrawal_nonces.floor(id(ME));
        assert_eq!(floor, used.map_or(0, |n| n + 1));
    }
}

/// Closing waits for the answer of a send that runs. Mutant: drop at once.
#[test]
fn closing_the_sheet_waits_for_a_retry_that_runs() {
    let f = SignFixture::new();
    let st = credit_transfer_st(id(ME), 250_000_000, 0);
    let link = f.sign_uri(&st, NOW_SECS + 600, NetworkSel::Devnet);
    f.unclear(&link);
    f.engine.block_on(async {
        let locks = identity_locks(f.wallet, id(ME));
        let retry = locks.write.lock().await;
        let mut close = std::pin::pin!(forget(&f.s, f.wallet, &link));
        assert!(futures_util::poll!(close.as_mut()).is_pending());
        assert_eq!(f.held(), 1);
        drop(retry);
        close.await.unwrap();
    });
    assert_eq!(f.held(), 0);
}

/// The same request once more after its sheet was closed is a new approval: its
/// old grant approves nothing, nothing is sent before a new one, and it is never
/// told as expired. Mutants: forget that its outcome isn't known; send the old
/// bytes when it comes back.
#[test]
fn a_request_closed_and_asked_again_needs_a_new_approval() {
    let f = SignFixture::new();
    let st = credit_transfer_st(id(ME), 250_000_000, 0);
    let link = f.sign_uri(&st, NOW_SECS + 600, NetworkSel::Devnet);
    let sheet = f.sheet(&link).unwrap();
    let first = f.grant_for(&sheet);
    f.net
        .queue_broadcast(Err(SignBroadcastError::Retryable(PlatformError::Timeout)));
    f.approve(&link, first.clone()).unwrap_err();
    f.forget(&link);

    let again = f.sheet(&link).unwrap();
    assert_eq!(again, sheet, "the whole review once more");
    let used = f.approve(&link, first).unwrap_err();
    assert_eq!(used, SignError::Platform(PlatformError::GrantInvalid));
    assert_eq!(f.net.broadcasts().len(), 1);
    f.net.queue_broadcast(Err(SignBroadcastError::Stale));
    f.net
        .queue_wait(Err(SignBroadcastError::Retryable(PlatformError::Timeout)));
    let refused = f.approve(&link, f.grant_for(&again)).unwrap_err();
    assert_eq!(refused, SignError::OutcomeUnknown, "the first may have run");
    assert_eq!(f.net.broadcasts().len(), 2);
}

#[test]
fn retry_broadcast_resends_byte_identical_signed_transition_and_maps_stale_nonce() {
    let f = SignFixture::new();
    let st = credit_transfer_st(id(ME), 250_000_000, 0);
    let link = f.sign_uri(&st, NOW_SECS + 600, NetworkSel::Devnet);
    let sheet = f.sheet(&link).unwrap();
    let grant = f.grant_for(&sheet);

    // First broadcast fails with a transient network error; second succeeds.
    f.net
        .queue_broadcast(Err(SignBroadcastError::Retryable(PlatformError::Timeout)));
    f.net.queue_broadcast(Ok(()));

    assert_eq!(
        f.approve(&link, grant).unwrap_err(),
        SignError::BroadcastFailed
    );
    let done = f.retry(&link).unwrap();
    assert_eq!(done.key_id, 3);

    let sent = f.net.broadcasts();
    assert_eq!(sent.len(), 2);
    assert_eq!(
        sent[0], sent[1],
        "retry MUST re-broadcast the exact identical signed bytes"
    );

    // A stale nonce error from Platform maps to SignError::Stale (`ac=stale`).
    let st2 = credit_transfer_st(id(ME), 300_000_000, 0);
    let link2 = f.sign_uri(&st2, NOW_SECS + 600, NetworkSel::Devnet);
    let sheet2 = f.sheet(&link2).unwrap();
    let grant2 = f.grant_for(&sheet2);
    f.net.queue_broadcast(Err(SignBroadcastError::Stale));
    let err = f.approve(&link2, grant2).unwrap_err();
    assert_eq!(err, SignError::Stale);
    assert_eq!(err.status(), Some(Status::Stale));
}

#[test]
fn unknown_identity_is_refused_with_failed_status() {
    let f = SignFixture::new();
    let st = credit_transfer_st(id(99), 1_000, 0);
    let link = f.sign_uri(&st, NOW_SECS + 600, NetworkSel::Devnet);
    let err = f.sheet(&link).unwrap_err();
    assert!(matches!(err, SignError::UnknownIdentity { .. }));
    assert_eq!(err.status(), Some(Status::Failed));
}

#[test]
fn wrong_wallet_names_holding_wallet_and_never_signs_silently() {
    let f = SignFixture::new();
    // Add a second wallet in the same network session; ME lives in `f.wallet`,
    // not in `other_wallet`.
    let other_phrase = b"zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo wrong";
    let other_wallet = f
        .engine
        .block_on(f.s.import_wallet(
            zeroize::Zeroizing::new(other_phrase.to_vec()),
            zeroize::Zeroizing::new(Vec::new()),
            crate::ImportOptions {
                name: Some("Savings".into()),
                ..crate::ImportOptions::default()
            },
        ))
        .unwrap();

    let st = credit_transfer_st(id(ME), 1_000, 0);
    let link = f.sign_uri(&st, NOW_SECS + 600, NetworkSel::Devnet);

    let err = f
        .engine
        .block_on(sheet_with_net(&*f.net, &f.s, other_wallet, &link))
        .unwrap_err();
    assert_eq!(
        err.status(),
        None,
        "wrong wallet must keep the request open"
    );
    assert!(err.keeps_open());
    match err {
        SignError::WrongWallet {
            wallet_id,
            identity,
            username,
            ..
        } => {
            assert_eq!(wallet_id, hex::encode(f.wallet.0));
            assert_eq!(identity, b58(&id(ME)));
            assert_eq!(username.as_deref(), Some("alice"));
        }
        other => panic!("expected WrongWallet, got {other:?}"),
    }

    // Switching to `f.wallet` succeeds cleanly on the exact same link.
    let sheet = f.sheet(&link).unwrap();
    assert_eq!(sheet.identity, b58(&id(ME)));
}

#[test]
fn retry_after_ambiguous_broadcast_resolves_landed_transition_even_past_exp() {
    let f = SignFixture::new();
    let st = credit_transfer_st(id(ME), 250_000_000, 0);
    let link = f.sign_uri(&st, NOW_SECS + 600, NetworkSel::Devnet);
    let sheet = f.sheet(&link).unwrap();
    let grant = f.grant_for(&sheet);

    // Initial broadcast ends unconfirmed (ambiguous: may have landed).
    f.net
        .queue_broadcast(Err(SignBroadcastError::Retryable(PlatformError::Timeout)));
    assert_eq!(
        f.approve(&link, grant).unwrap_err(),
        SignError::BroadcastFailed
    );

    // Advance past `exp`: retry must still work for already-approved parked bytes.
    *f.net.now_secs.lock().unwrap() = NOW_SECS + 1_200;
    *f.net.block_time_ms.lock().unwrap() = (NOW_SECS + 1_200) * 1000;

    // Retry hits a node that rejects with Stale, but wait_signed finds the
    // committed proof on Platform -> resolves cleanly to Ok(SignDone).
    f.net.queue_broadcast(Err(SignBroadcastError::Stale));
    f.net.queue_wait(Ok(()));
    let done = f.retry(&link).unwrap();
    assert_eq!(done.key_id, 3);
}

#[test]
fn retry_after_ambiguous_broadcast_never_returns_stale_or_rejected_when_unproved() {
    let f = SignFixture::new();
    for retry_err in [SignBroadcastError::Stale, SignBroadcastError::Rejected] {
        let st = credit_transfer_st(id(ME), 123_000_000, 0);
        let link = f.sign_uri(&st, NOW_SECS + 600, NetworkSel::Devnet);
        let sheet = f.sheet(&link).unwrap();
        let grant = f.grant_for(&sheet);

        f.net
            .queue_broadcast(Err(SignBroadcastError::Retryable(PlatformError::Timeout)));
        assert_eq!(
            f.approve(&link, grant).unwrap_err(),
            SignError::BroadcastFailed
        );

        // Retry returns Stale/Rejected and wait_signed cannot prove confirmation:
        // must return OutcomeUnknown (never Stale or Rejected) with no ac= status.
        f.net.queue_broadcast(Err(retry_err));
        f.net
            .queue_wait(Err(SignBroadcastError::Retryable(PlatformError::Timeout)));
        let err = f.retry(&link).unwrap_err();
        assert_eq!(err, SignError::OutcomeUnknown);
        assert_eq!(err.status(), None);
        assert!(!err.keeps_open());
    }
}

#[test]
fn reapproving_same_transition_after_ambiguous_broadcast_or_outcome_unknown_never_returns_stale() {
    let f = SignFixture::new();
    let st = credit_transfer_st(id(ME), 456_000_000, 0);
    let link = f.sign_uri(&st, NOW_SECS + 600, NetworkSel::Devnet);
    let sheet = f.sheet(&link).unwrap();

    // 1. Link A: initial broadcast times out -> parked with may_have_landed = true.
    f.net
        .queue_broadcast(Err(SignBroadcastError::Retryable(PlatformError::Timeout)));
    assert_eq!(
        f.approve(&link, f.grant_for(&sheet)).unwrap_err(),
        SignError::BroadcastFailed
    );

    // 2. User closes Link A and approves the identical URI re-sent as Link B.
    // Broadcast hits a node that rejects with Stale; must reuse parked bytes,
    // probe wait_signed, and return OutcomeUnknown (NEVER Stale).
    f.net.queue_broadcast(Err(SignBroadcastError::Stale));
    f.net
        .queue_wait(Err(SignBroadcastError::Retryable(PlatformError::Timeout)));
    let err_b = f.approve(&link, f.grant_for(&sheet)).unwrap_err();
    assert_eq!(err_b, SignError::OutcomeUnknown);
    assert_eq!(err_b.status(), None);
    let sent = f.net.broadcasts();
    assert_eq!(sent.len(), 2);
    assert_eq!(
        sent[0], sent[1],
        "re-approving a parked transition must reuse identical signed bytes"
    );

    // 3. Even after OutcomeUnknown removed the parked bytes, the ambiguous marker
    // stays so a third identical Link C STILL never returns Stale.
    f.net.queue_broadcast(Err(SignBroadcastError::Stale));
    f.net
        .queue_wait(Err(SignBroadcastError::Retryable(PlatformError::Timeout)));
    let err_c = f.approve(&link, f.grant_for(&sheet)).unwrap_err();
    assert_eq!(err_c, SignError::OutcomeUnknown);
    assert_eq!(err_c.status(), None);

    // 4. If a subsequent attempt probes wait_signed and finds the proof -> Ok(SignDone)
    // and clears the ambiguous marker.
    f.net.queue_broadcast(Err(SignBroadcastError::Stale));
    f.net.queue_wait(Ok(()));
    let done = f.approve(&link, f.grant_for(&sheet)).unwrap();
    assert_eq!(done.key_id, 3);
    assert!(
        !f.s.platform
            .app_sign
            .is_ambiguous(f.wallet, sheet.transition_hash_bytes)
    );
}

#[test]
fn expired_resent_link_after_ambiguous_broadcast_or_outcome_unknown_never_returns_stale() {
    let f = SignFixture::new();
    let st = credit_transfer_st(id(ME), 789_000_000, 0);
    let link = f.sign_uri(&st, NOW_SECS + 600, NetworkSel::Devnet);
    let sheet = f.sheet(&link).unwrap();

    // 1. Link A hits Retryable -> parked + ambiguous marker set.
    f.net
        .queue_broadcast(Err(SignBroadcastError::Retryable(PlatformError::Timeout)));
    assert_eq!(
        f.approve(&link, f.grant_for(&sheet)).unwrap_err(),
        SignError::BroadcastFailed
    );

    // 2. Clock moves past `exp` (both wallet clock and Platform block time).
    *f.net.now_secs.lock().unwrap() = NOW_SECS + 1_200;
    *f.net.block_time_ms.lock().unwrap() = (NOW_SECS + 1_200) * 1000;

    // Sheet for the expired identical URI must return OutcomeUnknown, NEVER Stale.
    let sheet_err = f.sheet(&link).unwrap_err();
    assert_eq!(sheet_err, SignError::OutcomeUnknown);
    assert_eq!(sheet_err.status(), None);

    // Approve for the expired identical URI while bytes are parked resolves the
    // parked bytes without signing: if wait_signed proves it landed -> Ok(SignDone).
    f.net.queue_broadcast(Err(SignBroadcastError::Stale));
    f.net.queue_wait(Ok(()));
    let done = f.approve(&link, f.grant_for(&sheet)).unwrap();
    assert_eq!(done.key_id, 3);

    // 3. OutcomeUnknown case (nothing parked, only ambiguous marker remains) past exp:
    let st2 = credit_transfer_st(id(ME), 790_000_000, 0);
    let link2 = f.sign_uri(&st2, NOW_SECS + 2_000, NetworkSel::Devnet);
    let sheet2 = f.sheet(&link2).unwrap();

    f.net
        .queue_broadcast(Err(SignBroadcastError::Retryable(PlatformError::Timeout)));
    assert_eq!(
        f.approve(&link2, f.grant_for(&sheet2)).unwrap_err(),
        SignError::BroadcastFailed
    );
    f.net.queue_broadcast(Err(SignBroadcastError::Stale));
    f.net
        .queue_wait(Err(SignBroadcastError::Retryable(PlatformError::Timeout)));
    assert_eq!(f.retry(&link2).unwrap_err(), SignError::OutcomeUnknown);

    // Advance past link2's exp: both sheet and approve must return OutcomeUnknown, never Stale.
    *f.net.now_secs.lock().unwrap() = NOW_SECS + 3_000;
    *f.net.block_time_ms.lock().unwrap() = (NOW_SECS + 3_000) * 1000;
    assert_eq!(f.sheet(&link2).unwrap_err(), SignError::OutcomeUnknown);
    assert_eq!(
        f.approve(&link2, f.grant_for(&sheet2)).unwrap_err(),
        SignError::OutcomeUnknown
    );
}

fn document_create_st(owner: Identifier, deposit: Option<u64>) -> StateTransition {
    use dpp::platform_value::Value;
    let data = [
        ("members", Value::Array(vec![Value::Bytes32([7; 32])])),
        ("targetContractId", Value::Bytes32([8; 32])),
        ("submittedCharterId", Value::Bytes32([9; 32])),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect();
    let create = DocumentCreateTransition::V0(DocumentCreateTransitionV0 {
        base: DocumentBaseTransition::V0(DocumentBaseTransitionV0 {
            id: id(50),
            identity_contract_nonce: 3,
            document_type_name: "electedCharter".into(),
            data_contract_id: charters().id(),
        }),
        entropy: [7; 32],
        data,
        prefunded_voting_balance: deposit.map(|credits| ("byTeam".to_owned(), credits)),
    });
    StateTransition::Batch(BatchTransition::V1(BatchTransitionV1 {
        owner_id: owner,
        transitions: vec![BatchedTransition::Document(DocumentTransition::Create(
            create,
        ))],
        user_fee_increase: 0,
        signature_public_key_id: 0,
        signature: BinaryData::default(),
    }))
}

#[test]
fn document_create_shows_its_prefunded_contest_deposit() {
    let f = SignFixture::new();
    let me = f
        .net
        .identities
        .lock()
        .unwrap()
        .get(&id(ME))
        .unwrap()
        .clone();
    let key = me.public_keys().get(&2).unwrap().clone();
    let contracts = BTreeMap::from([(charters().id(), charters())]);
    let describe =
        |st: &StateTransition| describe_transition(st, &me, &key, &contracts, DashNetwork::Testnet);

    let desc = describe(&document_create_st(id(ME), Some(50_000_000_000)));
    let deposit = "0.5 DASH (50000000000 credits)";
    assert!(desc.warnings.contains(&SignWarning::MovesFunds));
    assert!(desc.summary.contains(deposit), "{}", desc.summary);
    let item = &desc.items[0];
    assert!(item.warning.as_deref().is_some_and(|w| w.contains(deposit)));
    assert!(
        item.fields
            .iter()
            .any(|f| f.label == "Contest deposit" && f.value == deposit)
    );
    assert!(
        item.fields
            .iter()
            .any(|f| f.label == "Contested index" && f.value == "byTeam")
    );

    let row = |label: &str| {
        item.fields
            .iter()
            .find(|f| f.label == label)
            .map(|f| f.value.clone())
    };
    assert_eq!(
        row("members"),
        Some(format!("[{}]", b58(&Identifier::new([7; 32]))))
    );
    assert_eq!(
        row("targetContractId"),
        Some(b58(&Identifier::new([8; 32])))
    );
    assert_eq!(
        row("submittedCharterId"),
        Some(b58(&Identifier::new([9; 32])))
    );

    let plain = describe(&document_create_st(id(ME), None));
    assert!(!plain.warnings.contains(&SignWarning::MovesFunds));
    assert_eq!(plain.summary, "#1: Create electedCharter document");
    assert_eq!(plain.items[0].warning, None);
}

fn charters() -> DataContract {
    dpp::system_data_contracts::load_system_data_contract(
        dpp::system_data_contracts::SystemDataContract::ModerationCharters,
        dpp::version::PlatformVersion::latest(),
    )
    .unwrap()
}

#[test]
fn decodes_and_describes_yappr_sign_vector() {
    use dpp::state_transition::identity_update_transition::accessors::IdentityUpdateTransitionAccessorsV0;
    use dpp::state_transition::public_key_in_creation::accessors::IdentityPublicKeyInCreationV0Getters;
    // `transition` of Yappr's `dashpay://sign` vector (APP_CONNECT_PROFILE.md).
    let bytes = hex::decode("060012da8c5025bda98d7aa169fcabdc07236bc7686346f76dd1008137fc7a5a1d3e01010100060002030101c506e6486ac65281fd872b56b9b61170a47f60056bb99c2e0e0a6ded4de4f881107375626d6974746564436861727465720021027b68c749e9f223a40fe727a548c55d88e8e024740a96940e8b394390b4b30be2412059349334ec9b6003180982cd1434bee9709a4fd3ed8095b946e8ba71c81b879705a6b4cde9a14e51ed0cd9b9f22f53e9c4ea16cdf4a1730caf2561196348768900000000").unwrap();
    let (st, owner, _) = decode_unsigned_identity_transition(&bytes).unwrap();
    assert_eq!(b58(&owner), "2GbdAouQuca93htg2Vd1baGfTvD5rrHYH9grazrk1s65");
    let StateTransition::IdentityUpdate(update) = &st else {
        panic!("not an IdentityUpdate");
    };
    assert_eq!((update.revision(), update.nonce()), (1, 1));
    let [added] = update.public_keys_to_add() else {
        panic!("one added key");
    };
    assert_eq!(added.id(), 6);
    assert_eq!(added.purpose(), Purpose::DECRYPTION);
    assert_eq!(added.security_level(), SecurityLevel::MEDIUM);
    assert_eq!(
        added.contract_bounds(),
        Some(&ContractBounds::SingleContractDocumentType {
            id: charters().id(),
            document_type_name: "submittedCharter".into(),
        })
    );
    // The added key's proof of possession signs the same bytes the wallet signs.
    dashcore::signer::verify_data_signature(
        &st.signable_bytes().unwrap(),
        added.signature().as_slice(),
        added.data().as_slice(),
    )
    .unwrap();

    let f = SignFixture::new();
    let me = f
        .net
        .identities
        .lock()
        .unwrap()
        .get(&id(ME))
        .unwrap()
        .clone();
    let master = me.public_keys().get(&0).unwrap().clone();
    let desc = describe_transition(&st, &me, &master, &BTreeMap::new(), DashNetwork::Testnet);
    assert!(desc.description_complete);
    assert_eq!(desc.warnings, vec![SignWarning::MasterKey]);
    assert!(desc.items[0].fields.iter().any(|f| f.label == "Bounds"
        && f.value
            == format!(
                "Document type submittedCharter in contract {}",
                b58(&charters().id())
            )));
}

#[test]
fn document_batch_registers_its_contract_before_broadcast_and_signs_with_high_key() {
    let f = SignFixture::new();
    f.net
        .contracts
        .lock()
        .unwrap()
        .insert(charters().id(), charters());
    let link = f.sign_uri(
        &document_create_st(id(ME), Some(50_000_000_000)),
        NOW_SECS + 300,
        NetworkSel::Devnet,
    );
    let sheet = f.sheet(&link).unwrap();
    assert_eq!(sheet.signing_key.security_level, "HIGH");
    assert!(
        f.net.registered.lock().unwrap().is_empty(),
        "a sheet registers nothing"
    );

    let done = f.approve(&link, f.grant_for(&sheet)).unwrap();
    assert_eq!(done.key_id, sheet.signing_key.key_id);
    assert_eq!(*f.net.registered.lock().unwrap(), vec![charters().id()]);
    assert_eq!(*f.net.registered_at_broadcast.lock().unwrap(), vec![1]);
}

#[test]
fn document_text_arrays_keep_their_element_boundaries() {
    use super::super::app_sign_describe::document_value_text;
    use dpp::platform_value::Value;
    let text = |items: &[&str]| {
        document_value_text(
            &Value::Array(items.iter().map(|t| Value::Text((*t).into())).collect()),
            false,
        )
    };
    assert_eq!(text(&["a, b"]), r#"["a, b"]"#);
    assert_eq!(text(&["a", "b"]), r#"["a", "b"]"#);
    assert_eq!(text(&[]), "[]");
    assert_eq!(
        document_value_text(&Value::Text("plain".into()), false),
        "plain"
    );
}

fn make_test_token_contract(contract_id: Identifier, singular: &str, decimals: u8) -> DataContract {
    use dpp::data_contract::associated_token::token_configuration::TokenConfiguration;
    use dpp::data_contract::associated_token::token_configuration::v0::TokenConfigurationV0;
    use dpp::data_contract::associated_token::token_configuration_convention::TokenConfigurationConvention;
    use dpp::data_contract::associated_token::token_configuration_convention::v0::TokenConfigurationConventionV0;
    use dpp::data_contract::associated_token::token_configuration_localization::TokenConfigurationLocalization;
    use dpp::data_contract::associated_token::token_configuration_localization::v0::TokenConfigurationLocalizationV0;
    use dpp::data_contract::config::DataContractConfig;
    use dpp::data_contract::config::v1::DataContractConfigV1;
    use dpp::data_contract::v1::DataContractV1;

    let mut localizations = BTreeMap::new();
    localizations.insert(
        "en".to_string(),
        TokenConfigurationLocalization::V0(TokenConfigurationLocalizationV0 {
            should_capitalize: true,
            singular_form: singular.to_string(),
            plural_form: format!("{singular}s"),
        }),
    );
    let mut cfg = TokenConfigurationV0::default_most_restrictive();
    cfg.conventions = TokenConfigurationConvention::V0(TokenConfigurationConventionV0 {
        localizations,
        decimals,
    });
    let tokens = BTreeMap::from([(0u16, TokenConfiguration::V0(cfg))]);
    DataContract::V1(DataContractV1 {
        id: contract_id,
        config: DataContractConfig::V1(DataContractConfigV1::default()),
        version: 1,
        owner_id: id(40),
        document_types: BTreeMap::new(),
        schema_defs: None,
        created_at: None,
        updated_at: None,
        created_at_block_height: None,
        updated_at_block_height: None,
        created_at_epoch: None,
        updated_at_epoch: None,
        groups: BTreeMap::new(),
        tokens,
        keywords: Vec::new(),
        description: None,
    })
}

fn batch_st(
    owner: Identifier,
    transitions: Vec<
        dpp::state_transition::batch_transition::batched_transition::BatchedTransition,
    >,
) -> StateTransition {
    use dpp::state_transition::batch_transition::{BatchTransition, BatchTransitionV1};
    StateTransition::Batch(BatchTransition::V1(BatchTransitionV1 {
        owner_id: owner,
        transitions,
        user_fee_increase: 0,
        signature_public_key_id: 0,
        signature: BinaryData::default(),
    }))
}

/// A change to a token's rules shows who gets the right it gives above the
/// change itself, and says how much of a long change it shows.
#[test]
fn describe_rule_change_names_its_taker_first() {
    use dpp::data_contract::associated_token::token_configuration_convention::TokenConfigurationConvention;
    use dpp::data_contract::associated_token::token_configuration_convention::v0::TokenConfigurationConventionV0;
    use dpp::data_contract::associated_token::token_configuration_item::TokenConfigurationChangeItem as Change;
    use dpp::data_contract::associated_token::token_configuration_localization::TokenConfigurationLocalization;
    use dpp::data_contract::associated_token::token_configuration_localization::v0::TokenConfigurationLocalizationV0;
    use dpp::data_contract::associated_token::token_perpetual_distribution::TokenPerpetualDistribution;
    use dpp::data_contract::associated_token::token_perpetual_distribution::distribution_function::DistributionFunction;
    use dpp::data_contract::associated_token::token_perpetual_distribution::distribution_recipient::TokenDistributionRecipient as To;
    use dpp::data_contract::associated_token::token_perpetual_distribution::reward_distribution_type::RewardDistributionType;
    use dpp::data_contract::associated_token::token_perpetual_distribution::v0::TokenPerpetualDistributionV0;
    use dpp::data_contract::change_control_rules::authorized_action_takers::AuthorizedActionTakers as Who;
    use dpp::state_transition::batch_transition::batched_transition::token_config_update_transition::{
        TokenConfigUpdateTransition, v0::TokenConfigUpdateTransitionV0,
    };
    use dpp::state_transition::batch_transition::batched_transition::token_transition::TokenTransition;

    let f = SignFixture::new();
    let me = (f.net.identities.lock().unwrap())
        .get(&id(ME))
        .unwrap()
        .clone();
    let key = me.public_keys().get(&1).unwrap();
    let rows = |change: Change| {
        let st = batch_st(
            id(ME),
            vec![BatchedTransition::Token(TokenTransition::ConfigUpdate(
                TokenConfigUpdateTransition::V0(TokenConfigUpdateTransitionV0 {
                    base: token_base(id(50)),
                    update_token_configuration_item: change,
                    public_note: None,
                }),
            ))],
        );
        let desc = describe_transition(&st, &me, key, &BTreeMap::new(), DashNetwork::Regtest);
        assert!(!desc.description_complete);
        let fields = &desc.items[0].fields;
        let from = (fields.iter())
            .position(|f| f.label == "Who gets it" || f.label == "Change")
            .unwrap();
        (fields[from..].iter())
            .map(|f| (f.label.clone(), f.value.clone()))
            .collect::<Vec<_>>()
    };

    let other = format!("Identity {}", b58(&id(RECIPIENT)));
    for (change, who) in [
        (
            Change::ManualMinting(Who::Identity(id(RECIPIENT))),
            other.as_str(),
        ),
        (Change::Freeze(Who::Group(3)), "Group 3 of the contract"),
        (
            Change::MaxSupplyAdminGroup(Who::ContractOwner),
            "The contract's owner",
        ),
        (
            Change::UnfreezeAdminGroup(Who::MainGroup),
            "The contract's main group",
        ),
        (Change::EmergencyAction(Who::NoOne), "Nobody"),
        (Change::MainControlGroup(Some(1)), "Group 1 of the contract"),
        (
            Change::NewTokensDestinationIdentity(Some(id(RECIPIENT))),
            other.as_str(),
        ),
    ] {
        let text = format!("{change:?}");
        let rows = rows(change);
        assert_eq!(rows[0], ("Who gets it".into(), who.into()), "{text}");
        assert_eq!(rows[1], ("Change".into(), text));
        assert_eq!(rows.len(), 2);
    }
    let perpetual = |to| {
        TokenPerpetualDistribution::V0(TokenPerpetualDistributionV0 {
            distribution_type: RewardDistributionType::BlockBasedDistribution {
                interval: 100,
                function: DistributionFunction::FixedAmount { amount: 5 },
            },
            distribution_recipient: to,
        })
    };
    for (to, who) in [
        (To::ContractOwner, "The contract's owner"),
        (To::Identity(id(RECIPIENT)), other.as_str()),
        (To::EvonodesByParticipation, "Evonodes"),
    ] {
        let rows = rows(Change::PerpetualDistribution(Some(perpetual(to))));
        assert_eq!(rows[0], ("Who gets it".into(), who.into()));
        assert_eq!(rows[1].0, "Change");
    }
    assert_eq!(
        rows(Change::PerpetualDistribution(None)),
        [(
            "Change".to_owned(),
            "PerpetualDistribution(None)".to_owned()
        )]
    );
    assert_eq!(
        rows(Change::MaxSupply(Some(7))),
        [("Change".to_owned(), "MaxSupply(Some(7))".to_owned())]
    );

    let words = |n: u8| {
        TokenConfigurationLocalization::V0(TokenConfigurationLocalizationV0 {
            should_capitalize: true,
            singular_form: format!("coin{n}"),
            plural_form: format!("coins{n}"),
        })
    };
    let long = Change::Conventions(TokenConfigurationConvention::V0(
        TokenConfigurationConventionV0 {
            localizations: (10..40).map(|n| (format!("l{n}"), words(n))).collect(),
            decimals: 2,
        },
    ));
    let total = format!("{long:?}").chars().count();
    assert!(total > 1024);
    let rows = rows(long);
    assert_eq!(rows[0].1.chars().count(), 1024);
    assert_eq!(
        rows[1],
        ("Characters shown".into(), format!("1024 of {total}"))
    );
}

fn token_base(contract_id: Identifier) -> dpp::state_transition::batch_transition::batched_transition::token_base_transition::TokenBaseTransition{
    use dpp::state_transition::batch_transition::batched_transition::token_base_transition::{
        TokenBaseTransition, v0::TokenBaseTransitionV0,
    };
    TokenBaseTransition::V0(TokenBaseTransitionV0 {
        identity_contract_nonce: 1,
        token_contract_position: 0,
        data_contract_id: contract_id,
        token_id: id(41),
        using_group_info: None,
    })
}

/// A short text is shown whole, with a sign of its own in it too.
#[test]
fn text_rows_say_whether_all_of_a_text_is_shown() {
    use super::super::app_sign_describe::text_rows;
    for (note, whole) in [
        ("rent \u{FFFD} May", true),
        ("rent\nMay", true),
        ("rent\u{200B}May", false),
    ] {
        assert_eq!(text_rows("Public note", note, 256, false).1, whole);
    }
}

#[test]
fn describe_sanitizes_crafted_token_name_document_type_bounds_and_public_note() {
    use dpp::state_transition::batch_transition::batched_transition::BatchedTransition;
    use dpp::state_transition::batch_transition::batched_transition::document_base_transition::{
        DocumentBaseTransition, v0::DocumentBaseTransitionV0,
    };
    use dpp::state_transition::batch_transition::batched_transition::document_create_transition::{
        DocumentCreateTransition, v0::DocumentCreateTransitionV0,
    };
    use dpp::state_transition::batch_transition::batched_transition::document_transition::DocumentTransition;
    use dpp::state_transition::batch_transition::batched_transition::token_burn_transition::{
        TokenBurnTransition, v0::TokenBurnTransitionV0,
    };
    use dpp::state_transition::batch_transition::batched_transition::token_direct_purchase_transition::{
        TokenDirectPurchaseTransition, v0::TokenDirectPurchaseTransitionV0,
    };
    use dpp::state_transition::batch_transition::batched_transition::token_mint_transition::{
        TokenMintTransition, v0::TokenMintTransitionV0,
    };
    use dpp::state_transition::batch_transition::batched_transition::token_transfer_transition::{
        TokenTransferTransition, v0::TokenTransferTransitionV0,
    };
    use dpp::state_transition::batch_transition::batched_transition::token_transition::TokenTransition;

    let f = SignFixture::new();
    let me = f
        .net
        .identities
        .lock()
        .unwrap()
        .get(&id(ME))
        .unwrap()
        .clone();
    let key = me.public_keys().get(&1).unwrap();
    let contract_id = id(50);

    let has_forbidden = |s: &str| {
        s.chars().any(|c| {
            c.is_control()
                || matches!(
                    c,
                    '\u{061C}'
                        | '\u{200B}'
                        | '\u{200E}'
                        | '\u{200F}'
                        | '\u{202A}'..='\u{202E}'
                        | '\u{2066}'..='\u{2069}'
                        | '\u{FEFF}'
                )
        })
    };

    // 1. Crafted token names (bidi, control, format, >64 chars, quotation marks) are refused -> base units only.
    let buy = batch_st(
        id(ME),
        vec![BatchedTransition::Token(TokenTransition::DirectPurchase(
            TokenDirectPurchaseTransition::V0(TokenDirectPurchaseTransitionV0 {
                base: token_base(contract_id),
                token_count: 1,
                total_agreed_price: 10_000_000_000_000,
            }),
        ))],
    );
    for crafted in [
        "Coin\u{202E}0.01",
        "Coin\nFake",
        "Coin\u{200B}Zero",
        &"T".repeat(65),
        // Quotation marks.
        "Coin\"1",
        "Coin”1",
        "Coin″1",
        "Coin''1",
    ] {
        let contracts = BTreeMap::from([(
            contract_id,
            make_test_token_contract(contract_id, crafted, 0),
        )]);
        let desc = describe_transition(&buy, &me, key, &contracts, DashNetwork::Regtest);
        assert!(
            !has_forbidden(&desc.summary),
            "summary leaked control/bidi for {crafted:?}: {}",
            desc.summary
        );
        assert!(
            desc.summary.contains("1 base units"),
            "expected base-units fallback for {crafted:?}, got {}",
            desc.summary
        );
        assert!(
            !desc.summary.contains("Coin"),
            "crafted token name must not appear: {}",
            desc.summary
        );
        // The sheet names the token by its contract.
        for (label, value) in [
            ("Contract ID", b58(&contract_id)),
            ("Token position", "0".to_owned()),
        ] {
            assert!(
                (desc.items[0].fields.iter()).any(|f| f.label == label && f.value == value),
                "{label} of {crafted:?}"
            );
        }
        for item in &desc.items {
            assert!(!has_forbidden(&item.heading));
            for field in &item.fields {
                assert!(
                    !has_forbidden(&field.value),
                    "field {} leaked control/bidi",
                    field.label
                );
            }
        }
    }

    // Legitimate token name stays intact.
    let good_contracts = BTreeMap::from([(
        contract_id,
        make_test_token_contract(contract_id, "Dash Dollar", 0),
    )]);
    let good_desc = describe_transition(&buy, &me, key, &good_contracts, DashNetwork::Regtest);
    assert!(good_desc.summary.contains("1 “Dash Dollar” (1 base units)"));

    // 2. Crafted document_type_name in Batch document transition and in format_bounds.
    let crafted_doc = "order\u{202E}0.01\n\u{2066}\u{061C}";
    let doc_st = batch_st(
        id(ME),
        vec![BatchedTransition::Document(DocumentTransition::Create(
            DocumentCreateTransition::V0(DocumentCreateTransitionV0 {
                base: DocumentBaseTransition::V0(DocumentBaseTransitionV0 {
                    id: id(60),
                    identity_contract_nonce: 1,
                    document_type_name: crafted_doc.to_owned(),
                    data_contract_id: contract_id,
                }),
                entropy: [0u8; 32],
                data: BTreeMap::new(),
                prefunded_voting_balance: None,
            }),
        ))],
    );
    let doc_desc = describe_transition(&doc_st, &me, key, &BTreeMap::new(), DashNetwork::Regtest);
    assert!(
        !has_forbidden(&doc_desc.summary),
        "doc summary leaked: {}",
        doc_desc.summary
    );
    assert!(
        doc_desc
            .summary
            .contains("Create order\u{FFFD}0.01↵\u{FFFD} document"),
        "got {}",
        doc_desc.summary
    );
    let doc_type_field = doc_desc.items[0]
        .fields
        .iter()
        .find(|f| f.label == "Document type")
        .unwrap();
    assert_eq!(doc_type_field.value, "order\u{FFFD}0.01↵\u{FFFD}");

    let bounded_key = IdentityPublicKeyInCreation::V0(IdentityPublicKeyInCreationV0 {
        id: 11,
        key_type: KeyType::ECDSA_SECP256K1,
        purpose: Purpose::AUTHENTICATION,
        security_level: SecurityLevel::HIGH,
        contract_bounds: Some(ContractBounds::SingleContractDocumentType {
            id: contract_id,
            document_type_name: crafted_doc.to_owned(),
        }),
        read_only: false,
        data: BinaryData::new(vec![0x02; 33]),
        signature: BinaryData::default(),
    });
    let upd_st =
        StateTransition::IdentityUpdate(IdentityUpdateTransition::V0(IdentityUpdateTransitionV0 {
            identity_id: id(ME),
            revision: 2,
            nonce: 9,
            add_public_keys: vec![bounded_key],
            disable_public_keys: vec![],
            user_fee_increase: 0,
            signature_public_key_id: 0,
            signature: BinaryData::default(),
        }));
    let upd_desc = describe_transition(&upd_st, &me, key, &BTreeMap::new(), DashNetwork::Regtest);
    let bounds_field = upd_desc.items[0]
        .fields
        .iter()
        .find(|f| f.label == "Bounds")
        .unwrap();
    assert!(
        !has_forbidden(&bounds_field.value),
        "bounds leaked: {}",
        bounds_field.value
    );
    assert!(
        bounds_field
            .value
            .starts_with("Document type order\u{FFFD}0.01↵\u{FFFD} in contract ")
    );

    // 3. Crafted public_note on Transfer, Mint, and Burn.
    let crafted_note = Some("Pay\u{202E}0.01\n\u{200F}\u{200B}now".to_owned());
    let note_transitions = [
        batch_st(
            id(ME),
            vec![BatchedTransition::Token(TokenTransition::Transfer(
                TokenTransferTransition::V0(TokenTransferTransitionV0 {
                    base: token_base(contract_id),
                    amount: 5,
                    recipient_id: id(RECIPIENT),
                    public_note: crafted_note.clone(),
                    shared_encrypted_note: None,
                    private_encrypted_note: None,
                }),
            ))],
        ),
        batch_st(
            id(ME),
            vec![BatchedTransition::Token(TokenTransition::Mint(
                TokenMintTransition::V0(TokenMintTransitionV0 {
                    base: token_base(contract_id),
                    issued_to_identity_id: Some(id(RECIPIENT)),
                    amount: 5,
                    public_note: crafted_note.clone(),
                }),
            ))],
        ),
        batch_st(
            id(ME),
            vec![BatchedTransition::Token(TokenTransition::Burn(
                TokenBurnTransition::V0(TokenBurnTransitionV0 {
                    base: token_base(contract_id),
                    burn_amount: 5,
                    public_note: crafted_note,
                }),
            ))],
        ),
    ];
    for st in &note_transitions {
        let desc = describe_transition(st, &me, key, &good_contracts, DashNetwork::Regtest);
        let note_field = desc.items[0]
            .fields
            .iter()
            .find(|f| f.label == "Public note")
            .unwrap();
        assert!(
            !has_forbidden(&note_field.value),
            "note leaked: {}",
            note_field.value
        );
        assert_eq!(note_field.value, "Pay\u{FFFD}0.01↵\u{FFFD}now");
        assert!(!desc.description_complete);
    }

    // An overlong public_note shows its first 256 characters.
    let long_note_st = batch_st(
        id(ME),
        vec![BatchedTransition::Token(TokenTransition::Burn(
            TokenBurnTransition::V0(TokenBurnTransitionV0 {
                base: token_base(contract_id),
                burn_amount: 1,
                public_note: Some("n".repeat(300)),
            }),
        ))],
    );
    let long_desc = describe_transition(
        &long_note_st,
        &me,
        key,
        &good_contracts,
        DashNetwork::Regtest,
    );
    let long_field = long_desc.items[0]
        .fields
        .iter()
        .find(|f| f.label == "Public note")
        .unwrap();
    assert_eq!(long_field.value.chars().count(), 256);
    // A row of its own says so, and the raw fields hold all of it.
    let cut = (long_desc.items[0].fields.iter()).find(|f| f.label == "Characters shown");
    assert_eq!(cut.unwrap().value, "256 of 300");
    assert!(!long_desc.description_complete);
    assert!(long_desc.raw_fields_json.contains(&"n".repeat(300)));

    // Control-only document_type_name falls back to "(invalid)" and control-only public_note shows a sign.
    let empty_doc_st = batch_st(
        id(ME),
        vec![BatchedTransition::Document(DocumentTransition::Create(
            DocumentCreateTransition::V0(DocumentCreateTransitionV0 {
                base: DocumentBaseTransition::V0(DocumentBaseTransitionV0 {
                    id: id(62),
                    identity_contract_nonce: 2,
                    document_type_name: "\u{202E}\u{0007}".to_owned(),
                    data_contract_id: contract_id,
                }),
                entropy: [0u8; 32],
                data: BTreeMap::new(),
                prefunded_voting_balance: None,
            }),
        ))],
    );
    let empty_doc_desc = describe_transition(
        &empty_doc_st,
        &me,
        key,
        &BTreeMap::new(),
        DashNetwork::Regtest,
    );
    assert!(empty_doc_desc.summary.contains("Create (invalid) document"));

    let empty_note_st = batch_st(
        id(ME),
        vec![BatchedTransition::Token(TokenTransition::Burn(
            TokenBurnTransition::V0(TokenBurnTransitionV0 {
                base: token_base(contract_id),
                burn_amount: 1,
                public_note: Some("\u{202E}\u{0007}".to_owned()),
            }),
        ))],
    );
    let empty_note_desc = describe_transition(
        &empty_note_st,
        &me,
        key,
        &good_contracts,
        DashNetwork::Regtest,
    );
    let note = (empty_note_desc.items[0].fields.iter()).find(|f| f.label == "Public note");
    assert_eq!(note.unwrap().value, "\u{FFFD}");

    // 4. Crafted contested index, document property names, and document property values.
    use dpp::platform_value::Value;
    let crafted_data = BTreeMap::from([
        (
            "title\u{202E}0.01\n".to_owned(),
            Value::Text("Pay\u{202E}0.01\u{200B}\nnow".to_owned()),
        ),
        (
            "tags\u{2066}".to_owned(),
            Value::Array(vec![
                Value::Text("a\u{202E}b".to_owned()),
                Value::Text("c\u{2066}d".to_owned()),
            ]),
        ),
        (
            "meta\u{061C}".to_owned(),
            Value::Map(vec![(
                Value::Text("k\u{202E}1".to_owned()),
                Value::Text("v\u{200F}2".to_owned()),
            )]),
        ),
    ]);
    let contest_st = batch_st(
        id(ME),
        vec![BatchedTransition::Document(DocumentTransition::Create(
            DocumentCreateTransition::V0(DocumentCreateTransitionV0 {
                base: DocumentBaseTransition::V0(DocumentBaseTransitionV0 {
                    id: id(63),
                    identity_contract_nonce: 3,
                    document_type_name: "charter\u{202E}1".to_owned(),
                    data_contract_id: contract_id,
                }),
                entropy: [0u8; 32],
                data: crafted_data,
                prefunded_voting_balance: Some((
                    "byTeam\u{202E}0.01\n\u{2066}".to_owned(),
                    50_000_000_000,
                )),
            }),
        ))],
    );
    let contest_desc = describe_transition(
        &contest_st,
        &me,
        key,
        &BTreeMap::new(),
        DashNetwork::Regtest,
    );
    assert!(!has_forbidden(&contest_desc.summary));
    for item in &contest_desc.items {
        assert!(!has_forbidden(&item.heading));
        for field in &item.fields {
            assert!(
                !has_forbidden(&field.label),
                "field label leaked control/bidi: {:?}",
                field.label
            );
            assert!(
                !has_forbidden(&field.value),
                "field {} leaked control/bidi: {:?}",
                field.label,
                field.value
            );
        }
    }
    let find_field = |label: &str| {
        contest_desc.items[0]
            .fields
            .iter()
            .find(|f| f.label == label)
            .map(|f| f.value.as_str())
    };
    for (label, value) in [
        ("Contested index", "byTeam\u{FFFD}0.01↵\u{FFFD}"),
        ("title\u{FFFD}0.01↵", "Pay\u{FFFD}0.01\u{FFFD}↵now"),
        ("tags\u{FFFD}", "[\"a\u{FFFD}b\", \"c\u{FFFD}d\"]"),
        ("meta\u{FFFD}", "{\"k\u{FFFD}1\":\"v\u{FFFD}2\"}"),
    ] {
        assert_eq!(find_field(label), Some(value));
    }
    // The raw fields write such characters out.
    let raw = &contest_desc.raw_fields_json;
    assert!(
        !raw.chars()
            .any(|c| c != '\n' && has_forbidden(&c.to_string()))
    );
    assert!(raw.contains("Pay\\u202e0.01"), "{raw}");

    // A name too long to show whole ends in a sign.
    let long_doc_st = batch_st(
        id(ME),
        vec![BatchedTransition::Document(DocumentTransition::Create(
            DocumentCreateTransition::V0(DocumentCreateTransitionV0 {
                base: DocumentBaseTransition::V0(DocumentBaseTransitionV0 {
                    id: id(64),
                    identity_contract_nonce: 4,
                    document_type_name: "d".repeat(65),
                    data_contract_id: contract_id,
                }),
                entropy: [0u8; 32],
                data: BTreeMap::new(),
                prefunded_voting_balance: None,
            }),
        ))],
    );
    let long_doc = describe_transition(
        &long_doc_st,
        &me,
        key,
        &BTreeMap::new(),
        DashNetwork::Regtest,
    );
    let cut = format!("#1: Create {}… document", "d".repeat(64));
    assert_eq!(long_doc.summary, cut);
}

#[test]
fn describe_summary_amount_identifies_only_engine_formatted_amounts() {
    use dpp::state_transition::batch_transition::batched_transition::BatchedTransition;
    use dpp::state_transition::batch_transition::batched_transition::document_base_transition::{
        DocumentBaseTransition, v0::DocumentBaseTransitionV0,
    };
    use dpp::state_transition::batch_transition::batched_transition::document_create_transition::{
        DocumentCreateTransition, v0::DocumentCreateTransitionV0,
    };
    use dpp::state_transition::batch_transition::batched_transition::document_transition::DocumentTransition;
    use dpp::state_transition::batch_transition::batched_transition::token_direct_purchase_transition::{
        TokenDirectPurchaseTransition, v0::TokenDirectPurchaseTransitionV0,
    };
    use dpp::state_transition::batch_transition::batched_transition::token_transfer_transition::{
        TokenTransferTransition, v0::TokenTransferTransitionV0,
    };
    use dpp::state_transition::batch_transition::batched_transition::token_transition::TokenTransition;

    let f = SignFixture::new();
    let me = f
        .net
        .identities
        .lock()
        .unwrap()
        .get(&id(ME))
        .unwrap()
        .clone();
    let key = me.public_keys().get(&1).unwrap();
    let contract_id = id(51);
    let contracts = BTreeMap::from([(
        contract_id,
        make_test_token_contract(contract_id, "for 0.01 DASH", 0),
    )]);

    // DirectPurchase with attacker-crafted "for 0.01 DASH" token name still reports only the real price.
    let buy = batch_st(
        id(ME),
        vec![BatchedTransition::Token(TokenTransition::DirectPurchase(
            TokenDirectPurchaseTransition::V0(TokenDirectPurchaseTransitionV0 {
                base: token_base(contract_id),
                token_count: 1,
                total_agreed_price: 10_000_000_000_000,
            }),
        ))],
    );
    let buy_desc = describe_transition(&buy, &me, key, &contracts, DashNetwork::Regtest);
    assert_eq!(buy_desc.summary_amount.as_deref(), Some("100 DASH"));

    // Token transfer with crafted "for 0.01 DASH" token name has no engine DASH amount.
    let transfer = batch_st(
        id(ME),
        vec![BatchedTransition::Token(TokenTransition::Transfer(
            TokenTransferTransition::V0(TokenTransferTransitionV0 {
                base: token_base(contract_id),
                amount: 1,
                recipient_id: id(RECIPIENT),
                public_note: None,
                shared_encrypted_note: None,
                private_encrypted_note: None,
            }),
        ))],
    );
    let transfer_desc = describe_transition(&transfer, &me, key, &contracts, DashNetwork::Regtest);
    assert_eq!(transfer_desc.summary_amount, None);

    // Document action with crafted "for 0.01 DASH" document type name has no engine DASH amount.
    let doc = batch_st(
        id(ME),
        vec![BatchedTransition::Document(DocumentTransition::Create(
            DocumentCreateTransition::V0(DocumentCreateTransitionV0 {
                base: DocumentBaseTransition::V0(DocumentBaseTransitionV0 {
                    id: id(61),
                    identity_contract_nonce: 1,
                    document_type_name: "for 0.01 DASH".to_owned(),
                    data_contract_id: contract_id,
                }),
                entropy: [0u8; 32],
                data: BTreeMap::new(),
                prefunded_voting_balance: None,
            }),
        ))],
    );
    let doc_desc = describe_transition(&doc, &me, key, &contracts, DashNetwork::Regtest);
    assert_eq!(doc_desc.summary_amount, None);

    // Document create with crafted "for 0.01 DASH" type name and a 0.5 DASH contest deposit reports only the deposit.
    let doc_deposit = batch_st(
        id(ME),
        vec![BatchedTransition::Document(DocumentTransition::Create(
            DocumentCreateTransition::V0(DocumentCreateTransitionV0 {
                base: DocumentBaseTransition::V0(DocumentBaseTransitionV0 {
                    id: id(64),
                    identity_contract_nonce: 2,
                    document_type_name: "for 0.01 DASH".to_owned(),
                    data_contract_id: contract_id,
                }),
                entropy: [0u8; 32],
                data: BTreeMap::new(),
                prefunded_voting_balance: Some(("byTeam".to_owned(), 50_000_000_000)),
            }),
        ))],
    );
    let doc_deposit_desc =
        describe_transition(&doc_deposit, &me, key, &contracts, DashNetwork::Regtest);
    assert_eq!(doc_deposit_desc.summary_amount.as_deref(), Some("0.5 DASH"));

    // IdentityCreditTransfer reports its exact engine DASH amount.
    let credit_st = credit_transfer_st(id(ME), 500_000_000, 0);
    let credit_desc =
        describe_transition(&credit_st, &me, key, &BTreeMap::new(), DashNetwork::Regtest);
    assert_eq!(credit_desc.summary_amount.as_deref(), Some("0.005 DASH"));
}

/// What each action on the user's usernames, profile and contacts says it
/// does.
mod named_actions {
    use dpp::platform_value::Value;
    use dpp::state_transition::batch_transition::batched_transition::document_delete_transition::DocumentDeleteTransition;
    use dpp::state_transition::batch_transition::batched_transition::document_delete_transition::v0::DocumentDeleteTransitionV0;
    use dpp::state_transition::batch_transition::batched_transition::document_purchase_transition::DocumentPurchaseTransition;
    use dpp::state_transition::batch_transition::batched_transition::document_purchase_transition::v0::DocumentPurchaseTransitionV0;
    use dpp::state_transition::batch_transition::batched_transition::document_replace_transition::DocumentReplaceTransition;
    use dpp::state_transition::batch_transition::batched_transition::document_replace_transition::v0::DocumentReplaceTransitionV0;
    use dpp::state_transition::batch_transition::batched_transition::document_transfer_transition::DocumentTransferTransition;
    use dpp::state_transition::batch_transition::batched_transition::document_transfer_transition::v0::DocumentTransferTransitionV0;
    use dpp::state_transition::batch_transition::batched_transition::document_update_price_transition::DocumentUpdatePriceTransition;
    use dpp::state_transition::batch_transition::batched_transition::document_update_price_transition::v0::DocumentUpdatePriceTransitionV0;
    use dpp::system_data_contracts::{SystemDataContract, dashpay_contract, dpns_contract, load_system_data_contract};
    use dpp::version::PlatformVersion;

    use super::*;

    const DOC: u8 = 60;
    type Data = BTreeMap<String, Value>;

    fn base(contract: Identifier, doc_type: &str) -> DocumentBaseTransition {
        DocumentBaseTransition::V0(DocumentBaseTransitionV0 {
            id: id(DOC),
            identity_contract_nonce: 3,
            document_type_name: doc_type.into(),
            data_contract_id: contract,
        })
    }

    fn batch(action: DocumentTransition) -> StateTransition {
        StateTransition::Batch(BatchTransition::V1(BatchTransitionV1 {
            owner_id: id(ME),
            transitions: vec![BatchedTransition::Document(action)],
            user_fee_increase: 0,
            signature_public_key_id: 0,
            signature: BinaryData::default(),
        }))
    }

    fn data<const N: usize>(fields: [(&str, Value); N]) -> Data {
        fields.into_iter().map(|(k, v)| (k.into(), v)).collect()
    }

    fn name(label: &str, owner: u8) -> Data {
        data([
            ("label", Value::Text(label.into())),
            ("normalizedLabel", Value::Text("a11ce".into())),
            ("parentDomainName", Value::Text("dash".into())),
            ("normalizedParentDomainName", Value::Text("dash".into())),
            (
                "records",
                Value::Map(vec![(
                    Value::Text("identity".into()),
                    Value::Identifier(id(owner).to_buffer()),
                )]),
            ),
        ])
    }

    fn document(owner: u8, properties: Data) -> Document {
        Document::V0(DocumentV0 {
            id: id(DOC),
            owner_id: id(owner),
            properties,
            revision: Some(1),
            ..Default::default()
        })
    }

    fn sheet_of(held: Option<Document>, st: &StateTransition) -> SignSheet {
        let f = SignFixture::new();
        for system in [SystemDataContract::DPNS, SystemDataContract::Dashpay] {
            let contract = load_system_data_contract(system, PlatformVersion::latest()).unwrap();
            (f.net.contracts.lock().unwrap()).insert(contract.id(), contract);
        }
        if let Some(held) = held {
            f.net.documents.lock().unwrap().insert(id(DOC), held);
        }
        f.sheet(&f.sign_uri(st, NOW_SECS + 600, NetworkSel::Devnet))
            .unwrap()
    }

    fn price(credits: u64, contract: Identifier, doc_type: &str) -> StateTransition {
        batch(DocumentTransition::UpdatePrice(
            DocumentUpdatePriceTransition::V0(DocumentUpdatePriceTransitionV0 {
                base: base(contract, doc_type),
                revision: 2,
                price: credits,
            }),
        ))
    }

    fn replace(doc_type: &str, data: Data) -> StateTransition {
        batch(DocumentTransition::Replace(DocumentReplaceTransition::V0(
            DocumentReplaceTransitionV0 {
                base: base(dashpay_contract::ID, doc_type),
                revision: 2,
                data,
            },
        )))
    }

    fn create(contract: Identifier, doc_type: &str, data: Data) -> StateTransition {
        batch(DocumentTransition::Create(DocumentCreateTransition::V0(
            DocumentCreateTransitionV0 {
                base: base(contract, doc_type),
                entropy: [7; 32],
                data,
                prefunded_voting_balance: None,
            },
        )))
    }

    fn storage(fill: u8) -> Value {
        let mut bytes = vec![0];
        bytes.extend([fill; 20]);
        Value::Bytes(bytes)
    }

    fn core_address(fill: u8) -> String {
        platform_wallet::profile_payment_address_to_string(
            platform_wallet::ProfilePaymentAddressKind::Core,
            storage(fill).as_bytes_slice().unwrap(),
            DashNetwork::Devnet { name: "d".into() }.core_network(),
        )
        .unwrap()
    }

    /// The warnings and words of an action that gives something away.
    fn says(sheet: &SignSheet, words: &str) {
        assert_eq!(sheet.summary, format!("#1: {words}"));
        assert!(sheet.warnings.contains(&SignWarning::MovesFunds), "{words}");
        assert!(sheet.items[0].warning.is_some(), "{words}");
    }

    fn says_it_cannot_tell(sheet: &SignSheet) {
        assert!(
            sheet
                .summary
                .contains("in a way this wallet can't describe"),
            "{}",
            sheet.summary
        );
        assert!(!sheet.description_complete);
        for w in [SignWarning::MovesFunds, SignWarning::PartialDescription] {
            assert!(sheet.warnings.contains(&w));
        }
        assert!(sheet.items[0].warning.is_some());
    }

    #[test]
    fn a_username_put_up_for_sale_is_named_with_its_price() {
        let st = price(1, dpns_contract::ID, "domain");
        let sheet = sheet_of(Some(document(ME, name("Alice", ME))), &st);
        says(
            &sheet,
            "Lists your username Alice for sale for 0.00000000001 DASH",
        );
        assert_eq!(sheet.summary_amount.as_deref(), Some("0.00000000001 DASH"));
        assert!(sheet.description_complete);
    }

    /// An app's request to give a username away, put it up for sale or send
    /// tokens asks for a credential every time, though the signing window is
    /// open and would pay the fee: the window issues no grant for it, and
    /// takes none of its own in its place.
    #[test]
    fn a_request_for_a_username_or_tokens_always_asks() {
        use dpp::state_transition::batch_transition::batched_transition::token_transfer_transition::{
            TokenTransferTransition, v0::TokenTransferTransitionV0,
        };
        use dpp::state_transition::batch_transition::batched_transition::token_transition::TokenTransition;
        const PASS: &[u8] = b"app sign passphrase";

        let f = SignFixture::new();
        f.engine
            .block_on(f.s.vault_op(|v| {
                let change = v.authorize(GrantPurpose::ChangeCredential, None, Credential::None)?;
                v.encrypt(PASS, &change.id)?;
                v.unlock(PASS, dw_vault::UnlockScope::Full)?;
                v.set_signing_window_allowed(&v.vault_id().unwrap(), true);
                Ok::<_, dw_vault::VaultError>(())
            }))
            .unwrap();
        let dpns = load_system_data_contract(SystemDataContract::DPNS, PlatformVersion::latest());
        let tokens = make_test_token_contract(id(51), "Gem", 0);
        for contract in [dpns.unwrap(), tokens] {
            (f.net.contracts.lock().unwrap()).insert(contract.id(), contract);
        }
        (f.net.documents.lock().unwrap()).insert(id(DOC), document(ME, name("Alice", ME)));

        let given_away = batch(DocumentTransition::Transfer(
            DocumentTransferTransition::V0(DocumentTransferTransitionV0 {
                base: base(dpns_contract::ID, "domain"),
                revision: 2,
                recipient_owner_id: id(RECIPIENT),
            }),
        ));
        let sent = batch_st(
            id(ME),
            vec![BatchedTransition::Token(TokenTransition::Transfer(
                TokenTransferTransition::V0(TokenTransferTransitionV0 {
                    base: token_base(id(51)),
                    amount: 1,
                    recipient_id: id(RECIPIENT),
                    public_note: None,
                    shared_encrypted_note: None,
                    private_encrypted_note: None,
                }),
            ))],
        );
        let for_sale = price(500_000_000, dpns_contract::ID, "domain");
        for (n, st) in [given_away, for_sale, sent].iter().enumerate() {
            let link = f.sign_uri(st, NOW_SECS + 600, NetworkSel::Devnet);
            let sheet = f.sheet(&link).unwrap();
            let authorize =
                |purpose, credential| (f.s.vault).authorize(purpose, Some(&f.wallet.0), credential);
            let purpose = GrantPurpose::AppSign {
                identity: sheet.identity_id,
                transition_hash: sheet.transition_hash_bytes,
                key_id: sheet.signing_key.key_id,
            };
            assert!(f.s.vault.signing_window_open());
            assert_eq!(
                authorize(purpose, Credential::None).unwrap_err(),
                dw_vault::VaultError::CredentialRequired,
                "{}",
                sheet.summary
            );
            let pays_fees = GrantPurpose::PlatformOp {
                max_duffs: 0,
                max_credits: 1_000_000_000,
            };
            let window = authorize(pays_fees, Credential::None).unwrap().id;
            assert_eq!(
                f.approve(&link, window.clone()).unwrap_err(),
                SignError::Platform(PlatformError::GrantInvalid)
            );
            assert!(
                (f.s.vault)
                    .check_grant(&window, GrantKind::PlatformOp, Some(&f.wallet.0))
                    .is_ok(),
                "a refusal keeps the grant"
            );
            assert_eq!(f.net.broadcasts().len(), n, "nothing was sent");
            let typed = authorize(purpose, Credential::Passphrase(PASS)).unwrap();
            f.approve(&link, typed.id).unwrap();
            assert_eq!(f.net.broadcasts().len(), n + 1);
        }
    }

    #[test]
    fn a_price_on_any_document_warns() {
        let sheet = sheet_of(None, &price(5, dashpay_contract::ID, "profile"));
        says_it_cannot_tell(&sheet);

        let f = SignFixture::new();
        (f.net.contracts.lock().unwrap()).insert(charters().id(), charters());
        let st = price(500_000_000, charters().id(), "submittedCharter");
        let sheet = f
            .sheet(&f.sign_uri(&st, NOW_SECS + 600, NetworkSel::Devnet))
            .unwrap();
        says(
            &sheet,
            "List submittedCharter document for sale for 0.005 DASH (500000000 credits)",
        );
        assert!(!f.net.reads().contains(&"document"));
    }

    #[test]
    fn a_username_given_away_bought_or_deleted_is_named() {
        let to = b58(&id(RECIPIENT));
        let transfer = batch(DocumentTransition::Transfer(
            DocumentTransferTransition::V0(DocumentTransferTransitionV0 {
                base: base(dpns_contract::ID, "domain"),
                revision: 2,
                recipient_owner_id: id(RECIPIENT),
            }),
        ));
        let mine = document(ME, name("Alice", ME));
        says(
            &sheet_of(Some(mine.clone()), &transfer),
            &format!("Gives your username Alice to {to}"),
        );

        // Platform ends a listing by a transfer to the owner: nothing leaves.
        let to_me = |contract, doc_type| {
            batch(DocumentTransition::Transfer(
                DocumentTransferTransition::V0(DocumentTransferTransitionV0 {
                    base: base(contract, doc_type),
                    revision: 2,
                    recipient_owner_id: id(ME),
                }),
            ))
        };
        let sheet = sheet_of(Some(mine.clone()), &to_me(dpns_contract::ID, "domain"));
        assert_eq!(sheet.summary, "#1: Takes your username Alice off sale");
        assert_eq!((sheet.warnings, &sheet.items[0].warning), (vec![], &None));
        assert!(sheet.description_complete);
        let f = SignFixture::new();
        (f.net.contracts.lock().unwrap()).insert(charters().id(), charters());
        let st = to_me(charters().id(), "submittedCharter");
        let sheet = f
            .sheet(&f.sign_uri(&st, NOW_SECS + 600, NetworkSel::Devnet))
            .unwrap();
        assert_eq!(sheet.summary, "#1: Take submittedCharter document off sale");
        assert!(sheet.warnings.is_empty());

        let delete = batch(DocumentTransition::Delete(DocumentDeleteTransition::V0(
            DocumentDeleteTransitionV0 {
                base: base(dpns_contract::ID, "domain"),
            },
        )));
        says(
            &sheet_of(Some(mine), &delete),
            "Deletes your username Alice",
        );

        let buy = batch(DocumentTransition::Purchase(
            DocumentPurchaseTransition::V0(DocumentPurchaseTransitionV0 {
                base: base(dpns_contract::ID, "domain"),
                revision: 2,
                price: 200_000_000_000,
            }),
        ));
        let theirs = document(RECIPIENT, name("Bob", RECIPIENT));
        let sheet = sheet_of(Some(theirs), &buy);
        assert_eq!(sheet.summary, "#1: Buys the username Bob for 2 DASH");
        assert!(sheet.warnings.contains(&SignWarning::MovesFunds));
        assert_eq!(sheet.summary_amount.as_deref(), Some("2 DASH"));
    }

    #[test]
    fn a_username_registration_is_named() {
        let sheet = sheet_of(
            None,
            &create(dpns_contract::ID, "domain", name("Alice", ME)),
        );
        assert_eq!(sheet.summary, "#1: Registers the username Alice");
        assert!(!sheet.warnings.contains(&SignWarning::MovesFunds));
        let for_another = create(dpns_contract::ID, "domain", name("Alice", RECIPIENT));
        says_it_cannot_tell(&sheet_of(None, &for_another));
    }

    #[test]
    fn a_username_given_up_for_good_is_named() {
        let given_up = |parent: &str| {
            create(
                dpns_contract::ID,
                "tombstone",
                data([
                    ("normalizedLabel", Value::Text("a11ce".into())),
                    ("normalizedParentDomainName", Value::Text(parent.into())),
                ]),
            )
        };
        says(
            &sheet_of(None, &given_up("dash")),
            "Gives up your username a11ce for good",
        );
        says_it_cannot_tell(&sheet_of(None, &given_up("other")));
    }

    /// New limits on a key say which key it is, and what it can change.
    #[test]
    fn new_limits_name_the_key_and_what_it_can_change() {
        use dpp::state_transition::identity_key_limits_update_transition::IdentityKeyLimitsUpdateTransition;
        use dpp::state_transition::identity_key_limits_update_transition::v0::IdentityKeyLimitsUpdateTransitionV0;
        let f = SignFixture::new();
        let limits = |level: SecurityLevel, bounds: Option<ContractBounds>| {
            let mut identities = f.net.identities.lock().unwrap();
            let me = identities.get_mut(&id(ME)).unwrap();
            let IdentityPublicKey::V0(mut key) = me.public_keys()[&2].clone() else {
                unreachable!("the vault derives V0 keys")
            };
            key.id = 9;
            key.security_level = level;
            key.contract_bounds = bounds;
            me.add_public_key(IdentityPublicKey::V0(key));
            drop(identities);
            let st = StateTransition::IdentityKeyLimitsUpdate(
                IdentityKeyLimitsUpdateTransition::V0(IdentityKeyLimitsUpdateTransitionV0 {
                    identity_id: id(ME),
                    key_id: 9,
                    total_budget: Some(5),
                    expires_at: Some(6),
                    ..Default::default()
                }),
            );
            f.sheet(&f.sign_uri(&st, NOW_SECS + 600, NetworkSel::Devnet))
                .unwrap()
        };
        use SecurityLevel::{CRITICAL, HIGH, MEDIUM};
        let profile = ContractBounds::SingleContractDocumentType {
            id: dashpay_contract::ID,
            document_type_name: "profile".into(),
        };
        let sheet = limits(HIGH, Some(profile));
        assert_eq!(sheet.items[0].heading, "Key #9 now");
        let warning = |sheet: SignSheet| sheet.items[0].warning.clone();
        assert!(
            warning(sheet)
                .unwrap()
                .contains("the addresses people pay you at")
        );
        let app = ContractBounds::SingleContract { id: id(40) };
        assert_eq!(warning(limits(CRITICAL, Some(app))), None);
        // No group holds the DashPay or DPNS contract.
        let group = ContractBounds::ContractGroup { id: id(41) };
        assert_eq!(warning(limits(CRITICAL, Some(group))), None);

        // Without bounds a key reaches all of them.
        for (level, tokens) in [(HIGH, false), (CRITICAL, true)] {
            let warning = warning(limits(level, None)).unwrap();
            assert!(warning.starts_with("This key can spend your DashPay balance"));
            for words in [
                "your DashPay profile",
                "the addresses people pay you at",
                "your usernames",
            ] {
                assert!(warning.contains(words), "{warning}");
            }
            assert_eq!(warning.contains("send your tokens"), tokens, "{warning}");
        }
        assert_eq!(warning(limits(MEDIUM, None)), None);
    }

    #[test]
    fn a_username_action_platform_has_no_document_for_says_so() {
        let st = price(1, dpns_contract::ID, "domain");
        says_it_cannot_tell(&sheet_of(None, &st));
        // Another's name, a name that isn't a username, another type.
        let held = document(RECIPIENT, name("Alice", RECIPIENT));
        says_it_cannot_tell(&sheet_of(Some(held), &st));
        let odd = document(ME, name("Ali\u{202e}ce", ME));
        says_it_cannot_tell(&sheet_of(Some(odd), &st));
        says_it_cannot_tell(&sheet_of(None, &price(1, dpns_contract::ID, "preorder")));
    }

    #[test]
    fn a_new_payment_address_is_shown_as_an_address() {
        let held = data([
            ("displayName", Value::Text("Alice".into())),
            ("corePaymentAddress", storage(1)),
        ]);
        let mut next = held.clone();
        next.insert("corePaymentAddress".into(), storage(2));
        let new = core_address(2);
        let sheet = sheet_of(
            Some(document(ME, held.clone())),
            &replace("profile", next.clone()),
        );
        says(
            &sheet,
            &format!("Changes the address people pay you at to {new}"),
        );
        assert!(
            (sheet.items[0].fields.iter())
                .any(|f| f.label == "corePaymentAddress" && f.value == new)
        );

        next.insert("platformPaymentAddress".into(), storage(3));
        next.insert("displayName".into(), Value::Text("Al".into()));
        let sheet = sheet_of(Some(document(ME, held.clone())), &replace("profile", next));
        for words in [
            format!("Changes the address people pay you at to {new}. "),
            "Changes the Platform address people pay you at to ".into(),
            "Edits your DashPay profile".into(),
        ] {
            assert!(sheet.summary.contains(&words), "{}", sheet.summary);
        }

        let mut without = held.clone();
        without.remove("corePaymentAddress");
        says(
            &sheet_of(Some(document(ME, held)), &replace("profile", without)),
            "Removes the address people pay you at",
        );
        says(
            &sheet_of(
                None,
                &create(
                    dashpay_contract::ID,
                    "profile",
                    data([("corePaymentAddress", storage(2))]),
                ),
            ),
            &format!("Changes the address people pay you at to {new}"),
        );
    }

    #[test]
    fn a_profile_edit_that_leaves_the_addresses_moves_nothing() {
        let held = data([
            ("displayName", Value::Text("Alice".into())),
            ("corePaymentAddress", storage(1)),
        ]);
        let mut next = held.clone();
        next.insert("displayName".into(), Value::Text("Al".into()));
        let sheet = sheet_of(Some(document(ME, held)), &replace("profile", next.clone()));
        assert_eq!(sheet.summary, "#1: Edits your DashPay profile");
        assert!(!sheet.warnings.contains(&SignWarning::MovesFunds));

        // Nothing to compare with, a field without words, bytes that are no address.
        says_it_cannot_tell(&sheet_of(None, &replace("profile", next.clone())));
        let held = document(ME, next.clone());
        let mut odd = next.clone();
        odd.insert("pronouns".into(), Value::Text("they".into()));
        says_it_cannot_tell(&sheet_of(Some(held.clone()), &replace("profile", odd)));
        next.insert("corePaymentAddress".into(), Value::Bytes(vec![7; 21]));
        says_it_cannot_tell(&sheet_of(Some(held), &replace("profile", next)));
    }

    #[test]
    fn a_contact_request_says_who_chose_the_addresses() {
        let to = Value::Identifier(id(RECIPIENT).to_buffer());
        let st = create(
            dashpay_contract::ID,
            "contactRequest",
            data([("toUserId", to)]),
        );
        let sheet = sheet_of(None, &st);
        says(
            &sheet,
            &format!("Sends a contact request to {}", b58(&id(RECIPIENT))),
        );
        let st = create(dashpay_contract::ID, "contactInfo", Data::new());
        says_it_cannot_tell(&sheet_of(None, &st));
    }

    #[test]
    fn a_key_for_the_profile_or_usernames_says_what_it_can_change() {
        let item = |contract: Option<Identifier>, purpose| {
            let mut st = identity_update_st(id(ME));
            let StateTransition::IdentityUpdate(IdentityUpdateTransition::V0(update)) = &mut st
            else {
                unreachable!()
            };
            let IdentityPublicKeyInCreation::V0(key) = &mut update.add_public_keys[0] else {
                unreachable!()
            };
            key.purpose = purpose;
            key.contract_bounds = contract.map(|id| ContractBounds::SingleContract { id });
            sheet_of(None, &st).items[0].warning.clone()
        };
        let auth = Purpose::AUTHENTICATION;
        let profile = item(Some(dashpay_contract::ID), auth).unwrap();
        assert!(profile.contains("the addresses people pay you at"));
        assert!(
            item(Some(dpns_contract::ID), auth)
                .unwrap()
                .contains("usernames")
        );
        let contacts = item(Some(dashpay_contract::ID), Purpose::DECRYPTION).unwrap();
        assert!(contacts.contains("your DashPay contacts"));
        assert_eq!(item(Some(id(40)), auth), None);
        let all = item(None, auth).unwrap();
        assert!(all.starts_with("Adds a key that can spend your DashPay balance"));
        assert!(all.contains("your usernames"));
    }
}

/// What each token action says it does.
mod named_token_actions {
    use dpp::data_contract::associated_token::token_configuration_item::TokenConfigurationChangeItem;
    use dpp::data_contract::associated_token::token_distribution_key::TokenDistributionType;
    use dpp::state_transition::batch_transition::batched_transition::BatchedTransition;
    use dpp::state_transition::batch_transition::batched_transition::token_claim_to_pool_transition::{TokenClaimToPoolTransition, v0::TokenClaimToPoolTransitionV0};
    use dpp::state_transition::batch_transition::batched_transition::token_claim_transition::{TokenClaimTransition, v0::TokenClaimTransitionV0};
    use dpp::state_transition::batch_transition::batched_transition::token_config_update_transition::{TokenConfigUpdateTransition, v0::TokenConfigUpdateTransitionV0};
    use dpp::state_transition::batch_transition::batched_transition::token_destroy_frozen_funds_transition::{TokenDestroyFrozenFundsTransition, v0::TokenDestroyFrozenFundsTransitionV0};
    use dpp::state_transition::batch_transition::batched_transition::token_emergency_action_transition::{TokenEmergencyActionTransition, v0::TokenEmergencyActionTransitionV0};
    use dpp::state_transition::batch_transition::batched_transition::token_freeze_transition::{TokenFreezeTransition, v0::TokenFreezeTransitionV0};
    use dpp::state_transition::batch_transition::batched_transition::token_set_price_for_direct_purchase_transition::{TokenSetPriceForDirectPurchaseTransition, v0::TokenSetPriceForDirectPurchaseTransitionV0};
    use dpp::state_transition::batch_transition::batched_transition::token_shield_transition::{TokenShieldTransition, v0::TokenShieldTransitionV0};
    use dpp::state_transition::batch_transition::batched_transition::token_unshield_transition::{TokenUnshieldTransition, v0::TokenUnshieldTransitionV0};
    use dpp::state_transition::batch_transition::batched_transition::token_shielded_transfer_transition::{TokenShieldedTransferTransition, v0::TokenShieldedTransferTransitionV0};
    use dpp::state_transition::batch_transition::batched_transition::token_mint_to_pool_transition::{TokenMintToPoolTransition, v0::TokenMintToPoolTransitionV0};
    use dpp::state_transition::batch_transition::batched_transition::token_burn_from_pool_transition::{TokenBurnFromPoolTransition, v0::TokenBurnFromPoolTransitionV0};
    use dpp::state_transition::batch_transition::batched_transition::token_direct_purchase_to_pool_transition::{TokenDirectPurchaseToPoolTransition, v0::TokenDirectPurchaseToPoolTransitionV0};
    use dpp::state_transition::batch_transition::batched_transition::token_transfer_transition::{TokenTransferTransition, v0::TokenTransferTransitionV0};
    use dpp::state_transition::batch_transition::batched_transition::token_transition::TokenTransition;
    use dpp::state_transition::batch_transition::batched_transition::token_unfreeze_transition::{TokenUnfreezeTransition, v0::TokenUnfreezeTransitionV0};
    use dpp::tokens::emergency_action::TokenEmergencyAction;
    use dpp::tokens::token_pricing_schedule::TokenPricingSchedule;

    use super::*;

    const TOKEN: u8 = 51;

    /// The sheet for `action` on a token "Like" with `decimals`.
    fn sheet(decimals: u8, action: TokenTransition) -> SignSheet {
        let f = SignFixture::new();
        let contract = make_test_token_contract(id(TOKEN), "Like", decimals);
        (f.net.contracts.lock().unwrap()).insert(id(TOKEN), contract);
        let st = batch_st(id(ME), vec![BatchedTransition::Token(action)]);
        f.sheet(&f.sign_uri(&st, NOW_SECS + 600, NetworkSel::Devnet))
            .unwrap()
    }

    fn sale(decimals: u8, price: Option<TokenPricingSchedule>) -> SignSheet {
        sheet(
            decimals,
            TokenTransition::SetPriceForDirectPurchase(
                TokenSetPriceForDirectPurchaseTransition::V0(
                    TokenSetPriceForDirectPurchaseTransitionV0 {
                        base: token_base(id(TOKEN)),
                        price,
                        public_note: Some("half price".into()),
                    },
                ),
            ),
        )
    }

    fn value<'a>(sheet: &'a SignSheet, label: &str) -> Option<&'a str> {
        (sheet.items[0].fields.iter())
            .find(|f| f.label == label)
            .map(|f| f.value.as_str())
    }

    #[test]
    fn a_token_put_up_for_sale_is_named_with_its_price() {
        let single = |unit| Some(TokenPricingSchedule::SinglePrice(unit));
        let whole = sale(0, single(1_000_000_000));
        assert_eq!(
            whole.summary,
            "#1: List “Like” tokens for sale for 0.01 DASH (1000000000 credits) each"
        );
        assert_eq!(whole.summary_amount.as_deref(), Some("0.01 DASH"));
        assert_eq!(whole.warnings, vec![SignWarning::MovesFunds]);
        assert!(whole.description_complete);
        let warning = whole.items[0].warning.as_deref().unwrap();
        assert!(warning.starts_with("Anyone can buy them at this price."));
        assert_eq!(value(&whole, "Public note"), Some("half price"));
        assert_eq!(value(&whole, "Price per base unit"), None);

        // Platform keeps the price of the smallest unit.
        let parts = sale(3, single(1_000_000));
        assert_eq!(parts.summary, whole.summary);
        assert_eq!(
            value(&parts, "Price per base unit"),
            Some("0.00001 DASH (1000000 credits)")
        );
        // A whole token's price past what credits can count.
        let huge = sale(18, single(u64::MAX / 2));
        assert!(huge.summary.ends_with("per base unit"), "{}", huge.summary);
        assert_eq!(
            sale(0, single(0)).summary_amount.as_deref(),
            Some("0 DASH"),
            "given away"
        );
    }

    #[test]
    fn a_token_priced_by_amount_lists_its_prices() {
        let prices = |n: u64| {
            let prices = (1..=n).map(|i| (i * 10, 1_000_000_000)).collect();
            sale(0, Some(TokenPricingSchedule::SetPrices(prices)))
        };
        let two = prices(2);
        assert_eq!(
            two.summary,
            "#1: List “Like” tokens for sale, priced by how many are bought"
        );
        assert_eq!(two.warnings, vec![SignWarning::MovesFunds]);
        assert_eq!(
            value(&two, "From 20 “Like” (20 base units)"),
            Some("0.01 DASH (1000000000 credits) each")
        );
        assert!(two.description_complete);
        let parts = TokenPricingSchedule::SetPrices([(2_000, 1_000_000)].into());
        assert_eq!(
            value(&sale(3, Some(parts)), "From 2 “Like” (2000 base units)"),
            Some("0.01 DASH (1000000000 credits) each")
        );
        let many = prices(25);
        assert_eq!(value(&many, "More prices"), Some("5"));
        assert!(!many.description_complete);

        for off in [None, Some(TokenPricingSchedule::SetPrices([].into()))] {
            let sheet = sale(0, off);
            assert_eq!(sheet.summary, "#1: Take “Like” tokens off sale");
            assert_eq!((sheet.warnings, &sheet.items[0].warning), (vec![], &None));
        }
    }

    /// A token's admin can freeze and destroy what they hold themselves.
    #[test]
    fn freezing_the_signers_own_tokens_says_so() {
        let base = token_base(id(TOKEN));
        let freeze = sheet(
            0,
            TokenTransition::Freeze(TokenFreezeTransition::V0(TokenFreezeTransitionV0 {
                base: base.clone(),
                identity_to_freeze_id: id(ME),
                public_note: None,
            })),
        );
        assert_eq!(freeze.summary, "#1: Freeze your “Like” tokens");
        let warning = freeze.items[0].warning.as_deref();
        assert_eq!(
            warning,
            Some("You can't send them until they are unfrozen.")
        );
        let destroy = sheet(
            0,
            TokenTransition::DestroyFrozenFunds(TokenDestroyFrozenFundsTransition::V0(
                TokenDestroyFrozenFundsTransitionV0 {
                    base,
                    frozen_identity_id: id(ME),
                    public_note: None,
                },
            )),
        );
        assert_eq!(destroy.summary, "#1: Destroy your frozen “Like” tokens");
        assert_eq!(destroy.warnings, vec![SignWarning::MovesFunds]);
    }

    /// The sentences read with a token's name and without one.
    #[test]
    fn a_token_is_named_in_quotes_or_by_its_base_units() {
        let amount = |name| app_sign_describe::format_token_amount(5, name, Some(0));
        assert_eq!(amount(Some("Coin")), "5 “Coin” (5 base units)");
        assert_eq!(amount(None), "5 base units");
        let (does, _) = app_sign_tokens::describe(
            &TokenTransition::Claim(TokenClaimTransition::V0(TokenClaimTransitionV0 {
                base: token_base(id(TOKEN)),
                distribution_type: TokenDistributionType::Perpetual,
                public_note: None,
            })),
            id(ME),
            None,
            None,
        );
        assert_eq!(does.heading, "Claim your tokens of this contract");
    }

    #[test]
    fn no_token_action_is_shown_by_its_raw_name() {
        let base = || token_base(id(TOKEN));
        let of = id(RECIPIENT);
        let once = TokenDistributionType::OncePerIdentity;
        let emergency = |emergency_action| {
            TokenTransition::EmergencyAction(TokenEmergencyActionTransition::V0(
                TokenEmergencyActionTransitionV0 {
                    base: base(),
                    emergency_action,
                    public_note: None,
                },
            ))
        };
        let cases = [
            (
                TokenTransition::Claim(TokenClaimTransition::V0(TokenClaimTransitionV0 {
                    base: base(),
                    distribution_type: once,
                    public_note: None,
                })),
                "Claim your “Like” tokens",
                (false, false, true),
            ),
            (
                TokenTransition::Freeze(TokenFreezeTransition::V0(TokenFreezeTransitionV0 {
                    base: base(),
                    identity_to_freeze_id: of,
                    public_note: None,
                })),
                "Freeze “Like” tokens of another identity",
                (false, true, true),
            ),
            (
                TokenTransition::Unfreeze(TokenUnfreezeTransition::V0(TokenUnfreezeTransitionV0 {
                    base: base(),
                    frozen_identity_id: of,
                    public_note: None,
                })),
                "Unfreeze “Like” tokens of another identity",
                (false, false, true),
            ),
            (
                TokenTransition::DestroyFrozenFunds(TokenDestroyFrozenFundsTransition::V0(
                    TokenDestroyFrozenFundsTransitionV0 {
                        base: base(),
                        frozen_identity_id: of,
                        public_note: None,
                    },
                )),
                "Destroy the frozen “Like” tokens of another identity",
                (false, true, true),
            ),
            (
                emergency(TokenEmergencyAction::Pause),
                "Pause “Like” tokens for everyone",
                (false, true, true),
            ),
            (
                emergency(TokenEmergencyAction::Resume),
                "Resume “Like” tokens for everyone",
                (false, false, true),
            ),
            (
                TokenTransition::ConfigUpdate(TokenConfigUpdateTransition::V0(
                    TokenConfigUpdateTransitionV0 {
                        base: base(),
                        update_token_configuration_item: TokenConfigurationChangeItem::MaxSupply(
                            Some(7),
                        ),
                        public_note: None,
                    },
                )),
                "Change the rules of “Like” tokens",
                (false, true, false),
            ),
            (
                TokenTransition::Shield(TokenShieldTransition::V0(TokenShieldTransitionV0 {
                    base: base(),
                    amount: 7,
                    actions: vec![],
                    anchor: [0; 32],
                    proof: vec![],
                    binding_signature: [0; 64],
                })),
                "Move 7 “Like” (7 base units) to a Shielded balance",
                (true, true, false),
            ),
            (
                TokenTransition::ClaimToPool(TokenClaimToPoolTransition::V0(
                    TokenClaimToPoolTransitionV0 {
                        base: base(),
                        distribution_type: once,
                        claim_up_to: None,
                        actions: vec![],
                        anchor: [0; 32],
                        proof: vec![],
                        binding_signature: [0; 64],
                        public_note: None,
                    },
                )),
                "Claim your “Like” tokens to a Shielded balance",
                (true, true, false),
            ),
            (
                TokenTransition::Unshield(TokenUnshieldTransition::V0(TokenUnshieldTransitionV0 {
                    base: base(),
                    amount: 7,
                    recipient_id: of,
                    actions: vec![],
                    anchor: [0; 32],
                    proof: vec![],
                    binding_signature: [0; 64],
                })),
                "Move 7 “Like” (7 base units) out of a Shielded balance",
                (true, false, false),
            ),
            (
                TokenTransition::ShieldedTransfer(TokenShieldedTransferTransition::V0(
                    TokenShieldedTransferTransitionV0 {
                        base: base(),
                        actions: vec![],
                        anchor: [0; 32],
                        proof: vec![],
                        binding_signature: [0; 64],
                    },
                )),
                "Send “Like” tokens from a Shielded balance",
                (true, true, false),
            ),
            (
                TokenTransition::MintToPool(TokenMintToPoolTransition::V0(
                    TokenMintToPoolTransitionV0 {
                        base: base(),
                        amount: 7,
                        public_note: None,
                        actions: vec![],
                        anchor: [0; 32],
                        proof: vec![],
                        binding_signature: [0; 64],
                    },
                )),
                "Mint 7 “Like” (7 base units) to a Shielded balance",
                (false, true, false),
            ),
            (
                TokenTransition::BurnFromPool(TokenBurnFromPoolTransition::V0(
                    TokenBurnFromPoolTransitionV0 {
                        base: base(),
                        amount: 7,
                        public_note: None,
                        actions: vec![],
                        anchor: [0; 32],
                        proof: vec![],
                        binding_signature: [0; 64],
                    },
                )),
                "Burn 7 “Like” (7 base units) from a Shielded balance",
                (true, false, false),
            ),
            (
                TokenTransition::DirectPurchaseToPool(TokenDirectPurchaseToPoolTransition::V0(
                    TokenDirectPurchaseToPoolTransitionV0 {
                        base: base(),
                        token_count: 7,
                        total_agreed_price: 1_000_000_000,
                        actions: vec![],
                        anchor: [0; 32],
                        proof: vec![],
                        binding_signature: [0; 64],
                    },
                )),
                "Buy 7 “Like” (7 base units) for 0.01 DASH (1000000000 credits) to a Shielded balance",
                (true, true, false),
            ),
            (
                TokenTransition::Transfer(TokenTransferTransition::V0(TokenTransferTransitionV0 {
                    base: base(),
                    amount: 7,
                    recipient_id: of,
                    public_note: None,
                    shared_encrypted_note: Some((1, 2, vec![3])),
                    private_encrypted_note: None,
                })),
                "Transfer 7 “Like” (7 base units)",
                (true, false, false),
            ),
        ];
        for (action, words, (moves, warns, complete)) in cases {
            let sheet = sheet(0, action);
            assert_eq!(sheet.summary, format!("#1: {words}"));
            assert_eq!(
                (
                    sheet.warnings.contains(&SignWarning::MovesFunds),
                    sheet.items[0].warning.is_some(),
                    sheet.description_complete
                ),
                (moves, warns, complete),
                "{words}"
            );
        }
    }
}

#[test]
fn a_fee_increase_above_the_limit_is_refused_and_one_at_it_warns() {
    let f = SignFixture::new();
    let sheet = |percent| {
        let st = credit_transfer_st(id(ME), 1_000, percent);
        f.sheet(&f.sign_uri(&st, NOW_SECS + 600, NetworkSel::Devnet))
    };
    let at_limit = sheet(MAX_FEE_INCREASE).unwrap();
    assert!(at_limit.warnings.contains(&SignWarning::FeeIncrease));
    let err = sheet(MAX_FEE_INCREASE + 1).unwrap_err();
    assert_eq!(err, SignError::FeeTooHigh);
    assert_eq!(err.status(), Some(Status::Failed));

    let st = credit_transfer_st(id(ME), 1_000, u16::MAX);
    let link = f.sign_uri(&st, NOW_SECS + 600, NetworkSel::Devnet);
    let hash = sha256::Hash::hash(&st.signable_bytes().unwrap()).to_byte_array();
    let grant = f.grant(id(ME).to_buffer(), hash, 3);
    assert_eq!(f.approve(&link, grant).unwrap_err(), SignError::FeeTooHigh);
    assert!(f.net.broadcasts().is_empty());
}
