//! Slot B (quick unlock), the forgot-passphrase recovery and `destroy`
//! (docs/contracts/m2-engine.md §2.9; IOS-009, IOS-011, IOS-014, IOS-016,
//! IOS-109). Rust enforces the spending limit and the passphrase age, so
//! these tests are the control, not the UI.

#![allow(non_snake_case)] // test names carry checklist ids (IOS-011, …)

mod common;

use common::*;
use dw_vault::mnemonic;
use dw_vault::{
    Credential, DEFAULT_QUICK_UNLOCK_SPEND_LIMIT, GrantKind, GrantPurpose, LockState,
    PASSPHRASE_MAX_AGE_SECS, QUICK_UNLOCK_SPEND_LIMITS, UnlockScope, Vault, VaultError,
};
use key_wallet::Network;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use zeroize::Zeroizing;

const PHRASE: &[u8] =
    b"abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";

fn change_credential_grant(v: &Vault) -> String {
    v.authorize(
        GrantPurpose::ChangeCredential,
        None,
        Credential::Passphrase(PASS),
    )
    .expect("passphrase grant")
    .id
}

/// Encrypted vault with wallets 1 and 2, quick unlock enrolled, locked.
fn enrolled(fx: &Fixture) -> (Vault, Vec<u8>) {
    let v = fx.open();
    v.create(Some(PASS)).unwrap();
    v.store_wallet_secret(&wallet(1), &secret(1)).unwrap();
    v.store_wallet_secret(&wallet(2), &secret(2)).unwrap();
    let key = v.enroll_quick_unlock(&change_credential_grant(&v)).unwrap();
    v.lock();
    (v, key.to_vec())
}

fn spend(max_duffs: u64) -> GrantPurpose {
    GrantPurpose::Spend { max_duffs }
}

#[derive(Default)]
struct Device {
    keys: Mutex<HashMap<String, Zeroizing<[u8; 32]>>>,
    during_prompt: Mutex<Option<Vault>>,
    deny: std::sync::atomic::AtomicBool,
    fail_attestation: std::sync::atomic::AtomicBool,
    removal_fails: std::sync::atomic::AtomicBool,
}

impl dw_vault::DeviceAuth for Device {
    fn available(&self) -> bool {
        true
    }

    fn derive(
        &self,
        _: &Path,
        label: &str,
        operation: dw_vault::DeviceOperation,
    ) -> Result<Zeroizing<[u8; 32]>, dw_vault::DeviceFailure> {
        if let Some(vault) = self.during_prompt.lock().unwrap().take() {
            vault.lock();
        }
        if self.deny.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(dw_vault::DeviceFailure {
                error: VaultError::QuickUnlockUnavailable,
                created: false,
            });
        }
        let mut keys = self.keys.lock().unwrap();
        if operation == dw_vault::DeviceOperation::Enroll {
            let bytes = hex::decode(label).unwrap().try_into().unwrap();
            assert!(
                keys.insert(label.to_string(), Zeroizing::new(bytes))
                    .is_none()
            );
            if self
                .fail_attestation
                .load(std::sync::atomic::Ordering::SeqCst)
            {
                return Err(dw_vault::DeviceFailure {
                    error: VaultError::AttestationFailed,
                    created: true,
                });
            }
        }
        keys.get(label).cloned().ok_or(dw_vault::DeviceFailure {
            error: VaultError::QuickUnlockUnavailable,
            created: false,
        })
    }

    fn remove(&self, _: &Path, label: &str) -> Result<(), VaultError> {
        if self.removal_fails.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(VaultError::QuickUnlockUnavailable);
        }
        self.keys.lock().unwrap().remove(label);
        Ok(())
    }
}

fn with_device(fixture: &Fixture, device: &Arc<Device>) -> Vault {
    let mut config = fixture.config();
    config.device_auth = Some(device.clone());
    Vault::open(fixture.vault_dir(), Network::Regtest, "regtest", config).unwrap()
}

fn device_vault(fixture: &Fixture, device: &Arc<Device>) -> Vault {
    let vault = with_device(fixture, device);
    vault.create(Some(PASS)).unwrap();
    vault.store_wallet_secret(&wallet(1), &secret(1)).unwrap();
    vault
        .enroll_device(&change_credential_grant(&vault))
        .unwrap();
    vault
}

#[test]
fn rotating_the_passphrase_removes_legacy_enrollment_too() {
    let fixture = Fixture::new();
    let (vault, key) = enrolled(&fixture);
    assert!(vault.status().legacy_quick_unlock);
    vault.change_passphrase(PASS, OTHER).unwrap();
    drop(vault);
    let vault = fixture.open();
    assert!(!vault.status().quick_unlock_enrolled);
    assert_eq!(
        vault
            .authorize(spend(1), Some(&wallet(1)), Credential::QuickUnlock(&key))
            .unwrap_err(),
        VaultError::QuickUnlockUnavailable
    );
    vault.unlock(OTHER, UnlockScope::Full).unwrap();
}

#[test]
fn a_failed_setup_retires_only_a_newly_created_credential() {
    use std::sync::atomic::Ordering::SeqCst;
    let fixture = Fixture::new();
    let device = Arc::new(Device::default());
    let vault = device_vault(&fixture, &device);
    device.removal_fails.store(true, SeqCst);
    device.deny.store(true, SeqCst);
    assert_eq!(
        vault
            .enroll_device(&change_credential_grant(&vault))
            .unwrap_err(),
        VaultError::QuickUnlockUnavailable
    );
    let pending = || {
        std::fs::read_dir(fixture.vault_dir())
            .unwrap()
            .flatten()
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("retire-device-")
            })
            .count()
    };
    assert_eq!(pending(), 0);
    device.deny.store(false, SeqCst);
    device.fail_attestation.store(true, SeqCst);
    assert_eq!(
        vault
            .enroll_device(&change_credential_grant(&vault))
            .unwrap_err(),
        VaultError::AttestationFailed
    );
    assert_eq!(pending(), 1);
    assert_eq!(device.keys.lock().unwrap().len(), 2);
    drop(vault);
    device.removal_fails.store(false, SeqCst);
    let vault = with_device(&fixture, &device);
    vault.retry_device_removals();
    assert_eq!(pending(), 0);
    assert_eq!(device.keys.lock().unwrap().len(), 1);
    vault.unlock_device().unwrap();
}

#[test]
fn device_grants_preflight_again_before_prompting_even_without_a_full_key() {
    let fixture = Fixture::new();
    let device = Arc::new(Device::default());
    let vault = device_vault(&fixture, &device);
    vault.lock();
    for state in [LockState::Locked, LockState::UnlockedMixingOnly] {
        if state == LockState::UnlockedMixingOnly {
            vault.unlock(PASS, UnlockScope::MixingOnly).unwrap();
        }
        assert!(vault.device_approval_eligible(&[spend(1)]));
        assert!(!vault.device_approval_eligible(&[spend(DEFAULT_QUICK_UNLOCK_SPEND_LIMIT + 1)]));
        vault
            .authorize(spend(1), Some(&wallet(1)), Credential::Device)
            .unwrap();
        assert_eq!(vault.lock_state(), state);
    }
    fixture.clock.advance(PASSPHRASE_MAX_AGE_SECS + 1);
    device.deny.store(true, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(
        vault
            .authorize(spend(1), Some(&wallet(1)), Credential::Device)
            .unwrap_err(),
        VaultError::PassphraseStale
    );
}

#[test]
fn a_locked_offer_cannot_authorize_from_the_display_copy() {
    let fixture = Fixture::new();
    let device = Arc::new(Device::default());
    drop(device_vault(&fixture, &device));
    let mut file = fixture.read_json();
    file["quick_unlock"]["spend_limit_duffs"] = 500_000_000u64.into();
    fixture.write_json(&file);
    let vault = with_device(&fixture, &device);
    assert!(vault.device_approval_eligible(&[spend(500_000_000)]));
    assert!(matches!(
        vault.authorize(spend(500_000_000), Some(&wallet(1)), Credential::Device),
        Err(VaultError::Corrupt(_))
    ));
    assert_eq!(vault.lock_state(), LockState::Locked);
}

#[test]
fn failed_retirement_retries_after_reopening_without_touching_the_new_enrollment() {
    let fixture = Fixture::new();
    let device = Arc::new(Device::default());
    let vault = device_vault(&fixture, &device);
    device
        .removal_fails
        .store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(!vault.remove_quick_unlock().unwrap().quick_unlock_enrolled);
    vault
        .enroll_device(&change_credential_grant(&vault))
        .unwrap();
    assert_eq!(device.keys.lock().unwrap().len(), 2);
    drop(vault);
    let vault = with_device(&fixture, &device);
    device
        .removal_fails
        .store(false, std::sync::atomic::Ordering::SeqCst);
    assert!(vault.device_available());
    assert_eq!(device.keys.lock().unwrap().len(), 1);
    vault.unlock_device().unwrap();
}

#[test]
fn device_eligibility_uses_the_sealed_policy_without_prompting() {
    let fixture = Fixture::new();
    let device = Arc::new(Device::default());
    let vault = device_vault(&fixture, &device);
    device.deny.store(true, std::sync::atomic::Ordering::SeqCst);
    let cap = DEFAULT_QUICK_UNLOCK_SPEND_LIMIT;
    assert!(vault.device_approval_eligible(&[spend(cap)]));
    assert!(!vault.device_approval_eligible(&[spend(cap), spend(1)]));
    assert!(!vault.device_approval_eligible(&[GrantPurpose::IdentityScan]));
    fixture.clock.rewind_wall(1);
    assert!(!vault.device_approval_eligible(&[spend(1)]));
    fixture.clock.advance(1);
    vault
        .enroll_quick_unlock(&change_credential_grant(&vault))
        .unwrap();
    assert!(vault.status().legacy_quick_unlock);
    assert!(!vault.device_approval_eligible(&[spend(1)]));
    vault.remove_quick_unlock().unwrap();
    assert!(!vault.status().legacy_quick_unlock);
}

#[test]
fn device_session_issues_the_identity_scan_and_no_other_credential_free_grant() {
    let fixture = Fixture::new();
    let device = Arc::new(Device::default());
    let vault = device_vault(&fixture, &device);
    vault.lock();
    vault.unlock_device().unwrap();
    assert!(vault.status().device_unlocked);
    let w = Some(&wallet(1));
    let grant = vault
        .authorize(GrantPurpose::IdentityScan, w, Credential::None)
        .unwrap();
    let token = vault
        .redeem_grant(&grant.id, GrantKind::IdentityScan, w)
        .unwrap();
    vault.scan_key(&wallet(1), &token).unwrap();
    assert_eq!(
        vault.authorize(spend(1), w, Credential::None).map(drop),
        Err(VaultError::CredentialRequired)
    );
    assert_eq!(
        vault
            .authorize_set(&[GrantPurpose::IdentityScan, spend(1)], w, Credential::None)
            .map(drop),
        Err(VaultError::CredentialRequired)
    );
}

const OWNER_PURPOSES: [GrantPurpose; 3] = [
    GrantPurpose::Governance,
    GrantPurpose::MasternodeOp { max_duffs: 0 },
    GrantPurpose::MasternodeOp { max_duffs: 1_000 },
];

#[test]
fn device_never_issues_masternode_or_governance_grants() {
    let fixture = Fixture::new();
    let device = Arc::new(Device::default());
    let vault = device_vault(&fixture, &device);
    let w = Some(&wallet(1));
    for state in [
        LockState::Unlocked,
        LockState::Locked,
        LockState::UnlockedMixingOnly,
    ] {
        match state {
            LockState::Locked => {
                vault.lock();
            }
            LockState::UnlockedMixingOnly => {
                vault.unlock(PASS, UnlockScope::MixingOnly).unwrap();
            }
            _ => {}
        }
        assert_eq!(vault.lock_state(), state);
        for purpose in OWNER_PURPOSES {
            assert!(!vault.device_approval_eligible(&[purpose]), "{purpose:?}");
            assert!(
                !vault.device_approval_eligible(&[spend(1), purpose]),
                "{purpose:?}"
            );
            assert_eq!(
                vault.authorize(purpose, w, Credential::Device).map(drop),
                Err(VaultError::CredentialRequired),
                "{state:?} {purpose:?}"
            );
            assert_eq!(
                vault
                    .authorize_set(&[spend(1), purpose], w, Credential::Device)
                    .map(drop),
                Err(VaultError::CredentialRequired),
                "{state:?} {purpose:?}"
            );
        }
        assert!(vault.device_approval_eligible(&[spend(1)]));
        vault.authorize(spend(1), w, Credential::Device).unwrap();
        assert_eq!(vault.lock_state(), state);
    }
}

#[test]
fn quick_unlock_never_issues_masternode_or_governance_grants() {
    let fx = Fixture::new();
    let (v, key) = enrolled(&fx);
    let w = Some(&wallet(1));
    for unlocked in [false, true] {
        if unlocked {
            v.unlock(PASS, UnlockScope::Full).unwrap();
        }
        for purpose in OWNER_PURPOSES {
            assert_eq!(
                v.authorize(purpose, w, Credential::QuickUnlock(&key))
                    .map(drop),
                Err(VaultError::CredentialRequired),
                "{purpose:?}"
            );
            assert_eq!(
                v.authorize_set(&[spend(1), purpose], w, Credential::QuickUnlock(&key))
                    .map(drop),
                Err(VaultError::CredentialRequired),
                "{purpose:?}"
            );
        }
        v.authorize(
            spend(DEFAULT_QUICK_UNLOCK_SPEND_LIMIT),
            w,
            Credential::QuickUnlock(&key),
        )
        .unwrap();
    }
}

#[test]
fn a_device_enrollment_never_opens_through_the_phone_biometric_unlock() {
    let fixture = Fixture::new();
    let device = Arc::new(Device::default());
    drop(device_vault(&fixture, &device));
    let vault = with_device(&fixture, &device);
    allow_window(&vault);
    let key = device.keys.lock().unwrap().values().next().unwrap().clone();
    assert_eq!(
        vault.unlock_quick(&key[..], UnlockScope::Full),
        Err(VaultError::QuickUnlockUnavailable)
    );
    assert_eq!(vault.lock_state(), LockState::Locked);
    assert!(!vault.signing_window_open());
}

#[test]
fn device_unlock_preserves_backups_but_never_grants_ambient_authority() {
    let fixture = Fixture::new();
    let device = Arc::new(Device::default());
    drop(device_vault(&fixture, &device));
    let vault = with_device(&fixture, &device);
    allow_window(&vault);
    fixture.clock.advance(60);
    assert_eq!(vault.unlock_device().unwrap().state, LockState::Unlocked);
    assert!(!vault.signing_window_open());
    assert_eq!(vault.quick_unlock_policy().last_passphrase_at, Some(T0));
    let bundle = vault
        .backup_bundle(&wallet(1), None, b"{}", b"hdr")
        .unwrap();
    let destination = Fixture::new();
    let restored = destination.open();
    restored.create(None).unwrap();
    let (recovered, payload) = restored
        .open_backup_bundle(&bundle, Some(PASS), None, b"hdr")
        .unwrap();
    assert_eq!(&payload[..], b"{}");
    assert_eq!(&recovered.seed[..], &secret(1).seed[..]);
    assert_eq!(&recovered.mnemonic[..], &secret(1).mnemonic[..]);
    for purpose in [GrantPurpose::RevealSecret, spend(1)] {
        assert!(
            vault
                .authorize(purpose, Some(&wallet(1)), Credential::None)
                .is_err()
        );
    }
    assert!(
        vault
            .authorize(GrantPurpose::ChangeCredential, None, Credential::Device)
            .is_err()
    );
    let cap = DEFAULT_QUICK_UNLOCK_SPEND_LIMIT;
    assert_eq!(
        vault
            .authorize_set(
                &[spend(cap), spend(1)],
                Some(&wallet(1)),
                Credential::Device
            )
            .unwrap_err(),
        VaultError::QuickUnlockLimitExceeded { limit_duffs: cap }
    );
    vault
        .authorize(spend(cap), Some(&wallet(1)), Credential::Device)
        .unwrap();
    vault.lock();
    fixture.clock.advance(PASSPHRASE_MAX_AGE_SECS);
    assert_eq!(
        vault.unlock_device().unwrap_err(),
        VaultError::PassphraseStale
    );
    assert_eq!(vault.lock_state(), LockState::Locked);
    vault.unlock(PASS, UnlockScope::Full).unwrap();
}

/// The phone's rule, beside the desktop's above: a phone biometric unlock (`unlock_quick`, a slot B
/// with no device record) opens the post-unlock signing window, only where the user chose the
/// window over "Confirm every payment", and only for payments up to the sealed limit. Purposes that
/// need a credential still ask inside it; a suspend or a lock ends it.
#[test]
fn phone_biometric_unlock_opens_the_signing_window_only_where_allowed_and_up_to_the_limit() {
    let fx = Fixture::new();
    let (v, key) = enrolled(&fx);
    v.unlock_quick(&key, UnlockScope::Full).unwrap();
    assert_eq!(
        v.authorize(spend(1), Some(&wallet(1)), Credential::None)
            .unwrap_err(),
        VaultError::CredentialRequired
    );
    v.lock();

    allow_window(&v);
    v.unlock_quick(&key, UnlockScope::Full).unwrap();
    assert!(v.signing_window_open());
    let limit = v.quick_unlock_policy().spend_limit_duffs;
    v.authorize(spend(limit), Some(&wallet(1)), Credential::None)
        .unwrap();
    assert_eq!(
        v.authorize(spend(1), Some(&wallet(1)), Credential::None)
            .unwrap_err(),
        VaultError::CredentialRequired
    );
    for (purpose, wallet) in [
        (GrantPurpose::RevealSecret, Some(wallet(1))),
        (GrantPurpose::ChangeCredential, None),
        (GrantPurpose::Wipe, None),
        (GrantPurpose::Governance, Some(wallet(1))),
    ] {
        assert!(
            v.authorize(purpose, wallet.as_ref(), Credential::None)
                .is_err()
        );
    }

    v.end_signing_window();
    assert!(!v.signing_window_open());
    v.lock();
    v.unlock_quick(&key, UnlockScope::Full).unwrap();
    assert!(v.signing_window_open());
    v.lock();
    assert!(!v.signing_window_open());
}

#[test]
fn device_enrollment_and_prompt_are_bound_to_the_original_epoch() {
    let fixture = Fixture::new();
    let device = Arc::new(Device::default());
    let vault = device_vault(&fixture, &device);
    assert_eq!(
        vault.enroll_device("missing").unwrap_err(),
        VaultError::GrantInvalid
    );
    let grant = change_credential_grant(&vault);
    *device.during_prompt.lock().unwrap() = Some(vault.clone());
    assert!(vault.enroll_device(&grant).is_err());
    assert_eq!(device.keys.lock().unwrap().len(), 1);
    vault.unlock_device().unwrap();
    *device.during_prompt.lock().unwrap() = Some(vault.clone());
    assert!(
        vault
            .authorize(spend(1), Some(&wallet(1)), Credential::Device)
            .is_err()
    );
    assert_eq!(vault.lock_state(), LockState::Locked);
    device.deny.store(true, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(
        vault.unlock_device().unwrap_err(),
        VaultError::QuickUnlockUnavailable
    );
    assert_eq!(vault.status().failed_attempts, 0);
    vault.unlock(PASS, UnlockScope::Full).unwrap();
    vault.remove_quick_unlock().unwrap();
    assert!(device.keys.lock().unwrap().is_empty());
}

#[test]
fn device_unlock_neither_bypasses_nor_resets_passphrase_throttling() {
    let fixture = Fixture::new();
    let device = Arc::new(Device::default());
    let vault = device_vault(&fixture, &device);
    vault.lock();
    for _ in 0..3 {
        assert!(vault.unlock(OTHER, UnlockScope::Full).is_err());
    }
    assert_eq!(
        vault.unlock_device().unwrap_err(),
        VaultError::Throttled {
            retry_after_secs: 60
        }
    );
    fixture.clock.advance(60);
    assert_eq!(vault.unlock_device().unwrap().failed_attempts, 3);
    vault.lock();
    assert_eq!(
        vault
            .unlock(PASS, UnlockScope::Full)
            .unwrap()
            .failed_attempts,
        0
    );
}

#[test]
fn device_unlock_requires_an_intact_backup_key() {
    let fixture = Fixture::new();
    let device = Arc::new(Device::default());
    drop(device_vault(&fixture, &device));
    let mut file = fixture.read_json();
    let ciphertext = &mut file["slot_b"]["device"]["wrapped_backup"]["ct"];
    *ciphertext = flip_hex(ciphertext.as_str().unwrap()).into();
    fixture.write_json(&file);
    let vault = with_device(&fixture, &device);
    assert_eq!(
        vault.unlock_device().unwrap_err(),
        VaultError::QuickUnlockUnavailable
    );
    assert_eq!(vault.lock_state(), LockState::Locked);
    vault.unlock(PASS, UnlockScope::Full).unwrap();
}

#[test]
fn destroy_retires_the_native_key() {
    let fixture = Fixture::new();
    let device = Arc::new(Device::default());
    let vault = with_device(&fixture, &device);
    vault.create(Some(PASS)).unwrap();
    vault
        .enroll_device(&change_credential_grant(&vault))
        .unwrap();
    vault.destroy(Credential::Passphrase(PASS)).unwrap();
    assert!(device.keys.lock().unwrap().is_empty());
}

#[test]
fn restoring_a_retired_device_record_cannot_authorize_after_rotation() {
    let fixture = Fixture::new();
    let device = Arc::new(Device::default());
    let vault = device_vault(&fixture, &device);
    let previous = fixture.read_json()["slot_b"].clone();
    let keys = device.keys.lock().unwrap().clone();
    vault.change_passphrase(PASS, OTHER).unwrap();
    let mut file = fixture.read_json();
    file["slot_b"] = previous;
    fixture.write_json(&file);
    *device.keys.lock().unwrap() = keys;
    let reopened = with_device(&fixture, &device);
    assert_eq!(
        reopened
            .authorize(spend(1), Some(&wallet(1)), Credential::Device)
            .unwrap_err(),
        VaultError::QuickUnlockUnavailable
    );
    assert_eq!(
        reopened.unlock_device().unwrap_err(),
        VaultError::QuickUnlockUnavailable
    );
    reopened.unlock(OTHER, UnlockScope::Full).unwrap();
}

#[test]
fn rotating_the_passphrase_retires_device_and_its_backup_key() {
    let fixture = Fixture::new();
    let device = Arc::new(Device::default());
    let vault = device_vault(&fixture, &device);
    vault
        .enroll_device(&change_credential_grant(&vault))
        .unwrap();
    assert_eq!(device.keys.lock().unwrap().len(), 1);
    vault.change_passphrase(PASS, OTHER).unwrap();
    assert!(device.keys.lock().unwrap().is_empty());
    let vault = with_device(&fixture, &device);
    assert!(!vault.status().quick_unlock_enrolled);
    assert!(vault.unlock_device().is_err());
    vault.unlock(OTHER, UnlockScope::Full).unwrap();
}

#[test]
fn test_IOS_011_enrol_needs_an_encrypted_vault_and_a_passphrase_grant() {
    let fx = Fixture::new();
    let v = fx.open();
    v.create(None).unwrap();
    assert_eq!(
        v.enroll_quick_unlock("nope").unwrap_err(),
        VaultError::NotEncrypted
    );

    let fx = Fixture::new();
    let v = fx.open();
    v.create(Some(PASS)).unwrap();
    assert_eq!(
        v.enroll_quick_unlock("nope").unwrap_err(),
        VaultError::GrantInvalid
    );
    // A grant for another purpose is refused and left alone.
    let reveal = v
        .authorize(
            GrantPurpose::RevealSecret,
            Some(&wallet(1)),
            Credential::Passphrase(PASS),
        )
        .unwrap();
    assert_eq!(
        v.enroll_quick_unlock(&reveal.id).unwrap_err(),
        VaultError::GrantPurposeMismatch
    );

    let key = v.enroll_quick_unlock(&change_credential_grant(&v)).unwrap();
    assert_eq!(key.len(), 32);
    assert!(v.status().quick_unlock_enrolled);
    let policy = v.quick_unlock_policy();
    assert!(policy.enrolled);
    assert_eq!(policy.spend_limit_duffs, DEFAULT_QUICK_UNLOCK_SPEND_LIMIT);
    assert_eq!(policy.passphrase_max_age_secs, PASSPHRASE_MAX_AGE_SECS);
    assert_eq!(policy.last_passphrase_at, Some(T0));
    // The wrap key is not in the file.
    let raw = fx.raw();
    assert!(
        !raw.windows(key.len()).any(|w| w == &key[..]),
        "wrap key leaked into the vault file"
    );
    assert!(!String::from_utf8_lossy(&raw).contains(&hex::encode(&key[..])));
}

#[test]
fn test_IOS_016_quick_unlock_spends_up_to_the_limit_only() {
    let fx = Fixture::new();
    let (v, key) = enrolled(&fx);
    let w = Some(&wallet(1));

    let grant = v
        .authorize(
            spend(DEFAULT_QUICK_UNLOCK_SPEND_LIMIT),
            w,
            Credential::QuickUnlock(&key),
        )
        .unwrap();
    // The lock state does not change; the grant carries its own key.
    assert_eq!(v.lock_state(), LockState::Locked);
    let token = v.redeem_grant(&grant.id, GrantKind::Spend, w).unwrap();
    v.signer(&wallet(1), &token)
        .expect("signer from the grant's key");

    assert_eq!(
        v.authorize(
            spend(DEFAULT_QUICK_UNLOCK_SPEND_LIMIT + 1),
            w,
            Credential::QuickUnlock(&key)
        ),
        Err(VaultError::QuickUnlockLimitExceeded {
            limit_duffs: DEFAULT_QUICK_UNLOCK_SPEND_LIMIT
        })
    );
    v.authorize(GrantPurpose::SignMessage, w, Credential::QuickUnlock(&key))
        .unwrap();
}

#[test]
fn test_IOS_011_quick_unlock_never_reveals_wipes_or_changes_credentials() {
    let fx = Fixture::new();
    let (v, key) = enrolled(&fx);
    for (purpose, w) in [
        (GrantPurpose::RevealSecret, Some(wallet(1))),
        (GrantPurpose::Wipe, Some(wallet(1))),
        (GrantPurpose::ChangeCredential, None),
        // The identity scan releases the master key: never by quick unlock
        // (E0-04 design §3.7).
        (GrantPurpose::IdentityScan, Some(wallet(1))),
    ] {
        assert_eq!(
            v.authorize(purpose, w.as_ref(), Credential::QuickUnlock(&key)),
            Err(VaultError::CredentialRequired),
            "{purpose:?}"
        );
    }
    // Also while unlocked.
    v.unlock(PASS, UnlockScope::Full).unwrap();
    assert_eq!(
        v.authorize(
            GrantPurpose::RevealSecret,
            Some(&wallet(1)),
            Credential::QuickUnlock(&key)
        ),
        Err(VaultError::CredentialRequired)
    );
}

#[test]
fn test_IOS_011_wrong_or_stale_keys_are_refused() {
    let fx = Fixture::new();
    let (v, key) = enrolled(&fx);
    let w = Some(&wallet(1));
    assert_eq!(
        v.authorize(spend(1), w, Credential::QuickUnlock(&[7; 32])),
        Err(VaultError::QuickUnlockUnavailable)
    );
    assert!(matches!(
        v.authorize(spend(1), w, Credential::QuickUnlock(&[7; 5])),
        Err(VaultError::InvalidArgument(_))
    ));
    // A failed quick unlock does not count toward the passphrase throttle.
    assert_eq!(v.status().failed_attempts, 0);

    // Re-enrolling replaces the key; the old one stops working.
    let fresh = v.enroll_quick_unlock(&change_credential_grant(&v)).unwrap();
    assert_eq!(
        v.authorize(spend(1), w, Credential::QuickUnlock(&key)),
        Err(VaultError::QuickUnlockUnavailable)
    );
    v.authorize(spend(1), w, Credential::QuickUnlock(&fresh))
        .unwrap();

    // Removing slot B: unavailable; idempotent.
    assert!(!v.remove_quick_unlock().unwrap().quick_unlock_enrolled);
    v.remove_quick_unlock().unwrap();
    assert_eq!(
        v.authorize(spend(1), w, Credential::QuickUnlock(&fresh)),
        Err(VaultError::QuickUnlockUnavailable)
    );
}

#[test]
fn test_IOS_011_passphrase_older_than_seven_days_stales_quick_unlock() {
    let fx = Fixture::new();
    let (v, key) = enrolled(&fx);
    let w = Some(&wallet(1));
    fx.clock.advance(PASSPHRASE_MAX_AGE_SECS);
    v.authorize(spend(1), w, Credential::QuickUnlock(&key))
        .unwrap();
    fx.clock.advance(1);
    assert_eq!(
        v.authorize(spend(1), w, Credential::QuickUnlock(&key)),
        Err(VaultError::PassphraseStale)
    );

    // Entering the passphrase refreshes it, and the time survives a restart.
    v.unlock(PASS, UnlockScope::Full).unwrap();
    v.lock();
    let reopened = fx.open();
    assert!(reopened.status().quick_unlock_enrolled);
    assert_eq!(
        reopened.quick_unlock_policy().last_passphrase_at,
        Some(T0 + PASSPHRASE_MAX_AGE_SECS + 1)
    );
    reopened
        .authorize(spend(1), w, Credential::QuickUnlock(&key))
        .unwrap();
}

#[test]
fn test_IOS_016_spending_limit_options_need_a_passphrase_grant() {
    let fx = Fixture::new();
    let (v, key) = enrolled(&fx);
    let w = Some(&wallet(1));
    let grant = change_credential_grant(&v);
    assert!(matches!(
        v.set_quick_unlock_spend_limit(&grant, 12_345),
        Err(VaultError::InvalidArgument(_))
    ));
    // The invalid value did not consume the grant.
    let policy = v.set_quick_unlock_spend_limit(&grant, 100_000_000).unwrap();
    assert_eq!(policy.spend_limit_duffs, 100_000_000);
    v.authorize(spend(100_000_000), w, Credential::QuickUnlock(&key))
        .unwrap();

    let policy = v
        .set_quick_unlock_spend_limit(&change_credential_grant(&v), 0)
        .unwrap();
    assert_eq!(policy.spend_limit_duffs, 0);
    assert_eq!(
        v.authorize(spend(1), w, Credential::QuickUnlock(&key)),
        Err(VaultError::QuickUnlockLimitExceeded { limit_duffs: 0 })
    );

    // The limit survives removal and re-enrolment.
    v.remove_quick_unlock().unwrap();
    v.enroll_quick_unlock(&change_credential_grant(&v)).unwrap();
    assert_eq!(v.quick_unlock_policy().spend_limit_duffs, 0);
}

#[test]
fn test_IOS_016_editing_the_policy_in_the_file_is_detected() {
    let fx = Fixture::new();
    let (_v, key) = enrolled(&fx);
    let mut json = fx.read_json();
    json["quick_unlock"]["spend_limit_duffs"] = serde_json::json!(500_000_000u64);
    fx.write_json(&json);
    let v = fx.open();
    // The display copy shows the edit, but authorize checks the sealed one.
    assert_eq!(v.quick_unlock_policy().spend_limit_duffs, 500_000_000);
    assert!(matches!(
        v.authorize(
            spend(500_000_000),
            Some(&wallet(1)),
            Credential::QuickUnlock(&key)
        ),
        Err(VaultError::Corrupt(_))
    ));

    // Refreshing the passphrase time in the file is detected the same way.
    let fx = Fixture::new();
    let (_v, key) = enrolled(&fx);
    fx.clock.advance(PASSPHRASE_MAX_AGE_SECS + 1);
    let mut json = fx.read_json();
    json["quick_unlock"]["last_passphrase_at"] =
        serde_json::json!(T0 + PASSPHRASE_MAX_AGE_SECS + 1);
    fx.write_json(&json);
    assert!(matches!(
        fx.open()
            .authorize(spend(1), Some(&wallet(1)), Credential::QuickUnlock(&key)),
        Err(VaultError::Corrupt(_))
    ));
}

#[test]
fn test_IOS_014_recovery_replaces_the_vault_with_the_phrase() {
    let fx = Fixture::new();
    let phrase_secret = mnemonic::derive_secret(PHRASE, b"", false).unwrap();
    let id = mnemonic::wallet_id_for_seed(&phrase_secret.seed, Network::Regtest).unwrap();
    let device = Arc::new(Device::default());
    let v = with_device(&fx, &device);
    v.create(Some(PASS)).unwrap();
    v.store_wallet_secret(&id, &phrase_secret).unwrap();
    v.store_wallet_secret(&wallet(2), &secret(2)).unwrap();
    v.enroll_device(&change_credential_grant(&v)).unwrap();
    v.lock();
    let old_file = fx.raw();

    // The phrase must derive the wallet.
    assert_eq!(
        v.recover_with_mnemonic(&wallet(2), PHRASE, b"", OTHER),
        Err(VaultError::RecoveryMismatch)
    );
    assert_eq!(
        v.recover_with_mnemonic(&id, b"not a phrase", b"", OTHER),
        Err(VaultError::RecoveryMismatch)
    );
    assert_eq!(
        v.recover_with_mnemonic(&id, PHRASE, b"wrong 25th word", OTHER),
        Err(VaultError::RecoveryMismatch)
    );
    assert!(matches!(
        v.recover_with_mnemonic(&id, PHRASE, b"", b""),
        Err(VaultError::PassphraseRejected(_))
    ));
    assert_eq!(fx.raw(), old_file, "a refused recovery changed the vault");

    let lost = v.recover_with_mnemonic(&id, PHRASE, b"", OTHER).unwrap();
    assert!(device.keys.lock().unwrap().is_empty());
    assert_eq!(lost, vec![wallet(2)]);
    let status = v.status();
    assert_eq!(status.state, LockState::Unlocked);
    assert!(!status.quick_unlock_enrolled);
    assert_eq!(status.wallets_with_secrets, vec![id]);

    // The old file is kept next to the new one.
    let copies: Vec<_> = std::fs::read_dir(fx.vault_dir())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("vault.dwv.replaced-")
        })
        .collect();
    assert_eq!(copies.len(), 1);
    assert_eq!(std::fs::read(copies[0].path()).unwrap(), old_file);

    // A fresh process: the new passphrase opens it, the old one does not.
    let reopened = fx.open();
    assert!(matches!(
        reopened.unlock(PASS, UnlockScope::Full),
        Err(VaultError::WrongPassphrase { .. })
    ));
    reopened.unlock(OTHER, UnlockScope::Full).unwrap();
    let reveal = reopened
        .authorize(
            GrantPurpose::RevealSecret,
            Some(&id),
            Credential::Passphrase(OTHER),
        )
        .unwrap();
    assert_eq!(
        &reopened.reveal_mnemonic(&id, &reveal.id).unwrap().phrase[..],
        PHRASE
    );
}

#[test]
fn test_IOS_014_recovery_needs_an_encrypted_vault() {
    let fx = Fixture::new();
    let phrase_secret = mnemonic::derive_secret(PHRASE, b"", false).unwrap();
    let id = mnemonic::wallet_id_for_seed(&phrase_secret.seed, Network::Regtest).unwrap();
    let v = fx.open();
    assert_eq!(
        v.recover_with_mnemonic(&id, PHRASE, b"", OTHER),
        Err(VaultError::NoVault)
    );
    v.create(None).unwrap();
    assert_eq!(
        v.recover_with_mnemonic(&id, PHRASE, b"", OTHER),
        Err(VaultError::NotEncrypted)
    );
}

/// The `vault.dwv.replaced-*` copies next to the vault, oldest first.
fn replaced_copies(fx: &Fixture) -> Vec<(std::path::PathBuf, Vec<u8>)> {
    let mut copies: Vec<_> = std::fs::read_dir(fx.vault_dir())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("vault.dwv.replaced-")
        })
        .map(|e| (e.path(), std::fs::read(e.path()).unwrap()))
        .collect();
    copies.sort();
    copies
}

/// Start over: an empty vault under a new passphrase, the old file kept
/// beside it. What was sealed to a wallet's seed opens again once that
/// wallet is back; what only the old key opened does not.
#[test]
fn a_start_over_leaves_an_empty_vault_and_keeps_every_old_file() {
    let fx = Fixture::new();
    let v = fx.open();
    assert_eq!(v.start_over(OTHER), Err(VaultError::NoVault));
    v.create(Some(PASS)).unwrap();
    v.store_wallet_secret(&wallet(1), &secret(1)).unwrap();
    v.store_wallet_secret(&wallet(2), &secret(2)).unwrap();
    let card = v
        .seal_wallet_data(&wallet(1), "giftcards.order", b"code")
        .unwrap();
    let note = v.seal_shielded_metadata("w1", "row", b"for lunch").unwrap();
    assert!(
        matches!(v.start_over(OTHER), Err(VaultError::InvalidArgument(_))),
        "an open vault"
    );
    v.unlock(PASS, UnlockScope::MixingOnly).unwrap();
    assert_eq!(v.status().state, LockState::UnlockedMixingOnly);
    assert!(
        matches!(v.start_over(OTHER), Err(VaultError::InvalidArgument(_))),
        "one opened for mixing"
    );
    v.unlock(PASS, UnlockScope::Full).unwrap();
    v.lock_for_mixing();
    assert_eq!(v.status().state, LockState::Locked);
    assert!(
        matches!(v.start_over(OTHER), Err(VaultError::InvalidArgument(_))),
        "one that locked and goes on mixing"
    );
    v.lock();
    let first = fx.raw();
    assert!(matches!(
        v.start_over(b""),
        Err(VaultError::PassphraseRejected(_))
    ));
    assert_eq!(fx.raw(), first);

    let id = v.vault_id();
    assert_eq!(v.start_over(OTHER).unwrap(), vec![wallet(1), wallet(2)]);
    assert_ne!(v.vault_id(), id);
    let status = v.status();
    assert_eq!(status.state, LockState::Unlocked);
    assert_eq!(status.wallets_with_secrets, Vec::<[u8; 32]>::new());
    assert!(v.holds_nothing());
    assert_eq!(status.replaced_vault_copies, 1);
    assert!(matches!(
        v.open_wallet_data(&wallet(1), "giftcards.order", &card),
        Err(VaultError::NoSecret)
    ));
    v.store_wallet_secret(&wallet(1), &secret(1)).unwrap();
    assert_eq!(
        &v.open_wallet_data(&wallet(1), "giftcards.order", &card)
            .unwrap()[..],
        b"code"
    );
    assert!(v.open_shielded_metadata("w1", "row", &note).is_err());

    // A second one, in the same second, keeps both files.
    v.lock();
    let second = fx.raw();
    let reopened = fx.open();
    assert_eq!(reopened.start_over(PASS).unwrap(), vec![wallet(1)]);
    let mut kept: Vec<_> = replaced_copies(&fx)
        .into_iter()
        .map(|(_, raw)| raw)
        .collect();
    let mut old = vec![first, second];
    kept.sort();
    old.sort();
    assert_eq!(kept, old);
    let reopened = fx.open();
    reopened.unlock(PASS, UnlockScope::Full).unwrap();
    assert_eq!(reopened.status().replaced_vault_copies, 2);

    // Only a wipe that asks for them deletes them, and only behind its credential.
    assert!(
        reopened
            .destroy_with_copies(Credential::Passphrase(OTHER))
            .is_err()
    );
    assert_eq!(replaced_copies(&fx).len(), 2);
    // Until everything is out of the way a failure leaves every copy, and the vault to try again on: something is
    // where the vault goes, or where the last copy goes.
    let (vault, before) = (fx.vault_dir().join("vault.dwv"), replaced_copies(&fx));
    let last = before[1].0.file_name().unwrap().to_string_lossy();
    let last = last.replace(".replaced-", ".wiping-");
    let fails = |why: &str| {
        let wiped = reopened.destroy_with_copies(Credential::Passphrase(PASS));
        assert!(wiped.is_err(), "{why}");
        assert_eq!(replaced_copies(&fx), before, "{why}");
        assert!(vault.exists(), "{why}");
        assert_eq!(reopened.status().state, LockState::Unlocked, "{why}");
        assert_eq!(reopened.status().replaced_vault_copies, 2, "{why}");
    };
    for name in ["vault.dwv.wiping", &last] {
        std::fs::create_dir(fx.vault_dir().join(name)).unwrap();
        fails(name);
        std::fs::remove_dir(fx.vault_dir().join(name)).unwrap();
    }
    let status = reopened
        .destroy_with_copies(Credential::Passphrase(PASS))
        .unwrap();
    assert_eq!(
        (status.replaced_vault_copies, status.state),
        (0, LockState::NoVault)
    );
    assert!(replaced_copies(&fx).is_empty());
}

/// Once everything is out of the way the wipe holds: a file that can't be deleted then goes at a later start,
/// after the rest, and no vault made meanwhile loses its own copies.
#[test]
fn what_a_wipe_could_not_delete_goes_at_a_later_start() {
    let fx = Fixture::new();
    let v = fx.open();
    v.create(Some(PASS)).unwrap();
    v.lock();
    v.start_over(OTHER).unwrap();
    // `remove_file` refuses a folder.
    std::fs::create_dir(fx.vault_dir().join("vault.dwv.replaced-stuck")).unwrap();
    let status = v
        .destroy_with_copies(Credential::Passphrase(OTHER))
        .unwrap();
    assert_eq!(
        (status.state, status.replaced_vault_copies),
        (LockState::NoVault, 0)
    );
    let left = || {
        let mut names: Vec<_> = std::fs::read_dir(fx.vault_dir())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|n| n.contains("wiping"))
            .collect();
        names.sort();
        names
    };
    assert_eq!(left(), ["vault.dwv.wiping", "vault.dwv.wiping-stuck"]);

    v.create(Some(PASS)).unwrap();
    v.lock();
    v.start_over(OTHER).unwrap();
    assert_eq!(fx.open().status().replaced_vault_copies, 1);
    assert_eq!(left().len(), 2);
    std::fs::remove_dir(fx.vault_dir().join("vault.dwv.wiping-stuck")).unwrap();
    let v = fx.open();
    assert_eq!(v.status().state, LockState::Locked);
    assert_eq!(replaced_copies(&fx).len(), 1);
    assert!(left().is_empty());
}

/// The app ends in the middle of a wipe that deletes the copies: the next start finishes it, but touches no
/// copy where there is a vault again.
#[test]
fn a_wipe_that_stopped_is_finished_at_the_next_start() {
    let fx = Fixture::new();
    let v = fx.open();
    v.create(Some(PASS)).unwrap();
    v.lock();
    v.start_over(OTHER).unwrap();
    drop(v);
    let (vault, aside) = (
        fx.vault_dir().join("vault.dwv"),
        fx.vault_dir().join("vault.dwv.wiping"),
    );
    std::fs::copy(&vault, &aside).unwrap();
    let v = fx.open();
    assert_eq!(v.status().state, LockState::Locked);
    assert_eq!(replaced_copies(&fx).len(), 1);
    assert!(!aside.exists());
    drop(v);

    std::fs::rename(&vault, &aside).unwrap();
    let status = fx.open().status();
    assert_eq!(
        (status.state, status.replaced_vault_copies),
        (LockState::NoVault, 0)
    );
    assert!(replaced_copies(&fx).is_empty());
    assert!(!aside.exists() && !vault.exists());
}

/// The same after each step of the wipe: the vault moved aside, one copy, both, then one deleted, then both.
#[test]
fn a_wipe_is_finished_whichever_step_it_stopped_after() {
    for gone in 0..=4 {
        let fx = Fixture::new();
        let v = fx.open();
        v.create(Some(PASS)).unwrap();
        v.lock();
        v.start_over(OTHER).unwrap();
        v.lock();
        v.start_over(PASS).unwrap();
        drop(v);
        let aside = fx.vault_dir().join("vault.dwv.wiping");
        std::fs::rename(fx.vault_dir().join("vault.dwv"), &aside).unwrap();
        let copies = replaced_copies(&fx);
        assert_eq!(copies.len(), 2);
        for (path, _) in copies.iter().take(gone.min(2)) {
            let name = path.file_name().unwrap().to_string_lossy();
            let to = name.replace(".replaced-", ".wiping-");
            std::fs::rename(path, fx.vault_dir().join(to)).unwrap();
        }
        // Then the deletes: the copies first, the vault last.
        for (path, _) in copies.iter().take(gone.saturating_sub(2)) {
            let name = path.file_name().unwrap().to_string_lossy();
            let to = name.replace(".replaced-", ".wiping-");
            std::fs::remove_file(fx.vault_dir().join(to)).unwrap();
        }
        let v = fx.open();
        assert_eq!(v.status().state, LockState::NoVault, "after step {gone}");
        let left = std::fs::read_dir(fx.vault_dir()).unwrap().filter(|e| {
            let name = e.as_ref().unwrap().file_name();
            name.to_string_lossy().starts_with("vault.dwv")
        });
        assert_eq!(left.count(), 0, "after step {gone}");
        v.create(Some(PASS)).unwrap();
        assert_eq!(v.status().replaced_vault_copies, 0);
    }
}

/// A crash while a new vault is first written is no wipe: the kept copies stay.
#[test]
fn a_half_written_vault_leaves_the_kept_copies() {
    let fx = Fixture::new();
    let v = fx.open();
    v.create(Some(PASS)).unwrap();
    v.lock();
    v.start_over(OTHER).unwrap();
    drop(v);
    std::fs::rename(
        fx.vault_dir().join("vault.dwv"),
        fx.vault_dir().join("vault.dwv.tmp"),
    )
    .unwrap();
    let v = fx.open();
    assert_eq!(v.status().replaced_vault_copies, 1);
    assert_eq!(replaced_copies(&fx).len(), 1);
    // A wipe that asks for the copies deletes both, also with nothing but the half-written file there.
    v.destroy_with_copies(Credential::None).unwrap();
    assert!(replaced_copies(&fx).is_empty());
    let half = fx.vault_dir().join("vault.dwv.tmp");
    assert!(!half.exists());
    std::fs::write(&half, b"{").unwrap();
    v.destroy_with_copies(Credential::None).unwrap();
    assert!(!half.exists());
}

/// A phrase is no way into a vault that holds no seed for its wallet (one
/// added watch-only, or none at all): the vault, its seeds and its
/// passphrase stay as they were.
#[test]
fn test_IOS_014_recovery_refuses_a_wallet_the_vault_holds_no_seed_for() {
    let fx = Fixture::new();
    let phrase_secret = mnemonic::derive_secret(PHRASE, b"", false).unwrap();
    let id = mnemonic::wallet_id_for_seed(&phrase_secret.seed, Network::Regtest).unwrap();
    let v = fx.open();
    v.create(Some(PASS)).unwrap();
    let empty = fx.raw();
    assert_eq!(
        v.recover_with_mnemonic(&id, PHRASE, b"", OTHER),
        Err(VaultError::RecoveryMismatch)
    );
    assert_eq!(fx.raw(), empty, "a refused recovery changed the vault");

    v.store_wallet_secret(&wallet(1), &secret(1)).unwrap();
    v.store_wallet_secret(&wallet(2), &secret(2)).unwrap();
    v.lock();
    let held = fx.raw();
    assert_eq!(
        v.recover_with_mnemonic(&id, PHRASE, b"", OTHER),
        Err(VaultError::RecoveryMismatch)
    );
    assert_eq!(fx.raw(), held, "a refused recovery changed the vault");
    assert!(replaced_copies(&fx).is_empty());

    let reopened = fx.open();
    assert!(matches!(
        reopened.unlock(OTHER, UnlockScope::Full),
        Err(VaultError::WrongPassphrase { .. })
    ));
    reopened.unlock(PASS, UnlockScope::Full).unwrap();
    assert_eq!(
        reopened.status().wallets_with_secrets,
        vec![wallet(1), wallet(2)]
    );
}

/// "Delete All" after a recovery deletes the vault but keeps the copy the
/// recovery replaced: it holds the other wallets' seeds, under the old
/// passphrase.
#[test]
fn test_IOS_109_destroy_keeps_the_vault_a_recovery_replaced() {
    let fx = Fixture::new();
    let phrase_secret = mnemonic::derive_secret(PHRASE, b"", false).unwrap();
    let id = mnemonic::wallet_id_for_seed(&phrase_secret.seed, Network::Regtest).unwrap();
    let v = fx.open();
    v.create(Some(PASS)).unwrap();
    v.store_wallet_secret(&id, &phrase_secret).unwrap();
    v.store_wallet_secret(&wallet(2), &secret(2)).unwrap();
    v.lock();
    let old_file = fx.raw();
    assert_eq!(v.status().replaced_vault_copies, 0);
    assert_eq!(
        v.recover_with_mnemonic(&id, PHRASE, b"", OTHER).unwrap(),
        vec![wallet(2)]
    );
    assert_eq!(v.status().replaced_vault_copies, 1);

    let wipe = v
        .authorize(GrantPurpose::Wipe, Some(&id), Credential::Passphrase(OTHER))
        .unwrap();
    let token = v
        .redeem_grant(&wipe.id, GrantKind::Wipe, Some(&id))
        .unwrap();
    assert!(v.wipe_wallet_secret(&id, &token).unwrap());
    assert_eq!(
        v.destroy(Credential::Passphrase(OTHER)).unwrap().state,
        LockState::NoVault
    );
    assert!(!fx.file_path().exists());
    let copies = replaced_copies(&fx);
    assert_eq!(copies.len(), 1);
    assert_eq!(copies[0].1, old_file);
    // The status says so, with no vault and after a restart.
    assert_eq!(v.status().replaced_vault_copies, 1);
    assert_eq!(fx.open().status().replaced_vault_copies, 1);

    // Put back, the kept copy opens with the old passphrase.
    std::fs::copy(&copies[0].0, fx.file_path()).unwrap();
    let old = fx.open();
    old.unlock(PASS, UnlockScope::Full).unwrap();
    assert!(old.status().wallets_with_secrets.contains(&wallet(2)));
}

#[test]
fn test_IOS_109_destroy_needs_an_empty_vault_and_the_passphrase() {
    let fx = Fixture::new();
    let (v, key) = enrolled(&fx);
    assert_eq!(
        v.destroy(Credential::Passphrase(PASS)),
        Err(VaultError::NotEmpty)
    );
    for n in [1, 2] {
        let wipe = v
            .authorize(
                GrantPurpose::Wipe,
                Some(&wallet(n)),
                Credential::Passphrase(PASS),
            )
            .unwrap();
        let token = v
            .redeem_grant(&wipe.id, GrantKind::Wipe, Some(&wallet(n)))
            .unwrap();
        assert!(v.wipe_wallet_secret(&wallet(n), &token).unwrap());
    }
    assert_eq!(
        v.destroy(Credential::QuickUnlock(&key)),
        Err(VaultError::CredentialRequired)
    );
    assert_eq!(
        v.destroy(Credential::None),
        Err(VaultError::CredentialRequired)
    );
    assert!(matches!(
        v.destroy(Credential::Passphrase(b"nope")),
        Err(VaultError::WrongPassphrase { .. })
    ));
    let status = v.destroy(Credential::Passphrase(PASS)).unwrap();
    assert_eq!(status.state, LockState::NoVault);
    assert!(!fx.file_path().exists());
    assert_eq!(fx.open().lock_state(), LockState::NoVault);
    // Idempotent.
    assert_eq!(
        v.destroy(Credential::None).unwrap().state,
        LockState::NoVault
    );
    // A new vault can be created afterwards.
    v.create(Some(OTHER)).unwrap();
}

#[test]
fn test_IOS_009_destroy_of_an_unencrypted_vault_deletes_the_os_store_key() {
    let fx = Fixture::new();
    let v = fx.open();
    v.create(None).unwrap();
    assert_eq!(fx.os.len(), 1);
    assert_eq!(
        v.destroy(Credential::None).unwrap().state,
        LockState::NoVault
    );
    assert_eq!(fx.os.len(), 0);
    assert!(!fx.file_path().exists());
}

/// A recovery keeps the replaced vault's sealed spending limit when the
/// data key is in memory. Locked (the passphrase is forgotten) nothing
/// authenticates the old limit: the plain copy can say anything, a valid
/// higher limit included, so the new vault starts at 0.
#[test]
fn a_recovery_keeps_the_spending_limit() {
    for (limit, plain, locked, kept) in [
        (0, None, true, 0),
        (10_000_000, None, true, 0),
        (DEFAULT_QUICK_UNLOCK_SPEND_LIMIT, None, true, 0),
        (0, Some(DEFAULT_QUICK_UNLOCK_SPEND_LIMIT), true, 0),
        (0, Some(123), true, 0),
        (100_000_000, None, false, 100_000_000),
        (0, None, false, 0),
    ] {
        let fx = Fixture::new();
        let phrase_secret = mnemonic::derive_secret(PHRASE, b"", false).unwrap();
        let id = mnemonic::wallet_id_for_seed(&phrase_secret.seed, Network::Regtest).unwrap();
        let mut v = fx.open();
        v.create(Some(PASS)).unwrap();
        v.store_wallet_secret(&id, &phrase_secret).unwrap();
        v.set_quick_unlock_spend_limit(&change_credential_grant(&v), limit)
            .unwrap();
        if let Some(plain) = plain {
            drop(v);
            let mut json = fx.read_json();
            json["quick_unlock"]["spend_limit_duffs"] = serde_json::json!(plain);
            fx.write_json(&json);
            v = fx.open();
        }
        if locked {
            v.lock();
        }
        v.recover_with_mnemonic(&id, PHRASE, b"", OTHER).unwrap();
        let case = format!("{limit} {plain:?} locked={locked}");
        assert_eq!(v.quick_unlock_policy().spend_limit_duffs, kept, "{case}");
        allow_window(&v);
        assert_eq!(v.signing_window_remaining(), Some(kept), "{case}");
    }
}

/// An older sealed policy put back on its own (the file's other parts left
/// as they are) is refused: it no longer counts as the user's limit, and
/// quick unlock and the signing window both fall to 0.
#[test]
fn an_older_sealed_policy_put_back_is_refused() {
    let limit = *QUICK_UNLOCK_SPEND_LIMITS
        .iter()
        .max()
        .expect("spending limit options");
    let fx = Fixture::new();
    let (v, key) = enrolled(&fx);
    v.unlock(PASS, UnlockScope::Full).unwrap();
    v.set_quick_unlock_spend_limit(&change_credential_grant(&v), limit)
        .unwrap();
    let generous = fx.read_json()["quick_unlock"].clone();
    v.set_quick_unlock_spend_limit(&change_credential_grant(&v), 0)
        .unwrap();
    drop(v);

    let mut json = fx.read_json();
    json["quick_unlock"] = generous;
    fx.write_json(&json);

    let v = fx.open();
    assert_eq!(
        v.authorize(
            spend(limit),
            Some(&wallet(1)),
            Credential::QuickUnlock(&key)
        ),
        Err(VaultError::PassphraseStale)
    );
    v.unlock(PASS, UnlockScope::Full).unwrap();
    allow_window(&v);
    assert_eq!(v.signing_window_remaining(), Some(0));
    assert_eq!(v.quick_unlock_policy().spend_limit_duffs, 0);
    v.lock();
    assert_eq!(
        v.authorize(spend(1), Some(&wallet(1)), Credential::QuickUnlock(&key)),
        Err(VaultError::QuickUnlockLimitExceeded { limit_duffs: 0 })
    );
}

/// Deleting the policy from a vault that had one does not bring back the
/// default: the limit is 0 until the user sets it again.
#[test]
fn a_deleted_policy_counts_as_limit_zero() {
    let fx = Fixture::new();
    let (v, key) = enrolled(&fx);
    drop(v);
    let mut json = fx.read_json();
    json.as_object_mut()
        .expect("vault file object")
        .remove("quick_unlock");
    fx.write_json(&json);

    let v = fx.open();
    v.unlock(PASS, UnlockScope::Full).unwrap();
    allow_window(&v);
    assert_eq!(v.signing_window_remaining(), Some(0));
    v.lock();
    assert_eq!(
        v.authorize(spend(1), Some(&wallet(1)), Credential::QuickUnlock(&key)),
        Err(VaultError::QuickUnlockLimitExceeded { limit_duffs: 0 })
    );

    v.unlock(PASS, UnlockScope::Full).unwrap();
    v.set_quick_unlock_spend_limit(
        &change_credential_grant(&v),
        DEFAULT_QUICK_UNLOCK_SPEND_LIMIT,
    )
    .unwrap();
    v.lock();
    v.authorize(spend(1), Some(&wallet(1)), Credential::QuickUnlock(&key))
        .expect("the limit the user set again");
}

/// #173 item 10, with quick unlock enrolled: a sealed limit that no longer
/// authenticates refuses quick-unlock payments, the passphrase still checks
/// (it no longer refreshes a policy it can't open), and Settings can set a
/// new limit, which holds after a reopen.
#[test]
fn a_damaged_limit_on_an_enrolled_vault_can_be_set_again() {
    let fx = Fixture::new();
    let (v, key) = enrolled(&fx);
    let w = wallet(1);
    v.unlock(PASS, UnlockScope::Full).unwrap();
    v.set_quick_unlock_spend_limit(
        &change_credential_grant(&v),
        DEFAULT_QUICK_UNLOCK_SPEND_LIMIT,
    )
    .unwrap();
    drop(v);
    let mut json = fx.read_json();
    let ct = json["quick_unlock"]["sealed"]["ct"]
        .as_str()
        .unwrap()
        .to_owned();
    let flipped = format!(
        "{}{}",
        if ct.starts_with('0') { '1' } else { '0' },
        &ct[1..]
    );
    json["quick_unlock"]["sealed"]["ct"] = serde_json::json!(flipped);
    fx.write_json(&json);

    let v = fx.open();
    // The damaged limit counts as none: a quick-unlock payment is refused.
    assert!(
        v.authorize(spend(1), Some(&w), Credential::QuickUnlock(&key))
            .is_err()
    );
    // The passphrase still checks; while unlocked the policy says the limit
    // can't be read, and reports 0, the limit in force, not the plain copy.
    v.unlock(PASS, UnlockScope::Full).unwrap();
    let policy = v.quick_unlock_policy();
    assert!(policy.limit_unreadable);
    assert_eq!(policy.spend_limit_duffs, 0);
    // A passphrase unlock alone repairs nothing: after a reopen without
    // setting the limit, quick unlock is still refused (Q17 T1).
    drop(v);
    let v = fx.open();
    assert!(
        v.authorize(spend(1), Some(&w), Credential::QuickUnlock(&key))
            .is_err()
    );
    // Settings' grant is issued, and the limit is set again.
    v.unlock(PASS, UnlockScope::Full).unwrap();
    let limit = QUICK_UNLOCK_SPEND_LIMITS
        .iter()
        .copied()
        .find(|&l| l > 0 && l != DEFAULT_QUICK_UNLOCK_SPEND_LIMIT)
        .unwrap();
    v.set_quick_unlock_spend_limit(&change_credential_grant(&v), limit)
        .unwrap();
    assert_eq!(v.quick_unlock_policy().spend_limit_duffs, limit);
    assert!(!v.quick_unlock_policy().limit_unreadable);
    drop(v);

    // After a reopen the new limit is the one enforced.
    let v = fx.open();
    assert_eq!(v.quick_unlock_policy().spend_limit_duffs, limit);
    assert!(
        v.authorize(spend(limit), Some(&w), Credential::QuickUnlock(&key))
            .is_ok()
    );
    assert!(
        v.authorize(spend(limit + 1), Some(&w), Credential::QuickUnlock(&key))
            .is_err()
    );
}

/// A phone's biometric unlock of a passphrase vault (docs/design/MOBILE-UNLOCK.md):
/// slot B's key unlocks, under slot B's rules, and never stands in for the passphrase.
#[test]
fn slot_b_unlocks_while_the_passphrase_is_fresh() {
    let fx = Fixture::new();
    let (v, key) = enrolled(&fx);
    assert_eq!(v.lock_state(), LockState::Locked);
    assert_eq!(
        v.unlock_quick(&[7; 32], UnlockScope::Full),
        Err(VaultError::QuickUnlockUnavailable)
    );
    assert!(matches!(
        v.unlock_quick(&[7; 5], UnlockScope::Full),
        Err(VaultError::InvalidArgument(_))
    ));
    assert_eq!(v.lock_state(), LockState::Locked);
    assert_eq!(v.status().failed_attempts, 0);

    v.unlock_quick(&key, UnlockScope::MixingOnly).unwrap();
    assert_eq!(v.lock_state(), LockState::UnlockedMixingOnly);
    v.lock();
    v.unlock_quick(&key, UnlockScope::Full).unwrap();
    assert_eq!(v.lock_state(), LockState::Unlocked);

    // Unlocked by slot B, the passphrase is still asked where it always is.
    assert_eq!(
        v.authorize(
            GrantPurpose::RevealSecret,
            Some(&wallet(1)),
            Credential::None
        )
        .unwrap_err(),
        VaultError::CredentialRequired
    );
    v.lock();

    fx.clock.advance(PASSPHRASE_MAX_AGE_SECS + 1);
    assert_eq!(
        v.unlock_quick(&key, UnlockScope::Full),
        Err(VaultError::PassphraseStale)
    );
    assert_eq!(v.lock_state(), LockState::Locked);
    v.unlock(PASS, UnlockScope::Full).unwrap();
    v.lock();
    v.unlock_quick(&key, UnlockScope::Full).unwrap();
    v.lock();

    assert!(!v.remove_quick_unlock().unwrap().quick_unlock_enrolled);
    assert_eq!(
        v.unlock_quick(&key, UnlockScope::Full),
        Err(VaultError::QuickUnlockUnavailable)
    );
}

#[test]
fn slot_b_waits_out_the_passphrase_throttle() {
    let fx = Fixture::new();
    let (v, key) = enrolled(&fx);
    for _ in 0..3 {
        assert!(v.unlock(b"wrong", UnlockScope::Full).is_err());
    }
    assert!(matches!(
        v.unlock_quick(&key, UnlockScope::Full),
        Err(VaultError::Throttled { .. })
    ));
    assert_eq!(v.lock_state(), LockState::Locked);
}

/// The app's quit.
fn quit(v: &Vault) -> LockState {
    v.end_unlocks();
    v.lock().state
}

/// After the quit's lock no unlock opens this vault again; the file is as it was, so
/// the next open unlocks.
#[test]
fn a_quits_lock_keeps_every_unlock_out() {
    let fx = Fixture::new();
    let (v, key) = enrolled(&fx);
    v.unlock(PASS, UnlockScope::Full).unwrap();
    assert_eq!(quit(&v), LockState::Locked);
    for scope in [UnlockScope::Full, UnlockScope::MixingOnly] {
        let typed = v.unlock(PASS, scope).unwrap();
        assert_eq!(typed.state, LockState::Locked);
        let quick = v.unlock_quick(&key, scope).unwrap();
        assert_eq!(quick.state, LockState::Locked);
    }
    assert!(!v.signing_window_open());
    drop(v);
    let v = fx.open();
    let status = v.unlock(PASS, UnlockScope::Full).unwrap();
    assert_eq!(status.state, LockState::Unlocked);
}

#[test]
fn a_quits_lock_keeps_the_device_unlock_out() {
    let fixture = Fixture::new();
    let device = Arc::new(Device::default());
    let vault = device_vault(&fixture, &device);
    quit(&vault);
    let status = vault.unlock_device().unwrap();
    assert_eq!(status.state, LockState::Locked);
    assert!(!status.device_unlocked);
}

/// A new vault and a recovered one are written whole and stay locked.
#[test]
fn a_quits_lock_leaves_a_new_and_a_recovered_vault_locked() {
    let fx = Fixture::new();
    let v = fx.open();
    quit(&v);
    assert_eq!(v.create(Some(PASS)).unwrap().state, LockState::Locked);
    drop(v);

    let v = fx.open();
    v.unlock(PASS, UnlockScope::Full).unwrap();
    let phrase = mnemonic::derive_secret(PHRASE, b"", false).unwrap();
    let id = mnemonic::wallet_id_for_seed(&phrase.seed, Network::Regtest).unwrap();
    v.store_wallet_secret(&id, &phrase).unwrap();
    quit(&v);
    v.recover_with_mnemonic(&id, PHRASE, b"", OTHER).unwrap();
    assert_eq!(v.status().state, LockState::Locked);
    drop(v);
    let status = fx.open().unlock(OTHER, UnlockScope::Full).unwrap();
    assert_eq!(status.state, LockState::Unlocked);
    assert_eq!(status.wallets_with_secrets, vec![id]);
}
