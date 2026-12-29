//! The fundraising address and key against Dashfund's test vector and a
//! fixed seed.

use grovedb_commitment_tree::IncomingViewingKey;
use platform_wallet::wallet::shielded::OrchardKeySet;

use super::super::shielded::ShieldedViewingKey;
use super::*;

/// Dashfund's test vector (`dashfund-view`): a testnet key, its
/// encodings and two of its addresses.
const KEY_HEX: &str = "61aba3bf41d2e3083a5a08184b3490d30e6ccc0a43b8c3b2b6e65e86816c4472c61b61796548373982383658fc0114156b1372a25ba4cd9744d586697c10e423";
const TESTNET: &str = "tdashivk1vx46806p6t3sswj6pqvykdys6v8xenq2gwuv8v4kue0gdqtvg3evvxmp09j5sdeesgurvk8uqy2p26cnw239hfxdjazdtpnf0sgwggcdshq3q";
const MAINNET: &str = "dashivk1vx46806p6t3sswj6pqvykdys6v8xenq2gwuv8v4kue0gdqtvg3evvxmp09j5sdeesgurvk8uqy2p26cnw239hfxdjazdtpnf0sgwggc5xwwek";
const AT_0: &str =
    "tdash1zzhh4akl0vqh9439364ne8nyadxqldsx4tzl5jznaqnygxpw7k54wf3jpmxkmgfnklj7jrc4dp68m";
const AT_2: &str =
    "tdash1zqujn2nra90gf3dratpch4mclclnhu83legp35qn0g3t48yq8pv2gcdu5mrqtrh487345pcksu075";

fn vector_key() -> IncomingViewingKey {
    let bytes: [u8; 64] = hex::decode(KEY_HEX).unwrap().try_into().unwrap();
    Option::from(IncomingViewingKey::from_bytes(&bytes)).unwrap()
}

fn encoded(network: Network, address: grovedb_commitment_tree::PaymentAddress) -> String {
    OrchardAddress::from_raw_bytes(&address.to_raw_address_bytes())
        .unwrap()
        .to_bech32m_string(network)
}

#[test]
fn the_viewing_key_encodes_as_dashfund_reads_it() {
    let key = vector_key();
    assert_eq!(
        *encode_viewing_key(Network::Testnet, &key.to_bytes()),
        TESTNET
    );
    assert_eq!(
        *encode_viewing_key(Network::Devnet, &key.to_bytes()),
        TESTNET
    );
    assert_eq!(
        *encode_viewing_key(Network::Regtest, &key.to_bytes()),
        TESTNET
    );
    assert_eq!(
        *encode_viewing_key(Network::Mainnet, &key.to_bytes()),
        MAINNET
    );
    assert_eq!(encoded(Network::Testnet, key.address_at(0u32)), AT_0);
    assert_eq!(encoded(Network::Testnet, key.address_at(2u32)), AT_2);
    // Its fundraising address, which the renderer's fixture shows.
    assert_eq!(
        encoded(Network::Testnet, key.address_at(FUNDRAISING_INDEX)),
        "tdash1zzutgzpgyatzyf0whmp70tc9p5nxsq762hh6wljwanqa3kenhn0kkkm2q39t4jkcjq7dxxqe4u7vt"
    );
}

/// For a fixed seed: the fundraising address is the external address at
/// index 1 of account 0, not the default address, and the revealed key
/// is the one that address belongs to, at that index.
#[test]
fn the_fundraising_address_is_index_1_of_the_account() {
    let keys =
        OrchardKeySet::from_seed(&[0x42; 64], Network::Testnet, SHIELDED_ACCOUNT).expect("derive");
    let address = fundraising_address(Network::Testnet, &keys.full_viewing_key);
    assert_eq!(
        address,
        "tdash1zqesh7qz66thw8v89fpyswc67a74pc3rex0zslguxjn3lthrvl5s659uctw684dwgg6k2rs0ut6ce"
    );
    assert_ne!(address, encoded(Network::Testnet, keys.default_address));
    let at_1 = keys.incoming_viewing_key.address_at(FUNDRAISING_INDEX);
    assert_eq!(address, encoded(Network::Testnet, at_1));
    assert_eq!(
        keys.incoming_viewing_key.diversifier_index(&at_1),
        Some(FUNDRAISING_INDEX.into())
    );
    let shown = encode_viewing_key(Network::Testnet, &keys.incoming_viewing_key.to_bytes());
    let (hrp, bytes) = bech32::decode(&shown).unwrap();
    assert_eq!(hrp.as_str(), "tdashivk");
    assert_eq!(bytes, keys.incoming_viewing_key.to_bytes());
}

#[test]
fn the_key_never_prints() {
    let key = ShieldedViewingKey {
        key: Zeroizing::new(TESTNET.into()),
    };
    assert_eq!(format!("{key:?}"), "ShieldedViewingKey(<redacted>)");
}
