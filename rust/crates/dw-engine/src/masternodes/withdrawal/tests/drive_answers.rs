//! The recorded answers of version 15 against the pinned Drive itself.
//! Built only with Drive's own storage: `cargo test -p dw-engine --lib
//! --features fee-meter drive_pays` (`ci/github/fee-bounds.sh`).
//!
//! The pinned Drive has no version 16 rule yet, so its answers there are
//! only recorded.

use dpp::block::block_info::BlockInfo;
use dpp::consensus::ConsensusError;
use dpp::identity::v0::IdentityV0;
use dpp::platform_value::btreemap_extensions::BTreeValueMapHelper;
use drive::state_transition_action::identity::identity_credit_withdrawal::v0::IdentityCreditWithdrawalTransitionActionV0;
use drive::util::test_helpers::setup::setup_drive_with_initial_state_structure;

use super::*;

#[test]
fn drive_pays_an_owner_key_withdrawal_as_recorded() {
    let at_15 = PlatformVersion::get(15).unwrap();
    let drive = setup_drive_with_initial_state_structure(Some(at_15));
    for (n, case) in recorded().into_iter().enumerate() {
        let mut id = [7; 32];
        id[..8].copy_from_slice(&(n as u64).to_be_bytes());
        let mut keys = transfer_keys(case.keys);
        // Drive takes a full public key once: each case has its own.
        for key in &mut keys {
            if let IdentityPublicKey::V0(k) = key
                && k.key_type == KeyType::ECDSA_SECP256K1
            {
                let mut data = k.data.to_vec();
                data[10..18].copy_from_slice(&(n as u64).to_be_bytes());
                k.data = data.into();
            }
        }
        let identity = Identity::V0(IdentityV0 {
            id: id.into(),
            public_keys: keys.into_iter().map(|k| (k.id(), k)).collect(),
            balance: 1,
            revision: 0,
        });
        let block = BlockInfo::default();
        (drive.add_new_identity(identity, true, &block, true, None, at_15)).unwrap();
        let withdrawal = IdentityCreditWithdrawalTransitionV1 {
            identity_id: id.into(),
            nonce: 1,
            output_script: None,
            ..Default::default()
        };
        let action =
            IdentityCreditWithdrawalTransitionActionV0::try_from_identity_credit_withdrawal_v1(
                &drive,
                None,
                &withdrawal,
                &block,
                at_15,
            )
            .unwrap();
        let answer = match action.errors.first() {
            None => {
                let document = action.data.unwrap().prepared_withdrawal_document;
                let script = (document.properties().get_bytes("outputScript")).unwrap();
                let (kind, hash) = match script.len() {
                    23 => ("p2sh", &script[2..22]),
                    _ => ("p2pkh", &script[3..23]),
                };
                let key = u32::from_be_bytes(hash[1..5].try_into().unwrap());
                format!("{kind}:{key}")
            }
            Some(ConsensusError::StateError(e)) => match e {
                StateError::MissingTransferKeyError(_) => "missing".into(),
                StateError::IdentityPublicKeyIsDisabledError(_) => "disabled".into(),
                StateError::NoTransferKeyForCoreWithdrawalAvailableError(_) => "unavailable".into(),
                e => panic!("{}: {e}", case.keys),
            },
            Some(e) => panic!("{}: {e}", case.keys),
        };
        assert_eq!(answer, case.at_15, "{}", case.keys);
    }
}
