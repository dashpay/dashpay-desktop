//! Review DW-E0-03 M1: no host crate calls the vault's engine-only entry
//! points: the grant-less background DashPay crypto signer, the
//! identity-scan and registration seeds and master key, and opening a backup bundle. Only dw-engine may
//! call them; a view-facing call would reach key material without a grant,
//! or hand the wallet's seed or a backup's recovery phrase to the UI
//! layer.

use std::fs;
use std::path::{Path, PathBuf};

/// Call forms, so unrelated identifiers do not match.
const FORBIDDEN: [&str; 10] = [
    "dashpay_crypto_signer(",
    "scan_key(",
    "scan_key_held(",
    "master_key(",
    "registration_seed(",
    "registration_seed_held(",
    "VaultScanKey",
    "open_backup_bundle(",
    "seal_shielded_metadata(",
    "open_shielded_metadata(",
];

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// The lines of `text` that name a forbidden call.
fn hits(text: &str) -> Vec<String> {
    text.lines()
        .enumerate()
        .filter(|(_, line)| FORBIDDEN.iter().any(|name| line.contains(name)))
        .map(|(n, line)| format!("{}: {}", n + 1, line.trim()))
        .collect()
}

#[test]
fn no_host_crate_calls_an_engine_only_vault_entry_point() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut found = Vec::new();
    for src in [
        crates.join("dw-app/src"),
        crates.join("dw-desktop/src"),
        crates.join("dw-console/src"),
        crates.join("../bin/dwcli/src"),
    ] {
        assert!(src.is_dir(), "{} is missing", src.display());
        let mut files = Vec::new();
        rust_files(&src, &mut files);
        assert!(!files.is_empty(), "{} has no sources", src.display());
        for file in files {
            for hit in hits(&fs::read_to_string(&file).unwrap()) {
                found.push(format!("{}:{hit}", file.display()));
            }
        }
    }
    assert!(
        found.is_empty(),
        "engine-only vault calls in a host crate:\n{}",
        found.join("\n")
    );
    assert_eq!(
        hits("let k = vault.scan_key(&wallet)?;\nlet s = scan_key_count;"),
        ["1: let k = vault.scan_key(&wallet)?;"]
    );
}
