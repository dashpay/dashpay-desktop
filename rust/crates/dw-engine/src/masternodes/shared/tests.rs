//! Shared masternodes on a regtest session (MG-04b §12, T0 dw-engine):
//! three wallets of one process take a registration from the Invitation
//! through the participants' signed contributions to the coordinator's
//! hand-off with every message passed as text; a dash-qt participant signs
//! with a raw owner key; restarts and a crash between the `out_at` write
//! and the return; refusals in §7's order; the charges, the in-flight mark,
//! §3.0's cells and D30; the abandon, the reward change, the follower's
//! release and the coin holds of slice 1b. The network is a recorder that
//! accepts what it is handed.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use dashcore::{OutPoint, Transaction, TxOut, Txid};
use dw_appdb::GLOBAL_SCOPE;
use dw_protx::shared::envelope::{encode_base64, fingerprint};
use dw_protx::shared::json::Json;
use dw_protx::shared::session::funding::{check_frozen, decode_frozen};
use dw_protx::shared::session::merge::{add_signature, check_join_signatures};
use dw_protx::shared::session::{Contribution, Input, Session, Stage};
use dw_vault::{Credential, GrantPurpose, KdfParams, KdfPolicy, MemoryOsStore, VaultConfig};
use key_wallet::Utxo;
use platform_wallet::PlatformWalletError;
use secp256k1::{Message as SecpMessage, PublicKey, ecdsa::Signature};
use zeroize::Zeroizing;

use super::super::protx::ops::{self, CrashPoint, Seam};
use crate::masternodes::{
    HeldShares, Masternodes, MasternodesError, OperatorChoice, RewardChoice, ShareSlot, ShareTerms,
    ShareTermsView, SharedImport, SharedNext, SharedOutcome, SharedRole, SharedSession,
    SharedStage, SharedWarning, StartSharedRequest, UpdateRegistrarRequest, UpdateShareRequest,
    VotingChoice,
};
use crate::send::TestBroadcaster;
use crate::{DashNetwork, Engine, EngineConfig, ImportOptions, NetworkSession, WalletId};

mod dissolve;
mod key_change;
mod marker;
mod psbt;
mod reads;
mod recovery;
mod standby;
mod together;

const COIN: u64 = 100_000_000;
const FEE: u64 = 100_000;
const PHRASES: [&str; 3] = [
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about",
    "zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo wrong",
    "legal winner thank year wave sausage worth useful legal winner thank yellow",
];

/// The network: every transaction handed to it, accepted.
#[derive(Default)]
struct Net {
    sent: Mutex<Vec<Transaction>>,
    pause_before_entry: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// The next hand-off is refused, never sent (a first attempt then
    /// releases its inputs).
    reject: std::sync::atomic::AtomicBool,
    /// The next hand-off's outcome is unknown (its pending spend stays).
    unconfirm: std::sync::atomic::AtomicBool,
    /// A stored session read as each hand-off reaches the network.
    watch: Mutex<Option<(Arc<dw_appdb::AppDb>, String, String)>>,
    /// `(last_error, resend_marked)` of the watched row, per hand-off.
    seen: Mutex<Vec<(Option<String>, bool)>>,
}

impl Net {
    fn sent(&self) -> Vec<Transaction> {
        self.sent.lock().unwrap().clone()
    }

    fn reject_next(&self) {
        self.reject.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    fn unconfirm_next(&self) {
        self.unconfirm
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// Reads wallet `w`'s row of session `id` at every later hand-off.
    fn watch(&self, f: &Fx, w: usize, id: &str) {
        *self.watch.lock().unwrap() = Some((f.db(), f.wallets[w].to_string(), id.into()));
    }

    fn seen(&self) -> Vec<(Option<String>, bool)> {
        self.seen.lock().unwrap().clone()
    }
}

impl TestBroadcaster for Net {
    fn before_entry(&self) -> std::pin::Pin<Box<dyn Future<Output = ()> + Send>> {
        let pause = self.pause_before_entry.lock().unwrap().take();
        Box::pin(async move {
            if let Some(pause) = pause {
                pause.mark_reached();
                pause.release.notified().await;
            }
        })
    }

    fn broadcast(
        &self,
        tx: &Transaction,
        _: bool,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<Txid, PlatformWalletError>> + Send>> {
        if let Some((db, w, id)) = &*self.watch.lock().unwrap() {
            let row = db.shared_session(w, id).unwrap().expect("a stored session");
            self.seen
                .lock()
                .unwrap()
                .push((row.last_error, row.resend_marked));
        }
        if self.reject.swap(false, std::sync::atomic::Ordering::SeqCst) {
            let refused = PlatformWalletError::TransactionBroadcast("bad-txns-test".into());
            return Box::pin(async move { Err(refused) });
        }
        if self
            .unconfirm
            .swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            let unknown = PlatformWalletError::TransactionBroadcastUnconfirmed("test".into());
            return Box::pin(async move { Err(unknown) });
        }
        self.sent.lock().unwrap().push(tx.clone());
        let txid = tx.txid();
        Box::pin(async move { Ok(txid) })
    }
}

struct NoEvents;

impl crate::events::EventSink for NoEvents {
    fn emit(&self, _: crate::events::EngineEvent) {}
}

struct Fx {
    _dir: tempfile::TempDir,
    engine: Engine,
    session: Arc<NetworkSession>,
    wallets: Vec<WalletId>,
    seam: Arc<Seam>,
    net: Arc<Net>,
    /// Coins credited, per wallet, to credit again after a restart.
    coins: Mutex<Vec<(usize, u8, u64)>>,
    /// The blocks the SPV header chain holds in place of the zero-hash
    /// ones the fixture mines ([`ops::flat_headers`]).
    forks: Arc<Mutex<HashMap<u32, dashcore::BlockHash>>>,
}

fn open(engine: &Engine) -> Arc<NetworkSession> {
    open_on(engine, DashNetwork::Regtest)
}

fn open_on(engine: &Engine, network: DashNetwork) -> Arc<NetworkSession> {
    engine
        .block_on(engine.open_network(
            network,
            crate::SessionOptions {
                dapi_addresses: vec!["http://127.0.0.1:1".into()],
                quorum_url: Some("http://127.0.0.1:1".into()),
                spv_peers: vec!["127.0.0.1:1".into()],
                ..Default::default()
            },
        ))
        .unwrap()
}

fn seam_for(session: &NetworkSession, net: &Arc<Net>) -> Arc<Seam> {
    let seam = Arc::new(Seam {
        broadcaster: net.clone(),
        crash: Mutex::new(None),
        list: Mutex::new(Some(Vec::new())),
        list_height: Mutex::new(100),
        shared_mined: Mutex::default(),
        shared_locked: Mutex::default(),
        spv: Mutex::default(),
        prevouts: Mutex::default(),
    });
    session.masternodes.set_protx_seam(Some(seam.clone()));
    seam
}

/// A regtest session with `n` wallets; v24 seen when `v24`.
fn fx(n: usize, v24: bool) -> Fx {
    fx_on(DashNetwork::Regtest, n, v24)
}

/// [`fx`] on `network`.
fn fx_on(network: DashNetwork, n: usize, v24: bool) -> Fx {
    let dir = dw_testutil::private_tempdir();
    let config = EngineConfig {
        data_root: dir.path().join("data"),
        worker_threads: Some(2),
        vault: VaultConfig {
            kdf: KdfPolicy::Fixed(KdfParams::TEST),
            os_store: Arc::new(MemoryOsStore::new()),
            ..VaultConfig::default()
        },
    };
    let engine = Engine::new(config, Arc::new(NoEvents)).unwrap();
    let session = open_on(&engine, network);
    engine
        .block_on(session.vault_op(|v| v.create(None)))
        .unwrap();
    let wallets = PHRASES[..n]
        .iter()
        .map(|p| {
            engine
                .block_on(session.import_wallet(
                    Zeroizing::new(p.as_bytes().to_vec()),
                    Zeroizing::new(Vec::new()),
                    ImportOptions {
                        birth_height: Some(0),
                        core_compat: false,
                        ..Default::default()
                    },
                ))
                .unwrap()
        })
        .collect();
    let net = Arc::new(Net::default());
    let seam = seam_for(&session, &net);
    let forks = Arc::default();
    ops::flat_headers(&session, &forks);
    let f = Fx {
        _dir: dir,
        engine,
        session,
        wallets,
        seam,
        net,
        coins: Mutex::default(),
        forks,
    };
    if v24 {
        f.db()
            .set_setting_durable(GLOBAL_SCOPE, "masternodes.any_shared_seen", Some("1"))
            .unwrap();
    }
    f
}

impl Fx {
    /// The facade as shipped: sending on since slice 1c (DEC-678).
    fn mn(&self) -> Masternodes {
        self.session.masternodes()
    }

    /// The facade with the switch off.
    fn sending_off(&self) -> Masternodes {
        Masternodes::with_shared_send(&self.session, false)
    }

    fn db(&self) -> Arc<dw_appdb::AppDb> {
        self.session.live().unwrap().appdb
    }

    fn run<T>(&self, f: impl Future<Output = T>) -> T {
        self.engine.block_on(f)
    }

    /// [`crate::coins::write_paused`] on this session.
    fn write_paused<A, B>(
        &self,
        first: impl Future<Output = A> + Send + 'static,
        second: impl Future<Output = B> + Send + 'static,
    ) -> (A, B)
    where
        A: Send + 'static,
        B: Send + 'static,
    {
        crate::coins::write_paused(&self.engine, &self.session, first, second)
    }

    fn grant(&self, w: usize, max_duffs: u64) -> String {
        self.session
            .vault()
            .authorize(
                GrantPurpose::MasternodeOp { max_duffs },
                Some(&self.wallets[w].0),
                Credential::None,
            )
            .unwrap()
            .id
    }

    /// A confirmed coin `seed` of `value` at a fresh receive address of
    /// wallet `w`.
    fn credit(&self, w: usize, seed: u8, value: u64) -> OutPoint {
        self.coins.lock().unwrap().push((w, seed, value));
        self.credit_again(w, seed, value)
    }

    fn credit_again(&self, w: usize, seed: u8, value: u64) -> OutPoint {
        let (session, id) = (Arc::clone(&self.session), self.wallets[w]);
        let inner = Arc::clone(&session);
        self.run(session.on_runtime(async move {
            let wallet = inner.wallet(&id).await?;
            let address = wallet.core().next_receive_address_for_account(0).await?;
            let outpoint = OutPoint::new(Txid::from_byte_array([seed; 32]), 0);
            let mut utxo = Utxo::new(
                outpoint,
                TxOut {
                    value,
                    script_pubkey: address.script_pubkey(),
                },
                address,
                1,
                false,
            );
            utxo.is_confirmed = true;
            wallet
                .state_mut()
                .await
                .core_wallet
                .accounts
                .standard_bip44_accounts
                .get_mut(&key_wallet::ChildIndex::ZERO)
                .expect("BIP44 account 0")
                .utxos
                .insert(outpoint, utxo);
            inner.hub.history.hold_funding(id, outpoint.txid);
            Ok(outpoint)
        }))
        .unwrap()
    }

    /// The wallet no longer holds `outpoint` (spent elsewhere).
    fn spend(&self, w: usize, outpoint: OutPoint) {
        let (session, id) = (Arc::clone(&self.session), self.wallets[w]);
        let inner = Arc::clone(&session);
        self.run(session.on_runtime(async move {
            let wallet = inner.wallet(&id).await?;
            wallet
                .state_mut()
                .await
                .core_wallet
                .accounts
                .standard_bip44_accounts
                .get_mut(&key_wallet::ChildIndex::ZERO)
                .expect("BIP44 account 0")
                .utxos
                .remove(&outpoint);
            Ok(())
        }))
        .unwrap();
    }

    /// Close and reopen on the same data, as a crash would leave it.
    fn restart(&mut self) {
        let chainlock = self.session.hub.best_chainlock();
        assert!(
            self.engine
                .block_on(self.engine.close_network(DashNetwork::Regtest))
                .unwrap()
        );
        self.session = open(&self.engine);
        ops::flat_headers(&self.session, &self.forks);
        if let Some((height, hash)) = chainlock {
            self.session.hub.note_chainlock(height, hash);
        }
        self.seam = seam_for(&self.session, &self.net);
        let coins = self.coins.lock().unwrap().clone();
        for (w, seed, value) in coins {
            self.credit_again(w, seed, value);
        }
    }

    fn locked(&self, w: usize) -> HashSet<OutPoint> {
        self.db()
            .locks(&self.wallets[w].to_string())
            .unwrap()
            .into_iter()
            .filter(|r| r.is_locked())
            .map(|r| OutPoint::new(r.txid.parse().unwrap(), r.vout))
            .collect()
    }

    fn row(&self, w: usize, id: &str) -> dw_appdb::SharedSessionRow {
        self.db()
            .shared_session(&self.wallets[w].to_string(), id)
            .unwrap()
            .expect("a stored session")
    }

    /// Writes wallet `w`'s stored row of session `id` back as `edit`
    /// leaves it, the outcome columns unset.
    fn rewrite(&self, w: usize, id: &str, edit: impl FnOnce(&mut dw_appdb::SharedSessionUpdate)) {
        let r = self.row(w, id);
        let mut update = dw_appdb::SharedSessionUpdate {
            envelope: r.envelope,
            my_shares: r.my_shares,
            contribution: r.contribution,
            approved_terms: r.approved_terms,
            signed_tx: None,
            txid: None,
            last_error: None,
            updated_at: r.updated_at,
        };
        edit(&mut update);
        assert!(
            self.db()
                .update_shared_session_durable(&self.wallets[w].to_string(), id, &update)
                .unwrap()
        );
    }

    fn import(&self, w: usize, text: &str) -> Result<SharedImport, MasternodesError> {
        self.run(
            self.mn()
                .import_shared_message(self.wallets[w], text.to_string(), None),
        )
    }

    fn imported(&self, w: usize, text: &str) -> (SharedSession, bool) {
        match self.import(w, text).unwrap() {
            SharedImport::Session {
                session, changed, ..
            } => (*session, changed),
            other => panic!("not a session: {other:?}"),
        }
    }

    fn session_of(&self, w: usize, id: &str) -> SharedSession {
        self.run(self.mn().shared_session(self.wallets[w], id.to_string()))
            .unwrap()
    }

    fn message(&self, w: usize, id: &str) -> String {
        self.run(self.mn().shared_message(self.wallets[w], id.to_string()))
            .unwrap()
            .text
    }

    fn join(&self, w: usize, id: &str) -> SharedOutcome {
        self.run(self.mn().join_shared(
            self.wallets[w],
            id.to_string(),
            crate::masternodes::JoinSharedRequest {
                // Two rows are open in a three-party Invitation: each names
                // its own (A's is 0).
                share_index: Some(u16::try_from(w).unwrap()),
                reward: RewardChoice::Refund,
            },
        ))
        .unwrap()
    }

    /// `lock_shared_terms` on the revision the session record shows now.
    fn lock(&self, w: usize, id: &str) -> Result<SharedOutcome, MasternodesError> {
        self.lock_at(w, id, self.session_of(w, id).revision)
    }

    fn lock_at(
        &self,
        w: usize,
        id: &str,
        revision: u32,
    ) -> Result<SharedOutcome, MasternodesError> {
        let grant = self.grant(w, 0);
        self.run(
            self.mn()
                .lock_shared_terms(self.wallets[w], id.to_string(), revision, grant),
        )
    }

    /// `approve_shared` on the consent hash the session record shows now.
    fn approve(&self, w: usize, id: &str) -> Result<SharedOutcome, MasternodesError> {
        let hash = self.session_of(w, id).consent_hash.unwrap_or_default();
        self.approve_with(w, id, &hash)
    }

    fn approve_with(
        &self,
        w: usize,
        id: &str,
        consent_hash: &str,
    ) -> Result<SharedOutcome, MasternodesError> {
        let grant = self.grant(w, 0);
        self.run(self.mn().approve_shared(
            self.wallets[w],
            id.to_string(),
            consent_hash.to_string(),
            grant,
        ))
    }

    fn sign(&self, w: usize, id: &str, max: u64) -> Result<SharedOutcome, MasternodesError> {
        let grant = self.grant(w, max);
        self.run(
            self.mn()
                .sign_shared_funding(self.wallets[w], id.to_string(), grant),
        )
    }
}

impl Fx {
    fn send(&self, w: usize, id: &str, max: u64) -> Result<SharedOutcome, MasternodesError> {
        let grant = self.grant(w, max);
        self.run(
            self.mn()
                .send_shared_registration(self.wallets[w], id.to_string(), grant),
        )
    }

    fn abandon(&self, w: usize, id: &str) -> Result<SharedSession, MasternodesError> {
        let grant = self.grant(w, COIN);
        self.run(
            self.mn()
                .abandon_shared_session(self.wallets[w], id.to_string(), grant),
        )
    }

    /// `tx` in a block at `height` of every wallet's history.
    fn mine(&self, tx: Transaction, height: u32) {
        let txid = tx.txid();
        self.seam
            .shared_mined
            .lock()
            .unwrap()
            .push((txid, tx, height));
    }

    /// `tx` in a ChainLocked block at `height` of every wallet's history,
    /// and SPV's ChainLock of that block.
    fn mine_locked(&self, tx: Transaction, height: u32) {
        self.seam.shared_locked.lock().unwrap().insert(tx.txid());
        self.mine(tx, height);
        self.chainlock(height);
    }

    /// SPV's ChainLock of the header chain's block at `height`: a block
    /// [`Self::mine`] put at or below it is final.
    fn chainlock(&self, height: u32) {
        let hash = self.forks.lock().unwrap().get(&height).copied();
        let hash = hash.unwrap_or(dashcore::BlockHash::all_zeros());
        self.session.hub.note_chainlock(height, hash);
    }

    fn tip(&self, height: u32) {
        self.session.hub.tracker().set_tip_height(height);
    }

    fn follow(&self) {
        self.run(self.session.protx_follow_pass()).unwrap();
    }

    /// Both participants of [`three_approved`]'s session sign, and the
    /// coordinator takes their contributions in.
    fn both_signed(&self, id: &str) {
        let request = self.message(0, id);
        for w in [1, 2] {
            self.imported(w, &request);
            let signed = self.sign(w, id, 301 * COIN).unwrap();
            self.imported(0, &signed.message.text);
        }
    }
}

fn request(shares: &[(&str, u64)], fee: u64) -> StartSharedRequest {
    StartSharedRequest {
        shares: shares
            .iter()
            .map(|(label, dash)| ShareSlot {
                label: (*label).into(),
                amount: dash * COIN,
            })
            .collect(),
        terms: ShareTerms {
            service: "1.2.3.4:19999".into(),
            operator: OperatorChoice::NextUnused,
            operator_reward: 0,
            voting: VotingChoice::NextUnused,
            early_period_blocks: 1_000,
            early_penalty: COIN,
        },
        fee,
        reward: RewardChoice::Refund,
        node_run_by: Some("A".into()),
    }
}

fn start(f: &Fx, w: usize, req: StartSharedRequest) -> Result<SharedOutcome, MasternodesError> {
    f.run(f.mn().start_shared(f.wallets[w], req))
}

fn parse(text: &str) -> Session {
    Session::from_json(
        &Json::read(text.as_bytes()).unwrap(),
        dashcore::Network::Regtest,
    )
    .unwrap()
}

fn code(e: MasternodesError) -> String {
    e.code().to_string()
}

/// The `send.*` code a facade error carries.
fn send_code(e: &MasternodesError) -> String {
    match e.engine() {
        Some(e @ crate::EngineError::Send(_)) => super::super::protx::ops::error_code(e),
        _ => panic!("not a send failure: {e:?}"),
    }
}

fn assert_message(e: MasternodesError, reason: &str) {
    match e {
        MasternodesError::SharedMessage { reason: r, .. } => assert_eq!(r, reason),
        other => panic!("expected shared_message{{{reason}}}, got {other:?}"),
    }
}

/// The three-party session up to every approval: A coordinates (400),
/// B and C take 300 each. Returns the session id.
fn three_approved(f: &Fx) -> String {
    three_approved_with(f, COIN)
}

/// [`three_approved`] with the terms' early penalty `early_penalty`.
fn three_approved_with(f: &Fx, early_penalty: u64) -> String {
    three_approved_with_reward(f, early_penalty, RewardChoice::Refund, 1)
}

fn three_approved_with_reward(
    f: &Fx,
    early_penalty: u64,
    reward: RewardChoice,
    seed: u8,
) -> String {
    f.credit(1, seed + 1, 300 * COIN + 50_000);
    three_approved_after_b(f, early_penalty, reward, seed)
}

/// [`three_approved_with_reward`] with B's coins already credited.
fn three_approved_after_b(f: &Fx, early_penalty: u64, reward: RewardChoice, seed: u8) -> String {
    f.credit(0, seed, 401 * COIN);
    f.credit(2, seed + 2, 350 * COIN);
    let mut req = request(&[("A", 400), ("B", 300), ("C", 300)], FEE);
    req.terms.early_penalty = early_penalty;
    if seed != 1 {
        req.terms.service = format!("1.2.3.{seed}:19999");
    }
    req.reward = reward;
    let invitation = start(f, 0, req).unwrap();
    let id = invitation.session.id.clone();
    assert_eq!(invitation.message.name, "Invitation");
    assert_eq!(
        invitation.message.file_name,
        format!("shared-mn-session-{}.json", id[..6].to_uppercase())
    );
    for w in [1, 2] {
        let (s, changed) = f.imported(w, &invitation.message.text);
        assert!(changed);
        assert_eq!(
            (s.stage, s.role, s.next),
            (
                SharedStage::Invited,
                SharedRole::Participant,
                SharedNext::Join
            )
        );
        assert!(f.locked(w).is_empty(), "an invitation touches no coin");
    }
    let b = f.join(1, &id);
    assert_eq!(
        (b.message.name.as_str(), b.session.revision),
        ("Details", 2)
    );
    let c = f.join(2, &id);
    assert_eq!(f.imported(0, &b.message.text).0.revision, 2);
    let after = f.imported(0, &c.message.text).0;
    assert_eq!((after.revision, after.next), (3, SharedNext::Lock));
    // A re-pasted reply adds nothing.
    assert!(!f.imported(0, &c.message.text).1);

    let locked = f.lock(0, &id).unwrap();
    assert_eq!(locked.message.name, "Locked Terms");
    assert_eq!(locked.session.revision, 3, "freeze keeps the revision");
    for w in [1, 2] {
        let (s, _) = f.imported(w, &locked.message.text);
        assert_eq!(
            (s.stage, s.next),
            (SharedStage::Signing, SharedNext::Approve)
        );
        let approval = f.approve(w, &id).unwrap();
        assert_eq!(approval.message.name, "Approval");
        assert_eq!(approval.session.revision, 3);
        f.imported(0, &approval.message.text);
    }
    id
}

/// D78: a dash-qt coordinator's service in a form Core reads (one 32-bit
/// number; an IPv4-mapped IPv6 in brackets) is joined, locked and approved
/// by a participant, and the frozen registration carries 127.0.0.1.
#[test]
fn test_QT_126_a_participant_joins_a_core_form_service() {
    let want = dw_protx::shared::ExtNetInfo::core_p2p(&["127.0.0.1:19999".parse().unwrap()]);
    for service in ["2130706433:19999", "[::ffff:127.0.0.1]:19999"] {
        let f = fx(2, true);
        f.credit(0, 1, 501 * COIN);
        f.credit(1, 2, 500 * COIN + 50_000);
        let id = start(&f, 0, request(&[("A", 500), ("B", 500)], FEE))
            .unwrap()
            .session
            .id;
        // The coordinator's draft as dash-qt would hold it; this wallet's
        // own input is a.b.c.d:port only (D5).
        f.rewrite(0, &id, |u| {
            let mut s = parse(&u.envelope);
            s.terms.core_p2p_addrs = service.into();
            u.envelope = s.to_text();
        });
        f.imported(1, &f.message(0, &id));
        let b = f.join(1, &id);
        f.imported(0, &b.message.text);
        let locked = f.lock(0, &id).unwrap();
        let frozen = parse(&locked.message.text);
        assert_eq!(frozen.terms.core_p2p_addrs, service);
        let registered = dw_protx::shared::session::funding::decode_frozen(&frozen)
            .unwrap()
            .payload
            .net_info;
        assert_eq!(Some(registered), want, "{service}");
        let (s, _) = f.imported(1, &locked.message.text);
        assert_eq!(
            (s.stage, s.next),
            (SharedStage::Signing, SharedNext::Approve),
            "{service}"
        );
        // What the participant approves shows the address it registers.
        assert_eq!(s.terms.service, service);
        assert_eq!(s.terms.service_read.as_deref(), Some("127.0.0.1:19999"));
        f.approve(1, &id).unwrap();
    }
    // An entry that reads as written shows no reading.
    let f = fx(2, true);
    f.credit(0, 1, 501 * COIN);
    let a = start(&f, 0, request(&[("A", 500), ("B", 500)], FEE)).unwrap();
    assert_eq!(a.session.terms.service_read, None);
    // An approval stored before the field still reads.
    let old: ShareTermsView = serde_json::from_str(
        r#"{"service":"1.2.3.4:19999","operator_public_key":"","voting_address":"",
            "operator_reward":0,"early_period_blocks":0,"early_penalty":0}"#,
    )
    .unwrap();
    assert_eq!(old.service_read, None);
}

/// Review r1 of 1c, Sol m-1: the reading is this wallet's on every target;
/// a coordinator whose libc read the text otherwise freezes another
/// address, which the frozen check refuses. The participant's reserved
/// share was never out: the session discards and its coins unlock (D17).
#[test]
fn test_QT_126_a_frozen_service_read_otherwise_is_refused_and_releases_the_share() {
    let f = fx(2, true);
    f.credit(0, 1, 501 * COIN);
    f.credit(1, 2, 500 * COIN + 50_000);
    let id = start(&f, 0, request(&[("A", 500), ("B", 500)], FEE))
        .unwrap()
        .session
        .id;
    f.rewrite(0, &id, |u| {
        let mut s = parse(&u.envelope);
        s.terms.core_p2p_addrs = "127.1:19999".into();
        u.envelope = s.to_text();
    });
    f.imported(1, &f.message(0, &id));
    let b = f.join(1, &id);
    assert!(!f.locked(1).is_empty(), "joining reserves B's share");
    f.imported(0, &b.message.text);
    let locked = f.lock(0, &id).unwrap();

    // The coordinator's payload as its libc read "127.1".
    let frozen_as = |service: &str| {
        let mut s = parse(&locked.message.text);
        let frozen = decode_frozen(&s).unwrap();
        let mut payload = frozen.payload;
        payload.net_info =
            dw_protx::shared::ExtNetInfo::core_p2p(&[service.parse().unwrap()]).unwrap();
        let mut tx = frozen.tx;
        tx.payload = dashcore::consensus::serialize(&payload);
        s.consent_hash = dw_protx::shared::ProRegTxV3::display_hash(&payload.consent_hash(&tx));
        s.protx = hex::encode(tx.to_bytes());
        s
    };
    assert!(check_frozen(&frozen_as("127.0.0.1:19999")).is_ok());
    let other = frozen_as("127.0.0.2:19999");
    assert!(matches!(
        check_frozen(&other),
        Err(dw_protx::shared::envelope::EnvelopeError::Parse("protx"))
    ));
    match f.import(1, &other.to_text()).unwrap_err() {
        MasternodesError::SharedMessage { reason, .. } => assert_eq!(reason, "parse"),
        e => panic!("{e:?}"),
    }

    // Nothing of B's is out: discarding unlocks every reserved coin.
    assert!(f.row(1, &id).out_at.is_none());
    f.run(f.mn().discard_shared_session(f.wallets[1], id.clone()))
        .unwrap();
    assert!(f.locked(1).is_empty(), "no reservation is left");
}

#[test]
fn test_QT_126_three_wallets_reach_the_signed_registration() {
    let f = fx(3, true);
    let id = three_approved(&f);
    let a = f.session_of(0, &id);
    assert_eq!((a.stage, a.next), (SharedStage::Combined, SharedNext::Copy));
    let request = f.message(0, &id);
    assert_eq!(parse(&request).stage, Stage::Combined);

    // Each participant: D12's checks, its inputs signed, `out_at` first.
    for w in [1, 2] {
        let (s, _) = f.imported(w, &request);
        assert_eq!((s.stage, s.next), (SharedStage::Combined, SharedNext::Sign));
        // The charge is the debit: a grant below it is refused.
        let short = f.sign(w, &id, 300 * COIN - 1).unwrap_err();
        assert_eq!(send_code(&short), "send.grant_exceeded");
        assert!(f.row(w, &id).out_at.is_none());
        let signed = f.sign(w, &id, 301 * COIN).unwrap();
        assert_eq!(signed.message.name, "Signed Contribution");
        assert_eq!(signed.session.stage, SharedStage::FundingSigned);
        assert!(f.row(w, &id).out_at.is_some());
        f.imported(0, &signed.message.text);
    }
    let a = f.session_of(0, &id);
    assert_eq!(
        a.next,
        SharedNext::Send,
        "only the coordinator's inputs are left"
    );
    assert!(
        a.rows
            .iter()
            .skip(1)
            .all(|r| r.funding_signed && r.approved)
    );
    assert!(!a.rows[0].funding_signed);

    // The registration decodes; every join signature verifies; with the
    // coordinator's inputs (1b) stood in, it passes `fromJson` at
    // `fundingSigned`; each participant scriptSig signs its input.
    let mut s = parse(&f.message(0, &id));
    let frozen = check_frozen(&s).unwrap();
    check_join_signatures(&s, &frozen).unwrap();
    assert_eq!(frozen.payload.shares.len(), 3);
    let own_a: HashSet<OutPoint> = f.locked(0);
    for (i, input) in frozen.tx.input.iter().enumerate() {
        if own_a.contains(&input.previous_output) {
            assert!(input.script_sig.is_empty(), "D24: no coordinator scriptSig");
            continue;
        }
        let b = input.script_sig.as_bytes();
        let sig_len = b[0] as usize;
        let der = &b[1..sig_len];
        assert_eq!(b[sig_len], 1, "SIGHASH_ALL");
        let pk = PublicKey::from_slice(&b[sig_len + 2..]).unwrap();
        let owner = (1..3)
            .find(|w| f.locked(*w).contains(&input.previous_output))
            .expect("a participant's input");
        let script = dashcore::ScriptBuf::new_p2pkh(&dashcore::PublicKey::new(pk).pubkey_hash());
        let (session, id) = (Arc::clone(&f.session), f.wallets[owner]);
        let inner = Arc::clone(&session);
        let o = input.previous_output;
        let coin_script = f.run({
            session.on_runtime(async move {
                let w = inner.wallet(&id).await?;
                let state = w.state().await;
                Ok(crate::coins::read_coins(&state.core_wallet)
                    .coins
                    .into_iter()
                    .find(|c| c.utxo.outpoint == o)
                    .unwrap()
                    .utxo
                    .txout
                    .script_pubkey)
            })
        });
        assert_eq!(coin_script.unwrap(), script);
        let hash = frozen.tx.signature_hash_all(i, &script).unwrap();
        Signature::from_der(der)
            .unwrap()
            .verify(SecpMessage::from_digest(hash), &pk)
            .unwrap();
    }
    let mut tx = frozen.tx.clone();
    for input in &mut tx.input {
        if input.script_sig.is_empty() {
            input.script_sig = dashcore::ScriptBuf::from_bytes(vec![0x51]);
        }
    }
    s.protx = hex::encode(tx.to_bytes());
    s.stage = Stage::FundingSigned;
    check_frozen(&s).unwrap();

    // A copy carrying another scriptSig on one of B's inputs is refused
    // (m-7): B's inputs are only the ones B signed.
    let mut forged = parse(&f.message(0, &id));
    let mut tx = decode_frozen(&forged).unwrap().tx;
    let b_coins = f.locked(1);
    for input in &mut tx.input {
        if b_coins.contains(&input.previous_output) {
            input.script_sig = dashcore::ScriptBuf::from_bytes(vec![0x52]);
        }
    }
    forged.protx = hex::encode(tx.to_bytes());
    match f.import(1, &forged.to_text()).unwrap_err() {
        MasternodesError::SharedFundingMismatch { reason, .. } => {
            assert_eq!(reason, "foreign_input")
        }
        other => panic!("{other:?}"),
    }

    // Nothing went out; the participants' sessions can't be discarded.
    assert!(f.net.sent().is_empty());
    for w in [1, 2] {
        let e = f
            .run(f.mn().discard_shared_session(f.wallets[w], id.clone()))
            .unwrap_err();
        assert_eq!(code(e), "masternodes.shared_stage");
    }
}

/// DEC-678: as shipped since slice 1c, sending is on. With the switch off
/// the capability says so, and every call that produces bytes the network
/// accepts refuses `unsupported{feature: "shared_masternodes"}` before
/// reading its session, writing or charging nothing.
#[test]
fn test_QT_126_sending_is_on_as_shipped_and_the_switch_refuses() {
    let f = fx(3, true);
    let id = three_approved(&f);
    f.both_signed(&id);
    let before: Vec<_> = (0..3).map(|w| f.row(w, &id)).collect();
    let cap = f.run(f.mn().shared_capability(f.wallets[0])).unwrap();
    assert!(cap.can_send);
    assert_eq!(cap.v24, crate::masternodes::Activation::Active);
    assert_eq!(cap.evonode_shares, crate::masternodes::Activation::Inactive);
    assert!(
        !f.run(f.sending_off().shared_capability(f.wallets[0]))
            .unwrap()
            .can_send
    );
    let update = UpdateShareRequest {
        pro_tx_hash: id.clone(),
        share_index: 0,
        reward: RewardChoice::Refund,
    };
    let (w0, w1) = (f.wallets[0], f.wallets[1]);
    for e in [
        f.run(
            f.sending_off()
                .sign_shared_funding(w1, id.clone(), f.grant(1, COIN)),
        )
        .map(drop),
        f.run(
            f.sending_off()
                .send_shared_registration(w0, id.clone(), f.grant(0, 500 * COIN)),
        )
        .map(drop),
        f.run(
            f.sending_off()
                .abandon_shared_session(w0, id.clone(), f.grant(0, COIN)),
        )
        .map(drop),
        f.run(f.sending_off().update_share(w0, update, f.grant(0, COIN)))
            .map(drop),
    ] {
        match e.unwrap_err() {
            MasternodesError::Unsupported { feature, field } => {
                assert_eq!((feature.as_str(), field), ("shared_masternodes", None));
            }
            other => panic!("{other:?}"),
        }
    }
    assert!(f.net.sent().is_empty());
    for (w, row) in before.iter().enumerate() {
        assert_eq!(&f.row(w, &id), row);
    }
}

#[test]
fn test_QT_126_a_dash_qt_participant_signing_with_its_owner_key() {
    // dashd's `shared_sign` is `SignCompact` of the consent digest by the
    // share's owner key (oracle_shared proves the two equal); the second
    // party here is that key, from the vectors, editing the envelope by
    // hand as dash-qt would.
    let vectors: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../../testdata/shared_registration.json"
    ))
    .unwrap();
    let party = &vectors["cases"][0]["parties"][1];
    let wif = party["owner_wif"].as_str().unwrap();
    let secret = *dashcore::PrivateKey::from_wif(wif)
        .unwrap()
        .inner
        .to_bytes();
    let f = fx(1, true);
    f.credit(0, 1, 701 * COIN);
    let inv = start(&f, 0, request(&[("A", 700), ("Q", 300)], FEE)).unwrap();
    let id = inv.session.id.clone();

    let mut q = parse(&inv.message.text);
    q.shares[1].owner_address = party["share"]["ownerAddress"].as_str().unwrap().into();
    q.shares[1].refund_address = party["share"]["refundAddress"].as_str().unwrap().into();
    q.contributions.push(Contribution {
        label: "Q".into(),
        inputs: vec![Input {
            txid: party["funding_coin"]["txid"].as_str().unwrap().into(),
            vout: 1,
            sequence: u32::MAX,
        }],
        change: None,
        change_index: -1,
    });
    dw_protx::shared::session::funding::rebuild_funding_tx(&mut q).unwrap();
    q.revision += 1;
    let s = f.imported(0, &q.to_text()).0;
    assert_eq!(
        s.warnings.len(),
        1,
        "Q's input can't be valued: {:?}",
        s.warnings
    );

    let locked = f.lock(0, &id).unwrap();
    let mut q = parse(&locked.message.text);
    let frozen = decode_frozen(&q).unwrap();
    let sig = dw_protx::payloads::sign_hash_compact(&secret, &frozen.consent_hash).unwrap();
    assert!(add_signature(&mut q, &frozen, 1, &encode_base64(&sig)).unwrap());
    let a = f.imported(0, &q.to_text()).0;
    assert_eq!(a.stage, SharedStage::Combined);
    let combined = parse(&f.message(0, &id));
    check_join_signatures(&combined, &check_frozen(&combined).unwrap()).unwrap();

    // A second, different signature for Q's share is refused.
    let mut forged = parse(&locked.message.text);
    let other = dw_protx::payloads::sign_hash_compact(&[7; 32], &frozen.consent_hash).unwrap();
    forged.sigs.push(dw_protx::shared::session::Signature {
        share_index: 1,
        signature: encode_base64(&other),
    });
    forged.stage = Stage::Signing;
    assert!(f.import(0, &forged.to_text()).is_err());
}

#[test]
fn test_QT_126_restarts_keep_locks_and_never_reselect() {
    let mut f = fx(3, true);
    f.credit(0, 1, 401 * COIN);
    f.credit(1, 2, 300 * COIN + 50_000);
    f.credit(2, 3, 350 * COIN);
    let inv = start(&f, 0, request(&[("A", 400), ("B", 300), ("C", 300)], FEE)).unwrap();
    let id = inv.session.id.clone();
    let a_locks = f.locked(0);
    assert_eq!(a_locks.len(), 1);
    f.restart();
    assert_eq!(f.locked(0), a_locks);
    assert_eq!(f.session_of(0, &id).reserved.len(), 1);

    f.imported(1, &inv.message.text);
    let b = f.join(1, &id);
    let b_locks = f.locked(1);
    f.restart();
    assert_eq!(f.locked(1), b_locks);
    f.imported(0, &b.message.text);
    f.imported(2, &inv.message.text);
    let c = f.join(2, &id);
    f.imported(0, &c.message.text);
    let locked = f.lock(0, &id).unwrap();
    f.restart();
    for w in [1, 2] {
        f.imported(w, &locked.message.text);
        let ap = f.approve(w, &id).unwrap();
        f.imported(0, &ap.message.text);
    }
    f.restart();
    assert_eq!(f.session_of(0, &id).stage, SharedStage::Combined);
    let request = f.message(0, &id);
    f.imported(1, &request);

    // A crash after the `out_at` write, before the return: the row is out,
    // never returned, never deletable, and its signatures are kept.
    *f.seam.crash.lock().unwrap() = Some(CrashPoint::SharedOut);
    assert!(f.sign(1, &id, 301 * COIN).is_err());
    let row = f.row(1, &id);
    assert!(row.out_at.is_some() && row.signed_tx.is_some());
    f.restart();
    let b = f.session_of(1, &id);
    assert_eq!(b.stage, SharedStage::FundingSigned);
    assert_eq!(f.locked(1), b_locks, "nothing re-selected or released");
    let e = f
        .run(f.mn().discard_shared_session(f.wallets[1], id.clone()))
        .unwrap_err();
    assert_eq!(code(e), "masternodes.shared_stage");
    let again = f.sign(1, &id, 301 * COIN).unwrap_err();
    assert_eq!(code(again), "masternodes.shared_stage");
    // The Signed Contribution is still there to copy.
    let signed = parse(&f.message(1, &id));
    let tx = decode_frozen(&signed).unwrap().tx;
    assert!(tx.input.iter().any(|i| !i.script_sig.is_empty()));

    // A spent reservation is a dead session, never re-selected (D17).
    let c_coin = *f.locked(2).iter().next().unwrap();
    f.spend(2, c_coin);
    f.imported(2, &request);
    let e = f.sign(2, &id, 400 * COIN).unwrap_err();
    assert!(
        matches!(e, MasternodesError::SharedStage { ref stage } if stage == "dead"),
        "{e:?}"
    );
    assert!(matches!(
        f.session_of(2, &id).stage,
        SharedStage::Dead { .. }
    ));
}

/// D3 (BL-501): a version-3 entry in the synced list makes v24 active
/// before the follower's tick has noted it, as a short `dwcli` run needs; a
/// version-2 entry or an unsynced list doesn't.
#[test]
fn test_QT_126_a_version_3_entry_in_the_synced_list_is_v24_before_the_note() {
    let f = fx(1, false);
    let (mn, w) = (f.mn(), f.wallets[0]);
    let v24 = || f.run(mn.shared_capability(w)).unwrap().v24;
    let entry = |extended| platform_wallet::masternode::MasternodeListSummary {
        pro_tx_hash: [3; 32],
        service_address: Some("1.2.3.4:19999".parse().unwrap()),
        platform_http_port: None,
        operator_public_key: [3; 48],
        voting_key_id: [3; 20],
        platform_node_id: None,
        is_valid: true,
        is_evonode: false,
        has_extended_net_info: extended,
        service_addresses: vec!["1.2.3.4:19999".parse().unwrap()],
        operator_key_is_legacy: false,
    };
    use crate::masternodes::Activation::{Active, Unknown};
    *f.seam.list.lock().unwrap() = Some(vec![entry(false)]);
    assert_eq!(v24(), Unknown);
    *f.seam.list.lock().unwrap() = None;
    assert_eq!(v24(), Unknown);
    *f.seam.list.lock().unwrap() = Some(vec![entry(false), entry(true)]);
    assert_eq!(v24(), Active);
    let notes = super::super::follow::load_notes(&f.db()).unwrap();
    assert!(!notes.any_shared_seen);
    // Creation reads it the same way: a start gets past the v24 check.
    let e = f
        .run(mn.start_shared(w, request(&[("A", 500), ("B", 500)], FEE)))
        .unwrap_err();
    assert_ne!(code(e), "masternodes.unsupported");
}

#[test]
fn test_QT_126_calls_refuse_in_order() {
    let f = fx(2, false);
    let mn = f.mn();
    let w = f.wallets[0];
    let unknown = WalletId([9; 32]);
    let bad = "NOT-AN-ID".to_string();
    let good = "ab".repeat(32);

    // Arguments first, whatever the wallet.
    for e in [
        f.run(mn.shared_session(unknown, bad.clone())).unwrap_err(),
        f.run(mn.set_shared_fee(unknown, bad.clone(), FEE))
            .unwrap_err(),
        f.run(mn.shared_message(unknown, bad.clone())).unwrap_err(),
        f.run(mn.lock_shared_terms(unknown, bad.clone(), 1, "g".into()))
            .unwrap_err(),
        f.run(mn.unlock_shared_terms(unknown, bad.clone()))
            .unwrap_err(),
        f.run(mn.approve_shared(unknown, bad.clone(), String::new(), "g".into()))
            .unwrap_err(),
        f.run(mn.approve_shared(unknown, good.clone(), "zz".into(), "g".into()))
            .unwrap_err(),
        f.run(mn.sign_shared_funding(unknown, bad.clone(), "g".into()))
            .unwrap_err(),
        f.run(mn.discard_shared_session(unknown, bad.clone()))
            .unwrap_err(),
        f.run(mn.import_shared_message(unknown, "{}".into(), Some(bad.clone())))
            .unwrap_err(),
        f.run(mn.start_shared(unknown, request(&[("A", 1000)], 0)))
            .unwrap_err(),
    ] {
        assert_eq!(code(e), "invalid_argument");
    }
    // Then the wallet, never quoting its id.
    let e = f.run(mn.shared_session(unknown, good.clone())).unwrap_err();
    assert_eq!(e.code(), "wallet_not_found");
    assert!(!e.to_string().contains(&unknown.to_string()));
    // Then v24, for creation and signing alike.
    for e in [
        f.run(mn.start_shared(w, request(&[("A", 500), ("B", 500)], FEE)))
            .unwrap_err(),
        f.run(mn.join_shared(
            w,
            good.clone(),
            crate::masternodes::JoinSharedRequest {
                share_index: None,
                reward: RewardChoice::Refund,
            },
        ))
        .unwrap_err(),
        f.run(mn.lock_shared_terms(w, good.clone(), 1, "g".into()))
            .unwrap_err(),
        f.run(mn.approve_shared(w, good.clone(), "0".repeat(64), "g".into()))
            .unwrap_err(),
        f.run(mn.sign_shared_funding(w, good.clone(), "g".into()))
            .unwrap_err(),
    ] {
        assert_eq!(code(e), "masternodes.unsupported");
    }
    assert_eq!(
        f.run(mn.shared_capability(w)).unwrap().v24,
        crate::masternodes::Activation::Unknown
    );
    f.db()
        .set_setting_durable(GLOBAL_SCOPE, "masternodes.any_shared_seen", Some("1"))
        .unwrap();
    // An IPv6 coordinator service is unsupported (D5), after the wallet.
    let mut v6 = request(&[("A", 500), ("B", 500)], FEE);
    v6.terms.service = "[2001:db8::1]:19999".into();
    match f.run(mn.start_shared(w, v6)).unwrap_err() {
        MasternodesError::Unsupported { field, .. } => {
            assert_eq!(field.as_deref(), Some("service"))
        }
        other => panic!("{other:?}"),
    }
    // Then the list.
    *f.seam.list.lock().unwrap() = None;
    let e = f
        .run(mn.start_shared(w, request(&[("A", 500), ("B", 500)], FEE)))
        .unwrap_err();
    assert_eq!(code(e), "masternodes.list_unavailable");
    *f.seam.list.lock().unwrap() = Some(Vec::new());
    // Then the session.
    for e in [
        f.run(mn.shared_session(w, good.clone())).unwrap_err(),
        f.run(mn.lock_shared_terms(w, good.clone(), 1, "g".into()))
            .unwrap_err(),
        f.run(mn.discard_shared_session(w, good.clone()))
            .unwrap_err(),
    ] {
        assert_eq!(code(e), "masternodes.shared_session_not_found");
    }
    // Then the message: labels (D28) before Core's rules.
    let e = f
        .run(mn.start_shared(w, request(&[("A", 500), (" A ", 500)], FEE)))
        .unwrap_err();
    assert_message(e, "labels");
    // Then Core's rules, with Core's reasons.
    let e = f
        .run(mn.start_shared(w, request(&[("A", 500), ("B", 400)], FEE)))
        .unwrap_err();
    assert!(
        matches!(e, MasternodesError::ProtxRefused { ref reason, .. } if reason == "bad-protx-shares-amount-sum"),
        "{e:?}"
    );
    let mut reward = request(&[("A", 500), ("B", 500)], FEE);
    reward.terms.operator_reward = 10_001;
    let e = f.run(mn.start_shared(w, reward)).unwrap_err();
    assert!(
        matches!(e, MasternodesError::ProtxRefused { ref reason, .. } if reason == "bad-protx-operator-reward"),
        "{e:?}"
    );
    // No coins: the send's code, last.
    let e = f
        .run(mn.start_shared(w, request(&[("A", 500), ("B", 500)], FEE)))
        .unwrap_err();
    assert_eq!(send_code(&e), "send.amount_exceeds_balance");
    assert!(f.locked(0).is_empty());
}

#[test]
fn test_QT_126_messages_are_refused_without_echo() {
    let f = fx(1, true);
    let w = f.wallets[0];
    let mn = f.mn();
    let secret = "cUfkacao5atR827gWUCARinpJJmFqPyL2VECySZxEzsEhYcP4qkd";
    for (text, reason) in [
        (secret.to_string(), "not_shared"),
        (format!("{{\"type\":\"{secret}\"}}"), "not_shared"),
        ("[]".to_string(), "parse"),
    ] {
        let e = f.run(mn.import_shared_message(w, text, None)).unwrap_err();
        assert!(!e.to_string().contains(secret));
        assert_message(e, reason);
    }
    // A bare array is for a dissolve-together session of the wallet (2c).
    let e = f
        .run(mn.import_shared_message(w, "[]".into(), Some("ab".repeat(32))))
        .unwrap_err();
    assert_eq!(code(e), "masternodes.shared_session_not_found");
    // A frozen copy without a session of ours: nothing to check it against.
    let g = fx(2, true);
    let id = {
        g.credit(0, 1, 501 * COIN);
        let inv = start(&g, 0, request(&[("A", 500), ("B", 500)], FEE)).unwrap();
        let mut q = parse(&inv.message.text);
        q.shares[1].owner_address = "yNacHvuusYb8xz94o2YvCh332yVzpuoSMw".into();
        q.shares[1].refund_address = "ydwX3cfcvo1xezp1QeZ9Bvj8sgqVeAvWe5".into();
        q.contributions.push(Contribution {
            label: "B".into(),
            inputs: vec![Input {
                txid: "11".repeat(32),
                vout: 0,
                sequence: u32::MAX,
            }],
            change: None,
            change_index: -1,
        });
        dw_protx::shared::session::funding::rebuild_funding_tx(&mut q).unwrap();
        q.revision += 1;
        g.imported(0, &q.to_text());
        g.lock(0, &inv.session.id).unwrap();
        inv.session.id
    };
    let e = g.import(1, &g.message(0, &id)).unwrap_err();
    assert_message(e, "not_participant");
}

/// A second `terms` read first while the code covers the sender's: the
/// altered Invitation would show the sender's code over other terms.
#[test]
fn test_QT_126_an_invitation_with_a_key_twice_is_refused_and_stores_nothing() {
    let f = fx(2, true);
    f.credit(0, 1, 501 * COIN);
    let inv = start(&f, 0, request(&[("A", 500), ("B", 500)], FEE)).unwrap();
    let id = inv.session.id.clone();
    let Json::Obj(mut entries) = Json::read(inv.message.text.as_bytes()).unwrap() else {
        panic!("an object")
    };
    let at = entries.iter().position(|(k, _)| k == b"terms").unwrap();
    let sent = entries[at].1.clone();
    entries[at]
        .1
        .push_kv("operatorReward", Json::int(9_999))
        .unwrap();
    entries.push((b"terms".to_vec(), sent));
    let altered = Json::Obj(entries);
    assert_eq!(fingerprint(&altered), inv.session.message_code);
    let text = String::from_utf8(altered.write(2)).unwrap();

    assert_message(f.import(1, &text).unwrap_err(), "parse");
    assert!(
        f.db()
            .shared_session(&f.wallets[1].to_string(), &id)
            .unwrap()
            .is_none()
    );
    assert!(f.locked(1).is_empty());
}

/// A join takes `revision` + 1; at `i32::MAX` there is none, so it refuses
/// before a key is issued or a coin reserved, and the Invitation stays.
#[test]
fn test_QT_126_a_join_at_the_last_revision_refuses_and_reserves_nothing() {
    let f = fx(2, true);
    f.credit(0, 1, 501 * COIN);
    f.credit(1, 2, 501 * COIN);
    let inv = start(&f, 0, request(&[("A", 500), ("B", 500)], FEE)).unwrap();
    let id = inv.session.id.clone();
    let mut last = parse(&inv.message.text);
    last.revision = i32::MAX;
    f.imported(1, &last.to_text());
    let w = f.wallets[1].to_string();
    let book = || {
        f.db()
            .address_book(&w, Some(dw_appdb::BookPurpose::Receive))
            .unwrap()
    };
    let (before, issued) = (f.locked(1), book());

    let e = f
        .run(f.mn().join_shared(
            f.wallets[1],
            id.clone(),
            crate::masternodes::JoinSharedRequest {
                share_index: Some(1),
                reward: RewardChoice::Refund,
            },
        ))
        .unwrap_err();
    assert_message(e, "parse");
    let s = f.session_of(1, &id);
    assert_eq!(
        (s.stage, s.revision, s.next),
        (SharedStage::Invited, i32::MAX as u32, SharedNext::Join)
    );
    assert_eq!(f.locked(1), before);
    assert_eq!(book(), issued, "no refund address is issued");
}

/// At `i32::MAX`, `set_shared_fee`, `unlock_shared_terms` (`unfreeze`), and
/// absorbing a draft reply all refuse without reserving, saving, or mutating
/// the stored session.
#[test]
fn test_QT_126_revision_ceiling_refuses_fee_unlock_and_reply_absorb() {
    // set_shared_fee on a coordinator draft at i32::MAX.
    let f = fx(2, true);
    f.credit(0, 1, 501 * COIN);
    f.credit(0, 2, 501 * COIN);
    let inv = start(&f, 0, request(&[("A", 500), ("B", 500)], FEE)).unwrap();
    let id = inv.session.id.clone();
    f.rewrite(0, &id, |u| {
        let mut env = parse(&u.envelope);
        env.revision = i32::MAX;
        u.envelope = env.to_text();
    });
    let before_locks = f.locked(0);
    let before_row = f.row(0, &id);
    let e = f
        .run(f.mn().set_shared_fee(f.wallets[0], id.clone(), 2 * FEE))
        .unwrap_err();
    assert_message(e, "parse");
    assert_eq!(f.locked(0), before_locks);
    assert_eq!(f.row(0, &id).envelope, before_row.envelope);
    assert_eq!(f.session_of(0, &id).fee, Some(FEE));
    assert_eq!(f.session_of(0, &id).revision, i32::MAX as u32);

    // Coordinator draft absorb at i32::MAX refuses with conflict and leaves
    // nothing changed or reserved.
    f.credit(1, 3, 501 * COIN);
    f.imported(1, &inv.message.text);
    let reply = f.join(1, &id);
    let e = f.import(0, &reply.message.text).unwrap_err();
    assert_message(e, "conflict");
    assert_eq!(f.locked(0), before_locks);
    assert_eq!(f.row(0, &id).envelope, before_row.envelope);
    assert_eq!(f.session_of(0, &id).revision, i32::MAX as u32);

    // Unlock (`unfreeze`) of locked terms at i32::MAX refuses without change.
    let g = fx(2, true);
    g.credit(0, 1, 501 * COIN);
    g.credit(1, 2, 501 * COIN);
    let ginv = start(&g, 0, request(&[("A", 500), ("B", 500)], FEE)).unwrap();
    let gid = ginv.session.id.clone();
    g.imported(1, &ginv.message.text);
    let gb = g.join(1, &gid);
    g.imported(0, &gb.message.text);
    g.lock(0, &gid).unwrap();
    g.rewrite(0, &gid, |u| {
        let mut env = parse(&u.envelope);
        env.revision = i32::MAX;
        u.envelope = env.to_text();
    });
    let before_locked_row = g.row(0, &gid);
    let before_g_locks = g.locked(0);
    let e = g
        .run(g.mn().unlock_shared_terms(g.wallets[0], gid.clone()))
        .unwrap_err();
    assert_message(e, "parse");
    assert_eq!(g.locked(0), before_g_locks);
    assert_eq!(g.row(0, &gid).envelope, before_locked_row.envelope);
    let s = g.session_of(0, &gid);
    assert_eq!(
        (s.stage, s.revision),
        (SharedStage::Signing, i32::MAX as u32)
    );
}

#[test]
fn test_QT_126_import_table_cells() {
    let f = fx(3, true);
    f.credit(0, 1, 401 * COIN);
    f.credit(1, 2, 300 * COIN + 50_000);
    f.credit(2, 3, 350 * COIN);
    let inv = start(&f, 0, request(&[("A", 400), ("B", 300), ("C", 300)], FEE)).unwrap();
    let id = inv.session.id.clone();
    f.imported(1, &inv.message.text);
    f.imported(2, &inv.message.text);
    let b = f.join(1, &id);
    let c = f.join(2, &id);

    // set_shared_fee: `replied` once another contribution is in (D33); a
    // reply to an Invitation from before a fee change is `older`.
    let g = fx(2, true);
    g.credit(0, 1, 501 * COIN);
    g.credit(1, 2, 501 * COIN);
    let ginv = start(&g, 0, request(&[("A", 500), ("B", 500)], FEE)).unwrap();
    g.imported(1, &ginv.message.text);
    let gb = g.join(1, &ginv.session.id);
    let refeed = g
        .run(
            g.mn()
                .set_shared_fee(g.wallets[0], ginv.session.id.clone(), 2 * FEE),
        )
        .unwrap();
    assert_eq!(refeed.session.revision, 2);
    assert_eq!(refeed.session.fee, Some(2 * FEE));
    assert_message(g.import(0, &gb.message.text).unwrap_err(), "older");
    // B's joined copy and the new Invitation share a revision: B joins
    // again from the current Invitation (D33).
    assert_message(g.import(1, &refeed.message.text).unwrap_err(), "conflict");
    g.run(
        g.mn()
            .discard_shared_session(g.wallets[1], ginv.session.id.clone()),
    )
    .unwrap();
    assert!(g.locked(1).is_empty());
    let (again, _) = g.imported(1, &refeed.message.text);
    assert_eq!(again.stage, SharedStage::Invited);
    let rejoined = g.join(1, &ginv.session.id);
    let merged = g.imported(0, &rejoined.message.text).0;
    assert_eq!((merged.revision, merged.next), (3, SharedNext::Lock));

    // Coordinator draft: replies merge; a frozen copy is `older`.
    f.imported(0, &b.message.text);
    f.imported(0, &c.message.text);
    let e = f
        .run(f.mn().set_shared_fee(f.wallets[0], id.clone(), 2 * FEE))
        .unwrap_err();
    assert!(matches!(e, MasternodesError::SharedStage { ref stage } if stage == "replied"));
    // A lower-revision copy is `older` for a participant.
    assert_message(f.import(1, &inv.message.text).unwrap_err(), "older");

    let locked = f.lock(0, &id).unwrap();
    // Coordinator signing: a draft is `older`.
    assert_message(f.import(0, &b.message.text).unwrap_err(), "older");
    f.imported(1, &locked.message.text);
    let approval = f.approve(1, &id).unwrap();
    // Approving twice signs nothing new.
    assert_eq!(
        f.approve(1, &id).unwrap().message.text,
        approval.message.text
    );
    f.imported(0, &approval.message.text);

    // M-1 case 1: the coordinator unlocks; B takes the new draft, back to
    // `joined`, same reservation, its approval dropped.
    let b_locks = f.locked(1);
    let unlocked = f
        .run(f.mn().unlock_shared_terms(f.wallets[0], id.clone()))
        .unwrap();
    assert_eq!(unlocked.session.revision, 4);
    assert_eq!(unlocked.session.stage, SharedStage::Draft);
    let (bs, _) = f.imported(1, &unlocked.message.text);
    assert_eq!((bs.stage, bs.revision), (SharedStage::Draft, 4));
    assert!(
        bs.approved_terms.is_some(),
        "the last approval stays the diff base"
    );
    assert_eq!(f.locked(1), b_locks);
    assert_eq!(parse(&f.message(1, &id)).sigs.len(), 0);

    // M-1 case 2: re-locked; B must approve again.
    let relocked = f.lock(0, &id).unwrap();
    let (bs, _) = f.imported(1, &relocked.message.text);
    assert_eq!(
        (bs.stage, bs.next),
        (SharedStage::Signing, SharedNext::Approve)
    );

    // A copy whose own row changed is refused (M-1, mutant 24).
    let mut tampered = parse(&relocked.message.text);
    tampered.revision += 1;
    tampered.shares[1].refund_address = "ydwX3cfcvo1xezp1QeZ9Bvj8sgqVeAvWe5".into();
    // (from_json re-checks the frozen payload, so the change can't ride
    // a valid copy: it fails as a malformed or changed message.)
    assert!(f.import(1, &tampered.to_text()).is_err());

    // Coordinator past draft: a higher revision is `conflict`.
    let mut higher = parse(&relocked.message.text);
    higher.revision += 1;
    assert_message(f.import(0, &higher.to_text()).unwrap_err(), "conflict");

    // A message of another network is refused as such.
    let other = relocked.message.text.replace("\"regtest\"", "\"test\"");
    assert_message(f.import(1, &other).unwrap_err(), "network");
}

#[test]
fn test_QT_126_in_flight_mark_is_per_session() {
    let f = fx(1, true);
    f.credit(0, 1, 501 * COIN);
    let inv = start(&f, 0, request(&[("A", 500), ("B", 500)], FEE)).unwrap();
    let id = inv.session.id.clone();
    let held = f.session.claim_shared_session(f.wallets[0], &id).unwrap();
    let e = f
        .run(f.mn().set_shared_fee(f.wallets[0], id.clone(), 2 * FEE))
        .unwrap_err();
    assert_eq!(code(e), "masternodes.in_flight");
    drop(held);
    f.run(f.mn().set_shared_fee(f.wallets[0], id.clone(), 2 * FEE))
        .unwrap();
    // Discard unlocks and deletes.
    f.run(f.mn().discard_shared_session(f.wallets[0], id.clone()))
        .unwrap();
    assert!(f.locked(0).is_empty());
    assert!(
        f.run(f.mn().shared_sessions(f.wallets[0]))
            .unwrap()
            .is_empty()
    );
}

/// A confirmed registration of A's: the participants' inputs signed, the
/// coordinator's stood in (1b signs them), confirmed at `height`.
fn confirmed(f: &Fx, height: u32) -> (String, Txid) {
    confirmed_with(f, height, COIN)
}

/// [`confirmed`] with the terms' early penalty `early_penalty`.
fn confirmed_with(f: &Fx, height: u32, early_penalty: u64) -> (String, Txid) {
    confirmed_with_reward(f, height, early_penalty, RewardChoice::Refund, 1)
}

fn confirmed_with_reward(
    f: &Fx,
    height: u32,
    early_penalty: u64,
    reward: RewardChoice,
    seed: u8,
) -> (String, Txid) {
    let id = three_approved_with_reward(f, early_penalty, reward, seed);
    let request = f.message(0, &id);
    for w in [1, 2] {
        f.imported(w, &request);
        let signed = f.sign(w, &id, 301 * COIN).unwrap();
        f.imported(0, &signed.message.text);
    }
    let mut s = parse(&f.message(0, &id));
    let mut tx = decode_frozen(&s).unwrap().tx;
    for input in &mut tx.input {
        if input.script_sig.is_empty() {
            input.script_sig = dashcore::ScriptBuf::from_bytes(vec![0x51]);
        }
    }
    s.protx = hex::encode(tx.to_bytes());
    s.stage = Stage::FundingSigned;
    let row = f.row(0, &id);
    f.db()
        .update_shared_session_durable(
            &f.wallets[0].to_string(),
            &id,
            &dw_appdb::SharedSessionUpdate {
                envelope: s.to_text(),
                my_shares: row.my_shares,
                contribution: row.contribution,
                approved_terms: row.approved_terms,
                signed_tx: None,
                txid: None,
                last_error: None,
                updated_at: row.updated_at,
            },
        )
        .unwrap();
    // The session stages find the registration by its txid, so the history
    // holds its inputs and outputs under the ProTx hash, without its
    // payload; a test the payload matters to (the vault's dissolution
    // signer reads the share table from it, D29) puts the typed
    // registration in instead (`dissolve::listed`).
    let txid = tx.txid();
    let mined = Transaction {
        version: 3,
        lock_time: 0,
        input: tx.input.clone(),
        output: tx.output.clone(),
        special_transaction_payload: None,
    };
    f.seam
        .shared_mined
        .lock()
        .unwrap()
        .push((txid, mined, height));
    (id, txid)
}

#[test]
fn test_QT_127_update_share_preview_and_d30() {
    let f = fx(3, true);
    let (id, txid) = confirmed(&f, 50);
    let a = f.session_of(0, &id);
    assert_eq!(a.stage, SharedStage::Confirmed { height: 50 });
    assert_eq!(a.pro_tx_hash.as_deref(), Some(txid.to_string().as_str()));
    // A participant holds only its own signed copy, whose txid isn't the
    // ProTx hash: the registration is found in its history all the same.
    for w in [1, 2] {
        let p = f.session_of(w, &id);
        assert_eq!(p.stage, SharedStage::Confirmed { height: 50 }, "wallet {w}");
        assert_eq!(p.pro_tx_hash.as_deref(), Some(txid.to_string().as_str()));
        assert_ne!(p.txid.as_deref(), Some(txid.to_string().as_str()));
    }
    // The follower releases a settled session's locks.
    f.run(f.session.protx_follow_pass()).unwrap();
    assert!(f.locked(0).is_empty());

    let preview = |share: u16, reward: RewardChoice| {
        f.run(f.mn().preview_update_share(
            f.wallets[0],
            UpdateShareRequest {
                pro_tx_hash: txid.to_string(),
                share_index: share,
                reward,
            },
        ))
    };
    // The masternode in the synced list (m-16).
    let entry = platform_wallet::masternode::MasternodeListSummary {
        pro_tx_hash: txid.to_byte_array(),
        service_address: Some("1.2.3.4:19999".parse().unwrap()),
        platform_http_port: None,
        operator_public_key: [1; 48],
        voting_key_id: [1; 20],
        platform_node_id: None,
        is_valid: true,
        is_evonode: false,
        has_extended_net_info: true,
        service_addresses: vec!["1.2.3.4:19999".parse().unwrap()],
        operator_key_is_legacy: false,
    };
    *f.seam.list.lock().unwrap() = Some(vec![entry]);
    f.credit(0, 9, COIN);
    let p = preview(0, RewardChoice::Refund).unwrap();
    assert!(p.reward_is_refund && p.fee > 0 && p.total_debit == p.fee);
    assert_eq!(p.reward_address, a.rows[0].refund_address);
    let p = preview(0, RewardChoice::NewAddress).unwrap();
    assert_eq!((p.reward_address, p.reward_is_refund), (None, false));
    assert_eq!(
        code(preview(1, RewardChoice::Refund).unwrap_err()),
        "masternodes.share_not_mine"
    );
    *f.seam.list_height.lock().unwrap() = 50;
    assert_eq!(
        code(preview(0, RewardChoice::Refund).unwrap_err()),
        "masternodes.shared_too_early"
    );
    *f.seam.list_height.lock().unwrap() = 100;
    let listed = f.seam.list.lock().unwrap().replace(Vec::new());
    assert_eq!(
        code(preview(0, RewardChoice::Refund).unwrap_err()),
        "masternodes.shared_too_early"
    );
    *f.seam.list.lock().unwrap() = listed;
    let e = f
        .run(f.mn().preview_update_share(
            f.wallets[0],
            UpdateShareRequest {
                pro_tx_hash: "cd".repeat(32),
                share_index: 0,
                reward: RewardChoice::Refund,
            },
        ))
        .unwrap_err();
    assert_eq!(code(e), "masternodes.shared_registration_unknown");

    // D30: MG-04's registrar calls refuse the shared masternode.
    let e = f
        .run(f.mn().preview_update_registrar(
            f.wallets[0],
            UpdateRegistrarRequest {
                pro_tx_hash: txid.to_string(),
                operator: crate::masternodes::KeepOr::Keep,
                voting: crate::masternodes::KeepOr::Keep,
                payout: crate::masternodes::PayoutChoice::NewAddress,
            },
        ))
        .unwrap_err();
    assert!(
        matches!(e, MasternodesError::ProtxRefused { ref reason, .. } if reason == "bad-protx-shared-mn"),
        "{e:?}"
    );
}

#[test]
fn test_QT_126_locked_terms_never_carry_our_approval() {
    let f = fx(2, true);
    f.credit(0, 1, 501 * COIN);
    f.credit(1, 2, 501 * COIN);
    let inv = start(&f, 0, request(&[("A", 500), ("B", 500)], FEE)).unwrap();
    let id = inv.session.id.clone();
    f.imported(1, &inv.message.text);
    let b = f.join(1, &id);
    f.imported(0, &b.message.text);
    let locked = f.lock(0, &id).unwrap();

    // A junk approval for B's share rides the Locked Terms: dropped, and
    // only `approve_shared` signs B's consent.
    let mut junk = parse(&locked.message.text);
    junk.sigs.push(dw_protx::shared::session::Signature {
        share_index: 1,
        signature: encode_base64(&[7; 65]),
    });
    junk.stage = Stage::Signing;
    let (s, _) = f.imported(1, &junk.to_text());
    assert_eq!(
        (s.stage, s.next),
        (SharedStage::Signing, SharedNext::Approve)
    );
    let held = parse(&f.message(1, &id));
    assert!(held.signature_for(1).is_none());
    assert!(
        held.signature_for(0).is_some(),
        "the coordinator's verifies"
    );
    let approval = f.approve(1, &id).unwrap();

    // M-1 case 1, then B's own old Approval pasted back: its signature
    // isn't carried over either.
    let unlocked = f
        .run(f.mn().unlock_shared_terms(f.wallets[0], id.clone()))
        .unwrap();
    assert_eq!(
        f.imported(1, &unlocked.message.text).0.stage,
        SharedStage::Draft
    );
    let (s, _) = f.imported(1, &approval.message.text);
    assert_eq!(
        (s.stage, s.next),
        (SharedStage::Signing, SharedNext::Approve)
    );
    assert!(parse(&f.message(1, &id)).signature_for(1).is_none());
}

/// A two-party session, B's reply absorbed: A has 500 + fee, B 501 (so B's
/// contribution carries change). Returns the session id.
fn two_joined(f: &Fx) -> String {
    f.credit(0, 1, 501 * COIN);
    f.credit(1, 2, 501 * COIN);
    let inv = start(f, 0, request(&[("A", 500), ("B", 500)], FEE)).unwrap();
    let id = inv.session.id.clone();
    f.imported(1, &inv.message.text);
    let b = f.join(1, &id);
    f.imported(0, &b.message.text);
    id
}

fn assert_funding(e: MasternodesError, want: &str) {
    match e {
        MasternodesError::SharedFundingMismatch { reason, .. } => assert_eq!(reason, want),
        other => panic!("expected shared_funding_mismatch{{{want}}}, got {other:?}"),
    }
}

fn assert_stage(e: MasternodesError, want: &str) {
    match e {
        MasternodesError::SharedStage { stage } => assert_eq!(stage, want),
        other => panic!("expected shared_stage{{{want}}}, got {other:?}"),
    }
}

/// H-1, D15 (mutant 8): a newer draft never replaces a session past
/// `signing`. A coordinator that locked refuses it `older`, one at
/// `combined` `conflict`; a participant at `combined`, and after its
/// `out_at`, `conflict`.
#[test]
fn test_QT_126_a_newer_draft_never_replaces_a_session_past_signing() {
    let g = fx(2, true);
    let gid = two_joined(&g);
    let locked = g.lock(0, &gid).unwrap();
    let mut draft = parse(&locked.message.text);
    super::build::unfreeze(&mut draft).unwrap();
    assert_message(g.import(0, &draft.to_text()).unwrap_err(), "older");

    let f = fx(3, true);
    let id = three_approved(&f);
    let request = f.message(0, &id);
    // The same session as an unlock would leave it, one revision higher.
    let mut draft = parse(&request);
    super::build::unfreeze(&mut draft).unwrap();
    let draft = draft.to_text();
    assert_message(f.import(0, &draft).unwrap_err(), "conflict");
    f.imported(1, &request);
    assert_message(f.import(1, &draft).unwrap_err(), "conflict");
    f.sign(1, &id, 301 * COIN).unwrap();
    assert_message(f.import(1, &draft).unwrap_err(), "conflict");
    assert_eq!(f.session_of(1, &id).stage, SharedStage::FundingSigned);
    assert_eq!(f.session_of(0, &id).stage, SharedStage::Combined);
}

/// M-1 (mutants 24 and 26): a participant that approved takes a newer copy
/// only with its own row and contribution unchanged. A re-locked copy,
/// validly frozen, with its refund moved is `row_changed`; a newer draft
/// with its change moved (its coins re-chosen for it) is
/// `contribution_changed`. Nothing of its session moves.
#[test]
fn test_QT_126_newer_copies_changing_our_side_are_refused() {
    let f = fx(2, true);
    let id = two_joined(&f);
    let locked = f.lock(0, &id).unwrap();
    f.imported(1, &locked.message.text);
    f.approve(1, &id).unwrap();
    let held = f.message(1, &id);
    let elsewhere = "ydwX3cfcvo1xezp1QeZ9Bvj8sgqVeAvWe5";

    // As unlock and lock make it, with B's refund moved: a new digest.
    let mut relocked = parse(&locked.message.text);
    super::build::unfreeze(&mut relocked).unwrap();
    relocked.shares[1].refund_address = elsewhere.into();
    super::build::freeze(&mut relocked).unwrap();
    assert_funding(f.import(1, &relocked.to_text()).unwrap_err(), "row_changed");

    let mut draft = parse(&locked.message.text);
    super::build::unfreeze(&mut draft).unwrap();
    draft.contributions[1]
        .change
        .as_mut()
        .expect("B's change")
        .address = elsewhere.into();
    dw_protx::shared::session::funding::rebuild_funding_tx(&mut draft).unwrap();
    assert_funding(
        f.import(1, &draft.to_text()).unwrap_err(),
        "contribution_changed",
    );
    assert_eq!(f.message(1, &id), held);
}

/// M-1 case 2 (mutant 25): after an unlock and re-lock, `approve_shared`
/// signs again: the earlier approval recorded as the diff base doesn't
/// count as one, and the Approval carries a signature over the frozen
/// registration it returns.
#[test]
fn test_QT_126_a_relocked_copy_is_signed_by_a_fresh_approval() {
    use dw_protx::shared::session::funding::verify_consent_signature;

    // Three parties, so B's approval alone doesn't let A combine.
    let f = fx(3, true);
    f.credit(0, 1, 401 * COIN);
    f.credit(1, 2, 300 * COIN + 50_000);
    f.credit(2, 3, 350 * COIN);
    let inv = start(&f, 0, request(&[("A", 400), ("B", 300), ("C", 300)], FEE)).unwrap();
    let id = inv.session.id.clone();
    for w in [1, 2] {
        f.imported(w, &inv.message.text);
        let details = f.join(w, &id);
        f.imported(0, &details.message.text);
    }
    let locked = f.lock(0, &id).unwrap();
    f.imported(1, &locked.message.text);
    let first = f.approve(1, &id).unwrap();
    f.imported(0, &first.message.text);
    let unlocked = f
        .run(f.mn().unlock_shared_terms(f.wallets[0], id.clone()))
        .unwrap();
    f.imported(1, &unlocked.message.text);
    let relocked = f.lock(0, &id).unwrap();
    let (s, _) = f.imported(1, &relocked.message.text);
    assert_eq!(
        (s.stage, s.next),
        (SharedStage::Signing, SharedNext::Approve)
    );
    assert!(
        s.approved_terms.is_some(),
        "the old approval stays the diff base"
    );
    assert!(parse(&f.message(1, &id)).signature_for(1).is_none());

    let again = parse(&f.approve(1, &id).unwrap().message.text);
    let frozen = decode_frozen(&again).unwrap();
    let sig = again.signature_for(1).expect("B's fresh approval");
    assert!(verify_consent_signature(&frozen, 1, &sig.signature));
}

/// D33 (mutant 32): `set_shared_fee` only on a `draft`. A draft whose
/// reserved coin was spent is `dead`: the fee isn't changed and no other
/// coin is selected for it.
#[test]
fn test_QT_126_set_shared_fee_refuses_a_dead_draft() {
    let f = fx(1, true);
    f.credit(0, 1, 501 * COIN);
    f.credit(0, 2, 501 * COIN);
    let inv = start(&f, 0, request(&[("A", 500), ("B", 500)], FEE)).unwrap();
    let id = inv.session.id.clone();
    let reserved = f.locked(0);
    assert_eq!(reserved.len(), 1);
    f.spend(0, *reserved.iter().next().unwrap());
    let e = f
        .run(f.mn().set_shared_fee(f.wallets[0], id.clone(), 2 * FEE))
        .unwrap_err();
    assert_stage(e, "dead");
    assert_eq!(f.locked(0), reserved);
    assert_eq!(f.session_of(0, &id).fee, Some(FEE));
}

/// D17 (mutant 6): a reservation whose lock was released (coin control
/// unlocks it, so another send may select the coin) is `dead` for signing:
/// `approve_shared` refuses and adds no signature.
#[test]
fn test_QT_126_a_released_reservation_signs_nothing() {
    let f = fx(2, true);
    let id = two_joined(&f);
    let locked = f.lock(0, &id).unwrap();
    f.imported(1, &locked.message.text);
    let coin = *f.locked(1).iter().next().unwrap();
    assert!(
        f.db()
            .unlock(
                &f.wallets[1].to_string(),
                &coin.txid.to_string(),
                coin.vout,
                1
            )
            .unwrap()
    );
    assert_stage(f.approve(1, &id).unwrap_err(), "dead");
    assert!(parse(&f.message(1, &id)).signature_for(1).is_none());
}

/// `signedOnlyOwnInputs` (mutant 14): a combined copy that already carries
/// a scriptSig on one of this wallet's inputs is never signed over. If the
/// import takes it, `sign_shared_funding` refuses `not_own_inputs` before
/// anything is saved or charged; nothing is out.
#[test]
fn test_QT_126_funding_never_signs_over_a_scriptsig_on_our_input() {
    let f = fx(3, true);
    let id = three_approved(&f);
    let mut forged = parse(&f.message(0, &id));
    let mut tx = decode_frozen(&forged).unwrap().tx;
    let b_coins = f.locked(1);
    for input in &mut tx.input {
        if b_coins.contains(&input.previous_output) {
            input.script_sig = dashcore::ScriptBuf::from_bytes(vec![0x51]);
        }
    }
    forged.protx = hex::encode(tx.to_bytes());
    // m-7 at the combine: the copy is refused, and the session stays where
    // it was, so the coordinator's real combined copy can still be taken.
    assert_funding(f.import(1, &forged.to_text()).unwrap_err(), "foreign_input");
    assert_ne!(f.session_of(1, &id).stage, SharedStage::Combined);
    assert!(f.row(1, &id).out_at.is_none());
}

/// fixes-1a M1 (D57): discarding reads the stored row, not the envelope. A
/// session whose envelope no longer parses is deleted and its coins
/// unlocked; one that is out stays, refused at its stage, locks kept.
#[test]
fn test_QT_126_an_unreadable_session_can_be_discarded() {
    let f = fx(2, true);
    let id = two_joined(&f);
    let corrupt = |w: usize| {
        let r = f.row(w, &id);
        let update = dw_appdb::SharedSessionUpdate {
            envelope: "{\"not\": \"an envelope\"".into(),
            my_shares: r.my_shares,
            contribution: r.contribution,
            approved_terms: r.approved_terms,
            signed_tx: None,
            txid: None,
            last_error: None,
            updated_at: r.updated_at,
        };
        assert!(
            f.db()
                .update_shared_session_durable(&f.wallets[w].to_string(), &id, &update)
                .unwrap()
        );
    };
    let discard = |w: usize| f.run(f.mn().discard_shared_session(f.wallets[w], id.clone()));

    assert!(!f.locked(0).is_empty());
    corrupt(0);
    assert!(
        f.run(f.mn().shared_session(f.wallets[0], id.clone()))
            .is_err(),
        "the envelope doesn't parse"
    );
    discard(0).unwrap();
    assert!(
        f.db()
            .shared_session(&f.wallets[0].to_string(), &id)
            .unwrap()
            .is_none()
    );
    assert!(f.locked(0).is_empty(), "its coins are unlocked");

    let held = f.locked(1);
    assert!(!held.is_empty());
    assert!(
        f.db()
            .mark_shared_session_out_durable(&f.wallets[1].to_string(), &id, &[7], "tx", 1)
            .unwrap()
    );
    corrupt(1);
    assert_stage(discard(1).unwrap_err(), "funding_signed");
    assert!(f.row(1, &id).out_at.is_some(), "an out row stays");
    assert_eq!(f.locked(1), held);
}

/// fixes-1a M2 (D56): consent binds to the copy the caller reviewed. A
/// lock on the revision before a reply absorbed since, and an approval of
/// the consent hash before a re-locked copy imported since, are
/// `shared_message{conflict}` and sign nothing; the current values sign.
#[test]
fn test_QT_126_consent_binds_to_the_reviewed_copy() {
    let f = fx(3, true);
    f.credit(0, 1, 401 * COIN);
    f.credit(1, 2, 300 * COIN + 50_000);
    f.credit(2, 3, 350 * COIN);
    let inv = start(&f, 0, request(&[("A", 400), ("B", 300), ("C", 300)], FEE)).unwrap();
    let id = inv.session.id.clone();
    assert_eq!(inv.session.consent_hash, None, "a draft has none");
    for w in [1, 2] {
        f.imported(w, &inv.message.text);
    }
    let (b, c) = (f.join(1, &id), f.join(2, &id));
    f.imported(0, &b.message.text);
    let reviewed = f.session_of(0, &id).revision;
    // D56 comes before the incomplete table (r2 nit 1).
    assert_message(f.lock_at(0, &id, reviewed - 1).unwrap_err(), "conflict");
    assert_stage(f.lock_at(0, &id, reviewed).unwrap_err(), "incomplete");
    f.imported(0, &c.message.text);
    assert_eq!(f.session_of(0, &id).revision, reviewed + 1);
    assert_message(f.lock_at(0, &id, reviewed).unwrap_err(), "conflict");
    assert_eq!(f.session_of(0, &id).stage, SharedStage::Draft);
    let locked = f.lock_at(0, &id, reviewed + 1).unwrap();
    assert_eq!(
        locked.session.consent_hash.as_deref(),
        Some(parse(&locked.message.text).consent_hash.as_str())
    );

    let (s, _) = f.imported(1, &locked.message.text);
    let seen = s
        .consent_hash
        .expect("locked terms carry their consent hash");
    // M-1 case 2: a re-locked copy with other terms, imported concurrently.
    let mut relocked = parse(&locked.message.text);
    super::build::unfreeze(&mut relocked).unwrap();
    relocked.terms.early_penalty += 1;
    super::build::freeze(&mut relocked).unwrap();
    let (s, _) = f.imported(1, &relocked.to_text());
    assert_eq!(
        (s.stage, s.next),
        (SharedStage::Signing, SharedNext::Approve)
    );
    assert_ne!(s.consent_hash.as_deref(), Some(seen.as_str()));
    assert_message(f.approve_with(1, &id, &seen).unwrap_err(), "conflict");
    assert!(
        parse(&f.message(1, &id)).signature_for(1).is_none(),
        "nothing signed"
    );
    // The hash is the record's, read ignoring case; not 64 hex is an
    // argument error before any session check (r2 nit 2).
    let current = s.consent_hash.clone().unwrap();
    assert_eq!(
        code(f.approve_with(1, &id, "zz").unwrap_err()),
        "invalid_argument"
    );
    let approval = parse(
        &f.approve_with(1, &id, &current.to_uppercase())
            .unwrap()
            .message
            .text,
    );
    assert!(approval.signature_for(1).is_some());
    assert_eq!(Some(approval.consent_hash), s.consent_hash);
    // Already approved: a stale hash is still `conflict`, not the Approval.
    assert_message(f.approve_with(1, &id, &seen).unwrap_err(), "conflict");
}

/// Review r2 m1: a row a call changed after the pass listed it isn't judged
/// by the older chain snapshot. A re-reservation onto a coin newer than the
/// snapshot would read as spent, and its live draft would lose its locks.
#[test]
fn test_QT_126_the_follow_pass_never_judges_a_row_newer_than_its_chain() {
    let f = fx(1, true);
    f.credit(0, 1, 500 * COIN + FEE);
    let inv = start(&f, 0, request(&[("A", 500), ("B", 500)], FEE)).unwrap();
    let id = inv.session.id.clone();
    let wallet = f.wallets[0];
    let rows = f.run(f.session.shared_rows(wallet)).unwrap();
    let chain = f.run(f.session.shared_chain(wallet)).unwrap();
    // After the snapshot: a new coin, and the fee change takes it.
    let newer = f.credit(0, 2, COIN);
    f.run(f.mn().set_shared_fee(wallet, id.clone(), 2 * FEE))
        .unwrap();
    let reserved = f.locked(0);
    assert!(reserved.contains(&newer));
    let listed = rows.iter().find(|r| r.id == id).unwrap();
    let released = f
        .run(f.session.follow_shared_row(wallet, listed, &chain))
        .unwrap();
    assert!(!released);
    assert_eq!(f.locked(0), reserved);
    // The next pass, with a fresh snapshot, keeps the live draft too.
    f.run(f.session.protx_follow_pass()).unwrap();
    assert_eq!(f.locked(0), reserved);
    assert_eq!(f.session_of(0, &id).stage, SharedStage::Draft);
}

/// fixes-1a M4: the follower's pass leaves a session a call holds in
/// flight for the next pass, which then releases it.
#[test]
fn test_QT_126_the_follow_pass_waits_for_a_session_in_flight() {
    let f = fx(1, true);
    f.credit(0, 1, 501 * COIN);
    let inv = start(&f, 0, request(&[("A", 500), ("B", 500)], FEE)).unwrap();
    let id = inv.session.id.clone();
    let reserved = f.locked(0);
    f.spend(0, *reserved.iter().next().unwrap());
    assert!(matches!(
        f.session_of(0, &id).stage,
        SharedStage::Dead { .. }
    ));
    let flight = f.session.claim_shared_session(f.wallets[0], &id).unwrap();
    f.run(f.session.protx_follow_pass()).unwrap();
    assert_eq!(f.locked(0), reserved, "held in flight: kept this pass");
    drop(flight);
    f.run(f.session.protx_follow_pass()).unwrap();
    assert!(f.locked(0).is_empty());
    assert_eq!(f.row(0, &id).reserved, "[]");
}

/// D63 (review MAJ-1, M5): two creation calls on one wallet at once take
/// different keys and coins. The coin fence is held from the keys' pick to
/// the row's write, so the second call, started while the first is held
/// just before its write, sees the first one's keys in use.
#[test]
fn test_QT_126_concurrent_starts_take_different_keys() {
    let f = fx(1, true);
    f.credit(0, 1, 501 * COIN);
    f.credit(0, 2, 501 * COIN);
    let (m1, m2, w) = (f.mn(), f.mn(), f.wallets[0]);
    let (a, b) = f.write_paused(
        async move {
            m1.start_shared(w, request(&[("A", 500), ("B", 500)], FEE))
                .await
        },
        async move {
            m2.start_shared(w, request(&[("A", 500), ("B", 500)], FEE))
                .await
        },
    );
    let (a, b) = (a.unwrap().session, b.unwrap().session);
    assert_ne!(a.rows[0].owner_address, b.rows[0].owner_address);
    assert_ne!(a.terms.voting_address, b.terms.voting_address);
    assert_ne!(a.terms.operator_public_key, b.terms.operator_public_key);
    assert_ne!(f.row(0, &a.id).reserved, f.row(0, &b.id).reserved);
}

/// D63: the same for a participant joining two sessions at once.
#[test]
fn test_QT_126_concurrent_joins_take_different_keys() {
    let f = fx(2, true);
    f.credit(0, 1, 501 * COIN);
    f.credit(0, 2, 501 * COIN);
    f.credit(1, 3, 501 * COIN);
    f.credit(1, 4, 501 * COIN);
    let ids: Vec<String> = (0..2)
        .map(|_| {
            let inv = start(&f, 0, request(&[("A", 500), ("B", 500)], FEE)).unwrap();
            f.imported(1, &inv.message.text);
            inv.session.id
        })
        .collect();
    let (m1, m2, w) = (f.mn(), f.mn(), f.wallets[1]);
    let join = || crate::masternodes::JoinSharedRequest {
        share_index: Some(1),
        reward: RewardChoice::Refund,
    };
    let (id0, id1) = (ids[0].clone(), ids[1].clone());
    let (a, b) = f.write_paused(
        async move { m1.join_shared(w, id0, join()).await },
        async move { m2.join_shared(w, id1, join()).await },
    );
    let (a, b) = (a.unwrap().session, b.unwrap().session);
    assert_ne!(a.rows[1].owner_address, b.rows[1].owner_address);
    assert_ne!(f.row(1, &a.id).reserved, f.row(1, &b.id).reserved);
}

/// D64 (review MIN-2): a session whose envelope no longer parses still
/// holds the owner key its `my_shares` column names, so the next
/// registration takes another one.
#[test]
fn test_QT_126_an_unreadable_session_keeps_its_owner_key() {
    let f = fx(1, true);
    f.credit(0, 1, 501 * COIN);
    f.credit(0, 2, 501 * COIN);
    let first = start(&f, 0, request(&[("A", 500), ("B", 500)], FEE))
        .unwrap()
        .session;
    f.rewrite(0, &first.id, |u| {
        u.envelope = "{\"not\": \"an envelope\"".into()
    });
    let second = start(&f, 0, request(&[("A", 500), ("B", 500)], FEE))
        .unwrap()
        .session;
    assert_ne!(second.rows[0].owner_address, first.rows[0].owner_address);
}

/// D64: an unreadable session whose `my_shares` names no keychain owner key
/// (an index past 19) holds no key and blocks no other call.
#[test]
fn test_QT_126_an_unreadable_session_naming_no_owner_key_blocks_nothing() {
    let f = fx(1, true);
    f.credit(0, 1, 501 * COIN);
    f.credit(0, 2, 501 * COIN);
    let first = start(&f, 0, request(&[("A", 500), ("B", 500)], FEE))
        .unwrap()
        .session;
    f.rewrite(0, &first.id, |u| {
        u.envelope = "{\"not\": \"an envelope\"".into();
        u.my_shares = "{\"0\":25}".into();
    });
    let keys = f.run(f.mn().registration_keys(
        f.wallets[0],
        crate::masternodes::records::MasternodeType::Regular,
    ));
    assert_eq!(keys.unwrap().owner.address, first.rows[0].owner_address);
    start(&f, 0, request(&[("A", 500), ("B", 500)], FEE)).unwrap();
}

/// D65 (review NIT-1): the funding step signs only the copy whose consent
/// hash is the one this wallet approved, whatever else it checks.
#[test]
fn test_QT_126_funding_signs_only_the_approved_consent_hash() {
    let f = fx(3, true);
    let id = three_approved(&f);
    let request = f.message(0, &id);
    f.imported(1, &request);
    f.rewrite(1, &id, |u| {
        let mut approved: serde_json::Value =
            serde_json::from_str(u.approved_terms.as_deref().unwrap()).unwrap();
        approved["consent_hash"] = "00".repeat(32).into();
        u.approved_terms = Some(approved.to_string());
    });
    assert_message(f.sign(1, &id, 301 * COIN).unwrap_err(), "conflict");
    assert!(f.row(1, &id).out_at.is_none());
    assert!(f.row(1, &id).signed_tx.is_none());
}

/// Review NIT-2 (mutant E): `approve_shared` refuses `row_changed` when
/// this wallet's row in the session is no longer the one it recorded,
/// even with the import guard passed (here the record moved under it).
#[test]
fn test_QT_126_approve_refuses_a_moved_own_row() {
    let f = fx(2, true);
    let id = two_joined(&f);
    let locked = f.lock(0, &id).unwrap();
    f.imported(1, &locked.message.text);
    f.rewrite(1, &id, |u| {
        let mut rec: serde_json::Value =
            serde_json::from_str(u.contribution.as_deref().unwrap()).unwrap();
        rec["reward_address"] = locked.session.rows[0]
            .refund_address
            .clone()
            .unwrap()
            .into();
        u.contribution = Some(rec.to_string());
    });
    assert_funding(f.approve(1, &id).unwrap_err(), "row_changed");
    assert!(parse(&f.message(1, &id)).signature_for(1).is_none());
}

/// Slice 1b (§3.1 step 5, D24, D18, D17): once both participants'
/// contributions are in, the coordinator signs its own inputs last, charged
/// its debit (share + fee), saves the complete registration with `out_at`
/// before the hand-off and hands it off; a resend hands off the same bytes.
#[test]
fn test_QT_126_the_coordinator_signs_last_and_sends() {
    let f = fx(3, true);
    let id = three_approved(&f);
    assert_stage(f.send(0, &id, 401 * COIN).unwrap_err(), "unsigned");
    f.both_signed(&id);
    let short = f.send(0, &id, 400 * COIN + FEE - 1).unwrap_err();
    assert_eq!(send_code(&short), "send.grant_exceeded");
    assert!(f.waits_for_its_repair(0, || f.send(0, &id, 400 * COIN + FEE)));
    assert!(f.row(0, &id).out_at.is_none() && f.net.sent().is_empty());

    let done = f.send(0, &id, 400 * COIN + FEE).unwrap();
    assert_eq!(done.message.name, "Final Record");
    // D9: the coordinator's debit is its share and the whole fee.
    assert_eq!(done.session.debit, Some(400 * COIN + FEE));
    assert_eq!(
        (done.session.stage, done.session.next),
        (SharedStage::Sent, SharedNext::Wait)
    );
    let sent = f.net.sent();
    assert_eq!(sent.len(), 1);
    let tx = &sent[0];
    assert!(tx.input.iter().all(|i| !i.script_sig.is_empty()));
    let txid = tx.txid().to_string();
    let row = f.row(0, &id);
    assert!(row.out_at.is_some());
    assert_eq!(row.txid.as_deref(), Some(txid.as_str()));
    assert_eq!(row.last_error, None);
    assert_eq!(done.session.pro_tx_hash.as_deref(), Some(txid.as_str()));
    // The bytes the network got are the Final Record's.
    let fin = decode_frozen(&parse(&done.message.text)).unwrap().tx;
    assert_eq!(fin.to_bytes(), dashcore::consensus::serialize(tx));
    // Out: the coins stay locked and the session can't be discarded.
    assert!(!f.locked(0).is_empty());
    let e = f
        .run(f.mn().discard_shared_session(f.wallets[0], id.clone()))
        .unwrap_err();
    assert_stage(e, "sent");

    // A resend: the same bytes, its grant covering the debit (refunded,
    // the bytes being out already).
    assert_eq!(
        send_code(&f.send(0, &id, FEE).unwrap_err()),
        "send.grant_exceeded"
    );
    f.send(0, &id, 400 * COIN + FEE).unwrap();
    let sent = f.net.sent();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1].txid(), tx.txid());

    // Mined: confirmed, the locks released by the follower.
    f.mine(tx.clone(), 80);
    assert_eq!(
        f.session_of(0, &id).stage,
        SharedStage::Confirmed { height: 80 }
    );
    f.follow();
    assert!(f.locked(0).is_empty());
    // The overview reads it as shared (§13): each wallet holds one share
    // of three, its payouts still out of the totals (MG-03 D25).
    for w in [0, 1] {
        let overview = f.run(f.mn().list(f.wallets[w])).unwrap();
        let row = (overview.masternodes.iter())
            .find(|r| r.pro_tx_hash == txid)
            .unwrap();
        assert_eq!(row.shares, Some(HeldShares { held: 1, of: 3 }));
        assert!(row.mine && row.payouts_incomplete);
    }
}

/// Review r1 of 1b, m-2: the registration mined with another valid
/// scriptSig on a participant's input (another txid, the same inputs and
/// outputs) is the session's registration for every party, the coordinator
/// included: confirmed, its shares held under the mined ProTx hash, and a
/// reward change of it accepted.
#[test]
fn test_QT_126_a_registration_mined_under_another_txid_is_confirmed() {
    let f = fx(3, true);
    let id = three_approved(&f);
    f.both_signed(&id);
    f.send(0, &id, 400 * COIN + FEE).unwrap();
    let sent = f.net.sent()[0].clone();
    let tx = another_copy(&f, &id, &sent, 0x00);
    let mined = tx.txid();
    assert_ne!(mined, sent.txid());
    f.mine(tx, 101);
    f.tip(110);
    for w in 0..3 {
        let session = f.session_of(w, &id);
        assert_eq!(
            session.stage,
            SharedStage::Confirmed { height: 101 },
            "wallet {w}"
        );
        assert_eq!(session.pro_tx_hash, Some(mined.to_string()), "wallet {w}");
    }
    f.follow();
    let overview = f.run(f.mn().list(f.wallets[0])).unwrap();
    let row = (overview.masternodes.iter())
        .find(|r| r.pro_tx_hash == mined.to_string())
        .unwrap();
    assert_eq!(row.shares, Some(HeldShares { held: 1, of: 3 }));
    let entry = platform_wallet::masternode::MasternodeListSummary {
        pro_tx_hash: mined.to_byte_array(),
        service_address: Some("1.2.3.4:19999".parse().unwrap()),
        platform_http_port: None,
        operator_public_key: [1; 48],
        voting_key_id: [1; 20],
        platform_node_id: None,
        is_valid: true,
        is_evonode: false,
        has_extended_net_info: true,
        service_addresses: vec!["1.2.3.4:19999".parse().unwrap()],
        operator_key_is_legacy: false,
    };
    *f.seam.list.lock().unwrap() = Some(vec![entry]);
    *f.seam.list_height.lock().unwrap() = 110;
    f.credit(0, 9, COIN);
    let op = f
        .run(f.mn().update_share(
            f.wallets[0],
            UpdateShareRequest {
                pro_tx_hash: mined.to_string(),
                share_index: 0,
                reward: RewardChoice::NewAddress,
            },
            f.grant(0, COIN),
        ))
        .unwrap();
    assert_eq!(op.state, crate::masternodes::ProTxOperationState::Sent);
    assert_eq!(op.pro_tx_hash, Some(mined.to_string()));
}

/// The coordinator's sent registration `tx` with another valid scriptSig on
/// a participant's input, `prefix` standing in for the participant's second
/// signature: another txid, the same inputs and outputs.
fn another_copy(f: &Fx, id: &str, tx: &Transaction, prefix: u8) -> Transaction {
    let own: Vec<String> = serde_json::from_str(&f.row(0, id).reserved).unwrap();
    let theirs = tx
        .input
        .iter()
        .position(|i| {
            !own.contains(&format!(
                "{}:{}",
                i.previous_output.txid, i.previous_output.vout
            ))
        })
        .unwrap();
    let mut copy = tx.clone();
    let mut script = copy.input[theirs].script_sig.to_bytes();
    script.insert(0, prefix);
    copy.input[theirs].script_sig = dashcore::ScriptBuf::from(script);
    copy
}

/// Validator r1 of the 1b fix round, NIT-4: with the sent copy and another
/// in blocks and no ChainLock, one record is stale; the sent copy stays the
/// registration, though the other's block is lower and its txid sorts first.
#[test]
fn test_QT_126_a_stale_block_copy_does_not_move_the_sent_registration() {
    let f = fx(3, true);
    let id = three_approved(&f);
    f.both_signed(&id);
    f.send(0, &id, 400 * COIN + FEE).unwrap();
    let sent = f.net.sent()[0].clone();
    let other = (0..=u8::MAX)
        .map(|p| another_copy(&f, &id, &sent, p))
        .find(|c| c.txid() < sent.txid())
        .unwrap();
    f.mine(other, 101);
    f.mine(sent.clone(), 103);
    f.tip(110);
    let session = f.session_of(0, &id);
    assert_eq!(session.stage, SharedStage::Confirmed { height: 103 });
    assert_eq!(session.pro_tx_hash, Some(sent.txid().to_string()));
}

/// [`copy_rank`](super::store::copy_rank): a ChainLocked copy before the
/// sent one in a block, a copy in a block before the sent one outside.
#[test]
fn test_QT_126_a_chainlocked_or_mined_copy_ranks_first() {
    use key_wallet::transaction_checking::{BlockInfo, TransactionContext};

    use super::store::copy_rank;
    let block = |h| BlockInfo::new(h, dashcore::BlockHash::all_zeros(), 0);
    let (a, b) = (
        Txid::from_byte_array([1; 32]),
        Txid::from_byte_array([2; 32]),
    );
    let locked = copy_rank(
        &b,
        &TransactionContext::InChainLockedBlock(block(105)),
        Some(&a),
    );
    assert!(locked < copy_rank(&a, &TransactionContext::InBlock(block(101)), Some(&a)));
    let mined = copy_rank(&b, &TransactionContext::InBlock(block(105)), Some(&a));
    assert!(mined < copy_rank(&a, &TransactionContext::Mempool, Some(&a)));
}

/// D71 (validator r1 of 1b, M1): a first hand-off the network refused keeps
/// `out_at` and records its code; nothing moved, so the resend that hands
/// the registration off is charged the whole debit again.
#[test]
fn test_QT_126_a_refused_hand_off_is_resent_at_its_debit() {
    let f = fx(3, true);
    let id = three_approved(&f);
    f.both_signed(&id);
    f.net.reject_next();
    f.send(0, &id, 400 * COIN + FEE).unwrap();
    let row = f.row(0, &id);
    assert!(row.out_at.is_some() && row.last_error.is_some(), "{row:?}");
    assert!(f.net.sent().is_empty());
    assert_eq!(
        send_code(&f.send(0, &id, FEE).unwrap_err()),
        "send.grant_exceeded"
    );
    let done = f.send(0, &id, 400 * COIN + FEE).unwrap();
    assert_eq!(done.session.stage, SharedStage::Sent);
    assert_eq!(f.net.sent().len(), 1);
    assert_eq!(f.row(0, &id).last_error, None);
}

/// QT-091, D72: a registration whose hand-off outcome is unknown keeps its
/// pending spend, so the coordinator abandons that transaction first.
#[test]
fn test_QT_126_an_unknown_hand_off_keeps_its_coins_from_an_abandon() {
    let f = fx(3, true);
    let id = three_approved(&f);
    f.both_signed(&id);
    f.net.unconfirm_next();
    f.send(0, &id, 400 * COIN + FEE).unwrap();
    assert!(f.row(0, &id).last_error.is_some());
    assert_stage(f.abandon(0, &id).unwrap_err(), "sent");
    assert!(f.row(0, &id).abandon_txid.is_none());
}

/// D72 (validator r1 of 1b, m1): the coordinator abandons a registration
/// the network refused, and the user's exit stands: no resend after it.
#[test]
fn test_QT_126_an_abandoned_registration_is_never_resent() {
    let f = fx(3, true);
    let id = three_approved(&f);
    f.both_signed(&id);
    f.net.reject_next();
    f.send(0, &id, 400 * COIN + FEE).unwrap();
    f.abandon(0, &id).unwrap();
    let row = f.row(0, &id);
    assert!(row.abandon_txid.is_some());
    let sent = f.net.sent();
    assert_eq!(sent.len(), 1);
    let spent = sent[0].input[0].previous_output.to_string();
    assert!(row.reserved.contains(&spent), "{row:?}");
    assert_stage(f.send(0, &id, 400 * COIN + FEE).unwrap_err(), "abandoned");
    assert_eq!(f.net.sent().len(), 1);
}

/// D17, §12 mutant 18 (the coordinator): a crash after the `out_at` write,
/// before the hand-off, leaves the signed registration stored and out,
/// never deletable, nothing sent; the next call hands it off once.
#[test]
fn test_QT_126_a_coordinator_crash_before_the_hand_off_keeps_it_out() {
    let mut f = fx(3, true);
    let id = three_approved(&f);
    f.both_signed(&id);
    *f.seam.crash.lock().unwrap() = Some(CrashPoint::SharedOut);
    assert!(f.send(0, &id, 400 * COIN + FEE).is_err());
    *f.seam.crash.lock().unwrap() = None;
    let row = f.row(0, &id);
    assert!(row.out_at.is_some() && row.signed_tx.is_some());
    assert!(f.net.sent().is_empty());
    f.restart();
    let e = f
        .run(f.mn().discard_shared_session(f.wallets[0], id.clone()))
        .unwrap_err();
    assert_eq!(code(e), "masternodes.shared_stage");
    f.send(0, &id, 400 * COIN + FEE).unwrap();
    let sent = f.net.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        dashcore::consensus::serialize(&sent[0]),
        f.row(0, &id).signed_tx.unwrap()
    );
}

/// D24: only the coordinator sends; a participant's call names its role.
#[test]
fn test_QT_126_a_participant_never_sends() {
    let f = fx(3, true);
    let id = three_approved(&f);
    f.both_signed(&id);
    assert_stage(f.send(1, &id, 400 * COIN).unwrap_err(), "participant");
    assert!(f.net.sent().is_empty());
}

/// §9.3, D26, NIT-4: a participant whose Signed Contribution is out
/// abandons: one of its reserved coins spent whole to itself,
/// `abandon_txid` saved first, the row and its locks kept. Once that spend
/// is in a block the session reads `conflicted`; the follower releases its
/// locks only once the spend is buried.
#[test]
fn test_QT_126_abandon_spends_a_reserved_coin_and_releases_once_buried() {
    let f = fx(3, true);
    let id = three_approved(&f);
    f.imported(1, &f.message(0, &id));
    assert!(!f.session_of(1, &id).abandonable, "not out");
    assert_stage(f.abandon(1, &id).unwrap_err(), "combined");
    f.sign(1, &id, 301 * COIN).unwrap();
    assert!(f.session_of(1, &id).abandonable, "out, its coins held");
    let reserved = f.locked(1);
    assert!(f.waits_for_its_repair(1, || f.abandon(1, &id)));
    let s = f.abandon(1, &id).unwrap();
    assert_eq!(s.stage, SharedStage::FundingSigned);
    let sent = f.net.sent();
    assert_eq!(sent.len(), 1);
    let spend = sent[0].clone();
    assert_eq!(
        f.row(1, &id).abandon_txid.as_deref(),
        Some(spend.txid().to_string().as_str())
    );
    assert_eq!(spend.input.len(), 1);
    assert!(reserved.contains(&spend.input[0].previous_output));
    assert_eq!(spend.output.len(), 1);
    assert!(spend.special_transaction_payload.is_none());
    assert_eq!(f.locked(1), reserved, "kept until a block settles it");
    // Its one coin is the abandon's (the wallet's record of it, as the
    // test network records nothing). The spend may be out, so a new one is
    // refused `abandoning` (MG-10 §4.4 change 4), not at the participant's
    // out stage as before.
    f.spend(1, spend.input[0].previous_output);
    assert!(!f.session_of(1, &id).abandonable, "no coin left to spend");
    assert_stage(f.abandon(1, &id).unwrap_err(), "abandoning");
    assert_eq!(f.net.sent().len(), 1);

    f.mine(spend, 60);
    f.tip(65);
    f.follow();
    assert_eq!(f.locked(1), reserved, "deep, not final: kept (NIT-4)");
    f.chainlock(60);
    assert_eq!(f.session_of(1, &id).stage, SharedStage::Conflicted);
    assert_stage(f.abandon(1, &id).unwrap_err(), "conflicted");
    f.follow();
    assert!(f.locked(1).is_empty());
    assert_eq!(f.row(1, &id).reserved, "[]");
}

/// The control of QT-126's abandon: a first spend the network refused
/// can't be out, so a second abandon passes and spends the same coin.
#[test]
fn test_QT_126_a_refused_abandon_spend_is_abandoned_again() {
    let f = fx(3, true);
    let id = abandoned_participant(&f);
    f.net.reject_next();
    f.abandon(1, &id).unwrap();
    assert!(f.net.sent().is_empty());
    let first: Transaction =
        dashcore::consensus::deserialize(&f.row(1, &id).abandon_tx.unwrap()).unwrap();
    f.abandon(1, &id).unwrap();
    let sent = f.net.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0].input[0].previous_output,
        first.input[0].previous_output
    );
}

/// QT-126's abandon with several reserved coins (MG-10 §4.4 change 4, the
/// same-coin bound): one spend of every coin, charged the n-input fee.
#[test]
fn test_QT_126_abandon_spends_every_reserved_coin() {
    let f = fx(3, true);
    f.credit(1, 40, 150 * COIN);
    f.credit(1, 41, 150 * COIN + 50_000);
    let id = three_approved_after_b(&f, COIN, RewardChoice::Refund, 1);
    f.imported(1, &f.message(0, &id));
    f.sign(1, &id, 301 * COIN).unwrap();
    let reserved = f.locked(1);
    assert_eq!(reserved.len(), 2);
    f.abandon(1, &id).unwrap();
    let spend = f.net.sent()[0].clone();
    assert_eq!(spend.input.len(), reserved.len());
    let spent: HashSet<OutPoint> = spend.input.iter().map(|i| i.previous_output).collect();
    assert_eq!(spent, reserved);
    assert_eq!(spend.output.len(), 1);
    let fee = super::recovery::spend_fee(2);
    assert_eq!(spend.output[0].value, 300 * COIN + 50_000 - fee);
    let log: serde_json::Value =
        serde_json::from_str(f.row(1, &id).abandon_log.as_deref().unwrap()).unwrap();
    assert_eq!(log[0]["fee"].as_u64(), Some(fee));
    assert_eq!(log[0]["inputs"].as_array().unwrap().len(), 2);
}

/// `(txid, outcome, code)` of each entry of a row's abandon log.
fn abandon_log(row: &dw_appdb::SharedSessionRow) -> Vec<(String, Option<String>, Option<String>)> {
    let log: Vec<serde_json::Value> =
        serde_json::from_str(row.abandon_log.as_deref().unwrap_or("[]")).unwrap();
    let text = |v: &serde_json::Value| v.as_str().map(str::to_string);
    log.iter()
        .map(|e| {
            (
                text(&e["txid"]).unwrap(),
                text(&e["outcome"]),
                text(&e["code"]),
            )
        })
        .collect()
}

/// A participant's abandon of its out session, as QT-126's.
fn abandoned_participant(f: &Fx) -> String {
    let id = three_approved(f);
    f.imported(1, &f.message(0, &id));
    f.sign(1, &id, 301 * COIN).unwrap();
    id
}

/// MG-10 §4.4 change 4: the abandon spend's bytes and its log entry are
/// saved before the hand-off, and the hand-off's outcome is recorded in
/// that entry.
#[test]
fn test_an_abandon_spend_is_stored_with_its_outcome() {
    let f = fx(3, true);
    let id = abandoned_participant(&f);
    f.abandon(1, &id).unwrap();
    let spend = f.net.sent()[0].clone();
    let row = f.row(1, &id);
    assert_eq!(row.abandon_tx, Some(dashcore::consensus::serialize(&spend)));
    let txid = spend.txid().to_string();
    assert_eq!(abandon_log(&row), [(txid, Some("sent".into()), None)]);
    let log: serde_json::Value = serde_json::from_str(row.abandon_log.as_deref().unwrap()).unwrap();
    let input = spend.input[0].previous_output;
    assert_eq!(
        log[0]["inputs"],
        serde_json::json!([format!("{}:{}", input.txid, input.vout)])
    );
    let fee = crate::send::plan::fee_for(
        key_wallet::wallet::managed_wallet_info::fee::FeeRate::new(
            crate::send::RECOMMENDED_FEE_PER_KB,
        ),
        super::super::protx::build::tx_size(1, &[spend.output[0].script_pubkey.len()], 0),
    );
    assert_eq!(log[0]["fee"].as_u64(), fee);
    assert_eq!(fee, Some(super::recovery::spend_fee(1)));
    assert_eq!(log[0]["legacy"], serde_json::json!(false));
    assert!(!row.legacy_bound && !row.resend_marked);
    assert_eq!(row.last_error, None);
}

/// R2: a definite refusal of the spend's first hand-off is `not_sent`, an
/// unknown outcome `maybe_sent`; each keeps its code.
#[test]
fn test_an_abandon_hand_off_records_a_refusal_and_an_unknown_outcome() {
    for (unknown, outcome) in [(false, "not_sent"), (true, "maybe_sent")] {
        let f = fx(3, true);
        let id = abandoned_participant(&f);
        if unknown {
            f.net.unconfirm_next();
        } else {
            f.net.reject_next();
        }
        f.abandon(1, &id).unwrap();
        assert!(f.net.sent().is_empty());
        let row = f.row(1, &id);
        let log = abandon_log(&row);
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].1.as_deref(), Some(outcome));
        assert!(log[0].2.is_some());
        assert_eq!(log[0].2, row.last_error);
        assert!(row.abandon_tx.is_some());
    }
}

/// #170 18b: a sent mark that can't be written stops the spend's first
/// hand-off before anything leaves: `not_sent`, its coin released.
#[test]
fn test_an_abandon_whose_sent_mark_fails_is_not_sent() {
    let f = fx(3, true);
    let id = abandoned_participant(&f);
    let path = f.session.data_dir().join(dw_appdb::APP_DB_FILE);
    let stage = dw_appdb::fault::Stage::Before;
    dw_appdb::fault::arm(&path, crate::send::SENT_MARK_FAULT, stage);
    f.abandon(1, &id).unwrap();
    assert!(f.net.sent().is_empty(), "nothing handed off");
    let row = f.row(1, &id);
    let log = abandon_log(&row);
    assert_eq!(log.len(), 1);
    assert_eq!(log[0].1.as_deref(), Some("not_sent"));
    let spend: Transaction = dashcore::consensus::deserialize(&row.abandon_tx.unwrap()).unwrap();
    let coin = spend.input[0].previous_output;
    assert!(!f.session.spends.snapshot(&f.wallets[1]).contains(&coin));
}

/// R2, the Sol r4 seam: a spend handed off and the engine gone before its
/// outcome is written keeps its bytes and id, with no outcome.
#[test]
fn test_an_abandon_crash_after_its_hand_off_keeps_the_spend_without_an_outcome() {
    let mut f = fx(3, true);
    let id = abandoned_participant(&f);
    *f.seam.crash.lock().unwrap() = Some(CrashPoint::HandedOff);
    assert!(f.abandon(1, &id).is_err());
    *f.seam.crash.lock().unwrap() = None;
    f.restart();
    let spend = f.net.sent()[0].clone();
    let row = f.row(1, &id);
    assert_eq!(row.abandon_tx, Some(dashcore::consensus::serialize(&spend)));
    assert_eq!(abandon_log(&row), [(spend.txid().to_string(), None, None)]);
}

/// Review r1 M1, first probe: a spend handed off and the engine gone, then
/// sent again after a restart (`resend_shared_abandon`, the same bytes:
/// MG-10 §4.4 change 4 refuses a new abandon while it may be out) and
/// refused, never reads `not_sent`: its first hand-off may be out. The
/// second hand-off runs as a later one, so its refusal reads unknown and
/// its coin stays held (r2-n1).
#[test]
fn test_an_abandon_signed_again_after_a_crash_never_reads_refused() {
    let mut f = fx(3, true);
    let id = abandoned_participant(&f);
    *f.seam.crash.lock().unwrap() = Some(CrashPoint::HandedOff);
    assert!(f.abandon(1, &id).is_err());
    *f.seam.crash.lock().unwrap() = None;
    f.restart();
    let txid = f.net.sent()[0].txid().to_string();
    assert_stage(f.abandon(1, &id).unwrap_err(), "abandoning");
    f.net.reject_next();
    let grant = f.grant(1, COIN);
    f.run(
        f.mn()
            .resend_shared_abandon(f.wallets[1], id.clone(), grant),
    )
    .unwrap();
    assert_eq!(f.net.sent().len(), 1, "refused");
    let log = abandon_log(&f.row(1, &id));
    assert_eq!(log.len(), 1, "the same spend");
    assert_eq!(log[0].0, txid);
    assert_eq!(log[0].1.as_deref(), Some("maybe_sent"));
    assert_eq!(
        f.row(1, &id).last_error.as_deref(),
        Some("send.broadcast_unknown"),
        "handed off as a later hand-off"
    );
    assert!(
        f.session
            .spends
            .snapshot(&f.wallets[1])
            .contains(&f.net.sent()[0].input[0].previous_output),
        "the coin stays held"
    );
    assert_stage(f.abandon(1, &id).unwrap_err(), "abandoning");
}

/// Review r1 M1, second probe: a refused spend signed again (the same
/// txid) and the engine gone after its new hand-off no longer reads
/// `not_sent` after a restart.
#[test]
fn test_a_refused_abandon_signed_again_reads_maybe_sent_across_a_crash() {
    let mut f = fx(3, true);
    let id = abandoned_participant(&f);
    f.net.reject_next();
    f.abandon(1, &id).unwrap();
    assert_eq!(
        abandon_log(&f.row(1, &id))[0].1.as_deref(),
        Some("not_sent")
    );
    *f.seam.crash.lock().unwrap() = Some(CrashPoint::HandedOff);
    assert!(f.abandon(1, &id).is_err());
    *f.seam.crash.lock().unwrap() = None;
    f.restart();
    let txid = f.net.sent()[0].txid().to_string();
    let log = abandon_log(&f.row(1, &id));
    assert_eq!(log.len(), 1, "the same spend");
    assert_eq!(log[0].0, txid);
    assert_eq!(log[0].1.as_deref(), Some("maybe_sent"));
}

/// R2 (Opus r5 m5, r6 n3): a resend is marked before its hand-off (seen by
/// the network as the bytes reach it, review r1 n1), so a crash in it reads
/// the marker after a restart, never the earlier refusal.
#[test]
fn test_a_resend_crash_in_its_hand_off_reads_the_marker() {
    let mut f = fx(3, true);
    let id = three_approved(&f);
    f.both_signed(&id);
    f.net.reject_next();
    f.send(0, &id, 400 * COIN + FEE).unwrap();
    assert!(!f.row(0, &id).resend_marked);
    f.net.watch(&f, 0, &id);
    *f.seam.crash.lock().unwrap() = Some(CrashPoint::HandedOff);
    assert!(f.send(0, &id, 400 * COIN + FEE).is_err());
    *f.seam.crash.lock().unwrap() = None;
    assert_eq!(
        f.net.seen(),
        [(Some(dw_appdb::RESEND_IN_PROGRESS.into()), true)],
        "marked when its bytes reach the network"
    );
    *f.net.watch.lock().unwrap() = None;
    f.restart();
    let row = f.row(0, &id);
    assert_eq!(
        row.last_error.as_deref(),
        Some(dw_appdb::RESEND_IN_PROGRESS)
    );
    assert!(row.resend_marked);
    assert_eq!(f.net.sent().len(), 1);
}

/// A resend the broadcaster refuses is stored as `send.broadcast_unknown`
/// in place of the marker (a replay's rejection is never definite, so its
/// reason is not kept), and the mark stays, so the read can tell it from a
/// first refusal (Opus r6 n3, review r1 n2).
#[test]
fn test_a_resend_refused_by_the_broadcaster_reads_unknown_and_keeps_the_mark() {
    let f = fx(3, true);
    let id = three_approved(&f);
    f.both_signed(&id);
    f.net.reject_next();
    f.send(0, &id, 400 * COIN + FEE).unwrap();
    assert_eq!(
        f.row(0, &id).last_error.as_deref(),
        Some("send.broadcast_rejected")
    );
    f.net.reject_next();
    f.send(0, &id, 400 * COIN + FEE).unwrap();
    let row = f.row(0, &id);
    assert!(row.resend_marked);
    assert_eq!(row.last_error.as_deref(), Some("send.broadcast_unknown"));
}

/// The marker sits after the resend's guards and charge: a resend refused
/// there leaves the earlier code and no mark.
#[test]
fn test_a_resend_refused_before_its_hand_off_leaves_the_earlier_code() {
    let f = fx(3, true);
    let id = three_approved(&f);
    f.both_signed(&id);
    f.net.reject_next();
    f.send(0, &id, 400 * COIN + FEE).unwrap();
    let first = f.row(0, &id).last_error;
    assert_eq!(
        send_code(&f.send(0, &id, FEE).unwrap_err()),
        "send.grant_exceeded"
    );
    let row = f.row(0, &id);
    assert!(!row.resend_marked);
    assert_eq!(row.last_error, first);
}

/// NIT-4: a ChainLocked conflict is buried at any depth, by SPV's
/// ChainLock before the tracker reads one, as the session's view does.
#[test]
fn test_QT_126_a_chainlocked_conflict_releases_at_once() {
    let f = fx(3, true);
    let id = three_approved(&f);
    f.imported(1, &f.message(0, &id));
    f.sign(1, &id, 301 * COIN).unwrap();
    f.abandon(1, &id).unwrap();
    let spend = f.net.sent().pop().unwrap();
    f.mine(spend, 60);
    f.tip(60);
    f.follow();
    assert!(!f.locked(1).is_empty(), "not final");
    f.chainlock(60);
    f.follow();
    assert!(f.locked(1).is_empty());
}

/// BL-346 (c): an out session whose envelope no longer parses is judged by
/// its stored columns: a buried spend of a reserved coin releases them.
#[test]
fn test_QT_126_an_unreadable_out_session_is_released_by_its_stored_columns() {
    let f = fx(3, true);
    let id = three_approved(&f);
    f.imported(1, &f.message(0, &id));
    f.sign(1, &id, 301 * COIN).unwrap();
    let reserved = f.locked(1);
    f.rewrite(1, &id, |u| u.envelope = "{".into());
    let coin = *reserved.iter().next().unwrap();
    let spend = Transaction {
        version: 3,
        lock_time: 0,
        input: vec![dashcore::TxIn {
            previous_output: coin,
            ..Default::default()
        }],
        output: Vec::new(),
        special_transaction_payload: None,
    };
    f.mine(spend, 70);
    f.tip(75);
    f.follow();
    assert_eq!(f.locked(1), reserved, "deep, not final: kept (D70)");
    f.chainlock(70);
    f.follow();
    assert!(f.locked(1).is_empty(), "final, so buried (D70)");
}

/// BL-346 (c), D70: an unreadable session not yet out keeps its coins
/// while they are unspent, and releases them once one is spent (it can no
/// longer be signed).
#[test]
fn test_QT_126_an_unreadable_session_before_out_releases_once_a_coin_is_spent() {
    let f = fx(1, true);
    f.credit(0, 1, 501 * COIN);
    let id = start(&f, 0, request(&[("A", 500), ("B", 500)], FEE))
        .unwrap()
        .session
        .id;
    let reserved = f.locked(0);
    f.rewrite(0, &id, |u| u.envelope = "{".into());
    f.follow();
    assert_eq!(f.locked(0), reserved, "unspent: kept");
    f.spend(0, *reserved.iter().next().unwrap());
    f.follow();
    assert!(f.locked(0).is_empty());
}

/// BL-346 (c): an unreadable out session whose stored registration is in
/// a block releases at once, whatever its depth.
#[test]
fn test_QT_126_an_unreadable_confirmed_session_releases_at_once() {
    let f = fx(3, true);
    let id = three_approved(&f);
    f.both_signed(&id);
    f.send(0, &id, 400 * COIN + FEE).unwrap();
    let tx = f.net.sent()[0].clone();
    f.rewrite(0, &id, |u| u.envelope = "{".into());
    f.mine(tx, 80);
    f.tip(80);
    f.follow();
    assert!(f.locked(0).is_empty());
}

/// QT-091, D72: a coordinator whose registration the wallet recorded holds
/// no unspent coin to abandon with until that transaction is abandoned.
#[test]
fn test_QT_126_a_recorded_registration_is_abandoned_first() {
    let f = fx(3, true);
    let id = three_approved(&f);
    f.both_signed(&id);
    f.send(0, &id, 400 * COIN + FEE).unwrap();
    // The wallet records the registration it handed off: its inputs spent.
    for coin in f.locked(0) {
        f.spend(0, coin);
    }
    assert_stage(f.abandon(0, &id).unwrap_err(), "sent");
    assert_eq!(f.net.sent().len(), 1);
    assert!(f.row(0, &id).abandon_txid.is_none());
}

/// BL-346 (a): coin control's unlock never frees a coin a session
/// reserves, and refuses the whole request (nothing unlocked).
#[test]
fn test_QT_126_unlock_outpoints_never_frees_a_reserved_coin() {
    let f = fx(1, true);
    f.credit(0, 1, 501 * COIN);
    let free = f.credit(0, 2, COIN);
    start(&f, 0, request(&[("A", 500), ("B", 500)], FEE)).unwrap();
    let reserved = *f.locked(0).iter().next().unwrap();
    let w = f.wallets[0];
    f.run(f.session.lock_outpoints(w, vec![free])).unwrap();
    let e = f
        .run(f.session.unlock_outpoints(w, vec![free, reserved]))
        .unwrap_err();
    assert_eq!(e.code(), "invalid_argument");
    assert_eq!(f.locked(0), HashSet::from([free, reserved]));
    f.run(f.session.unlock_outpoints(w, vec![free])).unwrap();
    assert_eq!(f.locked(0), HashSet::from([reserved]));
}

/// Opus r1 M-1 (mutant 10's killer): a session's reserved coin is locked,
/// and an existing collateral may be a coin the user locked (as in Core),
/// so the held set in `protx_context` alone keeps an MG-04 registration
/// from naming it, as an existing coin or as an external one (D69).
#[test]
fn test_QT_126_a_reserved_coin_is_no_mg04_collateral() {
    let f = fx(1, true);
    let x = f.credit(0, 1, 1_000 * COIN);
    let id = start(&f, 0, request(&[("A", 500), ("B", 500)], FEE))
        .unwrap()
        .session
        .id;
    let reserved: Vec<String> = serde_json::from_str(&f.row(0, &id).reserved).unwrap();
    assert_eq!(reserved, vec![format!("{}:{}", x.txid, x.vout)]);
    assert!(f.locked(0).contains(&x));
    f.credit(0, 2, COIN);
    let secret = secp256k1::SecretKey::from_secret_bytes([0x5e; 32]).unwrap();
    let key = dashcore::PublicKey::new(secp256k1::PublicKey::from_secret_key(&secret));
    let outpoint = format!("{}-{}", x.txid, x.vout);
    for collateral in [
        crate::masternodes::CollateralChoice::ExistingUtxo {
            outpoint: outpoint.clone(),
        },
        crate::masternodes::CollateralChoice::External {
            outpoint: outpoint.clone(),
            address: dashcore::Address::p2pkh(&key, dashcore::Network::Regtest).to_string(),
        },
    ] {
        let req = crate::masternodes::RegistrationRequest {
            kind: crate::masternodes::MasternodeType::Regular,
            collateral,
            service: "1.2.3.5".into(),
            operator: OperatorChoice::NextUnused,
            operator_reward: 0,
            owner_index: None,
            voting: VotingChoice::NextUnused,
            payout: crate::masternodes::PayoutChoice::NewAddress,
            evonode: None,
        };
        let external = matches!(
            req.collateral,
            crate::masternodes::CollateralChoice::External { .. }
        );
        let preview = f.run(f.mn().preview_registration(f.wallets[0], req.clone()));
        assert_eq!(
            code(preview.unwrap_err()),
            "masternodes.collateral_unavailable"
        );
        let e = if external {
            f.run(f.mn().prepare_external_registration(f.wallets[0], req))
                .unwrap_err()
        } else {
            f.run(f.mn().register(f.wallets[0], req, f.grant(0, COIN)))
                .unwrap_err()
        };
        assert_eq!(code(e), "masternodes.collateral_unavailable");
    }
    assert!(f.net.sent().is_empty());
    assert!(f.locked(0).contains(&x));
    assert_eq!(
        f.row(0, &id).reserved,
        serde_json::to_string(&reserved).unwrap()
    );
}

/// BL-346 (b): a coin another session holds is never a new session's,
/// even when its lock row is gone (a lock an older build released).
#[test]
fn test_QT_126_a_new_session_never_takes_a_held_coin() {
    let f = fx(2, true);
    let a = two_joined(&f);
    let a_coins: Vec<String> = serde_json::from_str(&f.row(0, &a).reserved).unwrap();
    let w = f.wallets[0].to_string();
    for c in &a_coins {
        let (t, v) = c.rsplit_once(':').unwrap();
        f.db().unlock(&w, t, v.parse().unwrap(), 2).unwrap();
    }
    // A's coins are the wallet's only ones: none is free.
    let e = start(&f, 0, request(&[("A", 500), ("B", 500)], FEE)).unwrap_err();
    assert_eq!(send_code(&e), "send.amount_exceeds_balance");
    // Given another coin, the new session takes it and none of A's.
    let other = f.credit(0, 3, 501 * COIN);
    let b = start(&f, 0, request(&[("A", 500), ("B", 500)], FEE))
        .unwrap()
        .session
        .id;
    let b_coins: Vec<String> = serde_json::from_str(&f.row(0, &b).reserved).unwrap();
    assert_eq!(b_coins, vec![format!("{}:{}", other.txid, other.vout)]);
}

/// BL-346 (a, b): a coin two sessions claim (a row this version didn't
/// write) is signed by neither, and one's discard leaves it locked for the
/// other.
#[test]
fn test_QT_126_a_reservation_is_exclusive_across_sessions() {
    let f = fx(2, true);
    let a = two_joined(&f);
    f.credit(0, 3, 501 * COIN);
    let b = start(&f, 0, request(&[("A", 500), ("B", 500)], FEE))
        .unwrap()
        .session
        .id;
    let a_coins: Vec<String> = serde_json::from_str(&f.row(0, &a).reserved).unwrap();
    let row_b = f.row(0, &b);
    let mut b_coins: Vec<String> = serde_json::from_str(&row_b.reserved).unwrap();
    b_coins.extend(a_coins.iter().cloned());
    assert!(
        f.db()
            .replace_shared_session_reservation_durable(
                &f.wallets[0].to_string(),
                &b,
                &serde_json::to_string(&b_coins).unwrap(),
                row_b.contribution.as_deref(),
                &row_b.my_shares,
                &row_b.envelope,
                row_b.updated_at,
                1,
            )
            .unwrap()
    );
    // A's coins are B's too: A signs nothing over them.
    assert_stage(f.lock(0, &a).unwrap_err(), "dead");
    // B's discard leaves them locked: A still holds them.
    let held = f.locked(0);
    f.run(f.mn().discard_shared_session(f.wallets[0], b.clone()))
        .unwrap();
    let a_outpoints: HashSet<OutPoint> = a_coins
        .iter()
        .map(|c| {
            let (t, v) = c.rsplit_once(':').unwrap();
            OutPoint::new(t.parse().unwrap(), v.parse().unwrap())
        })
        .collect();
    assert!(a_outpoints.is_subset(&f.locked(0)));
    assert!(f.locked(0).len() < held.len(), "B's own coin released");
    // With B gone, A signs again.
    f.lock(0, &a).unwrap();
}

/// §5.1, §6.3, D23 (slice 1b): a reward change is an MG-04 operation of
/// kind `update_share`: the payload signed by the share's keychain owner
/// key, the fee inputs by the wallet's, charged the fee, saved with its
/// input locks before the hand-off. A second one waits while the first may
/// still be mined; a resend hands off the same bytes.
/// D73 (validator r1 of 1b, m3): a recorded owner key index that isn't the
/// share's key signs nothing the network would take: `share_not_mine`,
/// nothing saved or sent.
#[test]
fn test_QT_127_update_share_refuses_a_key_that_isnt_the_shares() {
    let f = fx(3, true);
    let (id, txid) = confirmed(&f, 50);
    f.follow();
    let entry = platform_wallet::masternode::MasternodeListSummary {
        pro_tx_hash: txid.to_byte_array(),
        service_address: Some("1.2.3.4:19999".parse().unwrap()),
        platform_http_port: None,
        operator_public_key: [1; 48],
        voting_key_id: [1; 20],
        platform_node_id: None,
        is_valid: true,
        is_evonode: false,
        has_extended_net_info: true,
        service_addresses: vec!["1.2.3.4:19999".parse().unwrap()],
        operator_key_is_legacy: false,
    };
    *f.seam.list.lock().unwrap() = Some(vec![entry]);
    f.credit(0, 9, COIN);
    f.rewrite(0, &id, |u| {
        let mut c: serde_json::Value =
            serde_json::from_str(u.contribution.as_deref().unwrap()).unwrap();
        c["owner_index"] = (c["owner_index"].as_u64().unwrap() + 1).into();
        u.contribution = Some(c.to_string());
    });
    let req = UpdateShareRequest {
        pro_tx_hash: txid.to_string(),
        share_index: 0,
        reward: RewardChoice::Refund,
    };
    let grant = f.grant(0, COIN);
    let e = f
        .run(f.mn().update_share(f.wallets[0], req, grant))
        .unwrap_err();
    assert!(matches!(e, MasternodesError::ShareNotMine), "{e:?}");
    assert!(f.net.sent().is_empty());
    assert!(f.run(f.mn().operations(f.wallets[0])).unwrap().is_empty());
}

/// As a key change, a payout change always pays its change: a coin that pays the
/// fee alone takes a second, or is refused.
#[test]
fn test_an_update_share_always_pays_its_change() {
    let f = fx(3, true);
    let (_, txid) = confirmed(&f, 50);
    f.follow();
    let entry = platform_wallet::masternode::MasternodeListSummary {
        pro_tx_hash: txid.to_byte_array(),
        service_address: Some("1.2.3.4:19999".parse().unwrap()),
        platform_http_port: None,
        operator_public_key: [1; 48],
        voting_key_id: [1; 20],
        platform_node_id: None,
        is_valid: true,
        is_evonode: false,
        has_extended_net_info: true,
        service_addresses: vec!["1.2.3.4:19999".parse().unwrap()],
        operator_key_is_legacy: false,
    };
    *f.seam.list.lock().unwrap() = Some(vec![entry]);
    let mined = f.seam.shared_mined.lock().unwrap().clone();
    for input in mined.iter().flat_map(|(_, tx, _)| &tx.input) {
        f.spend(0, input.previous_output);
    }
    let req = UpdateShareRequest {
        pro_tx_hash: txid.to_string(),
        share_index: 0,
        reward: RewardChoice::NewAddress,
    };
    let paying = f.credit(0, 9, COIN);
    let preview = || f.run(f.mn().preview_update_share(f.wallets[0], req.clone()));
    let with_change = preview().unwrap().fee;
    f.spend(0, paying);
    let value = with_change - 34 * crate::send::RECOMMENDED_FEE_PER_KB / 1_000;
    f.credit(0, 10, value);
    assert_eq!(
        send_code(&preview().unwrap_err()),
        "send.amount_with_fee_exceeds_balance"
    );
    f.credit(0, 11, value);
    f.run(
        f.mn()
            .update_share(f.wallets[0], req.clone(), f.grant(0, COIN)),
    )
    .unwrap();
    let sent = f.net.sent()[0].clone();
    assert_eq!((sent.input.len(), sent.output.len()), (2, 1));
}

#[test]
fn test_QT_127_update_share_sends_an_operation() {
    let f = fx(3, true);
    let (_, txid) = confirmed(&f, 50);
    f.follow();
    let entry = platform_wallet::masternode::MasternodeListSummary {
        pro_tx_hash: txid.to_byte_array(),
        service_address: Some("1.2.3.4:19999".parse().unwrap()),
        platform_http_port: None,
        operator_public_key: [1; 48],
        voting_key_id: [1; 20],
        platform_node_id: None,
        is_valid: true,
        is_evonode: false,
        has_extended_net_info: true,
        service_addresses: vec!["1.2.3.4:19999".parse().unwrap()],
        operator_key_is_legacy: false,
    };
    *f.seam.list.lock().unwrap() = Some(vec![entry]);
    f.credit(0, 9, COIN);
    let req = UpdateShareRequest {
        pro_tx_hash: txid.to_string(),
        share_index: 0,
        reward: RewardChoice::NewAddress,
    };
    let fee = f
        .run(f.mn().preview_update_share(f.wallets[0], req.clone()))
        .unwrap()
        .fee;
    let update = |max: u64| {
        let grant = f.grant(0, max);
        f.run(f.mn().update_share(f.wallets[0], req.clone(), grant))
    };
    assert_eq!(
        send_code(&update(fee - 1).unwrap_err()),
        "send.grant_exceeded"
    );
    assert!(f.net.sent().is_empty());

    let op = update(fee).unwrap();
    assert_eq!(op.kind, crate::masternodes::ProTxOperationKind::UpdateShare);
    assert_eq!(op.state, crate::masternodes::ProTxOperationState::Sent);
    assert_eq!(op.fee, fee);
    assert_eq!(op.pro_tx_hash.as_deref(), Some(txid.to_string().as_str()));
    let sent = f.net.sent();
    assert_eq!(sent.len(), 1);
    let tx = &sent[0];
    let fee_input = tx.input[0].previous_output;
    assert!(tx.input.iter().all(|i| !i.script_sig.is_empty()));
    let special =
        dw_protx::shared::SpecialTx::from_bytes(&dashcore::consensus::serialize(tx)).unwrap();
    assert_eq!(
        special.tx_type,
        dw_protx::shared::TRANSACTION_PROVIDER_UPDATE_SHARE
    );
    let p: dw_protx::shared::ProUpShareTx =
        dashcore::consensus::deserialize(&special.payload).unwrap();
    assert_eq!((p.pro_tx_hash, p.share_index), (txid, 0));
    assert_eq!(p.inputs_hash, special.inputs_hash());
    // Signed by share 0's owner key over the payload's hash.
    let owner = f.session_of(0, &only_session(&f)).rows[0]
        .owner_address
        .clone()
        .unwrap();
    let key_id = super::super::protx::keys::p2pkh_id(&owner, dashcore::Network::Regtest).unwrap();
    assert!(dw_protx::rules::signed_by(&p.sig, p.sign_hash(), key_id));
    assert!(f.locked(0).contains(&fee_input), "locked with its row");

    // D23: one at a time per masternode.
    let e = update(fee).unwrap_err();
    assert_eq!(code(e), "masternodes.update_pending");
    // MG-04's resend, over the new kind: shared sending, so refused with
    // the switch off (DEC-678).
    let refused = f.run(f.sending_off().resend_operation(
        f.wallets[0],
        op.id.clone(),
        f.grant(0, fee),
    ));
    assert!(
        matches!(refused, Err(MasternodesError::Unsupported { .. })),
        "{refused:?}"
    );
    assert_eq!(f.net.sent().len(), 1);
    let grant = f.grant(0, fee);
    f.run(f.mn().resend_operation(f.wallets[0], op.id.clone(), grant))
        .unwrap();
    let sent = f.net.sent();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1].txid(), tx.txid());
    let ops = f.run(f.mn().operations(f.wallets[0])).unwrap();
    assert_eq!(ops.len(), 1);
}

#[test]
fn abandoned_share_payout_change_releases_the_fee_input_and_can_still_confirm() {
    use crate::masternodes::ProTxOperationState;

    let f = fx(3, true);
    let (_, registration) = dissolve::listed(&f);
    let wallet = f.wallets[0];
    f.credit(0, 9, COIN);
    let request = UpdateShareRequest {
        pro_tx_hash: registration.to_string(),
        share_index: 0,
        reward: RewardChoice::NewAddress,
    };
    let update = || {
        f.run(
            f.mn()
                .update_share(wallet, request.clone(), f.grant(0, COIN)),
        )
    };
    let operation = update().unwrap();
    assert_eq!(operation.state, ProTxOperationState::Sent);
    let tx = f.net.sent()[0].clone();
    let fee_inputs: Vec<_> = tx.input.iter().map(|input| input.previous_output).collect();
    let locks = f.locked(0);
    assert!(fee_inputs.iter().all(|input| locks.contains(input)));

    f.run(f.session.write_marks(
        wallet,
        vec![(
            format!("abandoned:{}", tx.txid()),
            Some(dashcore::consensus::encode::serialize_hex(&tx)),
        )],
    ))
    .unwrap();
    f.follow();
    let state = || {
        f.run(f.mn().operations(wallet))
            .unwrap()
            .into_iter()
            .find(|row| row.id == operation.id)
            .unwrap()
            .state
    };
    assert_eq!(state(), ProTxOperationState::Abandoned);
    let locks = f.locked(0);
    assert!(fee_inputs.iter().all(|input| !locks.contains(input)));

    let resend = || {
        f.run(
            f.mn()
                .resend_operation(wallet, operation.id.clone(), f.grant(0, COIN)),
        )
    };
    assert!(matches!(
        resend(),
        Err(MasternodesError::OperationState { state }) if state == "abandoned"
    ));
    assert!(matches!(
        update(),
        Err(MasternodesError::UpdatePending { operation: id }) if id == operation.id
    ));

    f.session.hub.history.with_wallet(wallet, |history| {
        let txid = tx.txid();
        history.mark_abandoned(&[(txid, tx.clone())]);
        history.txs.get_mut(&txid).unwrap().instant_locked = true;
    });
    assert_eq!(state(), ProTxOperationState::Sent);
    assert!(matches!(
        resend(),
        Err(MasternodesError::OperationState { state }) if state == "abandoned"
    ));
    assert_eq!(f.net.sent().len(), 1);

    dissolve::confirm(&f, 0, tx, 101);
    f.tip(101);
    assert_eq!(state(), ProTxOperationState::Confirmed { height: 101 });
    let locks = f.locked(0);
    assert!(fee_inputs.iter().all(|input| !locks.contains(input)));
}

/// The id of wallet 0's one session.
fn only_session(f: &Fx) -> String {
    f.run(f.mn().shared_sessions(f.wallets[0])).unwrap()[0]
        .id
        .clone()
}

// ---- 0.1.x-bal §1: the replay window ----------------------------------------

impl Fx {
    /// Sets wallet `w`'s filter checkpoint in key-wallet, as a rewind does.
    fn checkpoint(&self, w: usize, height: u32) {
        let wallet = self.run(self.session.wallet(&self.wallets[w])).unwrap();
        self.run(async {
            crate::events::set_checkpoint(&mut wallet.state_mut().await.core_wallet, height)
        });
    }

    /// Wallet `w` reached checkpoint 1000, then a replay rewound it to 500.
    fn replaying(&self, w: usize) {
        self.checkpoint(w, 1_000);
        (self.session.hub).apply_wallet_event(
            &platform_wallet::events::WalletEvent::SyncHeightAdvanced {
                wallet_id: self.wallets[w].0,
                height: 1_000,
            },
        );
        self.checkpoint(w, 500);
    }
}

impl Fx {
    /// Whether wallet `w` refuses `call` while blocks the network replaced could not
    /// be taken out of it.
    fn waits_for_its_repair<T: std::fmt::Debug>(
        &self,
        w: usize,
        call: impl Fn() -> Result<T, MasternodesError>,
    ) -> bool {
        let live = self.session.live().unwrap();
        let followed = &live.store.forks.followed;
        followed.set_not_taken_back(self.wallets[w], true);
        let refused = call();
        followed.set_not_taken_back(self.wallets[w], false);
        refused.is_err_and(|e| matches!(e.engine(), Some(crate::EngineError::Storage(_))))
    }
}

fn replay_refusal<T: std::fmt::Debug>(r: Result<T, MasternodesError>) -> bool {
    r.is_err_and(|e| matches!(e.engine(), Some(crate::EngineError::RescanInProgress)))
}

/// 0.1.x-bal §1: a shared masternode's start and join reserve no coins
/// while a replay runs, and a refused call, however often, issues no
/// address (it is refused before `own_row`).
#[test]
fn test_QT_126_a_replay_holds_a_starts_coins() {
    let f = fx(2, true);
    f.credit(0, 1, 501 * COIN);
    f.credit(1, 2, 500 * COIN + 50_000);
    let issued = |w: usize| {
        let book = f
            .session
            .address_book(f.wallets[w], Some(crate::BookPurpose::Receive), None);
        f.run(book).unwrap().len()
    };
    f.replaying(0);
    let req = || request(&[("A", 500), ("B", 500)], FEE);
    let before = issued(0);
    for _ in 0..2 {
        assert!(replay_refusal(start(&f, 0, req())));
    }
    assert_eq!(issued(0), before, "a refused start issues no address");
    f.checkpoint(0, 1_000);
    let id = start(&f, 0, req()).unwrap().session.id;
    f.imported(1, &f.message(0, &id));
    f.replaying(1);
    let before = issued(1);
    let join = || {
        f.run(f.mn().join_shared(
            f.wallets[1],
            id.clone(),
            crate::masternodes::JoinSharedRequest {
                share_index: Some(1),
                reward: RewardChoice::NewAddress,
            },
        ))
    };
    for _ in 0..2 {
        assert!(replay_refusal(join()));
    }
    assert_eq!(issued(1), before, "a refused join issues no address");
    f.checkpoint(1, 1_000);
    join().unwrap();
}

/// Rows 59 and 65: the scan height an unseen dissolution's status reads
/// follows a fork truncation no event announced: a dissolution whose
/// masternode left a list above the new chain's height stays Sent.
#[test]
fn an_unseen_dissolution_stays_sent_after_a_silent_truncation() {
    use crate::masternodes::ProTxOperationState::{Confirmed, Sent};
    use platform_wallet::key_wallet_manager::WalletInterface;
    let f = fx(1, true);
    let wallet = f.wallets[0];
    f.checkpoint(0, 1_000);
    (f.session.hub).apply_wallet_event(&platform_wallet::events::WalletEvent::SyncHeightAdvanced {
        wallet_id: wallet.0,
        height: 1_000,
    });
    let hash = [7u8; 32];
    let row = dw_appdb::MasternodeOpRow {
        id: "a".into(),
        kind: "dissolve".into(),
        terms: "{}".into(),
        request: serde_json::json!({
            "pro_tx_hash": Txid::from_byte_array(hash).to_string(),
            "share_index": 0,
            "fee": 1_000,
            "penalty": 5,
            "actor_output": 0,
        })
        .to_string(),
        unsigned_tx: None,
        sign_address: None,
        sign_message: None,
        fee_inputs: "[]".into(),
        signed_tx: None,
        txid: None,
        pro_tx_hash: Some(Txid::from_byte_array(hash).to_string()),
        locked_collateral: false,
        fee: 1_000,
        created_at: 0,
        signed_at: None,
        sent_at: None,
        last_error: None,
    };
    let list = crate::masternodes::follow::ListView {
        synced: true,
        height: Some(950),
        entries: Vec::new(),
    };
    let status = |f: &Fx| {
        let (list_bound, scanned) = f.session.list_scan(wallet, &list);
        let view = super::dissolve::DissolutionView {
            list: list.clone(),
            list_bound,
            scanned,
            registered: [(hash, 940)].into_iter().collect(),
        };
        (scanned, super::dissolve::list_settled(&row, Sent, &view))
    };
    assert_eq!(status(&f), (1_000, Confirmed { height: 950 }));
    let manager = f.session.manager().unwrap();
    f.run(async {
        let wm = manager.wallet_manager_arc();
        wm.write().await.truncate_above(900).unwrap();
    });
    let guard = f.run(f.session.replay_guard(wallet, 0));
    let after = status(&f);
    eprintln!(
        "ROW5965 list at 950, silent truncation to 900: guard {guard:?}, scanned and status {after:?}"
    );
    assert_eq!(after.1, Sent, "{after:?}");
}

#[test]
fn ep_conflict_height_keeps_shared_stage_and_release_decisions() {
    use super::super::protx::ops::FinalBeats;
    use super::store::{ChainView, Loaded, derive_stage, releasable, session_hash};
    let f = fx(3, true);
    let id = three_approved(&f);
    f.both_signed(&id);
    for w in [0, 1] {
        if w == 0 {
            f.send(0, &id, 401 * COIN).unwrap();
        }
        let row = f.row(w, &id);
        let loaded = Loaded::of(row.clone(), dashcore::Network::Regtest).unwrap();
        let base_chain = f.run(f.session.shared_chain(f.wallets[w])).unwrap();
        let inputs = loaded.own_inputs();
        let own = session_hash(&loaded, &base_chain)
            .or_else(|| row.txid.as_ref().and_then(|id| id.parse().ok()));
        assert!(!inputs.is_empty());
        let mut history = base_chain.history().clone();
        for (seed, height) in [(71, 60), (72, 59), (73, 60)] {
            let tx = Transaction {
                version: 2,
                lock_time: seed,
                input: vec![dashcore::TxIn {
                    previous_output: inputs[0],
                    script_sig: Default::default(),
                    sequence: u32::MAX,
                    witness: Default::default(),
                }],
                output: vec![TxOut {
                    value: 1_000,
                    script_pubkey: Default::default(),
                }],
                special_transaction_payload: None,
            };
            history.insert(
                tx.txid(),
                crate::history::TxEntry {
                    tx,
                    context: key_wallet::transaction_checking::TransactionContext::InBlock(
                        key_wallet::transaction_checking::BlockInfo::new(
                            height,
                            dashcore::BlockHash::all_zeros(),
                            0,
                        ),
                    ),
                    instant_locked: false,
                    first_seen: None,
                    own_inputs: Default::default(),
                    abandoned: false,
                },
            );
        }
        let chain = ChainView::new(
            FinalBeats::on_chain(history.clone(), Some(60)),
            base_chain.unspent.clone(),
            base_chain.pending.clone(),
        );
        let original = chain
            .history()
            .iter()
            .filter(|(id, e)| {
                Some(**id) != own
                    && e.tx
                        .input
                        .iter()
                        .any(|input| inputs.contains(&input.previous_output))
            })
            .filter_map(|(_, e)| e.context.block_info().map(|b| b.height()))
            .min();
        assert_eq!(chain.beats.conflict_height(&inputs, own.as_ref()), original);
        assert_eq!(
            chain
                .beats
                .conflict_of(&inputs, own.as_ref(), &[])
                .map(|(_, h)| h),
            original
        );
        assert_eq!(derive_stage(&loaded, &chain), SharedStage::Conflicted);
        for tip in [59u32, 63, 64, 65] {
            let buried = |height: u32| tip.saturating_sub(height) + 1 >= 6;
            assert_eq!(
                releasable(&row, dashcore::Network::Regtest, &chain, buried),
                original.is_some_and(buried)
            );
        }
        if let Some(own) = own {
            let mut own_tx = history.values().next().unwrap().clone();
            own_tx.context = key_wallet::transaction_checking::TransactionContext::InBlock(
                key_wallet::transaction_checking::BlockInfo::new(
                    58,
                    dashcore::BlockHash::all_zeros(),
                    0,
                ),
            );
            history.insert(own, own_tx);
            let chain = ChainView::new(
                FinalBeats::on_chain(history, Some(60)),
                base_chain.unspent,
                base_chain.pending,
            );
            assert_eq!(
                derive_stage(&loaded, &chain),
                SharedStage::Confirmed { height: 58 }
            );
            assert!(releasable(&row, dashcore::Network::Regtest, &chain, |_| {
                false
            }));
        }
    }
}

fn assert_discard_refused(f: &Fx, w: usize, id: &str) {
    let e = f
        .run(f.mn().discard_shared_session(f.wallets[w], id.to_string()))
        .unwrap_err();
    assert_eq!(code(e), "masternodes.shared_stage");
}

/// `SharedSession.discardable` (MG-10 S5) reads the rule
/// `discard_shared_session` refuses by: true at every stage before `out_at`
/// for the coordinator and each participant, false from the `out_at` write
/// on, a crash between that write and the return included, with the call
/// refusing wherever it reads false.
#[test]
fn test_discardable_reads_the_discard_rule_at_every_stage() {
    let mut f = fx(3, true);
    f.credit(0, 1, 401 * COIN);
    f.credit(1, 2, 300 * COIN + 50_000);
    f.credit(2, 3, 350 * COIN);
    let inv = start(&f, 0, request(&[("A", 400), ("B", 300), ("C", 300)], FEE)).unwrap();
    let id = inv.session.id.clone();
    assert!(inv.session.discardable, "draft");
    for w in [1, 2] {
        let (s, _) = f.imported(w, &inv.message.text);
        assert_eq!(s.stage, SharedStage::Invited);
        assert!(s.discardable, "invited");
        let joined = f.join(w, &id);
        assert!(joined.session.discardable, "joined");
        f.imported(0, &joined.message.text);
    }
    assert!(f.session_of(0, &id).discardable, "every row in");
    let locked = f.lock(0, &id).unwrap();
    assert_eq!(locked.session.stage, SharedStage::Signing);
    assert!(locked.session.discardable, "locked");
    for w in [1, 2] {
        f.imported(w, &locked.message.text);
        let approved = f.approve(w, &id).unwrap();
        assert!(approved.session.discardable, "approved");
        f.imported(0, &approved.message.text);
    }
    let combined = f.session_of(0, &id);
    assert_eq!(combined.stage, SharedStage::Combined);
    assert!(combined.discardable, "combined");
    let signing_request = f.message(0, &id);

    f.imported(1, &signing_request);
    assert!(f.session_of(1, &id).discardable, "combined, unsigned");
    let signed = f.sign(1, &id, 301 * COIN).unwrap();
    assert_eq!(signed.session.stage, SharedStage::FundingSigned);
    assert!(!signed.session.discardable, "signed");
    assert_discard_refused(&f, 1, &id);
    f.imported(0, &signed.message.text);
    assert!(
        f.session_of(0, &id).discardable,
        "a coordinator holding a signature, its own inputs unsigned"
    );

    // A crash after the participant's `out_at` write, before the return.
    f.imported(2, &signing_request);
    *f.seam.crash.lock().unwrap() = Some(CrashPoint::SharedOut);
    assert!(f.sign(2, &id, 301 * COIN).is_err());
    *f.seam.crash.lock().unwrap() = None;
    assert!(f.row(2, &id).out_at.is_some());
    assert!(!f.session_of(2, &id).discardable, "out, never returned");
    assert_discard_refused(&f, 2, &id);
    f.restart();
    assert!(!f.session_of(2, &id).discardable, "out, after a restart");
    assert_discard_refused(&f, 2, &id);
    let signed = f.message(2, &id);
    f.imported(0, &signed);
    assert!(f.session_of(0, &id).discardable, "every other input signed");

    let sent = f.send(0, &id, 400 * COIN + FEE).unwrap();
    assert!(!sent.session.discardable, "sent");
    assert_discard_refused(&f, 0, &id);
}

/// A reserving session whose envelope no longer parses is skipped by
/// `shared_sessions` and refused by `shared_session`, yet listed from its
/// row by `unreadable_shared_sessions` as discardable; Discard frees its
/// coins, durably across a restart.
#[test]
fn test_an_unreadable_session_is_listed_and_discard_frees_its_coins() {
    let mut f = fx(3, true);
    let share = f.credit(0, 1, 400 * COIN + FEE);
    let req = || request(&[("A", 400), ("B", 300), ("C", 300)], FEE);
    let id = start(&f, 0, req()).unwrap().session.id;
    assert_eq!(f.locked(0), HashSet::from([share]));
    f.rewrite(0, &id, |u| u.envelope = "{\"not\": \"an envelope\"".into());
    let parsed = f.run(f.mn().shared_sessions(f.wallets[0])).unwrap();
    assert!(parsed.iter().all(|s| s.id != id));
    assert!(
        f.run(f.mn().shared_session(f.wallets[0], id.clone()))
            .is_err()
    );
    let listed = f
        .run(f.mn().unreadable_shared_sessions(f.wallets[0]))
        .unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, id);
    assert_eq!(listed[0].kind, crate::masternodes::SharedKind::Registration);
    assert_eq!(listed[0].role, SharedRole::Coordinator);
    assert!(listed[0].discardable);
    assert_eq!(listed[0].reserved, vec![share.to_string()]);
    f.run(f.mn().discard_shared_session(f.wallets[0], id.clone()))
        .unwrap();
    assert!(f.locked(0).is_empty());
    assert!(
        f.run(f.mn().unreadable_shared_sessions(f.wallets[0]))
            .unwrap()
            .is_empty()
    );
    f.restart();
    assert!(f.locked(0).is_empty(), "the unlock survives a restart");
    start(&f, 0, req()).unwrap();
    assert_eq!(f.locked(0), HashSet::from([share]));
}

/// An unreadable session that may be out is listed too, not discardable:
/// Discard is refused and its coins stay locked.
#[test]
fn test_an_unreadable_session_that_may_be_out_is_listed_not_discardable() {
    let f = fx(2, true);
    let id = two_joined(&f);
    let held = f.locked(1);
    assert!(!held.is_empty());
    assert!(
        f.db()
            .mark_shared_session_out_durable(&f.wallets[1].to_string(), &id, &[7], "tx", 1)
            .unwrap()
    );
    f.rewrite(1, &id, |u| u.envelope = "{\"not\": \"an envelope\"".into());
    let listed = f
        .run(f.mn().unreadable_shared_sessions(f.wallets[1]))
        .unwrap();
    assert_eq!(listed.len(), 1);
    assert!(!listed[0].discardable);
    assert!(
        f.run(f.mn().discard_shared_session(f.wallets[1], id.clone()))
            .is_err()
    );
    assert_eq!(f.locked(1), held);
}

/// A fee raised with `set_shared_fee` re-reserves the coordinator's coins;
/// Discard, which `discardable` allows, releases every one of them, durably:
/// after a restart a new session selects them again.
#[test]
fn test_a_discard_after_a_fee_change_frees_every_fee_coin() {
    let mut f = fx(3, true);
    let share = f.credit(0, 1, 400 * COIN + FEE);
    let extra = f.credit(0, 2, COIN);
    let req = || request(&[("A", 400), ("B", 300), ("C", 300)], FEE);
    let inv = start(&f, 0, req()).unwrap();
    let id = inv.session.id.clone();
    assert_eq!(f.locked(0), HashSet::from([share]));
    let raised = f
        .run(f.mn().set_shared_fee(f.wallets[0], id.clone(), 2 * FEE))
        .unwrap();
    assert_eq!(f.locked(0), HashSet::from([share, extra]));
    assert!(raised.session.discardable);
    f.run(f.mn().discard_shared_session(f.wallets[0], id.clone()))
        .unwrap();
    assert!(f.locked(0).is_empty());
    f.restart();
    assert!(f.locked(0).is_empty(), "the unlock survives a restart");
    let mut again = req();
    again.fee = 2 * FEE;
    let inv = start(&f, 0, again).unwrap();
    assert_eq!(inv.session.reserved.len(), 2);
    assert_eq!(f.locked(0), HashSet::from([share, extra]));
}

#[test]
fn a_shared_sessions_own_reservation_cannot_override_a_coin_exclusion() {
    let f = fx(1, true);
    let coin = f.credit(0, 1, 501 * COIN);
    let wallet = f.wallets[0];
    let outcome = start(&f, 0, request(&[("A", 500), ("B", 500)], FEE)).unwrap();
    let id = outcome.session.id;
    let row = f
        .db()
        .shared_session(&wallet.to_string(), &id)
        .unwrap()
        .unwrap();
    assert_eq!(f.locked(0), HashSet::from([coin]));
    assert!(
        f.run(f.session.reserved_inputs(wallet, &row, &[coin]))
            .is_ok()
    );

    f.session.hub.history.with_wallet(wallet, |h| {
        h.rescan_holds
            .insert(coin, crate::rescan_hold::RescanHold::new(0, 100));
    });
    let signing = f.run(f.session.reserved_inputs(wallet, &row, &[coin]));
    let new_fee = f.run(f.mn().set_shared_fee(wallet, id, 2 * FEE));
    assert_eq!((signing.is_ok(), new_fee.is_ok()), (false, false));
    assert_eq!(f.locked(0), HashSet::from([coin]));
}

/// The unreadable abandon spends every reserved coin, two here, at the
/// coin test's charge for both. While that spend's outcome is unknown the
/// listing offers no second abandon, and the call refuses `abandoning`
/// before anything is signed.
#[test]
fn test_an_unreadable_two_coin_abandon_spends_both_and_never_spends_them_twice() {
    let f = fx(3, true);
    f.credit(1, 7, 200 * COIN);
    f.credit(1, 8, 100 * COIN + 50_000);
    let id = three_approved_after_b(&f, COIN, RewardChoice::Refund, 1);
    f.imported(1, &f.message(0, &id));
    f.sign(1, &id, 301 * COIN).unwrap();
    let reserved = f.locked(1);
    assert_eq!(reserved.len(), 2);
    f.rewrite(1, &id, |u| u.envelope = "{\"not\": \"an envelope\"".into());
    let list = || {
        f.run(f.mn().unreadable_shared_sessions(f.wallets[1]))
            .unwrap()
    };
    let fee = list()[0].abandon_charge.expect("abandonable");
    assert_eq!(fee, super::recovery::spend_fee(2));
    let abandon = || {
        f.run(
            f.mn()
                .abandon_unreadable_shared_session(f.wallets[1], id.clone(), f.grant(1, fee)),
        )
    };
    f.net.unconfirm_next();
    abandon().unwrap();
    let row = f.row(1, &id);
    let spend: Transaction =
        dashcore::consensus::deserialize(row.abandon_tx.as_deref().unwrap()).unwrap();
    let spent: HashSet<_> = spend.input.iter().map(|i| i.previous_output).collect();
    assert_eq!(spent, reserved);
    let listed = list();
    assert!(!listed[0].abandonable, "the first spend may be out");
    assert_eq!(listed[0].abandon_charge, None);
    assert_stage(abandon().unwrap_err(), "abandoning");
    assert!(f.net.sent().is_empty());
    assert_eq!(
        abandon_log(&f.row(1, &id)).len(),
        1,
        "no second spend signed"
    );
}

/// F2: an unreadable registration whose funding signature went out.
/// `abandon_shared_session` refuses it before spending (it used to spend,
/// then fail to read the record back); `abandon_unreadable_shared_session`
/// spends a reserved coin back to the wallet and returns its listing, and
/// the follower releases the locks once that spend is final, and so buried. A session
/// that reads, and an unreadable one not out, are refused.
#[test]
fn test_an_unreadable_out_registration_is_abandoned_and_released_once_buried() {
    let f = fx(3, true);
    let id = abandoned_participant(&f);
    let reserved = f.locked(1);
    f.rewrite(1, &id, |u| u.envelope = "{\"not\": \"an envelope\"".into());
    assert!(f.abandon(1, &id).is_err());
    assert!(f.net.sent().is_empty(), "refused before any spend");
    let listed = f
        .run(f.mn().unreadable_shared_sessions(f.wallets[1]))
        .unwrap();
    assert!(listed[0].abandonable && !listed[0].discardable);
    // The coin test's charge: every reserved coin held, spent at once.
    let fee = listed[0].abandon_charge.expect("charged while abandonable");
    assert_eq!(fee, super::recovery::spend_fee(reserved.len()));
    let abandon = |w: usize, id: &str| {
        f.run(f.mn().abandon_unreadable_shared_session(
            f.wallets[w],
            id.to_string(),
            f.grant(w, fee),
        ))
    };
    let short = f.run(f.mn().abandon_unreadable_shared_session(
        f.wallets[1],
        id.clone(),
        f.grant(1, fee - 1),
    ));
    assert_eq!(send_code(&short.unwrap_err()), "send.grant_exceeded");
    assert!(f.net.sent().is_empty());
    let after = abandon(1, &id).unwrap();
    assert_eq!(after.id, id);
    let sent = f.net.sent();
    assert_eq!(sent.len(), 1);
    let spend = sent[0].clone();
    assert!(reserved.contains(&spend.input[0].previous_output));
    // The wallet's record of the spend (the test network records none).
    f.spend(1, spend.input[0].previous_output);
    let listed = f
        .run(f.mn().unreadable_shared_sessions(f.wallets[1]))
        .unwrap();
    assert!(!listed[0].abandonable, "no coin left to spend");
    assert_eq!(listed[0].abandon_charge, None);
    assert_eq!(f.locked(1), reserved, "kept until a block settles it");
    f.mine(spend, 60);
    f.tip(65);
    f.follow();
    assert_eq!(f.locked(1), reserved, "deep, not final: kept");
    f.chainlock(60);
    assert_stage(abandon(1, &id).unwrap_err(), "conflicted");
    f.follow();
    assert!(f.locked(1).is_empty(), "final, so buried");

    // The coordinator's own row of the session reads, and isn't out.
    assert_eq!(code(abandon(0, &id).unwrap_err()), "invalid_argument");
    f.rewrite(0, &id, |u| u.envelope = "{".into());
    assert_stage(abandon(0, &id).unwrap_err(), "sent");
    assert!(
        !f.run(f.mn().unreadable_shared_sessions(f.wallets[0]))
            .unwrap()[0]
            .abandonable
    );
}

/// `zero_penalty` warns only of an early period with no penalty: with no
/// early period there is nothing to leave early from.
#[test]
fn test_zero_penalty_warns_only_with_an_early_period() {
    for (period, penalty, warned) in [(0, 0, false), (1_000, 0, true), (1_000, COIN, false)] {
        let f = fx(2, true);
        f.credit(0, 1, 501 * COIN);
        let mut req = request(&[("A", 500), ("B", 500)], FEE);
        (req.terms.early_period_blocks, req.terms.early_penalty) = (period, penalty);
        let s = start(&f, 0, req).unwrap().session;
        assert_eq!(
            s.warnings.contains(&SharedWarning::ZeroPenalty),
            warned,
            "period {period}, penalty {penalty}"
        );
    }
}

/// Once this wallet signed an abandon spend, the session hands nothing on:
/// `next` is `nothing` and `shared_message` refuses `abandoning`, so the
/// Signed Contribution can't compete with the cancellation.
#[test]
fn test_an_abandoned_session_neither_offers_nor_gives_its_message() {
    let f = fx(3, true);
    let id = three_approved(&f);
    f.imported(1, &f.message(0, &id));
    f.sign(1, &id, 301 * COIN).unwrap();
    assert_eq!(f.session_of(1, &id).next, SharedNext::Copy);
    let message = || f.run(f.mn().shared_message(f.wallets[1], id.clone()));
    assert!(message().is_ok());
    f.abandon(1, &id).unwrap();
    let s = f.session_of(1, &id);
    assert_eq!(s.stage, SharedStage::FundingSigned);
    assert_eq!(s.next, SharedNext::Nothing);
    assert_stage(message().unwrap_err(), "abandoning");
}

/// A stored key-change session of wallet `w`, its message never read.
fn key_change_row(f: &Fx, w: usize) -> String {
    let id = "c".repeat(64);
    let row = dw_appdb::SharedSessionRow {
        id: id.clone(),
        kind: super::key_change::KIND.into(),
        role: "coordinator".into(),
        envelope: "{}".into(),
        my_shares: "{}".into(),
        contribution: None,
        reserved: "[]".into(),
        approved_terms: None,
        base_keys: None,
        signed_tx: None,
        txid: None,
        out_at: None,
        abandon_txid: None,
        created_at: 1,
        updated_at: 1,
        last_error: None,
        abandon_tx: None,
        abandon_log: None,
        legacy_bound: false,
        resend_marked: false,
    };
    f.db()
        .insert_shared_session_durable(&f.wallets[w].to_string(), &row, 1)
        .unwrap();
    id
}

/// A saved, signed MG-04 operation of wallet `w` and `kind`, its bytes
/// never read.
fn operation_row(f: &Fx, w: usize, kind: crate::masternodes::ProTxOperationKind) -> String {
    let id = super::super::protx::ops::new_id();
    let row = dw_appdb::MasternodeOpRow {
        id: id.clone(),
        kind: super::super::protx::ops::kind_name(kind).into(),
        terms: "{}".into(),
        request: "{}".into(),
        unsigned_tx: None,
        sign_address: None,
        sign_message: None,
        fee_inputs: String::new(),
        signed_tx: Some(vec![0]),
        txid: Some(Txid::from_byte_array([7; 32]).to_string()),
        pro_tx_hash: Some(Txid::from_byte_array([7; 32]).to_string()),
        locked_collateral: false,
        fee: 1_000,
        created_at: 1,
        signed_at: Some(1),
        sent_at: None,
        last_error: None,
    };
    f.db()
        .insert_masternode_op_durable(&f.wallets[w].to_string(), &row, &[], 1)
        .unwrap();
    id
}

/// #438: on mainnet the shared registration (start, fee, join, lock,
/// approve, sign, send), the reward change (and its resend) and the key
/// change (start, approve, send) refuse first, sending, locking and writing
/// nothing; the exits (discard, abandon, a dissolution's resend) still
/// run. On testnet none is refused as mainnet.
#[test]
fn test_QT_126_mainnet_refuses_shared_registration_and_key_change_sends() {
    use crate::masternodes::{JoinSharedRequest, KeepOr, KeyChangeRequest, ProTxOperationKind};
    let refusal = |r: &Result<(), MasternodesError>| {
        matches!(r, Err(MasternodesError::Unsupported { feature, field })
            if feature == "protx_sending" && field.as_deref() == Some("mainnet"))
    };
    let calls = |f: &Fx| -> Vec<(&'static str, Result<(), MasternodesError>)> {
        let mn = f.mn();
        let (w0, w1) = (f.wallets[0], f.wallets[1]);
        let sid = "ab".repeat(32);
        let kc = key_change_row(f, 0);
        let share = operation_row(f, 0, ProTxOperationKind::UpdateShare);
        let g = |w| f.grant(w, 500 * COIN);
        vec![
            (
                "start",
                start(
                    f,
                    0,
                    request(&[("a", 900 * COIN), ("b", 100 * COIN)], 1_000),
                )
                .map(drop),
            ),
            (
                "set fee",
                f.run(mn.set_shared_fee(w0, sid.clone(), 2_000)).map(drop),
            ),
            (
                "join",
                f.run(mn.join_shared(
                    w1,
                    sid.clone(),
                    JoinSharedRequest {
                        share_index: None,
                        reward: RewardChoice::Refund,
                    },
                ))
                .map(drop),
            ),
            (
                "lock",
                f.run(mn.lock_shared_terms(w0, sid.clone(), 1, g(0)))
                    .map(drop),
            ),
            (
                "approve",
                f.run(mn.approve_shared(w1, sid.clone(), "ab".repeat(32), g(1)))
                    .map(drop),
            ),
            (
                "sign",
                f.run(mn.sign_shared_funding(w1, sid.clone(), g(1)))
                    .map(drop),
            ),
            (
                "send",
                f.run(mn.send_shared_registration(w0, sid.clone(), g(0)))
                    .map(drop),
            ),
            (
                "update share",
                f.run(mn.update_share(
                    w0,
                    UpdateShareRequest {
                        pro_tx_hash: sid.clone(),
                        share_index: 0,
                        reward: RewardChoice::Refund,
                    },
                    g(0),
                ))
                .map(drop),
            ),
            (
                "resend update share",
                f.run(mn.resend_operation(w0, share, g(0))).map(drop),
            ),
            (
                "start key change",
                f.run(mn.start_key_change(
                    w0,
                    KeyChangeRequest {
                        pro_tx_hash: sid.clone(),
                        operator: KeepOr::Keep,
                        voting: KeepOr::Keep,
                    },
                    g(0),
                ))
                .map(drop),
            ),
            (
                "approve key change",
                f.run(mn.approve_maintenance(w0, kc.clone(), g(0), false))
                    .map(drop),
            ),
            (
                "send key change",
                f.run(mn.send_maintenance(w0, kc, g(0))).map(drop),
            ),
        ]
    };

    let f = fx_on(DashNetwork::Mainnet, 2, true);
    f.credit(0, 1, 1_000 * COIN);
    f.credit(1, 2, 200 * COIN);
    for (call, r) in calls(&f) {
        assert!(refusal(&r), "mainnet {call}: {r:?}");
    }
    assert!(f.net.sent().is_empty(), "nothing handed off");
    assert!(
        f.locked(0).is_empty() && f.locked(1).is_empty(),
        "no coin locked"
    );
    // The engine's own refusal of the sign and the send redeems neither
    // grant: both still redeem afterwards.
    let (w0, w1, sid) = (f.wallets[0], f.wallets[1], "ab".repeat(32));
    let (g0, g1) = (f.grant(0, 500 * COIN), f.grant(1, 500 * COIN));
    let sign = f.run(f.mn().sign_shared_funding(w1, sid.clone(), g1.clone()));
    assert!(refusal(&sign.map(drop)), "mainnet sign");
    let send = f.run(f.mn().send_shared_registration(w0, sid, g0.clone()));
    assert!(refusal(&send.map(drop)), "mainnet send");
    for (w, g) in [(0, &g0), (1, &g1)] {
        f.session
            .vault()
            .redeem_grant(g, dw_vault::GrantKind::MasternodeOp, Some(&f.wallets[w].0))
            .unwrap_or_else(|e| panic!("wallet {w}'s grant was consumed: {e:?}"));
    }
    let kc = "c".repeat(64);
    let abandon = f.run(
        f.mn()
            .abandon_shared_session(w0, kc.clone(), f.grant(0, COIN)),
    );
    assert!(!refusal(&abandon.map(drop)), "abandon refused on mainnet");
    let dissolve = operation_row(&f, 0, ProTxOperationKind::Dissolve);
    let resend = f.run(f.mn().resend_operation(w0, dissolve, f.grant(0, COIN)));
    assert!(
        !refusal(&resend.map(drop)),
        "a dissolution's resend refused on mainnet"
    );
    f.run(f.mn().discard_shared_session(w0, kc))
        .expect("discard runs on mainnet");

    let f = fx_on(DashNetwork::Testnet, 2, true);
    f.credit(0, 1, 1_000 * COIN);
    f.credit(1, 2, 200 * COIN);
    for (call, r) in calls(&f) {
        assert!(!refusal(&r), "testnet {call} refused as mainnet: {r:?}");
    }
}

#[test]
fn pasting_another_sessions_reply_or_standby_into_a_registration_sheet_leaves_sessions_unchanged() {
    let f = fx(2, true);
    f.credit(0, 1, 1_100 * COIN);
    f.credit(0, 3, 1_100 * COIN);
    f.credit(1, 2, 1_100 * COIN);
    let w0 = f.wallets[0];
    let mn = f.mn();

    let a = start(&f, 0, request(&[("A", 500), ("B", 500)], FEE)).unwrap();
    let b = start(&f, 0, request(&[("A", 500), ("B", 500)], FEE)).unwrap();
    let (id_a, id_b) = (a.session.id.clone(), b.session.id.clone());
    assert_ne!(id_a, id_b);

    // Participant joins session B, producing a valid reply for B at revision + 1.
    f.imported(1, &b.message.text);
    let b_reply = f
        .run(mn.join_shared(
            f.wallets[1],
            id_b.clone(),
            crate::masternodes::JoinSharedRequest {
                share_index: Some(1),
                reward: RewardChoice::NewAddress,
            },
        ))
        .unwrap();

    let a_before = f.session_of(0, &id_a);
    let b_before = f.session_of(0, &id_b);

    // Pasting B's reply into session A's sheet must refuse and leave both A and B unchanged.
    let err = f
        .run(mn.import_shared_message(w0, b_reply.message.text.clone(), Some(id_a.clone())))
        .unwrap_err();
    assert_message(err, "other_session");
    assert_eq!(f.session_of(0, &id_a).revision, a_before.revision);
    assert_eq!(f.session_of(0, &id_b).revision, b_before.revision);

    // Pasting a standby into session A's sheet must refuse and store no standby.
    let g = fx(3, true);
    let (_, pro_tx_hash) = dissolve::listed(&g);
    g.run(g.mn().create_standby(
        g.wallets[0],
        pro_tx_hash.to_string(),
        1_000,
        g.grant(0, 2 * COIN),
    ))
    .unwrap();
    let standby = g
        .run(g.mn().export_standby_at(
            g.wallets[0],
            pro_tx_hash.to_string(),
            0,
            1_000,
            g.grant(0, 0),
            1_700_000_000,
        ))
        .unwrap();
    let standby_hex = standby
        .text
        .lines()
        .skip_while(|l| !l.starts_with("IMMEDIATE"))
        .nth(1)
        .unwrap()
        .to_string();
    let standby_before = g
        .run(g.mn().standby(g.wallets[1], pro_tx_hash.to_string()))
        .unwrap();
    let reg_in_g = {
        g.credit(1, 99, 600 * COIN);
        let mut req = request(&[("A", 500), ("B", 500)], FEE);
        req.terms.service = "1.2.3.5:19999".into();
        start(&g, 1, req).unwrap().session.id
    };
    let err = g
        .run(
            g.mn()
                .import_shared_message(g.wallets[1], standby_hex, Some(reg_in_g)),
        )
        .unwrap_err();
    assert_message(err, "other_session");
    let standby_after = g
        .run(g.mn().standby(g.wallets[1], pro_tx_hash.to_string()))
        .unwrap();
    assert_eq!(
        standby_after, standby_before,
        "standby must not be stored into target wallet"
    );
}

#[test]
fn test_1232_coordinator_verifies_coparticipant_signatures_against_prevouts() {
    use dashcore::ScriptBuf;
    use dw_protx::shared::SpecialTx;
    use secp256k1::{Message as SecpMessage, SecretKey, ecdsa};

    let rewrite_b_script =
        |f: &Fx, id: &str, make_script: &dyn Fn(&SpecialTx, usize) -> ScriptBuf| {
            let row = f.row(0, id);
            let mut s = parse(&f.message(0, id));
            let mut tx = decode_frozen(&s).unwrap().tx;
            let b_coins = f.locked(1);
            let b_idx = tx
                .input
                .iter()
                .position(|i| b_coins.contains(&i.previous_output))
                .expect("B's input");
            tx.input[b_idx].script_sig = make_script(&tx, b_idx);
            s.protx = hex::encode(tx.to_bytes());
            f.db()
                .update_shared_session_durable(
                    &f.wallets[0].to_string(),
                    id,
                    &dw_appdb::SharedSessionUpdate {
                        envelope: s.to_text(),
                        my_shares: row.my_shares,
                        contribution: row.contribution,
                        approved_terms: row.approved_terms,
                        signed_tx: row.signed_tx,
                        txid: row.txid,
                        last_error: row.last_error,
                        updated_at: row.updated_at,
                    },
                )
                .unwrap();
        };

    // 1. Random bytes in co-participant scriptSig -> refused as bad_signature (share 1).
    let f = fx(3, true);
    let id = three_approved(&f);
    f.both_signed(&id);
    rewrite_b_script(&f, &id, &|_, _| {
        ScriptBuf::from_bytes(vec![0x51, 0xaa, 0xbb])
    });
    let err = f.send(0, &id, 400 * COIN + FEE).unwrap_err();
    assert!(
        matches!(&err, MasternodesError::SharedMessage { reason, share } if reason == "bad_signature" && *share == Some(1)),
        "random bytes: {err:?}"
    );
    assert!(f.net.sent().is_empty() && f.row(0, &id).out_at.is_none());

    // 2. Bad ECDSA signature (valid DER + pubkey shape, corrupted signature byte) -> refused.
    let f = fx(3, true);
    let id = three_approved(&f);
    f.both_signed(&id);
    rewrite_b_script(&f, &id, &|tx, idx| {
        let mut bytes = tx.input[idx].script_sig.to_bytes();
        bytes[10] ^= 0x01;
        ScriptBuf::from_bytes(bytes)
    });
    let err = f.send(0, &id, 400 * COIN + FEE).unwrap_err();
    assert!(
        matches!(&err, MasternodesError::SharedMessage { reason, share } if reason == "bad_signature" && *share == Some(1)),
        "corrupted signature: {err:?}"
    );
    assert!(f.net.sent().is_empty() && f.row(0, &id).out_at.is_none());

    // 3. Valid ECDSA signature by a different key (does not match prevout scriptPubKey) -> refused.
    let f = fx(3, true);
    let id = three_approved(&f);
    f.both_signed(&id);
    rewrite_b_script(&f, &id, &|tx, idx| {
        let sk = SecretKey::from_secret_bytes([0x42; 32]).unwrap();
        let pk = dashcore::PublicKey::new(sk.public_key());
        let script = ScriptBuf::new_p2pkh(&pk.pubkey_hash());
        let hash = tx.signature_hash_all(idx, &script).unwrap();
        let mut sig_bytes = ecdsa::sign(SecpMessage::from_digest(hash), &sk)
            .serialize_der()
            .to_vec();
        sig_bytes.push(0x01);
        dashcore::blockdata::script::Builder::new()
            .push_slice(dashcore::script::PushBytesBuf::try_from(sig_bytes).unwrap())
            .push_key(&pk)
            .into_script()
    });
    let err = f.send(0, &id, 400 * COIN + FEE).unwrap_err();
    assert!(
        matches!(&err, MasternodesError::SharedMessage { reason, share } if reason == "bad_signature" && *share == Some(1)),
        "wrong key signature: {err:?}"
    );
    assert!(f.net.sent().is_empty() && f.row(0, &id).out_at.is_none());

    // 4. Unfetchable prevout -> refused as prevout_unavailable before signing.
    let f = fx(3, true);
    let id = three_approved(&f);
    f.both_signed(&id);
    *f.seam.prevouts.lock().unwrap() = Some(std::collections::HashMap::new());
    let err = f.send(0, &id, 400 * COIN + FEE).unwrap_err();
    assert!(
        matches!(&err, MasternodesError::SharedMessage { reason, share } if reason == "prevout_unavailable" && share.is_some()),
        "missing prevout: {err:?}"
    );
    assert!(f.net.sent().is_empty() && f.row(0, &id).out_at.is_none());

    // 5. High-S ECDSA signature (valid consensus, non-standard mempool) -> refused as bad_signature.
    let f_highs = fx(3, true);
    let id_highs = three_approved(&f_highs);
    f_highs.both_signed(&id_highs);
    rewrite_b_script(&f_highs, &id_highs, &|tx, idx| {
        let mut pushes = tx.input[idx].script_sig.instructions();
        let (
            Some(Ok(dashcore::blockdata::script::Instruction::PushBytes(sig_push))),
            Some(Ok(dashcore::blockdata::script::Instruction::PushBytes(key_push))),
            None,
        ) = (pushes.next(), pushes.next(), pushes.next())
        else {
            panic!("expected P2PKH scriptSig");
        };
        let (&ht, der) = sig_push.as_bytes().split_last().unwrap();
        let compact = ecdsa::Signature::from_der(der).unwrap().serialize_compact();
        // Flip s -> n - s (secp256k1 curve order) to produce the high-S twin.
        let order: [u8; 32] = [
            0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
            0xff, 0xfe, 0xba, 0xae, 0xdc, 0xe6, 0xaf, 0x48, 0xa0, 0x3b, 0xbf, 0xd2, 0x5e, 0x8c,
            0xd0, 0x36, 0x41, 0x41,
        ];
        let mut high_s = [0u8; 32];
        let mut borrow = 0u16;
        for i in (0..32).rev() {
            let sub = u16::from(compact[32 + i]) + borrow;
            if u16::from(order[i]) >= sub {
                high_s[i] = (u16::from(order[i]) - sub) as u8;
                borrow = 0;
            } else {
                high_s[i] = (u16::from(order[i]) + 256 - sub) as u8;
                borrow = 1;
            }
        }
        let mut high_compact = compact;
        high_compact[32..].copy_from_slice(&high_s);
        let mut high_der = ecdsa::Signature::from_compact(&high_compact)
            .unwrap()
            .serialize_der()
            .to_vec();
        high_der.push(ht);
        dashcore::blockdata::script::Builder::new()
            .push_slice(dashcore::script::PushBytesBuf::try_from(high_der).unwrap())
            .push_slice(key_push)
            .into_script()
    });
    let err = f_highs.send(0, &id_highs, 400 * COIN + FEE).unwrap_err();
    assert!(
        matches!(&err, MasternodesError::SharedMessage { reason, share } if reason == "bad_signature" && *share == Some(1)),
        "high-S signature: {err:?}"
    );
    assert!(f_highs.net.sent().is_empty() && f_highs.row(0, &id_highs).out_at.is_none());

    // 6. Valid co-signatures with available prevouts -> passes and hands off.
    *f.seam.prevouts.lock().unwrap() = None;
    f.send(0, &id, 400 * COIN + FEE).unwrap();
    assert_eq!(f.net.sent().len(), 1);
}
