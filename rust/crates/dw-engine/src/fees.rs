//! Fee policy and dash-qt's coin-control summary (QT-057, QT-058, QT-072,
//! QT-074; docs/contracts/m2-engine.md §2.3).
//!
//! SPV has no fee estimator: every confirmation target pays one fixed rate,
//! [`RECOMMENDED_FEE_PER_KB`], well above the minimum relay fee. The policy
//! says so (`FeeSource::Recommended`) instead of inventing per-target rates.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use dashcore::{OutPoint, ScriptBuf};
use key_wallet::Utxo;
use key_wallet::wallet::managed_wallet_info::fee::FeeRate;

use crate::send::l1_address;
use crate::send::plan::{
    ChangeRule, InputChoice, PlanError, PlanOutput, dust_threshold, fee_for, plan_with, shapes,
};
use crate::send::{FeeMode, MAX_FEE_PER_KB, MAX_TX_FEE, MIN_FEE_PER_KB, RECOMMENDED_FEE_PER_KB};
use crate::{EngineError, NetworkSession, WalletId};

/// dash-qt's confirmation targets, in blocks (`confTargets` in
/// sendcoinsdialog.cpp).
pub const FEE_TARGETS: [u32; 9] = [2, 4, 6, 12, 24, 48, 144, 504, 1008];
/// Highest fee rate `broadcast_psbt` accepts (Dash Core `DEFAULT_MAX_RAW_TX_FEE_RATE`,
/// 0.1 DASH/kB).
pub const MAX_BROADCAST_RATE_PER_KB: u64 = 10_000_000;

/// Where the recommended rates come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FeeSource {
    /// Every target pays the same fixed rate (SPV).
    Recommended,
    /// A dashd `estimatesmartfee` data source (not available in M2).
    NodeEstimate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FeeTarget {
    pub target_blocks: u32,
    pub duffs_per_kb: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeePolicy {
    pub source: FeeSource,
    pub min_relay_per_kb: u64,
    pub max_custom_per_kb: u64,
    pub max_tx_fee: u64,
    pub max_broadcast_rate_per_kb: u64,
    pub targets: Vec<FeeTarget>,
}

/// The SPV fee policy: every dash-qt target at the recommended rate.
pub fn fee_policy() -> FeePolicy {
    FeePolicy {
        source: FeeSource::Recommended,
        min_relay_per_kb: MIN_FEE_PER_KB,
        max_custom_per_kb: MAX_FEE_PER_KB,
        max_tx_fee: MAX_TX_FEE,
        max_broadcast_rate_per_kb: MAX_BROADCAST_RATE_PER_KB,
        targets: FEE_TARGETS
            .iter()
            .map(|&target_blocks| FeeTarget {
                target_blocks,
                duffs_per_kb: RECOMMENDED_FEE_PER_KB,
            })
            .collect(),
    }
}

/// dash-qt's coin-control panel values.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CoinSelectionSummary {
    pub quantity: u32,
    pub amount: u64,
    pub bytes: u32,
    pub fee: u64,
    pub after_fee: u64,
    pub change: u64,
    pub change_to_fee: bool,
    pub insufficient_funds: bool,
    /// Why the coins cannot pay when more of them would not help.
    pub refusal: Option<SummaryRefusal>,
    pub fee_tolerance_per_input: u64,
    pub unavailable: Vec<OutPoint>,
}

/// A P2PKH script: the automatic change's, and a recipient's whose address is
/// not known.
const CHANGE_SCRIPT_LEN: usize = 25;

/// Why a payment from the chosen coins is refused, other than for too little
/// Dash ([`CoinSelectionSummary::insufficient_funds`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SummaryRefusal {
    /// A recipient that pays the fee would get dust or nothing.
    TooSmallAfterFee,
    /// The coins are more than one transaction takes.
    TxTooLarge,
}

/// A recipient of the payment coin control sums up, as far as it is entered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummaryRecipient {
    /// One that is missing, or no Dash address yet, counts as an ordinary
    /// (P2PKH) one.
    pub address: Option<String>,
    pub amount: u64,
    pub subtract_fee: bool,
}

/// `CoinControlDialog::updateLabels` over the selected coins that are still
/// unspent. The size, the fee, the change and whether the coins pay are those
/// of the plan of a payment from them ([`plan_with`]), not dash-qt's estimate.
/// Before an amount is entered, a payment with change is assumed.
fn summarize(
    coins: &[Utxo],
    outputs: &[PlanOutput],
    change_len: usize,
    rate: FeeRate,
    all_change_to_fee: bool,
) -> CoinSelectionSummary {
    let amount = (coins.iter().map(Utxo::value)).fold(0u64, u64::saturating_add);
    let pays = outputs.iter().any(|o| o.amount > 0);
    let mut s = CoinSelectionSummary {
        quantity: u32::try_from(coins.len()).unwrap_or(u32::MAX),
        amount,
        ..Default::default()
    };
    if coins.is_empty() {
        s.insufficient_funds = pays;
        return s;
    }
    let sizes = || {
        let mut lens: Vec<usize> = outputs.iter().map(|o| o.script.len()).collect();
        if lens.is_empty() {
            lens.push(CHANGE_SCRIPT_LEN);
        }
        shapes(&lens, change_len, coins.len())
    };
    let sized = |size: usize| (size, fee_for(rate, size).unwrap_or(u64::MAX));
    let (size, fee) = if pays {
        let rule = match all_change_to_fee {
            // CoinJoin page: every bit of change is paid as fee.
            true => ChangeRule::Never,
            false => ChangeRule::Above(0),
        };
        match plan_with(
            InputChoice::UseAll(coins),
            outputs,
            rate,
            change_len,
            0,
            rule,
        ) {
            Ok(plan) => {
                s.change = plan.change.unwrap_or(0);
                s.change_to_fee = plan.change.is_none() && plan.left_over(rate) > 0;
                (plan.estimated_size, plan.fee)
            }
            Err(e) => {
                match e {
                    PlanError::AmountExceedsBalance { .. }
                    | PlanError::AmountWithFeeExceedsBalance { .. } => s.insufficient_funds = true,
                    PlanError::AmountTooSmallAfterFee { .. } => {
                        s.refusal = Some(SummaryRefusal::TooSmallAfterFee);
                    }
                    PlanError::TooManyInputs { .. } | PlanError::Overflow => {
                        s.refusal = Some(SummaryRefusal::TxTooLarge);
                    }
                }
                sized(sizes().without_change)
            }
        }
    } else {
        sized(sizes().with_change)
    };
    s.bytes = u32::try_from(size).unwrap_or(u32::MAX);
    s.fee = fee;
    s.after_fee = amount.saturating_sub(fee);
    s.fee_tolerance_per_input = (fee.saturating_add(size as u64 / 2))
        .checked_div(size as u64)
        .unwrap_or(0);
    s
}

/// The fee rate the library builds every asset lock at, duffs per kB.
const ASSET_LOCK_FEE_PER_KB: u64 = platform_wallet::CORE_FEE_RATE_DUFFS_PER_KB;
/// A P2PKH input at its largest: the outpoint (36), the script's length
/// (1), a 72-byte DER signature with its hash type and push (74), a
/// compressed key with its push (34), the sequence (4).
const MAX_INPUT_BYTES: u64 = 149;
/// An asset lock without its inputs, bounded generously: it is at most
/// 103 bytes (version and type 4, the input count's varint at its widest 9,
/// the output count 1, the burn output 12, a change output 34, the lock
/// time 4, and the payload with its length, 39, for one credit output).
const ASSET_LOCK_BASE_BYTES: u64 = 200;
/// Every lock's signer refuses a build of more inputs, so none pays for more.
const MAX_LOCK_INPUTS: usize = crate::platform::shielded_pool::MAX_LOCK_INPUTS;

/// E0-04 §2a.3's `fee_bound_worst` for a wallet whose funding accounts hold
/// `inputs` unspent outputs: the fee of an asset lock spending every one of
/// them at the builder's rate, plus the largest remainder the builder pays
/// as fee instead of a change output: what the change would cost to create
/// (34 bytes) and to spend later (148), and at least the dust threshold. A
/// true upper bound on the fee of any asset lock the library can build from
/// those coins: coin selection picks a subset, every input is at most
/// [`MAX_INPUT_BYTES`], and the fee is the size's at the fixed rate plus
/// at most one such remainder.
pub(crate) fn asset_lock_fee_bound(inputs: usize) -> u64 {
    let bytes = (inputs.min(MAX_LOCK_INPUTS) as u64)
        .saturating_mul(MAX_INPUT_BYTES)
        .saturating_add(ASSET_LOCK_BASE_BYTES);
    let fee = |bytes: u64| ASSET_LOCK_FEE_PER_KB.saturating_mul(bytes).div_ceil(1000);
    fee(bytes).saturating_add(fee(34 + 148).max(dust_threshold(CHANGE_SCRIPT_LEN)))
}

impl NetworkSession {
    /// The coin-control summary for `outpoints` paying `recipients` at `fee`,
    /// with change to `change_address` or the wallet's own (QT-072/074). An
    /// address that is no Dash address counts as an ordinary (P2PKH) one.
    /// Selected coins that are no longer unspent coins of the wallet are
    /// listed in `unavailable` and left out of the sums. For a `payment`, its
    /// amounts entered or not, so are those it refuses: locked, reserved,
    /// immature or not of a funding account
    /// ([`SendFailure::OutpointUnavailable`]).
    ///
    /// [`SendFailure::OutpointUnavailable`]: crate::SendFailure::OutpointUnavailable
    #[expect(clippy::too_many_arguments, reason = "coin control's choices")]
    pub async fn coin_selection_summary(
        self: &Arc<Self>,
        wallet_id: WalletId,
        outpoints: Vec<OutPoint>,
        payment: bool,
        recipients: Vec<SummaryRecipient>,
        change_address: Option<String>,
        fee: FeeMode,
        all_change_to_fee: bool,
    ) -> Result<CoinSelectionSummary, EngineError> {
        let rate = fee.rate()?;
        let network = self.network.core_network();
        let script = |address: Option<String>| {
            address
                .and_then(|a| l1_address(&a, network).ok())
                .map(|a| a.script_pubkey())
        };
        let change_len = script(change_address).map_or(CHANGE_SCRIPT_LEN, |s| s.len());
        let outputs: Vec<PlanOutput> = (recipients.into_iter())
            .map(|r| PlanOutput {
                script: script(r.address)
                    .unwrap_or_else(|| ScriptBuf::from(vec![0; CHANGE_SCRIPT_LEN])),
                amount: r.amount,
                subtract_fee: r.subtract_fee,
            })
            .collect();
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            let wallet = this.wallet(&wallet_id).await?;
            let snapshot = {
                let fence = this.coin_fence(wallet_id).await?;
                this.coin_snapshot(&fence, &wallet).await?
            };
            let mut unspent: HashMap<OutPoint, Utxo> = (snapshot.coins.into_iter())
                .filter(|c| !payment || c.payment_may_choose(snapshot.height))
                .map(|c| (c.utxo.outpoint, c.utxo))
                .collect();
            let mut seen = HashSet::new();
            let mut coins = Vec::new();
            let mut unavailable = Vec::new();
            for outpoint in outpoints {
                if !seen.insert(outpoint) {
                    continue;
                }
                match unspent.remove(&outpoint) {
                    Some(utxo) => coins.push(utxo),
                    None => unavailable.push(outpoint),
                }
            }
            let mut summary = summarize(&coins, &outputs, change_len, rate, all_change_to_fee);
            summary.unavailable = unavailable;
            Ok(summary)
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The summary of coins of `values` that pay `amounts` to P2PKH addresses.
    fn summary(
        values: &[u64],
        amounts: &[u64],
        per_kb: u64,
        all_change_to_fee: bool,
    ) -> CoinSelectionSummary {
        let (coins, outputs) = (coins(values), outputs(amounts, false));
        let rate = FeeRate::new(per_kb);
        summarize(&coins, &outputs, CHANGE_SCRIPT_LEN, rate, all_change_to_fee)
    }

    fn coins(values: &[u64]) -> Vec<Utxo> {
        let to = crate::send::test_support::FOREIGN;
        let address = l1_address(to, dashcore::Network::Regtest).unwrap();
        (0u32..)
            .zip(values)
            .map(|(vout, &value)| {
                let script_pubkey = address.script_pubkey();
                let out = dashcore::TxOut {
                    value,
                    script_pubkey,
                };
                let outpoint = OutPoint {
                    vout,
                    ..OutPoint::null()
                };
                Utxo::new(outpoint, out, address.clone(), 100, false)
            })
            .collect()
    }

    fn outputs(amounts: &[u64], subtract_fee: bool) -> Vec<PlanOutput> {
        (amounts.iter())
            .map(|&amount| PlanOutput {
                script: ScriptBuf::from(vec![0; CHANGE_SCRIPT_LEN]),
                amount,
                subtract_fee,
            })
            .collect()
    }

    #[test]
    fn test_qt_057_policy_lists_dash_qt_targets_at_the_recommended_rate() {
        let p = fee_policy();
        assert_eq!(p.source, FeeSource::Recommended);
        assert_eq!(
            p.targets
                .iter()
                .map(|t| t.target_blocks)
                .collect::<Vec<_>>(),
            FEE_TARGETS
        );
        assert!(p.targets.iter().all(|t| t.duffs_per_kb == 100_000));
        assert_eq!(p.min_relay_per_kb, 1000);
        assert_eq!(p.max_tx_fee, 10_000_000);
        assert_eq!(p.max_broadcast_rate_per_kb, 10_000_000);
    }

    #[test]
    fn test_qt_072_bytes_and_fee_follow_dash_qt() {
        // 2 inputs, 1 recipient, change: 148·2 + 34·2 + 10 = 374 bytes.
        let s = summary(&[100_000_000, 50_000_000], &[120_000_000], 1000, false);
        assert_eq!(s.quantity, 2);
        assert_eq!(s.amount, 150_000_000);
        assert_eq!(s.bytes, 374);
        assert_eq!(s.fee, 374);
        assert_eq!(s.change, 150_000_000 - 120_000_000 - 374);
        assert_eq!(s.after_fee, 150_000_000 - 374);
        assert!(!s.insufficient_funds && !s.change_to_fee);
        assert_eq!(s.fee_tolerance_per_input, 1);

        // No recipients yet: two outputs assumed.
        let s = summary(&[1_000], &[], 1000, false);
        assert_eq!(s.bytes, 148 + 68 + 10);
        assert_eq!(s.change, 0);
    }

    #[test]
    fn test_qt_072_dust_change_goes_to_fee_and_drops_the_output() {
        // Change of 500 after the fee is dust (< 546).
        let fee = (148 + 68 + 10) as u64;
        let s = summary(&[100_000 + fee + 500], &[100_000], 1000, false);
        assert_eq!(s.change, 0);
        assert!(s.change_to_fee);
        assert_eq!(s.fee, fee + 500);
        assert_eq!(s.bytes, 148 + 68 + 10 - 34);
    }

    #[test]
    fn test_qt_072_coinjoin_page_pays_all_change_as_fee() {
        let s = summary(&[1_000_010, 1_000_010], &[1_500_000], 1000, true);
        assert_eq!(s.change, 0);
        assert_eq!(s.fee, 500_020);
        assert!(s.change_to_fee);
    }

    /// With all change going to the fee, the summary is the plan's too: just
    /// short, no change at all, and what would be dust or a change output. The
    /// recipient that pays the fee pays only what the rest leaves of it.
    #[test]
    fn with_all_change_to_the_fee_the_summary_says_what_the_plan_does() {
        let (pay, rate) = (50_000_000, FeeRate::new(100_000));
        for subtract in [false, true] {
            for left in [0, 19_199, 19_200, 19_201, 22_599, 22_600, 23_147, 1_000_000] {
                let (coins, outputs) = (coins(&[pay + left]), outputs(&[pay], subtract));
                let said = summarize(&coins, &outputs, CHANGE_SCRIPT_LEN, rate, true);
                let choice = InputChoice::UseAll(&coins);
                let planned = plan_with(choice, &outputs, rate, 25, 0, ChangeRule::Never);
                let case = format!("{left} left, subtract {subtract}");
                assert_eq!(said.insufficient_funds, planned.is_err(), "{case}");
                assert_eq!(planned.is_err(), !subtract && left < 19_200, "{case}");
                assert_eq!((said.bytes, said.change), (192, 0), "{case}");
                assert_eq!(said.fee, left.max(19_200), "{case}");
                assert_eq!(said.change_to_fee, left > 19_200, "{case}");
                if let Ok(plan) = planned {
                    assert_eq!((plan.fee, plan.change), (said.fee, None), "{case}");
                }
            }
        }
    }

    /// Why coins cannot pay when more of them would not help: said as such,
    /// not as too little Dash.
    #[test]
    fn the_summary_tells_a_refusal_from_too_little_dash() {
        let rate = FeeRate::new(100_000);
        let said = |coins: &[Utxo], amount, subtract| {
            let outputs = outputs(&[amount], subtract);
            let s = summarize(coins, &outputs, CHANGE_SCRIPT_LEN, rate, false);
            (s.insufficient_funds, s.refusal, s.change)
        };
        let small = Some(SummaryRefusal::TooSmallAfterFee);
        let one = coins(&[100_000_000]);
        assert_eq!(said(&one, 23_145, true), (false, small, 0), "with change");
        assert_eq!(said(&one, 23_146, true), (false, None, 99_976_854));
        assert_eq!(said(&one, 23_145, false), (false, None, 99_954_255));
        let tiny = coins(&[19_745]);
        assert_eq!(said(&tiny, 19_745, true), (false, small, 0), "all of it");
        assert_eq!(said(&tiny, 19_745, false), (true, None, 0));
        let many = |count| coins(&vec![1_000_000; count]);
        assert_eq!(said(&many(500), 100_000_000, false).1, None);
        let large = (false, Some(SummaryRefusal::TxTooLarge), 0);
        assert_eq!(said(&many(501), 100_000_000, false), large);
        assert_eq!(said(&many(501), 600_000_000, false), (true, None, 0));
    }

    #[test]
    fn the_asset_lock_fee_bound_covers_every_input_at_its_largest() {
        // No coins: the base and what a change output would cost.
        let rate = ASSET_LOCK_FEE_PER_KB / 1_000;
        assert_eq!(asset_lock_fee_bound(0), (200 + 182) * rate);
        // 10 inputs: 1690 bytes, plus the remainder.
        assert_eq!(asset_lock_fee_bound(10), (1_690 + 182) * rate);
        // Above what key-wallet's estimate charges for the same inputs
        // (148 bytes each).
        assert!(asset_lock_fee_bound(50) > 50 * 148 * rate);
        // No lock spends more than 50 inputs.
        assert_eq!(asset_lock_fee_bound(usize::MAX), asset_lock_fee_bound(50));
        assert_eq!(asset_lock_fee_bound(50), (7_650 + 182) * rate);
    }

    #[test]
    fn test_qt_072_insufficient_funds() {
        let s = summary(&[100_000], &[100_000], 1000, false);
        assert!(s.insufficient_funds);
        let s = summary(&[], &[1], 1000, false);
        assert!(s.insufficient_funds);
        assert_eq!(s.bytes, 0);
    }
}
