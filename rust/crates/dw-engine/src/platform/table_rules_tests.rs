//! The rules (`CHECK`) of the wallet file's tables. SQLite refuses a row that breaks one as it
//! is written, and the store a file that holds one, so no value the app stores may break any.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use dashcore::{InstantLock, Network, OutPoint, Transaction, Txid};
use key_wallet::account::derivation::AccountDerivation;
use key_wallet::account::{Account, AccountType, StandardAccountType};
use key_wallet::bip32::DerivationPath;
use key_wallet::managed_account::address_pool::{
    AddressInfo, AddressPoolType, AddressState, PublicKeyType,
};
use key_wallet::wallet::Wallet;
use key_wallet::wallet::initialization::WalletAccountCreationOptions;
use platform_wallet::changeset::{
    AccountAddressPoolEntry, AccountRegistrationEntry, AssetLockChangeSet, AssetLockEntry,
    ContactChangeSet, ContactRequestEntry, CoreChangeSet, DismissalChange, DpnsNameSaleStatus,
    DpnsNameStateChangeSet, DpnsNameStateEntry, IdentityScanStateEntry, InvitationChangeSet,
    InvitationEntry, InvitationStatus, PendingContactCrypto, PendingContactCryptoOp,
    PlatformWalletChangeSet, PlatformWalletPersistence, ProviderKeyAccountEntry,
    ProviderKeyExtendedPubKey, ReceivedContactRequestKey, SentContactRequestKey,
    WalletMetadataEntry,
};
use platform_wallet::masternode::TrackedMasternode;
use platform_wallet::{AssetLockFundingType, AssetLockStatus, EstablishedContact};
use platform_wallet_storage::{SqlitePersister, SqlitePersisterConfig};
use rusqlite::Connection;

use super::journal_tests::{id, identities, identity, request};
use crate::session::WALLET_DB_FILE;

const W: [u8; 32] = [0xAA; 32];

/// Each rule as "table: what it asks".
const RULES: &[&str] = &[
    "account_registrations: account_type IN ('standard', 'standard_bip44', 'standard_bip32', 'coinjoin', 'identity_registration', 'identity_topup', 'identity_topup_unbound', 'identity_invitation', 'asset_lock_address_topup', 'asset_lock_shielded_topup', 'provider_voting', 'provider_owner', 'provider_operator', 'provider_platform', 'dashpay_receiving', 'dashpay_external', 'platform_payment')",
    "asset_locks: operation_id IS NULL OR (typeof(operation_id) = 'blob' AND length(operation_id) = 16)",
    "asset_locks: shielded_recipient IS NULL OR (typeof(shielded_recipient) = 'blob' AND length(shielded_recipient) = 43)",
    "asset_locks: status IN ('built', 'broadcast', 'is_locked', 'chain_locked', 'consumed', 'recovered_from_chain')",
    "contacts: state IN ('sent', 'received', 'established')",
    "core_address_pool: key_type IS NULL OR key_type IN (0, 1, 2)",
    "core_address_pool: pool_type IN (0, 1, 2, 3)",
    "core_address_pool: used IN (0, 1)",
    "core_address_pool_retired: key_type IS NULL OR key_type IN (0, 1, 2)",
    "core_address_pool_retired: pool_type IN (0, 1, 2, 3)",
    "core_address_pool_retired: used IN (0, 1)",
    "core_dismissed_txids: abandoned IN (0, 1)",
    "core_instant_locks: verified IN (0, 1)",
    "dashpay_profiles: profile_format IN (0, 1)",
    "dpns_name_states: (status = 'owned') = (counterparty_id IS NULL)",
    "dpns_name_states: price IS NULL OR price >= 0",
    "dpns_name_states: status IN ('owned', 'sold', 'transferred')",
    "identities: entry_format IN (0, 1)",
    "identity_scan_failed_indices: failed_index >= 0",
    "identity_scan_states: complete = 0 OR unlocated_gap = 0",
    "identity_scan_states: complete IN (0, 1)",
    "identity_scan_states: probed_from >= 0",
    "identity_scan_states: probed_through >= probed_from",
    "identity_scan_states: unlocated_gap IN (0, 1)",
    "invitations: status IN ('created', 'claimed', 'reclaimed')",
    "meta_contact: length(key) BETWEEN 1 AND 128",
    "meta_global: length(key) BETWEEN 1 AND 128",
    "meta_identity: length(key) BETWEEN 1 AND 128",
    "meta_platform_address: length(key) BETWEEN 1 AND 128",
    "meta_store_generation: id = 0",
    "meta_token: length(key) BETWEEN 1 AND 128",
    "meta_wallet: length(key) BETWEEN 1 AND 128",
    "pending_contact_crypto: kind IN ('register_receiving', 'register_external', 'contact_info_decrypt', 'auto_accept')",
    "shielded_viewing_keys: account_index BETWEEN 0 AND 4294967295",
    "tracked_masternodes: length(pro_tx_hash) = 32",
    "tracked_masternodes: network IN ('mainnet', 'testnet', 'devnet', 'regtest')",
    "wallets: network IN ('mainnet', 'testnet', 'devnet', 'regtest')",
];

/// What a rule allows and nothing here stores: what older versions wrote, a lock the app's
/// repair puts back as not verified, and in the pools put away the kinds that a contact's
/// account does not have.
const NOT_STORED: &[&str] = &[
    "account_registrations.account_type: standard",
    "core_address_pool_retired.key_type: 1, 2",
    "core_address_pool_retired.pool_type: 0, 1, 3",
    "core_instant_locks.verified: 0",
    "dashpay_profiles.profile_format: 0",
    "identities.entry_format: 0",
];

fn open(dir: &Path) -> SqlitePersister {
    SqlitePersister::open(SqlitePersisterConfig::new(dir.join(WALLET_DB_FILE))).unwrap()
}

/// What is between the parenthesis at the start of `sql` and the one that ends it.
fn in_parentheses(sql: &str) -> &str {
    let mut depth = 0;
    for (at, c) in sql.char_indices() {
        match c {
            '(' => depth += 1,
            ')' if depth == 1 => return &sql[1..at],
            ')' => depth -= 1,
            _ => {}
        }
    }
    panic!("no end: {sql}")
}

fn rules(file: &Path) -> BTreeSet<(String, String)> {
    let conn = Connection::open(file).unwrap();
    let mut tables = conn
        .prepare("SELECT name, sql FROM sqlite_master WHERE type = 'table' AND sql IS NOT NULL")
        .unwrap();
    let tables: Vec<(String, String)> = tables
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let mut rules = BTreeSet::new();
    for (table, sql) in tables {
        for (at, word) in sql.match_indices("CHECK") {
            let asks = in_parentheses(sql[at + word.len()..].trim_start());
            let asks: Vec<&str> = asks.split_whitespace().collect();
            rules.insert((table.clone(), asks.join(" ")));
        }
    }
    rules
}

/// The column of a rule that names all it allows, and those.
fn allowed(asks: &str) -> Option<(&str, BTreeSet<String>)> {
    let (before, list) = asks.split_once(" IN (")?;
    let column = before.rsplit(' ').next()?;
    let values = list.trim_end_matches(')').split(',');
    let values = values.map(|v| v.trim().trim_matches('\'').to_owned());
    Some((column, values.collect()))
}

fn outpoint(n: u8) -> OutPoint {
    OutPoint::new(Txid::from_byte_array([n; 32]), 0)
}

fn networks() -> [Network; 4] {
    [
        Network::Mainnet,
        Network::Testnet,
        Network::Devnet,
        Network::Regtest,
    ]
}

fn metadata(network: Network) -> PlatformWalletChangeSet {
    PlatformWalletChangeSet {
        wallet_metadata: Some(WalletMetadataEntry {
            network,
            wallet_group_id: W,
            birth_height: 1,
        }),
        ..Default::default()
    }
}

fn asset_locks() -> AssetLockChangeSet {
    use AssetLockStatus as S;
    let of = [
        S::Built,
        S::Broadcast,
        S::InstantSendLocked,
        S::ChainLocked,
        S::Consumed,
        S::RecoveredFromChain,
        S::DrainCompleted,
    ];
    let locks = of.into_iter().zip(1..).map(|(status, n)| {
        let entry = AssetLockEntry {
            operation_id: (n == 1).then_some([1; 16]),
            shielded_recipient: (n == 1).then_some([1; 43]),
            out_point: outpoint(n),
            transaction: Transaction {
                version: 3,
                lock_time: 0,
                input: Vec::new(),
                output: Vec::new(),
                special_transaction_payload: None,
            },
            account_index: 0,
            funding_type: AssetLockFundingType::IdentityRegistration,
            identity_index: n.into(),
            amount_duffs: 1_000,
            status,
            proof: None,
        };
        (entry.out_point, entry)
    });
    AssetLockChangeSet {
        asset_locks: locks.collect(),
        removed: BTreeSet::new(),
    }
}

fn contacts() -> ContactChangeSet {
    let (me, sent, received, both) = (1, 2, 3, 4);
    let entry = |from, to| ContactRequestEntry {
        request: request(from, to, 1),
    };
    let key = |recipient| SentContactRequestKey {
        owner_id: id(me),
        recipient_id: id(recipient),
    };
    let mut contacts = ContactChangeSet::default();
    contacts.sent_requests.insert(key(sent), entry(me, sent));
    contacts.incoming_requests.insert(
        ReceivedContactRequestKey {
            owner_id: id(me),
            sender_id: id(received),
        },
        entry(received, me),
    );
    let established = EstablishedContact::new(id(both), request(me, both, 1), request(both, me, 1));
    contacts.established.insert(key(both), established);
    contacts
}

fn contact_setup() -> Vec<PendingContactCrypto> {
    use PendingContactCryptoOp as Op;
    let ops = [
        Op::RegisterReceiving,
        Op::RegisterExternal {
            encrypted_public_key: vec![1; 96],
            our_decryption_key_index: 0,
            contact_encryption_key_index: 0,
        },
        Op::ContactInfoDecrypt,
        Op::AutoAccept,
    ];
    let queued = |op| PendingContactCrypto {
        owner_identity_id: id(1),
        contact_id: id(2),
        op,
        enqueued_at_ms: 1,
    };
    ops.into_iter().map(queued).collect()
}

fn invitations() -> InvitationChangeSet {
    use InvitationStatus as S;
    let of = [S::Created, S::Claimed, S::Reclaimed].into_iter().zip(20..);
    let entries = of.map(|(status, n)| {
        let entry = InvitationEntry {
            out_point: outpoint(n),
            funding_index: n.into(),
            amount_duffs: 1_000,
            expiry_unix: 2,
            created_at_secs: 1,
            has_inviter: true,
            status,
        };
        (entry.out_point, entry)
    });
    InvitationChangeSet {
        invitations: entries.collect(),
        removed: BTreeSet::new(),
    }
}

fn names() -> DpnsNameStateChangeSet {
    use DpnsNameSaleStatus as S;
    let of = [
        S::Owned,
        S::Sold { to: id(2) },
        S::Transferred { to: id(3) },
    ];
    let entries = of.into_iter().zip(30..).map(|(status, n)| {
        let entry = DpnsNameStateEntry {
            document_id: id(n),
            wallet_identity_id: id(1),
            label: format!("name{n}"),
            normalized_label: format!("name{n}"),
            normalized_parent_domain_name: "dash".into(),
            price: (n == 30).then_some(5),
            status,
            created_at_ms: None,
            updated_at_ms: None,
            transferred_at_ms: None,
            last_synced_at_ms: 1,
        };
        (entry.document_id, entry)
    });
    DpnsNameStateChangeSet {
        names: entries.collect(),
        removed: BTreeSet::new(),
    }
}

/// An account whose key can change.
const CONTACT: AccountType = AccountType::DashpayExternalAccount {
    index: 0,
    user_identity_id: [1; 32],
    friend_identity_id: [2; 32],
};

fn account_types() -> Vec<AccountType> {
    let standard = |standard_account_type| AccountType::Standard {
        index: 0,
        standard_account_type,
    };
    vec![
        standard(StandardAccountType::BIP44Account),
        standard(StandardAccountType::BIP32Account),
        AccountType::CoinJoin { index: 0 },
        AccountType::IdentityRegistration,
        AccountType::IdentityTopUp {
            registration_index: 0,
        },
        AccountType::IdentityTopUpNotBoundToIdentity,
        AccountType::IdentityInvitation,
        AccountType::AssetLockAddressTopUp,
        AccountType::AssetLockShieldedAddressTopUp,
        AccountType::ProviderVotingKeys,
        AccountType::ProviderOwnerKeys,
        AccountType::ProviderOperatorKeys,
        AccountType::ProviderPlatformKeys,
        AccountType::DashpayReceivingFunds {
            index: 0,
            user_identity_id: [1; 32],
            friend_identity_id: [2; 32],
        },
        CONTACT,
        AccountType::PlatformPayment {
            account: 0,
            key_class: 0,
        },
    ]
}

/// The accounts of a wallet with their pools, and one of them with another key since.
fn accounts() -> [PlatformWalletChangeSet; 2] {
    let wallet = |seed| {
        let options = WalletAccountCreationOptions::Default;
        Wallet::from_seed_bytes([seed; 64], Network::Regtest, options).unwrap()
    };
    let (of, another) = (wallet(7), wallet(8));
    let xpub = |of: &Wallet| {
        of.accounts
            .account_of_type(account_types()[0])
            .unwrap()
            .account_xpub
    };
    let account = |account_type, of| AccountRegistrationEntry {
        account_type,
        account_xpub: xpub(of),
    };
    let (operator, node) = (
        AccountType::ProviderOperatorKeys,
        AccountType::ProviderPlatformKeys,
    );
    let bls = of.accounts.bls_account_of_type(operator).unwrap();
    let eddsa = of.accounts.eddsa_account_of_type(node).unwrap();
    let keys = [
        (
            operator,
            ProviderKeyExtendedPubKey::Bls(bls.bls_public_key.clone()),
        ),
        (
            node,
            ProviderKeyExtendedPubKey::EdDSA(eddsa.ed25519_public_key.clone()),
        ),
    ];
    let keys = keys.map(
        |(account_type, extended_public_key)| ProviderKeyAccountEntry {
            account_type,
            extended_public_key,
        },
    );
    let key = xpub(&of).public_key;
    // The store asks that the addresses of a contact's account come from its key.
    let contact = Account::new(None, CONTACT, xpub(&of), Network::Regtest).unwrap();
    let address = |index| {
        contact
            .derive_address_at(AddressPoolType::Absent, index, None)
            .unwrap()
    };
    let ecdsa = || Some(PublicKeyType::ECDSA(key.to_compressed().to_vec()));
    let pool = |account_type, pool_type, keys: Vec<(Option<PublicKeyType>, AddressState)>| {
        let addresses = keys
            .into_iter()
            .zip(0..)
            .map(|((public_key, state), index)| AddressInfo {
                address: address(index),
                public_key,
                index,
                path: DerivationPath::default(),
                state,
            });
        AccountAddressPoolEntry {
            account_type,
            pool_type,
            addresses: addresses.collect(),
        }
    };
    let types = account_types();
    let free = AddressState::Available;
    let pools = vec![
        pool(
            types[0],
            AddressPoolType::External,
            vec![(ecdsa(), AddressState::Used), (None, free)],
        ),
        pool(types[0], AddressPoolType::Internal, vec![(None, free)]),
        pool(
            CONTACT,
            AddressPoolType::Absent,
            vec![(ecdsa(), AddressState::Used), (None, free)],
        ),
        pool(
            operator,
            AddressPoolType::Absent,
            vec![(Some(PublicKeyType::BLS(vec![1; 48])), free)],
        ),
        pool(
            node,
            AddressPoolType::AbsentHardened,
            vec![(Some(PublicKeyType::EdDSA(vec![1; 32])), free)],
        ),
    ];
    let ordinary = types.into_iter().filter(|t| ![operator, node].contains(t));
    [
        PlatformWalletChangeSet {
            account_registrations: ordinary.map(|t| account(t, &of)).collect(),
            provider_key_account_registrations: keys.into(),
            account_address_pools: pools,
            ..Default::default()
        },
        PlatformWalletChangeSet {
            account_registrations: vec![account(CONTACT, &another)],
            ..Default::default()
        },
    ]
}

fn core() -> CoreChangeSet {
    let locked = Txid::from_byte_array([40; 32]);
    let lock = InstantLock {
        txid: locked,
        ..Default::default()
    };
    CoreChangeSet {
        instant_locks_for_non_final_records: BTreeMap::from([(locked, lock)]),
        dismissal_changes: vec![
            DismissalChange::Dismissed(Txid::from_byte_array([41; 32])),
            DismissalChange::Abandoned(Txid::from_byte_array([42; 32])),
        ],
        ..Default::default()
    }
}

fn scans() -> [IdentityScanStateEntry; 3] {
    let unfinished = IdentityScanStateEntry {
        probed_through: 5,
        failed_indices: vec![2],
        unlocated_gap: true,
        ..Default::default()
    };
    let complete = IdentityScanStateEntry {
        complete: true,
        probed_through: 5,
        ..Default::default()
    };
    [Default::default(), unfinished, complete]
}

/// A rule that the library adds or changes is looked at here first.
#[test]
fn the_rules_of_the_tables_are_these() {
    let dir = dw_testutil::private_tempdir();
    drop(open(dir.path()));
    let found = rules(&dir.path().join(WALLET_DB_FILE));
    let found: Vec<String> = found
        .iter()
        .map(|(t, asks)| format!("{t}: {asks}"))
        .collect();
    assert_eq!(found, RULES, "{found:#?}");
}

/// Each word and number a rule names is stored by what stands for it in the app, and the file
/// opens again.
#[test]
fn a_file_with_every_allowed_word_opens_again() {
    let dir = dw_testutil::private_tempdir();
    let store = open(dir.path());
    for (network, n) in networks().into_iter().zip(1..) {
        store.store([n; 32], metadata(network)).unwrap();
        let node = TrackedMasternode {
            pro_tx_hash: [n; 32],
            label: None,
            added_at: 1,
            snapshot: Default::default(),
        };
        store.persist_tracked_masternodes(network, &[node]).unwrap();
    }
    store.store(W, metadata(Network::Regtest)).unwrap();
    let [accounts, rotated] = accounts();
    let me = PlatformWalletChangeSet {
        dashpay_profiles: Some(BTreeMap::from([(id(1), Some(Default::default()))])),
        core: Some(core()),
        ..identities(vec![identity(1, Some(0), &[])])
    };
    let each = [
        accounts,
        rotated,
        me,
        PlatformWalletChangeSet {
            asset_locks: Some(asset_locks()),
            invitations: Some(invitations()),
            dpns_name_states: Some(names()),
            ..Default::default()
        },
        PlatformWalletChangeSet {
            contacts: Some(contacts()),
            pending_contact_crypto_added: contact_setup(),
            ..Default::default()
        },
    ];
    for changes in each {
        store.store(W, changes).unwrap();
    }
    for (scan, n) in scans().into_iter().zip(1..) {
        let scanned = PlatformWalletChangeSet {
            identity_scan_state: Some(scan),
            ..Default::default()
        };
        store.store([n; 32], scanned).unwrap();
    }
    drop(store);

    let file = dir.path().join(WALLET_DB_FILE);
    let conn = Connection::open(&file).unwrap();
    let mut missing = BTreeMap::new();
    for (table, asks) in &rules(&file) {
        let Some((column, allowed)) = allowed(asks) else {
            continue;
        };
        let select = format!(
            "SELECT DISTINCT CAST({column} AS TEXT) FROM {table} WHERE {column} IS NOT NULL"
        );
        let stored: BTreeSet<String> = conn
            .prepare(&select)
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let left: Vec<_> = allowed.difference(&stored).cloned().collect();
        if !left.is_empty() {
            missing.insert(format!("{table}.{column}"), left);
        }
    }
    drop(conn);
    let missing: Vec<String> = (missing.into_iter())
        .map(|(column, left)| format!("{column}: {}", left.join(", ")))
        .collect();
    assert_eq!(missing, NOT_STORED, "{missing:#?}");
    drop(open(dir.path()));
}
