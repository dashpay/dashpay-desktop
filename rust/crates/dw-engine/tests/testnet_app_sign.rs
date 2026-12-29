//! Live Dash Platform Testnet end-to-end test for `dashpay://sign`
//! (DIP pasta-app-connect "Transition Signing").
//!
//! Exercises the real URI parser (`dw-uri`), real vault grant (`dw-vault`),
//! real engine review/signing/broadcast (`dw-engine` + `SdkSign`), and real
//! Dash Platform Testnet proof confirmation and stale-nonce replay handling.
//!
//! Run manually with a throwaway testnet mnemonic JSON/text file:
//! ```sh
//! DW_TESTNET_SIGN_MNEMONIC_FILE=~/.config/dashwallet-desktop/po-testnet-wallet.json \
//!   cargo test -p dw-engine --test testnet_app_sign --locked -- --ignored --nocapture
//! ```

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use dash_sdk::platform::Fetch;
use dpp::identity::accessors::IdentityGettersV0;
use dpp::identity::identity_public_key::accessors::v0::IdentityPublicKeyGettersV0;
use dpp::identity::{Identity, Purpose};
use dpp::platform_value::BinaryData;
use dpp::platform_value::string_encoding::Encoding;
use dpp::prelude::Identifier;
use dpp::serialization::PlatformSerializable;
use dpp::state_transition::StateTransition;
use dpp::state_transition::identity_credit_transfer_transition::IdentityCreditTransferTransition;
use dpp::state_transition::identity_credit_transfer_transition::v0::IdentityCreditTransferTransitionV0;
use dw_engine::platform::{DashPay, SignError, SignSheet, SignWarning};
use dw_engine::{
    DashNetwork, Engine, EngineConfig, EngineEvent, EventSink, ImportOptions, NetworkSession,
    SessionOptions, WalletId,
};
use dw_uri::connect::{NetworkSel, Status};
use dw_uri::sign::{MAX_SIGN_URI_BYTES_OS, MAX_SIGN_URI_BYTES_SCANNER, SignUri};
use dw_vault::{Credential, GrantPurpose, MemoryOsStore, VaultConfig};
use zeroize::Zeroizing;

/// Throwaway testnet e2e recipient identity (`TCzHeAhp1QRqW4wuZzZrs4wiBR3m3vnQDxJsbk1uFWd`).
const TESTNET_RECIPIENT: &str = "TCzHeAhp1QRqW4wuZzZrs4wiBR3m3vnQDxJsbk1uFWd";
const TRANSFER_CREDITS: u64 = 100_000;
const TEST_PASS: &[u8] = b"live-sign-e2e-pass";

struct Sink;
impl EventSink for Sink {
    fn emit(&self, _event: EngineEvent) {}
}

fn read_mnemonic_file(path: &str) -> Zeroizing<Vec<u8>> {
    let raw = std::fs::read_to_string(path).expect("read DW_TESTNET_SIGN_MNEMONIC_FILE");
    let trimmed = raw.trim();
    if trimmed.starts_with('{') {
        let v: serde_json::Value = serde_json::from_str(trimmed).expect("parse mnemonic JSON file");
        let phrase = v
            .get("mnemonic")
            .or_else(|| v.get("phrase"))
            .and_then(|s| s.as_str())
            .expect("JSON file must have `mnemonic` or `phrase`");
        Zeroizing::new(phrase.trim().as_bytes().to_vec())
    } else {
        Zeroizing::new(trimmed.as_bytes().to_vec())
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn build_sign_uri_string(network_code: &str, exp: u64, st: &StateTransition) -> String {
    let bytes = st.serialize_to_bytes().expect("serialize unsigned ST");
    let st_b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&bytes);
    format!(
        "dashpay://sign?v=2&n={network_code}&exp={exp}&st={st_b64}&cb=https%3A%2F%2Fgov.dashhq.org%2Fcb"
    )
}

struct LiveWallet {
    _dir: tempfile::TempDir,
    engine: Engine,
    session: Arc<NetworkSession>,
    wallet_id: WalletId,
    dashpay: Arc<DashPay>,
    found: u32,
}

/// Opens a fresh testnet engine with an encrypted vault, imports `mnemonic`
/// and discovers its identities from live Dash Platform.
fn open_live_wallet(mnemonic: Zeroizing<Vec<u8>>) -> LiveWallet {
    let dir = dw_testutil::private_tempdir();
    let engine = Engine::new(
        EngineConfig {
            data_root: dir.path().join("data"),
            worker_threads: Some(2),
            vault: VaultConfig {
                os_store: Arc::new(MemoryOsStore::new()),
                ..VaultConfig::default()
            },
        },
        Arc::new(Sink),
    )
    .unwrap();

    let session = engine
        .block_on(engine.open_network(DashNetwork::Testnet, SessionOptions::default()))
        .unwrap();
    engine
        .block_on(session.set_trusted_quorums_only(true))
        .unwrap();

    engine
        .block_on(session.vault_op(|v| v.create(Some(TEST_PASS))))
        .unwrap();
    let wallet_id = engine
        .block_on(session.import_wallet(
            mnemonic,
            Zeroizing::new(Vec::new()),
            ImportOptions {
                name: Some("Live Testnet E2E".into()),
                ..ImportOptions::default()
            },
        ))
        .unwrap();

    let dashpay = session.dashpay(wallet_id);

    let scan_grant = engine
        .block_on(session.vault_op(move |v| {
            v.authorize(
                GrantPurpose::IdentityScan,
                Some(&wallet_id.0),
                Credential::Passphrase(TEST_PASS),
            )
        }))
        .unwrap()
        .id;
    let found = engine
        .block_on(dashpay.discover_identities(scan_grant))
        .unwrap();
    eprintln!("[live-e2e] discovered {found} testnet identity(ies)");
    LiveWallet {
        _dir: dir,
        engine,
        session,
        wallet_id,
        dashpay,
        found,
    }
}

fn app_sign_grant(wallet: &LiveWallet, sheet: &SignSheet) -> String {
    let wallet_id = wallet.wallet_id;
    let (identity, transition_hash, key_id) = (
        sheet.identity_id,
        sheet.transition_hash_bytes,
        sheet.signing_key.key_id,
    );
    wallet
        .engine
        .block_on(wallet.session.vault_op(move |v| {
            v.authorize(
                GrantPurpose::AppSign {
                    identity,
                    transition_hash,
                    key_id,
                },
                Some(&wallet_id.0),
                Credential::Passphrase(TEST_PASS),
            )
        }))
        .unwrap()
        .id
}

#[test]
#[ignore = "live Dash Platform testnet e2e test; writes a small testnet credit transfer"]
fn live_testnet_dashpay_sign_credit_transfer_and_stale_replay() {
    let file = std::env::var("DW_TESTNET_SIGN_MNEMONIC_FILE")
        .expect("set DW_TESTNET_SIGN_MNEMONIC_FILE to a throwaway testnet mnemonic file");
    let mnemonic = read_mnemonic_file(&file);

    let LiveWallet {
        _dir,
        engine,
        session,
        wallet_id,
        dashpay,
        found,
    } = open_live_wallet(mnemonic);
    assert!(found >= 1, "testnet wallet must hold at least one identity");

    let summaries = dashpay.identities().unwrap();
    let me = summaries
        .first()
        .expect("at least one discovered identity")
        .clone();
    eprintln!(
        "[live-e2e] using identity {} (index {}, main_name={:?}, balance={:?})",
        me.identity, me.index, me.main_name, me.balance
    );

    let owner_id = Identifier::from_string(&me.identity, Encoding::Base58).unwrap();
    let recipient_id = Identifier::from_string(TESTNET_RECIPIENT, Encoding::Base58).unwrap();
    assert_ne!(
        owner_id, recipient_id,
        "choose a sender distinct from TESTNET_RECIPIENT"
    );

    // Build a standalone read-only testnet SDK client to inspect live on-chain
    // nonce & balances before and after `dashpay://sign` executes.
    let sdk = live_sdk(&engine);

    let (before_owner, before_nonce, before_recipient_balance) = engine.block_on(async {
        let owner = Identity::fetch(&sdk, owner_id)
            .await
            .expect("fetch sender identity")
            .expect("sender exists on testnet");
        let nonce = sdk
            .get_identity_nonce(owner_id, false, None)
            .await
            .expect("fetch sender nonce");
        let rec = Identity::fetch(&sdk, recipient_id)
            .await
            .expect("fetch recipient identity")
            .expect("recipient exists on testnet");
        (owner, nonce, rec.balance())
    });
    eprintln!(
        "[live-e2e] before: owner balance={}, nonce={}, keys={:?}, recipient balance={}",
        before_owner.balance(),
        before_nonce,
        before_owner
            .public_keys()
            .values()
            .map(|k| (k.id(), k.purpose(), k.security_level(), k.is_disabled()))
            .collect::<Vec<_>>(),
        before_recipient_balance
    );
    assert!(
        before_owner
            .public_keys()
            .values()
            .any(|k| !k.is_disabled() && k.purpose() == Purpose::TRANSFER),
        "sender identity must have an enabled TRANSFER key for credit transfer test"
    );

    // Construct a REAL unsigned IdentityCreditTransferTransition with next live nonce.
    let unsigned = StateTransition::IdentityCreditTransfer(IdentityCreditTransferTransition::V0(
        IdentityCreditTransferTransitionV0 {
            identity_id: owner_id,
            recipient_id,
            amount: TRANSFER_CREDITS,
            nonce: before_nonce + 1,
            user_fee_increase: 0,
            signature_public_key_id: 0,
            signature: BinaryData::default(),
        },
    ));

    // Encode into a real `dashpay://sign` URI and parse via `dw-uri`.
    let exp = now_secs() + 600;
    let uri_str = build_sign_uri_string("t", exp, &unsigned);
    let parsed: SignUri =
        dw_uri::sign::parse(&uri_str, MAX_SIGN_URI_BYTES_OS).expect("parse dashpay://sign URI");
    assert_eq!(parsed.network, NetworkSel::Testnet);
    assert_eq!(
        parsed.callback.as_ref().map(|c| c.host()),
        Some("gov.dashhq.org")
    );

    // Negative check 1: wrong network (`n=m`) refuses before network read.
    let mainnet_uri = dw_uri::sign::parse(
        &build_sign_uri_string("m", exp, &unsigned),
        MAX_SIGN_URI_BYTES_OS,
    )
    .unwrap();
    let net_err = engine
        .block_on(dashpay.app_sign_sheet(mainnet_uri))
        .unwrap_err();
    assert_eq!(net_err, SignError::Network);
    assert_eq!(net_err.status(), Some(Status::Failed));

    // Negative check 2: expired `exp` refuses with `SignError::Stale` (`ac=stale`).
    let expired_uri = dw_uri::sign::parse(
        &build_sign_uri_string("t", now_secs().saturating_sub(10), &unsigned),
        MAX_SIGN_URI_BYTES_OS,
    )
    .unwrap();
    let exp_err = engine
        .block_on(dashpay.app_sign_sheet(expired_uri))
        .unwrap_err();
    assert_eq!(exp_err, SignError::Stale);
    assert_eq!(exp_err.status(), Some(Status::Stale));

    // Step 1: Load the live approval sheet from Dash Platform Testnet.
    let sheet = engine
        .block_on(dashpay.app_sign_sheet(parsed.clone()))
        .expect("app_sign_sheet on live testnet");
    eprintln!(
        "[live-e2e] sheet loaded: kind={}, summary={:?}, key=#{} ({} {}), warnings={:?}",
        sheet.kind,
        sheet.summary,
        sheet.signing_key.key_id,
        sheet.signing_key.purpose,
        sheet.signing_key.security_level,
        sheet.warnings
    );
    assert_eq!(sheet.identity, me.identity);
    assert_eq!(sheet.signing_key.purpose, "TRANSFER");
    assert_eq!(sheet.signing_key.security_level, "CRITICAL");
    assert!(!sheet.raw_fields_json.is_empty());

    // Step 2: Authorize an explicit passphrase-backed `AppSign` grant bound to
    // `(identity, transition_hash, key_id)`.
    let (grant_id_bytes, grant_hash_bytes, grant_key_id) = (
        sheet.identity_id,
        sheet.transition_hash_bytes,
        sheet.signing_key.key_id,
    );
    let grant = engine
        .block_on(session.vault_op(move |v| {
            v.authorize(
                GrantPurpose::AppSign {
                    identity: grant_id_bytes,
                    transition_hash: grant_hash_bytes,
                    key_id: grant_key_id,
                },
                Some(&wallet_id.0),
                Credential::Passphrase(TEST_PASS),
            )
        }))
        .unwrap()
        .id;

    // Step 3: Sign as given and broadcast LIVE to Dash Platform Testnet, waiting
    // for cryptographic proof confirmation.
    let done = engine
        .block_on(dashpay.app_sign_approve(parsed.clone(), grant))
        .expect("app_sign_approve live broadcast & proof confirmation");
    eprintln!(
        "[live-e2e] CONFIRMED ON TESTNET! tx_id={}, identity={}, key_id={}",
        done.transaction_id, done.identity, done.key_id
    );
    assert_eq!(done.identity, me.identity);
    assert_eq!(done.key_id, sheet.signing_key.key_id);
    assert_eq!(done.transaction_id.len(), 64);

    // Step 4: Verify live on-chain state changed (nonce incremented & recipient credited).
    let (after_nonce, after_recipient_balance) = engine.block_on(async {
        sdk.refresh_identity_nonce(&owner_id).await;
        let nonce = sdk
            .get_identity_nonce(owner_id, false, None)
            .await
            .expect("fetch sender nonce after");
        let rec = Identity::fetch(&sdk, recipient_id)
            .await
            .expect("fetch recipient after")
            .expect("recipient exists");
        (nonce, rec.balance())
    });
    eprintln!(
        "[live-e2e] after: sender nonce={} (was {}), recipient balance={} (delta=+{})",
        after_nonce,
        before_nonce,
        after_recipient_balance,
        after_recipient_balance.saturating_sub(before_recipient_balance)
    );
    assert_eq!(after_nonce, before_nonce + 1, "sender nonce must increment");
    assert_eq!(
        after_recipient_balance,
        before_recipient_balance + TRANSFER_CREDITS,
        "recipient must receive exact transferred credits"
    );

    // Step 5: Build a DIFFERENT transition reusing the now-spent nonce
    // (`before_nonce + 1`, different amount) and verify live Dash Platform
    // Testnet rejects it and `dw-engine` maps it to `SignError::Stale` (`ac=stale`).
    let stale_st = StateTransition::IdentityCreditTransfer(IdentityCreditTransferTransition::V0(
        IdentityCreditTransferTransitionV0 {
            identity_id: owner_id,
            recipient_id,
            amount: TRANSFER_CREDITS + 1,
            nonce: before_nonce + 1,
            user_fee_increase: 0,
            signature_public_key_id: 0,
            signature: BinaryData::default(),
        },
    ));
    let stale_parsed = dw_uri::sign::parse(
        &build_sign_uri_string("t", now_secs() + 600, &stale_st),
        MAX_SIGN_URI_BYTES_OS,
    )
    .unwrap();
    let stale_sheet = engine
        .block_on(dashpay.app_sign_sheet(stale_parsed.clone()))
        .expect("sheet for stale-nonce transition");
    let (stale_id, stale_hash, stale_key) = (
        stale_sheet.identity_id,
        stale_sheet.transition_hash_bytes,
        stale_sheet.signing_key.key_id,
    );
    let stale_grant = engine
        .block_on(session.vault_op(move |v| {
            v.authorize(
                GrantPurpose::AppSign {
                    identity: stale_id,
                    transition_hash: stale_hash,
                    key_id: stale_key,
                },
                Some(&wallet_id.0),
                Credential::Passphrase(TEST_PASS),
            )
        }))
        .unwrap()
        .id;
    let stale_err = engine
        .block_on(dashpay.app_sign_approve(stale_parsed, stale_grant))
        .unwrap_err();
    eprintln!(
        "[live-e2e] spent-nonce transition returned: {stale_err:?} (status={:?})",
        stale_err.status()
    );
    assert_eq!(stale_err, SignError::Stale);
    assert_eq!(stale_err.status(), Some(Status::Stale));

    engine.block_on(engine.shutdown()).unwrap();
    eprintln!("[live-e2e] ALL LIVE TESTNET CHECKS PASSED!");
}

/// Runs each `dashpay://sign` URI in `DW_TESTNET_SIGN_URI_FILE` (one per line;
/// blank lines and `#` comments skipped) through the real parser and engine
/// against live testnet, printing each approval sheet as one JSON line
/// (`[sign-uri] {...}`). With `DW_TESTNET_SIGN_APPROVE=1` it then approves
/// each request under a passphrase `AppSign` grant, as the app's Approve
/// button does, and broadcasts it.
///
/// ```sh
/// DW_TESTNET_SIGN_MNEMONIC_FILE=wallet.json DW_TESTNET_SIGN_URI_FILE=uris.txt \
///   DW_TESTNET_SIGN_APPROVE=1 \
///   cargo test -p dw-engine --test testnet_app_sign --locked \
///   live_testnet_dashpay_sign_uri_file -- --ignored --nocapture
/// ```
#[test]
#[ignore = "live Dash Platform testnet; approves and broadcasts the given requests when DW_TESTNET_SIGN_APPROVE=1"]
fn live_testnet_dashpay_sign_uri_file() {
    let mnemonic_file = std::env::var("DW_TESTNET_SIGN_MNEMONIC_FILE")
        .expect("set DW_TESTNET_SIGN_MNEMONIC_FILE to a throwaway testnet mnemonic file");
    let uri_file = std::env::var("DW_TESTNET_SIGN_URI_FILE")
        .expect("set DW_TESTNET_SIGN_URI_FILE to a file of dashpay://sign URIs");
    let approve = std::env::var("DW_TESTNET_SIGN_APPROVE").is_ok_and(|v| v == "1");
    let uris: Vec<String> = std::fs::read_to_string(&uri_file)
        .expect("read DW_TESTNET_SIGN_URI_FILE")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_owned)
        .collect();

    let wallet = open_live_wallet(read_mnemonic_file(&mnemonic_file));
    for s in wallet.dashpay.identities().unwrap() {
        eprintln!(
            "[sign-uri] wallet identity {} (index {}, name {:?})",
            s.identity, s.index, s.main_name
        );
    }

    let mut failures = 0;
    for (n, uri) in uris.iter().enumerate() {
        let report = |stage: &str, value: serde_json::Value| {
            println!(
                "[sign-uri] {}",
                serde_json::json!({ "line": n + 1, "stage": stage, "result": value })
            );
        };
        let link = match dw_uri::sign::parse(uri, MAX_SIGN_URI_BYTES_OS) {
            Ok(link) => link,
            Err(refusal) => {
                failures += 1;
                report(
                    "parse",
                    serde_json::json!({ "refused": format!("{refusal:?}") }),
                );
                continue;
            }
        };
        let fits_entered = uri.len() <= MAX_SIGN_URI_BYTES_SCANNER;
        let sheet = match wallet
            .engine
            .block_on(wallet.dashpay.app_sign_sheet(link.clone()))
        {
            Ok(sheet) => sheet,
            Err(e) => {
                failures += 1;
                report(
                    "sheet",
                    serde_json::json!({ "error": format!("{e:?}"), "ac": format!("{:?}", e.status()) }),
                );
                continue;
            }
        };
        let mut shown = serde_json::to_value(&sheet).unwrap();
        shown["uri_bytes"] = uri.len().into();
        shown["fits_paste_and_scan_limit"] = fits_entered.into();
        report("sheet", shown);
        if !approve {
            continue;
        }
        let grant = app_sign_grant(&wallet, &sheet);
        match wallet
            .engine
            .block_on(wallet.dashpay.app_sign_approve(link, grant))
        {
            Ok(done) => report("approve", serde_json::to_value(&done).unwrap()),
            Err(e) => {
                failures += 1;
                report(
                    "approve",
                    serde_json::json!({ "error": format!("{e:?}"), "ac": format!("{:?}", e.status()) }),
                );
            }
        }
    }
    wallet.engine.block_on(wallet.engine.shutdown()).unwrap();
    assert_eq!(failures, 0, "{failures} request(s) were refused or failed");
}

/// Live testnet: an IdentityUpdate adding one MEDIUM DECRYPTION key bound to
/// the ModerationCharters `submittedCharter` type, with the added key's own
/// proof-of-possession signature (what Yappr's `charterKeyInCreation` sends),
/// is described and signed with the MASTER key. Only with
/// `DW_TESTNET_SIGN_ADD_KEY=1` is it approved and broadcast, which adds a
/// key the identity can never remove: use a throwaway identity.
#[test]
#[ignore = "live Dash Platform testnet; with DW_TESTNET_SIGN_ADD_KEY=1 adds a bound key to the wallet's first identity"]
fn live_testnet_dashpay_sign_identity_update_adds_bound_key() {
    use dpp::identity::contract_bounds::ContractBounds;
    use dpp::identity::{KeyType, SecurityLevel};
    use dpp::secp256k1::{PublicKey, SecretKey};
    use dpp::serialization::Signable;
    use dpp::state_transition::identity_update_transition::IdentityUpdateTransition;
    use dpp::state_transition::identity_update_transition::v0::IdentityUpdateTransitionV0;
    use dpp::state_transition::public_key_in_creation::IdentityPublicKeyInCreation;
    use dpp::state_transition::public_key_in_creation::v0::IdentityPublicKeyInCreationV0;

    const CHARTERS: &str = "EG7RGfV8fDTayC2FyVr8HwdpJh3fXDbVztcfE94UmN88";
    let file = std::env::var("DW_TESTNET_SIGN_MNEMONIC_FILE")
        .expect("set DW_TESTNET_SIGN_MNEMONIC_FILE to a throwaway testnet mnemonic file");
    let wallet = open_live_wallet(read_mnemonic_file(&file));
    let me = wallet.dashpay.identities().unwrap()[0].clone();
    let owner_id = Identifier::from_string(&me.identity, Encoding::Base58).unwrap();

    let sdk = live_sdk(&wallet.engine);
    let (before, nonce) = wallet.engine.block_on(async {
        let identity = Identity::fetch(&sdk, owner_id).await.unwrap().unwrap();
        let nonce = sdk.get_identity_nonce(owner_id, false, None).await.unwrap();
        (identity, nonce)
    });
    let new_id = before.public_keys().keys().max().unwrap() + 1;

    let secret = SecretKey::from_secret_bytes(rand::random()).expect("random secret key");
    let public = PublicKey::from_secret_key(&secret).serialize();
    let mut unsigned =
        StateTransition::IdentityUpdate(IdentityUpdateTransition::V0(IdentityUpdateTransitionV0 {
            identity_id: owner_id,
            revision: before.revision() + 1,
            nonce: nonce + 1,
            add_public_keys: vec![IdentityPublicKeyInCreation::V0(
                IdentityPublicKeyInCreationV0 {
                    id: new_id,
                    key_type: KeyType::ECDSA_SECP256K1,
                    purpose: Purpose::DECRYPTION,
                    security_level: SecurityLevel::MEDIUM,
                    contract_bounds: Some(ContractBounds::SingleContractDocumentType {
                        id: Identifier::from_string(CHARTERS, Encoding::Base58).unwrap(),
                        document_type_name: "submittedCharter".into(),
                    }),
                    read_only: false,
                    data: BinaryData::new(public.to_vec()),
                    signature: BinaryData::default(),
                },
            )],
            disable_public_keys: vec![],
            user_fee_increase: 0,
            signature_public_key_id: 0,
            signature: BinaryData::default(),
        }));
    let proof = dpp::dashcore::signer::sign(
        &unsigned.signable_bytes().unwrap(),
        &secret.to_secret_bytes(),
    )
    .unwrap();
    if let StateTransition::IdentityUpdate(IdentityUpdateTransition::V0(t)) = &mut unsigned
        && let IdentityPublicKeyInCreation::V0(key) = &mut t.add_public_keys[0]
    {
        key.signature = BinaryData::new(proof.to_vec());
    }

    let uri = build_sign_uri_string("t", now_secs() + 600, &unsigned);
    let link = dw_uri::sign::parse(&uri, MAX_SIGN_URI_BYTES_SCANNER).unwrap();
    let sheet = wallet
        .engine
        .block_on(wallet.dashpay.app_sign_sheet(link.clone()))
        .unwrap();
    println!(
        "[sign-update] {}",
        serde_json::to_string(&serde_json::json!({
            "summary": sheet.summary, "key": sheet.signing_key, "warnings": sheet.warnings,
            "fields": sheet.fields, "items": sheet.items,
        }))
        .unwrap()
    );
    assert_eq!(sheet.signing_key.security_level, "MASTER");
    assert!(sheet.warnings.contains(&SignWarning::MasterKey));
    assert!(sheet.items[0].fields.iter().any(|f| f.label == "Bounds"
        && f.value == format!("Document type submittedCharter in contract {CHARTERS}")));

    if std::env::var("DW_TESTNET_SIGN_ADD_KEY").is_ok_and(|v| v == "1") {
        approve_and_check_added_key(&wallet, &sdk, link, &sheet, &before, new_id, &public);
    }
    wallet.engine.block_on(wallet.engine.shutdown()).unwrap();
}

fn approve_and_check_added_key(
    wallet: &LiveWallet,
    sdk: &dash_sdk::Sdk,
    link: SignUri,
    sheet: &SignSheet,
    before: &Identity,
    new_id: u32,
    public: &[u8],
) {
    let owner_id = before.id();
    let grant = app_sign_grant(wallet, sheet);
    let done = wallet
        .engine
        .block_on(wallet.dashpay.app_sign_approve(link, grant))
        .unwrap();
    eprintln!("[sign-update] landed tx {}", done.transaction_id);

    let after = wallet
        .engine
        .block_on(async { Identity::fetch(sdk, owner_id).await.unwrap().unwrap() });
    let added = after
        .public_keys()
        .get(&new_id)
        .expect("key added on chain");
    assert_eq!(added.data().as_slice(), public);
    assert_eq!(after.revision(), before.revision() + 1);
}

fn live_sdk(engine: &Engine) -> dash_sdk::Sdk {
    engine.block_on(async {
        let provider = rs_sdk_trusted_context_provider::TrustedHttpContextProvider::new(
            dpp::dashcore::Network::Testnet,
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
