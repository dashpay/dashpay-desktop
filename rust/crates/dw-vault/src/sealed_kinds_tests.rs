//! What [`crate::Vault::start_over`] leaves behind. Whatever is sealed with
//! the vault's own data key opens no more once that key is lost, so every
//! kind of it has a decision here, and the start-over page
//! (`onboarding.startOver`) names what does not come back. These tests read
//! the sources: a new record, or a new place that seals, fails them until
//! someone decides.
//!
//! `seal_wallet_data` is not such a kind: its key comes from the wallet's
//! seed, so gift card codes and orders, the sellers' sign-ins, swap orders
//! and WalletConnect sessions open again with the wallet's file, keys or
//! phrase, whatever purpose is added.

use std::collections::BTreeSet;
use std::path::Path;

use crate::{ALL_LINK_KINDS, StashedLinkKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum After {
    /// Comes back when the wallet's file, keys or phrase is added.
    WithTheWallet,
    /// The new vault makes its own, or it seals nothing by itself.
    New,
    /// Gone, and the start-over page says so in these words.
    Named(&'static str),
}
use After::{Named, New, WithTheWallet};

const SHIELDED: &str = "who your Shielded payments went to, with their messages";

/// The kinds of link kept for later. A payment or contact link only opens a
/// page and goes within days; an invitation is money.
const LINKS: &[(StashedLinkKind, After)] = &[
    (StashedLinkKind::Payment, New),
    (StashedLinkKind::Contact, New),
    (
        StashedLinkKind::Invitation,
        Named("unused invitation links"),
    ),
];

/// The kinds of record in the vault file.
const RECORDS: &[(&str, After)] = &[
    ("REC_MNEMONIC", WithTheWallet),
    ("REC_PASSPHRASE", WithTheWallet),
    ("REC_SEED", WithTheWallet),
    // Masternode keys added by hand.
    ("MN_KEY_PREFIX", Named("masternode keys you added by hand")),
];

/// Every function that seals, by file.
const SEALS: &[(&str, &str, After)] = &[
    ("dw-vault/src/vault.rs", "create", New),
    ("dw-vault/src/vault.rs", "encrypt", New),
    ("dw-vault/src/vault.rs", "apply_passphrase_change", New),
    ("dw-vault/src/vault.rs", "publish_quick_key", New),
    ("dw-vault/src/vault.rs", "replace", New),
    ("dw-vault/src/vault.rs", "seal_manifest", New),
    // The spending limit without a passphrase: 0 until it is set again.
    ("dw-vault/src/vault.rs", "seal_policy", New),
    // The records: see `RECORDS`.
    ("dw-vault/src/vault.rs", "commit_records_under", New),
    // A backup file has its own password, or the old passphrase.
    ("dw-vault/src/vault/compat.rs", "backup_bundle", New),
    ("dw-vault/src/vault/compat.rs", "vault_passphrase_slot", New),
    ("dw-vault/src/vault/device.rs", "seal_device_backup", New),
    // Links kept for later: see `LINKS`.
    ("dw-vault/src/vault/links.rs", "seal_into", New),
    // See the users below.
    ("dw-vault/src/vault/links.rs", "seal_shielded_metadata", New),
    (
        "dw-vault/src/vault/wallet_data.rs",
        "seal_wallet_data",
        WithTheWallet,
    ),
    // Who a Shielded payment was for, and its message.
    (
        "dw-engine/src/platform/shielded_kept.rs",
        "seal",
        Named(SHIELDED),
    ),
    (
        "dw-engine/src/platform/shielded_pool.rs",
        "keep_payee",
        Named(SHIELDED),
    ),
    // Whom a payment to a contact or username was: Send asks with it about an
    // abandoned one, and none of those comes back.
    (
        "dw-engine/src/platform/abandoned_payment.rs",
        "keep_recipient",
        New,
    ),
    // The amount and fee an unfinished Shielded payment shows until it settles.
    (
        "dw-engine/src/platform/shielded_pool.rs",
        "record_dispatch_activity",
        Named(SHIELDED),
    ),
    (
        "dw-engine/src/platform/shielded_pool.rs",
        "migrate_dispatch_activity",
        Named(SHIELDED),
    ),
    ("dw-engine/src/platform/shielded_metadata.rs", "seal", New),
];

fn sources(dir: &Path, all: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap().to_owned();
        if path.is_dir() && name != "tests" {
            sources(&path, all);
        } else if name.ends_with(".rs") && !name.ends_with("tests.rs") {
            all.push(path);
        }
    }
}

/// The shipped part of every source of `krate`, by its path from `crates`.
fn shipped(krate: &str) -> Vec<(String, String)> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut all = Vec::new();
    sources(&crates.join(krate).join("src"), &mut all);
    all.into_iter()
        .map(|path| {
            let text = std::fs::read_to_string(&path).unwrap();
            let shipped = text.split("\nmod tests {").next().unwrap().to_owned();
            let name = path.strip_prefix(crates).unwrap().to_str().unwrap();
            (name.replace('\\', "/"), shipped)
        })
        .collect()
}

/// The functions of `text` with one of `calls` in them.
fn callers(text: &str, calls: &[&str]) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut within = String::new();
    for line in text.lines().filter(|l| !l.trim_start().starts_with("//")) {
        if let Some((before, after)) = line.split_once("fn ")
            && before
                .chars()
                .all(|c| c.is_alphanumeric() || " ()_:".contains(c))
        {
            within = after
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
        } else if calls.iter().any(|call| line.contains(call)) {
            found.insert(within.clone());
        }
    }
    found
}

#[test]
fn every_kind_of_record_has_a_decision_for_a_start_over() {
    let mut kinds = BTreeSet::new();
    for (file, text) in shipped("dw-vault") {
        for line in text.lines().filter(|l| l.contains("const ")) {
            let name = line.split("const ").nth(1).unwrap();
            let name = name.split(':').next().unwrap();
            let record = file.starts_with("dw-vault/src/vault")
                && (name.starts_with("REC_")
                    || (name.ends_with("_PREFIX") && line.contains("/\"")));
            if record {
                kinds.insert(name.to_owned());
            }
        }
        // Record ids are made in these two places only.
        let ids = callers(&text, &["\"wallet/{}/", "MN_KEY_PREFIX}"]);
        assert!(
            ids.iter()
                .all(|f| f == "record_id" || f == "mn_record_prefix"),
            "{file}: {ids:?} makes a record id: add its kind to RECORDS"
        );
    }
    let decided: BTreeSet<_> = RECORDS.iter().map(|(name, _)| (*name).to_owned()).collect();
    assert_eq!(kinds, decided);
}

#[test]
fn every_place_that_seals_has_a_decision_for_a_start_over() {
    let mut found = BTreeSet::new();
    for (krate, calls) in [
        ("dw-vault", &["crypto::seal(", "seal_to_stash_key("][..]),
        (
            "dw-engine",
            &["seal_shielded_metadata(", "shielded_metadata::seal("][..],
        ),
        ("dw-app", &["seal_shielded_metadata("][..]),
    ] {
        for (file, text) in shipped(krate) {
            found.extend(callers(&text, calls).into_iter().map(|f| (file.clone(), f)));
        }
    }
    // The stash key's own sealing is its two callers'.
    found.remove(&(
        "dw-vault/src/vault/links.rs".into(),
        "seal_to_stash_key".into(),
    ));
    let decided: BTreeSet<_> = (SEALS.iter())
        .map(|(file, f, _)| ((*file).to_owned(), (*f).to_owned()))
        .collect();
    assert_eq!(found, decided);
}

#[test]
fn every_kind_of_link_has_a_decision_for_a_start_over() {
    let decided: Vec<_> = LINKS.iter().map(|(kind, _)| *kind).collect();
    assert_eq!(decided, ALL_LINK_KINDS);
}

#[test]
fn the_start_over_page_names_all_that_does_not_come_back() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let catalog = crates.join("../../apps/desktop/src/i18n/catalog/onboarding.ts");
    let text = std::fs::read_to_string(catalog).unwrap();
    let page = text.split("  startOver: {").nth(1).unwrap();
    let gone = page.split("gone: \"").nth(1).unwrap();
    let gone = gone.split('"').next().unwrap();
    let all = (RECORDS.iter().map(|(_, after)| after))
        .chain(SEALS.iter().map(|(.., after)| after))
        .chain(LINKS.iter().map(|(_, after)| after));
    for after in all {
        if let Named(words) = after {
            assert!(gone.contains(words), "the page does not say: {words}");
        }
    }
}
