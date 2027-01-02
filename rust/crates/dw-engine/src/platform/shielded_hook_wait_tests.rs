//! Spends of the real library stopped in the engine's dispatch hook, at its
//! read of Platform's anchors: the record is stored and the notes are held,
//! and nothing was sent. What the hook, or the node after it, answers from
//! there is what the user, the notes and the history row get; and a wallet
//! that leaves meanwhile waits for it.

use std::sync::Mutex;
use std::sync::mpsc::{Receiver, Sender, channel};

use dash_sdk::dapi_client::transport::TransportError;
use dash_sdk::dapi_client::{DapiClientError, DumpData, ExecutionError, ExecutionResult};
use dash_sdk::dapi_grpc::platform::v0::{
    BroadcastStateTransitionRequest, BroadcastStateTransitionResponse,
};
use dash_sdk::dapi_grpc::tonic::metadata::{MetadataMap, MetadataValue};
use dash_sdk::dapi_grpc::tonic::{Code, Status};
use dash_sdk::query_types::{
    NoParamQuery, ShieldedAnchors, ShieldedEncryptedNotes, ShieldedNotesCount,
};
use dpp::consensus::ConsensusError;
use dpp::consensus::state::shielded::invalid_anchor_error::InvalidAnchorError;
use dpp::serialization::PlatformSerializableWithPlatformVersion;
use dw_vault::{Credential, GrantPurpose};
use platform_wallet::wallet::shielded::OrchardKeySet;

use super::fundraising_tests::{HEIGHT, VALUE, payment_with, pool_sdk, text, wallet_keys};
use super::*;
use crate::platform::shielded_release::{Proved, ReleaseNet};
use crate::platform::{
    ShieldedActivityStatus as RowStatus, ShieldedError, ShieldedSendOptions, ShieldedSpendOutcome,
    ShieldedSpendState,
};

/// A proof takes seconds, and more on a busy machine.
const PROVED: Duration = Duration::from_secs(240);
const ENDED: Duration = Duration::from_secs(60);
/// Long enough for a call that does not wait to have answered.
const WAITS: Duration = Duration::from_millis(1_500);

/// What the hook reads of Platform's anchors.
#[derive(Clone, Copy, Debug)]
enum Read {
    Fails,
    Without,
    With,
}

/// The anchors Platform has; `None`, they could not be read.
type Anchors = Option<Vec<[u8; 32]>>;

/// The hook's read: says it was asked, then answers what it is told.
struct Held {
    asked: Sender<()>,
    answer: Mutex<Option<tokio::sync::oneshot::Receiver<Anchors>>>,
}

impl ReleaseNet for Held {
    fn anchors(&self) -> crate::platform::trust::BoxFuture<Option<Proved<Vec<[u8; 32]>>>> {
        let answer = self.answer.lock().unwrap().take().expect("one spend");
        let asked = self.asked.clone();
        Box::pin(async move {
            asked.send(()).unwrap();
            let value = answer.await.unwrap()?;
            crate::platform::trust::note_lookup(true);
            Some(Proved {
                value,
                height: HEIGHT,
                time_ms: 0,
                verified: false,
            })
        })
    }
}

/// A wallet whose one note of [`VALUE`] a pass found.
struct Funded {
    engine: Engine,
    session: Arc<NetworkSession>,
    wallet: WalletId,
    _dir: tempfile::TempDir,
}

/// A send of it that stands in the hook.
struct InHook {
    sent: Receiver<Result<ShieldedSpendOutcome, ShieldedError>>,
    answer: tokio::sync::oneshot::Sender<Anchors>,
    spend: PendingRedrive,
}

impl InHook {
    fn answer(self, read: Read) -> Result<ShieldedSpendOutcome, ShieldedError> {
        let anchors = match read {
            Read::Fails => None,
            Read::Without => Some(vec![[0xee; 32]]),
            Read::With => Some(vec![self.spend.anchor]),
        };
        self.answer.send(anchors).unwrap();
        self.sent.recv_timeout(ENDED).expect("the send ends")
    }
}

impl Funded {
    fn new() -> Self {
        let (payment, _) = payment_with(wallet_keys().default_address, 0xF0);
        let dir = dw_testutil::private_tempdir();
        let engine = engine_at(dir.path());
        let options = crate::SessionOptions {
            sdk: Some(pool_sdk(payment)),
            ..options()
        };
        let (session, wallet) = unbound_launch_with(&engine, options);
        assert!(bind(&engine, &session, wallet));
        let funded = Self {
            engine,
            session,
            wallet,
            _dir: dir,
        };
        funded.pass();
        assert_eq!(funded.balance(), VALUE);
        funded
    }

    fn pass(&self) {
        let (s, m) = (Arc::clone(&self.session), self.session.manager().unwrap());
        assert!(
            (self.engine).block_on(async move { pool::guarded_pass(&s, &m, true).await }),
            "the pass ran"
        );
    }

    fn balance(&self) -> u64 {
        let dashpay = self.session.dashpay(self.wallet);
        (self.engine.block_on(dashpay.shielded_status()))
            .unwrap()
            .balance
    }

    fn grant(&self, purpose: GrantPurpose) -> String {
        let wallet = self.wallet;
        (self.engine)
            .block_on(self.session.vault_op(move |v| {
                v.authorize(purpose, Some(&wallet.0), Credential::Passphrase(PASS))
            }))
            .unwrap()
            .id
    }

    fn records(&self) -> Vec<PendingRedrive> {
        let (manager, id) = (self.session.manager().unwrap(), subwallet(self.wallet));
        self.engine.block_on(async move {
            let coordinator = manager.shielded_coordinator().await.unwrap();
            let store = coordinator.store().read().await;
            store.pending_redrives(id).unwrap()
        })
    }

    /// The rows of what the wallet sent.
    fn sent(&self) -> Vec<RowStatus> {
        let dashpay = self.session.dashpay(self.wallet);
        let rows = (self.engine.block_on(dashpay.shielded_history(0, 50))).unwrap();
        (rows.iter())
            .filter(|r| r.direction == crate::platform::ShieldedDirection::Out)
            .map(|r| r.status)
            .collect()
    }

    /// Half of the note is sent to someone else, up to the hook.
    fn send(&self) -> InHook {
        let (asked, reached) = channel();
        let (answer, answered) = tokio::sync::oneshot::channel();
        *self.session.platform.release_net.lock().unwrap() = Some(Arc::new(Held {
            asked,
            answer: Mutex::new(Some(answered)),
        }));
        let payee = OrchardKeySet::from_seed(&[7; 64], dashcore::Network::Regtest, 0).unwrap();
        let (to, credits) = (text(payee.default_address), VALUE / 2);
        let dashpay = self.session.dashpay(self.wallet);
        let quote = (self.engine)
            .block_on(dashpay.shielded_send_quote(to.clone(), credits))
            .unwrap();
        let grant = self.grant(GrantPurpose::PlatformOp {
            max_duffs: quote.grant.max_duffs,
            max_credits: quote.grant.max_credits,
        });
        let payment = crate::platform::PlatformPayment::shielded(&to, credits);
        (self.session).bind_platform_grant(self.wallet, &grant, payment);
        let (done, sent) = channel();
        self.session.rt.spawn(async move {
            let options = ShieldedSendOptions::default();
            let _ = done.send(
                dashpay
                    .shielded_send(to, credits, None, grant, options, None)
                    .await,
            );
        });
        if reached.recv_timeout(PROVED).is_err() {
            panic!("the hook was not asked: {:?}", sent.try_recv());
        }
        let records = self.records();
        assert_eq!(records.len(), 1, "stored before the hook is asked");
        InHook {
            sent,
            answer,
            spend: records[0].clone(),
        }
    }

    /// The node refuses the transition of `spend`: its anchor is recorded no
    /// more.
    fn node_refuses(&self, spend: &PendingRedrive) -> BroadcastStateTransitionRequest {
        let refusal = ConsensusError::from(InvalidAnchorError::new(spend.anchor));
        let bytes = refusal
            .serialize_to_bytes_with_platform_version(dpp::version::PlatformVersion::latest())
            .unwrap();
        let mut metadata = MetadataMap::new();
        metadata.insert_bin(
            "dash-serialized-consensus-error-bin",
            MetadataValue::from_bytes(&bytes),
        );
        let status = Status::with_metadata(Code::InvalidArgument, refusal.to_string(), metadata);
        let request = BroadcastStateTransitionRequest {
            state_transition: spend.st_bytes.clone(),
            witness: Vec::new(),
        };
        let answer: ExecutionResult<BroadcastStateTransitionResponse, DapiClientError> =
            Err(ExecutionError {
                inner: DapiClientError::Transport(TransportError::Grpc(status)),
                possibly_accepted: false,
                retries: 0,
                address: None,
            });
        let dir = dw_testutil::private_tempdir();
        let dump = DumpData::new(&request, &answer);
        dump.save(&dir.path().join(dump.filename().unwrap()))
            .unwrap();
        let mut sdk = self.session.manager().unwrap().sdk().clone();
        sdk.mock().load_expectations_sync(dir.path()).unwrap();
        request
    }

    /// Platform records another anchor from `height` on.
    fn prune(&self, height: u64) {
        let mut sdk = self.session.manager().unwrap().sdk().clone();
        self.engine.block_on(async move {
            let mut mock = sdk.mock();
            assert!(
                mock.remove_fetch_expectation::<ShieldedAnchors, _>(NoParamQuery {})
                    .await
            );
            mock.expect_fetch(NoParamQuery {}, Some(ShieldedAnchors(vec![[0xee; 32]])))
                .await
                .unwrap();
            mock.set_response_height_of::<ShieldedAnchors>(height)
                .set_response_height_of::<ShieldedNotesCount>(height)
                .set_response_height_of::<ShieldedEncryptedNotes>(height);
        });
    }
}

/// A spend the hook refuses, as Platform's anchors could not be read or do
/// not have the spend's, was not sent: the user is told it was refused, its
/// row reads failed, nothing of it is kept, and its note pays the next one at
/// once.
#[test]
fn a_spend_refused_for_its_anchor_frees_its_note_at_once() {
    let f = Funded::new();
    for (refused, read) in [(1, Read::Fails), (2, Read::Without)] {
        let sent = f.send().answer(read);
        assert_eq!(sent.unwrap_err().code(), "shielded.spend_refused");
        assert_eq!(f.balance(), VALUE, "{read:?}");
        assert_eq!(f.sent(), vec![RowStatus::Failed; refused], "{read:?}");
        assert!(f.records().is_empty(), "{read:?}");
        let artifacts = (f.engine).block_on(f.session.leases.shielded_artifacts(f.wallet));
        assert!(artifacts.unwrap().is_empty(), "{read:?}");
    }
}

/// The anchor goes after the hook said yes, and the node refuses the spend. A
/// node's word is no proof, so the payment stays pending with its note held
/// and is not an error the user could answer with a second payment, until a
/// pass proves the anchor gone: then it reads failed and the note is free.
#[test]
fn a_spend_a_node_refuses_for_its_anchor_stays_pending_until_the_anchor_is_proved_gone() {
    let f = Funded::new();
    let spend = f.send();
    let request = f.node_refuses(&spend.spend);
    let sent = spend.answer(Read::With).unwrap();
    assert_eq!(sent.state, ShieldedSpendState::Pending);
    let mut sdk = f.session.manager().unwrap().sdk().clone();
    let asked = f
        .engine
        .block_on(async move { sdk.mock().request_count(&request).await });
    assert_eq!(asked, 1, "the node refused it");
    assert_eq!(f.balance(), 0);
    assert_eq!(f.sent(), [RowStatus::Pending]);
    assert_eq!(f.records().len(), 1);

    f.pass();
    assert_eq!(
        (f.balance(), f.sent()),
        (0, vec![RowStatus::Pending]),
        "still recorded"
    );

    f.prune(HEIGHT + 10);
    f.pass();
    assert_eq!((f.balance(), f.sent()), (VALUE, vec![RowStatus::Failed]));
    assert!(f.records().is_empty());
}

/// How a wallet leaves.
#[derive(Clone, Copy, Debug)]
enum Leaves {
    Removed,
    Closed,
    /// A failed import or restore takes out what it registered.
    Undone,
}

/// The wallet leaves while a spend of it stands in the hook: it waits for the
/// spend. One that was refused holds nothing, and the wallet is gone; one that
/// may have been sent keeps it, whole. Nothing hangs.
fn waits_for_the_spend(leaves: Leaves) {
    for refused in [true, false] {
        let f = Funded::new();
        let spend = f.send();
        let grant = f.grant(GrantPurpose::Wipe);
        let (done, left) = channel();
        let (s, wallet) = (Arc::clone(&f.session), f.wallet);
        f.session.rt.spawn(async move {
            let _ = done.send(match leaves {
                Leaves::Removed => s.remove_wallet(wallet, grant).await,
                Leaves::Closed => s.unload_wallet(wallet).await,
                Leaves::Undone => s.remove_registered(wallet).await,
            });
        });
        if let Ok(early) = left.recv_timeout(WAITS) {
            panic!("{leaves:?} did not wait for the spend: {early:?}");
        }
        assert!(f.session.require_wallet(&wallet).is_ok());
        let sent = spend.answer(if refused { Read::Without } else { Read::With });
        let left = left.recv_timeout(ENDED).expect("the wallet's leaving ends");
        if refused {
            assert_eq!(sent.unwrap_err().code(), "shielded.spend_refused");
            left.unwrap();
            assert!(f.session.require_wallet(&wallet).is_err());
        } else {
            assert_eq!(sent.unwrap().state, ShieldedSpendState::Pending);
            assert!(
                matches!(
                    left,
                    Err(EngineError::ShieldedSpendUnresolved | EngineError::ShieldedSpendHeld(_))
                ),
                "{leaves:?}: {left:?}"
            );
            assert!(f.session.require_wallet(&wallet).is_ok());
            assert_eq!(f.records().len(), 1, "its record is kept");
        }
    }
}

#[test]
fn remove_wallet_waits_for_a_spend_in_the_hook() {
    waits_for_the_spend(Leaves::Removed);
}

#[test]
fn close_wallet_waits_for_a_spend_in_the_hook() {
    waits_for_the_spend(Leaves::Closed);
}

#[test]
fn an_undone_registration_waits_for_a_spend_in_the_hook() {
    waits_for_the_spend(Leaves::Undone);
}
