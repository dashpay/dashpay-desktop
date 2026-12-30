//! Derivation-path shapes the signer scopes are made of (BIP44, DIP9, DIP-13
//! identities, DIP-14 256-bit children, DIP-15 DashPay).
//!
//! Every predicate checks the whole path: its length, each hardened or
//! normal step, and the coin type of the vault's network. A path that is a
//! prefix or an extension of an allowed shape is refused. 256-bit (DIP-14)
//! children are accepted only where DIP-15 puts them, and only non-hardened.
//!
//! A 31-bit step is valid only with `index < 2^31`. `ChildNumber`'s variants
//! are public, so `Normal { index: 2^31 }` or `Hardened { index: 2^31 | i }`
//! can be built directly; key-wallet would derive them (the second as an
//! alias of `i'`), so the predicates refuse them (review DW-E0-03 M2).

use key_wallet::Network;
use key_wallet::bip32::{ChildIndex, ChildNumber, DerivationPath};
use key_wallet::dip9::{
    DASHPAY_CONTACT_INFO_ENC_TO_USER_ID_CHILD, DASHPAY_CONTACT_INFO_PRIVATE_DATA_CHILD,
    FEATURE_PURPOSE, FEATURE_PURPOSE_ASSET_LOCK_SUBFEATURE_ADDRESS_TOPUP,
    FEATURE_PURPOSE_ASSET_LOCK_SUBFEATURE_SHIELDED_ADDRESS_TOPUP, FEATURE_PURPOSE_COINJOIN,
    FEATURE_PURPOSE_DASHPAY, FEATURE_PURPOSE_DASHPAY_AUTO_ACCEPT, FEATURE_PURPOSE_IDENTITIES,
    FEATURE_PURPOSE_IDENTITIES_SUBFEATURE_AUTHENTICATION,
    FEATURE_PURPOSE_IDENTITIES_SUBFEATURE_INVITATIONS,
    FEATURE_PURPOSE_IDENTITIES_SUBFEATURE_REGISTRATION,
    FEATURE_PURPOSE_IDENTITIES_SUBFEATURE_TOPUP, FEATURE_PURPOSE_PLATFORM_PAYMENT,
};

/// BIP44 purpose.
const BIP44: u32 = 44;
/// DIP9 feature of the DIP3 provider keys, `m/9'/coin'/3'` (dash-qt's
/// keychain; key-wallet's `dip9` names no constant for it).
const FEATURE_PURPOSE_PROVIDER_KEYS: u32 = 3;
/// Provider key families under [`FEATURE_PURPOSE_PROVIDER_KEYS`].
const PROVIDER_VOTING_KEYS: u32 = 1;
const PROVIDER_OWNER_KEYS: u32 = 2;
/// DIP-13 key type of ECDSA identity keys (`KeyDerivationType::ECDSA`).
const ECDSA_KEY_TYPE: u32 = 0;

/// SLIP-44 coin type: 5 on mainnet, 1 everywhere else.
pub(crate) fn coin_type(network: Network) -> u32 {
    if network == Network::Mainnet { 5 } else { 1 }
}

fn is_hardened(c: &ChildNumber, index: u32) -> bool {
    hardened_index(c) == Some(index)
}

/// The index of a valid 31-bit hardened step.
fn hardened_index(c: &ChildNumber) -> Option<u32> {
    match c {
        ChildNumber::Hardened(index) => Some(index.get()),
        _ => None,
    }
}

/// Whether `c` is a valid 31-bit non-hardened step.
fn is_normal(c: &ChildNumber) -> bool {
    matches!(c, ChildNumber::Normal(_))
}

/// `m/9'/coin'/feature'`, the first three steps of every DIP9 path.
fn has_dip9_feature(p: &[ChildNumber], network: Network, feature: u32) -> bool {
    p.len() >= 3
        && is_hardened(&p[0], FEATURE_PURPOSE)
        && is_hardened(&p[1], coin_type(network))
        && is_hardened(&p[2], feature)
}

/// A keychain voting key `m/9'/coin'/3'/1'/index`, `index` non-hardened.
pub fn is_voting_key(path: &DerivationPath, network: Network) -> bool {
    is_provider_key(path, network, PROVIDER_VOTING_KEYS)
}

/// A keychain owner key `m/9'/coin'/3'/2'/index`, `index` non-hardened.
pub fn is_owner_key(path: &DerivationPath, network: Network) -> bool {
    is_provider_key(path, network, PROVIDER_OWNER_KEYS)
}

/// The path of keychain voting key `index` ([`is_voting_key`]); key
/// `index`'s path whatever the index, which the scope check then judges.
pub(crate) fn voting_key_path(network: Network, index: u32) -> DerivationPath {
    provider_key_path(network, PROVIDER_VOTING_KEYS, index)
}

/// The path of keychain owner key `index` ([`is_owner_key`]), as
/// [`voting_key_path`].
pub(crate) fn owner_key_path(network: Network, index: u32) -> DerivationPath {
    provider_key_path(network, PROVIDER_OWNER_KEYS, index)
}

fn provider_key_path(network: Network, family: u32, index: u32) -> DerivationPath {
    DerivationPath::from(vec![
        ChildNumber::Hardened(ChildIndex::new_const(FEATURE_PURPOSE)),
        ChildNumber::Hardened(ChildIndex::new_const(coin_type(network))),
        ChildNumber::Hardened(ChildIndex::new_const(FEATURE_PURPOSE_PROVIDER_KEYS)),
        ChildNumber::Hardened(ChildIndex::new_const(family)),
        // Past 31 bits this is a hardened step, which the scope check refuses.
        ChildNumber::from(index),
    ])
}

fn is_provider_key(path: &DerivationPath, network: Network, family: u32) -> bool {
    let p: &[ChildNumber] = path.as_ref();
    p.len() == 5
        && has_dip9_feature(p, network, FEATURE_PURPOSE_PROVIDER_KEYS)
        && is_hardened(&p[3], family)
        && is_normal(&p[4])
}

/// Whether `path` lies inside the CoinJoin account branch of `network`.
pub fn is_coinjoin_path(path: &DerivationPath, network: Network) -> bool {
    let p: &[ChildNumber] = path.as_ref();
    p.len() >= 4 && has_dip9_feature(p, network, FEATURE_PURPOSE_COINJOIN)
}

/// An address key of CoinJoin account 0, `m/9'/coin'/4'/0'/{0,1}/index`
/// (key-wallet `ManagedAccountType::CoinJoin`'s external and internal
/// pools): the coins "Move mixed coins" drains into a Shielded lock. Other
/// CoinJoin accounts, the account node and hardened children are refused.
pub fn is_coinjoin_address(path: &DerivationPath, network: Network) -> bool {
    let p: &[ChildNumber] = path.as_ref();
    p.len() == 6
        && has_dip9_feature(p, network, FEATURE_PURPOSE_COINJOIN)
        && is_hardened(&p[3], 0)
        && is_chain_and_index(&p[4..])
}

/// A shielded top-up credit key `m/9'/coin'/5'/5'/index`, `index`
/// non-hardened (key-wallet `AccountType::AssetLockShieldedAddressTopUp`):
/// the one-time key of a Core → Shielded lock. Registration, top-up and
/// invitation credit keys are refused.
pub fn is_shielded_top_up_credit_key(path: &DerivationPath, network: Network) -> bool {
    let p: &[ChildNumber] = path.as_ref();
    p.len() == 5
        && has_dip9_feature(p, network, FEATURE_PURPOSE_IDENTITIES)
        && is_hardened(
            &p[3],
            FEATURE_PURPOSE_ASSET_LOCK_SUBFEATURE_SHIELDED_ADDRESS_TOPUP,
        )
        && is_normal(&p[4])
}

/// Whether `path` lies inside a BIP44 account of `network`
/// (`m/44'/coin'/account'/…`, the account a 31-bit hardened step).
pub fn is_bip44_path(path: &DerivationPath, network: Network) -> bool {
    let p: &[ChildNumber] = path.as_ref();
    p.len() >= 4
        && is_hardened(&p[0], BIP44)
        && is_hardened(&p[1], coin_type(network))
        && hardened_index(&p[2]).is_some()
}

/// The DIP-13 ECDSA identity authentication key
/// `m/9'/coin'/5'/0'/0'/identity'/key'`, as `(identity, key)`. The key index
/// is the identity key id (platform-wallet `identity_auth_derivation_path`).
pub fn identity_auth_key(path: &DerivationPath, network: Network) -> Option<(u32, u32)> {
    let p: &[ChildNumber] = path.as_ref();
    let shaped = p.len() == 7
        && has_dip9_feature(p, network, FEATURE_PURPOSE_IDENTITIES)
        && is_hardened(&p[3], FEATURE_PURPOSE_IDENTITIES_SUBFEATURE_AUTHENTICATION)
        && is_hardened(&p[4], ECDSA_KEY_TYPE);
    if !shaped {
        return None;
    }
    Some((hardened_index(&p[5])?, hardened_index(&p[6])?))
}

/// DIP-13 identity sub-features of the App Connect keys (dips#191).
const APP_SESSION_SUBFEATURE: u32 = 6;
const APP_ENCRYPTION_SUBFEATURE: u32 = 7;
/// DIP-13 purpose levels of an application encryption key.
const APP_ENCRYPTION_PURPOSE: u32 = 1;
const APP_DECRYPTION_PURPOSE: u32 = 2;

fn hardened256(c: &ChildNumber) -> Option<[u8; 32]> {
    match c {
        ChildNumber::Hardened256(index) => Some(*index),
        _ => None,
    }
}

fn app_key_prefix(p: &[ChildNumber], network: Network, subfeature: u32) -> Option<[u8; 32]> {
    let shaped = p.len() >= 6
        && has_dip9_feature(p, network, FEATURE_PURPOSE_IDENTITIES)
        && is_hardened(&p[3], subfeature)
        && is_hardened(&p[4], ECDSA_KEY_TYPE);
    if shaped { hardened256(&p[5]) } else { None }
}

/// The App Connect session key
/// `m/9'/coin'/5'/6'/0'/identity'/request'` (both DIP-14 256-bit hardened
/// children), as `(identity, request)`.
pub fn app_session_key(path: &DerivationPath, network: Network) -> Option<([u8; 32], [u8; 32])> {
    let p: &[ChildNumber] = path.as_ref();
    if p.len() != 7 {
        return None;
    }
    Some((
        app_key_prefix(p, network, APP_SESSION_SUBFEATURE)?,
        hardened256(&p[6])?,
    ))
}

/// The App Connect shared encryption key
/// `m/9'/coin'/5'/7'/0'/identity'/contract'/purpose'/rotation'`, or the
/// legacy form without `rotation'` that test-network wallets registered, as
/// `(identity, contract)`. `purpose'` is `1'` or `2'`.
pub fn app_encryption_key(path: &DerivationPath, network: Network) -> Option<([u8; 32], [u8; 32])> {
    let p: &[ChildNumber] = path.as_ref();
    let rotation_ok = match p.len() {
        9 => hardened_index(&p[8]).is_some(),
        8 => network != Network::Mainnet,
        _ => false,
    };
    if !rotation_ok
        || !(is_hardened(&p[7], APP_ENCRYPTION_PURPOSE)
            || is_hardened(&p[7], APP_DECRYPTION_PURPOSE))
    {
        return None;
    }
    Some((
        app_key_prefix(p, network, APP_ENCRYPTION_SUBFEATURE)?,
        hardened256(&p[6])?,
    ))
}

/// A DIP-15 contactInfo key: an identity authentication key path followed
/// by exactly `65536'` (`encToUserId`) or `65537'` (`privateData`) and a
/// hardened derivation index.
pub fn is_contact_info_key(path: &DerivationPath, network: Network) -> bool {
    let p: &[ChildNumber] = path.as_ref();
    p.len() == 9
        && identity_auth_key(&p[..7].into(), network).is_some()
        && (is_hardened(&p[7], DASHPAY_CONTACT_INFO_ENC_TO_USER_ID_CHILD)
            || is_hardened(&p[7], DASHPAY_CONTACT_INFO_PRIVATE_DATA_CHILD))
        && hardened_index(&p[8]).is_some()
}

/// The DIP-15 receiving (friendship) account
/// `m/9'/coin'/15'/account'/<user id>/<friend id>`, the ids being DIP-14
/// non-hardened 256-bit children.
pub fn is_dashpay_receiving_account(path: &DerivationPath, network: Network) -> bool {
    let p: &[ChildNumber] = path.as_ref();
    p.len() == 6
        && has_dip9_feature(p, network, FEATURE_PURPOSE_DASHPAY)
        && hardened_index(&p[3]).is_some()
        && matches!(p[4], ChildNumber::Normal256(..))
        && matches!(p[5], ChildNumber::Normal256(..))
}

/// An address of a DIP-15 receiving account: the account path plus one
/// non-hardened index.
pub fn is_dashpay_receiving_address(path: &DerivationPath, network: Network) -> bool {
    let p: &[ChildNumber] = path.as_ref();
    p.len() == 7 && is_dashpay_receiving_account(&p[..6].into(), network) && is_normal(&p[6])
}

/// The DIP-15 auto-accept key `m/9'/coin'/16'/expiry'`.
pub fn is_auto_accept_key(path: &DerivationPath, network: Network) -> bool {
    let p: &[ChildNumber] = path.as_ref();
    p.len() == 4
        && has_dip9_feature(p, network, FEATURE_PURPOSE_DASHPAY_AUTO_ACCEPT)
        && hardened_index(&p[3]).is_some()
}

/// BIP44 account 0 itself, `m/44'/coin'/0'`: the account whose xpub
/// platform-wallet's seed-binding check compares (`seed_binding.rs`).
pub fn is_bip44_account_zero(path: &DerivationPath, network: Network) -> bool {
    let p: &[ChildNumber] = path.as_ref();
    p.len() == 3
        && is_hardened(&p[0], BIP44)
        && is_hardened(&p[1], coin_type(network))
        && is_hardened(&p[2], 0)
}

/// A BIP44 address `m/44'/coin'/account'/{0,1}/index`.
pub fn is_bip44_address(path: &DerivationPath, network: Network) -> bool {
    let p: &[ChildNumber] = path.as_ref();
    p.len() == 5 && is_bip44_path(path, network) && is_chain_and_index(&p[3..])
}

/// A BIP32 account address `m/account'/{0,1}/index` (key-wallet's
/// `BIP32Account`). The second step is never hardened, so no such path
/// reaches a DIP9 or BIP44 key.
pub fn is_bip32_address(path: &DerivationPath) -> bool {
    let p: &[ChildNumber] = path.as_ref();
    p.len() == 3 && hardened_index(&p[0]).is_some() && is_chain_and_index(&p[1..])
}

fn is_chain_and_index(p: &[ChildNumber]) -> bool {
    matches!(p[0], ChildNumber::Normal(i) if i.get() <= 1) && is_normal(&p[1])
}

/// An asset-lock credit key under `m/9'/coin'/5'`: registration
/// `1'/index`, top-up `2'/index` or `2'/identity'/index`, invitation
/// `3'/index` (key-wallet `AccountType::Identity*`), Platform address
/// top-up `4'/index` (`AccountType::AssetLockAddressTopUp`, 0.2 X1b's
/// Core → own Platform address), shielded top-up `5'/index`
/// (`AccountType::AssetLockShieldedAddressTopUp`, 0.1 E1's Core →
/// Shielded), all of whose pools use non-hardened indices. A hardened last step is refused, so no credit key
/// is ever the top-up account node itself
/// ([`is_identity_top_up_account`]).
///
/// The wallet holds the `4'` and `5'` account xpubs (platform-wallet builds
/// those locks from them), so no scope allows `KeyUse::Export` of one of
/// these keys, `SignerScope::Full` included: a non-hardened child private
/// key next to its account xpub reveals the account xpriv. Nor of their
/// account nodes ([`is_asset_lock_credit_account`]). A credit key only
/// signs and gives its public key.
///
/// Before invitation creation (roadmap X3) exports an invitation key:
/// platform-wallet documents it as hardened (`m/9'/coin'/5'/3'/index'`,
/// `contact_requests.rs:66-71`), while this shape signs non-hardened ones.
/// A non-hardened child private key exported next to the `5'/3'` account
/// xpub the wallet holds reveals the account xpriv and every voucher, so X3
/// must use hardened voucher keys or keep that xpub out of the wallet.
pub fn is_asset_lock_credit_key(path: &DerivationPath, network: Network) -> bool {
    let p: &[ChildNumber] = path.as_ref();
    if !has_dip9_feature(p, network, FEATURE_PURPOSE_IDENTITIES) || p.len() < 5 {
        return false;
    }
    let leaf = is_normal(&p[p.len() - 1]);
    match (hardened_index(&p[3]), p.len()) {
        (Some(FEATURE_PURPOSE_IDENTITIES_SUBFEATURE_REGISTRATION), 5)
        | (Some(FEATURE_PURPOSE_IDENTITIES_SUBFEATURE_TOPUP), 5)
        | (Some(FEATURE_PURPOSE_IDENTITIES_SUBFEATURE_INVITATIONS), 5)
        | (Some(FEATURE_PURPOSE_ASSET_LOCK_SUBFEATURE_ADDRESS_TOPUP), 5)
        | (Some(FEATURE_PURPOSE_ASSET_LOCK_SUBFEATURE_SHIELDED_ADDRESS_TOPUP), 5) => leaf,
        (Some(FEATURE_PURPOSE_IDENTITIES_SUBFEATURE_TOPUP), 6) => {
            hardened_index(&p[4]).is_some() && leaf
        }
        _ => false,
    }
}

/// The account node of an asset-lock credit key
/// ([`is_asset_lock_credit_key`]): `m/9'/coin'/5'/sub'` for the
/// registration, top-up, invitation, Platform address and shielded top-up
/// subfeatures, and an identity's top-up account `2'/identity'`
/// ([`is_identity_top_up_account`]). Its private key derives every credit
/// key below it, so no scope allows `KeyUse::Export` of one either. Its
/// ancestors (`m/9'/coin'/5'`, `m/9'/coin'`, `m/9'`) derive them too and are
/// not refused here, as `m` is not: the only `Export`s are the auto-accept
/// key (`16'/…`) and the scan's master key (`m`, by design), so no
/// operation reaches an ancestor, and a new `Export` of one is a new
/// operation to rule on.
pub fn is_asset_lock_credit_account(path: &DerivationPath, network: Network) -> bool {
    let p: &[ChildNumber] = path.as_ref();
    if !has_dip9_feature(p, network, FEATURE_PURPOSE_IDENTITIES) {
        return false;
    }
    let subfeature = p.len() == 4
        && matches!(
            hardened_index(&p[3]),
            Some(
                FEATURE_PURPOSE_IDENTITIES_SUBFEATURE_REGISTRATION
                    | FEATURE_PURPOSE_IDENTITIES_SUBFEATURE_TOPUP
                    | FEATURE_PURPOSE_IDENTITIES_SUBFEATURE_INVITATIONS
                    | FEATURE_PURPOSE_ASSET_LOCK_SUBFEATURE_ADDRESS_TOPUP
                    | FEATURE_PURPOSE_ASSET_LOCK_SUBFEATURE_SHIELDED_ADDRESS_TOPUP
            )
        );
    subfeature || is_identity_top_up_account(path, network)
}

/// A DIP-17 Platform payment address key of account 0, key class 0
/// (`m/9'/coin'/17'/0'/0'/index`, key-wallet `AccountType::PlatformPayment`,
/// whose pool appends a non-hardened index): the one account the engine's
/// Platform addresses use (release 0.1). Other accounts and key classes are
/// not reached.
pub fn is_platform_payment_address(path: &DerivationPath, network: Network) -> bool {
    let p: &[ChildNumber] = path.as_ref();
    p.len() == 6
        && has_dip9_feature(p, network, FEATURE_PURPOSE_PLATFORM_PAYMENT)
        && is_hardened(&p[3], 0)
        && is_hardened(&p[4], 0)
        && is_normal(&p[5])
}

/// The top-up account of one identity, `m/9'/coin'/5'/2'/identity'`
/// (key-wallet `AccountType::IdentityTopUp`). platform-wallet asks the
/// signer for its extended public key when it first tops that identity up
/// (`asset_lock/build.rs:600-620`).
pub fn is_identity_top_up_account(path: &DerivationPath, network: Network) -> bool {
    let p: &[ChildNumber] = path.as_ref();
    p.len() == 5
        && has_dip9_feature(p, network, FEATURE_PURPOSE_IDENTITIES)
        && is_hardened(&p[3], FEATURE_PURPOSE_IDENTITIES_SUBFEATURE_TOPUP)
        && hardened_index(&p[4]).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    fn path(s: &str) -> DerivationPath {
        DerivationPath::from_str(s).unwrap()
    }

    /// `m/9'/1'/15'/0'/<0x11…>/<0x22…>` built with 256-bit children.
    fn receiving(coin: u32, extra: Option<ChildNumber>) -> DerivationPath {
        let mut p = vec![
            ChildNumber::Hardened(ChildIndex::new_const(9)),
            ChildNumber::Hardened(ChildIndex::new_const(coin)),
            ChildNumber::Hardened(ChildIndex::new_const(15)),
            ChildNumber::Hardened(ChildIndex::ZERO),
            ChildNumber::Normal256([0x11; 32]),
            ChildNumber::Normal256([0x22; 32]),
        ];
        p.extend(extra);
        p.into()
    }

    #[test]
    fn coinjoin_address_and_shielded_credit_key_shapes() {
        for ok in ["m/9'/1'/4'/0'/0/0", "m/9'/1'/4'/0'/1/41"] {
            assert!(is_coinjoin_address(&path(ok), Network::Testnet), "{ok}");
            assert!(!is_coinjoin_address(&path(ok), Network::Mainnet), "{ok}");
        }
        for bad in [
            "m/9'/1'/4'/1'/0/0",
            "m/9'/1'/4'/0'/2/0",
            "m/9'/1'/4'/0'/0/0'",
            "m/9'/1'/4'/0'/0",
            "m/9'/1'/4'/0'",
            "m/9'/1'/4'/0'/0/0/0",
            "m/44'/1'/0'/0/0",
        ] {
            assert!(!is_coinjoin_address(&path(bad), Network::Testnet), "{bad}");
        }
        assert!(is_shielded_top_up_credit_key(
            &path("m/9'/1'/5'/5'/3"),
            Network::Testnet
        ));
        assert!(is_shielded_top_up_credit_key(
            &path("m/9'/5'/5'/5'/0"),
            Network::Mainnet
        ));
        for bad in [
            "m/9'/1'/5'/5'/3'",
            "m/9'/1'/5'/5'",
            "m/9'/1'/5'/1'/0",
            "m/9'/1'/5'/2'/0",
            "m/9'/1'/5'/3'/0",
            "m/9'/1'/5'/5'/0/0",
            "m/9'/5'/5'/5'/0",
        ] {
            assert!(
                !is_shielded_top_up_credit_key(&path(bad), Network::Testnet),
                "{bad}"
            );
        }
    }

    #[test]
    fn coinjoin_path_check() {
        let ok = path("m/9'/1'/4'/0'/0/1");
        assert!(is_coinjoin_path(&ok, Network::Testnet));
        assert!(!is_coinjoin_path(&ok, Network::Mainnet));
        let main = path("m/9'/5'/4'/0'");
        assert!(is_coinjoin_path(&main, Network::Mainnet));
        for bad in [
            "m/44'/1'/0'/0/0",
            "m/9'/1'/5'/0'",
            "m/9'/1'/4'",
            "m/9/1'/4'/0'",
        ] {
            assert!(!is_coinjoin_path(&path(bad), Network::Testnet), "{bad}");
        }
    }

    #[test]
    fn bip44_path_check() {
        let ok = path("m/44'/1'/0'/1/7");
        assert!(is_bip44_path(&ok, Network::Testnet));
        assert!(!is_bip44_path(&ok, Network::Mainnet));
        for bad in [
            "m/44'/1'/0",
            "m/44'/1'",
            "m/9'/1'/4'/0'/0/1",
            "m/45'/1'/0'/0/0",
        ] {
            assert!(!is_bip44_path(&path(bad), Network::Testnet), "{bad}");
        }
    }

    #[test]
    fn identity_auth_key_shape() {
        let t = Network::Testnet;
        assert_eq!(
            identity_auth_key(&path("m/9'/1'/5'/0'/0'/3'/5'"), t),
            Some((3, 5))
        );
        assert_eq!(
            identity_auth_key(&path("m/9'/5'/5'/0'/0'/0'/0'"), Network::Mainnet),
            Some((0, 0))
        );
        for bad in [
            "m/9'/5'/5'/0'/0'/0'/0'", // mainnet coin on testnet
            "m/9'/1'/5'/0'/0'/0'",    // the identity, not a key
            "m/9'/1'/5'/0'/0'/0'/0'/0'",
            "m/9'/1'/5'/0'/0'/0'/0",  // non-hardened key
            "m/9'/1'/5'/0'/0'/0/0'",  // non-hardened identity
            "m/9'/1'/5'/0'/1'/0'/0'", // BLS key type
            "m/9'/1'/5'/1'/0'/0'/0'", // registration funding
            "m/9'/1'/15'/0'/0'/0'/0'",
            "m/44'/1'/5'/0'/0'/0'/0'",
        ] {
            assert_eq!(identity_auth_key(&path(bad), t), None, "{bad}");
        }
    }

    #[test]
    fn contact_info_key_shape() {
        let t = Network::Testnet;
        assert!(is_contact_info_key(
            &path("m/9'/1'/5'/0'/0'/0'/2'/65536'/0'"),
            t
        ));
        assert!(is_contact_info_key(
            &path("m/9'/1'/5'/0'/0'/1'/0'/65537'/9'"),
            t
        ));
        for bad in [
            "m/9'/1'/5'/0'/0'/0'/2'/65538'/0'",
            "m/9'/1'/5'/0'/0'/0'/2'/65536'/0",
            "m/9'/1'/5'/0'/0'/0'/2'/65536'",
            "m/9'/1'/5'/0'/0'/0'/2'/65536'/0'/0'",
            "m/9'/1'/5'/0'/0'/0'/2'/0'/0'",
            "m/9'/1'/5'/0'/0'/0'/2'",
            "m/9'/1'/5'/1'/0'/0'/2'/65536'/0'",
            "m/9'/5'/5'/0'/0'/0'/2'/65536'/0'",
        ] {
            assert!(!is_contact_info_key(&path(bad), t), "{bad}");
        }
    }

    #[test]
    fn dashpay_receiving_shapes() {
        let t = Network::Testnet;
        assert!(is_dashpay_receiving_account(&receiving(1, None), t));
        assert!(!is_dashpay_receiving_account(
            &receiving(1, None),
            Network::Mainnet
        ));
        assert!(is_dashpay_receiving_account(
            &receiving(5, None),
            Network::Mainnet
        ));
        let address = receiving(1, Some(ChildNumber::Normal(ChildIndex::new_const(7))));
        assert!(is_dashpay_receiving_address(&address, t));
        assert!(!is_dashpay_receiving_account(&address, t));
        assert!(!is_dashpay_receiving_address(&receiving(1, None), t));
        let hardened_leaf = receiving(1, Some(ChildNumber::Hardened(ChildIndex::new_const(7))));
        assert!(!is_dashpay_receiving_address(&hardened_leaf, t));
        // 31-bit or hardened 256-bit ids are not DIP-15 receiving accounts.
        let mut p: Vec<ChildNumber> = receiving(1, None).into();
        p[5] = ChildNumber::Hardened256([0x22; 32]);
        assert!(!is_dashpay_receiving_account(&p.clone().into(), t));
        p[5] = ChildNumber::Normal(ChildIndex::new_const(1));
        assert!(!is_dashpay_receiving_account(&p.into(), t));
        assert!(!is_dashpay_receiving_account(
            &path("m/9'/1'/15'/0'/1/2"),
            t
        ));
    }

    #[test]
    fn auto_accept_and_bip44_account_zero() {
        let t = Network::Testnet;
        assert!(is_auto_accept_key(&path("m/9'/1'/16'/1900000000'"), t));
        for bad in [
            "m/9'/1'/16'/1900000000",
            "m/9'/1'/16'",
            "m/9'/1'/16'/1'/0'",
            "m/9'/5'/16'/1'",
            "m/9'/1'/15'/1'",
        ] {
            assert!(!is_auto_accept_key(&path(bad), t), "{bad}");
        }
        assert!(is_bip44_account_zero(&path("m/44'/1'/0'"), t));
        for bad in ["m/44'/1'/1'", "m/44'/1'/0'/0", "m/44'/1'", "m/44'/5'/0'"] {
            assert!(!is_bip44_account_zero(&path(bad), t), "{bad}");
        }
    }

    #[test]
    fn funding_input_shapes() {
        let t = Network::Testnet;
        assert!(is_bip44_address(&path("m/44'/1'/0'/0/3"), t));
        assert!(is_bip44_address(&path("m/44'/1'/2'/1/0"), t));
        for bad in [
            "m/44'/1'/0'/2/3",
            "m/44'/1'/0'/0'/3",
            "m/44'/1'/0'/0/3'",
            "m/44'/1'/0'/0",
            "m/44'/1'/0'/0/3/1",
        ] {
            assert!(!is_bip44_address(&path(bad), t), "{bad}");
        }
        assert!(is_bip32_address(&path("m/0'/0/4")));
        assert!(is_bip32_address(&path("m/3'/1/0")));
        for bad in [
            "m/0/0/4",
            "m/0'/2/4",
            "m/0'/0'/4",
            "m/0'/0/4/0",
            "m/9'/1'/5'",
        ] {
            assert!(!is_bip32_address(&path(bad)), "{bad}");
        }
    }

    /// Every dynamic step of every shape, as a raw `ChildNumber`: the last
    /// 31-bit index is accepted; `2^31`, `u32::MAX` and 256-bit children are
    /// not (review DW-E0-03 M2).
    #[test]
    fn dynamic_steps_take_31_bit_indices_only() {
        let t = Network::Testnet;
        type Shape = fn(&DerivationPath, Network) -> bool;
        let bip32: Shape = |p, _| is_bip32_address(p);
        let identity: Shape = |p, n| identity_auth_key(p, n).is_some();
        // (shape, a matching path, the dynamic steps, hardened?)
        let cases: [(&str, Shape, DerivationPath, &[usize], bool); 17] = [
            (
                "identity",
                identity,
                path("m/9'/1'/5'/0'/0'/3'/5'"),
                &[5, 6],
                true,
            ),
            (
                "contactInfo",
                is_contact_info_key,
                path("m/9'/1'/5'/0'/0'/3'/5'/65536'/2'"),
                &[5, 6, 8],
                true,
            ),
            (
                "receiving account",
                is_dashpay_receiving_account,
                receiving(1, None),
                &[3],
                true,
            ),
            (
                "receiving address",
                is_dashpay_receiving_address,
                receiving(1, Some(ChildNumber::Normal(ChildIndex::new_const(4)))),
                &[6],
                false,
            ),
            (
                "auto-accept",
                is_auto_accept_key,
                path("m/9'/1'/16'/7'"),
                &[3],
                true,
            ),
            (
                "bip44 path",
                is_bip44_path,
                path("m/44'/1'/2'/0"),
                &[2],
                true,
            ),
            (
                "bip44 address account",
                is_bip44_address,
                path("m/44'/1'/2'/1/4"),
                &[2],
                true,
            ),
            (
                "bip44 address leaf",
                is_bip44_address,
                path("m/44'/1'/2'/1/4"),
                &[4],
                false,
            ),
            ("bip32 account", bip32, path("m/3'/1/4"), &[0], true),
            ("bip32 leaf", bip32, path("m/3'/1/4"), &[2], false),
            (
                "credit key leaf",
                is_asset_lock_credit_key,
                path("m/9'/1'/5'/1'/4"),
                &[4],
                false,
            ),
            (
                "address top-up credit key leaf",
                is_asset_lock_credit_key,
                path("m/9'/1'/5'/4'/4"),
                &[4],
                false,
            ),
            (
                "shielded top-up credit key leaf",
                is_asset_lock_credit_key,
                path("m/9'/1'/5'/5'/4"),
                &[4],
                false,
            ),
            (
                "top-up credit key",
                is_asset_lock_credit_key,
                path("m/9'/1'/5'/2'/3'/4"),
                &[4],
                true,
            ),
            (
                "top-up account",
                is_identity_top_up_account,
                path("m/9'/1'/5'/2'/3'"),
                &[4],
                true,
            ),
            (
                "voting key",
                is_voting_key,
                path("m/9'/1'/3'/1'/4"),
                &[4],
                false,
            ),
            (
                "owner key",
                is_owner_key,
                path("m/9'/1'/3'/2'/4"),
                &[4],
                false,
            ),
        ];
        for (name, shape, base, steps, hardened) in cases {
            assert!(shape(&base, t), "{name}: base");
            let base: Vec<ChildNumber> = base.into();
            let step = |index| {
                if hardened {
                    ChildNumber::Hardened(ChildIndex::new_const(index))
                } else {
                    ChildNumber::Normal(ChildIndex::new_const(index))
                }
            };
            for &at in steps {
                let with = |c: ChildNumber| {
                    let mut p = base.clone();
                    p[at] = c;
                    shape(&p.into(), t)
                };
                assert!(with(step((1 << 31) - 1)), "{name}[{at}]: 2^31-1");
                for bad in [
                    ChildNumber::from_idx(ChildIndex::new_const(3), !hardened),
                    ChildNumber::Hardened256([0x42; 32]),
                    ChildNumber::Normal256([0x42; 32]),
                ] {
                    assert!(!with(bad), "{name}[{at}]: {bad:?}");
                }
            }
        }
    }

    #[test]
    fn asset_lock_credit_key_shapes() {
        let t = Network::Testnet;
        for ok in [
            "m/9'/1'/5'/1'/0",
            "m/9'/1'/5'/2'/3",
            "m/9'/1'/5'/2'/0'/3",
            "m/9'/1'/5'/3'/2",
            "m/9'/1'/5'/4'/0",
            "m/9'/1'/5'/4'/7",
            "m/9'/1'/5'/5'/0",
        ] {
            assert!(is_asset_lock_credit_key(&path(ok), t), "{ok}");
        }
        for bad in [
            "m/9'/1'/5'/0'/0'",       // identity authentication
            "m/9'/1'/5'/0'/0'/0'/0'", // an identity key
            "m/9'/1'/5'/4'/0'",       // address top-up: hardened leaf
            "m/9'/1'/5'/4'/0'/0",     // address top-up: another account
            "m/9'/1'/5'/4'/0/0",      // address top-up: too deep
            "m/9'/1'/5'/4'",          // the address top-up account node
            "m/9'/5'/5'/4'/0",        // address top-up: mainnet coin on testnet
            "m/9'/1'/17'/4'/0",       // another feature (Platform payment)
            "m/9'/1'/4'/4'/0",        // another feature
            "m/9'/1'/5'/6'/0",        // an unknown asset-lock subfeature
            "m/9'/1'/5'/5'/0'",       // hardened leaf
            "m/9'/1'/5'/5'/0/0",
            "m/9'/1'/5'/5'",
            "m/9'/1'/5'/1'",
            "m/9'/1'/5'/1'/4'", // hardened leaf
            "m/9'/1'/5'/2'/0'", // the top-up account node
            "m/9'/1'/5'/1'/0/0",
            "m/9'/1'/5'/2'/0/3",
            "m/9'/1'/5'/2'/0'/3'",
            "m/9'/1'/5'/3'/0'/1",
            "m/9'/5'/5'/1'/0",
            "m/9'/1'/4'/1'/0",
        ] {
            assert!(!is_asset_lock_credit_key(&path(bad), t), "{bad}");
        }
        assert!(is_identity_top_up_account(&path("m/9'/1'/5'/2'/0'"), t));
        for bad in [
            "m/9'/1'/5'/2'/0",
            "m/9'/1'/5'/2'",
            "m/9'/1'/5'/2'/0'/0",
            "m/9'/1'/5'/1'/0'",
            "m/9'/5'/5'/2'/0'",
        ] {
            assert!(!is_identity_top_up_account(&path(bad), t), "{bad}");
        }
    }

    #[test]
    fn provider_key_shapes() {
        let t = Network::Testnet;
        assert!(is_voting_key(&path("m/9'/1'/3'/1'/0"), t));
        assert!(is_voting_key(&path("m/9'/5'/3'/1'/19"), Network::Mainnet));
        assert!(is_owner_key(&path("m/9'/1'/3'/2'/7"), t));
        assert_eq!(voting_key_path(t, 6), path("m/9'/1'/3'/1'/6"));
        assert_eq!(
            voting_key_path(Network::Mainnet, 0),
            path("m/9'/5'/3'/1'/0")
        );
        for bad in [
            "m/9'/1'/3'/1'/0'", // hardened leaf
            "m/9'/1'/3'/1'",
            "m/9'/1'/3'/1'/0/0",
            "m/9'/1'/3'/3'/0",  // operator
            "m/9'/1'/3'/4'/0'", // platform node
            "m/9'/5'/3'/1'/0",  // mainnet coin type
            "m/9'/1'/4'/1'/0",
            "m/9/1'/3'/1'/0",
        ] {
            assert!(!is_voting_key(&path(bad), t), "{bad}");
            assert!(!is_owner_key(&path(bad), t), "{bad}");
        }
        assert!(!is_voting_key(&path("m/9'/1'/3'/2'/0"), t));
        assert!(!is_owner_key(&path("m/9'/1'/3'/1'/0"), t));
    }
}
