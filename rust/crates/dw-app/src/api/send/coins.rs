//! Coin control and fee records (QT-057/058, QT-068..075).

use dw_engine::{
    CoinInfo, CoinSelectionSummary as EngineSummary, ExclusionReason as EngineExclusion, FeePolicy as EngineFeePolicy,
    FeeSource as EngineFeeSource, FeeTarget as EngineFeeTarget, SummaryRecipient as EngineSummaryRecipient, SummaryRefusal as EngineSummaryRefusal,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub use crate::dto::OutPoint;
use crate::dto::mirror_enum;

/// One row of the coin control list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct Utxo {
    pub outpoint: OutPoint,
    pub address: String,
    pub amount: u64,
    pub confirmations: u32,
    pub block_height: Option<u32>,
    /// Block or first-seen time, UNIX seconds.
    pub timestamp: Option<u64>,
    pub instant_locked: bool,
    pub chain_locked: bool,
    /// Locked by the user (dash-qt "Lock unspent").
    pub user_locked: bool,
    /// Locked by dust protection, not by the user (`user_locked` is set too).
    pub dust_locked: bool,
    /// Held for a masternode: its collateral, or a coin of a masternode transaction that isn't
    /// finished. Unlocking it in Coin selection does not free it.
    pub masternode_held: bool,
    /// Reserved by a prepared, not yet broadcast transaction.
    pub reserved: bool,
    pub label: Option<String>,
    pub is_change: bool,
    pub is_coinbase: bool,
    /// A CoinJoin denomination output.
    pub coinjoin_denominated: bool,
    /// Completed mixing rounds; `null` when not denominated or unknown.
    pub coinjoin_rounds: Option<u32>,
    /// On the CoinJoin account: a payment from coins picked by hand refuses
    /// it. It takes a denomination that is on an ordinary account.
    pub coinjoin_account: bool,
    /// Spendable now: mature, not locked or reserved, keys available.
    pub spendable: bool,
    /// Can fund an ordinary asset lock under the library's final-input policy.
    pub asset_lock_spendable: bool,
    /// Kept out of spending and every balance, and why; `null` for any
    /// other coin.
    pub excluded: Option<CoinExclusion>,
    /// Held back while the payment from before a restore that sent or
    /// spends it is unproven: not offered or counted as spendable until it
    /// is mined, dropped or abandoned (`coins.pendingUnproven`).
    pub pending_unproven: bool,
    /// Someone else sent it (or it descends from such a payment) and it is
    /// neither InstantSend-locked nor confirmed: a normal payment does not
    /// spend it, coin control can, and Pay counts it as still confirming.
    pub received_unconfirmed: bool,
}

/// Why a coin is kept out of spending and every balance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum CoinExclusion {
    /// Its payment, or one it was built on, may never confirm: shown as
    /// pending until it does.
    PendingUnproven,
    /// An abandon or a drop gave it back and the rescan that checks it is
    /// not back yet. Such a coin is not listed, so no row carries it.
    RescanHold,
    /// A chain reorganization gave it back while an InstantSend-locked
    /// payment still spends it, until that payment is mined again. Such a
    /// coin is not listed, so no row carries it.
    ForkKeptLock,
    /// Its payment, or one it was built on, lost to a ChainLocked block's
    /// spend and can never confirm. Such a coin is not listed, so no row
    /// carries it.
    Defeated,
}

mirror_enum!(EngineExclusion => CoinExclusion { PendingUnproven, RescanHold, ForkKeptLock, Defeated });

impl From<CoinInfo> for Utxo {
    fn from(c: CoinInfo) -> Self {
        let CoinInfo {
            outpoint,
            address,
            amount,
            confirmations,
            block_height,
            timestamp,
            instant_locked,
            chain_locked,
            user_locked,
            dust_locked,
            masternode_held,
            reserved,
            label,
            is_change,
            is_coinbase,
            coinjoin_denominated,
            coinjoin_rounds,
            coinjoin_account,
            spendable,
            asset_lock_spendable,
            excluded,
            pending_unproven,
            received_unconfirmed,
        } = c;
        Utxo {
            outpoint: outpoint.into(),
            address,
            amount,
            confirmations,
            block_height,
            timestamp,
            instant_locked,
            chain_locked,
            user_locked,
            dust_locked,
            masternode_held,
            reserved,
            label,
            is_change,
            is_coinbase,
            coinjoin_denominated,
            coinjoin_rounds,
            coinjoin_account,
            spendable,
            asset_lock_spendable,
            excluded: excluded.map(Into::into),
            pending_unproven,
            received_unconfirmed,
        }
    }
}

/// Which coins `utxos` lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct UtxoFilter {
    pub include_locked: bool,
    /// Only fully mixed coins (QT-071).
    pub fully_mixed_only: bool,
    pub min_confirmations: Option<u32>,
}

impl From<UtxoFilter> for dw_engine::CoinFilter {
    fn from(f: UtxoFilter) -> Self {
        let UtxoFilter {
            include_locked,
            fully_mixed_only,
            min_confirmations,
        } = f;
        dw_engine::CoinFilter {
            include_locked,
            fully_mixed_only,
            min_confirmations,
        }
    }
}

/// Where the recommended rates come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum FeeSource {
    /// SPV: every target pays the same fixed rate.
    Recommended,
    /// A dashd `estimatesmartfee` data source (not available yet).
    NodeEstimate,
}

mirror_enum!(EngineFeeSource => FeeSource { Recommended, NodeEstimate });

/// One confirmation target of dash-qt's fee drop-down (QT-057).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct FeeTarget {
    pub target_blocks: u32,
    pub duffs_per_kb: u64,
}

impl From<EngineFeeTarget> for FeeTarget {
    fn from(t: EngineFeeTarget) -> Self {
        let EngineFeeTarget {
            target_blocks,
            duffs_per_kb,
        } = t;
        FeeTarget {
            target_blocks,
            duffs_per_kb,
        }
    }
}

/// The fee rules the send page and the Options dialog show (QT-057/058).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct FeePolicy {
    pub source: FeeSource,
    /// Minimum relay fee, duffs per kB; the floor of a custom rate.
    pub min_relay_per_kb: u64,
    /// Highest custom rate, duffs per kB.
    pub max_custom_per_kb: u64,
    /// Highest absolute fee, duffs (0.1 DASH).
    pub max_tx_fee: u64,
    /// Highest fee rate `broadcast_psbt` accepts, duffs per kB.
    pub max_broadcast_rate_per_kb: u64,
    /// One row per dash-qt target, ascending.
    pub targets: Vec<FeeTarget>,
}

impl From<EngineFeePolicy> for FeePolicy {
    fn from(p: EngineFeePolicy) -> Self {
        let EngineFeePolicy {
            source,
            min_relay_per_kb,
            max_custom_per_kb,
            max_tx_fee,
            max_broadcast_rate_per_kb,
            targets,
        } = p;
        FeePolicy {
            source: source.into(),
            min_relay_per_kb,
            max_custom_per_kb,
            max_tx_fee,
            max_broadcast_rate_per_kb,
            targets: targets.into_iter().map(Into::into).collect(),
        }
    }
}

/// dash-qt's coin-control panel values (QT-072); the renderer prefixes "≈".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CoinSelectionSummary {
    /// Selected coins that count: all but the `unavailable` ones.
    pub quantity: u32,
    pub amount: u64,
    pub bytes: u32,
    pub fee: u64,
    /// `amount - fee` ("After Fee").
    pub after_fee: u64,
    /// Change, or 0 when dust change went to the fee.
    pub change: u64,
    pub change_to_fee: bool,
    /// "Insufficient funds!".
    pub insufficient_funds: bool,
    /// Why the coins cannot pay when more of them would not help.
    pub refusal: Option<SummaryRefusal>,
    pub fee_tolerance_per_input: u64,
    /// Selected coins that are spent or gone (QT-074), and for a payment those
    /// it refuses now: locked, reserved, immature, or a CoinJoin account's.
    /// Those can become available again.
    pub unavailable: Vec<OutPoint>,
}

/// Why a payment from the chosen coins is refused, other than for too little Dash.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum SummaryRefusal {
    /// A recipient that pays the fee would get dust or nothing.
    TooSmallAfterFee,
    /// The coins are more than one transaction takes.
    TxTooLarge,
}

mirror_enum!(EngineSummaryRefusal => SummaryRefusal { TooSmallAfterFee, TxTooLarge });

/// A recipient of the payment coin control sums up, as far as it is entered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SummaryRecipient {
    /// `null`, or no Dash address yet: counted as an ordinary (P2PKH) one.
    pub address: Option<String>,
    pub amount: u64,
    pub subtract_fee: bool,
}

impl From<SummaryRecipient> for EngineSummaryRecipient {
    fn from(r: SummaryRecipient) -> Self {
        let SummaryRecipient {
            address,
            amount,
            subtract_fee,
        } = r;
        EngineSummaryRecipient {
            address,
            amount,
            subtract_fee,
        }
    }
}

impl From<EngineSummary> for CoinSelectionSummary {
    fn from(s: EngineSummary) -> Self {
        let EngineSummary {
            quantity,
            amount,
            bytes,
            fee,
            after_fee,
            change,
            change_to_fee,
            insufficient_funds,
            refusal,
            fee_tolerance_per_input,
            unavailable,
        } = s;
        CoinSelectionSummary {
            quantity,
            amount,
            bytes,
            fee,
            after_fee,
            change,
            change_to_fee,
            insufficient_funds,
            refusal: refusal.map(Into::into),
            fee_tolerance_per_input,
            unavailable: unavailable.into_iter().map(Into::into).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fee_policy_keeps_every_target() {
        let p = FeePolicy::from(dw_engine::fee_policy());
        assert_eq!(p.source, FeeSource::Recommended);
        assert_eq!(p.targets.len(), dw_engine::FEE_TARGETS.len());
        assert_eq!(p.min_relay_per_kb, 1000);
    }

    /// What the coin list reads: the reason, and the coins a payment refuses.
    #[test]
    fn a_coin_summary_keeps_its_reason_and_the_coins_left_out() {
        let outpoint = dashcore::OutPoint::default();
        for (refusal, said) in [
            (EngineSummaryRefusal::TooSmallAfterFee, "tooSmallAfterFee"),
            (EngineSummaryRefusal::TxTooLarge, "txTooLarge"),
        ] {
            let summary = CoinSelectionSummary::from(dw_engine::CoinSelectionSummary {
                refusal: Some(refusal),
                unavailable: vec![outpoint],
                ..Default::default()
            });
            let json = serde_json::to_value(&summary).unwrap();
            assert_eq!(json["refusal"], said);
            assert_eq!(json["unavailable"][0]["vout"], outpoint.vout);
        }
    }
}
