//! Drive's side of a masternode withdrawal, mirrored (MG-13 F3, P2, P7):
//! which identity key signs, where an owner-key withdrawal pays, and which
//! documents a record's execution could have written.

use dpp::document::{Document, DocumentV0Getters};
use dpp::identity::accessors::IdentityGettersV0;
use dpp::identity::core_script::CoreScript;
use dpp::identity::identity_public_key::accessors::v0::IdentityPublicKeyGettersV0;
use dpp::identity::{Identity, IdentityPublicKey, KeyType, Purpose};
use dpp::platform_value::btreemap_extensions::BTreeValueMapHelper;
use dpp::prelude::Identifier;
use dpp::system_data_contracts::withdrawals_contract::v1::document_types::withdrawal;
use dw_appdb::WithdrawalRow;
use integer_encoding::VarInt;

use super::net::Proved;
use super::{WithdrawalCheckingReason, WithdrawalError};
use crate::platform::withdrawal::amount_of;

/// The newest protocol version whose destination rule [`window`] knows. A
/// pin with a newer one fails a test until its rule is read and added.
pub(crate) const NEWEST_PROTOCOL: u32 = 16;

/// The first protocol version with [`Rule::Numeric`]
/// (`fetch_withdrawal_destination_key: 1` in Platform's `DRIVE_VERSION_V11`,
/// dashpay/platform#7294). The pinned Platform knows version 16 without it.
const NUMERIC_FROM: u32 = 16;

/// The most TRANSFER keys [`Rule::Numeric`] reads, disabled ones included
/// (`max_transfer_keys_read_for_withdrawal` in Platform's `SYSTEM_LIMITS_V6`).
const MAX_TRANSFER_KEYS: usize = 256;

/// How Drive picks the TRANSFER key an owner-key withdrawal pays
/// (`rs-drive/src/drive/identity/key/fetch/fetch_withdrawal_destination_key`
/// at dashpay/platform 079d040e1c).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rule {
    /// `v0`, protocol versions 1 to 15 (at the pin, `rs-drive/src/
    /// state_transition_action/identity/identity_credit_withdrawal/v0/transformer.rs`):
    /// the first key in descending order of the ids' varint **bytes**, which
    /// is not their numeric order from 256 on; if it is disabled, the
    /// numerically highest enabled one among the next 5.
    Varint,
    /// `v1`, from protocol version 16: the numerically highest enabled key,
    /// refused when there are more than [`MAX_TRANSFER_KEYS`].
    Numeric,
}

/// Where Drive pays an owner-key withdrawal, which carries no output script
/// (F3), or why it refuses one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Window {
    /// The script, and the id of the TRANSFER key it comes from.
    Pays { script: CoreScript, key: u32 },
    /// No TRANSFER key: `MissingTransferKeyError`.
    NoTransferKey,
    /// Every key the rule looks at is disabled:
    /// `IdentityPublicKeyIsDisabledError`.
    Disabled,
    /// More keys than [`Rule::Numeric`] reads:
    /// `NoTransferKeyForCoreWithdrawalAvailableError`.
    TooManyKeys,
    /// The chosen key is neither ECDSA_HASH160 nor BIP13_SCRIPT_HASH:
    /// `NoTransferKeyForCoreWithdrawalAvailableError`.
    OtherType,
    /// Drive pays one script now and would pay another, or refuse, from
    /// protocol version 16, which may start before the withdrawal executes.
    RulesDiffer,
    /// A protocol version this build has no rule for.
    UnknownProtocol,
}

impl Window {
    /// The window's script, or why there is none to withdraw to.
    pub(crate) fn script(&self) -> Result<&CoreScript, WithdrawalError> {
        Err(WithdrawalError::NoPayoutKey(match self {
            Self::Pays { script, .. } => return Ok(script),
            Self::NoTransferKey => "no transfer key",
            Self::Disabled => "every transfer key disabled",
            Self::TooManyKeys => "more transfer keys than Platform reads",
            Self::OtherType => "a transfer key of a type Core can't be paid to",
            Self::RulesDiffer => "Platform's next protocol version pays another transfer key",
            Self::UnknownProtocol => {
                return Err(WithdrawalError::DestinationChecking {
                    reason: WithdrawalCheckingReason::UnknownProtocol,
                });
            }
        }))
    }
}

/// The identity's TRANSFER keys by id, disabled ones included: Drive
/// disables keys, never deletes them (F3).
fn transfer_keys(identity: &Identity) -> impl DoubleEndedIterator<Item = &IdentityPublicKey> {
    (identity.public_keys().values()).filter(|k| k.purpose() == Purpose::TRANSFER)
}

/// What Drive does with an owner-key withdrawal of `identity` under `rule`.
/// The key's type is checked once it is chosen: a newer key of another type
/// is refused, not skipped.
pub(crate) fn under(rule: Rule, identity: &Identity) -> Window {
    let mut keys: Vec<_> = transfer_keys(identity).collect();
    let highest_enabled = |keys: &[&'_ IdentityPublicKey]| {
        (keys.iter().filter(|k| !k.is_disabled()))
            .max_by_key(|k| k.id())
            .map(|k| k.id())
    };
    let id = match rule {
        Rule::Varint => {
            keys.sort_by_cached_key(|k| std::cmp::Reverse(k.id().encode_var_vec()));
            match keys.split_first() {
                Some((first, _)) if !first.is_disabled() => Some(first.id()),
                Some((_, next)) => highest_enabled(&next[..next.len().min(5)]),
                None => None,
            }
        }
        Rule::Numeric if keys.len() > MAX_TRANSFER_KEYS => return Window::TooManyKeys,
        Rule::Numeric => highest_enabled(&keys),
    };
    let Some(key) = id.and_then(|id| identity.public_keys().get(&id)) else {
        return match keys.is_empty() {
            true => Window::NoTransferKey,
            false => Window::Disabled,
        };
    };
    match script_of(key) {
        Some(script) => Window::Pays {
            script,
            key: key.id(),
        },
        None => Window::OtherType,
    }
}

/// Where an owner-key withdrawal signed now pays, `protocol` being what
/// [`Proved::protocol`] says. Drive picks the key when the withdrawal
/// executes, and protocol versions only rise: up to version 15 the script is
/// the one both rules pay, from 16 the new rule's alone.
pub(crate) fn window(identity: &Identity, protocol: u32) -> Window {
    match protocol {
        1..NUMERIC_FROM => {
            let now = under(Rule::Varint, identity);
            match (&now, under(Rule::Numeric, identity)) {
                (Window::Pays { script, .. }, Window::Pays { script: then, .. })
                    if *script == then =>
                {
                    now
                }
                (Window::Pays { .. }, _) => Window::RulesDiffer,
                _ => now,
            }
        }
        NUMERIC_FROM..=NEWEST_PROTOCOL => under(Rule::Numeric, identity),
        _ => Window::UnknownProtocol,
    }
}

/// [`window`] of a proved identity read; `None` when Platform has no
/// identity.
pub(crate) fn window_of(read: &Proved<Option<Identity>>) -> Option<Window> {
    (read.value.as_ref()).map(|identity| window(identity, read.protocol))
}

/// The script Drive pays for TRANSFER key `key` (the transformer):
/// P2PKH for ECDSA_HASH160, P2SH for BIP13_SCRIPT_HASH, none for any other
/// type (or data that is no hash160, where `public_key_hash()` fails).
pub(crate) fn script_of(key: &IdentityPublicKey) -> Option<CoreScript> {
    let hash = <[u8; 20]>::try_from(key.data().as_slice()).ok()?;
    match key.key_type() {
        KeyType::ECDSA_HASH160 => Some(CoreScript::new_p2pkh(hash)),
        KeyType::BIP13_SCRIPT_HASH => Some(CoreScript::new_p2sh(hash)),
        _ => None,
    }
}

/// The hash160s of the identity's ECDSA_HASH160 keys of `purpose`, enabled
/// or not: what the wallet's keys are looked up by (P2).
pub(crate) fn key_hashes(identity: &Identity, purpose: Purpose) -> Vec<[u8; 20]> {
    (identity.public_keys().values())
        .filter(|k| k.purpose() == purpose && k.key_type() == KeyType::ECDSA_HASH160)
        .filter_map(|k| <[u8; 20]>::try_from(k.data().as_slice()).ok())
        .collect()
}

/// The identity key a held key signs with (P2's local selector): purpose
/// `purpose` (OWNER or TRANSFER), ECDSA_HASH160, data equal to the key's
/// hash160, and **not disabled**. A match that is disabled, or none, is
/// `withdrawal_key_missing`.
pub(crate) fn identity_key<'a>(
    identity: &'a Identity,
    purpose: Purpose,
    hash: &[u8; 20],
) -> Result<&'a IdentityPublicKey, WithdrawalError> {
    (identity.public_keys().values())
        .filter(|k| {
            k.purpose() == purpose
                && k.key_type() == KeyType::ECDSA_HASH160
                && k.data().as_slice() == hash.as_slice()
        })
        .find(|k| !k.is_disabled())
        .ok_or(WithdrawalError::KeyMissing)
}

/// The scripts a record's execution could have paid (P7 candidates): the
/// payout key's signed script; for an owner-key record, every TRANSFER key
/// of `identity` (proved at or above the floor), disabled ones included,
/// each mapped as Drive maps it, and the destination the quote saw. Keys
/// and documents are never deleted (F3), so these cover every script Drive
/// could have paid by then.
pub(crate) fn candidates(row: &WithdrawalRow, identity: Option<&Identity>) -> Vec<CoreScript> {
    let mut scripts = Vec::new();
    let mut add = |s: CoreScript| {
        if !scripts.contains(&s) {
            scripts.push(s);
        }
    };
    if let Some(script) = &row.signed.script {
        add(CoreScript::from_bytes(script.clone()));
        return scripts;
    }
    if let Some(identity) = identity {
        for key in transfer_keys(identity).rev() {
            if let Some(s) = script_of(key) {
                add(s);
            }
        }
    }
    if let Some(expected) = &row.signed.expected_script {
        add(CoreScript::from_bytes(expected.clone()));
    }
    scripts
}

/// Whether owner-key candidates need an identity read.
pub(crate) fn needs_identity(row: &WithdrawalRow) -> bool {
    row.signed.script.is_none()
}

/// P7's match: the document at the record's id for `script` holds exactly
/// the record's effect, amount, `coreFeePerByte` and pooling, paid to
/// `script` by the record's identity. A present document with other
/// effect fields is a proved non-match (P8 (iv)).
pub(crate) fn matches(
    doc: &Document,
    row: &WithdrawalRow,
    owner: &Identifier,
    script: &CoreScript,
) -> bool {
    let p = doc.properties();
    let fee = p
        .get_integer::<u32>(withdrawal::properties::CORE_FEE_PER_BYTE)
        .ok();
    let pooling = p.get_integer::<u8>(withdrawal::properties::POOLING).ok();
    let paid = p.get_bytes(withdrawal::properties::OUTPUT_SCRIPT).ok();
    doc.owner_id() == *owner
        && amount_of(doc) == Some(row.signed.amount)
        && fee == Some(row.signed.core_fee_per_byte)
        && pooling == Some(row.signed.pooling)
        && paid.as_deref() == Some(script.as_bytes())
}

/// The document's `status` (Drive's integer), if it has one.
pub(crate) fn document_status(doc: &Document) -> Option<u8> {
    doc.properties()
        .get_integer::<u8>(withdrawal::properties::STATUS)
        .ok()
}
