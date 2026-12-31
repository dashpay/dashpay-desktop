//! Contact payments (DP3-01) offline: a real session and vault whose
//! wallet holds our identity, its contacts and their DashPay accounts, the
//! broadcast faked behind `TxDraft`'s seam. The estimate's placeholder, the
//! order of `prepare` (nothing consumed before the reservation), the
//! address kept for a re-prepare, the per-contact lock and its evidence,
//! "Accept and pay" and a lock before the hand-off.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use dashcore::{Address, OutPoint, TxOut, Txid};
use dpp::identity::Identity;
use dpp::identity::v0::IdentityV0;
use dpp::platform_value::string_encoding::Encoding;
use dpp::prelude::Identifier;
use dw_vault::{Credential, GrantPurpose, KdfParams, KdfPolicy, MemoryOsStore, VaultConfig};
use key_wallet::Utxo;
use key_wallet::account::AccountType;
use key_wallet::account::account_collection::DashpayAccountKey;
use key_wallet::bip32::{ExtendedPrivKey, ExtendedPubKey};
use key_wallet::managed_account::ManagedCoreFundsAccount;
use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;
use platform_wallet::{ContactRequest, EstablishedContact};
use zeroize::Zeroizing;

use super::*;
use crate::platform::lease::ArtifactId;
use crate::platform::{
    ContactError, DispatchState, Eligibility, FlowKind, LockResolution, PlatformError,
};
use crate::{DashNetwork, Engine, EngineConfig, EventSink, ImportOptions};

const PHRASE: &str =
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
const COIN: u64 = 100_000_000;
const AMOUNT: u64 = 10_000_000;
/// Room for the fee of a one-input payment.
const FEE_ROOM: u64 = 1_000_000;
const PASS: &[u8] = b"pass phrase";
/// Our identity, an established contact, one whose request waits, and a
/// stranger.
const ME: u8 = 1;
const BOB: u8 = 2;
const CAROL: u8 = 3;
const DAVE: u8 = 4;

struct NullSink;
impl EventSink for NullSink {
    fn emit(&self, _: crate::EngineEvent) {}
}

fn id(n: u8) -> Identifier {
    Identifier::from([n; 32])
}

fn b58(n: u8) -> String {
    id(n).to_string(Encoding::Base58)
}

fn request(sender: u8, recipient: u8, created_at: u64) -> ContactRequest {
    ContactRequest::new(
        id(sender),
        id(recipient),
        0,
        0,
        0,
        vec![1; 96],
        1,
        created_at,
    )
}

/// Bob's request to us after he rotates to his account 1.
fn bobs_rotated_request() -> ContactRequest {
    ContactRequest::new(id(BOB), id(ME), 0, 0, 1, vec![2; 96], 1, 2_500_000)
}

/// The key of the external account paying contact `n`.
fn paying_account_key(n: u8) -> DashpayAccountKey {
    DashpayAccountKey {
        index: key_wallet::ChildIndex::ZERO,
        user_identity_id: [ME; 32],
        friend_identity_id: [n; 32],
    }
}

/// The external account's xpub paying contact `n` (a test key).
fn contact_xpub(n: u8) -> ExtendedPubKey {
    let master = ExtendedPrivKey::new_master(dashcore::Network::Regtest, &[100 + n; 32]).unwrap();
    ExtendedPubKey::from_priv(&master)
}

/// The DIP-15 address at `index` of an external account built from `xpub`.
fn address_at(xpub: ExtendedPubKey, index: u32) -> Address {
    let child = xpub
        .derive_pub(&[key_wallet::bip32::ChildNumber::Normal(
            key_wallet::ChildIndex::new_const(index),
        )])
        .unwrap();
    Address::p2pkh(
        &dashcore::PublicKey::new(child.public_key),
        dashcore::Network::Regtest,
    )
}

/// The library's broadcast, faked: what each attempt returns.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Net {
    Accept,
    NoPeers,
    Unconfirmed,
    /// Unconfirmed once `gate` is notified.
    Hold,
    /// Not sent once `gate` is notified.
    HoldUnsent,
}

struct Seam {
    mode: std::sync::Mutex<Net>,
    entered: AtomicU32,
    gate: Arc<tokio::sync::Notify>,
}

impl Seam {
    fn install(d: &TxDraft, mode: Net) -> Arc<Self> {
        let seam = Arc::new(Self {
            mode: std::sync::Mutex::new(mode),
            entered: AtomicU32::new(0),
            gate: Arc::new(tokio::sync::Notify::new()),
        });
        *d.broadcaster.lock().unwrap() = Some(seam.clone());
        seam
    }

    fn set(&self, mode: Net) {
        *self.mode.lock().unwrap() = mode;
    }
}

impl TestBroadcaster for Seam {
    fn before_entry(&self) -> std::pin::Pin<Box<dyn Future<Output = ()> + Send>> {
        Box::pin(async {})
    }

    fn broadcast(
        &self,
        tx: &Transaction,
        _first: bool,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<Txid, PlatformWalletError>> + Send>> {
        self.entered.fetch_add(1, Ordering::SeqCst);
        let txid = tx.txid();
        let mode = *self.mode.lock().unwrap();
        let gate = Arc::clone(&self.gate);
        Box::pin(async move {
            if matches!(mode, Net::Hold | Net::HoldUnsent) {
                gate.notified().await;
            }
            match mode {
                Net::Accept => Ok(txid),
                Net::NoPeers | Net::HoldUnsent => Err(PlatformWalletError::TransactionBroadcast(
                    "not connected".into(),
                )),
                Net::Unconfirmed | Net::Hold => Err(
                    PlatformWalletError::TransactionBroadcastUnconfirmed("no verdict yet".into()),
                ),
            }
        })
    }
}

struct Fixture {
    _dir: Option<tempfile::TempDir>,
    engine: Engine,
    session: Arc<NetworkSession>,
    wallet: WalletId,
    /// The contacts' records [`Fixture::verify_contacts`] wrote are still
    /// there.
    seeded: std::sync::atomic::AtomicBool,
}

/// Our identity with Bob established (his paying account held) and
/// Carol's request waiting; one confirmed coin.
fn fixture(encrypted: bool) -> Fixture {
    let dir = dw_testutil::private_tempdir();
    let mut f = fixture_at(dir.path(), encrypted);
    f._dir = Some(dir);
    f
}

#[test]
fn a_missing_contact_height_preserves_the_birth_after_reopen() {
    let mut f = fixture(false);
    f.with_me(|me| {
        let mut contact = me.dashpay().established_contacts()[&id(BOB)].clone();
        contact.outgoing_request.core_height_created_at = 0;
        contact.incoming_request.core_height_created_at = 750;
        me.apply_established_contact(contact);
    });
    f.engine
        .block_on(f.session.store_birth_height(f.wallet, 700))
        .unwrap();
    f.with_wallet(|wallet| async move {
        wallet
            .state_mut()
            .await
            .core_wallet
            .update_synced_height(800);
    });
    f.session.hub.update_wallet_state(f.wallet, |state| {
        state.scan_target = 1000;
    });

    let read = f.engine.block_on(f.session.replay_wait(f.wallet, 1000));
    assert!(matches!(read, Err(crate::EngineError::RescanInProgress)));
    let live = f.session.live().unwrap();
    let recorded = f
        .engine
        .block_on(live.replay.get(f.wallet))
        .unwrap()
        .unwrap();
    assert_eq!(recorded.reached, 699);
    drop(live);

    f.relaunch();
    let birth =
        f.with_wallet(|wallet| async move { wallet.state().await.core_wallet.birth_height() });
    assert_eq!(birth, 700);
}

fn engine_at(root: &std::path::Path) -> Engine {
    Engine::new(
        EngineConfig {
            data_root: root.join("data"),
            worker_threads: Some(2),
            vault: VaultConfig {
                kdf: KdfPolicy::Fixed(KdfParams::TEST),
                os_store: Arc::new(MemoryOsStore::new()),
                ..VaultConfig::default()
            },
        },
        Arc::new(NullSink),
    )
    .unwrap()
}

/// [`fixture`] in the data root `root`, which it does not own.
fn fixture_at(root: &std::path::Path, encrypted: bool) -> Fixture {
    fixture_on(root, encrypted, DashNetwork::Regtest)
}

/// [`fixture_at`] on `network`.
fn fixture_on(root: &std::path::Path, encrypted: bool, network: DashNetwork) -> Fixture {
    let engine = engine_at(root);
    let session = open_session_on(&engine, network, false);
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
    let f = Fixture {
        _dir: None,
        engine,
        session,
        wallet,
        seeded: std::sync::atomic::AtomicBool::new(false),
    };
    f.give_me();
    f.establish(BOB, false);
    f.with_wallet(|w| async move {
        let mut state = w.state_mut().await;
        let me = state
            .identity_manager
            .managed_identity_mut(&id(ME))
            .unwrap();
        me.apply_incoming_contact_request(request(CAROL, ME, 3_000_000));
    });
    f.credit(1, COIN);
    f.verify_contacts();
    f
}

/// The regtest session, with no Platform (so no DashPay pass rebuilds
/// anything behind a test's back).
fn open_session(engine: &Engine) -> Arc<NetworkSession> {
    open_session_as(engine, false)
}

/// [`open_session`], as a release build opens it when `release`.
fn open_session_as(engine: &Engine, release: bool) -> Arc<NetworkSession> {
    open_session_on(engine, DashNetwork::Regtest, release)
}

/// [`open_session_as`] on `network`.
fn open_session_on(engine: &Engine, network: DashNetwork, release: bool) -> Arc<NetworkSession> {
    engine
        .block_on(engine.open_network(
            network,
            crate::SessionOptions {
                dapi_addresses: vec!["http://127.0.0.1:1".into()],
                quorum_url: Some("http://127.0.0.1:1".into()),
                spv_peers: vec!["127.0.0.1:1".into()],
                no_platform: true,
                as_release_build: release,
                ..Default::default()
            },
        ))
        .unwrap()
}

impl Fixture {
    /// Runs `f` on the session's runtime with the wallet.
    fn with_wallet<R, Fut>(&self, f: impl FnOnce(Arc<PlatformWallet>) -> Fut + Send + 'static) -> R
    where
        R: Send + 'static,
        Fut: Future<Output = R> + Send,
    {
        let (session, id) = (Arc::clone(&self.session), self.wallet);
        let inner = Arc::clone(&session);
        self.engine
            .block_on(session.on_runtime(async move { Ok(f(inner.wallet(&id).await?).await) }))
            .unwrap()
    }

    fn give_me(&self) {
        let id_ = self.wallet;
        self.with_wallet(move |w| async move {
            (w.state_mut().await.identity_manager)
                .add_identity(
                    Identity::V0(IdentityV0 {
                        id: id(ME),
                        public_keys: Default::default(),
                        balance: 0,
                        revision: 0,
                    }),
                    0,
                    id_.0,
                    w.persister(),
                )
                .unwrap();
        });
    }

    /// Contact `n` established with its paying account, as the library
    /// leaves an accept: the request pair, the immutable account carrying
    /// the contact's xpub and its managed pool. `broken`: its channel.
    fn establish(&self, n: u8, broken: bool) {
        self.build_paying_account(n, contact_xpub(n));
        self.with_me(move |me| {
            let mut c = EstablishedContact::new(
                id(n),
                request(ME, n, 1_000_000),
                request(n, ME, 2_000_000),
            );
            c.external_account_reference = Some(c.incoming_request.account_reference);
            c.payment_channel_broken = broken;
            me.apply_established_contact(c);
        });
    }

    /// Contact `n`'s paying account built from `xpub`, replacing any it
    /// had: the immutable account carrying the xpub and its managed pool,
    /// as an accept or a rotation's teardown and rebuild leave them.
    /// Contact `n`'s paying account built from `xpub`, with its pool.
    fn paying_account(
        &self,
        n: u8,
        xpub: ExtendedPubKey,
    ) -> (AccountType, ManagedCoreFundsAccount) {
        let account_type = AccountType::DashpayExternalAccount {
            index: key_wallet::ChildIndex::ZERO,
            user_identity_id: [ME; 32],
            friend_identity_id: [n; 32],
        };
        let managed = ManagedCoreFundsAccount::from_account(&key_wallet::Account {
            parent_wallet_id: Some(self.wallet.0),
            account_type,
            network: dashcore::Network::Regtest,
            account_xpub: xpub,
            is_watch_only: true,
        })
        .unwrap();
        (account_type, managed)
    }

    fn build_paying_account(&self, n: u8, xpub: ExtendedPubKey) {
        self.tear_down_paying_account(n);
        let manager = self.session.manager().unwrap();
        let wallet = self.wallet;
        let (account_type, managed) = self.paying_account(n, xpub);
        self.engine.block_on(async move {
            let wm = manager.wallet_manager_arc();
            let mut wm = wm.write().await;
            let (w, info) = wm.get_wallet_mut_and_info_mut(&wallet.0).unwrap();
            w.add_account(account_type, Some(xpub)).unwrap();
            (info.core_wallet.accounts)
                .insert_funds_bearing_account(managed)
                .unwrap();
        });
    }

    /// Contact `n`'s paying account removed, as a rotation's teardown
    /// leaves it before the rebuild: the immutable account and its pool.
    fn tear_down_paying_account(&self, n: u8) {
        let manager = self.session.manager().unwrap();
        let wallet = self.wallet;
        self.engine.block_on(async move {
            let wm = manager.wallet_manager_arc();
            let mut wm = wm.write().await;
            let (w, info) = wm.get_wallet_mut_and_info_mut(&wallet.0).unwrap();
            let key = paying_account_key(n);
            w.accounts.dashpay_external_accounts.remove(&key);
            (info.core_wallet.accounts.dashpay_external_accounts).remove(&key);
        });
    }

    /// Contact `n`'s DIP-15 address at `index` (the external account's
    /// derivation).
    fn contact_address(&self, n: u8, index: u32) -> Address {
        address_at(contact_xpub(n), index)
    }

    fn credit(&self, seed: u8, value: u64) -> OutPoint {
        self.with_wallet(move |w| async move {
            let address = w.core().next_receive_address_for_account(0).await.unwrap();
            let outpoint = OutPoint::new(Txid::from_byte_array([seed; 32]), 0);
            let txout = TxOut {
                value,
                script_pubkey: address.script_pubkey(),
            };
            let mut utxo = Utxo::new(outpoint, txout, address, 1, false);
            utxo.is_confirmed = true;
            (w.state_mut()
                .await
                .core_wallet
                .accounts
                .standard_bip44_accounts)
                .get_mut(&key_wallet::ChildIndex::ZERO)
                .expect("BIP44 account 0")
                .utxos
                .insert(outpoint, utxo);
            outpoint
        })
    }

    /// Removes a coin from key-wallet's unspent set, as when the wallet
    /// sees a transaction spend it.
    fn see_spent(&self, outpoint: OutPoint) {
        self.with_wallet(move |w| async move {
            (w.state_mut()
                .await
                .core_wallet
                .accounts
                .standard_bip44_accounts)
                .get_mut(&key_wallet::ChildIndex::ZERO)
                .expect("BIP44 account 0")
                .utxos
                .remove(&outpoint);
        });
    }

    fn grant(&self, purpose: GrantPurpose) -> String {
        (self.session.vault())
            .authorize(purpose, Some(&self.wallet.0), Credential::None)
            .unwrap()
            .id
    }

    fn spend(&self, max_duffs: u64) -> String {
        self.grant(GrantPurpose::Spend { max_duffs })
    }

    /// An approval of the payment `d` makes.
    fn approve(&self, d: &Arc<TxDraft>, max_duffs: u64) -> String {
        let payment = self.engine.block_on(d.terms()).unwrap().id;
        self.grant(GrantPurpose::Payment { max_duffs, payment })
    }

    fn pay(&self, to: u8, amount: u64) -> ContactRecipient {
        ContactRecipient {
            identity: b58(ME),
            contact: b58(to),
            amount,
            subtract_fee: false,
            note: Some("lunch".into()),
        }
    }

    fn draft(&self, to: u8) -> Arc<TxDraft> {
        let d = self.session.new_tx_draft(self.wallet).unwrap();
        d.set_contact_recipient(self.pay(to, AMOUNT)).unwrap();
        d
    }

    /// The address reserved for `to` that no broadcast handed out.
    fn reserved(&self, to: u8) -> Option<Address> {
        self.reserved_checked(to).map(|(address, _)| address)
    }

    fn reserved_checked(&self, to: u8) -> Option<(Address, bool)> {
        (self.session.platform.payments).reserved_checked(self.wallet, (id(ME), id(to)))
    }

    fn lock(&self, to: u8) -> Option<crate::platform::PaymentLock> {
        (self.session)
            .payment_lock_of(self.wallet, &b58(ME), &b58(to))
            .unwrap()
    }

    /// The wallet's `dp_payment_lock` rows, as (contact, txid).
    fn rows(&self) -> Vec<(String, String)> {
        let w = self.wallet.to_string();
        let rows = (self.engine)
            .block_on(self.session.appdb_op(move |db| db.dp_payment_locks(&w)))
            .unwrap();
        rows.into_iter().map(|r| (r.contact, r.txid)).collect()
    }

    /// app.sqlite outside the engine, to make its lock writes fail.
    fn sqlite(&self) -> rusqlite::Connection {
        rusqlite::Connection::open(self.session.data_dir().join(dw_appdb::APP_DB_FILE)).unwrap()
    }

    /// An unload and a reload of the wallet's locks.
    fn reload(&self) {
        self.session.platform.payments.forget(&self.wallet);
        self.engine
            .block_on(self.session.load_payment_locks(self.wallet));
    }

    fn resolve(&self, to: u8) -> LockResolution {
        (self.engine)
            .block_on(
                self.session
                    .resolve_payment_lock_of(self.wallet, b58(ME), b58(to)),
            )
            .unwrap()
    }
}

/// An approval of one contact's payment pays no other contact, no other
/// amount and no address, and the address it takes is not one before that.
#[test]
fn a_contacts_approval_pays_only_that_contact() {
    let f = fixture(false);
    f.credit(1, COIN);
    let d = f.draft(BOB);
    let terms = f.engine.block_on(d.terms()).unwrap();
    assert_eq!(
        terms.payees,
        [crate::PaymentPayee::Contact {
            identity: b58(ME),
            contact: b58(BOB),
        }]
    );
    let grant = f.grant(GrantPurpose::Payment {
        max_duffs: COIN,
        payment: terms.id,
    });
    let prepare = |g: &str| (f.engine).block_on(d.prepare_approved(g.to_owned(), None));
    f.establish(CAROL, false);
    f.verify_contacts();
    d.set_contact_recipient(f.pay(CAROL, AMOUNT)).unwrap();
    assert_ne!(f.engine.block_on(d.terms()).unwrap().id, terms.id);
    assert_eq!(send_failure(prepare(&grant)), SendFailure::GrantInvalid);
    d.set_contact_recipient(f.pay(BOB, AMOUNT + 1)).unwrap();
    assert_eq!(send_failure(prepare(&grant)), SendFailure::GrantInvalid);
    let elsewhere = super::test_support::pay(super::test_support::FOREIGN, AMOUNT);
    d.set_recipients(vec![elsewhere]).unwrap();
    assert_eq!(send_failure(prepare(&grant)), SendFailure::GrantInvalid);
    d.set_contact_recipient(f.pay(BOB, AMOUNT)).unwrap();
    assert_eq!(
        send_failure(prepare(&f.spend(COIN))),
        SendFailure::GrantInvalid
    );
    assert!(f.reserved(BOB).is_none() && f.reserved(CAROL).is_none());
    let paid_to = paid(&prepare(&grant).unwrap());
    assert_eq!(f.reserved(BOB).unwrap().to_string(), paid_to);
}

/// With the fee taken out of the amount, a contact gets what the review said
/// or nothing: at another fee rate the approval, or an "Accept and pay" lease
/// made from it, signs nothing and takes no address.
#[test]
fn a_contacts_approval_pays_only_the_amount_they_were_said_to_get() {
    let f = fixture(false);
    f.credit(1, COIN);
    let d = f.draft(BOB);
    let less_fee = ContactRecipient {
        subtract_fee: true,
        ..f.pay(BOB, AMOUNT)
    };
    d.set_contact_recipient(less_fee).unwrap();
    let approved = f.engine.block_on(d.terms()).unwrap();
    assert!(approved.amount < AMOUNT);
    let grant = f.approve(&d, COIN);
    let platform = f.grant(GrantPurpose::PlatformOp {
        max_duffs: 0,
        max_credits: 1_000,
    });
    let lease = (f.engine)
        .block_on(f.session.begin_lease(
            f.wallet,
            FlowKind::AcceptAndPay,
            &[platform, f.approve(&d, COIN)],
        ))
        .unwrap();
    let prepare = |g: &str| (f.engine).block_on(d.prepare_approved(g.to_owned(), None));
    d.set_fee(super::FeeMode::PerKb(super::MAX_FEE_PER_KB))
        .unwrap();
    for approval in [&grant, &lease.id_string()] {
        assert_eq!(send_failure(prepare(approval)), SendFailure::GrantInvalid);
    }
    assert!(f.reserved(BOB).is_none());
    d.set_fee(super::FeeMode::PerKb(super::RECOMMENDED_FEE_PER_KB))
        .unwrap();
    let sent = prepare(&grant).unwrap();
    assert_eq!(sent.summary().total_sent, approved.amount);
}

/// A grant that names no payment pays no contact, also where the app's own
/// check is not on the way, and neither does a lease made from one. Nothing
/// is taken, and the grant is still there.
#[test]
fn a_grant_that_names_no_payment_pays_no_contact() {
    let f = fixture(false);
    f.credit(1, COIN);
    let d = f.draft(BOB);
    let grant = f.spend(COIN);
    let lease = |grant: String, flow, purposes: &[String]| {
        let grants = [purposes, &[grant]].concat();
        (f.engine)
            .block_on(f.session.begin_lease(f.wallet, flow, &grants))
            .unwrap()
    };
    let pay = lease(f.spend(COIN), FlowKind::ContactPayment, &[]);
    let platform = f.grant(GrantPurpose::PlatformOp {
        max_duffs: 0,
        max_credits: 1_000,
    });
    let accept = lease(f.spend(COIN), FlowKind::AcceptAndPay, &[platform]);
    for unnamed in [grant.clone(), pay.id_string(), accept.id_string()] {
        assert_eq!(
            send_failure(f.engine.block_on(d.prepare(unnamed.clone()))),
            SendFailure::GrantInvalid
        );
        assert_eq!(
            send_failure(f.engine.block_on(d.prepare_checked(unnamed, None))),
            SendFailure::GrantInvalid
        );
    }
    assert!(f.reserved(BOB).is_none());
    (f.session.vault())
        .check_grant(&grant, dw_vault::GrantKind::Spend, Some(&f.wallet.0))
        .unwrap();
    (f.engine).block_on(d.prepare(f.approve(&d, COIN))).unwrap();
    assert!(f.reserved(BOB).is_some());
}

/// The prompt says that someone else's change address gets a share too.
#[test]
fn a_contact_payments_terms_name_a_foreign_change_address() {
    let f = fixture(false);
    f.credit(1, COIN);
    let d = f.draft(BOB);
    let bob = f.engine.block_on(d.terms()).unwrap().payees;
    let foreign = super::test_support::FOREIGN.to_owned();
    d.set_change(super::ChangePolicy::Address(foreign.clone()))
        .unwrap();
    let terms = f.engine.block_on(d.terms()).unwrap();
    assert_eq!(terms.most, None);
    assert_eq!(
        terms.payees,
        [&bob[..], &[crate::PaymentPayee::Address(foreign)]].concat()
    );
}

/// An approval names the contact's identity, not the name shown for it: the
/// contact loses the name to another after the approval, and it pays the
/// contact all the same, never the one who goes by that name now.
#[test]
fn an_approval_pays_the_contact_it_named_whatever_name_they_go_by() {
    let f = fixture(false);
    f.credit(1, COIN);
    show_username(&f.session, id(BOB), "bob");
    let d = f.draft(BOB);
    let terms = f.engine.block_on(d.terms()).unwrap();
    let grant = f.grant(GrantPurpose::Payment {
        max_duffs: COIN,
        payment: terms.id,
    });
    hide_username(&f.session, id(BOB));
    show_username(&f.session, id(CAROL), "bob");
    assert_eq!(f.engine.block_on(d.terms()).unwrap(), terms);

    // Carol can be paid, only not under this approval.
    f.establish(CAROL, false);
    f.verify_contacts();
    let to_carol = f.draft(CAROL);
    let carols = f.engine.block_on(to_carol.terms()).unwrap();
    assert_ne!(carols.id, terms.id);
    let other = (f.engine).block_on(to_carol.prepare_approved(grant.clone(), None));
    assert_eq!(send_failure(other), SendFailure::GrantInvalid);
    assert!(f.reserved(CAROL).is_none());

    let sent = (f.engine)
        .block_on(d.prepare_approved(grant, None))
        .unwrap();
    assert_eq!(f.reserved(BOB).unwrap().to_string(), paid(&sent));
}

/// The output paying the contact.
fn paid(p: &PreparedTx) -> String {
    let out = p.summary().outputs.iter().find(|o| !o.is_change).unwrap();
    out.address.clone().unwrap()
}

fn send_failure<T: std::fmt::Debug>(r: Result<T, EngineError>) -> SendFailure {
    match r {
        Err(EngineError::Send(f)) => f,
        other => panic!("expected a send failure, got {other:?}"),
    }
}

fn contact_error<T: std::fmt::Debug>(r: Result<T, EngineError>) -> ContactError {
    match r {
        Err(EngineError::Contact(e)) => e,
        other => panic!("expected a contact error, got {other:?}"),
    }
}

/// D2: the setter's offline checks.
#[test]
fn the_setter_validates_offline() {
    let f = fixture(false);
    let d = f.session.new_tx_draft(f.wallet).unwrap();
    let set = |to: u8, amount: u64| d.set_contact_recipient(f.pay(to, amount));
    assert!(matches!(
        contact_error(set(ME, AMOUNT)),
        ContactError::IsSelf
    ));
    assert!(matches!(
        contact_error(set(DAVE, AMOUNT)),
        ContactError::Platform(PlatformError::InvalidArgument { .. })
    ));
    assert_eq!(
        send_failure(set(BOB, 100)),
        SendFailure::DustAmount { index: 0 }
    );
    assert_eq!(
        send_failure(set(BOB, 0)),
        SendFailure::InvalidAmount { index: 0 }
    );
    let bad = d.set_contact_recipient(ContactRecipient {
        contact: "not base58!".into(),
        ..f.pay(BOB, AMOUNT)
    });
    assert!(matches!(
        contact_error(bad),
        ContactError::Platform(PlatformError::InvalidArgument { .. })
    ));
    let unknown = d.set_contact_recipient(ContactRecipient {
        identity: b58(9),
        ..f.pay(BOB, AMOUNT)
    });
    assert!(
        matches!(
            contact_error(unknown),
            ContactError::Platform(PlatformError::Identity(_))
        ),
        "an identity of another wallet"
    );
    // A pending incoming request passes the setter ("Accept and pay").
    set(CAROL, AMOUNT).unwrap();
    set(BOB, AMOUNT).unwrap();
    // `set_recipients` replaces the contact.
    d.set_recipients(vec![Recipient {
        address: f.contact_address(BOB, 7).to_string(),
        amount: AMOUNT,
        subtract_fee_from_amount: false,
        label: None,
        message: None,
    }])
    .unwrap();
    assert_eq!(d.state().contact, None);

    f.establish(DAVE, true);
    assert!(matches!(
        contact_error(set(DAVE, AMOUNT)),
        ContactError::ChannelBroken
    ));
}

/// A request that came privately cannot be accepted here (#1298), so
/// "Accept and pay" refuses it at the setter, before any grant, and the
/// payment's `prepare` refuses it the same way.
#[test]
fn accept_and_pay_refuses_a_private_request() {
    let f = fixture(false);
    f.with_me(|me| {
        let request = ContactRequest::new(id(DAVE), id(ME), 0, 0, 0, vec![1; 96], 0, 3_500_000);
        assert!(request.came_privately());
        me.apply_incoming_contact_request(request);
    });
    let private = |e| {
        matches!(
            e,
            ContactError::Ineligible {
                reason: Eligibility::PrivateRequest
            }
        )
    };
    let d = f.session.new_tx_draft(f.wallet).unwrap();
    assert!(private(contact_error(
        d.set_contact_recipient(f.pay(DAVE, AMOUNT))
    )));
    assert_eq!(d.state().contact, None);
    // A public pending request still passes.
    d.set_contact_recipient(f.pay(CAROL, AMOUNT)).unwrap();
}

/// D3/D4: the estimate's fee is the payment's; the payment pays the
/// contact's next address, counted as leaving the wallet; the note is the
/// transaction's message and the address book stays empty (D10).
#[test]
fn the_estimate_is_the_payment() {
    let f = fixture(false);
    let d = f.draft(BOB);
    let estimate = f.engine.block_on(d.estimate()).unwrap();
    let p = (f.engine)
        .block_on(d.prepare(f.approve(&d, AMOUNT + FEE_ROOM)))
        .unwrap();
    let s = p.summary();
    // The planned size, so the fee; the signed size varies with the
    // signatures' encodings.
    assert_eq!(s.fee, estimate.fee);
    assert_eq!(
        s.fee, 22_600,
        "one coin in, change out, at the recommended rate"
    );
    assert_eq!(paid(&p), f.contact_address(BOB, 0).to_string());
    let out = s.outputs.iter().find(|o| !o.is_change).unwrap();
    assert!(!out.is_mine, "a contact payment leaves the wallet");
    assert_eq!(s.total_debit, AMOUNT + s.fee);

    let seam = Seam::install(&d, Net::Accept);
    f.engine.block_on(d.broadcast(Arc::clone(&p))).unwrap();
    assert_eq!(seam.entered.load(Ordering::SeqCst), 1);
    // The wallet sees its coin spent; another funds the next payment.
    f.see_spent(s.inputs[0].outpoint);
    f.credit(2, COIN);
    let (w, txid, address) = (f.wallet.to_string(), s.txid.clone(), paid(&p));
    let (message, book) = f
        .engine
        .block_on(
            f.session
                .appdb_op(move |db| Ok((db.tx_message(&w, &txid)?, db.book_entry(&w, &address)?))),
        )
        .unwrap();
    assert_eq!(message.as_deref(), Some("lunch"));
    assert!(book.is_none(), "no address-book entry for a DIP-15 address");
    // Sent: the next payment pays the next address.
    let p = (f.engine)
        .block_on(d.prepare(f.approve(&d, AMOUNT + FEE_ROOM)))
        .unwrap();
    assert_eq!(paid(&p), f.contact_address(BOB, 1).to_string());
}

/// D4: a refusal before the reservation consumes no address: a grant too
/// small, one of another purpose, a pending request.
#[test]
fn a_refusal_before_the_reservation_takes_no_address() {
    let f = fixture(false);
    let d = f.draft(BOB);
    assert!(matches!(
        send_failure(f.engine.block_on(d.prepare(f.approve(&d, AMOUNT)))),
        SendFailure::GrantExceeded { .. }
    ));
    let platform = f.grant(GrantPurpose::PlatformOp {
        max_duffs: COIN,
        max_credits: 0,
    });
    assert_eq!(
        send_failure(f.engine.block_on(d.prepare(platform))),
        SendFailure::GrantInvalid
    );
    let carol = f.draft(CAROL);
    assert!(matches!(
        contact_error(f.engine.block_on(carol.prepare(f.approve(&carol, COIN)))),
        ContactError::Ineligible {
            reason: Eligibility::PendingIncoming
        }
    ));
    assert!(f.reserved(BOB).is_none());
    // A new draft gets the first address: none was taken.
    let p = (f.engine)
        .block_on(
            f.draft(BOB)
                .prepare(f.approve(&f.draft(BOB), AMOUNT + FEE_ROOM)),
        )
        .unwrap();
    assert_eq!(paid(&p), f.contact_address(BOB, 0).to_string());
}

/// D7: `send.no_peers` releases the payment; a re-prepare with a new grant
/// pays the same address. A second payment of the draft prepared before
/// the first went out is spent once the first took the address.
#[test]
fn a_no_peers_re_prepare_reuses_the_address() {
    let f = fixture(false);
    let d = f.draft(BOB);
    let seam = Seam::install(&d, Net::NoPeers);
    let first = (f.engine)
        .block_on(d.prepare(f.approve(&d, AMOUNT + FEE_ROOM)))
        .unwrap();
    assert_eq!(
        send_failure(f.engine.block_on(d.broadcast(Arc::clone(&first)))),
        SendFailure::NoPeers
    );
    let again = (f.engine)
        .block_on(d.prepare(f.approve(&d, AMOUNT + FEE_ROOM)))
        .unwrap();
    assert_eq!(paid(&again), paid(&first));
    assert_eq!(paid(&again), f.contact_address(BOB, 0).to_string());

    f.credit(2, COIN);
    let twin = (f.engine)
        .block_on(d.prepare(f.approve(&d, AMOUNT + FEE_ROOM)))
        .unwrap();
    assert_eq!(paid(&twin), paid(&again));
    seam.set(Net::Accept);
    assert!(f.rows().is_empty(), "definitely unsent: no row");
    f.engine.block_on(d.broadcast(again)).unwrap();
    assert_eq!(
        send_failure(f.engine.block_on(d.broadcast(twin))),
        SendFailure::PreparedTxSpent,
        "an address goes out once"
    );
}

/// m1 §2.7.1: a fee grown past the authorized cap is `send.grant_exceeded`.
#[test]
fn a_grown_fee_is_grant_exceeded() {
    let f = fixture(false);
    let d = f.draft(BOB);
    let estimate = f.engine.block_on(d.estimate()).unwrap();
    let cap = AMOUNT + estimate.fee;
    d.set_fee(FeeMode::PerKb(500_000)).unwrap();
    assert!(matches!(
        send_failure(f.engine.block_on(d.prepare(f.approve(&d, cap)))),
        SendFailure::GrantExceeded { max_duffs, .. } if max_duffs == cap
    ));
    assert!(f.reserved(BOB).is_none());
}

/// D8/D9: an unknown outcome locks the contact, in memory and on disk;
/// every new payment to it is refused; a repeat broadcast of the locking
/// transaction proceeds and its acceptance clears the lock.
#[test]
fn an_unknown_outcome_locks_the_contact() {
    let f = fixture(false);
    let d = f.draft(BOB);
    let seam = Seam::install(&d, Net::Unconfirmed);
    let p = (f.engine)
        .block_on(d.prepare(f.approve(&d, AMOUNT + FEE_ROOM)))
        .unwrap();
    let txid = p.summary().txid.clone();
    assert!(matches!(
        send_failure(f.engine.block_on(d.broadcast(Arc::clone(&p)))),
        SendFailure::BroadcastUnknown { .. }
    ));
    assert_eq!(f.lock(BOB).unwrap().txid, txid);
    assert!(f.reserved(BOB).is_none(), "the address may be out");
    let locked =
        |r| matches!(contact_error(r), ContactError::PaymentLocked { txid: t } if t == txid);
    assert!(locked(
        f.session
            .new_tx_draft(f.wallet)
            .unwrap()
            .set_contact_recipient(f.pay(BOB, AMOUNT))
    ));
    assert!(locked(f.engine.block_on(d.estimate()).map(|_| ())));
    assert!(locked(
        f.engine
            .block_on(d.prepare(f.approve(&d, AMOUNT + FEE_ROOM)))
            .map(|_| ())
    ));
    // Other contacts are not locked.
    f.establish(DAVE, false);
    f.draft(DAVE);
    // On disk: a reload keeps it.
    f.session.platform.payments.forget(&f.wallet);
    assert!(f.lock(BOB).is_none());
    f.engine.block_on(f.session.load_payment_locks(f.wallet));
    assert_eq!(f.lock(BOB).unwrap().txid, txid);
    // No evidence either way.
    assert_eq!(f.resolve(BOB), LockResolution::Unknown);
    assert!(f.lock(BOB).is_some());

    seam.set(Net::Accept);
    f.engine.block_on(d.broadcast(p)).unwrap();
    assert!(f.lock(BOB).is_none());
    assert!(f.rows().is_empty());
}

/// D9: the fence's word settles a lock: a sighting is `Sent`.
#[test]
fn resolve_reads_the_fence() {
    let f = fixture(false);
    let d = f.draft(BOB);
    Seam::install(&d, Net::Unconfirmed);
    let p = (f.engine)
        .block_on(d.prepare(f.approve(&d, AMOUNT + FEE_ROOM)))
        .unwrap();
    let txid = p.summary().txid.clone();
    let _ = f.engine.block_on(d.broadcast(p));
    let artifact = ArtifactId::parse(&txid).unwrap();
    assert_eq!(
        f.session.leases.dispatch_status(f.wallet, artifact),
        Some(DispatchState::MaybeSent)
    );
    f.session.leases.note_seen(f.wallet, artifact);
    assert_eq!(f.resolve(BOB), LockResolution::Sent);
    assert!(f.lock(BOB).is_none());
    assert!(matches!(
        f.engine.block_on(
            f.session
                .resolve_payment_lock_of(f.wallet, b58(ME), b58(BOB))
        ),
        Err(ContactError::Platform(
            PlatformError::InvalidArgument { .. }
        ))
    ));
}

/// D20: while one payment's first broadcast is under way, no other
/// payment to the contact starts: a second payment prepared before it (the
/// same reserved address) is refused, and so is a new one; the first's
/// unknown outcome then locks the contact behind it.
#[test]
fn a_payment_under_way_holds_the_contact() {
    let f = fixture(false);
    let d = f.draft(BOB);
    let seam = Seam::install(&d, Net::Hold);
    let p = (f.engine)
        .block_on(d.prepare(f.approve(&d, AMOUNT + FEE_ROOM)))
        .unwrap();
    let txid = p.summary().txid.clone();
    f.credit(2, COIN);
    let other = f.draft(BOB);
    let twin_seam = Seam::install(&other, Net::Accept);
    let twin = (f.engine)
        .block_on(other.prepare(f.approve(&other, AMOUNT + FEE_ROOM)))
        .unwrap();
    assert_eq!(paid(&twin), paid(&p), "one reserved address per contact");

    let broadcast = f.session.rt.spawn({
        let (d, p) = (Arc::clone(&d), Arc::clone(&p));
        async move { d.broadcast(p).await }
    });
    wait_until(|| seam.entered.load(Ordering::SeqCst) > 0);
    let held = |r| matches!(contact_error(r), ContactError::PaymentLocked { txid: t } if t == txid);
    assert!(held(
        f.engine
            .block_on(other.broadcast(Arc::clone(&twin)))
            .map(|_| ())
    ));
    assert!(held(
        f.session
            .new_tx_draft(f.wallet)
            .unwrap()
            .set_contact_recipient(f.pay(BOB, AMOUNT))
    ));
    assert!(f.lock(BOB).is_none(), "under way, not locked");

    seam.gate.notify_one();
    let outcome = f.engine.block_on(broadcast).unwrap();
    assert!(matches!(
        send_failure(outcome),
        SendFailure::BroadcastUnknown { .. }
    ));
    assert_eq!(f.lock(BOB).unwrap().txid, txid);
    assert!(held(f.engine.block_on(other.broadcast(twin)).map(|_| ())));
    assert_eq!(twin_seam.entered.load(Ordering::SeqCst), 0);
}

/// D9/D20: the lock keeps its payment's inputs on disk, so after a restart
/// that lost the wallet's record of the payment, a ChainLocked spend of
/// one of them still proves it unsent.
#[test]
fn a_conflict_proves_a_lock_unsent_after_a_restart() {
    use key_wallet::account::StandardAccountType;
    use key_wallet::managed_account::transaction_record::{
        TransactionDirection, TransactionRecord,
    };
    use key_wallet::transaction_checking::{BlockInfo, TransactionContext, TransactionType};

    let f = fixture(false);
    let d = f.draft(BOB);
    Seam::install(&d, Net::Unconfirmed);
    let p = (f.engine)
        .block_on(d.prepare(f.approve(&d, AMOUNT + FEE_ROOM)))
        .unwrap();
    let coin = p.summary().inputs[0].outpoint;
    let _ = f.engine.block_on(d.broadcast(Arc::clone(&p)));
    assert!(f.lock(BOB).is_some());
    drop((d, p));

    f.session.platform.payments.restart();
    f.engine.block_on(f.session.load_payment_locks(f.wallet));
    assert!(f.lock(BOB).is_some());
    assert_eq!(f.resolve(BOB), LockResolution::Unknown);

    let conflict = Transaction {
        version: 2,
        lock_time: 7,
        input: vec![dashcore::TxIn {
            previous_output: coin,
            ..Default::default()
        }],
        output: Vec::new(),
        special_transaction_payload: None,
    };
    let block = BlockInfo::new(2, dashcore::BlockHash::all_zeros(), 0);
    let record = TransactionRecord::new(
        conflict,
        AccountType::Standard {
            index: key_wallet::ChildIndex::ZERO,
            standard_account_type: StandardAccountType::BIP44Account,
        },
        TransactionContext::InChainLockedBlock(block),
        TransactionType::Standard,
        TransactionDirection::Internal,
        Vec::new(),
        Vec::new(),
        0,
    );
    (f.session.hub.history).with_wallet(f.wallet, |h| h.upsert(&record, None));
    assert_eq!(f.resolve(BOB), LockResolution::NotSent);
    assert!(f.lock(BOB).is_none());
}

/// D23 (Sol r1): the payment's row is written before its hand-off. A
/// restart while the outcome is awaited finds the contact locked; so does
/// an unload and reload after the outcome's own lock write failed.
#[test]
fn a_restart_after_the_hand_off_finds_the_contact_locked() {
    let f = fixture(false);
    let d = f.draft(BOB);
    let seam = Seam::install(&d, Net::Hold);
    let p = (f.engine)
        .block_on(d.prepare(f.approve(&d, AMOUNT + FEE_ROOM)))
        .unwrap();
    let txid = p.summary().txid.clone();
    let broadcast = f.session.rt.spawn({
        let (d, p) = (Arc::clone(&d), Arc::clone(&p));
        async move { d.broadcast(p).await }
    });
    wait_until(|| seam.entered.load(Ordering::SeqCst) > 0);
    assert_eq!(f.rows(), vec![(b58(BOB), txid.clone())]);
    f.session.platform.payments.restart();
    f.engine.block_on(f.session.load_payment_locks(f.wallet));
    assert_eq!(f.lock(BOB).unwrap().txid, txid, "no outcome: still locked");

    let sqlite = f.sqlite();
    sqlite.execute_batch(FAIL_LOCK_WRITES).unwrap();
    seam.gate.notify_one();
    assert!(matches!(
        send_failure(f.engine.block_on(broadcast).unwrap()),
        SendFailure::BroadcastUnknown { .. }
    ));
    f.reload();
    assert_eq!(f.lock(BOB).unwrap().txid, txid);
    assert!(matches!(
        contact_error(f.session.new_tx_draft(f.wallet).unwrap().set_contact_recipient(f.pay(BOB, AMOUNT))),
        ContactError::PaymentLocked { txid: t } if t == txid
    ));
    sqlite.execute_batch(DROP_FAIL_LOCK_WRITES).unwrap();
}

/// D23 (Sol r1): when the payment's row cannot be written nothing is
/// handed off: the payment stays `Pending` with its address and no row or
/// lock, and once app.sqlite works the same payment goes out.
#[test]
fn a_failed_record_refuses_the_hand_off() {
    let f = fixture(false);
    let d = f.draft(BOB);
    let seam = Seam::install(&d, Net::Accept);
    let p = (f.engine)
        .block_on(d.prepare(f.approve(&d, AMOUNT + FEE_ROOM)))
        .unwrap();
    let sqlite = f.sqlite();
    sqlite.execute_batch(FAIL_LOCK_WRITES).unwrap();
    let refused = f.engine.block_on(d.broadcast(Arc::clone(&p)));
    assert!(
        matches!(refused, Err(EngineError::Storage(_))),
        "{refused:?}"
    );
    assert_eq!(seam.entered.load(Ordering::SeqCst), 0);
    assert_eq!(f.reserved(BOB).map(|a| a.to_string()), Some(paid(&p)));
    // What a reload would read: nothing went out, nothing locks.
    assert!(f.rows().is_empty());
    assert!(f.lock(BOB).is_none());

    sqlite.execute_batch(DROP_FAIL_LOCK_WRITES).unwrap();
    f.engine.block_on(d.broadcast(p)).unwrap();
    assert_eq!(seam.entered.load(Ordering::SeqCst), 1);
    assert!(f.lock(BOB).is_none());
    assert!(f.rows().is_empty());
}

/// D23: the row on disk is what holds a contact at the hand-off, even when
/// memory lost the lock (a load that could not read it).
#[test]
fn a_row_on_disk_holds_the_contact_at_the_hand_off() {
    let f = fixture(false);
    let d = f.draft(BOB);
    let seam = Seam::install(&d, Net::Accept);
    let p = (f.engine)
        .block_on(d.prepare(f.approve(&d, AMOUNT + FEE_ROOM)))
        .unwrap();
    let held = "11".repeat(32);
    let (w, row) = (
        f.wallet.to_string(),
        dw_appdb::DpPaymentLockRow {
            identity: b58(ME),
            contact: b58(BOB),
            txid: held.clone(),
            since: 1,
            inputs: String::new(),
        },
    );
    (f.engine)
        .block_on(
            f.session
                .appdb_op(move |db| db.set_dp_payment_lock(&w, &row)),
        )
        .unwrap();
    assert!(matches!(
        contact_error(f.engine.block_on(d.broadcast(Arc::clone(&p)))),
        ContactError::PaymentLocked { txid } if txid == held
    ));
    assert_eq!(seam.entered.load(Ordering::SeqCst), 0);
    assert_eq!(
        f.rows(),
        vec![(b58(BOB), held.clone())],
        "the other payment's row stays"
    );
    assert_eq!(f.reserved(BOB).map(|a| a.to_string()), Some(paid(&p)));
    // The row is the contact's lock in memory again, so it can be settled.
    assert_eq!(f.lock(BOB).unwrap().txid, held);
    assert_eq!(f.resolve(BOB), LockResolution::Unknown);
}

/// D23/D27: the hand-off waits for the payment's synced row: while that
/// write is held, nothing reaches a peer.
#[test]
fn a_held_record_holds_the_hand_off() {
    let f = fixture(false);
    let d = f.draft(BOB);
    let seam = Seam::install(&d, Net::Accept);
    let p = (f.engine)
        .block_on(d.prepare(f.approve(&d, AMOUNT + FEE_ROOM)))
        .unwrap();
    let pause = Arc::new(crate::coins::TestPause::default());
    let broadcast = f
        .session
        .rt
        .spawn(crate::coins::HOLD_APPDB_JOB.scope(Arc::clone(&pause), {
            let (d, p) = (Arc::clone(&d), Arc::clone(&p));
            async move { d.broadcast_inner(p).await }
        }));
    wait_until(|| pause.reached.load(Ordering::SeqCst));
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert_eq!(
        seam.entered.load(Ordering::SeqCst),
        0,
        "no hand-off before the row"
    );
    assert!(f.rows().is_empty());
    pause.release.notify_one();
    f.engine.block_on(broadcast).unwrap().unwrap();
    assert_eq!(seam.entered.load(Ordering::SeqCst), 1);
    assert!(f.rows().is_empty(), "accepted: the row went");
}

/// D9/D23: a load settles a loaded lock on positive evidence, here the
/// fence's `Sent` (as for a payment whose own settlement was skipped, its
/// wallet unloaded meanwhile), and keeps one with none.
#[test]
fn a_load_settles_a_lock_on_the_evidence() {
    let f = fixture(false);
    let d = f.draft(BOB);
    Seam::install(&d, Net::Unconfirmed);
    let p = (f.engine)
        .block_on(d.prepare(f.approve(&d, AMOUNT + FEE_ROOM)))
        .unwrap();
    let txid = p.summary().txid.clone();
    let _ = f.engine.block_on(d.broadcast(p));
    f.reload();
    assert_eq!(f.lock(BOB).unwrap().txid, txid, "no evidence: kept");
    f.session
        .leases
        .note_seen(f.wallet, ArtifactId::parse(&txid).unwrap());
    f.reload();
    assert!(f.lock(BOB).is_none());
    assert!(f.rows().is_empty());
}

/// D24 (Sol r1): a repeat broadcast of the same payment, started while the
/// first attempt's settlement is held, waits for it: nothing is handed
/// off meanwhile, and its acceptance then leaves neither a lock nor a row.
#[test]
fn a_repeat_waits_for_the_settlement_before_it() {
    let f = fixture(false);
    let d = f.draft(BOB);
    let seam = Seam::install(&d, Net::Unconfirmed);
    let p = (f.engine)
        .block_on(d.prepare(f.approve(&d, AMOUNT + FEE_ROOM)))
        .unwrap();
    let pause = Arc::new(crate::coins::TestPause::default());
    (f.session.platform.payments).pause_settle(Arc::clone(&pause));
    let spawn = || {
        let (d, p) = (Arc::clone(&d), Arc::clone(&p));
        f.session.rt.spawn(async move { d.broadcast(p).await })
    };
    let first = spawn();
    wait_until(|| pause.reached.load(Ordering::SeqCst));
    seam.set(Net::Accept);
    let repeat = spawn();
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(!repeat.is_finished(), "the repeat waits for the settlement");
    assert_eq!(seam.entered.load(Ordering::SeqCst), 1);

    pause.release.notify_one();
    assert!(matches!(
        send_failure(f.engine.block_on(first).unwrap()),
        SendFailure::BroadcastUnknown { .. }
    ));
    f.engine.block_on(repeat).unwrap().unwrap();
    assert_eq!(seam.entered.load(Ordering::SeqCst), 2);
    assert!(f.lock(BOB).is_none(), "accepted: no lock in memory");
    assert!(f.rows().is_empty(), "nor on disk");
}

/// D27 (Sol r2): the row is synced before the hand-off. A failure of the
/// synced commit alone (a trigger that refuses only a commit under
/// `synchronous=FULL`, as a failed sync refuses it) refuses the hand-off:
/// no peer gets the bytes. Were the row written unsynced, the trigger would
/// let it pass and the payment would go out.
#[test]
fn a_failed_sync_refuses_the_hand_off() {
    let f = fixture(false);
    let d = f.draft(BOB);
    let seam = Seam::install(&d, Net::Accept);
    let p = (f.engine)
        .block_on(d.prepare(f.approve(&d, AMOUNT + FEE_ROOM)))
        .unwrap();
    let sqlite = f.sqlite();
    sqlite
        .execute_batch(
            "CREATE TRIGGER fail_sync BEFORE INSERT ON dp_payment_lock BEGIN \
             SELECT RAISE(FAIL, 'injected sync failure') \
             WHERE (SELECT synchronous FROM pragma_synchronous) >= 2; END;",
        )
        .unwrap();
    let refused = f.engine.block_on(d.broadcast(Arc::clone(&p)));
    assert!(
        matches!(refused, Err(EngineError::Storage(_))),
        "{refused:?}"
    );
    assert_eq!(
        seam.entered.load(Ordering::SeqCst),
        0,
        "no peer got the bytes"
    );
    assert!(f.rows().is_empty());
    assert!(f.lock(BOB).is_none());
    assert_eq!(f.reserved(BOB).map(|a| a.to_string()), Some(paid(&p)));

    sqlite.execute_batch("DROP TRIGGER fail_sync;").unwrap();
    f.engine.block_on(d.broadcast(p)).unwrap();
    assert_eq!(seam.entered.load(Ordering::SeqCst), 1);
}

/// Makes every write of a `dp_payment_lock` row fail.
const FAIL_LOCK_WRITES: &str = "\
    CREATE TRIGGER fail_lock_insert BEFORE INSERT ON dp_payment_lock \
    BEGIN SELECT RAISE(FAIL, 'injected lock write failure'); END; \
    CREATE TRIGGER fail_lock_update BEFORE UPDATE ON dp_payment_lock \
    BEGIN SELECT RAISE(FAIL, 'injected lock write failure'); END;";
const DROP_FAIL_LOCK_WRITES: &str = "DROP TRIGGER fail_lock_insert; DROP TRIGGER fail_lock_update;";

fn wait_until(mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < std::time::Duration::from_secs(30));
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// D12: the CoinJoin source applies to a contact payment (the wallet has
/// no fully mixed coins here), and subtract-fee pays the fee from the
/// amount, the cap still `amount`.
#[test]
fn coin_sources_and_subtract_fee_apply() {
    let f = fixture(false);
    let d = f.draft(BOB);
    d.set_source(CoinSource::FullyMixedOnly).unwrap();
    assert!(matches!(
        send_failure(f.engine.block_on(d.estimate())),
        SendFailure::InsufficientMixedFunds { available: 0 }
    ));
    d.set_source(CoinSource::Any).unwrap();
    d.set_contact_recipient(ContactRecipient {
        subtract_fee: true,
        ..f.pay(BOB, AMOUNT)
    })
    .unwrap();
    let p = f.engine.block_on(d.prepare(f.approve(&d, AMOUNT))).unwrap();
    assert_eq!(p.summary().total_debit, AMOUNT);
    assert_eq!(p.summary().total_sent, AMOUNT - p.summary().fee);
}

/// D14: "Accept and pay" under one `AcceptAndPay` lease: refused before
/// the accept, with nothing charged or reserved; once the accept
/// established the contact, the same lease pays it.
#[test]
fn accept_and_pay_spends_only_after_the_accept() {
    let f = fixture(false);
    let d = f.draft(CAROL);
    let lease = (f.engine)
        .block_on(f.session.begin_lease(
            f.wallet,
            FlowKind::AcceptAndPay,
            &[
                f.grant(GrantPurpose::PlatformOp {
                    max_duffs: 0,
                    max_credits: 1_000,
                }),
                f.approve(&d, AMOUNT + FEE_ROOM),
            ],
        ))
        .unwrap();
    assert!(matches!(
        contact_error(f.engine.block_on(d.prepare(lease.id_string()))),
        ContactError::Ineligible {
            reason: Eligibility::PendingIncoming
        }
    ));
    assert!(f.reserved(CAROL).is_none());
    // The accept, as the library leaves it.
    f.establish(CAROL, false);
    f.verify_contacts();
    let p = f.engine.block_on(d.prepare(lease.id_string())).unwrap();
    assert_eq!(paid(&p), f.contact_address(CAROL, 0).to_string());
    Seam::install(&d, Net::Accept);
    f.engine.block_on(d.broadcast(p)).unwrap();

    // Another flow's lease cannot pay a contact.
    let send = (f.engine)
        .block_on(f.session.begin_lease(
            f.wallet,
            FlowKind::Registration,
            &[f.grant(GrantPurpose::PlatformOp {
                max_duffs: COIN,
                max_credits: 0,
            })],
        ))
        .unwrap();
    assert_eq!(
        send_failure(f.engine.block_on(f.draft(BOB).prepare(send.id_string()))),
        SendFailure::GrantInvalid
    );
}

/// D5/D15: a lock before the hand-off cancels the payment (the one-payment
/// lease is revoked); its address stays reserved, so the payment made
/// after an unlock pays it.
#[test]
fn a_lock_before_the_hand_off_cancels() {
    let f = fixture(true);
    let d = f.draft(BOB);
    let seam = Seam::install(&d, Net::Accept);
    let p = (f.engine)
        .block_on(d.prepare(f.approve(&d, AMOUNT + FEE_ROOM)))
        .unwrap();
    let address = paid(&p);
    f.session.lock_vault_sync().unwrap();
    assert_eq!(
        send_failure(f.engine.block_on(d.broadcast(p))),
        SendFailure::Cancelled
    );
    assert_eq!(seam.entered.load(Ordering::SeqCst), 0);
    assert!(f.lock(BOB).is_none(), "definitely unsent: no lock");
    assert!(f.rows().is_empty(), "nor a row");
    assert_eq!(f.reserved(BOB).map(|a| a.to_string()), Some(address));
    // Locked: refused before any grant is looked at.
    assert_eq!(
        send_failure(f.engine.block_on(d.prepare("g".into()))),
        SendFailure::VaultLocked
    );
}

/// T2 on the testnet fixture (`DW_DP301_TESTNET_FIXTURE`, wallets A and B,
/// established contacts), both restored from their phrases. The first run
/// pays B as A's contact (100,000 duffs): estimate, a `Spend` grant of
/// amount plus fee, prepare, abandon, prepare again with a new grant (the
/// same address), then broadcast; the txid is recorded in `DP3-01.json`
/// before the broadcast. Every run then checks that A sent it and B
/// received it, and that no lock stands.
#[test]
#[ignore = "public testnet; set DW_DP301_TESTNET_FIXTURE"]
fn t2_testnet_pays_a_contact() {
    use crate::{HistoryFilter, HistoryQuery, HistorySort};

    const PAY: u64 = 100_000;
    let fixture = std::path::PathBuf::from(
        std::env::var("DW_DP301_TESTNET_FIXTURE").expect("DW_DP301_TESTNET_FIXTURE"),
    );
    let meta: serde_json::Value =
        serde_json::from_slice(&std::fs::read(fixture.join("fixture.json")).unwrap()).unwrap();
    let birth = meta["funding"]["birth_height_hint"].as_u64().unwrap() as u32;
    let identity = |w: &str| meta[w]["identity_id"].as_str().unwrap().to_owned();
    let (a_id, b_id) = (identity("A"), identity("B"));
    let record = fixture.join("DP3-01.json");

    let dir = dw_testutil::private_tempdir();
    let engine = Engine::new(
        EngineConfig {
            data_root: dir.path().join("data"),
            worker_threads: Some(4),
            vault: VaultConfig {
                kdf: KdfPolicy::Fixed(KdfParams::TEST),
                os_store: Arc::new(MemoryOsStore::new()),
                ..VaultConfig::default()
            },
        },
        Arc::new(NullSink),
    )
    .unwrap();
    let s = engine
        .block_on(engine.open_network(DashNetwork::Testnet, crate::SessionOptions::default()))
        .unwrap();
    engine.block_on(s.vault_op(|v| v.create(None))).unwrap();
    let import = |w: &str| {
        let phrase = std::fs::read_to_string(fixture.join(format!("{w}.mnemonic"))).unwrap();
        engine
            .block_on(s.import_wallet(
                Zeroizing::new(phrase.trim().as_bytes().to_vec()),
                Zeroizing::new(Vec::new()),
                ImportOptions {
                    birth_height: Some(birth),
                    ..ImportOptions::default()
                },
            ))
            .unwrap()
    };
    let t0 = Instant::now();
    let (a, b) = (import("A"), import("B"));
    engine.block_on(s.start_spv()).unwrap();
    let wait = |what: &str, secs: u64, done: &mut dyn FnMut() -> bool| {
        let deadline = Instant::now() + Duration::from_secs(secs);
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_secs(1));
        }
        eprintln!("{what} after {:?}", t0.elapsed());
    };
    wait("the wallets at the tip", 3600, &mut || {
        let snap = s.sync_snapshot().unwrap();
        snap.caught_up
            && snap.tip_height.is_some_and(|tip| {
                [a, b]
                    .iter()
                    .all(|w| s.wallet_scan_height(w).is_some_and(|h| h >= tip))
            })
    });
    wait("B as A's contact, its channel ready", 900, &mut || {
        let detail = s.dashpay(a).contact(a_id.clone(), b_id.clone());
        detail.ok().flatten().is_some_and(|d| {
            d.summary.relation == crate::platform::Relation::Contact
                && d.summary.channel == crate::platform::ChannelState::Ready
        })
    });
    let row = |w: WalletId, txid: &str| {
        let q = HistoryQuery {
            filter: HistoryFilter::default(),
            sort: HistorySort::NewestFirst,
            cursor: None,
            limit: 500,
        };
        let page = engine.block_on(s.history_page(w, q)).unwrap();
        page.records.into_iter().find(|r| r.txid == txid)
    };
    let grant = |draft: &Arc<TxDraft>, max_duffs: u64| {
        let payment = engine.block_on(draft.terms()).unwrap().id;
        (s.vault())
            .authorize(
                GrantPurpose::Payment { max_duffs, payment },
                Some(&a.0),
                Credential::None,
            )
            .unwrap()
            .id
    };

    let sent = match std::fs::read(&record) {
        Ok(bytes) => {
            let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            let txid = json["sent_txid"].as_str().unwrap().to_owned();
            let broadcast = json["broadcast"].as_str().unwrap_or_default();
            assert!(
                !broadcast.starts_with("failed"),
                "{txid} was refused ({broadcast}); delete {} to pay again",
                record.display()
            );
            txid
        }
        Err(_) => {
            let draft = s.new_tx_draft(a).unwrap();
            draft
                .set_contact_recipient(ContactRecipient {
                    identity: a_id.clone(),
                    contact: b_id.clone(),
                    amount: PAY,
                    subtract_fee: false,
                    note: Some("DP3-01 T2".into()),
                })
                .unwrap();
            let estimate = engine.block_on(draft.estimate()).unwrap();
            let cap = PAY + estimate.fee;
            let first = engine.block_on(draft.prepare(grant(&draft, cap))).unwrap();
            assert_eq!(first.summary().fee, estimate.fee, "same-size estimate");
            let address = paid(&first);
            engine.block_on(draft.abandon(first)).unwrap();
            let prepared = engine.block_on(draft.prepare(grant(&draft, cap))).unwrap();
            assert_eq!(paid(&prepared), address, "a re-prepare reuses the address");
            let txid = prepared.summary().txid.clone();
            eprintln!("A pays B's DashPay address {address} in {txid}");
            // Recorded first, and only by one run: a rerun after an unknown
            // outcome never pays twice.
            let write = |broadcast: &str, new: bool| {
                let json = serde_json::json!({
                    "sent_txid": txid, "duffs": PAY, "fee": estimate.fee, "from": "A", "to": "B",
                    "address": address, "broadcast": broadcast,
                });
                let mut file = (std::fs::OpenOptions::new().write(true).truncate(true))
                    .create_new(new)
                    .open(&record)
                    .unwrap();
                std::io::Write::write_all(&mut file, &serde_json::to_vec_pretty(&json).unwrap())
                    .unwrap();
            };
            write("pending", true);
            match engine.block_on(draft.broadcast(prepared)) {
                Ok(_) => write("accepted", false),
                Err(EngineError::Send(SendFailure::BroadcastUnknown { reason })) => {
                    write(&format!("unknown: {reason}"), false);
                    let lock = s.dashpay(a).payment_lock(a_id.clone(), b_id.clone());
                    assert_eq!(lock.unwrap().map(|l| l.txid), Some(txid.clone()));
                }
                Err(e) => {
                    write(&format!("failed: {e}"), false);
                    panic!("the payment was refused: {e}");
                }
            }
            txid
        }
    };
    wait("A's payment to B in A's history", 1800, &mut || {
        row(a, &sent).is_some()
    });
    let mut got = None;
    wait("A's payment in B's history", 1800, &mut || {
        got = row(b, &sent);
        got.is_some()
    });
    assert_eq!(got.unwrap().amount, i64::try_from(PAY).unwrap());
    // Settled: the evidence clears any lock an unknown outcome set.
    let dp = s.dashpay(a);
    if dp
        .payment_lock(a_id.clone(), b_id.clone())
        .unwrap()
        .is_some()
    {
        let resolved = engine.block_on(dp.resolve_payment_lock(a_id.clone(), b_id.clone()));
        eprintln!("resolve_payment_lock: {resolved:?}");
    }
    wait("no lock on B", 1800, &mut || {
        dp.payment_lock(a_id.clone(), b_id.clone())
            .unwrap()
            .is_none()
            || engine
                .block_on(dp.resolve_payment_lock(a_id.clone(), b_id.clone()))
                .is_ok_and(|r| r != LockResolution::Unknown)
    });
    // A new payment to B estimates (nothing locks it).
    let next = s.new_tx_draft(a).unwrap();
    next.set_contact_recipient(ContactRecipient {
        identity: a_id,
        contact: b_id,
        amount: PAY,
        subtract_fee: false,
        note: None,
    })
    .unwrap();
    engine.block_on(next.estimate()).unwrap();
    eprintln!("T2 done: {sent}");
    engine.block_on(engine.shutdown()).unwrap();
}

// DP3-04: the money-move trust gate (`platform/money_gate.rs`) in
// `prepare`, with the fallback latch set and Platform faked.

use key_wallet::managed_account::managed_account_trait::ManagedAccountTrait;
use platform_wallet::ManagedIdentity;
use platform_wallet::changeset::{
    AccountAddressPoolEntry, AccountRegistrationEntry, ContactChangeSet, PendingContactCrypto,
    PendingContactCryptoOp, PlatformWalletChangeSet, PlatformWalletPersistence,
    SentContactRequestKey,
};
use platform_wallet::wallet::identity::{ContactProfileEntry, DashPayProfile};

use crate::platform::money_gate::{Point, Refusal, Subject};
use crate::platform::money_gate_tests::{
    FakePlatform, Proof, gate_session, gate_session_unlatched, hide_username, show_username,
    shown_username, verify_username,
};
use crate::platform::trust::TrustMode;

impl Fixture {
    /// The latch set, the provider in `mode`, and a Platform that holds
    /// Bob's two requests as the library does, its proofs `proof`.
    fn gated(&self, mode: TrustMode, proof: Proof) -> Arc<FakePlatform> {
        self.unverify();
        let platform = FakePlatform::new(proof);
        platform.answer_requests(vec![
            request(ME, BOB, 1_000_000),
            request(BOB, ME, 2_000_000),
        ]);
        gate_session(&self.session, mode, Arc::clone(&platform));
        platform
    }

    /// `prepare` of `d` under a fresh grant for it.
    fn prepare(&self, d: &Arc<TxDraft>) -> Result<Arc<PreparedTx>, EngineError> {
        (self.engine).block_on(d.prepare(self.approve(d, AMOUNT + FEE_ROOM)))
    }

    /// [`Self::prepare`] on the runtime, to race it.
    fn spawn_prepare(&self, d: &Arc<TxDraft>) -> tokio::task::JoinHandle<Result<(), EngineError>> {
        let (d, grant) = (Arc::clone(d), self.approve(d, AMOUNT + FEE_ROOM));
        self.session
            .rt
            .spawn(async move { d.prepare(grant).await.map(|_| ()) })
    }

    /// `prepare` of `d`, held at `point` while Bob's request is replaced.
    fn prepare_replacing_bob_at(&self, d: &Arc<TxDraft>, point: Point) -> Result<(), EngineError> {
        self.prepare_held_at(d, point, || self.replace_bobs_request(2_500_000))
    }

    /// `prepare` of `d`, held at `point` while `meanwhile` runs.
    fn prepare_held_at(
        &self,
        d: &Arc<TxDraft>,
        point: Point,
        meanwhile: impl FnOnce(),
    ) -> Result<(), EngineError> {
        let pause = Arc::new(crate::coins::TestPause::default());
        (self.session.platform.money_gate).pause_at(point, Arc::clone(&pause));
        let prepare = self.spawn_prepare(d);
        wait_until(|| pause.reached.load(Ordering::SeqCst));
        meanwhile();
        pause.release.notify_one();
        self.engine.block_on(prepare).unwrap()
    }

    /// Records Bob's and Carol's data as the library holds it now as
    /// verified (H-09's strict gate needs a record), as an earlier verified
    /// fetch would have.
    fn verify_contacts(&self) {
        self.seeded.store(true, Ordering::SeqCst);
        for n in [BOB, CAROL] {
            let subject = Subject::Payee(self.wallet, (id(ME), id(n)));
            let session = Arc::clone(&self.session);
            (self.engine)
                .block_on(session.on_runtime({
                    let session = Arc::clone(&self.session);
                    async move {
                        session.record_verified_for_tests(subject).await;
                        Ok(())
                    }
                }))
                .unwrap();
        }
    }

    /// Drops the records [`Self::verify_contacts`] wrote, once: the contacts'
    /// data starts unverified, as a test of the gate needs.
    fn unverify(&self) {
        if self.seeded.swap(false, Ordering::SeqCst) {
            (self.sqlite())
                .execute("DELETE FROM dp_trust_verified", [])
                .unwrap();
            let provenance = self.session.live().unwrap().provenance;
            provenance.forget_records_for_tests();
        }
    }

    /// Queues `op` for Bob in the library's deferred contact crypto.
    fn queue_for_bob(&self, op: PendingContactCryptoOp) {
        self.with_me(move |me| {
            (me.dashpay_pending_contact_crypto_mut()).push(PendingContactCrypto {
                owner_identity_id: id(ME),
                contact_id: id(BOB),
                op,
                enqueued_at_ms: 0,
            });
        });
    }

    /// Runs `f` on our identity as the library holds it.
    fn with_me(&self, f: impl FnOnce(&mut ManagedIdentity) + Send + 'static) {
        let manager = self.session.manager().unwrap();
        let wallet = self.wallet;
        self.engine.block_on(async move {
            let wm = manager.wallet_manager_arc();
            let mut wm = wm.write().await;
            let (_, info) = wm.get_wallet_mut_and_info_mut(&wallet.0).unwrap();
            f((info.identity_manager)
                .managed_identity_mut(&id(ME))
                .unwrap());
        });
    }

    /// Bob's request to us replaced, as a sync pass leaves a rotation.
    fn replace_bobs_request(&self, created_at: u64) {
        let incoming = request(BOB, ME, created_at);
        let stamp = Some(incoming.account_reference);
        self.with_me(move |me| me.apply_established_contact(bobs_contact(incoming, stamp)));
    }

    /// Bob rotates, as a sync pass and the drain leave it: his request to
    /// us replaced by one naming his account 1, his paying account rebuilt
    /// from it (its xpub `xpub`) and stamped with it, and Platform holding
    /// the new request.
    fn rotate_bob(&self, platform: &FakePlatform, xpub: ExtendedPubKey) {
        let rotated = bobs_rotated_request();
        platform.answer_requests(vec![request(ME, BOB, 1_000_000), rotated.clone()]);
        self.build_paying_account(BOB, xpub);
        self.with_me(move |me| me.apply_established_contact(bobs_contact(rotated, Some(1))));
    }

    /// Bob's rotated request (naming his account 1) persisted with the
    /// marker cleared, as a crash before the library's sweep leaves it: his
    /// paying account is still the one built from his old request.
    fn bob_rotated_before_the_sweep(&self) {
        let rotated = bobs_rotated_request();
        self.with_me(move |me| me.apply_established_contact(bobs_contact(rotated, None)));
    }

    /// The library's paying account for Bob, built from his request
    /// `reference` names (`None`: torn down).
    fn bobs_account_built_from(&self, reference: Option<u32>) {
        self.with_me(move |me| {
            me.established_contact_mut(&id(BOB))
                .unwrap()
                .external_account_reference = reference;
        });
    }

    fn cache_profile(&self, n: u8, profile: DashPayProfile) {
        self.with_me(move |me| {
            me.restore_dashpay_contact_profile(
                id(n),
                ContactProfileEntry {
                    profile: Some(profile),
                    checked_at_ms: 0,
                },
            );
        });
    }

    fn bob_unverified(&self) -> bool {
        (self.session.dashpay(self.wallet))
            .contact(b58(ME), b58(BOB))
            .unwrap()
            .unwrap()
            .summary
            .unverified
    }
}

fn platform_error<T: std::fmt::Debug>(r: Result<T, EngineError>) -> &'static str {
    match contact_error(r) {
        ContactError::Platform(e) => e.code(),
        other => panic!("expected a Platform refusal, got {other:?}"),
    }
}

/// Rule 5: an unverified payee that does not verify in time moves nothing:
/// no grant redeemed, no address reserved, nothing broadcast. Once it
/// verifies, the same grant pays it, and the records it wrote let the next
/// payment through without a fetch.
#[test]
fn an_unverified_payee_moves_nothing() {
    let f = fixture(false);
    let platform = f.gated(TrustMode::Enforcing, Proof::Unverified);
    let d = f.draft(BOB);
    let seam = Seam::install(&d, Net::Accept);
    let grant = f.approve(&d, AMOUNT + FEE_ROOM);
    assert_eq!(
        platform_error(f.engine.block_on(d.prepare(grant.clone()))),
        "platform.context_unavailable"
    );
    assert!(platform.fetches() > 2, "it re-fetched while it waited");
    assert!(f.reserved(BOB).is_none(), "no address taken");
    assert_eq!(seam.entered.load(Ordering::SeqCst), 0);

    platform.set_proof(Proof::Verified);
    let p = f
        .engine
        .block_on(d.prepare(grant))
        .expect("the grant was kept");
    assert_eq!(paid(&p), f.contact_address(BOB, 0).to_string());
    let spent = p.summary().inputs[0].outpoint;
    f.engine.block_on(d.broadcast(p)).unwrap();
    let fetched = platform.fetches();
    f.see_spent(spent);
    f.credit(2, COIN);
    let again = f.draft(BOB);
    Seam::install(&again, Net::Accept);
    f.prepare(&again).unwrap();
    assert_eq!(platform.fetches(), fetched, "recorded: no fetch");
}

/// Rule 4 under the gate: a re-fetch SPV and the trusted service disagree
/// on refuses the payment, in the enforcing and in the degraded mode.
#[test]
fn a_mismatched_payee_moves_nothing_in_either_mode() {
    for mode in [TrustMode::Enforcing, TrustMode::Degraded] {
        let f = fixture(false);
        f.gated(mode, Proof::Mismatch);
        let d = f.draft(BOB);
        let seam = Seam::install(&d, Net::Accept);
        assert_eq!(
            platform_error(f.prepare(&d)),
            "platform.trust_mismatch",
            "{mode:?}"
        );
        assert!(f.reserved(BOB).is_none());
        assert_eq!(seam.entered.load(Ordering::SeqCst), 0);
        assert!(f.rows().is_empty(), "{mode:?}: no lock row, nothing built");
    }
}

/// H-09: a mismatch the re-check after the reservation meets (the payee
/// replaced meanwhile, its new request refused as a quorum-key mismatch)
/// refuses in the degraded default too: no address kept, no lock row,
/// nothing handed off.
#[test]
fn a_mismatch_at_the_recheck_moves_nothing() {
    let f = fixture(false);
    let platform = f.gated(TrustMode::Degraded, Proof::Verified);
    let d = f.draft(BOB);
    let seam = Seam::install(&d, Net::Accept);
    let refused = f.prepare_held_at(&d, Point::Reserved, || {
        f.replace_bobs_request(2_500_000);
        platform.set_proof(Proof::Mismatch);
    });
    assert_eq!(platform_error(refused), "platform.trust_mismatch");
    assert!(f.reserved(BOB).is_none(), "the address is not kept");
    assert_eq!(seam.entered.load(Ordering::SeqCst), 0);
    assert!(f.rows().is_empty());
}

/// H-09: a payment that never went out gives its address back as checked
/// as it was taken, so a retry under rule 5 (the degraded default for a
/// contact) pays the same address rather than the contact's next one, and
/// retries do not walk the contact's addresses past their gap limit.
#[test]
fn a_retry_after_no_peers_pays_the_same_address_under_rule_5() {
    let f = fixture(false);
    f.gated(TrustMode::Degraded, Proof::Verified);
    let d = f.draft(BOB);
    Seam::install(&d, Net::NoPeers);
    for _ in 0..3 {
        let p = f.prepare(&d).unwrap();
        assert_eq!(paid(&p), f.contact_address(BOB, 0).to_string());
        assert_eq!(
            send_failure(f.engine.block_on(d.broadcast(p))),
            SendFailure::NoPeers
        );
        assert_eq!(
            f.reserved_checked(BOB),
            Some((f.contact_address(BOB, 0), true)),
            "given back checked"
        );
    }
}

/// H-09 (MG's 1.0 ruling, test 1): a contact payment holds rule 5 in the
/// degraded default too. A payee whose requests only proofs on quorum keys
/// SPV did not verify back (a quorum SPV does not hold, so a forged request
/// cannot be told from a real one) waits, then moves nothing.
#[test]
fn the_degraded_default_refuses_an_unverified_payee() {
    let f = fixture(false);
    let platform = f.gated(TrustMode::Degraded, Proof::Unverified);
    let d = f.draft(BOB);
    let seam = Seam::install(&d, Net::Accept);
    assert_eq!(
        platform_error(f.prepare(&d)),
        "platform.context_unavailable"
    );
    assert!(platform.fetches() > 2, "it re-fetched while it waited");
    assert!(f.reserved(BOB).is_none(), "no address taken");
    assert_eq!(seam.entered.load(Ordering::SeqCst), 0);
    assert!(f.bob_unverified());
}

/// H-09 test 2: once the payee verified against SPV-held keys, the
/// degraded default pays them, and a later payment fetches nothing.
#[test]
fn the_degraded_default_pays_a_verified_payee_without_a_wait() {
    let f = fixture(false);
    let platform = f.gated(TrustMode::Degraded, Proof::Verified);
    let d = f.draft(BOB);
    let p = f.prepare(&d).unwrap();
    assert_eq!(paid(&p), f.contact_address(BOB, 0).to_string());
    assert!(!f.bob_unverified(), "the gate recorded what verified");
    f.engine.block_on(d.abandon(p)).unwrap();

    platform.set_proof(Proof::Unverified);
    let fetched = platform.fetches();
    let started = Instant::now();
    f.prepare(&f.draft(BOB)).unwrap();
    assert_eq!(platform.fetches(), fetched, "recorded: no fetch");
    assert!(started.elapsed() < Duration::from_secs(2), "no wait");
}

/// H-09 test 3: a verification is of the request as it was. A replaced
/// request is unverified again, and the degraded default does not pay it
/// until it verifies itself.
#[test]
fn a_replaced_request_is_unverified_again() {
    let f = fixture(false);
    let platform = f.gated(TrustMode::Degraded, Proof::Verified);
    let d = f.draft(BOB);
    f.engine
        .block_on(d.abandon(f.prepare(&d).unwrap()))
        .unwrap();
    assert!(!f.bob_unverified());

    f.replace_bobs_request(3_000_000);
    platform.answer_requests(vec![
        request(ME, BOB, 1_000_000),
        request(BOB, ME, 3_000_000),
    ]);
    platform.set_proof(Proof::Unverified);
    assert!(f.bob_unverified(), "the record was of the old request");
    assert_eq!(
        platform_error(f.prepare(&f.draft(BOB))),
        "platform.context_unavailable"
    );

    platform.set_proof(Proof::Verified);
    f.prepare(&f.draft(BOB)).unwrap();
    assert!(!f.bob_unverified());
}

/// H-09 test 4: the verified mark is durable. After a relaunch the
/// degraded default pays the same payee with no fetch and no wait.
#[test]
#[ignore = "P9 post-RC (#5479-dependent)"]
fn a_verified_payee_stays_verified_across_a_relaunch() {
    let mut f = fixture(false);
    f.store(f.bobs_account(contact_xpub(BOB)));
    f.store_bobs_contact(request(BOB, ME, 2_000_000), Some(0));
    f.gated(TrustMode::Degraded, Proof::Verified);
    let d = f.draft(BOB);
    f.engine
        .block_on(d.abandon(f.prepare(&d).unwrap()))
        .unwrap();
    assert!(!f.bob_unverified());

    f.relaunch();
    let platform_after = f.gated(TrustMode::Degraded, Proof::Unverified);
    assert!(!f.bob_unverified(), "the record survived the relaunch");
    f.credit(1, COIN);
    let started = Instant::now();
    f.prepare(&f.draft(BOB)).unwrap();
    assert_eq!(platform_after.fetches(), 0, "no fetch after the relaunch");
    assert!(started.elapsed() < Duration::from_secs(2), "no wait");
}

/// H-09: a wallet store this installation never named (copied in, or
/// app.sqlite replaced) holds data fetched elsewhere, so its contacts start
/// unverified and a payment to them is gated.
#[test]
fn a_wallet_store_from_elsewhere_starts_unverified() {
    let mut f = fixture(false);
    f.unverify();
    f.store(f.bobs_account(contact_xpub(BOB)));
    f.store_bobs_contact(request(BOB, ME, 2_000_000), Some(0));
    assert!(!f.bob_unverified(), "no fallback used here: verified");
    f.relaunch();
    let latched = || f.session.live().unwrap().provenance.fallback_used();
    assert!(!latched(), "every wallet named: a reopen does not latch");
    assert!(!f.bob_unverified());

    let data_dir = f.session.data_dir().to_path_buf();
    (f.engine)
        .block_on(f.engine.close_network(DashNetwork::Regtest))
        .unwrap();
    rusqlite::Connection::open(data_dir.join(dw_appdb::APP_DB_FILE))
        .unwrap()
        .execute("DELETE FROM wallets", [])
        .unwrap();
    f.session = open_session(&f.engine);
    assert!(f.bob_unverified(), "latched at open");

    let platform = FakePlatform::new(Proof::Unverified);
    platform.answer_requests(vec![
        request(ME, BOB, 1_000_000),
        request(BOB, ME, 2_000_000),
    ]);
    gate_session_unlatched(&f.session, TrustMode::Degraded, platform);
    f.credit(1, COIN);
    assert_eq!(
        platform_error(f.prepare(&f.draft(BOB))),
        "platform.context_unavailable"
    );
}

/// H-09, M4: the library keeps our own QR-sent request without its
/// `autoAcceptProof`, which Platform has. That request still verifies and
/// the contact is paid; a differing xpub, or a local proof that differs,
/// still refuses.
#[test]
fn a_qr_sent_contact_verifies_only_on_the_missing_proof() {
    let proof = |p: u8| ContactRequest {
        auto_accept_proof: Some(vec![p; 38]),
        ..request(ME, BOB, 1_000_000)
    };
    let case = |ours: ContactRequest, on_platform: Vec<ContactRequest>| {
        let f = fixture(false);
        let incoming = request(BOB, ME, 2_000_000);
        let stamp = Some(incoming.account_reference);
        let mut contact = bobs_contact(incoming, stamp);
        contact.outgoing_request = ours;
        f.with_me(move |me| me.apply_established_contact(contact));
        let platform = FakePlatform::new(Proof::Verified);
        platform.answer_requests(on_platform);
        f.unverify();
        gate_session(&f.session, TrustMode::Degraded, platform);
        f.prepare(&f.draft(BOB))
    };

    case(
        request(ME, BOB, 1_000_000),
        vec![proof(9), request(BOB, ME, 2_000_000)],
    )
    .expect("the QR-sent contact is paid");
    assert_eq!(
        platform_error(case(
            request(ME, BOB, 1_000_000),
            vec![
                proof(9),
                ContactRequest {
                    encrypted_public_key: vec![7; 96],
                    ..request(BOB, ME, 2_000_000)
                },
            ],
        )),
        "platform.context_unavailable",
        "Bob's xpub differs"
    );
    assert_eq!(
        platform_error(case(proof(1), vec![proof(9), request(BOB, ME, 2_000_000)])),
        "platform.context_unavailable",
        "our copy has a proof that differs"
    );
}

/// H-09, H3: the payee's data changes while the gate waits for it to
/// verify. What verifies afterwards is not what the user was shown, so the
/// gate refuses even though the new data verifies. The refusal does not
/// stick: a retry pays the payee as now shown.
#[test]
fn a_payee_changed_during_the_wait_is_refused() {
    let f = fixture(false);
    let profile = |name: &str| DashPayProfile {
        display_name: Some(name.into()),
        ..Default::default()
    };
    f.cache_profile(BOB, profile("Bob"));
    let platform = f.gated(TrustMode::Degraded, Proof::Unverified);
    platform.answer_profile(id(BOB), &profile("Mallory"));
    f.credit(1, COIN);
    let prepare = f.spawn_prepare(&f.draft(BOB));
    wait_until(|| platform.fetches() > 0);
    f.cache_profile(BOB, profile("Mallory"));
    platform.set_proof(Proof::Verified);
    assert_eq!(
        platform_error(f.engine.block_on(prepare).unwrap()),
        "platform.context_unavailable"
    );
    f.prepare(&f.draft(BOB)).expect("a retry pays");
}

/// H-09: a name that lands while the gate waits refuses that attempt; once
/// its record is written, a retry pays.
#[test]
fn a_payee_name_landing_during_the_wait_refuses_once() {
    let f = fixture(false);
    let platform = f.gated(TrustMode::Degraded, Proof::Unverified);
    platform.answer_domain("bob", id(BOB));
    let prepare = f.spawn_prepare(&f.draft(BOB));
    wait_until(|| platform.fetches() > 0);
    show_username(&f.session, id(BOB), "bob");
    platform.set_proof(Proof::Verified);
    assert_eq!(
        platform_error(f.engine.block_on(prepare).unwrap()),
        "platform.context_unavailable"
    );
    f.prepare(&f.draft(BOB)).expect("a retry pays");
}

/// H-09 (Astra re-check H3): the name shown for the payee is dropped while
/// the gate waits for it to verify. The rest verifies, but the payee is not
/// what the user was shown, so the gate refuses.
#[test]
fn a_payee_name_dropped_during_the_wait_is_refused() {
    let f = fixture(false);
    show_username(&f.session, id(BOB), "bob");
    let platform = f.gated(TrustMode::Degraded, Proof::Unverified);
    let prepare = f.spawn_prepare(&f.draft(BOB));
    wait_until(|| platform.fetches() > 0);
    hide_username(&f.session, id(BOB));
    platform.set_proof(Proof::Verified);
    assert_eq!(
        platform_error(f.engine.block_on(prepare).unwrap()),
        "platform.context_unavailable"
    );
}

/// A lookup that finds the payee's name with someone else while their
/// payment is in the gate takes the name from them once the payment is
/// through. A name verified before does not refuse the payment.
#[test]
fn a_name_found_with_another_waits_for_the_payment_in_the_gate() {
    let f = fixture(false);
    show_username(&f.session, id(BOB), "bob");
    let platform = f.gated(TrustMode::Degraded, Proof::Unverified);
    verify_username(&f.session, id(BOB), "bob");
    platform.answer_domain("bob", id(CAROL));
    f.credit(1, COIN);
    let prepare = f.spawn_prepare(&f.draft(BOB));
    wait_until(|| platform.fetches() > 0);
    let shown = || shown_username(&f.session, f.wallet, id(BOB));
    (f.session).name_belongs_to("b0b", Some(id(CAROL)));
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(shown().as_deref(), Some("bob"));
    platform.set_proof(Proof::Verified);
    f.engine.block_on(prepare).unwrap().expect("Bob is paid");
    wait_until(|| shown().is_none());
}

/// A name never verified for the payee, and someone else's now, refuses the
/// payment in the gate; the name goes, and a retry pays.
#[test]
fn an_unverified_name_found_with_another_refuses_once() {
    let f = fixture(false);
    show_username(&f.session, id(BOB), "bob");
    let platform = f.gated(TrustMode::Degraded, Proof::Unverified);
    platform.answer_domain("bob", id(CAROL));
    f.credit(1, COIN);
    let prepare = f.spawn_prepare(&f.draft(BOB));
    wait_until(|| platform.fetches() > 0);
    (f.session).name_belongs_to("b0b", Some(id(CAROL)));
    platform.set_proof(Proof::Verified);
    assert!(f.engine.block_on(prepare).unwrap().is_err());
    wait_until(|| shown_username(&f.session, f.wallet, id(BOB)).is_none());
    f.prepare(&f.draft(BOB)).expect("a retry pays");
}

/// H-09 (Astra re-check H1): with no fallback latch, a payee whose data has
/// no verification record of its content is still gated: the wallet store
/// may hold data another installation fetched through the fallback, under
/// a wallet id this installation names.
#[test]
fn a_payee_without_a_record_is_gated_without_the_latch() {
    let f = fixture(false);
    f.unverify();
    assert!(!f.session.live().unwrap().provenance.fallback_used());
    let platform = FakePlatform::new(Proof::Unverified);
    platform.answer_requests(vec![
        request(ME, BOB, 1_000_000),
        request(BOB, ME, 2_000_000),
    ]);
    gate_session_unlatched(&f.session, TrustMode::Degraded, Arc::clone(&platform));
    assert_eq!(
        platform_error(f.prepare(&f.draft(BOB))),
        "platform.context_unavailable"
    );
    platform.set_proof(Proof::Verified);
    f.prepare(&f.draft(BOB))
        .expect("paid once its record is written");
}

/// H-09 (MG's check): the data a payment to Bob verifies is always Bob's.
/// A request held under Bob that names another identity refuses, even
/// though Platform verifies that other request.
#[test]
fn a_request_held_under_the_payee_naming_another_identity_refuses() {
    let f = fixture(false);
    let platform = f.gated(TrustMode::Degraded, Proof::Verified);
    platform.answer_requests(vec![
        request(ME, BOB, 1_000_000),
        request(CAROL, ME, 2_000_000),
    ]);
    f.with_me(|me| {
        me.established_contact_mut(&id(BOB))
            .unwrap()
            .incoming_request = request(CAROL, ME, 2_000_000);
    });
    assert_eq!(
        platform_error(f.prepare(&f.draft(BOB))),
        "platform.context_unavailable"
    );
    assert!(f.reserved(BOB).is_none());
    assert_eq!(
        platform.fetches(),
        0,
        "refused by the party check, not a wait"
    );
}

/// A contact payment's plan pays a stand-in address until it is signed, so
/// "Create Unsigned" refuses it rather than return a PSBT paying that.
#[test]
fn a_contact_draft_creates_no_unsigned_psbt() {
    let f = fixture(false);
    let d = f.draft(BOB);
    let refused = f.engine.block_on(d.create_unsigned());
    assert!(
        matches!(refused, Err(EngineError::InvalidArgument(_))),
        "{refused:?}"
    );
    assert!(f.reserved(BOB).is_none());
}

/// H-09: the party check is where the money goes, so a developer build's
/// trusted-only toggle, which skips verification, still refuses it.
#[test]
fn the_toggle_still_refuses_a_request_naming_another_identity() {
    let f = fixture(false);
    let platform = f.gated(TrustMode::Degraded, Proof::Unverified);
    f.session.trust.set_trusted_only(true);
    f.with_me(|me| {
        me.established_contact_mut(&id(BOB))
            .unwrap()
            .incoming_request = request(CAROL, ME, 2_000_000);
    });
    assert_eq!(
        platform_error(f.prepare(&f.draft(BOB))),
        "platform.context_unavailable"
    );
    assert!(f.reserved(BOB).is_none());
    assert_eq!(platform.fetches(), 0);
}

/// H-09: a release build ignores a trusted-only toggle a developer build
/// stored, and cannot turn it on, so a contact payment stays gated. A
/// developer build still reads it.
#[test]
#[ignore = "P9 post-RC (#5479-dependent)"]
fn a_release_build_ignores_the_stored_toggle() {
    let mut f = fixture(false);
    f.store(f.bobs_account(contact_xpub(BOB)));
    f.store_bobs_contact(request(BOB, ME, 2_000_000), Some(0));
    (f.engine)
        .block_on(f.session.set_trusted_quorums_only(true))
        .unwrap();

    f.relaunch_as(true);
    assert!(!f.session.trusted_quorums_only().unwrap(), "read as off");
    assert!(matches!(
        f.engine.block_on(f.session.set_trusted_quorums_only(true)),
        Err(EngineError::InvalidArgument(_))
    ));
    f.session.trust.set_trusted_only(true);
    assert!(!f.session.trust.trusted_only(), "and cannot be set");
    let platform = f.gated(TrustMode::Degraded, Proof::Unverified);
    f.credit(1, COIN);
    assert_eq!(
        platform_error(f.prepare(&f.draft(BOB))),
        "platform.context_unavailable"
    );
    assert!(platform.fetches() > 2, "gated: it waited for SPV");

    f.relaunch_as(false);
    assert!(f.session.trusted_quorums_only().unwrap());
}

/// The trusted-only toggle (the developer's choice, SPV not consulted)
/// pays an unverified payee with no fetch.
#[test]
fn the_toggle_pays_an_unverified_payee() {
    let f = fixture(false);
    let platform = f.gated(TrustMode::Degraded, Proof::Unverified);
    f.session.trust.set_trusted_only(true);
    let p = f.prepare(&f.draft(BOB)).unwrap();
    assert_eq!(paid(&p), f.contact_address(BOB, 0).to_string());
    assert_eq!(platform.fetches(), 0, "the toggle fetches nothing");
}

/// D1: what the gate waits on is what the contacts row shows unverified;
/// the gate's records clear the row's flag.
#[test]
fn the_gate_and_the_contacts_row_agree() {
    let f = fixture(false);
    assert!(!f.bob_unverified(), "no latch");
    f.gated(TrustMode::Enforcing, Proof::Verified);
    assert!(f.bob_unverified());
    f.prepare(&f.draft(BOB)).unwrap();
    assert!(!f.bob_unverified(), "the gate recorded both requests");
    f.replace_bobs_request(2_500_000);
    assert!(f.bob_unverified(), "a replacement is unverified again");
}

/// D1: a username the contacts row shows is part of the payee: until
/// Platform's proof-verified domain gives that spelling to the contact, the
/// payment waits.
#[test]
fn a_shown_username_must_verify_too() {
    let f = fixture(false);
    let platform = f.gated(TrustMode::Enforcing, Proof::Verified);
    show_username(&f.session, id(BOB), "Bob");
    let d = f.draft(BOB);
    assert_eq!(
        platform_error(f.prepare(&d)),
        "platform.context_unavailable",
        "the name is not on Platform"
    );
    assert!(
        f.bob_unverified(),
        "the requests verified, the name did not"
    );
    platform.answer_domain("Bob", id(BOB));
    f.prepare(&d).unwrap();
    assert!(!f.bob_unverified());
}

/// Race: a payment lock written while the gate waits (another payment to
/// the contact ended unknown) refuses the payment once the wait ends.
#[test]
fn a_payment_lock_during_the_gate_wait_refuses() {
    let f = fixture(false);
    let platform = f.gated(TrustMode::Enforcing, Proof::Unverified);
    let d = f.draft(BOB);
    let prepare = f.spawn_prepare(&d);
    wait_until(|| platform.fetches() > 0);
    let txid = Txid::from_byte_array([9; 32]);
    (f.engine).block_on(
        f.session
            .lock_payment(f.wallet, (id(ME), id(BOB)), txid, vec![]),
    );
    platform.set_proof(Proof::Verified);
    let refused = f.engine.block_on(prepare).unwrap();
    assert!(matches!(
        contact_error(refused),
        ContactError::PaymentLocked { txid: t } if t == txid.to_string()
    ));
    assert!(f.reserved(BOB).is_none());
}

/// Race: a vault Lock while the gate waits ends the wait at once; nothing
/// is taken, and the payment is `send.vault_locked`.
#[test]
fn a_lock_during_the_gate_wait_moves_nothing() {
    let f = fixture(true);
    let platform = f.gated(TrustMode::Enforcing, Proof::Unverified);
    let d = f.draft(BOB);
    let seam = Seam::install(&d, Net::Accept);
    let prepare = f.spawn_prepare(&d);
    wait_until(|| platform.fetches() > 0);
    let started = Instant::now();
    f.session.lock_vault_sync().unwrap();
    let refused = f.engine.block_on(prepare).unwrap();
    assert_eq!(send_failure(refused), SendFailure::VaultLocked);
    assert!(started.elapsed() < std::time::Duration::from_secs(3));
    assert!(f.reserved(BOB).is_none());
    assert_eq!(seam.entered.load(Ordering::SeqCst), 0);
}

/// §4 step 5: the payee replaced by unverified content after the gate
/// passed and before the reservation: the payment is refused, and the
/// address kept from an earlier payment is dropped, not paid later.
#[test]
fn a_payee_replaced_before_the_reservation_is_refused() {
    let f = fixture(false);
    f.gated(TrustMode::Enforcing, Proof::Verified);
    // An address kept, checked, from a payment abandoned before.
    let d = f.draft(BOB);
    let p = f.prepare(&d).unwrap();
    f.engine.block_on(d.abandon(p)).unwrap();
    assert_eq!(
        f.reserved_checked(BOB),
        Some((f.contact_address(BOB, 0), true))
    );
    assert_eq!(
        platform_error(f.prepare_replacing_bob_at(&d, Point::Gated)),
        "platform.context_unavailable"
    );
    assert!(f.reserved(BOB).is_none(), "the kept address is dropped");
}

/// Race (§4 step 5): the payee replaced after its address was reserved
/// is refused, and the address is not kept.
#[test]
fn a_payee_replaced_after_the_reservation_is_refused() {
    let f = fixture(false);
    f.gated(TrustMode::Enforcing, Proof::Verified);
    let d = f.draft(BOB);
    assert_eq!(
        platform_error(f.prepare_replacing_bob_at(&d, Point::Reserved)),
        "platform.context_unavailable"
    );
    assert!(f.reserved(BOB).is_none(), "the address is not kept");
}

/// An address kept while rule 5 did not apply (the trusted-only toggle) is
/// not paid once it does: the next `prepare` reserves another and keeps it
/// checked.
#[test]
fn an_address_kept_without_rule_5_is_not_paid_under_it() {
    let f = fixture(false);
    let platform = f.gated(TrustMode::Degraded, Proof::Unverified);
    f.session.trust.set_trusted_only(true);
    let d = f.draft(BOB);
    let p = f.prepare(&d).unwrap();
    assert_eq!(paid(&p), f.contact_address(BOB, 0).to_string());
    f.engine.block_on(d.abandon(p)).unwrap();
    assert_eq!(
        f.reserved_checked(BOB),
        Some((f.contact_address(BOB, 0), false))
    );

    f.session.trust.set_trusted_only(false);
    platform.set_proof(Proof::Verified);
    let p = f.prepare(&d).unwrap();
    assert_eq!(paid(&p), f.contact_address(BOB, 1).to_string());
    assert_eq!(
        f.reserved_checked(BOB),
        Some((f.contact_address(BOB, 1), true))
    );
}

/// Design D12 as amended by D25 (Sol r2): a paying account built from an
/// older request than the current one, with no rebuild queued, is not
/// paid, with or without the latch and in every setting; once rebuilt
/// from the current request it is.
#[test]
fn a_stale_paying_account_is_not_paid() {
    for (mode, set) in EVERY_RULE {
        let f = fixture(false);
        // Before the latch nothing came through the fallback, but the
        // account is still not the one the request designates.
        set(&f);
        f.bobs_account_built_from(Some(77));
        assert_eq!(
            platform_error(f.prepare(&f.draft(BOB))),
            "platform.context_unavailable",
            "{mode}"
        );
        assert!(f.reserved(BOB).is_none(), "{mode}: no address taken");
    }

    let f = fixture(false);
    let platform = f.gated(TrustMode::Enforcing, Proof::Verified);
    // A queued op that does not rebuild the paying account changes nothing.
    f.queue_for_bob(PendingContactCryptoOp::RegisterReceiving);
    let kept = f.reserved_checked(BOB);
    for stale in [None, Some(77)] {
        f.bobs_account_built_from(stale);
        let d = f.draft(BOB);
        assert_eq!(
            platform_error(f.prepare(&d)),
            "platform.context_unavailable",
            "{stale:?}"
        );
        assert_eq!(f.reserved_checked(BOB), kept, "no address taken");
    }
    assert_eq!(platform.fetches(), 0, "refused before any fetch");
    f.with_me(|me| {
        let c = me.established_contact_mut(&id(BOB)).unwrap();
        c.external_account_reference = Some(c.incoming_request.account_reference);
    });
    let p = f.prepare(&f.draft(BOB)).unwrap();
    assert_eq!(paid(&p), f.contact_address(BOB, 0).to_string());
}

/// Design D25 (Sol r2): a crash between persisting Bob's rotated request
/// and the library's sweep leaves the marker cleared and his old account
/// in place, with no latch. Under `Enforce` the old account is not paid
/// and nothing is reserved; once the account is rebuilt from the rotated
/// request and stamped, its address is.
#[test]
fn an_account_a_crash_left_unrebuilt_is_not_paid() {
    let f = fixture(false);
    f.session.trust.set_mode(TrustMode::Enforcing);
    f.bob_rotated_before_the_sweep();
    f.verify_contacts();
    assert_eq!(
        platform_error(f.prepare(&f.draft(BOB))),
        "platform.context_unavailable"
    );
    assert!(f.reserved(BOB).is_none(), "no address taken");

    f.build_paying_account(BOB, contact_xpub(CAROL));
    f.bobs_account_built_from(Some(1));
    let p = f.prepare(&f.draft(BOB)).unwrap();
    let rebuilt = address_at(contact_xpub(CAROL), 0);
    assert_eq!(paid(&p), rebuilt.to_string());
    assert_eq!(f.reserved(BOB), Some(rebuilt));
}

/// Design D28: with the stamp kept by the store, a paying account is
/// unstamped before its first rebuild after the upgrade, or after the
/// crash above, when it is the old account. Every setting refuses it,
/// nothing reserved.
#[test]
fn an_unstamped_account_is_not_paid_in_any_setting() {
    for (mode, set) in EVERY_RULE {
        for rotated in [false, true] {
            let f = fixture(false);
            set(&f);
            if rotated {
                f.bob_rotated_before_the_sweep();
                f.verify_contacts();
            } else {
                f.bobs_account_built_from(None);
            }
            assert_eq!(
                platform_error(f.prepare(&f.draft(BOB))),
                "platform.context_unavailable",
                "{mode}, rotated {rotated}"
            );
            assert!(f.reserved(BOB).is_none(), "{mode}, rotated {rotated}");
        }
    }
}

/// D12 after the reservation, in every setting (D25): a queued
/// `RegisterExternal` lets the gate pass a stale account (the drain is to
/// rebuild it), but a drain that leaves it queued derives from the old
/// account, and the strict re-check refuses that address, with no stamp
/// at all too (D28).
#[test]
fn a_stale_account_the_drain_leaves_is_not_paid() {
    for ((mode, set), stamp) in EVERY_RULE
        .into_iter()
        .flat_map(|r| [(r, Some(77)), (r, None)])
    {
        let f = fixture(false);
        f.gated(TrustMode::Enforcing, Proof::Verified);
        set(&f);
        f.bobs_account_built_from(stamp);
        // The drain cannot rebuild from it (our identity has no key at the
        // op's index, a fault the library keeps queued for a retry).
        f.queue_for_bob(PendingContactCryptoOp::RegisterExternal {
            encrypted_public_key: vec![0; 96],
            our_decryption_key_index: 0,
            contact_encryption_key_index: 0,
        });
        let d = f.draft(BOB);
        let reached = Arc::new(AtomicU32::new(0));
        let prepared = f.prepare_held_at(&d, Point::Reserved, || {
            reached.fetch_add(1, Ordering::SeqCst);
        });
        assert_eq!(
            reached.load(Ordering::SeqCst),
            1,
            "{mode} {stamp:?}: the gate let it through"
        );
        assert_eq!(
            platform_error(prepared),
            "platform.context_unavailable",
            "{mode} {stamp:?}"
        );
        assert!(
            f.reserved(BOB).is_none(),
            "{mode} {stamp:?}: the old account's address is not kept"
        );
        let queued = Arc::new(AtomicU32::new(0));
        let count = Arc::clone(&queued);
        f.with_me(move |me| {
            let ops = me.dashpay().pending_contact_crypto.iter();
            let n = ops
                .filter(|p| {
                    p.contact_id == id(BOB)
                        && matches!(p.op, PendingContactCryptoOp::RegisterExternal { .. })
                })
                .count();
            count.store(n as u32, Ordering::SeqCst);
        });
        assert_eq!(
            queued.load(Ordering::SeqCst),
            1,
            "{mode} {stamp:?}: the drain left its op queued"
        );
    }
}

/// D13 at the contact level: the contact's name lands while the payment
/// is between its gate and its reservation; the re-check verifies it and
/// the payment goes on, its address kept checked.
#[test]
fn a_name_landing_before_the_recheck_is_verified_there() {
    let f = fixture(false);
    let platform = f.gated(TrustMode::Enforcing, Proof::Verified);
    let d = f.draft(BOB);
    let before = platform.fetches();
    f.prepare_held_at(&d, Point::Gated, || {
        show_username(&f.session, id(BOB), "Bob");
        platform.answer_domain("Bob", id(BOB));
    })
    .unwrap();
    assert_eq!(
        platform.fetches(),
        before + 3,
        "both requests, then the name"
    );
    assert_eq!(
        f.reserved_checked(BOB),
        Some((f.contact_address(BOB, 0), true))
    );
    assert!(!f.bob_unverified());
}

/// 0.1.x-bal §1: a rewind of the filter checkpoint while the payment waits
/// at its money gate, before its coin fence, refuses it: the guard reads
/// the checkpoint under the fence.
#[test]
fn a_rewind_while_the_money_gate_waits_refuses_the_payment() {
    let f = fixture(false);
    let platform = f.gated(TrustMode::Enforcing, Proof::Verified);
    let checkpoint = |height: u32| {
        let (s, id) = (Arc::clone(&f.session), f.wallet);
        f.engine.block_on(async move {
            let w = s.wallet(&id).await.unwrap();
            crate::events::set_checkpoint(&mut w.state_mut().await.core_wallet, height);
        });
    };
    checkpoint(1_000);
    (f.session.hub).apply_wallet_event(&platform_wallet::events::WalletEvent::SyncHeightAdvanced {
        wallet_id: f.wallet.0,
        height: 1_000,
    });
    let d = f.draft(BOB);
    let refused = f.prepare_held_at(&d, Point::Gated, || {
        show_username(&f.session, id(BOB), "Bob");
        platform.answer_domain("Bob", id(BOB));
        checkpoint(500);
    });
    assert!(
        matches!(refused, Err(EngineError::RescanInProgress)),
        "{refused:?}"
    );
    assert_eq!(f.reserved(BOB), None, "nothing reserved");
}

/// A reused address another payment's broadcast claimed between its
/// reservation and its keep (here before the re-check starts) is not kept
/// again: the payment is refused as spent and no later payment reuses it.
#[test]
fn an_address_claimed_before_it_is_kept_is_not_kept_again() {
    let f = fixture(false);
    f.gated(TrustMode::Enforcing, Proof::Verified);
    let first = f.draft(BOB);
    let seam = Seam::install(&first, Net::Accept);
    let p = f.prepare(&first).unwrap();
    f.credit(2, COIN);
    let second = f.draft(BOB);
    let refused = f.prepare_held_at(&second, Point::Reserved, || {
        f.engine.block_on(first.broadcast(Arc::clone(&p))).unwrap();
    });
    assert_eq!(seam.entered.load(Ordering::SeqCst), 1);
    assert!(matches!(
        refused.map(|_| ()).unwrap_err(),
        EngineError::Send(SendFailure::PreparedTxSpent)
    ));
    assert!(f.reserved(BOB).is_none());
}

/// Design D21 (Sol r1 #1): Bob rotates while his address is reserved, and
/// the library rebuilds his paying account from the new request, which
/// Platform holds verifiably; the address from the account it replaced is
/// neither paid nor kept.
#[test]
fn an_address_from_a_replaced_account_is_not_paid() {
    let f = fixture(false);
    let platform = f.gated(TrustMode::Enforcing, Proof::Verified);
    let d = f.draft(BOB);
    let before = platform.fetches();
    let refused = f.prepare_held_at(&d, Point::Reserved, || {
        f.rotate_bob(&platform, contact_xpub(CAROL))
    });
    assert_eq!(platform_error(refused), "platform.context_unavailable");
    assert_eq!(
        platform.fetches(),
        before + 2,
        "the gate's two fetches only: the binding refused, not the request"
    );
    assert!(
        f.reserved(BOB).is_none(),
        "the replaced account's address is not kept"
    );
}

/// Bob's established contact: his request to us `incoming`, its paying
/// account stamped `stamp`.
fn bobs_contact(incoming: ContactRequest, stamp: Option<u32>) -> EstablishedContact {
    let mut c = EstablishedContact::new(id(BOB), request(ME, BOB, 1_000_000), incoming);
    c.external_account_reference = stamp;
    c
}

impl Fixture {
    /// `cs` through the persister the library writes with.
    fn store(&self, cs: PlatformWalletChangeSet) {
        let store = self.session.live().unwrap().store;
        store.store(self.wallet.0, cs).expect("stored");
    }

    /// Bob's contact, as `bobs_contact` describes it, through the persister.
    fn store_bobs_contact(&self, incoming: ContactRequest, stamp: Option<u32>) {
        let key = SentContactRequestKey {
            owner_id: id(ME),
            recipient_id: id(BOB),
        };
        self.store(PlatformWalletChangeSet {
            contacts: Some(ContactChangeSet {
                established: [(key, bobs_contact(incoming, stamp))].into(),
                ..Default::default()
            }),
            ..Default::default()
        });
    }

    /// Bob's paying account built from `xpub`, as
    /// `register_external_contact_account` persists it: the registration
    /// and its derived pool.
    fn bobs_account(&self, xpub: ExtendedPubKey) -> PlatformWalletChangeSet {
        let (account_type, managed) = self.paying_account(BOB, xpub);
        let pools = managed.managed_account_type().address_pools();
        PlatformWalletChangeSet {
            account_registrations: vec![AccountRegistrationEntry {
                account_type,
                account_xpub: xpub,
            }],
            account_address_pools: (pools.into_iter())
                .filter(|pool| !pool.addresses().is_empty())
                .map(|pool| AccountAddressPoolEntry {
                    account_type,
                    pool_type: pool.pool_type(),
                    addresses: pool.addresses().values().cloned().collect(),
                })
                .collect(),
            ..Default::default()
        }
    }

    /// A close and a reopen of the network: everything in memory is gone,
    /// and the wallet is what its store holds.
    fn relaunch(&mut self) {
        self.relaunch_as(false);
    }

    /// [`Self::relaunch`], as a release build when `release`.
    fn relaunch_as(&mut self, release: bool) {
        (self.engine)
            .block_on(self.engine.close_network(DashNetwork::Regtest))
            .unwrap();
        self.session = open_session_as(&self.engine, release);
    }

    /// Bob's request's account reference and his paying account's stamp.
    fn bobs_stamp(&self) -> (u32, Option<u32>) {
        self.with_wallet(|w| async move {
            let state = w.state().await;
            let me = state.identity_manager.managed_identity(&id(ME)).unwrap();
            let c = &me.dashpay().established_contacts()[&id(BOB)];
            (
                c.incoming_request.account_reference,
                c.external_account_reference,
            )
        })
    }

    fn bobs_paying_xpub(&self) -> Option<ExtendedPubKey> {
        self.with_wallet(|w| async move {
            let state = w.state().await;
            (state.wallet().accounts.dashpay_external_accounts)
                .get(&paying_account_key(BOB))
                .map(|a| a.account_xpub)
        })
    }

    fn bobs_pool_holds(&self, address: Address) -> bool {
        self.with_wallet(move |w| async move {
            let state = w.state().await;
            (state.core_wallet.accounts.dashpay_external_accounts)
                .get(&paying_account_key(BOB))
                .is_some_and(|a| a.contains_address(&address))
        })
    }
}

/// Puts a fixture's provider in one rule 5 setting.
type SetRule = fn(&Fixture);

/// Each rule 5 setting by name: `Enforce`, `Probe` (the default) and
/// `Off` (the trusted-only toggle).
const EVERY_RULE: [(&str, SetRule); 3] = [
    ("enforcing", |f| {
        f.session.trust.set_mode(TrustMode::Enforcing)
    }),
    ("degraded", |f| {
        f.session.trust.set_mode(TrustMode::Degraded)
    }),
    ("off", |f| f.session.trust.set_trusted_only(true)),
];

/// D21 without the latch, and (D25) in every mode: the re-check binds the
/// address though nothing came through the fallback, so an address whose
/// account was torn down meanwhile is neither paid nor kept.
#[test]
fn an_address_from_a_torn_down_account_is_not_paid() {
    for (mode, set) in EVERY_RULE {
        let f = fixture(false);
        set(&f);
        let d = f.draft(BOB);
        let refused = f.prepare_held_at(&d, Point::Reserved, || f.tear_down_paying_account(BOB));
        assert_eq!(
            platform_error(refused),
            "platform.context_unavailable",
            "{mode}"
        );
        assert!(f.reserved(BOB).is_none(), "{mode}");
    }
}

/// D21's control: a rotation whose rebuilt account derives from the same
/// xpub still holds the reserved address; the new request verifies in the
/// re-check and the address is paid and kept.
#[test]
fn an_address_the_rebuilt_account_still_holds_is_paid() {
    let f = fixture(false);
    let platform = f.gated(TrustMode::Enforcing, Proof::Verified);
    let d = f.draft(BOB);
    f.prepare_held_at(&d, Point::Reserved, || {
        f.rotate_bob(&platform, contact_xpub(BOB))
    })
    .unwrap();
    assert_eq!(
        f.reserved_checked(BOB),
        Some((f.contact_address(BOB, 0), true))
    );
    assert!(!f.bob_unverified(), "the new request verified");
}

/// DP3-04b (Sol r3 High), design D29: Bob rotates to a new xpub through
/// the library's own store, as its re-key, `register_external_contact_account`
/// and `note_external_account_registered` write it, and a relaunch reaches
/// his new paying account and its stamp from SQLite alone (no Platform, so
/// no DashPay pass rebuilds anything). In every rule 5 setting the new
/// account's address is paid, and an address of the account it replaced
/// is not, however it was kept: refused (D21), or, where rule 5 applies to
/// contact payments (every setting but the toggle since H-09), replaced
/// unchecked by a fresh one from the new account (D14).
#[test]
#[ignore = "P9 post-RC (#5479-dependent)"]
fn a_rotation_the_store_kept_is_what_a_relaunch_pays() {
    let mut f = fixture(false);
    let (old, new) = (contact_xpub(BOB), contact_xpub(CAROL));
    let rotated = bobs_rotated_request();
    // The accept the fixture holds in memory: Bob's account built from his
    // first request (account 0) and stamped with it.
    f.store(f.bobs_account(old));
    f.store_bobs_contact(request(BOB, ME, 2_000_000), Some(0));
    // The rotation: the re-key clears the stamp, the rebuild replaces the
    // account (the store retires its old pool), the stamp names account 1.
    f.store_bobs_contact(rotated.clone(), None);
    f.store(f.bobs_account(new));
    f.store_bobs_contact(rotated, Some(1));

    f.relaunch();
    assert_eq!(
        f.bobs_stamp(),
        (1, Some(1)),
        "the stamp matches the request"
    );
    // Compared serialized: the store keeps the BIP32 encoding, in which
    // regtest and testnet share their version bytes.
    assert_eq!(f.bobs_paying_xpub().map(|x| x.encode()), Some(new.encode()));
    assert!(f.bobs_pool_holds(address_at(new, 0)));
    assert!(!f.bobs_pool_holds(address_at(old, 0)));

    f.verify_contacts();
    f.credit(1, COIN);
    let pair = (id(ME), id(BOB));
    let payments = &f.session.platform.payments;
    // A payment pays the next address of the account it derives from.
    let derives_from = |xpub, to: &str| (0..20).any(|i| address_at(xpub, i).to_string() == to);
    let pays_the_new_account = |d: &Arc<TxDraft>, p: Arc<PreparedTx>, what: &str| {
        let to = paid(&p);
        assert!(derives_from(new, &to), "{what}: {to}");
        assert!(!derives_from(old, &to), "{what}");
        f.engine.block_on(d.abandon(p)).unwrap();
        let kept = f.reserved(BOB).expect("the address is kept");
        payments.drop_reserved(f.wallet, pair, &kept);
    };
    for (mode, set) in EVERY_RULE {
        set(&f);
        for checked in [false, true] {
            payments.keep(f.wallet, pair, address_at(old, 0), checked);
            let d = f.draft(BOB);
            let prepared = f.prepare(&d);
            if mode != "off" && !checked {
                // D14: an address kept while rule 5 did not apply is
                // replaced by a fresh one, from the new account.
                pays_the_new_account(&d, prepared.unwrap(), "unchecked under enforce");
            } else {
                // D21: not in the paying account the store rebuilt.
                assert_eq!(
                    platform_error(prepared),
                    "platform.context_unavailable",
                    "{mode}, checked {checked}"
                );
                assert!(
                    f.reserved(BOB).is_none(),
                    "{mode}: the old address is dropped"
                );
            }
        }
        let d = f.draft(BOB);
        pays_the_new_account(&d, f.prepare(&d).unwrap(), mode);
    }
}

/// Sol r1 #2: a payment's fresh address displaced before it is kept (the
/// first payment's broadcast took its address, and gave it back unsent
/// after this one reserved a fresh one) is not paid, and not kept.
#[test]
fn a_fresh_address_displaced_before_it_is_kept_is_not_paid() {
    let f = fixture(false);
    f.gated(TrustMode::Enforcing, Proof::Verified);
    let first = f.draft(BOB);
    let seam = Seam::install(&first, Net::HoldUnsent);
    let p = f.prepare(&first).unwrap();
    f.credit(2, COIN);
    let gate = &f.session.platform.money_gate;
    let (planned, reserved) = (
        Arc::new(crate::coins::TestPause::default()),
        Arc::new(crate::coins::TestPause::default()),
    );
    gate.pause_at(Point::Planned, Arc::clone(&planned));
    gate.pause_at(Point::Reserved, Arc::clone(&reserved));
    let second = f.draft(BOB);
    let prepare = f.spawn_prepare(&second);
    wait_until(|| planned.reached.load(Ordering::SeqCst));
    let broadcast = f.session.rt.spawn({
        let (d, p) = (Arc::clone(&first), Arc::clone(&p));
        async move { d.broadcast(p).await }
    });
    wait_until(|| seam.entered.load(Ordering::SeqCst) == 1);
    assert!(f.reserved(BOB).is_none(), "the first took its address");
    planned.release.notify_one();
    wait_until(|| reserved.reached.load(Ordering::SeqCst));
    seam.gate.notify_one();
    let given_back = f.contact_address(BOB, 0);
    wait_until(|| f.reserved(BOB).is_some());
    reserved.release.notify_one();
    let refused = f.engine.block_on(prepare).unwrap();
    assert!(matches!(
        refused.unwrap_err(),
        EngineError::Send(SendFailure::PreparedTxSpent)
    ));
    assert_eq!(
        f.reserved_checked(BOB),
        Some((given_back, true)),
        "the fresh address is not kept; the given-back one is, as checked as it was taken"
    );
    assert_eq!(
        send_failure(f.engine.block_on(broadcast).unwrap()),
        SendFailure::NoPeers
    );
}

/// D1 with a cached profile: the profile the user picks the payee by is
/// an entity the payment rests on, so an unverified one holds it.
#[test]
fn an_unverified_profile_holds_the_payment() {
    let f = fixture(false);
    let platform = f.gated(TrustMode::Enforcing, Proof::Verified);
    let profile = DashPayProfile {
        display_name: Some("Bob".into()),
        ..Default::default()
    };
    f.cache_profile(BOB, profile.clone());
    let d = f.draft(BOB);
    assert_eq!(
        platform_error(f.prepare(&d)),
        "platform.context_unavailable",
        "Platform has not got the profile"
    );
    assert!(f.bob_unverified());
    platform.answer_profile(id(BOB), &profile);
    let fetched = platform.fetches();
    f.prepare(&d).unwrap();
    assert_eq!(
        platform.fetches(),
        fetched + 1,
        "only the profile: the requests were recorded"
    );
    assert!(!f.bob_unverified());
}

/// "Accept and pay" under the gate: the request the accept wrote is
/// verified before the payment moves.
#[test]
fn accept_and_pay_waits_for_the_new_request() {
    let f = fixture(false);
    let platform = f.gated(TrustMode::Enforcing, Proof::Verified);
    f.establish(CAROL, false);
    let d = f.draft(CAROL);
    assert_eq!(
        platform_error(f.prepare(&d)),
        "platform.context_unavailable",
        "Platform has not got Carol's requests"
    );
    assert!(f.reserved(CAROL).is_none());
    platform.answer_requests(vec![
        request(ME, CAROL, 1_000_000),
        request(CAROL, ME, 2_000_000),
    ]);
    let p = f.prepare(&d).unwrap();
    assert_eq!(paid(&p), f.contact_address(CAROL, 0).to_string());
}

/// T2 for DP3-04 on the testnet fixture (`DW_DP304_TESTNET_FIXTURE`, wallet
/// A with its contact B), read-mostly: nothing is broadcast. A restored on
/// a fresh data root; once SPV's masternode state has synced, the
/// money-move gate runs against Platform's real proofs: in the degraded
/// mode (the default), then in `Enforcing`, where it must verify B's
/// requests (and name) through SPV-verified quorum keys and record them.
/// Then a full `prepare` of A→B under `Enforcing` passes the gate and is
/// abandoned.
#[test]
#[ignore = "public testnet; set DW_DP304_TESTNET_FIXTURE"]
fn t2_testnet_the_money_gate_verifies_a_contact() {
    use std::time::{Duration, Instant};

    const PAY: u64 = 100_000;
    let fixture = std::path::PathBuf::from(
        std::env::var("DW_DP304_TESTNET_FIXTURE").expect("DW_DP304_TESTNET_FIXTURE"),
    );
    let meta: serde_json::Value =
        serde_json::from_slice(&std::fs::read(fixture.join("fixture.json")).unwrap()).unwrap();
    let birth = meta["funding"]["birth_height_hint"].as_u64().unwrap() as u32;
    let identity = |w: &str| meta[w]["identity_id"].as_str().unwrap().to_owned();
    let (a_id, b_id) = (identity("A"), identity("B"));
    let pair = (
        Identifier::from_string(&a_id, Encoding::Base58).unwrap(),
        Identifier::from_string(&b_id, Encoding::Base58).unwrap(),
    );

    let dir = dw_testutil::private_tempdir();
    let engine = Engine::new(
        EngineConfig {
            data_root: dir.path().join("data"),
            worker_threads: Some(4),
            vault: VaultConfig {
                kdf: KdfPolicy::Fixed(KdfParams::TEST),
                os_store: Arc::new(MemoryOsStore::new()),
                ..VaultConfig::default()
            },
        },
        Arc::new(NullSink),
    )
    .unwrap();
    let s = engine
        .block_on(engine.open_network(DashNetwork::Testnet, crate::SessionOptions::default()))
        .unwrap();
    engine.block_on(s.vault_op(|v| v.create(None))).unwrap();
    let phrase = std::fs::read_to_string(fixture.join("A.mnemonic")).unwrap();
    let a = engine
        .block_on(s.import_wallet(
            Zeroizing::new(phrase.trim().as_bytes().to_vec()),
            Zeroizing::new(Vec::new()),
            ImportOptions {
                birth_height: Some(birth),
                ..ImportOptions::default()
            },
        ))
        .unwrap();
    drop(phrase);
    let t0 = Instant::now();
    engine.block_on(s.start_spv()).unwrap();
    let wait = |what: &str, secs: u64, done: &mut dyn FnMut() -> bool| {
        let deadline = Instant::now() + Duration::from_secs(secs);
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_secs(1));
        }
        eprintln!("{what} after {:?}", t0.elapsed());
    };
    wait("A at the tip, masternodes synced", 3600, &mut || {
        let snap = s.sync_snapshot().unwrap();
        s.trust.masternodes_synced()
            && snap.caught_up
            && snap
                .tip_height
                .is_some_and(|tip| s.wallet_scan_height(&a).is_some_and(|h| h >= tip))
    });
    wait("B as A's contact, its channel ready", 900, &mut || {
        let detail = s.dashpay(a).contact(a_id.clone(), b_id.clone());
        detail.ok().flatten().is_some_and(|d| {
            d.summary.relation == crate::platform::Relation::Contact
                && d.summary.channel == crate::platform::ChannelState::Ready
        })
    });
    let unverified = || {
        (s.dashpay(a).contact(a_id.clone(), b_id.clone()))
            .unwrap()
            .unwrap()
            .summary
            .unverified
    };
    let latched = engine
        .block_on(s.appdb_op(|db| {
            db.setting(
                dw_appdb::GLOBAL_SCOPE,
                crate::platform::provenance::TRUST_FALLBACK_USED_KEY,
            )
        }))
        .unwrap()
        .is_some();
    eprintln!(
        "latch set: {latched}; B unverified before the gate: {}",
        unverified()
    );

    let gate = |what: &str| {
        let started = Instant::now();
        let gated = engine.block_on(s.on_runtime({
            let s = Arc::clone(&s);
            async move { Ok(s.money_gate(Subject::Payee(a, pair)).await) }
        }));
        eprintln!(
            "{what}: {gated:?} in {:?}; B unverified after: {}",
            started.elapsed(),
            unverified()
        );
        gated.unwrap()
    };
    gate("degraded gate").expect("the degraded gate passes");
    s.trust
        .set_mode(crate::platform::trust::TrustMode::Enforcing);
    assert_eq!(s.trust.rule_5(), crate::platform::trust::Rule5::Enforce);
    // Right after sync SPV may not hold the quorum a proof names yet: the
    // gate then refuses (nothing moves) and a later attempt verifies.
    let mut attempt = 1;
    loop {
        match gate(&format!("enforcing gate, attempt {attempt}")) {
            Ok(()) => break,
            Err(Refusal::Unverified) if attempt < 6 => attempt += 1,
            Err(refusal) => panic!("B never verified: {refusal:?}"),
        }
    }
    assert!(!unverified(), "B's data is on record as SPV-verified");
    let identity_gate = engine.block_on(s.on_runtime({
        let s = Arc::clone(&s);
        async move { Ok(s.money_gate(Subject::Identity(a, pair.0)).await) }
    }));
    eprintln!("enforcing gate on A's identity: {identity_gate:?}");

    let draft = s.new_tx_draft(a).unwrap();
    draft
        .set_contact_recipient(ContactRecipient {
            identity: a_id.clone(),
            contact: b_id.clone(),
            amount: PAY,
            subtract_fee: false,
            note: Some("DP3-04 T2 (never broadcast)".into()),
        })
        .unwrap();
    let estimate = engine.block_on(draft.estimate()).unwrap();
    let grant = (s.vault())
        .authorize(
            GrantPurpose::Payment {
                max_duffs: PAY + estimate.fee,
                payment: engine.block_on(draft.terms()).unwrap().id,
            },
            Some(&a.0),
            Credential::None,
        )
        .unwrap()
        .id;
    let started = Instant::now();
    let prepared = engine.block_on(draft.prepare(grant)).unwrap();
    eprintln!("enforcing prepare took {:?}", started.elapsed());
    eprintln!(
        "enforcing prepare passed the gate: pays {} (txid {}, never broadcast)",
        paid(&prepared),
        prepared.summary().txid
    );
    engine.block_on(draft.abandon(prepared)).unwrap();
    engine
        .block_on(engine.close_network(DashNetwork::Testnet))
        .ok();
}

#[path = "contact_pay_tests.rs"]
mod pay;

#[path = "contact_shielded_pay_tests.rs"]
mod shielded_pay;

#[path = "contact_payout_tests.rs"]
mod payout;

#[path = "earlier_payee_tests.rs"]
mod earlier_payee;

mod kill9;

impl Fixture {
    /// Closes the network and opens it again.
    fn reopen(self) -> Self {
        let Fixture {
            _dir,
            engine,
            session,
            wallet,
            seeded,
        } = self;
        drop(session);
        assert!(
            engine
                .block_on(engine.close_network(DashNetwork::Regtest))
                .unwrap()
        );
        let session = open_session(&engine);
        Fixture {
            _dir,
            engine,
            session,
            wallet,
            seeded,
        }
    }

    fn abandon(&self, txid: Txid) {
        let (s, id) = (Arc::clone(&self.session), self.wallet);
        (self.engine)
            .block_on(self.session.on_runtime(async move {
                let manager = s.manager()?;
                s.abandon_inner(&manager, id, txid).await
            }))
            .unwrap();
    }

    /// Runs `op` on the wallet manager as dash-spv does and hands the hub
    /// the events it emitted.
    fn deliver<F>(&self, op: F)
    where
        F: for<'a> FnOnce(
                &'a mut platform_wallet::key_wallet_manager::WalletManager<
                    platform_wallet::PlatformWalletInfo,
                >,
            ) -> futures_util::future::BoxFuture<'a, ()>
            + Send
            + 'static,
    {
        use dash_spv::EventHandler;
        let manager = self.session.manager().unwrap();
        let events: Vec<_> = self.engine.block_on(async move {
            let wm = manager.wallet_manager_arc();
            let mut wm = wm.write().await;
            let mut rx = wm.subscribe_events();
            op(&mut wm).await;
            std::iter::from_fn(|| rx.try_recv().ok()).collect()
        });
        for event in &events {
            self.session.hub.on_wallet_event(event);
        }
    }
}

/// A contact payment handed off with its outcome unknown, then abandoned:
/// it may have left, so Bob stays locked until the evidence.
#[test]
fn abandoning_a_contact_payment_of_unknown_outcome_keeps_the_contact_locked() {
    let f = fixture(false);
    let d = f.draft(BOB);
    Seam::install(&d, Net::Unconfirmed);
    let p = (f.engine)
        .block_on(d.prepare(f.approve(&d, AMOUNT + FEE_ROOM)))
        .unwrap();
    let tx = p.transaction().unwrap();
    let txid = p.summary().txid.clone();
    assert!(matches!(
        send_failure(f.engine.block_on(d.broadcast(Arc::clone(&p)))),
        SendFailure::BroadcastUnknown { .. }
    ));
    f.deliver(move |wm| {
        Box::pin(async move {
            use platform_wallet::key_wallet_manager::WalletInterface;
            wm.process_mempool_transaction(&tx, None).await;
        })
    });
    f.abandon(txid.parse().unwrap());
    assert_eq!(
        f.lock(BOB).map(|l| l.txid),
        Some(txid.clone()),
        "the abandon unlocks Bob"
    );
    assert_eq!(f.rows(), vec![(b58(BOB), txid)], "the lock's row");
    assert_eq!(f.resolve(BOB), LockResolution::Unknown);
}

/// A payment to a contact refused at its hand-off, another to the contact
/// being under way, leaves no copy: after a restart nothing of it is listed
/// or can be resent.
#[test]
fn a_refused_second_contact_payment_leaves_nothing_to_resend() {
    let f = fixture(false);
    let d = f.draft(BOB);
    let seam = Seam::install(&d, Net::Hold);
    let p = (f.engine)
        .block_on(d.prepare(f.approve(&d, AMOUNT + FEE_ROOM)))
        .unwrap();
    f.credit(2, COIN);
    let other = f.draft(BOB);
    Seam::install(&other, Net::Accept);
    let twin = (f.engine)
        .block_on(other.prepare(f.approve(&other, AMOUNT + FEE_ROOM)))
        .unwrap();
    let twin_txid: Txid = twin.summary().txid.parse().unwrap();
    let broadcast = f.session.rt.spawn({
        let (d, p) = (Arc::clone(&d), Arc::clone(&p));
        async move { d.broadcast(p).await }
    });
    wait_until(|| seam.entered.load(Ordering::SeqCst) > 0);
    assert!(f.engine.block_on(other.broadcast(twin)).is_err(), "refused");
    let marked = |f: &Fixture| {
        let appdb = Arc::clone(&f.session.live().unwrap().appdb);
        crate::tx_actions::load_sent(&appdb, f.wallet)
            .0
            .contains_key(&twin_txid)
    };
    assert!(!marked(&f), "a copy of the refused payment");
    seam.gate.notify_one();
    let _ = f.engine.block_on(broadcast).unwrap();
    drop((d, other, p));

    let f = f.reopen();
    assert!(!marked(&f), "a copy after a restart");
    let extras = f
        .engine
        .block_on(f.session.tx_detail_extras(f.wallet, twin_txid));
    assert!(extras.is_err(), "listed after a restart: {extras:?}");
}

/// A contact payment whose sent mark cannot be written keeps the contact's
/// address and can be sent again with the same handle.
#[test]
fn a_contact_payment_whose_mark_fails_keeps_its_address() {
    let f = fixture(false);
    let d = f.draft(BOB);
    Seam::install(&d, Net::Accept);
    let p = (f.engine)
        .block_on(d.prepare(f.approve(&d, AMOUNT + FEE_ROOM)))
        .unwrap();
    let address = paid(&p);
    let path = f.session.data_dir().join(dw_appdb::APP_DB_FILE);
    let stage = dw_appdb::fault::Stage::Before;
    dw_appdb::fault::arm(&path, crate::send::SENT_MARK_FAULT, stage);
    assert!(f.engine.block_on(d.broadcast(Arc::clone(&p))).is_err());
    dw_appdb::fault::disarm(&path);
    assert_eq!(
        f.reserved(BOB).map(|a| a.to_string()),
        Some(address),
        "the address"
    );
    f.engine.block_on(d.broadcast(p)).unwrap();
}

/// Each payment to a contact takes their next address, also after a restart:
/// an address paid twice ties the two payments together on the chain. The
/// contact watches ten past the last one paid there, so these stay within.
#[test]
fn a_restart_keeps_which_of_a_contacts_addresses_were_paid() {
    let mut f = fixture(false);
    let request = request(BOB, ME, 2_000_000);
    let stamp = Some(request.account_reference);
    f.store_bobs_contact(request, stamp);
    f.store(f.bobs_account(contact_xpub(BOB)));
    // As each payment takes its address.
    let taken = |f: &Fixture, payments: u32| -> Vec<Address> {
        let session = Arc::clone(&f.session);
        f.with_wallet(move |w| async move {
            let crypto = session.background_crypto(crate::WalletId(w.wallet_id()));
            let crypto = crypto.await.unwrap();
            let dashpay = w.identity().dashpay();
            let (me, bob) = (id(ME), id(BOB));
            let mut taken = Vec::new();
            for _ in 0..payments {
                let next = dashpay.reserve_payment_address(&me, &bob, &crypto);
                taken.push(next.await.unwrap());
            }
            taken
        })
    };
    let at = |from: u32, to: u32| -> Vec<Address> {
        (from..to).map(|n| f.contact_address(BOB, n)).collect()
    };
    let (first, later) = (at(0, 7), at(7, 10));
    assert_eq!(taken(&f, 7), first);
    f.relaunch();
    assert_eq!(taken(&f, 3), later);
}
