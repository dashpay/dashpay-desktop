//! Coin selection and fee planning for a payment, as pure functions.
//!
//! The plan fixes the input set, every output amount, the change and the fee
//! before anything is reserved or signed. `prepare` then hands key-wallet's
//! `TransactionBuilder` exactly that input set plus the change as an explicit
//! output, which makes the builder reproduce the plan instead of re-deciding
//! it; the caller checks the built transaction
//! against the plan.
//!
//! Sizes follow key-wallet's builder estimate (`calculate_base_size`):
//! 8 bytes of version/type/locktime, 1 byte of input count, the output-count
//! varint, every output (`8 + varint(len) + script`), 148 bytes per P2PKH
//! input, and a budgeted change output, which the builder always counts
//! because `prepare` always sets a change address.
//!
//! Policy (dash-qt / Dash Core `CreateTransaction`):
//! - automatic selection uses key-wallet's branch-and-bound selector over the
//!   candidate set; coin control (`UseAll`) spends every chosen coin;
//! - change is kept only when it is above the dust threshold of its script
//!   (`3 × (output size + 148)`, 546 duffs for P2PKH); otherwise it goes to
//!   the fee;
//! - with "subtract fee from amount" the recipients that ticked it pay the
//!   size-based fee, split equally, the first of them paying the remainder;
//!   a dust remainder that cannot become change goes to the fee first, and
//!   they pay only the rest of it (Core's `to_reduce`);
//! - selection for a subtract-fee payment targets the amounts alone, because
//!   the fee comes out of them.

use std::collections::HashSet;

use dashcore::{OutPoint, ScriptBuf};
use key_wallet::Utxo;
use key_wallet::wallet::managed_wallet_info::coin_selection::{
    CoinSelector, SelectionError, SelectionStrategy,
};
use key_wallet::wallet::managed_wallet_info::fee::FeeRate;

/// Bytes key-wallet budgets for one signed P2PKH input.
pub(crate) const INPUT_SIZE: usize = 148;
/// key-wallet refuses transactions with more inputs (relay size cap).
pub(crate) const MAX_INPUTS: usize = 500;
/// Dash Core `MAX_MONEY`: 21 million DASH in duffs.
pub(crate) const MAX_MONEY: u64 = 21_000_000 * 100_000_000;

/// One recipient output of a plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlanOutput {
    pub script: ScriptBuf,
    pub amount: u64,
    pub subtract_fee: bool,
}

/// Which inputs a plan may use.
#[derive(Debug, Clone, Copy)]
pub(crate) enum InputChoice<'a> {
    /// Choose from these candidates (automatic coin selection).
    Select(&'a [Utxo]),
    /// Spend exactly these coins (coin control).
    UseAll(&'a [Utxo]),
}

/// When a plan makes a change output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChangeRule {
    /// Only change above this many duffs, and never dust: the rest is fee.
    Above(u64),
    /// Never: the remainder is fee from the start (a CoinJoin payment, or
    /// coins spent whole).
    Never,
}

impl ChangeRule {
    fn makes(self, change: u64, dust: u64) -> bool {
        match self {
            Self::Above(least) => change > dust.max(least),
            Self::Never => false,
        }
    }
}

/// A complete payment: inputs, outputs, change and fee.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Plan {
    /// The coins to spend, in selection order.
    pub inputs: Vec<Utxo>,
    /// Recipient amounts in recipient order, after any fee subtraction.
    pub amounts: Vec<u64>,
    /// Change output value; `None` when the remainder went to the fee.
    pub change: Option<u64>,
    /// What the transaction pays: inputs − outputs.
    pub fee: u64,
    /// The builder's size estimate of the transaction, in bytes.
    pub estimated_size: usize,
}

impl Plan {
    /// The coins to spend.
    pub fn coins(&self) -> HashSet<OutPoint> {
        self.inputs.iter().map(|u| u.outpoint).collect()
    }

    pub fn total_in(&self) -> u64 {
        self.inputs.iter().map(Utxo::value).sum()
    }

    pub fn total_sent(&self) -> u64 {
        self.amounts.iter().sum()
    }

    /// The fee beyond `rate` for the transaction's size: a dust remainder,
    /// and a CoinJoin payment's change (U-06b).
    pub fn left_over(&self, rate: FeeRate) -> u64 {
        fee_for(rate, self.estimated_size).map_or(0, |f| self.fee.saturating_sub(f))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum PlanError {
    /// The recipients alone need more than the candidates hold.
    #[error("amount exceeds the available {available}")]
    AmountExceedsBalance { available: u64 },
    /// The recipients fit, but not with the fee.
    #[error("amount with fee {fee} exceeds the available {available}")]
    AmountWithFeeExceedsBalance { fee: u64, available: u64 },
    /// A subtract-fee recipient would be left with dust or nothing.
    #[error("recipient {index} is too small to pay its share of the fee")]
    AmountTooSmallAfterFee { index: usize },
    /// More inputs than one standard transaction may carry.
    #[error("{count} inputs exceed the limit of {MAX_INPUTS}")]
    TooManyInputs { count: usize },
    /// An amount sum or a fee does not fit in 64 bits.
    #[error("amount or fee overflows")]
    Overflow,
}

/// Bitcoin compact-size length of `n`.
pub(crate) fn varint_size(n: usize) -> usize {
    match n {
        0..=0xFC => 1,
        0xFD..=0xFFFF => 3,
        0x1_0000..=0xFFFF_FFFF => 5,
        _ => 9,
    }
}

/// Serialized size of an output paying a script of `script_len` bytes.
pub(crate) fn output_size(script_len: usize) -> usize {
    8 + varint_size(script_len) + script_len
}

/// Dash Core's dust threshold for an output paying a script of
/// `script_len` bytes at the 3000 duff/kB dust relay fee.
pub(crate) fn dust_threshold(script_len: usize) -> u64 {
    3 * (output_size(script_len) as u64 + INPUT_SIZE as u64)
}

/// `rate × size`, rounded up, in duffs; `None` on overflow.
pub(crate) fn fee_for(rate: FeeRate, size: usize) -> Option<u64> {
    rate.as_sat_per_kb()
        .checked_mul(size as u64)
        .map(|v| v.div_ceil(1000))
}

/// Transaction size without inputs and without the change budget, for
/// `outputs` explicit outputs (script lengths). The output-count varint
/// still counts the budgeted change output, as the builder's does.
fn base_without_budget(outputs: &[usize]) -> usize {
    8 + 1 + varint_size(outputs.len() + 1) + outputs.iter().map(|l| output_size(*l)).sum::<usize>()
}

/// What [`plan`] computes for a fixed input set: the shapes with and
/// without a change output.
pub(crate) struct Shapes {
    /// Size with the change output as an explicit output.
    pub with_change: usize,
    /// Size with no change output.
    pub without_change: usize,
}

pub(crate) fn shapes(outputs: &[usize], change_len: usize, inputs: usize) -> Shapes {
    let mut with = outputs.to_vec();
    with.push(change_len);
    Shapes {
        with_change: base_without_budget(&with) + INPUT_SIZE * inputs,
        without_change: base_without_budget(outputs) + INPUT_SIZE * inputs,
    }
}

/// The fee at `rate` of a payment that spends `inputs` coins whole to
/// `outputs` (script lengths), with no change output; `None` on overflow.
pub(crate) fn whole_fee(rate: FeeRate, outputs: &[usize], inputs: usize) -> Option<u64> {
    fee_for(rate, base_without_budget(outputs) + INPUT_SIZE * inputs)
}

/// Plans a payment of `outputs` from `choice` at `rate`, with change to a
/// script of `change_len` bytes. `height` is the wallet's processed height
/// (coinbase maturity). Tests only: the engine plans with [`plan_with`].
#[cfg(test)]
pub(crate) fn plan(
    choice: InputChoice<'_>,
    outputs: &[PlanOutput],
    rate: FeeRate,
    change_len: usize,
    height: u32,
) -> Result<Plan, PlanError> {
    plan_with(
        choice,
        outputs,
        rate,
        change_len,
        height,
        ChangeRule::Above(0),
    )
}

/// Plans a payment. One that makes no change output ([`ChangeRule::Never`], a
/// CoinJoin payment) has its remainder as fee from the start, so with
/// subtract fee it pays the fee first and the recipients only what is left
/// of it (Dash Core's CoinJoin send page).
pub(crate) fn plan_with(
    choice: InputChoice<'_>,
    outputs: &[PlanOutput],
    rate: FeeRate,
    change_len: usize,
    height: u32,
    change_rule: ChangeRule,
) -> Result<Plan, PlanError> {
    let total_out = outputs
        .iter()
        .try_fold(0u64, |acc, o| acc.checked_add(o.amount))
        .ok_or(PlanError::Overflow)?;
    let subtract = outputs.iter().any(|o| o.subtract_fee);
    let lens: Vec<usize> = outputs.iter().map(|o| o.script.len()).collect();

    // A payment with no change output pays whatever is left over as fee:
    // first try the coins that pay the least fee, before branch-and-bound.
    let least = match choice {
        InputChoice::Select(candidates) if change_rule == ChangeRule::Never => {
            let spendable: Vec<&Utxo> = candidates
                .iter()
                .filter(|u| u.is_spendable(height))
                .collect();
            let base = base_without_budget(&lens);
            least_over(&spendable, total_out, subtract, |n| {
                fee_for(rate, base + INPUT_SIZE * n)
            })
        }
        _ => None,
    };
    // A subtract-fee recipient the chosen set leaves with dust may still be
    // paid from the set branch-and-bound picks.
    if let Some(found) = least {
        match use_all(
            found,
            outputs,
            &lens,
            total_out,
            rate,
            change_len,
            change_rule,
        ) {
            Err(PlanError::AmountTooSmallAfterFee { .. }) => {}
            planned => return planned,
        }
    }
    let inputs: Vec<Utxo> = match choice {
        InputChoice::UseAll(coins) => {
            let available = coins.iter().map(Utxo::value).sum::<u64>();
            if total_out > available {
                return Err(PlanError::AmountExceedsBalance { available });
            }
            coins.to_vec()
        }
        InputChoice::Select(candidates) => {
            let spendable: Vec<&Utxo> = candidates
                .iter()
                .filter(|u| u.is_spendable(height))
                .collect();
            let available = spendable.iter().map(|u| u.value()).sum::<u64>();
            if total_out > available {
                return Err(PlanError::AmountExceedsBalance { available });
            }
            // A subtract-fee payment needs only the amounts: the fee comes
            // out of them.
            let selection_rate = if subtract { FeeRate::new(0) } else { rate };
            // As key-wallet's builder calls the selector: the base budgets
            // the change output at its serialized size.
            let change_size = output_size(change_len);
            let base = base_without_budget(&lens) + change_size;
            let selected = CoinSelector::new(SelectionStrategy::BranchAndBound)
                .select_coins_with_size(
                    spendable.iter().copied(),
                    total_out,
                    selection_rate,
                    height,
                    base,
                    change_size,
                );
            match selected {
                Ok(selection) => selection.selected,
                Err(SelectionError::InsufficientFunds { .. })
                | Err(SelectionError::NoUtxosAvailable) => {
                    let all = shapes(&lens, change_len, spendable.len());
                    let fee = fee_for(rate, all.without_change).ok_or(PlanError::Overflow)?;
                    return Err(PlanError::AmountWithFeeExceedsBalance { fee, available });
                }
                Err(other) => {
                    // The remaining selector errors are not reachable for
                    // branch-and-bound; report them as a shortfall of the
                    // candidates rather than inventing a figure.
                    tracing::warn!(error = %other, "coin selection failed");
                    return Err(PlanError::AmountExceedsBalance { available });
                }
            }
        }
    };
    if inputs.len() > MAX_INPUTS {
        return Err(PlanError::TooManyInputs {
            count: inputs.len(),
        });
    }
    use_all(
        inputs,
        outputs,
        &lens,
        total_out,
        rate,
        change_len,
        change_rule,
    )
}

/// Nodes [`least_over`] visits before it settles for the best set found.
const LEAST_OVER_BUDGET: u32 = 100_000;

/// For a payment with no change output (a CoinJoin payment), whose left-over
/// is all fee: the candidates that cover `total_out` (and, without
/// `subtract`, the size fee `fee_of` input count) at the lowest fee paid,
/// fewer inputs on a tie. The fee paid is the left-over, or the size fee
/// when the left-over is smaller and the recipients pay the rest. Branch-and-
/// bound only accepts a surplus up to the cost of a change output, which a
/// set of denominations (1 duff per 0.001 Dash above the round amount)
/// rarely meets, and its fallback takes the largest coins. Equal values are
/// tried once per count. `None` when nothing covers it within the budget.
fn least_over(
    candidates: &[&Utxo],
    total_out: u64,
    subtract: bool,
    fee_of: impl Fn(usize) -> Option<u64>,
) -> Option<Vec<Utxo>> {
    struct Search<'a, F> {
        coins: Vec<&'a Utxo>,
        suffix: Vec<u64>,
        total_out: u64,
        subtract: bool,
        fee_of: F,
        budget: u32,
        picked: Vec<usize>,
        best: Option<(u64, Vec<usize>)>,
    }
    impl<F: Fn(usize) -> Option<u64>> Search<'_, F> {
        fn beaten(&self, cost: u64, inputs: usize) -> bool {
            self.best
                .as_ref()
                .is_some_and(|(c, b)| (*c, b.len()) <= (cost, inputs))
        }

        fn run(&mut self, i: usize, sum: u64) {
            if self.budget == 0 {
                return;
            }
            self.budget -= 1;
            let n = self.picked.len();
            let Some(fee) = (self.fee_of)(n) else { return };
            // Every further input adds to the size fee: nothing deeper can
            // pay less than this branch already must.
            if self.beaten(fee, n) {
                return;
            }
            let need = self
                .total_out
                .saturating_add(if self.subtract { 0 } else { fee });
            if n > 0 && sum >= need {
                let cost = (sum - self.total_out).max(fee);
                if !self.beaten(cost, n) {
                    self.best = Some((cost, self.picked.clone()));
                }
                return;
            }
            if i == self.coins.len()
                || n == MAX_INPUTS
                || sum.saturating_add(self.suffix[i]) < self.total_out
            {
                return;
            }
            let value = self.coins[i].value();
            self.picked.push(i);
            self.run(i + 1, sum.saturating_add(value));
            self.picked.pop();
            let mut next = i + 1;
            while next < self.coins.len() && self.coins[next].value() == value {
                next += 1;
            }
            self.run(next, sum);
        }
    }
    let mut coins = candidates.to_vec();
    coins.sort_by_key(|u| std::cmp::Reverse(u.value()));
    let mut suffix = vec![0u64; coins.len() + 1];
    for i in (0..coins.len()).rev() {
        suffix[i] = suffix[i + 1].saturating_add(coins[i].value());
    }
    let mut search = Search {
        coins,
        suffix,
        total_out,
        subtract,
        fee_of,
        budget: LEAST_OVER_BUDGET,
        picked: Vec::new(),
        best: None,
    };
    search.run(0, 0);
    let (_, picked) = search.best?;
    Some(
        picked
            .into_iter()
            .map(|i| search.coins[i].clone())
            .collect(),
    )
}

/// Plans spending every coin of `inputs`.
fn use_all(
    inputs: Vec<Utxo>,
    outputs: &[PlanOutput],
    lens: &[usize],
    total_out: u64,
    rate: FeeRate,
    change_len: usize,
    change_rule: ChangeRule,
) -> Result<Plan, PlanError> {
    let total_in = inputs
        .iter()
        .try_fold(0u64, |acc, u| acc.checked_add(u.value()))
        .ok_or(PlanError::Overflow)?;
    let s = shapes(lens, change_len, inputs.len());
    let fee_with = fee_for(rate, s.with_change).ok_or(PlanError::Overflow)?;
    let fee_without = fee_for(rate, s.without_change).ok_or(PlanError::Overflow)?;
    let dust = dust_threshold(change_len);
    let mut amounts: Vec<u64> = outputs.iter().map(|o| o.amount).collect();

    if !outputs.iter().any(|o| o.subtract_fee) {
        if let Some(change) = total_in
            .checked_sub(total_out)
            .and_then(|r| r.checked_sub(fee_with))
            .filter(|c| change_rule.makes(*c, dust))
        {
            return Ok(Plan {
                inputs,
                amounts,
                change: Some(change),
                fee: fee_with,
                estimated_size: s.with_change,
            });
        }
        if total_in < total_out.saturating_add(fee_without) {
            return Err(PlanError::AmountWithFeeExceedsBalance {
                fee: fee_without,
                available: total_in,
            });
        }
        return Ok(Plan {
            inputs,
            amounts,
            change: None,
            fee: total_in - total_out,
            estimated_size: s.without_change,
        });
    }

    // Subtract-fee: the recipients pay the size-based fee; whatever the
    // inputs hold beyond the amounts is change, or fee when it is dust.
    // A dust remainder already pays part of the fee, so the recipients pay
    // only the rest (Dash Core v24 wallet/spend.cpp:1073), never less than
    // nothing: a remainder above the fee stays fee, no amount is raised.
    let remainder = total_in
        .checked_sub(total_out)
        .ok_or(PlanError::AmountExceedsBalance {
            available: total_in,
        })?;
    let (fee_share, change, size) = if change_rule.makes(remainder, dust) {
        (fee_with, Some(remainder), s.with_change)
    } else {
        (
            fee_without.saturating_sub(remainder),
            None,
            s.without_change,
        )
    };
    let payers: Vec<usize> = outputs
        .iter()
        .enumerate()
        .filter(|(_, o)| o.subtract_fee)
        .map(|(i, _)| i)
        .collect();
    let count = payers.len() as u64;
    for (n, &i) in payers.iter().enumerate() {
        let mut share = fee_share / count;
        if n == 0 {
            share += fee_share % count;
        }
        let after = amounts[i]
            .checked_sub(share)
            .filter(|a| *a >= dust_threshold(lens[i]))
            .ok_or(PlanError::AmountTooSmallAfterFee { index: i })?;
        amounts[i] = after;
    }
    let fee = fee_share + change.map_or(remainder, |_| 0);
    Ok(Plan {
        inputs,
        amounts,
        change,
        fee,
        estimated_size: size,
    })
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use dashcore::address::Payload;
    use dashcore::{Address, Network, OutPoint, PubkeyHash, ScriptHash, TxOut, Txid};
    use key_wallet::wallet::managed_wallet_info::transaction_builder::TransactionBuilder;

    use super::*;

    fn p2pkh(seed: u8) -> Address {
        Address::new(
            Network::Regtest,
            Payload::PubkeyHash(PubkeyHash::from_byte_array([seed; 20])),
        )
    }

    fn coin(seed: u8, value: u64) -> Utxo {
        let address = p2pkh(seed);
        let mut u = Utxo::new(
            OutPoint::new(Txid::from_byte_array([seed; 32]), u32::from(seed)),
            TxOut {
                value,
                script_pubkey: address.script_pubkey(),
            },
            address,
            100,
            false,
        );
        u.is_confirmed = true;
        u
    }

    fn out(seed: u8, amount: u64, subtract_fee: bool) -> PlanOutput {
        PlanOutput {
            script: p2pkh(seed).script_pubkey(),
            amount,
            subtract_fee,
        }
    }

    const P2PKH: usize = 25;

    fn rate1() -> FeeRate {
        FeeRate::min()
    }

    /// Builds `plan` with key-wallet's builder exactly as `prepare` does
    /// (the plan's inputs seeded, change as an explicit output, a change
    /// address preset) and returns (input count, fee, outputs).
    fn rebuild(plan: &Plan, outputs: &[PlanOutput]) -> (usize, u64, Vec<u64>) {
        let change_address = p2pkh(0xCC);
        let mut builder = TransactionBuilder::new()
            .set_current_height(1000)
            .set_fee_rate(rate1())
            .set_selection_strategy(SelectionStrategy::SmallestFirst)
            .set_change_address(change_address.clone())
            .add_inputs(plan.inputs.clone());
        for (o, amount) in outputs.iter().zip(&plan.amounts) {
            let address = Address::from_script(&o.script, Network::Regtest).unwrap();
            builder = builder.add_output(&address, *amount);
        }
        if let Some(change) = plan.change {
            builder = builder.add_output(&change_address, change);
        }
        let (tx, fee, _) = builder.build_unsigned_reserved().unwrap();
        let mut values: Vec<u64> = tx.output.iter().map(|o| o.value).collect();
        values.sort_unstable();
        (tx.input.len(), fee, values)
    }

    fn expected_outputs(plan: &Plan) -> Vec<u64> {
        let mut v: Vec<u64> = plan.amounts.iter().copied().chain(plan.change).collect();
        v.sort_unstable();
        v
    }

    fn assert_builder_reproduces(plan: &Plan, outputs: &[PlanOutput]) {
        let (inputs, fee, values) = rebuild(plan, outputs);
        assert_eq!(
            inputs,
            plan.inputs.len(),
            "builder dropped inputs: {plan:?}"
        );
        assert_eq!(fee, plan.fee, "builder fee differs: {plan:?}");
        assert_eq!(
            values,
            expected_outputs(plan),
            "builder outputs differ: {plan:?}"
        );
        assert_eq!(
            plan.total_in(),
            plan.total_sent() + plan.change.unwrap_or(0) + plan.fee
        );
    }

    #[test]
    fn sizes_match_dash_qt_estimate() {
        // dash-qt: 148·inputs + 34·(outputs+1) + 10, minus 34 without change.
        let s = shapes(&[P2PKH], P2PKH, 2);
        assert_eq!(s.with_change, 148 * 2 + 34 * 2 + 10);
        assert_eq!(s.without_change, 148 * 2 + 34 + 10);
        assert_eq!(dust_threshold(P2PKH), 546);
        assert_eq!(dust_threshold(23), 540);
        assert_eq!(fee_for(rate1(), 226), Some(226));
        assert_eq!(fee_for(FeeRate::new(1500), 225), Some(338));
        assert_eq!(fee_for(FeeRate::new(u64::MAX), 2), None);
    }

    #[test]
    fn automatic_selection_with_change_matches_the_builder() {
        let coins = [coin(1, 50_000_000), coin(2, 20_000_000), coin(3, 7_000_000)];
        let outputs = [out(9, 30_000_000, false)];
        let p = plan(InputChoice::Select(&coins), &outputs, rate1(), P2PKH, 1000).unwrap();
        assert_eq!(p.inputs.len(), 1);
        assert_eq!(p.inputs[0].value(), 50_000_000);
        assert_eq!(p.fee, 226);
        assert_eq!(p.change, Some(50_000_000 - 30_000_000 - 226));
        assert_builder_reproduces(&p, &outputs);
    }

    /// Automatic selection picks what key-wallet's builder picks from the
    /// same candidates (the builder in its plain mode, change address set).
    #[test]
    fn automatic_selection_matches_the_builders_own_selection() {
        let values = [
            7_000_000, 1_234_567, 99_999, 50_000_000, 3_000_000, 2_999_810, 640, 12_345_678,
            800_000,
        ];
        let coins: Vec<Utxo> = values
            .iter()
            .enumerate()
            .map(|(i, v)| coin(i as u8 + 1, *v))
            .collect();
        // Fixed targets, plus every target in the last 800 duffs below two
        // coin values, where the fee estimate decides change and inputs.
        let mut targets = vec![
            600_000, 1_000_000, 2_999_000, 9_000_000, 20_000_000, 60_000_000,
        ];
        targets.extend((3_000_000 - 800..3_000_000).step_by(3));
        targets.extend((7_000_000 - 800..7_000_000).step_by(7));
        for target in targets {
            for rate in [FeeRate::new(1000), FeeRate::new(3333)] {
                let outputs = [out(0xEE, target, false)];
                let p = plan(InputChoice::Select(&coins), &outputs, rate, P2PKH, 1000).unwrap();
                let (tx, fee, _) = TransactionBuilder::new()
                    .set_current_height(1000)
                    .set_fee_rate(rate)
                    .set_change_address(p2pkh(0xCC))
                    .add_inputs(coins.clone())
                    .add_output(&p2pkh(0xEE), target)
                    .build_unsigned_reserved()
                    .unwrap();
                let mut want: Vec<OutPoint> = tx.input.iter().map(|i| i.previous_output).collect();
                let mut got: Vec<OutPoint> = p.inputs.iter().map(|u| u.outpoint).collect();
                want.sort();
                got.sort();
                assert_eq!(got, want, "target {target} rate {rate:?}");
                assert_eq!(p.fee, fee, "target {target} rate {rate:?}");
            }
        }
    }

    #[test]
    fn automatic_selection_takes_an_exact_match_without_change() {
        // 20_000_000 covers 19_999_808 + the 192-duff no-change fee exactly.
        let coins = [coin(1, 50_000_000), coin(2, 20_000_000)];
        let outputs = [out(9, 19_999_808, false)];
        let p = plan(InputChoice::Select(&coins), &outputs, rate1(), P2PKH, 1000).unwrap();
        assert_eq!(p.inputs.len(), 1);
        assert_eq!(p.inputs[0].value(), 20_000_000);
        assert_eq!(p.change, None);
        assert_eq!(p.fee, 192);
        assert_builder_reproduces(&p, &outputs);
    }

    #[test]
    fn coin_control_spends_every_chosen_coin() {
        let coins = [coin(1, 50_000_000), coin(2, 20_000_000), coin(3, 7_000_000)];
        let outputs = [out(9, 1_000_000, false), out(8, 2_000_000, false)];
        let p = plan(InputChoice::UseAll(&coins), &outputs, rate1(), P2PKH, 1000).unwrap();
        assert_eq!(p.inputs.len(), 3);
        let size = 148 * 3 + 34 * 3 + 10;
        assert_eq!(p.estimated_size, size);
        assert_eq!(p.fee, size as u64);
        assert_eq!(p.change, Some(77_000_000 - 3_000_000 - size as u64));
        assert_builder_reproduces(&p, &outputs);
    }

    #[test]
    fn dust_change_goes_to_the_fee() {
        let coins = [coin(1, 1_000_000)];
        // 1_000_000 − 999_000 − 226 = 774 > 546 keeps change; 999_400 leaves
        // 374, which is dust.
        let outputs = [out(9, 999_400, false)];
        let p = plan(InputChoice::UseAll(&coins), &outputs, rate1(), P2PKH, 1000).unwrap();
        assert_eq!(p.change, None);
        assert_eq!(p.fee, 600);
        assert_builder_reproduces(&p, &outputs);
    }

    #[test]
    fn custom_fee_rate_and_p2sh_change() {
        let coins = [coin(1, 5_000_000), coin(2, 6_000_000)];
        let outputs = [out(9, 8_000_000, false)];
        let rate = FeeRate::new(5_000);
        let p = plan(InputChoice::UseAll(&coins), &outputs, rate, 23, 1000).unwrap();
        // 148·2 + 34 + 32 + 10 = 372 bytes at 5 duff/byte.
        assert_eq!(p.estimated_size, 372);
        assert_eq!(p.fee, 1_860);
        assert_eq!(p.change, Some(11_000_000 - 8_000_000 - 1_860));
    }

    #[test]
    fn subtract_fee_splits_the_fee_and_keeps_change() {
        let coins = [coin(1, 50_000_000)];
        let outputs = [
            out(9, 10_000_001, true),
            out(8, 5_000_000, true),
            out(7, 1_000_000, false),
        ];
        let p = plan(InputChoice::Select(&coins), &outputs, rate1(), P2PKH, 1000).unwrap();
        let size = 148 + 34 * 4 + 10;
        assert_eq!(p.fee, size as u64);
        // 294 / 2 = 147 each; the first payer takes the odd duff.
        let share = size as u64 / 2;
        assert_eq!(
            p.amounts,
            vec![
                10_000_001 - share - (size as u64 % 2),
                5_000_000 - share,
                1_000_000
            ]
        );
        assert_eq!(p.change, Some(50_000_000 - 16_000_001));
        assert_builder_reproduces(&p, &outputs);
    }

    #[test]
    fn subtract_fee_can_spend_the_whole_balance() {
        let coins = [coin(1, 3_000_000), coin(2, 2_000_000), coin(3, 1_000_000)];
        let outputs = [out(9, 6_000_000, true)];
        let p = plan(InputChoice::Select(&coins), &outputs, rate1(), P2PKH, 1000).unwrap();
        assert_eq!(p.inputs.len(), 3);
        let size = (148 * 3 + 34 + 10) as u64;
        assert_eq!(p.change, None);
        assert_eq!(p.fee, size);
        assert_eq!(p.amounts, vec![6_000_000 - size]);
        assert_builder_reproduces(&p, &outputs);
    }

    #[test]
    fn subtract_fee_rejects_a_recipient_left_with_dust() {
        let coins = [coin(1, 3_000_000)];
        let outputs = [out(9, 700, true), out(8, 1_000_000, false)];
        let r = plan(InputChoice::Select(&coins), &outputs, rate1(), P2PKH, 1000);
        assert_eq!(r, Err(PlanError::AmountTooSmallAfterFee { index: 0 }));
    }

    /// Core (spend.cpp:1073): with no change, the surplus over the amounts
    /// already counts toward the fee, so the payers bear only the rest.
    /// Re-smoke 2: one 0.100001 coin paying 0.1 sent 0.09999808 + 292.
    #[test]
    fn subtract_fee_counts_a_dust_surplus_toward_the_fee() {
        let coins = [coin(1, 10_000_100), coin(2, 10_000_100)];
        let outputs = [out(9, 10_000_000, true)];
        let p = plan(InputChoice::Select(&coins), &outputs, rate1(), P2PKH, 1000).unwrap();
        assert_eq!(p.inputs.len(), 1);
        assert_eq!(
            (p.amounts.clone(), p.change, p.fee),
            (vec![9_999_908], None, 192)
        );
        assert_builder_reproduces(&p, &outputs);
    }

    /// A surplus above the size fee is all fee: no payer is reduced, and
    /// none is raised above its amount.
    #[test]
    fn subtract_fee_surplus_above_the_fee_reduces_nobody() {
        let coins = [coin(1, 1_000_000)];
        let outputs = [out(9, 999_700, true)];
        let p = plan(InputChoice::UseAll(&coins), &outputs, rate1(), P2PKH, 1000).unwrap();
        assert_eq!(
            (p.amounts.clone(), p.change, p.fee),
            (vec![999_700], None, 300)
        );
        assert_builder_reproduces(&p, &outputs);
    }

    #[test]
    fn subtract_fee_payers_split_only_the_reduced_fee() {
        // 226-byte fee less a 101-duff surplus: 125, the first payer takes
        // the odd duff.
        let coins = [coin(1, 10_000_101)];
        let outputs = [out(9, 5_000_000, true), out(8, 5_000_000, true)];
        let p = plan(InputChoice::UseAll(&coins), &outputs, rate1(), P2PKH, 1000).unwrap();
        assert_eq!(
            (p.amounts.clone(), p.change, p.fee),
            (vec![4_999_937, 4_999_938], None, 226)
        );
        assert_builder_reproduces(&p, &outputs);
    }

    #[test]
    fn subtract_fee_checks_dust_after_the_reduced_fee() {
        // 226-byte fee less a 50-duff surplus: the payer pays 176.
        let pay = |amount: u64| {
            let coins = [coin(1, amount + 1_000_050)];
            let outputs = [out(9, amount, true), out(8, 1_000_000, false)];
            plan(InputChoice::UseAll(&coins), &outputs, rate1(), P2PKH, 1000)
        };
        assert_eq!(pay(722).unwrap().amounts, vec![546, 1_000_000]);
        assert_eq!(
            pay(721),
            Err(PlanError::AmountTooSmallAfterFee { index: 0 })
        );
    }

    /// Re-smoke 2 §3c: two fully mixed 0.100001 coins paying 0.1. Core
    /// refuses it too (coinselection.cpp:467-472); with subtract fee one
    /// coin pays it.
    #[test]
    fn fully_mixed_without_subtract_fee_is_an_absurd_fee() {
        let coins = [coin(1, 10_000_100), coin(2, 10_000_100)];
        let mixed = |subtract| {
            let outputs = [out(9, 10_000_000, subtract)];
            let p = plan(InputChoice::Select(&coins), &outputs, rate1(), P2PKH, 1000).unwrap();
            super::super::finish(p, true, P2PKH)
        };
        assert_eq!(
            mixed(false).unwrap_err().to_string(),
            super::super::SendFailure::AbsurdFee { fee: 10_000_200 }.to_string()
        );
        let p = mixed(true).unwrap();
        assert_eq!(
            (p.inputs.len(), p.amounts, p.fee),
            (1, vec![9_999_908], 192)
        );
    }

    /// #1737: a mixed payment takes the denominations that leave the least
    /// to fees (1.00001 + 0.100001 for 1.1), not the largest coins.
    #[test]
    fn a_mixed_payment_takes_the_denominations_closest_to_the_amount() {
        const ONE: u64 = 100_001_000;
        const TENTH: u64 = 10_000_100;
        let coins = [
            coin(1, ONE),
            coin(2, ONE),
            coin(3, TENTH),
            coin(4, TENTH),
            coin(5, TENTH),
            coin(6, TENTH),
        ];
        let mixed = |amount, subtract| {
            let p = plan_with(
                InputChoice::Select(&coins),
                &[out(9, amount, subtract)],
                rate1(),
                P2PKH,
                1000,
                ChangeRule::Never,
            )
            .unwrap();
            let mut values: Vec<u64> = p.inputs.iter().map(Utxo::value).collect();
            values.sort_unstable();
            (values, super::super::finish(p, true, P2PKH).unwrap())
        };
        for (amount, inputs) in [
            (110_000_000, vec![TENTH, ONE]),
            (120_000_000, vec![TENTH, TENTH, ONE]),
            (39_999_000, vec![TENTH; 4]),
        ] {
            let (values, plan) = mixed(amount, false);
            assert_eq!(values, inputs, "{amount}");
            assert_eq!(plan.change, None);
            assert!(
                plan.left_over(rate1()) < 2_000,
                "{amount}: {}",
                plan.left_over(rate1())
            );
        }
        let (values, plan) = mixed(110_000_000, true);
        assert_eq!(values, vec![TENTH, ONE]);
        assert_eq!(plan.amounts, vec![110_000_000]);
        // Subtract fee: the set that leaves the recipient the most, not the
        // one whose left-over is below its size fee.
        let ten = [coin(1, ONE)]
            .into_iter()
            .chain((10..20).map(|seed| coin(seed, TENTH)))
            .collect::<Vec<_>>();
        let pay = |outputs: &[PlanOutput]| {
            plan_with(
                InputChoice::Select(&ten),
                outputs,
                rate1(),
                P2PKH,
                1000,
                ChangeRule::Never,
            )
        };
        let whole = pay(&[out(9, 100_000_000, true)]).unwrap();
        assert_eq!(whole.inputs.len(), 1);
        assert_eq!(whole.amounts, vec![100_000_000]);
        assert_eq!(whole.fee, 1_000);
        // A subtract-fee recipient whose share the left-over covers is paid
        // in full, not refused for dust.
        let split = pay(&[out(9, 100_000_000, false), out(8, 700, true)]).unwrap();
        assert_eq!(split.inputs.len(), 1);
        assert_eq!(split.amounts, vec![100_000_000, 700]);
        // A normal payment still selects as before.
        let normal = plan_with(
            InputChoice::Select(&coins),
            &[out(9, 110_000_000, false)],
            rate1(),
            P2PKH,
            1000,
            ChangeRule::Above(0),
        )
        .unwrap();
        assert!(normal.change.is_some() || normal.left_over(rate1()) < 546);
    }

    /// A payment another balance funded brings its fee's room with it: what
    /// the fee leaves of it is no coin of its own, and a small coin already
    /// there is not spent with the one moved in.
    #[test]
    fn small_change_goes_to_the_fee_up_to_the_limit() {
        const AMOUNT: u64 = 18_549_900;
        let pay = |coins: &[Utxo], least| {
            plan_with(
                InputChoice::Select(coins),
                &[out(9, AMOUNT, false)],
                rate1(),
                P2PKH,
                1000,
                ChangeRule::Above(least),
            )
            .unwrap()
        };
        let moved = [coin(1, AMOUNT + 2_000)];
        let kept = pay(&moved, 0);
        assert_eq!((kept.change, kept.fee), (Some(1_774), 226));
        let absorbed = pay(&moved, 10_000);
        assert_eq!((absorbed.change, absorbed.fee), (None, 2_000));
        assert_eq!(absorbed.amounts, vec![AMOUNT]);
        assert_eq!(absorbed.left_over(rate1()), 2_000 - 192);

        let at = pay(&[coin(1, AMOUNT + 226 + 10_000)], 10_000);
        assert_eq!((at.change, at.fee), (None, 10_226));
        let above = pay(&[coin(1, AMOUNT + 226 + 10_001)], 10_000);
        assert_eq!((above.change, above.fee), (Some(10_001), 226));

        let with_dust = pay(&[coin(2, 1_774), moved[0].clone()], 10_000);
        assert_eq!(with_dust.inputs, moved);
        assert_eq!((with_dust.change, with_dust.fee), (None, 2_000));
    }

    /// U-06b: a mixed payment's change and its output's fee are the fee
    /// beyond the rate; an exact payment and a normal one leave none.
    #[test]
    fn the_left_over_is_the_fee_beyond_the_rate() {
        const NO_CHANGE: u64 = 148 * 2 + 34 + 10;
        let coins = [coin(1, 1_000_010), coin(2, 1_000_010)];
        let finished = |amount, subtract, coinjoin| {
            let p = plan_with(
                InputChoice::UseAll(&coins),
                &[out(9, amount, subtract)],
                rate1(),
                P2PKH,
                1000,
                if coinjoin {
                    ChangeRule::Never
                } else {
                    ChangeRule::Above(0)
                },
            )
            .unwrap();
            super::super::finish(p, coinjoin, P2PKH).unwrap()
        };
        let normal = finished(1_500_000, false, false);
        let change = normal.change.unwrap();
        assert_eq!(normal.left_over(rate1()), 0);
        let mixed = finished(1_500_000, false, true);
        assert_eq!(mixed.change, None);
        assert_eq!(mixed.left_over(rate1()), change + 34);
        assert_eq!(mixed.fee, mixed.left_over(rate1()) + NO_CHANGE);
        let exact = finished(2_000_020 - NO_CHANGE, false, true);
        assert_eq!((exact.change, exact.left_over(rate1())), (None, 0));
        // A dust remainder is fee beyond the rate, with or without subtract fee.
        let dust = finished(2_000_020 - NO_CHANGE - 100, false, false);
        assert_eq!((dust.change, dust.left_over(rate1())), (None, 100));
        let dust_subtract = finished(2_000_020 - 400, true, false);
        assert_eq!(
            (dust_subtract.change, dust_subtract.left_over(rate1())),
            (None, 400 - NO_CHANGE)
        );
        // Subtract fee from mixed coins: the remainder pays the fee first,
        // so the payee is charged nothing here and no change output is
        // priced (#464); the left-over is the same as without subtract fee.
        let mixed_subtract = finished(1_500_000, true, true);
        assert_eq!(mixed_subtract.amounts, vec![1_500_000]);
        assert_eq!(mixed_subtract.fee, 500_020);
        assert_eq!(mixed_subtract.left_over(rate1()), change + 34);
        // A remainder short of the fee: the payee pays only the rest of it.
        let short = finished(2_000_020 - 100, true, true);
        assert_eq!(short.amounts, vec![2_000_020 - 100 - (NO_CHANGE - 100)]);
        assert_eq!(short.fee, NO_CHANGE);
        // Subtract fee with change kept leaves none.
        assert_eq!(finished(1_500_000, true, false).left_over(rate1()), 0);
    }

    #[test]
    fn shortfalls_name_the_available_amount_and_fee() {
        let coins = [coin(1, 1_000_000), coin(2, 500_000)];
        let r = plan(
            InputChoice::Select(&coins),
            &[out(9, 2_000_000, false)],
            rate1(),
            P2PKH,
            1000,
        );
        assert_eq!(
            r,
            Err(PlanError::AmountExceedsBalance {
                available: 1_500_000
            })
        );
        let r = plan(
            InputChoice::Select(&coins),
            &[out(9, 1_499_900, false)],
            rate1(),
            P2PKH,
            1000,
        );
        assert_eq!(
            r,
            Err(PlanError::AmountWithFeeExceedsBalance {
                fee: (148 * 2 + 34 + 10) as u64,
                available: 1_500_000
            })
        );
        let r = plan(
            InputChoice::UseAll(&coins[..1]),
            &[out(9, 999_900, false)],
            rate1(),
            P2PKH,
            1000,
        );
        assert_eq!(
            r,
            Err(PlanError::AmountWithFeeExceedsBalance {
                fee: 192,
                available: 1_000_000
            })
        );
    }

    #[test]
    fn immature_coinbase_is_not_selected() {
        let mut young = coin(1, 50_000_000);
        young.is_coinbase = true;
        young.height = 950;
        let coins = [young, coin(2, 1_000_000)];
        let r = plan(
            InputChoice::Select(&coins),
            &[out(9, 2_000_000, false)],
            rate1(),
            P2PKH,
            1000,
        );
        assert_eq!(
            r,
            Err(PlanError::AmountExceedsBalance {
                available: 1_000_000
            })
        );
    }

    #[test]
    fn p2sh_recipient_dust_threshold() {
        let script = Address::new(
            Network::Regtest,
            Payload::ScriptHash(ScriptHash::from_byte_array([7; 20])),
        )
        .script_pubkey();
        assert_eq!(script.len(), 23);
        assert_eq!(dust_threshold(script.len()), 540);
        let _ = Address::from_str("yQWsoTNJq59DqBg4Z2Qup3k3qchPaWz29n").unwrap();
    }
}
