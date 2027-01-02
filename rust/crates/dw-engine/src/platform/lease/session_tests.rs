//! Lease tests against a real session and vault (E0-04 §12 [A+B], P2a):
//! the facade lease handle, `TxDraft` under a lease, the locks, the
//! background lease, epoch wiring and the key window. Real time.

use std::sync::Arc;
use std::time::Duration;

use dashcore::{OutPoint, TxOut, Txid};
use dw_vault::{
    Credential, GrantPurpose, KdfParams, KdfPolicy, LockState, MemoryOsStore, UnlockScope,
    VaultConfig, VaultError,
};
use key_wallet::Utxo;
use key_wallet::transaction_checking::{BlockInfo, TransactionContext};
use zeroize::Zeroizing;

use super::session::issue;
use super::table::LeaseState;
use super::tests::{Recorder, art, status, table_with, with_journal};
use super::*;
use crate::platform::PlatformError;
use crate::platform::flows::{
    BudgetPurpose, DispatchResolution, DispatchState, FlowKind, LeaseStateView, RevokeCause,
};
use crate::send::test_support::{FOREIGN, send_failure};
use crate::send::{ChangePolicy, CoinSource, Recipient, SendFailure};
use crate::{
    DashNetwork, Engine, EngineConfig, EngineError, ImportOptions, NetworkSession, WalletId,
};

pub(crate) const PHRASE: &str =
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
const COIN: u64 = 100_000_000;
pub(crate) const PASS: &[u8] = b"pass phrase";

/// A regtest session with a plain or encrypted vault and one wallet (also
/// the governance vote tests').
pub(crate) struct Fixture {
    _dir: tempfile::TempDir,
    pub(crate) engine: Engine,
    rec: Arc<Recorder>,
    pub(crate) session: Arc<NetworkSession>,
    pub(crate) wallet: WalletId,
    /// The SPV header chain the session reads, across reopens.
    pub(crate) chain: Arc<TestChain>,
}

/// A stand-in SPV header chain with a header at every height: each fork
/// replaces every block above its height with a new one.
#[derive(Default)]
pub(crate) struct TestChain {
    forks: std::sync::Mutex<Vec<u32>>,
    /// Heights whose header the store does not have.
    missing: std::sync::Mutex<std::collections::HashSet<u32>>,
}

impl TestChain {
    /// The hash of the block the chain holds at `height` now.
    pub(crate) fn hash(&self, height: u32) -> dashcore::BlockHash {
        let forks = self.forks.lock().unwrap();
        let branch = forks.iter().filter(|f| **f < height).count();
        let mut bytes = [0xc4; 32];
        bytes[..4].copy_from_slice(&height.to_le_bytes());
        bytes[4..12].copy_from_slice(&(branch as u64).to_le_bytes());
        dashcore::BlockHash::from_byte_array(bytes)
    }

    /// A fork replaces the blocks above `height`.
    pub(crate) fn fork_above(&self, height: u32) {
        self.forks.lock().unwrap().push(height);
    }

    /// Whether the header store has the header at `height`.
    pub(crate) fn set_known(&self, height: u32, known: bool) {
        let mut missing = self.missing.lock().unwrap();
        if known {
            missing.remove(&height);
        } else {
            missing.insert(height);
        }
    }

    fn install(self: &Arc<Self>, session: &NetworkSession) {
        let chain = Arc::clone(self);
        session.hub.attach_headers(Arc::new(move |height| {
            let hash =
                (!chain.missing.lock().unwrap().contains(&height)).then(|| chain.hash(height));
            Box::pin(async move { hash })
        }));
    }
}

/// The fixture's session options: every address unreachable.
fn options() -> crate::SessionOptions {
    crate::SessionOptions {
        dapi_addresses: vec!["http://127.0.0.1:1".into()],
        quorum_url: Some("http://127.0.0.1:1".into()),
        spv_peers: vec!["127.0.0.1:1".into()],
        ..Default::default()
    }
}

/// An SDK that sends nothing and has the version mainnet and testnet run
/// proved: the library reads it before it locks the coins of a Max.
pub(crate) fn sdk_knowing_the_version() -> dash_sdk::Sdk {
    let sdk = sdk_not_knowing_the_version();
    learn_the_version(&sdk);
    sdk
}

/// An SDK whose Platform does not answer yet; every clone of it hears of the
/// version from [`learn_the_version`].
pub(crate) fn sdk_not_knowing_the_version() -> dash_sdk::Sdk {
    let version = crate::platform::platform_moves::tests::running();
    dash_sdk::SdkBuilder::new_mock()
        .with_network(dashcore::Network::Regtest)
        .with_version(version)
        .build()
        .unwrap()
}

pub(crate) fn learn_the_version(sdk: &dash_sdk::Sdk) {
    let version = crate::platform::platform_moves::tests::running();
    sdk.mock_verified_protocol_version(version.protocol_version)
        .unwrap();
}

pub(crate) fn fixture(encrypted: bool) -> Fixture {
    fixture_with(encrypted, options())
}

/// [`fixture`] on [`sdk_knowing_the_version`].
pub(crate) fn fixture_knowing_the_version() -> Fixture {
    let sdk = Some(sdk_knowing_the_version());
    fixture_with(false, crate::SessionOptions { sdk, ..options() })
}

fn fixture_with(encrypted: bool, options: crate::SessionOptions) -> Fixture {
    let dir = dw_testutil::private_tempdir();
    let rec = Arc::new(Recorder::default());
    let engine = Engine::new(
        EngineConfig {
            data_root: dir.path().join("data"),
            worker_threads: Some(2),
            vault: VaultConfig {
                kdf: KdfPolicy::Fixed(KdfParams::TEST),
                os_store: Arc::new(MemoryOsStore::new()),
                ..VaultConfig::default()
            },
        },
        rec.clone(),
    )
    .unwrap();
    let session = engine
        .block_on(engine.open_network(DashNetwork::Regtest, options))
        .unwrap();
    let pass: Option<&'static [u8]> = encrypted.then_some(PASS);
    engine
        .block_on(session.vault_op(move |v| v.create(pass)))
        .unwrap();
    engine
        .block_on(session.adopt_signing_window_default())
        .unwrap();
    let wallet = engine
        .block_on(session.import_wallet(
            Zeroizing::new(PHRASE.as_bytes().to_vec()),
            Zeroizing::new(Vec::new()),
            ImportOptions {
                birth_height: Some(0),
                core_compat: false,
                ..Default::default()
            },
        ))
        .unwrap();
    engine
        .block_on(session.mark_coinjoin_handoffs_tracked(wallet))
        .unwrap();
    let chain = Arc::new(TestChain::default());
    chain.install(&session);
    Fixture {
        _dir: dir,
        engine,
        rec,
        session,
        wallet,
        chain,
    }
}

impl Fixture {
    /// What the next start finds when the app is killed now: its data folder as
    /// it is on disk, opened by another engine.
    pub(crate) fn killed_now(&self) -> Self {
        let dir = dw_testutil::private_tempdir();
        dw_testutil::copy_dir(&self._dir.path().join("data"), &dir.path().join("data"));
        let rec = Arc::new(Recorder::default());
        let engine = Engine::new(
            EngineConfig {
                data_root: dir.path().join("data"),
                worker_threads: Some(2),
                vault: VaultConfig {
                    kdf: KdfPolicy::Fixed(KdfParams::TEST),
                    os_store: Arc::new(MemoryOsStore::new()),
                    ..VaultConfig::default()
                },
            },
            rec.clone(),
        )
        .unwrap();
        let session = engine
            .block_on(engine.open_network(DashNetwork::Regtest, options()))
            .unwrap();
        self.chain.install(&session);
        Self {
            _dir: dir,
            engine,
            rec,
            session,
            wallet: self.wallet,
            chain: Arc::clone(&self.chain),
        }
    }

    /// A restart: the session closes and opens again on the same data
    /// root, and every in-memory state (reservations, coins credited by
    /// hand, history, hooks) is gone.
    pub(crate) fn reopen(&mut self) {
        self.engine
            .block_on(self.engine.close_network(DashNetwork::Regtest))
            .unwrap();
        self.session = self
            .engine
            .block_on(self.engine.open_network(DashNetwork::Regtest, options()))
            .unwrap();
        self.chain.install(&self.session);
    }

    /// The lock states the session's `VaultLockState` events reported, in
    /// order.
    pub(crate) fn lock_events(&self) -> Vec<dw_vault::LockState> {
        (self.rec.events().into_iter())
            .filter_map(|e| match e {
                crate::EngineEvent::VaultLockState { state, .. } => Some(state),
                _ => None,
            })
            .collect()
    }

    pub(crate) fn grant(&self, purpose: GrantPurpose, credential: Credential<'_>) -> String {
        self.session
            .vault()
            .authorize(purpose, Some(&self.wallet.0), credential)
            .unwrap()
            .id
    }

    pub(crate) fn platform_op(&self, max_duffs: u64, max_credits: u64) -> String {
        self.grant(
            GrantPurpose::PlatformOp {
                max_duffs,
                max_credits,
            },
            Credential::None,
        )
    }

    pub(crate) fn lease(&self, flow: FlowKind, grants: &[String]) -> Result<Lease, LeaseError> {
        self.engine
            .block_on(self.session.begin_lease(self.wallet, flow, grants))
    }

    /// Credits a confirmed coin of `value` to a fresh receive address.
    pub(crate) fn credit(&self, seed: u8, value: u64) -> OutPoint {
        let session = Arc::clone(&self.session);
        let id = self.wallet;
        let inner = Arc::clone(&session);
        self.engine.block_on(async move {
            session
                .on_runtime(async move {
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
                    Ok(outpoint)
                })
                .await
                .unwrap()
        })
    }

    /// Takes the coin `outpoint` out of BIP44 account 0, as key-wallet does
    /// once it sees a transaction spend it.
    pub(crate) fn spend_coin(&self, outpoint: OutPoint) {
        let session = Arc::clone(&self.session);
        let id = self.wallet;
        let inner = Arc::clone(&session);
        self.engine
            .block_on(session.on_runtime(async move {
                let wallet = inner.wallet(&id).await?;
                let removed = (wallet.state_mut().await.core_wallet.accounts)
                    .standard_bip44_accounts
                    .get_mut(&key_wallet::ChildIndex::ZERO)
                    .expect("BIP44 account 0")
                    .utxos
                    .remove(&outpoint);
                assert!(removed.is_some(), "not a coin of the wallet");
                Ok(())
            }))
            .unwrap();
    }

    /// Tracks asset lock `seed` of identity `identity_index` spending
    /// `inputs`, with `status`. key-wallet's coins stay unspent, as for a
    /// lock the wallet never saw sent.
    pub(crate) fn track_lock(
        &self,
        seed: u8,
        identity_index: u32,
        inputs: &[OutPoint],
        status: platform_wallet::AssetLockStatus,
    ) -> Txid {
        let input = inputs
            .iter()
            .map(|o| dashcore::TxIn {
                previous_output: *o,
                ..Default::default()
            })
            .collect();
        let tx = dashcore::Transaction {
            version: 3,
            lock_time: 0,
            input,
            output: Vec::new(),
            special_transaction_payload: None,
        };
        self.track_lock_tx(
            Txid::from_byte_array([seed; 32]),
            tx,
            identity_index,
            status,
        )
    }

    /// [`Self::track_lock`] of transaction `tx`, under `txid`.
    fn track_lock_tx(
        &self,
        txid: Txid,
        tx: dashcore::Transaction,
        identity_index: u32,
        status: platform_wallet::AssetLockStatus,
    ) -> Txid {
        let session = Arc::clone(&self.session);
        let id = self.wallet;
        let out_point = OutPoint::new(txid, 0);
        let inner = Arc::clone(&session);
        self.engine
            .block_on(session.on_runtime(async move {
                let wallet = inner.wallet(&id).await?;
                wallet.state_mut().await.tracked_asset_locks.insert(
                    out_point,
                    platform_wallet::TrackedAssetLock {
                        operation_id: None,
                        shielded_recipient: None,
                        identity_recipient: None,
                        minimum_recipient_credits: None,
                        platform_address_recipients: None,
                        out_point,
                        transaction: tx,
                        account_index: 0,
                        funding_type: platform_wallet::AssetLockFundingType::IdentityRegistration,
                        identity_index,
                        amount: COIN,
                        status,
                        proof: None,
                    },
                );
                Ok(())
            }))
            .unwrap();
        txid
    }

    /// Records `tx` in BIP44 account 0 as key-wallet would, with
    /// `context`; `spends`: as spending one of the wallet's coins.
    fn record_tx(
        &self,
        tx: dashcore::Transaction,
        context: key_wallet::transaction_checking::TransactionContext,
        spends: bool,
    ) {
        use key_wallet::account::{AccountType, StandardAccountType};
        use key_wallet::managed_account::managed_account_trait::ManagedAccountTrait;
        use key_wallet::managed_account::transaction_record::{
            InputDetail, TransactionDirection, TransactionRecord,
        };
        let session = Arc::clone(&self.session);
        let id = self.wallet;
        let inner = Arc::clone(&session);
        self.engine
            .block_on(session.on_runtime(async move {
                let wallet = inner.wallet(&id).await?;
                let address = wallet.core().next_receive_address_for_account(0).await?;
                let input_details = if spends {
                    vec![InputDetail {
                        index: 0,
                        value: COIN,
                        address,
                    }]
                } else {
                    Vec::new()
                };
                let record = TransactionRecord::new(
                    tx,
                    AccountType::Standard {
                        index: key_wallet::ChildIndex::ZERO,
                        standard_account_type: StandardAccountType::BIP44Account,
                    },
                    context,
                    key_wallet::transaction_checking::TransactionType::Standard,
                    TransactionDirection::Internal,
                    input_details,
                    Vec::new(),
                    0,
                );
                wallet
                    .state_mut()
                    .await
                    .core_wallet
                    .accounts
                    .standard_bip44_accounts
                    .get_mut(&key_wallet::ChildIndex::ZERO)
                    .expect("BIP44 account 0")
                    .transactions_mut()
                    .insert(record.txid, record);
                Ok(())
            }))
            .unwrap();
    }

    /// The wallet's coin fence (`coins.rs`).
    fn fence(&self) -> crate::CoinFence {
        self.engine
            .block_on(self.session.coin_fence(self.wallet))
            .unwrap()
    }

    /// Funding `step` of identity 0 after a call that released a signature
    /// and failed: `MaybeSent`, its marker standing. `step` is the funding
    /// step of the wallet's first draft, inserted here at index 0.
    fn stuck(&self, step: &str) {
        self.stuck_with(step, None);
    }

    /// [`Self::stuck`], the call having signed asset lock `seed` spending
    /// `inputs` (§2a.6): the step's own lock, recorded as the library's
    /// store of it would. Its row is not tracked.
    pub(crate) fn stuck_signing(&self, step: &str, seed: u8, inputs: &[OutPoint]) {
        self.stuck_with(step, Some((seed, inputs)));
    }

    /// Reads the wallet's funding statuses again.
    pub(crate) fn refresh(&self) {
        let (leases, w) = (Arc::clone(&self.session.leases), self.wallet);
        let refreshed =
            (self.session).on_runtime(async move { Ok(leases.refresh_funding(w).await) });
        assert!(self.engine.block_on(refreshed).unwrap());
    }

    /// Repair of stuck `step`: its self-spend, sent and ChainLocked, then
    /// read. Returns the self-spend.
    pub(crate) fn repair(&self, step: &'static str) -> dashcore::Transaction {
        let tx = self.send_repair(step);
        let block = BlockInfo::new(2, dashcore::BlockHash::all_zeros(), 0);
        self.record_tx(
            tx.clone(),
            TransactionContext::InChainLockedBlock(block),
            true,
        );
        self.refresh();
        tx
    }

    /// Sends the self-spend of stuck `step`, which the wallet doesn't see yet.
    fn send_repair(&self, step: &'static str) -> dashcore::Transaction {
        let s = &self.session;
        let draft = (self.engine)
            .block_on(s.stuck_funding_draft(self.wallet, step))
            .unwrap();
        let seam = Arc::new(SelfSpendSeam {
            session: Arc::clone(s),
            wallet: self.wallet,
            step,
            seen: Default::default(),
        });
        *draft.broadcaster.lock().unwrap() = Some(seam.clone());
        let grant = self.grant(GrantPurpose::Spend { max_duffs: 100_000 }, Credential::None);
        (self.engine)
            .block_on(s.send_self_spend(&draft, step, grant))
            .unwrap();
        let (tx, _) = seam.seen.lock().unwrap().take().expect("broadcast");
        tx
    }

    fn stuck_with(&self, step: &str, lock: Option<(u8, &[OutPoint])>) {
        let draft = self.registration_draft(0);
        assert_eq!(step, format!("registration/{draft}/funding"));
        let l = self
            .lease(FlowKind::Registration, &[self.platform_op(10_000_000, 0)])
            .unwrap();
        let permit = self
            .engine
            .block_on(self.session.funding_call_permit(
                &l,
                "create_funded_asset_lock_proof",
                1_000_000,
                step.into(),
                FundingKey {
                    funding_type: platform_wallet::AssetLockFundingType::IdentityRegistration,
                    identity_index: 0,
                    account: 0,
                },
                self.fence(),
            ))
            .unwrap();
        match lock {
            None => permit.note_released(),
            Some((seed, inputs)) => self.record_lock(&permit, seed, inputs),
        }
        assert_eq!(permit.finish(false), FlowOutcome::MaybeSent);
    }

    /// Shield step `step` after a drain's funding call (a `ShieldDrain`
    /// lease) signed lock `seed` spending the CoinJoin coins `inputs` and
    /// failed: `MaybeSent`, its marker standing, its row not tracked.
    fn stuck_drain(&self, step: &str, seed: u8, inputs: &[OutPoint]) {
        let grant = self.grant(
            GrantPurpose::Spend {
                max_duffs: 10 * COIN,
            },
            Credential::None,
        );
        let l = self.lease(FlowKind::ShieldDrain, &[grant]).unwrap();
        let permit = self
            .engine
            .block_on(self.session.drain_call_permit(
                &l,
                step,
                COIN,
                step.into(),
                crate::platform::shielded_pool::SHIELD_KEY,
                self.fence(),
            ))
            .unwrap();
        self.record_lock(&permit, seed, inputs);
        assert_eq!(permit.finish(false), FlowOutcome::MaybeSent);
    }

    /// `permit`'s funding signer signs a lock over `inputs` (sighash and
    /// txid `[seed; 32]`), which the tap records as its step's.
    fn record_lock(&self, permit: &CallPermit, seed: u8, inputs: &[OutPoint]) {
        let sighash = [seed; 32];
        permit.note_signed(sighash);
        self.session.leases.record_signed_locks(
            self.wallet,
            &[StoredLock {
                txid: Txid::from_byte_array([seed; 32]),
                inputs: inputs.to_vec(),
                sighashes: Some(vec![sighash]),
                built: true,
            }],
        );
    }

    /// Inserts a `dp_registration` draft at `identity_index` (DP1-02's
    /// table) and returns its id: its funding step's own key
    /// (`IdentityRegistration`, `identity_index`, account 0).
    fn registration_draft(&self, identity_index: u32) -> i64 {
        use dw_appdb::{SqlValue, TableRows};
        let w = self.wallet.to_string();
        self.engine
            .block_on(self.session.appdb_op(move |db| {
                let before = db.registration_identity_indices(&w)?;
                let text = |t: &str| SqlValue::Text(t.to_owned());
                db.import_wallet_rows(
                    &w,
                    &[TableRows {
                        table: "dp_registration".into(),
                        columns: [
                            "wallet_id",
                            "identity_index",
                            "label",
                            "funding",
                            "phase",
                            "created_at",
                            "updated_at",
                        ]
                        .map(String::from)
                        .to_vec(),
                        rows: vec![vec![
                            text(&w),
                            SqlValue::Integer(i64::from(identity_index)),
                            text("alice"),
                            text("{}"),
                            text("draft"),
                            SqlValue::Integer(1),
                            SqlValue::Integer(1),
                        ]],
                    }],
                )?;
                let after = db.registration_identity_indices(&w)?;
                Ok(after
                    .into_iter()
                    .find(|d| !before.contains(d))
                    .expect("inserted")
                    .0)
            }))
            .unwrap()
    }

    pub(crate) fn reserved(&self) -> usize {
        self.engine
            .block_on(self.session.utxos(
                self.wallet,
                crate::CoinFilter {
                    include_locked: true,
                    ..Default::default()
                },
            ))
            .unwrap()
            .iter()
            .filter(|c| c.reserved)
            .count()
    }

    pub(crate) fn draft(&self, amount: u64) -> Arc<crate::send::TxDraft> {
        self.draft_to(FOREIGN.into(), amount)
    }

    /// A fresh receive address of the wallet.
    pub(crate) fn own_address(&self) -> String {
        let session = Arc::clone(&self.session);
        let id = self.wallet;
        let inner = Arc::clone(&session);
        self.engine.block_on(async move {
            session
                .on_runtime(async move {
                    let wallet = inner.wallet(&id).await?;
                    let address = wallet.core().next_receive_address_for_account(0).await?;
                    Ok(address.to_string())
                })
                .await
                .unwrap()
        })
    }

    /// A DashPay contact's address, listed by the wallet's accounts but not
    /// the wallet's ([`crate::coins::insert_contact_account`]).
    fn contact_address(&self) -> dashcore::Address {
        let session = Arc::clone(&self.session);
        let id = self.wallet;
        let inner = Arc::clone(&session);
        self.engine.block_on(async move {
            session
                .on_runtime(async move {
                    let wallet = inner.wallet(&id).await?;
                    let mut state = wallet.state_mut().await;
                    Ok(crate::coins::insert_contact_account(
                        &mut state.core_wallet,
                        id.0,
                    ))
                })
                .await
                .unwrap()
        })
    }

    pub(crate) fn draft_to(&self, address: String, amount: u64) -> Arc<crate::send::TxDraft> {
        let d = self.session.new_tx_draft(self.wallet).unwrap();
        d.set_recipients(vec![Recipient {
            address,
            amount,
            subtract_fee_from_amount: false,
            label: None,
            message: None,
        }])
        .unwrap();
        d
    }

    /// Waits up to 5 s for `f`.
    pub(crate) fn eventually(&self, what: &str, f: impl FnMut() -> bool) {
        self.eventually_for(what, Duration::from_secs(5), f);
    }

    /// Waits up to `limit` for `f`: a bound only on how long a real failure
    /// takes to show, so loaded gates do not fail a step that is merely
    /// slow.
    fn eventually_for(&self, what: &str, limit: Duration, mut f: impl FnMut() -> bool) {
        let start = std::time::Instant::now();
        while start.elapsed() < limit {
            if f() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("timed out waiting for {what}");
    }
}

fn spend_of(lease: &Lease) -> Option<u64> {
    spent(lease, BudgetPurpose::Spend)
}

fn spent(lease: &Lease, purpose: BudgetPurpose) -> Option<u64> {
    lease
        .view()?
        .budgets
        .iter()
        .find(|b| b.purpose == purpose)
        .map(|b| b.spent)
}

#[test]
fn the_facade_lease_handle_begins_ends_and_checks_its_grants() {
    let f = fixture(false);
    let s = &f.session;
    let g = f.platform_op(0, 1_000);
    let id = f
        .engine
        .block_on(s.begin_flow(f.wallet, FlowKind::ContactRequest, vec![g.clone()], None))
        .unwrap();
    assert!(parse_lease(&id).is_some(), "{id}");
    let views = s.leases().unwrap();
    assert_eq!(views.len(), 1);
    assert_eq!(views[0].state, LeaseStateView::Active);
    assert_eq!(views[0].flow, FlowKind::ContactRequest);
    // The grant was consumed.
    assert_eq!(
        f.engine
            .block_on(s.begin_flow(f.wallet, FlowKind::ContactRequest, vec![g], None)),
        Err(PlatformError::GrantInvalid)
    );
    // The session owns it (§4.1): a facade lookup, dropped, ends nothing.
    drop(s.lease_for(&f.wallet, &id).unwrap().unwrap());
    assert_eq!(s.leases().unwrap()[0].state, LeaseStateView::Active);
    s.end_flow(id.clone()).unwrap();
    s.end_flow(id).unwrap();
    assert_eq!(s.leases().unwrap()[0].state, LeaseStateView::Ended);
    assert_eq!(
        s.end_flow("lease-zz".into()),
        Err(PlatformError::GrantInvalid)
    );

    // A Spend grant belongs to "Accept and pay" only; one grant per kind.
    let spend = f.grant(GrantPurpose::Spend { max_duffs: 1 }, Credential::None);
    assert_eq!(
        f.lease(FlowKind::ContactRequest, std::slice::from_ref(&spend))
            .unwrap_err(),
        LeaseError::Invalid
    );
    let two = [f.platform_op(0, 1), f.platform_op(0, 1)];
    assert_eq!(
        f.lease(FlowKind::Accept, &two).unwrap_err(),
        LeaseError::Invalid
    );
    let both = [f.platform_op(0, 1_000), spend];
    let l = f.lease(FlowKind::AcceptAndPay, &both).unwrap();
    assert_eq!(spend_of(&l), Some(0));
    // Another wallet's facade call cannot use it.
    assert!(matches!(
        f.session.lease_for(&WalletId([9; 32]), &l.id_string()),
        Some(Err(LeaseError::Invalid))
    ));
}

/// Two credential-free grants issued under a higher limit do not make one
/// "Accept and pay" above a lower one: lowering the limit ends the window
/// and its grants. In a new window, a passphrase grant is not counted.
#[test]
fn a_lease_does_not_compose_window_grants_past_the_spend_limit() {
    const PART: u64 = 6_000_000;
    let f = fixture(true);
    let spend = f.grant(GrantPurpose::Spend { max_duffs: PART }, Credential::None);
    let platform = f.platform_op(0, PART * 1_000);
    // Both fit 0.5 DASH when issued; together they pass 0.1 DASH.
    f.engine
        .block_on(f.session.vault_op(|v| {
            let change = v.authorize(
                GrantPurpose::ChangeCredential,
                None,
                Credential::Passphrase(PASS),
            )?;
            v.set_quick_unlock_spend_limit(&change.id, 10_000_000)
                .map(drop)
        }))
        .unwrap();
    assert_eq!(
        f.lease(FlowKind::AcceptAndPay, &[platform, spend])
            .unwrap_err(),
        LeaseError::Invalid
    );
    f.engine
        .block_on(
            f.session
                .vault_op(|v| v.unlock(PASS, UnlockScope::Full).map(drop)),
        )
        .unwrap();
    let platform = f.platform_op(0, PART * 1_000);
    let typed = f.grant(
        GrantPurpose::Spend { max_duffs: PART },
        Credential::Passphrase(PASS),
    );
    f.lease(FlowKind::AcceptAndPay, &[platform, typed]).unwrap();
}

/// A write that hands over a username or tokens takes only a grant a
/// credential was given for: the window's is refused and kept, and so is a
/// lease, which does not say how its grants were given. An unencrypted
/// vault has no credential to ask for.
#[test]
fn a_hand_over_takes_only_a_grant_a_credential_was_given_for() {
    let f = fixture(true);
    let begin = |grant: &str| {
        f.engine.block_on(f.session.begin_asked_lease(
            f.wallet,
            FlowKind::MarketplaceTrade,
            grant.to_owned(),
        ))
    };
    let window = f.platform_op(0, 1_000);
    assert_eq!(
        begin(&window).unwrap_err(),
        LeaseError::NeedsGrant(BudgetPurpose::Credits)
    );
    // The same grant still does what the window is for.
    let bought = f
        .lease(FlowKind::MarketplaceTrade, std::slice::from_ref(&window))
        .unwrap();
    assert_eq!(begin(&bought.id_string()).unwrap_err(), LeaseError::Invalid);
    let typed = f.grant(
        GrantPurpose::PlatformOp {
            max_duffs: 0,
            max_credits: 1_000,
        },
        Credential::Passphrase(PASS),
    );
    begin(&typed).unwrap();
    assert_eq!(begin(&typed).unwrap_err(), LeaseError::Invalid);

    let f = fixture(false);
    let grant = f.platform_op(0, 1_000);
    f.engine
        .block_on(
            f.session
                .begin_asked_lease(f.wallet, FlowKind::TokenTransfer, grant),
        )
        .unwrap();
}

/// A lease made from signing-window grants keeps the signers it issued
/// when the window ends: they run to the lease's own caps and lifetime.
/// Window grants not yet in a lease end with the window.
#[test]
fn a_lease_from_window_grants_outlives_the_window() {
    let f = fixture(true);
    f.credit(1, COIN);
    let spend = |max_duffs| f.grant(GrantPurpose::Spend { max_duffs }, Credential::None);
    let grants = [f.platform_op(0, 1_000), spend(5_000_000)];
    let unused = [f.platform_op(0, 1_000), spend(1_000_000)];
    let l = f.lease(FlowKind::AcceptAndPay, &grants).unwrap();
    f.engine
        .block_on(f.session.vault_op(|v| {
            v.end_signing_window();
            Ok(())
        }))
        .unwrap();

    let d = f.draft(1_000_000);
    let p = f.engine.block_on(d.prepare(l.id_string())).unwrap();
    assert!(spend_of(&l).unwrap() > 1_000_000);
    f.engine.block_on(d.abandon(p)).unwrap();
    assert_eq!(
        f.lease(FlowKind::AcceptAndPay, &unused).unwrap_err(),
        LeaseError::Invalid
    );
}

/// A lease begun while other window grants are being issued: the window
/// charges every grant as it is issued, so the lease's grants and those
/// issued beside it add up to the sealed limit at most, in any order.
#[test]
fn a_lease_racing_window_grants_stays_within_the_limit() {
    const LIMIT: u64 = 10_000_000;
    const PART: u64 = 2_000_000;
    let f = fixture(true);
    f.engine
        .block_on(f.session.vault_op(|v| {
            let change = v.authorize(
                GrantPurpose::ChangeCredential,
                None,
                Credential::Passphrase(PASS),
            )?;
            v.set_quick_unlock_spend_limit(&change.id, LIMIT)?;
            v.unlock(PASS, UnlockScope::Full).map(drop)
        }))
        .unwrap();
    let grants = [
        f.platform_op(0, PART * 1_000),
        f.grant(GrantPurpose::Spend { max_duffs: PART }, Credential::None),
    ];
    let wallet = f.wallet;
    let beside = std::thread::scope(|scope| {
        let issuing = scope.spawn(|| {
            (0..10)
                .filter(|_| {
                    f.session
                        .vault()
                        .authorize(
                            GrantPurpose::Spend { max_duffs: PART },
                            Some(&wallet.0),
                            Credential::None,
                        )
                        .is_ok()
                })
                .count() as u64
        });
        f.lease(FlowKind::AcceptAndPay, &grants).unwrap();
        issuing.join().unwrap()
    });
    assert_eq!(beside, (LIMIT - 2 * PART) / PART);
    assert_eq!(f.session.vault().signing_window_remaining(), Some(0));
}

/// A whole older vault file put back while the app is closed counts as
/// limit 0 at the next open: the commitment is in the app database.
#[test]
fn an_older_vault_file_put_back_between_runs_has_limit_0() {
    let mut f = fixture(true);
    let set = |f: &Fixture, limit: u64| {
        f.engine
            .block_on(f.session.vault_op(move |v| {
                let change = v.authorize(
                    GrantPurpose::ChangeCredential,
                    None,
                    Credential::Passphrase(PASS),
                )?;
                v.set_quick_unlock_spend_limit(&change.id, limit).map(drop)
            }))
            .unwrap();
    };
    set(&f, 500_000_000);
    let file = f
        .session
        .data_dir()
        .join(dw_vault::VAULT_DIR)
        .join("vault.dwv");
    let older = std::fs::read(&file).unwrap();
    set(&f, 0);
    f.engine
        .block_on(f.engine.close_network(DashNetwork::Regtest))
        .unwrap();
    std::fs::write(&file, &older).unwrap();
    f.session = f
        .engine
        .block_on(f.engine.open_network(DashNetwork::Regtest, options()))
        .unwrap();
    f.session.vault().unlock(PASS, UnlockScope::Full).unwrap();
    assert_eq!(f.session.vault().quick_unlock_policy().spend_limit_duffs, 0);
}

/// A recovery reads the replaced vault's payment choice under the same
/// lock as a change of it: a change that holds the lock when the recovery
/// starts lands first, and the new vault keeps it rather than the value
/// stored before the change.
#[test]
fn a_recovery_keeps_a_payment_choice_changed_while_it_waited() {
    let f = fixture(true);
    let old = f.session.vault().vault_id().unwrap();
    assert!(f.session.vault().signing_window_allowed());
    let setter = f.engine.block_on(f.session.payment_auth.lock());
    std::thread::scope(|scope| {
        let recovery = scope.spawn(|| {
            f.engine.block_on(f.session.recover_vault(
                f.wallet.0,
                Zeroizing::new(PHRASE.as_bytes().to_vec()),
                Zeroizing::new(Vec::new()),
                Zeroizing::new(b"another pass phrase".to_vec()),
            ))
        });
        std::thread::sleep(Duration::from_secs(1));
        assert_eq!(f.session.vault().vault_id(), Some(old.clone()));
        f.engine
            .block_on(f.session.write_payment_auth(&old, true))
            .unwrap();
        drop(setter);
        recovery.join().unwrap().unwrap();
    });
    assert_ne!(f.session.vault().vault_id(), Some(old));
    assert!(
        f.engine
            .block_on(f.session.payment_authentication())
            .unwrap()
            .on
    );
    assert!(!f.session.vault().signing_window_allowed());
}

/// A closed session its host still holds keeps no app database: the close
/// released it, so the file can be replaced (issue #190).
#[test]
fn a_closed_session_still_held_keeps_no_app_database() {
    let f = fixture(true);
    let appdb = Arc::downgrade(&f.session.live().unwrap().appdb);
    f.engine
        .block_on(f.engine.close_network(DashNetwork::Regtest))
        .unwrap();
    assert!(
        appdb.upgrade().is_none(),
        "the closed session still holds the app database"
    );
}

/// "Ask every payment" is stored durably: once turning it on returns, a
/// power loss does not bring back the window.
#[test]
fn an_acknowledged_ask_every_payment_survives_a_power_loss() {
    use dw_appdb::durability_sim::{arm, power_loss};
    let mut f = fixture(true);
    let appdb = f.session.data_dir().join(dw_appdb::APP_DB_FILE);
    let reopen = |f: &mut Fixture| {
        f.engine
            .block_on(f.engine.close_network(DashNetwork::Regtest))
            .unwrap();
    };
    reopen(&mut f);
    arm(&appdb, false);
    f.session = f
        .engine
        .block_on(f.engine.open_network(DashNetwork::Regtest, options()))
        .unwrap();
    assert!(
        !f.engine
            .block_on(f.session.payment_authentication())
            .unwrap()
            .on
    );
    let grant = f
        .session
        .vault()
        .authorize(
            GrantPurpose::ChangeCredential,
            None,
            Credential::Passphrase(PASS),
        )
        .unwrap();
    f.engine
        .block_on(f.session.set_payment_authentication(true, grant.id))
        .unwrap();
    reopen(&mut f);
    power_loss(&appdb);
    f.session = f
        .engine
        .block_on(f.engine.open_network(DashNetwork::Regtest, options()))
        .unwrap();
    assert!(
        f.engine
            .block_on(f.session.payment_authentication())
            .unwrap()
            .on
    );
}

#[test]
fn a_txdraft_under_a_lease_is_charged_fenced_and_refunded() {
    let f = fixture(false);
    f.credit(1, COIN);
    let grants = [
        f.platform_op(0, 1_000),
        f.grant(
            GrantPurpose::Spend {
                max_duffs: 5_000_000,
            },
            Credential::None,
        ),
    ];
    let l = f.lease(FlowKind::AcceptAndPay, &grants).unwrap();
    let lease = l.id_string();

    // A BIP44 spend above the cap is refused before signing.
    let d = f.draft(10_000_000);
    assert!(matches!(
        send_failure(f.engine.block_on(d.prepare(lease.clone()))),
        SendFailure::GrantExceeded { .. }
    ));
    assert_eq!(spend_of(&l), Some(0));
    assert_eq!(f.reserved(), 0);

    // Within the cap: charged at prepare, refunded by abandon.
    let d = f.draft(1_000_000);
    let p = f.engine.block_on(d.prepare(lease.clone())).unwrap();
    assert!(spend_of(&l).unwrap() > 1_000_000);
    f.engine.block_on(d.abandon(p)).unwrap();
    assert_eq!(spend_of(&l), Some(0));
    assert_eq!(f.reserved(), 0);

    // SPV is not running: a definite NotSent settles, releases, refunds.
    let p = f.engine.block_on(d.prepare(lease.clone())).unwrap();
    let txid = ArtifactId::parse(&p.summary().txid).unwrap();
    assert_eq!(
        send_failure(f.engine.block_on(d.broadcast(Arc::clone(&p)))),
        SendFailure::NoPeers
    );
    assert_eq!(spend_of(&l), Some(0));
    assert_eq!(f.reserved(), 0);
    assert_eq!(
        f.session.leases.dispatch_status(f.wallet, txid),
        Some(DispatchState::NotSent)
    );

    // Prepared, then a lock before the hand-off: send.cancelled, released.
    let p = f.engine.block_on(d.prepare(lease.clone())).unwrap();
    assert!(spend_of(&l).unwrap() > 0);
    f.session.lock_vault_sync().unwrap();
    assert_eq!(
        send_failure(f.engine.block_on(d.broadcast(p))),
        SendFailure::Cancelled
    );
    assert_eq!(spend_of(&l), Some(0));
    assert_eq!(f.reserved(), 0);
    // The revoked lease prepares nothing more.
    assert_eq!(
        send_failure(f.engine.block_on(d.prepare(lease))),
        SendFailure::Cancelled
    );
    // A plain grant still prepares (Unleased(Send) until P5).
    let g = f.grant(
        GrantPurpose::Spend {
            max_duffs: 5_000_000,
        },
        Credential::None,
    );
    f.engine.block_on(d.prepare(g)).unwrap();
}

/// DEC-1032 check 2: a shielded pass admitted before a lock (held here as
/// its read of the session's pass lock) ends before the lock completes:
/// the synchronous lock's `Done`, and the async lock's `Done` and return,
/// wait for it. A spend's network call is not waited for.
#[test]
fn a_lock_completes_only_after_a_shielded_pass_in_flight_ends() {
    let f = fixture(true);
    let passes = || Arc::clone(&f.session.platform.shielded_passes);
    let pass = f.engine.block_on(passes().read_owned());
    let status = f.session.lock_vault_sync().unwrap();
    assert_eq!(status.state, LockState::Locked);
    std::thread::sleep(Duration::from_millis(300));
    assert!(f.rec.done().is_empty(), "Done before the pass ended");
    drop(pass);
    f.eventually("LockProgress::Done", || !f.rec.done().is_empty());

    let pass = f.engine.block_on(passes().read_owned());
    let s = Arc::clone(&f.session);
    let (tx, rx) = std::sync::mpsc::channel();
    f.session.rt.spawn(async move {
        let _ = tx.send(s.lock_vault().await.map(drop));
    });
    assert!(
        rx.recv_timeout(Duration::from_millis(300)).is_err(),
        "the async lock returned before the pass ended"
    );
    assert_eq!(f.rec.done().len(), 1, "its Done before the pass ended");
    drop(pass);
    rx.recv_timeout(Duration::from_secs(30)).unwrap().unwrap();
    assert_eq!(f.rec.done().len(), 2);

    // A spend's hold (its library call, on the network) is not waited for.
    let spend = f
        .engine
        .block_on(f.session.platform.shielded_spends.write());
    f.engine.block_on(f.session.lock_vault()).unwrap();
    drop(spend);
}

/// Opus r1 n2: a wallet's revocation (its removal, Close Wallet) and a
/// revoking vault operation drop background leases too, so they also end
/// only after a shielded pass in flight ends.
#[test]
fn a_revocation_completes_only_after_a_shielded_pass_in_flight_ends() {
    let f = fixture(true);
    let passes = || Arc::clone(&f.session.platform.shielded_passes);
    let wallet = f.wallet;
    let pass = f.engine.block_on(passes().read_owned());
    let s = Arc::clone(&f.session);
    let (tx, rx) = std::sync::mpsc::channel();
    f.session.rt.spawn(async move {
        drop(s.revoke_wallet(wallet, RevokeCause::WalletClosed).await);
        let _ = tx.send(());
    });
    assert!(
        rx.recv_timeout(Duration::from_millis(300)).is_err(),
        "the wallet's revocation ended before the pass"
    );
    drop(pass);
    rx.recv_timeout(Duration::from_secs(30)).unwrap();

    let pass = f.engine.block_on(passes().read_owned());
    let s = Arc::clone(&f.session);
    let (tx, rx) = std::sync::mpsc::channel();
    f.session.rt.spawn(async move {
        let done = s
            .revoking_vault_op(RevokeCause::PassphraseChange, |_| Ok(()))
            .await;
        let _ = tx.send(done);
    });
    assert!(
        rx.recv_timeout(Duration::from_millis(300)).is_err(),
        "the vault operation returned before the pass ended"
    );
    drop(pass);
    rx.recv_timeout(Duration::from_secs(30)).unwrap().unwrap();
}

#[test]
fn the_synchronous_lock_returns_after_its_gate_and_done_carries_the_report() {
    let f = fixture(true);
    let l = f
        .lease(FlowKind::Registration, &[f.platform_op(1_000, 1_000)])
        .unwrap();
    let status = f.session.lock_vault_sync().unwrap();
    assert_eq!(status.state, LockState::Locked);
    assert_eq!(l.state(), Some(LeaseState::Revoked(RevokeCause::Lock)));
    f.eventually("LockProgress::Done", || !f.rec.done().is_empty());
    let report = f.rec.done().pop().unwrap();
    assert_eq!(report.status.state, LockState::Locked);
    assert_eq!(report.flows.len(), 1);
    assert_eq!(report.flows[0].outcome, FlowOutcome::Cancelled);

    // On a Locked vault: an own-key lease (a passphrase grant) holds the
    // key until Vault.lock() revokes it.
    let g = f.grant(
        GrantPurpose::PlatformOp {
            max_duffs: 1_000,
            max_credits: 0,
        },
        Credential::Passphrase(PASS),
    );
    let own = f.lease(FlowKind::TopUp, &[g]).unwrap();
    let view = own.view().unwrap();
    assert!(view.own_key);
    assert!(view.key_expires_in_secs.is_some());
    own.uncounted_funding_signer().unwrap();
    // The async lock returns the report.
    let report = f.engine.block_on(f.session.lock_vault()).unwrap();
    assert_eq!(own.state(), Some(LeaseState::Revoked(RevokeCause::Lock)));
    assert!(report.flows.iter().any(|r| r.lease == own.id_string()));
    assert_eq!(own.view().unwrap().key_expires_in_secs, None, "key dropped");
}

/// A close has sealed the session's gate and not yet locked: the admitted
/// locks are refused, and the host's fail-closed lock still locks, revokes
/// the leases and emits the lock.
#[test]
fn the_unadmitted_lock_locks_once_a_close_sealed_the_gate() {
    let f = fixture(true);
    let l = f
        .lease(FlowKind::Registration, &[f.platform_op(1_000, 1_000)])
        .unwrap();
    let sealed = f.session.gate.pause().commit();
    assert!(f.engine.block_on(f.session.auto_lock_vault()).is_err());
    assert!(f.session.lock_vault_sync().is_err());
    assert_eq!(f.session.vault().status().state, LockState::Unlocked);
    let status = f.session.lock_vault_unadmitted();
    assert_eq!(status.state, LockState::Locked);
    assert_eq!(f.session.vault().status().state, LockState::Locked);
    assert_eq!(l.state(), Some(LeaseState::Revoked(RevokeCause::Lock)));
    assert_eq!(f.lock_events().last(), Some(&LockState::Locked));
    drop(sealed);
    f.eventually("LockProgress::Done", || !f.rec.done().is_empty());
}

#[test]
fn the_background_lease_follows_the_vault_state() {
    let f = fixture(true);
    let s = &f.session;
    f.engine.block_on(s.ensure_background());
    assert!(s.leases.background(&f.wallet).is_some(), "Unlocked");
    s.lock_vault_sync().unwrap();
    assert!(
        s.leases.background(&f.wallet).is_none(),
        "dropped in the freeze"
    );
    f.engine
        .block_on(s.vault_op(|v| v.unlock(PASS, UnlockScope::MixingOnly)))
        .unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert!(s.leases.background(&f.wallet).is_none(), "MixingOnly");
    f.engine
        .block_on(s.vault_op(|v| v.unlock(PASS, UnlockScope::Full)))
        .unwrap();
    f.eventually("the background lease", || {
        s.leases.background(&f.wallet).is_some()
    });
    // A revoking call drops it and re-creates it.
    f.engine
        .block_on(s.revoking_vault_op(RevokeCause::PassphraseChange, |v| {
            v.change_passphrase(PASS, b"new pass phrase")
        }))
        .unwrap();
    assert!(s.leases.background(&f.wallet).is_some());
    // The lazy path: absent, then created on demand.
    s.lock_vault_sync().unwrap();
    assert!(f.engine.block_on(s.background_crypto(f.wallet)).is_none());

    let u = fixture(false);
    assert!(
        u.engine
            .block_on(u.session.background_crypto(u.wallet))
            .is_some(),
        "Unencrypted"
    );
}

/// Polls `fut` on this thread, outside any tokio runtime, as UniFFI's
/// foreign executor polls dw-ffi's futures (the crate docs' contract).
fn block_on_foreign<F: std::future::Future>(fut: F) -> F::Output {
    struct Unpark(std::thread::Thread);
    impl std::task::Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Arc::new(Unpark(std::thread::current())).into();
    let mut cx = std::task::Context::from_waker(&waker);
    let mut fut = std::pin::pin!(fut);
    loop {
        if let std::task::Poll::Ready(out) = fut.as_mut().poll(&mut cx) {
            return out;
        }
        std::thread::park();
    }
}

/// An unlock through `vault_op` polled off the engine's runtime (dw-ffi's
/// `Vault`) re-creates the background lease. Its key read used the
/// caller's runtime and panicked with "there is no reactor running".
#[test]
fn an_unlock_polled_off_the_runtime_recreates_the_background_lease() {
    let f = fixture(true);
    let s = &f.session;
    s.lock_vault_sync().unwrap();
    assert!(s.leases.background(&f.wallet).is_none());
    block_on_foreign(s.vault_op(|v| v.unlock(PASS, UnlockScope::Full))).unwrap();
    assert!(s.leases.background(&f.wallet).is_some());
}

#[test]
fn an_epoch_change_through_vault_op_needs_a_grant_and_rebind_restores() {
    let f = fixture(true);
    let s = &f.session;
    s.lock_vault_sync().unwrap();
    let g = f.grant(
        GrantPurpose::PlatformOp {
            max_duffs: 0,
            max_credits: 1_000,
        },
        Credential::Passphrase(PASS),
    );
    let l = f.lease(FlowKind::ProfileEdit, &[g]).unwrap();
    assert!(l.view().unwrap().own_key);
    f.engine
        .block_on(s.vault_op(|v| v.unlock(PASS, UnlockScope::Full)))
        .unwrap();
    assert_eq!(l.state(), Some(LeaseState::NeedsGrant));
    assert_eq!(l.view().unwrap().key_expires_in_secs, None, "key dropped");
    assert_eq!(
        l.identity_signer(&[0]).unwrap_err(),
        LeaseError::NeedsGrant(BudgetPurpose::Credits)
    );
    f.eventually("the background lease", || {
        s.leases.background(&f.wallet).is_some()
    });
    let fresh = f.platform_op(0, 5_000);
    f.engine.block_on(s.rebind_lease(&l, &[fresh])).unwrap();
    assert_eq!(l.state(), Some(LeaseState::Active));
    assert!(!l.view().unwrap().own_key);
    l.identity_signer(&[0]).unwrap();
}

/// A contact payout's lease in `NeedsGrant` is never rebound: `Invalid`
/// before the fresh grant is redeemed, so the grant stays unused, the lease
/// stays `NeedsGrant` and it never takes a Platform address signer.
fn a_payout_lease_is_never_rebound(source: crate::platform::PaymentSource) {
    let f = fixture(true);
    let s = &f.session;
    s.lock_vault_sync().unwrap();
    let g = f.grant(
        GrantPurpose::PlatformOp {
            max_duffs: 0,
            max_credits: 1_000,
        },
        Credential::Passphrase(PASS),
    );
    let l = match source {
        crate::platform::PaymentSource::Shielded => (f.engine)
            .block_on(s.begin_payout_lease(f.wallet, source, &[g]))
            .unwrap(),
        _ => f.lease(FlowKind::ContactPayFromBalance, &[g]).unwrap(),
    };
    f.engine
        .block_on(s.vault_op(|v| v.unlock(PASS, UnlockScope::Full)))
        .unwrap();
    assert_eq!(l.state(), Some(LeaseState::NeedsGrant));
    let fresh = f.platform_op(0, 5_000);
    assert_eq!(
        f.engine
            .block_on(s.rebind_lease(&l, std::slice::from_ref(&fresh))),
        Err(LeaseError::Invalid)
    );
    let unused =
        (s.vault()).check_grant(&fresh, dw_vault::GrantKind::PlatformOp, Some(&f.wallet.0));
    assert!(unused.is_ok(), "the fresh grant is not redeemed");
    assert!(l.call_platform_address_signer().is_err());
    assert_eq!(l.state(), Some(LeaseState::NeedsGrant));
}

#[test]
fn a_shielded_payout_lease_is_never_rebound() {
    a_payout_lease_is_never_rebound(crate::platform::PaymentSource::Shielded);
}

#[test]
fn a_platform_payout_lease_is_never_rebound() {
    a_payout_lease_is_never_rebound(crate::platform::PaymentSource::Platform);
}

#[test]
fn a_wrong_old_passphrase_revokes_no_lease_and_a_correct_one_revokes_every_lease() {
    let f = fixture(true);
    let s = &f.session;
    let l = f
        .lease(FlowKind::ProfileEdit, &[f.platform_op(0, 5_000)])
        .unwrap();
    let pending = f.platform_op(0, 1_000);
    let change = |old: &[u8], new: &[u8]| {
        f.engine.block_on(
            s.change_passphrase(Zeroizing::new(old.to_vec()), Zeroizing::new(new.to_vec())),
        )
    };
    // DEC-134: a wrong old passphrase, or a rejected new one, is refused
    // before the freeze: every lease and grant stays usable.
    assert!(
        matches!(
            change(b"wrong", b"other"),
            Err(EngineError::Vault(VaultError::WrongPassphrase { .. }))
        ),
        "wrong old passphrase"
    );
    assert!(matches!(
        change(PASS, b""),
        Err(EngineError::Vault(VaultError::PassphraseRejected(_)))
    ));
    assert_eq!(l.state(), Some(LeaseState::Active));
    l.identity_signer(&[0]).unwrap();
    let second = f.lease(FlowKind::ProfileEdit, &[pending]).unwrap();
    assert_eq!(second.state(), Some(LeaseState::Active));

    // A correct one revokes every lease, as before.
    change(PASS, b"new pass phrase").unwrap();
    for lease in [&l, &second] {
        assert_eq!(
            lease.state(),
            Some(LeaseState::Revoked(RevokeCause::PassphraseChange))
        );
    }
    assert_eq!(
        l.identity_signer(&[0]).unwrap_err(),
        LeaseError::Revoked(RevokeCause::PassphraseChange)
    );
    s.vault()
        .unlock(b"new pass phrase", UnlockScope::Full)
        .unwrap();
}

#[test]
fn the_key_window_parks_at_key_until_and_follows_the_proof_wait() {
    let f = fixture(true);
    f.session.lock_vault_sync().unwrap();
    let vault = f.session.vault().clone();
    let wallet = f.wallet;
    let grant = |f: &Fixture| {
        f.grant(
            GrantPurpose::PlatformOp {
                max_duffs: 1_000,
                max_credits: 0,
            },
            Credential::Passphrase(PASS),
        )
    };
    let ttl = Duration::from_millis(300);
    f.engine.block_on(async {
        let (t, _) = table_with(LeaseConfig {
            key_ttl: ttl,
            ..LeaseConfig::default()
        });
        with_journal(&t);
        t.observe_epoch(vault.epoch());
        let begin = |g: String| {
            let (vault, epoch) = (vault.clone(), vault.clone());
            t.begin(
                wallet,
                FlowKind::Registration,
                move || {
                    let flow = (FlowKind::Registration, None);
                    issue(&vault, &wallet, flow, &[g], None, false)
                },
                move || epoch.epoch(),
            )
        };
        // Without funding: the key drops at key_until and the lease parks.
        let a = begin(grant(&f)).await.unwrap();
        a.uncounted_funding_signer().unwrap();
        tokio::time::sleep(ttl + Duration::from_millis(150)).await;
        assert_eq!(a.state(), Some(LeaseState::Parked));
        assert_eq!(
            a.uncounted_funding_signer().unwrap_err(),
            LeaseError::Parked(BudgetPurpose::Funding)
        );
        assert!(t.inspect(|i| i.leases[&a.id()].key.is_none()));

        // The proof wait moves key_until to its own timeout.
        let b = begin(grant(&f)).await.unwrap();
        let t2 = Arc::clone(&t);
        b.scope(async move { t2.register(wallet, art(1), 500, Vec::new()).await })
            .await
            .unwrap();
        t.proof_wait_started(wallet, art(1), ttl * 3);
        assert_eq!(b.state(), Some(LeaseState::AwaitingProof));
        tokio::time::sleep(ttl + Duration::from_millis(150)).await;
        b.uncounted_funding_signer().unwrap();
        tokio::time::sleep(ttl * 2).await;
        assert_eq!(b.state(), Some(LeaseState::Parked));

        // park drops it at once.
        let c = begin(grant(&f)).await.unwrap();
        c.park();
        assert!(t.inspect(|i| i.leases[&c.id()].key.is_none()));
        let _ = status();
    });
}

#[test]
fn close_revokes_every_lease_and_closes_the_journal() {
    let f = fixture(false);
    let l = f
        .lease(FlowKind::Withdraw, &[f.platform_op(0, 1_000)])
        .unwrap();
    f.engine
        .block_on(f.engine.close_network(DashNetwork::Regtest))
        .unwrap();
    assert_eq!(l.state(), Some(LeaseState::Revoked(RevokeCause::Close)));
    assert!(l.table.journal.get().is_none());
}

// Review P2a r1 regressions (F3, F5).

/// What the fake library does once entered.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Library {
    Accept,
    Unconfirmed,
    Hang,
}

/// The library's broadcast behind `TxDraft`'s test seam.
struct FakeLibrary {
    before: Duration,
    mode: Library,
    entered: std::sync::atomic::AtomicU32,
}

impl FakeLibrary {
    fn install(d: &crate::send::TxDraft, before: Duration, mode: Library) -> Arc<Self> {
        let lib = Arc::new(Self {
            before,
            mode,
            entered: Default::default(),
        });
        *d.broadcaster.lock().unwrap() = Some(lib.clone());
        lib
    }

    fn entered(&self) -> u32 {
        self.entered.load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl crate::send::TestBroadcaster for FakeLibrary {
    fn before_entry(&self) -> std::pin::Pin<Box<dyn Future<Output = ()> + Send>> {
        Box::pin(tokio::time::sleep(self.before))
    }

    fn broadcast(
        &self,
        tx: &dashcore::Transaction,
        first: bool,
    ) -> std::pin::Pin<
        Box<dyn Future<Output = Result<Txid, platform_wallet::PlatformWalletError>> + Send>,
    > {
        assert!(first, "a leased First enters the library as first");
        self.entered
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let txid = tx.txid();
        let mode = self.mode;
        Box::pin(async move {
            match mode {
                Library::Accept => Ok(txid),
                Library::Unconfirmed => Err(
                    platform_wallet::PlatformWalletError::TransactionBroadcastUnconfirmed(
                        "no verdict yet".into(),
                    ),
                ),
                Library::Hang => std::future::pending().await,
            }
        })
    }
}

fn accept_and_pay(f: &Fixture, cap: u64) -> Lease {
    let grants = [
        f.platform_op(0, 1_000),
        f.grant(GrantPurpose::Spend { max_duffs: cap }, Credential::None),
    ];
    f.lease(FlowKind::AcceptAndPay, &grants).unwrap()
}

/// F3: a leased First is handed off end to end and accepted: Sent.
#[test]
fn r1_f3_a_leased_first_hands_off_end_to_end() {
    let f = fixture(false);
    f.credit(1, COIN);
    let l = accept_and_pay(&f, 5_000_000);

    let d = f.draft(1_000_000);
    let lib = FakeLibrary::install(&d, Duration::ZERO, Library::Accept);
    let p = f.engine.block_on(d.prepare(l.id_string())).unwrap();
    let txid = ArtifactId::parse(&p.summary().txid).unwrap();
    f.engine.block_on(d.broadcast(p)).unwrap();
    assert_eq!(lib.entered(), 1);
    assert_eq!(
        f.session.leases.dispatch_status(f.wallet, txid),
        Some(DispatchState::Sent)
    );
    assert!(
        spend_of(&l).unwrap() > 1_000_000,
        "a sent payment stays charged"
    );
}

/// F3: an unconfirmed hand-off of a leased First is MaybeSent, charged,
/// its inputs held.
#[test]
fn r1_f3_an_unconfirmed_leased_first_is_maybe_sent() {
    let f = fixture(false);
    f.credit(1, COIN);
    let l = accept_and_pay(&f, 5_000_000);
    let d = f.draft(1_000_000);
    let lib = FakeLibrary::install(&d, Duration::ZERO, Library::Unconfirmed);
    let p = f.engine.block_on(d.prepare(l.id_string())).unwrap();
    let txid = ArtifactId::parse(&p.summary().txid).unwrap();
    assert!(matches!(
        send_failure(f.engine.block_on(d.broadcast(Arc::clone(&p)))),
        SendFailure::BroadcastUnknown { .. }
    ));
    assert_eq!(lib.entered(), 1);
    assert_eq!(
        f.session.leases.dispatch_status(f.wallet, txid),
        Some(DispatchState::MaybeSent)
    );
    assert!(
        spend_of(&l).unwrap() > 1_000_000,
        "MaybeSent keeps its charge"
    );
    assert!(f.reserved() > 0, "its inputs stay held");
    assert_eq!(
        send_failure(f.engine.block_on(d.abandon(p))),
        SendFailure::PreparedTxSpent
    );
}

/// F3: a First whose wait before the library outlives the permit never
/// enters it: definitely unsent, released and refunded.
#[test]
fn r1_f3_a_first_past_its_deadline_never_enters_the_library() {
    let f = fixture(false);
    f.credit(1, COIN);
    let l = accept_and_pay(&f, 5_000_000);
    let d = f.draft(1_000_000);
    let ttl = super::LeaseConfig::default().permit_ttl;
    let lib = FakeLibrary::install(&d, ttl + Duration::from_secs(1), Library::Accept);
    let p = f.engine.block_on(d.prepare(l.id_string())).unwrap();
    let txid = ArtifactId::parse(&p.summary().txid).unwrap();
    assert_eq!(
        send_failure(f.engine.block_on(d.broadcast(p))),
        SendFailure::Cancelled
    );
    assert_eq!(lib.entered(), 0, "never entered past the deadline");
    assert_eq!(
        f.session.leases.dispatch_status(f.wallet, txid),
        Some(DispatchState::NotSent)
    );
    assert_eq!(spend_of(&l), Some(0));
    assert_eq!(f.reserved(), 0);
}

/// F3: a library call still running at the deadline ends there as
/// MaybeSent, its inputs held; a lock returns by then.
#[test]
fn r1_f3_a_hanging_hand_off_ends_at_the_deadline_as_maybe_sent() {
    let f = fixture(false);
    f.credit(1, COIN);
    let l = accept_and_pay(&f, 5_000_000);
    let d = f.draft(1_000_000);
    let lib = FakeLibrary::install(&d, Duration::ZERO, Library::Hang);
    let p = f.engine.block_on(d.prepare(l.id_string())).unwrap();
    let txid = ArtifactId::parse(&p.summary().txid).unwrap();
    let ttl = super::LeaseConfig::default().permit_ttl;
    f.engine.block_on(async {
        let started = tokio::time::Instant::now();
        let send = tokio::spawn({
            let (d, p) = (Arc::clone(&d), Arc::clone(&p));
            async move { d.broadcast(p).await }
        });
        tokio::time::timeout(Duration::from_secs(5), async {
            while lib.entered() == 0 {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await
        .unwrap();
        f.session.lock_vault().await.unwrap();
        let result = tokio::time::timeout(Duration::from_secs(1), send)
            .await
            .expect("the hand-off ends at the deadline")
            .unwrap();
        assert!(matches!(
            result,
            Err(EngineError::Send(SendFailure::BroadcastUnknown { .. }))
        ));
        assert!(started.elapsed() < ttl + Duration::from_secs(1));
    });
    assert_eq!(
        f.session.leases.dispatch_status(f.wallet, txid),
        Some(DispatchState::MaybeSent)
    );
    assert!(f.reserved() > 0, "its inputs stay held");
}

/// F3 (Sol's witness): with the real SPV client, a First whose library
/// call waits on the wallet manager past the deadline is cut there.
#[test]
fn r1_f3_the_real_spv_dispatch_stops_at_the_permit_deadline() {
    let f = fixture(false);
    f.credit(1, COIN);
    let l = accept_and_pay(&f, 5_000_000);
    let d = f.draft(1_000_000);
    let p = f.engine.block_on(d.prepare(l.id_string())).unwrap();
    let txid = ArtifactId::parse(&p.summary().txid).unwrap();
    f.engine.block_on(async {
        let manager = f.session.manager().unwrap();
        // The actual SPV client, without its network run loop.
        crate::fsutil::create_owned_dir(f.session.data_dir(), std::path::Path::new("spv")).unwrap();
        manager
            .spv()
            .start(f.session.spv_config().unwrap())
            .await
            .unwrap();
        let wallet = f.session.wallet(&f.wallet).await.unwrap();
        let pause = Arc::new(crate::coins::TestPause::default());
        *f.session.hub.pause_hand_off.lock().unwrap() = Some(Arc::clone(&pause));
        let task = tokio::spawn({
            let d = Arc::clone(&d);
            async move { d.broadcast(p).await }
        });
        tokio::time::timeout(Duration::from_secs(5), async {
            while !pause.reached.load(std::sync::atomic::Ordering::SeqCst) {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await
        .unwrap();
        assert!(l.view().unwrap().in_flight > 0);
        let held = wallet.state_mut().await;
        pause.release.notify_one();
        tokio::time::sleep(Duration::from_millis(100)).await;
        f.session.lock_vault().await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        // The library call is dropped at the deadline and the attempt
        // finished; what still waits on the held guard is the engine's
        // send-metadata bookkeeping, which never reaches the transport.
        let attempt_live = l.view().unwrap().in_flight > 0;
        drop(held);
        let result = task.await.unwrap();
        manager.spv().stop().await.unwrap();
        assert!(!attempt_live, "the dispatch outlived its permit");
        assert_eq!(
            f.session.leases.dispatch_status(f.wallet, txid),
            Some(DispatchState::MaybeSent)
        );
        assert!(matches!(
            result,
            Err(EngineError::Send(SendFailure::BroadcastUnknown { .. }))
        ));
    });
}

/// F5: a payment exactly at its Spend cap prepares; one duff over does
/// not.
#[test]
fn r1_f5_a_payment_exactly_at_the_cap_prepares() {
    let f = fixture(false);
    f.credit(1, COIN);
    let d = f.draft(1_000_000);
    let reference = f.grant(
        GrantPurpose::Spend {
            max_duffs: 5_000_000,
        },
        Credential::None,
    );
    let p = f.engine.block_on(d.prepare(reference)).unwrap();
    let debit = p.summary().total_debit;
    f.engine.block_on(d.abandon(p)).unwrap();

    let under = accept_and_pay(&f, debit - 1);
    assert!(matches!(
        send_failure(f.engine.block_on(d.prepare(under.id_string()))),
        SendFailure::GrantExceeded { .. }
    ));
    assert_eq!(spend_of(&under), Some(0));
    let exact = accept_and_pay(&f, debit);
    let p = f.engine.block_on(d.prepare(exact.id_string())).unwrap();
    assert_eq!(spend_of(&exact), Some(debit));
    f.engine.block_on(d.abandon(p)).unwrap();
    assert_eq!(spend_of(&exact), Some(0));
}

/// F7 (Sol's real-vault interleaving): a lock whose caller is dropped
/// still gates and drains; an unlock and a grant meanwhile, then a
/// synchronous lock during the drain locks again and kills that grant.
#[test]
fn r1_f7_a_real_lock_dropped_unlocked_and_locked_again_during_its_drain() {
    let f = fixture(true);
    let l = f
        .lease(FlowKind::Withdraw, &[f.platform_op(0, 1000)])
        .unwrap();
    f.engine.block_on(async {
        let t = Arc::clone(&f.session.leases);
        let permit = super::tests::first(t.admit(super::tests::transition(&l, art(82), 10)).await);
        let k1 = tokio::spawn({
            let s = Arc::clone(&f.session);
            async move { s.lock_vault().await }
        });
        tokio::time::timeout(Duration::from_secs(5), async {
            while f.session.vault().lock_state() != LockState::Locked
                || t.with_j(|i, _| i.barrier.gates) != 0
            {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await
        .unwrap();
        // The gate and drain outlive their caller.
        k1.abort();
        let unlock = tokio::spawn({
            let s = Arc::clone(&f.session);
            async move { s.vault_op(|v| v.unlock(PASS, UnlockScope::Full)).await }
        });
        tokio::time::timeout(Duration::from_secs(5), async {
            while f.session.vault().lock_state() != LockState::Unlocked {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await
        .unwrap();
        let g = f.platform_op(0, 10);
        assert!(t.with_j(|i, _| i.barrier.drains) > 0, "K1 still drains");
        f.session.lock_vault_sync().unwrap();
        assert_eq!(f.session.vault().lock_state(), LockState::Locked);
        assert!(
            f.session
                .vault()
                .check_grant(&g, dw_vault::GrantKind::PlatformOp, Some(&f.wallet.0))
                .is_err(),
            "a grant issued before K2 dies with it"
        );
        permit.finish(Outcome::NotSent);
        unlock.await.unwrap().unwrap();
    });
}

/// E0-04 §2a.3 on a real session: a Mode B funding call's permit is quoted
/// `amount + fee_bound_worst` from the wallet's coins, reads the wallet's
/// tracked rows first, and hands out a funding signer that counts what it
/// releases and a `Locked` refusal; the facade's `dispatch_status` answers
/// the funding step id from the derivation (§2a.5) and a resumable step id
/// from its marker.
#[test]
fn mode_b_a_funding_permit_counts_its_signer_and_the_facade_reads_its_status() {
    use key_wallet::Signer as _;
    use platform_wallet::AssetLockFundingType;
    use std::str::FromStr;

    const STEP: &str = "registration/1/funding";
    let f = fixture(false);
    f.credit(1, COIN);
    f.credit(2, COIN);
    assert_eq!(f.registration_draft(0), 1);
    let s = &f.session;
    let fee = (f.engine)
        .block_on(s.fee_bound_worst(f.wallet, 1_000_000))
        .unwrap();
    assert_eq!(fee, crate::fees::asset_lock_fee_bound(1));
    let dashpay = s.dashpay(f.wallet);
    assert_eq!(
        f.engine
            .block_on(dashpay.dispatch_status(STEP.into()))
            .unwrap(),
        None,
        "never registered: no marker, no row, no draft"
    );
    let grant = f.platform_op(1_000_000, 0);
    let l = f.lease(FlowKind::Registration, &[grant]).unwrap();
    let key = FundingKey {
        funding_type: AssetLockFundingType::IdentityRegistration,
        identity_index: 0,
        account: 0,
    };
    let too_much = f.engine.block_on(s.funding_call_permit(
        &l,
        "create_funded_asset_lock_proof",
        // All of it, with nothing left for the identity step.
        1_000_000 - fee,
        STEP.into(),
        key,
        f.fence(),
    ));
    assert_eq!(
        too_much.unwrap_err(),
        PlatformError::GrantExceeded {
            purpose: BudgetPurpose::Funding,
            needed: 1_000_001,
            remaining: 1_000_000,
        }
    );
    let permit = f
        .engine
        .block_on(s.funding_call_permit(
            &l,
            "create_funded_asset_lock_proof",
            500_000,
            STEP.into(),
            key,
            f.fence(),
        ))
        .unwrap();
    let view = l.view().unwrap();
    assert!(view.funds_committed && view.call_running);
    assert_eq!(view.budgets[0].spent, 500_000 + fee, "the sum is charged");

    let signer = permit.funding_signer().unwrap();
    let path = key_wallet::DerivationPath::from_str("m/44'/1'/0'/0/0").unwrap();
    f.engine.block_on(signer.public_key(&path)).unwrap();
    assert_eq!(
        permit.signatures().released(),
        0,
        "a public key is no signature"
    );
    f.engine
        .block_on(signer.sign_ecdsa(&path, [1; 32]))
        .unwrap();
    assert_eq!(permit.signatures().released(), 1);
    assert_eq!(
        f.engine
            .block_on(dashpay.dispatch_status(STEP.into()))
            .unwrap(),
        Some(DispatchState::MaybeSent)
    );
    // The vault's own lock ends the signer's epoch.
    s.vault().lock();
    assert!(matches!(
        f.engine.block_on(signer.sign_ecdsa(&path, [2; 32])),
        Err(dw_vault::SignerError::Locked)
    ));
    assert!(permit.signatures().locked());
    assert_eq!(permit.signatures().released(), 1);
    // An input was refused, so no transaction of the call is complete: its
    // release row counts for nothing.
    assert!(s.leases.call_step(f.wallet, STEP).released.is_some());
    assert_eq!(permit.finish(false), FlowOutcome::Cancelled);
    assert_eq!(
        f.engine
            .block_on(dashpay.dispatch_status(STEP.into()))
            .unwrap(),
        Some(DispatchState::NotSent)
    );
    // A resumable step id reads its marker: none here.
    assert_eq!(
        f.engine
            .block_on(dashpay.dispatch_status("withdrawal/w/submit".into()))
            .unwrap(),
        None
    );
    assert!(matches!(
        f.engine
            .block_on(dashpay.dispatch_status("not a step".into())),
        Err(PlatformError::InvalidArgument { .. })
    ));
}

/// A key refused once the build got its credit key says nothing about the
/// lock: the library may have sent it without storing it (review P2b r6
/// R6-01), so the call reads possibly sent.
#[test]
fn mode_b_a_refusal_after_the_credit_key_reads_possibly_sent() {
    use key_wallet::Signer as _;
    use std::str::FromStr;

    const STEP: &str = "registration/1/funding";
    let f = fixture(false);
    f.credit(1, COIN);
    f.registration_draft(0);
    let s = &f.session;
    let grant = f.platform_op(10_000_000, 0);
    let l = f.lease(FlowKind::Registration, &[grant]).unwrap();
    let key = FundingKey {
        funding_type: platform_wallet::AssetLockFundingType::IdentityRegistration,
        identity_index: 0,
        account: 0,
    };
    let (what, step) = ("create_funded_asset_lock_proof", STEP.into());
    let permit =
        (f.engine).block_on(s.funding_call_permit(&l, what, 1_000_000, step, key, f.fence()));
    let permit = permit.unwrap();
    let signer = permit.funding_signer().unwrap();
    let path = key_wallet::DerivationPath::from_str("m/44'/1'/0'/0/0").unwrap();
    (f.engine.block_on(signer.sign_ecdsa(&path, [1; 32]))).unwrap();
    f.engine.block_on(signer.public_key(&path)).unwrap();
    s.vault().lock();
    assert!(f.engine.block_on(signer.public_key(&path)).is_err());
    assert_eq!(permit.finish(false), FlowOutcome::MaybeSent);
    assert_eq!(
        s.leases.funding_status(f.wallet, STEP),
        Some(DispatchState::MaybeSent)
    );
}

/// One lock per call (O-1): once a lock the call signed is recorded, the
/// permit's funding signer refuses every sighash it has not signed; the
/// recorded lock's own it signs again (an identical retry).
#[test]
fn mode_b_a_funding_signer_signs_one_lock_per_call() {
    use key_wallet::Signer as _;
    use std::str::FromStr;

    const STEP: &str = "registration/1/funding";
    let f = fixture(false);
    f.credit(1, COIN);
    f.registration_draft(0);
    let s = &f.session;
    let l = f
        .lease(FlowKind::Registration, &[f.platform_op(10_000_000, 0)])
        .unwrap();
    let permit = f
        .engine
        .block_on(s.funding_call_permit(
            &l,
            "create_funded_asset_lock_proof",
            1_000_000,
            STEP.into(),
            FundingKey {
                funding_type: platform_wallet::AssetLockFundingType::IdentityRegistration,
                identity_index: 0,
                account: 0,
            },
            f.fence(),
        ))
        .unwrap();
    let signer = permit.funding_signer().unwrap();
    let path = key_wallet::DerivationPath::from_str("m/44'/1'/0'/0/0").unwrap();
    for sighash in [[1; 32], [2; 32]] {
        f.engine
            .block_on(signer.sign_ecdsa(&path, sighash))
            .unwrap();
    }
    s.leases.record_signed_locks(
        f.wallet,
        &[StoredLock {
            txid: Txid::from_byte_array([1; 32]),
            inputs: vec![OutPoint::new(Txid::from_byte_array([7; 32]), 0)],
            sighashes: Some(vec![[1; 32], [2; 32]]),
            built: true,
        }],
    );
    assert!(matches!(
        f.engine.block_on(signer.sign_ecdsa(&path, [3; 32])),
        Err(dw_vault::SignerError::PathNotAllowed(_))
    ));
    f.engine
        .block_on(signer.sign_ecdsa(&path, [2; 32]))
        .unwrap();
    assert_eq!(
        permit.signatures().released(),
        3,
        "the refusal released nothing"
    );
    assert_eq!(permit.finish(false), FlowOutcome::MaybeSent);
}

/// Reviews M-3, M-4: a funding permit vouches for its step's key, so it
/// refuses before anything is charged or marked a step that is no funding
/// step, a top-up step (no own key yet), a registration step whose draft
/// has no known key, and a key that is not the draft's own.
#[test]
fn mode_b_a_funding_permit_refuses_a_step_or_key_it_cannot_vouch_for() {
    use platform_wallet::AssetLockFundingType as T;
    let f = fixture(false);
    f.credit(1, COIN);
    let draft = f.registration_draft(4);
    let step = format!("registration/{draft}/funding");
    let s = &f.session;
    let l = f
        .lease(FlowKind::Registration, &[f.platform_op(10_000_000, 0)])
        .unwrap();
    let key = |funding_type, identity_index, account| FundingKey {
        funding_type,
        identity_index,
        account,
    };
    let permit = |step: &str, key: FundingKey| {
        f.engine.block_on(s.funding_call_permit(
            &l,
            "create_funded_asset_lock_proof",
            1_000_000,
            step.into(),
            key,
            f.fence(),
        ))
    };
    let refused = |step: &str, key: FundingKey, detail: &str| match permit(step, key) {
        Err(PlatformError::InvalidArgument { detail: d }) => {
            assert!(d.contains(detail), "{step}: {d}")
        }
        other => panic!("{step}: {other:?}"),
    };
    let own = key(T::IdentityRegistration, 4, 0);
    refused("withdrawal/1/submit", own, "is not a funding step");
    refused("registration/1/2/funding", own, "is not a funding step");
    refused(
        "topup/i/funding",
        key(T::IdentityRegistration, 4, 0),
        "is no top-up's funding key",
    );
    refused(
        "shield/0/funding",
        key(T::IdentityTopUp, 0, 0),
        "is no shield's funding key",
    );
    refused("registration/999/funding", own, "has no funding key");
    for wrong in [
        key(T::IdentityRegistration, 5, 0),
        key(T::IdentityRegistration, 4, 1),
        key(T::IdentityInvitation, 4, 0),
    ] {
        refused(&step, wrong, "is not the funding key");
    }
    // So is a drain. The first shows that it is before its coins are read: there
    // is no wallet to read them of.
    for (step, wallet, detail) in [
        (
            "shield/0/funding",
            WalletId([9; 32]),
            "the coin fence is another wallet's",
        ),
        ("withdrawal/1/submit", f.wallet, "is not a funding step"),
        ("shield/0/funding", f.wallet, "is no shield's funding key"),
    ] {
        let drained = f.engine.block_on(async {
            let fence = s.coin_fences.acquire(wallet).await;
            s.drain_call_permit(&l, "drain", 1_000_000, step.into(), own, fence)
                .await
        });
        match drained {
            Err(PlatformError::InvalidArgument { detail: d }) => assert!(d.contains(detail), "{d}"),
            other => panic!("{step}: {other:?}"),
        }
    }
    let view = l.view().unwrap();
    assert!(!view.call_running && !view.funds_committed);
    assert!(view.budgets.iter().all(|b| b.spent == 0), "nothing charged");
    for step in [
        step.as_str(),
        "topup/i/funding",
        "shield/0/funding",
        "registration/999/funding",
    ] {
        assert_eq!(s.leases.call_step(f.wallet, step).funding, None, "{step}");
    }
    // The draft's own key: the permit.
    permit(&step, own).unwrap().finish(true);
}

/// Review M-1: a counting signer kept past its permit (a clone the library
/// still holds) signs nothing. A signature being signed when the permit
/// ends counts: the call ends `MaybeSent`, not `Cancelled`. The step reads
/// `NotSent`: no lock of the call was recorded, and one stored now stops
/// the process before its send (§2a.7).
#[test]
fn mode_b_a_signer_that_outlives_its_permit_signs_nothing() {
    use dpp::identity::identity_public_key::v0::IdentityPublicKeyV0;
    use dpp::identity::signer::Signer as _;
    use dpp::identity::{IdentityPublicKey, KeyType, Purpose, SecurityLevel};
    use key_wallet::Signer as _;
    use std::str::FromStr;

    const STEP: &str = "registration/1/funding";
    let f = fixture(false);
    f.credit(1, COIN);
    f.registration_draft(0);
    let s = &f.session;
    let dashpay = s.dashpay(f.wallet);
    let l = f
        .lease(FlowKind::Registration, &[f.platform_op(10_000_000, 5_000)])
        .unwrap();
    let permit = f
        .engine
        .block_on(s.funding_call_permit(
            &l,
            "create_funded_asset_lock_proof",
            1_000_000,
            STEP.into(),
            FundingKey {
                funding_type: platform_wallet::AssetLockFundingType::IdentityRegistration,
                identity_index: 0,
                account: 0,
            },
            f.fence(),
        ))
        .unwrap();
    let kept = permit.funding_signer().unwrap().clone();
    let identity = permit.identity_signer(&[0]).unwrap().clone();
    let count = permit.signatures();
    // The library is inside `sign_ecdsa` when the permit is dropped.
    let in_flight = count.begin().expect("open");
    assert_eq!(
        permit.finish(false),
        FlowOutcome::MaybeSent,
        "not Cancelled"
    );
    assert_eq!(
        f.engine
            .block_on(dashpay.dispatch_status(STEP.into()))
            .unwrap(),
        Some(DispatchState::NotSent),
        "no lock recorded"
    );
    drop(in_flight);
    // Used afterwards: refused, nothing signed.
    let path = key_wallet::DerivationPath::from_str("m/44'/1'/0'/0/0").unwrap();
    assert!(matches!(
        f.engine.block_on(kept.sign_ecdsa(&path, [1; 32])),
        Err(dw_vault::SignerError::Locked)
    ));
    let key = IdentityPublicKey::V0(IdentityPublicKeyV0 {
        id: 0,
        purpose: Purpose::AUTHENTICATION,
        security_level: SecurityLevel::HIGH,
        contract_bounds: None,
        key_type: KeyType::ECDSA_SECP256K1,
        read_only: false,
        data: vec![2; 33].into(),
        disabled_at: None,
    });
    assert!(matches!(
        f.engine.block_on(identity.sign(&key, b"data")),
        Err(dpp::ProtocolError::ExternalSignerError(m)) if m == dw_vault::SignerError::Locked.to_string()
    ));
    assert!(!identity.can_sign_with(&key), "the preflight asks nothing");
    assert_eq!(count.released(), 0);
    assert_eq!(
        f.engine
            .block_on(dashpay.dispatch_status(STEP.into()))
            .unwrap(),
        Some(DispatchState::NotSent)
    );
}

/// Review L-3: dpp's preflight (`can_sign_with`) that meets a locked vault
/// reports `Locked` to the call permit, as `sign` does.
#[test]
fn mode_b_a_locked_preflight_counts_as_locked() {
    use dpp::identity::identity_public_key::v0::IdentityPublicKeyV0;
    use dpp::identity::signer::Signer as _;
    use dpp::identity::{IdentityPublicKey, KeyType, Purpose, SecurityLevel};

    let f = fixture(false);
    let s = &f.session;
    let l = f
        .lease(FlowKind::ProfileEdit, &[f.platform_op(0, 5_000)])
        .unwrap();
    let permit = l
        .call_permit(
            "DashPay.update_profile",
            Some(CallQuote {
                purpose: BudgetPurpose::Credits,
                amount: 100,
            }),
        )
        .unwrap();
    let signer = permit.identity_signer(&[0]).unwrap();
    let key = IdentityPublicKey::V0(IdentityPublicKeyV0 {
        id: 0,
        purpose: Purpose::AUTHENTICATION,
        security_level: SecurityLevel::HIGH,
        contract_bounds: None,
        key_type: KeyType::ECDSA_SECP256K1,
        read_only: false,
        data: vec![2; 33].into(),
        disabled_at: None,
    });
    // Not the wallet's key: false, and no Locked.
    assert!(!signer.can_sign_with(&key));
    assert!(!permit.signatures().locked());
    s.vault().lock();
    assert!(!signer.can_sign_with(&key));
    assert!(permit.signatures().locked());
    assert_eq!(permit.finish(false), FlowOutcome::Cancelled);
}

/// Review L-4: a wallet created, imported or restored gets the refresh
/// and resume pass `load_wallet` gives a reopened one: its funding
/// statuses are read with no `dispatch_status` call.
#[test]
fn mode_b_an_imported_wallet_gets_its_tracked_rows_read() {
    let f = fixture(false);
    f.eventually("the imported wallet's rows read", || {
        f.session.leases.has_tracked_snapshot(f.wallet)
    });
}

/// The library's broadcast for Repair's self-spend: accepts, and records
/// what it was handed and the step's self-spends at that moment.
struct SelfSpendSeam {
    session: Arc<NetworkSession>,
    wallet: WalletId,
    step: &'static str,
    seen: std::sync::Mutex<Option<(dashcore::Transaction, Vec<[u8; 32]>)>>,
}

impl crate::send::TestBroadcaster for SelfSpendSeam {
    fn before_entry(&self) -> std::pin::Pin<Box<dyn Future<Output = ()> + Send>> {
        Box::pin(std::future::ready(()))
    }

    fn broadcast(
        &self,
        tx: &dashcore::Transaction,
        _first: bool,
    ) -> std::pin::Pin<
        Box<dyn Future<Output = Result<Txid, platform_wallet::PlatformWalletError>> + Send>,
    > {
        let spends = self
            .session
            .leases
            .call_step(self.wallet, self.step)
            .self_spends
            .iter()
            .map(|s| s.txid)
            .collect();
        *self.seen.lock().unwrap() = Some((tx.clone(), spends));
        let txid = tx.txid();
        Box::pin(async move { Ok(txid) })
    }
}

/// Repair of a stuck drain (a shield step whose lock spent CoinJoin
/// coins): the self-spend takes exactly the CoinJoin coins the lock's
/// record names that are still unspent, whether or not the wallet holds
/// other coins (never pooled with them), so it conflicts with the lock;
/// once it is ChainLocked the step reads not sent and its coins are free.
#[test]
fn repair_of_a_stuck_drain_spends_the_locks_coinjoin_inputs_alone() {
    const STEP: &str = "shield/0/funding";
    for ordinary in [false, true] {
        let f = fixture(false);
        let a = f.credit_coinjoin(1, COIN);
        let b = f.credit_coinjoin(2, COIN / 10);
        // A CoinJoin coin the lock did not spend, and a coin of the wallet.
        f.credit_coinjoin(3, COIN / 100);
        if ordinary {
            f.credit(4, COIN);
        }
        f.stuck_drain(STEP, 70, &[a, b]);
        f.refresh();
        let status = || f.session.leases.funding_status(f.wallet, STEP);
        assert_eq!(status(), Some(DispatchState::MaybeSent));
        let tx = f.repair(STEP);
        let spent: std::collections::HashSet<OutPoint> =
            tx.input.iter().map(|i| i.previous_output).collect();
        assert_eq!(spent, [a, b].into(), "ordinary balance: {ordinary}");
        assert_eq!(status(), Some(DispatchState::NotSent), "{ordinary}");
        assert!(f.session.leases.unresolved_lock_inputs(f.wallet).is_empty());
    }
}

/// An upgraded wallet (`TRACKED_WALLET_KEY` unset) classifies an existing
/// CoinJoin denomination as a `Legacy` hand-off. When that coin is also an
/// input of a stuck drain asset-lock, `lock_input` stays set so Repair's
/// self-spend draft still builds and spends it, while Pay, Max and coin
/// control keep it out.
#[test]
fn repair_of_a_stuck_drain_keeps_legacy_handoff_input_repairable_and_unspendable() {
    use crate::CoinFilter;
    use crate::coinjoin::{CoinJoinHandoff, TRACKED_WALLET_KEY};
    use crate::send::{CoinSource, FeeMode, SendFailure};

    const STEP: &str = "shield/0/funding";
    const DENOM: u64 = 10_000_100;
    assert!(dw_coinjoin::denoms::is_denominated(DENOM));

    let f = fixture(false);
    let coin = f.credit_coinjoin(1, DENOM);
    let scope = dw_appdb::local_scope(&f.wallet.to_string());
    f.engine
        .block_on(
            f.session
                .appdb_op(move |db| db.set_setting_durable(&scope, TRACKED_WALLET_KEY, None)),
        )
        .unwrap();

    // Confirm the upgraded wallet classifies the denomination as a Legacy hand-off.
    let s = Arc::clone(&f.session);
    let wallet_id = f.wallet;
    let before = f
        .engine
        .block_on(f.session.on_runtime(async move {
            let fence = s.coin_fence(wallet_id).await?;
            let wallet = s.wallet(&wallet_id).await?;
            let snap = s.coin_snapshot(&fence, &wallet).await?;
            drop(fence);
            Ok(snap)
        }))
        .unwrap();
    let legacy = before
        .coins
        .iter()
        .find(|c| c.utxo.outpoint == coin)
        .expect("coin in snapshot");
    assert!(
        matches!(legacy.coinjoin_handoff, Some(CoinJoinHandoff::Legacy)),
        "expected Legacy hand-off on upgraded wallet, got {:?}",
        legacy.coinjoin_handoff
    );

    f.stuck_drain(STEP, 70, &[coin]);
    f.refresh();
    assert_eq!(
        f.session.leases.funding_status(f.wallet, STEP),
        Some(DispatchState::MaybeSent)
    );

    // The coin stays out of Pay (Core, Mixed, and explicit coin control).
    for source in [
        CoinSource::Any,
        CoinSource::FullyMixedOnly,
        CoinSource::Outpoints(vec![coin]),
    ] {
        let pay = f.draft(DENOM / 2);
        pay.set_source(source.clone()).unwrap();
        let err = f.engine.block_on(pay.estimate());
        assert!(
            err.is_err(),
            "Pay ({source:?}) must not take {coin}: {err:?}"
        );
    }

    // The coin stays out of Max for Core, Mixed, and explicit coin control.
    let fee = FeeMode::Recommended { target_blocks: 6 };
    assert_eq!(
        f.engine
            .block_on(f.session.max_spendable(f.wallet, CoinSource::Any, fee))
            .unwrap(),
        0
    );
    assert_eq!(
        f.engine
            .block_on(
                f.session
                    .max_spendable(f.wallet, CoinSource::FullyMixedOnly, fee)
            )
            .unwrap(),
        0
    );
    let max_outpoint = f.engine.block_on(f.session.max_spendable(
        f.wallet,
        CoinSource::Outpoints(vec![coin]),
        fee,
    ));
    assert!(
        matches!(
            max_outpoint,
            Err(EngineError::Send(SendFailure::OutpointUnavailable(o))) if o == coin
        ),
        "Max coin control must reject {coin}: {max_outpoint:?}"
    );

    // The coin stays out of spendable coin control.
    let rows = f
        .engine
        .block_on(f.session.utxos(
            f.wallet,
            CoinFilter {
                include_locked: true,
                ..Default::default()
            },
        ))
        .unwrap();
    let row = rows
        .iter()
        .find(|r| r.outpoint == coin)
        .expect("coin listed in utxos");
    assert!(row.reserved, "coin control must mark {coin} reserved");
    assert!(!row.spendable, "coin control must mark {coin} unspendable");

    // Repair's draft builds and spends the lock's CoinJoin input.
    let repair_draft = f
        .engine
        .block_on(f.session.stuck_funding_draft(f.wallet, STEP))
        .unwrap();
    let estimate = f
        .engine
        .block_on(repair_draft.estimate())
        .expect("Repair draft must build for Legacy hand-off drain input");
    assert_eq!(estimate.input_count, 1);

    let tx = f.repair(STEP);
    let spent: std::collections::HashSet<OutPoint> =
        tx.input.iter().map(|i| i.previous_output).collect();
    assert_eq!(spent, [coin].into());
    assert_eq!(
        f.session.leases.funding_status(f.wallet, STEP),
        Some(DispatchState::NotSent)
    );
    assert!(f.session.leases.unresolved_lock_inputs(f.wallet).is_empty());
}

/// Repair of a stuck drain waits for mixing to stop and for another move
/// of the CoinJoin coins to end: nothing is signed or reserved, and the
/// grant stays unused.
#[test]
fn repair_of_a_stuck_drain_is_refused_while_mixing_or_a_move_runs() {
    use crate::coinjoin::CoinJoinFailure;
    const STEP: &str = "shield/0/funding";
    let f = fixture(false);
    let a = f.credit_coinjoin(1, COIN);
    f.stuck_drain(STEP, 70, &[a]);
    f.refresh();
    let s = &f.session;
    s.coinjoin.set_mixing_for_test(f.wallet, true);
    let mixing = f.engine.block_on(s.stuck_funding_draft(f.wallet, STEP));
    assert!(
        matches!(
            mixing,
            Err(EngineError::CoinJoin(CoinJoinFailure::MixingActive))
        ),
        "{:?}",
        mixing.map(drop)
    );
    s.coinjoin.set_mixing_for_test(f.wallet, false);

    let claim = s.coinjoin.claim_sweep(f.wallet).unwrap();
    let grant = f.grant(GrantPurpose::Spend { max_duffs: 100_000 }, Credential::None);
    let moving = (f.engine).block_on(s.resolve_stuck_funding(f.wallet, STEP.into(), grant.clone()));
    assert!(
        matches!(
            moving,
            Err(EngineError::CoinJoin(CoinJoinFailure::MoveRunning))
        ),
        "{moving:?}"
    );
    drop(claim);
    assert!(s.spends.snapshot(&f.wallet).is_empty(), "nothing reserved");
    (s.vault())
        .grant_purpose(&grant, dw_vault::GrantKind::Spend, Some(&f.wallet.0))
        .unwrap();
    assert_eq!(
        s.leases.funding_status(f.wallet, STEP),
        Some(DispatchState::MaybeSent)
    );
}

/// The chain settles a shield an earlier process left possibly sent, never a
/// registration: its row names the lock and its user starts past it.
#[test]
fn the_chain_settles_no_registration() {
    for (step, candidates) in [("shield/0/funding", 1), ("registration/1/funding", 0)] {
        let mut f = fixture(false);
        match candidates {
            1 => {
                let coin = f.credit_coinjoin(1, COIN);
                f.stuck_drain(step, 70, &[coin]);
            }
            _ => {
                let coin = f.credit(1, COIN);
                f.stuck_signing(step, 70, &[coin]);
            }
        }
        assert!(f.session.leases.unsent_steps(f.wallet).is_empty(), "{step}");
        f.reopen();
        f.refresh();
        let status = f.session.leases.funding_status(f.wallet, step);
        assert_eq!(status, Some(DispatchState::MaybeSent), "{step}");
        let found = f.session.leases.unsent_steps(f.wallet);
        assert_eq!(found.len(), candidates, "{step}");
    }
}

/// E0-04 §6.5 (C9), commit 7, on a real session: Repair's "Resolve stuck
/// funding" spends the coin of the step's lock, though a tracked `Built` lock
/// holds it, and no other, to a fresh address of the wallet. Its txid is in the journal before the library sees the transaction, and the
/// step stays `MaybeSent` (no ChainLock yet). The exemption is the
/// repair's alone: plain coin control still refuses the lock's input. A coin
/// of no lock that the user locked doesn't stop it, and a step that is not
/// stuck is refused before anything is signed.
#[test]
fn repair_self_spends_the_locks_coin_recorded_before_its_broadcast() {
    use platform_wallet::{AssetLockFundingType, AssetLockStatus};
    const STEP: &str = "registration/1/funding";
    let f = fixture(false);
    let a = f.credit(1, COIN);
    let b = f.credit(2, COIN / 2);
    assert_eq!(f.registration_draft(0), 1);
    let s = &f.session;
    let dashpay = s.dashpay(f.wallet);
    let status = || {
        f.engine
            .block_on(dashpay.dispatch_status(STEP.into()))
            .unwrap()
    };
    let repair_draft = || f.engine.block_on(s.stuck_funding_draft(f.wallet, STEP));
    assert!(
        matches!(
            repair_draft(),
            Err(EngineError::StuckFunding(StuckFundingRefusal::NotStuck(
                None
            )))
        ),
        "never started: nothing is stuck"
    );

    // A funding call that released a signature and failed: MaybeSent.
    let l = f
        .lease(FlowKind::Registration, &[f.platform_op(10_000_000, 0)])
        .unwrap();
    let key = FundingKey {
        funding_type: AssetLockFundingType::IdentityRegistration,
        identity_index: 0,
        account: 0,
    };
    let permit = f
        .engine
        .block_on(s.funding_call_permit(
            &l,
            "create_funded_asset_lock_proof",
            1_000_000,
            STEP.into(),
            key,
            f.fence(),
        ))
        .unwrap();
    assert!(
        matches!(
            repair_draft(),
            Err(EngineError::StuckFunding(StuckFundingRefusal::CallRunning))
        ),
        "a call runs under the marker"
    );
    // The call signs its lock, which spends `a` (§2a.6), and fails.
    permit.note_signed([51; 32]);
    s.leases.record_signed_locks(
        f.wallet,
        &[StoredLock {
            txid: Txid::from_byte_array([51; 32]),
            inputs: vec![a],
            sighashes: Some(vec![[51; 32]]),
            built: true,
        }],
    );
    assert_eq!(permit.finish(false), FlowOutcome::MaybeSent);
    assert_eq!(status(), Some(DispatchState::MaybeSent));
    // Another funding's lock, Built and never sent, holds its own coin.
    let other = f.credit(3, COIN / 4);
    f.track_lock(50, 3, &[other], AssetLockStatus::Built);
    // The step's own lock, Built and withheld.
    f.track_lock(51, 0, &[a], AssetLockStatus::Built);
    let (leases, w) = (Arc::clone(&s.leases), f.wallet);
    let refreshed = s.on_runtime(async move { Ok(leases.refresh_funding(w).await) });
    assert!(f.engine.block_on(refreshed).unwrap());
    assert_eq!(status(), Some(DispatchState::WillBeSent));
    let plain = f.draft(1_000_000);
    plain.set_source(CoinSource::Outpoints(vec![a])).unwrap();
    assert_eq!(
        send_failure(f.engine.block_on(plain.estimate())),
        SendFailure::OutpointUnavailable(a)
    );

    // The repair takes none of it.
    f.engine
        .block_on(s.lock_outpoints(f.wallet, vec![b]))
        .unwrap();
    let draft = repair_draft().unwrap();
    f.engine.block_on(draft.estimate()).unwrap();
    f.engine
        .block_on(s.unlock_outpoints(f.wallet, vec![b]))
        .unwrap();

    let draft = repair_draft().unwrap();
    let seam = Arc::new(SelfSpendSeam {
        session: Arc::clone(s),
        wallet: f.wallet,
        step: STEP,
        seen: Default::default(),
    });
    *draft.broadcaster.lock().unwrap() = Some(seam.clone());
    let grant = f.grant(GrantPurpose::Spend { max_duffs: 100_000 }, Credential::None);
    let out = f
        .engine
        .block_on(s.send_self_spend(&draft, STEP, grant))
        .unwrap();
    let txid: Txid = out.txid.parse().unwrap();
    let (tx, spends) = seam.seen.lock().unwrap().take().expect("broadcast");
    assert_eq!(tx.txid(), txid);
    assert_eq!(
        spends,
        vec![ArtifactId::from_txid(&txid).0],
        "recorded before the library saw it"
    );
    let inputs: Vec<OutPoint> = tx.input.iter().map(|i| i.previous_output).collect();
    assert_eq!(inputs, [a], "the lock's input alone");
    assert_eq!(tx.output.len(), 1, "one output, no change");
    assert_eq!(COIN - tx.output[0].value, 19_200, "100 duffs a byte");
    let own = f.engine.block_on(s.on_runtime({
        let (s, w, script) = (Arc::clone(s), f.wallet, tx.output[0].script_pubkey.clone());
        async move {
            let wallet = s.wallet(&w).await?;
            let state = wallet.state().await;
            let address =
                dashcore::Address::from_script(&script, dashcore::Network::Regtest).unwrap();
            Ok(crate::coins::wallet_owns(&state.core_wallet, &address))
        }
    }));
    assert!(own.unwrap(), "to the wallet itself");

    // Not ChainLocked: still WillBeSent, the self-spend standing.
    assert_eq!(status(), Some(DispatchState::WillBeSent));
    let spends = s.leases.call_step(f.wallet, STEP).self_spends;
    assert_eq!(spends.len(), 1);
    assert_eq!(spends[0].txid, ArtifactId::from_txid(&txid).0);
    assert_eq!(
        spends[0].conflicts,
        Some(vec![(Txid::from_byte_array([51; 32]), a)]),
        "recorded with the input it takes of the signed lock"
    );
    assert!(
        tx.input.iter().any(|i| i.previous_output == a),
        "an input of the broadcast transaction"
    );
    // The wallet sees it ChainLocked: the step reads NotSent, once.
    f.record_tx(
        tx,
        key_wallet::transaction_checking::TransactionContext::InChainLockedBlock(
            key_wallet::transaction_checking::BlockInfo::new(
                2,
                dashcore::BlockHash::all_zeros(),
                0,
            ),
        ),
        true,
    );
    let (leases, w) = (Arc::clone(&s.leases), f.wallet);
    let refreshed = s.on_runtime(async move { Ok(leases.refresh_funding(w).await) });
    assert!(f.engine.block_on(refreshed).unwrap());
    assert_eq!(status(), Some(DispatchState::NotSent));
    assert_eq!(
        f.rec.resolved(),
        vec![(STEP.to_owned(), DispatchResolution::NotSent)]
    );
}

/// Review Opus O-2 (its probe
/// `opus_probe_a_payment_can_take_a_signed_locks_inputs_and_wedge_repair`):
/// the inputs of a signed lock whose row is gone stay held from payments
/// while its step reads `MaybeSent`, so Repair's self-spend can still take
/// them; once it resolves the step, they are free.
#[test]
fn mode_b_a_signed_locks_inputs_are_held_until_repair_resolves_its_step() {
    const STEP: &str = "registration/1/funding";
    let f = fixture(false);
    let a = f.credit(1, COIN);
    let _b = f.credit(2, COIN);
    let s = &f.session;
    // The step's call signed lock 70 over `a`, and its row is gone.
    f.stuck_signing(STEP, 70, &[a]);
    let status = || s.leases.funding_status(f.wallet, STEP);
    f.refresh();
    assert_eq!(status(), Some(DispatchState::MaybeSent));
    assert_eq!(
        s.leases.unresolved_lock_inputs(f.wallet),
        std::collections::HashSet::from([a])
    );
    let plain = f.draft(1_000);
    plain.set_source(CoinSource::Outpoints(vec![a])).unwrap();
    assert_eq!(
        send_failure(f.engine.block_on(plain.estimate())),
        SendFailure::OutpointUnavailable(a),
        "no payment takes the signed lock's input"
    );

    // Repair's self-spend takes it.
    let tx = f.repair(STEP);
    assert!(tx.input.iter().any(|i| i.previous_output == a));
    assert_eq!(status(), Some(DispatchState::NotSent));
    assert!(s.leases.unresolved_lock_inputs(f.wallet).is_empty());
}

/// A way back spends one coin of the lock. The lock's other coins stay held
/// until that is ChainLocked: until then the lock may still confirm instead.
#[test]
fn a_locks_other_coins_are_free_once_its_way_back_is_chain_locked() {
    const STEP: &str = "registration/1/funding";
    let f = fixture(false);
    let (a, b) = (f.credit(1, COIN), f.credit(2, COIN + 1));
    f.stuck_signing(STEP, 70, &[a, b]);
    f.refresh();
    let held = || f.session.leases.unresolved_lock_inputs(f.wallet);
    let pay = || {
        let plain = f.draft(1_000);
        plain.set_source(CoinSource::Outpoints(vec![a])).unwrap();
        f.engine.block_on(plain.estimate())
    };
    let tx = f.send_repair(STEP);
    let spent: Vec<_> = tx.input.iter().map(|i| i.previous_output).collect();
    assert_eq!(spent, [b], "the largest, alone");

    let block = BlockInfo::new(2, dashcore::BlockHash::all_zeros(), 0);
    for context in [
        TransactionContext::Mempool,
        TransactionContext::InBlock(block),
    ] {
        f.record_tx(tx.clone(), context.clone(), true);
        f.refresh();
        assert!(held().contains(&a), "{context:?}");
        assert_eq!(
            send_failure(pay()),
            SendFailure::OutpointUnavailable(a),
            "{context:?}"
        );
    }
    f.record_tx(tx, TransactionContext::InChainLockedBlock(block), true);
    f.refresh();
    assert!(held().is_empty());
    pay().unwrap();
}

/// Repair's resolution outlives the wallet (DP1-02 PA-3, ownership r2 Sol
/// item 4): a backup taken while the step was stuck, restored after the
/// wallet's removal, brings back its app rows and a wallet with no history
/// (no ChainLocked self-spend), yet the step reads `NotSent`, its lock
/// stays dead and never comes back as signed, and no call of the step
/// starts. Backups carry app.sqlite rows only; `dispatch.sqlite` keeps the
/// marker and its tombstone across the removal (§8.6).
#[test]
fn mode_b_a_repaired_step_stays_resolved_across_removal_and_a_pre_repair_restore() {
    const STEP: &str = "registration/1/funding";
    let f = fixture(false);
    let a = f.credit(1, COIN);
    let s = &f.session;
    f.stuck_signing(STEP, 70, &[a]);
    let dead = Txid::from_byte_array([70; 32]);
    f.refresh();
    let view = || {
        let steps = s.leases.registration_funding_steps(f.wallet).unwrap();
        assert_eq!(steps.len(), 1);
        let v = steps.into_iter().next().unwrap();
        (v.draft, v.status, v.signed, v.dead, v.durable_record)
    };
    assert_eq!(
        view(),
        (1, Some(DispatchState::MaybeSent), vec![dead], vec![], true)
    );
    let dir = dw_testutil::private_tempdir();
    let backup = dir.path().join("pre-repair.dwbackup");
    let pass = || Some(Zeroizing::new(b"bk".to_vec()));
    f.engine
        .block_on(s.backup_wallet(f.wallet, backup.clone(), pass()))
        .unwrap();

    f.repair(STEP);
    let resolved = (1, Some(DispatchState::NotSent), vec![], vec![dead], true);
    assert_eq!(view(), resolved);

    let wipe = f.grant(GrantPurpose::Wipe, Credential::None);
    f.engine.block_on(s.remove_wallet(f.wallet, wipe)).unwrap();
    assert_eq!(
        f.engine.block_on(s.restore_backup(backup, pass())).unwrap(),
        vec![f.wallet]
    );
    f.refresh();
    assert_eq!(view(), resolved);
    assert!(s.leases.unresolved_lock_inputs(f.wallet).is_empty());
    let l = f
        .lease(FlowKind::Registration, &[f.platform_op(10_000_000, 0)])
        .unwrap();
    let key = FundingKey {
        funding_type: platform_wallet::AssetLockFundingType::IdentityRegistration,
        identity_index: 0,
        account: 0,
    };
    // The restore inserted the draft again as a new app.sqlite row (a new
    // id): the facade finds no draft 1, and the lease's gate refuses the
    // step itself.
    match f.engine.block_on(s.funding_call_permit(
        &l,
        "create_funded_asset_lock_proof",
        1_000_000,
        STEP.into(),
        key,
        f.fence(),
    )) {
        Err(PlatformError::InvalidArgument { detail }) => {
            assert!(detail.contains("has no funding key"), "{detail}")
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        f.engine
            .block_on(l.call_permit_step(
                "funding",
                super::tests::quote(10, 0),
                CallStep::Funding {
                    step: STEP.into(),
                    key,
                },
            ))
            .unwrap_err(),
        LeaseError::FundingBlocked(super::mode_b::FundingBlock::StepCancelled)
    );
    assert_eq!(view(), resolved, "the refusal resurrects nothing");
}

/// E0-04 §6.5 (C9), review of commit 7: the self-spend beats a lost lock
/// only if no other spend of the wallet's coins is pending and it spends
/// an input of every tracked row of the step. Repair refuses otherwise.
#[test]
fn repair_refuses_a_self_spend_that_could_miss_the_lock() {
    use platform_wallet::AssetLockStatus;
    const STEP: &str = "registration/1/funding";
    let f = fixture(false);
    let a = f.credit(1, COIN);
    let s = &f.session;
    let repair = || f.engine.block_on(s.stuck_funding_draft(f.wallet, STEP));
    let refused = |r: StuckFundingRefusal| match repair() {
        Err(EngineError::StuckFunding(got)) => assert_eq!(got, r),
        Err(e) => panic!("{e:?}"),
        Ok(_) => panic!("not refused: {r:?}"),
    };
    // The step's call signed lock 60 (§2a.6), whose row the wallet lost:
    // the self-spend takes `a`, one of its inputs, so it conflicts.
    let gone = OutPoint::new(Txid::from_byte_array([0x77; 32]), 0);
    f.stuck_signing(STEP, 60, &[gone, a]);

    // A spend of the wallet's coins short of its ChainLock (here in the
    // mempool) may be what the lost lock conflicts with.
    let pending = dashcore::Transaction {
        version: 2,
        lock_time: 7,
        input: vec![dashcore::TxIn {
            previous_output: OutPoint::new(Txid::from_byte_array([9; 32]), 0),
            ..Default::default()
        }],
        output: Vec::new(),
        special_transaction_payload: None,
    };
    let pending_id = pending.txid();
    f.record_tx(pending.clone(), TransactionContext::Mempool, true);
    refused(StuckFundingRefusal::SpendUnsettled(pending_id));
    // In a block, not yet ChainLocked: still.
    let block = BlockInfo::new(2, dashcore::BlockHash::all_zeros(), 0);
    f.record_tx(pending.clone(), TransactionContext::InBlock(block), true);
    refused(StuckFundingRefusal::SpendUnsettled(pending_id));
    // An incoming payment spends none of the wallet's coins.
    let incoming = dashcore::Transaction {
        lock_time: 8,
        ..pending.clone()
    };
    f.record_tx(incoming, TransactionContext::Mempool, false);
    f.record_tx(pending, TransactionContext::InChainLockedBlock(block), true);
    assert!(repair().is_ok());
    // A tracked row of the step whose every input the wallet saw spent:
    // the self-spend would not conflict with it.
    let lock = f.track_lock(61, 0, &[gone], AssetLockStatus::Broadcast);
    refused(StuckFundingRefusal::LockInputsSpent(lock));
}

/// E0-04 §2a.6 (review P2b r2 R2-01) on a real session: a tracked lock of
/// the step's key that no call of the step signed, `Built` and so
/// trusted, is no known lock of the step: Repair refuses. One the call
/// signed whose every input is spent, its row lost (the lock may have
/// confirmed), is refused too: the self-spend would not conflict with it.
#[test]
fn repair_needs_a_lock_the_steps_call_signed() {
    use platform_wallet::AssetLockStatus;
    const STEP: &str = "registration/1/funding";
    let f = fixture(false);
    let a = f.credit(1, COIN);
    let s = &f.session;
    let repair = || f.engine.block_on(s.stuck_funding_draft(f.wallet, STEP));
    let refused = |r: StuckFundingRefusal| match repair() {
        Err(EngineError::StuckFunding(got)) => assert_eq!(got, r),
        Err(e) => panic!("{e:?}"),
        Ok(_) => panic!("not refused: {r:?}"),
    };
    let gone = OutPoint::new(Txid::from_byte_array([0x77; 32]), 0);
    f.stuck_signing(STEP, 70, &[gone]);
    f.track_lock(71, 0, &[a], AssetLockStatus::Built);
    // The step's own lock spends only a coin that is gone.
    refused(StuckFundingRefusal::LockInputsSpent(Txid::from_byte_array(
        [70; 32],
    )));
}

/// [`repair_needs_a_lock_the_steps_call_signed`], with no lock signed.
#[test]
fn repair_refuses_a_trusted_row_no_call_of_the_step_signed() {
    use platform_wallet::AssetLockStatus;
    const STEP: &str = "registration/1/funding";
    let f = fixture(false);
    let a = f.credit(1, COIN);
    let s = &f.session;
    f.stuck(STEP);
    f.track_lock(71, 0, &[a], AssetLockStatus::Built);
    let (leases, w) = (Arc::clone(&s.leases), f.wallet);
    let refreshed = s.on_runtime(async move { Ok(leases.refresh_funding(w).await) });
    assert!(f.engine.block_on(refreshed).unwrap());
    match f.engine.block_on(s.stuck_funding_draft(f.wallet, STEP)) {
        Err(EngineError::StuckFunding(r)) => assert_eq!(r, StuckFundingRefusal::NoKnownLock),
        other => panic!("{other:?}"),
    }
}

/// Repair leaves a mixed denomination of a restored wallet's send account
/// out of its self-spend: it never joins mixed coins to unmixed ones.
#[test]
fn repair_leaves_a_counted_denomination_out_of_the_self_spend() {
    const STEP: &str = "registration/1/funding";
    let f = fixture(false);
    let a = f.credit(1, COIN);
    f.credit(2, COIN / 2);
    let denomination = f.credit(3, dw_coinjoin::denoms::DENOMINATIONS[2]);
    f.stuck_signing(STEP, 51, &[a]);
    f.track_lock(51, 0, &[a], platform_wallet::AssetLockStatus::Built);

    let tx = f.repair(STEP);

    let inputs: std::collections::HashSet<OutPoint> =
        tx.input.iter().map(|i| i.previous_output).collect();
    assert_eq!(inputs, std::collections::HashSet::from([a]));
    assert!(!inputs.contains(&denomination));
}

/// A stuck lock that spent only a denomination is repaired with that
/// denomination alone: it conflicts with the lock, and no unmixed coin is
/// joined to it.
#[test]
fn repair_of_a_lock_of_a_denomination_spends_that_denomination_alone() {
    const STEP: &str = "registration/1/funding";
    let f = fixture(false);
    f.credit(1, COIN);
    let denomination = f.credit(3, dw_coinjoin::denoms::DENOMINATIONS[2]);
    f.stuck_signing(STEP, 51, &[denomination]);
    f.track_lock(
        51,
        0,
        &[denomination],
        platform_wallet::AssetLockStatus::Built,
    );

    let tx = f.repair(STEP);

    let inputs: std::collections::HashSet<OutPoint> =
        tx.input.iter().map(|i| i.previous_output).collect();
    assert_eq!(inputs, std::collections::HashSet::from([denomination]));
}

/// A denomination another step's tracked lock spends is that lock's input,
/// not this step's: the repair leaves it out.
#[test]
fn repair_leaves_out_a_denomination_another_steps_lock_spends() {
    const STEP: &str = "registration/1/funding";
    let f = fixture(false);
    let a = f.credit(1, COIN);
    let other = f.credit(3, dw_coinjoin::denoms::DENOMINATIONS[2]);
    f.stuck_signing(STEP, 51, &[a]);
    f.track_lock(51, 0, &[a], platform_wallet::AssetLockStatus::Built);
    f.track_lock(52, 5, &[other], platform_wallet::AssetLockStatus::Built);

    let tx = f.repair(STEP);

    let inputs: std::collections::HashSet<OutPoint> =
        tx.input.iter().map(|i| i.previous_output).collect();
    assert_eq!(inputs, std::collections::HashSet::from([a]));
}

/// An ordinary coin another step's tracked lock spends stays out of the
/// repair, and is not exempt from that lock: the self-spend takes the step's
/// own locked coin.
#[test]
fn repair_leaves_out_an_ordinary_coin_another_steps_lock_spends() {
    const STEP: &str = "registration/1/funding";
    let f = fixture(false);
    let a = f.credit(1, COIN);
    f.credit(2, COIN / 4);
    let other = f.credit(3, COIN / 2);
    f.stuck_signing(STEP, 51, &[a]);
    f.track_lock(51, 0, &[a], platform_wallet::AssetLockStatus::Built);
    f.track_lock(52, 5, &[other], platform_wallet::AssetLockStatus::Built);

    let tx = f.repair(STEP);

    let inputs: std::collections::HashSet<OutPoint> =
        tx.input.iter().map(|i| i.previous_output).collect();
    assert_eq!(inputs, std::collections::HashSet::from([a]));
}

/// E0-04 §6.5 (C9): a self-spend the journal fails to record is released
/// unsent: never broadcast, its inputs free, no row.
#[test]
fn an_unrecorded_self_spend_is_released_unsent() {
    const STEP: &str = "registration/1/funding";
    let f = fixture(false);
    let a = f.credit(1, COIN);
    f.credit(2, COIN / 2);
    let s = &f.session;
    // The step's lock, Built and withheld: a known lock to conflict with.
    // It holds `a`.
    f.stuck_signing(STEP, 51, &[a]);
    f.track_lock(51, 0, &[a], platform_wallet::AssetLockStatus::Built);
    let draft = f
        .engine
        .block_on(s.stuck_funding_draft(f.wallet, STEP))
        .unwrap();
    let seam = Arc::new(SelfSpendSeam {
        session: Arc::clone(s),
        wallet: f.wallet,
        step: STEP,
        seen: Default::default(),
    });
    *draft.broadcaster.lock().unwrap() = Some(seam.clone());
    let real = s.leases.journal.get();
    let failing = Arc::new(super::tests::FakeJournal::default());
    failing
        .fail_self_spend
        .store(true, std::sync::atomic::Ordering::SeqCst);
    s.leases.journal.set(Some(failing));
    let grant = f.grant(GrantPurpose::Spend { max_duffs: 100_000 }, Credential::None);
    let out = f.engine.block_on(s.send_self_spend(&draft, STEP, grant));
    s.leases.journal.set(real);
    assert!(
        matches!(
            out,
            Err(EngineError::StuckFunding(
                StuckFundingRefusal::JournalUnavailable
            ))
        ),
        "{out:?}"
    );
    assert!(seam.seen.lock().unwrap().is_none(), "never broadcast");
    assert_eq!(f.reserved(), 1, "its inputs released: the lock's `a` only");
    assert!(s.leases.call_step(f.wallet, STEP).self_spends.is_empty());
    // The repair runs again once the journal records.
    let grant = f.grant(GrantPurpose::Spend { max_duffs: 100_000 }, Credential::None);
    f.engine
        .block_on(s.send_self_spend(&draft, STEP, grant))
        .unwrap();
    assert!(seam.seen.lock().unwrap().is_some());
}

/// A changeset of one tracked asset-lock row stored with `status` under
/// `(IdentityRegistration, identity_index, 0)`: `Built` as the library
/// stores it after signing and before broadcasting.
fn lock_changeset(
    seed: u8,
    identity_index: u32,
    status: platform_wallet::AssetLockStatus,
) -> platform_wallet::changeset::PlatformWalletChangeSet {
    let tx = dashcore::Transaction {
        version: 3,
        lock_time: 0,
        input: Vec::new(),
        output: Vec::new(),
        special_transaction_payload: None,
    };
    lock_changeset_of(
        Txid::from_byte_array([seed; 32]),
        tx,
        identity_index,
        status,
    )
}

/// An asset lock spending `input` (a P2PKH coin of `key`) to `value`
/// duffs, its scriptSig signed by `sign` over its `SIGHASH_ALL` sighash, as
/// key-wallet's builder assembles it.
fn signed_lock_tx(
    input: OutPoint,
    value: u64,
    key: &secp256k1::PublicKey,
    sign: impl FnOnce([u8; 32]) -> secp256k1::ecdsa::Signature,
) -> dashcore::Transaction {
    use dashcore::blockdata::script::{Builder, PushBytesBuf};
    let mut tx = dashcore::Transaction {
        version: 3,
        lock_time: 0,
        input: vec![dashcore::TxIn {
            previous_output: input,
            ..Default::default()
        }],
        output: vec![TxOut {
            value,
            script_pubkey: dashcore::ScriptBuf::new_op_return(&[]),
        }],
        special_transaction_payload: None,
    };
    let script = dashcore::ScriptBuf::new_p2pkh(&dashcore::PublicKey::new(*key).pubkey_hash());
    let sighash = dashcore::sighash::SighashCache::new(&tx)
        .legacy_signature_hash(0, &script, 1)
        .unwrap()
        .to_byte_array();
    let mut der = sign(sighash).serialize_der().to_vec();
    der.push(0x01);
    tx.input[0].script_sig = Builder::new()
        .push_slice(PushBytesBuf::try_from(der).unwrap())
        .push_slice(key.serialize())
        .into_script();
    tx
}

/// [`lock_changeset`] of transaction `tx`, under `txid`.
fn lock_changeset_of(
    txid: Txid,
    tx: dashcore::Transaction,
    identity_index: u32,
    status: platform_wallet::AssetLockStatus,
) -> platform_wallet::changeset::PlatformWalletChangeSet {
    use platform_wallet::changeset::{AssetLockChangeSet, AssetLockEntry};
    let out_point = OutPoint::new(txid, 0);
    let mut locks = AssetLockChangeSet::default();
    locks.asset_locks.insert(
        out_point,
        AssetLockEntry {
            operation_id: None,
            shielded_recipient: None,
            identity_recipient: None,
            minimum_recipient_credits: None,
            platform_address_recipients: None,
            out_point,
            transaction: tx,
            account_index: 0,
            funding_type: platform_wallet::AssetLockFundingType::IdentityRegistration,
            identity_index,
            amount_duffs: COIN,
            status,
            proof: None,
        },
    );
    platform_wallet::changeset::PlatformWalletChangeSet {
        asset_locks: Some(locks),
        ..Default::default()
    }
}

/// E0-04 §2a.6's coin fence in a funding call (DP1-02 Sol r2 R2-04): the
/// fence the policy check read the coins under moves into the permit. A
/// concurrent "Lock unspent" waits until the changeset tap stores the
/// call's own lock after its first signature (not a row of another key,
/// nor one before the call signed), of any status (the persister may fold
/// `Built` into `Broadcast`), or until the call ends. Nothing the library
/// runs inside the call waits for the fence: the tap, Mode B's refresh,
/// the fee bound and `dispatch_status` all finish while the permit holds
/// it. (A row that preceded the marker: `mode_b_tests`; under a draft's
/// own key it would block the gate.) The store records the lock the
/// call's funding signer signed as the step's own, on disk before the
/// persister takes it, and no other lock of its key (review P2b r2 R2-01).
#[test]
fn mode_b_a_funding_permit_holds_the_coin_fence_until_its_lock_is_built() {
    use std::str::FromStr;

    use key_wallet::Signer as _;
    use platform_wallet::changeset::PlatformWalletPersistence as _;
    use platform_wallet::{AssetLockFundingType as T, AssetLockStatus as A};
    let f = fixture(false);
    let a = f.credit(1, COIN);
    let b = f.credit(2, COIN);
    let s = &f.session;
    let draft = f.registration_draft(0);
    let step = format!("registration/{draft}/funding");
    let key = FundingKey {
        funding_type: T::IdentityRegistration,
        identity_index: 0,
        account: 0,
    };
    let l = f
        .lease(FlowKind::Registration, &[f.platform_op(10_000_000, 0)])
        .unwrap();
    // The policy check, under the fence the permit then holds.
    let fence = f.fence();
    let coins = f.engine.block_on(s.fenced_coins(&fence)).unwrap();
    assert_eq!(coins.held_funding_coins().count(), 0);
    let permit = f
        .engine
        .block_on(s.funding_call_permit(
            &l,
            "create_funded_asset_lock_proof",
            1_000_000,
            step.clone(),
            key,
            fence,
        ))
        .unwrap();
    assert!(s.leases.call_holds_fence(f.wallet));
    let lock = |o: OutPoint| {
        let s = Arc::clone(s);
        let w = f.wallet;
        s.rt.clone()
            .spawn(async move { s.lock_outpoints(w, vec![o]).await })
    };
    let lock_a = lock(a);
    // What the library may run inside its call does not wait for it.
    let dashpay = s.dashpay(f.wallet);
    f.engine.block_on(async {
        tokio::time::timeout(Duration::from_secs(5), async {
            assert!(s.leases.refresh_funding(f.wallet).await);
            s.leases.request_refresh(f.wallet);
            dashpay.dispatch_status(step.clone()).await.unwrap();
        })
        .await
        .expect("nothing the call runs waits for its coin fence")
    });
    let store = Arc::clone(&s.live().unwrap().store);
    let stored = |cs| {
        let store = Arc::clone(&store);
        let w = f.wallet.0;
        f.engine.block_on(async move {
            tokio::time::timeout(
                Duration::from_secs(5),
                tokio::task::spawn_blocking(move || store.store(w, cs).unwrap()),
            )
            .await
        })
    };
    // A row of another key, and the call's key before it signed: not its
    // lock.
    stored(lock_changeset(62, 1, A::Built))
        .expect("the tap does not wait")
        .unwrap();
    stored(lock_changeset(61, 0, A::Built))
        .expect("the tap does not wait")
        .unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert!(!lock_a.is_finished(), "the lock waits for the call's fence");
    assert!(s.leases.call_holds_fence(f.wallet));
    // The call's own lock, signed by its funding signer (the vault), its
    // `Built` folded into `Broadcast`: released, the call still runs. The
    // store recorded it as the step's signed lock (§2a.6) before the
    // persister took it, durably.
    let signer = permit.funding_signer().unwrap();
    let path = key_wallet::DerivationPath::from_str("m/44'/1'/0'/0/0").unwrap();
    let public = f.engine.block_on(signer.public_key(&path)).unwrap();
    // Signed as the library signs it: key-wallet's `TransactionSigner`
    // over a type-8 lock, the coin's own script as its script code.
    let own = {
        use dashcore::blockdata::transaction::special_transaction::TransactionPayload;
        use dashcore::blockdata::transaction::special_transaction::asset_lock::AssetLockPayload;
        use key_wallet::wallet::managed_wallet_info::transaction_builder::TransactionSigner;
        let key = dashcore::PublicKey::new(public);
        let address = dashcore::Address::p2pkh(&key, dashcore::Network::Testnet);
        let tx = dashcore::Transaction {
            version: 3,
            lock_time: 0,
            input: vec![dashcore::TxIn {
                previous_output: a,
                ..Default::default()
            }],
            output: vec![TxOut {
                value: COIN - 1_000,
                script_pubkey: dashcore::ScriptBuf::new_op_return(&[]),
            }],
            special_transaction_payload: Some(TransactionPayload::AssetLockPayloadType(
                AssetLockPayload {
                    version: 1,
                    credit_outputs: vec![TxOut {
                        value: COIN - 1_000,
                        script_pubkey: dashcore::ScriptBuf::new_p2pkh(&key.pubkey_hash()),
                    }],
                },
            )),
        };
        let coin = Utxo::new(
            a,
            TxOut {
                value: COIN,
                script_pubkey: address.script_pubkey(),
            },
            address,
            1,
            false,
        );
        f.engine
            .block_on(signer.sign_tx(tx, vec![coin], |_| Some(path.clone())))
            .unwrap()
    };
    let own_id = own.txid();
    let on_disk = || -> Vec<(Vec<u8>, Vec<u8>)> {
        let db = rusqlite::Connection::open(
            f.session
                .data_dir()
                .join(dw_appdb::dispatch::DISPATCH_DB_FILE),
        )
        .unwrap();
        let mut q = db
            .prepare("SELECT txid, inputs FROM signed_lock WHERE step_id = ?1")
            .unwrap();
        q.query_map([&step], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    let mut input = a.txid.to_byte_array().to_vec();
    input.extend_from_slice(&a.vout.to_le_bytes());
    let row = vec![(own_id.to_byte_array().to_vec(), input)];
    // The persister refuses the lock's store (its database is locked by
    // another writer), which the library logs before it broadcasts the lock
    // all the same: the signed lock is durable, written before the
    // persister was asked, and is then the lock's only record.
    {
        let db =
            rusqlite::Connection::open(f.session.data_dir().join(crate::session::WALLET_DB_FILE))
                .unwrap();
        db.execute_batch("BEGIN EXCLUSIVE").unwrap();
        let store = Arc::clone(&store);
        let (w, cs) = (
            f.wallet.0,
            lock_changeset_of(own_id, own.clone(), 0, A::Built),
        );
        let refused = f
            .engine
            .block_on(async move {
                tokio::time::timeout(
                    Duration::from_secs(60),
                    tokio::task::spawn_blocking(move || store.store(w, cs)),
                )
                .await
            })
            .expect("the persister's busy timeout ends the store")
            .unwrap();
        assert!(refused.is_err(), "the persister refused the store");
        db.execute_batch("ROLLBACK").unwrap();
    }
    assert_eq!(on_disk(), row, "durable though the persister refused");
    assert!(!lock_a.is_finished(), "a refused store releases no fence");
    stored(lock_changeset_of(own_id, own.clone(), 0, A::Broadcast))
        .expect("the tap does not wait")
        .unwrap();
    f.engine.block_on(lock_a).unwrap().unwrap();
    assert!(!s.leases.call_holds_fence(f.wallet));
    assert!(l.view().unwrap().call_running);
    let signed = |w: WalletId, step: &str| {
        s.leases.with_j(|i, _| {
            (i.fence.signed_locks(&w, step).iter())
                .map(|l| (l.txid, l.inputs.clone()))
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(signed(f.wallet, &step), vec![(own_id, vec![a])]);
    assert_eq!(on_disk(), row, "written once");
    // A lock of the call's key that the call did not sign is not the
    // step's: another signer's, or the call's signature copied onto other
    // outputs (it no longer verifies; read not `Built`, which would stop
    // the process: §2a.7).
    let other_key = secp256k1::SecretKey::from_secret_bytes([7; 32]).unwrap();
    let other = secp256k1::PublicKey::from_secret_key(&other_key);
    let foreign = signed_lock_tx(b, COIN, &other, |sighash| {
        secp256k1::ecdsa::sign(secp256k1::Message::from_digest(sighash), &other_key)
    });
    let mut copied = own.clone();
    copied.output[0].value = COIN / 2;
    for (tx, status) in [(foreign, A::Built), (copied, A::Broadcast)] {
        stored(lock_changeset_of(tx.txid(), tx, 0, status))
            .expect("the tap does not wait")
            .unwrap();
    }
    assert_eq!(signed(f.wallet, &step).len(), 1);
    assert_eq!(permit.finish(false), FlowOutcome::MaybeSent);
    // A call that never tracks a lock: released at its end.
    let draft = f.registration_draft(1);
    let l = f
        .lease(FlowKind::Registration, &[f.platform_op(10_000_000, 0)])
        .unwrap();
    let permit = f
        .engine
        .block_on(s.funding_call_permit(
            &l,
            "create_funded_asset_lock_proof",
            1_000_000,
            format!("registration/{draft}/funding"),
            FundingKey {
                identity_index: 1,
                ..key
            },
            f.fence(),
        ))
        .unwrap();
    let lock_b = lock(b);
    std::thread::sleep(Duration::from_millis(300));
    assert!(!lock_b.is_finished(), "the lock waits for the call's fence");
    drop(permit);
    f.engine.block_on(lock_b).unwrap().unwrap();
    assert!(!s.leases.call_holds_fence(f.wallet));

    // A refused permit releases the fence with its refusal.
    let refused = f.engine.block_on(s.funding_call_permit(
        &l,
        "create_funded_asset_lock_proof",
        1_000_000,
        "withdrawal/1/submit".into(),
        key,
        f.fence(),
    ));
    assert!(matches!(
        refused,
        Err(PlatformError::InvalidArgument { .. })
    ));
    f.engine
        .block_on(s.unlock_outpoints(f.wallet, vec![a, b]))
        .unwrap();

    // The call signed that index-0 lock: once the wallet holds it
    // ChainLocked, the step's `Sent` row is journaled though the row's
    // index is untrusted (review P2b r1 F1, r2 R2-01).
    f.track_lock_tx(own_id, own, 0, A::ChainLocked);
    let (leases, w) = (Arc::clone(&s.leases), f.wallet);
    let refreshed = s.on_runtime(async move { Ok(leases.refresh_funding(w).await) });
    assert!(f.engine.block_on(refreshed).unwrap());
    let id = ArtifactId::of_step(&f.wallet, &step);
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while s
        .leases
        .with_j(|i, _| i.fence.evidence_mark(&f.wallet, &id))
        != Some(super::fence::Mark::Durable)
    {
        assert!(
            std::time::Instant::now() < deadline,
            "the step's Sent row was never written"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

// --- Review P2b r6: the release boundary, one lock per call, the PSBT hold --

impl Fixture {
    /// Credits a confirmed coin of `value` to a fresh receive address, as
    /// the output 0 of a transaction it returns (whose sighashes a test can
    /// sign against).
    fn credit_with_prev(&self, seed: u8, value: u64) -> dashcore::Transaction {
        let session = Arc::clone(&self.session);
        let id = self.wallet;
        let inner = Arc::clone(&session);
        self.engine.block_on(async move {
            session
                .on_runtime(async move {
                    let wallet = inner.wallet(&id).await?;
                    let address = wallet.core().next_receive_address_for_account(0).await?;
                    let prev = dashcore::Transaction {
                        version: 2,
                        lock_time: 0,
                        input: vec![dashcore::TxIn {
                            previous_output: OutPoint::new(Txid::from_byte_array([seed; 32]), 0),
                            ..Default::default()
                        }],
                        output: vec![TxOut {
                            value,
                            script_pubkey: address.script_pubkey(),
                        }],
                        special_transaction_payload: None,
                    };
                    let outpoint = OutPoint::new(prev.txid(), 0);
                    let mut utxo = Utxo::new(outpoint, prev.output[0].clone(), address, 1, false);
                    utxo.is_confirmed = true;
                    (wallet
                        .state_mut()
                        .await
                        .core_wallet
                        .accounts
                        .standard_bip44_accounts)
                        .get_mut(&key_wallet::ChildIndex::ZERO)
                        .expect("BIP44 account 0")
                        .utxos
                        .insert(outpoint, utxo);
                    Ok(prev)
                })
                .await
                .unwrap()
        })
    }

    /// The derivation path of the key paying `prev`'s output 0.
    fn path_for_prev(&self, prev: &dashcore::Transaction) -> key_wallet::DerivationPath {
        let session = Arc::clone(&self.session);
        let id = self.wallet;
        let outpoint = OutPoint::new(prev.txid(), 0);
        self.engine
            .block_on(session.on_runtime({
                let session = session.clone();
                async move {
                    let wallet = session.wallet(&id).await?;
                    let state = wallet.state().await;
                    let accounts = &state.core_wallet.accounts;
                    let utxo = &accounts.standard_bip44_accounts[&key_wallet::ChildIndex::ZERO]
                        .utxos[&outpoint];
                    Ok((state.core_wallet.all_managed_accounts().into_iter())
                        .find_map(|a| a.get_address_info(&utxo.address))
                        .unwrap()
                        .path)
                }
            }))
            .unwrap()
    }

    /// Credits a confirmed coin of `value` to a fresh CoinJoin-account
    /// address.
    pub(crate) fn credit_coinjoin(&self, seed: u8, value: u64) -> OutPoint {
        self.credit_coinjoin_with(seed, value, true)
    }

    /// Credits a coin of `value` to a fresh CoinJoin-account address,
    /// confirmed or not (an unconfirmed one is neither mined nor
    /// InstantSend-locked: not final).
    pub(crate) fn credit_coinjoin_with(&self, seed: u8, value: u64, confirmed: bool) -> OutPoint {
        let session = Arc::clone(&self.session);
        let id = self.wallet;
        self.engine
            .block_on(session.on_runtime({
                let session = session.clone();
                async move {
                    let address = session.reserve_coinjoin_addresses(id, 1, false).await?;
                    let address = address.into_iter().next().unwrap();
                    let outpoint = OutPoint::new(Txid::from_byte_array([seed; 32]), 0);
                    let txout = TxOut {
                        value,
                        script_pubkey: address.script_pubkey(),
                    };
                    let mut utxo = Utxo::new(outpoint, txout, address, 1, false);
                    utxo.is_confirmed = confirmed;
                    let wallet = session.wallet(&id).await?;
                    (wallet
                        .state_mut()
                        .await
                        .core_wallet
                        .accounts
                        .coinjoin_accounts)
                        .get_mut(&key_wallet::ChildIndex::ZERO)
                        .expect("CoinJoin account 0")
                        .utxos
                        .insert(outpoint, utxo);
                    Ok(outpoint)
                }
            }))
            .unwrap()
    }

    /// A funding permit of registration `step` (identity 0).
    fn funding_permit(&self, step: &str) -> CallPermit {
        let l = self
            .lease(FlowKind::Registration, &[self.platform_op(10_000_000, 0)])
            .unwrap();
        self.engine
            .block_on(self.session.funding_call_permit(
                &l,
                "create_funded_asset_lock_proof",
                100_000,
                step.into(),
                FundingKey {
                    funding_type: platform_wallet::AssetLockFundingType::IdentityRegistration,
                    identity_index: 0,
                    account: 0,
                },
                self.fence(),
            ))
            .unwrap()
    }

    /// The `funding_release` rows of `step` on disk.
    fn release_rows(&self, step: &str) -> i64 {
        let db = rusqlite::Connection::open(
            (self.session.data_dir()).join(dw_appdb::dispatch::DISPATCH_DB_FILE),
        )
        .unwrap();
        db.query_row(
            "SELECT count(*) FROM funding_release WHERE step_id = ?1",
            [step],
            |r| r.get(0),
        )
        .unwrap()
    }
}

/// A type-8 asset lock of `value` spending `prev`'s output 0, paid by key
/// `pk`, its one input signed by `sign` over its legacy `SIGHASH_ALL`
/// sighash (as key-wallet's builder signs it).
fn real_lock(
    prev: &dashcore::Transaction,
    value: u64,
    pk: dashcore::ecdsa::EcdsaPublicKey,
    sign: impl FnOnce([u8; 32]) -> dashcore::ecdsa::EcdsaSignature,
) -> dashcore::Transaction {
    use dashcore::blockdata::script::{Builder, PushBytesBuf};
    use dashcore::blockdata::transaction::special_transaction::TransactionPayload;
    use dashcore::blockdata::transaction::special_transaction::asset_lock::AssetLockPayload;
    let paid = prev.output[0].script_pubkey.clone();
    assert_eq!(
        paid,
        dashcore::ScriptBuf::new_p2pkh(&dashcore::PublicKey::new(pk).pubkey_hash())
    );
    let mut tx = dashcore::Transaction {
        version: 3,
        lock_time: 0,
        input: vec![dashcore::TxIn {
            previous_output: OutPoint::new(prev.txid(), 0),
            ..Default::default()
        }],
        output: vec![
            TxOut {
                value,
                script_pubkey: dashcore::ScriptBuf::new_op_return(&[]),
            },
            TxOut {
                value: prev.output[0].value - value - 1_000,
                script_pubkey: paid.clone(),
            },
        ],
        special_transaction_payload: Some(TransactionPayload::AssetLockPayloadType(
            AssetLockPayload {
                version: 1,
                credit_outputs: vec![TxOut {
                    value,
                    script_pubkey: paid.clone(),
                }],
            },
        )),
    };
    let digest = dashcore::sighash::SighashCache::new(&tx)
        .legacy_signature_hash(0, &paid, 1)
        .unwrap()
        .to_byte_array();
    let mut der = sign(digest).with_der(<[u8]>::to_vec);
    der.push(1);
    tx.input[0].script_sig = Builder::new()
        .push_slice(PushBytesBuf::try_from(der).unwrap())
        .push_slice(pk.to_compressed())
        .into_script();
    tx
}

/// A funding signer that, after its first signature, removes the wallet
/// from the library's manager (what a removal racing a call past its
/// permit's deadline does), so no store of the lock reaches the engine's
/// tap.
struct RemovingSigner {
    inner: crate::platform::CountingFundingSigner,
    manager: Arc<
        tokio::sync::RwLock<
            platform_wallet::key_wallet_manager::WalletManager<platform_wallet::PlatformWalletInfo>,
        >,
    >,
    wallet: [u8; 32],
    queued: std::sync::atomic::AtomicBool,
}

#[async_trait::async_trait]
impl key_wallet::Signer for RemovingSigner {
    type Error = dw_vault::SignerError;

    fn supported_methods(&self) -> &[key_wallet::SignerMethod] {
        self.inner.supported_methods()
    }

    async fn sign_ecdsa(
        &self,
        path: &key_wallet::DerivationPath,
        sighash: [u8; 32],
    ) -> Result<
        (
            dashcore::ecdsa::EcdsaSignature,
            dashcore::ecdsa::EcdsaPublicKey,
        ),
        Self::Error,
    > {
        let signed = self.inner.sign_ecdsa(path, sighash).await?;
        if !self.queued.swap(true, std::sync::atomic::Ordering::SeqCst) {
            let (manager, id) = (self.manager.clone(), self.wallet);
            let (began, queued) = tokio::sync::oneshot::channel();
            tokio::spawn(async move {
                // Queued on the manager's lock before the signer returns,
                // so the removal runs before the library's tracking.
                let write = manager.write();
                tokio::pin!(write);
                let mut began = Some(began);
                let mut guard = std::future::poll_fn(|cx| {
                    let polled = write.as_mut().poll(cx);
                    if let Some(began) = began.take() {
                        let _ = began.send(());
                    }
                    polled
                })
                .await;
                guard.remove_wallet(&id).unwrap();
            });
            queued.await.unwrap();
        }
        Ok(signed)
    }

    async fn public_key(
        &self,
        path: &key_wallet::DerivationPath,
    ) -> Result<dashcore::ecdsa::EcdsaPublicKey, Self::Error> {
        self.inner.public_key(path).await
    }
}

#[async_trait::async_trait]
impl key_wallet::ExtendedPubKeySigner for RemovingSigner {
    async fn extended_public_key(
        &self,
        path: &key_wallet::DerivationPath,
    ) -> Result<key_wallet::bip32::ExtendedPubKey, Self::Error> {
        self.inner.extended_public_key(path).await
    }
}

/// Review P2b r6 R6-01 (Sol's probe `review_r6_teardown_publication_boundary`):
/// a lock signed while its wallet left the manager. The library stores the
/// lock's row before it tracks and sends it, so the engine's tap records the
/// lock; then it finds the wallet gone, sends nothing and reports the outcome
/// unknown (`TransactionBroadcastUnconfirmed`), which the engine reads as
/// `BroadcastUnknown`, never a refusal. Before that row, the
/// boundary every lock passes is the funding signer, which recorded the
/// call's `funding_release` row before the vault signed anything. So the
/// step reads `MaybeSent`, never `NotSent`: no producer of a lock, present
/// or future, can make it read unclaimed while a signature of it may be
/// out.
#[test]
fn mode_b_a_lock_signed_for_a_wallet_that_left_leaves_its_step_maybe_sent() {
    const STEP: &str = "registration/1/funding";
    let f = fixture(false);
    f.credit(110, COIN);
    f.registration_draft(0);
    let s = &f.session;
    let permit = f.funding_permit(STEP);
    assert_eq!(f.release_rows(STEP), 0, "nothing signed yet");
    let (session, id, inner) = (s.clone(), f.wallet, permit.funding_signer().unwrap());
    let result = f
        .engine
        .block_on(session.on_runtime({
            let session = session.clone();
            async move {
                let wallet = session.wallet(&id).await?;
                let signer = RemovingSigner {
                    inner,
                    manager: wallet.wallet_manager().clone(),
                    wallet: id.0,
                    queued: Default::default(),
                };
                Ok(wallet
                    .asset_locks()
                    .create_funded_asset_lock_proof(
                        100_000,
                        0,
                        platform_wallet::AssetLockFundingType::IdentityRegistration,
                        0,
                        &signer,
                    )
                    .await)
            }
        }))
        .unwrap();
    // P10 (the fork's asset-lock build guard) is post-RC: until then the library reports it unconfirmed.
    match result {
        Err(platform_wallet::PlatformWalletError::WalletRemovedBeforeSend(_)) => {}
        Err(e @ platform_wallet::PlatformWalletError::TransactionBroadcastUnconfirmed(_)) => {
            assert!(matches!(
                PlatformError::from(e),
                PlatformError::BroadcastUnknown { .. }
            ));
        }
        other => panic!("a wallet that left is refused or reported unconfirmed: {other:?}"),
    }
    assert!(permit.signatures().released() > 0);
    assert_eq!(
        s.leases.signed_lock_txids(f.wallet, STEP).len(),
        1,
        "the lock is recorded before anything could send it"
    );
    assert_eq!(
        f.release_rows(STEP),
        1,
        "recorded before the first signature"
    );
    assert!(s.leases.call_step(f.wallet, STEP).released.is_some());
    assert_eq!(permit.finish(false), FlowOutcome::MaybeSent);
    assert_eq!(
        s.leases.funding_status(f.wallet, STEP),
        Some(DispatchState::MaybeSent)
    );
}

/// Review P2b r6 R6-01: the funding signer's release record is the gate of
/// its first signature: a record that fails (here the journal refuses the
/// row) refuses the signature, the vault asked nothing, and the call ends
/// `Cancelled`, its step `NotSent`.
#[test]
fn mode_b_a_funding_signature_waits_for_its_durable_release() {
    use key_wallet::Signer as _;
    use std::str::FromStr;

    const STEP: &str = "registration/1/funding";
    let f = fixture(false);
    f.credit(1, COIN);
    f.registration_draft(0);
    let s = &f.session;
    let db = rusqlite::Connection::open(s.data_dir().join(dw_appdb::dispatch::DISPATCH_DB_FILE))
        .unwrap();
    db.execute_batch(
        "CREATE TRIGGER no_release BEFORE INSERT ON funding_release \
         BEGIN SELECT RAISE(ABORT, 'injected'); END;",
    )
    .unwrap();
    let permit = f.funding_permit(STEP);
    let signer = permit.funding_signer().unwrap();
    let path = key_wallet::DerivationPath::from_str("m/44'/1'/0'/0/0").unwrap();
    assert!(matches!(
        f.engine.block_on(signer.sign_ecdsa(&path, [1; 32])),
        Err(dw_vault::SignerError::PathNotAllowed(_))
    ));
    assert_eq!(permit.signatures().released(), 0);
    assert!(s.leases.call_step(f.wallet, STEP).released.is_none());
    assert_eq!(f.release_rows(STEP), 0);
    assert_eq!(permit.finish(false), FlowOutcome::Cancelled);
    assert_eq!(
        s.leases.funding_status(f.wallet, STEP),
        Some(DispatchState::NotSent)
    );
}

/// Review P2b r6 R6-02 (Sol's probe
/// `review_r6_two_independent_locks_can_be_signed_before_the_first_record`):
/// two asset locks over independent coins, both signed under one permit
/// before either is stored. The funding signer sees bare sighashes, so it
/// cannot tell the second lock from the first's next input; the record
/// boundary does: the first store finds the call signed more than its lock
/// and stops the process ([`super::fence`]'s `fail_closed`, a panic in
/// tests) before the library's send, recording neither. From then on the
/// signer refuses any new sighash, and the step reads `MaybeSent` by its
/// release row.
#[test]
fn mode_b_a_second_lock_under_one_permit_stops_at_the_first_record() {
    use key_wallet::Signer as _;

    const STEP: &str = "registration/1/funding";
    let f = fixture(false);
    let a = f.credit_with_prev(100, COIN);
    let b = f.credit_with_prev(101, COIN);
    f.registration_draft(0);
    let s = &f.session;
    let permit = f.funding_permit(STEP);
    let signer = permit.funding_signer().unwrap();
    let locks: Vec<_> = [&a, &b]
        .into_iter()
        .map(|prev| {
            let path = f.path_for_prev(prev);
            let pk = f.engine.block_on(signer.public_key(&path)).unwrap();
            real_lock(prev, 100_000, pk, |h| {
                f.engine.block_on(signer.sign_ecdsa(&path, h)).unwrap().0
            })
        })
        .collect();
    assert_ne!(
        locks[0].input[0].previous_output,
        locks[1].input[0].previous_output
    );
    let stored = |tx: &dashcore::Transaction| StoredLock {
        built: true,
        ..StoredLock::of(tx)
    };
    let stopped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        s.leases.record_signed_locks(f.wallet, &[stored(&locks[0])]);
    }))
    .expect_err("the first record stops the process");
    assert_eq!(
        stopped.downcast_ref::<String>().map(String::as_str),
        Some("fail closed: a funding call signed more than one asset lock")
    );
    assert!(s.leases.signed_lock_txids(f.wallet, STEP).is_empty());
    let path = f.path_for_prev(&a);
    assert!(matches!(
        f.engine.block_on(signer.sign_ecdsa(&path, [9; 32])),
        Err(dw_vault::SignerError::PathNotAllowed(_))
    ));
    assert_eq!(permit.finish(false), FlowOutcome::MaybeSent);
    assert_eq!(
        s.leases.funding_status(f.wallet, STEP),
        Some(DispatchState::MaybeSent)
    );
}

/// Review P2b r7 (Sol's probe
/// `review_r7_empty_store_skips_one_lock_record_boundary`): two asset locks
/// signed under one permit, neither stored (the library sends a lock whose
/// tracking changeset is empty unstored), then a changeset with no lock
/// reaches the store's tap. No record covers the call's signatures: the tap
/// stops the process before the persister takes it, the signer refuses any
/// new sighash, and the step reads `MaybeSent` by its release row.
#[test]
fn mode_b_a_store_with_no_lock_stops_a_call_whose_signatures_no_record_covers() {
    use key_wallet::Signer as _;
    use platform_wallet::changeset::PlatformWalletPersistence as _;

    const STEP: &str = "registration/1/funding";
    let f = fixture(false);
    let a = f.credit_with_prev(104, COIN);
    let b = f.credit_with_prev(105, COIN);
    f.registration_draft(0);
    let s = &f.session;
    let permit = f.funding_permit(STEP);
    let signer = permit.funding_signer().unwrap();
    for prev in [&a, &b] {
        let path = f.path_for_prev(prev);
        let pk = f.engine.block_on(signer.public_key(&path)).unwrap();
        real_lock(prev, 100_000, pk, |h| {
            f.engine.block_on(signer.sign_ecdsa(&path, h)).unwrap().0
        });
    }
    // Classified (an asset-lock removal), carrying no lock transaction.
    let mut removal = platform_wallet::changeset::AssetLockChangeSet::default();
    removal
        .removed
        .insert(OutPoint::new(Txid::from_byte_array([63; 32]), 0));
    let cs = platform_wallet::changeset::PlatformWalletChangeSet {
        asset_locks: Some(removal),
        ..Default::default()
    };
    let store = Arc::clone(&s.live().unwrap().store);
    let w = f.wallet.0;
    let stopped = f
        .engine
        .block_on(async move { tokio::task::spawn_blocking(move || store.store(w, cs)).await })
        .expect_err("the store stops the process");
    assert_eq!(
        stopped
            .into_panic()
            .downcast_ref::<String>()
            .map(String::as_str),
        Some("fail closed: a funding call's signatures reached a store with no lock")
    );
    let path = f.path_for_prev(&a);
    assert!(matches!(
        f.engine.block_on(signer.sign_ecdsa(&path, [9; 32])),
        Err(dw_vault::SignerError::PathNotAllowed(_))
    ));
    assert_eq!(permit.finish(false), FlowOutcome::MaybeSent);
    assert_eq!(
        s.leases.funding_status(f.wallet, STEP),
        Some(DispatchState::MaybeSent)
    );
}

/// Review Opus O-2 residual (Sol r6's PSBT probe): a PSBT spending the
/// input of a lock a funding call signed, whose step is unresolved, is
/// neither signed nor broadcast; Repair's self-spend, the one build exempt,
/// still takes it, and resolves the step.
#[test]
fn mode_b_a_psbt_spending_an_unresolved_locks_input_is_refused() {
    use std::str::FromStr;

    const STEP: &str = "registration/1/funding";
    let f = fixture(false);
    let prev = f.credit_with_prev(102, COIN);
    f.credit(103, COIN);
    let a = OutPoint::new(prev.txid(), 0);
    let s = &f.session;
    let dest = dashcore::Address::from_str(FOREIGN)
        .unwrap()
        .assume_checked();
    let psbt = || {
        let unsigned = dashcore::Transaction {
            version: 2,
            lock_time: 0,
            input: vec![dashcore::TxIn {
                previous_output: a,
                ..Default::default()
            }],
            output: vec![TxOut {
                value: COIN - 1_000,
                script_pubkey: dest.script_pubkey(),
            }],
            special_transaction_payload: None,
        };
        let mut psbt = dw_psbt::PartiallySignedTransaction::from_unsigned_tx(unsigned).unwrap();
        psbt.inputs[0].non_witness_utxo = Some(prev.clone());
        psbt
    };
    let spend = || f.grant(GrantPurpose::Spend { max_duffs: COIN }, Credential::None);
    fn held<T: std::fmt::Debug>(r: Result<T, EngineError>, a: OutPoint) {
        match r {
            Err(EngineError::Psbt(crate::PsbtFailure::CoinHeld(d))) => {
                assert!(d.contains(&a.to_string()) && d.contains("held"), "{d}")
            }
            other => panic!("{other:?}"),
        }
    }
    // Signed while the coin is free.
    let signed = f
        .engine
        .block_on(s.sign_psbt(f.wallet, psbt(), spend()))
        .unwrap();
    f.stuck_signing(STEP, 70, &[a]);
    f.refresh();
    assert_eq!(
        s.leases.unresolved_lock_inputs(f.wallet),
        std::collections::HashSet::from([a])
    );
    held(f.engine.block_on(s.sign_psbt(f.wallet, psbt(), spend())), a);
    held(f.engine.block_on(s.broadcast_psbt(signed)), a);

    let tx = f.repair(STEP);
    assert!(tx.input.iter().any(|i| i.previous_output == a));
    assert_eq!(
        s.leases.funding_status(f.wallet, STEP),
        Some(DispatchState::NotSent)
    );
    assert!(s.leases.unresolved_lock_inputs(f.wallet).is_empty());
}

/// Review P2b r7 O-2: a funding call that records a lock spending a PSBT's
/// input while the PSBT's broadcast waits for peers holds the input by the
/// time the broadcast sends: the held inputs are read again after the wait,
/// under the coin fence of the input's wallet, which the call keeps until
/// its record, and the broadcast is refused.
#[test]
fn mode_b_a_hold_recorded_during_a_psbt_broadcasts_peer_wait_refuses_it() {
    use std::str::FromStr;

    const STEP: &str = "registration/1/funding";
    let f = fixture(false);
    let prev = f.credit_with_prev(106, COIN);
    f.credit(107, COIN);
    let a = OutPoint::new(prev.txid(), 0);
    let s = &f.session;
    let dest = dashcore::Address::from_str(FOREIGN)
        .unwrap()
        .assume_checked();
    let unsigned = dashcore::Transaction {
        version: 2,
        lock_time: 0,
        input: vec![dashcore::TxIn {
            previous_output: a,
            ..Default::default()
        }],
        output: vec![TxOut {
            value: COIN - 1_000,
            script_pubkey: dest.script_pubkey(),
        }],
        special_transaction_payload: None,
    };
    let mut psbt = dw_psbt::PartiallySignedTransaction::from_unsigned_tx(unsigned).unwrap();
    psbt.inputs[0].non_witness_utxo = Some(prev.clone());
    let spend = f.grant(GrantPurpose::Spend { max_duffs: COIN }, Credential::None);
    let signed = f
        .engine
        .block_on(s.sign_psbt(f.wallet, psbt, spend))
        .unwrap();
    let pause = Arc::new(crate::coins::TestPause::default());
    *s.coin_fences.pause_broadcast.lock().unwrap() = Some(Arc::clone(&pause));
    let broadcast = s.rt.clone().spawn({
        let s = Arc::clone(s);
        async move { s.broadcast_psbt(signed).await }
    });
    while !pause.reached.load(std::sync::atomic::Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(10));
    }
    f.registration_draft(0);
    let permit = f.funding_permit(STEP);
    pause.release.notify_one();
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        !broadcast.is_finished(),
        "the broadcast waits for the fence"
    );
    f.record_lock(&permit, 71, &[a]);
    assert_eq!(permit.finish(false), FlowOutcome::MaybeSent);
    match f.engine.block_on(broadcast).unwrap() {
        Err(EngineError::Psbt(crate::PsbtFailure::CoinHeld(d))) => {
            assert!(d.contains(&a.to_string()) && d.contains("held"), "{d}")
        }
        other => panic!("{other:?}"),
    }
}

/// Review P2b r7 O-2: a mixing session's final-input signing reads the
/// holds afresh under the coin fence, which a funding call keeps until its
/// record: an input of an asset lock a funding call signed, its step
/// unresolved, is not signed.
#[test]
fn mode_b_a_mixing_session_does_not_sign_an_unresolved_locks_input() {
    const STEP: &str = "registration/1/funding";
    let f = fixture(false);
    let a = f.credit_coinjoin(108, COIN);
    let s = &f.session;
    let tx = dashcore::Transaction {
        version: 2,
        lock_time: 0,
        input: vec![dashcore::TxIn {
            previous_output: a,
            ..Default::default()
        }],
        output: Vec::new(),
        special_transaction_payload: None,
    };
    let sign = || {
        let (s, tx) = (Arc::clone(s), tx.clone());
        let w = f.wallet;
        s.rt.clone().spawn(async move {
            s.sign_mixing_inputs(w, &tx, &[(0, dashcore::ScriptBuf::new())])
                .await
                .map_err(|e| format!("{e:?}"))
        })
    };
    let held = |r: &Result<Vec<dashcore::TxIn>, String>| {
        r.as_ref()
            .is_err_and(|e| e.contains(&a.to_string()) && e.contains("held"))
    };
    assert!(!held(&f.engine.block_on(sign()).unwrap()));
    f.registration_draft(0);
    let permit = f.funding_permit(STEP);
    let signing = sign();
    std::thread::sleep(Duration::from_millis(300));
    assert!(!signing.is_finished(), "the signing waits for the fence");
    f.record_lock(&permit, 72, &[a]);
    assert_eq!(permit.finish(false), FlowOutcome::MaybeSent);
    assert!(held(&f.engine.block_on(signing).unwrap()));
}

/// Review P2b r6 S6-01: CoinJoin's funding transactions (denominations,
/// collaterals) select from the held-coin snapshot through their own
/// producer, `MixView`'s tallies: an unresolved lock's input is in none;
/// Repair still takes it, and resolves the step.
#[test]
fn mode_b_coinjoin_funding_skips_an_unresolved_locks_input() {
    const STEP: &str = "registration/1/funding";
    let f = fixture(false);
    let a = f.credit(1, COIN);
    let b = f.credit(2, COIN);
    let s = &f.session;
    let network = s.network.core_network();
    let inputs = |denominations: bool| {
        let view = f
            .engine
            .block_on(s.on_runtime({
                let (s, w) = (s.clone(), f.wallet);
                async move { s.read_mix_view(w).await }
            }))
            .unwrap();
        view.funding_inputs(network, denominations)
    };
    for denominations in [true, false] {
        let free = inputs(denominations);
        assert!(free.contains(&a) && free.contains(&b), "{free:?}");
    }
    f.stuck_signing(STEP, 70, &[a]);
    f.refresh();
    for denominations in [true, false] {
        assert_eq!(
            inputs(denominations),
            vec![b],
            "denominations: {denominations}"
        );
    }

    let tx = f.repair(STEP);
    assert!(tx.input.iter().any(|i| i.previous_output == a));
    assert_eq!(
        s.leases.funding_status(f.wallet, STEP),
        Some(DispatchState::NotSent)
    );
}

/// Review Opus closure C-1: the holds of signed locks' inputs (O-2) come
/// from the dispatch journal, so while it is not read the automatic
/// CoinJoin pass spends nothing: it would read an unresolved lock's input
/// free, and Repair would lose it.
#[test]
fn mode_b_the_coinjoin_pass_spends_nothing_while_the_journal_is_not_read() {
    const STEP: &str = "registration/1/funding";
    let f = fixture(false);
    let a = f.credit(4, COIN);
    let b = f.credit(5, COIN);
    let s = &f.session;
    let network = s.network.core_network();
    let pass = || {
        f.engine
            .block_on(s.on_runtime({
                let (s, w) = (s.clone(), f.wallet);
                async move {
                    let fence = s.coin_fence(w).await?;
                    s.pass_view(&fence).await
                }
            }))
            .unwrap()
            .map(|view| view.funding_inputs(network, true))
    };
    f.stuck_signing(STEP, 73, &[a]);
    f.refresh();
    assert_eq!(pass(), Some(vec![b]), "the journal read holds the input");
    // The journal could not be opened at the next launch.
    s.leases
        .load_journal_with(None, Vec::new(), Vec::new(), Default::default());
    assert_eq!(pass(), None, "the pass spends nothing");
}

/// RG round 1 G: the automatic CoinJoin pass (and the mixing session,
/// whose inputs come through it) selects nothing during a replay.
#[test]
fn the_coinjoin_pass_selects_nothing_during_a_replay() {
    let f = fixture(false);
    f.credit(4, COIN);
    let s = &f.session;
    let w = f.engine.block_on(s.wallet(&f.wallet)).unwrap();
    let checkpoint = |height: u32| {
        (f.engine).block_on(async {
            crate::events::set_checkpoint(&mut w.state_mut().await.core_wallet, height)
        })
    };
    let pass = || {
        f.engine
            .block_on(s.on_runtime({
                let (s, w) = (s.clone(), f.wallet);
                async move {
                    let fence = s.coin_fence(w).await?;
                    s.pass_view(&fence).await
                }
            }))
            .unwrap()
            .is_some()
    };
    f.refresh();
    checkpoint(1_000);
    assert!(pass());
    checkpoint(500);
    assert!(!pass(), "a replay selects nothing");
    checkpoint(1_000);
    assert!(pass());
    // A rescan stopped part way: nothing either, and no error for the pass.
    let (s2, id) = (Arc::clone(s), f.wallet);
    (f.engine)
        .block_on(s.on_runtime(async move { s2.start_rescan(vec![id], 400, |_| 400).await }))
        .unwrap();
    assert!(f.engine.block_on(s.cancel_rescan()).unwrap());
    assert!(!pass(), "a stopped rescan selects nothing");
}

/// Review Opus closure C-2: a permit that ends while its signer's first
/// release write is in flight: the write lands, the signer sees the end
/// and refuses `Locked`, and the vault signs nothing.
#[test]
fn mode_b_a_permit_ending_during_the_release_write_signs_nothing() {
    use key_wallet::Signer as _;
    use std::str::FromStr;

    const STEP: &str = "registration/1/funding";
    let f = fixture(false);
    f.credit(1, COIN);
    f.registration_draft(0);
    let s = &f.session;
    let permit = f.funding_permit(STEP);
    let signer = permit.funding_signer().unwrap().clone();
    let count = permit.signatures();
    // The release write waits for this connection's lock (busy timeout).
    let db = rusqlite::Connection::open(s.data_dir().join(dw_appdb::dispatch::DISPATCH_DB_FILE))
        .unwrap();
    db.execute_batch("BEGIN EXCLUSIVE").unwrap();
    let path = key_wallet::DerivationPath::from_str("m/44'/1'/0'/0/0").unwrap();
    let signing =
        s.rt.clone()
            .spawn(async move { signer.sign_ecdsa(&path, [1; 32]).await });
    std::thread::sleep(Duration::from_millis(300));
    let finish = std::thread::spawn(move || permit.finish(false));
    std::thread::sleep(Duration::from_millis(300));
    db.execute_batch("COMMIT").unwrap();
    assert_eq!(finish.join().unwrap(), FlowOutcome::MaybeSent);
    assert!(matches!(
        f.engine.block_on(signing).unwrap(),
        Err(dw_vault::SignerError::Locked)
    ));
    assert_eq!(count.released(), 0, "the vault signed nothing");
    assert_eq!(f.release_rows(STEP), 1);
}

/// Review P2b r6 S6-01: "Move mixed coins" selects from the held-coin
/// snapshot through its own producer (`sweep_coins`, read by its plan): a
/// CoinJoin coin an unresolved lock spends is in no chunk until Repair
/// resolves the step, through the lock's other input.
#[test]
fn mode_b_a_mixed_sweep_skips_an_unresolved_locks_input() {
    const STEP: &str = "registration/1/funding";
    let f = fixture(false);
    let a = f.credit(1, COIN);
    let c = f.credit_coinjoin(3, COIN);
    let s = &f.session;
    let plan = || {
        f.engine
            .block_on(s.mixed_coins_sweep_plan(f.wallet, crate::coinjoin::SweepDestination::Wallet))
    };
    assert_eq!(plan().unwrap().total, COIN);
    f.stuck_signing(STEP, 70, &[a, c]);
    f.refresh();
    assert_eq!(
        s.leases.unresolved_lock_inputs(f.wallet),
        std::collections::HashSet::from([a, c])
    );
    assert!(matches!(
        plan(),
        Err(EngineError::CoinJoin(
            crate::coinjoin::CoinJoinFailure::NothingToMove
        ))
    ));

    let tx = f.repair(STEP);
    assert!(tx.input.iter().any(|i| i.previous_output == a));
    assert!(s.leases.unresolved_lock_inputs(f.wallet).is_empty());
    assert_eq!(
        plan().unwrap().total,
        COIN,
        "the step resolved, the coin is free"
    );
}

// MARK: MG-05 (docs/design/MG-05-authorization.md §2–§4, §7)

fn masternode_lease(f: &Fixture, flow: FlowKind, max_duffs: u64) -> Lease {
    let g = f.grant(GrantPurpose::MasternodeOp { max_duffs }, Credential::None);
    f.lease(flow, &[g]).unwrap()
}

/// The acceptance's first half: a voting lease carries a vote signer and
/// no transaction signer, so `TxDraft::prepare` under it signs nothing.
#[test]
fn mg05_a_voting_lease_cannot_sign_a_transaction() {
    let f = fixture(false);
    f.credit(1, COIN);
    let g = f.grant(GrantPurpose::Governance, Credential::None);
    let l = f.lease(FlowKind::Voting, &[g]).unwrap();
    l.vote_signer().unwrap();
    assert_eq!(l.tx_purpose(), None);
    for purpose in [BudgetPurpose::Spend, BudgetPurpose::Masternode] {
        assert_eq!(
            l.check_tx_signer(purpose).unwrap_err(),
            LeaseError::NeedsGrant(purpose)
        );
        assert_eq!(
            l.charge_tx_signer(purpose, 1).unwrap_err(),
            LeaseError::NeedsGrant(purpose)
        );
    }
    assert!(l.uncounted_funding_signer().is_err());
    assert!(l.identity_signer(&[0]).is_err());
    assert!(l.contact_crypto().is_err());
    let d = f.draft(1_000_000);
    assert_eq!(
        send_failure(f.engine.block_on(d.prepare(l.id_string()))),
        SendFailure::GrantInvalid
    );
    assert_eq!(f.reserved(), 0);
    // It lists no budget: a vote is never charged.
    assert!(l.view().unwrap().budgets.is_empty());

    // Each flow takes its own grant only.
    let gov = || f.grant(GrantPurpose::Governance, Credential::None);
    let op = || {
        f.grant(
            GrantPurpose::MasternodeOp { max_duffs: 1 },
            Credential::None,
        )
    };
    for (flow, wrong) in [
        (FlowKind::Voting, op()),
        (FlowKind::Voting, f.platform_op(1, 1)),
        (FlowKind::MasternodeRegistration, gov()),
        (FlowKind::KeyChange, gov()),
        (FlowKind::SharedMasternode, gov()),
        (FlowKind::SharedMasternode, f.platform_op(1, 1)),
        (FlowKind::Dissolution, gov()),
        (FlowKind::Dissolution, f.platform_op(1, 1)),
        (
            FlowKind::KeyChange,
            f.grant(GrantPurpose::Spend { max_duffs: 1 }, Credential::None),
        ),
        (FlowKind::ContactRequest, gov()),
        (FlowKind::AcceptAndPay, op()),
        (FlowKind::Proposal, gov()),
        (FlowKind::Proposal, op()),
        (FlowKind::Proposal, f.platform_op(1, 1)),
    ] {
        assert_eq!(
            f.lease(flow, &[wrong]).unwrap_err(),
            LeaseError::Invalid,
            "{flow:?}"
        );
    }
    let l = f.lease(FlowKind::MasternodeRegistration, &[op()]).unwrap();
    assert!(l.vote_signer().is_err());
    assert_eq!(l.tx_purpose(), Some(BudgetPurpose::Masternode));
    // A shared masternode's signatures take the same grant (MG-04b §6.3).
    let l = f.lease(FlowKind::SharedMasternode, &[op()]).unwrap();
    assert!(l.vote_signer().is_err());
    assert_eq!(l.tx_purpose(), Some(BudgetPurpose::Masternode));
    let l = f.lease(FlowKind::Dissolution, &[op()]).unwrap();
    assert!(l.vote_signer().is_err());
    assert_eq!(l.tx_purpose(), Some(BudgetPurpose::Masternode));
}

/// The acceptance's second half: a `FundNew`-shaped transaction (its
/// collateral paid to the wallet itself) is charged its fee alone, at the
/// cap exactly, and one duff under it refuses; a foreign output is charged
/// with the fee.
#[test]
fn mg05_a_fund_new_collateral_is_not_charged_and_its_fee_is() {
    let f = fixture(false);
    f.credit(1, 1_001 * COIN);
    let collateral = f.draft_to(f.own_address(), 1_000 * COIN);
    // The fee, from a reference prepare under a roomy cap.
    let roomy = masternode_lease(&f, FlowKind::MasternodeRegistration, COIN);
    let p = f
        .engine
        .block_on(collateral.prepare(roomy.id_string()))
        .unwrap();
    let fee = p.summary().fee;
    assert!(fee > 0);
    assert_eq!(p.summary().total_debit, fee);
    assert_eq!(spent(&roomy, BudgetPurpose::Masternode), Some(fee));
    f.engine.block_on(collateral.abandon(p)).unwrap();
    assert_eq!(spent(&roomy, BudgetPurpose::Masternode), Some(0));

    let under = masternode_lease(&f, FlowKind::MasternodeRegistration, fee - 1);
    assert!(matches!(
        send_failure(f.engine.block_on(collateral.prepare(under.id_string()))),
        SendFailure::GrantExceeded { outflow, .. } if outflow == fee
    ));
    assert_eq!(spent(&under, BudgetPurpose::Masternode), Some(0));
    assert_eq!(f.reserved(), 0);
    let exact = masternode_lease(&f, FlowKind::MasternodeRegistration, fee);
    let p = f
        .engine
        .block_on(collateral.prepare(exact.id_string()))
        .unwrap();
    assert_eq!(spent(&exact, BudgetPurpose::Masternode), Some(fee));
    assert_eq!(spend_of(&exact), None);
    f.engine.block_on(collateral.abandon(p)).unwrap();

    // A foreign output is charged with the fee (a key change's lease).
    let paid = f.draft(1_000_000);
    let kc = masternode_lease(&f, FlowKind::KeyChange, COIN);
    let p = f.engine.block_on(paid.prepare(kc.id_string())).unwrap();
    let debit = p.summary().total_debit;
    assert_eq!(debit, 1_000_000 + p.summary().fee);
    assert_eq!(spent(&kc, BudgetPurpose::Masternode), Some(debit));
    // A definite NotSent (SPV is not running) refunds the Masternode budget.
    assert_eq!(
        send_failure(f.engine.block_on(paid.broadcast(p))),
        SendFailure::NoPeers
    );
    assert_eq!(spent(&kc, BudgetPurpose::Masternode), Some(0));
    assert_eq!(f.reserved(), 0);

    // A lock revokes the lease: it prepares nothing more.
    f.session.lock_vault_sync().unwrap();
    assert_eq!(
        send_failure(f.engine.block_on(paid.prepare(kc.id_string()))),
        SendFailure::Cancelled
    );
}

/// MG-05 D19 (review H1): a contact's DIP-15 address is in the wallet's
/// account list (its external account) but is the contact's, so a draft
/// paying it, or sending its change there, is charged amount and fee.
#[test]
fn mg05_a_contacts_address_is_charged_as_foreign() {
    let f = fixture(false);
    f.credit(1, 2 * COIN);
    let contact = f.contact_address();

    let d = f.draft_to(contact.to_string(), 1_000_000);
    let l = masternode_lease(&f, FlowKind::MasternodeRegistration, COIN);
    let p = f.engine.block_on(d.prepare(l.id_string())).unwrap();
    let debit = 1_000_000 + p.summary().fee;
    assert_eq!(p.summary().total_debit, debit);
    assert_eq!(spent(&l, BudgetPurpose::Masternode), Some(debit));
    f.engine.block_on(d.abandon(p)).unwrap();
    let under = masternode_lease(&f, FlowKind::MasternodeRegistration, debit - 1);
    assert!(matches!(
        send_failure(f.engine.block_on(d.prepare(under.id_string()))),
        SendFailure::GrantExceeded { .. }
    ));

    // Change sent to the contact leaves the wallet too: paying the wallet
    // itself from the one 2 DASH coin, all but the payment is charged
    // (review r1 F3).
    let d = f.draft_to(f.own_address(), 1_000_000);
    d.set_change(ChangePolicy::Address(contact.to_string()))
        .unwrap();
    let l = masternode_lease(&f, FlowKind::MasternodeRegistration, 2 * COIN);
    let p = f.engine.block_on(d.prepare(l.id_string())).unwrap();
    let debit = 2 * COIN - 1_000_000;
    assert_eq!(p.summary().total_debit, debit);
    assert_eq!(spent(&l, BudgetPurpose::Masternode), Some(debit));
    f.engine.block_on(d.abandon(p)).unwrap();
}

/// D19 (validator r2): the wallet signs no message for a contact's
/// address, which it lists but does not own; its own address signs.
#[test]
fn mg05_a_contacts_address_signs_no_message() {
    let f = fixture(false);
    let contact = f.contact_address();
    let sign = |address: String| {
        let g = f.grant(GrantPurpose::SignMessage, Credential::None);
        f.engine
            .block_on(f.session.sign_message(f.wallet, address, b"m".to_vec(), g))
    };
    let r = sign(contact.to_string());
    assert!(matches!(r, Err(EngineError::AddressNotMine(_))), "{r:?}");
    sign(f.own_address()).unwrap();
}

/// A prepare that fails after its charge, before it signed (a lock while
/// it waits to sign), refunds the charge to the budget it was taken from:
/// the Masternode budget's spent returns to 0 (review r1 F3, mutant E11).
#[test]
fn mg05_a_failed_prepare_refunds_the_masternode_budget() {
    use std::sync::atomic::Ordering::SeqCst;

    let f = fixture(false);
    f.credit(1, COIN);
    let d = f.draft(1_000_000);
    let l = masternode_lease(&f, FlowKind::KeyChange, COIN);
    let pause = Arc::new(crate::coins::TestPause::default());
    *f.session.coin_fences.pause_prepare.lock().unwrap() = Some(Arc::clone(&pause));
    let prepare = f.session.rt.spawn({
        let (d, id) = (Arc::clone(&d), l.id_string());
        async move { d.prepare(id).await }
    });
    f.eventually_for("the prepare's pause", Duration::from_secs(120), || {
        pause.reached.load(SeqCst)
    });
    let charged = spent(&l, BudgetPurpose::Masternode).unwrap();
    assert!(charged > 1_000_000, "{charged}");
    f.session.lock_vault_sync().unwrap();
    pause.release.notify_one();
    let failed = f.engine.block_on(prepare).unwrap();
    assert!(failed.is_err(), "{failed:?}");
    assert_eq!(spent(&l, BudgetPurpose::Masternode), Some(0));
    assert_eq!(spend_of(&l), None);
    assert_eq!(f.reserved(), 0);
}

/// BL-544: Mode B's funding refresh runs in the background holding the
/// wallet, and with it the wallet database. Close waits for it, so the
/// database reopens as soon as `close_network` returns; before, the refresh
/// still held it and the reopen was `storage_in_use`.
#[test]
fn close_waits_for_a_funding_refresh_that_holds_the_wallet() {
    let mut f = fixture(false);
    let (hold, held) = tokio::sync::oneshot::channel();
    *f.session.leases.test_hold_rows.lock().unwrap() = Some(hold);
    f.session.leases.request_refresh(f.wallet);
    f.engine
        .block_on(async { tokio::time::timeout(Duration::from_secs(10), held).await })
        .expect("the refresh reads the wallet")
        .unwrap();
    assert!(
        f.engine
            .block_on(f.engine.close_network(DashNetwork::Regtest))
            .unwrap()
    );
    f.session = f
        .engine
        .block_on(f.engine.open_network(DashNetwork::Regtest, options()))
        .expect("the wallet database is free once close returns");
    assert!(
        f.session
            .wallet_infos()
            .unwrap()
            .iter()
            .any(|w| w.wallet_id == f.wallet)
    );
}

/// 0.1.x-bal §1: "Move mixed coins" signs nothing while a replay runs (the
/// filter checkpoint rewound below the highest seen); its plan still
/// answers.
#[test]
fn a_mixed_sweep_is_refused_while_a_replay_runs() {
    let f = fixture(false);
    f.credit_coinjoin(3, COIN);
    let s = &f.session;
    let w = f.engine.block_on(s.wallet(&f.wallet)).unwrap();
    let checkpoint = |height: u32| {
        (f.engine).block_on(async {
            crate::events::set_checkpoint(&mut w.state_mut().await.core_wallet, height)
        })
    };
    checkpoint(1_000);
    (s.hub).apply_wallet_event(&platform_wallet::events::WalletEvent::SyncHeightAdvanced {
        wallet_id: f.wallet.0,
        height: 1_000,
    });
    checkpoint(500);
    let sweep = crate::coinjoin::SweepDestination::Wallet;
    let plan = f
        .engine
        .block_on(s.mixed_coins_sweep_plan(f.wallet, sweep))
        .unwrap();
    assert_eq!(plan.total, COIN);
    let moved = || {
        f.engine.block_on(s.move_mixed_coins(
            f.wallet,
            sweep,
            plan.quote_id.clone(),
            "no grant".into(),
        ))
    };
    assert!(matches!(moved(), Err(EngineError::RescanInProgress)));
    checkpoint(1_000);
    let e = moved().unwrap_err();
    assert!(!matches!(e, EngineError::RescanInProgress), "{e:?}");
}

/// 0.2 MIX-SHIELD: a `ShieldDrain` lease issues the drain scope alone (no
/// spend signer, contact crypto, identity key or credits) from a `Spend`
/// grant's duffs, and from no `PlatformOp` grant; it signs CoinJoin account
/// 0's inputs and the shielded credit key and nothing else; and the signer
/// it gave out stops the moment it ends, on the vault's key as on a grant's
/// own.
#[test]
fn a_shield_drain_lease_signs_coinjoin_inputs_and_its_credit_key_only_while_it_holds() {
    use key_wallet::Signer as _;
    use std::str::FromStr;
    let p = |s: &str| key_wallet::DerivationPath::from_str(s).unwrap();

    let f = fixture(true);
    let g = f.grant(
        GrantPurpose::Spend {
            max_duffs: 5 * COIN,
        },
        Credential::Passphrase(PASS),
    );
    let l = f.lease(FlowKind::ShieldDrain, &[g]).unwrap();
    assert!(!l.view().unwrap().own_key);
    let signer = l.uncounted_funding_signer().unwrap();
    assert_eq!(
        signer.scope(),
        dw_vault::SignerScope::ShieldDrainFunding {
            max_duffs: 5 * COIN
        }
    );
    assert!(l.identity_signer(&[0]).is_err());
    assert!(l.contact_crypto().is_err());
    assert_eq!(l.tx_purpose(), None);
    let sign = |path: &str| f.engine.block_on(signer.sign_ecdsa(&p(path), [1; 32]));
    sign("m/9'/1'/4'/0'/0/0").unwrap();
    sign("m/9'/1'/4'/0'/1/3").unwrap();
    sign("m/9'/1'/5'/5'/0").unwrap();
    for refused in [
        "m/44'/1'/0'/0/0",
        "m/9'/1'/4'/1'/0/0",
        "m/9'/1'/5'/1'/0",
        "m/9'/1'/5'/2'/0'/0",
        "m/9'/1'/5'/0'/0'/0'/0'",
        "m/9'/1'/17'/0'/0'/0",
    ] {
        assert!(
            matches!(sign(refused), Err(dw_vault::SignerError::PathNotAllowed(_))),
            "{refused}"
        );
    }

    // Only a `Spend` grant funds it.
    let typed = |max_duffs, max_credits| {
        f.grant(
            GrantPurpose::PlatformOp {
                max_duffs,
                max_credits,
            },
            Credential::Passphrase(PASS),
        )
    };
    for wrong in [
        typed(COIN, 0),
        typed(COIN, 1_000),
        f.grant(GrantPurpose::Governance, Credential::Passphrase(PASS)),
    ] {
        assert_eq!(
            f.lease(FlowKind::ShieldDrain, &[wrong]).unwrap_err(),
            LeaseError::Invalid
        );
    }

    // The lease ends: it issues no signer again, and the vault-key signer
    // it gave out stops at once, the vault still unlocked.
    f.session.end_flow(l.id_string()).unwrap();
    assert!(l.uncounted_funding_signer().is_err());
    assert!(matches!(
        sign("m/9'/1'/4'/0'/0/0"),
        Err(dw_vault::SignerError::Locked)
    ));
    // A lock ends a live lease's signer too.
    let l = f
        .lease(
            FlowKind::ShieldDrain,
            &[f.grant(
                GrantPurpose::Spend { max_duffs: COIN },
                Credential::Passphrase(PASS),
            )],
        )
        .unwrap();
    let revoked = l.uncounted_funding_signer().unwrap();
    f.engine
        .block_on(revoked.sign_ecdsa(&p("m/9'/1'/4'/0'/0/0"), [1; 32]))
        .unwrap();
    f.session.lock_vault_sync().unwrap();
    assert!(matches!(
        f.engine
            .block_on(revoked.sign_ecdsa(&p("m/9'/1'/4'/0'/0/0"), [1; 32])),
        Err(dw_vault::SignerError::Locked)
    ));

    // On a locked vault the lease holds the grant's own key: its signer
    // stops the moment the lease ends.
    let g = f.grant(
        GrantPurpose::Spend { max_duffs: COIN },
        Credential::Passphrase(PASS),
    );
    let l = f.lease(FlowKind::ShieldDrain, &[g]).unwrap();
    assert!(l.view().unwrap().own_key);
    let held = l.uncounted_funding_signer().unwrap();
    let sign = |path: &str| f.engine.block_on(held.sign_ecdsa(&p(path), [1; 32]));
    sign("m/9'/1'/4'/0'/0/0").unwrap();
    f.session.end_flow(l.id_string()).unwrap();
    assert!(matches!(
        sign("m/9'/1'/4'/0'/0/0"),
        Err(dw_vault::SignerError::Locked)
    ));
}

/// A user-locked denomination no lock of the step spent doesn't stop Repair:
/// the lock's own alone repairs it.
#[test]
fn an_unrelated_locked_coin_does_not_stop_repair() {
    const STEP: &str = "registration/1/funding";
    let f = fixture(false);
    f.credit(1, COIN);
    let denomination = f.credit(3, dw_coinjoin::denoms::DENOMINATIONS[2]);
    let locked = f.credit(4, dw_coinjoin::denoms::DENOMINATIONS[1]);
    f.stuck_signing(STEP, 51, &[denomination]);
    f.track_lock(
        51,
        0,
        &[denomination],
        platform_wallet::AssetLockStatus::Built,
    );
    (f.engine)
        .block_on(f.session.lock_outpoints(f.wallet, vec![locked]))
        .unwrap();

    let draft = (f.engine)
        .block_on(f.session.stuck_funding_draft(f.wallet, STEP))
        .unwrap();
    let estimate = f.engine.block_on(draft.estimate()).unwrap();
    assert_eq!(estimate.input_count, 1);
}
