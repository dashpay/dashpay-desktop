//! What pays one of this wallet's own Platform addresses, from protocol
//! version 16 on (#3282). They are all P2PKH, and Platform credits none of
//! that type any more: it refuses such a transition unpaid. Each flow that
//! would pay one is refused here, before a coin is locked, a grant redeemed
//! or a key used. What is on them stays spendable.
//!
//! This module goes out as a whole once the wallet receives on the new
//! address type.

use std::sync::Arc;

use dashcore::Txid;
use dpp::version::PlatformVersion;
use key_wallet::transaction_checking::TransactionContext;
use platform_wallet::{AssetLockFundingType, PlatformWallet, PlatformWalletInfo};

use super::errors::{CreditsError, PlatformError, ShieldedError};
use super::lease::TrackedStatus;
use super::platform_moves::credits_own_addresses;
use crate::{NetworkSession, WalletId};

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

/// Sending the Core transaction `txid` again: one that locks Dash for an Add
/// goes out only once Platform has answered that it credits what the Add
/// pays. A lock the network has is only read, and nothing is asked for it.
pub(crate) async fn for_sending(
    session: &Arc<NetworkSession>,
    wallet: &PlatformWallet,
    txid: Txid,
) -> Result<(), CreditsError> {
    if !waits(session, wallet, &txid).await {
        return Ok(());
    }
    // Its block can be in the store alone.
    (session.recall(wallet, txid).await).map_err(PlatformError::from)?;
    if !waits(session, wallet, &txid).await {
        return Ok(());
    }
    // A network's version never goes down: what is known to end it does. The
    // SDK keeps the last version this build knows when Platform runs a newer.
    session.rules_known()?;
    for_credits(
        session
            .manager()
            .map_err(PlatformError::from)?
            .sdk_arc()
            .version(),
    )?;
    let version = session.answered_protocol_version().await?;
    for_credits(super::protocol::platform_version(version)?)
}

async fn waits(session: &NetworkSession, wallet: &PlatformWallet, txid: &Txid) -> bool {
    // After a restart an InstantSend lock can be in the history alone.
    let id = WalletId(wallet.wallet_id());
    if session.network_settled(id, *txid).await {
        return false;
    }
    let wallets = wallet.wallet_manager().read().await;
    (wallets.get_wallet_info(&wallet.wallet_id())).is_some_and(|info| waits_to_go(info, txid))
}

/// Whether `txid` locks Dash for an Add and the wallet has nothing that shows
/// the network has it: no proof, no block and no InstantSend lock.
pub(crate) fn waits_to_go(info: &PlatformWalletInfo, txid: &Txid) -> bool {
    let waiting = |l: &platform_wallet::TrackedAssetLock| {
        l.out_point.txid == *txid
            && l.funding_type == AssetLockFundingType::AssetLockAddressTopUp
            && l.proof.is_none()
            && TrackedStatus::from(&l.status).pending()
    };
    info.tracked_asset_locks.values().any(waiting)
        && !(info.core_wallet.accounts.all_accounts().iter())
            .filter_map(|a| a.transactions().get(txid))
            .any(|r| !matches!(r.context, TransactionContext::Mempool))
}

/// Whether Resend is not offered for `txid`, as far as it is known without
/// asking Platform.
pub(crate) fn held_back(session: &NetworkSession, info: &PlatformWalletInfo, txid: &Txid) -> bool {
    waits_to_go(info, txid)
        && (session.manager()).is_ok_and(|m| for_credits(m.sdk_arc().version()).is_err())
}
