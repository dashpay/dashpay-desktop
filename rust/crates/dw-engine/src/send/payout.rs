//! Platform's payouts to the Dash wallet (asset unlocks) that step 2 of a
//! two-step payment may spend before a block mines them.
//!
//! An asset unlock has no inputs, so nothing can double-spend it, and Core
//! relays and mines it only with the threshold signature of a Platform
//! quorum (Dash Core `VerifyAssetUnlockSig`, evo/assetlocktx.cpp). A peer may
//! relay anything, though: SPV checks no signature of a transaction it is
//! handed. So the wallet checks the quorum's signature itself, against a key
//! SPV verified, before an unconfirmed unlock's coin counts as funds step 2
//! can spend.
//!
//! What the wallet does not check, and Core does before it mines one: that
//! the quorum is still active, the withdrawal index is new and the credit
//! pool's limit holds. None of them lets a forged transaction through. If
//! Core never mines a signed version 1 unlock within its window, Platform
//! signs the withdrawal again under another txid: a payment that spent the
//! first one's coin then never confirms and pays no one, and the funds reach
//! the same address with the new unlock. [`PayoutSignature::lasts`] keeps
//! step 2 away from a version 1 unlock that is not fresh.

use dashcore::Transaction;
use dashcore::blockdata::transaction::special_transaction::TransactionPayload;
use dashcore::bls_sig_utils::{BLSSignature, BlsPkBytes, BlsScheme};
use dashcore::consensus::serialize;
use dashcore::hashes::{HashEngine, sha256d};
use dashcore::sml::llmq_type::LLMQType;

/// Dash Core `ASSET_UNLOCK_REQUESTID_PREFIX`.
const REQUEST_ID_PREFIX: &str = "plwdtx";

/// Blocks after its request height within which Core still mines an asset
/// unlock (Dash Core `HEIGHT_DIFF_EXPIRING`, evo/assetlocktx.cpp).
pub(crate) const EXPIRY: u32 = 48;

/// Blocks of that window a version 1 unlock must still have ahead of it for
/// step 2 to spend its coin unmined: past the window Platform signs the
/// withdrawal again under another txid, and a payment of the first one's
/// coin could never confirm.
const MARGIN: u32 = 24;

/// What a Platform quorum signed for an asset unlock, and its signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PayoutSignature {
    /// In the payload's (internal) byte order.
    quorum_hash: [u8; 32],
    pub request_height: u32,
    /// The txid outlives a new signature: it does not change with the
    /// signature (payload version 2 and later).
    stable_txid: bool,
    digest: [u8; 32],
    signature: BLSSignature,
}

impl PayoutSignature {
    /// Of `tx` when it is an asset unlock, for a quorum of `quorum_type`
    /// (the network's Platform type). The signed message is the transaction
    /// with the signature zeroed, in full: it commits to every output.
    pub(crate) fn of(tx: &Transaction, quorum_type: LLMQType) -> Option<Self> {
        let Some(TransactionPayload::AssetUnlockPayloadType(payload)) =
            &tx.special_transaction_payload
        else {
            return None;
        };
        if !tx.input.is_empty() {
            return None;
        }
        let mut unsigned = tx.clone();
        if let Some(TransactionPayload::AssetUnlockPayloadType(p)) =
            &mut unsigned.special_transaction_payload
        {
            p.quorum_sig = BLSSignature::from([0; 96]);
        }
        let message = unsigned.instance_hash();
        let request = (REQUEST_ID_PREFIX.to_owned(), payload.base.index);
        let request = sha256d::Hash::hash(&serialize(&request));
        let quorum_hash = payload.request_info.quorum_hash.to_byte_array();
        let mut engine = sha256d::Hash::engine();
        engine.input(&[quorum_type.index()]);
        engine.input(&quorum_hash);
        engine.input(request.as_byte_array());
        engine.input(message.as_byte_array());
        Some(Self {
            quorum_hash,
            request_height: payload.request_info.request_height,
            stable_txid: unsigned.txid() == tx.txid(),
            digest: sha256d::Hash::from_engine(engine).to_byte_array(),
            signature: payload.quorum_sig,
        })
    }

    /// The quorum's hash as SPV's lookup takes it: display byte order.
    pub(crate) fn quorum_display(&self) -> [u8; 32] {
        let mut hash = self.quorum_hash;
        hash.reverse();
        hash
    }

    /// Whether the quorum whose public key is `key` signed it.
    pub(crate) fn by(&self, key: [u8; 48]) -> bool {
        BlsPkBytes::from_bytes(key)
            .as_scheme(BlsScheme::Modern)
            .verify(&self.digest, &self.signature)
            .is_ok()
    }

    /// Whether a block after `tip` mines this very transaction with room to
    /// spare: always for a stable txid, else while half of its window is
    /// still ahead. `None`: the chain's height is not known, and only a
    /// stable txid lasts.
    pub(crate) fn lasts(&self, tip: Option<u32>) -> bool {
        self.stable_txid
            || tip.is_some_and(|tip| {
                tip.saturating_add(MARGIN) < self.request_height.saturating_add(EXPIRY)
            })
    }
}

#[cfg(test)]
impl PayoutSignature {
    /// Tests: the signed digest and the signature, for a stand-in check
    /// (the wallet holds no BLS secret to sign a test payout with).
    pub(crate) fn parts(&self) -> ([u8; 32], [u8; 96]) {
        (self.digest, *self.signature.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dashcore::blockdata::transaction::special_transaction::asset_unlock::qualified_asset_unlock::AssetUnlockPayload;
    use dashcore::consensus::deserialize;

    /// Testnet block 1577996: Platform's withdrawal 2147, signed at height
    /// 1577995 by the `llmq_25_67` quorum 0000005f…c5d7 (`quorum info 6`).
    const UNLOCK: &str = "0300090000014dbfb506000000001976a914404abe2451a4018480e44f8eefe8c183442a3dd188ac0000000091016308000000000000be0000000b141800d7c59f2f096e9bb88f05515523e91d9fb80dce305cfe4b1ba889bc6b5f000000ad0d7da09930935917493526302120472c62f99515886fc2d0512a2aa5149b07c808857838f6e6a0cff9081d6a8dcd021387308c68bd54815710ee8cf6f24e740c6ccf5775e0ad140c397a2728e33ad8ebfc1da74ac993252cff01097416aff5";
    const QUORUM_KEY: &str = "af8c30b4604fbaa740529f8e83de86646e9bf8481c0ed0fda6ca8091df88dc5200e018bcf49e2f208728a8aff8dfe296";
    const QUORUM_HASH: &str = "0000005f6bbc89a81b4bfe5c30ce0db89f1de9235551058fb89b6e092f9fc5d7";
    const REQUESTED: u32 = 1_577_995;

    fn unlock() -> Transaction {
        deserialize(&hex::decode(UNLOCK).unwrap()).unwrap()
    }

    fn key(hex_key: &str) -> [u8; 48] {
        hex::decode(hex_key).unwrap().try_into().unwrap()
    }

    fn payout(tx: &Transaction) -> PayoutSignature {
        PayoutSignature::of(tx, LLMQType::Llmqtype25_67).unwrap()
    }

    #[test]
    fn a_payout_core_mined_carries_its_quorums_signature() {
        let payout = payout(&unlock());
        assert_eq!(hex::encode(payout.quorum_display()), QUORUM_HASH);
        assert_eq!(payout.request_height, REQUESTED);
        assert!(payout.by(key(QUORUM_KEY)));
    }

    #[test]
    fn a_changed_payout_or_another_quorum_does_not_verify() {
        let signed = unlock();
        let mut more = signed.clone();
        more.output[0].value += 1;
        assert!(!payout(&more).by(key(QUORUM_KEY)));
        let mut elsewhere = signed.clone();
        elsewhere.output[0].script_pubkey = dashcore::ScriptBuf::from_bytes(vec![0x6a]);
        assert!(!payout(&elsewhere).by(key(QUORUM_KEY)));
        let mut another = [7u8; 48];
        another[0] = 0x8f;
        assert!(!payout(&signed).by(another));
        // Another quorum type signs another message.
        let other_type = PayoutSignature::of(&signed, LLMQType::Llmqtype100_67).unwrap();
        assert!(!other_type.by(key(QUORUM_KEY)));
        // The signature commits to the withdrawal's index and request too.
        for change in [
            |p: &mut AssetUnlockPayload| p.base.index += 1,
            |p: &mut AssetUnlockPayload| p.base.fee += 1,
            |p: &mut AssetUnlockPayload| p.request_info.request_height += 1,
        ] {
            let mut other = signed.clone();
            if let Some(TransactionPayload::AssetUnlockPayloadType(p)) =
                &mut other.special_transaction_payload
            {
                change(p);
            }
            assert!(!payout(&other).by(key(QUORUM_KEY)));
        }
    }

    #[test]
    fn only_an_asset_unlock_has_a_payout_signature() {
        let mut spends = unlock();
        spends.input.push(dashcore::TxIn::default());
        assert!(PayoutSignature::of(&spends, LLMQType::Llmqtype25_67).is_none());
        let mut plain = unlock();
        plain.special_transaction_payload = None;
        assert!(PayoutSignature::of(&plain, LLMQType::Llmqtype25_67).is_none());
    }

    #[test]
    fn a_version_1_payout_lasts_while_half_its_window_is_ahead() {
        let v1 = payout(&unlock());
        assert!(v1.lasts(Some(REQUESTED)));
        assert!(v1.lasts(Some(REQUESTED + EXPIRY - MARGIN - 1)));
        assert!(!v1.lasts(Some(REQUESTED + EXPIRY - MARGIN)));
        assert!(!v1.lasts(Some(REQUESTED + EXPIRY)));
        // With the chain's height unknown, it cannot be told fresh from old.
        assert!(!v1.lasts(None));
        // A stable txid outlives a new signature.
        let mut tx = unlock();
        if let Some(TransactionPayload::AssetUnlockPayloadType(p)) =
            &mut tx.special_transaction_payload
        {
            p.base.version = AssetUnlockPayload::STABLE_TXID_VERSION;
        }
        assert!(payout(&tx).lasts(Some(REQUESTED + EXPIRY)));
        assert!(payout(&tx).lasts(None));
    }
}
