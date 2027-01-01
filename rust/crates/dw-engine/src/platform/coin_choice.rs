//! Coin control for a payment from the Dash wallet to a Shielded address: a
//! shield's asset lock funded from the coins the user chose and no other.
//!
//! The pinned builder takes no input list, so the choice is held two ways.
//! Under the wallet's coin fence every other funding coin goes into
//! key-wallet's lock set, unstored, until the fence drops
//! (`NetworkSession::exclude_unchosen_under_fence`), so the library's
//! selection sees the chosen coins alone. And the lock's signer signs only
//! chosen coins (`CountingFundingSigner::with_checked_inputs`): a build
//! that takes any other (a coin credited since the read, for example) is
//! refused before any signature, `CoinsChanged`.
//!
//! The lock is the library's pooled exact lock of the quoted amount: it
//! spends as many of the chosen coins as the amount needs, not always all
//! of them, and its change returns to the BIP44 change chain. A chosen coin
//! an asset lock cannot spend (not final, a denomination, locked, reserved,
//! or gone) refuses the payment, `CoinsLocked`, before anything is signed.

use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;

use dashcore::OutPoint;

use super::errors::{PlatformError, ShieldedError};
use super::lease::{CallPermit, FundingKey};
use super::registration_flow::{FundError, PwLib};
use super::shielded_pool::MAX_LOCK_INPUTS;
use crate::NetworkSession;
use crate::coins::{CoinFence, CoinSnapshot};

/// The chosen coins as the funding accounts hold them: those an asset lock
/// may spend, with their values, and how many it may not.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ChosenCoins {
    pub coins: Vec<(OutPoint, u64)>,
    pub unusable: usize,
}

/// A lock of the chosen coins: its fee bound, what it takes at most, and
/// the choice it is bound to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChoicePlan {
    pub coins: Vec<OutPoint>,
    pub fee_duffs: u64,
    pub total_duffs: u64,
    pub coin_set: [u8; 32],
}

/// `chosen` without repeats, in outpoint order.
pub(crate) fn distinct(chosen: &[OutPoint]) -> Vec<OutPoint> {
    let set: BTreeSet<OutPoint> = chosen.iter().copied().collect();
    set.into_iter().collect()
}

/// [`ChosenCoins`] of `chosen` in `snapshot`.
pub(crate) fn coins_of(snapshot: &CoinSnapshot, chosen: &[OutPoint]) -> ChosenCoins {
    let mut out = ChosenCoins::default();
    for outpoint in distinct(chosen) {
        let coin = (snapshot.coins.iter())
            .find(|c| c.utxo.outpoint == outpoint)
            .filter(|c| c.asset_lock_selectable(snapshot.height));
        match coin {
            Some(c) => out.coins.push((outpoint, c.utxo.value())),
            None => out.unusable += 1,
        }
    }
    out
}

/// The lock of `duffs` from `read`: every chosen coin usable, and their sum
/// covering the lock and its fee bound, that of a lock spending them all.
pub(crate) fn plan(read: &ChosenCoins, duffs: u64) -> Result<ChoicePlan, ShieldedError> {
    if read.unusable > 0 {
        return Err(ShieldedError::CoinsLocked);
    }
    let fee_duffs = crate::fees::asset_lock_fee_bound(read.coins.len());
    let total_duffs = duffs.saturating_add(fee_duffs);
    let values: Vec<u64> = read.coins.iter().map(|(_, value)| *value).collect();
    let available = values.iter().fold(0u64, |sum, v| sum.saturating_add(*v));
    if available < total_duffs {
        return Err(ShieldedError::FundingInsufficient {
            needed: total_duffs,
            available,
            held: None,
            held_reason: None,
        });
    }
    let inputs = super::lock_inputs::least(&values, total_duffs).unwrap_or(values.len());
    if inputs > MAX_LOCK_INPUTS {
        return Err(ShieldedError::TooManyInputs {
            inputs: inputs as u64,
            max: MAX_LOCK_INPUTS as u64,
        });
    }
    let coins: Vec<OutPoint> = read.coins.iter().map(|(outpoint, _)| *outpoint).collect();
    Ok(ChoicePlan {
        coin_set: super::core_max::outpoint_set(coins.iter().copied()),
        coins,
        fee_duffs,
        total_duffs,
    })
}

/// The fenced wallet's [`ChosenCoins`], refused while a replay runs. With
/// `hold`, every other funding coin stays out of the library's selection
/// until `fence` drops.
pub(crate) async fn read(
    session: &NetworkSession,
    fence: &CoinFence,
    chosen: &[OutPoint],
    hold: bool,
) -> Result<ChosenCoins, PlatformError> {
    let id = fence.wallet_id();
    let snapshot = session
        .replay_guarded(id, session.fenced_coins(fence))
        .await?;
    if hold {
        let keep: HashSet<OutPoint> = chosen.iter().copied().collect();
        session
            .exclude_unchosen_under_fence(fence, &snapshot, &keep)
            .await?;
    }
    Ok(coins_of(&snapshot, chosen))
}

/// The lock of `duffs` of `key`'s type from `coins` alone, signed under
/// `permit`: built, tracked, broadcast and waited for its proof.
pub(crate) async fn fund(
    pw: &PwLib,
    permit: &CallPermit,
    coins: &[OutPoint],
    duffs: u64,
    key: FundingKey,
) -> Result<OutPoint, FundError> {
    let chosen: HashSet<OutPoint> = coins.iter().copied().collect();
    let signer = (permit.funding_signer())
        .map_err(|e| FundError::Refused(e.into()))?
        .with_input_cap(MAX_LOCK_INPUTS)
        .with_checked_inputs(Arc::new(chosen));
    let funded = (pw.fund_lock_with(key.funding_type, duffs, key.identity_index, &signer)).await;
    if signer.coins_changed() {
        permit.abort_unsent();
        return Err(FundError::CoinsChanged);
    }
    if signer.capped() {
        return Err(FundError::TooManyInputs {
            max: MAX_LOCK_INPUTS as u64,
        });
    }
    funded
}
