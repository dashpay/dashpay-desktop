//! `dash:` URIs, address classification and QR matrices (dw-uri; QT-054,
//! QT-084/085, QT-149, IOS-042, IOS-048).
//!
//! A string that is not a payment URI is an answer, not a failure, so
//! `parse_payment_uri` returns it as data (`UriParse::Rejected`) and the
//! renderer picks its copy by the reason.

use std::collections::BTreeSet;

use dashcore::Network;
use dw_units::MAX_MONEY;
use dw_uri::core::{
    SendCoinsRecipient, UriRejection, format_request_uri, handle_uri, parse_bitcoin_uri,
    raw_query_value,
};
use dw_uri::keyio::{self, AddressKind, Destination, DestinationError};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::dto::parse_network;
use crate::error::{AppError, UriCode};

/// Why a string is not a Dash Core address on the network (Core's
/// `DecodeDestination` error cases).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum AddressProblem {
    InvalidBase58Length,
    InvalidBase58Prefix,
    NotBech32mOrBase58,
    InvalidBase58ChecksumOrLength,
    /// A valid Platform (DIP-18) address: not payable on L1 (QT-067).
    PlatformAddress,
    /// A bech32 problem; `detail` is Core's diagnostic text.
    Bech32 { detail: String },
}

impl From<DestinationError> for AddressProblem {
    fn from(e: DestinationError) -> Self {
        match e {
            DestinationError::InvalidBase58Length => Self::InvalidBase58Length,
            DestinationError::InvalidBase58Prefix => Self::InvalidBase58Prefix,
            DestinationError::NotBech32mOrBase58 => Self::NotBech32mOrBase58,
            DestinationError::InvalidBase58ChecksumOrLength => Self::InvalidBase58ChecksumOrLength,
            DestinationError::PlatformAddress => Self::PlatformAddress,
            DestinationError::Bech32(msg) => Self::Bech32 {
                detail: msg.to_string(),
            },
        }
    }
}

/// What a pasted or scanned destination is (IOS-042).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum AddressClass {
    /// A Base58 L1 address; `scriptHash` for P2SH.
    Core { script_hash: bool },
    /// A DIP-18 Platform address.
    Platform,
    /// An Orchard shielded address.
    Shielded,
    Invalid { problem: AddressProblem },
}

/// A `dash:` URI as dash-qt reads it, extended to Platform and Shielded addresses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PaymentUri {
    /// A valid address on the network. Platform and Shielded addresses are lower-cased.
    pub address: String,
    /// Duffs; `null` when absent or zero.
    pub amount: Option<u64>,
    pub label: Option<String>,
    pub message: Option<String>,
    /// The shielded memo, as the user would type it: `memo=` fully
    /// percent-decoded as UTF-8 (`+` stays `+`), not cut to the memo's
    /// size. Only for a shielded address; `null` otherwise or when empty.
    #[serde(default)]
    pub memo: Option<String>,
}

/// Why dash-qt's URI handler did not accept a string.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum UriRejected {
    /// `dash://...`, which dash-qt refuses.
    DoubleSlash,
    /// Does not start with `dash:`.
    NotDashUri,
    /// Malformed parameters or an unknown required (`req-`) key.
    Unparsable,
    InvalidAddress { problem: AddressProblem },
    /// Negative or above the maximum supply.
    InvalidAmount,
}

/// The answer of `parse_payment_uri`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum UriParse {
    Accepted { uri: PaymentUri },
    /// A BIP70/BIP72 payment request (`r=`): it wins over the URI's address
    /// (BIP72), and is fetched only when the user chooses to pay it.
    PaymentRequest { request: PaymentRequestLink },
    Rejected { reason: UriRejected },
}

/// A `dash:`/`pay:` URI that names a payment request (`r=`), before the
/// request is fetched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PaymentRequestLink {
    /// The URI, for `bip70Open`.
    pub uri: String,
    /// The host the request would be fetched from, when the URL has one.
    pub host: Option<String>,
}

impl PaymentRequestLink {
    /// `text` as a payment request link on `network`; see [`request_uri`].
    pub(crate) fn of(network: Network, text: &str) -> Option<PaymentRequestLink> {
        let (r, _) = request_uri(network, text)?;
        Some(PaymentRequestLink {
            uri: text.to_owned(),
            host: crate::api::bip70::request_host(&r),
        })
    }
}

/// `text` as a `dash:`/`pay:` URI with a payment request URL (`r=`): that
/// URL, and the plain payment the URI makes, if any. `pay:` reads as `dash:`,
/// as the link handler reads it.
///
/// The plain handler ([`parse_plain_payment_uri`]) decides first. A URI it
/// refuses is no request: the caller gets the same refusal, with nothing
/// fetched and no address to pay. The one exception is its own BIP70 case,
/// an `r` beside an address that is not valid on `network`: that URI is a
/// request with no fallback. A URI it accepts is a request whose fallback is
/// exactly what it accepted.
///
/// Both readings must then agree: the iOS-style parser (which ends the
/// address at the first `&` and keeps undecodable keys raw) and dash-qt's
/// (whose query runs from the first `?` to the first `#`) must see the same
/// `req-` keys and the same `r` URL. Otherwise the URI is no request and
/// reads as the plain handler reads it.
pub(crate) fn request_uri(network: Network, text: &str) -> Option<(String, Option<PaymentUri>)> {
    let (scheme, rest) = text.split_once(':')?;
    if !scheme.eq_ignore_ascii_case("dash") && !scheme.eq_ignore_ascii_case("pay") {
        return None;
    }
    let text = format!("dash:{rest}");
    let fallback = match plain_uri(network, &text) {
        Ok(uri) => Some(uri),
        Err(Some(UriRejection::Bip70Unsupported)) => None,
        Err(_) => return None,
    };
    let ios = dw_uri::ext::parse_payment_uri(&text)?;
    let qt = dw_uri::core::query_items(&text)?;
    let qt_required: BTreeSet<String> = (qt.iter())
        .filter_map(|(k, _)| k.strip_prefix("req-").map(str::to_owned))
        .collect();
    if qt_required != ios.required_fields {
        return None;
    }
    let r = ios.r?;
    let (_, qt_r) = qt.iter().rev().find(|(k, _)| k == "r")?;
    let qt_r = dw_uri::ext::remove_percent_encoding(qt_r).unwrap_or_else(|| qt_r.clone());
    (qt_r == r).then_some((r, fallback))
}

/// QR code modules, row-major: `modules[y * size + x]`, `true` = dark.
/// Error correction level L; no quiet zone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct QrMatrix {
    pub size: u32,
    pub modules: Vec<bool>,
}

fn non_empty(s: String) -> Option<String> {
    (!s.is_empty()).then_some(s)
}

/// Parses `text` for `network` (a directory name) as dash-qt's URI handler
/// does (QT-054, QT-149), except that a URI with a payment request (`r=`)
/// is that request (BIP72), whatever its address.
pub fn parse_payment_uri(network: &str, text: &str) -> Result<UriParse, AppError> {
    let core = parse_network(network)?.core_network();
    if let Some(request) = PaymentRequestLink::of(core, text) {
        return Ok(UriParse::PaymentRequest { request });
    }
    parse_plain_payment_uri(core, text)
}

/// [`parse_payment_uri`] without the payment request: dash-qt's handler.
pub(crate) fn parse_plain_payment_uri(network: Network, text: &str) -> Result<UriParse, AppError> {
    Ok(match plain_uri(network, text) {
        Ok(uri) => UriParse::Accepted { uri },
        Err(e) => UriParse::Rejected {
            reason: match e {
                None => UriRejected::InvalidAmount,
                Some(UriRejection::DoubleSlash) => UriRejected::DoubleSlash,
                Some(UriRejection::NotDashUri) => UriRejected::NotDashUri,
                // An `r=` that is no request (empty, or the readings differ).
                Some(UriRejection::Unparsable | UriRejection::Bip70Unsupported) => {
                    UriRejected::Unparsable
                }
                Some(UriRejection::InvalidAddress(p)) => {
                    UriRejected::InvalidAddress { problem: p.into() }
                }
            },
        },
    })
}

/// dash-qt's handler and then the supply check; `Err(None)` for an amount
/// that is negative or above the maximum supply. An address the handler
/// refuses is read once more as a Platform or Shielded one.
fn plain_uri(network: Network, text: &str) -> Result<PaymentUri, Option<UriRejection>> {
    let (r, memo) = match handle_uri(text, network) {
        Ok(r) => (r, None),
        Err(e @ (UriRejection::InvalidAddress(_) | UriRejection::Bip70Unsupported)) => {
            match pool_uri(network, text) {
                Some(payment) => payment.map_err(Some)?,
                None => return Err(Some(e)),
            }
        }
        Err(e) => return Err(Some(e)),
    };
    // dash-qt accepts a negative amount and fails later, at send.
    let amount = u64::try_from(r.amount)
        .ok()
        .filter(|_| r.amount <= MAX_MONEY)
        .ok_or(None)?;
    Ok(PaymentUri {
        address: r.address,
        amount: (amount > 0).then_some(amount),
        label: dw_uri::text::visible_line(&r.label, dw_uri::text::MAX_UNTRUSTED_TEXT_CHARS),
        message: dw_uri::text::strip_display_controls(&r.message, None),
        memo,
    })
}

/// `text` as a payment to a Platform or Shielded address on `network`: the recipient as
/// dash-qt's parser reads it, its address lower-cased, and for Shielded its memo
/// (`memo=`, the last one, percent-decoded as UTF-8). `None` when the
/// address is neither on `network`; `Unparsable` for a memo
/// that does not decode or holds a control character, which the memo
/// field would not show.
fn pool_uri(
    network: Network,
    text: &str,
) -> Option<Result<(SendCoinsRecipient, Option<String>), UriRejection>> {
    let mut r = parse_bitcoin_uri(text)?;
    let kind = keyio::classify_address(&r.address, network);
    r.address.make_ascii_lowercase();
    match kind {
        AddressKind::Platform(_) => return Some(Ok((r, None))),
        AddressKind::Shielded(_) => {}
        _ => return None,
    }
    let memo = match raw_query_value(text, "memo").map(dw_uri::ext::remove_percent_encoding) {
        None => None,
        Some(Some(memo)) if !memo.chars().any(char::is_control) => non_empty(memo),
        Some(_) => return Some(Err(UriRejection::Unparsable)),
    };
    Some(Ok((r, memo)))
}

/// Writes a `dash:` URI as dash-qt's `formatBitcoinURI` (QT-085). The
/// address is not validated.
pub fn build_payment_uri(
    address: String,
    amount: Option<u64>,
    label: Option<String>,
    message: Option<String>,
    user: Option<String>,
) -> Result<String, AppError> {
    let amount = amount.unwrap_or(0);
    let Some(amount) = i64::try_from(amount).ok().filter(|a| *a <= MAX_MONEY) else {
        return Err(AppError::invalid_argument(format!(
            "amount {amount} is above the maximum supply"
        )));
    };
    let info = SendCoinsRecipient {
        address,
        label: label.unwrap_or_default(),
        message: message.unwrap_or_default(),
        amount,
    };
    Ok(format_request_uri(&info, user.as_deref()))
}

/// Classifies a pasted or scanned destination for `network` (whitespace
/// trimmed; mixed-case bech32 rejected as Core does).
pub fn classify_address(network: &str, text: &str) -> Result<AddressClass, AppError> {
    let network = parse_network(network)?.core_network();
    Ok(match keyio::classify_address(text, network) {
        AddressKind::Core(Destination::PubKeyHash(_)) => AddressClass::Core { script_hash: false },
        AddressKind::Core(Destination::ScriptHash(_)) => AddressClass::Core { script_hash: true },
        AddressKind::Platform(_) => AddressClass::Platform,
        AddressKind::Shielded(_) => AddressClass::Shielded,
        AddressKind::Invalid(e) => AddressClass::Invalid { problem: e.into() },
    })
}

/// The QR module matrix for `text`, as dash-qt encodes it (QT-084: byte
/// mode, ECC L, at most 255 characters).
pub fn qr_matrix(text: &str) -> Result<QrMatrix, AppError> {
    let m = dw_uri::qr::qr_matrix(text).map_err(|e| match e {
        dw_uri::qr::QrError::TooLong { len } => AppError {
            code: UriCode::TooLongForQr.into(),
            message: format!("text is {len} characters; a QR code holds at most 255"),
            data: None,
        },
    })?;
    Ok(QrMatrix {
        size: m.size,
        modules: m.modules,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ADDR: &str = "XwnLY9Tf7Zsef8gMGL2fhWA9ZmMjt4KPwg";

    #[test]
    fn a_uri_round_trips_and_rejections_are_data() {
        let build = |user: Option<&str>| {
            let (label, user) = (Some("a b".into()), user.map(str::to_owned));
            build_payment_uri(ADDR.into(), Some(150_000_000), label, None, user).unwrap()
        };
        assert_eq!(build(None), format!("dash:{ADDR}?amount=1.50000000&label=a%20b"));
        // The username goes last, and dash-qt's parse ignores it.
        let uri = build(Some("al1ce"));
        assert_eq!(uri, format!("dash:{ADDR}?amount=1.50000000&label=a%20b&user=al1ce"));
        let UriParse::Accepted { uri: parsed } = parse_payment_uri("mainnet", &uri).unwrap()
        else {
            panic!("accepted");
        };
        assert_eq!(parsed.address, ADDR);
        assert_eq!(parsed.amount, Some(150_000_000));
        assert_eq!(parsed.label.as_deref(), Some("a b"));
        assert_eq!(parsed.message, None);

        let reason = |text: String| match parse_payment_uri("mainnet", &text).unwrap() {
            UriParse::Rejected { reason } => reason,
            other => panic!("{other:?}"),
        };
        assert_eq!(reason(format!("dash://{ADDR}")), UriRejected::DoubleSlash);
        assert_eq!(reason(ADDR.into()), UriRejected::NotDashUri);
        assert_eq!(
            reason(format!("dash:{ADDR}?amount=-1")),
            UriRejected::InvalidAmount
        );
        assert_eq!(
            reason(format!("dash:{ADDR}?amount=21000000.00000001")),
            UriRejected::InvalidAmount
        );
    }

    #[test]
    fn the_address_is_checked_against_the_network() {
        match parse_payment_uri("testnet", &format!("dash:{ADDR}")).unwrap() {
            UriParse::Rejected {
                reason: UriRejected::InvalidAddress { .. },
            } => {}
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            classify_address("mainnet", ADDR).unwrap(),
            AddressClass::Core { script_hash: false }
        ));
        assert!(matches!(
            classify_address("testnet", ADDR).unwrap(),
            AddressClass::Invalid { .. }
        ));
        assert_eq!(
            parse_payment_uri("moon", ADDR).unwrap_err().code_str(),
            "invalid_argument"
        );
    }

    /// "abandon … about"'s shielded address (the dw-vault shielded key tests),
    /// and the same address on testnet.
    const SHIELDED: &str =
        "dash1zrlpvqcgyx2rag5d5rkhq0wy69hz3q37xe54xlrreqgp8htpv3gmm2l52gznxha0fd3kq9s4l67rj";
    const TSHIELDED: &str =
        "tdash1zrlpvqcgyx2rag5d5rkhq0wy69hz3q37xe54xlrreqgp8htpv3gmm2l52gznxha0fd3kq9s9zx9et";

    fn accepted(network: &str, text: &str) -> PaymentUri {
        match parse_payment_uri(network, text).unwrap() {
            UriParse::Accepted { uri } => uri,
            other => panic!("{text}: {other:?}"),
        }
    }

    fn rejected(network: &str, text: &str) -> UriRejected {
        match parse_payment_uri(network, text).unwrap() {
            UriParse::Rejected { reason } => reason,
            other => panic!("{text}: {other:?}"),
        }
    }

    #[test]
    fn platform_request_round_trips_only_on_its_network() {
        let address = "tdash1kpauhq3lu52qdjqzxtx34wr4zsxangwrg5ddkfkq";
        let link = build_payment_uri(
            address.into(),
            Some(12345),
            Some("A & B".into()),
            Some("Dinner".into()),
            None,
        )
        .unwrap();
        let payment = accepted("testnet", &link);
        assert_eq!(payment.address, address);
        assert_eq!(payment.amount, Some(12345));
        assert_eq!(payment.label.as_deref(), Some("A & B"));
        assert_eq!(payment.message.as_deref(), Some("Dinner"));
        assert_eq!(payment.memo, None);
        assert!(matches!(
            rejected("mainnet", &link),
            UriRejected::InvalidAddress { .. }
        ));
        assert_eq!(
            rejected("testnet", &format!("{link}&req-extra=1")),
            UriRejected::Unparsable
        );
    }

    #[test]
    fn a_shielded_address_is_a_payment_with_its_amount_and_memo() {
        let uri = accepted(
            "mainnet",
            &format!("dash:{SHIELDED}?amount=0.25&memo=For%20the%20roof&label=Roof%20fund"),
        );
        assert_eq!(
            uri,
            PaymentUri {
                address: SHIELDED.into(),
                amount: Some(25_000_000),
                label: Some("Roof fund".into()),
                message: None,
                memo: Some("For the roof".into()),
            }
        );
        for network in ["testnet", "devnet-fund", "regtest"] {
            let uri = accepted(network, &format!("dash:{TSHIELDED}"));
            assert_eq!(uri.address, TSHIELDED);
            assert_eq!((uri.amount, uri.memo), (None, None));
        }
        // `message` stays the message; only `memo` fills the memo.
        let uri = accepted("testnet", &format!("dash:{TSHIELDED}?message=hi"));
        assert_eq!((uri.message.as_deref(), uri.memo), (Some("hi"), None));
        // An all-capitals address (as a QR code may carry it) reads lower-cased.
        let upper = TSHIELDED.to_ascii_uppercase();
        assert_eq!(accepted("testnet", &format!("dash:{upper}")).address, TSHIELDED);
    }

    #[test]
    fn a_memo_is_percent_decoded_utf8_and_never_cut() {
        let memo = |m: &str| accepted("testnet", &format!("dash:{TSHIELDED}?memo={m}")).memo;
        assert_eq!(memo("%E2%9D%A4%EF%B8%8F%20gracias"), Some("❤️ gracias".into()));
        assert_eq!(memo("caf%C3%A9"), Some("café".into()));
        assert_eq!(memo("Gr%C3%BC%C3%9Fe"), Some("Grüße".into()));
        // What dash-qt's decoding keeps encoded is decoded here; `+` stays a plus.
        assert_eq!(memo("why%3F%20a%2Bb%26c%3Dd%23e%25"), Some("why? a+b&c=d#e%".into()));
        assert_eq!(memo("a+b"), Some("a+b".into()));
        assert_eq!(memo(""), None);
        // The last `memo` wins, as for every other key.
        let uri = accepted("testnet", &format!("dash:{TSHIELDED}?memo=one&memo=two"));
        assert_eq!(uri.memo.as_deref(), Some("two"));
        // Longer than a memo holds: kept whole for the form to say so.
        let long = "x".repeat(100);
        assert_eq!(memo(&long), Some(long));
        // A raw `#` ends the query, as for every key.
        assert_eq!(memo("a#b"), Some("a".into()));
        // A memo that is not percent-encoded UTF-8, or holds a control character, refuses the link.
        for bad in ["%FF", "%E2%9D", "50%", "%zz", "a%0Ab", "a%00", "%7F"] {
            assert_eq!(
                rejected("testnet", &format!("dash:{TSHIELDED}?memo={bad}")),
                UriRejected::Unparsable,
                "{bad}"
            );
        }
    }

    #[test]
    fn a_shielded_link_keeps_the_handlers_rules() {
        for network in ["testnet", "devnet-fund", "regtest"] {
            assert!(matches!(
                rejected(network, &format!("dash:{SHIELDED}?amount=1")),
                UriRejected::InvalidAddress { .. }
            ));
        }
        assert!(matches!(
            rejected("mainnet", &format!("dash:{TSHIELDED}")),
            UriRejected::InvalidAddress { .. }
        ));
        assert_eq!(
            rejected("testnet", &format!("dash:{TSHIELDED}?req-memo=x")),
            UriRejected::Unparsable
        );
        assert_eq!(
            rejected("testnet", &format!("dash:{TSHIELDED}?memo=x&req-flux=1")),
            UriRejected::Unparsable
        );
        assert_eq!(
            rejected("testnet", &format!("dash:{TSHIELDED}?amount=-1")),
            UriRejected::InvalidAmount
        );
        assert_eq!(
            rejected("testnet", &format!("dash:{TSHIELDED}?amount=abc")),
            UriRejected::Unparsable
        );
        assert_eq!(rejected("testnet", &format!("dash://{TSHIELDED}")), UriRejected::DoubleSlash);
    }

    #[test]
    fn a_shielded_link_with_a_request_keeps_its_address_as_the_fallback() {
        let text = format!("dash:{TSHIELDED}?amount=0.1&memo=hi&r=https%3A%2F%2Fshop.example%2Fpr");
        match parse_payment_uri("testnet", &text).unwrap() {
            UriParse::PaymentRequest { request } => assert_eq!(request.uri, text),
            other => panic!("{other:?}"),
        }
        let (_, fallback) = request_uri(Network::Testnet, &text).unwrap();
        let fallback = fallback.unwrap();
        assert_eq!((fallback.address.as_str(), fallback.memo.as_deref()), (TSHIELDED, Some("hi")));
        // An empty `r=` is no request.
        assert_eq!(accepted("testnet", &format!("dash:{TSHIELDED}?r=")).address, TSHIELDED);
        // A mainnet one beside a request on testnet stays a request with no address.
        let (_, fallback) =
            request_uri(Network::Testnet, &format!("dash:{SHIELDED}?r=https://shop.example/pr")).unwrap();
        assert_eq!(fallback, None);
    }

    #[test]
    fn a_core_address_ignores_a_memo() {
        let uri = accepted("mainnet", &format!("dash:{ADDR}?amount=1&memo=hi&message=m"));
        assert_eq!(
            uri,
            PaymentUri {
                address: ADDR.into(),
                amount: Some(100_000_000),
                label: None,
                message: Some("m".into()),
                memo: None,
            }
        );
        // A bad memo on a Core address is an unknown key, as before.
        assert_eq!(accepted("mainnet", &format!("dash:{ADDR}?memo=%FF")).memo, None);
    }

    #[test]
    fn amounts_above_the_supply_cannot_be_built() {
        let max = MAX_MONEY.unsigned_abs();
        assert!(build_payment_uri(ADDR.into(), Some(max), None, None, None).is_ok());
        assert_eq!(
            build_payment_uri(ADDR.into(), Some(max + 1), None, None, None)
                .unwrap_err()
                .code_str(),
            "invalid_argument"
        );
    }

    #[test]
    fn the_qr_matrix_is_square_and_length_limited() {
        let m = qr_matrix(&format!("dash:{ADDR}")).unwrap();
        assert_eq!(m.modules.len(), (m.size * m.size) as usize);
        assert_eq!(
            qr_matrix(&"x".repeat(256)).unwrap_err().code_str(),
            "uri.too_long_for_qr"
        );
    }

    #[test]
    fn rejections_serialise_with_a_kind() {
        let json = serde_json::to_value(UriParse::Rejected {
            reason: UriRejected::InvalidAddress {
                problem: AddressProblem::Bech32 { detail: "x".into() },
            },
        })
        .unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "kind": "rejected",
                "reason": { "kind": "invalidAddress", "problem": { "kind": "bech32", "detail": "x" } }
            })
        );
    }

    #[test]
    fn payment_uri_strips_bidi_and_control_characters_from_label_and_message() {
        let uri = format!(
            "dash:{ADDR}?amount=1&label=Anna%E2%80%AE%C2%85Maria%E2%81%A6&message=Pay%E2%80%8F%C2%9Bnow%E2%80%8B"
        );
        let parsed = accepted("mainnet", &uri);
        // A line break between two words of a name is a space.
        assert_eq!(parsed.label.as_deref(), Some("Anna Maria"));
        assert_eq!(parsed.message.as_deref(), Some("Paynow"));

        let only_controls = format!("dash:{ADDR}?label=%E2%80%AE%C2%85&message=%E2%81%A6%E2%80%8E");
        let parsed_empty = accepted("mainnet", &only_controls);
        assert_eq!(parsed_empty.label, None);
        assert_eq!(parsed_empty.message, None);

        let long = accepted("mainnet", &format!("dash:{ADDR}?label={}", "a".repeat(65)));
        assert_eq!(long.label, Some(format!("{}…", "a".repeat(64))));
        let kept = accepted("mainnet", &format!("dash:{ADDR}?label=Zo%C3%A9's%20%E8%8A%B1%E5%BA%97"));
        assert_eq!(kept.label.as_deref(), Some("Zoé's 花店"));

        let pool = format!("dash:{SHIELDED}?amount=0.5&label=Shop%E2%80%AE&message=Note%D8%9C1");
        let parsed_pool = accepted("mainnet", &pool);
        assert_eq!(parsed_pool.label.as_deref(), Some("Shop"));
        assert_eq!(parsed_pool.message.as_deref(), Some("Note1"));
    }
}
