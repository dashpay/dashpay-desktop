//! What a `dashpay://sign` document action does to the signer's usernames
//! (the DPNS contract) and DashPay profile and contacts (the DashPay
//! contract), in plain words. The transition names a document by id alone,
//! so the words come from the document Platform holds now. Not part of the
//! facade.

use std::collections::BTreeMap;

use dpp::document::{Document, DocumentV0Getters};
use dpp::platform_value::Value;
use dpp::prelude::Identifier;
use dpp::state_transition::batch_transition::batched_transition::document_base_transition::v0::v0_methods::DocumentBaseTransitionV0Methods;
use dpp::state_transition::batch_transition::batched_transition::document_create_transition::v0::v0_methods::DocumentCreateTransitionV0Methods;
use dpp::state_transition::batch_transition::batched_transition::document_purchase_transition::v0::v0_methods::DocumentPurchaseTransitionV0Methods;
use dpp::state_transition::batch_transition::batched_transition::document_replace_transition::v0::v0_methods::DocumentReplaceTransitionV0Methods;
use dpp::state_transition::batch_transition::batched_transition::document_transfer_transition::v0::v0_methods::DocumentTransferTransitionV0Methods;
use dpp::state_transition::batch_transition::batched_transition::document_transition::{
    DocumentTransition, DocumentTransitionV0Methods,
};
use dpp::state_transition::batch_transition::batched_transition::document_update_price_transition::v0::v0_methods::DocumentUpdatePriceTransitionV0Methods;
use dpp::system_data_contracts::{dashpay_contract, dpns_contract};
use platform_wallet::{ProfilePaymentAddressKind as Kind, profile_payment_address_to_string};

use super::app_sign_describe::{b58, format_credits_dash};
use super::tips::PAYMENT_FIELDS;

/// The most documents of these contracts one request's description reads.
/// Platform takes far fewer actions in a batch.
pub(crate) const MAX_READS: usize = 8;

const DOMAIN: &str = "domain";
const PREORDER: &str = "preorder";
/// A name its owner gives up: creating one deletes their `domain` of it.
const TOMBSTONE: &str = "tombstone";
const PROFILE: &str = "profile";
const CONTACT_REQUEST: &str = "contactRequest";

type Properties = BTreeMap<String, Value>;

/// One action in words.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct SystemAction {
    pub(crate) heading: String,
    pub(crate) warning: Option<String>,
    /// It gives away, sells, buys or redirects something of value.
    pub(crate) moves_value: bool,
    /// The words cover what it does.
    pub(crate) described: bool,
    /// The Dash amount in `heading`, if any.
    pub(crate) amount: Option<String>,
}

impl SystemAction {
    pub(super) fn plain(heading: impl Into<String>) -> Self {
        Self {
            heading: heading.into(),
            warning: None,
            moves_value: false,
            described: true,
            amount: None,
        }
    }

    pub(super) fn warned(heading: impl Into<String>, warning: impl Into<String>) -> Self {
        Self {
            warning: Some(warning.into()),
            ..Self::plain(heading)
        }
    }

    pub(super) fn moves(heading: impl Into<String>) -> Self {
        Self {
            moves_value: true,
            ..Self::plain(heading)
        }
    }

    pub(super) fn moving(heading: impl Into<String>, warning: impl Into<String>) -> Self {
        Self {
            moves_value: true,
            ..Self::warned(heading, warning)
        }
    }

    pub(super) fn described(self, described: bool) -> Self {
        Self { described, ..self }
    }

    pub(super) fn priced(self, credits: u64) -> Self {
        Self {
            amount: Some(format_credits_dash(credits)),
            ..self
        }
    }

    fn unknown(what: &str) -> Self {
        Self::moving(
            format!("Changes {what} in a way this wallet can't describe"),
            "Approve it only if you know exactly what it does.",
        )
        .described(false)
    }
}

/// Whether describing `doc` needs the document Platform holds now: which
/// username it is about, or what a profile publishes before the change.
pub(crate) fn reads_document(doc: &DocumentTransition) -> bool {
    let contract = doc.base().data_contract_id();
    match doc.base().document_type_name().as_str() {
        DOMAIN => {
            contract == dpns_contract::ID
                && matches!(
                    doc,
                    DocumentTransition::UpdatePrice(_)
                        | DocumentTransition::Transfer(_)
                        | DocumentTransition::Delete(_)
                        | DocumentTransition::Purchase(_)
                )
        }
        PROFILE => {
            contract == dashpay_contract::ID && matches!(doc, DocumentTransition::Replace(_))
        }
        _ => false,
    }
}

/// What `doc`, signed by `owner`, does; `held` is the document it names as
/// Platform holds it now. `None` when it is on another contract.
pub(crate) fn describe(
    doc: &DocumentTransition,
    owner: Identifier,
    held: Option<&Document>,
    network: dashcore::Network,
) -> Option<SystemAction> {
    let contract = doc.base().data_contract_id();
    let name = doc.base().document_type_name().as_str();
    if contract == dpns_contract::ID {
        Some(
            username_action(doc, name, owner, held)
                .unwrap_or_else(|| SystemAction::unknown("your usernames")),
        )
    } else if contract == dashpay_contract::ID {
        Some(
            dashpay_action(doc, name, owner, held, network)
                .unwrap_or_else(|| SystemAction::unknown("your DashPay profile or contacts")),
        )
    } else {
        None
    }
}

fn plain_label(label: &str) -> bool {
    !label.is_empty()
        && label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// The username a `domain` document's properties name; `None` for a name
/// that is not a DashPay username.
fn username(properties: &Properties) -> Option<&str> {
    let text = |key: &str| properties.get(key).and_then(Value::as_str);
    let label = text("label").filter(|l| plain_label(l))?;
    let parent = text("normalizedParentDomainName").or_else(|| text("parentDomainName"))?;
    parent.eq_ignore_ascii_case("dash").then_some(label)
}

fn username_action(
    doc: &DocumentTransition,
    doc_type: &str,
    owner: Identifier,
    held: Option<&Document>,
) -> Option<SystemAction> {
    if let (PREORDER, DocumentTransition::Create(_)) = (doc_type, doc) {
        return Some(SystemAction::plain("Starts registering a username"));
    }
    if let (TOMBSTONE, DocumentTransition::Create(create)) = (doc_type, doc) {
        // The label as DPNS compares names: lower case, "o" as 0, "i" and "l" as 1.
        let text = |key: &str| create.data().get(key).and_then(Value::as_str);
        let name = text("normalizedLabel").filter(|l| plain_label(l))?;
        if text("normalizedParentDomainName") != Some("dash") {
            return None;
        }
        return Some(SystemAction::moving(
            format!("Gives up your username {name} for good"),
            "You can't get it back, and nobody can register it again.",
        ));
    }
    if doc_type != DOMAIN {
        return None;
    }
    if let DocumentTransition::Create(create) = doc {
        let name = username(create.data())?;
        let pays = create
            .data()
            .get("records")?
            .get_identifier("identity")
            .ok()?;
        if pays != owner {
            return None;
        }
        return Some(SystemAction::plain(format!(
            "Registers the username {name}"
        )));
    }
    let held = held?;
    let name = username(held.properties())?;
    let mine = held.owner_id() == owner;
    match doc {
        DocumentTransition::UpdatePrice(up) if mine => Some(
            SystemAction::moving(
                format!(
                    "Lists your username {name} for sale for {}",
                    format_credits_dash(up.price())
                ),
                format!(
                    "Anyone can buy it at this price. Payments to {name} then go to the buyer."
                ),
            )
            .priced(up.price()),
        ),
        // Platform takes the price off a transferred document, so one to its
        // owner is how a listing ends.
        DocumentTransition::Transfer(tr) if mine && tr.recipient_owner_id() == owner => Some(
            SystemAction::plain(format!("Takes your username {name} off sale")),
        ),
        DocumentTransition::Transfer(tr) if mine => Some(SystemAction::moving(
            format!(
                "Gives your username {name} to {}",
                b58(&tr.recipient_owner_id())
            ),
            format!("Payments to {name} then go to them."),
        )),
        DocumentTransition::Delete(_) if mine => Some(SystemAction::moving(
            format!("Deletes your username {name}"),
            "Anyone can then register it and receive payments made to it.",
        )),
        DocumentTransition::Purchase(p) if !mine => Some(
            SystemAction::moves(format!(
                "Buys the username {name} for {}",
                format_credits_dash(p.price())
            ))
            .priced(p.price()),
        ),
        _ => None,
    }
}

fn dashpay_action(
    doc: &DocumentTransition,
    doc_type: &str,
    owner: Identifier,
    held: Option<&Document>,
    network: dashcore::Network,
) -> Option<SystemAction> {
    match (doc_type, doc) {
        (PROFILE, DocumentTransition::Create(create)) => {
            profile_change(&Properties::new(), create.data(), network)
        }
        (PROFILE, DocumentTransition::Replace(replace)) => {
            let held = held.filter(|d| d.owner_id() == owner)?;
            profile_change(held.properties(), replace.data(), network)
        }
        (PROFILE, DocumentTransition::Delete(_)) => Some(SystemAction::moving(
            "Deletes your DashPay profile",
            "Your name, picture and the addresses people pay you at are removed.",
        )),
        (CONTACT_REQUEST, DocumentTransition::Create(create)) => {
            let to = create.data().get("toUserId")?.to_identifier().ok()?;
            Some(SystemAction::moving(
                format!("Sends a contact request to {}", b58(&to)),
                "The app chose the addresses this contact pays you at.",
            ))
        }
        _ => None,
    }
}

/// The words for a profile that goes from `old` to `new`; `None` when a
/// field that changes has none.
fn profile_change(
    old: &Properties,
    new: &Properties,
    network: dashcore::Network,
) -> Option<SystemAction> {
    let bytes = |v: Option<&Value>| match v {
        None | Some(Value::Null) => Some(None),
        Some(v) => v.as_bytes_slice().ok().map(|b| Some(b.to_vec())),
    };
    let mut addresses = Vec::new();
    for (kind, key) in payment_properties() {
        let (before, after) = (bytes(old.get(key))?, bytes(new.get(key))?);
        if before == after {
            continue;
        }
        let what = address_name(kind);
        addresses.push(match after {
            None => format!("Removes the {what} people pay you at"),
            Some(after) => format!(
                "Changes the {what} people pay you at to {}",
                profile_payment_address_to_string(kind, &after, network)?
            ),
        });
    }
    let known = |key: &str| {
        matches!(
            key,
            "displayName" | "publicMessage" | "avatarUrl" | "avatarHash" | "avatarFingerprint"
        ) || payment_properties().any(|(_, name)| name == key)
    };
    let edits = |key: &&String| old.get(*key) != new.get(*key);
    if (old.keys().chain(new.keys()))
        .filter(edits)
        .any(|key| !known(key))
    {
        return None;
    }
    if addresses.is_empty() {
        return Some(SystemAction::plain("Edits your DashPay profile"));
    }
    if (old.keys().chain(new.keys()))
        .filter(edits)
        .any(|key| !payment_properties().any(|(_, name)| name == key))
    {
        addresses.push("Edits your DashPay profile".into());
    }
    Some(SystemAction::moving(
        addresses.join(". "),
        "Payments to your username go to the addresses in your profile. Approve only if these are yours.",
    ))
}

/// Each profile property that holds a payment address, with its kind.
fn payment_properties() -> impl Iterator<Item = (Kind, &'static str)> {
    (PAYMENT_FIELDS.into_iter())
        .flat_map(|kind| kind.property_names().iter().map(move |name| (kind, *name)))
}

pub(crate) fn address_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Core => "address",
        Kind::Platform => "Platform address",
        Kind::Shielded => "Shielded address",
    }
}

/// The address a profile property holds, as people read it; `None` for any
/// other property and for bytes that are no address.
pub(crate) fn profile_address(
    contract: &Identifier,
    doc_type: &str,
    property: &str,
    value: &Value,
    network: dashcore::Network,
) -> Option<String> {
    if *contract != dashpay_contract::ID || doc_type != PROFILE {
        return None;
    }
    let (kind, _) = payment_properties().find(|(_, name)| *name == property)?;
    profile_payment_address_to_string(kind, value.as_bytes_slice().ok()?, network)
}
