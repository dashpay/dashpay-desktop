//! Offline send-flow tests: a real session (PlatformWalletManager +
//! SqlitePersister + vault) whose BIP44 account is credited with coins
//! directly in key-wallet state, so prepare can select, sign through the
//! vault and reserve without a network. Broadcasting needs SPV and is
//! covered by the regtest suite (`regtest/harness/tests/test_l1_send.py`).

use std::sync::Arc;
use std::time::Duration;

use dashcore::{OutPoint, TxOut, Txid};
use dw_vault::{Credential, GrantPurpose, KdfParams, KdfPolicy, MemoryOsStore, VaultConfig};
use key_wallet::Utxo;
use zeroize::Zeroizing;

use super::psbt::{PsbtFailure, PsbtSignability};
use super::test_support::{FOREIGN, pay, send_failure};
use super::*;
use crate::{
    BookPurpose, CoinFilter, DashNetwork, Engine, EngineConfig, EventSink, ImportOptions,
    LabelsFailure, device_auth,
};

const PHRASE: &str =
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
const COIN: u64 = 100_000_000;

struct NullSink;
impl EventSink for NullSink {
    fn emit(&self, _: crate::EngineEvent) {}
}

struct Fixture {
    _dir: tempfile::TempDir,
    engine: Engine,
    session: Arc<NetworkSession>,
    wallet: WalletId,
}

fn fixture(encrypted: bool) -> Fixture {
    fixture_on(DashNetwork::Regtest, encrypted)
}

fn fixture_on(network: DashNetwork, encrypted: bool) -> Fixture {
    fixture_with(network, encrypted, 2)
}

fn fixture_with(network: DashNetwork, encrypted: bool, worker_threads: usize) -> Fixture {
    let dir = dw_testutil::private_tempdir();
    let engine = Engine::new(
        EngineConfig {
            data_root: dir.path().join("data"),
            worker_threads: Some(worker_threads),
            vault: VaultConfig {
                kdf: KdfPolicy::Fixed(KdfParams::TEST),
                os_store: Arc::new(MemoryOsStore::new()),
                device_auth: Some(Arc::new(device_auth::TestDevice)),
                ..VaultConfig::default()
            },
        },
        Arc::new(NullSink),
    )
    .unwrap();
    let session = engine
        .block_on(engine.open_network(
            network,
            crate::SessionOptions {
                dapi_addresses: vec!["http://127.0.0.1:1".into()],
                quorum_url: Some("http://127.0.0.1:1".into()),
                spv_peers: vec!["127.0.0.1:1".into()],
                ..Default::default()
            },
        ))
        .unwrap();
    let pass: Option<&'static [u8]> = encrypted.then_some(b"pass phrase".as_slice());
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
    Fixture {
        _dir: dir,
        engine,
        session,
        wallet,
    }
}

impl Fixture {
    /// The SPV header store holds `hash` at `height`, and no other header.
    fn active_header(&self, height: u32, hash: dashcore::BlockHash) {
        self.session.hub.attach_headers(Arc::new(move |h| {
            Box::pin(async move { (h == height).then_some(hash) })
        }));
    }

    /// Credits a confirmed coin of `value` to a fresh receive address.
    fn credit(&self, seed: u8, value: u64) -> OutPoint {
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
                    let mut state = wallet.state_mut().await;
                    state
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

    /// Removes a coin from key-wallet's unspent set, as when the wallet sees
    /// a transaction spending it (SPV feeds a broadcast back into the
    /// wallet's mempool view, or a block confirms it).
    fn see_spent(&self, outpoint: OutPoint) {
        let session = Arc::clone(&self.session);
        let id = self.wallet;
        let inner = Arc::clone(&session);
        self.engine
            .block_on(async move {
                session
                    .on_runtime(async move {
                        let wallet = inner.wallet(&id).await?;
                        let mut state = wallet.state_mut().await;
                        state
                            .core_wallet
                            .accounts
                            .standard_bip44_accounts
                            .get_mut(&key_wallet::ChildIndex::ZERO)
                            .expect("BIP44 account 0")
                            .utxos
                            .remove(&outpoint);
                        Ok(())
                    })
                    .await
            })
            .unwrap();
    }

    /// Tracks asset lock `seed` spending `inputs` with `status` (`None`
    /// untracks it). key-wallet's coins stay unspent, as for a lock the
    /// wallet never saw sent.
    fn track_lock(
        &self,
        seed: u8,
        inputs: &[OutPoint],
        status: Option<platform_wallet::AssetLockStatus>,
    ) -> Txid {
        let session = Arc::clone(&self.session);
        let id = self.wallet;
        let inner = Arc::clone(&session);
        let txid = Txid::from_byte_array([seed; 32]);
        let out_point = OutPoint::new(txid, 0);
        let input = inputs
            .iter()
            .map(|o| dashcore::TxIn {
                previous_output: *o,
                ..Default::default()
            })
            .collect();
        self.engine
            .block_on(async move {
                session
                    .on_runtime(async move {
                        let wallet = inner.wallet(&id).await?;
                        let mut state = wallet.state_mut().await;
                        let Some(status) = status else {
                            state.tracked_asset_locks.remove(&out_point);
                            return Ok(());
                        };
                        state.tracked_asset_locks.insert(
                            out_point,
                            platform_wallet::TrackedAssetLock {
                                operation_id: None,
                                shielded_recipient: None,
                                identity_recipient: None,
                                minimum_recipient_credits: None,
                                platform_address_recipients: None,
                                out_point,
                                transaction: Transaction {
                                    version: 3,
                                    lock_time: 0,
                                    input,
                                    output: Vec::new(),
                                    special_transaction_payload: None,
                                },
                                account_index: 0,
                                funding_type:
                                    platform_wallet::AssetLockFundingType::IdentityRegistration,
                                identity_index: 0,
                                amount: COIN,
                                status,
                                proof: None,
                            },
                        );
                        Ok(())
                    })
                    .await
            })
            .unwrap();
        txid
    }

    /// A fresh receive address of the wallet.
    fn own_address(&self) -> String {
        let session = Arc::clone(&self.session);
        let id = self.wallet;
        let inner = Arc::clone(&session);
        self.engine
            .block_on(async move {
                session
                    .on_runtime(async move {
                        let w = inner.wallet(&id).await?;
                        Ok(w.core().next_receive_address_for_account(0).await?)
                    })
                    .await
            })
            .unwrap()
            .to_string()
    }

    fn spend_grant(&self, max_duffs: u64) -> String {
        self.session
            .vault()
            .authorize(
                GrantPurpose::Spend { max_duffs },
                Some(&self.wallet.0),
                Credential::None,
            )
            .unwrap()
            .id
    }

    /// A grant for the one payment of `amount` to `address`.
    fn payment_grant(&self, address: &str, amount: u64, max_duffs: u64) -> String {
        let terms = (self.session)
            .address_terms(self.wallet, address, amount, None)
            .unwrap();
        self.terms_grant(&terms, max_duffs)
    }

    fn terms_grant(&self, terms: &crate::PaymentTerms, max_duffs: u64) -> String {
        let purpose = GrantPurpose::Payment {
            max_duffs,
            payment: terms.id,
        };
        (self.session.vault())
            .authorize(purpose, Some(&self.wallet.0), Credential::None)
            .unwrap()
            .id
    }

    fn draft(&self, recipients: Vec<Recipient>) -> Arc<TxDraft> {
        let d = self.session.new_tx_draft(self.wallet).unwrap();
        d.set_recipients(recipients).unwrap();
        d
    }

    fn reserved(&self) -> Vec<OutPoint> {
        let coins = self
            .engine
            .block_on(self.session.utxos(
                self.wallet,
                CoinFilter {
                    include_locked: true,
                    ..Default::default()
                },
            ))
            .unwrap();
        coins
            .into_iter()
            .filter(|c| c.reserved)
            .map(|c| c.outpoint)
            .collect()
    }
}

/// A second address the wallet does not own.
fn other_foreign() -> String {
    Address::new(
        dashcore::Network::Regtest,
        Payload::PubkeyHash(PubkeyHash::from_byte_array([5; 20])),
    )
    .to_string()
}

/// Room for the fee in a grant whose test is not about the cap: a few
/// inputs at the default rate cost well under this.
const FEE_ROOM: u64 = 1_000_000;

#[test]
fn prepare_signs_reserves_and_abandon_releases() {
    let f = fixture(false);
    let big = f.credit(1, COIN);
    let small = f.credit(2, COIN / 2);

    let draft = f.draft(vec![pay(FOREIGN, 30_000_000)]);
    let estimate = f.engine.block_on(draft.estimate()).unwrap();
    assert_eq!(estimate.input_count, 1);
    assert_eq!(estimate.total_sent, 30_000_000);
    assert_eq!(estimate.fee, 22_600);

    let prepared = f
        .engine
        .block_on(draft.prepare(f.spend_grant(30_000_000 + estimate.fee)))
        .unwrap();
    let s = prepared.summary().clone();
    assert_eq!(s.fee, estimate.fee);
    assert_eq!(s.total_sent, 30_000_000);
    assert_eq!(s.external_sent, 30_000_000);
    assert_eq!(s.total_debit, 30_000_000 + s.fee);
    assert_eq!(s.inputs.len(), 1);
    assert_eq!(s.inputs[0].outpoint, big);
    assert_eq!(s.outputs.len(), 2);
    let change = s.outputs.iter().find(|o| o.is_change).unwrap();
    assert!(change.is_mine);
    assert_eq!(change.amount, COIN - 30_000_000 - s.fee);
    // Signed: every input carries a scriptSig (signature + pubkey).
    let raw = prepared.raw().unwrap();
    let tx: Transaction = dashcore::consensus::deserialize(&raw).unwrap();
    assert!(tx.input.iter().all(|i| i.script_sig.len() > 100));
    assert_eq!(tx.txid().to_string(), s.txid);
    assert_eq!(f.reserved(), vec![big]);

    // A second payment cannot take the reserved coin.
    let second = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    let p2 = f
        .engine
        .block_on(second.prepare(f.spend_grant(10_000_000 + FEE_ROOM)))
        .unwrap();
    assert_eq!(p2.summary().inputs[0].outpoint, small);

    f.engine
        .block_on(draft.abandon(Arc::clone(&prepared)))
        .unwrap();
    f.engine
        .block_on(draft.abandon(Arc::clone(&prepared)))
        .unwrap();
    assert_eq!(f.reserved(), vec![small]);
    assert_eq!(
        send_failure(f.engine.block_on(draft.broadcast(Arc::clone(&prepared)))),
        SendFailure::PreparedTxSpent
    );
    // A prepared transaction belongs to the draft that made it.
    let r = f.engine.block_on(draft.abandon(Arc::clone(&p2)));
    assert!(matches!(r, Err(EngineError::InvalidArgument(_))), "{r:?}");
}

/// The grant caps what leaves the wallet, fee included (fix-review L4):
/// the recipients' amounts alone are not enough.
#[test]
fn grants_cap_what_leaves_the_wallet() {
    let f = fixture(false);
    f.credit(1, COIN);
    let draft = f.draft(vec![pay(FOREIGN, 30_000_000)]);
    let fee = f.engine.block_on(draft.estimate()).unwrap().fee;
    let r = f.engine.block_on(draft.prepare(f.spend_grant(30_000_000)));
    assert_eq!(
        send_failure(r),
        SendFailure::GrantExceeded {
            max_duffs: 30_000_000,
            outflow: 30_000_000 + fee
        }
    );
    let r = f
        .engine
        .block_on(draft.prepare(f.spend_grant(30_000_000 + fee - 1)));
    assert!(matches!(send_failure(r), SendFailure::GrantExceeded { .. }));
    // The grant was single-use.
    let grant = f.spend_grant(30_000_000 + fee);
    f.engine.block_on(draft.prepare(grant.clone())).unwrap();
    assert_eq!(
        send_failure(f.engine.block_on(draft.prepare(grant))),
        SendFailure::GrantInvalid
    );
    let r = f.engine.block_on(draft.prepare("no-such-grant".into()));
    assert_eq!(send_failure(r), SendFailure::GrantInvalid);
}

#[test]
fn foreign_change_counts_against_the_cap() {
    let f = fixture(false);
    f.credit(1, COIN);
    let draft = f.draft(vec![pay(FOREIGN, 30_000_000)]);
    draft
        .set_change(ChangePolicy::Address(other_foreign()))
        .unwrap();
    let estimate = f.engine.block_on(draft.estimate()).unwrap();
    let change = estimate.change.unwrap();
    let r = f
        .engine
        .block_on(draft.prepare(f.spend_grant(30_000_000 + estimate.fee)));
    assert_eq!(
        send_failure(r),
        SendFailure::GrantExceeded {
            max_duffs: 30_000_000 + estimate.fee,
            outflow: COIN
        }
    );
    let p = f
        .engine
        .block_on(draft.prepare(f.spend_grant(30_000_000 + change + estimate.fee)))
        .unwrap();
    let out = p.summary().outputs.iter().find(|o| o.is_change).unwrap();
    assert!(!out.is_mine);
    assert_eq!(p.summary().total_debit, COIN);
}

#[test]
fn coins_spent_whole_make_no_change_and_only_when_chosen() {
    let f = fixture(false);
    let a = f.credit(1, 10_000_000 + 1_000);
    f.credit(2, COIN);
    // What the coin holds beyond the amount is the fee: no change output,
    // though the remainder would be change otherwise.
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    draft.set_fee(FeeMode::PerKb(MIN_FEE_PER_KB)).unwrap();
    draft.set_source(CoinSource::Outpoints(vec![a])).unwrap();
    let with_change = f.engine.block_on(draft.estimate()).unwrap();
    assert!(with_change.change.is_some(), "{with_change:?}");
    draft.spend_whole();
    let whole = f.engine.block_on(draft.estimate()).unwrap();
    assert_eq!((whole.fee, whole.change), (1_000, None));
    // The fee is outflow the grant caps like any other.
    let r = f
        .engine
        .block_on(draft.prepare(f.spend_grant(10_000_000 + 999)));
    assert!(matches!(send_failure(r), SendFailure::GrantExceeded { .. }));
    let p = f
        .engine
        .block_on(draft.prepare(f.spend_grant(10_000_000 + 1_000)))
        .unwrap();
    let summary = p.summary();
    assert_eq!(
        summary
            .inputs
            .iter()
            .map(|i| i.outpoint)
            .collect::<Vec<_>>(),
        vec![a]
    );
    assert_eq!(summary.outputs.len(), 1, "{summary:?}");
    assert_eq!((summary.fee, summary.total_debit), (1_000, 10_001_000));
    f.engine.block_on(draft.abandon(p)).unwrap();

    // Never with automatic selection, nor with a recipient that pays the fee.
    let any = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    any.spend_whole();
    assert!(matches!(
        f.engine.block_on(any.estimate()),
        Err(EngineError::InvalidArgument(_))
    ));
    let mut payer = pay(FOREIGN, 10_000_000);
    payer.subtract_fee_from_amount = true;
    let subtract = f.draft(vec![payer]);
    subtract.set_source(CoinSource::Outpoints(vec![a])).unwrap();
    subtract.spend_whole();
    assert!(matches!(
        f.engine.block_on(subtract.estimate()),
        Err(EngineError::InvalidArgument(_))
    ));
}

#[test]
fn small_change_is_fee_where_the_draft_says_so() {
    const AMOUNT: u64 = 18_549_900;
    let f = fixture(false);
    f.credit(1, 1_774);
    let prev = f.credit_with_prev(2, AMOUNT + 200_000);
    f.remember_previous(prev.clone());
    let moved = OutPoint::new(prev.txid(), 0);
    // As any payment: what the fee leaves of the coin comes back.
    let draft = f.draft(vec![pay(FOREIGN, AMOUNT)]);
    let plain = f.engine.block_on(draft.estimate()).unwrap();
    assert_eq!((plain.fee, plain.change), (22_600, Some(177_400)));

    draft.small_change_to_fee();
    // Choosing automatic change again, as each write of a draft does, keeps it.
    draft.set_change(ChangePolicy::Auto).unwrap();
    let estimate = f.engine.block_on(draft.estimate()).unwrap();
    assert_eq!(
        (estimate.fee, estimate.change, estimate.input_count),
        (200_000, None, 1)
    );
    let unsigned = f.engine.block_on(draft.create_unsigned()).unwrap();
    assert_eq!(unsigned.unsigned_tx.output.len(), 1);
    let p = f
        .engine
        .block_on(draft.prepare(f.spend_grant(AMOUNT + 200_000)))
        .unwrap();
    let summary = p.summary();
    assert_eq!(
        (summary.inputs.iter().map(|i| i.outpoint)).collect::<Vec<_>>(),
        vec![moved]
    );
    assert_eq!(summary.outputs.len(), 1, "{summary:?}");
    assert_eq!((summary.total_sent, summary.fee), (AMOUNT, 200_000));
    f.engine.block_on(draft.abandon(p)).unwrap();

    // Change worth a coin comes back, and so does any to a chosen address.
    let less = f.draft(vec![pay(FOREIGN, AMOUNT - SMALL_CHANGE)]);
    less.small_change_to_fee();
    let kept = f.engine.block_on(less.estimate()).unwrap();
    assert_eq!(
        (kept.fee, kept.change),
        (22_600, Some(177_400 + SMALL_CHANGE))
    );
    draft
        .set_change(ChangePolicy::Address(other_foreign()))
        .unwrap();
    let custom = f.engine.block_on(draft.estimate()).unwrap();
    assert_eq!(custom.change, Some(177_400));
}

/// To the duff: the renderer counts on it to move no more Dash for a gift card
/// whose own move already pays (funding.ts `coinsPay`).
#[test]
fn a_payment_without_change_takes_its_exact_fee() {
    const AMOUNT: u64 = 12_345_678;
    let estimate = |coins: &[u64], memo: Option<usize>| {
        let f = fixture(false);
        for (seed, value) in (1..).zip(coins) {
            f.credit(seed, *value);
        }
        let draft = f.draft(vec![pay(FOREIGN, AMOUNT)]);
        draft.small_change_to_fee();
        draft.set_swap_memo(memo.map(|n| vec![b'm'; n])).unwrap();
        f.engine
            .block_on(draft.estimate())
            .map(|e| (e.fee, e.change, e.input_count))
    };
    let half = AMOUNT / 2;
    type Exact<'a> = (&'a [u64], Option<usize>, u64, u32);
    let exact: [Exact; 9] = [
        (&[AMOUNT], None, 19_200, 1),
        (&[AMOUNT - half, half], None, 34_000, 2),
        (&[AMOUNT - 190_000, 190_000], None, 34_000, 2),
        // Coins that bring no more than they cost to spend stay out.
        (&[AMOUNT, 14_800, 1_000], None, 19_200, 1),
        // A swap's memo costs its own output (funding.ts `memoFee`).
        (&[AMOUNT], Some(1), 19_200 + 1_200, 1),
        (&[AMOUNT], Some(75), 19_200 + 8_600, 1),
        (&[AMOUNT], Some(76), 19_200 + 8_800, 1),
        (&[AMOUNT], Some(80), 19_200 + 9_200, 1),
        (&[AMOUNT - half, half], Some(80), 34_000 + 9_200, 2),
    ];
    for (coins, memo, fee, inputs) in exact {
        let mut coins = coins.to_vec();
        coins[0] += fee;
        assert_eq!(
            estimate(&coins, memo).unwrap(),
            (fee, None, inputs),
            "{coins:?} {memo:?}"
        );
        coins[0] -= 1;
        assert!(
            matches!(
                send_failure(estimate(&coins, memo)),
                SendFailure::AmountWithFeeExceedsBalance { .. }
            ),
            "{coins:?} {memo:?}"
        );
    }
}

#[test]
fn subtract_fee_and_coin_control() {
    let f = fixture(false);
    let a = f.credit(1, COIN);
    let b = f.credit(2, COIN / 2);
    let c = f.credit(3, COIN / 4);

    // Coin control spends exactly the chosen coins, both of them.
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    draft.set_source(CoinSource::Outpoints(vec![b, c])).unwrap();
    let p = f
        .engine
        .block_on(draft.prepare(f.spend_grant(10_000_000 + FEE_ROOM)))
        .unwrap();
    let mut spent: Vec<OutPoint> = p.summary().inputs.iter().map(|i| i.outpoint).collect();
    spent.sort();
    let mut want = vec![b, c];
    want.sort();
    assert_eq!(spent, want);
    // Reserved coins are no longer available to coin control.
    let other = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    other.set_source(CoinSource::Outpoints(vec![b])).unwrap();
    assert_eq!(
        send_failure(f.engine.block_on(other.estimate())),
        SendFailure::OutpointUnavailable(b)
    );
    f.engine.block_on(draft.abandon(p)).unwrap();

    // Subtract fee: the recipient pays the fee; external_sent excludes it.
    let mut r = pay(FOREIGN, COIN);
    r.subtract_fee_from_amount = true;
    let draft = f.draft(vec![r]);
    draft.set_source(CoinSource::Outpoints(vec![a])).unwrap();
    let p = f
        .engine
        .block_on(draft.prepare(f.spend_grant(COIN)))
        .unwrap();
    let s = p.summary();
    assert_eq!(s.outputs.len(), 1);
    assert_eq!(s.total_sent, COIN - s.fee);
    assert_eq!(s.external_sent, COIN - s.fee);
    assert_eq!(s.total_debit, COIN);
}

#[test]
fn locked_coins_are_skipped_and_reported() {
    let f = fixture(false);
    let a = f.credit(1, COIN);
    let b = f.credit(2, COIN / 2);
    f.engine
        .block_on(f.session.lock_outpoints(f.wallet, vec![a]))
        .unwrap();
    assert_eq!(
        f.engine
            .block_on(f.session.locked_outpoints(f.wallet))
            .unwrap(),
        vec![a]
    );
    let listed = f
        .engine
        .block_on(f.session.utxos(f.wallet, CoinFilter::default()))
        .unwrap();
    assert_eq!(
        listed.iter().map(|c| c.outpoint).collect::<Vec<_>>(),
        vec![b]
    );
    let all = f
        .engine
        .block_on(f.session.utxos(
            f.wallet,
            CoinFilter {
                include_locked: true,
                ..Default::default()
            },
        ))
        .unwrap();
    assert!(
        all.iter()
            .any(|c| c.outpoint == a && c.user_locked && !c.spendable)
    );
    let max = f
        .engine
        .block_on(f.session.max_spendable(
            f.wallet,
            CoinSource::Any,
            FeeMode::Recommended { target_blocks: 6 },
        ))
        .unwrap();
    assert_eq!(max, COIN / 2);

    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    let p = f
        .engine
        .block_on(draft.prepare(f.spend_grant(10_000_000 + FEE_ROOM)))
        .unwrap();
    assert_eq!(p.summary().inputs[0].outpoint, b);
    f.engine.block_on(draft.abandon(p)).unwrap();
    draft.set_source(CoinSource::Outpoints(vec![a])).unwrap();
    assert_eq!(
        send_failure(f.engine.block_on(draft.estimate())),
        SendFailure::OutpointUnavailable(a)
    );
    // More than the unlocked coins hold.
    draft.set_source(CoinSource::Any).unwrap();
    draft.set_recipients(vec![pay(FOREIGN, COIN)]).unwrap();
    assert_eq!(
        send_failure(f.engine.block_on(draft.estimate())),
        SendFailure::AmountExceedsBalance {
            available: COIN / 2
        }
    );

    f.engine
        .block_on(f.session.unlock_outpoints(f.wallet, vec![a]))
        .unwrap();
    assert!(
        f.engine
            .block_on(f.session.locked_outpoints(f.wallet))
            .unwrap()
            .is_empty()
    );
    let unknown = OutPoint::new(Txid::from_byte_array([9; 32]), 0);
    let r = f
        .engine
        .block_on(f.session.lock_outpoints(f.wallet, vec![unknown]));
    assert!(matches!(r, Err(EngineError::OutpointNotFound(_))), "{r:?}");
}

/// E0-04 §2a.3's F7 mitigation (H6 part 1 in Mode B): the inputs of a
/// tracked `Built` or `Broadcast` asset lock are reserved, for automatic
/// selection, coin control, `max_spendable` and the coin list alike, until
/// the lock reaches a proof, is consumed or is untracked. §12 item 9's
/// "SPV slow to start" shape: SPV never starts here, so no resume pass ran,
/// and the exclusion already holds.
#[test]
fn tracked_asset_lock_inputs_are_not_selectable() {
    use platform_wallet::AssetLockStatus as S;
    let f = fixture(false);
    let a = f.credit(1, COIN);
    let b = f.credit(2, COIN / 2);
    let lock = f.track_lock(50, &[a], Some(S::Built));
    // No pass ran: SPV never started, and a trigger does not start one.
    f.session.leases.request_resume(Some(f.wallet));
    assert!(!f.session.leases.pass_running(f.wallet));
    assert!(!f.session.leases.resumed(f.wallet, lock));

    let max = |source: CoinSource| {
        f.engine
            .block_on(f.session.max_spendable(
                f.wallet,
                source,
                FeeMode::Recommended { target_blocks: 6 },
            ))
            .unwrap()
    };
    let excluded = |status: &str| {
        let coins = f
            .engine
            .block_on(f.session.utxos(
                f.wallet,
                CoinFilter {
                    include_locked: true,
                    ..Default::default()
                },
            ))
            .unwrap();
        let coin = coins.iter().find(|c| c.outpoint == a).unwrap();
        assert!(coin.reserved && !coin.spendable, "{status}: {coin:?}");
        assert!(!coin.user_locked);
        assert_eq!(max(CoinSource::Any), COIN / 2, "{status}");
        // Never picked automatically, even when it alone would do.
        let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
        let p = f
            .engine
            .block_on(draft.prepare(f.spend_grant(10_000_000 + FEE_ROOM)))
            .unwrap();
        assert_eq!(
            p.summary()
                .inputs
                .iter()
                .map(|i| i.outpoint)
                .collect::<Vec<_>>(),
            vec![b],
            "{status}"
        );
        f.engine.block_on(draft.abandon(p)).unwrap();
        let big = f.draft(vec![pay(FOREIGN, COIN * 3 / 4)]);
        assert_eq!(
            send_failure(f.engine.block_on(big.estimate())),
            SendFailure::AmountExceedsBalance {
                available: COIN / 2
            },
            "{status}"
        );
        // Refused when chosen by hand.
        draft.set_source(CoinSource::Outpoints(vec![a])).unwrap();
        assert_eq!(
            send_failure(f.engine.block_on(draft.estimate())),
            SendFailure::OutpointUnavailable(a),
            "{status}"
        );
        assert_eq!(
            send_failure(f.engine.block_on(draft.prepare(f.spend_grant(COIN)))),
            SendFailure::OutpointUnavailable(a),
            "{status}"
        );
    };
    excluded("Built");
    f.track_lock(50, &[a], Some(S::Broadcast));
    excluded("Broadcast");

    let selectable = |status: &str| {
        let coins = f
            .engine
            .block_on(f.session.utxos(f.wallet, CoinFilter::default()))
            .unwrap();
        let coin = coins.iter().find(|c| c.outpoint == a).unwrap();
        assert!(!coin.reserved && coin.spendable, "{status}: {coin:?}");
        assert_eq!(max(CoinSource::Outpoints(vec![a])), COIN, "{status}");
        let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
        draft.set_source(CoinSource::Outpoints(vec![a])).unwrap();
        let p = f
            .engine
            .block_on(draft.prepare(f.spend_grant(10_000_000 + FEE_ROOM)))
            .unwrap();
        assert_eq!(p.summary().inputs[0].outpoint, a, "{status}");
        f.engine.block_on(draft.abandon(p)).unwrap();
    };
    f.track_lock(50, &[a], Some(S::InstantSendLocked));
    selectable("InstantSendLocked");
    f.track_lock(50, &[a], Some(S::ChainLocked));
    selectable("ChainLocked");
    f.track_lock(50, &[a], Some(S::RecoveredFromChain));
    selectable("RecoveredFromChain");
    f.track_lock(50, &[a], Some(S::Consumed));
    selectable("Consumed");
    f.track_lock(50, &[a], Some(S::Built));
    excluded("Built again");
    f.track_lock(50, &[a], None);
    selectable("untracked");
}

/// DEC-179: a `PreparedTx` releases its own claim on its inputs, never the
/// coin: a coin another owner (a registration lock, a CoinJoin session)
/// also holds stays reserved through the abandon and the drop.
#[test]
fn a_prepared_tx_releases_only_its_own_claim() {
    let f = fixture(false);
    let a = f.credit(1, COIN);
    let other = SpendOwner::mixing_session();
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    let prepare = || {
        f.engine
            .block_on(draft.prepare(f.spend_grant(10_000_000 + FEE_ROOM)))
            .unwrap()
    };

    let p = prepare();
    let mine = SpendOwner::Tx(p.summary().txid.parse().unwrap());
    assert_eq!(f.session.spends.held_by(&f.wallet, mine), [a].into());
    f.session.spends.reserve(f.wallet, other, [a]);
    f.engine.block_on(draft.abandon(Arc::clone(&p))).unwrap();
    assert!(f.session.spends.held_by(&f.wallet, mine).is_empty());
    assert_eq!(f.reserved(), vec![a]);
    assert_eq!(
        send_failure(f.engine.block_on(draft.estimate())),
        SendFailure::AmountExceedsBalance { available: 0 }
    );

    f.session.spends.release(&f.wallet, other);
    assert!(f.reserved().is_empty());
    let p = prepare();
    let mine = SpendOwner::Tx(p.summary().txid.parse().unwrap());
    f.session.spends.reserve(f.wallet, other, [a]);
    drop(p);
    // The dropped payment's claim goes after key-wallet's, in the task the
    // drop spawned (#745).
    eventually("the dropped payment's claim goes", || {
        f.session.spends.held_by(&f.wallet, mine).is_empty()
    });
    assert_eq!(f.reserved(), vec![a]);
    f.session.spends.release(&f.wallet, other);
    assert!(f.reserved().is_empty());
}

#[test]
fn broadcast_needs_spv_and_drop_releases() {
    let f = fixture(false);
    let a = f.credit(1, COIN);
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    let p = f
        .engine
        .block_on(draft.prepare(f.spend_grant(10_000_000 + FEE_ROOM)))
        .unwrap();
    let r = f.engine.block_on(draft.broadcast(Arc::clone(&p)));
    assert_eq!(send_failure(r), SendFailure::NoPeers);
    // Never sent: released, and spent for any further broadcast.
    assert!(f.reserved().is_empty());
    f.engine.block_on(draft.abandon(Arc::clone(&p))).unwrap();
    assert_eq!(
        send_failure(f.engine.block_on(draft.broadcast(p))),
        SendFailure::PreparedTxSpent
    );

    // Dropping a pending transaction releases its inputs.
    let p = f
        .engine
        .block_on(draft.prepare(f.spend_grant(10_000_000 + FEE_ROOM)))
        .unwrap();
    assert_eq!(f.reserved(), vec![a]);
    drop(p);
    // Both reservations are released by a task the drop spawned, the
    // engine's after key-wallet's (#745).
    eventually("the dropped payment's claim goes", || {
        f.reserved().is_empty()
    });
    let mut ok = false;
    for _ in 0..50 {
        let d = f.draft(vec![pay(FOREIGN, 10_000_000)]);
        if f.engine.block_on(d.estimate()).is_ok()
            && f.engine
                .block_on(d.prepare(f.spend_grant(10_000_000 + FEE_ROOM)))
                .is_ok()
        {
            ok = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        ok,
        "the dropped transaction's input never became spendable again"
    );
}

#[test]
fn locked_vault_and_validation_errors() {
    let f = fixture(true);
    f.credit(1, COIN);
    f.session.lock_vault_sync().unwrap();
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    assert_eq!(
        send_failure(f.engine.block_on(draft.prepare("g".into()))),
        SendFailure::VaultLocked
    );
    let empty = f.session.new_tx_draft(f.wallet).unwrap();
    assert_eq!(
        send_failure(f.engine.block_on(empty.estimate())),
        SendFailure::NoRecipients
    );
    // QT-051: the CoinJoin source is accepted; the wallet holds no fully
    // mixed coins, so nothing can be paid from it.
    let mixed = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    mixed.set_source(CoinSource::FullyMixedOnly).unwrap();
    assert!(matches!(
        send_failure(f.engine.block_on(mixed.estimate())),
        SendFailure::InsufficientMixedFunds { available: 0 }
    ));
    assert_eq!(
        f.engine
            .block_on(f.session.max_spendable(
                f.wallet,
                CoinSource::FullyMixedOnly,
                FeeMode::PerKb(1_000)
            ))
            .unwrap(),
        0
    );
    // Only the automatic change policy goes with it (change is paid as fee).
    mixed
        .set_change(ChangePolicy::Address(FOREIGN.into()))
        .unwrap();
    assert!(matches!(
        f.engine.block_on(mixed.estimate()),
        Err(EngineError::InvalidArgument(_))
    ));
    assert!(matches!(
        empty.set_change(ChangePolicy::Address("bogus".into())),
        Err(EngineError::Send(SendFailure::InvalidChangeAddress))
    ));
    assert!(matches!(
        empty.set_fee(FeeMode::PerKb(10)),
        Err(EngineError::InvalidArgument(_))
    ));
    let r = f.session.new_tx_draft(WalletId([7; 32]));
    assert!(matches!(r, Err(EngineError::WalletNotFound(_))), "{r:?}");
}

/// Review M4 and M-6 through the send path: a passphrase grant signs on a
/// locked vault and leaves it locked; a grant for another wallet is refused
/// and stays usable for its own wallet.
#[test]
fn passphrase_grant_signs_on_a_locked_vault_and_is_bound_to_its_wallet() {
    let f = fixture(true);
    f.credit(1, COIN);
    f.session.lock_vault_sync().unwrap();
    let vault = f.session.vault();
    let spend = GrantPurpose::Spend {
        max_duffs: 10_000_000 + FEE_ROOM,
    };

    let other = vault
        .authorize(
            spend,
            Some(&[7; 32]),
            Credential::Passphrase(b"pass phrase"),
        )
        .unwrap();
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    assert_eq!(
        send_failure(f.engine.block_on(draft.prepare(other.id.clone()))),
        SendFailure::GrantInvalid
    );

    let grant = vault
        .authorize(
            spend,
            Some(&f.wallet.0),
            Credential::Passphrase(b"pass phrase"),
        )
        .unwrap();
    assert_eq!(vault.lock_state(), dw_vault::LockState::Locked);
    let prepared = f.engine.block_on(draft.prepare(grant.id)).unwrap();
    let tx: Transaction = dashcore::consensus::deserialize(&prepared.raw().unwrap()).unwrap();
    assert!(tx.input.iter().all(|i| i.script_sig.len() > 100));
    assert_eq!(vault.lock_state(), dw_vault::LockState::Locked);
    // The refused grant was not consumed.
    vault
        .check_grant(&other.id, dw_vault::GrantKind::Spend, Some(&[7; 32]))
        .unwrap();
}

#[test]
fn address_book_follows_dash_qt_rules() {
    let f = fixture(false);
    let own = {
        let session = Arc::clone(&f.session);
        let id = f.wallet;
        f.engine
            .block_on(async move {
                let inner = Arc::clone(&session);
                session
                    .on_runtime(async move {
                        let w = inner.wallet(&id).await?;
                        Ok(w.core().next_receive_address_for_account(0).await?)
                    })
                    .await
            })
            .unwrap()
            .to_string()
    };
    let save = |address: &str, label: &str, purpose, replace| {
        f.engine.block_on(f.session.save_address_book_entry(
            f.wallet,
            address.into(),
            label.into(),
            purpose,
            replace,
        ))
    };
    let e = save(FOREIGN, "Alice", BookPurpose::Send, false).unwrap();
    assert_eq!(e.label, "Alice");
    assert!(matches!(
        save(FOREIGN, "Bob", BookPurpose::Send, false),
        Err(EngineError::Labels(LabelsFailure::DuplicateAddress))
    ));
    assert_eq!(
        save(FOREIGN, "Bob", BookPurpose::Send, true).unwrap().label,
        "Bob"
    );
    assert!(matches!(
        save(&own, "mine", BookPurpose::Send, false),
        Err(EngineError::Labels(LabelsFailure::OwnAddress))
    ));
    save(&own, "Savings", BookPurpose::Receive, false).unwrap();
    assert!(matches!(
        save("not an address", "x", BookPurpose::Send, false),
        Err(EngineError::Labels(LabelsFailure::InvalidAddress))
    ));
    let book = f
        .engine
        .block_on(f.session.address_book(f.wallet, None, None))
        .unwrap();
    assert_eq!(
        book.iter().map(|e| e.label.as_str()).collect::<Vec<_>>(),
        vec!["Bob", "Savings"]
    );
    let found = f
        .engine
        .block_on(
            f.session
                .address_book(f.wallet, Some(BookPurpose::Send), Some("b*b".into())),
        )
        .unwrap();
    assert_eq!(found.len(), 1);
    assert!(matches!(
        f.engine
            .block_on(f.session.delete_address_book_entry(f.wallet, own.clone())),
        Err(EngineError::Labels(LabelsFailure::ReceiveEntryNotDeletable))
    ));
    f.engine
        .block_on(
            f.session
                .delete_address_book_entry(f.wallet, FOREIGN.into()),
        )
        .unwrap();
    assert!(matches!(
        f.engine.block_on(
            f.session
                .delete_address_book_entry(f.wallet, FOREIGN.into())
        ),
        Err(EngineError::Labels(LabelsFailure::EntryNotFound))
    ));

    let txid = "ab".repeat(32);
    f.engine
        .block_on(
            f.session
                .set_tx_label(f.wallet, txid.clone(), Some("rent".into())),
        )
        .unwrap();
    assert_eq!(
        f.engine
            .block_on(f.session.tx_label(f.wallet, txid.clone()))
            .unwrap(),
        Some("rent".into())
    );
    f.engine
        .block_on(f.session.set_tx_label(f.wallet, txid.clone(), None))
        .unwrap();
    assert_eq!(
        f.engine
            .block_on(f.session.tx_label(f.wallet, txid))
            .unwrap(),
        None
    );
}

/// Private notes and tax categories (lane F2): stored per wallet, a note
/// trimmed, an import never replacing a stored note, a removed wallet's
/// write refused.
#[test]
fn tx_notes_and_categories_are_kept_per_wallet() {
    use dw_appdb::{NoteImport, TaxCategory};
    let f = fixture(false);
    let s = &f.session;
    let (t1, t2) = ("ab".repeat(32), "cd".repeat(32));
    f.engine
        .block_on(s.set_tx_note(f.wallet, t1.clone(), Some(" lunch ".into())))
        .unwrap();
    f.engine
        .block_on(s.set_tx_tax_category(f.wallet, t1.clone(), Some(TaxCategory::Expense)))
        .unwrap();
    let got = f
        .engine
        .block_on(s.import_tx_notes(
            f.wallet,
            vec![(t1.clone(), "older".into()), (t2.clone(), "gift".into())],
        ))
        .unwrap();
    assert_eq!(got, [NoteImport::Kept, NoteImport::Imported]);
    let rows = f.engine.block_on(s.tx_notes(f.wallet)).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].note.as_deref(), Some("lunch"));
    assert_eq!(rows[0].category, Some(TaxCategory::Expense));
    assert_eq!(rows[1].note.as_deref(), Some("gift"));
    assert!(matches!(
        f.engine
            .block_on(s.set_tx_note(f.wallet, "AB".repeat(32), Some("x".into()))),
        Err(EngineError::InvalidArgument(_))
    ));
    assert!(matches!(
        f.engine.block_on(s.import_tx_notes(
            f.wallet,
            vec![(t2.clone(), "y".repeat(crate::MAX_TX_NOTE_CHARS + 1))]
        )),
        Err(EngineError::InvalidArgument(_))
    ));
}

#[test]
fn close_waits_for_in_flight_prepare_and_broadcast() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.credit(2, COIN);
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    let prepared = f
        .engine
        .block_on(draft.prepare(f.spend_grant(10_000_000 + FEE_ROOM)))
        .unwrap();
    let grant = f.spend_grant(10_000_000 + FEE_ROOM);
    let wallet = {
        let session = Arc::clone(&f.session);
        let inner = Arc::clone(&session);
        let id = f.wallet;
        f.engine
            .block_on(session.on_runtime(async move { inner.wallet(&id).await }))
            .unwrap()
    };
    f.engine.block_on(async {
        // Holding the wallet manager's write lock parks both calls once they
        // are admitted: prepare reading the coins, broadcast (SPV stopped:
        // never sent) releasing key-wallet's reservation.
        let held = wallet.state_mut().await;
        let prepare = tokio::spawn({
            let draft = Arc::clone(&draft);
            async move { draft.prepare(grant).await }
        });
        let broadcast = tokio::spawn({
            let draft = Arc::clone(&draft);
            async move { draft.broadcast(prepared).await }
        });
        tokio::time::sleep(Duration::from_millis(300)).await;

        let mut close = Box::pin(f.engine.close_network(DashNetwork::Regtest));
        assert!(
            tokio::time::timeout(Duration::from_millis(500), &mut close)
                .await
                .is_err(),
            "close finished while a prepare and a broadcast were in flight"
        );
        assert!(!prepare.is_finished() && !broadcast.is_finished());
        drop(held);

        // Both complete against the open session, then the close does.
        let second = prepare.await.unwrap().expect("admitted before the close");
        assert_eq!(send_failure(broadcast.await.unwrap()), SendFailure::NoPeers);
        assert!(close.await.unwrap());
        assert!(!f.session.is_open());
        // Calls after the close are refused.
        assert!(matches!(
            draft.broadcast(second).await,
            Err(EngineError::NetworkNotOpen(_))
        ));
    });
}

#[test]
fn unknown_outcome_stays_reserved_and_rebroadcastable() {
    let f = fixture(false);
    let a = f.credit(1, COIN);
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    let p = f
        .engine
        .block_on(draft.prepare(f.spend_grant(10_000_000 + FEE_ROOM)))
        .unwrap();
    // What a dispatch without an acceptance verdict leaves behind; the
    // regtest suite (test_l1_send.py) drives a real one.
    *p.phase() = Phase::Unknown;

    // A repeat with SPV stopped reaches nobody, but the first dispatch may
    // have: the outcome is still unknown and the coin stays reserved.
    for _ in 0..2 {
        match send_failure(f.engine.block_on(draft.broadcast(Arc::clone(&p)))) {
            SendFailure::BroadcastUnknown { reason } => {
                assert!(reason.contains("SPV"), "{reason}")
            }
            other => panic!("expected broadcast_unknown, got {other:?}"),
        }
        assert_eq!(f.reserved(), vec![a]);
    }
    assert_eq!(
        send_failure(f.engine.block_on(draft.abandon(Arc::clone(&p)))),
        SendFailure::PreparedTxSpent
    );
    // Dropping the handle releases nothing, and selection still skips it.
    drop(p);
    assert_eq!(f.reserved(), vec![a]);
    let other = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    assert_eq!(
        send_failure(f.engine.block_on(other.estimate())),
        SendFailure::AmountExceedsBalance { available: 0 }
    );

    // Once the wallet sees the coin spent, the reservation goes with it.
    f.see_spent(a);
    assert!(f.reserved().is_empty());
    assert!(f.session.spends.snapshot(&f.wallet).is_empty());
}

/// Coin control spends every chosen coin, also one worth less than its own
/// input at the rate.
#[test]
fn coin_control_keeps_a_coin_worth_less_than_its_input() {
    let f = fixture(false);
    let big = f.credit(1, COIN);
    let tiny = f.credit(2, 1_000_000);
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    draft
        .set_source(CoinSource::Outpoints(vec![big, tiny]))
        .unwrap();
    // An input costs 1.48M duffs at this rate.
    draft.set_fee(FeeMode::PerKb(MAX_FEE_PER_KB)).unwrap();
    let estimate = f.engine.block_on(draft.estimate()).unwrap();
    let grant = f.spend_grant(10_000_000 + MAX_TX_FEE);
    let p = f.engine.block_on(draft.prepare(grant)).unwrap();
    let spent: std::collections::HashSet<_> =
        p.summary().inputs.iter().map(|i| i.outpoint).collect();
    assert_eq!(spent, std::collections::HashSet::from([big, tiny]));
    assert_eq!(p.summary().fee, estimate.fee);
}

/// Chosen coins that each barely pay for their own input: the builder covers
/// the payment with one fewer, and what is left over is too small for a
/// change output. Refused before the grant is used.
#[test]
fn a_choice_the_builder_would_not_spend_whole_fails_before_the_grant() {
    let f = fixture(false);
    let coins: Vec<_> = (1..=20).map(|n| f.credit(n, 15_100)).collect();
    let draft = f.draft(vec![pay(FOREIGN, 1_250)]);
    draft.set_source(CoinSource::Outpoints(coins)).unwrap();
    let grant = f.spend_grant(COIN / 10);
    assert!(matches!(
        send_failure(f.engine.block_on(draft.prepare(grant.clone()))),
        SendFailure::OutpointUnavailable(_)
    ));
    assert!(f.reserved().is_empty());
    // The grant was not redeemed: it pays from another coin.
    let big = f.credit(21, COIN);
    draft.set_source(CoinSource::Outpoints(vec![big])).unwrap();
    f.engine.block_on(draft.prepare(grant)).unwrap();
}

/// Max spends every coin at the recommended rate, one worth less than its
/// own input included.
#[test]
fn max_spends_a_wallet_with_a_coin_worth_less_than_its_input() {
    let f = fixture(false);
    let big = f.credit(1, COIN);
    let tiny = f.credit(2, 10_000);
    let max = (f.engine)
        .block_on(f.session.max_spendable(
            f.wallet,
            CoinSource::Any,
            FeeMode::Recommended { target_blocks: 6 },
        ))
        .unwrap();
    assert_eq!(max, COIN + 10_000);
    let draft = f.draft(vec![Recipient {
        subtract_fee_from_amount: true,
        ..pay(FOREIGN, max)
    }]);
    let p = (f.engine)
        .block_on(draft.prepare(f.spend_grant(max)))
        .unwrap();
    let s = p.summary();
    let spent: std::collections::HashSet<_> = s.inputs.iter().map(|i| i.outpoint).collect();
    assert_eq!(spent, std::collections::HashSet::from([big, tiny]));
    assert_eq!((s.fee, s.total_sent), (34_000, max - 34_000));
    assert_eq!(s.outputs.len(), 1);
}

#[test]
fn send_metadata_is_written_only_for_a_sent_payment_and_never_relabels() {
    let f = fixture(false);
    f.credit(1, COIN);
    let own = f.own_address();
    let listed_unlabelled = other_foreign();
    let new = Address::new(
        dashcore::Network::Regtest,
        Payload::PubkeyHash(PubkeyHash::from_byte_array([6; 20])),
    )
    .to_string();
    let save = |address: &str, label: &str, purpose| {
        f.engine
            .block_on(f.session.save_address_book_entry(
                f.wallet,
                address.into(),
                label.into(),
                purpose,
                false,
            ))
            .unwrap();
    };
    save(FOREIGN, "Alice", BookPurpose::Send);
    save(&own, "Savings", BookPurpose::Receive);
    save(&listed_unlabelled, "", BookPurpose::Send);
    let labelled = |address: &str, label: &str| Recipient {
        label: Some(label.into()),
        message: Some("rent".into()),
        ..pay(address, 1_000_000)
    };
    let draft = f.draft(vec![
        labelled(FOREIGN, "Bob"),
        labelled(&own, "Mine"),
        labelled(&listed_unlabelled, "Carol"),
        pay(&new, 1_000_000),
    ]);
    let book = || {
        let mut entries: Vec<(String, String, BookPurpose)> = f
            .engine
            .block_on(f.session.address_book(f.wallet, None, None))
            .unwrap()
            .into_iter()
            .map(|e| (e.address, e.label, e.purpose))
            .collect();
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        entries
    };
    let before = book();

    // Never sent (SPV stopped): nothing is written.
    let p = f
        .engine
        .block_on(draft.prepare(f.spend_grant(3_000_000 + FEE_ROOM)))
        .unwrap();
    assert_eq!(
        send_failure(f.engine.block_on(draft.broadcast(Arc::clone(&p)))),
        SendFailure::NoPeers
    );
    assert_eq!(book(), before);
    let txid = p.summary().txid.clone();
    let message = || {
        f.engine
            .block_on(f.session.tx_message(f.wallet, txid.clone()))
            .unwrap()
    };
    assert_eq!(message(), None);

    // What an accepted (or unknown) broadcast writes.
    f.engine
        .block_on(f.session.record_send_metadata(f.wallet, &p))
        .unwrap();
    let mut want = vec![
        (FOREIGN.to_string(), "Alice".to_string(), BookPurpose::Send),
        (own.clone(), "Savings".to_string(), BookPurpose::Receive),
        (
            listed_unlabelled.clone(),
            "Carol".to_string(),
            BookPurpose::Send,
        ),
        (new.clone(), String::new(), BookPurpose::Send),
    ];
    want.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(book(), want);
    assert_eq!(message().as_deref(), Some("rent\nrent\nrent"));
    // Writing it again (a repeated broadcast) changes nothing.
    f.engine
        .block_on(f.session.record_send_metadata(f.wallet, &p))
        .unwrap();
    assert_eq!(book(), want);
}

#[test]
fn a_draft_kept_out_of_the_address_book_adds_no_entry() {
    let f = fixture(false);
    f.credit(1, COIN);
    let draft = f.draft(vec![Recipient {
        label: Some("Dash DEX".into()),
        message: Some("swap".into()),
        ..pay(FOREIGN, 10_000_000)
    }]);
    draft.keep_out_of_address_book();
    let p = f
        .engine
        .block_on(draft.prepare(f.spend_grant(10_000_000 + FEE_ROOM)))
        .unwrap();
    f.engine
        .block_on(f.session.record_send_metadata(f.wallet, &p))
        .unwrap();
    let book = f
        .engine
        .block_on(f.session.address_book(f.wallet, None, None))
        .unwrap();
    assert!(book.iter().all(|e| e.address != FOREIGN), "{book:?}");
    let txid = p.summary().txid.clone();
    let message = f
        .engine
        .block_on(f.session.tx_message(f.wallet, txid))
        .unwrap();
    assert_eq!(message.as_deref(), Some("swap"));
}

#[test]
fn unlabelled_send_to_another_open_wallet_adds_no_address_book_entry() {
    let f = fixture(false);
    f.credit(1, COIN);
    let second = f
        .engine
        .block_on(f.session.create_wallet(12))
        .unwrap()
        .wallet_id;
    let target = f
        .engine
        .block_on(f.session.current_receive_address(second))
        .unwrap()
        .address;
    let draft = f.draft(vec![Recipient {
        label: None,
        message: Some("Savings transfer".into()),
        ..pay(&target, 10_000_000)
    }]);
    let p = f
        .engine
        .block_on(draft.prepare(f.spend_grant(10_000_000 + FEE_ROOM)))
        .unwrap();
    f.engine
        .block_on(f.session.record_send_metadata(f.wallet, &p))
        .unwrap();
    let book = f
        .engine
        .block_on(f.session.address_book(f.wallet, None, None))
        .unwrap();
    assert!(book.iter().all(|e| e.address != target), "{book:?}");
    let txid = p.summary().txid.clone();
    let message = f
        .engine
        .block_on(f.session.tx_message(f.wallet, txid))
        .unwrap();
    assert_eq!(message.as_deref(), Some("Savings transfer"));
}

/// #263: the payment's metadata is written after the hand-off; a wallet
/// closed by then skips it, and the payment stays sent.
#[test]
fn a_wallet_closed_before_the_payment_metadata_keeps_the_payment_sent() {
    let f = fixture(false);
    f.credit(1, COIN);
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    let p = f
        .engine
        .block_on(draft.prepare(f.spend_grant(10_000_000 + FEE_ROOM)))
        .unwrap();
    f.engine
        .block_on(f.session.unload_wallet(f.wallet))
        .unwrap();
    let recorded = f
        .engine
        .block_on(f.session.record_send_metadata(f.wallet, &p));
    assert!(recorded.is_ok(), "{recorded:?}");
}

#[test]
fn a_wallet_closed_inside_an_accepted_broadcast_keeps_the_payment_sent() {
    struct CloseOnAccept {
        session: Arc<NetworkSession>,
        wallet: WalletId,
        pause: Arc<crate::coins::TestPause>,
        unloaded: Arc<std::sync::Mutex<Option<Result<(), String>>>>,
    }
    impl super::TestBroadcaster for CloseOnAccept {
        fn before_entry(&self) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
            Box::pin(async {})
        }
        fn broadcast(
            &self,
            tx: &Transaction,
            _first: bool,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<
                        Output = Result<dashcore::Txid, platform_wallet::PlatformWalletError>,
                    > + Send,
            >,
        > {
            *self.session.hub.pause_metadata.lock().unwrap() = Some(Arc::clone(&self.pause));
            let (session, wallet, pause, unloaded) = (
                Arc::clone(&self.session),
                self.wallet,
                Arc::clone(&self.pause),
                Arc::clone(&self.unloaded),
            );
            tokio::spawn(async move {
                let unload = async {
                    while !pause.reached.load(std::sync::atomic::Ordering::SeqCst) {
                        tokio::time::sleep(Duration::from_millis(5)).await;
                    }
                    session.unload_wallet(wallet).await
                };
                let result = tokio::time::timeout(Duration::from_secs(60), unload).await;
                *unloaded.lock().unwrap() = Some(match result {
                    Ok(r) => r.map_err(|e| e.to_string()),
                    Err(_) => Err("the unload timed out".into()),
                });
                pause.release.notify_one();
            });
            let txid = tx.txid();
            Box::pin(async move { Ok(txid) })
        }
    }

    let f = fixture(false);
    f.credit(1, COIN);
    let draft = f.draft(vec![Recipient {
        label: Some("Bob".into()),
        message: Some("rent".into()),
        ..pay(FOREIGN, 10_000_000)
    }]);
    let unloaded = Arc::new(std::sync::Mutex::new(None));
    *draft.broadcaster.lock().unwrap() = Some(Arc::new(CloseOnAccept {
        session: Arc::clone(&f.session),
        wallet: f.wallet,
        pause: Arc::new(crate::coins::TestPause::default()),
        unloaded: Arc::clone(&unloaded),
    }));
    let p = f
        .engine
        .block_on(draft.prepare(f.spend_grant(10_000_000 + FEE_ROOM)))
        .unwrap();
    let txid = p.summary.txid.clone();
    let sent = f.engine.block_on(draft.broadcast(p)).unwrap();
    assert_eq!(sent.txid, txid);
    assert_eq!(*unloaded.lock().unwrap(), Some(Ok(())));
    assert!(matches!(
        f.engine.block_on(f.session.wallet(&f.wallet)),
        Err(EngineError::WalletNotFound(_))
    ));
    let appdb = Arc::clone(&f.session.live().unwrap().appdb);
    let marks = crate::tx_actions::load_sent(&appdb, f.wallet).0;
    assert!(
        marks.keys().any(|t| t.to_string() == txid),
        "the sent mark survives"
    );
    let w = f.wallet.to_string();
    assert_eq!(appdb.tx_message(&w, &txid).unwrap(), None);
    assert!(appdb.book_entry(&w, FOREIGN).unwrap().is_none());
}

/// A wallet closed between a PSBT broadcast's lookup of it and its
/// ownership read refuses the broadcast with `WalletNotFound`: nothing is
/// sent, and offline it is not mistaken for `NoPeers`.
#[test]
fn a_wallet_closed_after_its_psbt_broadcast_lookup_refuses_it() {
    use std::str::FromStr;
    let f = fixture(false);
    let prev = f.credit_with_prev(108, COIN);
    let unsigned = Transaction {
        version: 2,
        lock_time: 0,
        input: vec![dashcore::TxIn {
            previous_output: OutPoint::new(prev.txid(), 0),
            ..Default::default()
        }],
        output: vec![TxOut {
            value: COIN - 1_000,
            script_pubkey: dashcore::Address::from_str(FOREIGN)
                .unwrap()
                .assume_checked()
                .script_pubkey(),
        }],
        special_transaction_payload: None,
    };
    let mut psbt = dw_psbt::PartiallySignedTransaction::from_unsigned_tx(unsigned).unwrap();
    psbt.inputs[0].non_witness_utxo = Some(prev);
    let signed = f.sign_psbt(&psbt, f.spend_grant(COIN)).unwrap();
    let pause = Arc::new(crate::coins::TestPause::default());
    *f.session.coin_fences.pause_ownership.lock().unwrap() = Some(Arc::clone(&pause));
    let s = Arc::clone(&f.session);
    let broadcast = f
        .session
        .rt
        .spawn(async move { s.broadcast_psbt(signed).await });
    assert!(pause.wait_reached(Duration::from_secs(60)), "the lookup");
    f.engine
        .block_on(async {
            tokio::time::timeout(Duration::from_secs(60), f.session.unload_wallet(f.wallet)).await
        })
        .expect("the unload waited for the broadcast")
        .unwrap();
    pause.release.notify_one();
    let sent = f.engine.block_on(broadcast).unwrap();
    assert!(
        matches!(sent, Err(EngineError::WalletNotFound(_))),
        "{sent:?}"
    );
}

// ---- PSBT signing caps (review H1) ----

impl Fixture {
    /// Credits a confirmed coin of `value` to a fresh receive address and
    /// returns the transaction that created it (output 0), so a PSBT can
    /// carry it as the verified `non_witness_utxo`.
    fn credit_with_prev(&self, seed: u8, value: u64) -> Transaction {
        let session = Arc::clone(&self.session);
        let id = self.wallet;
        let inner = Arc::clone(&session);
        self.engine.block_on(async move {
            session
                .on_runtime(async move {
                    let wallet = inner.wallet(&id).await?;
                    let address = wallet.core().next_receive_address_for_account(0).await?;
                    let prev = Transaction {
                        version: 2,
                        lock_time: 0,
                        input: vec![dashcore::TxIn {
                            previous_output: OutPoint::new(Txid::from_byte_array([seed; 32]), 0),
                            script_sig: dashcore::ScriptBuf::new(),
                            sequence: u32::MAX,
                            witness: dashcore::Witness::default(),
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
                    let mut state = wallet.state_mut().await;
                    state
                        .core_wallet
                        .accounts
                        .standard_bip44_accounts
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

    fn remember_previous(&self, prev: Transaction) {
        self.session.hub.history.with_wallet(self.wallet, |h| {
            h.txs.insert(
                prev.txid(),
                crate::history::TxEntry {
                    tx: prev,
                    context: key_wallet::transaction_checking::TransactionContext::Mempool,
                    instant_locked: false,
                    first_seen: None,
                    own_inputs: Default::default(),
                    abandoned: false,
                },
            )
        });
    }

    fn sign_psbt(
        &self,
        psbt: &dw_psbt::PartiallySignedTransaction,
        grant: String,
    ) -> Result<dw_psbt::PartiallySignedTransaction, EngineError> {
        self.engine
            .block_on(self.session.sign_psbt(self.wallet, psbt.clone(), grant))
    }
}

fn script_of(address: &str) -> dashcore::ScriptBuf {
    Address::from_str(address)
        .unwrap()
        .assume_checked()
        .script_pubkey()
}

/// An unsigned PSBT spending output 0 of `prev` (its `non_witness_utxo`),
/// paying `outputs` (address, amount).
fn psbt_spending(
    prev: &Transaction,
    outputs: &[(&str, u64)],
) -> dw_psbt::PartiallySignedTransaction {
    let tx = Transaction {
        version: 2,
        lock_time: 0,
        input: vec![dashcore::TxIn {
            previous_output: OutPoint::new(prev.txid(), 0),
            script_sig: dashcore::ScriptBuf::new(),
            sequence: u32::MAX,
            witness: dashcore::Witness::default(),
        }],
        output: outputs
            .iter()
            .map(|(a, v)| TxOut {
                value: *v,
                script_pubkey: script_of(a),
            })
            .collect(),
        special_transaction_payload: None,
    };
    let mut psbt = dw_psbt::PartiallySignedTransaction::from_unsigned_tx(tx).unwrap();
    psbt.inputs[0].non_witness_utxo = Some(prev.clone());
    psbt
}

fn psbt_failure<T: std::fmt::Debug>(r: Result<T, EngineError>) -> PsbtFailure {
    match r {
        Err(EngineError::Psbt(f)) => f,
        other => panic!("expected a PSBT failure, got {other:?}"),
    }
}

/// MG-05 D19 (review r1 F2): a DashPay contact's address is not the
/// wallet's in a PSBT either. An output paying it gets no derivation
/// record (this wallet's fingerprint on the contact's key), and an input
/// spending from it is not reported signable.
#[test]
fn psbt_a_contacts_address_is_not_the_wallets() {
    let f = fixture(false);
    let own = Address::from_str(&f.own_address())
        .unwrap()
        .assume_checked();
    let session = Arc::clone(&f.session);
    let id = f.wallet;
    let inner = Arc::clone(&session);
    let (contact, derivations) = f
        .engine
        .block_on(session.on_runtime(async move {
            let wallet = inner.wallet(&id).await?;
            let mut state = wallet.state_mut().await;
            let info = &mut state.core_wallet;
            let contact = crate::coins::insert_contact_account(info, id.0);
            let fp = Some(key_wallet::bip32::Fingerprint::default());
            let derivation = |a| super::psbt::derivation_of(info, a, fp).is_some();
            let derivations = (derivation(&contact), derivation(&own));
            Ok::<_, EngineError>((contact, derivations))
        }))
        .unwrap();
    assert_eq!(derivations, (false, true), "(contact, own)");

    let prev = Transaction {
        version: 2,
        lock_time: 0,
        input: vec![dashcore::TxIn {
            previous_output: OutPoint::new(Txid::from_byte_array([9; 32]), 0),
            script_sig: dashcore::ScriptBuf::new(),
            sequence: u32::MAX,
            witness: dashcore::Witness::default(),
        }],
        output: vec![TxOut {
            value: COIN,
            script_pubkey: contact.script_pubkey(),
        }],
        special_transaction_payload: None,
    };
    let psbt = psbt_spending(
        &prev,
        &[(FOREIGN, COIN / 2), (&contact.to_string(), COIN / 4)],
    );
    let a = f
        .engine
        .block_on(f.session.analyze_psbt(Some(f.wallet), psbt))
        .unwrap();
    assert_eq!(a.signability, PsbtSignability::NoMatchingKeys);
    assert!(a.outputs.iter().all(|o| !o.is_mine), "{:?}", a.outputs);
    // The same PSBT from a coin of the wallet's own can be signed.
    let mine = f.credit_with_prev(1, COIN);
    let psbt = psbt_spending(&mine, &[(&contact.to_string(), COIN / 2)]);
    let a = f
        .engine
        .block_on(f.session.analyze_psbt(Some(f.wallet), psbt))
        .unwrap();
    assert_eq!(a.signability, PsbtSignability::CanSign);
}

/// MG-04 D50 (validator r1 m-1): a coin paid to one of the wallet's ProTx
/// owner or voting keys is not the wallet's to sign in a PSBT, so a PSBT spending it
/// is reported unsignable and leaves that input unsigned, as another
/// wallet's would be, instead of failing at the vault.
#[test]
fn psbt_an_owner_or_voting_keys_coin_is_not_signed() {
    use crate::masternode_keys::MasternodeKeyRole::{Owner, Voting};
    for role in [Owner, Voting] {
        let f = fixture(false);
        let address = f
            .engine
            .block_on(f.session.derive_masternode_keys(f.wallet, role, 0, 1))
            .unwrap()
            .remove(0)
            .address
            .unwrap();
        let prev = Transaction {
            version: 2,
            lock_time: 0,
            input: vec![dashcore::TxIn {
                previous_output: OutPoint::new(Txid::from_byte_array([8; 32]), 0),
                script_sig: dashcore::ScriptBuf::new(),
                sequence: u32::MAX,
                witness: dashcore::Witness::default(),
            }],
            output: vec![TxOut {
                value: COIN,
                script_pubkey: script_of(&address),
            }],
            special_transaction_payload: None,
        };
        let psbt = psbt_spending(&prev, &[(FOREIGN, COIN - 10_000)]);
        let a = f
            .engine
            .block_on(f.session.analyze_psbt(Some(f.wallet), psbt.clone()))
            .unwrap();
        assert_eq!(a.signability, PsbtSignability::NoMatchingKeys);
        let signed = f.sign_psbt(&psbt, f.spend_grant(COIN)).unwrap();
        assert!(signed.inputs[0].partial_sigs.is_empty());
    }
}

/// MG-04 D55 (review r2 m-1): a payment to one of the wallet's own
/// provider-key addresses (owner, voting) leaves its funds: key-wallet
/// tracks no coin there and the wallet signs none at an owner key. So the
/// grant caps it, as a recipient or as custom change; the send and a PSBT
/// show it going out, an unsigned PSBT records no derivation for it, and
/// the address book takes it as a Send entry only.
#[test]
fn a_payment_to_an_own_provider_key_leaves_the_wallet() {
    use crate::masternode_keys::MasternodeKeyRole::{Owner, Voting};
    let f = fixture(false);
    let key = |role| {
        f.engine
            .block_on(f.session.derive_masternode_keys(f.wallet, role, 0, 1))
            .unwrap()
            .remove(0)
            .address
            .unwrap()
    };
    let (owner, voting) = (key(Owner), key(Voting));
    let session = Arc::clone(&f.session);
    let (id, inner) = (f.wallet, Arc::clone(&session));
    let (o, v) = (owner.clone(), voting.clone());
    let listed = f
        .engine
        .block_on(session.on_runtime(async move {
            let wallet = inner.wallet(&id).await?;
            let state = wallet.state().await;
            let fp = Some(key_wallet::bip32::Fingerprint::default());
            let seen = |a: &str| {
                let a = Address::from_str(a).unwrap().assume_checked();
                let owned = crate::coins::wallet_owns(&state.core_wallet, &a);
                let derived = super::psbt::derivation_of(&state.core_wallet, &a, fp).is_some();
                (owned, derived)
            };
            Ok::<_, EngineError>((seen(&o), seen(&v)))
        }))
        .unwrap();
    assert_eq!(
        listed,
        ((true, false), (true, false)),
        "the wallet lists both keys; no derivation record for either"
    );

    f.credit(1, COIN);
    let draft = f.draft(vec![pay(&owner, 30_000_000), pay(&voting, 20_000_000)]);
    let fee = f.engine.block_on(draft.estimate()).unwrap().fee;
    let r = f.engine.block_on(draft.prepare(f.spend_grant(fee)));
    assert_eq!(
        send_failure(r),
        SendFailure::GrantExceeded {
            max_duffs: fee,
            outflow: 50_000_000 + fee
        }
    );
    let p = f
        .engine
        .block_on(draft.prepare(f.spend_grant(50_000_000 + fee)))
        .unwrap();
    let s = p.summary();
    assert_eq!(s.external_sent, 50_000_000);
    let paid: Vec<_> = s.outputs.iter().filter(|o| !o.is_change).collect();
    assert_eq!(paid.len(), 2);
    assert!(paid.iter().all(|o| !o.is_mine), "{paid:?}");

    // Custom change to the owner key leaves the wallet too.
    f.credit(3, COIN);
    let draft = f.draft(vec![pay(FOREIGN, 30_000_000)]);
    draft
        .set_change(ChangePolicy::Address(owner.clone()))
        .unwrap();
    let estimate = f.engine.block_on(draft.estimate()).unwrap();
    let r = f
        .engine
        .block_on(draft.prepare(f.spend_grant(30_000_000 + estimate.fee)));
    assert_eq!(
        send_failure(r),
        SendFailure::GrantExceeded {
            max_duffs: 30_000_000 + estimate.fee,
            outflow: COIN
        }
    );

    // The address book: a Send entry, never a Receive one.
    let save = |purpose| {
        f.engine.block_on(f.session.save_address_book_entry(
            f.wallet,
            owner.clone(),
            "owner".into(),
            purpose,
            false,
        ))
    };
    let r = save(dw_appdb::BookPurpose::Receive);
    assert!(matches!(r, Err(EngineError::InvalidArgument(_))), "{r:?}");
    save(dw_appdb::BookPurpose::Send).unwrap();

    let prev = f.credit_with_prev(2, COIN);
    let psbt = psbt_spending(&prev, &[(&owner, COIN / 2), (&voting, COIN / 2 - 10_000)]);
    let a = f
        .engine
        .block_on(f.session.analyze_psbt(Some(f.wallet), psbt.clone()))
        .unwrap();
    assert!(a.outputs.iter().all(|o| !o.is_mine), "{:?}", a.outputs);
    assert_eq!(a.external_sent, Some(COIN - 10_000));
    assert_eq!(
        psbt_failure(f.sign_psbt(&psbt, f.spend_grant(COIN / 2))),
        PsbtFailure::GrantExceeded {
            max_duffs: COIN / 2
        }
    );
}

/// MG-04 D55 (review r3 m-1), across every account the wallet derives: a
/// payment to any keys-only account's address (identity, asset-lock,
/// provider) leaves the wallet, so a fee-only grant refuses it; one to a
/// funds account's address (BIP44/BIP32, CoinJoin, DashPay receiving) stays,
/// so the same grant takes it and the output shows as the wallet's.
#[test]
fn only_a_funds_account_keeps_a_payment_in_the_wallet() {
    use key_wallet::account::AccountType;
    use key_wallet::bip32::{ExtendedPrivKey, ExtendedPubKey};
    let f = fixture(false);
    let (id, inner) = (f.wallet, Arc::clone(&f.session));
    let accounts = f
        .engine
        .block_on(f.session.on_runtime(async move {
            let wallet = inner.wallet(&id).await?;
            // The fixture derives no DashPay account: add a receiving one
            // (a contact pays the wallet there).
            let network = dashcore::Network::Regtest;
            let master = ExtendedPrivKey::new_master(network, &[7; 32]).unwrap();
            let receiving = key_wallet::managed_account::ManagedCoreFundsAccount::from_account(
                &key_wallet::Account {
                    parent_wallet_id: None,
                    account_type: AccountType::DashpayReceivingFunds {
                        index: key_wallet::ChildIndex::ZERO,
                        user_identity_id: [1; 32],
                        friend_identity_id: [2; 32],
                    },
                    network,
                    account_xpub: ExtendedPubKey::from_priv(&master),
                    is_watch_only: true,
                },
            )
            .unwrap();
            (wallet.state_mut().await.core_wallet.accounts)
                .insert_funds_bearing_account(receiving)
                .unwrap();
            let state = wallet.state().await;
            let mut accounts = Vec::new();
            for account in state.core_wallet.all_managed_accounts() {
                let ty = account.managed_account_type();
                if ty.is_contact_owned() {
                    continue;
                }
                // The variant's name without its `Keys` suffix: the
                // operator-signing guard (dw-protx `no_operator_signing`)
                // refuses the provider operator variant's full name here.
                let name = format!("{ty:?}");
                let name = name.split([' ', '{', '(']).next().unwrap();
                let name = name.trim_end_matches("Keys").to_string();
                let address = ty
                    .address_pools()
                    .into_iter()
                    .flat_map(|pool| pool.addresses().values())
                    .map(|info| info.address.clone())
                    .next()
                    .unwrap_or_else(|| panic!("{name} has no address"));
                assert!(
                    crate::coins::wallet_owns(&state.core_wallet, &address),
                    "{name}"
                );
                let funds = crate::coins::wallet_funds_address(&state.core_wallet, &address);
                accounts.push((name, address.to_string(), funds));
            }
            Ok::<_, EngineError>(accounts)
        }))
        .unwrap();
    let names = |funds: bool| {
        let mut n: Vec<_> = accounts
            .iter()
            .filter(|(_, _, f)| *f == funds)
            .map(|(name, _, _)| name.as_str())
            .collect();
        n.sort_unstable();
        n.dedup();
        n
    };
    assert_eq!(
        names(false),
        [
            "AssetLockAddressTopUp",
            "AssetLockShieldedAddressTopUp",
            "IdentityInvitation",
            "IdentityRegistration",
            "IdentityTopUpNotBoundToIdentity",
            "ProviderOperator",
            "ProviderOwner",
            "ProviderPlatform",
            "ProviderVoting",
        ]
    );
    assert_eq!(
        names(true),
        ["CoinJoin", "DashpayReceivingFunds", "Standard"]
    );

    for (seed, (name, address, funds)) in (10u8..).zip(&accounts) {
        f.credit(seed, COIN);
        let draft = f.draft(vec![pay(address, 10_000_000)]);
        let fee = f.engine.block_on(draft.estimate()).unwrap().fee;
        let r = f.engine.block_on(draft.prepare(f.spend_grant(fee)));
        if *funds {
            let p = r.unwrap_or_else(|e| panic!("{name}: a self-transfer is capped: {e:?}"));
            let s = p.summary();
            assert_eq!(s.external_sent, 0, "{name}");
            assert!(
                s.outputs.iter().all(|o| o.is_mine),
                "{name}: {:?}",
                s.outputs
            );
            // A dropped payment frees its coin in key-wallet from a task the
            // drop spawns; abandoning waits for it, so the next account's
            // payment finds every coin free.
            f.engine.block_on(draft.abandon(p)).unwrap();
        } else {
            assert_eq!(
                send_failure(r),
                SendFailure::GrantExceeded {
                    max_duffs: fee,
                    outflow: 10_000_000 + fee
                },
                "{name}"
            );
        }
    }
}

/// MG-05 r2 N2: the same claim through `create_unsigned` itself: a draft
/// paying a contact's address gets no derivation record for that output,
/// while its own input and change get theirs.
#[test]
fn psbt_create_unsigned_records_no_derivation_for_a_contacts_address() {
    let f = fixture(false);
    let session = Arc::clone(&f.session);
    let id = f.wallet;
    let inner = Arc::clone(&session);
    let contact = f
        .engine
        .block_on(session.on_runtime(async move {
            let wallet = inner.wallet(&id).await?;
            let mut state = wallet.state_mut().await;
            Ok::<_, EngineError>(crate::coins::insert_contact_account(
                &mut state.core_wallet,
                id.0,
            ))
        }))
        .unwrap();
    let prev = f.credit_with_prev(1, COIN);
    f.remember_previous(prev.clone());
    (f.session.live().unwrap().appdb)
        .set_setting(
            &f.wallet.to_string(),
            super::psbt::FINGERPRINT_SETTING,
            Some("01020304"),
        )
        .unwrap();
    let d = f.draft(vec![pay(&contact.to_string(), COIN / 2)]);
    let psbt = f.engine.block_on(d.create_unsigned()).unwrap();
    let to_contact = contact.script_pubkey();
    let tx = &psbt.unsigned_tx;
    assert_eq!(tx.output.len(), 2, "the payment and change");
    for (o, out) in tx.output.iter().zip(&psbt.outputs) {
        assert_eq!(
            out.bip32_derivation.is_empty(),
            o.script_pubkey == to_contact,
            "{o:?}"
        );
    }
    assert!(!psbt.inputs[0].bip32_derivation.is_empty());
}

/// Before H1 the cap covered only the outputs to others, so a PSBT could
/// burn the rest of a coin as fee under a small grant.
#[test]
fn psbt_signing_caps_the_wallet_outflow_including_the_fee() {
    let f = fixture(false);
    let prev = f.credit_with_prev(1, COIN);
    let change = f.own_address();
    // 0.5 to someone else, 0.45 back, 0.05 DASH fee (under MAX_TX_FEE).
    let psbt = psbt_spending(&prev, &[(FOREIGN, COIN / 2), (&change, 45_000_000)]);
    let a = f
        .engine
        .block_on(f.session.analyze_psbt(Some(f.wallet), psbt.clone()))
        .unwrap();
    assert_eq!(a.external_sent, Some(COIN / 2));
    assert_eq!(a.fee, Some(5_000_000));
    assert_eq!(a.total, Some(55_000_000));
    // A grant covering only the external outputs is not enough.
    assert_eq!(
        psbt_failure(f.sign_psbt(&psbt, f.spend_grant(COIN / 2))),
        PsbtFailure::GrantExceeded {
            max_duffs: COIN / 2
        }
    );
    let signed = f.sign_psbt(&psbt, f.spend_grant(55_000_000)).unwrap();
    assert_eq!(signed.inputs[0].partial_sigs.len(), 1);

    // Burning the coin as fee is refused whatever the grant.
    let burn = psbt_spending(&prev, &[(FOREIGN, COIN / 100)]);
    assert_eq!(
        psbt_failure(f.sign_psbt(&burn, f.spend_grant(COIN))),
        PsbtFailure::AbsurdFee {
            fee: COIN - COIN / 100
        }
    );
    // The refusal came before the grant was redeemed.
    let grant = f.spend_grant(COIN);
    psbt_failure(f.sign_psbt(&burn, grant.clone()));
    f.session
        .vault()
        .check_grant(&grant, dw_vault::GrantKind::Spend, Some(&f.wallet.0))
        .unwrap();
}

/// U-05 D40: the analysis names the payment by its unsigned txid, which
/// signatures and extra PSBT fields leave alone and another payment changes.
#[test]
fn psbt_analysis_names_the_unsigned_transaction() {
    let f = fixture(false);
    let prev = f.credit_with_prev(1, COIN);
    let change = f.own_address();
    let psbt = psbt_spending(&prev, &[(FOREIGN, COIN / 2), (&change, 45_000_000)]);
    let analyze = |p: &dw_psbt::PartiallySignedTransaction| {
        f.engine
            .block_on(f.session.analyze_psbt(Some(f.wallet), p.clone()))
            .unwrap()
            .unsigned_txid
    };
    let txid = analyze(&psbt);
    assert_eq!(txid, psbt.unsigned_tx.txid());

    let mut annotated = psbt.clone();
    annotated.unknown.insert(
        dw_psbt::psbt::raw::Key {
            type_value: 0xf0,
            key: vec![1, 2, 3],
        },
        vec![9],
    );
    assert_eq!(analyze(&annotated), txid);
    let signed = f.sign_psbt(&psbt, f.spend_grant(55_000_000)).unwrap();
    assert_eq!(analyze(&signed), txid);
    // No wallet: the same name.
    let unloaded = f
        .engine
        .block_on(f.session.analyze_psbt(None, signed))
        .unwrap();
    assert_eq!(unloaded.unsigned_txid, txid);

    let other = psbt_spending(&prev, &[(FOREIGN, COIN / 2), (&change, 44_000_000)]);
    assert_ne!(analyze(&other), txid);
}

/// `witness_utxo` (no segwit on Dash; nothing commits to its value) never
/// stands in for the previous transaction: the fee is unknown and nothing
/// is signed.
#[test]
fn psbt_witness_only_inputs_are_refused() {
    let f = fixture(false);
    let prev = f.credit_with_prev(1, COIN);
    let mut psbt = psbt_spending(&prev, &[(FOREIGN, COIN / 100)]);
    // Claims our script with a small value, so the fee would look normal.
    psbt.inputs[0].witness_utxo = Some(TxOut {
        value: COIN / 100 + 1_000,
        script_pubkey: prev.output[0].script_pubkey.clone(),
    });
    psbt.inputs[0].non_witness_utxo = None;
    let a = f
        .engine
        .block_on(f.session.analyze_psbt(Some(f.wallet), psbt.clone()))
        .unwrap();
    assert_eq!(a.fee, None);
    assert_eq!(a.total, None);
    assert_eq!(a.signability, PsbtSignability::NoMatchingKeys);
    assert_eq!(
        psbt_failure(f.sign_psbt(&psbt, f.spend_grant(COIN * 2))),
        PsbtFailure::FeeUnknown
    );

    // A second, verified input of ours does not make the unknown one count.
    let other = f.credit_with_prev(2, COIN);
    let mut two = psbt_spending(&other, &[(FOREIGN, COIN / 100)]);
    two.unsigned_tx
        .input
        .push(psbt.unsigned_tx.input[0].clone());
    two.inputs.push(psbt.inputs[0].clone());
    assert_eq!(
        psbt_failure(f.sign_psbt(&two, f.spend_grant(COIN * 2))),
        PsbtFailure::FeeUnknown
    );
}

/// IOS-016 end to end: a quick-unlock grant (0.5 DASH limit) signs a PSBT
/// whose outflow, fee included, is under the limit and is refused above it
/// even when the outputs to others alone are under it.
#[test]
fn psbt_quick_unlock_grant_is_capped_by_the_outflow() {
    let f = fixture(true);
    let prev = f.credit_with_prev(1, COIN);
    let change = f.own_address();
    let vault = f.session.vault();
    let change_grant = vault
        .authorize(
            GrantPurpose::ChangeCredential,
            None,
            Credential::Passphrase(b"pass phrase"),
        )
        .unwrap();
    let key = vault.enroll_quick_unlock(&change_grant.id).unwrap();
    f.session.lock_vault_sync().unwrap();
    let limit = dw_vault::DEFAULT_QUICK_UNLOCK_SPEND_LIMIT;
    assert_eq!(limit, COIN / 2);
    let quick = || {
        vault
            .authorize(
                GrantPurpose::Spend { max_duffs: limit },
                Some(&f.wallet.0),
                Credential::QuickUnlock(&key),
            )
            .unwrap()
            .id
    };

    // 0.48 out + 0.03 fee = 0.51 DASH leaves the wallet.
    let over = psbt_spending(&prev, &[(FOREIGN, 48_000_000), (&change, 49_000_000)]);
    assert_eq!(
        psbt_failure(f.sign_psbt(&over, quick())),
        PsbtFailure::GrantExceeded { max_duffs: limit }
    );
    // 0.4 out + 0.001 fee.
    let under = psbt_spending(&prev, &[(FOREIGN, 40_000_000), (&change, 59_900_000)]);
    let mut signed = f.sign_psbt(&under, quick()).unwrap();
    assert!(dw_psbt::finalize(&mut signed));
    assert_eq!(vault.lock_state(), dw_vault::LockState::Locked);
}

/// Fix-review L4: the quick-unlock spending limit caps what leaves the
/// wallet in Send as it does in `sign_psbt`, fee included: a payment of
/// exactly the limit is refused, the limit minus the fee goes through.
#[test]
#[allow(non_snake_case)]
fn test_IOS_016_send_quick_unlock_limit_includes_the_fee() {
    let f = fixture(true);
    f.credit(1, COIN);
    let vault = f.session.vault();
    let change_grant = vault
        .authorize(
            GrantPurpose::ChangeCredential,
            None,
            Credential::Passphrase(b"pass phrase"),
        )
        .unwrap();
    let key = vault.enroll_quick_unlock(&change_grant.id).unwrap();
    f.session.lock_vault_sync().unwrap();
    let limit = dw_vault::DEFAULT_QUICK_UNLOCK_SPEND_LIMIT;
    let quick = || {
        vault
            .authorize(
                GrantPurpose::Spend { max_duffs: limit },
                Some(&f.wallet.0),
                Credential::QuickUnlock(&key),
            )
            .unwrap()
            .id
    };

    let over = f.draft(vec![pay(FOREIGN, limit)]);
    let fee = f.engine.block_on(over.estimate()).unwrap().fee;
    assert!(fee > 0);
    assert_eq!(
        send_failure(f.engine.block_on(over.prepare(quick()))),
        SendFailure::GrantExceeded {
            max_duffs: limit,
            outflow: limit + fee
        }
    );
    let under = f.draft(vec![pay(FOREIGN, limit - fee)]);
    assert_eq!(f.engine.block_on(under.estimate()).unwrap().fee, fee);
    let p = f.engine.block_on(under.prepare(quick())).unwrap();
    assert_eq!(p.summary().total_debit, limit);
    assert_eq!(vault.lock_state(), dw_vault::LockState::Locked);
}

// --- The coin fence (E0-04 §2a.6, `coins.rs`) ------------------------------

/// Waits for `f`, up to 30 s: a busy machine can take more than 5.
fn eventually(what: &str, mut f: impl FnMut() -> bool) {
    for _ in 0..1_500 {
        if f() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("timed out waiting for {what}");
}

/// A coin locked after a prepare read the coins is not signed by it: the
/// lock waits for the prepare's fence, which is held from the coin read
/// through the signing and the reservation, and the signed inputs are the
/// read's. Locked first, the coin is never selected or chosen.
#[test]
fn a_coin_locked_after_prepare_read_the_coins_is_not_signed_by_it() {
    let f = fixture(false);
    let a = f.credit(1, COIN);
    let b = f.credit(2, COIN / 2);
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    draft.set_source(CoinSource::Outpoints(vec![a])).unwrap();
    let pause = Arc::new(crate::coins::TestPause::default());
    *f.session.coin_fences.pause_prepare.lock().unwrap() = Some(Arc::clone(&pause));
    let grant = f.spend_grant(10_000_000 + FEE_ROOM);
    let prepare = f.session.rt.spawn({
        let draft = Arc::clone(&draft);
        async move { draft.prepare(grant).await }
    });
    eventually("the prepare's pause", || {
        pause.reached.load(std::sync::atomic::Ordering::SeqCst)
    });
    let lock = f.session.rt.spawn({
        let s = Arc::clone(&f.session);
        let w = f.wallet;
        async move { s.lock_outpoints(w, vec![a]).await }
    });
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        !lock.is_finished(),
        "the lock waits for the prepare's fence"
    );
    // Read without the fence (the coin list would wait for it).
    assert!(
        f.session.spends.snapshot(&f.wallet).is_empty(),
        "nothing reserved yet"
    );
    pause.release.notify_one();
    let prepared = f.engine.block_on(prepare).unwrap().unwrap();
    f.engine.block_on(lock).unwrap().unwrap();
    assert_eq!(
        prepared
            .summary()
            .inputs
            .iter()
            .map(|i| i.outpoint)
            .collect::<Vec<_>>(),
        vec![a],
        "the inputs of the coin read"
    );
    let raw = prepared.raw().unwrap();
    let tx: Transaction = dashcore::consensus::deserialize(&raw).unwrap();
    assert_eq!(
        tx.input
            .iter()
            .map(|i| i.previous_output)
            .collect::<Vec<_>>(),
        vec![a]
    );
    assert_eq!(f.reserved(), vec![a], "reserved before the lock returned");
    f.engine.block_on(draft.abandon(prepared)).unwrap();

    // The reverse order: locked first, neither chosen nor selected.
    f.engine
        .block_on(f.session.lock_outpoints(f.wallet, vec![b]))
        .unwrap();
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    draft.set_source(CoinSource::Outpoints(vec![b])).unwrap();
    assert_eq!(
        send_failure(
            f.engine
                .block_on(draft.prepare(f.spend_grant(10_000_000 + FEE_ROOM)))
        ),
        SendFailure::OutpointUnavailable(b)
    );
    draft.set_source(CoinSource::Any).unwrap();
    assert!(matches!(
        send_failure(
            f.engine
                .block_on(draft.prepare(f.spend_grant(10_000_000 + FEE_ROOM)))
        ),
        SendFailure::AmountExceedsBalance { available: 0 }
    ));
}

/// A held coin fence stalls nothing that does not read the wallet's
/// coins: the CoinJoin status refresh skips the wallet (its cached status
/// stays), and locking the vault and unloading the wallet finish; the
/// unloaded wallet's held fence is kept until released (`coins.rs`).
#[test]
fn a_held_coin_fence_stalls_no_status_refresh_vault_lock_or_unload() {
    let f = fixture(false);
    f.credit(1, COIN);
    let s = &f.session;
    let fence = f.engine.block_on(s.coin_fence(f.wallet)).unwrap();
    f.engine.block_on(async {
        tokio::time::timeout(Duration::from_secs(5), async {
            s.refresh_coinjoin_status(f.wallet).await;
            s.lock_vault().await.unwrap();
            s.unload_wallet(f.wallet).await.unwrap();
        })
        .await
        .expect("nothing here waits for the coin fence")
    });
    assert!(
        s.coin_fences.try_acquire(f.wallet).is_none(),
        "the unloaded wallet's held fence is kept"
    );
    drop(fence);
    drop(s.coin_fences.try_acquire(f.wallet).expect("released"));
}

/// Dust locks are applied only under the coin fence: a coin read while
/// another holder has the wallet's fence waits for it, and so does its
/// dust lock.
#[test]
fn dust_locks_are_applied_only_under_the_fence() {
    let f = fixture(false);
    f.engine
        .block_on(f.session.set_dust_protection(Some(10_000)))
        .unwrap();
    let dust = f.credit(1, 5_000);
    let fence = f.engine.block_on(f.session.coin_fence(f.wallet)).unwrap();
    let listing = f.session.rt.spawn({
        let s = Arc::clone(&f.session);
        let w = f.wallet;
        async move {
            s.utxos(
                w,
                CoinFilter {
                    include_locked: true,
                    ..Default::default()
                },
            )
            .await
        }
    });
    std::thread::sleep(Duration::from_millis(300));
    assert!(!listing.is_finished(), "the coin read waits for the fence");
    let locked = || {
        f.engine
            .block_on(f.session.locked_outpoints(f.wallet))
            .unwrap()
    };
    assert!(locked().is_empty(), "no dust lock outside the fence");
    drop(fence);
    let coins = f.engine.block_on(listing).unwrap().unwrap();
    assert!(coins.iter().any(|c| c.outpoint == dust && c.user_locked));
    assert_eq!(locked(), vec![dust]);

    // The funding policy check names each held coin: the dust lock apart
    // from a user's lock (E0-04 §2a.6).
    let mine = f.credit(2, 50_000);
    f.engine
        .block_on(f.session.lock_outpoints(f.wallet, vec![mine]))
        .unwrap();
    let fence = f.engine.block_on(f.session.coin_fence(f.wallet)).unwrap();
    let snapshot = f.engine.block_on(f.session.fenced_coins(&fence)).unwrap();
    let mut held: Vec<_> = snapshot
        .funding_held_coins()
        .map(|h| (h.outpoint, h.hold))
        .collect();
    held.sort();
    let mut expect = vec![
        (dust, crate::coins::CoinHold::DustLock),
        (mine, crate::coins::CoinHold::UserLock),
    ];
    expect.sort();
    assert_eq!(held, expect);
}

/// DEC-210, a facade writer: "Lock unspent" held in its app.sqlite job
/// past the wallet's removal, its caller's task cancelled, leaves no lock.
#[test]
fn a_lock_held_past_a_removal_leaves_nothing() {
    use crate::held_writes::{a_write_held_past_the_removal, hold_first_job};

    let f = fixture(false);
    let a = f.credit(1, COIN);
    let wipe = f
        .session
        .vault()
        .authorize(GrantPurpose::Wipe, Some(&f.wallet.0), Credential::None)
        .unwrap()
        .id;
    let (s, w) = (Arc::clone(&f.session), f.wallet);
    let (pause, task) = hold_first_job(&f.session, async move {
        let _ = s.lock_outpoints(w, vec![a]).await;
    });
    let db = f.session.live().unwrap().appdb;
    a_write_held_past_the_removal(&f.engine, &f.session, (w, wipe), &pause, Some(task), || {
        db.locks(&w.to_string()).unwrap().is_empty()
    });
}

/// Core's `RANDOM_CHANGE_POSITION` (review r1 nit): the change of a data
/// transaction lands before or after the data output, by chance. 64
/// prepares all alike would fail this once in 2^63.
#[test]
fn a_data_transactions_change_lands_at_a_random_position() {
    let f = fixture(false);
    f.credit(1, 3 * COIN);
    let data = TxOut {
        value: COIN,
        script_pubkey: dashcore::ScriptBuf::new_op_return(&[7u8; 32]),
    };
    let draft = f.session.new_tx_draft(f.wallet).unwrap();
    draft.set_data_output(data.clone()).unwrap();
    let mut seen = [false; 2];
    for _ in 0..64 {
        let prepared = f
            .engine
            .block_on(draft.prepare(f.spend_grant(2 * COIN)))
            .unwrap();
        let tx: dashcore::Transaction =
            dashcore::consensus::deserialize(&prepared.raw().unwrap()).unwrap();
        assert_eq!(tx.output.len(), 2);
        seen[tx.output.iter().position(|o| *o == data).unwrap()] = true;
        f.engine.block_on(draft.abandon(prepared)).unwrap();
        if seen == [true; 2] {
            return;
        }
    }
    panic!("the change always at one position: {seen:?}");
}

/// MG-06 D1: a proposal fee's change is automatic (a fresh BIP44 P2PKH
/// address) and it takes no CoinJoin source, so every output but its data
/// is P2PKH, as Core's collateral check needs.
#[test]
fn a_data_output_takes_only_automatic_change() {
    let f = fixture(false);
    let data = TxOut {
        value: 100_000_000,
        script_pubkey: dashcore::ScriptBuf::new_op_return(&[7u8; 32]),
    };
    let draft = f.session.new_tx_draft(f.wallet).unwrap();
    draft.set_data_output(data.clone()).unwrap();
    draft
        .set_change(ChangePolicy::Address(FOREIGN.into()))
        .unwrap();
    assert!(matches!(
        f.engine.block_on(draft.estimate()),
        Err(EngineError::InvalidArgument(_))
    ));
    let mixed = f.session.new_tx_draft(f.wallet).unwrap();
    mixed.set_data_output(data).unwrap();
    mixed.set_source(CoinSource::FullyMixedOnly).unwrap();
    assert!(matches!(
        f.engine.block_on(mixed.estimate()),
        Err(EngineError::InvalidArgument(_))
    ));
    assert!(matches!(
        f.engine.block_on(mixed.create_unsigned()),
        Err(EngineError::InvalidArgument(_))
    ));
}

// ---- 0.1.x-bal §1: the replay window ----------------------------------------

impl Fixture {
    /// Sets key-wallet's filter checkpoint, as a rewind does
    /// (`reconcile_dashpay_rescan`, `spv_rescan_filters_blocking`), or a
    /// filter commit, which raises the processed height with it.
    fn checkpoint(&self, height: u32) {
        let (session, id) = (Arc::clone(&self.session), self.wallet);
        let inner = Arc::clone(&session);
        self.engine
            .block_on(session.on_runtime(async move {
                let wallet = inner.wallet(&id).await?;
                crate::events::set_checkpoint(&mut wallet.state_mut().await.core_wallet, height);
                Ok(())
            }))
            .unwrap();
    }

    /// dash-spv committed a filter batch up to `height`: the checkpoint
    /// advances and the hub hears of it.
    fn advance(&self, height: u32) {
        self.checkpoint(height);
        (self.session.hub).apply_wallet_event(
            &platform_wallet::events::WalletEvent::SyncHeightAdvanced {
                wallet_id: self.wallet.0,
                height,
            },
        );
        // A coin a replay gives back is released by the reread the height
        // starts (`crate::rescan_hold`).
        self.session.hub.settle_rereads();
    }

    /// The wallet's own transaction `seed`, spending `inputs`, in `context`.
    fn own_spend(
        &self,
        seed: u8,
        inputs: &[OutPoint],
        context: key_wallet::transaction_checking::TransactionContext,
    ) -> Txid {
        let tx = Transaction {
            version: 1,
            lock_time: u32::from(seed),
            input: (inputs.iter())
                .map(|o| dashcore::TxIn {
                    previous_output: *o,
                    ..Default::default()
                })
                .collect(),
            output: Vec::new(),
            special_transaction_payload: None,
        };
        let txid = tx.txid();
        self.session.hub.history.with_wallet(self.wallet, |h| {
            h.txs.insert(
                txid,
                crate::history::TxEntry {
                    tx,
                    context,
                    instant_locked: false,
                    first_seen: None,
                    own_inputs: Default::default(),
                    abandoned: false,
                },
            )
        });
        txid
    }

    fn max(&self) -> u64 {
        self.engine
            .block_on(self.session.max_spendable(
                self.wallet,
                CoinSource::Any,
                FeeMode::Recommended { target_blocks: 6 },
            ))
            .unwrap()
    }
}

fn replaying<T: std::fmt::Debug>(r: Result<T, EngineError>) -> bool {
    matches!(r, Err(EngineError::RescanInProgress))
}

/// A rewind of the filter checkpoint (here platform-wallet's DIP-15 backfill,
/// which no event announces) refuses a payment and an unsigned PSBT at once,
/// until the replay is back at the highest checkpoint seen; the estimate and
/// "Use available balance" still answer.
#[test]
fn a_replay_refuses_spends_until_it_reaches_its_target() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.advance(1_000);
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    let grant = || f.spend_grant(10_000_000 + FEE_ROOM);
    f.checkpoint(500);
    assert!(replaying(f.engine.block_on(draft.prepare(grant()))));
    assert!(replaying(f.engine.block_on(draft.create_unsigned())));
    assert_eq!(f.engine.block_on(draft.estimate()).unwrap().input_count, 1);
    assert_eq!(f.max(), COIN);
    f.advance(999);
    assert!(replaying(f.engine.block_on(draft.prepare(grant()))));
    f.advance(1_000);
    // (The unsigned PSBT then wants the coin's funding transaction.)
    assert!(!replaying(f.engine.block_on(draft.create_unsigned())));
    f.engine.block_on(draft.prepare(grant())).unwrap();
}

/// Signing a PSBT is refused during a replay, as building one is, and
/// signs once the replay is back at its target.
#[test]
fn a_replay_refuses_psbt_signing_until_it_reaches_its_target() {
    let f = fixture(false);
    let prev = f.credit_with_prev(1, COIN);
    f.advance(1_000);
    let change = f.own_address();
    let psbt = psbt_spending(&prev, &[(FOREIGN, COIN / 2), (&change, 45_000_000)]);
    f.checkpoint(500);
    assert!(replaying(f.sign_psbt(&psbt, f.spend_grant(55_000_000))));
    f.advance(1_000);
    let mut signed = f.sign_psbt(&psbt, f.spend_grant(55_000_000)).unwrap();
    assert!(dw_psbt::finalize(&mut signed));
    dw_psbt::extract(&signed).unwrap();
}

#[test]
fn a_rewind_during_psbt_signing_withholds_the_signed_psbt() {
    let f = fixture(false);
    let prev = f.credit_with_prev(1, COIN);
    f.advance(1_000);
    let psbt = psbt_spending(
        &prev,
        &[(FOREIGN, COIN / 2), (&f.own_address(), 45_000_000)],
    );
    let pause = Arc::new(crate::coins::TestPause::default());
    *f.session.coin_fences.pause_prepare.lock().unwrap() = Some(Arc::clone(&pause));
    let session = Arc::clone(&f.session);
    let wallet = f.wallet;
    let grant = f.spend_grant(55_000_000);
    let sign = f
        .session
        .rt
        .spawn(async move { session.sign_psbt(wallet, psbt, grant).await });
    eventually("the signed PSBT before return", || {
        pause.reached.load(std::sync::atomic::Ordering::SeqCst)
    });
    f.checkpoint(500);
    pause.release.notify_one();
    assert!(replaying(f.engine.block_on(sign).unwrap()));
}

/// The prepare of `draft` on the runtime, for a test to interleave with.
fn spawn_prepare(
    f: &Fixture,
    draft: &Arc<TxDraft>,
) -> tokio::task::JoinHandle<Result<Arc<PreparedTx>, EngineError>> {
    let (draft, grant) = (Arc::clone(draft), f.spend_grant(10_000_000 + FEE_ROOM));
    f.session
        .rt
        .spawn(async move { draft.prepare(grant).await })
}

/// A rewind while the payment waits for the coin fence (another spender
/// holds it) is seen: the guard reads the checkpoint under the fence.
#[test]
fn a_rewind_while_a_payment_waits_for_the_fence_refuses_it() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.advance(1_000);
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    let fence = f.engine.block_on(f.session.coin_fence(f.wallet)).unwrap();
    let prepare = spawn_prepare(&f, &draft);
    eventually("the prepare waits for the fence", || {
        f.session.coin_fences.users(f.wallet) == 2
    });
    f.checkpoint(500);
    drop(fence);
    assert!(replaying(f.engine.block_on(prepare).unwrap()));
}

/// A rewind after the payment read its coins, before it signs them: the
/// guard's second reading refuses it.
#[test]
fn a_rewind_after_the_coin_read_refuses_the_payment() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.advance(1_000);
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    let pause = Arc::new(crate::coins::TestPause::default());
    *f.session.coin_fences.pause_prepare.lock().unwrap() = Some(Arc::clone(&pause));
    let prepare = spawn_prepare(&f, &draft);
    eventually("the prepare's pause", || {
        pause.reached.load(std::sync::atomic::Ordering::SeqCst)
    });
    f.checkpoint(500);
    pause.release.notify_one();
    assert!(replaying(f.engine.block_on(prepare).unwrap()));
    assert!(
        f.session.spends.snapshot(&f.wallet).is_empty(),
        "nothing reserved"
    );
}

/// The hub hears of a checkpoint late (a lagging event subscriber loses
/// events): the guard raises the target to the checkpoint it reads, so a
/// rewind below that is a replay.
#[test]
fn the_guard_raises_the_target_to_a_checkpoint_the_hub_missed() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.advance(1_000);
    f.checkpoint(1_200);
    let guard = |floor| f.engine.block_on(f.session.replay_guard(f.wallet, floor));
    assert_eq!(guard(0).unwrap(), 1_200);
    assert_eq!(
        f.session.hub.wallet_state(&f.wallet).unwrap().scan_target,
        1_200
    );
    f.checkpoint(1_100);
    assert!(replaying(guard(0)));
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    assert!(replaying(
        f.engine
            .block_on(draft.prepare(f.spend_grant(10_000_000 + FEE_ROOM)))
    ));
    f.checkpoint(1_200);
    assert!(replaying(guard(1_300)), "below the floor");
}

/// A user rescan holds spends. Cancelling it puts the checkpoint back but
/// leaves what the partial replay re-credited above where it stopped, so
/// spends stay held until a rewind to there or below has replayed back to the
/// target; a later replay from above that point does not release them. Each
/// replay below ends in one filter batch, so the hub hears only its end.
#[test]
fn a_user_rescan_holds_spends_and_its_cancel_keeps_them_held() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.advance(1_000);
    let rescan = |from| {
        let (s, id) = (Arc::clone(&f.session), f.wallet);
        f.engine
            .block_on(
                (f.session)
                    .on_runtime(async move { s.start_rescan(vec![id], from, |_| from).await }),
            )
            .unwrap();
    };
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    // The refusal's code: the stopped rescan's (interrupted) is held until
    // a rescan runs again; a running one is a replay (in progress).
    let refusal = || {
        let prepared = f
            .engine
            .block_on(draft.prepare(f.spend_grant(10_000_000 + FEE_ROOM)));
        prepared.err().map(|e| e.code())
    };
    let (running, stopped) = (Some("rescan_in_progress"), Some("rescan_interrupted"));
    // Cancelled right after its start: a batch may have applied blocks it
    // had not committed yet.
    rescan(400);
    assert!(f.engine.block_on(f.session.cancel_rescan()).unwrap());
    assert_eq!(refusal(), stopped, "cancelled before any batch committed");
    rescan(400);
    assert_eq!(refusal(), running);
    f.advance(700);
    assert!(f.engine.block_on(f.session.cancel_rescan()).unwrap());
    assert_eq!(refusal(), stopped, "blocks 701-1000 are not replayed");
    rescan(800);
    f.advance(1_000);
    assert_eq!(refusal(), stopped, "blocks 701-799 are still not replayed");
    // A second cancel, stopped further on, keeps the first one's point.
    rescan(800);
    f.advance(900);
    assert!(f.engine.block_on(f.session.cancel_rescan()).unwrap());
    rescan(850);
    assert_eq!(refusal(), stopped, "a rescan from above the hold runs");
    f.advance(1_000);
    assert_eq!(refusal(), stopped, "blocks 701-849 are still not replayed");
    rescan(701);
    assert_eq!(refusal(), running);
    f.advance(1_000);
    (f.engine
        .block_on(draft.prepare(f.spend_grant(10_000_000 + FEE_ROOM))))
    .unwrap();
}

/// After a cancel, a rewind the hub never hears of (a fork, DIP-15 or an
/// abandon) to at or below where the rescan stopped replays what it
/// skipped: spends wait for that replay, then go through without a rescan.
#[test]
fn a_hidden_rewind_below_a_cancelled_rescan_ends_its_hold() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.advance(1_000);
    let (s, id) = (Arc::clone(&f.session), f.wallet);
    f.engine
        .block_on(
            (f.session).on_runtime(async move { s.start_rescan(vec![id], 400, |_| 400).await }),
        )
        .unwrap();
    f.advance(700);
    assert!(f.engine.block_on(f.session.cancel_rescan()).unwrap());
    assert_eq!(
        f.session.wallet_scan_height(&f.wallet),
        Some(700),
        "a cancelled replay is not scanned past where it stopped"
    );
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    let prepare = || {
        f.engine
            .block_on(draft.prepare(f.spend_grant(10_000_000 + FEE_ROOM)))
    };
    let refusal = || prepare().err().map(|e| e.code());
    let (running, stopped) = (Some("rescan_in_progress"), Some("rescan_interrupted"));
    f.checkpoint(701);
    assert_eq!(refusal(), stopped, "a replay from 702 skips block 701");
    f.checkpoint(1_000);
    assert_eq!(refusal(), stopped, "block 701 is still not replayed");
    f.checkpoint(700);
    assert_eq!(refusal(), running, "a replay from 701 covers it");
    f.checkpoint(999);
    assert_eq!(refusal(), running);
    f.checkpoint(1_000);
    assert_eq!(f.session.wallet_scan_height(&f.wallet), Some(1_000));
    prepare().unwrap();
}

/// The §1 residual: a replay re-credits a coin whose spend was stored while
/// the spender was unconfirmed or InstantSend-locked at close, and no block
/// spends it again until the spender is mined. Dash Core counts it spent
/// (`CWallet::IsSpent`): selection skips it and an asset-lock funding is
/// held back; an abandoned or conflicted spender frees it.
#[test]
fn a_coin_our_unconfirmed_transaction_spends_is_held() {
    use key_wallet::transaction_checking::{BlockInfo, TransactionContext};
    let f = fixture(false);
    let coin = f.credit(1, COIN);
    let other = f.credit(2, COIN / 2);
    assert_eq!(f.max(), COIN + COIN / 2);
    let spender = f.own_spend(0x51, &[coin], TransactionContext::Mempool);
    assert_eq!(f.max(), COIN / 2);
    assert_eq!(f.reserved(), vec![coin]);
    let held = f.engine.block_on(async {
        let fence = f.session.coin_fence(f.wallet).await.unwrap();
        let snapshot = f.session.fenced_coins(&fence).await.unwrap();
        snapshot
            .funding_held_coins()
            .map(|h| h.outpoint)
            .collect::<Vec<_>>()
    });
    assert_eq!(held, vec![coin], "the asset-lock builder can't exclude it");
    let p = f
        .engine
        .block_on(
            f.draft(vec![pay(FOREIGN, 10_000_000)])
                .prepare(f.spend_grant(10_000_000 + FEE_ROOM)),
        )
        .unwrap();
    assert_eq!(p.summary().inputs[0].outpoint, other);

    let entry = |change: &dyn Fn(&mut crate::history::TxEntry)| {
        (f.session.hub.history).with_wallet(f.wallet, |h| change(h.txs.get_mut(&spender).unwrap()))
    };
    // InstantSend-locked, then abandoned: the lock wins (`status_of`).
    entry(&|e| (e.instant_locked, e.abandoned) = (true, true));
    assert_eq!(f.reserved(), vec![coin, other]);
    entry(&|e| e.instant_locked = false);
    assert_eq!(f.reserved(), vec![other], "an abandoned spender frees it");
    entry(&|e| e.abandoned = false);
    // Conflicted: a transaction in a block spends another of its inputs.
    let rival = OutPoint::new(Txid::from_byte_array([0x52; 32]), 0);
    entry(&|e| {
        e.tx.input.push(dashcore::TxIn {
            previous_output: rival,
            ..Default::default()
        })
    });
    let block = TransactionContext::InBlock(BlockInfo::new(7, dashcore::BlockHash::all_zeros(), 9));
    f.active_header(7, dashcore::BlockHash::all_zeros());
    f.own_spend(0x53, &[rival], block.clone());
    assert_eq!(f.reserved(), vec![other], "a conflicted spender frees it");
    // A spender in a block holds it, whatever the abandon flag says.
    entry(&|e| (e.context, e.abandoned) = (block.clone(), true));
    assert_eq!(f.reserved(), vec![coin, other]);
}

/// Core marks the descendants of a conflicted transaction conflicted too
/// (`RecursiveUpdateTxState`): A spends P, B spends A's output and our coin
/// Q, both out of a block; then R spends P in a block. A and B are only in
/// dw's stored history (key-wallet holds neither, so no sweep removes
/// them): Q is free to spend and to fund an asset lock.
#[test]
fn a_conflicted_transactions_descendant_frees_its_other_inputs() {
    use key_wallet::transaction_checking::{BlockInfo, TransactionContext};
    let f = fixture(false);
    let q = f.credit(1, COIN);
    let p = OutPoint::new(Txid::from_byte_array([0x61; 32]), 0);
    let a = f.own_spend(0x62, &[p], TransactionContext::Mempool);
    f.own_spend(0x63, &[OutPoint::new(a, 0), q], TransactionContext::Mempool);
    assert_eq!(f.reserved(), vec![q], "B holds Q while A stands");
    let block = TransactionContext::InBlock(BlockInfo::new(7, dashcore::BlockHash::all_zeros(), 9));
    f.active_header(7, dashcore::BlockHash::all_zeros());
    f.own_spend(0x64, &[p], block);
    assert_eq!(f.reserved(), Vec::<OutPoint>::new());
    let held = f.engine.block_on(async {
        let fence = f.session.coin_fence(f.wallet).await.unwrap();
        let snapshot = f.session.fenced_coins(&fence).await.unwrap();
        snapshot.held_funding_coins().count()
    });
    assert_eq!(held, 0, "an asset lock may fund from Q");
    let prepared = f
        .engine
        .block_on(
            f.draft(vec![pay(FOREIGN, 10_000_000)])
                .prepare(f.spend_grant(10_000_000 + FEE_ROOM)),
        )
        .unwrap();
    assert_eq!(prepared.summary().inputs[0].outpoint, q);
}

/// As [`the_coin_summary_says_what_the_drafts_estimate_does`], for two coins and
/// two recipients of which one or none pays the fee, at the lowest rate and at
/// a high one.
#[test]
fn the_coin_summary_says_what_the_estimate_of_two_coins_and_two_recipients_does() {
    let f = fixture(false);
    let coins = vec![f.credit(1, COIN), f.credit(2, COIN)];
    let other = f.own_address();
    for per_kb in [1_000, 1_000_000] {
        let fee = FeeMode::PerKb(per_kb);
        for payer in [None, Some(0), Some(1)] {
            let without = 374 * per_kb / 1_000;
            let with = 408 * per_kb / 1_000;
            for left in [
                0,
                546,
                547,
                without - 1,
                without,
                with,
                with + 546,
                with + 547,
            ] {
                let amounts = [COIN, COIN - left];
                let mut to = vec![pay(FOREIGN, amounts[0]), pay(&other, amounts[1])];
                if let Some(i) = payer {
                    to[i].subtract_fee_from_amount = true;
                }
                let draft = f.draft(to.clone());
                draft
                    .set_source(CoinSource::Outpoints(coins.clone()))
                    .unwrap();
                draft.set_fee(fee).unwrap();
                let recipients = (to.into_iter())
                    .map(|r| crate::SummaryRecipient {
                        address: Some(r.address),
                        amount: r.amount,
                        subtract_fee: r.subtract_fee_from_amount,
                    })
                    .collect();
                let said = f.engine.block_on(f.session.coin_selection_summary(
                    f.wallet,
                    coins.clone(),
                    true,
                    recipients,
                    None,
                    fee,
                    false,
                ));
                let said = said.unwrap();
                let case = format!("{left} left at {per_kb}, the payer {payer:?}");
                let paid = f.engine.block_on(draft.estimate()).ok();
                assert_eq!(said.insufficient_funds, paid.is_none(), "{case}");
                assert_eq!(paid.is_none(), payer.is_none() && left < without, "{case}");
                if let Some(paid) = paid {
                    assert_eq!(
                        (said.bytes, said.fee, said.change),
                        (paid.size_bytes, paid.fee, paid.change.unwrap_or(0)),
                        "{case}"
                    );
                }
            }
        }
    }
}

/// Coin control's summary says of the chosen coins what the draft's estimate
/// does: whether they pay, the size, the fee and the change. At each edge, with
/// the recipient paying the fee or not, and to ordinary and script addresses.
#[test]
fn the_coin_summary_says_what_the_drafts_estimate_does() {
    use crate::SummaryRecipient;
    use dashcore::address::Payload;
    let f = fixture(false);
    let coin = f.credit(1, COIN);
    let script = dashcore::Address::new(
        dashcore::Network::Regtest,
        Payload::ScriptHash(dashcore::ScriptHash::from_byte_array([7; 20])),
    )
    .to_string();
    let fee = FeeMode::Recommended { target_blocks: 6 };
    let mut short = 0;
    for (to, change, subtract_fee) in [FOREIGN, &script].into_iter().flat_map(|to| {
        [None, Some(script.clone())]
            .into_iter()
            .flat_map(move |change| [false, true].map(|subtract| (to, change.clone(), subtract)))
    }) {
        for left in [
            0, 540, 541, 546, 547, 18_999, 19_000, 19_199, 19_200, 22_199, 22_200, 22_400, 22_600,
            22_740, 22_741, 22_940, 22_941, 23_146, 23_147, 1_000_000,
        ] {
            let amount = COIN - left;
            let mut recipient = pay(to, amount);
            recipient.subtract_fee_from_amount = subtract_fee;
            let draft = f.draft(vec![recipient]);
            draft.set_source(CoinSource::Outpoints(vec![coin])).unwrap();
            draft.set_fee(fee).unwrap();
            if let Some(change) = &change {
                draft
                    .set_change(ChangePolicy::Address(change.clone()))
                    .unwrap();
            }
            let said = f.engine.block_on(f.session.coin_selection_summary(
                f.wallet,
                vec![coin],
                true,
                vec![SummaryRecipient {
                    address: Some(to.to_owned()),
                    amount,
                    subtract_fee,
                }],
                change.clone(),
                fee,
                false,
            ));
            let said = said.unwrap();
            let case = format!("{left} left, to {to}, change {change:?}, subtract {subtract_fee}");
            match f.engine.block_on(draft.estimate()) {
                Ok(paid) => {
                    assert!(!said.insufficient_funds, "{case}");
                    assert_eq!(
                        (said.bytes, said.fee, said.change),
                        (paid.size_bytes, paid.fee, paid.change.unwrap_or(0)),
                        "{case}"
                    );
                }
                Err(e) => {
                    short += 1;
                    assert!(said.insufficient_funds, "{case}: {e:?}");
                    assert!(!subtract_fee, "{case}: {e:?}");
                }
            }
        }
    }
    assert!(short > 0);
}

/// Chosen coins the payment refuses are refused by the coin list for the same
/// reason: a recipient left with too little after its share of the fee, or more
/// coins than one transaction takes.
#[test]
fn the_coin_summary_gives_the_drafts_reason() {
    let f = fixture(false);
    let one = [f.credit(1, COIN)];
    let many = f.credit_many(2, crate::send::plan::MAX_INPUTS + 1, 1_000_000);
    let small = crate::SummaryRefusal::TooSmallAfterFee;
    let large = crate::SummaryRefusal::TxTooLarge;
    for (coins, amount, subtract_fee, refusal) in [
        (&one[..], 23_146, true, None),
        (&one[..], 23_145, true, Some(small)),
        (&many[1..], 100_000_000, false, None),
        (&many[..], 100_000_000, false, Some(large)),
    ] {
        let (said, paid) = f.summary_and_estimate(coins, amount, subtract_fee);
        let case = format!("{} coins, {amount}", coins.len());
        assert_eq!(said.refusal, refusal, "{case}");
        assert!(!said.insufficient_funds && said.unavailable.is_empty());
        match (paid, refusal) {
            (Ok(paid), None) => assert_eq!(said.fee, paid.fee, "{case}"),
            (Err(EngineError::Send(e)), Some(refusal)) => assert!(
                match refusal {
                    crate::SummaryRefusal::TooSmallAfterFee =>
                        matches!(e, SendFailure::AmountTooSmallAfterFee { index: 0 }),
                    crate::SummaryRefusal::TxTooLarge => e == SendFailure::TxTooLarge,
                },
                "{case}: {e:?}"
            ),
            (paid, _) => panic!("{case}: {paid:?}"),
        }
    }
}

/// A coin is locked, or reserved by another payment, after it was chosen: for
/// a payment, its amount entered or not, it is unavailable, as the payment and
/// Max say, and in no sum, though the other coin would do. In Tools it counts,
/// and for the payment once it is free again. So too for a paired Trezor's account.
#[test]
fn the_coin_summary_leaves_out_a_chosen_coin_the_payment_refuses() {
    for (reserved, trezor) in [(false, false), (true, false), (false, true)] {
        let f = if trezor {
            trezor_fixture()
        } else {
            fixture(false)
        };
        let (a, b) = (f.credit(1, COIN), f.credit(2, COIN));
        let chosen = [a, b];
        let said = |amount| f.summary_and_estimate(&chosen, amount, false);
        assert_eq!(said(COIN).0.quantity, 2);
        let prepared = if reserved {
            let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
            draft.set_source(CoinSource::Outpoints(vec![b])).unwrap();
            let grant = f.spend_grant(10_000_000 + FEE_ROOM);
            let prepared = f.engine.block_on(draft.prepare(grant)).unwrap();
            Some((draft, prepared))
        } else {
            f.engine
                .block_on(f.session.lock_outpoints(f.wallet, vec![b]))
                .unwrap();
            None
        };

        let (now, paid) = said(COIN / 2);
        assert_eq!((now.quantity, now.amount), (1, COIN), "{reserved}");
        assert_eq!(now.unavailable, [b], "{reserved}");
        assert!(
            matches!(&paid, Err(EngineError::Send(SendFailure::OutpointUnavailable(o))) if *o == b),
            "{reserved}: {paid:?}"
        );
        let fee = FeeMode::Recommended { target_blocks: 6 };
        let without_amount = |payment| {
            let said = f.engine.block_on(f.session.coin_selection_summary(
                f.wallet,
                chosen.to_vec(),
                payment,
                Vec::new(),
                None,
                fee,
                false,
            ));
            let said = said.unwrap();
            (said.quantity, said.amount, said.unavailable)
        };
        assert_eq!(without_amount(false), (2, 2 * COIN, Vec::new()));
        assert_eq!(without_amount(true), (1, COIN, vec![b]), "{reserved}");
        let max = f.engine.block_on(f.session.max_spendable(
            f.wallet,
            CoinSource::Outpoints(chosen.to_vec()),
            fee,
        ));
        assert!(
            matches!(&max, Err(EngineError::Send(SendFailure::OutpointUnavailable(o))) if *o == b),
            "{reserved}: {max:?}"
        );

        // Free again.
        match prepared {
            Some((draft, prepared)) => f.engine.block_on(draft.abandon(prepared)).unwrap(),
            None => f
                .engine
                .block_on(f.session.unlock_outpoints(f.wallet, vec![b]))
                .unwrap(),
        }
        let (free, paid) = said(COIN / 2);
        assert_eq!((free.quantity, free.unavailable), (2, Vec::new()));
        assert_eq!(free.fee, paid.unwrap().fee, "{reserved}");
    }
}

impl Fixture {
    /// Coin control's summary and the draft's estimate, for `coins` that pay
    /// `amount` to one recipient at the recommended rate.
    fn summary_and_estimate(
        &self,
        coins: &[OutPoint],
        amount: u64,
        subtract_fee: bool,
    ) -> (
        crate::CoinSelectionSummary,
        Result<crate::TxEstimate, EngineError>,
    ) {
        let fee = FeeMode::Recommended { target_blocks: 6 };
        let mut recipient = pay(FOREIGN, amount);
        recipient.subtract_fee_from_amount = subtract_fee;
        let draft = self.draft(vec![recipient]);
        draft
            .set_source(CoinSource::Outpoints(coins.to_vec()))
            .unwrap();
        draft.set_fee(fee).unwrap();
        let said = self.engine.block_on(self.session.coin_selection_summary(
            self.wallet,
            coins.to_vec(),
            true,
            vec![crate::SummaryRecipient {
                address: Some(FOREIGN.to_owned()),
                amount,
                subtract_fee,
            }],
            None,
            fee,
            false,
        ));
        (said.unwrap(), self.engine.block_on(draft.estimate()))
    }

    /// Credits `count` confirmed coins of `value`, outputs of one transaction.
    fn credit_many(&self, seed: u8, count: usize, value: u64) -> Vec<OutPoint> {
        let first = self.credit(seed, value);
        let (session, id) = (Arc::clone(&self.session), self.wallet);
        let coins: Vec<OutPoint> = (0..count as u32)
            .map(|vout| OutPoint { vout, ..first })
            .collect();
        let all = coins.clone();
        self.engine
            .block_on(self.session.on_runtime(async move {
                let wallet = session.wallet(&id).await?;
                let mut state = wallet.state_mut().await;
                let accounts = &mut state.core_wallet.accounts.standard_bip44_accounts;
                let utxos = &mut accounts
                    .get_mut(&key_wallet::ChildIndex::ZERO)
                    .expect("BIP44 account 0")
                    .utxos;
                let one = utxos[&first].clone();
                for outpoint in all {
                    utxos.insert(
                        outpoint,
                        Utxo {
                            outpoint,
                            ..one.clone()
                        },
                    );
                }
                Ok(())
            }))
            .unwrap();
        coins
    }

    /// The persister commits a store whose checkpoint is `height`, through
    /// the store platform-wallet writes to.
    fn commit(&self, height: u32) -> Result<(), platform_wallet::changeset::PersistenceError> {
        use platform_wallet::changeset::{
            CoreChangeSet, PlatformWalletChangeSet, PlatformWalletPersistence,
        };
        let (store, id) = (Arc::clone(&self.session.live().unwrap().store), self.wallet);
        self.engine
            .block_on(self.session.on_runtime(async move {
                let changeset = PlatformWalletChangeSet {
                    core: Some(CoreChangeSet {
                        synced_height: Some(height),
                        ..Default::default()
                    }),
                    ..Default::default()
                };
                Ok(tokio::task::spawn_blocking(move || store.store(id.0, changeset)).await?)
            }))
            .unwrap()
    }

    fn rescan(&self, from: u32) -> Result<(), EngineError> {
        let (s, id) = (Arc::clone(&self.session), self.wallet);
        self.engine.block_on(
            (self.session)
                .on_runtime(async move { s.start_rescan(vec![id], from, |_| from).await }),
        )
    }

    fn synced(&self) -> u32 {
        use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;
        let (s, id) = (Arc::clone(&self.session), self.wallet);
        self.engine
            .block_on(self.session.on_runtime(async move {
                let wallet = s.wallet(&id).await?;
                Ok(wallet.state().await.core_wallet.synced_height())
            }))
            .unwrap()
    }

    fn guard(&self) -> Result<u32, EngineError> {
        self.engine
            .block_on(self.session.replay_guard(self.wallet, 0))
    }

    /// Closes the session and opens it again, as a quit and a relaunch.
    fn reopen(self) -> Fixture {
        let Fixture {
            _dir,
            engine,
            session,
            wallet,
        } = self;
        drop(session);
        assert!(
            engine
                .block_on(engine.close_network(DashNetwork::Regtest))
                .unwrap()
        );
        let session = engine
            .block_on(engine.open_network(
                DashNetwork::Regtest,
                crate::SessionOptions {
                    dapi_addresses: vec!["http://127.0.0.1:1".into()],
                    quorum_url: Some("http://127.0.0.1:1".into()),
                    spv_peers: vec!["127.0.0.1:1".into()],
                    ..Default::default()
                },
            ))
            .unwrap();
        Fixture {
            _dir,
            engine,
            session,
            wallet,
        }
    }
}

/// The replay record's seams.
impl Fixture {
    /// The wallet's replay record once the stores so far are applied.
    fn record(&self) -> Option<crate::replay_record::ReplayRecord> {
        let (replay, id) = (
            Arc::clone(&self.session.live().unwrap().replay),
            self.wallet,
        );
        self.engine
            .block_on(self.session.on_runtime(async move {
                replay.settled().await;
                replay.get(id).await
            }))
            .unwrap()
    }

    /// Waits until the stores so far are applied to the record.
    fn settle(&self) {
        let replay = Arc::clone(&self.session.live().unwrap().replay);
        self.engine
            .block_on(self.session.on_runtime(async move {
                replay.settled().await;
                Ok(())
            }))
            .unwrap();
    }

    /// The next rewind stops once its record is stored, as a quit there.
    fn quit_after_the_record(&self) {
        (self.session.live().unwrap().replay)
            .crash_after_write
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// The next close clears no record, as a crash.
    fn crash_on_close(&self) {
        (self.session.live().unwrap().replay)
            .crash_on_close
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// `rescan`'s outcome when it quit after the record.
    fn assert_quit_before_the_rewind(&self, rescan: Result<(), EngineError>) {
        assert!(rescan.is_err());
        assert_eq!(self.synced(), 1_000, "the quit comes before the rewind");
    }
}

/// The app quits while a rescan replays below the stored checkpoint. The
/// reopened session must resume that replay, and hold spends until it is
/// back at the checkpoint the wallet had reached before the rescan.
#[test]
fn a_restart_mid_rescan_resumes_the_replay_and_holds_spends() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.advance(1_000);
    let (session, id) = (Arc::clone(&f.session), f.wallet);
    let persister = Arc::clone(&session.live().unwrap().persister);
    f.engine
        .block_on(session.on_runtime(async move {
            tokio::task::spawn_blocking(move || {
                use platform_wallet::changeset::PlatformWalletPersistence;
                let core = platform_wallet::changeset::CoreChangeSet {
                    synced_height: Some(1_000),
                    ..Default::default()
                };
                let changeset = platform_wallet::changeset::PlatformWalletChangeSet {
                    core: Some(core),
                    ..Default::default()
                };
                persister.store(id.0, changeset).unwrap();
            })
            .await
            .unwrap();
            Ok::<_, EngineError>(())
        }))
        .unwrap();
    let (s, id) = (Arc::clone(&f.session), f.wallet);
    f.engine
        .block_on(
            (f.session).on_runtime(async move { s.start_rescan(vec![id], 400, |_| 400).await }),
        )
        .unwrap();
    assert!(replaying(
        f.engine.block_on(f.session.replay_guard(f.wallet, 0))
    ));
    drop(session);

    assert!(
        f.engine
            .block_on(f.engine.close_network(DashNetwork::Regtest))
            .unwrap()
    );
    let reopened = f
        .engine
        .block_on(f.engine.open_network(
            DashNetwork::Regtest,
            crate::SessionOptions {
                dapi_addresses: vec!["http://127.0.0.1:1".into()],
                quorum_url: Some("http://127.0.0.1:1".into()),
                spv_peers: vec!["127.0.0.1:1".into()],
                ..Default::default()
            },
        ))
        .unwrap();
    let synced = f
        .engine
        .block_on({
            let (s, id) = (Arc::clone(&reopened), f.wallet);
            reopened.on_runtime(async move {
                use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;
                let wallet = s.wallet(&id).await?;
                Ok::<_, EngineError>(wallet.state().await.core_wallet.synced_height())
            })
        })
        .unwrap();
    let guard = f.engine.block_on(reopened.replay_guard(f.wallet, 0));
    let progress = reopened.rescan_progress().unwrap();
    eprintln!(
        "ROW58 desktop restart mid-rescan: filter checkpoint {synced}, replay guard {guard:?}, \
         rescan progress {progress:?}"
    );
    assert!(
        synced < 400,
        "the reopened wallet resumes the filter scan at {}, past the rescan's start 400",
        synced + 1
    );
    assert!(
        replaying(guard),
        "spends go through after a restart mid-rescan"
    );
}

/// A cancelled replay is not resumed after a restart: its hold comes back
/// and refuses spends, until a rewind to where it began replays what the
/// cancel skipped.
#[test]
fn a_cancelled_replay_stays_held_across_a_restart() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.advance(1_000);
    f.commit(1_000).unwrap();
    f.rescan(400).unwrap();
    f.advance(600);
    assert!(f.engine.block_on(f.session.cancel_rescan()).unwrap());
    assert!(matches!(f.guard(), Err(EngineError::RescanInterrupted)));
    let f = f.reopen();
    let (synced, guard) = (f.synced(), f.guard());
    eprintln!("ROW58 cancel then restart: filter checkpoint {synced}, replay guard {guard:?}");
    assert_eq!(synced, 1_000, "a cancelled replay is not resumed");
    assert!(
        matches!(guard, Err(EngineError::RescanInterrupted)),
        "the cancel's hold is gone after a restart: {guard:?}"
    );
    f.rescan(400).unwrap();
    assert!(
        replaying(f.guard()),
        "a rescan from its start clears the hold"
    );
}

/// A quit after the record is stored and before the rewind: the resume
/// replays the stored range once, and the record goes when it is back.
#[test]
fn a_quit_between_the_record_and_the_rewind_costs_only_a_replay() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.advance(1_000);
    f.commit(1_000).unwrap();
    f.quit_after_the_record();
    let rescan = f.rescan(400);
    f.assert_quit_before_the_rewind(rescan);
    f.crash_on_close();
    let f = f.reopen();
    let (synced, guard) = (f.synced(), f.guard());
    eprintln!(
        "ROW58 quit between record and rewind: filter checkpoint {synced}, replay guard {guard:?}"
    );
    assert!(
        synced < 400,
        "the replay is not resumed: checkpoint {synced}"
    );
    assert!(replaying(guard));
    f.advance(1_001);
    f.commit(1_001).unwrap();
    assert_eq!(f.record(), None, "the replay is back and stored");
    assert_eq!(f.guard().unwrap(), 1_001);
    let f = f.reopen();
    assert_eq!(f.synced(), 1_001);
    assert_eq!(f.guard().unwrap(), 1_001);
}

impl Fixture {
    /// A rescan from 300, below the birth at 500, stopped where
    /// `start_rescan` has stored its replay record and not yet lowered the
    /// birth, with the checkpoint at 1000; then a filter batch at 1001
    /// commits, and the lower birth is stored. Returns the record once the
    /// commit is applied.
    fn a_commit_between_the_record_and_the_lower_birth(
        &self,
    ) -> Option<crate::replay_record::ReplayRecord> {
        self.credit(1, COIN);
        self.engine
            .block_on(self.session.set_birth_height(self.wallet, 500))
            .unwrap();
        self.advance(1_000);
        self.commit(1_000).unwrap();
        let (s, id) = (Arc::clone(&self.session), self.wallet);
        self.engine
            .block_on(self.session.on_runtime(async move {
                let manager = s.manager()?;
                s.record_rewind(&manager, id, 299).await
            }))
            .unwrap();
        self.advance(1_001);
        self.commit(1_001).unwrap();
        let record = self.record();
        let (s, id) = (Arc::clone(&self.session), self.wallet);
        self.engine
            .block_on(
                self.session
                    .on_runtime(async move { s.store_birth_height(id, 300).await.map(drop) }),
            )
            .unwrap();
        record
    }
}

/// A batch committed above the target after a rescan's record is stored
/// and before its rewind does not end the record (#1234): a quit once the
/// lower birth is stored resumes the replay from it, so the blocks below
/// the old checkpoint are scanned.
#[test]
fn a_commit_before_a_recorded_rewind_takes_effect_keeps_its_record() {
    let f = fixture(false);
    let record = f.a_commit_between_the_record_and_the_lower_birth();
    f.crash_on_close();
    let f = f.reopen();
    let (synced, reopened) = (f.synced(), f.record());
    eprintln!(
        "#1234 commit at 1001 before the rewind to 299, quit after the lower birth: record after the commit {record:?}; reopen: checkpoint {synced}, record {reopened:?}"
    );
    assert_eq!(
        record_shape(record),
        Some((1_000, 299, 0)),
        "the commit ended it"
    );
    assert!(
        synced < 300,
        "the replay is not resumed: checkpoint {synced}"
    );
    assert!(replaying(f.guard()));
}

/// As above, with a clean quit: the close does not end the record either,
/// though the session committed 1001, above its target.
#[test]
fn a_clean_quit_before_a_recorded_rewind_takes_effect_keeps_its_record() {
    let f = fixture(false);
    let record = f.a_commit_between_the_record_and_the_lower_birth();
    let f = f.reopen();
    let (synced, reopened) = (f.synced(), f.record());
    eprintln!(
        "REF1234 commit at 1001 before the rewind to 299, clean quit after the lower birth: record after the commit {record:?}; reopen: checkpoint {synced}, record {reopened:?}"
    );
    assert_eq!(record_shape(record), Some((1_000, 299, 0)));
    assert_eq!(
        reopened.map(|r| r.reached),
        Some(299),
        "the close ended the record"
    );
    assert_eq!(
        synced, 299,
        "the replay is not resumed: checkpoint {synced}"
    );
    assert!(replaying(f.guard()));
}

/// The same record ends once its rewind has taken effect and the replay
/// is back above where the rewind found the checkpoint.
#[test]
fn a_record_kept_for_its_rewind_ends_once_the_replay_is_back() {
    let f = fixture(false);
    let record = f.a_commit_between_the_record_and_the_lower_birth();
    assert!(record.is_some(), "the commit ended it");
    let (s, id) = (Arc::clone(&f.session), f.wallet);
    f.engine
        .block_on(f.session.on_runtime(async move {
            let manager = s.manager()?;
            s.rewind_recorded(&manager, id, 299).await.map(drop)
        }))
        .unwrap();
    assert_eq!(f.synced(), 299);
    f.advance(1_002);
    f.commit(1_002).unwrap();
    assert_eq!(f.record(), None, "the replay is back and stored");
}

/// The replay runs past its target in memory while the persister commits
/// none of it, and a store made before the rewind commits after it: a
/// restart then resumes at or below what is committed.
#[test]
fn a_resume_starts_at_or_below_the_committed_replay() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.advance(1_000);
    f.commit(1_000).unwrap();
    f.rescan(400).unwrap();
    let store = Arc::clone(&f.session.live().unwrap().store);
    *store.fail_store.lock().unwrap() = Some(Box::new(|cs| cs.core.is_some()));
    f.advance(1_200);
    assert!(
        f.commit(1_200).is_err(),
        "the replay's batch is not flushed"
    );
    *store.fail_store.lock().unwrap() = None;
    drop(store);
    f.commit(1_000).unwrap();
    f.settle();
    let f = f.reopen();
    let (synced, guard) = (f.synced(), f.guard());
    eprintln!("ROW58 reached vs commit: filter checkpoint {synced}, replay guard {guard:?}");
    assert!(
        synced < 400,
        "resumed at {}, above the committed replay (nothing above 399)",
        synced + 1
    );
    assert!(replaying(guard));
}

/// A second rewind while the first's replay is not stored: the record
/// replays from the lower start to the higher target.
#[test]
fn overlapping_rewinds_merge_their_replays() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.advance(1_000);
    f.commit(1_000).unwrap();
    f.rescan(400).unwrap();
    f.advance(1_200);
    f.rescan(800).unwrap();
    let f = f.reopen();
    let synced = f.synced();
    f.advance(1_100);
    let guard = f.guard();
    eprintln!(
        "ROW58 overlapping rewinds: filter checkpoint {synced}, replay guard at 1100 {guard:?}"
    );
    assert!(
        synced < 400,
        "resumed at {}, past the first start",
        synced + 1
    );
    assert!(replaying(guard), "done below the second rewind's target");
    f.advance(1_200);
    assert_eq!(f.guard().unwrap(), 1_200);
}

/// A rewind no event announces (platform-wallet's DashPay backfill), once
/// the guard reads it, is resumed after a restart too.
#[test]
fn a_hidden_rewind_the_guard_saw_is_resumed_after_a_restart() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.advance(1_000);
    f.commit(1_000).unwrap();
    f.checkpoint(500);
    assert!(replaying(f.guard()));
    let f = f.reopen();
    let (synced, guard) = (f.synced(), f.guard());
    eprintln!(
        "ROW58 hidden rewind then restart: filter checkpoint {synced}, replay guard {guard:?}"
    );
    assert!(synced <= 500, "resumed at {}, past the rewind", synced + 1);
    assert!(replaying(guard));
}

/// The record goes once a store above its target is committed with the
/// checkpoint back there, not before; a fork lowers its target to the new
/// chain; removing the wallet deletes it.
#[test]
fn a_replay_record_ends_with_its_stored_replay() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.advance(1_000);
    f.commit(1_000).unwrap();
    f.rescan(400).unwrap();
    let started = f.record().expect("recorded before the rewind");
    assert_eq!((started.target, started.reached), (1_000, 399));
    f.commit(1_001).unwrap();
    assert!(f.record().is_some(), "the checkpoint is not back yet");
    f.advance(1_000);
    f.commit(1_000).unwrap();
    assert!(
        f.record().is_some(),
        "a store at the target can predate the rewind"
    );
    f.advance(1_001);
    f.commit(1_001).unwrap();
    assert_eq!(f.record(), None);
    let f = f.reopen();
    assert_eq!(f.synced(), 1_001);
    assert_eq!(f.guard().unwrap(), 1_001);

    f.rescan(400).unwrap();
    (f.session.hub).apply_wallet_event(&platform_wallet::events::WalletEvent::ChainTruncated {
        wallet_id: f.wallet.0,
        height: 900,
        txids: Vec::new(),
        unconfirmed_txids: Vec::new(),
        restored_outpoints: Vec::new(),
        balance: key_wallet::wallet::balance::WalletCoreBalance::new(COIN, 0, 0, 0),
        account_balances: Default::default(),
    });
    let truncated = f.record().expect("still replaying");
    assert_eq!((truncated.target, truncated.reached), (900, 399));

    let wipe = (f.session.vault)
        .authorize(GrantPurpose::Wipe, Some(&f.wallet.0), Credential::None)
        .unwrap()
        .id;
    let appdb = Arc::clone(&f.session.live().unwrap().appdb);
    f.engine
        .block_on(f.session.remove_wallet(f.wallet, wipe))
        .unwrap();
    assert_eq!(
        appdb.setting(&f.wallet.to_string(), "replay").unwrap(),
        None
    );
}

/// A clean close with the replay back and a store at its target committed
/// ends the record: the persistence adapter has committed every event by
/// then. A crash there keeps it, which costs one replay.
#[test]
fn a_clean_close_after_the_replay_ends_its_record() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.advance(1_000);
    f.commit(1_000).unwrap();
    f.rescan(400).unwrap();
    f.batch_in_flight();
    f.advance(1_000);
    f.commit(1_000).unwrap();
    assert!(
        f.record().is_some(),
        "a store at the target can predate the rewind"
    );
    f.crash_on_close();
    let f = f.reopen();
    let crashed = f.synced();
    f.advance(1_000);
    f.commit(1_000).unwrap();
    let f = f.reopen();
    let (synced, guard, record) = (f.synced(), f.guard(), f.record());
    eprintln!(
        "ROW58 clean close after the replay: after a crash {crashed}, after a clean close \
         {synced}, replay guard {guard:?}, record {record:?}"
    );
    assert!(crashed < 400, "a crash keeps the record: {crashed}");
    assert_eq!(synced, 1_000, "a clean close ends the record");
    assert_eq!(guard.unwrap(), 1_000);
    assert_eq!(record, None);
}

/// Seams for coins the store holds.
impl Fixture {
    /// A coin of `value` funded at `height` to a fresh receive address.
    fn late_coin(&self, seed: u8, value: u64, height: u32) -> Utxo {
        let (session, id) = (Arc::clone(&self.session), self.wallet);
        let inner = Arc::clone(&session);
        self.engine
            .block_on(session.on_runtime(async move {
                let wallet = inner.wallet(&id).await?;
                let address = wallet.core().next_receive_address_for_account(0).await?;
                let mut utxo = Utxo::new(
                    OutPoint::new(Txid::from_byte_array([seed; 32]), 0),
                    TxOut {
                        value,
                        script_pubkey: address.script_pubkey(),
                    },
                    address,
                    height,
                    false,
                );
                utxo.is_confirmed = true;
                Ok(utxo)
            }))
            .unwrap()
    }

    /// Puts `utxo` in key-wallet's unspent set, as a replay of its funding
    /// block does.
    fn put_coin(&self, utxo: Utxo) {
        let (session, id) = (Arc::clone(&self.session), self.wallet);
        let inner = Arc::clone(&session);
        self.engine
            .block_on(session.on_runtime(async move {
                let wallet = inner.wallet(&id).await?;
                let mut state = wallet.state_mut().await;
                (state.core_wallet.accounts.standard_bip44_accounts)
                    .get_mut(&key_wallet::ChildIndex::ZERO)
                    .expect("BIP44 account 0")
                    .utxos
                    .insert(utxo.outpoint, utxo);
                Ok(())
            }))
            .unwrap();
    }

    /// The persister commits `core` for the wallet, through the store
    /// platform-wallet writes to.
    fn store_core(&self, core: platform_wallet::changeset::CoreChangeSet) {
        use platform_wallet::changeset::{PlatformWalletChangeSet, PlatformWalletPersistence};
        let (store, id) = (Arc::clone(&self.session.live().unwrap().store), self.wallet);
        self.engine
            .block_on(self.session.on_runtime(async move {
                let changeset = PlatformWalletChangeSet {
                    core: Some(core),
                    ..Default::default()
                };
                tokio::task::spawn_blocking(move || store.store(id.0, changeset))
                    .await?
                    .map_err(|e| EngineError::Storage(e.to_string()))
            }))
            .unwrap();
    }

    /// Whether the coin list offers `outpoint`.
    fn offers(&self, outpoint: OutPoint) -> bool {
        let coins = (self.engine)
            .block_on(self.session.utxos(
                self.wallet,
                CoinFilter {
                    include_locked: true,
                    ..Default::default()
                },
            ))
            .unwrap();
        coins.iter().any(|c| c.outpoint == outpoint)
    }

    fn pay_from_the_draft(&self, draft: &Arc<TxDraft>) -> Result<Arc<PreparedTx>, EngineError> {
        (self.engine).block_on(draft.prepare(self.spend_grant(10_000_000 + FEE_ROOM)))
    }

    fn records(&self) -> Arc<crate::replay_record::ReplayRecords> {
        Arc::clone(&self.session.live().unwrap().replay)
    }
}

fn interrupted<T: std::fmt::Debug>(r: &Result<T, EngineError>) -> bool {
    matches!(r, Err(EngineError::RescanInterrupted))
}

/// The replay has passed a coin's funding block, so the coin is credited
/// again and stored unspent, and not yet the block that spent it, when
/// the app quits. The reopened wallet holds the stored coin: spends wait
/// for the resumed replay, which spends it again. The replay's start follows
/// the store in the background, so it may have reached 160 at the quit, or
/// not: the payment is refused either way until the spend is read again.
#[test]
fn a_quit_after_a_late_coin_replayed_holds_it_until_its_spend_replays() {
    late_coin_held_over_a_quit(false);
}

#[test]
fn a_late_coin_is_held_also_when_the_replays_start_is_past_it() {
    late_coin_held_over_a_quit(true);
}

fn late_coin_held_over_a_quit(followed: bool) {
    use platform_wallet::changeset::CoreChangeSet;
    let f = fixture(false);
    let coin = f.late_coin(7, COIN, 150);
    f.store_core(CoreChangeSet {
        new_utxos: vec![coin.clone()],
        spent_utxos: vec![coin.clone()],
        synced_height: Some(1_000),
        ..Default::default()
    });
    f.advance(1_000);
    f.commit(1_000).unwrap();
    assert!(!f.offers(coin.outpoint), "spent at 700");
    f.rescan(100).unwrap();
    f.put_coin(coin.clone());
    f.store_core(CoreChangeSet {
        new_utxos: vec![coin.clone()],
        synced_height: Some(160),
        ..Default::default()
    });
    f.advance(160);
    assert!(f.offers(coin.outpoint), "the replay credits the coin again");
    if followed {
        eventually("the start at 160", || {
            f.commit(160).unwrap();
            f.settle();
            f.record().map(|r| r.reached) == Some(160)
        });
    }
    f.crash_on_close();
    let f = f.reopen();
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    let (synced, offered, payment) = (
        f.synced(),
        f.offers(coin.outpoint),
        f.pay_from_the_draft(&draft),
    );
    eprintln!(
        "ROW58 late coin quit: filter checkpoint {synced}, stored spent coin offered {offered}, \
         payment {:?}",
        payment.as_ref().map(|p| p.summary().inputs[0].outpoint)
    );
    assert!(offered, "the store keeps the replay's credit");
    match followed {
        true => assert_eq!(synced, 160),
        false => assert!(synced <= 160, "resumed at {}, past the replay", synced + 1),
    }
    assert!(replaying(payment), "the spent coin pays after a restart");
    f.advance(699);
    let payment = f.pay_from_the_draft(&draft);
    assert!(replaying(payment), "its spend is not read again yet");
    f.see_spent(coin.outpoint);
    f.store_core(CoreChangeSet {
        spent_utxos: vec![coin.clone()],
        synced_height: Some(710),
        ..Default::default()
    });
    f.advance(1_001);
    f.commit(1_001).unwrap();
    assert_eq!(f.record(), None, "the replay is back and stored");
    assert!(!f.offers(coin.outpoint));
    assert!(!replaying(f.pay_from_the_draft(&draft)));
}

impl Fixture {
    /// A filter batch SPV commits up to `height`, as key-wallet's manager
    /// reports it: the event goes through platform-wallet's persistence
    /// adapter to the store. Returns once that commit is applied.
    fn scan_to(&self, height: u32) {
        use platform_wallet::key_wallet_manager::WalletInterface;
        let (s, id) = (Arc::clone(&self.session), self.wallet);
        self.engine
            .block_on(self.session.on_runtime(async move {
                let manager = s.manager()?;
                let wm = manager.wallet_manager_arc();
                let mut wm = wm.write().await;
                wm.update_wallet_synced_height(&id.0, height);
                wm.update_wallet_last_processed_height(&id.0, height);
                Ok(())
            }))
            .unwrap();
        (self.session.hub).apply_wallet_event(
            &platform_wallet::events::WalletEvent::SyncHeightAdvanced {
                wallet_id: self.wallet.0,
                height,
            },
        );
        let records = self.records();
        eventually("the batch's commit", || {
            records.last_commit(self.wallet) == Some(height)
        });
        drop(records);
        self.settle();
    }

    /// Scans to 1,001, above a replay's target of 1,000, and on until the
    /// replay's record is gone; the height it reached. The store and the hub
    /// hear of a height apart: when the store is first, the record goes with
    /// a later block.
    fn scan_past_the_replay(&self) -> u32 {
        let mut height = 1_000;
        eventually("the record's end", || {
            height += 1;
            self.scan_to(height);
            self.record().is_none()
        });
        height
    }
}

/// A rescan the app is closed in the middle of again and again: each
/// launch goes on from the blocks already replayed and stored, so the
/// replay gets through and spends come back.
#[test]
fn a_replay_interrupted_at_every_launch_keeps_its_progress() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.spv_starts();
    f.scan_to(1_000);
    f.rescan(400).unwrap();
    let mut f = f;
    let mut starts = vec![f.synced()];
    for height in [550, 700, 850] {
        f.spv_starts();
        f.scan_to(height);
        f.crash_on_close();
        f = f.reopen();
        starts.push(f.synced());
        assert!(replaying(f.guard()), "spends wait for the replay");
    }
    eprintln!("a replay to 1000 interrupted at 550, 700 and 850 starts at {starts:?}");
    assert_eq!(starts, [399, 550, 700, 850]);
    let back = f.scan_past_the_replay();
    assert_eq!(f.guard().unwrap(), back);
}

/// Seams for a scan that runs while the checkpoint moves.
impl Fixture {
    /// SPV starts: from here on commits can be in flight.
    fn spv_starts(&self) {
        let s = Arc::clone(&self.session);
        self.engine
            .block_on(self.session.on_runtime(async move {
                let live = s.live()?;
                live.replay.scan_starts(&live.manager).await;
                Ok(())
            }))
            .unwrap();
    }

    /// Where a relaunch after a crash resumes, and the wallet then.
    fn relaunch_after_a_crash(self) -> (Fixture, u32) {
        self.crash_on_close();
        let f = self.reopen();
        let start = f.synced();
        (f, start)
    }

    /// A batch was in flight at this session's rewinds: none of its commits
    /// tells what of the replay is stored, so the replay's start stays.
    fn batch_in_flight(&self) {
        self.records().lose_scan(self.wallet);
    }

    fn replay_start(&self) -> Option<u32> {
        self.record().map(|r| r.reached)
    }
}

/// A batch committed after a rewind, whose height the scan reported before
/// it, does not move the start: the blocks below it are not replayed yet.
/// The library does not mark what is in flight at our rewind, so nothing
/// after it counts either until the next launch.
#[test]
fn a_batch_in_flight_at_a_rewind_does_not_move_the_replays_start() {
    use platform_wallet::key_wallet_manager::WalletInterface;
    let f = fixture(false);
    f.credit(1, COIN);
    f.spv_starts();
    f.scan_to(1_000);
    let barriers = Arc::new((std::sync::Barrier::new(2), std::sync::Barrier::new(2)));
    let store = Arc::clone(&f.session.live().unwrap().store);
    *store.hold_store.lock().unwrap() = Some((
        Box::new(|cs| cs.core.as_ref().is_some_and(|c| c.synced_height.is_some())),
        Arc::clone(&barriers),
    ));
    let report = |height| {
        let (s, id) = (Arc::clone(&f.session), f.wallet);
        f.engine
            .block_on(f.session.on_runtime(async move {
                let wm = s.manager()?.wallet_manager_arc();
                wm.write().await.update_wallet_synced_height(&id.0, height);
                Ok(())
            }))
            .unwrap();
    };
    report(1_010);
    barriers.0.wait();
    f.rescan(400).unwrap();
    report(700);
    barriers.1.wait();
    let records = f.records();
    eventually("the commits", || records.last_commit(f.wallet) == Some(700));
    drop((records, store));
    f.scan_to(800);
    assert_eq!(f.replay_start(), Some(399));
    let (f, start) = f.relaunch_after_a_crash();
    assert_eq!(start, 399);
    // Nothing is in flight at the relaunch's rewind.
    f.spv_starts();
    f.scan_to(750);
    let (f, start) = f.relaunch_after_a_crash();
    assert_eq!(start, 750);
    assert!(replaying(f.guard()));
}

/// The replay credits a coin again below where it is stored and not yet the
/// block that spent it: a crash after each step resumes below the spend,
/// refuses spends, and the coin is spent once its spend replays.
#[test]
fn a_crash_after_each_step_of_a_replay_never_offers_a_spent_coin() {
    use platform_wallet::changeset::CoreChangeSet;
    let f = fixture(false);
    f.spv_starts();
    let coin = f.late_coin(7, COIN, 150);
    f.store_core(CoreChangeSet {
        new_utxos: vec![coin.clone()],
        spent_utxos: vec![coin.clone()],
        ..Default::default()
    });
    f.scan_to(1_000);
    f.rescan(100).unwrap();
    let credit = |f: &Fixture| {
        f.put_coin(coin.clone());
        f.store_core(CoreChangeSet {
            new_utxos: vec![coin.clone()],
            ..Default::default()
        });
    };
    let refused = |f: &Fixture| {
        let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
        replaying(f.pay_from_the_draft(&draft))
    };
    // Crashed before any batch of the replay is stored.
    let (f, start) = f.relaunch_after_a_crash();
    assert_eq!(start, 99);
    assert!(refused(&f));
    // The coin's block is stored, and not its batch.
    credit(&f);
    let (f, start) = f.relaunch_after_a_crash();
    assert_eq!(start, 99);
    assert!(f.offers(coin.outpoint) && refused(&f), "credited again");
    // Its batch, and one more, below the spend at 700.
    credit(&f);
    f.scan_to(160);
    let (f, start) = f.relaunch_after_a_crash();
    assert_eq!(start, 160);
    assert!(f.offers(coin.outpoint) && refused(&f));
    f.scan_to(690);
    let (f, start) = f.relaunch_after_a_crash();
    assert_eq!(start, 690);
    assert!(f.offers(coin.outpoint) && refused(&f));
    // The spend's block, then its batch.
    let spend = |f: &Fixture| {
        f.see_spent(coin.outpoint);
        f.store_core(CoreChangeSet {
            spent_utxos: vec![coin.clone()],
            ..Default::default()
        });
    };
    spend(&f);
    let (f, start) = f.relaunch_after_a_crash();
    assert_eq!(start, 690);
    assert!(refused(&f));
    f.scan_to(710);
    let (f, start) = f.relaunch_after_a_crash();
    assert_eq!(start, 710);
    assert!(!f.offers(coin.outpoint) && refused(&f));
    let back = f.scan_past_the_replay();
    assert_eq!(f.guard().unwrap(), back);
    assert!(!f.offers(coin.outpoint));
}

/// The library lowers the checkpoint below the noted start (its contacts'
/// backfill) and the scan credits a coin there: the start is stored below
/// the coin before the coin is, so a crash replays its spend. When it
/// cannot be, the coin is not stored.
#[test]
fn a_coin_credited_below_the_noted_start_lowers_it_first() {
    use platform_wallet::changeset::CoreChangeSet;
    let f = fixture(false);
    f.credit(1, COIN);
    f.spv_starts();
    f.scan_to(1_000);
    f.rescan(100).unwrap();
    f.scan_to(700);
    assert_eq!(f.replay_start(), Some(700));
    f.checkpoint(300);
    let coin = f.late_coin(7, COIN, 350);
    let credit = || CoreChangeSet {
        new_utxos: vec![coin.clone()],
        ..Default::default()
    };
    f.store_core(credit());
    assert_eq!(f.replay_start(), Some(349));
    let (f, start) = f.relaunch_after_a_crash();
    assert_eq!(start, 349);
    assert!(replaying(f.guard()));

    f.spv_starts();
    f.scan_to(700);
    assert_eq!(f.replay_start(), Some(700));
    f.checkpoint(300);
    let records = f.records();
    let fail = |on| (records.fail_writes).store(on, std::sync::atomic::Ordering::SeqCst);
    fail(true);
    use platform_wallet::changeset::{PlatformWalletChangeSet, PlatformWalletPersistence};
    let (store, id) = (Arc::clone(&f.session.live().unwrap().store), f.wallet);
    let changeset = PlatformWalletChangeSet {
        core: Some(credit()),
        ..Default::default()
    };
    let refused = f
        .engine
        .block_on(f.session.on_runtime(async move {
            Ok(tokio::task::spawn_blocking(move || store.store(id.0, changeset)).await?)
        }))
        .unwrap();
    fail(false);
    assert!(refused.is_err(), "stored above a start that is not lowered");
}

/// The replay's progress could not be stored: what the store holds is read
/// again before a coin below it is.
#[test]
fn a_coin_credited_below_the_start_after_a_failed_write_lowers_it() {
    use platform_wallet::changeset::CoreChangeSet;
    let f = fixture(false);
    f.credit(1, COIN);
    f.spv_starts();
    f.scan_to(1_000);
    f.rescan(100).unwrap();
    f.scan_to(300);
    let records = f.records();
    let fail = |on| (records.fail_writes).store(on, std::sync::atomic::Ordering::SeqCst);
    fail(true);
    f.scan_to(700);
    fail(false);
    f.checkpoint(200);
    let coin = f.late_coin(7, COIN, 250);
    f.store_core(CoreChangeSet {
        new_utxos: vec![coin],
        ..Default::default()
    });
    drop(records);
    assert_eq!(f.relaunch_after_a_crash().1, 249);
}

/// A start goes up only once the wallet store's own log is synced.
#[cfg(unix)]
#[test]
fn a_wallet_store_whose_log_cannot_be_synced_keeps_the_start() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.spv_starts();
    f.scan_to(1_000);
    f.rescan(100).unwrap();
    f.scan_to(300);
    let log = f.session.data_dir().join("wallet.sqlite-wal");
    let aside = log.with_extension("aside");
    // SQLite goes on with the file it has open.
    std::fs::rename(&log, &aside).unwrap();
    std::fs::create_dir(&log).unwrap();
    f.scan_to(700);
    assert_eq!(f.replay_start(), Some(300));
    std::fs::remove_dir(&log).unwrap();
    std::fs::rename(&aside, &log).unwrap();
    f.scan_to(800);
    assert_eq!(f.replay_start(), Some(800));
}

/// The start follows the first batch of a session and then waits, so a long
/// rescan does not wait for the disk at every batch; the record still goes
/// when the replay is back.
#[test]
fn a_replays_start_follows_the_first_batch_and_then_at_intervals() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.spv_starts();
    f.scan_to(1_000);
    f.rescan(100).unwrap();
    let records = f.records();
    let every = |duration| *records.follow_every.lock().unwrap() = duration;
    every(crate::replay_record::FOLLOW_EVERY * 360);
    let syncs = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let count = Arc::clone(&syncs);
    *records.on_sync.lock().unwrap() = Some(Box::new(move || {
        count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }));
    for height in [200, 300, 400, 500] {
        f.scan_to(height);
        assert_eq!(f.replay_start(), Some(200), "at {height}");
    }
    every(std::time::Duration::ZERO);
    f.scan_to(600);
    assert_eq!(f.replay_start(), Some(600));
    every(crate::replay_record::FOLLOW_EVERY * 360);
    f.scan_to(700);
    f.scan_to(1_001);
    eventually("the record's end", || f.record().is_none());
    assert_eq!(syncs.load(std::sync::atomic::Ordering::SeqCst), 3);
}

/// The store and the hub hear of a rescan's last height apart. When the store
/// is first, the hub still counts the wallet as rescanning, and the record
/// stays; it goes as soon as the hub has heard too, not only with the next
/// block.
#[test]
fn a_replay_stored_before_the_hub_hears_of_its_end_ends_with_the_hub() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.spv_starts();
    f.scan_to(1_000);
    f.rescan(100).unwrap();
    let hub = &f.session.hub;
    let rescan = |resume_height, reached| {
        let mut rescan = hub.rescan();
        let wallet = rescan.as_mut().unwrap().wallets.get_mut(&f.wallet).unwrap();
        (wallet.resume_height, wallet.reached) = (resume_height, reached);
    };
    // Whatever height the hub hears of, it is not back yet.
    rescan(u32::MAX, None);
    f.scan_to(1_001);
    assert!(f.record().is_some(), "stored, and the hub still waits");
    // It hears of the last height now.
    rescan(1_000, Some(700));
    hub.apply_wallet_event(&platform_wallet::events::WalletEvent::SyncHeightAdvanced {
        wallet_id: f.wallet.0,
        height: 1_001,
    });
    eventually("the record's end", || f.record().is_none());
    assert!(!replaying(f.guard()));
}

/// The last height is stored, and heard of by the hub, while the wallet is
/// still being opened or an abandon of it runs: the record stays, and goes as
/// soon as that is over, not only with the next block.
#[test]
fn a_replay_that_ends_while_the_hub_holds_the_wallet_ends_after_that() {
    for opening in [true, false] {
        let f = fixture(false);
        f.credit(1, COIN);
        f.spv_starts();
        f.scan_to(1_000);
        f.rescan(100).unwrap();
        let hub = &f.session.hub;
        let abandon = (!opening).then(|| hub.abandon_batch(f.wallet));
        if opening {
            hub.update_wallet_state(f.wallet, |s| s.loading = true);
        }
        f.scan_to(1_001);
        hub.apply_wallet_event(&platform_wallet::events::WalletEvent::SyncHeightAdvanced {
            wallet_id: f.wallet.0,
            height: 1_001,
        });
        f.settle();
        assert!(!hub.rescan().as_ref().unwrap().replaying(&f.wallet));
        assert!(f.record().is_some(), "held, opening: {opening}");
        drop(abandon);
        if opening {
            hub.note_opened(f.wallet);
        }
        eventually("the record's end", || f.record().is_none());
        assert!(!replaying(f.guard()));
    }
}

/// Seams for commits that come faster than the start follows them.
impl Fixture {
    /// A rescan from 100 whose start has just followed the batch at 200.
    fn replay_followed_to_200(every: std::time::Duration) -> Fixture {
        let f = fixture(false);
        f.credit(1, COIN);
        f.spv_starts();
        f.scan_to(1_000);
        f.rescan(100).unwrap();
        *f.records().follow_every.lock().unwrap() = every;
        f.scan_to(200);
        assert_eq!(f.replay_start(), Some(200));
        f
    }
}

const NOT_SOON: std::time::Duration = std::time::Duration::from_secs(3_600);

/// Several batches are committed at once and then none for a long time: the
/// start follows the last of them when its time has come.
#[test]
fn a_replays_start_follows_the_last_of_a_group_of_batches() {
    let f = Fixture::replay_followed_to_200(Duration::from_secs(1));
    for height in [300, 400, 500] {
        f.scan_to(height);
    }
    eventually("the start at 500", || f.replay_start() == Some(500));
}

/// The scan is lowered before the time of a held back batch has come: that
/// batch no longer counts, whoever lowered it.
#[test]
fn a_held_back_batch_does_not_count_after_a_rewind() {
    for by_the_library in [false, true] {
        let f = Fixture::replay_followed_to_200(Duration::from_secs(1));
        f.scan_to(500);
        let held_back = f.replay_start() == Some(200);
        match by_the_library {
            true => {
                f.checkpoint(300);
                f.cover_a_contact(300, Some(300)).unwrap();
            }
            false => {
                let (s, id) = (Arc::clone(&f.session), f.wallet);
                f.engine
                    .block_on(f.session.on_runtime(async move {
                        let manager = s.manager()?;
                        s.record_rewind(&manager, id, 300).await?;
                        s.rewind_recorded(&manager, id, 300).await
                    }))
                    .unwrap();
            }
        }
        std::thread::sleep(Duration::from_millis(1_500));
        f.settle();
        let start = f.replay_start().unwrap();
        // A slow machine may have let the batch's time come before.
        assert!(!held_back || start <= 300, "{by_the_library}: {start}");
    }
}

/// A clean close stores where the replay is, however recently the start
/// moved; a crash leaves it at what was stored.
#[test]
fn a_clean_close_stores_where_a_replay_is() {
    for (crash, start) in [(false, 500), (true, 200)] {
        let f = Fixture::replay_followed_to_200(NOT_SOON);
        f.scan_to(500);
        assert_eq!(f.replay_start(), Some(200));
        if crash {
            f.crash_on_close();
        }
        let f = f.reopen();
        assert_eq!((f.synced(), f.replay_start()), (start, Some(start)));
        assert!(replaying(f.guard()));
    }
}

/// The last batch is committed as the app is closed: the close waits for
/// it, and the start follows it.
#[test]
fn a_clean_close_waits_for_its_last_batch() {
    let f = Fixture::replay_followed_to_200(NOT_SOON);
    let pause = Arc::new(crate::coins::TestPause::default());
    *f.records().pause_commit.lock().unwrap() = Some(Arc::clone(&pause));
    f.advance(500);
    f.commit(500).unwrap();
    eventually("the commit's pause", || {
        pause.reached.load(std::sync::atomic::Ordering::SeqCst)
    });
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        pause.release.notify_one();
    });
    assert_eq!(f.reopen().synced(), 500);
    release.join().unwrap();
}

/// The notes of the last batches take longer than a close waits: it goes on
/// without them, and no start is written behind its back.
#[test]
fn a_close_that_has_waited_long_enough_starts_no_write() {
    let f = Fixture::replay_followed_to_200(NOT_SOON);
    let pause = Arc::new(crate::coins::TestPause::default());
    *f.records().pause_commit.lock().unwrap() = Some(Arc::clone(&pause));
    f.advance(500);
    f.commit(500).unwrap();
    eventually("the commit's pause", || {
        pause.reached.load(std::sync::atomic::Ordering::SeqCst)
    });
    let (records, manager) = (f.records(), f.session.manager().unwrap());
    f.engine.block_on(records.close(&manager, &f.session.hub));
    pause.release.notify_one();
    f.settle();
    assert_eq!(f.replay_start(), Some(200));
}

/// A close counts nothing of a session with a store that failed, or whose
/// scan was lowered with a batch in flight.
#[test]
fn a_clean_close_keeps_the_start_when_what_is_stored_is_not_known() {
    for failed in [true, false] {
        let f = Fixture::replay_followed_to_200(NOT_SOON);
        f.scan_to(500);
        match failed {
            true => f.records().note_store_failed(f.wallet),
            false => f.batch_in_flight(),
        }
        assert_eq!(f.reopen().synced(), 200, "failed: {failed}");
    }
}

/// A phone puts the app in the background, which may be the last it hears:
/// the start follows at once.
#[test]
fn a_replays_start_follows_when_the_app_may_end() {
    let f = Fixture::replay_followed_to_200(NOT_SOON);
    f.scan_to(500);
    assert_eq!(f.replay_start(), Some(200));
    f.session.keep_rescan_progress();
    eventually("the start at 500", || f.replay_start() == Some(500));
    f.scan_to(600);
    assert_eq!(f.replay_start(), Some(500));
}

/// The old chain's batch at 1,001 is stored and would end the rescan's
/// record, but does so only later: an abandon still runs, or the note of its
/// commit waits. Meanwhile a fork takes the wallet back to 1,000 and it scans
/// the new chain's 1,001, not stored yet. The record stays: a crash would
/// leave the old chain's checkpoint in the store, and the new chain's block
/// would never be scanned.
#[test]
fn an_old_chains_batch_that_would_end_a_record_late_leaves_it() {
    for held in [true, false] {
        let f = fixture(false);
        f.credit(1, COIN);
        f.spv_starts();
        f.scan_to(1_000);
        f.rescan(100).unwrap();
        let hub = &f.session.hub;
        let abandon = held.then(|| hub.abandon_batch(f.wallet));
        let pause = Arc::new(crate::coins::TestPause::default());
        if !held {
            *f.records().pause_commit.lock().unwrap() = Some(Arc::clone(&pause));
        }
        f.advance(1_001);
        f.commit(1_001).unwrap();
        match held {
            true => f.settle(),
            false => eventually("the commit's pause", || {
                pause.reached.load(std::sync::atomic::Ordering::SeqCst)
            }),
        }
        f.truncate(1_000);
        f.advance(1_001);
        drop(abandon);
        pause.release.notify_one();
        let record = f.record();
        assert_eq!(
            record.map(|r| (r.target, r.forked_from)),
            Some((1_000, 1_001)),
            "held: {held}"
        );
        let (f, start) = f.relaunch_after_a_crash();
        assert!(start <= 1_000, "held: {held}: starts at {start}");
        // The new chain past the old one's height ends it.
        f.spv_starts();
        f.scan_to(1_001);
        assert!(f.record().is_some(), "held: {held}");
        f.scan_to(1_002);
        eventually("the record's end", || f.record().is_none());
    }
}

/// A batch that would have ended a wallet's record does not end the one of the
/// same wallet removed and imported again.
#[test]
fn a_removed_wallets_last_batch_does_not_end_the_record_of_its_next_import() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.spv_starts();
    f.scan_to(1_000);
    f.rescan(100).unwrap();
    let hub = &f.session.hub;
    let abandon = hub.abandon_batch(f.wallet);
    f.scan_to(1_001);
    assert!(f.record().is_some());
    assert!(!f.session.rescan_running());
    (f.engine)
        .block_on((f.session).remove_wallet(f.wallet, f.wipe_grant(f.wallet)))
        .unwrap();
    assert_eq!(f.import_again().unwrap(), f.wallet);
    f.advance(500);
    f.rescan(100).unwrap();
    f.advance(501);
    let before = f.record();
    assert!(before.is_some_and(|r| r.target == 500));
    drop(abandon);
    assert_eq!(f.record(), before);
}

/// The note of a wallet's last batch is being applied, and that takes long. It
/// goes on once the same wallet is imported again and has scanned past the
/// target of its new record: that stays, also when the wallet was closed and
/// opened in between.
#[test]
fn a_batch_applied_after_its_wallet_was_imported_again_ends_no_record() {
    for reopened in [false, true] {
        let f = fixture(false);
        f.credit(1, COIN);
        f.spv_starts();
        f.scan_to(1_000);
        f.rescan(100).unwrap();
        let records = f.records();
        let pause = Arc::new(crate::coins::TestPause::default());
        *records.pause_commit.lock().unwrap() = Some(Arc::clone(&pause));
        f.advance(1_001);
        f.commit(1_001).unwrap();
        eventually("the commit's pause", || {
            pause.reached.load(std::sync::atomic::Ordering::SeqCst)
        });
        assert!(!f.session.rescan_running());
        (f.engine)
            .block_on((f.session).remove_wallet(f.wallet, f.wipe_grant(f.wallet)))
            .unwrap();
        assert_eq!(f.import_again().unwrap(), f.wallet);
        f.advance(500);
        f.rescan(100).unwrap();
        if reopened {
            f.reopen_wallet();
        }
        f.advance(501);
        let before = f.engine.block_on(records.get(f.wallet)).unwrap();
        assert!(before.is_some_and(|r| r.target == 500));
        pause.release.notify_one();
        assert_eq!(f.record(), before, "reopened: {reopened}");
    }
}

/// The note of a removed wallet's batch comes only after one of the same
/// wallet imported again, whose record is due to end once the hub lets go of
/// it: it does end then, and not only at the next batch.
#[test]
fn a_late_note_of_a_removed_wallet_does_not_keep_the_next_imports_record() {
    use crate::replay_record::ReplayNote;
    let f = fixture(false);
    f.credit(1, COIN);
    f.spv_starts();
    f.scan_to(1_000);
    (f.engine)
        .block_on((f.session).remove_wallet(f.wallet, f.wipe_grant(f.wallet)))
        .unwrap();
    assert_eq!(f.import_again().unwrap(), f.wallet);
    f.advance(500);
    f.rescan(100).unwrap();
    let (wallet, records) = (f.wallet, f.records());
    let loading = |on| (f.session.hub).update_wallet_state(wallet, |s| s.loading = on);
    loading(true);
    f.scan_to(501);
    assert!(f.record().is_some(), "held");
    let height = 1_001;
    records.note_late(ReplayNote::Committed { wallet, height }, 1);
    f.settle();
    loading(false);
    records.note(ReplayNote::Unheld(wallet));
    assert_eq!(f.record(), None);
}

/// A wallet leaves its record behind for the session: it was removed and its
/// app.sqlite rows could not be deleted, so that a late note reads the record
/// again; or the restore that added it was taken back. The rescan of its next
/// import is stored all the same.
#[test]
fn a_record_left_by_a_removal_does_not_stand_for_the_next_imports() {
    let stored = [false, true].map(|taken_back| {
        let f = fixture(false);
        f.credit(1, COIN);
        f.spv_starts();
        f.scan_to(1_000);
        f.rescan(100).unwrap();
        let pause = Arc::new(crate::coins::TestPause::default());
        *f.records().pause_commit.lock().unwrap() = Some(Arc::clone(&pause));
        f.advance(1_001);
        f.commit(1_001).unwrap();
        eventually("the commit's pause", || {
            pause.reached.load(std::sync::atomic::Ordering::SeqCst)
        });
        assert!(!f.session.rescan_running());
        if taken_back {
            let (s, id) = (Arc::clone(&f.session), f.wallet);
            (f.engine)
                .block_on((f.session).on_runtime(async move { s.remove_registered(id).await }))
                .unwrap();
        } else {
            let file = f.session.data_dir().join(dw_appdb::APP_DB_FILE);
            let db = rusqlite::Connection::open(file).unwrap();
            db.execute_batch(
                "CREATE TRIGGER keep BEFORE DELETE ON settings_kv WHEN OLD.key = 'replay'
                 BEGIN SELECT RAISE(ABORT, 'test: not deleted'); END;",
            )
            .unwrap();
            (f.engine)
                .block_on((f.session).remove_wallet(f.wallet, f.wipe_grant(f.wallet)))
                .unwrap_err();
            db.execute_batch("DROP TRIGGER keep").unwrap();
        }
        pause.release.notify_one();
        f.settle();
        assert_eq!(f.import_again().unwrap(), f.wallet);
        f.advance(500);
        f.rescan(200).unwrap();
        f.stored_record().is_some()
    });
    assert_eq!(stored, [true, true], "removed, taken back");
}

/// Two wallets rescan, and one is closed: its start follows what is stored,
/// and nothing is written for the other.
#[test]
fn a_wallets_close_stores_nothing_of_another_wallets_replay() {
    let mut f = fixture(false);
    let one = f.wallet;
    let two = f.import_watch_only(&f.first_xpub()).unwrap();
    assert_ne!(one, two);
    f.spv_starts();
    let both = |f: &mut Fixture, height| {
        for wallet in [one, two] {
            f.wallet = wallet;
            f.scan_to(height);
        }
    };
    both(&mut f, 1_000);
    let s = Arc::clone(&f.session);
    (f.engine)
        .block_on(
            (f.session)
                .on_runtime(async move { s.start_rescan(vec![one, two], 100, |_| 100).await }),
        )
        .unwrap();
    *f.records().follow_every.lock().unwrap() = NOT_SOON;
    both(&mut f, 200);
    both(&mut f, 500);
    assert_eq!(f.replay_start(), Some(200));
    f.reopen_wallet();
    assert_eq!(f.replay_start(), Some(500), "the closed one");
    f.wallet = one;
    assert_eq!(f.replay_start(), Some(200), "the other");
}

/// A wallet closed while the app goes on keeps what its rescan has stored,
/// however recently the start moved.
#[test]
fn a_wallet_closed_in_a_replay_stores_where_it_is() {
    let f = Fixture::replay_followed_to_200(NOT_SOON);
    f.scan_to(500);
    assert_eq!(f.replay_start(), Some(200));
    f.reopen_wallet();
    assert_eq!((f.synced(), f.replay_start()), (500, Some(500)));
    assert!(replaying(f.guard()));
}

/// A wallet closed and opened again while SPV runs has its replay resumed
/// there and then, and the start follows it in that session too.
#[test]
fn a_replay_of_a_wallet_opened_while_spv_runs_is_followed() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.spv_starts();
    f.scan_to(1_000);
    f.rescan(100).unwrap();
    f.scan_to(300);
    f.reopen_wallet();
    assert_eq!((f.synced(), f.replay_start()), (300, Some(300)));
    // One commit may have been under way when the wallet was closed.
    for (height, start) in [(400, 300), (500, 500), (600, 600)] {
        f.scan_to(height);
        assert_eq!(f.replay_start(), Some(start), "at {height}");
    }
    assert_eq!(f.relaunch_after_a_crash().1, 600);
}

/// A record that could not be read is read again before a coin that may be
/// below its start is stored.
#[test]
fn a_coin_credited_while_the_record_does_not_read_lowers_the_start() {
    use platform_wallet::changeset::CoreChangeSet;
    let f = fixture(false);
    f.credit(1, COIN);
    f.spv_starts();
    f.scan_to(1_000);
    f.rescan(100).unwrap();
    f.scan_to(700);
    let records = f.records();
    let fail = |on| (records.fail_reads).store(on, std::sync::atomic::Ordering::SeqCst);
    // As at an open whose read failed: nothing of the record is known.
    f.engine.block_on(records.forget(f.wallet));
    fail(true);
    assert!(f.engine.block_on(records.get(f.wallet)).is_err());
    fail(false);
    f.checkpoint(200);
    let coin = f.late_coin(7, COIN, 250);
    f.store_core(CoreChangeSet {
        new_utxos: vec![coin],
        ..Default::default()
    });
    drop(records);
    assert_eq!(f.relaunch_after_a_crash().1, 249);
}

/// A wallet closed since the start of the session has its record read as it
/// opens: a coin SPV stores before the replay is resumed lowers the start.
#[test]
fn a_coin_credited_before_an_opened_wallets_replay_resumes_lowers_the_start() {
    use platform_wallet::changeset::CoreChangeSet;
    let f = fixture(false);
    f.credit(1, COIN);
    f.spv_starts();
    f.scan_to(1_000);
    f.rescan(100).unwrap();
    f.scan_to(700);
    let coin = f.late_coin(7, COIN, 250);
    f.engine
        .block_on(f.session.unload_wallet(f.wallet))
        .unwrap();
    f.engine.block_on(f.records().forget(f.wallet));
    let pause = Arc::new(crate::coins::TestPause::default());
    *f.session.hub.pause_claims.lock().unwrap() = Some(Arc::clone(&pause));
    let load = {
        let (s, id) = (Arc::clone(&f.session), f.wallet);
        f.session.rt.spawn(async move { s.load_wallet(id).await })
    };
    eventually("the open's pause", || {
        pause.reached.load(std::sync::atomic::Ordering::SeqCst)
    });
    f.store_core(CoreChangeSet {
        new_utxos: vec![coin],
        ..Default::default()
    });
    pause.release.notify_one();
    f.engine.block_on(load).unwrap().unwrap();
    assert_eq!((f.synced(), f.replay_start()), (249, Some(249)));
}

/// A cancel that did not happen puts the record back, and not above a start
/// lowered meanwhile.
#[test]
fn a_record_put_back_keeps_a_start_lowered_since() {
    use platform_wallet::changeset::CoreChangeSet;
    let f = fixture(false);
    f.credit(1, COIN);
    f.spv_starts();
    f.scan_to(1_000);
    f.rescan(100).unwrap();
    f.scan_to(700);
    let records = f.records();
    let cancel = records.note_cancel(f.wallet, 700, 1_000);
    let old = f.engine.block_on(cancel).unwrap();
    let coin = f.late_coin(7, COIN, 250);
    f.store_core(CoreChangeSet {
        new_utxos: vec![coin],
        ..Default::default()
    });
    f.engine.block_on(records.restore(f.wallet, old)).unwrap();
    let record = f.record().unwrap();
    assert_eq!((record.reached, record.cancelled), (249, false));
}

/// An abandon's rewind that is recorded and not made yet keeps the start,
/// whatever the scan stores above it meanwhile.
#[test]
fn a_rewind_an_abandon_recorded_keeps_the_replays_start() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.spv_starts();
    f.scan_to(1_000);
    f.rescan(100).unwrap();
    f.scan_to(300);
    let ahead = |checkpoint| {
        let (s, id) = (Arc::clone(&f.session), f.wallet);
        f.engine
            .block_on(f.session.on_runtime(async move {
                let wm = s.manager()?.wallet_manager_arc();
                let wm = wm.write().await;
                let info = wm.get_wallet_info(&id.0).unwrap();
                s.record_rewind_locked(id, info, checkpoint).await
            }))
            .unwrap();
    };
    ahead(150);
    assert_eq!(f.replay_start(), Some(150));
    f.scan_to(400);
    f.scan_to(500);
    assert_eq!(f.replay_start(), Some(150));
    f.recorded_rewind(150);
    f.scan_to(200);
    assert_eq!(f.replay_start(), Some(200), "made since");
    // Its blocks are applied above the scan, which has not come to them.
    ahead(210);
    f.scan_to(220);
    assert_eq!(f.replay_start(), Some(200));
    f.recorded_rewind(210);
    f.scan_to(230);
    assert_eq!(f.replay_start(), Some(230));
}

/// After the library lowers the checkpoint, one commit may have been under
/// way: the start follows from the one after it.
#[test]
fn a_replay_the_library_rewound_is_followed_again() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.spv_starts();
    f.scan_to(1_000);
    f.rescan(100).unwrap();
    f.scan_to(300);
    f.checkpoint(200);
    for (height, start) in [(400, 300), (500, 300), (600, 600)] {
        f.scan_to(height);
        assert_eq!(f.replay_start(), Some(start), "at {height}");
    }
    assert_eq!(f.relaunch_after_a_crash().1, 600);
}

/// A rewind that is recorded and not made yet is the record's start,
/// whatever the scan stores above it meanwhile.
#[test]
fn a_rewind_recorded_ahead_keeps_the_replays_start() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.spv_starts();
    f.scan_to(1_000);
    f.rescan(100).unwrap();
    f.scan_to(700);
    let (s, id) = (Arc::clone(&f.session), f.wallet);
    f.engine
        .block_on(f.session.on_runtime(async move {
            let manager = s.manager()?;
            s.record_rewind(&manager, id, 299).await
        }))
        .unwrap();
    assert_eq!(f.replay_start(), Some(299));
    f.scan_to(800);
    f.scan_to(900);
    assert_eq!(f.replay_start(), Some(299));
    let (f, start) = f.relaunch_after_a_crash();
    assert_eq!(start, 299);
    assert!(replaying(f.guard()));
}

/// Rewinds on top of each other: a lower one takes the start down, a higher
/// one leaves it where the first replay is stored.
#[test]
fn a_rewind_during_a_replay_keeps_the_lower_start() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.spv_starts();
    f.scan_to(1_000);
    f.rescan(100).unwrap();
    f.scan_to(700);
    f.recorded_rewind(299);
    assert_eq!(f.replay_start(), Some(299));
    f.scan_to(600);
    assert_eq!(f.replay_start(), Some(600));
    let (f, start) = f.relaunch_after_a_crash();
    assert_eq!(start, 600);
    f.spv_starts();
    f.scan_to(800);
    f.recorded_rewind(750);
    assert_eq!(f.replay_start(), Some(750));
    assert_eq!(f.record().map(|r| r.target), Some(1_000));
    f.scan_to(760);
    assert_eq!(f.relaunch_after_a_crash().1, 760);
}

impl Fixture {
    fn recorded_rewind(&self, checkpoint: u32) {
        let (s, id) = (Arc::clone(&self.session), self.wallet);
        self.engine
            .block_on(self.session.on_runtime(async move {
                let manager = s.manager()?;
                s.rewind_recorded(&manager, id, checkpoint).await.map(drop)
            }))
            .unwrap();
    }
}

/// A cancelled replay holds spends from what it stored, whatever the scan
/// stores after it: a relaunch keeps the hold and a rescan from it ends it.
#[test]
fn a_cancelled_replays_hold_stays_at_what_it_stored() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.spv_starts();
    f.scan_to(1_000);
    f.rescan(100).unwrap();
    f.scan_to(700);
    assert!(f.engine.block_on(f.session.cancel_rescan()).unwrap());
    f.scan_to(1_010);
    f.scan_to(1_020);
    let record = f.record().unwrap();
    assert_eq!((record.reached, record.cancelled), (700, true));
    let (f, start) = f.relaunch_after_a_crash();
    assert_eq!(start, 1_020, "not resumed");
    assert!(interrupted(&f.guard()));
    f.recorded_rewind(701);
    assert!(interrupted(&f.guard()), "block 701 is not replayed");
    f.recorded_rewind(700);
    assert!(replaying(f.guard()));
}

/// A fork below the noted start takes it down to the fork, and the start
/// follows the new chain from there.
#[test]
fn a_fork_below_the_noted_start_lowers_it() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.spv_starts();
    f.scan_to(1_000);
    f.rescan(100).unwrap();
    f.scan_to(950);
    assert_eq!(f.replay_start(), Some(950));
    f.truncate(900);
    let record = f.record().unwrap();
    assert_eq!((record.reached, record.target), (900, 900));
    // One old-chain commit may have been under way at the fork.
    f.scan_to(902);
    assert_eq!(f.replay_start(), Some(900));
    f.scan_to(904);
    f.scan_to(906);
    let record = f.record().unwrap();
    assert_eq!((record.reached, record.target), (906, 906));
    let (f, start) = f.relaunch_after_a_crash();
    assert_eq!(start, 906);
    let back = f.scan_past_the_replay();
    assert_eq!(f.guard().unwrap(), back);
}

/// Once a store of the wallet failed, its later checkpoints are not
/// followed: what the failed one held is not on disk.
#[test]
fn a_failed_store_ends_the_replays_progress() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.spv_starts();
    f.scan_to(1_000);
    f.rescan(100).unwrap();
    f.scan_to(300);
    let store = Arc::clone(&f.session.live().unwrap().store);
    *store.fail_store.lock().unwrap() = Some(Box::new(|cs| cs.core.is_some()));
    assert!(f.commit(400).is_err());
    *store.fail_store.lock().unwrap() = None;
    drop(store);
    f.scan_to(500);
    f.scan_to(600);
    assert_eq!(f.replay_start(), Some(300));
    assert_eq!(f.relaunch_after_a_crash().1, 300);
}

/// A followed record is one every build since version 2 reads, and resumes
/// from its start.
#[test]
fn a_followed_record_keeps_its_stored_form() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.spv_starts();
    f.scan_to(1_000);
    f.rescan(100).unwrap();
    f.scan_to(700);
    f.settle();
    let appdb = Arc::clone(&f.session.live().unwrap().appdb);
    assert_eq!(
        (appdb.setting(&f.wallet.to_string(), "replay").unwrap()).as_deref(),
        Some("2:1000:700:0:0")
    );
}

/// Seams for the contacts' coverage.
impl Fixture {
    /// The wallet watches the receiving addresses of the contact
    /// [`Self::cover_a_contact`] covers. Without that account the library
    /// drops its coverage at a load.
    fn add_the_contacts_account(&self) {
        use key_wallet::account::AccountType;
        use key_wallet::bip32::{ExtendedPrivKey, ExtendedPubKey};
        let network = dashcore::Network::Regtest;
        let seed = key_wallet::Mnemonic::from_phrase(PHRASE)
            .unwrap()
            .to_seed("");
        let path = AccountType::DashpayReceivingFunds {
            index: key_wallet::ChildIndex::ZERO,
            user_identity_id: [1; 32],
            friend_identity_id: [2; 32],
        }
        .derivation_path(network);
        let master = ExtendedPrivKey::new_master(network, &seed[..]).unwrap();
        let xpub = ExtendedPubKey::from_priv(&master.derive_priv(&path).unwrap());
        let (s, id) = (Arc::clone(&self.session), self.wallet);
        self.engine
            .block_on(self.session.on_runtime(async move {
                let wallet = s.wallet(&id).await?;
                let (me, contact) = ([1; 32].into(), [2; 32].into());
                (wallet.identity().dashpay())
                    .register_contact_account(&me, &contact, 0, xpub)
                    .await?;
                Ok(())
            }))
            .unwrap();
    }

    /// The round platform-wallet stores for a contact scanned for from
    /// `covered_from`, with the checkpoint it lowered the scan to.
    fn cover_a_contact(
        &self,
        covered_from: u32,
        rewind: Option<u32>,
    ) -> Result<(), platform_wallet::changeset::PersistenceError> {
        self.cover_a_contact_seen_at(covered_from, rewind, 1_000)
    }

    /// The same, the scan lowered from `rewound_from`.
    fn cover_a_contact_seen_at(
        &self,
        covered_from: u32,
        rewind: Option<u32>,
        rewound_from: u32,
    ) -> Result<(), platform_wallet::changeset::PersistenceError> {
        use platform_wallet::changeset::{
            CoreChangeSet, DashPayBackfillCoveredContact, DashPayBackfillRecord,
            PlatformWalletChangeSet, PlatformWalletPersistence,
        };
        let contact = DashPayBackfillCoveredContact {
            owner: dpp::prelude::Identifier::from([1; 32]),
            contact: dpp::prelude::Identifier::from([2; 32]),
            account_index: 0,
            covered_from,
        };
        let changeset = PlatformWalletChangeSet {
            core: rewind.map(|height| CoreChangeSet {
                synced_height: Some(height),
                synced_height_is_rewind: true,
                ..Default::default()
            }),
            dashpay_backfill: Some(DashPayBackfillRecord::from_entries(
                covered_from,
                rewound_from,
                vec![contact],
            )),
            ..Default::default()
        };
        let (store, id) = (Arc::clone(&self.session.live().unwrap().store), self.wallet);
        // As the library calls it: in an async task, under the manager's lock.
        self.engine
            .block_on(
                self.session
                    .on_runtime(async move { Ok(store.store(id.0, changeset)) }),
            )
            .unwrap()
    }

    /// The height the store hands back as the contact's coverage at a load.
    fn covered_from(&self) -> Option<u32> {
        let live = self.session.live().unwrap();
        let record = crate::contact_coverage::load(&live.appdb, self.wallet);
        record.covered().first().map(|c| c.covered_from)
    }
}

/// The library needs a store that keeps the coverage durably, in the write
/// that carries its rewind; ours says it does.
#[test]
fn the_wallet_store_keeps_the_contacts_coverage() {
    let f = fixture(false);
    let live = f.session.live().unwrap();
    assert!(platform_wallet::changeset::persists_backfill_coverage(
        &*live.store
    ));
}

/// The scan is lowered for a contact and the app is closed before it is
/// back: the relaunch goes on from what is stored and refuses spends until
/// then, and the contact stays covered, so nothing lowers it again.
#[test]
fn a_contacts_scan_cut_short_goes_on_at_the_next_launch() {
    use platform_wallet::changeset::PlatformWalletPersistence;
    let f = fixture(false);
    f.credit(1, COIN);
    f.add_the_contacts_account();
    f.spv_starts();
    f.scan_to(1_000);
    f.checkpoint(300);
    f.cover_a_contact(300, Some(300)).unwrap();
    let record = f.record().unwrap();
    assert_eq!(
        (record.target, record.reached, record.cancelled),
        (1_000, 300, false)
    );
    let (f, start) = f.relaunch_after_a_crash();
    assert_eq!((start, f.covered_from()), (300, Some(300)));
    assert!(replaying(f.guard()));
    let loaded = f.session.live().unwrap().store.load().unwrap();
    let handed_back = &loaded.wallets[&f.wallet.0].dashpay_backfill;
    assert_eq!(handed_back.covered().len(), 1, "at each load");

    f.spv_starts();
    f.scan_to(600);
    let (f, start) = f.relaunch_after_a_crash();
    assert_eq!((start, f.covered_from()), (600, Some(300)));
    let back = f.scan_past_the_replay();
    assert_eq!(f.guard().unwrap(), back);
    let (f, start) = f.relaunch_after_a_crash();
    assert_eq!(
        (start, f.record(), f.covered_from()),
        (back, None, Some(300))
    );
}

/// Coverage of a contact whose account the wallet does not hold vouches for
/// addresses nothing watched: a load drops it, and the contact is scanned
/// for once its account is back.
#[test]
fn a_covered_contact_without_its_account_is_scanned_for_again() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.spv_starts();
    f.scan_to(1_000);
    f.cover_a_contact(300, Some(300)).unwrap();
    assert_eq!(f.covered_from(), Some(300));
    let (f, start) = f.relaunch_after_a_crash();
    assert_eq!((start, f.covered_from()), (300, None));
}

/// A contact the scan covers from here on is recorded without a replay.
#[test]
fn a_contact_the_scan_has_ahead_of_it_stores_no_replay() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.spv_starts();
    f.scan_to(1_000);
    f.cover_a_contact(1_000, None).unwrap();
    assert_eq!((f.covered_from(), f.record()), (Some(1_000), None));
    assert_eq!(f.relaunch_after_a_crash().1, 1_000);
}

/// The coverage and the replay it vouches for are stored together or not at
/// all, and neither while a cancelled replay would leave the contact's
/// blocks out: the next launch then scans for the contact again.
#[test]
fn a_contacts_coverage_is_never_stored_without_its_replay() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.spv_starts();
    f.scan_to(1_000);
    let records = f.records();
    let fail = |on| (records.fail_writes).store(on, std::sync::atomic::Ordering::SeqCst);
    fail(true);
    let refused = f.cover_a_contact(300, Some(300)).unwrap_err();
    assert!(
        !refused.is_transient(),
        "the library would rewind each pass"
    );
    fail(false);
    assert_eq!((f.covered_from(), f.record()), (None, None));

    f.rescan(100).unwrap();
    f.scan_to(500);
    assert!(f.engine.block_on(f.session.cancel_rescan()).unwrap());
    let held = f.record();
    assert!(held.is_some_and(|r| r.cancelled));
    // A refused round still tells the hub where the wallet was.
    let hub = &f.session.hub;
    hub.update_wallet_state(f.wallet, |s| s.scan_target = 600);
    // Without a rewind when the last checkpoint stored is below it already.
    for rewind in [Some(700), None] {
        assert!(f.cover_a_contact(700, rewind).is_err());
        assert_eq!((f.covered_from(), f.record()), (None, held));
        assert_eq!(hub.wallet_state(&f.wallet).unwrap().scan_target, 1_000);
    }
}

/// A cancel leaves out blocks a contact's scan was to cover: a load covers
/// nobody then, so the contact is scanned for again at each launch, until a
/// rescan from the hold brings those blocks. A round that covers no more
/// than before is stored meanwhile, as a load may need it.
#[test]
fn a_cancelled_scan_covers_no_contact_until_a_rescan_from_the_hold() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.add_the_contacts_account();
    f.spv_starts();
    f.scan_to(1_000);
    f.cover_a_contact(300, Some(300)).unwrap();
    // The user can cancel it once a launch has resumed it.
    let (f, _) = f.relaunch_after_a_crash();
    assert_eq!(f.covered_from(), Some(300));
    f.spv_starts();
    f.scan_to(500);
    assert!(f.engine.block_on(f.session.cancel_rescan()).unwrap());
    let held = f.record().unwrap();
    assert!(held.cancelled);
    assert_eq!(f.covered_from(), None);
    f.cover_a_contact(300, None).unwrap();
    assert!(f.cover_a_contact(200, None).is_err());
    f.rescan(held.reached).unwrap();
    assert_eq!(f.covered_from(), Some(300));
}

/// The hub hears of a checkpoint late, and of none while a wallet is being
/// opened. A contact's rewind then still names the highest checkpoint the
/// wallet had, whichever of the three tells it: the record is not done
/// before the scan is back there, spends wait for it, and a relaunch goes on
/// from what was scanned.
#[test]
fn a_contacts_replay_ends_where_the_wallet_was_and_not_where_the_hub_was() {
    for told_by in ["the rewind", "a commit", "the load"] {
        let mut f = fixture(false);
        f.credit(1, COIN);
        f.add_the_contacts_account();
        f.spv_starts();
        f.scan_to(1_000);
        if told_by != "a commit" {
            f = f.relaunch_after_a_crash().0;
            f.spv_starts();
        }
        let hub = &f.session.hub;
        hub.update_wallet_state(f.wallet, |s| s.scan_target = 0);
        f.checkpoint(300);
        let from = match told_by {
            "the rewind" => 1_100,
            _ => 0,
        };
        f.cover_a_contact_seen_at(300, Some(300), from).unwrap();
        let target = from.max(1_000);
        let record = f.record().unwrap();
        assert_eq!((record.target, record.reached), (target, 300), "{told_by}");
        assert_eq!(hub.wallet_state(&f.wallet).unwrap().scan_target, target);
        assert!(replaying(f.guard()), "{told_by}");
        for height in [600, 650, 700] {
            f.scan_to(height);
        }
        assert!(f.record().is_some(), "{told_by}: done too early");
        let (f, start) = f.relaunch_after_a_crash();
        assert_eq!((start, f.covered_from()), (700, Some(300)), "{told_by}");
        assert!(replaying(f.guard()), "{told_by}");
    }
}

/// After a fork the hub's target is the new chain's, which the replay can
/// reach, and the record keeps the old chain's checkpoint.
#[test]
fn a_contacts_rewind_after_a_fork_keeps_both_chains_heights() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.spv_starts();
    f.scan_to(1_000);
    f.truncate(900);
    f.settle();
    f.checkpoint(300);
    f.cover_a_contact(300, Some(300)).unwrap();
    let shape = |r: Option<crate::replay_record::ReplayRecord>| {
        r.map(|r| (r.target, r.reached, r.forked_from))
    };
    assert_eq!(shape(f.record()), Some((900, 300, 1_000)));
}

/// Once the new chain is above the old one's checkpoint, a height the hub
/// has not heard of is the new chain's: the replay goes there too, also when
/// the app is closed before.
#[test]
fn a_contacts_rewind_above_a_forks_old_chain_replays_to_where_the_wallet_was() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.add_the_contacts_account();
    f.spv_starts();
    f.scan_to(1_000);
    f.truncate(900);
    f.settle();
    f.scan_to(1_100);
    let hub = &f.session.hub;
    hub.update_wallet_state(f.wallet, |s| s.scan_target = 1_050);
    f.checkpoint(300);
    f.cover_a_contact_seen_at(300, Some(300), 0).unwrap();
    assert_eq!(
        f.record().map(|r| (r.target, r.reached)),
        Some((1_100, 300))
    );
    for height in [600, 1_040, 1_060] {
        f.scan_to(height);
    }
    assert!(replaying(f.guard()));
    let f = f.reopen();
    assert_eq!((f.synced(), f.covered_from()), (1_060, Some(300)));
    assert!(replaying(f.guard()));
}

/// The library stores a contact's coverage from an async task, while another
/// holds the replay records and needs the engine's only worker to go on. The
/// store lends it the worker and gets through; so does the task.
#[test]
fn a_contacts_coverage_waits_for_the_records_with_one_worker() {
    let f = fixture_with(DashNetwork::Regtest, false, 1);
    f.credit(1, COIN);
    f.spv_starts();
    f.scan_to(1_000);
    let (records, held) = (f.records(), Arc::new(tokio::sync::Notify::new()));
    let holds = Arc::clone(&held);
    let holder = f.engine.block_on(f.session.on_runtime(async move {
        Ok(tokio::spawn(async move {
            let _records = records.hold().await;
            holds.notify_one();
            for _ in 0..20 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            std::time::Instant::now()
        }))
    }));
    f.engine.block_on(held.notified());
    f.cover_a_contact(300, Some(300)).unwrap();
    let stored = std::time::Instant::now();
    let let_go = f.engine.block_on(holder.unwrap()).unwrap();
    assert!(
        stored > let_go,
        "stored while another task held the records"
    );
    assert_eq!(f.record().map(|r| r.reached), Some(300));
}

/// The checkpoint a rewind stores is no commit of the scan: it neither ends
/// a replay nor moves its start.
#[test]
fn a_contacts_rewind_is_no_commit_of_the_scan() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.spv_starts();
    f.scan_to(1_000);
    f.cover_a_contact(300, Some(300)).unwrap();
    assert_eq!(f.records().last_commit(f.wallet), Some(1_000));
}

/// A replay already under way keeps its start and target: the lower start
/// and the higher target of the two.
#[test]
fn a_contacts_rewind_during_a_replay_merges_with_it() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.spv_starts();
    f.scan_to(1_000);
    f.rescan(100).unwrap();
    f.scan_to(700);
    f.checkpoint(400);
    f.cover_a_contact(400, Some(400)).unwrap();
    let shape = |f: &Fixture| f.record().map(|r| (r.target, r.reached));
    assert_eq!(shape(&f), Some((1_000, 400)));
    f.checkpoint(350);
    f.cover_a_contact(350, Some(600)).unwrap();
    assert_eq!(shape(&f), Some((1_000, 400)));
    assert_eq!(f.relaunch_after_a_crash().1, 400);
}

/// The coverage describes this install's scan, so a `.dwbackup`, which
/// carries the wallet's own scope, leaves it out, and removing the wallet
/// deletes it.
#[test]
fn a_contacts_coverage_stays_on_this_install() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.scan_to(1_000);
    f.cover_a_contact(300, Some(300)).unwrap();
    let appdb = Arc::clone(&f.session.live().unwrap().appdb);
    let id = f.wallet.to_string();
    let key = crate::contact_coverage::KEY;
    assert_eq!(appdb.setting(&id, key).unwrap(), None);
    let local = dw_appdb::local_scope(&id);
    assert!(appdb.setting(&local, key).unwrap().is_some());
    let wipe = (f.session.vault)
        .authorize(GrantPurpose::Wipe, Some(&f.wallet.0), Credential::None)
        .unwrap()
        .id;
    f.engine
        .block_on(f.session.remove_wallet(f.wallet, wipe))
        .unwrap();
    assert_eq!(appdb.setting(&local, key).unwrap(), None);
}

/// A cancel's hold is kept by a later rewind that starts above it, a
/// rescan or a hidden one (the DashPay backfill), whatever
/// the guard reads meanwhile, across restarts and a replay past the
/// target; a rescan from the hold ends it.
#[test]
fn a_rewind_above_a_cancel_hold_keeps_it_across_a_restart() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.advance(1_000);
    f.commit(1_000).unwrap();
    f.rescan(400).unwrap();
    f.advance(600);
    assert!(f.engine.block_on(f.session.cancel_rescan()).unwrap());
    f.rescan(800).unwrap();
    assert!(interrupted(&f.guard()));
    f.crash_on_close();
    let f = f.reopen();
    let (synced, guard) = (f.synced(), f.guard());
    eprintln!(
        "ROW58 rescan above the hold then restart: filter checkpoint {synced}, replay guard {guard:?}"
    );
    assert_eq!(synced, 1_000, "the cancelled replay is resumed");
    assert!(interrupted(&guard), "the hold is gone: {guard:?}");

    f.checkpoint(800);
    assert!(interrupted(&f.guard()));
    f.advance(1_001);
    f.commit(1_001).unwrap();
    let f = f.reopen();
    let (synced, guard) = (f.synced(), f.guard());
    eprintln!(
        "ROW58 hidden rewind above the hold then restart: filter checkpoint {synced}, replay guard {guard:?}"
    );
    assert_eq!(synced, 1_001, "the cancelled replay is resumed");
    assert!(interrupted(&guard), "the hold is gone: {guard:?}");

    f.rescan(400).unwrap();
    assert!(replaying(f.guard()), "a rescan from the hold ends it");
    f.crash_on_close();
    let f = f.reopen();
    assert!(f.synced() < 400);
    assert!(replaying(f.guard()));
}

/// A cancel whose hold cannot be stored fails, and the replay goes on as
/// if it was not cancelled: a clean close keeps its record.
#[test]
fn a_cancel_whose_hold_is_not_stored_fails_and_the_replay_goes_on() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.advance(1_000);
    f.commit(1_000).unwrap();
    f.rescan(400).unwrap();
    f.advance(600);
    let records = f.records();
    records
        .fail_writes
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let cancel = f.engine.block_on(f.session.cancel_rescan());
    records
        .fail_writes
        .store(false, std::sync::atomic::Ordering::SeqCst);
    drop(records);
    let (synced, guard) = (f.synced(), f.guard());
    let progress = f.session.rescan_progress().unwrap();
    eprintln!(
        "ROW58 cancel not stored: cancel {cancel:?}, filter checkpoint {synced}, replay guard \
         {guard:?}, rescan progress {progress:?}"
    );
    assert!(cancel.is_err(), "the cancel reports success");
    assert_eq!(synced, 600, "the cancel moved the checkpoint");
    assert!(replaying(guard));
    assert!(progress.is_some(), "the rescan stopped");
    let f = f.reopen();
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    let (synced, record) = (f.synced(), f.record());
    assert!(record.is_some_and(|r| !r.cancelled));
    assert!(synced < 400, "resumed at {}", synced + 1);
    assert!(replaying(f.pay_from_the_draft(&draft)));
}

/// A record whose replay the hub still holds (here a cancel's hold the
/// record does not carry) is not ended by a commit above its target or by
/// a clean close.
#[test]
fn a_replay_the_hub_holds_keeps_its_record() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.advance(1_000);
    f.commit(1_000).unwrap();
    f.rescan(400).unwrap();
    (f.session.hub).update_wallet_state(f.wallet, |s| s.replay_cancelled = Some(500));
    f.advance(1_001);
    f.commit(1_001).unwrap();
    assert!(f.record().is_some(), "ended in the session");
    let f = f.reopen();
    assert!(f.synced() < 400, "ended at the clean close");
    assert!(replaying(f.guard()));
}

/// A clean quit with the new chain at 901, below the old chain's height
/// 1000 a fork left stored: the record survives, the reopen replays from
/// `reached` and sends are back at the new tip; the record goes once the
/// chain is stored at the old height.
fn quit_below_then_past_the_old_height(f: Fixture, reached: u32) {
    f.batch_in_flight();
    f.advance(901);
    f.commit(901).unwrap();
    let f = f.reopen();
    assert_eq!(
        f.record().map(|r| (r.target, r.reached, r.forked_from)),
        Some((901, reached, 1_000)),
        "the clean close kept the record"
    );
    assert_eq!(f.synced(), reached);
    f.advance(901);
    assert_eq!(f.guard().unwrap(), 901);
    f.advance(1_000);
    f.commit(1_000).unwrap();
    let f = f.reopen();
    assert_eq!((f.record(), f.synced()), (None, 1_000));
    assert!(f.guard().is_ok());
}

/// A fork lowers the replay's target to the new chain, and a restart keeps
/// it lowered: the replay is done at the shorter chain's tip, though the
/// stored checkpoint stays above it.
#[test]
fn a_fork_lowered_replay_target_stays_lowered_after_a_restart() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.advance(1_000);
    f.commit(1_000).unwrap();
    f.rescan(400).unwrap();
    (f.session.hub).apply_wallet_event(&platform_wallet::events::WalletEvent::ChainTruncated {
        wallet_id: f.wallet.0,
        height: 900,
        txids: Vec::new(),
        unconfirmed_txids: Vec::new(),
        restored_outpoints: Vec::new(),
        balance: key_wallet::wallet::balance::WalletCoreBalance::new(COIN, 0, 0, 0),
        account_balances: Default::default(),
    });
    assert_eq!(f.record().map(|r| r.target), Some(900));
    f.crash_on_close();
    let f = f.reopen();
    assert!(f.synced() < 400);
    assert!(replaying(f.guard()));
    f.advance(900);
    let guard = f.guard();
    eprintln!("ROW58 fork then restart: replay guard at the new tip 900 {guard:?}");
    assert_eq!(guard.unwrap(), 900, "the target went back above the chain");
    quit_below_then_past_the_old_height(f, 399);
}

/// Without a fork, a replay resumed after a restart is not done below
/// its target.
#[test]
fn a_resumed_replay_short_of_its_target_still_refuses() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.advance(1_000);
    f.commit(1_000).unwrap();
    f.rescan(400).unwrap();
    f.crash_on_close();
    let f = f.reopen();
    f.advance(900);
    assert!(replaying(f.guard()));
    f.advance(1_000);
    assert_eq!(f.guard().unwrap(), 1_000);
}

/// A wallet opened mid-session is published before its stored replay is
/// resumed: a payment in between is refused, and once resumed the replay
/// holds spends.
#[test]
fn a_wallet_opened_mid_session_refuses_spends_until_its_replay_resumes() {
    use platform_wallet::changeset::CoreChangeSet;
    let f = fixture(false);
    let coin = f.late_coin(7, COIN, 150);
    f.put_coin(coin.clone());
    f.store_core(CoreChangeSet {
        new_utxos: vec![coin.clone()],
        synced_height: Some(1_000),
        ..Default::default()
    });
    f.advance(1_000);
    f.rescan(400).unwrap();
    f.engine
        .block_on(f.session.unload_wallet(f.wallet))
        .unwrap();
    let pause = Arc::new(crate::coins::TestPause::default());
    *f.session.hub.pause_load.lock().unwrap() = Some(Arc::clone(&pause));
    let load = {
        let (s, id) = (Arc::clone(&f.session), f.wallet);
        f.session.rt.spawn(async move { s.load_wallet(id).await })
    };
    eventually("the open's pause", || {
        pause.reached.load(std::sync::atomic::Ordering::SeqCst)
    });
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    let (synced, payment) = (f.synced(), f.pay_from_the_draft(&draft));
    eprintln!(
        "ROW58 wallet opened mid-session: filter checkpoint {synced} before the resume, payment {:?}",
        payment.as_ref().map(|p| p.summary().inputs[0].outpoint)
    );
    assert!(replaying(payment), "a payment before the resume");
    pause.release.notify_one();
    f.engine.block_on(load).unwrap().unwrap();
    assert!(f.synced() < 400);
    assert!(replaying(f.pay_from_the_draft(&draft)));
}

/// A wallet opened mid-session refuses spends until its history is
/// loaded, so no coin read runs before the history holds the wallet's
/// transactions.
#[test]
fn a_wallet_opened_mid_session_refuses_spends_until_its_history_is_loaded() {
    use platform_wallet::changeset::CoreChangeSet;
    let f = fixture(false);
    let coin = f.late_coin(7, COIN, 150);
    f.put_coin(coin.clone());
    f.store_core(CoreChangeSet {
        new_utxos: vec![coin],
        synced_height: Some(1_000),
        ..Default::default()
    });
    f.advance(1_000);
    (f.engine).block_on(f.session.store_scanned_block(f.wallet));
    f.engine
        .block_on(f.session.unload_wallet(f.wallet))
        .unwrap();
    let pause = Arc::new(crate::coins::TestPause::default());
    *f.session.hub.pause_history.lock().unwrap() = Some(Arc::clone(&pause));
    let load = {
        let (s, id) = (Arc::clone(&f.session), f.wallet);
        f.session.rt.spawn(async move { s.load_wallet(id).await })
    };
    eventually("the history load's pause", || {
        pause.reached.load(std::sync::atomic::Ordering::SeqCst)
    });
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    assert!(
        replaying(f.pay_from_the_draft(&draft)),
        "a payment before the history load"
    );
    pause.release.notify_one();
    f.engine.block_on(load).unwrap().unwrap();
    let p = f.pay_from_the_draft(&draft).unwrap();
    f.engine.block_on(draft.abandon(p)).unwrap();
}

impl Fixture {
    /// A confirmed coin of exactly a masternode collateral amount, stored
    /// with no transaction record (a height-only row), as legacy rows and
    /// recordless credits leave it.
    fn recordless_collateral(&self) -> OutPoint {
        use platform_wallet::changeset::CoreChangeSet;
        let coin = self.late_coin(7, dw_protx::params::MASTERNODE_COLLATERAL, 150);
        self.put_coin(coin.clone());
        self.store_core(CoreChangeSet {
            new_utxos: vec![coin.clone()],
            synced_height: Some(1_000),
            ..Default::default()
        });
        self.advance(1_000);
        coin.outpoint
    }

    /// The wallet closed and opened again in the session.
    fn reopen_wallet(&self) {
        (self.engine).block_on(self.session.store_scanned_block(self.wallet));
        (self.engine)
            .block_on(self.session.unload_wallet(self.wallet))
            .unwrap();
        (self.engine)
            .block_on(self.session.load_wallet(self.wallet))
            .unwrap();
    }

    fn funding_snapshot(&self) -> crate::coins::CoinSnapshot {
        let fence = self
            .engine
            .block_on(self.session.coin_fence(self.wallet))
            .unwrap();
        self.engine
            .block_on(self.session.fenced_coins(&fence))
            .unwrap()
    }

    fn funding_holds(&self) -> Vec<(OutPoint, crate::coins::CoinHold)> {
        self.funding_snapshot()
            .held_funding_coins()
            .map(|h| (h.outpoint, h.hold))
            .collect()
    }
}

/// A coin of a masternode collateral amount the wallet holds when its
/// history loads, stored with no transaction record, is the wallet's like
/// any other: no event is awaited for it, so a payment spends it and an
/// asset-lock funding finds nothing held.
#[test]
fn a_recordless_collateral_sized_coin_is_spendable_after_a_reopen() {
    let f = fixture(false);
    let coin = f.recordless_collateral();
    f.reopen_wallet();
    assert_eq!(f.funding_holds(), Vec::new());
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    let p = f.pay_from_the_draft(&draft).unwrap();
    assert_eq!(p.summary().inputs[0].outpoint, coin);
    f.engine.block_on(draft.abandon(p)).unwrap();
}

/// A history load that fails to read the stored records counts no coin
/// as seen: that coin stays held, from a payment and from a funding.
#[test]
fn a_failed_history_read_keeps_a_recordless_collateral_sized_coin_held() {
    let f = fixture(false);
    let coin = f.recordless_collateral();
    (f.session.hub.fail_history_read).store(true, std::sync::atomic::Ordering::SeqCst);
    f.reopen_wallet();
    assert_eq!(
        f.funding_holds(),
        vec![(coin, crate::coins::CoinHold::AwaitingHistory)]
    );
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    assert_eq!(
        send_failure(f.pay_from_the_draft(&draft)),
        SendFailure::AmountExceedsBalance { available: 0 }
    );
}

/// A history load whose read of a listed record goes wrong (`fault`)
/// counts no coin as seen: a recordless coin of a collateral amount stays
/// held.
fn a_recordless_collateral_stays_held_after(fault: crate::history_ops::RecordFault) {
    use key_wallet::account::{AccountType, StandardAccountType};
    use key_wallet::transaction_checking::{BlockInfo, TransactionContext};
    use platform_wallet::changeset::CoreChangeSet;
    let f = fixture(false);
    let coin = f.recordless_collateral();
    let paid = dashcore::Transaction {
        version: 2,
        lock_time: 0,
        input: Vec::new(),
        output: vec![TxOut {
            value: COIN,
            script_pubkey: dashcore::ScriptBuf::new(),
        }],
        special_transaction_payload: None,
    };
    let record = stored_record(
        paid,
        AccountType::Standard {
            index: key_wallet::ChildIndex::ZERO,
            standard_account_type: StandardAccountType::BIP44Account,
        },
        TransactionContext::InBlock(BlockInfo::new(120, dashcore::BlockHash::all_zeros(), 9)),
    );
    f.store_core(CoreChangeSet {
        records: vec![record],
        ..Default::default()
    });
    *f.session.hub.record_read_fault.lock().unwrap() = Some(fault);
    f.reopen_wallet();
    assert_eq!(
        f.funding_holds(),
        vec![(coin, crate::coins::CoinHold::AwaitingHistory)],
        "{fault:?}"
    );
}

/// `tx`'s record on `account`, as a store holds it.
fn stored_record(
    tx: dashcore::Transaction,
    account: key_wallet::account::AccountType,
    context: key_wallet::transaction_checking::TransactionContext,
) -> key_wallet::managed_account::transaction_record::TransactionRecord {
    use key_wallet::managed_account::transaction_record::{
        TransactionDirection, TransactionRecord,
    };
    TransactionRecord::new(
        tx,
        account,
        context,
        key_wallet::transaction_checking::TransactionType::Standard,
        TransactionDirection::Incoming,
        Vec::new(),
        Vec::new(),
        0,
    )
}

#[test]
fn a_failed_record_read_keeps_a_recordless_collateral_sized_coin_held() {
    a_recordless_collateral_stays_held_after(crate::history_ops::RecordFault::Error);
}

#[test]
fn a_listed_record_read_as_absent_keeps_a_recordless_collateral_sized_coin_held() {
    a_recordless_collateral_stays_held_after(crate::history_ops::RecordFault::Missing);
}

#[test]
fn a_record_naming_another_txid_keeps_a_recordless_collateral_sized_coin_held() {
    a_recordless_collateral_stays_held_after(crate::history_ops::RecordFault::Mismatched);
}

#[test]
fn a_record_holding_another_transaction_keeps_a_recordless_collateral_sized_coin_held() {
    a_recordless_collateral_stays_held_after(crate::history_ops::RecordFault::OtherTransaction);
}

/// A contact account's stored record of an internal ProRegTx, from a store
/// written before platform-wallet stopped persisting those, with no record
/// of its own in key-wallet, no masternode list and no lock: after a
/// reopen the history shows nothing of it, yet its own collateral (1000
/// and 4000 DASH) has a lock row and stays out of funding.
#[test]
fn a_contacts_stored_registration_locks_its_collateral_after_a_reopen() {
    use crate::masternodes::provider_fixtures::{null, registration};
    use key_wallet::account::AccountType;
    use key_wallet::transaction_checking::{BlockInfo, TransactionContext};
    use platform_wallet::changeset::CoreChangeSet;
    for evonode in [false, true] {
        let what = format!("evonode: {evonode}");
        let f = fixture(false);
        let value = dw_protx::params::collateral_amount(evonode);
        let mut coin = f.late_coin(9, value, 150);
        let reg = registration(null(0), evonode, 3, vec![coin.txout.clone()]);
        coin.outpoint = OutPoint::new(reg.txid(), 0);
        let record = stored_record(
            reg.clone(),
            AccountType::DashpayExternalAccount {
                index: key_wallet::ChildIndex::ZERO,
                user_identity_id: [0xaa; 32],
                friend_identity_id: [0xbb; 32],
            },
            TransactionContext::InBlock(BlockInfo::new(150, dashcore::BlockHash::all_zeros(), 9)),
        );
        assert!(!crate::history::is_wallets(&record));
        f.put_coin(coin.clone());
        f.store_core(CoreChangeSet {
            records: vec![record],
            new_utxos: vec![coin.clone()],
            synced_height: Some(1_000),
            ..Default::default()
        });
        f.advance(1_000);
        f.reopen_wallet();
        assert!(
            (f.session.hub.history).read(&f.wallet, |txs| !txs.contains_key(&reg.txid())),
            "{what}: not in the history"
        );
        let snapshot = f.funding_snapshot();
        assert_eq!(
            snapshot
                .funding_held_coins()
                .map(|c| (c.outpoint, c.hold))
                .collect::<Vec<_>>(),
            vec![(coin.outpoint, crate::coins::CoinHold::Masternode)],
            "{what}"
        );
        assert_eq!(
            f.engine
                .block_on(f.session.locked_outpoints(f.wallet))
                .unwrap(),
            vec![coin.outpoint],
            "{what}"
        );
        let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
        assert_eq!(
            send_failure(f.pay_from_the_draft(&draft)),
            SendFailure::AmountExceedsBalance { available: 0 },
            "{what}"
        );
    }
}

/// A coin of a masternode collateral amount whose transaction is stored
/// only with a record the history skips (a DashPay contact's account's) is
/// one the load saw stored: it is not held after a reopen.
#[test]
fn a_collateral_sized_coin_whose_stored_record_the_history_skips_is_free_after_a_reopen() {
    use key_wallet::account::AccountType;
    use key_wallet::transaction_checking::{BlockInfo, TransactionContext};
    use platform_wallet::changeset::CoreChangeSet;
    let f = fixture(false);
    let mut coin = f.late_coin(9, dw_protx::params::MASTERNODE_COLLATERAL, 150);
    let paid = dashcore::Transaction {
        version: 2,
        lock_time: 0,
        input: Vec::new(),
        output: vec![coin.txout.clone()],
        special_transaction_payload: None,
    };
    coin.outpoint = OutPoint::new(paid.txid(), 0);
    let record = stored_record(
        paid,
        AccountType::DashpayExternalAccount {
            index: key_wallet::ChildIndex::ZERO,
            user_identity_id: [0xaa; 32],
            friend_identity_id: [0xbb; 32],
        },
        TransactionContext::InBlock(BlockInfo::new(150, dashcore::BlockHash::all_zeros(), 9)),
    );
    assert!(!crate::history::is_wallets(&record));
    f.put_coin(coin.clone());
    f.store_core(CoreChangeSet {
        records: vec![record],
        new_utxos: vec![coin.clone()],
        synced_height: Some(1_000),
        ..Default::default()
    });
    f.advance(1_000);
    f.reopen_wallet();
    assert_eq!(f.funding_holds(), Vec::new());
}

/// A coin credited while the history loads, after its read of the stored
/// transactions and before its read of the wallet, is not one the load
/// saw stored: of a collateral amount, it is held until its transaction's
/// event reaches the history.
#[test]
fn a_collateral_sized_coin_credited_during_the_history_load_waits_for_its_event() {
    let f = fixture(false);
    f.engine
        .block_on(f.session.unload_wallet(f.wallet))
        .unwrap();
    let pause = Arc::new(crate::coins::TestPause::default());
    *f.session.hub.pause_history.lock().unwrap() = Some(Arc::clone(&pause));
    let load = {
        let (s, id) = (Arc::clone(&f.session), f.wallet);
        f.session.rt.spawn(async move { s.load_wallet(id).await })
    };
    eventually("the history load's pause", || {
        pause.reached.load(std::sync::atomic::Ordering::SeqCst)
    });
    let coin = f.late_coin(8, dw_protx::params::MASTERNODE_COLLATERAL, 150);
    let outpoint = coin.outpoint;
    f.put_coin(coin);
    pause.release.notify_one();
    f.engine.block_on(load).unwrap().unwrap();
    assert_eq!(
        f.funding_holds(),
        vec![(outpoint, crate::coins::CoinHold::AwaitingHistory)]
    );
    // Its transaction's event.
    (f.session.hub.history).hold_funding(f.wallet, outpoint.txid);
    assert_eq!(f.funding_holds(), Vec::new());
}

/// A stored replay this build cannot read (another format, or a start
/// above its target), or a read that fails, holds spends until a rescan
/// from the birth height.
#[test]
fn an_unreadable_replay_record_holds_spends_until_a_rescan_from_the_birth_height() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.engine
        .block_on(f.session.set_birth_height(f.wallet, 500))
        .unwrap();
    f.advance(1_000);
    f.commit(1_000).unwrap();
    (f.session.live().unwrap().appdb)
        .set_setting(&f.wallet.to_string(), "replay", Some("1:1000:1001:0"))
        .unwrap();
    f.crash_on_close();
    let f = f.reopen();
    let (synced, guard) = (f.synced(), f.guard());
    eprintln!("ROW58 unreadable record: filter checkpoint {synced}, replay guard {guard:?}");
    assert_eq!(synced, 1_000);
    assert!(interrupted(&guard), "{guard:?}");
    f.rescan(500).unwrap();
    assert!(
        replaying(f.guard()),
        "a rescan from the birth height ends the hold"
    );

    f.advance(1_001);
    f.engine
        .block_on(f.session.unload_wallet(f.wallet))
        .unwrap();
    let records = f.records();
    records
        .fail_reads
        .store(true, std::sync::atomic::Ordering::SeqCst);
    f.engine.block_on(f.session.load_wallet(f.wallet)).unwrap();
    let guard = f.guard();
    eprintln!("ROW58 record read failed at open: replay guard {guard:?}");
    assert!(interrupted(&guard), "{guard:?}");
    records
        .fail_reads
        .store(false, std::sync::atomic::Ordering::SeqCst);
    f.rescan(500).unwrap();
    assert!(
        replaying(f.guard()),
        "a rescan from the birth height ends the hold"
    );
}

/// The abandon's replay record is stored before the abandon: when it
/// cannot be, nothing is abandoned.
#[test]
fn an_abandon_whose_replay_is_not_stored_does_not_happen() {
    use key_wallet::transaction_checking::{
        BlockInfo, TransactionContext, WalletTransactionChecker,
    };
    use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;
    let f = fixture(false);
    let coin = f.credit(1, COIN);
    f.advance(1_000);
    f.commit(1_000).unwrap();
    let funding = dashcore::Transaction {
        version: 2,
        lock_time: 0,
        input: Vec::new(),
        output: Vec::new(),
        special_transaction_payload: None,
    };
    f.session.hub.history.with_wallet(f.wallet, |h| {
        h.txs.insert(
            coin.txid,
            crate::history::TxEntry {
                tx: funding,
                context: TransactionContext::InBlock(BlockInfo::new(
                    150,
                    dashcore::BlockHash::all_zeros(),
                    9,
                )),
                instant_locked: false,
                first_seen: None,
                own_inputs: Default::default(),
                abandoned: false,
            },
        )
    });
    let spend = f.signed(
        dashcore::Transaction {
            version: 2,
            lock_time: 0,
            input: vec![dashcore::TxIn {
                previous_output: coin,
                ..Default::default()
            }],
            output: vec![TxOut {
                value: COIN / 2,
                script_pubkey: script_of(FOREIGN),
            }],
            special_transaction_payload: None,
        },
        &[],
    );
    let txid = spend.txid();
    f.session.hub.history.with_wallet(f.wallet, |h| {
        h.txs.insert(
            txid,
            crate::history::TxEntry {
                tx: spend.clone(),
                context: TransactionContext::Mempool,
                instant_locked: false,
                first_seen: None,
                own_inputs: Default::default(),
                abandoned: false,
            },
        )
    });
    let manager = Arc::clone(&f.session.live().unwrap().manager);
    f.engine.block_on(async {
        let wm = manager.wallet_manager_arc();
        let mut wm = wm.write().await;
        let (wallet, info) = wm.get_wallet_and_info_mut(&f.wallet.0).unwrap();
        let mut wallet = wallet.clone();
        info.core_wallet
            .check_core_transaction(&spend, TransactionContext::Mempool, &mut wallet, true, true)
            .await;
    });
    let records = f.records();
    records
        .fail_writes
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let abandon = {
        let (s, id, m) = (Arc::clone(&f.session), f.wallet, Arc::clone(&manager));
        f.engine.block_on(
            f.session
                .on_runtime(async move { s.abandon_inner(&m, id, txid).await }),
        )
    };
    records
        .fail_writes
        .store(false, std::sync::atomic::Ordering::SeqCst);
    let abandoned = (f.session.hub.history)
        .get(&f.wallet, &txid)
        .is_some_and(|e| e.abandoned);
    let held = f.engine.block_on(async {
        let wm = manager.wallet_manager_arc();
        let wm = wm.read().await;
        let info = &wm.get_wallet_info(&f.wallet.0).unwrap().core_wallet;
        (info.transaction_history().iter()).any(|r| r.txid == txid)
    });
    eprintln!(
        "ROW58 abandon not recorded: {abandon:?}, abandoned {abandoned}, key-wallet holds it {held}"
    );
    assert!(abandon.is_err());
    assert!(!abandoned, "abandoned without its replay record");
    assert!(held, "key-wallet dropped it");
}

/// Seams for forks, transactions the wallet sees, and the record store.
impl Fixture {
    /// A fork truncated the chain to `height`: the wallet lowers its
    /// heights to it, and the hub hears of it.
    fn truncate(&self, height: u32) {
        self.truncate_silently(height);
        self.hear_truncation(height);
    }

    /// The hub hears the `ChainTruncated` event of a fork to `height`.
    fn hear_truncation(&self, height: u32) {
        (self.session.hub).apply_wallet_event(
            &platform_wallet::events::WalletEvent::ChainTruncated {
                wallet_id: self.wallet.0,
                height,
                txids: Vec::new(),
                unconfirmed_txids: Vec::new(),
                restored_outpoints: Vec::new(),
                balance: key_wallet::wallet::balance::WalletCoreBalance::new(COIN, 0, 0, 0),
                account_balances: Default::default(),
            },
        );
    }

    /// A fork truncated the chain to `height` with no event the hub hears:
    /// dash-spv truncates with its event monitor stopped
    /// (lifecycle.rs:263-287 at 8e7ad2c1). key-wallet's `truncate_above`,
    /// under the manager's lock.
    fn truncate_silently(&self, height: u32) {
        use platform_wallet::key_wallet_manager::WalletInterface;
        let manager = Arc::clone(&self.session.live().unwrap().manager);
        self.engine.block_on(async move {
            let wm = manager.wallet_manager_arc();
            wm.write().await.truncate_above(height).unwrap();
        });
    }

    fn cancel(&self) {
        assert!(self.engine.block_on(self.session.cancel_rescan()).unwrap());
    }

    /// The history holds `txid`'s transaction as mined at `height`.
    fn funded_at(&self, txid: Txid, height: u32) {
        use key_wallet::transaction_checking::{BlockInfo, TransactionContext};
        self.funded_in(
            txid,
            TransactionContext::InBlock(BlockInfo::new(
                height,
                dashcore::BlockHash::all_zeros(),
                9,
            )),
        );
    }

    /// The history holds `txid`'s transaction, not in a block.
    fn funded_at_unmined(&self, txid: Txid) {
        self.funded_in(
            txid,
            key_wallet::transaction_checking::TransactionContext::Mempool,
        );
    }

    fn funded_in(&self, txid: Txid, context: key_wallet::transaction_checking::TransactionContext) {
        let funding = dashcore::Transaction {
            version: 2,
            lock_time: 0,
            input: Vec::new(),
            output: Vec::new(),
            special_transaction_payload: None,
        };
        self.session.hub.history.with_wallet(self.wallet, |h| {
            h.txs.insert(
                txid,
                crate::history::TxEntry {
                    tx: funding,
                    context,
                    instant_locked: false,
                    first_seen: None,
                    own_inputs: Default::default(),
                    abandoned: false,
                },
            )
        });
    }

    /// `tx` with each input that spends a coin of the wallet signed by the
    /// key of the fixture's seed, as its own send signs with the vault's:
    /// key-wallet ignores an unconfirmed spend of a coin it holds that the
    /// coin's owner did not sign, and the manager's wallet holds no keys.
    fn signed(
        &self,
        tx: dashcore::Transaction,
        fundings: &[&dashcore::Transaction],
    ) -> dashcore::Transaction {
        let manager = Arc::clone(&self.session.live().unwrap().manager);
        let id = self.wallet;
        let device = key_wallet::Wallet::from_mnemonic(
            key_wallet::Mnemonic::from_phrase(PHRASE).unwrap(),
            key_wallet::Network::Regtest,
            key_wallet::wallet::initialization::WalletAccountCreationOptions::Default,
        )
        .unwrap();
        self.engine.block_on(async move {
            let wm = manager.wallet_manager_arc();
            let wm = wm.read().await;
            let info = &wm.get_wallet_info(&id.0).unwrap().core_wallet;
            crate::input_authorization::sign_owned_inputs(&device, info, tx, fundings).await
        })
    }

    /// The wallet sees `tx` unconfirmed: key-wallet records it and the
    /// history holds it.
    fn see_tx(&self, tx: &dashcore::Transaction) {
        use key_wallet::transaction_checking::{TransactionContext, WalletTransactionChecker};
        self.session.hub.history.with_wallet(self.wallet, |h| {
            h.txs.insert(
                tx.txid(),
                crate::history::TxEntry {
                    tx: tx.clone(),
                    context: TransactionContext::Mempool,
                    instant_locked: false,
                    first_seen: None,
                    own_inputs: Default::default(),
                    abandoned: false,
                },
            )
        });
        let (manager, id, tx) = (
            Arc::clone(&self.session.live().unwrap().manager),
            self.wallet,
            tx.clone(),
        );
        self.engine.block_on(async move {
            let wm = manager.wallet_manager_arc();
            let mut wm = wm.write().await;
            let (wallet, info) = wm.get_wallet_and_info_mut(&id.0).unwrap();
            let mut wallet = wallet.clone();
            info.core_wallet
                .check_core_transaction(&tx, TransactionContext::Mempool, &mut wallet, true, true)
                .await;
        });
    }

    /// Whether the history holds `txid` as abandoned, and whether key-wallet
    /// still holds it.
    fn abandon_state(&self, txid: Txid) -> (bool, bool) {
        use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;
        let abandoned = (self.session.hub.history)
            .get(&self.wallet, &txid)
            .is_some_and(|e| e.abandoned);
        let manager = Arc::clone(&self.session.live().unwrap().manager);
        let held = self.engine.block_on(async {
            let wm = manager.wallet_manager_arc();
            let wm = wm.read().await;
            let info = &wm.get_wallet_info(&self.wallet.0).unwrap().core_wallet;
            (info.transaction_history().iter()).any(|r| r.txid == txid)
        });
        (abandoned, held)
    }

    /// The store holds `value` as the wallet's replay record, as a session
    /// opening now reads it.
    fn store_record(&self, value: &str) {
        (self.session.live().unwrap().appdb)
            .set_setting(&self.wallet.to_string(), "replay", Some(value))
            .unwrap();
        let (replay, id) = (self.records(), self.wallet);
        self.engine
            .block_on(self.session.on_runtime(async move {
                replay.forget(id).await;
                Ok(())
            }))
            .unwrap();
    }
}

/// A fork lowers the running rescan's target with the record's: the
/// rescan is back at the shorter chain's tip; the record ends once the
/// chain is stored at the old height.
#[test]
fn a_rescan_a_fork_shortened_is_back_at_the_new_tip() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.advance(1_000);
    f.commit(1_000).unwrap();
    f.rescan(400).unwrap();
    f.truncate(900);
    f.advance(900);
    let (progress, guard) = (f.session.rescan_progress().unwrap(), f.guard());
    eprintln!(
        "ROW58 fork during a rescan: rescan progress at the new tip 900 {progress:?}, replay guard {guard:?}"
    );
    assert!(
        progress.is_none(),
        "the rescan waits for the old chain's height"
    );
    assert_eq!(guard.unwrap(), 900);
    quit_below_then_past_the_old_height(f, 399);
}

/// After a fork, a cancel leaves the checkpoint at the shorter chain's
/// tip, and a rescan from the birth height then replays to that tip; its
/// record ends once the chain is stored at the old height.
#[test]
fn a_fork_then_a_cancel_and_a_rescan_from_the_birth_height_complete_at_the_shorter_tip() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.engine
        .block_on(f.session.set_birth_height(f.wallet, 300))
        .unwrap();
    f.advance(1_000);
    f.commit(1_000).unwrap();
    f.rescan(400).unwrap();
    f.truncate(900);
    f.advance(600);
    f.cancel();
    let (synced, guard) = (f.synced(), f.guard());
    eprintln!("ROW58 fork then cancel: filter checkpoint {synced}, replay guard {guard:?}");
    assert_eq!(
        synced, 900,
        "the cancel left the checkpoint above the chain"
    );
    assert!(interrupted(&guard), "{guard:?}");
    f.rescan(300).unwrap();
    assert!(replaying(f.guard()));
    f.advance(900);
    let (guard, record) = (f.guard(), f.record());
    eprintln!(
        "ROW58 fork, cancel, rescan from the birth height: replay guard at the new tip 900 {guard:?}, record {record:?}"
    );
    assert_eq!(guard.unwrap(), 900, "the target went back above the chain");
    quit_below_then_past_the_old_height(f, 299);
}

/// The same after a restart: the stored checkpoint stays the old chain's,
/// above the shorter tip, and the resumed replay is still done at the tip.
#[test]
fn a_fork_then_a_cancel_and_a_rescan_from_the_birth_height_complete_at_the_shorter_tip_after_a_restart()
 {
    let f = fixture(false);
    f.credit(1, COIN);
    f.engine
        .block_on(f.session.set_birth_height(f.wallet, 300))
        .unwrap();
    f.advance(1_000);
    f.commit(1_000).unwrap();
    f.rescan(400).unwrap();
    f.truncate(900);
    f.advance(600);
    f.cancel();
    f.rescan(300).unwrap();
    f.crash_on_close();
    let f = f.reopen();
    assert!(f.synced() < 300, "resumed at {}", f.synced() + 1);
    assert!(replaying(f.guard()));
    f.advance(900);
    let (guard, record) = (f.guard(), f.record());
    eprintln!(
        "ROW58 fork, cancel, rescan from the birth height, restart: replay guard at the new tip 900 \
         {guard:?}, record {record:?}"
    );
    assert_eq!(guard.unwrap(), 900, "the target went back above the chain");
    quit_below_then_past_the_old_height(f, 299);
}

/// A stored checkpoint above the target of a record no fork lowered is
/// the replay's own (a quit after its last commit, before the record
/// went): the resumed replay runs to it, and a coin it credits again pays
/// nothing before its spend there replays.
#[test]
fn a_resumed_replay_runs_to_a_stored_checkpoint_above_its_target() {
    use platform_wallet::changeset::CoreChangeSet;
    let f = fixture(false);
    let coin = f.late_coin(7, COIN, 500);
    f.put_coin(coin.clone());
    f.store_core(CoreChangeSet {
        new_utxos: vec![coin.clone()],
        synced_height: Some(1_000),
        ..Default::default()
    });
    f.advance(1_000);
    f.rescan(400).unwrap();
    f.advance(1_010);
    f.see_spent(coin.outpoint);
    f.store_core(CoreChangeSet {
        spent_utxos: vec![coin.clone()],
        synced_height: Some(1_010),
        ..Default::default()
    });
    f.settle();
    f.store_record("1:1000:399:0");
    f.crash_on_close();
    let f = f.reopen();
    assert!(f.synced() < 400);
    f.put_coin(coin.clone());
    f.advance(1_000);
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    let (guard, payment) = (f.guard(), f.pay_from_the_draft(&draft));
    eprintln!(
        "ROW58 stored checkpoint 1010 above the target 1000: replay guard at 1000 {guard:?}, payment {:?}",
        payment.as_ref().map(|p| p.summary().inputs[0].outpoint)
    );
    assert!(replaying(guard), "done below the stored checkpoint");
    assert!(replaying(payment), "the coin spent at 1005 pays");
    f.see_spent(coin.outpoint);
    f.advance(1_010);
    assert_eq!(f.guard().unwrap(), 1_010);
    assert!(!replaying(f.pay_from_the_draft(&draft)));
}

/// An unreadable record whose hold cannot be raised to the birth height
/// at open holds there all the same: once writes work again, a rescan
/// from the birth height ends the hold, in memory and stored.
#[test]
fn an_unreadable_record_whose_raised_hold_is_not_stored_ends_with_a_rescan_from_the_birth_height() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.engine
        .block_on(f.session.set_birth_height(f.wallet, 500))
        .unwrap();
    f.advance(1_000);
    f.commit(1_000).unwrap();
    f.engine
        .block_on(f.session.unload_wallet(f.wallet))
        .unwrap();
    f.store_record("1:1000:1001:0");
    let records = f.records();
    records
        .fail_writes
        .store(true, std::sync::atomic::Ordering::SeqCst);
    f.engine.block_on(f.session.load_wallet(f.wallet)).unwrap();
    records
        .fail_writes
        .store(false, std::sync::atomic::Ordering::SeqCst);
    drop(records);
    assert!(interrupted(&f.guard()));
    f.rescan(500).unwrap();
    let (guard, record) = (f.guard(), f.record());
    eprintln!(
        "ROW58 hold not raised at open, then a rescan from the birth height: replay guard {guard:?}, \
         record {record:?}"
    );
    assert!(replaying(guard), "the hold stays");
    assert!(
        record.is_some_and(|r| !r.cancelled),
        "the stored hold stays"
    );
    f.crash_on_close();
    let f = f.reopen();
    assert!(replaying(f.guard()));
    assert!(f.record().is_some_and(|r| !r.cancelled));
}

/// How the hub holds the funding of the descendant's older coin.
enum OlderFunding {
    Mined,
    Withheld,
    Unmined,
}

/// A wallet born at 50 with root R (spending a coin funded at 150) seen,
/// and its descendant D (spending R's change and a coin funded at 100)
/// not yet: D's older funding as `older` says.
fn abandon_fixture(older: OlderFunding) -> (Fixture, Txid, dashcore::Transaction) {
    let f = fixture(false);
    f.engine
        .block_on(f.session.set_birth_height(f.wallet, 50))
        .unwrap();
    f.advance(1_000);
    f.commit(1_000).unwrap();
    let (a, b) = (f.late_coin(1, COIN, 150), f.late_coin(2, COIN, 100));
    f.put_coin(a.clone());
    f.put_coin(b.clone());
    f.funded_at(a.outpoint.txid, 150);
    match older {
        OlderFunding::Mined => f.funded_at(b.outpoint.txid, 100),
        OlderFunding::Withheld => {}
        OlderFunding::Unmined => f.funded_at_unmined(b.outpoint.txid),
    }
    let root = dashcore::Transaction {
        version: 2,
        lock_time: 0,
        input: vec![dashcore::TxIn {
            previous_output: a.outpoint,
            ..Default::default()
        }],
        output: vec![
            TxOut {
                value: COIN / 4,
                script_pubkey: script_of(FOREIGN),
            },
            TxOut {
                value: COIN / 2,
                script_pubkey: a.txout.script_pubkey.clone(),
            },
        ],
        special_transaction_payload: None,
    };
    let root = f.signed(root, &[]);
    f.see_tx(&root);
    let descendant = dashcore::Transaction {
        version: 2,
        lock_time: 0,
        input: vec![
            dashcore::TxIn {
                previous_output: OutPoint::new(root.txid(), 1),
                ..Default::default()
            },
            dashcore::TxIn {
                previous_output: b.outpoint,
                ..Default::default()
            },
        ],
        output: vec![TxOut {
            value: COIN,
            script_pubkey: script_of(FOREIGN),
        }],
        special_transaction_payload: None,
    };
    let descendant = f.signed(descendant, &[&root]);
    let root_id = root.txid();
    (f, root_id, descendant)
}

fn abandon(
    f: &Fixture,
    root: Txid,
) -> tokio::task::JoinHandle<Result<std::collections::BTreeSet<Txid>, EngineError>> {
    let (s, id, m) = (
        Arc::clone(&f.session),
        f.wallet,
        Arc::clone(&f.session.live().unwrap().manager),
    );
    f.session
        .rt
        .spawn(async move { s.abandon_inner(&m, id, root).await })
}

/// The abandon is planned under the lock that applies it: a descendant
/// that arrives first, spending also a coin funded below the root's, is
/// abandoned with it once the replay from that lower block is stored, and
/// not at all when that cannot be.
#[test]
fn an_abandon_stores_the_replay_of_a_descendant_that_arrives_before_it_applies() {
    let (f, root_id, descendant) = abandon_fixture(OlderFunding::Mined);
    let descendant_id = descendant.txid();
    let pause = Arc::new(crate::coins::TestPause::default());
    *f.session.hub.pause_abandon.lock().unwrap() = Some(Arc::clone(&pause));
    let first = abandon(&f, root_id);
    eventually("the abandon's pause", || {
        pause.reached.load(std::sync::atomic::Ordering::SeqCst)
    });
    f.see_tx(&descendant);
    let records = f.records();
    records
        .fail_writes
        .store(true, std::sync::atomic::Ordering::SeqCst);
    pause.release.notify_one();
    let first = f.engine.block_on(first).unwrap();
    records
        .fail_writes
        .store(false, std::sync::atomic::Ordering::SeqCst);
    drop(records);
    let (root_state, descendant_state) = (f.abandon_state(root_id), f.abandon_state(descendant_id));
    eprintln!(
        "ROW58 descendant before the abandon applies, its replay not stored: {first:?}, root \
         (abandoned, key-wallet holds it) {root_state:?}, descendant {descendant_state:?}"
    );
    assert!(first.is_err());
    assert_eq!(
        root_state,
        (false, true),
        "the root went without its replay"
    );
    assert_eq!(
        descendant_state,
        (false, true),
        "the descendant went without its replay"
    );

    let second = f.engine.block_on(abandon(&f, root_id)).unwrap().unwrap();
    assert_eq!(second, [root_id, descendant_id].into_iter().collect());
    assert_eq!(f.record().map(|r| r.reached), Some(99));
    assert_eq!(f.abandon_state(descendant_id), (true, false));
}

/// A coin whose funding the hub does not know requires a scan from birth.
/// Known unmined funding cannot be found by that scan.
#[test]
fn an_abandon_releasing_a_coin_of_unknown_funding_height_replays_from_the_birth_height() {
    for (older, checkpoint) in [(OlderFunding::Withheld, 49), (OlderFunding::Unmined, 149)] {
        let (f, root_id, descendant) = abandon_fixture(older);
        f.see_tx(&descendant);
        let abandoned = f.engine.block_on(abandon(&f, root_id)).unwrap().unwrap();
        let record = f.record();
        eprintln!(
            "ROW58 abandon of a coin of unknown funding height: {abandoned:?}, record {record:?}"
        );
        assert_eq!(abandoned.len(), 2);
        assert_eq!(
            record.map(|r| r.reached),
            Some(checkpoint),
            "replay covers the confirmed or unknown funding"
        );
    }
}

/// A wallet born at 50, scanned and stored to 1000.
fn scanned_to_1000() -> Fixture {
    let f = fixture(false);
    f.engine
        .block_on(f.session.set_birth_height(f.wallet, 50))
        .unwrap();
    f.advance(1_000);
    f.commit(1_000).unwrap();
    f
}

/// A coin of `value` to a fresh receive address, funded by a transaction
/// of its own mined at `height`, which the history holds; the coin is not
/// in key-wallet's unspent set.
fn funded_coin(f: &Fixture, seed: u8, value: u64, height: u32) -> (Utxo, dashcore::Transaction) {
    let mut coin = f.late_coin(seed, value, height);
    let funding = dashcore::Transaction {
        version: 2,
        lock_time: u32::from(seed),
        input: vec![dashcore::TxIn {
            previous_output: OutPoint::new(Txid::from_byte_array([seed; 32]), 0),
            ..Default::default()
        }],
        output: vec![coin.txout.clone()],
        special_transaction_payload: None,
    };
    coin.outpoint = OutPoint::new(funding.txid(), 0);
    f.funded_at(funding.txid(), height);
    (coin, funding)
}

/// An unconfirmed transaction spending `inputs` to a foreign address.
fn unconfirmed_spend(seed: u8, inputs: &[OutPoint]) -> dashcore::Transaction {
    dashcore::Transaction {
        version: 2,
        lock_time: u32::from(seed),
        input: (inputs.iter())
            .map(|o| dashcore::TxIn {
                previous_output: *o,
                ..Default::default()
            })
            .collect(),
        output: vec![TxOut {
            value: COIN / 10,
            script_pubkey: script_of(FOREIGN),
        }],
        special_transaction_payload: None,
    }
}

impl Fixture {
    /// The state a reload leaves for `tx`, recorded unconfirmed by an earlier
    /// session: the history holds it with `own` (input index, coin) as the
    /// wallet's inputs, key-wallet holds no record of it, and each of those
    /// coins is spent with a claim naming it.
    fn recorded_by_an_earlier_session(&self, tx: &dashcore::Transaction, own: &[(u32, &Utxo)]) {
        self.held_with_claims(tx, own);
        assert_eq!(self.abandon_state(tx.txid()), (false, false));
    }

    /// The history holds `tx` with `own` (input index, coin) as the wallet's
    /// inputs, as its stored record names them, and each of those coins is
    /// spent with a claim naming it.
    fn held_with_claims(&self, tx: &dashcore::Transaction, own: &[(u32, &Utxo)]) {
        let txid = tx.txid();
        self.session.hub.history.with_wallet(self.wallet, |h| {
            h.txs.insert(
                txid,
                crate::history::TxEntry {
                    tx: tx.clone(),
                    context: key_wallet::transaction_checking::TransactionContext::Mempool,
                    instant_locked: false,
                    first_seen: None,
                    own_inputs: (own.iter())
                        .map(|(i, c)| (*i, (c.txout.value, c.address.clone())))
                        .collect(),
                    abandoned: false,
                },
            )
        });
        let claims: Vec<(OutPoint, Option<Txid>)> =
            own.iter().map(|(_, c)| (c.outpoint, Some(txid))).collect();
        let (session, id) = (Arc::clone(&self.session), self.wallet);
        let inner = Arc::clone(&session);
        self.engine
            .block_on(session.on_runtime(async move {
                let wallet = inner.wallet(&id).await?;
                let mut state = wallet.state_mut().await;
                crate::history_ops::restore_spent_claims(&mut state, &claims);
                Ok(())
            }))
            .unwrap();
    }

    /// The input indexes key-wallet's records of `txid` name as the wallet's.
    fn recorded_own_inputs(&self, txid: Txid) -> Option<Vec<u32>> {
        let manager = Arc::clone(&self.session.live().unwrap().manager);
        self.engine.block_on(async {
            let wm = manager.wallet_manager_arc();
            let wm = wm.read().await;
            let info = &wm.get_wallet_info(&self.wallet.0).unwrap().core_wallet;
            let records: Vec<_> = (info.accounts.all_accounts().into_iter())
                .filter_map(|a| a.transactions().get(&txid))
                .collect();
            (!records.is_empty()).then(|| {
                (records.iter())
                    .flat_map(|r| r.input_details.iter().map(|i| i.index))
                    .collect()
            })
        })
    }

    /// The filter scan delivers `tx` in the block at `height`.
    fn deliver_in_block(&self, tx: &dashcore::Transaction, height: u32) {
        use key_wallet::transaction_checking::{
            BlockInfo, TransactionContext, WalletTransactionChecker,
        };
        let (manager, id, tx) = (
            Arc::clone(&self.session.live().unwrap().manager),
            self.wallet,
            tx.clone(),
        );
        self.engine.block_on(async move {
            let wm = manager.wallet_manager_arc();
            let mut wm = wm.write().await;
            let (wallet, info) = wm.get_wallet_and_info_mut(&id.0).unwrap();
            let mut wallet = wallet.clone();
            let block = BlockInfo::new(height, dashcore::BlockHash::all_zeros(), 9);
            info.core_wallet
                .check_core_transaction(
                    &tx,
                    TransactionContext::InBlock(block),
                    &mut wallet,
                    true,
                    true,
                )
                .await;
        });
    }

    fn confirmed_balance(&self) -> u64 {
        (self.session.balances(&self.wallet).unwrap()).map_or(0, |b| b.confirmed)
    }
}

/// A send an earlier session recorded, abandoned after a reload: key-wallet
/// holds no record of it, so the coin it released comes from the history's
/// record of it. The scan replays from below the coin's funding block, and
/// once the replay passes it the coin is back in the coin list and the
/// balance.
#[test]
fn an_abandon_of_a_send_key_wallet_holds_no_record_of_replays_its_coins_funding_block() {
    let f = scanned_to_1000();
    let (coin, funding) = funded_coin(&f, 1, COIN, 150);
    let send = unconfirmed_spend(7, &[coin.outpoint]);
    f.recorded_by_an_earlier_session(&send, &[(0, &coin)]);
    let before = (f.offers(coin.outpoint), f.confirmed_balance());

    let abandoned = f
        .engine
        .block_on(abandon(&f, send.txid()))
        .unwrap()
        .unwrap();
    let (synced, record) = (f.synced(), f.record());
    f.deliver_in_block(&funding, 150);
    f.advance(1_000);
    let after = (f.offers(coin.outpoint), f.confirmed_balance());
    eprintln!(
        "ROW68 abandon of a send with no key-wallet record: {abandoned:?}, checkpoint {synced}, \
         record {record:?}, coin listed and confirmed balance before {before:?}, after the replay \
         {after:?}"
    );
    assert_eq!(abandoned, [send.txid()].into_iter().collect());
    assert_eq!(synced, 149, "replayed from below the coin's funding block");
    assert_eq!(record.map(|r| r.reached), Some(149));
    assert!(!before.0);
    assert!(after.0, "the coin is back in the coin list");
    assert_eq!(after.1, before.1 + COIN, "and in the balance");
}

/// A send key-wallet holds a record of that names none of the wallet's
/// inputs (it saw the send before the coin), while the history's record
/// names the coin funded at 150: the abandon replays from below that coin's
/// funding block.
#[test]
fn an_abandon_replays_a_coin_only_the_historys_record_names() {
    let f = scanned_to_1000();
    let (coin, _) = funded_coin(&f, 4, COIN, 150);
    let mut send = unconfirmed_spend(10, &[coin.outpoint]);
    send.output.push(TxOut {
        value: COIN / 2,
        script_pubkey: coin.txout.script_pubkey.clone(),
    });
    f.see_tx(&send);
    f.held_with_claims(&send, &[(0, &coin)]);
    let recorded = f.recorded_own_inputs(send.txid());

    let abandoned = f
        .engine
        .block_on(abandon(&f, send.txid()))
        .unwrap()
        .unwrap();
    let (synced, record) = (f.synced(), f.record());
    eprintln!(
        "ROW68 abandon of a send whose key-wallet record names inputs {recorded:?}: \
         {abandoned:?}, checkpoint {synced}, record {record:?}"
    );
    assert_eq!(
        recorded,
        Some(Vec::new()),
        "key-wallet's record names no coin"
    );
    assert_eq!(abandoned, [send.txid()].into_iter().collect());
    assert_eq!(synced, 149, "replayed from below the coin's funding block");
    assert_eq!(record.map(|r| r.reached), Some(149));
}

/// An incoming payment an earlier session recorded unconfirmed, abandoned
/// after a reload: it spends none of the wallet's coins, so nothing is
/// replayed, though the history knows none of its inputs' funding.
#[test]
fn an_abandon_of_an_incoming_payment_key_wallet_holds_no_record_of_replays_nothing() {
    let f = scanned_to_1000();
    let foreign = OutPoint::new(Txid::from_byte_array([9; 32]), 0);
    let (to_us, _) = funded_coin(&f, 2, COIN, 150);
    let mut payment = unconfirmed_spend(8, &[foreign]);
    payment.output[0].script_pubkey = to_us.txout.script_pubkey.clone();
    f.recorded_by_an_earlier_session(&payment, &[]);

    let abandoned = f
        .engine
        .block_on(abandon(&f, payment.txid()))
        .unwrap()
        .unwrap();
    let (synced, record) = (f.synced(), f.record());
    eprintln!(
        "ROW68 abandon of an incoming payment with no key-wallet record: {abandoned:?}, \
         checkpoint {synced}, record {record:?}"
    );
    assert_eq!(abandoned, [payment.txid()].into_iter().collect());
    assert_eq!(synced, 1_000, "no replay");
    assert_eq!(record, None);
}

/// A mixing transaction an earlier session recorded unconfirmed, abandoned
/// after a reload: of its inputs only the wallet's coin (funded at 150) is
/// replayed, not the other participants' (their funding unknown, which would
/// replay from the birth height).
#[test]
fn an_abandon_of_a_mixing_transaction_key_wallet_holds_no_record_of_replays_only_its_own_coin() {
    let f = scanned_to_1000();
    let (coin, _) = funded_coin(&f, 3, COIN, 150);
    let theirs = [
        OutPoint::new(Txid::from_byte_array([10; 32]), 0),
        OutPoint::new(Txid::from_byte_array([11; 32]), 1),
    ];
    let mix = unconfirmed_spend(9, &[theirs[0], coin.outpoint, theirs[1]]);
    f.recorded_by_an_earlier_session(&mix, &[(1, &coin)]);

    let abandoned = f.engine.block_on(abandon(&f, mix.txid())).unwrap().unwrap();
    let (synced, record) = (f.synced(), f.record());
    eprintln!(
        "ROW68 abandon of a mixing transaction with no key-wallet record: {abandoned:?}, \
         checkpoint {synced}, record {record:?}"
    );
    assert_eq!(abandoned, [mix.txid()].into_iter().collect());
    assert_eq!(synced, 149, "replayed from below the wallet's coin only");
    assert_eq!(record.map(|r| r.reached), Some(149));
}

/// A replay whose target a fork lowered, from a checkpoint of 6000 to
/// 5000, then the new chain grows to 5050 and a coin funded at 150 is
/// spent at 5025, committed; after a crash (and, with `second_fork`, a
/// fork back to 5040 first) the resumed replay refuses the coin until its
/// spend replays.
fn a_fork_then_canonical_progress_survives_a_crash(second_fork: Option<u32>) {
    use platform_wallet::changeset::CoreChangeSet;
    let f = fixture(false);
    let coin = f.late_coin(7, COIN, 150);
    f.put_coin(coin.clone());
    f.store_core(CoreChangeSet {
        new_utxos: vec![coin.clone()],
        synced_height: Some(6_000),
        ..Default::default()
    });
    f.advance(6_000);
    f.rescan(100).unwrap();
    f.batch_in_flight();
    f.truncate(5_000);
    f.advance(5_000);
    f.see_spent(coin.outpoint);
    f.store_core(CoreChangeSet {
        spent_utxos: vec![coin.clone()],
        synced_height: Some(5_025),
        ..Default::default()
    });
    f.advance(5_050);
    f.commit(5_050).unwrap();
    if let Some(height) = second_fork {
        f.truncate(height);
    }
    let before = f.record();
    f.crash_on_close();
    let f = f.reopen();
    assert!(f.synced() < 100);
    f.put_coin(coin.clone());
    f.advance(5_000);
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    let (guard, payment) = (f.guard(), f.pay_from_the_draft(&draft));
    eprintln!(
        "ROW58 fork, growth, spend at 5025, second fork {second_fork:?}, crash: record {before:?}, \
         replay guard at 5000 {guard:?}, payment {:?}",
        payment.as_ref().map(|p| p.summary().inputs[0].outpoint)
    );
    assert!(replaying(guard), "done below the new chain's spend");
    assert!(replaying(payment), "the coin spent at 5025 pays");
    f.see_spent(coin.outpoint);
    f.advance(5_050);
    assert!(!replaying(f.pay_from_the_draft(&draft)));
}

#[test]
fn a_fork_lowered_replay_keeps_the_new_chains_progress_across_a_crash() {
    a_fork_then_canonical_progress_survives_a_crash(None);
}

#[test]
fn a_second_fork_keeps_the_new_chains_progress_below_it_across_a_crash() {
    a_fork_then_canonical_progress_survives_a_crash(Some(5_040));
}

/// ROW73 (pasta's 11-08 payment): a normal payment of everything with
/// Subtract fee, from a wallet that also holds a coin still being mixed and
/// a fully mixed one.
mod normal_payment_beside_mixing {
    use std::collections::BTreeMap;
    use std::sync::Arc;

    use dashcore::{Address, OutPoint, Transaction, TxIn, TxOut, Txid};
    use dw_vault::{Credential, GrantPurpose};
    use key_wallet::Utxo;
    use key_wallet::transaction_checking::TransactionContext;

    use super::{FOREIGN, send_failure};
    use crate::EngineError;
    use crate::history::TxEntry;
    use crate::platform::lease::session_tests::{Fixture, fixture};
    use crate::send::{CoinSource, FeeMode, Recipient, SendFailure};

    /// The unmixed coin: 215.74478465 DASH.
    const UNMIXED: u64 = 21_574_478_465;
    const MIXING: u64 = 100_001_000;
    const MIXED: u64 = 10_000_100;
    const RECOMMENDED: FeeMode = FeeMode::Recommended { target_blocks: 6 };
    /// One P2PKH input, one P2PKH output, no change, at the recommended rate.
    const FEE: u64 = 19_200;

    /// A denomination `rounds` mixing transactions deep, as the wallet holds
    /// it: the chain in the history, the last output in the CoinJoin account.
    fn coinjoin_coin(f: &Fixture, seed: u8, value: u64, rounds: u32) -> OutPoint {
        let session = Arc::clone(&f.session);
        let id = f.wallet;
        let address: Address = f
            .engine
            .block_on(session.on_runtime({
                let session = Arc::clone(&session);
                async move {
                    let mut a = session.reserve_coinjoin_addresses(id, 1, false).await?;
                    Ok::<_, EngineError>(a.remove(0))
                }
            }))
            .unwrap();
        let pay = |value| TxOut {
            value,
            script_pubkey: address.script_pubkey(),
        };
        let spend = |previous_output| TxIn {
            previous_output,
            ..Default::default()
        };
        // Created beside a non-denominated output: round 0; each spend of it
        // to itself, in full, adds one.
        let mut tx = Transaction {
            version: 2,
            lock_time: 0,
            input: vec![spend(OutPoint::new(Txid::from_byte_array([seed; 32]), 0))],
            output: vec![pay(value), pay(1_234_567)],
            special_transaction_payload: None,
        };
        let mut chain = vec![(tx.clone(), BTreeMap::new())];
        for _ in 0..rounds {
            tx = Transaction {
                input: vec![spend(OutPoint::new(tx.txid(), 0))],
                output: vec![pay(value)],
                ..tx
            };
            chain.push((tx.clone(), BTreeMap::from([(0, (value, address.clone()))])));
        }
        let outpoint = OutPoint::new(tx.txid(), 0);
        (f.session.hub.history).with_wallet(f.wallet, |h| {
            for (tx, own_inputs) in chain {
                let entry = TxEntry {
                    tx,
                    context: TransactionContext::Mempool,
                    instant_locked: true,
                    first_seen: None,
                    own_inputs,
                    abandoned: false,
                };
                h.txs.insert(entry.tx.txid(), entry);
            }
        });
        let mut utxo = Utxo::new(outpoint, pay(value), address.clone(), 1, false);
        utxo.is_confirmed = true;
        f.engine
            .block_on(session.on_runtime({
                let session = Arc::clone(&session);
                async move {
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
                    Ok::<_, EngineError>(())
                }
            }))
            .unwrap();
        outpoint
    }

    fn max(f: &Fixture, source: CoinSource) -> u64 {
        f.engine
            .block_on(f.session.max_spendable(f.wallet, source, RECOMMENDED))
            .unwrap()
    }

    fn draft(f: &Fixture, amount: u64) -> Arc<crate::send::TxDraft> {
        let d = f.session.new_tx_draft(f.wallet).unwrap();
        d.set_recipients(vec![Recipient {
            address: FOREIGN.into(),
            amount,
            subtract_fee_from_amount: true,
            label: None,
            message: None,
        }])
        .unwrap();
        d.set_source(CoinSource::Any).unwrap();
        d.set_fee(RECOMMENDED).unwrap();
        d
    }

    /// A chosen CoinJoin coin counts in Tools and is not called gone. A payment
    /// refuses it, and Send says so before an amount is entered too.
    #[test]
    fn the_coin_summary_counts_a_chosen_coinjoin_coin_in_tools_only() {
        let f = fixture(false);
        let plain = f.credit(1, UNMIXED);
        f.credit(2, MIXED);
        let mixed = coinjoin_coin(&f, 3, MIXED, 8);
        let rows = f.session.utxos(f.wallet, Default::default());
        let rows = f.engine.block_on(rows).unwrap();
        assert_eq!(rows.len(), 3);
        for row in rows {
            let summary = f.engine.block_on(f.session.coin_selection_summary(
                f.wallet,
                vec![row.outpoint],
                true,
                Vec::new(),
                None,
                RECOMMENDED,
                false,
            ));
            let refused = summary.unwrap().unavailable;
            assert_eq!(row.coinjoin_account, row.outpoint == mixed);
            assert_eq!(!refused.is_empty(), row.coinjoin_account, "{refused:?}");
            assert_eq!(row.coinjoin_denominated, row.outpoint != plain);
        }
        let said = |payment, recipients| {
            let s = f.engine.block_on(f.session.coin_selection_summary(
                f.wallet,
                vec![plain, mixed],
                payment,
                recipients,
                None,
                RECOMMENDED,
                false,
            ));
            let s = s.unwrap();
            (s.quantity, s.amount, s.unavailable)
        };
        assert_eq!(said(false, Vec::new()), (2, UNMIXED + MIXED, Vec::new()));
        assert_eq!(said(true, Vec::new()), (1, UNMIXED, vec![mixed]));
        let pay = crate::SummaryRecipient {
            address: Some(FOREIGN.into()),
            amount: MIXED,
            subtract_fee: false,
        };
        assert_eq!(said(true, vec![pay]), (1, UNMIXED, vec![mixed]));
        let d = draft(&f, MIXED);
        d.set_source(CoinSource::Outpoints(vec![plain, mixed]))
            .unwrap();
        let refused = f.engine.block_on(d.estimate());
        assert_eq!(
            send_failure(refused),
            SendFailure::OutpointUnavailable(mixed)
        );
    }

    /// The review's figures (`TxEstimate`, before the user authorises) say
    /// when the payment spends a fully mixed coin, as its prepared summary
    /// says after: a payment from other coins does not.
    #[test]
    fn the_estimate_says_when_a_payment_spends_fully_mixed_coins() {
        let f = fixture(false);
        f.credit(1, UNMIXED);
        coinjoin_coin(&f, 2, MIXING, 2);
        coinjoin_coin(&f, 3, MIXED, 8);
        let says = |d: &Arc<crate::send::TxDraft>| {
            f.engine.block_on(d.estimate()).unwrap().spends_fully_mixed
        };
        assert!(!says(&draft(&f, UNMIXED / 2)), "the unmixed coin pays");
        let mixed = draft(&f, MIXED);
        mixed.set_source(CoinSource::FullyMixedOnly).unwrap();
        assert!(says(&mixed), "the fully mixed coin pays");
        // With no session running, a payment larger than the other coins
        // reaches the fully mixed one last.
        let all = draft(&f, UNMIXED + MIXING + MIXED);
        assert!(says(&all), "every coin pays");
    }

    /// Small amounts at the recommended rate: Max of a small coin delivers
    /// what the fee leaves of it, a coin the fee would take whole is
    /// refused, and a payment far below its own fee keeps its change to the
    /// duff.
    #[test]
    fn small_payments_pay_the_recommended_fee_exactly() {
        let f = fixture(false);
        let coin = f.credit(1, 30_000);
        let e = f.engine.block_on(draft(&f, 30_000).estimate()).unwrap();
        assert_eq!((e.fee, e.total_sent, e.change), (FEE, 30_000 - FEE, None));
        f.spend_coin(coin);
        let coin = f.credit(2, FEE + 300);
        assert_eq!(
            send_failure(f.engine.block_on(draft(&f, FEE + 300).estimate())),
            SendFailure::AmountTooSmallAfterFee { index: 0 }
        );
        f.spend_coin(coin);
        f.credit(3, UNMIXED);
        let d = draft(&f, 1_000);
        d.set_recipients(vec![Recipient {
            address: FOREIGN.into(),
            amount: 1_000,
            subtract_fee_from_amount: false,
            label: None,
            message: None,
        }])
        .unwrap();
        let e = f.engine.block_on(d.estimate()).unwrap();
        assert_eq!(
            (e.fee, e.total_sent, e.change),
            (22_600, 1_000, Some(UNMIXED - 1_000 - 22_600))
        );
    }

    #[test]
    fn a_full_balance_subtract_fee_payment_spends_only_the_unmixed_coin() {
        let f = fixture(false);
        let unmixed = f.credit(1, UNMIXED);
        coinjoin_coin(&f, 2, MIXING, 2);
        coinjoin_coin(&f, 3, MIXED, 8);
        // Beside a running mixer: its denominations are not ordinary money.
        f.session.coinjoin.set_mixing_for_test(f.wallet, true);
        // The mixing view tells the two apart: one fully mixed, one not yet.
        assert_eq!(max(&f, CoinSource::FullyMixedOnly), MIXED);
        // A normal payment counts the unmixed coin alone.
        assert_eq!(max(&f, CoinSource::Any), UNMIXED);

        // Part of it keeps its change: no change becomes fee (LIST row 34).
        let half = f
            .engine
            .block_on(draft(&f, UNMIXED / 2).estimate())
            .unwrap();
        assert_eq!(
            (half.input_count, half.change, half.fee, half.total_sent),
            (1, Some(UNMIXED - UNMIXED / 2), 22_600, UNMIXED / 2 - 22_600)
        );

        let all = draft(&f, UNMIXED);
        let e = f.engine.block_on(all.estimate()).unwrap();
        assert_eq!(
            (e.input_count, e.change, e.size_bytes, e.fee, e.total_sent),
            (1, None, 192, FEE, UNMIXED - FEE)
        );
        let grant = f.grant(GrantPurpose::Spend { max_duffs: UNMIXED }, Credential::None);
        let prepared = f.engine.block_on(all.prepare(grant)).unwrap();
        let s = prepared.summary().clone();
        assert_eq!(
            s.inputs.iter().map(|i| i.outpoint).collect::<Vec<_>>(),
            [unmixed]
        );
        assert_eq!(s.outputs.len(), 1, "{:?}", s.outputs);
        assert!(!s.outputs[0].is_change && !s.outputs[0].is_mine);
        assert_eq!(
            (s.outputs[0].amount, s.total_sent, s.fee, s.total_debit),
            (UNMIXED - FEE, UNMIXED - FEE, FEE, UNMIXED)
        );
        // The signed transaction pays that fee (inputs − outputs). The fee
        // budgets the largest signature (148-byte input), so the signed size
        // is at most the estimate and the rate it pays at least the recommended.
        let tx: Transaction = dashcore::consensus::deserialize(&prepared.raw().unwrap()).unwrap();
        assert_eq!(
            tx.input
                .iter()
                .map(|i| i.previous_output)
                .collect::<Vec<_>>(),
            [unmixed]
        );
        let out: u64 = tx.output.iter().map(|o| o.value).sum();
        assert_eq!(UNMIXED - out, FEE);
        let size = dashcore::consensus::serialize(&tx).len() as u64;
        assert_eq!(size, u64::from(s.size_bytes));
        assert!((190..=192).contains(&size), "signed size {size}");
        assert_eq!(s.fee_rate_per_kb, FEE * 1000 / size);
        assert!(s.fee_rate_per_kb >= 100_000);

        // Normal funds read 0 once it is signed, and once the wallet sees it
        // spent; the same payment is then refused for them, which is what the
        // Pay form showed behind the receipt.
        assert_eq!(max(&f, CoinSource::Any), 0);
        f.spend_coin(unmixed);
        assert_eq!(max(&f, CoinSource::Any), 0);
        assert_eq!(
            send_failure(f.engine.block_on(all.estimate())),
            SendFailure::AmountExceedsBalance { available: 0 }
        );
        // The CoinJoin account's coins are where they were.
        assert_eq!(max(&f, CoinSource::FullyMixedOnly), MIXED);
    }

    /// Dash Core mixes on BIP44 external and internal chains. A wallet
    /// restored from one must report the same denominated coins, rounds and
    /// fully mixed balance (`GetRealOutpointCoinJoinRounds`, `IsFullyMixed`).
    #[test]
    fn core_mixed_bip44_coins_report_dash_core_rounds_and_balance() {
        use std::str::FromStr;

        use dashcore::{Address, Transaction, TxIn, TxOut, Txid};
        use dw_coinjoin::denoms::{COLLATERAL_AMOUNT, DENOMINATIONS};
        use dw_coinjoin::rounds::{is_fully_mixed, salt_to_display_hex};

        use crate::EngineError;
        use crate::coins::CoinFilter;

        let f = super::fixture(false);
        let session = Arc::clone(&f.session);
        let id = f.wallet;
        let receive = || -> Address {
            let info = f
                .engine
                .block_on(f.session.next_receive_address(id, None))
                .unwrap();
            Address::from_str(&info.address).unwrap().assume_checked()
        };
        let change = || -> Address {
            f.engine
                .block_on(session.on_runtime({
                    let session = Arc::clone(&session);
                    async move {
                        let wallet = session.wallet(&id).await?;
                        Ok::<_, EngineError>(
                            wallet.core().next_change_address_for_account(0).await?,
                        )
                    }
                }))
                .unwrap()
        };
        let fund_addr = receive();
        let fresh_addr = receive();
        let partial_addr = receive();
        let yes_addr = receive();
        let no_addr = receive();
        let deep_addr = receive();
        let deep_change = change();
        let small_addr = receive();
        let rebalance_addr = receive();
        let collateral_addr = change();
        let change_addr = change();

        let foreign_script = Address::from_str(FOREIGN)
            .unwrap()
            .assume_checked()
            .script_pubkey();
        let pay_to = |addr: &Address, value| TxOut {
            value,
            script_pubkey: addr.script_pubkey(),
        };
        let spend = |previous_output| TxIn {
            previous_output,
            ..Default::default()
        };

        let unmixed_val = 50_000_000u64;
        let change_val = 25_000_000u64;
        let d = DENOMINATIONS[2];
        let d_small = DENOMINATIONS[3];
        let collateral_val = 2 * COLLATERAL_AMOUNT;
        let denom_count = 6u64;
        let funding_val = unmixed_val + change_val + collateral_val + denom_count * d;

        let mut height = 10u32;
        let fund_tx = Transaction {
            version: 2,
            lock_time: 1,
            input: vec![spend(OutPoint::new(Txid::from_byte_array([0x11; 32]), 0))],
            output: vec![pay_to(&fund_addr, funding_val)],
            special_transaction_payload: None,
        };
        f.see_in(&fund_tx, super::mined_at(height));
        height += 1;

        // CreateDenominated on BIP44: denominations beside non-denominated
        // change, so each fresh denomination is round 0. Ten small
        // denominations later combine 10:1 into `d` (a V24 rebalance).
        let mut denom_outputs = vec![
            pay_to(&fund_addr, unmixed_val),
            pay_to(&fresh_addr, d),
            pay_to(&partial_addr, d),
            pay_to(&yes_addr, d),
            pay_to(&no_addr, d),
            pay_to(&deep_addr, d),
        ];
        for _ in 0..10 {
            denom_outputs.push(pay_to(&small_addr, d_small));
        }
        denom_outputs.push(pay_to(&collateral_addr, collateral_val));
        denom_outputs.push(pay_to(&change_addr, change_val));
        let denom_tx = Transaction {
            version: 2,
            lock_time: 2,
            input: vec![spend(OutPoint::new(fund_tx.txid(), 0))],
            output: denom_outputs,
            special_transaction_payload: None,
        };
        let out_sum: u64 = denom_tx.output.iter().map(|o| o.value).sum();
        assert_eq!(out_sum, funding_val, "denomination transaction pays no fee");
        f.see_in(&denom_tx, super::mined_at(height));
        height += 1;

        let mut mix =
            |start: OutPoint, to: &Address, value: u64, rounds: u32, tag: u8| -> OutPoint {
                let mut prev = start;
                for r in 0..rounds {
                    let tx = Transaction {
                        version: 2,
                        lock_time: u32::from(tag) * 100 + r,
                        input: vec![
                            spend(prev),
                            spend(OutPoint::new(
                                Txid::from_byte_array([tag.wrapping_add(r as u8); 32]),
                                1,
                            )),
                        ],
                        output: vec![
                            pay_to(to, value),
                            TxOut {
                                value,
                                script_pubkey: foreign_script.clone(),
                            },
                        ],
                        special_transaction_payload: None,
                    };
                    f.see_in(&tx, super::mined_at(height));
                    height += 1;
                    prev = OutPoint::new(tx.txid(), 0);
                }
                prev
            };

        let op_fresh = OutPoint::new(denom_tx.txid(), 1);
        let op_partial = mix(OutPoint::new(denom_tx.txid(), 2), &partial_addr, d, 2, 0x21);
        let op_four_a = mix(OutPoint::new(denom_tx.txid(), 3), &yes_addr, d, 4, 0x31);
        let op_four_b = mix(OutPoint::new(denom_tx.txid(), 4), &no_addr, d, 4, 0x41);
        let op_deep = mix(OutPoint::new(denom_tx.txid(), 5), &deep_change, d, 7, 0x51);

        let rebalance_tx = Transaction {
            version: 2,
            lock_time: 900,
            input: (0..10)
                .map(|i| spend(OutPoint::new(denom_tx.txid(), 6 + i)))
                .collect(),
            output: vec![pay_to(&rebalance_addr, d)],
            special_transaction_payload: None,
        };
        f.see_in(&rebalance_tx, super::mined_at(height));
        let op_rebalanced = OutPoint::new(rebalance_tx.txid(), 0);
        f.quietly_at(height + 5);

        let salt = (0u8..=255)
            .map(|s| [s; 32])
            .find(|salt| {
                is_fully_mixed(4, 4, &op_four_a, salt) != is_fully_mixed(4, 4, &op_four_b, salt)
            })
            .expect("two outpoints disagree on some salt");
        let (op_yes, op_no) = if is_fully_mixed(4, 4, &op_four_a, &salt) {
            (op_four_a, op_four_b)
        } else {
            (op_four_b, op_four_a)
        };
        f.engine
            .block_on(f.session.set_coinjoin_salt(id, salt_to_display_hex(&salt)))
            .unwrap();

        let status = f.session.coinjoin_status(id).unwrap();
        assert_eq!(status.balances.denominated, denom_count * d);
        assert_eq!(status.balances.fully_mixed, 2 * d);
        let report = f.engine.block_on(f.session.recovery_report(id, 0)).unwrap();
        assert_eq!(report.fully_mixed, status.balances.fully_mixed);
        assert_eq!(status.balances.normalized_anonymized, d * 14 / 4);
        assert_eq!(status.progress.average_rounds, f64::from(14_f32 / 6_f32));
        assert_eq!(status.balances.coinjoin_account, 0);
        assert_eq!(
            status.balances.anonymizable,
            unmixed_val + change_val + 4 * d
        );
        assert_eq!(
            f.session.wallet_infos().unwrap()[0]
                .balances
                .unwrap()
                .coinjoin,
            2 * d
        );

        let rounds_of = |op: OutPoint| {
            let row = f
                .engine
                .block_on(f.session.utxos(id, CoinFilter::default()))
                .unwrap()
                .into_iter()
                .find(|u| u.outpoint == op)
                .unwrap_or_else(|| panic!("missing {op}"));
            (row.coinjoin_denominated, row.coinjoin_rounds)
        };
        assert_eq!(rounds_of(op_fresh), (true, Some(0)));
        assert_eq!(rounds_of(op_partial), (true, Some(2)));
        assert_eq!(rounds_of(op_yes), (true, Some(4)));
        assert_eq!(rounds_of(op_no), (true, Some(4)));
        assert_eq!(rounds_of(op_deep), (true, Some(7)));
        assert_eq!(rounds_of(op_rebalanced), (true, Some(0)));
        assert_eq!(rounds_of(OutPoint::new(denom_tx.txid(), 0)), (false, None));
        assert_eq!(
            rounds_of(OutPoint::new(denom_tx.txid(), 16)),
            (false, None),
            "collateral is not a denomination"
        );
        assert_eq!(rounds_of(OutPoint::new(denom_tx.txid(), 17)), (false, None));

        let mut mixed: Vec<_> = f
            .engine
            .block_on(f.session.utxos(
                id,
                CoinFilter {
                    fully_mixed_only: true,
                    ..Default::default()
                },
            ))
            .unwrap()
            .into_iter()
            .map(|u| u.outpoint)
            .collect();
        mixed.sort();
        let mut expected = vec![op_yes, op_deep];
        expected.sort();
        assert_eq!(mixed, expected);

        let spendable = |source| {
            f.engine
                .block_on(f.session.max_spendable(id, source, RECOMMENDED))
                .unwrap()
        };
        // Denominations on BIP44 addresses are ordinary money: this wallet
        // never mixes them (Dash Core's ordinary send spends them last).
        let bip44_denominations: u64 = f
            .engine
            .block_on(f.session.utxos(id, CoinFilter::default()))
            .unwrap()
            .into_iter()
            .filter(|u| u.coinjoin_denominated && !u.reserved && !u.user_locked)
            .map(|u| u.amount)
            .sum();
        assert!(bip44_denominations > 0);
        assert_eq!(
            spendable(CoinSource::Any),
            unmixed_val + change_val + collateral_val + bip44_denominations
        );
        assert_eq!(spendable(CoinSource::FullyMixedOnly), 2 * d);

        let view = f.engine.block_on(f.session.read_mix_view(id)).unwrap();
        for denominations in [true, false] {
            let funding = view.funding_inputs(dashcore::Network::Regtest, denominations);
            for op in [op_fresh, op_partial, op_yes, op_no, op_deep, op_rebalanced] {
                assert!(
                    !funding.contains(&op),
                    "a BIP44 denomination must not be spent by CoinJoin funding ({denominations})"
                );
            }
        }

        let fence = f.engine.block_on(f.session.coin_fence(id)).unwrap();
        let wallet = f.engine.block_on(f.session.wallet(&id)).unwrap();
        let snap = f
            .engine
            .block_on(f.session.coin_snapshot(&fence, &wallet))
            .unwrap();
        let free = snap.free_outpoints();
        for op in [op_fresh, op_partial, op_yes, op_deep] {
            assert!(!free.contains(&op), "ordinary funding must not sign {op}");
            assert!(
                snap.coins
                    .iter()
                    .any(|c| c.utxo.outpoint == op && !c.auto_selectable(snap.height))
            );
        }
        drop(fence);

        struct AcceptBroadcast;
        impl super::super::TestBroadcaster for AcceptBroadcast {
            fn before_entry(
                &self,
            ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
                Box::pin(async {})
            }
            fn broadcast(
                &self,
                tx: &Transaction,
                _first: bool,
            ) -> std::pin::Pin<
                Box<
                    dyn std::future::Future<
                            Output = Result<dashcore::Txid, platform_wallet::PlatformWalletError>,
                        > + Send,
                >,
            > {
                let txid = tx.txid();
                Box::pin(async move { Ok(txid) })
            }
        }

        let send = |source, amount| {
            let draft = f.session.new_tx_draft(id).unwrap();
            *draft.broadcaster.lock().unwrap() = Some(Arc::new(AcceptBroadcast));
            draft
                .set_recipients(vec![Recipient {
                    address: FOREIGN.into(),
                    amount,
                    subtract_fee_from_amount: false,
                    label: None,
                    message: None,
                }])
                .unwrap();
            draft.set_source(source).unwrap();
            draft.set_fee(RECOMMENDED).unwrap();
            let prepared = f
                .engine
                .block_on(draft.prepare(f.spend_grant(3 * d)))
                .unwrap();
            let tx: Transaction =
                dashcore::consensus::deserialize(&prepared.raw().unwrap()).unwrap();
            f.engine.block_on(draft.broadcast(prepared)).unwrap();
            tx
        };
        let chosen_tx = send(CoinSource::Outpoints(vec![op_partial]), d / 2);
        assert_eq!(chosen_tx.input[0].previous_output, op_partial);
        f.see_in(&chosen_tx, super::mined_at(height + 6));

        // Create Unsigned of the same mixed payment (#487): no change, the
        // remainder is fee, exactly as the signed payment below.
        let unsigned = {
            let draft = f.session.new_tx_draft(id).unwrap();
            draft
                .set_recipients(vec![Recipient {
                    address: FOREIGN.into(),
                    amount: 2 * d - 50_000,
                    subtract_fee_from_amount: false,
                    label: None,
                    message: None,
                }])
                .unwrap();
            draft.set_source(CoinSource::FullyMixedOnly).unwrap();
            draft.set_fee(RECOMMENDED).unwrap();
            let estimate = f.engine.block_on(draft.estimate()).unwrap();
            let psbt = f.engine.block_on(draft.create_unsigned()).unwrap();
            assert_eq!(estimate.fee, 50_000);
            assert_eq!(
                dw_psbt::analyze(&psbt, dashcore::Network::Regtest).fee,
                Some(estimate.fee)
            );
            (estimate, psbt.unsigned_tx)
        };
        let (estimate, unsigned) = unsigned;
        assert_eq!(
            unsigned.output.len(),
            1,
            "an unsigned mixed payment makes no change"
        );
        assert_eq!(unsigned.output[0].value, 2 * d - 50_000);
        assert_eq!(unsigned.output[0].script_pubkey, super::script_of(FOREIGN));
        assert_eq!(unsigned.input.len() as u32, estimate.input_count);

        let mixed_tx = send(CoinSource::FullyMixedOnly, 2 * d - 50_000);
        assert!(
            mixed_tx
                .input
                .iter()
                .any(|i| i.previous_output == op_deep && !i.script_sig.is_empty()),
            "the change-chain coin is signed"
        );
        assert_eq!(mixed_tx.output.len(), 1, "a mixed payment makes no change");
        f.see_in(&mixed_tx, super::mined_at(height + 7));

        let page = f
            .engine
            .block_on(f.session.history_page(
                id,
                crate::HistoryQuery {
                    filter: Default::default(),
                    sort: crate::HistorySort::NewestFirst,
                    cursor: None,
                    limit: 50,
                },
            ))
            .unwrap();
        let kind_of = |txid: Txid| {
            page.records
                .iter()
                .find(|r| r.txid == txid.to_string())
                .unwrap_or_else(|| panic!("missing history record for {txid}"))
                .tx_type
        };
        assert_eq!(kind_of(chosen_tx.txid()), crate::TxType::SendToAddress);
        assert_eq!(kind_of(mixed_tx.txid()), crate::TxType::CoinJoinSend);
    }

    #[test]
    fn wrong_network_bip44_path_is_not_counted_as_denominated() {
        use dashcore::TxOut;
        use dw_coinjoin::denoms::DENOMINATIONS;
        use key_wallet::Utxo;
        use key_wallet::bip32::DerivationPath;
        use key_wallet::managed_account::managed_account_trait::ManagedAccountTrait;
        use key_wallet::managed_account::managed_account_type::ManagedAccountType;

        let f = super::fixture(false);
        let id = f.wallet;
        let d = DENOMINATIONS[2];
        let op = OutPoint::new(Txid::from_byte_array([0xc4; 32]), 0);
        let session = Arc::clone(&f.session);
        f.engine.block_on(async move {
            let wallet = session.wallet(&id).await.unwrap();
            let addr = wallet
                .core()
                .next_receive_address_for_account(0)
                .await
                .unwrap();
            let mut state = wallet.state_mut().await;
            let account = state
                .core_wallet
                .accounts
                .standard_bip44_accounts
                .get_mut(&key_wallet::ChildIndex::ZERO)
                .unwrap();
            if let ManagedAccountType::Standard {
                external_addresses, ..
            } = account.managed_account_type_mut()
            {
                let mut info = external_addresses.address_info(&addr).unwrap().clone();
                info.path = "m/44'/5'/0'/0/0".parse::<DerivationPath>().unwrap();
                external_addresses.insert(info).unwrap();
            }
            let mut utxo = Utxo::new(
                op,
                TxOut {
                    value: d,
                    script_pubkey: addr.script_pubkey(),
                },
                addr,
                1,
                false,
            );
            utxo.is_confirmed = true;
            account.utxos.insert(op, utxo);
        });
        let fence = f.engine.block_on(f.session.coin_fence(id)).unwrap();
        let wallet = f.engine.block_on(f.session.wallet(&id)).unwrap();
        let snap = f
            .engine
            .block_on(f.session.coin_snapshot(&fence, &wallet))
            .unwrap();
        let coin = snap.coins.iter().find(|c| c.utxo.outpoint == op).unwrap();
        assert!(!coin.counted_denomination);
        assert!(coin.auto_selectable(snap.height));
    }
}

// ---- rows 59 and 65: a fork truncation no event announces -------------------

impl Fixture {
    /// The wallet's transaction `seed` spending `inputs`, paying no one.
    fn spend_of(&self, seed: u8, inputs: &[OutPoint]) -> dashcore::Transaction {
        dashcore::Transaction {
            version: 1,
            lock_time: u32::from(seed),
            input: (inputs.iter())
                .map(|o| dashcore::TxIn {
                    previous_output: *o,
                    ..Default::default()
                })
                .collect(),
            output: Vec::new(),
            special_transaction_payload: None,
        }
    }

    /// The wallet sees `tx` in `context`, and the hub hears key-wallet's
    /// event of it.
    fn see_in(
        &self,
        tx: &dashcore::Transaction,
        context: key_wallet::transaction_checking::TransactionContext,
    ) {
        let event = self.seen_event(tx, context);
        self.session.hub.apply_wallet_event(&event);
    }

    /// The wallet sees `tx` in `context`: key-wallet records it. Returns
    /// the event that carries its record, not heard yet.
    fn seen_event(
        &self,
        tx: &dashcore::Transaction,
        context: key_wallet::transaction_checking::TransactionContext,
    ) -> platform_wallet::events::WalletEvent {
        use key_wallet::transaction_checking::WalletTransactionChecker;
        use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;
        let (manager, id, tx) = (
            Arc::clone(&self.session.live().unwrap().manager),
            self.wallet,
            tx.clone(),
        );
        let (record, balance, account_balances) = self.engine.block_on(async move {
            let wm = manager.wallet_manager_arc();
            let mut wm = wm.write().await;
            let (wallet, info) = wm.get_wallet_and_info_mut(&id.0).unwrap();
            let mut wallet = wallet.clone();
            info.core_wallet
                .check_core_transaction(&tx, context, &mut wallet, true, true)
                .await;
            let record = (info.core_wallet.transaction_history().into_iter())
                .find(|r| r.txid == tx.txid())
                .cloned();
            (
                record,
                info.core_wallet.balance(),
                info.core_wallet.account_balances(),
            )
        });
        platform_wallet::events::WalletEvent::TransactionDetected {
            locked_outpoints: Vec::new(),
            wallet_id: self.wallet.0,
            record: Box::new(record.expect("key-wallet records the transaction")),
            balance,
            account_balances,
            addresses_derived: Vec::new(),
        }
    }

    /// key-wallet applies a ChainLock at `height`.
    fn chain_lock_at(&self, height: u32) {
        use platform_wallet::key_wallet_manager::WalletInterface;
        let manager = Arc::clone(&self.session.live().unwrap().manager);
        self.engine.block_on(async move {
            let wm = manager.wallet_manager_arc();
            wm.write().await.apply_chain_lock(dashcore::ChainLock {
                block_height: height,
                block_hash: dashcore::BlockHash::all_zeros(),
                signature: dashcore::bls_sig_utils::BLSSignature::from([0; 96]),
            });
        });
    }

    /// Spawns a wallet open, and waits for its pause `pause`.
    fn load_until(
        &self,
        pause: &Arc<crate::coins::TestPause>,
    ) -> tokio::task::JoinHandle<Result<(), EngineError>> {
        let load = {
            let (s, id) = (Arc::clone(&self.session), self.wallet);
            self.session
                .rt
                .spawn(async move { s.load_wallet(id).await })
        };
        eventually("the open's pause", || {
            pause.reached.load(std::sync::atomic::Ordering::SeqCst)
        });
        load
    }

    /// Key-wallet's checkpoint and processed height, and the hub's
    /// heights, at `height`, with no event: no reconcile is scheduled.
    fn quietly_at(&self, height: u32) {
        self.checkpoint(height);
        self.session.hub.update_wallet_state(self.wallet, |s| {
            s.synced_height = height;
            s.processed_height = height;
            s.scan_target = s.scan_target.max(height);
        });
    }

    /// Under one hold of the manager's lock, so nothing checks for the fork
    /// between: key-wallet sees `before`, a fork truncates it to `fork`,
    /// it sees `after` on the new chain, and its checkpoint advances to
    /// `to`.
    fn fork_and_progress(
        &self,
        before: &[(
            &dashcore::Transaction,
            key_wallet::transaction_checking::TransactionContext,
        )],
        fork: u32,
        after: &[(
            &dashcore::Transaction,
            key_wallet::transaction_checking::TransactionContext,
        )],
        to: u32,
    ) {
        use key_wallet::transaction_checking::WalletTransactionChecker;
        use platform_wallet::key_wallet_manager::WalletInterface;
        let (manager, id) = (
            Arc::clone(&self.session.live().unwrap().manager),
            self.wallet,
        );
        type Seen<'a> = (
            &'a dashcore::Transaction,
            key_wallet::transaction_checking::TransactionContext,
        );
        let owned = |l: &[Seen<'_>]| -> Vec<(
            dashcore::Transaction,
            key_wallet::transaction_checking::TransactionContext,
        )> { l.iter().map(|(t, c)| ((*t).clone(), c.clone())).collect() };
        let (before, after) = (owned(before), owned(after));
        self.engine.block_on(async move {
            let wm = manager.wallet_manager_arc();
            let mut wm = wm.write().await;
            {
                let (wallet, info) = wm.get_wallet_and_info_mut(&id.0).unwrap();
                let mut wallet = wallet.clone();
                for (tx, context) in before {
                    (info.core_wallet)
                        .check_core_transaction(&tx, context, &mut wallet, true, true)
                        .await;
                }
            }
            wm.truncate_above(fork).unwrap();
            let (wallet, info) = wm.get_wallet_and_info_mut(&id.0).unwrap();
            let mut wallet = wallet.clone();
            for (tx, context) in after {
                (info.core_wallet)
                    .check_core_transaction(&tx, context, &mut wallet, true, true)
                    .await;
            }
            crate::events::set_checkpoint(&mut info.core_wallet, to);
        });
    }

    /// The hub's synced height, processed height and replay target.
    fn hub_heights(&self) -> (u32, u32, u32) {
        let s = self.session.hub.wallet_state(&self.wallet).unwrap();
        (s.synced_height, s.processed_height, s.scan_target)
    }

    /// The history's entry of `txid`: its block height, and whether it is
    /// held InstantSend-locked out of a block.
    fn entry_of(&self, txid: Txid) -> Option<(Option<u32>, bool)> {
        (self.session.hub.history.get(&self.wallet, &txid)).map(|e| {
            (
                e.context.block_info().map(|b| b.height()),
                e.instant_locked && e.context.block_info().is_none(),
            )
        })
    }

    /// Stores both of key-wallet's heights at `height`, as the persister
    /// does once a block there and its filter batch are stored.
    fn store_heights(&self, synced: u32, processed: u32) {
        self.store_core(platform_wallet::changeset::CoreChangeSet {
            synced_height: Some(synced),
            last_processed_height: Some(processed),
            ..Default::default()
        });
    }
}

/// A fork truncated the wallet to 900 from 1000 and announced nothing,
/// and the new chain is committed to 905: the replay target follows the
/// chain down, so a payment is admitted, and the hub's heights are the new
/// chain's.
#[test]
fn a_silent_truncation_leaves_no_replay_target_above_the_new_chain() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.advance(1_000);
    f.commit(1_000).unwrap();
    f.truncate_silently(900);
    f.advance(905);
    f.commit(905).unwrap();
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    let payment = f.pay_from_the_draft(&draft);
    let heights = f.hub_heights();
    eprintln!(
        "ROW5965 silent truncation to 900 from 1000, new chain at 905: payment {:?}, hub synced/processed/target {heights:?}",
        payment.as_ref().map(|p| p.summary().inputs[0].outpoint)
    );
    assert!(payment.is_ok(), "{payment:?}");
    assert!(
        heights.0 <= 905 && heights.1 <= 905 && heights.2 <= 905,
        "{heights:?}"
    );
}

/// The history follows a truncation no event announced: a spend mined in
/// a replaced block, which key-wallet dropped, is out of it and holds its coin,
/// which key-wallet put back; an InstantSend-locked transaction mined there
/// reads unconfirmed.
#[test]
fn a_silent_truncation_takes_the_replaced_blocks_spends_out_in_the_history() {
    use key_wallet::transaction_checking::{BlockInfo, TransactionContext};
    let mined = |height| {
        TransactionContext::InBlock(BlockInfo::new(height, dashcore::BlockHash::all_zeros(), 9))
    };
    let f = fixture(false);
    let coin = f.credit(1, COIN);
    let other = f.credit(2, COIN);
    let dropped = f.spend_of(7, &[coin]);
    let locked = f.spend_of(8, &[other]);
    f.see_in(&dropped, mined(950));
    f.see_in(
        &locked,
        TransactionContext::InstantSend(dashcore::InstantLock::default()),
    );
    f.see_in(&locked, mined(960));
    f.advance(1_000);
    f.truncate_silently(900);
    let guard = f.guard();
    let (gone, unconfirmed, reserved, offered) = (
        f.entry_of(dropped.txid()),
        f.entry_of(locked.txid()),
        f.reserved(),
        f.offers(coin),
    );
    eprintln!(
        "ROW5965 silent truncation to 900: guard {guard:?}, spend mined at 950 {gone:?}, IS-locked at 960 {unconfirmed:?}, reserved {reserved:?}, coin offered {offered}"
    );
    assert_eq!(gone, Some((None, false)), "still mined at 950");
    assert_eq!(unconfirmed, Some((None, true)), "still mined at 960");
    assert!(!offered, "the coin is offered");
}

/// A check for a fork waits for one being applied: a replay guard read
/// while a fork, heard or found, has lowered the heights but not yet the
/// history sees the history with the replaced spend out of its block.
#[test]
fn a_guard_during_a_forks_application_sees_its_history() {
    use key_wallet::transaction_checking::{BlockInfo, TransactionContext};
    use std::sync::Barrier;
    let f = fixture(false);
    let coin = f.credit(1, COIN);
    let dropped = f.spend_of(7, &[coin]);
    f.see_in(
        &dropped,
        TransactionContext::InBlock(BlockInfo::new(950, dashcore::BlockHash::all_zeros(), 9)),
    );
    f.advance(1_000);
    // Set before the fork: the first to apply it pauses, the event below or
    // a reconcile the advance scheduled.
    let (reached, release) = (Arc::new(Barrier::new(2)), Arc::new(Barrier::new(2)));
    *f.session.hub.pause_truncation.lock().unwrap() =
        Some((Arc::clone(&reached), Arc::clone(&release)));
    f.truncate_silently(900);
    let (hub, wallet, txid) = (Arc::clone(&f.session.hub), f.wallet, dropped.txid());
    let heard = std::thread::spawn(move || {
        hub.apply_wallet_event(&platform_wallet::events::WalletEvent::ChainTruncated {
            wallet_id: wallet.0,
            height: 900,
            txids: vec![txid],
            unconfirmed_txids: Vec::new(),
            restored_outpoints: Vec::new(),
            balance: key_wallet::wallet::balance::WalletCoreBalance::new(COIN, 0, 0, 0),
            account_balances: Default::default(),
        });
    });
    reached.wait();
    let releaser = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        release.wait();
    });
    let guard = f.guard();
    let gone = f.entry_of(dropped.txid());
    heard.join().unwrap();
    releaser.join().unwrap();
    eprintln!(
        "ROW5965 a guard during a heard fork's application: guard {guard:?}, spend mined at 950 {gone:?}"
    );
    assert_eq!(guard.unwrap(), 900);
    let out = Some((None, false));
    assert_eq!(gone, out, "the guard read the history before the fork's");
}

/// Opus m1: a rescan from 400 to 1000, then a fork to 900 no event
/// announced, then a cancel: the checkpoint goes back no higher than the
/// new chain, and a rescan from the birth height ends at its tip.
#[test]
fn a_cancel_after_a_silent_truncation_leaves_the_checkpoint_on_the_new_chain() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.engine
        .block_on(f.session.set_birth_height(f.wallet, 300))
        .unwrap();
    f.advance(1_000);
    f.commit(1_000).unwrap();
    f.rescan(400).unwrap();
    f.advance(600);
    f.truncate_silently(900);
    f.cancel();
    let (synced, guard) = (f.synced(), f.guard());
    eprintln!(
        "ROW5965 silent fork then cancel: filter checkpoint {synced}, replay guard {guard:?}"
    );
    assert!(synced <= 900, "the cancel left the checkpoint at {synced}");
    assert!(interrupted(&guard), "{guard:?}");
    f.rescan(300).unwrap();
    f.advance(900);
    let (progress, guard) = (f.session.rescan_progress().unwrap(), f.guard());
    eprintln!(
        "ROW5965 silent fork, cancel, rescan from the birth height at the new tip 900: progress {progress:?}, guard {guard:?}"
    );
    assert!(progress.is_none(), "the rescan waits for the old height");
    assert_eq!(guard.unwrap(), 900);
}

/// Opus m2 route 1: a fork no event announced, with no record, then a
/// rescan from the birth height: the record's target is the new chain's,
/// and after a quit mid-rescan the reopened wallet admits spends at the
/// new tip, though the stored checkpoint is still the old chain's.
#[test]
fn a_rescan_after_a_silent_truncation_ends_at_the_new_tip_across_a_restart() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.engine
        .block_on(f.session.set_birth_height(f.wallet, 300))
        .unwrap();
    f.advance(1_000);
    f.commit(1_000).unwrap();
    f.truncate_silently(900);
    f.rescan(300).unwrap();
    let record = f.record();
    eprintln!("ROW5965 silent fork, no record, rescan from the birth height: record {record:?}");
    assert!(record.is_some_and(|r| r.target <= 900), "{record:?}");
    f.advance(600);
    let f = f.reopen();
    f.advance(900);
    let (guard, record) = (f.guard(), f.record());
    eprintln!(
        "ROW5965 silent fork, rescan, quit at 600, reopen: replay guard at the new tip 900 {guard:?}, record {record:?}"
    );
    assert_eq!(guard.unwrap(), 900);
}

/// Sol M1: a fork lands while a wallet opens mid-session, between the
/// resume's read of its record and the rewind: the resumed replay ends at
/// the new chain's height, and so does the record after a restart.
#[test]
fn a_fork_while_a_wallet_opens_lowers_the_replay_it_resumes() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.store_heights(1_000, 1_000);
    f.advance(1_000);
    f.rescan(400).unwrap();
    f.engine
        .block_on(f.session.unload_wallet(f.wallet))
        .unwrap();
    let pause = Arc::new(crate::coins::TestPause::default());
    *f.session.hub.pause_resume.lock().unwrap() = Some(Arc::clone(&pause));
    let load = {
        let (s, id) = (Arc::clone(&f.session), f.wallet);
        f.session.rt.spawn(async move { s.load_wallet(id).await })
    };
    eventually("the resume's pause", || {
        pause.reached.load(std::sync::atomic::Ordering::SeqCst)
    });
    f.truncate(900);
    f.settle();
    pause.release.notify_one();
    f.engine.block_on(load).unwrap().unwrap();
    let (record, target) = (f.record(), f.hub_heights().2);
    eprintln!(
        "ROW5965 fork during a mid-session open's resume: record {record:?}, hub target {target}"
    );
    assert!(record.is_some_and(|r| r.target <= 900), "{record:?}");
    assert!(target <= 900, "the hub waits for {target}");
    f.crash_on_close();
    let f = f.reopen();
    let record = f.record();
    f.advance(900);
    let guard = f.guard();
    eprintln!("ROW5965 the same after a restart: record {record:?}, replay guard at 900 {guard:?}");
    assert!(record.is_some_and(|r| r.target <= 900), "{record:?}");
    assert_eq!(guard.unwrap(), 900);
}

/// A rewind with no fork is no truncation: key-wallet's processed height
/// stays, so the target does too.
#[test]
fn a_rewind_with_no_fork_keeps_its_target() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.advance(1_000);
    f.checkpoint(500);
    let (guard, heights, record) = (f.guard(), f.hub_heights(), f.record());
    eprintln!(
        "ROW5965 rewind to 500, no fork: guard {guard:?}, hub {heights:?}, record {record:?}"
    );
    assert!(replaying(guard));
    assert_eq!(heights.2, 1_000);
    assert!(record.is_some_and(|r| r.target == 1_000), "{record:?}");
}

/// A wallet stored with its processed height below its filter checkpoint
/// (platform-wallet stores them apart; dash-spv lifts the first to the
/// second when its filter sync starts) and a replay record above both
/// opens with that record's target: no truncation is read into it.
#[test]
fn a_wallet_stored_with_its_processed_height_behind_keeps_its_replay_target_at_open() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.store_heights(1_000, 900);
    f.store_record("1:1100:399:0");
    f.crash_on_close();
    let f = f.reopen();
    let guard = f.guard();
    let (record, heights) = (f.record(), f.hub_heights());
    eprintln!(
        "ROW5965 stored processed 900 below synced 1000, record target 1100: guard {guard:?}, record {record:?}, hub {heights:?}"
    );
    assert!(replaying(guard));
    assert!(record.is_some_and(|r| r.target == 1_100), "{record:?}");
    assert_eq!(heights.2, 1_100);
}

/// The library stores a fork on its own, apart from the event the hub hears.
/// Even after the new chain's progress that store does no more than lower the
/// start to the fork: a few blocks are read again, and none is passed over.
#[test]
fn the_store_of_a_fork_only_lowers_the_start_to_it() {
    use platform_wallet::changeset::CoreChangeSet;
    let f = fixture(false);
    f.credit(1, COIN);
    f.advance(1_000);
    f.commit(1_000).unwrap();
    f.rescan(400).unwrap();
    // The first commit after a rewind may have been under way at it.
    for height in [904, 905] {
        f.advance(height);
        f.commit(height).unwrap();
    }
    let (before, heights) = (f.record().unwrap(), f.hub_heights());
    assert_eq!(before.reached, 905);
    f.store_core(CoreChangeSet {
        block_spends_truncated_above: Some(900),
        ..Default::default()
    });
    let lowered = crate::replay_record::ReplayRecord {
        reached: 900,
        ..before
    };
    assert_eq!((f.record(), f.hub_heights()), (Some(lowered), heights));
    assert_eq!(f.relaunch_after_a_crash().1, 900);
}

/// A truncation the hub found is not applied again when its event comes
/// late, after the new chain's progress: nothing is lowered further.
#[test]
fn a_truncation_heard_after_it_was_found_lowers_nothing_further() {
    for rescan in [true, false] {
        let f = fixture(false);
        f.credit(1, COIN);
        f.advance(1_000);
        f.commit(1_000).unwrap();
        if rescan {
            f.rescan(400).unwrap();
        }
        f.truncate_silently(900);
        let _ = f.guard();
        // After the library's own store of the fork, as every batch is.
        f.scan_to(905);
        let before = (f.hub_heights(), f.record());
        f.hear_truncation(900);
        let after = (f.hub_heights(), f.record());
        eprintln!(
            "ROW5965 the event of a found truncation, late (a rescan's record {rescan}): before {before:?}, after {after:?}"
        );
        assert!(before.1.is_some());
        assert_eq!(before, after);
    }
}

/// A later fork's event, after a truncation the hub found, is applied:
/// below the found height, above it once the new chain passed it, and at
/// it once the found truncation's own event was heard.
#[test]
fn a_later_forks_event_after_a_found_truncation_is_applied() {
    for (heard_late, second) in [(false, 850), (false, 950), (true, 900)] {
        let f = fixture(false);
        f.credit(1, COIN);
        f.advance(1_000);
        f.commit(1_000).unwrap();
        f.truncate_silently(900);
        let _ = f.guard();
        if heard_late {
            f.hear_truncation(900);
        }
        f.advance(1_000);
        f.commit(1_000).unwrap();
        f.truncate(second);
        let heights = f.hub_heights();
        eprintln!(
            "ROW5965 a later fork to {second} after a found one to 900 (its event heard {heard_late}): hub heights {heights:?}"
        );
        assert_eq!(heights, (second, second, second));
    }
}

/// A truncation whose event the hub heard is not found again in
/// key-wallet, before or after the new chain's progress.
#[test]
fn a_truncation_found_after_its_event_was_heard_is_not_applied_again() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.advance(1_000);
    f.commit(1_000).unwrap();
    f.rescan(400).unwrap();
    f.truncate(900);
    let heard = (f.hub_heights(), f.record());
    let _ = f.guard();
    let found = (f.hub_heights(), f.record());
    // After the library's own store of the fork, as every batch is.
    f.scan_to(905);
    let progressed = (f.hub_heights(), f.record());
    let _ = f.guard();
    let after = (f.hub_heights(), f.record());
    eprintln!(
        "ROW5965 a heard truncation: heard {heard:?}, after a guard {found:?}, at 905 {progressed:?}, after a guard {after:?}"
    );
    assert_eq!(heard, found);
    assert_eq!(progressed, after);
}

/// platform#5380: the store keeps the old chain's checkpoint. A quit after
/// a fork no event announced, before the new chain passes the old height,
/// reopens to a replay from where the fork was found (900, or up to the
/// new chain's 905 when found after its progress), so the new chain's
/// blocks up to the old height are scanned; the record goes once the
/// checkpoint is back at the old one. The fork is found by a replay guard
/// before the new chain's progress, by a guard after it, or with neither
/// by a reconcile or at the latest by the close.
#[test]
fn a_quit_after_a_silent_truncation_below_the_old_height_replays_from_the_fork() {
    for (guard_before, guard_after) in [(true, false), (false, false), (false, true)] {
        let f = fixture(false);
        f.credit(1, COIN);
        f.store_heights(1_000, 1_000);
        f.advance(1_000);
        f.truncate_silently(900);
        if guard_before {
            let _ = f.guard();
        }
        f.advance(905);
        f.commit(905).unwrap();
        if guard_after {
            let _ = f.guard();
        }
        let record = f.record();
        let f = f.reopen();
        let (synced, reopened) = (f.synced(), f.record());
        f.batch_in_flight();
        f.advance(950);
        f.commit(950).unwrap();
        let f = f.reopen();
        let (again, at_950) = (f.synced(), f.record());
        f.batch_in_flight();
        f.advance(1_000);
        f.commit(1_000).unwrap();
        let before_quit = f.record();
        let f = f.reopen();
        let (past, after) = (f.synced(), f.record());
        eprintln!(
            "ROW5965 #5380 quit after a silent fork to 900 from 1000, new chain at 905, guard before {guard_before} after {guard_after}: record at the quit {record:?}; reopen: checkpoint {synced}, record {reopened:?}; at 950 reopen: checkpoint {again}, record {at_950:?}; at 1000 before the quit {before_quit:?}, reopen: checkpoint {past}, record {after:?}"
        );
        let shape = |r: Option<crate::replay_record::ReplayRecord>| {
            r.map(|r| (r.target, r.reached, r.forked_from))
        };
        let found = reopened.map_or(0, |r| r.reached);
        assert!((900..=905).contains(&found), "found at {found}");
        if guard_before {
            assert_eq!(found, 900);
        }
        if guard_before || guard_after {
            // The library's own store of the fork, which can come later,
            // lowers a start found above it.
            let record = record.unwrap();
            assert!((found..=905).contains(&record.reached));
            assert_eq!((record.target, record.forked_from), (905, 1_000));
        }
        assert_eq!(
            (synced, shape(reopened)),
            (found, Some((905, found, 1_000)))
        );
        assert_eq!((again, shape(at_950)), (found, Some((950, found, 1_000))));
        assert_eq!(shape(before_quit), Some((1_000, found, 1_000)));
        assert_eq!((past, after), (1_000, None));
    }
}

/// Row 58's record of a replay a fork lowered survives a clean quit
/// before the new chain passes the old height: the reopen replays from
/// its start, below the fork.
#[test]
fn a_forks_lowered_record_survives_a_clean_quit_below_the_old_height() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.advance(1_000);
    f.commit(1_000).unwrap();
    f.rescan(400).unwrap();
    f.batch_in_flight();
    f.truncate(900);
    f.advance(905);
    f.commit(905).unwrap();
    let record = f.record();
    let f = f.reopen();
    let (synced, reopened) = (f.synced(), f.record());
    eprintln!(
        "ROW5965 a fork lowered a rescan's record, clean quit at 905: record at the quit {record:?}; reopen: checkpoint {synced}, record {reopened:?}"
    );
    assert_eq!(
        reopened.map(|r| (r.target, r.reached, r.forked_from)),
        Some((905, 399, 1_000))
    );
    assert_eq!(synced, 399);
}

/// A store of the old chain whose note comes before a fork's, applied
/// after the fork's record is written, does not raise its target back to
/// the old height.
#[test]
fn an_old_chains_store_heard_after_a_forks_record_leaves_its_target() {
    use crate::replay_record::ReplayNote;
    let f = fixture(false);
    f.credit(1, COIN);
    f.advance(1_000);
    f.truncate_silently(900);
    f.settle();
    let wallet = f.wallet;
    let replay = Arc::clone(&f.session.live().unwrap().replay);
    replay.note(ReplayNote::Committed {
        wallet,
        height: 1_000,
    });
    replay.note(ReplayNote::Truncated {
        wallet,
        height: 900,
        from: 1_000,
    });
    let record = f.record();
    eprintln!("ROW5965 the old chain's store at 1000 heard after a fork to 900: record {record:?}");
    assert_eq!(
        record.map(|r| (r.target, r.reached, r.forked_from)),
        Some((900, 900, 1_000))
    );
}

/// A fork's record goes once the new chain is stored past the old height:
/// a quit then leaves none, and the reopen replays nothing.
#[test]
fn a_chain_past_the_old_height_at_the_quit_leaves_no_record() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.store_heights(1_000, 1_000);
    f.advance(1_000);
    f.truncate_silently(900);
    let _ = f.guard();
    // The truncation is applied before the new chain's commit is noted.
    f.settle();
    f.advance(1_001);
    f.commit(1_001).unwrap();
    let record = f.record();
    let f = f.reopen();
    let (synced, reopened) = (f.synced(), f.record());
    eprintln!(
        "ROW5965 silent fork to 900, new chain stored at 1001: record at the quit {record:?}; reopen: checkpoint {synced}, record {reopened:?}"
    );
    assert_eq!((record, reopened, synced), (None, None, 1_001));
}

/// #254: the fork's truncation applied only after a commit at 1001 is
/// noted. That commit may be the new chain's or the old chain's, stored
/// late: it counts as the old chain's, so the record stays in session and
/// a clean close, with the chain past it, ends it.
#[test]
fn a_commit_noted_before_the_truncation_is_applied_keeps_the_record_to_the_close() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.store_heights(1_000, 1_000);
    f.advance(1_000);
    f.settle();
    f.truncate_silently(900);
    let pause = hold_truncation(&f);
    f.advance(1_001);
    f.commit(1_001).unwrap();
    pause.release.notify_one();
    let record = f.record();
    let f = f.reopen();
    let (synced, reopened) = (f.synced(), f.record());
    assert_eq!(
        (
            record.map(|r| (r.target, r.reached, r.forked_from)),
            reopened,
            synced
        ),
        (Some((1_001, 900, 1_001)), None, 1_001)
    );
}

/// An old chain's batch at 1001 committed after the fork's truncation is
/// noted, applied once the new chain is at 1002 in memory: nothing of the
/// new chain is stored above 900, so a crash leaves the record.
#[test]
fn a_late_old_chain_commit_keeps_the_record_over_a_crash() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.store_heights(1_000, 1_000);
    f.advance(1_000);
    f.settle();
    f.truncate_silently(900);
    let pause = hold_truncation(&f);
    f.commit(1_001).unwrap();
    f.advance(1_002);
    pause.release.notify_one();
    let record = f.record();
    f.crash_on_close();
    let f = f.reopen();
    let reopened = f.record();
    let fields = |r: Option<crate::replay_record::ReplayRecord>| {
        r.map(|r| (r.target, r.reached, r.forked_from))
    };
    assert_eq!(
        (fields(record), fields(reopened)),
        (Some((1_001, 900, 1_001)), Some((1_001, 900, 1_001)))
    );
}

/// The truncation's record read fails, and an old chain's batch at 1002,
/// above the wallet's 900, commits meanwhile; then the new chain commits
/// 1001. The store keeps 1002, the old chain's, so a crash leaves the
/// record.
#[test]
fn an_old_chain_commit_during_a_failed_read_keeps_the_record_over_a_crash() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.store_heights(1_000, 1_000);
    f.advance(1_000);
    f.settle();
    let records = f.records();
    records
        .fail_reads
        .store(true, std::sync::atomic::Ordering::SeqCst);
    f.truncate_silently(900);
    let _ = f.guard();
    f.settle();
    f.commit(1_002).unwrap();
    f.settle();
    records
        .fail_reads
        .store(false, std::sync::atomic::Ordering::SeqCst);
    f.advance(1_001);
    f.commit(1_001).unwrap();
    let record = f.record();
    f.crash_on_close();
    let f = f.reopen();
    let reopened = f.record();
    let fields = |r: Option<crate::replay_record::ReplayRecord>| {
        r.map(|r| (r.target, r.reached, r.forked_from))
    };
    assert_eq!(
        (fields(record), fields(reopened)),
        (Some((900, 900, 1_002)), Some((900, 900, 1_002)))
    );
}

/// The replay guard hears `f`'s silent truncation and holds its note
/// before it is applied, until the returned pause is released.
fn hold_truncation(f: &Fixture) -> Arc<crate::coins::TestPause> {
    let pause = Arc::new(crate::coins::TestPause::default());
    *f.records().pause_truncated.lock().unwrap() = Some(Arc::clone(&pause));
    let _ = f.guard();
    eventually("the truncation's pause", || {
        pause.reached.load(std::sync::atomic::Ordering::SeqCst)
    });
    pause
}

/// A fork at the highest checkpoint the wallet can have stored, or above
/// it, leaves nothing to replay: no record is written.
#[test]
fn a_fork_at_the_stored_checkpoint_writes_no_record() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.advance(1_000);
    f.commit(1_000).unwrap();
    f.hear_truncation(1_000);
    let record = f.record();
    eprintln!("ROW5965 a fork at the stored checkpoint 1000: record {record:?}");
    assert_eq!(record, None);
}

/// After the reopen of a fork's replay, a send waits for the replay to the
/// new chain's tip only, never for the chain to pass the old height.
#[test]
fn a_send_after_a_forks_reopen_waits_only_for_the_replay_to_the_tip() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.store_heights(1_000, 1_000);
    f.advance(1_000);
    f.truncate_silently(900);
    let _ = f.guard();
    f.advance(905);
    f.commit(905).unwrap();
    let f = f.reopen();
    let replaying = f.guard();
    f.advance(905);
    let at_tip = f.guard();
    eprintln!(
        "ROW5965 reopen of a fork's replay from 900 to 905, old height 1000: guard while replaying {replaying:?}, at the tip {at_tip:?}"
    );
    assert!(matches!(replaying, Err(EngineError::RescanInProgress)));
    assert_eq!(at_tip.unwrap(), 905);
}

/// The new chain's progress past a fork no event announced, before
/// anything checked for it: the fork is found at 905, above the fork at
/// 900. A spend mined at 902 in a replaced block is out of it and holds its
/// coin; a transaction mined again at 903 stays; an
/// InstantSend-locked one mined at 903 reads unconfirmed; records only
/// read from storage, at 600 and 800, stay.
#[test]
fn a_fork_found_past_its_height_takes_the_replaced_blocks_spends_out_below_it() {
    use key_wallet::transaction_checking::{BlockInfo, TransactionContext};
    let mined = |height| {
        TransactionContext::InBlock(BlockInfo::new(height, dashcore::BlockHash::all_zeros(), 9))
    };
    let f = fixture(false);
    let (coin, other, third) = (f.credit(1, COIN), f.credit(2, COIN), f.credit(3, COIN));
    f.quietly_at(1_000);
    let (replaced, locked, remined) = (
        f.spend_of(7, &[coin]),
        f.spend_of(8, &[other]),
        f.spend_of(9, &[third]),
    );
    f.see_in(&replaced, mined(902));
    f.see_in(
        &locked,
        TransactionContext::InstantSend(dashcore::InstantLock::default()),
    );
    f.see_in(&locked, mined(903));
    f.see_in(&remined, mined(902));
    let (stored_600, stored_800) = (
        Txid::from_byte_array([60; 32]),
        Txid::from_byte_array([80; 32]),
    );
    f.funded_at(stored_600, 600);
    f.funded_at(stored_800, 800);
    f.fork_and_progress(&[], 900, &[(&remined, mined(903))], 905);
    let guard = f.guard();
    let entries = [
        replaced.txid(),
        locked.txid(),
        remined.txid(),
        stored_600,
        stored_800,
    ]
    .map(|t| f.entry_of(t));
    let (reserved, offered) = (f.reserved(), f.offers(coin));
    eprintln!(
        "ROW5965 fork to 900 found at 905: guard {guard:?}; replaced at 902, IS-locked at 903, mined again at 903, stored at 600 and 800: {entries:?}; reserved {reserved:?}, coin offered {offered}"
    );
    assert_eq!(guard.unwrap(), 905);
    assert_eq!(entries[0], Some((None, false)), "still mined at 902");
    assert_eq!(entries[1], Some((None, true)), "still mined at 903");
    assert!(entries[2].is_some(), "the transaction mined again is gone");
    assert_eq!(entries[3], Some((Some(600), false)));
    assert_eq!(entries[4], Some((Some(800), false)));
    assert!(!offered, "the coin is offered");
}

/// A transaction seen this session first in a ChainLocked block, which
/// key-wallet finalized at once (it keeps only the txid), stays in the
/// history across a fork found past its height.
#[test]
fn a_fork_found_past_its_height_keeps_a_finalized_transaction() {
    use key_wallet::transaction_checking::{BlockInfo, TransactionContext};
    let info = BlockInfo::new(902, dashcore::BlockHash::all_zeros(), 9);
    let f = fixture(false);
    let coin = f.credit(1, COIN);
    f.quietly_at(1_000);
    let finalized = f.spend_of(7, &[coin]);
    f.funded_at(finalized.txid(), 902);
    f.session.hub.history.with_wallet(f.wallet, |h| {
        h.session_held.insert(finalized.txid());
    });
    f.fork_and_progress(
        &[(&finalized, TransactionContext::InChainLockedBlock(info))],
        900,
        &[],
        905,
    );
    let guard = f.guard();
    let entry = f.entry_of(finalized.txid());
    eprintln!("ROW5965 fork to 900 found at 905: guard {guard:?}, finalized at 902 {entry:?}");
    assert_eq!(guard.unwrap(), 905);
    assert_eq!(entry, Some((Some(902), false)));
}

/// key-wallet's last ChainLock, at 950, refuses a fork below it. A fork
/// above it, to 960, found at 965: a transaction key-wallet still holds
/// in a block at 940 stays, one it held at 962 that the fork replaced is
/// out of a block, and so is one only read from storage at 970, above the found
/// height.
#[test]
fn a_fork_above_a_chain_lock_takes_out_what_it_replaced_and_keeps_what_key_wallet_holds() {
    use dashcore::bls_sig_utils::BLSSignature;
    use key_wallet::transaction_checking::{BlockInfo, TransactionContext};
    use platform_wallet::key_wallet_manager::WalletInterface;
    let mined = |height| {
        TransactionContext::InBlock(BlockInfo::new(height, dashcore::BlockHash::all_zeros(), 9))
    };
    let f = fixture(false);
    let (coin, other) = (f.credit(1, COIN), f.credit(2, COIN));
    f.quietly_at(1_000);
    let (kept, replaced) = (f.spend_of(7, &[coin]), f.spend_of(8, &[other]));
    f.see_in(&kept, mined(940));
    f.see_in(&replaced, mined(962));
    let (manager, id) = (Arc::clone(&f.session.live().unwrap().manager), f.wallet);
    let refused = f.engine.block_on(async move {
        let wm = manager.wallet_manager_arc();
        let mut wm = wm.write().await;
        let info = wm.get_wallet_info_mut(&id.0).unwrap();
        info.core_wallet.metadata.last_applied_chain_lock = Some(dashcore::ChainLock {
            block_height: 950,
            block_hash: dashcore::BlockHash::all_zeros(),
            signature: BLSSignature::from([0; 96]),
        });
        wm.truncate_above(940).is_err()
    });
    let stored = Txid::from_byte_array([97; 32]);
    f.funded_at(stored, 970);
    f.fork_and_progress(&[], 960, &[], 965);
    let guard = f.guard();
    let entries = [kept.txid(), replaced.txid(), stored].map(|t| f.entry_of(t));
    eprintln!(
        "ROW5965 ChainLock 950, fork to 960 found at 965: fork to 940 refused {refused}, guard {guard:?}, held at 940, replaced at 962, stored at 970: {entries:?}"
    );
    assert!(refused);
    assert_eq!(guard.unwrap(), 965);
    let out = Some((None, false));
    assert_eq!(entries, [Some((Some(940), false)), out, out]);
}

/// The transactions key-wallet held are the session's: an unload forgets
/// them, an event key-wallet sent before the unload and heard after it
/// brings back neither them nor the wallet's history, and the wallet
/// loaded again starts anew, whatever the set held before.
#[test]
fn the_transactions_key_wallet_held_are_forgotten_at_unload() {
    use key_wallet::transaction_checking::{BlockInfo, TransactionContext};
    let mined = |height| {
        TransactionContext::InBlock(BlockInfo::new(height, dashcore::BlockHash::all_zeros(), 9))
    };
    let f = fixture(false);
    let (coin, other) = (f.credit(1, COIN), f.credit(2, COIN));
    let (tx, late) = (f.spend_of(7, &[coin]), f.spend_of(8, &[other]));
    f.see_in(&tx, mined(902));
    let stale = f.seen_event(&late, mined(903));
    let held = || {
        (f.session.hub.history).read_wallet(&f.wallet, |h| {
            (
                h.session_held.contains(&tx.txid()),
                h.session_held.contains(&late.txid()),
            )
        })
    };
    let before = held();
    f.engine
        .block_on(f.session.unload_wallet(f.wallet))
        .unwrap();
    let unloaded = held();
    f.session.hub.apply_wallet_event(&stale);
    let (after_stale, entry) = (held(), f.entry_of(late.txid()));
    f.session.hub.history.with_wallet(f.wallet, |h| {
        h.session_held.insert(late.txid());
    });
    f.engine.block_on(f.session.load_wallet(f.wallet)).unwrap();
    let loaded = held();
    eprintln!(
        "ROW5965 transactions key-wallet held: held {before:?}, after an unload {unloaded:?}, after a stale event {after_stale:?} (its entry {entry:?}), loaded again {loaded:?}"
    );
    assert_eq!(before, (true, false));
    assert_eq!(unloaded, (false, false));
    assert_eq!((after_stale, entry), ((false, false), None));
    assert_eq!(loaded, (false, false));
}

/// A found truncation's event heard late above its height lowers nothing
/// and ends the wait for it: a later fork's event at the found height is
/// applied.
#[test]
fn a_found_truncations_event_heard_above_it_ends_the_wait_for_it() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.advance(1_000);
    f.commit(1_000).unwrap();
    f.truncate_silently(900);
    let _ = f.guard();
    f.hear_truncation(950);
    let heard = f.hub_heights();
    f.advance(1_000);
    f.commit(1_000).unwrap();
    f.truncate(900);
    let heights = f.hub_heights();
    eprintln!(
        "ROW5965 found at 900, its event heard at 950: hub {heard:?}; a later fork to 900: hub {heights:?}"
    );
    assert_eq!(heard, (900, 900, 900));
    assert_eq!(heights, (900, 900, 900));
}

/// A wallet opening mid-session with a cancelled replay {1000, 600}: a
/// fork to 900 between the resume's read of the record and its hold
/// leaves the hold's target at 900, so a rescan from the birth height
/// ends there and spends wait only for it.
#[test]
fn a_fork_while_a_wallet_opens_lowers_its_cancelled_replays_hold() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.engine
        .block_on(f.session.set_birth_height(f.wallet, 300))
        .unwrap();
    f.store_heights(1_000, 1_000);
    f.advance(1_000);
    f.commit(1_000).unwrap();
    f.engine
        .block_on(f.session.unload_wallet(f.wallet))
        .unwrap();
    f.store_record("2:1000:600:1:0");
    let pause = Arc::new(crate::coins::TestPause::default());
    *f.session.hub.pause_resume.lock().unwrap() = Some(Arc::clone(&pause));
    let load = {
        let (s, id) = (Arc::clone(&f.session), f.wallet);
        f.session.rt.spawn(async move { s.load_wallet(id).await })
    };
    eventually("the resume's pause", || {
        pause.reached.load(std::sync::atomic::Ordering::SeqCst)
    });
    f.truncate(900);
    f.settle();
    pause.release.notify_one();
    f.engine.block_on(load).unwrap().unwrap();
    let (record, target, held) = (f.record(), f.hub_heights().2, f.guard());
    eprintln!(
        "ROW5965 fork during the open of a cancelled replay: record {record:?}, hub target {target}, guard {held:?}"
    );
    assert!(
        record.is_some_and(|r| r.cancelled && r.target <= 900),
        "{record:?}"
    );
    assert!(target <= 900, "the hub waits for {target}");
    assert!(interrupted(&held), "{held:?}");
    f.rescan(300).unwrap();
    f.advance(900);
    let (progress, guard) = (f.session.rescan_progress().unwrap(), f.guard());
    eprintln!(
        "ROW5965 the same, then a rescan from the birth height at the new tip 900: progress {progress:?}, guard {guard:?}"
    );
    assert!(progress.is_none(), "the rescan waits for the old height");
    assert_eq!(guard.unwrap(), 900);
}

/// A fork's replay record that cannot be stored when the fork is applied
/// stays due: a read once writes work stores it, and the reopen replays
/// from below the old checkpoint to the new chain's tip. With no record
/// before, and with a rescan's record the fork lowers.
#[test]
fn a_forks_record_that_failed_to_store_is_stored_by_the_next_read() {
    for rescan in [false, true] {
        let f = fixture(false);
        f.credit(1, COIN);
        f.store_heights(1_000, 1_000);
        f.advance(1_000);
        f.commit(1_000).unwrap();
        if rescan {
            f.rescan(400).unwrap();
        }
        let records = f.records();
        records
            .fail_writes
            .store(true, std::sync::atomic::Ordering::SeqCst);
        f.truncate_silently(900);
        let _ = f.guard();
        f.settle();
        records
            .fail_writes
            .store(false, std::sync::atomic::Ordering::SeqCst);
        let record = f.record();
        let f = f.reopen();
        let (synced, reopened) = (f.synced(), f.record());
        f.advance(900);
        let guard = f.guard();
        eprintln!(
            "ROW5965 fork to 900 whose record failed to store (a rescan's record {rescan}): record after a read {record:?}; reopen: checkpoint {synced}, record {reopened:?}, guard at 900 {guard:?}"
        );
        let start = if rescan { 399 } else { 900 };
        let shape = |r: Option<crate::replay_record::ReplayRecord>| {
            r.map(|r| (r.target, r.reached, r.forked_from))
        };
        assert_eq!(shape(record), Some((900, start, 1_000)));
        assert_eq!(
            (synced, shape(reopened)),
            (start, Some((900, start, 1_000)))
        );
        assert_eq!(guard.unwrap(), 900);
    }
}

/// The old chain's store at 1010, heard after the fork's record was
/// written with the old checkpoint 1000: the record keeps 1010 as the old
/// chain's. A quit with the new chain at 1005 keeps the record, and the
/// reopen replays from the fork; a quit at 905 reopens to spends that
/// wait only for the new chain's tip.
#[test]
fn an_old_chains_store_heard_after_a_forks_record_raises_its_old_checkpoint() {
    for tip in [1_005, 905] {
        let f = fixture(false);
        f.credit(1, COIN);
        f.store_heights(1_000, 1_000);
        f.advance(1_000);
        f.truncate_silently(900);
        let _ = f.guard();
        f.commit(1_010).unwrap();
        f.settle();
        f.batch_in_flight();
        f.advance(tip);
        f.commit(tip).unwrap();
        let record = f.record();
        let f = f.reopen();
        let (synced, reopened) = (f.synced(), f.record());
        f.advance(tip);
        let guard = f.guard();
        eprintln!(
            "ROW5965 fork to 900, the old chain's store at 1010 heard late, quit at {tip}: record {record:?}; reopen: checkpoint {synced}, record {reopened:?}, guard at {tip} {guard:?}"
        );
        let shape = |r: Option<crate::replay_record::ReplayRecord>| {
            r.map(|r| (r.target, r.reached, r.forked_from))
        };
        assert_eq!(shape(record), Some((tip, 900, 1_010)));
        assert_eq!((synced, shape(reopened)), (900, Some((tip, 900, 1_010))));
        assert_eq!(guard.unwrap(), tip);
    }
}

/// A store of the old chain whose note comes before a fork's, with the
/// wallet's checkpoint past the store's (no cap): the record is the
/// fork's, neither raised by that store nor ended by it.
#[test]
fn an_old_chains_store_heard_before_a_forks_note_leaves_its_record() {
    use crate::replay_record::ReplayNote;
    let f = fixture(false);
    f.credit(1, COIN);
    f.quietly_at(1_000);
    f.truncate_silently(900);
    f.checkpoint(1_005);
    f.settle();
    let (wallet, replay) = (f.wallet, f.records());
    replay.note(ReplayNote::Committed {
        wallet,
        height: 1_000,
    });
    replay.note(ReplayNote::Truncated {
        wallet,
        height: 900,
        from: 1_000,
    });
    let record = f.record();
    eprintln!(
        "ROW5965 the old chain's store at 1000 noted before a fork to 900, checkpoint 1005: record {record:?}"
    );
    assert_eq!(
        record.map(|r| (r.target, r.reached, r.forked_from)),
        Some((900, 900, 1_000))
    );
}

/// The header tip falls below one seen before: the hub checks every wallet
/// for a fork, so one no event announced is applied before the new chain
/// passes it.
#[test]
fn a_falling_header_tip_finds_a_fork_no_event_announced() {
    use dash_spv::EventHandler;
    use dash_spv::{BlockHeadersProgress, SyncProgress, SyncState};
    let progress = |tip| {
        let mut headers = BlockHeadersProgress::default();
        headers.update_target_height(tip);
        headers.update_tip_height(tip);
        headers.set_state(SyncState::Synced);
        let mut p = SyncProgress::default();
        p.update_headers(headers);
        p
    };
    let f = fixture(false);
    f.credit(1, COIN);
    f.quietly_at(1_000);
    f.session.hub.on_progress(&progress(1_000));
    f.truncate_silently(900);
    f.session.hub.on_progress(&progress(900));
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while f.hub_heights().1 != 900 && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    let heights = f.hub_heights();
    eprintln!("ROW5965 header tip 1000 then 900 after a silent fork to 900: hub {heights:?}");
    assert_eq!(heights, (900, 900, 900));
}

/// A cancel that cannot store its hold puts the rescan back no higher than
/// the fork it found.
#[test]
fn a_failed_cancel_after_a_silent_truncation_restores_the_rescan_on_the_new_chain() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.quietly_at(1_000);
    f.rescan(400).unwrap();
    f.truncate_silently(900);
    let records = f.records();
    records
        .fail_writes
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let cancelled = f.engine.block_on(f.session.cancel_rescan());
    records
        .fail_writes
        .store(false, std::sync::atomic::Ordering::SeqCst);
    let resume = (f.session.hub.rescan().as_ref())
        .and_then(|r| r.wallets.get(&f.wallet).map(|w| w.resume_height));
    eprintln!(
        "ROW5965 silent fork to 900, cancel failed: {cancelled:?}, the rescan resumes to {resume:?}"
    );
    assert!(cancelled.is_err());
    assert_eq!(resume, Some(900));
}

fn record_shape(r: Option<crate::replay_record::ReplayRecord>) -> Option<(u32, u32, u32)> {
    r.map(|r| (r.target, r.reached, r.forked_from))
}

fn mined_at(height: u32) -> key_wallet::transaction_checking::TransactionContext {
    key_wallet::transaction_checking::TransactionContext::InBlock(
        key_wallet::transaction_checking::BlockInfo::new(
            height,
            dashcore::BlockHash::all_zeros(),
            9,
        ),
    )
}

/// The new chain's ChainLock at 905, applied after a fork to 900 and
/// before anything checked for it: a spend mined at 902 in a replaced
/// block is out of it, and holds its coin.
#[test]
fn a_new_chains_chain_lock_before_the_check_keeps_no_spend_in_a_replaced_block() {
    let f = fixture(false);
    let coin = f.credit(1, COIN);
    f.quietly_at(1_000);
    let replaced = f.spend_of(7, &[coin]);
    f.see_in(&replaced, mined_at(902));
    f.fork_and_progress(&[], 900, &[], 905);
    f.chain_lock_at(905);
    let guard = f.guard();
    let (entry, reserved, offered) = (f.entry_of(replaced.txid()), f.reserved(), f.offers(coin));
    eprintln!(
        "ROW5965 fork to 900, new chain to 905 with its ChainLock at 905, then found: guard {guard:?}, replaced at 902 {entry:?}, reserved {reserved:?}, coin offered {offered}"
    );
    assert_eq!(guard.unwrap(), 905);
    assert_eq!(entry, Some((None, false)), "still mined at 902");
    assert!(!offered, "the coin is offered");
}

/// The new chain's ChainLock one block above its filters, at 906, and an
/// old chain's transaction at 906, above the found height 905: it is
/// out of its block.
#[test]
fn an_old_chains_transaction_at_a_chain_lock_above_the_found_height_is_taken_out() {
    let f = fixture(false);
    let coin = f.credit(1, COIN);
    f.quietly_at(1_000);
    let old = f.spend_of(7, &[coin]);
    f.see_in(&old, mined_at(906));
    f.fork_and_progress(&[], 900, &[], 905);
    f.chain_lock_at(906);
    let guard = f.guard();
    let entry = f.entry_of(old.txid());
    eprintln!(
        "ROW5965 fork to 900 found at 905, ChainLock at 906: guard {guard:?}, the old chain's at 906 {entry:?}"
    );
    assert_eq!(guard.unwrap(), 905);
    assert_eq!(entry, Some((None, false)));
}

/// A transaction the history has in a ChainLocked block at 902, held this
/// session, stays across a fork found past its height: no fork replaces
/// a ChainLocked block.
#[test]
fn a_fork_found_past_its_height_keeps_a_chain_locked_entry() {
    use key_wallet::transaction_checking::{BlockInfo, TransactionContext};
    let f = fixture(false);
    f.credit(1, COIN);
    f.quietly_at(1_000);
    let locked = Txid::from_byte_array([92; 32]);
    f.funded_in(
        locked,
        TransactionContext::InChainLockedBlock(BlockInfo::new(
            902,
            dashcore::BlockHash::all_zeros(),
            9,
        )),
    );
    f.session.hub.history.with_wallet(f.wallet, |h| {
        h.session_held.insert(locked);
    });
    f.fork_and_progress(&[], 900, &[], 905);
    let guard = f.guard();
    let entry = f.entry_of(locked);
    eprintln!("ROW5965 fork to 900 found at 905: guard {guard:?}, ChainLocked at 902 {entry:?}");
    assert_eq!(guard.unwrap(), 905);
    assert_eq!(entry, Some((Some(902), false)));
}

/// An event key-wallet sent before an unload, for a transaction mined at
/// 800, heard after it: the wallet loaded again at its stored checkpoint
/// 1000 with the transaction's stored record keeps it across a fork to
/// 900 found at 905.
#[test]
fn a_stale_event_from_before_an_unload_leaves_the_reloaded_history() {
    let f = fixture(false);
    let coin = f.credit(1, COIN);
    f.store_heights(1_000, 1_000);
    f.quietly_at(1_000);
    let tx = f.spend_of(7, &[coin]);
    let stale = f.seen_event(&tx, mined_at(800));
    f.engine
        .block_on(f.session.unload_wallet(f.wallet))
        .unwrap();
    f.session.hub.apply_wallet_event(&stale);
    f.engine.block_on(f.session.load_wallet(f.wallet)).unwrap();
    f.funded_at(tx.txid(), 800);
    let held =
        (f.session.hub.history).read_wallet(&f.wallet, |h| h.session_held.contains(&tx.txid()));
    f.fork_and_progress(&[], 900, &[], 905);
    let guard = f.guard();
    let entry = f.entry_of(tx.txid());
    eprintln!(
        "ROW5965 stale event for 800 heard after an unload, reloaded at 1000, fork to 900 found at 905: held {held}, guard {guard:?}, stored at 800 {entry:?}"
    );
    assert!(!held);
    assert_eq!(guard.unwrap(), 905);
    assert_eq!(entry, Some((Some(800), false)));
}

/// A transaction key-wallet holds when the history is read, with no event
/// of it, is this session's: a fork found past its height that replaced
/// it takes it out of its block.
#[test]
fn a_record_key_wallet_holds_at_the_history_load_is_this_sessions() {
    use key_wallet::transaction_checking::WalletTransactionChecker;
    let f = fixture(false);
    let coin = f.credit(1, COIN);
    f.quietly_at(1_000);
    let replaced = f.spend_of(7, &[coin]);
    let (manager, id, tx) = (
        Arc::clone(&f.session.live().unwrap().manager),
        f.wallet,
        replaced.clone(),
    );
    f.engine.block_on(async move {
        let wm = manager.wallet_manager_arc();
        let mut wm = wm.write().await;
        let (wallet, info) = wm.get_wallet_and_info_mut(&id.0).unwrap();
        let mut wallet = wallet.clone();
        (info.core_wallet)
            .check_core_transaction(&tx, mined_at(902), &mut wallet, true, true)
            .await;
    });
    let s = Arc::clone(&f.session);
    f.engine
        .block_on(
            f.session
                .on_runtime(async move { s.load_history_for(vec![id]).await }),
        )
        .unwrap();
    let loaded = f.entry_of(replaced.txid());
    f.fork_and_progress(&[], 900, &[], 905);
    let guard = f.guard();
    let entry = f.entry_of(replaced.txid());
    eprintln!(
        "ROW5965 held by key-wallet at the history load, fork to 900 found at 905: loaded {loaded:?}, guard {guard:?}, replaced at 902 {entry:?}"
    );
    assert_eq!(loaded, Some((Some(902), false)));
    assert_eq!(guard.unwrap(), 905);
    assert_eq!(entry, Some((None, false)));
}

/// A clean quit while the old chain's store at 1010 is committed and its
/// note not applied: the close lifts the fork's record as the note would,
/// so it stays, and the reopen replays from the fork. At 1005 and 905.
#[test]
fn a_close_before_the_old_chains_store_is_applied_keeps_its_checkpoint() {
    for tip in [1_005, 905] {
        let f = fixture(false);
        f.credit(1, COIN);
        f.store_heights(1_000, 1_000);
        f.advance(1_000);
        f.truncate_silently(900);
        let _ = f.guard();
        f.settle();
        let pause = Arc::new(crate::coins::TestPause::default());
        *f.records().pause_commit.lock().unwrap() = Some(Arc::clone(&pause));
        f.commit(1_010).unwrap();
        eventually("the commit's pause", || {
            pause.reached.load(std::sync::atomic::Ordering::SeqCst)
        });
        f.advance(tip);
        f.commit(tip).unwrap();
        let f = f.reopen();
        pause.release.notify_one();
        let (synced, reopened) = (f.synced(), f.record());
        f.advance(tip);
        let guard = f.guard();
        eprintln!(
            "ROW5965 fork to 900, the old chain's store at 1010 not applied at a quit at {tip}: reopen: checkpoint {synced}, record {reopened:?}, guard at {tip} {guard:?}"
        );
        assert_eq!(
            (synced, record_shape(reopened)),
            (900, Some((tip, 900, 1_010)))
        );
        assert_eq!(guard.unwrap(), tip);
    }
}

impl Fixture {
    /// The wallet's replay record as the store holds it.
    fn stored_record(&self) -> Option<String> {
        (self.session.live().unwrap().appdb)
            .setting(&self.wallet.to_string(), "replay")
            .unwrap()
    }

    /// A fork to 900 from 1000, and the old chain's store at 1010 whose
    /// record lift cannot be stored; the wallet's checkpoint is then at
    /// 1005, and the store fails until the caller lets it recover.
    fn lift_failed_at_1010(&self) {
        self.credit(1, COIN);
        self.store_heights(1_000, 1_000);
        self.advance(1_000);
        self.truncate_silently(900);
        let _ = self.guard();
        self.settle();
        (self.records().fail_writes).store(true, std::sync::atomic::Ordering::SeqCst);
        self.commit(1_010).unwrap();
        self.settle();
        self.advance(1_005);
    }
}

/// The old chain's store at 1010 whose record lift cannot be stored: the
/// lift stays due, so a commit of the new chain at 1005 stores it and
/// keeps the record.
#[test]
fn a_forks_lift_that_failed_to_store_is_stored_by_the_next_read() {
    let f = fixture(false);
    f.lift_failed_at_1010();
    (f.records().fail_writes).store(false, std::sync::atomic::Ordering::SeqCst);
    f.commit(1_005).unwrap();
    let record = f.record();
    let stored = f.stored_record();
    eprintln!(
        "ROW5965 fork to 900, the old chain's store at 1010 whose lift failed, new chain committed at 1005: record {record:?}, stored {stored:?}"
    );
    assert_eq!(record_shape(record), Some((900, 900, 1_010)));
    assert_eq!(stored.as_deref(), Some("2:900:900:0:1010"));
}

/// As above, with a quit at 1005 instead of the commit: the close lifts
/// the record from the session's commit at 1010 (the path of a close
/// before the old chain's store is applied), and the reopen replays from
/// the fork.
#[test]
fn a_quit_after_a_forks_lift_failed_to_store_keeps_its_checkpoint() {
    let f = fixture(false);
    f.lift_failed_at_1010();
    (f.records().fail_writes).store(false, std::sync::atomic::Ordering::SeqCst);
    let f = f.reopen();
    let (synced, reopened) = (f.synced(), f.record());
    eprintln!(
        "ROW5965 fork to 900, the old chain's store at 1010 whose lift failed, quit at 1005: reopen: checkpoint {synced}, record {reopened:?}"
    );
    assert_eq!(
        (synced, record_shape(reopened)),
        (900, Some((1_005, 900, 1_010)))
    );
}

/// The lift of the old chain's 1010 fails, and so do its retry and the
/// raise at a close; the store then recovers and the new chain's queued
/// commit at 1005 is applied: the lift stays due through the close, so
/// the record is stored with 1010 and does not end.
#[test]
fn a_forks_lift_that_keeps_failing_through_a_close_stays_due() {
    let f = fixture(false);
    f.lift_failed_at_1010();
    let pause = Arc::new(crate::coins::TestPause::default());
    *f.records().pause_commit.lock().unwrap() = Some(Arc::clone(&pause));
    f.commit(1_005).unwrap();
    eventually("the commit's pause", || {
        pause.reached.load(std::sync::atomic::Ordering::SeqCst)
    });
    let (records, s) = (f.records(), Arc::clone(&f.session));
    f.engine
        .block_on(f.session.on_runtime(async move {
            let live = s.live().unwrap();
            records.close(&live.manager, &s.hub).await;
            Ok(())
        }))
        .unwrap();
    let closed = f.stored_record();
    (f.records().fail_writes).store(false, std::sync::atomic::Ordering::SeqCst);
    pause.release.notify_one();
    f.settle();
    let stored = f.stored_record();
    let record = f.record();
    eprintln!(
        "ROW5965 fork to 900, the old chain's lift at 1010 failing through a close, then the commit at 1005: stored at the close {closed:?}, after the commit {stored:?}, record {record:?}"
    );
    assert_eq!(closed.as_deref(), Some("2:900:900:0:1000"));
    assert_eq!(stored.as_deref(), Some("2:900:900:0:1010"));
    assert_eq!(record_shape(record), Some((900, 900, 1_010)));
}

/// A fork to 900 between a resumed replay's rewind and its publication:
/// the rescan ends at 900, and a new one is not refused.
#[test]
fn a_fork_before_a_resumed_replay_is_published_ends_it_at_the_new_tip() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.store_heights(1_000, 1_000);
    f.advance(1_000);
    f.commit(1_000).unwrap();
    f.engine
        .block_on(f.session.unload_wallet(f.wallet))
        .unwrap();
    f.store_record("2:1000:600:0:0");
    let pause = Arc::new(crate::coins::TestPause::default());
    *f.session.hub.pause_publish.lock().unwrap() = Some(Arc::clone(&pause));
    let load = f.load_until(&pause);
    f.truncate(900);
    f.settle();
    pause.release.notify_one();
    f.engine.block_on(load).unwrap().unwrap();
    let resume = (f.session.hub.rescan().as_ref())
        .and_then(|r| r.wallets.get(&f.wallet).map(|w| w.resume_height));
    f.advance(900);
    let progress = f.session.rescan_progress().unwrap();
    let again = f.rescan(400);
    eprintln!(
        "ROW5965 fork to 900 before a resume's publication: resumes to {resume:?}; at 900 progress {progress:?}, a new rescan {again:?}"
    );
    assert_eq!(resume, Some(900));
    assert!(progress.is_none(), "the rescan waits for the old height");
    assert!(again.is_ok(), "{again:?}");
}

/// #1307: a rescan whose scan is back at its old height before the rescan
/// is published ends then, with no later height.
#[test]
fn a_rescan_back_before_it_is_published_ends_with_no_later_height() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.store_heights(1_000, 1_000);
    f.advance(1_000);
    f.commit(1_000).unwrap();
    let pause = Arc::new(crate::coins::TestPause::default());
    *f.session.hub.pause_publish.lock().unwrap() = Some(Arc::clone(&pause));
    let rescan = {
        let (s, id) = (Arc::clone(&f.session), f.wallet);
        f.session
            .rt
            .spawn(async move { s.start_rescan(vec![id], 400, |_| 400).await })
    };
    eventually("the rescan's pause", || {
        pause.reached.load(std::sync::atomic::Ordering::SeqCst)
    });
    assert!(f.synced() < 1_000, "the rescan rewound");
    f.advance(1_000);
    pause.release.notify_one();
    f.engine.block_on(rescan).unwrap().unwrap();
    assert!(
        f.session.rescan_progress().unwrap().is_none(),
        "the rescan is back"
    );
}

/// A fork to 900 between a rescan's rewind and its publication: the
/// rescan ends at 900, and a new one is not refused.
#[test]
fn a_fork_before_a_rescan_is_published_ends_it_at_the_new_tip() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.store_heights(1_000, 1_000);
    f.advance(1_000);
    f.commit(1_000).unwrap();
    let pause = Arc::new(crate::coins::TestPause::default());
    *f.session.hub.pause_publish.lock().unwrap() = Some(Arc::clone(&pause));
    let rescan = {
        let (s, id) = (Arc::clone(&f.session), f.wallet);
        f.session
            .rt
            .spawn(async move { s.start_rescan(vec![id], 400, |_| 400).await })
    };
    eventually("the rescan's pause", || {
        pause.reached.load(std::sync::atomic::Ordering::SeqCst)
    });
    f.truncate(900);
    f.settle();
    pause.release.notify_one();
    f.engine.block_on(rescan).unwrap().unwrap();
    let resume = (f.session.hub.rescan().as_ref())
        .and_then(|r| r.wallets.get(&f.wallet).map(|w| w.resume_height));
    f.advance(900);
    let progress = f.session.rescan_progress().unwrap();
    let again = f.rescan(400);
    eprintln!(
        "ROW5965 fork to 900 before a rescan's publication: resumes to {resume:?}; at 900 progress {progress:?}, a new rescan {again:?}"
    );
    assert_eq!(resume, Some(900));
    assert!(progress.is_none(), "the rescan waits for the old height");
    assert!(again.is_ok(), "{again:?}");
}

/// A fork to 900 between a resume's read of its record {1000, 600} and a
/// rewind that fails: the hold it publishes waits for 900, so a rescan
/// from the birth height ends there.
#[test]
fn a_fork_before_a_failed_resume_lowers_its_hold() {
    let f = fixture(false);
    f.credit(1, COIN);
    f.engine
        .block_on(f.session.set_birth_height(f.wallet, 300))
        .unwrap();
    f.store_heights(1_000, 1_000);
    f.advance(1_000);
    f.commit(1_000).unwrap();
    f.engine
        .block_on(f.session.unload_wallet(f.wallet))
        .unwrap();
    f.store_record("2:1000:600:0:0");
    let pause = Arc::new(crate::coins::TestPause::default());
    *f.session.hub.pause_resume.lock().unwrap() = Some(Arc::clone(&pause));
    let load = f.load_until(&pause);
    f.truncate(900);
    f.settle();
    f.records()
        .crash_after_write
        .store(true, std::sync::atomic::Ordering::SeqCst);
    pause.release.notify_one();
    let loaded = f.engine.block_on(load).unwrap();
    let (target, held) = (f.hub_heights().2, f.guard());
    eprintln!(
        "ROW5965 fork to 900 before a failed resume of {{1000, 600}}: open {loaded:?}, hub target {target}, guard {held:?}"
    );
    assert!(target <= 900, "the hub waits for {target}");
    assert!(interrupted(&held), "{held:?}");
    f.rescan(300).unwrap();
    f.advance(900);
    let (progress, guard) = (f.session.rescan_progress().unwrap(), f.guard());
    eprintln!(
        "ROW5965 the same, then a rescan from the birth height at the new tip 900: progress {progress:?}, guard {guard:?}"
    );
    assert!(progress.is_none(), "the rescan waits for the old height");
    assert_eq!(guard.unwrap(), 900);
}

impl Fixture {
    /// A grant to remove `wallet`.
    fn wipe_grant(&self, wallet: WalletId) -> String {
        (self.session.vault())
            .authorize(GrantPurpose::Wipe, Some(&wallet.0), Credential::None)
            .unwrap()
            .id
    }

    /// The wallet imported again from its seed.
    fn import_again(&self) -> Result<WalletId, EngineError> {
        self.engine.block_on(
            self.session.import_wallet(
                Zeroizing::new(
                    crate::platform::lease::session_tests::PHRASE
                        .as_bytes()
                        .to_vec(),
                ),
                Zeroizing::new(Vec::new()),
                crate::ImportOptions {
                    birth_height: Some(0),
                    core_compat: false,
                    ..Default::default()
                },
            ),
        )
    }

    /// The xpub of the wallet's first account.
    fn first_xpub(&self) -> String {
        (self.engine)
            .block_on(self.session.account_xpub(self.wallet, 0))
            .unwrap()
            .xpub
    }

    /// A watch-only wallet of the wallet's first account.
    fn import_watch_only(&self, xpub: &str) -> Result<WalletId, EngineError> {
        (self.engine)
            .block_on((self.session).import_watch_only(xpub.to_owned(), Default::default()))
    }

    /// A record of the wallet's spend in the mempool that key-wallet does
    /// not keep: only an event of it puts it in the hub history.
    fn probe(&self) -> key_wallet::managed_account::transaction_record::TransactionRecord {
        use key_wallet::transaction_checking::WalletTransactionChecker;
        use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;
        let coin = self.credit(1, COIN);
        let (manager, id, tx) = (
            Arc::clone(&self.session.live().unwrap().manager),
            self.wallet,
            self.signed(self.spend_of(7, &[coin]), &[]),
        );
        self.engine.block_on(async move {
            let wm = manager.wallet_manager_arc();
            let mut wm = wm.write().await;
            let (wallet, info) = wm.get_wallet_and_info_mut(&id.0).unwrap();
            let (mut wallet, mut core) = (wallet.clone(), info.core_wallet.clone());
            core.check_core_transaction(
                &tx,
                key_wallet::transaction_checking::TransactionContext::Mempool,
                &mut wallet,
                true,
                true,
            )
            .await;
            (core.transaction_history().into_iter())
                .find(|r| r.txid == tx.txid())
                .cloned()
                .expect("key-wallet records the transaction")
        })
    }

    /// The hub hears an event of `record` for `wallet`. Returns whether
    /// the hub history has it.
    fn hears(
        &self,
        wallet: WalletId,
        record: &key_wallet::managed_account::transaction_record::TransactionRecord,
    ) -> bool {
        (self.session.hub).apply_wallet_event(
            &platform_wallet::events::WalletEvent::TransactionDetected {
                locked_outpoints: Vec::new(),
                wallet_id: wallet.0,
                record: Box::new(record.clone()),
                balance: Default::default(),
                account_balances: Default::default(),
                addresses_derived: Vec::new(),
            },
        );
        (self.session.hub.history.get(&wallet, &record.txid)).is_some()
    }
}

/// An event paused right after its wallet's check while the wallet is
/// unloaded, or removed: the unload or removal waits for it, so nothing
/// the event writes outlives the wallet.
#[test]
fn an_event_past_its_check_leaves_nothing_of_a_wallet_unloaded_meanwhile() {
    use key_wallet::transaction_checking::{BlockInfo, TransactionContext};
    use std::sync::Barrier;
    for remove in [false, true] {
        let f = fixture(false);
        let coin = f.credit(1, COIN);
        let tx = f.spend_of(7, &[coin]);
        let event = f.seen_event(
            &tx,
            TransactionContext::InBlock(BlockInfo::new(902, dashcore::BlockHash::all_zeros(), 9)),
        );
        let (reached, release) = (Arc::new(Barrier::new(2)), Arc::new(Barrier::new(2)));
        *f.session.hub.pause_event.lock().unwrap() =
            Some((Arc::clone(&reached), Arc::clone(&release)));
        let hub = Arc::clone(&f.session.hub);
        let heard = std::thread::spawn(move || hub.apply_wallet_event(&event));
        reached.wait();
        let wipe = remove.then(|| f.wipe_grant(f.wallet));
        let during_pause = std::thread::scope(|scope| {
            let gone = scope.spawn(|| match &wipe {
                Some(wipe) => (f.engine).block_on(f.session.remove_wallet(f.wallet, wipe.clone())),
                None => (f.engine).block_on(f.session.unload_wallet(f.wallet)),
            });
            let deadline = std::time::Instant::now() + Duration::from_secs(2);
            while !gone.is_finished() && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
            let during_pause = gone.is_finished();
            release.wait();
            gone.join().unwrap().unwrap();
            during_pause
        });
        heard.join().unwrap();
        let held =
            (f.session.hub.history).read_wallet(&f.wallet, |h| h.session_held.contains(&tx.txid()));
        let (entry, state) = (
            f.entry_of(tx.txid()),
            f.session.hub.wallet_state(&f.wallet).is_some(),
        );
        eprintln!(
            "ROW5965 an event paused past its check, the wallet {} meanwhile: done during the pause {during_pause}; held {held}, entry {entry:?}, wallet state {state}",
            if remove { "removed" } else { "unloaded" }
        );
        assert!(!during_pause, "remove={remove}: done before the event");
        assert_eq!(
            (held, entry, state),
            (false, None, false),
            "remove={remove}"
        );
    }
}

/// A removal whose store deletion fails leaves the wallet stored, and the
/// next load from the store brings it back into the manager: another
/// wallet's open, or a watch-only registration. It is admitted, and its
/// events are heard.
#[test]
fn a_wallet_a_failed_removal_left_stored_is_heard_once_loaded_again() {
    for open in [true, false] {
        let f = fixture(false);
        let (xpub, probe) = (f.first_xpub(), f.probe());
        let other = open.then(|| {
            let other = f.import_watch_only(&xpub).unwrap();
            (f.engine).block_on(f.session.unload_wallet(other)).unwrap();
            other
        });
        (crate::wallets::FAIL_DELETE_IN.lock().unwrap()).push(f.session.data_dir().to_path_buf());
        let removed =
            (f.engine).block_on(f.session.remove_wallet(f.wallet, f.wipe_grant(f.wallet)));
        match other {
            Some(other) => (f.engine).block_on(f.session.load_wallet(other)).unwrap(),
            None => {
                f.import_watch_only(&xpub).unwrap();
            }
        }
        let manager = Arc::clone(&f.session.live().unwrap().manager);
        let back = (f.engine)
            .block_on(manager.get_wallet(&f.wallet.0))
            .is_some();
        let heard = f.hears(f.wallet, &probe);
        eprintln!(
            "ROW5965 a removal whose store deletion failed: {removed:?}; back in the manager after {} {back}; an event of it heard {heard}",
            if open {
                "another wallet's open"
            } else {
                "a watch-only registration"
            }
        );
        assert!(removed.is_err());
        assert!(back, "open={open}");
        assert!(heard, "open={open}");
    }
}

/// A removed wallet imported again, from its seed or as watch-only: its
/// events are heard.
#[test]
fn a_removed_wallet_imported_again_is_heard() {
    for watch_only in [false, true] {
        let f = fixture(false);
        let (xpub, probe) = (f.first_xpub(), f.probe());
        let id = if watch_only {
            f.import_watch_only(&xpub).unwrap()
        } else {
            f.wallet
        };
        (f.engine)
            .block_on(f.session.remove_wallet(id, f.wipe_grant(id)))
            .unwrap();
        let again = if watch_only {
            f.import_watch_only(&xpub)
        } else {
            f.import_again()
        };
        let heard = f.hears(id, &probe);
        eprintln!(
            "ROW5965 a removed wallet imported again (watch-only {watch_only}): {again:?}; an event of it heard {heard}"
        );
        assert_eq!(again.unwrap(), id);
        assert!(heard, "watch_only={watch_only}");
    }
}

/// A removed wallet whose import again fails after it was admitted, from
/// its seed or as watch-only: it stays removed, and its events are not
/// heard.
#[test]
fn a_removed_wallet_whose_import_again_fails_is_not_heard() {
    for watch_only in [false, true] {
        let f = fixture(false);
        let (xpub, probe) = (f.first_xpub(), f.probe());
        let id = if watch_only {
            f.import_watch_only(&xpub).unwrap()
        } else {
            f.wallet
        };
        (f.engine)
            .block_on(f.session.remove_wallet(id, f.wipe_grant(id)))
            .unwrap();
        (crate::keys::FAIL_REGISTRATION_IN.lock().unwrap())
            .push(f.session.data_dir().to_path_buf());
        let again = if watch_only {
            f.import_watch_only(&xpub)
        } else {
            f.import_again()
        };
        let heard = f.hears(id, &probe);
        eprintln!(
            "ROW5965 a removed wallet whose import again failed (watch-only {watch_only}): {again:?}; an event of it heard {heard}"
        );
        assert!(again.is_err());
        assert!(!heard, "watch_only={watch_only}");
    }
}

/// A transaction only a block's event carries (`BlockProcessed::inserted`)
/// is this session's: a fork found past its height that replaced it takes it
/// out of its block.
#[test]
fn a_transaction_only_a_block_event_carried_is_this_sessions() {
    let f = fixture(false);
    let coin = f.credit(1, COIN);
    f.quietly_at(1_000);
    let replaced = f.spend_of(7, &[coin]);
    let platform_wallet::events::WalletEvent::TransactionDetected {
        record,
        balance,
        account_balances,
        ..
    } = f.seen_event(&replaced, mined_at(902))
    else {
        unreachable!()
    };
    (f.session.hub).apply_wallet_event(&platform_wallet::events::WalletEvent::BlockProcessed {
        locked_outpoints: Vec::new(),
        wallet_id: f.wallet.0,
        height: 902,
        chain_lock: None,
        inserted: vec![*record],
        updated: Vec::new(),
        matured: Vec::new(),
        balance,
        account_balances,
        addresses_derived: Vec::new(),
    });
    let seen = f.entry_of(replaced.txid());
    f.fork_and_progress(&[], 900, &[], 905);
    let guard = f.guard();
    let entry = f.entry_of(replaced.txid());
    eprintln!(
        "ROW5965 carried by a block's event only, fork to 900 found at 905: seen {seen:?}, guard {guard:?}, replaced at 902 {entry:?}"
    );
    assert_eq!(seen, Some((Some(902), false)));
    assert_eq!(guard.unwrap(), 905);
    assert_eq!(entry, Some((None, false)));
}

/// A removed wallet whose import again registers it and then fails: the
/// manager holds it, so it stays admitted, and its events are heard.
#[test]
fn a_removed_wallet_whose_import_fails_after_registering_is_heard() {
    let f = fixture(false);
    let probe = f.probe();
    (f.engine)
        .block_on(f.session.remove_wallet(f.wallet, f.wipe_grant(f.wallet)))
        .unwrap();
    (crate::keys::FAIL_AFTER_REGISTRATION_IN.lock().unwrap())
        .push(f.session.data_dir().to_path_buf());
    let again = f.import_again();
    let manager = Arc::clone(&f.session.live().unwrap().manager);
    let registered = (f.engine)
        .block_on(manager.get_wallet(&f.wallet.0))
        .is_some();
    let heard = f.hears(f.wallet, &probe);
    eprintln!(
        "ROW5965 a removed wallet whose import again failed after registering: {again:?}; in the manager {registered}; an event of it heard {heard}"
    );
    assert!(again.is_err());
    assert!(registered);
    assert!(heard);
}

/// Row 71's ProRegTxs the history keeps out of sight (a DashPay contact's
/// records), loaded from key-wallet or only from storage, and a fork to
/// 900 no event announced, found at 905: the one key-wallet held this
/// session and the fork replaced goes, its collateral with it; the one
/// key-wallet still holds, and the one only read from storage, stay.
#[test]
fn a_found_fork_drops_a_hidden_registration_key_wallet_no_longer_holds() {
    use crate::masternodes::provider_fixtures::{coins, null, registration};
    use key_wallet::account::AccountType;
    use key_wallet::managed_account::managed_account_trait::ManagedAccountTrait;
    use key_wallet::managed_account::transaction_record::{
        TransactionDirection, TransactionRecord,
    };
    use key_wallet::transaction_checking::TransactionType;
    use std::collections::HashSet;
    let f = fixture(false);
    f.credit(1, COIN);
    f.quietly_at(1_000);
    let amount = dw_protx::params::collateral_amount(false);
    let [gone, kept, stored] = [1, 2, 3].map(|n| registration(null(0), false, n, coins(&[amount])));
    let contact = AccountType::DashpayExternalAccount {
        index: key_wallet::ChildIndex::ZERO,
        user_identity_id: [0xaa; 32],
        friend_identity_id: [0xbb; 32],
    };
    let record = |t: &dashcore::Transaction, height: u32| {
        TransactionRecord::new(
            t.clone(),
            contact,
            mined_at(height),
            TransactionType::Standard,
            TransactionDirection::Internal,
            Vec::new(),
            Vec::new(),
            0,
        )
    };
    let (manager, id) = (Arc::clone(&f.session.live().unwrap().manager), f.wallet);
    let held = [
        (gone.clone(), record(&gone, 950)),
        (kept.clone(), record(&kept, 800)),
    ];
    f.engine.block_on(async move {
        use key_wallet::bip32::{ExtendedPrivKey, ExtendedPubKey};
        let master = ExtendedPrivKey::new_master(dashcore::Network::Regtest, &[7; 32]).unwrap();
        let mut account = key_wallet::managed_account::ManagedCoreFundsAccount::from_account(
            &key_wallet::Account {
                parent_wallet_id: Some(id.0),
                account_type: contact,
                network: dashcore::Network::Regtest,
                account_xpub: ExtendedPubKey::from_priv(&master),
                is_watch_only: true,
            },
        )
        .unwrap();
        for (t, r) in held {
            account.transactions_mut().insert(t.txid(), r);
        }
        let wm = manager.wallet_manager_arc();
        let mut wm = wm.write().await;
        let (_, info) = wm.get_wallet_and_info_mut(&id.0).unwrap();
        (info.core_wallet.accounts)
            .insert_funds_bearing_account(account)
            .unwrap();
    });
    let s = Arc::clone(&f.session);
    f.engine
        .block_on(
            f.session
                .on_runtime(async move { s.load_history_for(vec![id]).await }),
        )
        .unwrap();
    (f.session.hub.history).with_wallet(f.wallet, |h| h.upsert(&record(&stored, 950), None));
    let collaterals = || -> HashSet<Txid> {
        (f.session
            .hub
            .history
            .registration_collaterals(&f.wallet)
            .into_iter())
        .map(|(o, _)| o.txid)
        .collect()
    };
    let before = collaterals();
    f.fork_and_progress(&[], 900, &[], 905);
    let guard = f.guard();
    let after = collaterals();
    eprintln!(
        "ROW5965 hidden registrations, fork to 900 found at 905: before {before:?}, guard {guard:?}, after {after:?} (gone {}, kept {}, stored {})",
        gone.txid(),
        kept.txid(),
        stored.txid()
    );
    assert_eq!(
        before,
        HashSet::from([gone.txid(), kept.txid(), stored.txid()])
    );
    assert_eq!(guard.unwrap(), 905);
    assert_eq!(after, HashSet::from([kept.txid(), stored.txid()]));
}

/// #377 (a), a co-signed payment: a coin this wallet signed into a PSBT
/// is offered again before the PSBT's transaction is seen, with no fault.
/// Signing reserves nothing, so coin control lists it free and a payment
/// with automatic selection builds and signs a second spend of it.
#[test]
fn pin_377_a_coin_signed_into_a_psbt_is_offered_before_its_transaction_is_seen() {
    let f = fixture(false);
    let prev = f.credit_with_prev(109, COIN);
    let coin = OutPoint::new(prev.txid(), 0);
    let psbt = psbt_spending(&prev, &[(FOREIGN, COIN - 1_000)]);
    let signed = f.sign_psbt(&psbt, f.spend_grant(COIN)).unwrap();
    assert!(
        dw_psbt::finalize(&mut signed.clone()),
        "this wallet's signature completes it"
    );

    let listed = f
        .engine
        .block_on(f.session.utxos(f.wallet, CoinFilter::default()))
        .unwrap();
    let row = listed.iter().find(|c| c.outpoint == coin);
    assert!(
        row.is_some_and(|c| !c.reserved && !c.user_locked),
        "coin control offers the signed coin: {row:?}"
    );
    assert!(f.reserved().is_empty());

    let draft = f.draft(vec![pay(&other_foreign(), 10_000_000)]);
    let prepared = f
        .engine
        .block_on(draft.prepare(f.spend_grant(10_000_000 + FEE_ROOM)))
        .unwrap();
    let inputs: Vec<OutPoint> = prepared
        .summary()
        .inputs
        .iter()
        .map(|i| i.outpoint)
        .collect();
    assert_eq!(inputs, vec![coin], "automatic selection spends it again");
    let tx: Transaction = dashcore::consensus::deserialize(&prepared.raw().unwrap()).unwrap();
    assert_ne!(tx.txid(), signed.unsigned_tx.txid(), "a conflicting spend");

    let picked = f.draft(vec![pay(&other_foreign(), 10_000_000)]);
    f.engine.block_on(draft.abandon(prepared)).unwrap();
    picked
        .set_source(CoinSource::Outpoints(vec![coin]))
        .unwrap();
    let chosen = f
        .engine
        .block_on(picked.prepare(f.spend_grant(10_000_000 + FEE_ROOM)))
        .unwrap();
    assert_eq!(
        chosen.summary().inputs[0].outpoint,
        coin,
        "and so does coin control"
    );
}

fn trezor_fixture() -> Fixture {
    let fixture = fixture_on(DashNetwork::Testnet, false);
    Fixture {
        wallet: fixture.import_watch_only(&fixture.first_xpub()).unwrap(),
        ..fixture
    }
}

#[test]
fn trezor_invalid_messages_leave_the_grant_unused() {
    let fixture = trezor_fixture();
    let address = fixture.own_address();
    let wallet = fixture.wallet;
    let vault = fixture.session.vault();
    let grant = vault
        .authorize(GrantPurpose::SignMessage, Some(&wallet.0), Credential::None)
        .unwrap();
    for message in [vec![], vec![b'a'; 1025], b"hidden\0text".to_vec()] {
        let result = fixture.engine.block_on(fixture.session.trezor_sign_message(
            wallet,
            address.clone(),
            message,
            grant.id.clone(),
            "message".into(),
        ));
        assert!(
            matches!(
                result,
                Err(EngineError::Hardware(crate::HardwareError::Unsupported))
            ),
            "{result:?}"
        );
        vault
            .check_grant(&grant.id, dw_vault::GrantKind::SignMessage, Some(&wallet.0))
            .unwrap();
    }
}

#[test]
fn trezor_preflight_preserves_grants_and_classifies_unsigned_payments() {
    let fixture = trezor_fixture();
    let prev = fixture.credit_with_prev(110, COIN);
    let mut payment = psbt_spending(&prev, &[(FOREIGN, COIN - 1_000)]);
    let id = fixture.wallet;
    let session = &fixture.session;
    let eligibility = |psbt| {
        fixture
            .engine
            .block_on(session.analyze_psbt(Some(id), psbt))
            .unwrap()
            .signability
    };
    assert_eq!(eligibility(payment.clone()), PsbtSignability::Trezor);
    let mut unavailable = prev.clone();
    unavailable.lock_time += 1;
    assert_eq!(
        eligibility(psbt_spending(&unavailable, &[(FOREIGN, COIN - 1_000)])),
        PsbtSignability::WatchOnly
    );
    fixture.see_spent(OutPoint::new(prev.txid(), 0));
    assert_eq!(eligibility(payment.clone()), PsbtSignability::WatchOnly);
    payment = psbt_spending(
        &fixture.credit_with_prev(111, COIN),
        &[(FOREIGN, COIN - 1_000)],
    );
    assert_eq!(eligibility(payment.clone()), PsbtSignability::Trezor);
    let grant = fixture.spend_grant(COIN);
    payment.inputs[0].sighash_type = Some(dw_psbt::PsbtSighashType::from_u32(2));
    assert_eq!(eligibility(payment.clone()), PsbtSignability::WatchOnly);
    let result = fixture.engine.block_on(session.trezor_sign_psbt(
        id,
        payment,
        grant.clone(),
        "payment".into(),
    ));
    assert!(
        matches!(
            result,
            Err(EngineError::Hardware(crate::HardwareError::Unsupported))
        ),
        "{result:?}"
    );
    session
        .vault()
        .check_grant(&grant, dw_vault::GrantKind::Spend, Some(&id.0))
        .unwrap();
}

#[test]
fn trezor_send_draft_with_change_reaches_broadcast_with_the_signed_txid() {
    use platform_wallet::broadcaster::BroadcastError;
    #[derive(Clone, Copy)]
    enum Offline {
        Accepted,
        MaybeSent,
        Rejected,
        Closed,
        Tools,
    }
    impl super::psbt::PsbtBroadcaster for Offline {
        fn broadcast(
            &self,
            tx: &dashcore::Transaction,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Txid, BroadcastError>> + Send>>
        {
            Box::pin(std::future::ready(match self {
                Self::Closed => panic!("broadcast after the paying wallet closed"),
                Self::Accepted | Self::Tools => Ok(tx.txid()),
                Self::MaybeSent => Err(BroadcastError::MaybeSent {
                    reason: "lost receipt".into(),
                }),
                Self::Rejected => Err(BroadcastError::Rejected {
                    reason: "rejected".into(),
                }),
            }))
        }
    }

    for outcome in [
        Offline::Accepted,
        Offline::MaybeSent,
        Offline::Rejected,
        Offline::Closed,
        Offline::Tools,
    ] {
        let mut f = fixture_on(DashNetwork::Testnet, false);
        let software = f.wallet;
        let device = f.import_watch_only(&f.first_xpub()).unwrap();
        f.wallet = device;
        f.remember_previous(f.credit_with_prev(110, COIN));
        let draft = f.draft(vec![Recipient {
            label: Some("Studio".into()),
            message: Some("December rent".into()),
            ..pay(FOREIGN, COIN / 2)
        }]);
        let estimate = f.engine.block_on(draft.estimate()).unwrap();
        let payment = f.engine.block_on(draft.create_unsigned()).unwrap();
        let before = f
            .engine
            .block_on(f.session.analyze_psbt(Some(device), payment.clone()))
            .unwrap();
        assert_eq!(before.signability, PsbtSignability::Trezor);
        assert_eq!(before.fee, Some(estimate.fee));
        assert_eq!(before.total, Some(COIN / 2 + estimate.fee));
        assert_eq!(before.finalized_txid, None);
        f.wallet = software;
        let mut signed = f.sign_psbt(&payment, f.spend_grant(COIN)).unwrap();
        assert!(dw_psbt::finalize(&mut signed));
        f.wallet = device;
        let result = f
            .engine
            .block_on(f.session.sign_device_payment(
                device,
                payment,
                f.spend_grant(before.total.unwrap()),
                "send".into(),
                move |_, original, _, change, _| {
                    assert!(change.is_some());
                    assert_eq!(original.unsigned_tx, signed.unsigned_tx);
                    Ok(signed)
                },
            ))
            .unwrap();
        let after = f
            .engine
            .block_on(f.session.analyze_psbt(Some(device), result.clone()))
            .unwrap();
        assert_eq!(after.unsigned_txid, before.unsigned_txid);
        assert_eq!(after.total, before.total);
        assert_eq!(after.unsigned_inputs, 0);
        let sent = after.finalized_txid.unwrap();
        assert_ne!(sent, before.unsigned_txid);
        *f.session.psbt_broadcaster.lock().unwrap() = Some(Arc::new(outcome));
        let mut other = result.clone();
        other.unsigned_tx.output[0].value -= 1;
        assert!(matches!(
            f.engine.block_on(draft.broadcast_psbt(other)),
            Err(EngineError::Send(SendFailure::Cancelled))
        ));
        draft.set_recipients(vec![pay(FOREIGN, COIN / 2)]).unwrap();
        if matches!(outcome, Offline::Closed) {
            let pause = Arc::new(crate::coins::TestPause::default());
            *f.session.coin_fences.pause_broadcast.lock().unwrap() = Some(Arc::clone(&pause));
            let task = f
                .session
                .rt
                .spawn(async move { draft.broadcast_psbt(result).await });
            assert!(pause.wait_reached(Duration::from_secs(30)));
            f.engine.block_on(f.session.unload_wallet(device)).unwrap();
            pause.release.notify_one();
            assert!(matches!(
                f.engine.block_on(task).unwrap(),
                Err(EngineError::Send(SendFailure::Cancelled))
            ));
            assert!(
                crate::tx_actions::load_sent(&f.session.live().unwrap().appdb, software)
                    .0
                    .is_empty()
            );
            continue;
        }
        let receipt = match outcome {
            Offline::Accepted => {
                let pause = Arc::new(crate::coins::TestPause::default());
                *f.session.hub.pause_metadata.lock().unwrap() = Some(Arc::clone(&pause));
                let task = f
                    .session
                    .rt
                    .spawn(async move { draft.broadcast_psbt(result).await });
                assert!(pause.wait_reached(Duration::from_secs(30)));
                let session = Arc::clone(&f.session);
                let close = f
                    .session
                    .rt
                    .spawn(async move { session.unload_wallet(device).await });
                eventually("unload reaches the lifecycle lock", || {
                    close.is_finished() || f.session.wallet_lifecycle.waiting() > 0
                });
                let closed_early = close.is_finished();
                pause.release.notify_one();
                assert!(!closed_early, "unload must wait for payment settlement");
                let receipt = f.engine.block_on(task).unwrap();
                f.engine.block_on(close).unwrap().unwrap();
                f.engine.block_on(f.session.load_wallet(device)).unwrap();
                let db = &f.session.live().unwrap().appdb;
                assert!(
                    crate::tx_actions::load_sent(db, device)
                        .0
                        .contains_key(&sent)
                );
                receipt
            }
            Offline::Tools => f.engine.block_on(f.session.broadcast_psbt(result)),
            _ => f.engine.block_on(draft.broadcast_psbt(result)),
        };
        match outcome {
            Offline::Closed => unreachable!(),
            Offline::Accepted | Offline::Tools => assert_eq!(receipt.unwrap(), sent),
            Offline::MaybeSent => assert!(matches!(
                receipt,
                Err(EngineError::Psbt(PsbtFailure::BroadcastUnknown { .. }))
            )),
            Offline::Rejected => assert!(matches!(
                receipt,
                Err(EngineError::Psbt(PsbtFailure::BroadcastRejected { .. }))
            )),
        }
        let saved = matches!(outcome, Offline::Accepted | Offline::MaybeSent);
        let message = |wallet, id: Txid| {
            f.engine
                .block_on(f.session.tx_message(wallet, id.to_string()))
                .unwrap()
        };
        assert_eq!(
            message(device, sent).as_deref(),
            saved.then_some("December rent")
        );
        assert_eq!(message(device, before.unsigned_txid), None);
        assert_eq!(message(software, sent), None);
        let book = f
            .engine
            .block_on(f.session.address_book(device, None, None))
            .unwrap();
        assert_eq!(
            book.iter()
                .find(|e| e.address == FOREIGN)
                .map(|e| e.label.as_str()),
            saved.then_some("Studio")
        );
    }
}

/// A payment signed on the device that was not sent, whatever stopped it, leaves
/// its coin to the next one from Send. One that may have been sent keeps it.
#[test]
fn trezor_a_stopped_payment_leaves_its_coin_to_the_next_one() {
    use platform_wallet::broadcaster::BroadcastError;
    /// Every peer's answer: none for a payment that went.
    struct Answers(Option<fn(String) -> BroadcastError>);
    impl super::psbt::PsbtBroadcaster for Answers {
        fn broadcast(
            &self,
            tx: &dashcore::Transaction,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Txid, BroadcastError>> + Send>>
        {
            let answer = match self.0 {
                Some(fails) => Err(fails("refused".into())),
                None => Ok(tx.txid()),
            };
            Box::pin(std::future::ready(answer))
        }
    }
    let mut f = fixture_on(DashNetwork::Testnet, false);
    let software = f.wallet;
    let device = f.import_watch_only(&f.first_xpub()).unwrap();
    f.wallet = device;
    f.remember_previous(f.credit_with_prev(110, COIN));
    let abandoned = |duffs: u64| {
        let to: Address<_> = FOREIGN.parse().unwrap();
        let (s, to) = (Arc::clone(&f.session), to.assume_checked());
        f.engine.block_on(async move {
            crate::platform::abandoned_payment::left(&s, device, "", &to, duffs).await
        })
    };
    let signed = |accepted: &[Txid]| {
        let draft = f.draft(vec![pay(FOREIGN, COIN / 2)]);
        let accepted = accepted.iter().map(ToString::to_string).collect();
        draft.set_payee(None, accepted).unwrap();
        let payment = f.engine.block_on(draft.create_unsigned())?;
        let total = f.engine.block_on(draft.estimate())?.fee + COIN / 2;
        let session = Arc::clone(&f.session);
        let grant = |wallet: WalletId| {
            let purpose = GrantPurpose::Spend { max_duffs: total };
            let grant = session
                .vault()
                .authorize(purpose, Some(&wallet.0), Credential::None);
            grant.unwrap().id
        };
        let key = f
            .session
            .sign_psbt(software, payment.clone(), grant(software));
        let mut signed = f.engine.block_on(key)?;
        assert!(dw_psbt::finalize(&mut signed));
        let on_device = f.session.sign_device_payment(
            device,
            payment,
            grant(device),
            "send".into(),
            move |_, _, _, _, _| Ok(signed),
        );
        f.engine.block_on(on_device).map(|signed| (draft, signed))
    };
    let held = |signed: &dw_psbt::PartiallySignedTransaction| {
        let payment = SpendOwner::Device(dw_psbt::unsigned_txid(signed));
        f.session.spends.held_by(&device, payment).len()
    };
    let stops = |draft: &TxDraft, signed, code: &str| {
        let refused = f.engine.block_on(draft.broadcast_psbt(signed));
        assert!(
            matches!(&refused, Err(EngineError::Contact(e)) if e.code() == code),
            "{refused:?}"
        );
    };

    let first = abandoned(7_000);
    let (draft, payment) = signed(&[first]).unwrap();
    assert_eq!(held(&payment), 1);
    let second = abandoned(8_000);
    stops(&draft, payment.clone(), "shielded.earlier_open");
    assert_eq!(held(&payment), 0);

    let (draft, payment) = signed(&[first, second]).unwrap();
    let to: Address<_> = FOREIGN.parse().unwrap();
    let to = crate::platform::abandoned_payment::To {
        addresses: vec![to.assume_checked()],
        ..Default::default()
    };
    let sending = crate::platform::Sends::to(&f.session, device, to);
    stops(&draft, payment.clone(), "shielded.earlier_unchecked");
    drop(sending);
    assert_eq!(held(&payment), 0);

    // Without peers, and refused.
    let (draft, payment) = signed(&[first, second]).unwrap();
    let offline = f.engine.block_on(draft.broadcast_psbt(payment.clone()));
    assert_eq!(psbt_failure(offline), PsbtFailure::NoPeers);
    assert_eq!(held(&payment), 0);
    let again = f.engine.block_on(draft.broadcast_psbt(payment));
    assert_eq!(send_failure(again), SendFailure::Cancelled);
    let rejected = |reason| BroadcastError::Rejected { reason };
    *f.session.psbt_broadcaster.lock().unwrap() = Some(Arc::new(Answers(Some(rejected))));
    let (draft, payment) = signed(&[first, second]).unwrap();
    let refused = psbt_failure(f.engine.block_on(draft.broadcast_psbt(payment.clone())));
    assert!(
        matches!(refused, PsbtFailure::BroadcastRejected { .. }),
        "{refused:?}"
    );
    assert_eq!(held(&payment), 0);
    f.session.psbt_broadcaster.lock().unwrap().take();

    // Whom it is to can't be stored: it is signed anew after another review.
    let (draft, payment) = signed(&[first, second]).unwrap();
    {
        let mut held = draft.psbt_payment.lock().unwrap();
        let asks = held.as_mut().unwrap().asks.as_mut().unwrap();
        asks.to.identity = Some("someone".into());
    }
    let path = f.session.data_dir().join(dw_appdb::APP_DB_FILE);
    let fault = crate::platform::abandoned_payment::RECIPIENT_FAULT;
    for _ in 0..2 {
        dw_appdb::fault::arm(&path, fault, dw_appdb::fault::Stage::Before);
    }
    let unstored = f.engine.block_on(draft.broadcast_psbt(payment.clone()));
    assert!(
        matches!(unstored, Err(EngineError::Storage(_))),
        "{unstored:?}"
    );
    assert_eq!(held(&payment), 0);

    // An earlier try of it may have reached the network.
    let (draft, payment) = signed(&[first, second]).unwrap();
    let third = abandoned(9_000);
    let mark = |payment: &dw_psbt::PartiallySignedTransaction, sent: bool| {
        let tx = dw_psbt::extract(payment).unwrap();
        let key = format!("sent:{}", tx.txid());
        let coin = sent.then(|| tx.input[0].previous_output.to_string());
        let scope = device.to_string();
        let set =
            (f.session).appdb_op(move |db| db.set_setting_durable(&scope, &key, coin.as_deref()));
        f.engine.block_on(set).unwrap();
    };
    mark(&payment, true);
    stops(&draft, payment.clone(), "shielded.earlier_open");
    assert_eq!(held(&payment), 1);
    mark(&payment, false);
    f.session.spends.forget_wallet(&device);

    // That it is sent can't be stored: its coin goes back, unless an earlier
    // try was, or what this one stored can't be taken back.
    *f.session.psbt_broadcaster.lock().unwrap() = Some(Arc::new(Answers(None)));
    let db = rusqlite::Connection::open(&path).unwrap();
    let refuse = |change: &str, row: &str, of: WalletId| {
        let when = format!("{row}.scope = '{of}' AND {row}.key LIKE 'sent%'");
        db.execute_batch(&format!(
            "CREATE TRIGGER refuse_{change} BEFORE {change} ON settings_kv WHEN {when} \
             BEGIN SELECT RAISE(ABORT, 'refused'); END;"
        ))
        .unwrap();
    };
    // The wallet that signed it owns the coin too, and is marked with it.
    let (marked, refused) = (device.min(software), device.max(software));
    let unstored = |sent_before: bool, stays: bool| {
        let (draft, payment) = signed(&[first, second, third]).unwrap();
        if sent_before {
            mark(&payment, true);
        }
        refuse("INSERT", "NEW", refused);
        if stays {
            refuse("DELETE", "OLD", marked);
        }
        let sent = f.engine.block_on(draft.broadcast_psbt(payment.clone()));
        assert!(matches!(sent, Err(EngineError::Storage(_))), "{sent:?}");
        db.execute_batch(
            "DROP TRIGGER refuse_INSERT; DROP TRIGGER IF EXISTS refuse_DELETE; \
             DELETE FROM settings_kv WHERE key LIKE 'sent%';",
        )
        .unwrap();
        let kept = held(&payment);
        f.session.spends.forget_wallet(&device);
        kept
    };
    assert_eq!(unstored(false, false), 0);
    assert_eq!(unstored(true, false), 1);
    assert_eq!(unstored(false, true), 1);

    // What its coins are can't be read, before it is stored as sent.
    let unread = |passes: Option<usize>, sent_before: bool| {
        let (draft, payment) = signed(&[first, second, third]).unwrap();
        if sent_before {
            mark(&payment, true);
        }
        if let Some(passes) = passes {
            let (of, before) = ("settings.read_senttx:", dw_appdb::fault::Stage::Before);
            dw_appdb::fault::arm_after(&path, of, before, passes);
        } else {
            let (scope, key) = (dw_appdb::GLOBAL_SCOPE, crate::coins::DUST_PROTECTION_KEY);
            db.execute(
                "INSERT INTO settings_kv (scope, key, value) VALUES (?1, ?2, 'damaged')",
                [scope, key],
            )
            .unwrap();
        }
        let sent = f.engine.block_on(draft.broadcast_psbt(payment.clone()));
        use crate::platform::ContactError;
        let by_the_payment = match &sent {
            Err(EngineError::Storage(_)) => true,
            // What looks for an earlier payment: the page says the same of it.
            Err(EngineError::Contact(ContactError::Platform(e))) if e.code() == "storage" => false,
            _ => panic!("{passes:?}: {sent:?}"),
        };
        let damaged = "DELETE FROM settings_kv WHERE value = 'damaged' OR key LIKE 'sent%'";
        db.execute_batch(damaged).unwrap();
        let kept = held(&payment);
        f.session.spends.forget_wallet(&device);
        (by_the_payment, kept)
    };
    assert_eq!(unread(None, false), (true, 0));
    assert_eq!(unread(None, true), (true, 1));
    // The sent payments are read for the look first, and then for the payment itself.
    let (mut passes, mut by_the_payment) = (0, false);
    while !by_the_payment {
        let kept;
        (by_the_payment, kept) = unread(Some(passes), false);
        assert_eq!(kept, 0, "after {passes}");
        assert_eq!(
            unread(Some(passes), true),
            (by_the_payment, 1),
            "after {passes}"
        );
        passes += 1;
    }
    assert!(passes > 1, "the look reads them too");

    let (draft, payment) = signed(&[first, second, third]).unwrap();
    f.engine.block_on(draft.broadcast_psbt(payment)).unwrap();

    // Peers have it and no answer came: the coin stays, and no other payment
    // gets it.
    f.remember_previous(f.credit_with_prev(111, COIN));
    let no_answer = |reason| BroadcastError::MaybeSent { reason };
    *f.session.psbt_broadcaster.lock().unwrap() = Some(Arc::new(Answers(Some(no_answer))));
    let (draft, payment) = signed(&[first, second, third]).unwrap();
    let unknown = psbt_failure(f.engine.block_on(draft.broadcast_psbt(payment.clone())));
    assert!(
        matches!(unknown, PsbtFailure::BroadcastUnknown { .. }),
        "{unknown:?}"
    );
    assert_eq!(held(&payment), 1);
    let again = f.engine.block_on(draft.broadcast_psbt(payment));
    assert_eq!(send_failure(again), SendFailure::Cancelled);
    let next = signed(&[first, second, third]).map(|_| ());
    assert!(matches!(next, Err(EngineError::Send(_))), "{next:?}");
}

fn signed_trezor_payment(
    fee: u64,
) -> (
    Fixture,
    dw_psbt::PartiallySignedTransaction,
    dw_psbt::PartiallySignedTransaction,
) {
    let mut fixture = fixture_on(DashNetwork::Testnet, false);
    let software = fixture.wallet;
    let device = fixture.import_watch_only(&fixture.first_xpub()).unwrap();
    fixture.wallet = device;
    let prev = fixture.credit_with_prev(110, COIN);
    let payment = psbt_spending(&prev, &[(FOREIGN, COIN - fee)]);
    fixture.wallet = software;
    let mut signed = fixture
        .sign_psbt(&payment, fixture.spend_grant(COIN))
        .unwrap();
    assert!(dw_psbt::finalize(&mut signed));
    signed.inputs[0].final_script_sig = Some(dashcore::ScriptBuf::from(vec![1; 100]));
    fixture.wallet = device;
    (fixture, payment, signed)
}

/// The device gets the paths of its own account, whatever path that is,
/// not those of the wallet's slot that watches it.
#[test]
fn trezor_payment_of_a_custom_path_names_the_devices_paths() {
    let mut f = fixture_on(DashNetwork::Testnet, false);
    let software = f.wallet;
    let device = f.import_watch_only(&f.first_xpub()).unwrap();
    f.wallet = device;
    let path = "m/9'/7/0'";
    f.engine
        .block_on(f.session.appdb_op(move |db| {
            db.set_setting(
                &device.to_string(),
                crate::multiwallet::TREZOR_PATH_SETTING,
                Some(path),
            )
        }))
        .unwrap();
    // Verify and Sign message go by the same path.
    let own = f.own_address();
    let account = f.engine.block_on(f.session.device_account(device)).unwrap();
    let (address, at) = f
        .engine
        .block_on(f.session.hardware_address(device, &account, own.clone()))
        .unwrap();
    assert_eq!(address.to_string(), own);
    assert_eq!(at, format!("{path}/0/0").parse().unwrap());
    f.remember_previous(f.credit_with_prev(110, COIN));
    let draft = f.draft(vec![pay(FOREIGN, COIN / 2)]);
    let payment = f.engine.block_on(draft.create_unsigned()).unwrap();
    let before = f
        .engine
        .block_on(f.session.analyze_psbt(Some(device), payment.clone()))
        .unwrap();
    assert_eq!(before.signability, PsbtSignability::Trezor);
    f.wallet = software;
    let mut signed = f.sign_psbt(&payment, f.spend_grant(COIN)).unwrap();
    assert!(dw_psbt::finalize(&mut signed));
    f.wallet = device;
    f.engine
        .block_on(f.session.sign_device_payment(
            device,
            payment,
            f.spend_grant(before.total.unwrap()),
            "send".into(),
            move |account, _, paths, change, _| {
                assert_eq!(account.path().to_string(), path);
                let at = |address: &str| format!("{path}/{address}").parse().unwrap();
                assert_eq!(paths.values().collect::<Vec<_>>(), [&at("0/0")]);
                assert_eq!(change.unwrap().1, at("1/0"));
                Ok(signed)
            },
        ))
        .unwrap();
}

#[test]
fn trezor_cancel_during_preflight_leaves_the_spend_grant_unused() {
    let f = trezor_fixture();
    let id = f.wallet;
    let payment = psbt_spending(&f.credit_with_prev(110, COIN), &[(FOREIGN, COIN - 1_000)]);
    let grant = f.spend_grant(COIN);
    let fence = f.engine.block_on(f.session.coin_fence(id)).unwrap();
    let session = Arc::clone(&f.session);
    let token = grant.clone();
    let task = f.session.rt.spawn(async move {
        session
            .sign_device_payment(id, payment, token, "payment".into(), |_, _, _, _, _| {
                panic!("cancelled before signing")
            })
            .await
    });
    eventually("preflight waits for the coin fence", || {
        f.session.coin_fences.waiting(id) == 1
    });
    assert!(f.session.trezor_cancel("payment"));
    drop(fence);
    assert!(matches!(
        f.engine.block_on(task).unwrap(),
        Err(EngineError::Hardware(crate::HardwareError::Cancelled))
    ));
    f.session
        .vault()
        .check_grant(&grant, dw_vault::GrantKind::Spend, Some(&id.0))
        .unwrap();
}

#[test]
fn trezor_cancel_during_the_final_coin_check_discards_the_signature() {
    let (f, payment, signed) = signed_trezor_payment(1_000);
    let id = f.wallet;
    let claim = SpendOwner::Device(dw_psbt::unsigned_txid(&payment));
    let grant = f.spend_grant(COIN);
    let session = Arc::clone(&f.session);
    let (send, receive) = std::sync::mpsc::channel();
    let task = f.session.rt.spawn(async move {
        let signer = Arc::clone(&session);
        session
            .sign_device_payment(
                id,
                payment,
                grant,
                "payment".into(),
                move |_, _, _, _, _| {
                    send.send(signer.coin_fences.try_acquire(id).unwrap())
                        .unwrap();
                    Ok(signed)
                },
            )
            .await
    });
    let fence = receive.recv_timeout(Duration::from_secs(10)).unwrap();
    eventually("final check waits for the coin fence", || {
        f.session.coin_fences.waiting(id) == 1
    });
    let cancelled = f.session.trezor_cancel("payment");
    drop(fence);
    let result = f.engine.block_on(task).unwrap();
    assert!(cancelled);
    assert!(matches!(
        result,
        Err(EngineError::Hardware(crate::HardwareError::Cancelled))
    ));
    assert!(f.session.spends.held_by(&id, claim).is_empty());
}

#[test]
fn trezor_signing_discards_a_payment_completed_after_cancellation() {
    let (fixture, payment, signed) = signed_trezor_payment(1_000);
    let session = Arc::clone(&fixture.session);
    let result = fixture.engine.block_on(fixture.session.sign_device_payment(
        fixture.wallet,
        payment,
        fixture.spend_grant(COIN),
        "payment".into(),
        move |_, original, _, _, _| {
            assert_eq!(original.unsigned_tx, signed.unsigned_tx);
            assert!(session.trezor_cancel("payment"));
            Ok(signed)
        },
    ));
    assert!(matches!(
        result,
        Err(EngineError::Hardware(crate::HardwareError::Cancelled))
    ));
}

/// The highest fee the check before signing takes for one input and one
/// output (a 189-byte transaction at the shortest signature it counts,
/// #2225), discarded after signing when the device's scriptSig is shorter
/// still.
#[test]
fn trezor_signing_discards_an_over_limit_signed_payment() {
    let (fixture, payment, signed) = signed_trezor_payment(1_890_000);
    let result = fixture.engine.block_on(fixture.session.sign_device_payment(
        fixture.wallet,
        payment,
        fixture.spend_grant(COIN),
        "payment".into(),
        move |_, original, _, _, _| {
            assert_eq!(original.unsigned_tx, signed.unsigned_tx);
            Ok(signed)
        },
    ));
    assert!(matches!(
        psbt_failure(result),
        PsbtFailure::FeeRateTooHigh { .. }
    ));
}

/// #2225 (4): a payment signed on the device holds its coin, as a software
/// send's signature does. Another payment over the same coin is refused
/// before the device is asked; the same payment may be signed again and
/// broadcast, and the coin is listed held meanwhile.
#[test]
fn trezor_signature_holds_its_coin_from_another_payment() {
    let mut fixture = fixture_on(DashNetwork::Testnet, false);
    let software = fixture.wallet;
    let device = fixture.import_watch_only(&fixture.first_xpub()).unwrap();
    fixture.wallet = device;
    let prev = fixture.credit_with_prev(110, COIN);
    let coin = OutPoint::new(prev.txid(), 0);
    let first = psbt_spending(&prev, &[(FOREIGN, COIN - 1_000)]);
    let second = psbt_spending(&prev, &[(&other_foreign(), COIN - 1_000)]);
    fixture.wallet = software;
    let mut signed = fixture
        .sign_psbt(&first, fixture.spend_grant(COIN))
        .unwrap();
    assert!(dw_psbt::finalize(&mut signed));
    fixture.wallet = device;
    let sign_on_device = |psbt, returned: Option<dw_psbt::PartiallySignedTransaction>| {
        fixture.engine.block_on(fixture.session.sign_device_payment(
            device,
            psbt,
            fixture.spend_grant(COIN),
            "payment".into(),
            move |_, _, _, _, _| Ok(returned.expect("the device is not asked")),
        ))
    };
    sign_on_device(first.clone(), Some(signed.clone())).unwrap();
    match psbt_failure(sign_on_device(second, None)) {
        PsbtFailure::CoinHeld(why) => assert!(
            why.contains(&coin.to_string()) && why.contains("hardware wallet"),
            "{why}"
        ),
        other => panic!("expected the coin held, got {other:?}"),
    }
    sign_on_device(first, Some(signed.clone())).unwrap();
    let listed = fixture
        .engine
        .block_on(fixture.session.utxos(device, CoinFilter::default()))
        .unwrap();
    assert!(
        listed.iter().any(|c| c.outpoint == coin && c.reserved),
        "listed held"
    );
    assert_eq!(
        psbt_failure(
            fixture
                .engine
                .block_on(fixture.session.broadcast_psbt(signed))
        ),
        PsbtFailure::NoPeers,
        "the payment's own claim does not hold it back"
    );
}

#[test]
fn trezor_psbt_accepts_a_manual_lock_but_still_checks_the_spend_cap() {
    let fixture = trezor_fixture();
    let prev = fixture.credit_with_prev(110, COIN);
    let coin = OutPoint::new(prev.txid(), 0);
    let psbt = psbt_spending(&prev, &[(FOREIGN, COIN - 1_000)]);
    fixture
        .engine
        .block_on(fixture.session.lock_outpoints(fixture.wallet, vec![coin]))
        .unwrap();
    let result = fixture.engine.block_on(fixture.session.trezor_sign_psbt(
        fixture.wallet,
        psbt,
        fixture.spend_grant(COIN - 1_000),
        "payment".into(),
    ));
    assert_eq!(
        psbt_failure(result),
        PsbtFailure::GrantExceeded {
            max_duffs: COIN - 1_000
        }
    );
}

/// #377 / #380, the disclosed way to keep a signed PSBT's coin: Lock
/// unspent after signing. Neither automatic selection nor coin control
/// takes the locked coin, and broadcasting the same PSBT passes every
/// check of its own (a user lock is none of them) up to the network,
/// which this fixture has none of: it ends at `NoPeers`, nothing sent.
#[test]
fn pin_377_a_signed_psbts_coin_locked_by_hand_is_not_spent_and_the_psbt_still_broadcasts() {
    let f = fixture(false);
    let prev = f.credit_with_prev(110, COIN);
    let coin = OutPoint::new(prev.txid(), 0);
    let other = f.credit(111, COIN / 2);
    let psbt = psbt_spending(&prev, &[(FOREIGN, COIN - 1_000)]);
    let signed = f.sign_psbt(&psbt, f.spend_grant(COIN)).unwrap();
    f.engine
        .block_on(f.session.lock_outpoints(f.wallet, vec![coin]))
        .unwrap();

    let listed = f
        .engine
        .block_on(f.session.utxos(f.wallet, CoinFilter::default()))
        .unwrap();
    assert!(listed.iter().all(|c| c.outpoint != coin), "not offered");
    let draft = f.draft(vec![pay(&other_foreign(), 10_000_000)]);
    let prepared = f
        .engine
        .block_on(draft.prepare(f.spend_grant(10_000_000 + FEE_ROOM)))
        .unwrap();
    let inputs: Vec<OutPoint> = prepared
        .summary()
        .inputs
        .iter()
        .map(|i| i.outpoint)
        .collect();
    assert_eq!(
        inputs,
        vec![other],
        "automatic selection skips the locked coin"
    );
    f.engine.block_on(draft.abandon(prepared)).unwrap();
    let picked = f.draft(vec![pay(&other_foreign(), 10_000_000)]);
    picked
        .set_source(CoinSource::Outpoints(vec![coin]))
        .unwrap();
    assert_eq!(
        send_failure(f.engine.block_on(picked.estimate())),
        SendFailure::OutpointUnavailable(coin),
        "coin control refuses it"
    );

    assert_eq!(
        psbt_failure(f.engine.block_on(f.session.broadcast_psbt(signed))),
        PsbtFailure::NoPeers,
        "past every check, the lock included: only the missing network stops it"
    );
    assert_eq!(
        f.engine
            .block_on(f.session.locked_outpoints(f.wallet))
            .unwrap(),
        vec![coin]
    );
}

#[test]
fn invoice_payment_and_send_record_commit_together() {
    let f = fixture(false);
    f.credit(1, COIN);
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    let prepare = |draft: &Arc<TxDraft>| {
        f.engine
            .block_on(draft.prepare(f.spend_grant(10_000_000 + FEE_ROOM)))
            .unwrap()
    };
    let prepared = prepare(&draft);
    let invoice = [1; 32];
    let read = || {
        f.engine
            .block_on(f.session.invoice_payment(invoice))
            .unwrap()
    };
    let db = f.session.live().unwrap().appdb;
    let wallet = f.wallet.to_string();
    let txid = prepared.summary().txid.clone();
    let sent_key = format!("{}{txid}", crate::tx_actions::SENT_TX_PREFIX);
    assert_eq!(read(), None);
    assert_eq!(db.setting(&wallet, &sent_key).unwrap(), None);

    // Stop at exactly the point where a crash would leave the send recorded.
    f.engine
        .block_on(draft.mark_sent(&prepared, true, Some(invoice)))
        .unwrap();
    assert_eq!(read().as_deref(), Some(txid.as_str()));
    assert!(db.setting(&wallet, &sent_key).unwrap().is_some());
    let activity = f.engine.block_on(
        f.session
            .resend_transaction(f.wallet, txid.parse().unwrap()),
    );
    assert!(
        matches!(activity, Err(EngineError::InvalidArgument(_))),
        "{activity:?}"
    );

    f.credit(2, COIN);
    let other = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    let candidate = prepare(&other);
    assert_ne!(candidate.summary().txid, txid);
    assert!(
        f.engine
            .block_on(other.mark_sent(&candidate, true, Some(invoice)))
            .is_err()
    );
    f.engine
        .block_on(other.mark_sent(&candidate, false, Some(invoice)))
        .unwrap();
    assert_eq!(read().as_deref(), Some(txid.as_str()));

    // A first attempt with no peers is definitely unsent and drops both marks.
    assert_eq!(
        send_failure(
            f.engine
                .block_on(draft.broadcast_invoice(prepared, invoice))
        ),
        SendFailure::NoPeers
    );
    assert_eq!(read(), None);
    assert_eq!(db.setting(&wallet, &sent_key).unwrap(), None);
}

#[test]
fn invoice_payment_recovered_in_activity_cannot_be_resent() {
    let f = fixture(false);
    f.credit(1, COIN);
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    let prepared = f
        .engine
        .block_on(draft.prepare(f.spend_grant(10_000_000 + FEE_ROOM)))
        .unwrap();
    let txid = prepared.summary().txid.clone();
    f.engine
        .block_on(draft.mark_sent(&prepared, true, Some([4; 32])))
        .unwrap();
    drop(prepared);
    drop(draft);

    let f = f.reopen();
    let page = f
        .engine
        .block_on(f.session.history_page(
            f.wallet,
            crate::HistoryQuery {
                filter: Default::default(),
                sort: crate::HistorySort::NewestFirst,
                cursor: None,
                limit: 10,
            },
        ))
        .unwrap();
    assert!(page.records.iter().any(|record| record.txid == txid));
    let txid = txid.parse().unwrap();
    let extras = f
        .engine
        .block_on(f.session.tx_detail_extras(f.wallet, txid))
        .unwrap();
    assert!(!extras.can_resend);
    let result = f
        .engine
        .block_on(f.session.resend_transaction(f.wallet, txid));
    assert!(
        matches!(result, Err(EngineError::InvalidArgument(message)) if message.contains("gift card order"))
    );

    f.engine
        .block_on(f.session.start_spv_unreachable())
        .unwrap();
    f.engine.block_on(async {
        tokio::time::timeout(Duration::from_secs(30), async {
            while !matches!(f.session.spv_state().unwrap(), crate::SpvState::Running) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
    });
    dash_spv::EventHandler::on_network_event(
        &*f.session.hub,
        &dash_spv::network::NetworkEvent::PeerConnected("127.0.0.1:9".parse().unwrap()),
    );
    let wire = Arc::new(std::sync::Mutex::new(Vec::new()));
    *f.session.hub.resend_wire.lock().unwrap() = Some(wire.clone());
    // With SPV and the transport ready, only the order check can refuse.
    let wrong = f.engine.block_on(
        f.session
            .resend_invoice_transaction(f.wallet, txid, [5; 32]),
    );
    assert!(
        matches!(&wrong, Err(EngineError::InvalidArgument(m)) if m.contains("does not belong")),
        "{wrong:?}"
    );
    assert!(wire.lock().unwrap().is_empty());
    f.engine
        .block_on(
            f.session
                .resend_invoice_transaction(f.wallet, txid, [4; 32]),
        )
        .unwrap();
    assert_eq!(*wire.lock().unwrap(), [txid]);
}

#[test]
fn an_unknown_invoice_payment_stays_bound_across_a_failed_retry() {
    let f = fixture(false);
    f.credit(1, COIN);
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    let prepared = f
        .engine
        .block_on(draft.prepare(f.spend_grant(10_000_000 + FEE_ROOM)))
        .unwrap();
    let txid = prepared.summary().txid.clone();
    let invoice = [2; 32];
    *prepared.phase() = Phase::Unknown;
    assert!(matches!(
        send_failure(
            f.engine
                .block_on(draft.broadcast_invoice(prepared, invoice))
        ),
        SendFailure::BroadcastUnknown { .. }
    ));
    assert_eq!(
        f.engine
            .block_on(f.session.invoice_payment(invoice))
            .unwrap()
            .as_deref(),
        Some(txid.as_str())
    );
}

/// A first gift card broadcast the network definitely rejects was never
/// sent: its coins are released and the order's binding dropped, so a fresh
/// payment can be made, as for any first send.
#[test]
fn a_definite_first_invoice_rejection_releases_the_payment() {
    struct Rejects;
    impl super::TestBroadcaster for Rejects {
        fn before_entry(&self) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
            Box::pin(async {})
        }

        fn broadcast(
            &self,
            _: &Transaction,
            _: bool,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<Output = Result<Txid, platform_wallet::PlatformWalletError>>
                    + Send,
            >,
        > {
            Box::pin(async {
                Err(platform_wallet::PlatformWalletError::TransactionBroadcast(
                    "rejected: bad-txns-fixture".into(),
                ))
            })
        }
    }
    let f = fixture(false);
    f.credit(1, COIN);
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    let prepared = f
        .engine
        .block_on(draft.prepare(f.spend_grant(10_000_000 + FEE_ROOM)))
        .unwrap();
    let txid = prepared.summary().txid.clone();
    let key = [6; 32];
    *draft.broadcaster.lock().unwrap() = Some(Arc::new(Rejects));
    assert!(matches!(
        send_failure(
            f.engine
                .block_on(draft.broadcast_invoice(prepared.clone(), key))
        ),
        SendFailure::BroadcastRejected { .. }
    ));
    assert_eq!(*prepared.phase(), Phase::Released);
    assert_eq!(
        f.engine.block_on(f.session.invoice_payment(key)).unwrap(),
        None
    );
    let reverse = crate::tx_actions::invoice_tx_key(&txid);
    let db = f.session.live().unwrap().appdb;
    assert_eq!(db.setting(&f.wallet.to_string(), &reverse).unwrap(), None);
    let retry = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    let again = f
        .engine
        .block_on(retry.prepare(f.spend_grant(10_000_000 + FEE_ROOM)))
        .unwrap();
    f.engine
        .block_on(retry.mark_sent(&again, true, Some(key)))
        .unwrap();
}

#[test]
fn invoice_entering_transport_remains_bound_after_restart() {
    struct Queued(Arc<std::sync::atomic::AtomicBool>);
    impl super::TestBroadcaster for Queued {
        fn before_entry(&self) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
            Box::pin(async {})
        }

        fn broadcast(
            &self,
            _: &Transaction,
            _: bool,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<Output = Result<Txid, platform_wallet::PlatformWalletError>>
                    + Send,
            >,
        > {
            self.0.store(true, std::sync::atomic::Ordering::SeqCst);
            Box::pin(async {
                Err(
                    platform_wallet::PlatformWalletError::TransactionBroadcastUnconfirmed(
                        "no acceptance seen".into(),
                    ),
                )
            })
        }
    }
    let f = fixture(false);
    f.credit(1, COIN);
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    let prepared = f
        .engine
        .block_on(draft.prepare(f.spend_grant(10_000_000 + FEE_ROOM)))
        .unwrap();
    let txid = prepared.summary().txid.clone();
    let entered = Arc::new(std::sync::atomic::AtomicBool::new(false));
    *draft.broadcaster.lock().unwrap() = Some(Arc::new(Queued(entered.clone())));
    let key = [7; 32];
    // The payment entered transport and no acceptance was seen: it may
    // have left, so it stays bound to its order, across a restart too.
    assert!(matches!(
        send_failure(f.engine.block_on(draft.broadcast_invoice(prepared, key))),
        SendFailure::BroadcastUnknown { .. }
    ));
    assert!(entered.load(std::sync::atomic::Ordering::SeqCst));
    drop(draft);
    let f = f.reopen();
    assert_eq!(
        f.engine.block_on(f.session.invoice_payment(key)).unwrap(),
        Some(txid)
    );
}

#[test]
fn broadcast_invoice_before_blocks_expired_first_and_retry() {
    struct DelayedRetry {
        calls: Arc<std::sync::atomic::AtomicUsize>,
        delay_next: Arc<std::sync::atomic::AtomicBool>,
    }
    impl super::TestBroadcaster for DelayedRetry {
        fn before_entry(&self) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
            let delay = self.delay_next.load(std::sync::atomic::Ordering::SeqCst);
            Box::pin(async move {
                if delay {
                    tokio::time::sleep(Duration::from_millis(120)).await;
                }
            })
        }

        fn broadcast(
            &self,
            _: &Transaction,
            _: bool,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<Output = Result<Txid, platform_wallet::PlatformWalletError>>
                    + Send,
            >,
        > {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Box::pin(async {
                Err(
                    platform_wallet::PlatformWalletError::TransactionBroadcastUnconfirmed(
                        "no acceptance seen".into(),
                    ),
                )
            })
        }
    }

    let f = fixture(false);
    f.credit(1, COIN);
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    let prepared = f
        .engine
        .block_on(draft.prepare(f.spend_grant(10_000_000 + FEE_ROOM)))
        .unwrap();
    let txid = prepared.summary().txid.clone();
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let delay_next = Arc::new(std::sync::atomic::AtomicBool::new(true));
    *draft.broadcaster.lock().unwrap() = Some(Arc::new(DelayedRetry {
        calls: Arc::clone(&calls),
        delay_next: Arc::clone(&delay_next),
    }));
    let key = [8; 32];

    // 1. First attempt whose deadline expires during before_entry never enters transport and drops the binding.
    let short_deadline = f
        .engine
        .block_on(async { tokio::time::Instant::now() + Duration::from_millis(30) });
    assert_eq!(
        send_failure(f.engine.block_on(draft.broadcast_invoice_before(
            Arc::clone(&prepared),
            key,
            short_deadline
        ))),
        SendFailure::Cancelled
    );
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert_eq!(
        f.engine.block_on(f.session.invoice_payment(key)).unwrap(),
        None
    );

    // 2. First attempt before deadline enters transport and ends Unknown with binding recorded.
    delay_next.store(false, std::sync::atomic::Ordering::SeqCst);
    let long_deadline = f
        .engine
        .block_on(async { tokio::time::Instant::now() + Duration::from_secs(30) });
    assert!(matches!(
        send_failure(f.engine.block_on(draft.broadcast_invoice_before(
            Arc::clone(&prepared),
            key,
            long_deadline
        ))),
        SendFailure::BroadcastUnknown { .. }
    ));
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(
        f.engine.block_on(f.session.invoice_payment(key)).unwrap(),
        Some(txid.clone())
    );

    // 3. Retry whose deadline expires during before_entry never re-enters transport and preserves Unknown + binding.
    delay_next.store(true, std::sync::atomic::Ordering::SeqCst);
    let retry_deadline = f
        .engine
        .block_on(async { tokio::time::Instant::now() + Duration::from_millis(30) });
    assert!(matches!(
        send_failure(f.engine.block_on(draft.broadcast_invoice_before(
            prepared,
            key,
            retry_deadline
        ))),
        SendFailure::BroadcastUnknown { .. }
    ));
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(
        f.engine.block_on(f.session.invoice_payment(key)).unwrap(),
        Some(txid)
    );
}

#[test]
fn changed_invoice_is_rejected_before_redeeming_the_spend_grant() {
    let f = fixture(false);
    f.credit(1, COIN);
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    let grant = f.spend_grant(10_000_000 + FEE_ROOM);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    let rejected = f.engine.block_on(draft.prepare_checked(
        grant.clone(),
        Some((FOREIGN.to_string(), 9_000_000, deadline)),
    ));
    assert!(matches!(rejected, Err(EngineError::InvalidArgument(_))));
    f.engine
        .block_on(draft.prepare_checked(grant, Some((FOREIGN.to_string(), 10_000_000, deadline))))
        .unwrap();
}

/// A gift card quote that expires while the prepare waits, after its early
/// check, is refused right before the signature: nothing is signed or
/// reserved.
#[test]
fn a_quote_expiring_during_the_prepare_is_refused_before_signing() {
    let f = fixture(false);
    f.credit(1, COIN);
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    let pause = Arc::new(crate::coins::TestPause::default());
    *f.session.coin_fences.pause_prepare.lock().unwrap() = Some(Arc::clone(&pause));
    let grant = f.spend_grant(10_000_000 + FEE_ROOM);
    let deadline = f
        .engine
        .block_on(async { tokio::time::Instant::now() + Duration::from_millis(500) });
    let prepare = f.session.rt.spawn({
        let draft = Arc::clone(&draft);
        async move {
            draft
                .prepare_checked(grant, Some((FOREIGN.to_string(), 10_000_000, deadline)))
                .await
        }
    });
    eventually("the prepare's pause", || {
        pause.reached.load(std::sync::atomic::Ordering::SeqCst)
    });
    std::thread::sleep(Duration::from_millis(700));
    pause.release.notify_one();
    let refused = f.engine.block_on(prepare).unwrap();
    assert_eq!(send_failure(refused), SendFailure::Cancelled);
    assert!(f.session.spends.snapshot(&f.wallet).is_empty());
}

/// A wallet restored from a backup has the wallet-scope reverse row of its
/// invoice payment but not the global one: the order still finds its
/// transaction, and a second payment for it is still refused.
#[test]
fn a_restored_invoice_payment_keeps_its_order_binding() {
    let f = fixture(false);
    f.credit(1, COIN);
    let draft = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    let prepared = f
        .engine
        .block_on(draft.prepare(f.spend_grant(10_000_000 + FEE_ROOM)))
        .unwrap();
    let txid = prepared.summary().txid.clone();
    let key = [9; 32];
    f.engine
        .block_on(draft.mark_sent(&prepared, true, Some(key)))
        .unwrap();
    // The global row stays on the computer the backup came from.
    let db = f.session.live().unwrap().appdb;
    db.set_setting(super::INVOICE_SCOPE, &hex::encode(key), None)
        .unwrap();
    assert_eq!(
        f.engine.block_on(f.session.invoice_payment(key)).unwrap(),
        Some(txid.clone())
    );
    f.credit(2, COIN);
    let other = f.draft(vec![pay(FOREIGN, 10_000_000)]);
    let candidate = f
        .engine
        .block_on(other.prepare(f.spend_grant(10_000_000 + FEE_ROOM)))
        .unwrap();
    assert_ne!(candidate.summary().txid, txid);
    assert!(
        f.engine
            .block_on(other.mark_sent(&candidate, true, Some(key)))
            .is_err()
    );
    assert_eq!(
        f.engine.block_on(f.session.invoice_payment(key)).unwrap(),
        Some(txid)
    );
}

#[test]
fn psbt_sign_and_broadcast_refuse_reserved_input() {
    let f = fixture(false);
    let prev = f.credit_with_prev(112, COIN);
    let coin = OutPoint::new(prev.txid(), 0);
    let psbt = psbt_spending(&prev, &[(FOREIGN, COIN - 1_000)]);
    let pre_signed = f.sign_psbt(&psbt, f.spend_grant(COIN)).unwrap();

    // Reserve the coin via an in-flight prepared payment.
    let draft = f.draft(vec![pay(&other_foreign(), COIN / 2)]);
    let prepared = f
        .engine
        .block_on(draft.prepare(f.spend_grant(COIN / 2 + FEE_ROOM)))
        .unwrap();
    assert!(prepared.summary().inputs.iter().any(|i| i.outpoint == coin));

    fn assert_reserved_refused<T: std::fmt::Debug>(r: Result<T, EngineError>, coin: OutPoint) {
        match r {
            Err(EngineError::Psbt(PsbtFailure::CoinHeld(d))) => {
                assert!(
                    d.contains(&coin.to_string()) && d.contains("held") && d.contains("Activity"),
                    "expected reserved refusal naming coin and way out, got: {d}"
                );
            }
            other => panic!("expected PsbtFailure::CoinHeld for reserved coin, got: {other:?}"),
        }
    }

    let grant = f.spend_grant(COIN);
    assert_reserved_refused(f.sign_psbt(&psbt, grant.clone()), coin);
    assert_reserved_refused(
        f.engine.block_on(f.session.broadcast_psbt(pre_signed)),
        coin,
    );

    // Abandoning the prepared payment frees the coin and the unconsumed grant still signs.
    f.engine.block_on(draft.abandon(prepared)).unwrap();
    assert!(
        f.sign_psbt(&psbt, grant).is_ok(),
        "abandoning the reserved payment should free the coin for PSBT signing"
    );
}

#[test]
fn swap_memo_enforces_size_and_maya_output_order() {
    let f = fixture(false);
    let prev = f.credit_with_prev(113, COIN);
    let vin0_script = prev.output[0].script_pubkey.clone();
    let draft = f.draft(vec![pay(FOREIGN, 25_000_000)]);

    // Empty and >80-byte memos are rejected.
    assert!(draft.set_swap_memo(Some(Vec::new())).is_err());
    assert!(draft.set_swap_memo(Some(vec![b'x'; 81])).is_err());

    let memo = b"=:THOR.RUNE:thor1q2w3e4r5t6y7u8i9o0p1a2s3d4f5g6h7j8k9l0".to_vec();
    draft.set_swap_memo(Some(memo.clone())).unwrap();

    let est = f.engine.block_on(draft.estimate()).unwrap();
    let prepared = f
        .engine
        .block_on(draft.prepare(f.spend_grant(25_000_000 + FEE_ROOM)))
        .unwrap();
    assert_eq!(prepared.summary().fee, est.fee);

    let tx = prepared.transaction().unwrap();
    assert_eq!(
        tx.output.len(),
        3,
        "expected VOUT0 vault, VOUT1 OP_RETURN, VOUT2 change"
    );
    assert_eq!(tx.output[0].value, 25_000_000);
    assert_eq!(tx.output[1].value, 0);
    assert!(tx.output[1].script_pubkey.is_op_return());
    assert!(tx.output[1].script_pubkey.as_bytes().ends_with(&memo));
    assert_eq!(
        tx.output[2].script_pubkey, vin0_script,
        "Maya change output must return to VIN0's scriptPubKey"
    );
}

/// A special transaction's sighash commits to a payload the review does
/// not show: the wallet does not offer to sign one, signs none, and
/// broadcasts none spending its coins, signed elsewhere or not. The same
/// payment as a plain transaction signs and broadcasts as before.
#[test]
fn psbt_special_transactions_are_neither_signed_nor_broadcast() {
    use dashcore::blockdata::transaction::special_transaction::TransactionPayload;
    let f = fixture(false);
    let prev = f.credit_with_prev(110, COIN);
    let plain = psbt_spending(&prev, &[(FOREIGN, COIN - 1_000)]);
    let mut special = plain.clone();
    special.unsigned_tx.version = 3;
    special.unsigned_tx.special_transaction_payload =
        Some(TransactionPayload::RawPayloadType(1, vec![0x42; 32]));
    let signability = |psbt: &dw_psbt::PartiallySignedTransaction| {
        f.engine
            .block_on(f.session.analyze_psbt(Some(f.wallet), psbt.clone()))
            .unwrap()
            .signability
    };
    let refused = |r: PsbtFailure| match r {
        PsbtFailure::Invalid(why) => assert!(why.contains("special transaction"), "{why}"),
        other => panic!("expected a special transaction refused, got {other:?}"),
    };

    assert_eq!(signability(&special), PsbtSignability::WatchOnly);
    refused(psbt_failure(f.sign_psbt(&special, f.spend_grant(COIN))));
    let mut signed_elsewhere = special.clone();
    signed_elsewhere.inputs[0].final_script_sig = Some(dashcore::ScriptBuf::from(vec![0x51]));
    refused(psbt_failure(
        f.engine
            .block_on(f.session.broadcast_psbt(signed_elsewhere)),
    ));

    assert_eq!(signability(&plain), PsbtSignability::CanSign);
    let mut signed = f.sign_psbt(&plain, f.spend_grant(COIN)).unwrap();
    assert!(dw_psbt::finalize(&mut signed));
    assert_eq!(
        psbt_failure(f.engine.block_on(f.session.broadcast_psbt(signed))),
        PsbtFailure::NoPeers
    );
}

/// A coin the user locked by hand is no hold of the wallet's: a PSBT
/// spending it is offered for signing, signs, and broadcasts up to the
/// network as before.
#[test]
fn psbt_a_coin_locked_by_hand_still_signs() {
    let f = fixture(false);
    let prev = f.credit_with_prev(110, COIN);
    let coin = OutPoint::new(prev.txid(), 0);
    f.engine
        .block_on(f.session.lock_outpoints(f.wallet, vec![coin]))
        .unwrap();
    let psbt = psbt_spending(&prev, &[(FOREIGN, COIN - 1_000)]);
    let analysis = f
        .engine
        .block_on(f.session.analyze_psbt(Some(f.wallet), psbt.clone()))
        .unwrap();
    assert_eq!(analysis.signability, PsbtSignability::CanSign);
    let mut signed = f.sign_psbt(&psbt, f.spend_grant(COIN)).unwrap();
    assert!(dw_psbt::finalize(&mut signed));
    assert_eq!(
        psbt_failure(f.engine.block_on(f.session.broadcast_psbt(signed))),
        PsbtFailure::NoPeers
    );
}

/// The hardware wallet's PSBT signing refuses a coin a masternode row
/// holds (here a shared session's reservation) before the spend cap or the
/// device is asked; a coin locked by hand reaches the cap
/// (`trezor_psbt_accepts_a_manual_lock_but_still_checks_the_spend_cap`).
#[test]
fn trezor_psbt_refuses_a_coin_held_for_a_masternode() {
    let fixture = trezor_fixture();
    let prev = fixture.credit_with_prev(110, COIN);
    let coin = OutPoint::new(prev.txid(), 0);
    let psbt = psbt_spending(&prev, &[(FOREIGN, COIN - 1_000)]);
    let session = dw_appdb::SharedSessionRow {
        id: "ab".repeat(32),
        kind: "registration".into(),
        role: "coordinator".into(),
        envelope: "{}".into(),
        my_shares: "{}".into(),
        contribution: None,
        reserved: format!("[\"{coin}\"]"),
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
    let db = fixture.session.live().unwrap().appdb;
    db.insert_shared_session_durable(&fixture.wallet.to_string(), &session, 1)
        .unwrap();
    fixture
        .engine
        .block_on(fixture.session.lock_outpoints(fixture.wallet, vec![coin]))
        .unwrap();
    let result = fixture.engine.block_on(fixture.session.trezor_sign_psbt(
        fixture.wallet,
        psbt,
        fixture.spend_grant(COIN - 1_000),
        "payment".into(),
    ));
    match psbt_failure(result) {
        PsbtFailure::CoinHeld(why) => assert!(
            why.contains(&coin.to_string()) && why.contains("masternode"),
            "{why}"
        ),
        other => panic!("expected {coin} held for a masternode, got {other:?}"),
    }
}

#[path = "route_tests.rs"]
pub(crate) mod route_tests;

#[path = "approval_tests.rs"]
mod approval_tests;
