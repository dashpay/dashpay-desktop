//! Live testnet end-to-end test of bringing an identity into a wallet that
//! has none, with the identity's MASTER key (`takeover_check`,
//! `take_over_identity`).
//!
//! An identity with the three `ECDSA_HASH160` keys Dash Evo Tool gives one is
//! made with raw keys and gets a username. A fresh wallet takes it over with
//! the MASTER key alone, finds it again from its phrase, and signs with the
//! new keys, and publishes a payment address of its own. A second fresh
//! wallet, running as the app runs it, then takes the identity from the
//! first, whose keys are bound to DashPay's contract, and names that address
//! as not its own once its sync has read the profile. Prints what each
//! takeover cost.
//!
//! Run manually with a throwaway testnet phrase (JSON or text file) that has
//! an identity with 0.02 DASH of balance:
//! ```sh
//! DW_TESTNET_OWNER_MNEMONIC_FILE=… \
//!   cargo test -p dw-engine --test testnet_takeover --locked -- --ignored --nocapture
//! ```

use std::collections::BTreeMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use dash_sdk::Sdk;
use dash_sdk::platform::Fetch;
use dash_sdk::platform::dpns_usernames::RegisterDpnsNameInput;
use dash_sdk::platform::transition::put_identity::PutIdentity;
use dash_sdk::platform::transition::transfer_to_addresses::TransferToAddresses;
use dashcore::ecdsa::EcdsaSecretKey;
use dashcore::hashes::hash160;
use dashcore::{Network, PrivateKey};
use dpp::ProtocolError;
use dpp::address_funds::{AddressWitness, PlatformAddress};
use dpp::identity::accessors::IdentityGettersV0;
use dpp::identity::identity_public_key::accessors::v0::IdentityPublicKeyGettersV0;
use dpp::identity::identity_public_key::methods::hash::IdentityPublicKeyHashMethodsV0;
use dpp::identity::identity_public_key::v0::IdentityPublicKeyV0;
use dpp::identity::signer::Signer;
use dpp::identity::{Identity, IdentityPublicKey, KeyType, Purpose, SecurityLevel};
use dpp::platform_value::BinaryData;
use dpp::platform_value::string_encoding::Encoding;
use dpp::prelude::Identifier;
use dw_engine::platform::{
    BearerSecret, DashPay, DashPayStatus, TakeoverCheck, TipChange, TipKind, keys_policy,
};
use dw_engine::{
    DashNetwork, Engine, EngineConfig, EngineEvent, EventSink, ImportOptions, NetworkSession,
    PlatformChange, SessionOptions, WalletId,
};
use dw_vault::{Credential, GrantPurpose, MemoryOsStore, VaultConfig};
use key_wallet::bip32::ExtendedPrivKey;
use zeroize::Zeroizing;

const PASS: &[u8] = b"live-takeover-pass";
/// What the identity to take over starts with, in credits.
const FUNDS: u64 = 1_200_000_000;

/// How long a running wallet may take to name another wallet's address: a
/// pass of its DashPay sync runs every minute at the least.
const NOTICED: Duration = Duration::from_secs(150);

/// How long the masternode list may take to load.
const SYNCED: Duration = Duration::from_secs(600);

/// Says each time a wallet's identities changed, which the app's reads follow.
struct Sink(Mutex<Sender<()>>);
impl EventSink for Sink {
    fn emit(&self, event: EngineEvent) {
        if let EngineEvent::Platform {
            change: PlatformChange::Identities,
            ..
        } = event
        {
            let _ = self.0.lock().unwrap().send(());
        }
    }
}

fn phrase(var: &str) -> Zeroizing<String> {
    let path = std::env::var(var).unwrap_or_else(|_| panic!("set {var}"));
    let raw = Zeroizing::new(std::fs::read_to_string(path).expect("read the phrase file"));
    let json = serde_json::from_str::<serde_json::Value>(&raw).ok();
    let field = json.as_ref().and_then(|v| {
        v.get("phrase")
            .or_else(|| v.get("mnemonic"))
            .and_then(|s| s.as_str())
    });
    Zeroizing::new(field.unwrap_or(&raw).trim().to_owned())
}

/// Signs as any of its raw keys, for identities and for Platform addresses.
struct RawKeys(Vec<[u8; 32]>);

impl std::fmt::Debug for RawKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RawKeys(..)")
    }
}

fn private(secret: &[u8; 32]) -> PrivateKey {
    PrivateKey::new(
        EcdsaSecretKey::from_bytes(secret).unwrap(),
        Network::Testnet,
    )
}

fn hash_of(secret: &[u8; 32]) -> [u8; 20] {
    hash160::Hash::hash(&private(secret).public_key().to_bytes()).to_byte_array()
}

impl RawKeys {
    fn fresh(count: u8, run: u64) -> Self {
        Self((0..count).map(|i| fresh_secret(run, i)).collect())
    }

    #[allow(clippy::result_large_err)]
    fn sign_as(&self, hash: [u8; 20], data: &[u8]) -> Result<BinaryData, ProtocolError> {
        let secret = (self.0.iter())
            .find(|s| hash_of(s) == hash)
            .ok_or_else(|| ProtocolError::ExternalSignerError("no such key".into()))?;
        let signature = dashcore::signer::sign(data, secret)
            .map_err(|e| ProtocolError::ExternalSignerError(e.to_string()))?;
        Ok(signature.to_vec().into())
    }

    fn has(&self, hash: [u8; 20]) -> bool {
        self.0.iter().any(|s| hash_of(s) == hash)
    }
}

#[async_trait]
impl Signer<IdentityPublicKey> for RawKeys {
    async fn sign(&self, k: &IdentityPublicKey, data: &[u8]) -> Result<BinaryData, ProtocolError> {
        self.sign_as(k.public_key_hash()?, data)
    }

    async fn sign_create_witness(
        &self,
        _: &IdentityPublicKey,
        _: &[u8],
    ) -> Result<AddressWitness, ProtocolError> {
        unreachable!("an identity key signs no address input")
    }

    fn can_sign_with(&self, k: &IdentityPublicKey) -> bool {
        k.public_key_hash().is_ok_and(|hash| self.has(hash))
    }
}

#[async_trait]
impl Signer<PlatformAddress> for RawKeys {
    async fn sign(&self, a: &PlatformAddress, data: &[u8]) -> Result<BinaryData, ProtocolError> {
        self.sign_as(*a.hash(), data)
    }

    async fn sign_create_witness(
        &self,
        address: &PlatformAddress,
        data: &[u8],
    ) -> Result<AddressWitness, ProtocolError> {
        let signature = self.sign_as(*address.hash(), data)?;
        Ok(AddressWitness::P2pkh { signature })
    }

    fn can_sign_with(&self, address: &PlatformAddress) -> bool {
        self.has(*address.hash())
    }
}

/// A new recovery phrase.
fn words() -> String {
    let phrase = dw_vault::mnemonic::generate(12, key_wallet::mnemonic::Language::English);
    String::from_utf8(phrase.unwrap().to_vec()).unwrap()
}

/// A key of this run: throwaway, and never the same twice.
fn fresh_secret(run: u64, index: u8) -> [u8; 32] {
    let mut seed = [0u8; 32];
    let noise = words();
    seed[..20].copy_from_slice(&hash160::Hash::hash(noise.as_bytes()).to_byte_array());
    seed[20..28].copy_from_slice(&run.to_le_bytes());
    seed[31] = index;
    seed
}

struct Live {
    _dir: tempfile::TempDir,
    engine: Engine,
    session: Arc<NetworkSession>,
    wallet: WalletId,
    dashpay: Arc<DashPay>,
    identities_changed: Receiver<()>,
}

impl Live {
    fn open(phrase: &str) -> Self {
        let dir = dw_testutil::private_tempdir();
        let config = EngineConfig {
            data_root: dir.path().join("data"),
            worker_threads: Some(2),
            vault: VaultConfig {
                os_store: Arc::new(MemoryOsStore::new()),
                ..VaultConfig::default()
            },
        };
        let (changed, identities_changed) = channel();
        let engine = Engine::new(config, Arc::new(Sink(Mutex::new(changed)))).unwrap();
        let session = engine
            .block_on(engine.open_network(DashNetwork::Testnet, SessionOptions::default()))
            .unwrap();
        engine
            .block_on(session.set_trusted_quorums_only(true))
            .unwrap();
        engine
            .block_on(session.vault_op(|v| v.create(Some(PASS))))
            .unwrap();
        let wallet = engine
            .block_on(session.import_wallet(
                Zeroizing::new(phrase.as_bytes().to_vec()),
                Zeroizing::new(Vec::new()),
                ImportOptions::default(),
            ))
            .unwrap();
        Self {
            dashpay: session.dashpay(wallet),
            _dir: dir,
            engine,
            session,
            wallet,
            identities_changed,
        }
    }

    fn grant(&self, purpose: GrantPurpose) -> String {
        let wallet = self.wallet;
        let grant = self
            .session
            .vault_op(move |v| v.authorize(purpose, Some(&wallet.0), Credential::Passphrase(PASS)));
        self.engine.block_on(grant).unwrap().id
    }

    fn discover(&self) -> u32 {
        let grant = self.grant(GrantPurpose::IdentityScan);
        let found = self.dashpay.discover_identities(grant);
        self.engine.block_on(found).unwrap()
    }

    fn check(&self, key: &str) -> TakeoverCheck {
        let check = self.dashpay.takeover_check(BearerSecret::new(key.into()));
        self.engine.block_on(check).unwrap()
    }

    fn take(&self, identity: Identifier, key: &str, max_credits: u64) {
        let grant = self.grant(GrantPurpose::PlatformOp {
            max_duffs: 0,
            max_credits,
        });
        let key = BearerSecret::new(key.into());
        let taken = (self.dashpay).take_over_identity(shown(identity), key, grant);
        self.engine.block_on(taken).unwrap();
    }

    /// Runs the wallet as the app does: with SPV, whose masternode list alone
    /// says which Platform proofs count.
    fn start(&self) {
        self.engine
            .block_on(self.session.set_trusted_quorums_only(false))
            .unwrap();
        self.engine.block_on(self.session.start_spv()).unwrap();
    }

    /// Waits until the masternode list proves what Platform answers.
    fn proven(&self, identity: Identifier) {
        let started = Instant::now();
        loop {
            let read = self.dashpay.tip_addresses(shown(identity), None);
            match self.engine.block_on(read) {
                Ok(_) => break,
                Err(e) if started.elapsed() > SYNCED => panic!("no proven read: {e:?}"),
                Err(_) => std::thread::sleep(Duration::from_secs(3)),
            }
        }
        let after = started.elapsed().as_secs();
        eprintln!("[live] a wallet proves its reads after {after} s");
    }

    /// Publishes the wallet's next Platform address in `identity`'s profile.
    fn publish_own_address(&self, identity: Identifier) -> String {
        let id = shown(identity);
        let next = (self.dashpay).preview_tip_address(id.clone(), TipKind::Platform);
        let address = self.engine.block_on(next).unwrap();
        let now = self.dashpay.tip_addresses(id.clone(), None);
        let change = TipChange {
            revision: self.engine.block_on(now).unwrap().revision,
            kind: TipKind::Platform,
            address: Some(address.clone()),
        };
        let grant = self.grant(GrantPurpose::PlatformOp {
            max_duffs: 0,
            max_credits: 300_000_000,
        });
        let published = self.dashpay.update_tip_address(id, change, grant);
        self.engine.block_on(published).unwrap();
        address
    }

    /// Waits until the wallet names `address`, reading only when its
    /// identities changed, as the app does.
    fn names_as_another_wallets(&self, identity: Identifier, address: &str) {
        let taken = Instant::now();
        loop {
            let read = self.dashpay.unowned_tip_addresses(shown(identity));
            if let Ok(found) = self.engine.block_on(read)
                && found.platform.as_deref() == Some(address)
            {
                let after = taken.elapsed().as_secs();
                eprintln!("[live] the old wallet's address was named after {after} s");
                return;
            }
            let left = NOTICED.saturating_sub(taken.elapsed());
            (self.identities_changed.recv_timeout(left)).expect("the address is named in time");
        }
    }

    fn holds(&self, identity: Identifier, name: &str) {
        let mine = self.dashpay.identities().unwrap();
        assert_eq!(mine.len(), 1);
        assert_eq!(mine[0].identity, shown(identity));
        assert!(mine[0].has_dashpay_keys);
        assert!(mine[0].names.iter().any(|n| n == name), "{:?}", mine[0]);
        assert_eq!(mine[0].main_name.as_deref(), Some(name));
    }
}

fn shown(id: Identifier) -> String {
    id.to_string(Encoding::Base58)
}

fn wallet_key(phrase: &str, index: u32, slot: u32) -> [u8; 32] {
    let seed = dw_vault::mnemonic::derive_secret(phrase.as_bytes(), b"", false)
        .unwrap()
        .seed;
    let path = keys_policy::key_path(Network::Testnet, index, slot).unwrap();
    let master = ExtendedPrivKey::new_master(Network::Testnet, &seed[..]).unwrap();
    let key = master.derive_priv(&path).unwrap();
    *key.private_key.to_bytes()
}

fn live_sdk(engine: &Engine) -> Sdk {
    engine.block_on(async {
        let provider = rs_sdk_trusted_context_provider::TrustedHttpContextProvider::new(
            Network::Testnet,
            None,
            std::num::NonZeroUsize::new(256).unwrap(),
        )
        .expect("trusted context provider");
        dash_sdk::SdkBuilder::new_testnet()
            .with_context_provider(provider)
            .build()
            .expect("build testnet SDK")
    })
}

async fn fetched(sdk: &Sdk, id: Identifier) -> Identity {
    Identity::fetch(sdk, id).await.unwrap().unwrap()
}

/// An identity as Dash Evo Tool makes one, with a username, paid by `owner`.
async fn evo_tool_identity(
    sdk: &Sdk,
    owner: Identity,
    owner_keys: &RawKeys,
    keys: &RawKeys,
    name: &str,
) -> Identifier {
    let funding = PlatformAddress::P2pkh(hash_of(&keys.0[3]));
    owner
        .transfer_credits_to_addresses(sdk, [(funding, FUNDS)].into(), None, owner_keys, None)
        .await
        .expect("fund the address");
    let auth = Purpose::AUTHENTICATION;
    let public: BTreeMap<u32, IdentityPublicKey> = [
        (auth, SecurityLevel::MASTER),
        (auth, SecurityLevel::HIGH),
        (Purpose::TRANSFER, SecurityLevel::CRITICAL),
    ]
    .into_iter()
    .zip(0u32..)
    .map(|((purpose, security_level), id)| {
        let key = IdentityPublicKeyV0 {
            id,
            purpose,
            security_level,
            contract_bounds: None,
            key_type: KeyType::ECDSA_HASH160,
            read_only: false,
            data: hash_of(&keys.0[id as usize]).to_vec().into(),
            disabled_at: None,
        };
        (id, key.into())
    })
    .collect();
    let new = Identity::new_with_id_and_keys(Identifier::default(), public, sdk.version()).unwrap();
    let mut tries = 0;
    let identity = loop {
        let made = new
            .put_with_address_funding_fetching_nonces(
                sdk,
                [(funding, FUNDS - 200_000_000)].into(),
                None,
                keys,
                keys,
                None,
            )
            .await;
        match made {
            Ok((identity, _, _)) => break identity,
            // A node that has not seen the funding yet.
            Err(e) if tries < 10 && e.to_string().contains("does not exist") => {
                tries += 1;
                tokio::time::sleep(std::time::Duration::from_secs(3)).await;
            }
            Err(e) => panic!("create the identity: {e:?}"),
        }
    };
    let input = RegisterDpnsNameInput {
        label: name.to_owned(),
        identity_public_key: identity.public_keys()[&1].clone(),
        identity: identity.clone(),
        signer: RawKeys(keys.0.clone()),
        preorder_callback: None,
        contest_fund: None,
    };
    sdk.register_dpns_name(input).await.expect("the username");
    identity.id()
}

#[test]
#[ignore = "live Dash Platform testnet; makes an identity and takes it over twice"]
fn an_identity_of_another_app_comes_into_a_fresh_wallet_with_its_master_key() {
    let owner_phrase = phrase("DW_TESTNET_OWNER_MNEMONIC_FILE");
    let owner = Live::open(&owner_phrase);
    assert!(owner.discover() >= 1, "the owner needs an identity");
    let paying = owner.dashpay.identities().unwrap().remove(0);
    let sdk = live_sdk(&owner.engine);
    let run = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let name = format!("takeover-{}", run.as_secs());
    let keys = RawKeys::fresh(4, run.as_secs());
    let owner_keys = RawKeys(
        (0..8)
            .map(|i| wallet_key(&owner_phrase, paying.index, i))
            .collect(),
    );
    let old = owner.engine.block_on(async {
        let id = Identifier::from_string(&paying.identity, Encoding::Base58).unwrap();
        let payer = fetched(&sdk, id).await;
        evo_tool_identity(&sdk, payer, &owner_keys, &keys, &name).await
    });
    eprintln!("[live] {} owns {name}", shown(old));
    let read = || owner.engine.block_on(fetched(&sdk, old));

    let first_phrase = words();
    let first = Live::open(&first_phrase);
    let high = first.check(&private(&keys.0[1]).to_wif());
    let identity = shown(old);
    assert_eq!(high, TakeoverCheck::NotMaster { identity });
    let master = private(&keys.0[0]).to_wif();
    let before = read();
    let TakeoverCheck::Ready {
        identity,
        names,
        balance,
        max_fee,
        has_contacts,
    } = first.check(&master)
    else {
        panic!("the MASTER key takes over");
    };
    assert_eq!((identity, names), (shown(old), vec![name.clone()]));
    assert_eq!((balance, has_contacts), (before.balance(), false));
    first.take(old, &master, max_fee);
    first.holds(old, &name);
    let cost = |before: &Identity, after: &Identity| {
        let cost = before.balance() - after.balance();
        eprintln!("[live] the takeover cost {cost} credits, at most {max_fee}");
        assert!(cost <= max_fee);
    };
    let after = read();
    cost(&before, &after);
    let enabled = after.public_keys().values().filter(|k| !k.is_disabled());
    assert_eq!(
        enabled.map(|k| k.id()).collect::<Vec<_>>(),
        [3, 4, 5, 6, 7, 8]
    );
    let status = first.dashpay.status().unwrap();
    assert!(matches!(status, DashPayStatus::Ready { .. }), "{status:?}");
    let identity = shown(old);
    assert_eq!(
        first.check(&master),
        TakeoverCheck::AlreadyHere { identity }
    );
    first.take(old, &master, max_fee);
    assert_eq!(
        read().revision(),
        after.revision(),
        "a second try sends nothing"
    );

    let restored = Live::open(&first_phrase);
    assert_eq!(restored.discover(), 1, "the phrase finds it");
    restored.holds(old, &name);
    let second_name = format!("{name}-b");
    let grant = restored.grant(GrantPurpose::PlatformOp {
        max_duffs: 0,
        max_credits: 400_000_000,
    });
    let register = (restored.dashpay).register_name(shown(old), second_name.clone(), grant);
    restored.engine.block_on(register).unwrap();
    eprintln!("[live] the restored wallet registered {second_name} with the new keys");

    let second_phrase = words();
    let second = Live::open(&second_phrase);
    restored.start();
    second.start();
    restored.proven(old);
    let address = restored.publish_own_address(old);
    let identity = shown(old);
    let own = restored.dashpay.unowned_tip_addresses(identity);
    assert_eq!(restored.engine.block_on(own).unwrap().platform, None);

    second.proven(old);
    let master = private(&wallet_key(&first_phrase, 0, 0)).to_wif();
    let before = read();
    let TakeoverCheck::Ready { names, max_fee, .. } = second.check(&master) else {
        panic!("a wallet's own MASTER key takes over too");
    };
    assert_eq!(names.len(), 2);
    second.take(old, &master, max_fee);
    cost(&before, &read());
    assert_eq!(second.dashpay.identities().unwrap().len(), 1);
    second.names_as_another_wallets(old, &address);
    let identity = shown(old);
    let back = private(&wallet_key(&second_phrase, 0, 0)).to_wif();
    assert_eq!(first.check(&back), TakeoverCheck::LeftWallet { identity });
}
