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

/// The rate the library builds every asset lock at, duffs per kB.
const ASSET_LOCK_FEE_PER_KB: u64 = platform_wallet::CORE_FEE_RATE_DUFFS_PER_KB;
/// A P2PKH input at its largest: the outpoint (36), the script's length
/// (1), a 72-byte DER signature with its hash type and push (74), a
/// compressed key with its push (34), the sequence (4).
const MAX_INPUT_BYTES: u64 = 149;
/// A P2PKH input as the builder counts it, its largest with a low `S`
/// (BIP 62), which every signature here has: a byte less.
const BUILT_INPUT_BYTES: u64 = 148;
/// An asset lock without its inputs and without change, as the builder sizes
/// it: version and type (4), the input count (1), the output count (1), the
/// burn output (34, more than its 11), the lock time (4), and the payload with
/// its length (37) for one credit output.
const ASSET_LOCK_BASE_BYTES: u64 = 81;
/// What the builder gives to the fee rather than return it: a rest below what
/// a change output costs to make (34 bytes) and to spend later (148).
const MAX_REST_BYTES: u64 = 34 + 148;
/// Every lock's signer refuses a build of more inputs.
use crate::platform::lock_inputs::MAX_INPUTS as MAX_LOCK_INPUTS;

const fn at_lock_rate(bytes: u64) -> u64 {
    bytes.saturating_mul(ASSET_LOCK_FEE_PER_KB).div_ceil(1000)
}

/// What one more input adds to a lock's fee. A coin worth no more than that
/// adds nothing to a lock: no funding takes it.
pub(crate) const LOCK_INPUT_FEE: u64 = at_lock_rate(MAX_INPUT_BYTES);

/// Whether a coin of `value` costs an asset lock as much as it brings: every
/// lock leaves it out, and so does what combines coins for one.
pub(crate) const fn costs_a_lock(value: u64) -> bool {
    value <= LOCK_INPUT_FEE
}

/// The fee of an asset lock that takes `inputs` coins whole, without change.
pub(crate) fn asset_lock_drain_fee(inputs: usize) -> u64 {
    let inputs = inputs.min(MAX_LOCK_INPUTS) as u64;
    at_lock_rate(ASSET_LOCK_BASE_BYTES + inputs * MAX_INPUT_BYTES)
}

/// What `inputs` coins must leave for the builder to make an asset lock of a
/// fixed amount without change: the fee it asks, not a duff more.
pub(crate) fn asset_lock_least_fee(inputs: usize) -> u64 {
    let inputs = inputs.min(MAX_LOCK_INPUTS) as u64;
    at_lock_rate(ASSET_LOCK_BASE_BYTES + inputs * BUILT_INPUT_BYTES)
}

/// The most an asset lock of a fixed amount from `inputs` coins costs: with a
/// change output, or with the rest the builder gives to the fee instead. From
/// none it names what one would cost, for a refusal.
pub(crate) fn asset_lock_fee_bound(inputs: usize) -> u64 {
    let rest = at_lock_rate(MAX_REST_BYTES).max(dust_threshold(CHANGE_SCRIPT_LEN));
    asset_lock_drain_fee(inputs.max(1)).saturating_add(rest)
}

/// How many of coins worth `values`, largest first, pay for an asset lock of
/// `duffs` and its fee: the fewest that do, all when they don't.
fn asset_lock_inputs(values: impl Iterator<Item = u64>, duffs: u64) -> usize {
    let (mut inputs, mut sum) = (0, 0u64);
    for value in values {
        inputs += 1;
        sum = sum.saturating_add(value);
        if sum >= duffs.saturating_add(asset_lock_least_fee(inputs)) {
            break;
        }
    }
    inputs
}

/// What an asset lock of an amount takes ([`asset_lock_coins`]).
#[derive(Debug)]
pub(crate) struct LockCoins {
    /// The fewest coins that pay it, the largest first; all when they don't.
    pub(crate) coins: Vec<(OutPoint, u64)>,
    /// The most it costs.
    pub(crate) fee: u64,
    /// Whether `coins` cover the amount and its fee.
    pub(crate) paid: bool,
}

impl LockCoins {
    /// How many coins it needs, when that is more than a lock may spend.
    pub(crate) fn too_many(&self) -> Option<usize> {
        let n = self.coins.len();
        (self.paid && n > MAX_LOCK_INPUTS).then_some(n)
    }
}

/// The coins an asset lock of `duffs` takes of `coins`. Left to itself, the
/// library's builder prefers coins that match the amount without change, and
/// would take many small ones where one large coin pays; no fewer coins than
/// these do, so it takes all of them.
///
/// It costs what they hold beyond `duffs` when that pays its fee and is less
/// than the bound: no lock costs more than its coins.
pub(crate) fn asset_lock_coins(coins: &[(OutPoint, u64)], duffs: u64) -> LockCoins {
    let mut coins = coins.to_vec();
    coins.sort_unstable_by_key(|(outpoint, value)| (std::cmp::Reverse(*value), *outpoint));
    coins.truncate(asset_lock_inputs(coins.iter().map(|c| c.1), duffs));
    let held = coins.iter().fold(0u64, |sum, c| sum.saturating_add(c.1));
    let paid = held >= duffs.saturating_add(asset_lock_least_fee(coins.len()));
    let bound = asset_lock_fee_bound(coins.len());
    let fee = if paid { bound.min(held - duffs) } else { bound };
    LockCoins { coins, fee, paid }
}

/// How many of coins worth `values` a lock of `duffs` takes
/// ([`asset_lock_coins`]).
pub(crate) fn asset_lock_count(values: &[u64], duffs: u64) -> usize {
    let mut values = values.to_vec();
    values.sort_unstable_by(|a, b| b.cmp(a));
    asset_lock_inputs(values.into_iter(), duffs)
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

    /// How many of coins worth `values` the library takes for an asset lock of
    /// `duffs`, and what that lock costs: its own builder's choice, nothing
    /// signed. `None` when they don't cover the lock and its fee.
    fn asset_lock_built(values: &[u64], duffs: u64) -> Option<(usize, u64)> {
        use dashcore::address::Payload;
        use dashcore::blockdata::transaction::special_transaction::TransactionPayload;
        use dashcore::blockdata::transaction::special_transaction::asset_lock::AssetLockPayload;
        use dashcore::{Address, Network, PubkeyHash, TxOut};
        use key_wallet::wallet::managed_wallet_info::transaction_builder::TransactionBuilder;
        const HEIGHT: u32 = 1;
        let to = Payload::PubkeyHash(PubkeyHash::from_byte_array([0; 20]));
        let to = Address::new(Network::Mainnet, to);
        let out = |value| TxOut {
            value,
            script_pubkey: to.script_pubkey(),
        };
        let coins = (0u32..).zip(values).map(|(vout, value)| {
            let outpoint = OutPoint {
                vout,
                ..OutPoint::null()
            };
            let mut coin = Utxo::new(outpoint, out(*value), to.clone(), HEIGHT, false);
            coin.is_confirmed = true;
            coin
        });
        let lock = AssetLockPayload::new(vec![out(duffs)]);
        TransactionBuilder::new()
            .set_fee_rate(FeeRate::new(ASSET_LOCK_FEE_PER_KB))
            .set_current_height(HEIGHT)
            .set_special_payload(TransactionPayload::AssetLockPayloadType(lock))
            .set_change_address(to.clone())
            .add_inputs(coins.collect::<Vec<_>>())
            .build_unsigned_reserved()
            .ok()
            .map(|(tx, fee, _)| (tx.input.len(), fee))
    }

    /// The quote of a lock of `duffs` from coins worth `values`, and how many
    /// it takes.
    fn quoted(values: &[u64], duffs: u64) -> (usize, u64) {
        let coins: Vec<_> = (coins(values).iter())
            .map(|c| (c.outpoint, c.value()))
            .collect();
        let lock = asset_lock_coins(&coins, duffs);
        (lock.coins.len(), lock.fee)
    }

    /// A lock pays what Dash Core v24.1 asks of any coin, the recommended rate.
    #[test]
    fn an_asset_lock_pays_the_recommended_rate() {
        assert_eq!(ASSET_LOCK_FEE_PER_KB, RECOMMENDED_FEE_PER_KB);
        assert_eq!(LOCK_INPUT_FEE, 14_900);
        // 81 bytes and 149 for each input; a rest of up to 18,200 duffs.
        assert_eq!(asset_lock_drain_fee(1), 23_000);
        assert_eq!(asset_lock_fee_bound(1), 23_000 + 18_200);
        assert_eq!(asset_lock_fee_bound(50), 753_100 + 18_200);
        // No lock takes more coins.
        assert_eq!(asset_lock_fee_bound(usize::MAX), asset_lock_fee_bound(50));
        assert!(asset_lock_fee_bound(usize::MAX) < MAX_TX_FEE);
    }

    /// The library's builder gives a rest to the fee up to what change costs,
    /// and returns one above it: the fee jumps there, and stays in the bound.
    #[test]
    fn a_lock_costs_no_more_than_its_bound_around_the_change_it_keeps() {
        const LOCK: u64 = 3_000_000;
        // One coin of 148 bytes, the builder's own size of an input.
        let bare = 8_100 + 14_800;
        for (rest, fee) in [
            (0, bare),
            (1, bare + 1),
            (18_199, bare + 18_199),
            (18_200, bare + 18_200),
            (18_201, bare + 3_400),
            (1_000_000, bare + 3_400),
        ] {
            let built = asset_lock_built(&[LOCK + bare + rest], LOCK);
            assert_eq!(built, Some((1, fee)), "a rest of {rest}");
            assert!(fee <= quoted(&[LOCK + bare + rest], LOCK).1);
        }
        assert_eq!(asset_lock_built(&[LOCK + bare - 1], LOCK), None, "short");
    }

    /// A lock of as many coins as one takes, with a rest at the jump.
    #[test]
    fn a_lock_of_fifty_coins_costs_no_more_than_its_bound() {
        let values = vec![1_000_000; MAX_LOCK_INPUTS];
        let bare = 8_100 + 50 * 14_800;
        for (rest, fee) in [(18_200, bare + 18_200), (18_201, bare + 3_400)] {
            let duffs = 50_000_000 - bare - rest;
            assert_eq!(asset_lock_built(&values, duffs), Some((50, fee)));
            assert!(fee <= quoted(&values, duffs).1);
        }
        assert_eq!(quoted(&values, 50_000_000), (50, 771_300));
    }

    /// The shown bound keeps a spare byte for each coin: a DER signature may be
    /// 72 bytes, and the builder counts the 71 of the longest with a low `S`. So
    /// the fee is at most what was shown, and coins are enough with what the
    /// builder asks.
    #[test]
    fn the_shown_bound_keeps_a_spare_byte_for_each_coin() {
        // Outpoint, script length, the signature with its hash type and push,
        // the key with its push, sequence.
        let input = |signature: u64| 36 + 1 + (signature + 1 + 1) + 34 + 4;
        assert_eq!(MAX_INPUT_BYTES, input(72));
        assert_eq!(BUILT_INPUT_BYTES, input(71));
        for inputs in [1, 2, MAX_LOCK_INPUTS] {
            let spare = asset_lock_drain_fee(inputs) - asset_lock_least_fee(inputs);
            assert_eq!(spare, at_lock_rate(inputs as u64));
        }
    }

    /// Coins that pay the amount and the fee without change are enough, and the
    /// quote is what they leave, never below that fee.
    #[test]
    fn a_lock_without_change_costs_what_its_coins_leave() {
        const LOCK: u64 = 3_000_000;
        assert_eq!(quoted(&[3_030_000], LOCK), (1, 30_000));
        assert_eq!(asset_lock_built(&[3_030_000], LOCK), Some((1, 30_000)));
        // Just enough, and one duff too little, for the builder alike.
        assert_eq!(quoted(&[3_022_900], LOCK), (1, 22_900));
        assert_eq!(asset_lock_built(&[3_022_900], LOCK), Some((1, 22_900)));
        assert_eq!(quoted(&[3_022_899], LOCK), (1, 41_200));
        assert_eq!(asset_lock_built(&[3_022_899], LOCK), None);
        // Up to the bound, and no further.
        assert_eq!(quoted(&[3_041_200], LOCK), (1, 41_200));
        assert_eq!(quoted(&[3_041_201], LOCK), (1, 41_200));
    }

    /// 50 of 51 coins pay, as the library finds: the limit counts what the lock
    /// takes, not what its bound would.
    #[test]
    fn a_lock_of_fifty_of_its_coins_is_within_the_limit() {
        let coins: Vec<_> = (coins(&[100_000; 51]).iter())
            .map(|c| (c.outpoint, c.value()))
            .collect();
        let lock = asset_lock_coins(&coins, 4_240_000);
        assert_eq!((lock.coins.len(), lock.fee), (50, 760_000));
        assert_eq!(lock.too_many(), None);
        assert_eq!(asset_lock_count(&[100_000; 51], 4_240_000), 50);
        assert_eq!(asset_lock_built(&[100_000; 50], 4_240_000).unwrap().0, 50);
        // 50 pay up to 4,251,900; one duff more needs the 51st.
        assert_eq!(asset_lock_coins(&coins, 4_251_900).too_many(), None);
        assert_eq!(asset_lock_built(&[100_000; 50], 4_251_900).unwrap().0, 50);
        assert_eq!(asset_lock_coins(&coins, 4_251_901).too_many(), Some(51));
        // Too little for the amount is no matter of their number.
        assert_eq!(asset_lock_coins(&coins, 5_100_000).too_many(), None);
    }

    /// Whatever the coins, the library takes all of those the quote counts and
    /// no lock costs more than the quote.
    #[test]
    fn a_quote_covers_the_lock_the_library_builds() {
        let mut seed = 7u64;
        let mut next = |below: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) % below
        };
        let mut most = 0;
        for _ in 0..400 {
            let mut values = Vec::new();
            for _ in 0..1 + next(45) {
                let most = 10u64.pow(5 + next(4) as u32);
                values.push(LOCK_INPUT_FEE + 1 + next(most));
            }
            let duffs = 1 + next(values.iter().sum());
            let (inputs, bound) = quoted(&values, duffs);
            values.sort_unstable_by(|a, b| b.cmp(a));
            values.truncate(inputs);
            let case = format!("{duffs} of {values:?}");
            let sum: u64 = values.iter().sum();
            if sum >= duffs + asset_lock_least_fee(inputs) {
                let (n, fee) = asset_lock_built(&values, duffs).expect(&case);
                assert_eq!(n, inputs, "{case}");
                assert!(fee <= bound, "{fee} > {bound}: {case}");
                most = most.max(n);
            } else {
                assert!(duffs + bound > sum, "{case}");
            }
        }
        assert!(most > 10, "{most}");
    }

    /// Many small coins that together match the amount without change don't
    /// stand in for the one coin that pays it: left to itself, the builder
    /// takes more than a lock may have.
    #[test]
    fn a_lock_takes_the_large_coin_and_not_a_hundred_small_ones() {
        let mut values = vec![1_000_000_000];
        values.extend((0..200u64).map(|i| 500_000 + i * 7_537));
        const LOCK: u64 = 120_000_000;
        let alone = asset_lock_built(&values, LOCK);
        assert!(alone.is_none_or(|(n, _)| n > MAX_LOCK_INPUTS), "{alone:?}");
        assert_eq!(quoted(&values, LOCK), (1, asset_lock_fee_bound(1)));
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
