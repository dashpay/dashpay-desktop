//! Requests through a session's own SDK, built from its options as every
//! session's is, for other crates' tests (MG-03 D37), and DP5-02's
//! invitation maker for its T2. Compiled only with the `test-support`
//! feature in a debug build: dwcli's dev-dependency and its
//! `invitation-create-test` feature are all that enable it, so a debug
//! build of dw-engine with it has this API (hidden from its docs), and a
//! release or dist build, which has no `debug_assertions`, never does
//! (D40; dwcli refuses the feature in such a build, DP5-02 D18).

use dash_sdk::platform::Fetch;
use dash_sdk::query_types::IdentityBalance;
use dpp::prelude::Identifier;

use crate::{EngineError, NetworkSession};

/// The block filter policy a new SPV client would share with this session.
pub fn retains_block_filters(session: &NetworkSession) -> bool {
    session
        .spv_config()
        .unwrap()
        .retain_filters
        .load(std::sync::atomic::Ordering::Relaxed)
}

/// The credits read's request (an identity balance, MG-03 §6) with no
/// masternode list: whether it succeeded.
pub async fn fetch_identity_balance(
    session: &NetworkSession,
    identity: [u8; 32],
) -> Result<bool, EngineError> {
    let sdk = session.manager()?.sdk_arc();
    let fetch = async move {
        Ok(IdentityBalance::fetch(&sdk, Identifier::from(identity))
            .await
            .is_ok())
    };
    session.on_runtime(fetch).await
}

/// The shared-masternode facade with sending set by hand (MG-04b r2-m4,
/// DEC-678): whatever `SHARED_SENDING` says, the calls that produce bytes
/// the network accepts send or refuse `unsupported` as `can_send` says, for
/// the in-process session tests of other crates. Compiled only where this
/// module is (a debug build with `test-support`); the release check
/// (`tests/mg04b_release_check.rs`) proves it absent from a release build.
pub fn shared_masternodes_with_send_override(
    session: &std::sync::Arc<NetworkSession>,
    can_send: bool,
) -> crate::masternodes::Masternodes {
    crate::masternodes::Masternodes::with_shared_send(session, can_send)
}

impl crate::TestSupportProbe {
    /// Present only where this module is compiled.
    pub const SHARED_SEND_OVERRIDE: bool = true;
}

/// A DashPay invitation of `duffs` funded by wallet `wallet` (DP5-02 T2,
/// dwcli's test-only `invite create`): the library builds, tracks and
/// broadcasts the voucher lock at the DIP-13 invitation account, signed by
/// the vault under a `Registration` lease of `grant`, and waits for its
/// proof (InstantSend, or a ChainLock after the library's window). The
/// link carries that proof and the voucher key, derived here from `phrase`
/// at the lock's path: the engine's signers export no private key.
/// `inviter` is the link's `du`. Returns the link, a bearer secret.
pub async fn create_invitation(
    session: &std::sync::Arc<NetworkSession>,
    wallet: crate::WalletId,
    grant: String,
    duffs: u64,
    inviter: Option<String>,
    phrase: &[u8],
) -> Result<zeroize::Zeroizing<String>, crate::platform::PlatformError> {
    use crate::platform::PlatformError;
    use dash_sdk::platform::dashpay::{InviterInfo, encode_invitation_uri};
    use dpp::secp256k1::SecretKey;
    use key_wallet::bip32::ExtendedPrivKey;
    use platform_wallet::AssetLockFundingType;
    use platform_wallet::wallet::identity::network::{MAX_INVITATION_DUFFS, MIN_INVITATION_DUFFS};
    use zeroize::Zeroize;

    if !(MIN_INVITATION_DUFFS..=MAX_INVITATION_DUFFS).contains(&duffs) {
        return Err(PlatformError::InvalidArgument {
            detail: format!(
                "an invitation is {MIN_INVITATION_DUFFS}..={MAX_INVITATION_DUFFS} duffs"
            ),
        });
    }
    let secret = dw_vault::mnemonic::derive_secret(phrase, b"", false).map_err(|e| {
        PlatformError::InvalidArgument {
            detail: e.to_string(),
        }
    })?;
    let lease = session
        .begin_lease(wallet, crate::platform::FlowKind::Registration, &[grant])
        .await?;
    let signer = lease.uncounted_funding_signer()?;
    let (_, lib) = crate::platform::registration_flow::PwLib::open(session, wallet).await?;
    let network = lib.sdk.network;
    let created = session
        .on_runtime(async move {
            Ok(lib
                .wallet
                .asset_locks()
                .create_funded_asset_lock_proof(
                    duffs,
                    0,
                    AssetLockFundingType::IdentityInvitation,
                    0,
                    &signer,
                )
                .await)
        })
        .await?;
    let (proof, path, _) = created?;
    let mut master = ExtendedPrivKey::new_master(network, &secret.seed[..]).map_err(|e| {
        PlatformError::Internal {
            detail: e.to_string(),
        }
    })?;
    let child = master.derive_priv(&path);
    master.private_key.zeroize();
    let mut child = child.map_err(|e| PlatformError::Internal {
        detail: e.to_string(),
    })?;
    let mut voucher = SecretKey::from_secret_bytes(*child.private_key.to_bytes()).map_err(|e| {
        PlatformError::Internal {
            detail: e.to_string(),
        }
    })?;
    child.private_key.zeroize();
    let inviter = inviter.map(|username| InviterInfo {
        username: Some(username),
        display_name: None,
        avatar_url: None,
    });
    let uri = encode_invitation_uri(&voucher, network, &proof, inviter.as_ref());
    voucher.non_secure_erase();
    Ok(zeroize::Zeroizing::new(
        uri.map_err(platform_wallet::PlatformWalletError::from)?,
    ))
}

/// What [`hold_close_fence`] holds.
pub enum CloseFence {
    /// The load fence, as a wallet load in flight holds it.
    WalletLoad,
    /// The close preflight and an operation guard, as a signing shielded
    /// call holds them.
    ShieldedSpend,
    /// An operation guard, as any operation in flight holds it.
    Operation,
    /// The close preflight and an operation guard, as a fund or Finish
    /// waiting on its wallet's start-up holds them.
    Preparing,
}

/// A fence held by [`hold_close_fence`]. Dropping it returns once the fence
/// is released, so a close asked right after is not refused by it.
pub struct HeldCloseFence {
    release: Option<tokio::sync::oneshot::Sender<()>>,
    released: std::sync::mpsc::Receiver<()>,
}

impl Drop for HeldCloseFence {
    fn drop(&mut self) {
        drop(self.release.take());
        let _ = self.released.recv();
    }
}

/// Holds `fence` of `session` until the returned guard is dropped, so an
/// in-app close of it is refused: `wallet` once it waited `load_wait`,
/// `shielded_spend_unresolved`, or (a switch's close) preparing or not
/// drained. Call it
/// off the engine's runtime.
pub fn hold_close_fence(
    session: &std::sync::Arc<NetworkSession>,
    fence: CloseFence,
    load_wait: std::time::Duration,
) -> HeldCloseFence {
    *session.close_load_wait.lock().unwrap() = Some(load_wait);
    let (held_tx, held) = std::sync::mpsc::channel();
    let (done_tx, done) = std::sync::mpsc::channel::<()>();
    let (release, released) = tokio::sync::oneshot::channel::<()>();
    let s = std::sync::Arc::clone(session);
    session.rt.spawn(async move {
        let (mut _load, mut _call) = (None, None);
        match fence {
            CloseFence::WalletLoad => _load = Some(s.platform.wallet_loads.read().await),
            CloseFence::ShieldedSpend | CloseFence::Preparing => {
                _call = Some(s.platform.close_preflight.read().await);
            }
            CloseFence::Operation => {}
        }
        let _waiting = matches!(fence, CloseFence::Preparing).then(|| s.platform.waiting());
        let _op = match fence {
            CloseFence::WalletLoad => None,
            _ => Some(s.enter().await.expect("the session is open")),
        };
        let _ = held_tx.send(());
        let _ = released.await;
        drop((_waiting, _load, _call, _op));
        drop(done_tx);
    });
    held.recv().expect("the fence is held");
    HeldCloseFence {
        release: Some(release),
        released: done,
    }
}

/// SPV of `session` looks as if dash-spv had read the stored blocks for as
/// long as a start may take.
pub fn hang_start(session: &NetworkSession) {
    let mut tracker = session.hub.tracker();
    tracker.check_begins();
    tracker.check_opens(crate::sync::Opening::Read);
    tracker.checking_since(crate::sync::CHECK_STUCK);
}

/// Every lease of `session`, ended ones too, has `calls` library calls
/// running.
pub fn set_lease_calls(session: &NetworkSession, calls: u32) {
    (session.leases).with_j(|inner, _| {
        for lease in inner.leases.values_mut() {
            lease.calls = calls;
        }
    });
}

/// Marks `wallet` mixing (or not) without starting its loop.
pub fn set_mixing(session: &NetworkSession, wallet: crate::WalletId, mixing: bool) {
    session.coinjoin.set_mixing_for_test(wallet, mixing);
}

/// Opens one mixing session of `wallet` with no masternode behind it, or
/// (`open` false) drops every open session of `wallet`.
pub fn set_open_mixing_session(session: &NetworkSession, wallet: crate::WalletId, open: bool) {
    session.coinjoin.set_open_session_for_test(wallet, open);
}

/// A closed session of `wallet` that signed its round holds an input since
/// now, reserved to it, until the wallet sees the round or the observation
/// timeout passes.
pub fn hold_signed_round_input(session: &NetworkSession, wallet: crate::WalletId) {
    let input = dashcore::OutPoint::new(dashcore::hashes::Hash::from_byte_array([7; 32]), 0);
    let owner = crate::send::SpendOwner::mixing_session();
    session.spends.reserve(wallet, owner, [input]);
    session.coinjoin.hold_for_test(wallet, input, owner);
}

/// Holds the next Platform send of `session` (`DashPay::platform_send`)
/// before it starts, until the returned sender is dropped. The receiver
/// hears once it is held.
pub fn hold_platform_send(
    session: &NetworkSession,
) -> (
    std::sync::mpsc::Receiver<()>,
    tokio::sync::oneshot::Sender<()>,
) {
    let (reached_tx, reached) = std::sync::mpsc::channel();
    let (release, released) = tokio::sync::oneshot::channel();
    *session.hold_platform_send.lock().unwrap() = Some((reached_tx, released));
    (reached, release)
}

/// The txids `wallet`'s durable sent marks name
/// (`tx_actions::SENT_PREFIX`), straight from the app database.
pub fn sent_marks(session: &NetworkSession, wallet: crate::WalletId) -> Vec<String> {
    let live = session.live().expect("a live session");
    let prefix = crate::tx_actions::SENT_PREFIX;
    (live.appdb.settings_with_prefix(&wallet.to_string(), prefix))
        .expect("read the sent marks")
        .into_iter()
        .map(|(key, _)| key[prefix.len()..].to_string())
        .collect()
}

/// How many settings of `wallet` belong to its two-step payments, straight
/// from the app database.
pub fn route_settings(session: &NetworkSession, wallet: crate::WalletId) -> usize {
    let live = session.live().expect("a live session");
    (live
        .appdb
        .settings_with_prefix(&wallet.to_string(), "send-route"))
    .expect("read the two-step payments")
    .len()
}

/// Records `txid` as the durable payment of `invoice`, as a broadcast's
/// send record does, so other crates can see a paid invoice offline.
pub fn bind_invoice_payment(session: &NetworkSession, invoice: [u8; 32], txid: &str) {
    let live = session.live().expect("a live session");
    (live.appdb)
        .set_setting_durable(
            crate::send::INVOICE_SCOPE,
            &hex::encode(invoice),
            Some(txid),
        )
        .expect("record the invoice payment");
}

/// Tracks `pro_tx_hash` with no masternode list, as the engine's own
/// tracking tests do, so another crate can attach keys to it.
pub fn track_unlisted(session: &NetworkSession, pro_tx_hash: [u8; 32]) {
    let service = (session.manager())
        .expect("a live session")
        .tracked_masternodes_service();
    service
        .track_blocking(pro_tx_hash, None)
        .expect("track the masternode");
}

/// Ends every wallet's unfinished replay as SPV would with nothing new to
/// find: its checkpoint back at the replay's target, stored, and the record
/// settled. For a data root opened offline, which has no blocks to replay.
/// Each replay must hold the wallet's spends until then. Returns every
/// wallet with a replay record, cancelled or not.
pub async fn finish_replays(session: &NetworkSession) -> Vec<FinishedReplay> {
    use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;
    use platform_wallet::changeset::{
        CoreChangeSet, PlatformWalletChangeSet, PlatformWalletPersistence,
    };
    use platform_wallet::key_wallet_manager::WalletInterface;
    let live = session.live().expect("a live session");
    let mut finished = Vec::new();
    for id in live.manager.wallet_ids().await {
        let record = (live.replay.get(crate::WalletId(id)).await).expect("read the replay record");
        let wallet = crate::WalletId(id);
        let Some(record) = record else {
            continue;
        };
        if record.cancelled {
            finished.push(FinishedReplay {
                wallet,
                from_birth: false,
                processed_rise: 0,
            });
            continue;
        }
        assert!(
            session.replay_guard(wallet, 0).await.is_err(),
            "a spend of {wallet} waits for its replay"
        );
        let birth = crate::keys::birth_checkpoint(&live.manager, wallet).await;
        let height = record.target;
        let processed_rise = {
            let wm = live.manager.wallet_manager_arc();
            let mut wm = wm.write().await;
            let before =
                (wm.get_wallet_info(&id)).map_or(height, |i| i.core_wallet.last_processed_height());
            wm.update_wallet_synced_height(&id, height);
            wm.update_wallet_last_processed_height(&id, height);
            height.saturating_sub(before)
        };
        (session.hub).apply_wallet_event(
            &platform_wallet::events::WalletEvent::SyncHeightAdvanced {
                wallet_id: id,
                height,
            },
        );
        let core = CoreChangeSet {
            last_processed_height: Some(height),
            synced_height: Some(height),
            ..Default::default()
        };
        let changeset = PlatformWalletChangeSet {
            core: Some(core),
            ..Default::default()
        };
        live.store
            .store(id, changeset)
            .expect("store the checkpoint");
        live.store.flush(id).expect("flush the checkpoint");
        finished.push(FinishedReplay {
            wallet,
            from_birth: record.reached <= birth,
            processed_rise,
        });
    }
    live.replay.settled().await;
    finished
}

/// A replay [`finish_replays`] ended.
pub struct FinishedReplay {
    pub wallet: crate::WalletId,
    /// It ran from the wallet's birth checkpoint or below.
    pub from_birth: bool,
    /// How far it raised the wallet's processed height, which coins'
    /// confirmations count from.
    pub processed_rise: u32,
}

/// Inserts a signed, unsent `masternode_ops` row of `kind` for `wallet`,
/// with no network or masternode list, so other crates can exercise
/// `resend_operation` against a stored row. Returns the row id.
pub fn seed_masternode_op(
    session: &NetworkSession,
    wallet: crate::WalletId,
    kind: crate::masternodes::ProTxOperationKind,
    id: &str,
) -> String {
    use crate::masternodes::{MasternodeType, ProTxOperationKind, ProTxTerms};
    use dashcore::{OutPoint, ScriptBuf, Transaction, TxIn, TxOut, Txid};

    let live = session.live().expect("a live session");
    let pro_tx_hash = "ab".repeat(32);
    let tx = Transaction {
        version: 3,
        lock_time: 0,
        input: vec![TxIn {
            previous_output: OutPoint::new(Txid::from_byte_array([0x11; 32]), 0),
            ..Default::default()
        }],
        output: vec![TxOut {
            value: 100_000,
            script_pubkey: ScriptBuf::new(),
        }],
        special_transaction_payload: None,
    };
    let signed_tx = dashcore::consensus::serialize(&tx);
    let txid = tx.txid().to_string();
    let fee = 1_000;
    let terms = ProTxTerms {
        masternode_type: MasternodeType::Regular,
        version: 2,
        service: "203.0.113.7:19999".into(),
        owner_address: String::new(),
        owner_index: Some(0),
        voting_address: String::new(),
        voting_index: Some(0),
        operator_public_key: "8".repeat(96),
        operator_index: None,
        operator_reward: 0,
        payout_address: String::new(),
        collateral: None,
        collateral_outpoint: None,
        collateral_address: None,
        platform: None,
        platform_node_index: None,
    };
    let request = match kind {
        ProTxOperationKind::Dissolve => serde_json::to_string(&serde_json::json!({
            "pro_tx_hash": pro_tx_hash,
            "share_index": 0,
            "fee": fee,
            "penalty": 0,
            "actor_output": 100_000,
        }))
        .unwrap(),
        _ => "{}".into(),
    };
    let kind_str = match kind {
        ProTxOperationKind::Registration => "registration",
        ProTxOperationKind::UpdateRegistrar => "update_registrar",
        ProTxOperationKind::UpdateShare => "update_share",
        ProTxOperationKind::Dissolve => "dissolve",
    };
    let row = dw_appdb::MasternodeOpRow {
        id: id.into(),
        kind: kind_str.into(),
        terms: serde_json::to_string(&terms).unwrap(),
        request,
        unsigned_tx: None,
        sign_address: None,
        sign_message: None,
        fee_inputs: "[]".into(),
        signed_tx: Some(signed_tx),
        txid: Some(txid),
        pro_tx_hash: Some(pro_tx_hash),
        locked_collateral: false,
        fee,
        created_at: 1,
        signed_at: Some(1),
        sent_at: None,
        last_error: Some("send.no_peers".into()),
    };
    live.appdb
        .insert_masternode_op_durable(&wallet.to_string(), &row, &[], 1)
        .expect("insert seeded masternode op");
    id.into()
}

/// A draft's recipients as `(address, amount, subtract_fee)`, so another
/// crate can see what a prepare will sign.
pub fn draft_recipients(draft: &crate::TxDraft) -> Vec<(String, u64, bool)> {
    draft.recipients_for_test()
}

/// Credits wallet `id` with one confirmed coin of `value` duffs, outpoint
/// `[seed; 32]:0`, on its first receive address, as the engine's own send
/// tests do: another crate's test can then prepare a real transaction.
pub async fn credit_confirmed_coin(
    session: &std::sync::Arc<NetworkSession>,
    id: crate::WalletId,
    seed: u8,
    value: u64,
) -> Result<dashcore::OutPoint, EngineError> {
    credit(session, id, seed, value, false).await
}

/// [`credit_confirmed_coin`] of a transaction the wallet's history has, which
/// an unsigned transaction spending the coin carries along.
pub async fn credit_coin_with_its_transaction(
    session: &std::sync::Arc<NetworkSession>,
    id: crate::WalletId,
    seed: u8,
    value: u64,
) -> Result<dashcore::OutPoint, EngineError> {
    credit(session, id, seed, value, true).await
}

async fn credit(
    session: &std::sync::Arc<NetworkSession>,
    id: crate::WalletId,
    seed: u8,
    value: u64,
    in_history: bool,
) -> Result<dashcore::OutPoint, EngineError> {
    let inner = std::sync::Arc::clone(session);
    session
        .on_runtime(async move {
            let wallet = inner.wallet(&id).await?;
            let address = wallet.core().next_receive_address_for_account(0).await?;
            let mut outpoint =
                dashcore::OutPoint::new(dashcore::Txid::from_byte_array([seed; 32]), 0);
            if in_history {
                let tx = dashcore::Transaction {
                    version: 2,
                    lock_time: 0,
                    input: vec![dashcore::TxIn {
                        previous_output: outpoint,
                        script_sig: dashcore::ScriptBuf::new(),
                        sequence: u32::MAX,
                        witness: dashcore::Witness::default(),
                    }],
                    output: vec![dashcore::TxOut {
                        value,
                        script_pubkey: address.script_pubkey(),
                    }],
                    special_transaction_payload: None,
                };
                outpoint = dashcore::OutPoint::new(tx.txid(), 0);
                inner.hub.history.with_wallet(id, |h| {
                    h.txs.insert(
                        tx.txid(),
                        crate::history::TxEntry {
                            tx,
                            context: key_wallet::transaction_checking::TransactionContext::Mempool,
                            instant_locked: false,
                            first_seen: None,
                            own_inputs: Default::default(),
                            abandoned: false,
                        },
                    )
                });
            }
            let mut utxo = key_wallet::Utxo::new(
                outpoint,
                dashcore::TxOut {
                    value,
                    script_pubkey: address.script_pubkey(),
                },
                address,
                1,
                false,
            );
            utxo.is_confirmed = true;
            let mut state = crate::wallet_read::info_mut_of(&wallet).await?;
            state
                .core_wallet
                .accounts
                .standard_bip44_accounts
                .get_mut(&0)
                .expect("BIP44 account 0")
                .utxos
                .insert(outpoint, utxo);
            Ok(outpoint)
        })
        .await
}

/// Makes `draft`'s broadcast hand-off fail: with its outcome unknown when
/// `maybe_sent` (the engine keeps the transaction's record), else refused by
/// the network before it left (the record is dropped).
pub fn fail_broadcasts(draft: &crate::TxDraft, maybe_sent: bool) {
    struct Fail(bool);
    impl crate::send::TestBroadcaster for Fail {
        fn before_entry(&self) -> std::pin::Pin<Box<dyn Future<Output = ()> + Send>> {
            Box::pin(async {})
        }

        fn broadcast(
            &self,
            _: &dashcore::Transaction,
            _: bool,
        ) -> std::pin::Pin<
            Box<
                dyn Future<Output = Result<dashcore::Txid, platform_wallet::PlatformWalletError>>
                    + Send,
            >,
        > {
            let error = match self.0 {
                true => platform_wallet::PlatformWalletError::TransactionBroadcastUnconfirmed(
                    "no answer".into(),
                ),
                false => {
                    platform_wallet::PlatformWalletError::TransactionBroadcast("rejected".into())
                }
            };
            Box::pin(async move { Err(error) })
        }
    }
    *draft.broadcaster.lock().unwrap() = Some(std::sync::Arc::new(Fail(maybe_sent)));
}

/// Makes `draft`'s broadcast stop for good: before the sent mark is
/// written when `before_mark` (nothing recorded, nothing handed off), else
/// at the hand-off, after the mark (an app stopped there, when its caller is
/// dropped).
pub fn hang_broadcasts(draft: &crate::TxDraft, before_mark: bool) {
    struct Hang(bool);
    impl crate::send::TestBroadcaster for Hang {
        fn before_entry(&self) -> std::pin::Pin<Box<dyn Future<Output = ()> + Send>> {
            Box::pin(async {})
        }

        fn after_record(&self) -> std::pin::Pin<Box<dyn Future<Output = ()> + Send>> {
            match self.0 {
                true => Box::pin(std::future::pending()),
                false => Box::pin(async {}),
            }
        }

        fn broadcast(
            &self,
            _: &dashcore::Transaction,
            _: bool,
        ) -> std::pin::Pin<
            Box<
                dyn Future<Output = Result<dashcore::Txid, platform_wallet::PlatformWalletError>>
                    + Send,
            >,
        > {
            Box::pin(std::future::pending())
        }
    }
    *draft.broadcaster.lock().unwrap() = Some(std::sync::Arc::new(Hang(before_mark)));
}

/// Makes `draft`'s broadcast wait at the hand-off, after the mark, until the
/// returned semaphore has a permit; then the network takes it.
pub fn hold_broadcasts(draft: &crate::TxDraft) -> std::sync::Arc<tokio::sync::Semaphore> {
    struct Hold(std::sync::Arc<tokio::sync::Semaphore>);
    impl crate::send::TestBroadcaster for Hold {
        fn before_entry(&self) -> std::pin::Pin<Box<dyn Future<Output = ()> + Send>> {
            Box::pin(async {})
        }

        fn broadcast(
            &self,
            tx: &dashcore::Transaction,
            _: bool,
        ) -> std::pin::Pin<
            Box<
                dyn Future<Output = Result<dashcore::Txid, platform_wallet::PlatformWalletError>>
                    + Send,
            >,
        > {
            let (gate, txid) = (std::sync::Arc::clone(&self.0), tx.txid());
            Box::pin(async move {
                let _ = gate.acquire().await;
                Ok(txid)
            })
        }
    }
    let gate = std::sync::Arc::new(tokio::sync::Semaphore::new(0));
    *draft.broadcaster.lock().unwrap() =
        Some(std::sync::Arc::new(Hold(std::sync::Arc::clone(&gate))));
    gate
}

/// Makes `draft`'s broadcast hand-off succeed without SPV: the library's
/// network call is stood in for and accepts the transaction; everything the
/// engine does before and after it (the order binding, the send record)
/// runs as in production. Returns the number of hand-offs entered.
pub fn accept_broadcasts(draft: &crate::TxDraft) -> std::sync::Arc<std::sync::atomic::AtomicUsize> {
    struct Accept(std::sync::Arc<std::sync::atomic::AtomicUsize>);
    impl crate::send::TestBroadcaster for Accept {
        fn before_entry(&self) -> std::pin::Pin<Box<dyn Future<Output = ()> + Send>> {
            Box::pin(async {})
        }

        fn broadcast(
            &self,
            tx: &dashcore::Transaction,
            _: bool,
        ) -> std::pin::Pin<
            Box<
                dyn Future<Output = Result<dashcore::Txid, platform_wallet::PlatformWalletError>>
                    + Send,
            >,
        > {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let txid = tx.txid();
            Box::pin(async move { Ok(txid) })
        }
    }
    let entered = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    *draft.broadcaster.lock().unwrap() =
        Some(std::sync::Arc::new(Accept(std::sync::Arc::clone(&entered))));
    entered
}

/// Shows the wallets the signed transaction `raw`, InstantSend-locked, as the
/// network would.
pub async fn see_locked(
    session: &std::sync::Arc<NetworkSession>,
    raw: &[u8],
) -> Result<(), EngineError> {
    use dash_spv::EventHandler;
    use platform_wallet::key_wallet_manager::WalletInterface;
    let tx: dashcore::Transaction = dashcore::consensus::deserialize(raw)
        .map_err(|e| EngineError::InvalidArgument(e.to_string()))?;
    let inner = std::sync::Arc::clone(session);
    session
        .on_runtime(async move {
            let wallets = inner.manager()?.wallet_manager_arc();
            let mut wallets = wallets.write().await;
            let mut events = wallets.subscribe_events();
            let _ = wallets.process_mempool_transaction(&tx, None).await;
            let lock = dashcore::ephemerealdata::instant_lock::InstantLock {
                txid: tx.txid(),
                ..Default::default()
            };
            wallets.process_mempool_instant_send_lock(&tx, lock).await;
            drop(wallets);
            while let Ok(event) = events.try_recv() {
                inner.hub.on_wallet_event(&event);
            }
            Ok(())
        })
        .await
}

/// Makes every write of a swap order fail, as on a full disk, until called
/// with `false`. Reads go on.
pub fn refuse_dex_writes(session: &NetworkSession, refuse: bool) {
    let db = rusqlite::Connection::open(session.data_dir().join(dw_appdb::APP_DB_FILE))
        .expect("the session's app database");
    for change in ["INSERT", "UPDATE", "DELETE"] {
        let row = if change == "DELETE" { "OLD" } else { "NEW" };
        db.execute_batch(&match refuse {
            true => format!(
                "CREATE TRIGGER full_{change} BEFORE {change} ON settings_kv \
                 WHEN {row}.key LIKE 'dex.%' \
                 BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END;"
            ),
            false => format!("DROP TRIGGER full_{change};"),
        })
        .expect("the write trigger");
    }
}
