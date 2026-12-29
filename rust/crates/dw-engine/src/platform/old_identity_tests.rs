use std::collections::BTreeMap;
use std::sync::Mutex;

use dpp::data_contract::accessors::v0::DataContractV0Getters;
use dpp::data_contract::document_type::accessors::DocumentTypeV0Getters;
use dpp::identity::identity_public_key::v0::IdentityPublicKeyV0;
use dpp::identity::v0::IdentityV0;
use dpp::version::PlatformVersion;

use super::*;

const NET: Network = Network::Testnet;
const OLD: Identifier = Identifier::new([1; 32]);
const MINE: Identifier = Identifier::new([2; 32]);
const OTHER: Identifier = Identifier::new([3; 32]);
const SECRET: [u8; 32] = [7; 32];

fn raw() -> RawKey {
    RawKey::parse(&hex::encode(SECRET), NET).unwrap()
}

fn text() -> BearerSecret {
    BearerSecret::new(hex::encode(SECRET))
}

fn public(level: SecurityLevel) -> IdentityPublicKeyV0 {
    IdentityPublicKeyV0 {
        id: 1,
        purpose: Purpose::AUTHENTICATION,
        security_level: level,
        contract_bounds: None,
        key_type: KeyType::ECDSA_SECP256K1,
        read_only: false,
        data: raw().public.to_vec().into(),
        disabled_at: None,
    }
}

fn holder(id: Identifier, key: IdentityPublicKeyV0) -> Identity {
    Identity::V0(IdentityV0 {
        id,
        public_keys: BTreeMap::from([(key.id, key.into())]),
        balance: 0,
        revision: 0,
    })
}

fn name(label: &str, owner: Identifier) -> DpnsDomainState {
    DpnsDomainState {
        document_id: Identifier::new([9; 32]),
        label: label.into(),
        normalized_label: label.to_lowercase(),
        normalized_parent_domain_name: "dash".into(),
        owner_id: owner,
        records_identity_id: Some(owner),
        price: None,
        created_at_ms: None,
        updated_at_ms: None,
        transferred_at_ms: None,
    }
}

/// Platform with `holders` and `names`. A transfer fails with `fails`, and
/// moves the name when `executes`.
#[derive(Default)]
struct Script {
    holders: Vec<Identity>,
    names: Mutex<Vec<DpnsDomainState>>,
    fails: Option<PlatformError>,
    /// The owner cannot be read once a transfer was sent.
    unread: bool,
    executes: bool,
    sent: Mutex<Vec<(Identifier, Identifier)>>,
}

impl Script {
    fn new(level: SecurityLevel, names: Vec<DpnsDomainState>) -> Self {
        Self {
            holders: vec![holder(OLD, public(level))],
            names: Mutex::new(names),
            executes: true,
            ..Self::default()
        }
    }

    fn sent(&self) -> Vec<(Identifier, Identifier)> {
        self.sent.lock().unwrap().clone()
    }
}

impl OldIdentityNet for Script {
    async fn holders(&self, hash: [u8; 20]) -> Result<Vec<Identity>, PlatformError> {
        assert_eq!(hash, raw().hash);
        Ok(self.holders.clone())
    }

    async fn names(&self, _: Identifier) -> Result<Vec<DpnsDomainState>, PlatformError> {
        Ok(self.names.lock().unwrap().clone())
    }

    async fn domain(&self, name: &str) -> Result<Option<DpnsDomainState>, PlatformError> {
        if self.unread && !self.sent().is_empty() {
            return Err(PlatformError::Unavailable);
        }
        let names = self.names.lock().unwrap();
        Ok(names.iter().find(|n| n.label == name).cloned())
    }

    async fn transfer(
        &self,
        document_id: Identifier,
        (owner, recipient): (Identifier, Identifier),
        key: &IdentityPublicKey,
        signer: &RawKey,
    ) -> Result<(), PlatformError> {
        assert!(signer.can_sign_with(key));
        self.sent.lock().unwrap().push((owner, recipient));
        if self.executes {
            for n in self.names.lock().unwrap().iter_mut() {
                if n.document_id == document_id {
                    n.owner_id = recipient;
                }
            }
        }
        self.fails.clone().map_or(Ok(()), Err)
    }
}

async fn checked(net: &Script) -> OldIdentityCheck {
    check(net, NET, MINE, &text()).await.unwrap()
}

#[test]
fn a_key_parses_from_hex_and_from_either_wif_of_its_network() {
    let secret = || EcdsaSecretKey::from_bytes(&SECRET).unwrap();
    for wif in [
        PrivateKey::new(secret(), NET).to_wif(),
        PrivateKey::new_uncompressed(secret(), NET).to_wif(),
    ] {
        let key = RawKey::parse(&format!(" {wif}\n"), NET).unwrap();
        assert_eq!(key.public, raw().public, "always the compressed key");
        assert!(!format!("{key:?}").contains(&wif));
    }
    let mainnet = PrivateKey::new(secret(), Network::Mainnet).to_wif();
    let refused = |text: &str| RawKey::parse(text, NET).unwrap_err();
    assert_eq!(refused(&mainnet), OldIdentityCheck::WrongNetwork);
    for bad in ["", "alice", &"00".repeat(32), &"zz".repeat(32)] {
        assert_eq!(refused(bad), OldIdentityCheck::NotAKey);
    }
}

#[tokio::test]
async fn a_key_lists_only_the_names_its_identity_owns() {
    let subdomain = DpnsDomainState {
        normalized_parent_domain_name: "alice.dash".into(),
        ..name("pay", OLD)
    };
    let names = vec![name("Alice", OLD), name("sold", OTHER), subdomain];
    for level in [SecurityLevel::CRITICAL, SecurityLevel::HIGH] {
        assert_eq!(
            checked(&Script::new(level, names.clone())).await,
            OldIdentityCheck::Ready {
                identity: OLD.to_string(Encoding::Base58),
                names: vec!["Alice".into()],
            }
        );
    }
    let none = Script::new(SecurityLevel::HIGH, vec![name("sold", OTHER)]);
    assert!(matches!(
        checked(&none).await,
        OldIdentityCheck::NoUsernames { .. }
    ));
}

#[tokio::test]
async fn a_key_that_cannot_move_a_name_says_why_and_signs_nothing() {
    let master = checked(&Script::new(SecurityLevel::MASTER, vec![])).await;
    assert!(matches!(master, OldIdentityCheck::MasterKey { .. }));
    let bound = |contract, document: &str| {
        Some(ContractBounds::SingleContractDocumentType {
            id: contract,
            document_type_name: document.into(),
        })
    };
    let high = || public(SecurityLevel::HIGH);
    let dpns = SystemDataContract::DPNS.id();
    for key in [
        public(SecurityLevel::MEDIUM),
        IdentityPublicKeyV0 {
            purpose: Purpose::TRANSFER,
            ..public(SecurityLevel::CRITICAL)
        },
        IdentityPublicKeyV0 {
            disabled_at: Some(5),
            ..high()
        },
        IdentityPublicKeyV0 {
            contract_bounds: bound(OTHER, DOMAIN),
            ..high()
        },
        IdentityPublicKeyV0 {
            contract_bounds: bound(dpns, "preorder"),
            ..high()
        },
    ] {
        let net = Script {
            holders: vec![holder(OLD, key)],
            names: Mutex::new(vec![name("alice", OLD)]),
            ..Script::default()
        };
        assert!(matches!(
            checked(&net).await,
            OldIdentityCheck::KeyCannotSign { .. }
        ));
        let refused = transfer(&net, NET, (OLD, MINE), "alice", &text()).await;
        assert_eq!(refused.unwrap_err().code(), "invalid_argument");
        assert!(net.sent().is_empty());
    }
    let scoped = IdentityPublicKeyV0 {
        contract_bounds: bound(dpns, DOMAIN),
        ..high()
    };
    assert!(raw().signing_key(&holder(OLD, scoped), 0).is_some());
}

#[tokio::test]
async fn an_unknown_key_and_the_wallets_own_are_told_apart() {
    assert_eq!(
        checked(&Script::default()).await,
        OldIdentityCheck::NoIdentity
    );
    let own = Script {
        holders: vec![holder(MINE, public(SecurityLevel::HIGH))],
        ..Script::default()
    };
    assert_eq!(checked(&own).await, OldIdentityCheck::SameIdentity);
}

#[tokio::test]
async fn a_shared_hash_key_signs_for_the_identity_that_lets_it() {
    let shared = |id, purpose| {
        holder(
            id,
            IdentityPublicKeyV0 {
                purpose,
                key_type: KeyType::ECDSA_HASH160,
                data: raw().hash.to_vec().into(),
                ..public(SecurityLevel::HIGH)
            },
        )
    };
    let net = Script {
        holders: vec![
            shared(MINE, Purpose::AUTHENTICATION),
            shared(OTHER, Purpose::VOTING),
            shared(OLD, Purpose::AUTHENTICATION),
        ],
        names: Mutex::new(vec![name("alice", OLD)]),
        executes: true,
        ..Script::default()
    };
    transfer(&net, NET, (OLD, MINE), "alice", &text())
        .await
        .unwrap();
    assert_eq!(net.sent(), [(OLD, MINE)]);

    let both = Script {
        holders: vec![
            shared(OTHER, Purpose::AUTHENTICATION),
            shared(OLD, Purpose::AUTHENTICATION),
        ],
        names: Mutex::new(vec![name("alice", OLD)]),
        executes: true,
        ..Script::default()
    };
    let ready = OldIdentityCheck::Ready {
        identity: OLD.to_string(Encoding::Base58),
        names: vec!["alice".into()],
    };
    assert_eq!(checked(&both).await, ready, "the one that owns a name");
    transfer(&both, NET, (OLD, MINE), "alice", &text())
        .await
        .unwrap();
    assert_eq!(both.sent(), [(OLD, MINE)]);

    let sold = Script {
        names: Mutex::new(vec![name("alice", OTHER)]),
        ..both
    };
    let refused = transfer(&sold, NET, (OLD, MINE), "alice", &text()).await;
    assert_eq!(refused.unwrap_err().code(), "invalid_argument");
    assert_eq!(
        sold.sent(),
        [(OLD, MINE)],
        "not from the one that was not shown"
    );
}

#[tokio::test]
async fn a_name_of_another_identity_is_refused_and_one_already_here_is_done() {
    let net = Script::new(
        SecurityLevel::HIGH,
        vec![name("theirs", OTHER), name("mine", MINE)],
    );
    let refused = transfer(&net, NET, (OLD, MINE), "theirs", &text()).await;
    assert_eq!(refused.unwrap_err().code(), "invalid_argument");
    let missing = transfer(&net, NET, (OLD, MINE), "nobody", &text()).await;
    assert_eq!(missing.unwrap_err().code(), "invalid_argument");
    transfer(&net, NET, (OLD, MINE), "mine", &text())
        .await
        .unwrap();
    assert!(net.sent().is_empty());
}

#[tokio::test]
async fn a_lost_answer_is_settled_by_who_owns_the_name_now() {
    let lost = PlatformError::BroadcastUnknown {
        artifact: String::new(),
    };
    for executes in [true, false] {
        let net = Script {
            fails: Some(lost.clone()),
            executes,
            ..Script::new(SecurityLevel::HIGH, vec![name("alice", OLD)])
        };
        let moved = transfer(&net, NET, (OLD, MINE), "alice", &text()).await;
        assert_eq!(moved, if executes { Ok(()) } else { Err(lost.clone()) });
        assert_eq!(net.sent(), [(OLD, MINE)], "sent once");
    }
}

#[tokio::test]
async fn a_refusal_is_one_only_when_the_owner_was_read_after_it() {
    let internal = PlatformError::Internal { detail: "x".into() };
    let credits = PlatformError::InsufficientCredits {
        needed: 2,
        available: 1,
    };
    for (fails, unread, code) in [
        (&internal, false, "internal"),
        (&internal, true, "platform.broadcast_unknown"),
        (&credits, true, "platform.insufficient_credits"),
        (&PlatformError::Unavailable, true, "platform.unavailable"),
    ] {
        let net = Script {
            fails: Some(fails.clone()),
            unread,
            executes: false,
            ..Script::new(SecurityLevel::HIGH, vec![name("alice", OLD)])
        };
        let failed = transfer(&net, NET, (OLD, MINE), "alice", &text()).await;
        assert_eq!(failed.unwrap_err().code(), code);
    }
}

#[test]
fn a_read_of_names_that_failed_is_platform_out_of_reach() {
    let failed = PlatformWalletError::InvalidIdentityData("Failed to fetch".into());
    assert_eq!(unread(failed).code(), "platform.unavailable");
    let other = PlatformWalletError::WalletNotFound("w".into());
    let code = PlatformError::from(PlatformWalletError::WalletNotFound("w".into())).code();
    assert_eq!(unread(other).code(), code);
}

#[tokio::test]
async fn the_signature_is_the_given_keys_and_no_others() {
    let (raw, data) = (raw(), b"transition");
    let own: IdentityPublicKey = public(SecurityLevel::HIGH).into();
    let signature = raw.sign(&own, data).await.unwrap();
    dashcore::signer::verify_data_signature(data, signature.as_slice(), &raw.public).unwrap();
    let foreign: IdentityPublicKey = IdentityPublicKeyV0 {
        data: vec![2; 33].into(),
        ..public(SecurityLevel::HIGH)
    }
    .into();
    assert!(!raw.can_sign_with(&foreign));
    assert!(raw.sign(&foreign, data).await.is_err());
}

#[test]
fn the_dpns_contract_still_asks_for_the_level_the_check_uses() {
    let dpns = dpp::system_data_contracts::load_system_data_contract(
        SystemDataContract::DPNS,
        PlatformVersion::latest(),
    )
    .unwrap();
    let domain = dpns.document_type_for_name(DOMAIN).unwrap();
    assert_eq!(domain.security_level_requirement(), SecurityLevel::HIGH);
}
