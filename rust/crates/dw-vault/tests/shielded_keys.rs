//! The Orchard keys of the shielded scopes (0.1 E1, `src/shielded.rs`): the
//! derivation iOS and Android use, the grant the spend authority needs,
//! and the lock rules both follow.

mod common;

use common::*;
use dpp::address_funds::OrchardAddress;
use dw_vault::{Credential, GrantPurpose, GrantToken, SignerError, SignerScope, Vault, VaultError};
use key_wallet::Network;
use platform_wallet::wallet::shielded::AccountViewingKeys;

const ABANDON: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon \
                       abandon abandon about";
/// Lane V's reference (dw-rel `v/REPORT.md`): iOS and Android 12.0.0 show
/// this shielded address for "abandon … about" on mainnet.
const ABANDON_MAINNET: &str =
    "dash1zrlpvqcgyx2rag5d5rkhq0wy69hz3q37xe54xlrreqgp8htpv3gmm2l52gznxha0fd3kq9s4l67rj";

/// An unencrypted vault on `network` holding the "abandon … about" wallet
/// (no BIP39 passphrase) as wallet 1.
fn abandon_vault(fx: &Fixture, network: Network, name: &str) -> Vault {
    let v = Vault::open(fx.vault_dir(), network, name, fx.config()).unwrap();
    v.create(None).unwrap();
    let secret = dw_vault::mnemonic::derive_secret(ABANDON.as_bytes(), b"", false).unwrap();
    v.store_wallet_secret(&wallet(1), &secret).unwrap();
    v
}

fn token(v: &Vault, purpose: GrantPurpose) -> GrantToken {
    let grant = v
        .authorize(purpose, Some(&wallet(1)), Credential::None)
        .unwrap();
    v.redeem_grant(&grant.id, purpose.kind(), Some(&wallet(1)))
        .unwrap()
}

fn address(fvk: &[u8; 96], network: Network) -> String {
    let views = AccountViewingKeys::from_fvk_bytes(fvk).unwrap();
    let raw = views.default_address.to_raw_address_bytes();
    OrchardAddress::from_raw_bytes(&raw)
        .unwrap()
        .to_bech32m_string(network)
}

#[test]
fn the_abandon_wallet_has_the_mobile_wallets_mainnet_address() {
    let fx = Fixture::new();
    let v = abandon_vault(&fx, Network::Mainnet, "mainnet");
    let fvk = v.shielded_viewing_key(&wallet(1)).unwrap();
    assert_eq!(address(&fvk, Network::Mainnet), ABANDON_MAINNET);

    // The spend key derives the same account.
    let spend = v
        .shielded_spend_key(&wallet(1), &token(&v, platform_op(0, 1)))
        .unwrap();
    assert_eq!(spend.wallet_id(), wallet(1));
    assert_eq!(spend.keys().unwrap().viewing_keys().to_fvk_bytes(), fvk);
}

#[test]
fn testnet_derives_under_coin_type_1() {
    let fx = Fixture::new();
    let main = abandon_vault(&fx, Network::Mainnet, "mainnet");
    let fx2 = Fixture::new();
    let test = abandon_vault(&fx2, Network::Testnet, "testnet");
    let (m, t) = (
        main.shielded_viewing_key(&wallet(1)).unwrap(),
        test.shielded_viewing_key(&wallet(1)).unwrap(),
    );
    assert_ne!(m, t);
    assert!(address(&t, Network::Testnet).starts_with("tdash1z"));
}

/// Account 0's key and each identity tip account's, the ZIP-32 account of
/// the same number, in one read; no other account.
#[test]
fn the_viewing_keys_are_account_0s_and_the_identity_tip_accounts() {
    use platform_wallet::wallet::shielded::OrchardKeySet;
    let fx = Fixture::new();
    let v = abandon_vault(&fx, Network::Testnet, "testnet");
    let tip = platform_wallet::SHIELDED_IDENTITY_ACCOUNT_BASE + 2;
    let keys = v.shielded_viewing_keys(&wallet(1), &[0, tip]).unwrap();
    let seed = dw_vault::mnemonic::derive_secret(ABANDON.as_bytes(), b"", false).unwrap();
    let derived = |account| {
        OrchardKeySet::from_seed(&*seed.seed, Network::Testnet, account)
            .unwrap()
            .viewing_keys()
            .to_fvk_bytes()
    };
    assert_eq!(keys, [(0, derived(0)), (tip, derived(tip))]);
    assert_eq!(keys[0].1, v.shielded_viewing_key(&wallet(1)).unwrap());
    assert_ne!(keys[0].1, keys[1].1);
    let (master, raw) = v.shielded_tip_address(&wallet(1), 2).unwrap();
    assert_ne!(master, v.shielded_tip_address(&wallet(1), 1).unwrap().0);
    assert_eq!(
        raw,
        AccountViewingKeys::from_fvk_bytes(&keys[1].1)
            .unwrap()
            .default_address
            .to_raw_address_bytes()
    );
    let spend = v
        .shielded_spend_key(&wallet(1), &token(&v, platform_op(0, 1)))
        .unwrap();
    assert_eq!(
        spend
            .account_keys(tip)
            .unwrap()
            .default_address
            .to_raw_address_bytes(),
        raw
    );
    assert!(matches!(
        spend.account_keys(1),
        Err(SignerError::PathNotAllowed(_))
    ));
    for account in [
        1,
        platform_wallet::SHIELDED_IDENTITY_ACCOUNT_BASE - 1,
        0x8000_0000,
    ] {
        assert!(matches!(
            v.shielded_viewing_keys(&wallet(1), &[0, account]),
            Err(VaultError::Internal(_))
        ));
    }
}

fn platform_op(max_duffs: u64, max_credits: u64) -> GrantPurpose {
    GrantPurpose::PlatformOp {
        max_duffs,
        max_credits,
    }
}

#[test]
fn the_spend_key_needs_a_platform_op_grant_with_credits() {
    let fx = Fixture::new();
    let v = fx.open();
    v.create(Some(PASS)).unwrap();
    allow_window(&v);
    v.store_wallet_secret(&wallet(1), &secret(1)).unwrap();
    v.store_wallet_secret(&wallet(2), &secret(2)).unwrap();
    let mismatch = VaultError::GrantPurposeMismatch;

    let ok = token(&v, platform_op(0, 5));
    let key = v.shielded_spend_key(&wallet(1), &ok).unwrap();
    key.keys().unwrap();
    // Another wallet's token, a token without credits, another purpose.
    assert_eq!(v.shielded_spend_key(&wallet(2), &ok).unwrap_err(), mismatch);
    let no_credits = token(&v, platform_op(1_000, 0));
    assert_eq!(
        v.shielded_spend_key(&wallet(1), &no_credits).unwrap_err(),
        mismatch
    );
    let spend = token(&v, GrantPurpose::Spend { max_duffs: 1 });
    assert_eq!(
        v.shielded_spend_key(&wallet(1), &spend).unwrap_err(),
        mismatch
    );
    // The Platform signers do not hand out the shielded scopes.
    for scope in [SignerScope::ShieldedSpend, SignerScope::ShieldedView] {
        assert!(matches!(
            v.platform_signer(&wallet(1), &ok, scope).unwrap_err(),
            VaultError::InvalidArgument(_)
        ));
    }

    // A lock stops the key, and a token redeemed before it releases none.
    let before = token(&v, platform_op(0, 5));
    v.lock();
    assert!(matches!(key.keys(), Err(SignerError::Locked)));
    assert_eq!(
        v.shielded_spend_key(&wallet(1), &before).unwrap_err(),
        VaultError::Locked
    );
}

#[test]
fn the_viewing_key_needs_the_full_key_without_a_prompt() {
    let fx = Fixture::new();
    let v = fx.open();
    v.create(Some(PASS)).unwrap();
    v.store_wallet_secret(&wallet(1), &secret(1)).unwrap();
    // Unlocked with scope Full (the create's unlock): no prompt needed.
    let fvk = v.shielded_viewing_key(&wallet(1)).unwrap();
    v.lock();
    assert_eq!(
        v.shielded_viewing_key(&wallet(1)).unwrap_err(),
        VaultError::Locked
    );
    // A wallet without a seed has none.
    assert_eq!(
        abandon_vault(&Fixture::new(), Network::Regtest, "regtest")
            .shielded_viewing_key(&wallet(3))
            .unwrap_err(),
        VaultError::NoSecret
    );
    assert_ne!(fvk, [0; 96]);
}

/// The fundraising page's incoming viewing key: account 0's, from the seed,
/// only for an unused `revealSecret` grant of the wallet.
#[test]
fn the_incoming_viewing_key_needs_a_reveal_grant() {
    use platform_wallet::wallet::shielded::OrchardKeySet;
    let fx = Fixture::new();
    let v = abandon_vault(&fx, Network::Testnet, "ivk");
    let grant = |purpose| {
        v.authorize(purpose, Some(&wallet(1)), Credential::None)
            .unwrap()
            .id
    };
    let reveal = grant(GrantPurpose::RevealSecret);
    let ivk = v.reveal_shielded_viewing_key(&wallet(1), &reveal).unwrap();
    let seed = dw_vault::mnemonic::derive_secret(ABANDON.as_bytes(), b"", false).unwrap();
    let keys = OrchardKeySet::from_seed(&*seed.seed, Network::Testnet, 0).unwrap();
    assert_eq!(*ivk, keys.incoming_viewing_key.to_bytes());
    assert!(
        matches!(
            v.reveal_shielded_viewing_key(&wallet(1), &reveal),
            Err(VaultError::GrantInvalid)
        ),
        "a grant reveals once"
    );
    let other = grant(GrantPurpose::SignMessage);
    assert!(matches!(
        v.reveal_shielded_viewing_key(&wallet(1), &other),
        Err(VaultError::GrantPurposeMismatch)
    ));
}

#[test]
fn a_reveal_grant_for_one_wallet_is_refused_for_another() {
    let fx = Fixture::new();
    let v = abandon_vault(&fx, Network::Testnet, "ivk-other-wallet");
    v.store_wallet_secret(&wallet(2), &secret(2)).unwrap();
    let reveal_for_a = v
        .authorize(
            GrantPurpose::RevealSecret,
            Some(&wallet(1)),
            Credential::None,
        )
        .unwrap()
        .id;
    assert_eq!(
        v.reveal_shielded_viewing_key(&wallet(2), &reveal_for_a)
            .unwrap_err(),
        VaultError::GrantPurposeMismatch
    );
    v.reveal_shielded_viewing_key(&wallet(1), &reveal_for_a)
        .unwrap();
}

/// A shielded move record's tag (dw-engine's moves of several transitions):
/// one value whether the vault's key or a locked vault's grant holding its
/// own key derives it, bound to the message and the wallet; nothing else
/// verifies, and the hold's drop stops it.
#[test]
fn a_move_records_tag_is_one_from_either_key_and_bound_to_its_wallet() {
    let fx = Fixture::new();
    let v = fx.open();
    v.create(Some(PASS)).unwrap();
    allow_window(&v);
    v.store_wallet_secret(&wallet(1), &secret(1)).unwrap();
    v.store_wallet_secret(&wallet(2), &secret(1)).unwrap();
    let key = v
        .shielded_spend_key(&wallet(1), &token(&v, platform_op(0, 5)))
        .unwrap();
    let tag = key.move_record_tag(b"record").unwrap();
    assert_eq!(key.move_record_tag(b"record").unwrap(), tag);
    assert!(key.verify_move_record_tag(b"record", &tag).unwrap());
    assert!(!key.verify_move_record_tag(b"records", &tag).unwrap());
    let mut flipped = tag;
    flipped[31] ^= 1;
    assert!(!key.verify_move_record_tag(b"record", &flipped).unwrap());
    assert!(!key.verify_move_record_tag(b"record", &tag[..31]).unwrap());
    assert!(!key.verify_move_record_tag(b"record", &[]).unwrap());

    // The same seed under another wallet id tags otherwise.
    let grant = v
        .authorize(platform_op(0, 5), Some(&wallet(2)), Credential::None)
        .unwrap();
    let other = v
        .redeem_grant(&grant.id, platform_op(0, 5).kind(), Some(&wallet(2)))
        .unwrap();
    let other = v.shielded_spend_key(&wallet(2), &other).unwrap();
    assert_ne!(other.move_record_tag(b"record").unwrap(), tag);

    // Locked: a passphrase grant carries its own key, through a hold.
    v.lock();
    assert_eq!(key.move_record_tag(b"record"), Err(SignerError::Locked));
    let grant = v
        .authorize(
            platform_op(0, 5),
            Some(&wallet(1)),
            Credential::Passphrase(PASS),
        )
        .unwrap();
    let mut set = [v
        .redeem_grant(&grant.id, platform_op(0, 5).kind(), Some(&wallet(1)))
        .unwrap()];
    let hold = v.hold_key(&mut set).unwrap().expect("its own key");
    let held = v
        .shielded_spend_key_held(&wallet(1), &hold, &set[0])
        .unwrap();
    assert_eq!(held.move_record_tag(b"record").unwrap(), tag);
    assert!(held.verify_move_record_tag(b"record", &tag).unwrap());
    drop(hold);
    assert_eq!(held.move_record_tag(b"record"), Err(SignerError::Locked));
}
