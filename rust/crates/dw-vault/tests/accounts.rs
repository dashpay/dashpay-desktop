//! The phrases of a wallet's accounts, pinned (docs/design/ACCOUNTS.md §2).
//! Money is held under them: a change here loses it. They were made with
//! another implementation, written from BIP-32, BIP-39 and BIP-85.

use dw_vault::accounts::account_secret;
use dw_vault::mnemonic::derive_secret;

const ABANDON: &str =
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";

#[test]
fn account_phrases_never_change() {
    for (passphrase, index, phrase) in [
        (
            "",
            1,
            "sing slogan bar group gauge sphere rescue fossil loyal vital model desert",
        ),
        (
            "",
            2,
            "comfort onion auto dizzy upgrade mutual banner announce section poet point pudding",
        ),
        (
            "",
            20,
            "breeze olympic affair maximum pottery brief crazy trend radio junk edit auction",
        ),
        (
            "TREZOR",
            1,
            "series square recipe tape reflect snake code arrow message model ensure fancy",
        ),
        (
            "TREZOR",
            20,
            "enjoy solve piece nasty audit pigeon smoke relax cereal law defy genre",
        ),
    ] {
        let wallet = derive_secret(ABANDON.as_bytes(), passphrase.as_bytes(), false).unwrap();
        let account = account_secret(&wallet.seed, index).unwrap();
        assert_eq!(
            std::str::from_utf8(&account.mnemonic).unwrap(),
            phrase,
            "{passphrase:?} {index}"
        );
        let typed = derive_secret(phrase.as_bytes(), b"", false).unwrap();
        assert_eq!(account.seed[..], typed.seed[..]);
    }
}
