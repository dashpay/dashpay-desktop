//! Live testnet end-to-end test of moving a username with a raw key of the
//! identity that owns it (`old_identity_check`, `old_identity_transfer`).
//!
//! The owner wallet registers a fresh username; the recipient wallet, which
//! has never seen the owner, then moves it with the owner's private key
//! alone, and has it among its own names.
//!
//! Run manually with two throwaway testnet phrases (JSON or text files) that
//! each have an identity with a little balance:
//! ```sh
//! DW_TESTNET_OWNER_MNEMONIC_FILE=… DW_TESTNET_RECIPIENT_MNEMONIC_FILE=… \
//!   cargo test -p dw-engine --test testnet_old_identity --locked -- --ignored --nocapture
//! ```

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use dashcore::{Network, PrivateKey};
use dw_engine::platform::{BearerSecret, DashPay, OldIdentityCheck, keys_policy};
use dw_engine::{
    DashNetwork, Engine, EngineConfig, EngineEvent, EventSink, ImportOptions, NetworkSession,
    SessionOptions, WalletId,
};
use dw_vault::{Credential, GrantPurpose, MemoryOsStore, VaultConfig};
use key_wallet::bip32::ExtendedPrivKey;
use zeroize::Zeroizing;

const PASS: &[u8] = b"live-old-identity-pass";
/// The AUTHENTICATION keys of an identity by id (`keys_policy`).
const MASTER: u32 = 0;
const HIGH: u32 = 2;

struct Sink;
impl EventSink for Sink {
    fn emit(&self, _event: EngineEvent) {}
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

struct Live {
    _dir: tempfile::TempDir,
    engine: Engine,
    session: Arc<NetworkSession>,
    wallet: WalletId,
    dashpay: Arc<DashPay>,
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
        let engine = Engine::new(config, Arc::new(Sink)).unwrap();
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
        let live = Self {
            dashpay: session.dashpay(wallet),
            _dir: dir,
            engine,
            session,
            wallet,
        };
        let grant = live.grant(GrantPurpose::IdentityScan);
        let found = live
            .engine
            .block_on(live.dashpay.discover_identities(grant));
        assert!(found.unwrap() >= 1, "the wallet needs an identity");
        live
    }

    fn grant(&self, purpose: GrantPurpose) -> String {
        let wallet = self.wallet;
        let grant = self
            .session
            .vault_op(move |v| v.authorize(purpose, Some(&wallet.0), Credential::Passphrase(PASS)));
        self.engine.block_on(grant).unwrap().id
    }

    fn identity(&self) -> (String, u32) {
        let me = self.dashpay.identities().unwrap().remove(0);
        (me.identity, me.index)
    }
}

/// The WIF a user would have kept of identity `index`'s key `id`.
fn raw_key(phrase: &str, index: u32, id: u32) -> String {
    let seed = dw_vault::mnemonic::derive_secret(phrase.as_bytes(), b"", false)
        .unwrap()
        .seed;
    let path = keys_policy::key_path(Network::Testnet, index, id).unwrap();
    let master = ExtendedPrivKey::new_master(Network::Testnet, &seed[..]).unwrap();
    let key = master.derive_priv(&path).unwrap();
    PrivateKey::new(key.private_key.clone(), Network::Testnet).to_wif()
}

#[test]
#[ignore = "live Dash Platform testnet; registers a username and moves it"]
fn a_username_moves_with_a_raw_key_of_an_identity_the_wallet_does_not_hold() {
    let owner_phrase = phrase("DW_TESTNET_OWNER_MNEMONIC_FILE");
    let owner = Live::open(&owner_phrase);
    let (old, index) = owner.identity();
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let name = format!("oldid-{}", secs.as_secs());
    let grant = owner.grant(GrantPurpose::PlatformOp {
        max_duffs: 0,
        max_credits: 400_000_000,
    });
    let register = owner
        .dashpay
        .register_name(old.clone(), name.clone(), grant);
    let registered = owner.engine.block_on(register).unwrap();
    eprintln!("[live] {old} registered {name}: {registered:?}");

    let recipient = Live::open(&phrase("DW_TESTNET_RECIPIENT_MNEMONIC_FILE"));
    let (mine, _) = recipient.identity();
    assert_ne!(old, mine);
    let check = |id| {
        let key = BearerSecret::new(raw_key(&owner_phrase, index, id));
        let check = recipient.dashpay.old_identity_check(mine.clone(), key);
        recipient.engine.block_on(check).unwrap()
    };
    let identity = old.clone();
    assert_eq!(check(MASTER), OldIdentityCheck::MasterKey { identity });
    let OldIdentityCheck::Ready { identity, names } = check(HIGH) else {
        panic!("the HIGH key moves names");
    };
    assert_eq!(identity, old);
    assert!(names.contains(&name), "{names:?}");

    let transfer = || {
        let key = BearerSecret::new(raw_key(&owner_phrase, index, HIGH));
        let (to, from, name) = (mine.clone(), old.clone(), name.clone());
        let moved = (recipient.dashpay).old_identity_transfer(to, from, name, key);
        recipient.engine.block_on(moved)
    };
    transfer().unwrap();
    transfer().expect("a second try finds it done");
    let refresh = recipient.dashpay.refresh_usernames(mine.clone());
    recipient.engine.block_on(refresh).unwrap();
    let me = recipient.dashpay.identities().unwrap().remove(0);
    eprintln!("[live] {mine} now has {:?}", me.names);
    assert!(me.names.contains(&name));
    if let OldIdentityCheck::Ready { names, .. } = check(HIGH) {
        assert!(!names.contains(&name), "it left the old identity");
    }
}
