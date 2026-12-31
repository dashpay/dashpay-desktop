//! Makes the stores and `loaded.txt` files beside it with the released 1.0 code and the fork's libraries (README.md),
//! and runs that code on stores a later build converted (`conv_old_app`).
use super::*;
use dashcore::ephemerealdata::instant_lock::InstantLock;
use dashcore::{Address, OutPoint, ScriptBuf, Transaction, TxIn, TxOut, Txid};
use dpp::identity::identity_public_key::v0::IdentityPublicKeyV0;
use dpp::identity::{IdentityPublicKey, KeyType, Purpose, SecurityLevel};
use dpp::prelude::Identifier;
use key_wallet::Utxo;
use key_wallet::account::{AccountType, StandardAccountType};
use key_wallet::managed_account::managed_account_trait::ManagedAccountTrait;
use key_wallet::managed_account::transaction_record::*;
use key_wallet::transaction_checking::{TransactionContext, TransactionType};
use platform_wallet::changeset::*;
use platform_wallet::wallet::identity::{
    ContactRequest, DpnsNameInfo, EstablishedContact, IdentityStatus, PaymentEntry,
};
use platform_wallet::wallet::shielded::FileBackedShieldedStore;
use platform_wallet::wallet::shielded::store::{PendingRedrive, ShieldedStore, SubwalletId};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

fn dir(name: &str) -> PathBuf {
    PathBuf::from(std::env::var(name).unwrap())
}
fn id(b: u8) -> Identifier {
    Identifier::from([b; 32])
}
const ME: u8 = 0x71;
const FRIEND: u8 = 0x72;
const ASKED: u8 = 0x73;
const ASKER: u8 = 0x74;
const BUYER: u8 = 0x75;

fn request(s: u8, r: u8) -> ContactRequest {
    ContactRequest {
        sender_id: id(s),
        recipient_id: id(r),
        sender_key_index: 1,
        recipient_key_index: 2,
        account_reference: 3,
        encrypted_account_label: Some(vec![7; 48]),
        encrypted_public_key: vec![s; 96],
        auto_accept_proof: (s == ASKER).then(|| vec![5; 65]),
        core_height_created_at: 103,
        created_at: 1_798_000_000_000,
    }
}
fn entry(b: u8, w: [u8; 32], index: Option<u32>) -> IdentityEntry {
    IdentityEntry {
        id: id(b),
        balance: 1_234_567,
        revision: 3,
        identity_index: index,
        last_updated_balance_block_time: None,
        last_synced_keys_block_time: None,
        dpns_names: vec![DpnsNameInfo {
            label: "Fixture-One".into(),
            acquired_at: Some(1_797_000_000_000),
        }],
        contested_dpns_names: vec!["contested".into()],
        status: IdentityStatus::Active,
        wallet_id: Some(w),
        dashpay_profile: None,
        dashpay_payments: BTreeMap::from([(
            "ab".repeat(32),
            PaymentEntry::new_sent(id(FRIEND), 25_000_000, Some("lunch".into())),
        )]),
        contact_profiles: Default::default(),
        ignored_senders: BTreeSet::from([id(0x76)]),
    }
}
fn key(n: u32, b: u8) -> IdentityKeyEntry {
    IdentityKeyEntry {
        identity_id: id(ME),
        key_id: n,
        public_key: IdentityPublicKey::V0(IdentityPublicKeyV0 {
            id: n,
            purpose: Purpose::AUTHENTICATION,
            security_level: SecurityLevel::HIGH,
            contract_bounds: None,
            key_type: KeyType::ECDSA_SECP256K1,
            read_only: false,
            data: vec![b; 33].into(),
            disabled_at: None,
        }),
        public_key_hash: [b; 20],
        wallet_id: None,
        derivation_indices: None,
    }
}
fn name(doc: u8, label: &str, status: DpnsNameSaleStatus) -> DpnsNameStateEntry {
    DpnsNameStateEntry {
        document_id: id(doc),
        wallet_identity_id: id(ME),
        label: label.into(),
        normalized_label: label.to_lowercase(),
        normalized_parent_domain_name: "dash".into(),
        price: Some(5_000),
        status,
        created_at_ms: Some(1),
        updated_at_ms: Some(2),
        transferred_at_ms: None,
        last_synced_at_ms: 9,
    }
}
fn incoming(
    tag: u8,
    address: &Address,
    value: u64,
    context: impl Fn(&Transaction) -> TransactionContext,
) -> (TransactionRecord, Utxo) {
    let tx = Transaction {
        version: 2,
        lock_time: 0,
        input: vec![TxIn {
            previous_output: OutPoint::new(Txid::from_byte_array([tag; 32]), 0),
            ..Default::default()
        }],
        output: vec![TxOut {
            value,
            script_pubkey: address.script_pubkey(),
        }],
        special_transaction_payload: None,
    };
    let context = context(&tx);
    let txout = tx.output[0].clone();
    let account = AccountType::Standard {
        index: 0,
        standard_account_type: StandardAccountType::BIP44Account,
    };
    let r = TransactionRecord::new(
        tx,
        account,
        context,
        TransactionType::Standard,
        TransactionDirection::Incoming,
        Vec::new(),
        vec![OutputDetail {
            index: 0,
            role: OutputRole::Received,
            address: Some(address.clone()),
            value,
        }],
        value as i64,
    );
    let utxo = Utxo::new(OutPoint::new(r.txid, 0), txout, address.clone(), 0, false);
    (r, utxo)
}
fn lock(tx: &Transaction) -> InstantLock {
    InstantLock {
        txid: tx.txid(),
        inputs: tx.input.iter().map(|i| i.previous_output).collect(),
        ..Default::default()
    }
}

/// Adds what a release can't make without a Platform network to the store in CONV_DIR.
#[test]
#[ignore]
fn conv_generate() {
    let net = dir("CONV_DIR");
    build();
    let (p, token) = PersisterOpened::open(config(&net)).unwrap();
    p.load().unwrap();
    let conn = Connection::open(net.join("wallet.sqlite")).unwrap();
    let w: [u8; 32] = std::env::var("CONV_WALLET")
        .unwrap()
        .as_bytes()
        .chunks(2)
        .map(|c| u8::from_str_radix(std::str::from_utf8(c).unwrap(), 16).unwrap())
        .collect::<Vec<_>>()
        .try_into()
        .unwrap();
    let unused: Vec<Vec<u8>> = conn.prepare("SELECT script FROM core_address_pool WHERE wallet_id=?1 AND account_type='standard_bip44' AND account_index=0 AND pool_type=0 AND used=0 ORDER BY address_index DESC LIMIT 2").unwrap()
        .query_map([&w[..]], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap();
    let held: Vec<u8> = conn.query_row("SELECT outpoint FROM core_utxos WHERE wallet_id=?1 AND spent=0 ORDER BY value DESC LIMIT 1", [&w[..]], |r| r.get(0)).unwrap();
    let (held, _): (OutPoint, _) =
        bincode::serde::decode_from_slice(&held, bincode::config::standard()).unwrap();
    drop(conn);
    let address = |n: usize| {
        Address::from_script(
            &ScriptBuf::from_bytes(unused[n].clone()),
            key_wallet::Network::Regtest,
        )
        .unwrap()
    };
    let (verified, coin_v) = incoming(0x51, &address(0), 11_000_000, |t| {
        TransactionContext::InstantSend(lock(t))
    });
    let (unverified, coin_u) = incoming(0x52, &address(1), 12_000_000, |t| {
        TransactionContext::InstantSend(lock(t))
    });
    let locks = [&verified, &unverified].map(|r| (r.txid, lock(&r.transaction)));
    p.store(
        w,
        PlatformWalletChangeSet {
            core: Some(CoreChangeSet {
                records: vec![verified, unverified.clone()],
                new_utxos: vec![coin_v, coin_u],
                instant_locks_for_non_final_records: locks.into(),
                outpoint_locks: [(held, true)].into(),
                dismissal_changes: vec![
                    DismissalChange::Dismissed(Txid::from_byte_array([0xd1; 32])),
                    DismissalChange::Abandoned(Txid::from_byte_array([0xa1; 32])),
                ],
                block_spends: vec![BlockSpend {
                    outpoint: OutPoint::new(Txid::from_byte_array([0xb1; 32]), 1),
                    height: 104,
                    block_hash: dashcore::BlockHash::from_byte_array([0xbb; 32]),
                    spender_txid: Txid::from_byte_array([0xb2; 32]),
                }],
                ..Default::default()
            }),
            identities: Some(IdentityChangeSet {
                identities: [entry(ME, w, Some(0))].map(|e| (e.id, e)).into(),
                ..Default::default()
            }),
            identity_keys: Some(IdentityKeysChangeSet {
                upserts: [key(0, 2), key(1, 3)]
                    .map(|k| ((k.identity_id, k.key_id), k))
                    .into(),
                ..Default::default()
            }),
            ..Default::default()
        },
    )
    .unwrap();
    let friend = EstablishedContact {
        contact_identity_id: id(FRIEND),
        outgoing_request: request(ME, FRIEND),
        incoming_request: request(FRIEND, ME),
        alias: Some("friend".into()),
        note: Some("met at conf".into()),
        is_hidden: true,
        accepted_accounts: vec![0, 3, 7],
        payment_channel_broken: false,
        contact_account_label: None,
        external_account_reference: None,
    };
    p.store(
        w,
        PlatformWalletChangeSet {
            contacts: Some(ContactChangeSet {
                established: [(
                    SentContactRequestKey {
                        owner_id: id(ME),
                        recipient_id: id(FRIEND),
                    },
                    friend,
                )]
                .into(),
                sent_requests: [(
                    SentContactRequestKey {
                        owner_id: id(ME),
                        recipient_id: id(ASKED),
                    },
                    ContactRequestEntry {
                        request: request(ME, ASKED),
                    },
                )]
                .into(),
                incoming_requests: [(
                    ReceivedContactRequestKey {
                        owner_id: id(ME),
                        sender_id: id(ASKER),
                    },
                    ContactRequestEntry {
                        request: request(ASKER, ME),
                    },
                )]
                .into(),
                ..Default::default()
            }),
            dpns_name_states: Some(DpnsNameStateChangeSet {
                names: [
                    name(0x81, "Fixture-One", DpnsNameSaleStatus::Owned),
                    name(0x82, "Sold-One", DpnsNameSaleStatus::Sold { to: id(BUYER) }),
                ]
                .map(|n| (n.document_id, n))
                .into(),
                ..Default::default()
            }),
            ..Default::default()
        },
    )
    .unwrap();
    for seed in [0xA1, 0xB2] {
        let xpub = crate::adopters::contact_xpub(seed).unwrap();
        p.store(
            w,
            PlatformWalletChangeSet {
                account_registrations: vec![AccountRegistrationEntry {
                    account_type: crate::adopters::contact_account(),
                    account_xpub: xpub,
                }],
                account_address_pools: crate::adopters::contact_pools(
                    xpub,
                    key_wallet::Network::Regtest,
                )
                .unwrap(),
                ..Default::default()
            },
        )
        .unwrap();
    }
    drop(p);
    drop(token);
    // Only a build from before the column could leave an unverified lock; the fork writes 1.
    exec(
        &net.join("wallet.sqlite"),
        &format!(
            "UPDATE core_instant_locks SET verified = 0 WHERE txid = x'{}'; PRAGMA wal_checkpoint(TRUNCATE);",
            crate::sql::hex(unverified.txid.as_byte_array())
        ),
    );
    let mut s = FileBackedShieldedStore::open_path(net.join("shielded.sqlite"), 100).unwrap();
    for n in 0..5u8 {
        let mut cmx = [0; 32];
        cmx[0] = n + 1;
        s.append_commitment(&cmx, n == 2).unwrap();
    }
    s.checkpoint_tree(5).unwrap();
    s.arm_redrive(
        SubwalletId {
            wallet_id: w,
            account_index: 0,
        },
        PendingRedrive {
            activity_id: [0xc1; 32],
            anchor: s.tree_anchor().unwrap(),
            nullifiers: vec![[0xc2; 32]],
            st_bytes: vec![0xc3; 90],
            attempts: 1,
            anchor_height: Some(77),
            identity_nonce_finalized: false,
            identity_user_abandoned: false,
        },
    )
    .unwrap();
    drop(s);
    exec(
        &net.join("shielded.sqlite"),
        "INSERT INTO shielded_tip_recipients VALUES (randomblob(32), 'alice', randomblob(32), randomblob(43)); PRAGMA wal_checkpoint(TRUNCATE);",
    );
}

/// Writes what the released library loads from CONV_DIR to CONV_OUT, and what its wallet manager makes of it
/// to CONV_MANAGED.
#[test]
#[ignore]
fn conv_dump() {
    let net = dir("CONV_DIR");
    build();
    let (p, _t) = PersisterOpened::open(config(&net)).unwrap();
    std::fs::write(
        dir("CONV_OUT"),
        load_dump::loaded(&p, &net.join("wallet.sqlite")).join("\n") + "\n",
    )
    .unwrap();
    let managed = load_dump::managed(p);
    std::fs::write(dir("CONV_MANAGED"), managed.join("\n") + "\n").unwrap();
}

/// What a released app does with the store in CONV_DIR, up to its open, and what it changed.
#[test]
#[ignore]
fn conv_old_app() {
    let net = dir("CONV_DIR");
    let a = build();
    let before = tree(&net);
    let screen = |e: &crate::StoreUpgradeError| {
        crate::copy::screen_for(e, crate::copy::ProvedState::read(&net, false))
            .map(|s| s.render("{folder}"))
    };
    let prepared = crate::prepare_with(&net, a, now());
    println!("PREPARE {prepared:?}");
    match prepared.unwrap().precheck {
        crate::Precheck::Refuse { reason } => println!("SCREEN {}", screen(&reason).unwrap()),
        crate::Precheck::NotForked => match PersisterOpened::open(config(&net)) {
            Ok((p, _t)) => {
                let n = p.load().unwrap().wallets.len();
                println!("OPENED {n} wallets");
            }
            Err(e) => println!("OPEN-ERROR {e:?} screen {:?}", screen(&e)),
        },
        other => println!("OTHER {other:?}"),
    }
    println!("CHANGED {:?}", tree_diff(&before, &tree(&net)));
}

/// Each 0.x fixture through the released 1.0 upgrade: CONV_OUT/<tag>-pending after its first
/// start, CONV_OUT/<tag>-retired after its second.
#[test]
#[ignore]
fn conv_bridge() {
    for tag in ["v0.1.0", "v0.2.0", "v0.3.0"] {
        let f = fixture(tag);
        for (at, name) in [(0, "pending"), (60, "retired")] {
            let s = crate::prepare_with(&f.net, build(), later(at))
                .unwrap()
                .snapshot
                .unwrap();
            crate::reconcile::reconcile_fork_store(&config(&f.net), &s, build()).unwrap();
            drop(open_and_load(&f.net));
            exec(&f.wallet(), "PRAGMA wal_checkpoint(TRUNCATE)");
            let out = dir("CONV_OUT").join(format!("{tag}-{name}"));
            copy_tree(&f.net, &out);
        }
    }
}

struct Keys(key_wallet::Wallet);
#[async_trait::async_trait]
impl key_wallet::signer::Signer for Keys {
    type Error = String;
    fn supported_methods(&self) -> &[key_wallet::signer::SignerMethod] {
        &[key_wallet::signer::SignerMethod::Digest]
    }
    async fn sign_ecdsa(
        &self,
        path: &key_wallet::DerivationPath,
        sighash: [u8; 32],
    ) -> Result<(dashcore::ecdsa::EcdsaSignature, dashcore::ecdsa::EcdsaPublicKey), String> {
        let key = self.0.derive_private_key(path).map_err(|e| e.to_string())?;
        let signature = key.sign_recoverable(&sighash).signature();
        Ok((signature.map_err(|e| e.to_string())?, key.public_key()))
    }
    async fn public_key(
        &self,
        path: &key_wallet::DerivationPath,
    ) -> Result<dashcore::ecdsa::EcdsaPublicKey, String> {
        Ok(self.0.derive_private_key(path).map_err(|e| e.to_string())?.public_key())
    }
}
#[async_trait::async_trait]
impl key_wallet::signer::ExtendedPubKeySigner for Keys {
    async fn extended_public_key(
        &self,
        path: &key_wallet::DerivationPath,
    ) -> Result<key_wallet::ExtendedPubKey, String> {
        self.0.derive_extended_public_key(path).map_err(|e| e.to_string())
    }
}

fn block(txdata: Vec<Transaction>, n: u8) -> dashcore::Block {
    dashcore::Block {
        header: dashcore::block::Header {
            version: dashcore::block::Version::ONE,
            prev_blockhash: dashcore::BlockHash::from_byte_array([n; 32]),
            merkle_root: dashcore::TxMerkleNode::from_byte_array([n; 32]),
            time: 1_798_668_000 + u32::from(n),
            bits: dashcore::CompactTarget::from_consensus(0x207f_ffff),
            nonce: 0,
        },
        txdata,
    }
}

/// Adds to the second wallet of the store in CONV_DIR what its Platform side leaves: an asset lock of each
/// kind in each state, the invitations of two of them, a registered identity with its key and profile,
/// Platform addresses, a token and a tracked masternode. The library builds and signs each lock's
/// transaction, and its wallet manager hears each block, lock and payment as from the network; the rows of
/// the locks, which need Platform's answers, are stored as the library's own flows store them.
#[test]
#[ignore]
fn conv_platform() {
    use platform_wallet::changeset::PlatformWalletPersistence;
    use dpp::identity::state_transition::asset_lock_proof::InstantAssetLockProof;
    use dpp::identity::state_transition::asset_lock_proof::chain::ChainAssetLockProof;
    use dpp::prelude::AssetLockProof;
    use platform_wallet::AssetLockFundingType as F;
    use platform_wallet::AssetLockStatus as S;
    use platform_wallet::key_wallet_manager::WalletInterface;
    use std::sync::Arc;

    struct Quiet;
    impl dash_spv::EventHandler for Quiet {}
    impl platform_wallet::PlatformEventHandler for Quiet {}

    let net = dir("CONV_DIR");
    build();
    let mnemonic = key_wallet::Mnemonic::from_phrase(
        "legal winner thank year wave sausage worth useful legal winner thank yellow",
    )
    .unwrap();
    let wallet = key_wallet::Wallet::from_seed_bytes(
        *mnemonic.to_seed("TREZOR"),
        key_wallet::Network::Regtest,
        key_wallet::wallet::initialization::WalletAccountCreationOptions::Default,
    )
    .unwrap();
    let w = wallet.compute_wallet_id();
    let keys = Keys(wallet);
    let (p, token) = PersisterOpened::open(config(&net)).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let sdk = dash_sdk::SdkBuilder::new_mock()
            .with_network(key_wallet::Network::Regtest)
            .build()
            .unwrap();
        let manager = platform_wallet::PlatformWalletManager::new(
            Arc::new(sdk),
            Arc::clone(&p),
            Arc::new(Quiet),
        );
        manager.load_from_persistor().await.unwrap();
        let handle = manager.get_wallet(&w).await.unwrap();
        let locks = Arc::clone(handle.asset_locks());
        let wallets = manager.wallet_manager_arc();
        let all: BTreeSet<[u8; 32]> = manager.wallet_ids().await.into_iter().collect();

        // One coin for each lock, and the wallet's own kept out of them.
        let (receive, platform) = {
            let mut wm = wallets.write().await;
            let core = &mut wm.get_wallet_info_mut(&w).unwrap().core_wallet;
            let own: Vec<_> = (core.accounts.all_funding_accounts().iter())
                .flat_map(|a| a.utxos.keys().copied())
                .collect();
            for coin in own {
                core.lock_outpoint(coin);
            }
            let bip44 = &core.accounts.standard_bip44_accounts[&0];
            let receive = bip44.managed_account_type().address_pools()[0].addresses()[&5].address.clone();
            let platform = core.accounts.platform_payment_accounts.values().next().unwrap();
            let platform: Vec<_> = (platform.addresses.addresses().values().take(2))
                .map(|a| key_wallet::PlatformP2PKHAddress::from_address(&a.address).unwrap())
                .collect();
            (receive, platform)
        };
        let funding = Transaction {
            version: 2,
            lock_time: 0,
            input: vec![TxIn {
                previous_output: OutPoint::new(Txid::from_byte_array([0x61; 32]), 0),
                ..Default::default()
            }],
            output: (0..24)
                .map(|_| TxOut { value: 3_000_000, script_pubkey: receive.script_pubkey() })
                .collect(),
            special_transaction_payload: None,
        };
        let mine = |txs: Vec<Transaction>, height: u32| {
            let wallets = Arc::clone(&wallets);
            let all = all.clone();
            async move {
                let block = block(txs, height as u8);
                let mut wm = wallets.write().await;
                wm.process_block_for_wallets(&block, block.block_hash(), height, &all).await;
                for id in &all {
                    wm.update_wallet_synced_height(id, height);
                }
            }
        };
        mine(vec![funding], 107).await;

        let mut rows = AssetLockChangeSet::default();
        let mut invitations = InvitationChangeSet::default();
        let mut registered = None;
        let kinds = [
            F::IdentityRegistration,
            F::IdentityTopUp,
            F::AssetLockShieldedAddressTopUp,
            F::AssetLockAddressTopUp,
        ];
        let states = [
            (S::Consumed, 108),
            (S::ChainLocked, 108),
            (S::RecoveredFromChain, 108),
            (S::InstantSendLocked, 0),
            (S::Broadcast, 0),
            (S::Built, 0),
        ];
        let mut wanted: Vec<(F, S, u32)> = Vec::new();
        for (state, height) in states {
            // A chain scan rebuilds registrations and top-ups alike: one of each is enough.
            let kinds = if state == S::RecoveredFromChain { &kinds[..2] } else { &kinds[..] };
            wanted.extend(kinds.iter().map(|k| (*k, state.clone(), height)));
            if height != 0 && state != S::RecoveredFromChain {
                wanted.push((F::IdentityInvitation, state, height));
            }
        }
        let mut in_block = Vec::new();
        for (n, (kind, status, height)) in wanted.into_iter().enumerate() {
            // The last top-up is another identity's: the first's addresses have run out.
            let identity_index = u32::from(kind == F::IdentityTopUp && status == S::Built);
            let (tx, path) = locks
                .build_asset_lock_transaction(2_500_000, 0, kind, identity_index, &keys)
                .await
                .unwrap_or_else(|e| panic!("{kind:?} {status:?}: {e}"));
            let out_point = OutPoint::new(tx.txid(), 0);
            let chain = || {
                AssetLockProof::Chain(ChainAssetLockProof {
                    core_chain_locked_height: 108,
                    out_point,
                })
            };
            let proof = match &status {
                S::Built | S::Broadcast => None,
                S::InstantSendLocked => Some(AssetLockProof::Instant(InstantAssetLockProof::new(
                    lock(&tx),
                    tx.clone(),
                    0,
                ))),
                _ => Some(chain()),
            };
            match &status {
                S::Built => {}
                S::Broadcast => {
                    wallets.write().await.process_mempool_transaction(&tx, None).await;
                }
                S::InstantSendLocked => {
                    let mut wm = wallets.write().await;
                    wm.process_mempool_transaction(&tx, Some(lock(&tx))).await;
                }
                _ => in_block.push(tx.clone()),
            }
            assert!(height == 0 || height == 108);
            if kind == F::IdentityRegistration && status == S::Consumed {
                registered = proof.as_ref().map(|p| p.create_identifier().unwrap());
            }
            if kind == F::IdentityInvitation {
                let index = u32::from(*path.as_ref().last().unwrap()) & 0x7fff_ffff;
                invitations.invitations.insert(
                    out_point,
                    InvitationEntry {
                        out_point,
                        funding_index: index,
                        amount_duffs: 2_500_000,
                        expiry_unix: 1_799_000_000,
                        created_at_secs: 1_798_668_000,
                        has_inviter: true,
                        status: if status == S::Consumed {
                            InvitationStatus::Claimed
                        } else {
                            InvitationStatus::Created
                        },
                    },
                );
            }
            rows.asset_locks.insert(
                out_point,
                AssetLockEntry {
                    operation_id: None,
                    out_point,
                    transaction: tx,
                    account_index: 0,
                    funding_type: kind,
                    identity_index,
                    amount_duffs: 2_500_000,
                    status,
                    proof,
                    shielded_recipient: (kind == F::AssetLockShieldedAddressTopUp).then(|| [n as u8; 43]),
                },
            );
        }
        mine(in_block, 108).await;
        wallets
            .write()
            .await
            .apply_chain_lock(dashcore::ChainLock {
                block_height: 108,
                block_hash: dashcore::BlockHash::from_byte_array([108; 32]),
                signature: [0; 96].into(),
            });
        mine(Vec::new(), 109).await;

        let pools = {
            let wm = wallets.read().await;
            let info = wm.get_wallet_info(&w).unwrap();
            (info.core_wallet.all_managed_accounts().iter())
                .flat_map(|account| {
                    let of = account.managed_account_type();
                    (of.address_pools().into_iter())
                        .filter(|pool| pool.highest_used().is_some())
                        .map(|pool| AccountAddressPoolEntry {
                            account_type: of.to_account_type(),
                            pool_type: pool.pool_type(),
                            addresses: pool.addresses().values().cloned().collect(),
                        })
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>()
        };
        let me = registered.unwrap();
        let mut owned = entry(0, w, Some(0));
        owned.id = me;
        owned.dpns_names.clear();
        owned.contested_dpns_names.clear();
        owned.dashpay_payments.clear();
        owned.ignored_senders.clear();
        let profile = platform_wallet::DashPayProfile {
            display_name: Some("Fixture".into()),
            bio: Some("a made-up person".into()),
            avatar_url: Some("https://example.org/a.png".into()),
            avatar_hash: Some([4; 32]),
            avatar_fingerprint: Some([5; 8]),
            public_message: Some("hello".into()),
            core_payment_address: Some([vec![0], vec![6; 20]].concat()),
            platform_payment_address: Some([vec![0], vec![7; 20]].concat()),
            shielded_address: Some(vec![8; 43]),
        };
        owned.dashpay_profile = Some(profile.clone());
        let mut identity_key = key(0, 2);
        identity_key.identity_id = me;
        identity_key.wallet_id = Some(w);
        identity_key.derivation_indices = Some(IdentityKeyDerivationIndices {
            identity_index: 0,
            key_index: 0,
        });
        manager.shutdown().await;
        p.store(
            w,
            PlatformWalletChangeSet {
                asset_locks: Some(rows),
                invitations: Some(invitations),
                account_address_pools: pools,
                identities: Some(IdentityChangeSet {
                    identities: [(me, owned)].into(),
                    ..Default::default()
                }),
                identity_keys: Some(IdentityKeysChangeSet {
                    upserts: [((me, 0), identity_key)].into(),
                    ..Default::default()
                }),
                dashpay_profiles: Some([(me, Some(profile))].into()),
                platform_addresses: Some(PlatformAddressChangeSet {
                    addresses: (platform.iter().zip(0..))
                        .map(|(address, n)| PlatformAddressBalanceEntry {
                            wallet_id: w,
                            account_index: 0,
                            address_index: n,
                            address: *address,
                            funds: dash_sdk::platform::address_sync::AddressFunds {
                                balance: 1_000_000_000 * u64::from(n + 1),
                                nonce: n + 3,
                                as_of_height: 4_242,
                            },
                        })
                        .collect(),
                    sync_height: Some(4_242),
                    sync_timestamp: Some(1_798_668_000_000),
                    last_known_recent_block: Some(4_200),
                }),
                token_balances: Some(TokenBalanceChangeSet {
                    balances: [((me, id(0x91)), 77)].into(),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .unwrap();
        p.persist_tracked_masternodes(
            key_wallet::Network::Regtest,
            &[platform_wallet::masternode::TrackedMasternode {
                pro_tx_hash: [0xd4; 32],
                label: Some("my node".into()),
                added_at: 1_798_668_000,
                snapshot: platform_wallet::masternode::TrackedMasternodeSnapshot {
                    ever_listed: true,
                    registration: Some(platform_wallet::masternode::RegistrationDetails {
                        height: 90,
                        collateral: ([0xd5; 32], 1),
                        owner_key_hash: [1; 20],
                        voting_key_hash: [2; 20],
                        operator_public_key: [3; 48],
                        payout_script: receive.script_pubkey().to_bytes(),
                        service_address: Some("203.0.113.5:19999".into()),
                        is_evonode: true,
                        platform_node_id: Some([4; 20]),
                        platform_http_port: Some(443),
                    }),
                    refreshed_at: Some(1_798_668_100),
                    ..Default::default()
                },
            }],
        )
        .unwrap();
    });
    rt.shutdown_timeout(Duration::from_secs(5));
    drop(p);
    drop(token);
    exec(&net.join("wallet.sqlite"), "PRAGMA wal_checkpoint(TRUNCATE)");
}

/// The log a released app leaves of its last writes when it is killed: CONV_OUT gets
/// `wallet.sqlite-wal`, which goes beside the store in CONV_DIR as it is.
#[test]
#[ignore]
fn conv_killed() {
    use platform_wallet::changeset::PlatformWalletPersistence;
    let net = dir("CONV_DIR");
    build();
    let before = crate::sql::sha256_file(&net.join("wallet.sqlite")).unwrap();
    let (p, _token) = PersisterOpened::open(config(&net)).unwrap();
    let state = p.load().unwrap();
    let (w, wallet) = state.wallets.iter().next().unwrap();
    let address = (wallet.wallet_info.accounts.standard_bip44_accounts[&0])
        .managed_account_type()
        .address_pools()[0]
        .addresses()[&7]
        .address
        .clone();
    let (record, coin) = incoming(0x53, &address, 13_000_000, |_| TransactionContext::Mempool);
    p.store(
        *w,
        PlatformWalletChangeSet {
            core: Some(CoreChangeSet {
                records: vec![record],
                new_utxos: vec![coin],
                ..Default::default()
            }),
            ..Default::default()
        },
    )
    .unwrap();
    std::fs::copy(net.join("wallet.sqlite-wal"), dir("CONV_OUT")).unwrap();
    assert_eq!(before, crate::sql::sha256_file(&net.join("wallet.sqlite")).unwrap());
}
