//! A payment to the fundraising address (diversifier index 1) is the
//! Shielded balance's like one to the default address: the library's own
//! pass, answered by a mock SDK whose pool holds one real note to that
//! address, finds it; the balance counts it; the history shows it; the
//! fundraising read names the address and counts the payment; and
//! a spend with the wallet's key set selects it. The spend is the library's
//! (a real proof), accepted by the engine's dispatch hook, which writes its
//! artifact before the broadcast; the mock SDK answers no broadcast.

use dash_sdk::query_types::{
    NoParamQuery, ShieldedAnchors, ShieldedEncryptedNote, ShieldedEncryptedNotes,
    ShieldedEncryptedNotesQuery, ShieldedNotesCount,
};
use grovedb_commitment_tree::{
    DashMemo, Domain, ExtractedNoteCommitment, Hashable, Level, MerkleHashOrchard, MerklePath,
    NOTE_COMMITMENT_TREE_DEPTH, Note, NoteValue, Nullifier, OrchardDomain, OrchardNoteEncryption,
    PaymentAddress, RandomSeed, Rho, ValueCommitTrapdoor, ValueCommitment,
};
use platform_wallet::wallet::shielded::{CachedOrchardProver, OrchardKeySet};
use rand::rngs::StdRng;
use rand::{RngCore, SeedableRng};

use super::*;
use crate::platform::shielded_fundraising::{FUNDRAISING_INDEX, fundraising_address};
use crate::platform::{ShieldedActivityKind, ShieldedDirection};

/// The payment, in credits.
pub(super) const VALUE: u64 = 400_000_000;
const MEMO: &str = "For the roof";
/// The height Platform's answers are proved at.
pub(super) const HEIGHT: u64 = 1_000;

/// The "abandon … about" wallet's shielded account 0.
pub(super) fn wallet_keys() -> OrchardKeySet {
    let seed = key_wallet::Mnemonic::from_phrase(PHRASE)
        .unwrap()
        .to_seed("");
    OrchardKeySet::from_seed(&seed[..], dashcore::Network::Regtest, 0).unwrap()
}

fn text(address: PaymentAddress) -> String {
    dpp::address_funds::OrchardAddress::from_raw_bytes(&address.to_raw_address_bytes())
        .unwrap()
        .to_bech32m_string(dashcore::Network::Regtest)
}

/// Someone else's payment of [`VALUE`] with [`MEMO`] to `to`, as the pool
/// serves it, and the note it carries.
fn payment_to(to: PaymentAddress) -> (ShieldedEncryptedNote, Note) {
    payment_with(to, 0xF0)
}

/// [`payment_to`] from the randomness of `seed`.
pub(super) fn payment_with(to: PaymentAddress, seed: u64) -> (ShieldedEncryptedNote, Note) {
    let mut rng = StdRng::seed_from_u64(seed);
    let mut bytes = || {
        let mut b = [0u8; 32];
        rng.fill_bytes(&mut b);
        b
    };
    let (nf, rho) = loop {
        let b = bytes();
        if let (Some(nf), Some(rho)) = (
            Nullifier::from_bytes(&b).into_option(),
            Rho::from_bytes(&b).into_option(),
        ) {
            break (nf, rho);
        }
    };
    let rseed = loop {
        if let Some(rseed) = RandomSeed::from_bytes(bytes(), &rho).into_option() {
            break rseed;
        }
    };
    let value = NoteValue::from_raw(VALUE);
    let note = Note::from_parts(to, value, rho, rseed)
        .into_option()
        .unwrap();
    let cmx = ExtractedNoteCommitment::from(note.commitment());
    let rcv = loop {
        if let Some(rcv) = ValueCommitTrapdoor::from_bytes(bytes()).into_option() {
            break rcv;
        }
    };
    let cv = ValueCommitment::derive(value - NoteValue::from_raw(0), rcv);
    let mut memo = [0u8; 36];
    memo[..MEMO.len()].copy_from_slice(MEMO.as_bytes());
    let encryption = OrchardNoteEncryption::<DashMemo>::new(None, note, memo);
    let mut encrypted_note = OrchardDomain::<DashMemo>::epk_bytes(encryption.epk())
        .0
        .to_vec();
    encrypted_note.extend_from_slice(encryption.encrypt_note_plaintext().as_ref());
    encrypted_note.extend_from_slice(&[0; 80]);
    let wire = ShieldedEncryptedNote {
        cmx: cmx.to_bytes().to_vec(),
        nullifier: nf.to_bytes().to_vec(),
        cv_net: cv.to_bytes().to_vec(),
        encrypted_note,
    };
    (wire, note)
}

/// A pool of `payment` alone, whose one-leaf tree's root Platform records.
fn pool_sdk(payment: ShieldedEncryptedNote) -> dash_sdk::Sdk {
    pool_sdk_of(vec![payment])
}

/// A pool of `payments` (one or two), served in one chunk, whose tree's
/// root Platform records.
fn pool_sdk_of(payments: Vec<ShieldedEncryptedNote>) -> dash_sdk::Sdk {
    assert!((1..=2).contains(&payments.len()));
    let cmx = |p: &ShieldedEncryptedNote| {
        let cmx: [u8; 32] = p.cmx.clone().try_into().unwrap();
        ExtractedNoteCommitment::from_bytes(&cmx).unwrap()
    };
    let second = payments
        .get(1)
        .map(|p| MerkleHashOrchard::from_cmx(&cmx(p)));
    let siblings: [MerkleHashOrchard; NOTE_COMMITMENT_TREE_DEPTH] =
        std::array::from_fn(|level| match (level, second) {
            (0, Some(leaf)) => leaf,
            _ => MerkleHashOrchard::empty_root(Level::from(level as u8)),
        });
    let path = MerklePath::from_parts(0, siblings);
    let root = path.root(cmx(&payments[0])).to_bytes();
    let total = payments.len() as u64;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async move {
        let mut sdk = dash_sdk::Sdk::new_mock();
        let count = 2048
            * u32::from(
                sdk.version()
                    .drive_abci
                    .query
                    .shielded_queries
                    .max_query_chunks,
            );
        let mut first = Some(payments);
        for chunk in 0..16 {
            sdk.mock()
                .expect_fetch(
                    ShieldedEncryptedNotesQuery {
                        start_index: u64::from(count) * chunk,
                        count,
                    },
                    Some(ShieldedEncryptedNotes {
                        notes: first.take().unwrap_or_default(),
                        total_count: total,
                    }),
                )
                .await
                .unwrap();
        }
        sdk.mock()
            .expect_fetch(NoParamQuery {}, Some(ShieldedAnchors(vec![root])))
            .await
            .unwrap();
        sdk.mock()
            .expect_fetch(NoParamQuery {}, Some(ShieldedNotesCount(total)))
            .await
            .unwrap();
        sdk.mock()
            .set_response_height_of::<ShieldedAnchors>(HEIGHT)
            .set_response_height_of::<ShieldedNotesCount>(HEIGHT)
            .set_response_height_of::<ShieldedEncryptedNotes>(HEIGHT);
        sdk
    })
}

#[test]
fn a_payment_to_the_fundraising_address_is_found_counted_shown_and_spent() {
    let keys = wallet_keys();
    let to = keys.address_at(FUNDRAISING_INDEX);
    assert_ne!(
        to.to_raw_address_bytes(),
        keys.default_address.to_raw_address_bytes()
    );
    let (payment, note) = payment_to(to);
    let nullifier = note.nullifier(&keys.full_viewing_key).to_bytes();

    let dir = dw_testutil::private_tempdir();
    let engine = engine_at(dir.path());
    let options = crate::SessionOptions {
        sdk: Some(pool_sdk(payment)),
        ..options()
    };
    let (session, wallet) = unbound_launch_with(&engine, options);
    assert!(bind(&engine, &session, wallet));
    let (s, m) = (Arc::clone(&session), session.manager().unwrap());
    assert!(
        engine.block_on(async move { pool::guarded_pass(&s, &m, true).await }),
        "the pass ran"
    );

    let dashpay = session.dashpay(wallet);
    let status = engine.block_on(dashpay.shielded_status()).unwrap();
    assert!(status.ready);
    assert_eq!(status.balance, VALUE, "counted in the Shielded balance");

    let history = engine.block_on(dashpay.shielded_history(0, 50)).unwrap();
    assert_eq!(history.len(), 1, "{history:?}");
    let row = &history[0];
    // The library's scan derives a received row without its memo, whatever
    // the address (`activity.rs`, `Received`).
    assert_eq!(
        (row.kind, row.direction, row.credits),
        (ShieldedActivityKind::Received, ShieldedDirection::In, VALUE)
    );

    let fundraising = engine.block_on(dashpay.shielded_fundraising()).unwrap();
    assert_eq!(fundraising.address, text(to));
    assert_eq!(
        fundraising.address,
        fundraising_address(dashcore::Network::Regtest, &keys.full_viewing_key)
    );
    assert_eq!(
        (fundraising.diversifier_index, fundraising.received_notes),
        (1, Some(1))
    );
    let receive = engine.block_on(dashpay.shielded_receive_address()).unwrap();
    assert_eq!(receive.address, text(keys.default_address));
    assert_ne!(receive.address, fundraising.address);

    let payee = OrchardKeySet::from_seed(&[7; 64], dashcore::Network::Regtest, 0)
        .unwrap()
        .default_address;
    let credits = VALUE / 2;
    engine
        .block_on(dashpay.shielded_send_quote(text(payee), credits))
        .unwrap();

    let s = Arc::clone(&session);
    engine.block_on(async move {
        let manager = s.manager().unwrap();
        let pw = manager.get_wallet(&wallet.0).await.unwrap();
        let coordinator = manager.shielded_coordinator().await.unwrap();
        let sent = pw
            .shielded_transfer_to_with_keyset(
                &coordinator,
                &keys,
                dw_vault::SHIELDED_ACCOUNT,
                &payee.to_raw_address_bytes(),
                credits,
                [0; 36],
                &CachedOrchardProver::new(),
            )
            .await;
        // Built, proved and accepted: only the broadcast, which the mock
        // SDK does not answer, is left unconfirmed.
        assert!(
            matches!(
                sent,
                Err(platform_wallet::PlatformWalletError::ShieldedSpendUnconfirmed { .. })
            ),
            "{sent:?}"
        );
    });
    let artifacts = engine
        .block_on(session.leases.shielded_artifacts(wallet))
        .unwrap();
    assert_eq!(artifacts.len(), 1, "{artifacts:?}");
    let selected: Vec<[u8; 32]> = artifacts[0].selected.iter().map(|(n, _)| *n).collect();
    assert_eq!(selected, [nullifier], "the spend took the index-1 note");
}

/// The revealed key is the one the fundraising address belongs to, at
/// index 1: the address reads from the store's viewing key, the key from
/// the seed. Only an unused `revealSecret` grant of the wallet reveals it,
/// and never while the vault is locked.
#[test]
fn the_revealed_key_owns_the_fundraising_address() {
    use dw_vault::{Credential, GrantPurpose};
    let keys = wallet_keys();
    let dir = dw_testutil::private_tempdir();
    let engine = engine_at(dir.path());
    let (session, wallet) = unbound_launch_with(&engine, options());
    assert!(bind(&engine, &session, wallet));
    let dashpay = session.dashpay(wallet);
    let grant = |purpose: GrantPurpose| {
        engine
            .block_on(session.vault_op(move |v| {
                v.authorize(purpose, Some(&wallet.0), Credential::Passphrase(PASS))
            }))
            .unwrap()
            .id
    };
    let code = |r: Result<_, crate::platform::ShieldedError>| r.map(drop).unwrap_err().code();

    let reveal = grant(GrantPurpose::RevealSecret);
    let key = engine
        .block_on(dashpay.reveal_shielded_viewing_key(reveal.clone()))
        .unwrap();
    let (hrp, bytes) = bech32::decode(&key.key).unwrap();
    assert_eq!(hrp.as_str(), "tdashivk", "regtest takes the testnet prefix");
    let bytes: [u8; 64] = bytes.try_into().unwrap();
    assert_eq!(bytes, keys.incoming_viewing_key.to_bytes());
    let ivk = Option::<grovedb_commitment_tree::IncomingViewingKey>::from(
        grovedb_commitment_tree::IncomingViewingKey::from_bytes(&bytes),
    )
    .unwrap();
    let fundraising = engine.block_on(dashpay.shielded_fundraising()).unwrap();
    assert_eq!(text(ivk.address_at(FUNDRAISING_INDEX)), fundraising.address);
    assert_eq!(fundraising.received_notes, None, "no pass ran");

    let used = engine.block_on(dashpay.reveal_shielded_viewing_key(reveal));
    assert_eq!(code(used), "platform.grant_invalid", "a grant reveals once");
    let other = grant(GrantPurpose::PlatformOp {
        max_duffs: 0,
        max_credits: 1,
    });
    let other = engine.block_on(dashpay.reveal_shielded_viewing_key(other));
    assert_eq!(
        code(other),
        "platform.grant_invalid",
        "another purpose's grant"
    );
    let before_lock = grant(GrantPurpose::RevealSecret);
    engine.block_on(session.vault_op(|v| Ok(v.lock()))).unwrap();
    let locked = engine.block_on(dashpay.reveal_shielded_viewing_key(before_lock));
    assert!(
        matches!(
            code(locked),
            "platform.signer_unavailable" | "platform.grant_invalid"
        ),
        "no key from a locked vault"
    );
}

/// The library knows the fundraising address as the wallet's own, and nobody else's.
#[test]
fn the_fundraising_address_is_the_wallets_own() {
    let dir = dw_testutil::private_tempdir();
    let engine = engine_at(dir.path());
    let (session, wallet) = unbound_launch_with(&engine, options());
    assert!(bind(&engine, &session, wallet));
    let other = OrchardKeySet::from_seed(&[7; 64], dashcore::Network::Regtest, 0).unwrap();
    let asked = [&wallet_keys(), &other]
        .map(|keys| keys.address_at(FUNDRAISING_INDEX).to_raw_address_bytes());
    let own = engine.block_on(pool::on_pool(&session, wallet, move |_, lib| async move {
        let [mine, theirs] = asked;
        Ok([
            pool::ShieldedLib::owns_address(&lib, mine).await,
            pool::ShieldedLib::owns_address(&lib, theirs).await,
        ])
    }));
    assert_eq!(own.unwrap(), [Some(true), Some(false)]);
}

/// The address reads from the store's viewing key, and is given only once
/// the live account owns it: a stored key that is not the bound account's
/// gives no fundraising address, never one the wallet would not find, and
/// leaves the receive address as it was.
#[test]
fn a_stored_key_that_is_not_the_bound_accounts_gives_no_fundraising_address() {
    use platform_wallet::changeset::{
        PlatformWalletChangeSet, PlatformWalletPersistence, ShieldedChangeSet,
    };
    let dir = dw_testutil::private_tempdir();
    let engine = engine_at(dir.path());
    let (session, wallet) = unbound_launch_with(&engine, options());
    assert!(bind(&engine, &session, wallet));
    let dashpay = session.dashpay(wallet);
    engine.block_on(dashpay.shielded_fundraising()).unwrap();

    let other = OrchardKeySet::from_seed(&[7; 64], dashcore::Network::Regtest, 0).unwrap();
    let mut shielded = ShieldedChangeSet::default();
    shielded.record_viewing_key(subwallet(wallet), other.full_viewing_key.to_bytes());
    let store = Arc::clone(&session.live().unwrap().store);
    let changeset = PlatformWalletChangeSet {
        shielded: Some(shielded),
        ..Default::default()
    };
    store.store(wallet.0, changeset).unwrap();
    store.flush(wallet.0).unwrap();

    let refused = engine.block_on(dashpay.shielded_fundraising());
    assert_eq!(refused.map(drop).unwrap_err().code(), "internal");
    let receive = engine.block_on(dashpay.shielded_receive_address()).unwrap();
    assert_eq!(receive.address, text(wallet_keys().default_address));
}

/// Where the first launch of the restart test keeps its data root.
const RESTART_ROOT: &str = "DW_FUNDRAISING_RESTART_ROOT";

/// Two payments from others, one to the fundraising address and one to the
/// default address, which one scan batch finds together.
fn two_payments() -> dash_sdk::Sdk {
    let keys = wallet_keys();
    let (fundraiser, _) = payment_with(keys.address_at(FUNDRAISING_INDEX), 0xF0);
    let (receive, _) = payment_with(keys.default_address, 0xF1);
    pool_sdk_of(vec![fundraiser, receive])
}

fn received_notes(engine: &Engine, session: &Arc<NetworkSession>, wallet: WalletId) -> Option<u32> {
    let dashpay = session.dashpay(wallet);
    engine
        .block_on(dashpay.shielded_fundraising())
        .unwrap()
        .received_notes
}

fn pass(engine: &Engine, session: &Arc<NetworkSession>) {
    let (s, m) = (Arc::clone(session), session.manager().unwrap());
    assert!(
        engine.block_on(async move { pool::guarded_pass(&s, &m, true).await }),
        "the pass ran"
    );
}

/// The first launch of the next test: a pass finds both payments, the
/// count reads them, and the app quits.
#[test]
#[ignore = "the first launch of the fundraising restart test"]
fn first_launch_with_two_fundraising_payments_child() {
    let Some(root) = std::env::var_os(RESTART_ROOT) else {
        return;
    };
    let root = Path::new(&root);
    let engine = engine_at(root);
    let options = crate::SessionOptions {
        sdk: Some(two_payments()),
        ..options()
    };
    let (session, wallet) = unbound_launch_with(&engine, options);
    assert!(bind(&engine, &session, wallet));
    pass(&engine, &session);
    assert_eq!(received_notes(&engine, &session, wallet), Some(2));
    std::fs::write(root.join("wallet"), wallet.to_string()).unwrap();
    engine.block_on(engine.shutdown()).unwrap();
    std::process::exit(0);
}

/// The count of what the viewing key shows survives a restart, and does
/// not depend on which process scanned: after a relaunch it is unknown
/// (not 0) until the relaunch's own pass, and then both payments again,
/// though that pass derives their history in one batch. In the field the
/// count came from the history's incoming rows: 1 after a relaunch, 0 in a
/// fresh dwcli that had not scanned.
#[test]
fn the_fundraising_count_survives_a_restart() {
    let dir = dw_testutil::private_tempdir();
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "platform::shielded_close_tests::fundraising_tests::first_launch_with_two_fundraising_payments_child",
            "--exact",
            "--ignored",
            "--test-threads=1",
        ])
        .env(RESTART_ROOT, dir.path())
        .output()
        .unwrap();
    assert!(
        out.status.success() && dir.path().join("wallet").exists(),
        "the first launch failed: {}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    let engine = engine_at(dir.path());
    let options = crate::SessionOptions {
        sdk: Some(two_payments()),
        ..options()
    };
    let session = engine
        .block_on(engine.open_network(crate::DashNetwork::Regtest, options))
        .unwrap();
    let wallet: WalletId = (std::fs::read_to_string(dir.path().join("wallet")).unwrap())
        .parse()
        .unwrap();
    engine
        .block_on(session.vault_op(|v| v.unlock(PASS, dw_vault::UnlockScope::Full)))
        .unwrap();
    assert!(bind(&engine, &session, wallet));
    assert_eq!(
        received_notes(&engine, &session, wallet),
        None,
        "unknown before the relaunch's pass, never 0"
    );
    pass(&engine, &session);
    assert_eq!(received_notes(&engine, &session, wallet), Some(2));
    let status = engine
        .block_on(session.dashpay(wallet).shielded_status())
        .unwrap();
    assert_eq!(status.balance, 2 * VALUE);
}
