//! A registration paid from the wallet's Platform addresses (C-funding
//! F8, F9): the inputs an identity create from addresses signs at, input 0
//! keeping the fee reserve unclaimed (C-routes §0 "Fee on input 0"), and
//! the identity those inputs and nonces give. Not part of the facade.

use std::collections::{BTreeMap, BTreeSet};

use dpp::address_funds::PlatformAddress;
use dpp::version::PlatformVersion;
use platform_wallet::PlatformWallet;

use super::credits::WithdrawAmount;
use super::errors::{CreditsError, PlatformError};
use super::input0::{self, Input0Plan, Input0Refused, Input0Rules};
use super::platform_moves::{self, MoveNet};
use crate::{DashNetwork, NetworkSession, WalletId};

/// The flag of a registration from the Platform addresses: off on mainnet
/// until its funds ruling, on for every test network.
pub(crate) const FEATURE: &str = "platform_registration";

/// `platform.feature_off{feature: FEATURE}` on mainnet.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn refuse_on_mainnet(network: &DashNetwork) -> Result<(), PlatformError> {
    match network {
        DashNetwork::Mainnet => Err(PlatformError::FeatureOff {
            feature: FEATURE.into(),
        }),
        _ => Ok(()),
    }
}

/// `platform.feature_off{feature: FEATURE}` when disabled for `session`.
pub(crate) fn require_enabled(session: &NetworkSession) -> Result<(), PlatformError> {
    if !session.feature_enabled(crate::ExperimentalFeature::PlatformRegistration) {
        return Err(PlatformError::FeatureOff {
            feature: FEATURE.into(),
        });
    }
    Ok(())
}

/// `platform.feature_off{feature: FEATURE}` when disabled on `lib`.
pub(crate) fn require_enabled_lib(
    lib: &impl super::registration_flow::RegistrationLib,
) -> Result<(), PlatformError> {
    if !lib.feature_enabled(crate::ExperimentalFeature::PlatformRegistration) {
        return Err(PlatformError::FeatureOff {
            feature: FEATURE.into(),
        });
    }
    Ok(())
}

/// What input 0 keeps for the create's fee, as a multiple of dpp's minimum
/// (the top-up's band, C-routes C3-3).
pub(crate) const REGISTER_FEE_BAND: u64 = 3;

/// A planned registration from the Platform addresses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RegisterPlan {
    /// Each input's nonce to sign at (Platform's + 1) and its claim, input 0
    /// first.
    pub(crate) inputs: BTreeMap<PlatformAddress, (u32, u64)>,
    /// What the identity receives: the claims' sum, with no change output.
    pub(crate) funding_credits: u64,
    /// dpp's minimum fee for these inputs and keys.
    pub(crate) fee_credits: u64,
    /// What the grant covers for the fee (#2276): [`register_metered`] of
    /// these inputs and keys. Platform takes only the fee it meters, from
    /// what input 0 keeps when the create executes. Input 0 keeps
    /// [`register_keep`] of these inputs unclaimed, at least this.
    pub(crate) fee_reserve_credits: u64,
}

impl RegisterPlan {
    /// The planned debit, which sizes the grant: the funding and the fee
    /// bound, all the create can take while the bound holds.
    pub(crate) fn debit_credits(&self) -> u64 {
        self.funding_credits
            .saturating_add(self.fee_reserve_credits)
    }
}

/// dpp's `calculate_min_required_fee` of an identity create from `inputs`
/// addresses creating `keys` keys, with no output.
pub(crate) fn register_fee(version: &PlatformVersion, inputs: usize, keys: usize) -> u64 {
    let fees = &version.fee_version.state_transition_min_fees;
    (fees.identity_create_base_cost)
        .saturating_add(
            fees.address_funds_transfer_input_cost
                .saturating_mul(inputs as u64),
        )
        .saturating_add(
            fees.identity_key_in_creation_cost
                .saturating_mul(keys as u64),
        )
}

/// A bound on the fee Platform meters for an identity create from
/// `inputs` addresses creating `keys` keys, with no output
/// ([`super::credit_costs::create_metered_bound`]), never below dpp's
/// minimum.
pub(crate) fn register_metered(version: &PlatformVersion, inputs: usize, keys: usize) -> u64 {
    let bound = super::credit_costs::create_metered_bound(version, keys);
    super::credit_costs::metered_for(bound, inputs).max(register_fee(version, inputs, keys))
}

/// What input 0 keeps unclaimed for the create's fee: [`REGISTER_FEE_BAND`]
/// times dpp's minimum, and at least [`register_metered`], as the band
/// alone is below what Platform meters.
pub(crate) fn register_keep(version: &PlatformVersion, inputs: usize, keys: usize) -> u64 {
    (register_fee(version, inputs, keys).saturating_mul(REGISTER_FEE_BAND))
        .max(register_metered(version, inputs, keys))
}

/// The least an identity created from addresses receives.
pub(crate) fn min_funding(version: &PlatformVersion) -> u64 {
    (version.dpp.state_transitions.address_funds).min_identity_funding_amount
}

/// The input-0 plan of an identity receiving `funding` over the proved
/// `balances`, input 0 keeping [`register_keep`] for exactly the inputs
/// the plan takes; with its fee estimate. Refused, before anything is
/// written, when no plan meets dpp's input and funding minimums.
fn register_inputs(
    balances: &BTreeMap<PlatformAddress, u64>,
    funding: u64,
    keys: usize,
    version: &PlatformVersion,
) -> Result<(Input0Plan, u64), PlatformError> {
    let funds = &version.dpp.state_transitions;
    let min_input = funds.address_funds.min_input_amount;
    let amount = WithdrawAmount::Credits { credits: funding };
    let mut rules = Input0Rules {
        reserve: 0,
        min_input,
        max_inputs: funds.max_address_inputs as usize,
        min_claim_0: min_input,
        min_total: min_funding(version),
        exact: false,
    };
    let total = balances.values().copied().fold(0, u64::saturating_add);
    let mut candidates = balances.clone();
    let mut tried = BTreeSet::new();
    let mut inputs = 1;
    let walked = loop {
        rules.reserve = register_keep(version, inputs, keys);
        let planned = input0::plan(&candidates, amount, &rules).map_err(|r| match r {
            Input0Refused::Short { needed, available } => {
                PlatformError::InsufficientCredits { needed, available }
            }
            Input0Refused::ClaimBelow { min } => PlatformError::InsufficientCredits {
                needed: min.saturating_add(rules.reserve),
                available: (candidates.values().copied())
                    .find(|c| *c > rules.reserve)
                    .unwrap_or(0),
            },
            Input0Refused::TotalBelow { min } => PlatformError::InsufficientCredits {
                needed: min.saturating_add(rules.reserve),
                available: total,
            },
        });
        let planned = match planned {
            Ok(planned) => planned,
            Err(e) => break Err(e),
        };
        let taken = planned.inputs.len();
        if taken == inputs {
            break Ok((planned, register_fee(version, taken, keys)));
        }
        // The reserve is for the inputs the plan takes. One sized
        // for more left the addresses before input 0 out: plan again for
        // fewer without them, so input 0 stays the same address.
        if taken < inputs {
            let (first, _) = planned.input_0();
            candidates.retain(|a, _| *a >= first);
        }
        if !tried.insert((inputs, candidates.len())) {
            break Err(PlatformError::InsufficientCredits {
                needed: funding.saturating_add(rules.reserve),
                available: total,
            });
        }
        inputs = taken;
    };
    if walked.is_ok() {
        return walked;
    }
    // The walk follows one input 0 and one count; before refusing, any
    // count the band allows and any input 0 that pays with exactly that
    // count's reserve, fewest inputs first.
    for inputs in 1..=rules.max_inputs {
        rules.reserve = register_keep(version, inputs, keys);
        for first in balances.keys() {
            let from: BTreeMap<_, _> = (balances.range(*first..)).map(|(a, c)| (*a, *c)).collect();
            match input0::plan(&from, amount, &rules) {
                Ok(planned) if planned.inputs.len() == inputs => {
                    return Ok((planned, register_fee(version, inputs, keys)));
                }
                _ => {}
            }
        }
    }
    walked
}

/// The plan of a registration whose identity receives at least `funding`
/// and creates `keys` keys, over the proved `balances` and stored `nonces`.
pub(crate) fn register_plan(
    (balances, nonces): (
        &BTreeMap<PlatformAddress, u64>,
        &BTreeMap<PlatformAddress, u32>,
    ),
    funding: u64,
    keys: usize,
    version: &PlatformVersion,
) -> Result<RegisterPlan, PlatformError> {
    let funding = funding.max(min_funding(version));
    // An address at the last nonce can sign nothing more.
    let usable: BTreeMap<_, _> = (balances.iter())
        .filter(|(a, _)| nonces.get(*a) != Some(&u32::MAX))
        .map(|(a, c)| (*a, *c))
        .collect();
    let (planned, fee_credits) = register_inputs(&usable, funding, keys, version)?;
    let fee_reserve_credits = register_metered(version, planned.inputs.len(), keys);
    let inputs: BTreeMap<_, _> = (planned.inputs.into_iter())
        .map(|(address, credits)| {
            let nonce = nonces.get(&address).ok_or(PlatformError::Unavailable)?;
            let next = nonce.checked_add(1).ok_or(PlatformError::Unavailable)?;
            Ok((address, (next, credits)))
        })
        .collect::<Result<_, PlatformError>>()?;
    let funding_credits = inputs
        .values()
        .map(|(_, c)| *c)
        .fold(0, u64::saturating_add);
    Ok(RegisterPlan {
        inputs,
        funding_credits,
        fee_credits,
        fee_reserve_credits,
    })
}

/// [`register_plan`] for the registration keys from one proved read of the
/// addresses under rule 5 (C-funding F9). Refused while any move of the
/// wallet may still execute (`credits.move_pending`): a registration signs
/// no other record's terms.
pub(crate) async fn register_quote(
    net: &impl MoveNet,
    session: &NetworkSession,
    wallet: &PlatformWallet,
    wallet_id: WalletId,
    funding: u64,
) -> Result<RegisterPlan, CreditsError> {
    let version = net.sends_version().await;
    platform_moves::sends_active(version)?;
    let read = platform_moves::proved_read(net, session, wallet, wallet_id).await?;
    let keys = super::keys_policy::registration_specs().len();
    Ok(register_plan(
        (&read.balances, &read.nonces),
        funding,
        keys,
        version,
    )?)
}

#[cfg(test)]
#[path = "registration_platform_tests.rs"]
mod tests;
