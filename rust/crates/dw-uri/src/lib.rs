//! `dash:` URIs, deep links and address classification for the desktop
//! wallet.
//!
//! - [`core`]: dash-qt's exact parser and writer (`GUIUtil::parseBitcoinURI`,
//!   `formatBitcoinURI`, `PaymentServer::handleURIOrFile`).
//! - [`ext`]: the iOS wallet's wider payment-string parser and URI writer.
//! - [`connect`]: App Connect v2 login requests (`dashpay://connect`).
//! - [`sign`]: App Connect v2 transition signing requests (`dashpay://sign`).
//! - [`deeplink`]: routing of opened or scanned links.
//! - [`keyio`]: Dash Core's Base58 address and WIF decoding, plus Platform
//!   and shielded address classification.
//! - [`qr`]: QR module matrices encoded the way dash-qt encodes them.
//! - [`redact`]: links out of log lines (DASHPAY §3.8).
//!
//! Golden vectors: `testdata/uri_cases.json` (dash-qt code run against
//! Qt 5.15) and Dash Core's `key_io_valid.json` / `key_io_invalid.json`
//! (copied to `testdata/core/`).

mod bech32_locate;
pub mod connect;
pub mod core;
pub mod deeplink;
pub mod ext;
pub mod keyio;
pub mod qr;
mod qurl;
pub mod redact;
pub mod sign;
pub mod text;

pub use dashcore::Network;
