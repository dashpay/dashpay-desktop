//! A registration whose InstantSend proof a node refuses, on the real library:
//! it goes again over the ChainLock in the same call, and one that was given up
//! and goes through after all leaves the wallet with the identity's keys.

#![expect(clippy::result_large_err, reason = "the library's own error")]

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use dash_sdk::dapi_client::transport::TransportError;
use dash_sdk::dapi_client::{DapiClientError, DumpData, ExecutionError};
use dash_sdk::dapi_grpc::tonic::metadata::{MetadataMap, MetadataValue};
use dash_sdk::dapi_grpc::tonic::{Code, Status};
use dash_sdk::platform::transition::broadcast_request::checked_broadcast_request;
use dpp::ProtocolError;
use dpp::address_funds::AddressWitness;
use dpp::asset_lock::StoredAssetLockInfo;
use dpp::consensus::ConsensusError;
use dpp::consensus::basic::identity::{
    InvalidAssetLockProofCoreChainHeightError, InvalidInstantAssetLockProofSignatureError,
};
use dpp::identity::accessors::{IdentityGettersV0, IdentitySettersV0};
use dpp::identity::identity_public_key::accessors::v0::IdentityPublicKeyGettersV0;
use dpp::identity::signer::Signer;
use dpp::identity::state_transition::asset_lock_proof::chain::ChainAssetLockProof;
use dpp::identity::state_transition::asset_lock_proof::{AssetLockProof, InstantAssetLockProof};
use dpp::identity::v0::IdentityV0;
use dpp::identity::{Identity, IdentityPublicKey, KeyID, KeyType};
use dpp::platform_value::BinaryData;
use dpp::prelude::UserFeeIncrease;
use dpp::serialization::PlatformSerializableWithPlatformVersion;
use dpp::state_transition::identity_create_transition::IdentityCreateTransition;
use dpp::state_transition::identity_create_transition::methods::IdentityCreateTransitionMethodsV0;
use platform_wallet::{PendingOperationStatus, PlatformWallet, PlatformWalletError};
use tokio::sync::Notify;

use super::*;
use crate::mempool_sync_tests::instant_lock;
use crate::platform::errors::PlatformError;
use crate::platform::lease::{CallPermit, CallStep, Lease};
use crate::platform::registration_flow::{PwLib, RegistrationLib, identity_for, identity_step};
use crate::platform::registration_sent::{ANSWER, register};
use crate::platform::signers::VaultIdentitySigner;

const EXECUTED_AT: u64 = 100;

type Keys = BTreeMap<KeyID, IdentityPublicKey>;

/// A registration whose lock the network has locked, not yet sent.
struct Registering {
    fx: Fx,
    draft: i64,
}

/// One call of its identity step.
struct Call {
    lease: Lease,
    permit: CallPermit,
    lib: PwLib,
    signer: VaultIdentitySigner,
    keys: Keys,
}

impl Registering {
    fn new() -> Self {
        let fx = Fx::new(Kind::Registration);
        let draft = fx.step.split('/').nth(1).unwrap().parse().unwrap();
        let reg = Self { fx, draft };
        reg.row_as_the_app_writes_it();
        let row = platform_wallet::TrackedAssetLock {
            operation_id: None,
            shielded_recipient: None,
            identity_recipient: None,
            minimum_recipient_credits: None,
            platform_address_recipients: None,
            out_point: reg.lock(),
            transaction: reg.fx.lock.clone(),
            account_index: 0,
            funding_type: AssetLockFundingType::IdentityRegistration,
            identity_index: 0,
            amount: reg.fx.lock.output[0].value,
            status: AssetLockStatus::InstantSendLocked,
            proof: Some(reg.proof()),
        };
        track_row(&reg.fx.engine, &reg.fx.session, reg.fx.id, row);
        instant_lock(&reg.fx.engine, &reg.fx.session, reg.fx.id, &reg.fx.lock);
        reg.fx.connect();
        reg
    }

    fn row_as_the_app_writes_it(&self) {
        let (w, draft) = (self.fx.id.to_string(), self.draft);
        let lock = self.lock();
        let change = dw_appdb::RegistrationChange {
            outpoint: dw_appdb::LockOutpoint::parse(&lock.to_string()),
            funding: Some(format!(
                r#"{{"v":1,"kind":"core_balance","lock_duffs":{LOCKED}}}"#
            )),
            ..Default::default()
        };
        let written = self.fx.session.appdb_op(move |db| {
            let row = db.registration_row(&w, draft)?.unwrap();
            db.update_registration(&w, draft, row.owner, &row.phase, false, &change, 2)
        });
        self.fx.engine.block_on(written).unwrap();
    }

    fn lock(&self) -> OutPoint {
        OutPoint::new(self.fx.txid(), 0)
    }

    fn proof(&self) -> AssetLockProof {
        let lock = &self.fx.lock;
        let instant = dashcore::InstantLock {
            txid: lock.txid(),
            inputs: lock.input.iter().map(|i| i.previous_output).collect(),
            ..Default::default()
        };
        AssetLockProof::Instant(InstantAssetLockProof::new(instant, lock.clone(), 0))
    }

    fn call(&self) -> Call {
        let fx = &self.fx;
        let credential = match fx.session.vault.lock_state() {
            dw_vault::LockState::Unencrypted => Credential::None,
            _ => Credential::Passphrase(older_coins::PASS),
        };
        let purpose = GrantPurpose::PlatformOp {
            max_duffs: 10_000_000,
            max_credits: 1_000_000_000,
        };
        let grant = (fx.session.vault())
            .authorize(purpose, Some(&fx.id.0), credential)
            .unwrap()
            .id;
        fx.engine.block_on(async {
            let lease = (fx.session)
                .begin_lease(fx.id, FlowKind::Registration, &[grant])
                .await
                .unwrap();
            let step = identity_step(self.draft);
            let permit = lease
                .call_permit_step(&step, None, CallStep::Resumable(step.clone()))
                .await
                .unwrap();
            let (_, lib) = PwLib::open(&fx.session, fx.id).await.unwrap();
            let signer = permit.identity_signer(&[0]).unwrap();
            let specs = crate::platform::keys_policy::registration_specs();
            let keys = signer.derive_public_keys(0, &specs).await.unwrap();
            Call {
                lease,
                permit,
                lib,
                signer,
                keys,
            }
        })
    }

    /// From here on the node refuses this registration over the InstantSend
    /// proof as it arrives.
    fn refuses_the_proof(&self, call: &Call) {
        let refusal = InvalidInstantAssetLockProofSignatureError::new();
        self.refuses(call, (self.proof(), 0), refusal.into());
    }

    /// From here on the node answers this registration, over `proof` and signed
    /// for the `nth` time, with `refusal`. Its signatures are the same each time.
    fn refuses(
        &self,
        call: &Call,
        (proof, nth): (AssetLockProof, UserFeeIncrease),
        refusal: ConsensusError,
    ) {
        let version = self.fx.sdk.version();
        let fx = &self.fx;
        let request = fx.engine.block_on(async {
            let path = {
                let state = call.lib.wallet.state().await;
                let accounts = &state.core_wallet.accounts;
                let account = accounts.identity_registration.as_ref().unwrap();
                let pools = account.managed_account_type().address_pools();
                pools[0].addresses()[&0].path.clone()
            };
            let funding = call.permit.lease().uncounted_funding_signer().unwrap();
            let identity = identity(call.keys.clone());
            let signed = IdentityCreateTransition::try_from_identity_with_signers(
                &identity,
                proof,
                &path,
                &call.signer,
                &funding,
                &dpp::native_bls::NativeBlsModule,
                nth,
                version,
            );
            checked_broadcast_request(&signed.await.unwrap(), version).unwrap()
        });
        let mut metadata = MetadataMap::new();
        let bytes = (refusal.serialize_to_bytes_with_platform_version(version)).unwrap();
        metadata.insert_bin(
            "dash-serialized-consensus-error-bin",
            MetadataValue::from_bytes(&bytes),
        );
        let status = Status::with_metadata(Code::InvalidArgument, refusal.to_string(), metadata);
        let answer = Err(ExecutionError {
            inner: DapiClientError::Transport(TransportError::Grpc(status)),
            possibly_accepted: false,
            retries: 0,
            address: None,
        });
        let dump = DumpData::new(&request, &answer);
        let dir = tempfile::tempdir().unwrap();
        dump.save(&dir.path().join(dump.filename().unwrap()))
            .unwrap();
        let mut sdk = fx.sdk.clone();
        sdk.mock().load_expectations_sync(dir.path()).unwrap();
    }

    /// The library's list of what it sent for the wallet.
    fn sent(&self) -> Vec<PendingOperationStatus> {
        let manager = self.fx.session.manager().unwrap();
        let all = manager.pending_operations(&self.fx.id.0).unwrap();
        all.into_iter().map(|o| o.status).collect()
    }

    /// Its lock's block, and the ChainLock of that.
    fn chain_locked(&self) {
        let fx = &self.fx;
        let block = block_with(vec![fx.lock.clone()]).block_hash();
        mined(
            &fx.engine,
            &fx.session,
            fx.id,
            TIP + 1,
            vec![fx.lock.clone()],
        );
        chain_lock(&fx.engine, &fx.session, fx.id, TIP + 1, block);
        fx.wake();
    }

    /// The app says nothing of the library's giving up: it is still the
    /// registration that will go on, its Dash is not offered, and it can't be
    /// discarded.
    fn assert_goes_on(&self) {
        let fx = &self.fx;
        let dp = fx.session.dashpay(fx.id);
        let rows = fx.engine.block_on(dp.registrations()).unwrap();
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert!(rows[0].funds_committed, "{rows:?}");
        assert_eq!(rows[0].failure, None);
        assert_eq!(fx.listed().len(), 1);
        let held = coins(&fx.engine, &fx.session, fx.id);
        assert!(
            held.iter().all(|(c, _)| *c != fx.coin),
            "its coin is offered"
        );
        let exits = fx.session.activity_exits(fx.id, fx.txid(), true, 1);
        let exits = fx.engine.block_on(exits).unwrap().unwrap();
        assert!(exits.abandon.is_some(), "Abandon is offered");
        let discarded = dp.discard_registration(self.draft.to_string());
        assert!(fx.engine.block_on(discarded).is_err(), "discarded");
    }

    /// The wallet holds the identity at its index, with the keys its own signer
    /// signs with.
    fn assert_holds_the_identity(&self, keys: &Keys) {
        let call = self.call();
        assert_eq!(&call.keys, keys);
        let id = identity_for(self.lock());
        let held = self.fx.engine.block_on(async {
            let state = call.lib.wallet.state().await;
            let held = state.identity_manager.managed_identity(&id);
            held.map(|m| (m.identity_index, m.identity.public_keys().clone()))
        });
        assert_eq!(held, Some((Some(0), keys.clone())));
        for key in keys
            .values()
            .filter(|k| k.key_type() == KeyType::ECDSA_SECP256K1)
        {
            let data = [7; 40];
            let signature = self.fx.engine.block_on(call.signer.sign(key, &data));
            dashcore::signer::verify_data_signature(
                &data,
                signature.unwrap().as_slice(),
                key.data().as_slice(),
            )
            .unwrap();
        }
        call.permit.finish(false);
    }
}

fn identity(keys: Keys) -> Identity {
    Identity::V0(IdentityV0 {
        id: Default::default(),
        public_keys: keys,
        balance: 0,
        revision: 0,
    })
}

/// Platform has the identity of `lock` with `keys` from here on.
async fn executes(sdk: &dash_sdk::Sdk, lock: OutPoint, keys: Keys) {
    let mut identity = identity(keys);
    identity.set_id(identity_for(lock));
    identity.set_balance(1_000_000);
    let mut sdk = sdk.clone();
    let mut mock = sdk.mock();
    mock.expect_fetch(lock, Some(StoredAssetLockInfo::FullyConsumed))
        .await
        .unwrap();
    mock.expect_fetch(identity.id(), Some(identity))
        .await
        .unwrap();
    mock.set_response_height(EXECUTED_AT);
    mock.set_response_core_chain_locked_height(TIP + 1);
}

/// The vault's signer, at whose first signature after `after` registrations were
/// given up Platform executes what is being signed.
#[derive(Debug)]
struct ExecutedWhileSigned<'a> {
    call: &'a Call,
    sdk: dash_sdk::Sdk,
    lock: OutPoint,
    after: usize,
    done: tokio::sync::Mutex<bool>,
}

impl std::fmt::Debug for Call {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Call")
    }
}

impl ExecutedWhileSigned<'_> {
    fn gave_up(&self) -> bool {
        let manager = self.call.lib.session.manager().unwrap();
        let all = manager.pending_operations(&self.call.lib.wallet_id.0);
        let all = all.unwrap();
        let given_up = all.iter().filter(|o| o.status == GIVEN_UP).count();
        given_up >= self.after
    }
}

#[async_trait::async_trait]
impl Signer<IdentityPublicKey> for ExecutedWhileSigned<'_> {
    async fn sign(
        &self,
        key: &IdentityPublicKey,
        data: &[u8],
    ) -> Result<BinaryData, ProtocolError> {
        let mut done = self.done.lock().await;
        if !*done && self.gave_up() {
            executes(&self.sdk, self.lock, self.call.keys.clone()).await;
            *done = true;
        }
        self.call.signer.sign(key, data).await
    }

    async fn sign_create_witness(
        &self,
        key: &IdentityPublicKey,
        data: &[u8],
    ) -> Result<AddressWitness, ProtocolError> {
        self.call.signer.sign_create_witness(key, data).await
    }

    fn can_sign_with(&self, key: &IdentityPublicKey) -> bool {
        self.call.signer.can_sign_with(key)
    }
}

/// The registration as the app makes it, at whose second signing Platform takes
/// it.
async fn registered(reg: &Registering, call: &Call) -> Result<Identity, PlatformWalletError> {
    registered_after(1, reg, call).await
}

/// [`registered`], at whose signing after `after` given up ones Platform takes
/// it.
async fn registered_after(
    after: usize,
    reg: &Registering,
    call: &Call,
) -> Result<Identity, PlatformWalletError> {
    let manager = reg.fx.session.manager().unwrap();
    let wallet: &PlatformWallet = &call.lib.wallet;
    let signer = ExecutedWhileSigned {
        call,
        sdk: reg.fx.sdk.clone(),
        lock: reg.lock(),
        after,
        done: Default::default(),
    };
    let funding = call.permit.lease().uncounted_funding_signer().unwrap();
    let seed = call.permit.lease().call_registration_seed().unwrap();
    let seed = move || Ok(seed.seed().unwrap());
    let at = (reg.lock(), 0);
    let turns = &reg.fx.session.platform.registering;
    register(
        (&manager, wallet, turns),
        at,
        &call.keys,
        (&signer, &funding),
        &seed,
    )
    .await
}

const GIVEN_UP: PendingOperationStatus = PendingOperationStatus::Abandoned;

/// Ends the registration of [`beside`] when the rest of the test is over, also
/// by a panic.
struct Ends<'a>(&'a Notify);

impl Drop for Ends<'_> {
    fn drop(&mut self) {
        self.0.notify_one();
    }
}

/// Runs `test` beside `registration`, which it gets to wait for and which ends
/// with it.
fn beside<T: Send>(
    reg: &Registering,
    registration: impl Future<Output = T> + Send,
    test: impl FnOnce(Box<dyn FnOnce() -> T + '_>, &dyn Fn() -> bool),
) {
    let ended = Notify::new();
    std::thread::scope(|t| {
        // The app registers on the engine's own threads.
        let thread =
            std::thread::Builder::new().stack_size(crate::engine::ENGINE_THREAD_STACK_SIZE);
        let run = || {
            reg.fx.engine.block_on(async {
                tokio::select! {
                    made = registration => Some(made),
                    () = ended.notified() => None,
                }
            })
        };
        let made = thread.spawn_scoped(t, run).unwrap();
        let _ends = Ends(&ended);
        let made = std::cell::RefCell::new(Some(made));
        let over = || made.borrow().as_ref().is_none_or(|m| m.is_finished());
        let wait = || {
            let made = made.borrow_mut().take().unwrap();
            made.join().unwrap().unwrap()
        };
        test(Box::new(wait), &over);
    });
}

/// The node refuses the InstantSend proof. The call then waits for the
/// ChainLock, however long that takes, and registers over it.
fn goes_again_over_the_chain_lock(comes_after: Duration) {
    let mut reg = Registering::new();
    let call = reg.call();
    reg.refuses_the_proof(&call);
    beside(&reg, registered(&reg, &call), |made, over| {
        eventually("the refused one is given up", || reg.sent() == [GIVEN_UP]);
        reg.assert_goes_on();
        std::thread::sleep(comes_after);
        assert!(!over(), "it went without the ChainLock");
        reg.chain_locked();
        assert_eq!(made().unwrap().id(), identity_for(reg.lock()));
    });
    let sent = reg.sent();
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert_eq!(sent[0], GIVEN_UP);
    assert!(
        matches!(sent[1], PendingOperationStatus::Landed { .. }),
        "{sent:?}"
    );
    let keys = call.keys.clone();
    call.permit.finish(true);
    drop((call.lease, call.lib));
    reg.assert_holds_the_identity(&keys);
    reg.fx.restart();
    reg.fx.connect();
    reg.assert_holds_the_identity(&keys);
}

#[test]
fn a_registration_with_a_refused_proof_goes_over_the_chain_lock_in_the_same_call() {
    goes_again_over_the_chain_lock(Duration::from_millis(500));
}

#[test]
fn a_registration_with_a_refused_proof_waits_long_for_the_chain_lock() {
    goes_again_over_the_chain_lock(Duration::from_secs(ANSWER + 2));
}

impl Registering {
    /// From here on the node refuses the InstantSend proof, and has not seen
    /// the ChainLock for the next `times` tries over it.
    fn is_behind(&self, call: &Call, times: UserFeeIncrease) {
        self.refuses_the_proof(call);
        for nth in 1..=times {
            let proof = AssetLockProof::Chain(ChainAssetLockProof {
                core_chain_locked_height: TIP + 1,
                out_point: self.lock(),
            });
            let behind = InvalidAssetLockProofCoreChainHeightError::new(TIP + 1, TIP);
            self.refuses(call, (proof, nth), behind.into());
        }
    }
}

/// The node knows the ChainLock at the third try over it: one registration.
#[test]
fn a_registration_waits_for_platform_to_know_its_chain_lock() {
    let reg = Registering::new();
    let call = reg.call();
    reg.is_behind(&call, 2);
    beside(&reg, registered_after(3, &reg, &call), |made, _| {
        eventually("the refused one is given up", || reg.sent() == [GIVEN_UP]);
        reg.assert_goes_on();
        reg.chain_locked();
        assert_eq!(made().unwrap().id(), identity_for(reg.lock()));
    });
    let sent = reg.sent();
    assert_eq!(sent.len(), 4, "{sent:?}");
    assert_eq!(sent[..3], [GIVEN_UP; 3]);
    assert!(
        matches!(sent[3], PendingOperationStatus::Landed { .. }),
        "{sent:?}"
    );
    call.permit.finish(true);
}

/// The node does not learn of the ChainLock in all the time one call waits: the
/// flow waits for the network and asks again, and nothing is offered or told as
/// failed.
#[test]
fn a_registration_platform_stays_behind_for_is_asked_again_later() {
    let reg = Registering::new();
    let call = reg.call();
    reg.is_behind(&call, 30);
    let asked = call.lib.register_identity(reg.lock(), 0, &call.permit);
    beside(&reg, asked, |made, _| {
        eventually("the refused one is given up", || reg.sent() == [GIVEN_UP]);
        reg.chain_locked();
        assert_eq!(made().unwrap_err(), PlatformError::Timeout);
    });
    let sent = reg.sent();
    assert!(sent.len() > 3, "{sent:?}");
    assert!(sent.iter().all(|s| *s == GIVEN_UP), "{sent:?}");
    call.permit.finish(false);
    drop((call.lease, call.lib));
    reg.assert_goes_on();
}

/// The wallet is closed while a registration waits for its ChainLock, however
/// long that takes: the call ends at once, and the next start goes on.
#[test]
fn a_registration_that_waits_ends_as_the_wallet_closes() {
    let reg = Registering::new();
    let call = reg.call();
    reg.refuses_the_proof(&call);
    let asked = call.lib.register_identity(reg.lock(), 0, &call.permit);
    beside(&reg, asked, |made, over| {
        eventually("the refused one is given up", || reg.sent() == [GIVEN_UP]);
        assert!(!over());
        let engine = &reg.fx.engine;
        let closed = Instant::now();
        (engine.block_on(engine.close_network(DashNetwork::Regtest))).unwrap();
        assert!(made().is_err());
        assert!(closed.elapsed() < Duration::from_secs(60), "it waited");
    });
}

/// The app ends while it waits for the node to learn of the ChainLock: the next
/// start registers with the same keys.
#[test]
fn a_registration_platform_is_behind_for_goes_on_after_a_restart() {
    let mut reg = Registering::new();
    let call = reg.call();
    reg.is_behind(&call, 30);
    let keys = call.keys.clone();
    beside(&reg, registered_after(100, &reg, &call), |_, over| {
        eventually("the refused one is given up", || reg.sent() == [GIVEN_UP]);
        reg.chain_locked();
        eventually("Platform is behind", || reg.sent().len() > 1);
        assert!(!over());
    });
    call.permit.finish(false);
    drop((call.lease, call.lib, call.signer));
    reg.fx.restart();
    reg.fx.connect();
    assert_eq!(reg.sent(), []);
    reg.assert_goes_on();

    let call = reg.call();
    assert_eq!(call.keys, keys);
    beside(&reg, registered_after(0, &reg, &call), |made, _| {
        assert_eq!(made().unwrap().id(), identity_for(reg.lock()));
    });
    call.permit.finish(true);
    drop((call.lease, call.lib));
    reg.assert_holds_the_identity(&keys);
}

/// The app ends after the refusal and before the second signing.
#[test]
fn a_registration_with_a_refused_proof_goes_on_after_a_restart() {
    let mut reg = Registering::new();
    let call = reg.call();
    reg.refuses_the_proof(&call);
    beside(&reg, registered(&reg, &call), |_, over| {
        eventually("the refused one is given up", || reg.sent() == [GIVEN_UP]);
        assert!(!over());
    });
    call.permit.finish(false);
    drop((call.lease, call.lib, call.signer));
    reg.fx.restart();
    reg.fx.connect();
    assert_eq!(reg.sent(), []);
    reg.assert_goes_on();

    let call = reg.call();
    beside(&reg, registered(&reg, &call), |made, _| {
        eventually("it is refused again", || reg.sent() == [GIVEN_UP]);
        reg.chain_locked();
        assert_eq!(made().unwrap().id(), identity_for(reg.lock()));
    });
    let keys = call.keys.clone();
    call.permit.finish(true);
    drop((call.lease, call.lib));
    reg.assert_holds_the_identity(&keys);
}

/// The one that was given up goes through after all, while the second waits
/// for its ChainLock: it is taken for the registration, and the wallet holds
/// and signs with its keys, also after a restart.
#[test]
fn a_given_up_registration_that_goes_through_is_the_wallets() {
    let mut reg = Registering::new();
    let call = reg.call();
    reg.refuses_the_proof(&call);
    let asked = call.lib.register_identity(reg.lock(), 0, &call.permit);
    beside(&reg, asked, |made, _| {
        eventually("the refused one is given up", || reg.sent() == [GIVEN_UP]);
        let landed = executes(&reg.fx.sdk, reg.lock(), call.keys.clone());
        reg.fx.engine.block_on(landed);
        reg.chain_locked();
        let id = identity_for(reg.lock());
        let id = crate::platform::registration_flow::b58(&id);
        assert_eq!(made().unwrap(), id);
    });
    assert_eq!(reg.sent(), [GIVEN_UP], "a second one was sent");
    let keys = call.keys.clone();
    call.permit.finish(true);
    drop((call.lease, call.lib, call.signer));
    reg.assert_holds_the_identity(&keys);
    reg.fx.restart();
    reg.fx.connect();
    reg.assert_holds_the_identity(&keys);
}
