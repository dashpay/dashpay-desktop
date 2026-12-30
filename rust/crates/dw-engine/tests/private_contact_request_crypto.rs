//! #1278: a DashPay contact request through the vault's own contact crypto,
//! as protocol version 15 runs it. Every send and accept first reads
//! DashPay's private contact request store with the wallet's identity keys
//! (`scan_private_document_pages`), and a private request or reply is sealed
//! with the sender's encryption key (`seal_private_contact_request`); the
//! library's trait defaults of both refuse with "private contact requests
//! are not supported by this crypto provider".
//!
//! Two vaults, each holding one wallet with one identity whose keys derive
//! from it: the sender signs a request with its identity signer, seals it
//! with its `VaultContactCrypto`, the recipient's `VaultContactCrypto` opens
//! it and reads the sender's receiving xpub, and the sender's recovers what
//! it sent.

use std::collections::BTreeMap;
use std::str::FromStr;
use std::sync::Arc;

use dash_sdk::platform::dashpay::{
    PRIVATE_CONTACT_REQUEST_DOCUMENT_TYPE_NAME, PrivateContactRequest, ProvedIdentity,
    private_contact_request_identities, private_contact_request_signature,
    private_contact_request_signing_data, private_contact_requests_from_scan,
};
use dash_sdk::platform::private_document_entries::{PrivateDocumentEntries, PrivateDocumentEntry};
use dpp::data_contract::DataContract;
use dpp::data_contract::accessors::v0::DataContractV0Getters;
use dpp::identity::accessors::IdentityGettersV0;
use dpp::identity::v0::IdentityV0;
use dpp::identity::{Identity, KeyID};
use dpp::prelude::Identifier;
use dpp::system_data_contracts::{SystemDataContract, load_system_data_contract};
use dpp::version::PlatformVersion;
use dw_engine::platform::{VaultContactCrypto, VaultIdentitySigner, keys_policy};
use dw_vault::{
    Credential, GrantPurpose, KdfPolicy, MemoryOsStore, SeedDerivation, SignerScope, SystemClock,
    Vault, VaultConfig, VaultSigner, WalletSecret,
};
use key_wallet::Network;
use key_wallet::account::AccountType;
use key_wallet::bip32::{DerivationPath, ExtendedPrivKey};
use platform_wallet::{ContactCryptoProvider, PlatformWalletError, PrivateDocumentKeyPaths};
use zeroize::Zeroizing;

const WALLET: [u8; 32] = [7; 32];
// The keys of a new identity (`keys_policy::registration_specs`): AUTH HIGH
// signs, and the DashPay pair is bound to `contactRequest`.
const SIGNING: KeyID = 2;
const ENCRYPTION: KeyID = 4;
const DECRYPTION: KeyID = 5;
const BLOCK_TIME_MS: u64 = 1_764_000_000_000;

/// One wallet's side: its vault, seed, and identity at DIP-13 index 0.
struct Side {
    _dir: tempfile::TempDir,
    vault: Vault,
    seed: [u8; 64],
    identity: Identity,
}

fn key_path(key_id: KeyID) -> DerivationPath {
    keys_policy::key_path(Network::Testnet, 0, key_id).unwrap()
}

/// A `PlatformIdentity` signer under a `PlatformOp` grant, authorized
/// without a prompt (the vault is unencrypted).
fn identity_key_signer(vault: &Vault) -> VaultSigner {
    let purpose = GrantPurpose::PlatformOp {
        max_duffs: 0,
        max_credits: 1,
    };
    let grant = vault
        .authorize(purpose, Some(&WALLET), Credential::None)
        .unwrap();
    let token = vault
        .redeem_grant(&grant.id, purpose.kind(), Some(&WALLET))
        .unwrap();
    vault
        .platform_signer(&WALLET, &token, SignerScope::PlatformIdentity)
        .unwrap()
}

/// A wallet whose identity has the keys a registration gives it, derived
/// by the vault.
async fn side(seed_byte: u8, id_byte: u8) -> Side {
    let seed = [seed_byte; 64];
    let dir = tempfile::tempdir().unwrap();
    let config = VaultConfig {
        kdf: KdfPolicy::Calibrated,
        os_store: Arc::new(MemoryOsStore::new()),
        clock: Arc::new(SystemClock),
        grant_ttl_secs: 120,
        device_auth: None,
    };
    let vault = Vault::open(
        dir.path().join("vault"),
        Network::Testnet,
        "testnet",
        config,
    )
    .unwrap();
    vault.create(None).unwrap();
    vault
        .store_wallet_secret(
            &WALLET,
            &WalletSecret {
                mnemonic: Zeroizing::new(b"unused".to_vec()),
                mnemonic_passphrase: Zeroizing::new(Vec::new()),
                seed: Zeroizing::new(seed),
                derivation: SeedDerivation::Bip39,
            },
        )
        .unwrap();
    let public_keys = keys_policy::derive_keys(
        &identity_key_signer(&vault),
        0,
        &keys_policy::registration_specs(),
    )
    .await
    .unwrap();
    let identity = Identity::V0(IdentityV0 {
        id: Identifier::from([id_byte; 32]),
        public_keys,
        balance: 0,
        revision: 0,
    });
    Side {
        _dir: dir,
        vault,
        seed,
        identity,
    }
}

impl Side {
    fn crypto(&self) -> VaultContactCrypto {
        VaultContactCrypto::new(self.vault.dashpay_crypto_signer(&WALLET).unwrap()).unwrap()
    }

    fn identity_signer(&self) -> VaultIdentitySigner {
        VaultIdentitySigner::new(identity_key_signer(&self.vault), [0]).unwrap()
    }

    /// The paths the private sync scans this identity's store with
    /// (`PrivateDocumentKeyPaths::add_identity`): its encryption and
    /// decryption keys as a recipient's, its encryption key as a sender's.
    fn scan_paths(&self) -> PrivateDocumentKeyPaths {
        let id = self.identity.id();
        PrivateDocumentKeyPaths {
            recipients: vec![(
                id,
                vec![
                    (ENCRYPTION, key_path(ENCRYPTION)),
                    (DECRYPTION, key_path(DECRYPTION)),
                ],
            )],
            senders: vec![(id, ENCRYPTION, key_path(ENCRYPTION))],
        }
    }
}

fn dashpay() -> DataContract {
    load_system_data_contract(SystemDataContract::Dashpay, PlatformVersion::latest()).unwrap()
}

fn page(entry: Vec<u8>) -> PrivateDocumentEntries {
    PrivateDocumentEntries {
        chunk_power: None,
        total_count: 1,
        entries: vec![PrivateDocumentEntry {
            position: 0,
            block_height: 10,
            block_time_ms: BLOCK_TIME_MS,
            data: entry,
        }],
    }
}

/// The DIP-15 compact xpub: parent fingerprint ‖ chain code ‖ public key.
fn compact(x: &key_wallet::bip32::ExtendedPubKey) -> [u8; 69] {
    [
        &x.parent_fingerprint.to_bytes()[..],
        &x.chain_code.to_bytes()[..],
        &x.public_key.to_compressed()[..],
    ]
    .concat()
    .try_into()
    .unwrap()
}

/// Builds the sender's request to `recipient` as the library's send does:
/// its receiving xpub for the pair, masked account reference, signature by
/// the identity signer, sealed by the contact crypto.
async fn sealed_request(
    sender: &Side,
    recipient: &Side,
    contract: &DataContract,
) -> (PrivateContactRequest, Result<Vec<u8>, PlatformWalletError>) {
    let crypto = sender.crypto();
    let receiving = AccountType::DashpayReceivingFunds {
        index: key_wallet::ChildIndex::ZERO,
        user_identity_id: sender.identity.id().to_buffer(),
        friend_identity_id: recipient.identity.id().to_buffer(),
    }
    .derivation_path(Network::Testnet);
    let xpub = compact(&crypto.receiving_xpub(&receiving).await.unwrap());
    let account_reference = crypto
        .account_reference(&key_path(ENCRYPTION), &xpub, 0, 0)
        .await
        .unwrap();
    let request = PrivateContactRequest {
        account_reference,
        extended_public_key: xpub,
        account_label: Some("Desktop".to_string()),
        auto_accept_proof: None,
        shielded_address: None,
    };
    let version = PlatformVersion::latest();
    let signing_data = private_contact_request_signing_data(
        contract,
        &sender.identity,
        ENCRYPTION,
        &recipient.identity,
        DECRYPTION,
        &request,
        version,
    )
    .unwrap();
    let signing_key = sender.identity.public_keys()[&SIGNING].clone();
    let signature =
        private_contact_request_signature(&sender.identity_signer(), &signing_key, &signing_data)
            .await
            .unwrap();
    let sealed = crypto
        .seal_private_contact_request(
            &key_path(ENCRYPTION),
            contract,
            &sender.identity,
            ENCRYPTION,
            SIGNING,
            &signature,
            &recipient.identity,
            DECRYPTION,
            &request,
            &[0x5a; 32],
            version,
        )
        .await
        .map(|entry| entry.to_vec());
    (request, sealed)
}

fn identities(sides: &[&Side]) -> BTreeMap<Identifier, ProvedIdentity> {
    sides
        .iter()
        .map(|side| {
            (
                side.identity.id(),
                ProvedIdentity {
                    identity: Some(side.identity.clone()),
                    proved_at_height: 100,
                },
            )
        })
        .collect()
}

/// The pre-send read of every send and accept: the store scanned with the
/// wallet's identity keys through the vault, even when it holds nothing.
#[tokio::test]
async fn the_vault_crypto_scans_the_private_store_a_send_reads_first() {
    let wallet = side(0x11, 0xa1).await;
    let contract = dashpay();
    let empty = PrivateDocumentEntries {
        chunk_power: None,
        total_count: 0,
        entries: Vec::new(),
    };
    let scans = wallet
        .crypto()
        .scan_private_document_pages(
            &wallet.scan_paths(),
            contract.id(),
            PRIVATE_CONTACT_REQUEST_DOCUMENT_TYPE_NAME,
            &[(0, &empty)],
        )
        .await
        .expect("the vault's contact crypto scans the private store");
    assert_eq!(scans.len(), 1);
    assert!(scans[0].received.is_empty() && scans[0].sent.is_empty());
    assert!(scans[0].is_complete());
}

/// A request sealed through the sender's vault opens in the recipient's,
/// with the sender's receiving xpub, and the sender's recovers it as sent.
#[tokio::test]
async fn a_private_contact_request_round_trips_through_two_vaults() {
    let sender = side(0x11, 0xa1).await;
    let recipient = side(0x22, 0xb2).await;
    let contract = dashpay();
    let version = PlatformVersion::latest();

    let (request, sealed) = sealed_request(&sender, &recipient, &contract).await;
    let entry = sealed.expect("the vault's contact crypto seals a private contact request");

    let read = |side: &Side| {
        let crypto = side.crypto();
        let paths = side.scan_paths();
        let page = page(entry.clone());
        let contract = contract.clone();
        let known = identities(&[&sender, &recipient]);
        async move {
            let scan = crypto
                .scan_private_document_page(
                    &paths,
                    contract.id(),
                    PRIVATE_CONTACT_REQUEST_DOCUMENT_TYPE_NAME,
                    0,
                    &page,
                )
                .await
                .unwrap();
            assert!(
                private_contact_request_identities(&scan)
                    .keys()
                    .all(|id| known.contains_key(id))
            );
            private_contact_requests_from_scan(&contract, scan, &known, version).unwrap()
        }
    };

    let received = read(&recipient).await;
    assert_eq!(received.rejected, vec![]);
    assert_eq!(received.sent, vec![]);
    assert_eq!(received.received.len(), 1);
    let got = &received.received[0];
    assert_eq!(got.sender_id, sender.identity.id());
    assert_eq!(got.sender_key_id, ENCRYPTION);
    assert_eq!(got.recipient_id, recipient.identity.id());
    assert_eq!(got.recipient_key_id, DECRYPTION);
    assert_eq!(got.request, request);
    let expected_xpub = {
        let master = ExtendedPrivKey::new_master(Network::Testnet, &sender.seed).unwrap();
        let path = AccountType::DashpayReceivingFunds {
            index: key_wallet::ChildIndex::ZERO,
            user_identity_id: sender.identity.id().to_buffer(),
            friend_identity_id: recipient.identity.id().to_buffer(),
        }
        .derivation_path(Network::Testnet);
        let xpriv = master.derive_priv(&path).unwrap();
        compact(&key_wallet::bip32::ExtendedPubKey::from_priv(&xpriv))
    };
    assert_eq!(got.request.extended_public_key, expected_xpub);
    assert_eq!(
        sender
            .crypto()
            .unmask_account_reference(
                &key_path(ENCRYPTION),
                &expected_xpub,
                got.request.account_reference
            )
            .await
            .unwrap(),
        (0, 0)
    );

    let sent = read(&sender).await;
    assert_eq!(sent.rejected, vec![]);
    assert_eq!(sent.received, vec![]);
    assert_eq!(sent.sent.len(), 1);
    assert_eq!(sent.sent[0].recipient_id, recipient.identity.id());
    assert_eq!(sent.sent[0].request, request);
    assert_eq!(sent.sent[0].commitment, got.commitment);
}

/// The scan and seal reach identity keys only: a path outside DIP-13
/// identity authentication is refused before any key is derived.
#[tokio::test]
async fn the_private_document_crypto_refuses_paths_outside_identity_keys() {
    let wallet = side(0x11, 0xa1).await;
    let contract = dashpay();
    let bip44 = DerivationPath::from_str("m/44'/1'/0'/0/0").unwrap();
    let mut paths = wallet.scan_paths();
    paths.senders.push((wallet.identity.id(), 9, bip44.clone()));
    let empty = PrivateDocumentEntries {
        chunk_power: None,
        total_count: 0,
        entries: Vec::new(),
    };
    let refused = wallet
        .crypto()
        .scan_private_document_pages(
            &paths,
            contract.id(),
            PRIVATE_CONTACT_REQUEST_DOCUMENT_TYPE_NAME,
            &[(0, &empty)],
        )
        .await
        .unwrap_err();
    assert!(
        refused.to_string().contains("outside this signer's scope"),
        "{refused}"
    );
}

/// The seal refuses a path outside the identity keys before deriving it.
#[tokio::test]
async fn the_private_contact_request_seal_refuses_paths_outside_identity_keys() {
    let sender = side(0x11, 0xa1).await;
    let recipient = side(0x22, 0xb2).await;
    let contract = dashpay();
    let refused = sender
        .crypto()
        .seal_private_contact_request(
            &DerivationPath::from_str("m/44'/1'/0'/0/0").unwrap(),
            &contract,
            &sender.identity,
            ENCRYPTION,
            SIGNING,
            &[0; 65],
            &recipient.identity,
            DECRYPTION,
            &PrivateContactRequest {
                account_reference: 0,
                extended_public_key: [0; 69],
                account_label: None,
                auto_accept_proof: None,
                shielded_address: None,
            },
            &[0x5a; 32],
            PlatformVersion::latest(),
        )
        .await
        .unwrap_err();
    assert!(
        refused.to_string().contains("outside this signer's scope"),
        "{refused}"
    );
}

/// Once the vault locks, the scan a send reads first is `WalletLocked`, so a
/// send can tell "unlock first" from a bad request.
#[tokio::test]
async fn a_locked_vault_scans_nothing() {
    let wallet = side(0x11, 0xa1).await;
    let contract = dashpay();
    let crypto = wallet.crypto();
    wallet.vault.lock();
    let empty = PrivateDocumentEntries {
        chunk_power: None,
        total_count: 0,
        entries: Vec::new(),
    };
    let locked = crypto
        .scan_private_document_pages(
            &wallet.scan_paths(),
            contract.id(),
            PRIVATE_CONTACT_REQUEST_DOCUMENT_TYPE_NAME,
            &[(0, &empty)],
        )
        .await
        .unwrap_err();
    assert!(
        matches!(locked, PlatformWalletError::WalletLocked),
        "{locked:?}"
    );
}
