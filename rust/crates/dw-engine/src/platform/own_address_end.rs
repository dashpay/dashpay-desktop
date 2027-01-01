//! What pays one of this wallet's own Platform addresses, from protocol
//! version 16 on (#3282). They are all P2PKH, and Platform credits none of
//! that type any more: it refuses such a transition unpaid. Each flow that
//! would pay one is refused here, before a coin is locked, a grant redeemed
//! or a key used. What is on them stays spendable.
//!
//! This module goes out as a whole once the wallet receives on the new
//! address type.

use dpp::version::PlatformVersion;

use super::errors::{CreditsError, PlatformError, ShieldedError};
use super::platform_moves::credits_own_addresses;

/// "Add from Dash wallet" and the move of a username's balance.
pub(super) fn for_credits(version: &PlatformVersion) -> Result<(), CreditsError> {
    match credits_own_addresses(version) {
        true => Ok(()),
        false => Err(CreditsError::PreflightRefused),
    }
}

/// A move from the Shielded balance: no note is reserved for it.
pub(super) fn for_shielded(version: &PlatformVersion) -> Result<(), ShieldedError> {
    match credits_own_addresses(version) {
        true => Ok(()),
        false => Err(ShieldedError::SpendRefused),
    }
}

/// Finishing an Add and recovering a remainder: the code the lock is held
/// back with. The lock stays as it is, unused.
pub(super) fn for_lock(version: &PlatformVersion) -> Result<(), String> {
    for_credits(version).map_err(|e| e.code().to_owned())
}

/// `feature` is not offered: a registration paid from Shielded, whose refund
/// goes to one.
pub(super) fn for_feature(version: &PlatformVersion, feature: &str) -> Result<(), PlatformError> {
    match credits_own_addresses(version) {
        true => Ok(()),
        false => Err(PlatformError::FeatureOff {
            feature: feature.into(),
        }),
    }
}

/// Showing one to receive at, and publishing one in the profile.
pub(super) fn for_receiving(version: &PlatformVersion) -> Result<(), PlatformError> {
    for_feature(version, "platform_addresses")
}
