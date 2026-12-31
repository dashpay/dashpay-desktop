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

/// Writes what the released library loads from CONV_DIR to CONV_OUT.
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
