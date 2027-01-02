//! Core Max (ROUTE-05; C-routes D-C2): a shield or an "Add from Dash
//! wallet" of every final coin of the funding accounts the library's pooled
//! lock funds from (BIP44 and BIP32 account 0, and every DashPay receiving
//! account, where a payment from a contact lands), as
//! one asset lock with the fee out of the lock, under the shield's or the
//! fund's own lease and step (`shield/<k>/funding`, `paddr/<k>/funding`),
//! so their pending listings, resumes and Repair treat it as any of theirs.
//!
//! When every planned coin is in BIP44 account 0, the library's `DrainAll`
//! of that account builds it: it spends every final coin of the account
//! and skips only the ones locked in key-wallet. The library drains no other funding
//! account, so a plan with coins elsewhere is its pooled exact lock of the
//! plan's sum less the fee bound, whose change returns to the BIP44 change
//! chain. Either way a locked or held coin stays (`held_duffs`), by the rule
//! of a typed amount ([`CoinSnapshot::funding_policy`]), and the permit
//! locks it for the build. Max refuses while the funding accounts have a
//! coin that rule refuses, a denomination Dash Core counts as mixed, or a
//! held one of a history read in part; past [`MAX_LOCK_INPUTS`] coins; and
//! below the lock's floor, all before signing. A coin not final yet stays behind
//! (`arriving_duffs`), as do the coins of every other account, CoinJoin's
//! (`left_duffs`) unless the user includes mixed coins: then CoinJoin
//! account 0's coins a move of mixed coins would take join the plan as
//! its mixed leg (`mixed_duffs`), which that move carries, not this lock;
//! below the floor, the refusal says whether the plan would clear it were
//! every arriving coin final (`arriving_clears`). It takes the wallet's
//! CoinJoin claim (`CoinJoinRuntime::claim_sweep`) through the funding:
//! the mixer denominates BIP44 coins, so Max is refused while the wallet
//! mixes or another move of its coins runs, and no mixing starts
//! meanwhile. The vault cannot see the debit: a drain's signer
//! (`shield_drain::drain_signer`) signs only the planned coins, within the
//! grant, and only a build that is exactly the plan; a pooled lock's signs
//! only planned coins (`CountingFundingSigner::with_checked_inputs`).
//! Anything else is `coins_changed`, unsigned.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use dashcore::OutPoint;
use dashcore::hashes::{HashEngine, sha256};
use dw_vault::paths;
use key_wallet::bip32::{ChildNumber, DerivationPath};
use key_wallet::managed_account::ManagedCoreFundsAccount;
use key_wallet::managed_account::managed_account_trait::ManagedAccountTrait;
use key_wallet::wallet::managed_wallet_info::asset_lock_builder::AssetLockFundingAccount;

pub use super::credits::MaxHeldReason;
use super::credits::{CoreMax, CoreMaxArrivalBlock, CoreMaxShort};
use super::errors::{CreditsError, PlatformError, ShieldedError};
use super::lease::{CallPermit, FundingKey};
use super::registration_flow::{FundError, PwLib};
use super::shield_drain::{DrainCoin, drain_refused, drain_signer};
use super::shielded_pool::MAX_LOCK_INPUTS;
use crate::coinjoin::{CoinJoinFailure, SweepClaim};
use crate::coins::{CoinFence, CoinHold, CoinSnapshot};
use crate::{NetworkSession, WalletId};

/// The funding accounts as a Core Max reads them (BIP44 and BIP32 account
/// 0, every DashPay receiving account): their final coins, and what stays
/// behind. `arriving` are their coins not final yet, never
/// planned, only weighed below the floor; `arriving_duffs` is their sum.
/// `held_duffs` are the locked and held ones that stay, final or not, for
/// `stays_by`, and `held_reason` one that refuses Max. `swept`: the mixed
/// coins go to the Dash wallet first and then into one lock with the others
/// (to Platform); else each leg is its own lock (to Shielded).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct CoreCoins {
    pub coins: Vec<DrainCoin>,
    pub swept: bool,
    pub left_duffs: u64,
    pub arriving_duffs: u64,
    pub arriving: Vec<DrainCoin>,
    pub other_arriving_duffs: u64,
    pub held_duffs: u64,
    pub stays_by: Option<MaxHeldReason>,
    pub held_reason: Option<MaxHeldReason>,
}

/// A Core Max's plan: the coins the lock spends, their sum, its fee bound
/// and the lock's value at least.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MaxPlan {
    pub coins: Vec<DrainCoin>,
    pub total_duffs: u64,
    pub fee_duffs: u64,
    pub duffs: u64,
    pub max: CoreMax,
}

/// Why there is no Core Max.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MaxRefusal {
    MixingActive,
    MoveRunning,
    CoinsHeld(MaxHeldReason),
    CoinsChanged,
    TooManyInputs { inputs: u64, max: u64 },
    BelowMinimum { min: u64, max: CoreMaxShort },
}

impl From<MaxRefusal> for ShieldedError {
    fn from(r: MaxRefusal) -> Self {
        match r {
            MaxRefusal::MixingActive => Self::MixingActive,
            MaxRefusal::MoveRunning => Self::MoveRunning,
            MaxRefusal::CoinsHeld(MaxHeldReason::Reserved | MaxHeldReason::Masternode) => {
                Self::CoinsLocked
            }
            MaxRefusal::CoinsHeld(reason) => Self::MaxHeld { reason },
            MaxRefusal::CoinsChanged => Self::CoinsChanged,
            MaxRefusal::TooManyInputs { inputs, max } => Self::TooManyInputs { inputs, max },
            MaxRefusal::BelowMinimum { min, max } => Self::BelowMinimum {
                min,
                max: Some(max),
            },
        }
    }
}

impl From<MaxRefusal> for CreditsError {
    fn from(r: MaxRefusal) -> Self {
        match r {
            MaxRefusal::MixingActive => Self::MixingActive,
            MaxRefusal::MoveRunning => Self::MoveRunning,
            MaxRefusal::CoinsHeld(MaxHeldReason::Reserved | MaxHeldReason::Masternode) => {
                Self::CoinsLocked
            }
            MaxRefusal::CoinsHeld(reason) => Self::MaxHeld { reason },
            MaxRefusal::CoinsChanged => Self::CoinsChanged,
            MaxRefusal::TooManyInputs { inputs, max } => Self::TooManyInputs { inputs, max },
            MaxRefusal::BelowMinimum { min, max } => Self::BelowMinimum {
                min,
                max: Some(max),
            },
        }
    }
}

/// The wallet's CoinJoin claim, held from the plan through the funding.
pub(crate) fn claim(
    session: &NetworkSession,
    wallet: WalletId,
) -> Result<SweepClaim<'_>, MaxRefusal> {
    session.coinjoin.claim_sweep(wallet).map_err(|e| match e {
        CoinJoinFailure::MixingActive => MaxRefusal::MixingActive,
        _ => MaxRefusal::MoveRunning,
    })
}

pub(super) fn coin_set(coins: &[DrainCoin]) -> [u8; 32] {
    outpoint_set(coins.iter().map(|coin| coin.outpoint))
}

/// One hash of `outpoints`, whatever their order.
pub(super) fn outpoint_set(outpoints: impl Iterator<Item = OutPoint>) -> [u8; 32] {
    let mut outpoints: Vec<_> = outpoints.collect();
    outpoints.sort_unstable();
    let mut hash = sha256::Hash::engine();
    for outpoint in outpoints {
        hash.input(outpoint.txid.as_byte_array());
        hash.input(&outpoint.vout.to_le_bytes());
    }
    sha256::Hash::from_engine(hash).to_byte_array()
}

/// What a sweep of mixed coins to the Dash wallet comes to.
#[derive(Default)]
struct Sweep {
    /// The outputs a lock takes.
    to_lock: Vec<u64>,
    /// Of its other outputs, which stay in the Dash wallet: a lock pays as much to
    /// take one.
    stays: u64,
}

/// Takes the mixed coins no sweep moves out of `read`, as left where they are; what
/// the sweep of the others comes to.
fn sweep(read: &mut CoreCoins) -> Sweep {
    let (mixed, core): (Vec<_>, Vec<_>) =
        (std::mem::take(&mut read.coins).into_iter()).partition(|c| c.fully_mixed);
    read.coins = core;
    let values: Vec<u64> = mixed.iter().map(|c| c.value).collect();
    let chunks = dw_coinjoin::recovery::plan_sweep(&values, crate::coinjoin::FEE_PER_KB);
    let lockable = |amount: &u64| !crate::fees::costs_a_lock(*amount);
    let (to_lock, stays): (Vec<u64>, Vec<u64>) =
        chunks.iter().map(|c| c.amount).partition(lockable);
    if to_lock.is_empty() {
        read.left_duffs += values.iter().sum::<u64>();
        return Sweep::default();
    }
    let moved: HashSet<usize> = chunks.into_iter().flat_map(|c| c.coins).collect();
    for (i, coin) in mixed.into_iter().enumerate() {
        match moved.contains(&i) {
            true => read.coins.push(coin),
            false => read.left_duffs += coin.value,
        }
    }
    let stays = stays.iter().sum();
    read.left_duffs += stays;
    Sweep { to_lock, stays }
}

/// What a move of the mixed coins `values` to Shielded brings, before the pool's
/// fee; `None` where that is less than `floor`, or nothing. More than one lock takes
/// are combined first, in as many rounds as that needs
/// (`mixed_coins_consolidation_plan`), and a coin that costs the lock as much as it
/// brings is left by both.
pub(crate) fn mixed_move_brings(values: &[u64], floor: u64) -> Option<u64> {
    let lockable = |v: &u64| !crate::fees::costs_a_lock(*v);
    let mut coins: Vec<u64> = values.iter().copied().filter(lockable).collect();
    while coins.len() > MAX_LOCK_INPUTS {
        let round = dw_coinjoin::recovery::plan_consolidation(
            &coins,
            crate::coinjoin::FEE_PER_KB,
            dw_coinjoin::recovery::SWEEP_MAX_INPUTS,
        );
        let combined: HashSet<usize> = round.iter().flat_map(|c| c.coins.clone()).collect();
        let kept = (0..coins.len()).filter(|i| !combined.contains(i));
        let after: Vec<u64> = (kept.map(|i| coins[i]))
            .chain(round.iter().map(|c| c.amount).filter(lockable))
            .collect();
        if after.len() >= coins.len() {
            return None;
        }
        coins = after;
    }
    lock_brings(&coins, floor)
}

/// Whether a move of `session`'s mixed coins `values` to Shielded pays for itself, by
/// the rules Platform runs as far as the app knows them.
pub(crate) fn mixed_move_pays(session: &NetworkSession, values: &[u64]) -> bool {
    let least = || {
        let version = match session.known_rules() {
            Some(version) => version,
            None => super::protocol::platform_version(session.protocol_version().ok()?).ok()?,
        };
        let pool_fee = super::shielded_pool::shield_pool_fee(version).ok()?;
        Some(super::shield_drain::drain_floor(pool_fee))
    };
    least().is_some_and(|least| mixed_move_brings(values, least).is_some())
}

/// What one lock of all of `values` brings; `None` where that is less than `floor`, or
/// nothing.
fn lock_brings(values: &[u64], floor: u64) -> Option<u64> {
    let fee = crate::fees::asset_lock_drain_fee(values.len());
    (values.iter().sum::<u64>().checked_sub(fee)).filter(|duffs| *duffs >= floor.max(1))
}

/// Each leg of a Max to Shielded is a move of its own: one that can't pay for it is
/// taken out of `read`, as left where it is, where the other can. What the mixed leg
/// brings.
fn legs_that_pay(read: &mut CoreCoins, floor: u64) -> u64 {
    let of = |mixed: bool| -> Vec<u64> {
        let coins = read.coins.iter().filter(|c| c.fully_mixed == mixed);
        coins.map(|c| c.value).collect()
    };
    let (mixed, core) = (of(true), of(false));
    let brings = mixed_move_brings(&mixed, floor);
    let keep_mixed = match (brings, lock_brings(&core, floor)) {
        (Some(_), None) => true,
        (None, Some(_)) => false,
        _ => return brings.unwrap_or(0),
    };
    read.coins.retain(|c| c.fully_mixed == keep_mixed);
    read.left_duffs += if keep_mixed { core } else { mixed }.iter().sum::<u64>();
    brings.unwrap_or(0)
}

/// The drain of `read` into a lock of at least `floor` duffs. Below the
/// floor, `arriving_clears` is this plan of the final and arriving coins
/// together, as if every arriving coin were final.
pub(crate) fn plan(
    mut read: CoreCoins,
    floor: u64,
    expected: Option<[u8; 32]>,
) -> Result<MaxPlan, MaxRefusal> {
    if let Some(expected) = expected
        && coin_set(&read.coins) != expected
    {
        return Err(MaxRefusal::CoinsChanged);
    }
    let held_reason = read.held_reason.or_else(|| {
        read.coins
            .iter()
            .find(|coin| coin.held)
            .map(|coin| coin.held_reason.unwrap_or(MaxHeldReason::Unavailable))
    });
    if let Some(reason) = held_reason {
        return Err(MaxRefusal::CoinsHeld(reason));
    }
    let sweep = match read.swept {
        true => sweep(&mut read),
        false => Sweep::default(),
    };
    let mixed_brings = match read.swept {
        true => 0,
        false => legs_that_pay(&mut read, floor),
    };
    // The cap is the lock's, on the core leg and what the sweep returns to it.
    // A mixed leg to Shielded goes as a move of mixed coins, which combines its
    // own first when they are more than a lock takes: each leg has its own fee.
    let (mixed_coins, core_coins): (Vec<&DrainCoin>, Vec<&DrainCoin>) =
        read.coins.iter().partition(|c| c.fully_mixed);
    let lock_inputs = core_coins.len() + sweep.to_lock.len();
    if lock_inputs > MAX_LOCK_INPUTS {
        return Err(MaxRefusal::TooManyInputs {
            inputs: lock_inputs as u64,
            max: MAX_LOCK_INPUTS as u64,
        });
    }
    let inputs = read.coins.len();
    let total_duffs = read.coins.iter().map(|c| c.value).sum::<u64>() - sweep.stays;
    let mixed_duffs = mixed_coins.iter().map(|c| c.value).sum::<u64>() - sweep.stays;
    let fee_duffs = if read.swept {
        let arrives: u64 = sweep.to_lock.iter().sum();
        mixed_duffs - arrives + crate::fees::asset_lock_drain_fee(lock_inputs)
    } else if mixed_coins.is_empty() {
        crate::fees::asset_lock_drain_fee(inputs)
    } else {
        let core = match core_coins.len() {
            0 => 0,
            n => crate::fees::asset_lock_drain_fee(n),
        };
        core + mixed_duffs - mixed_brings
    };
    let duffs = total_duffs.saturating_sub(fee_duffs);
    if duffs < floor {
        let (left_duffs, arriving_duffs) = (read.left_duffs, read.arriving_duffs);
        let (held_duffs, held_reason) = (read.held_duffs, read.stays_by);
        let (arriving_clears, arriving_block) = if read.arriving.is_empty() {
            (false, None)
        } else {
            let mut coins = read.coins;
            coins.extend(read.arriving);
            match plan(
                CoreCoins {
                    coins,
                    swept: read.swept,
                    ..CoreCoins::default()
                },
                floor,
                None,
            ) {
                Ok(_) => (true, None),
                Err(MaxRefusal::CoinsHeld(_)) => (false, Some(CoreMaxArrivalBlock::Held)),
                Err(MaxRefusal::TooManyInputs { .. }) => {
                    (false, Some(CoreMaxArrivalBlock::InputCap))
                }
                Err(_) => (false, None),
            }
        };
        return Err(MaxRefusal::BelowMinimum {
            min: floor,
            max: CoreMaxShort {
                duffs,
                left_duffs,
                arriving_duffs,
                arriving_clears,
                arriving_block,
                held_duffs,
                held_reason,
                other_arriving_duffs: read.other_arriving_duffs,
            },
        });
    }
    let coin_set = expected.unwrap_or_else(|| coin_set(&read.coins));
    Ok(MaxPlan {
        coins: read.coins,
        total_duffs,
        fee_duffs,
        duffs,
        max: CoreMax {
            inputs: inputs as u32,
            left_duffs: read.left_duffs,
            arriving_duffs: read.arriving_duffs,
            held_duffs: read.held_duffs,
            held_reason: read.stays_by,
            coin_set,
            mixed_duffs,
        },
    })
}

/// [`CoreCoins`] of `snapshot`, `account` being the funding accounts'
/// coins with their address paths and `mixed` CoinJoin account 0's (empty
/// unless the user included mixed coins: the coins a move of mixed coins
/// takes, confirmed, free and above `SWEEP_MIN_COIN`, join the plan as the
/// mixed leg, marked `fully_mixed`; the rest stay left). A coin the wallet cannot
/// place on a funding address (BIP44, BIP32, DashPay receiving) reads
/// held: no funding signer could sign it. `whole`: the history was read in
/// full, so what holds a coin is certain.
pub(crate) fn coins_of(
    snapshot: CoinSnapshot,
    whole: bool,
    account: &HashMap<OutPoint, Option<DerivationPath>>,
    mixed: &HashMap<OutPoint, Option<DerivationPath>>,
    network: dashcore::Network,
) -> CoreCoins {
    let height = snapshot.height;
    let policy = snapshot.funding_policy();
    let excluded: HashSet<OutPoint> = policy.excluded.into_iter().collect();
    let stays: HashMap<OutPoint, MaxHeldReason> = (policy.held.into_iter())
        .filter(|c| excluded.contains(&c.outpoint) && c.hold != CoinHold::Denomination)
        .map(|c| (c.outpoint, MaxHeldReason::of(c.hold)))
        .collect();
    let refused: HashMap<OutPoint, MaxHeldReason> = (policy.refused.into_iter())
        .map(|c| (c.outpoint, MaxHeldReason::of(c.hold)))
        .collect();
    let mut out = CoreCoins::default();
    for c in snapshot.coins {
        let (utxo, value) = (&c.utxo, c.utxo.value());
        let fin = (utxo.is_confirmed || utxo.is_instantlocked) && utxo.is_mature(height);
        let taken = mixed.get(&utxo.outpoint).and_then(|path| {
            path.clone().filter(|p| {
                dw_vault::paths::is_coinjoin_path(p, network)
                    && utxo.is_confirmed
                    && utxo.is_mature(height)
                    && !c.user_locked
                    && !c.reserved
                    && c.excluded.is_none()
                    && value > crate::coinjoin::SWEEP_MIN_COIN
            })
        });
        if let Some(path) = taken {
            out.coins.push(DrainCoin {
                outpoint: utxo.outpoint,
                value,
                path,
                fully_mixed: true,
                confirmed: true,
                held: false,
                held_reason: None,
            });
            continue;
        }
        let Some(path) = account.get(&utxo.outpoint) else {
            if !fin && c.excluded.is_none() && !c.dust_locked {
                out.other_arriving_duffs += value;
            }
            if c.trusted_spendable(height) {
                out.left_duffs += value;
            }
            continue;
        };
        // Dust protection's coin counts nowhere, nor does an excluded one
        // (`crate::withhold`), not even as arriving.
        if c.dust_locked || c.excluded.is_some() && (whole || !fin) {
            continue;
        }
        if let Some(reason) = stays.get(&utxo.outpoint)
            && whole
        {
            out.held_duffs += value;
            out.stays_by = Some(reason.first(out.stays_by));
            continue;
        }
        // Too small to add anything: it counts nowhere either.
        if c.costs_a_lock() {
            continue;
        }
        let path = (path.clone()).filter(|p| is_funding_address(p, network));
        let held_reason = if c.excluded.is_some() || stays.contains_key(&utxo.outpoint) {
            Some(MaxHeldReason::Unavailable)
        } else if let Some(reason) = refused.get(&utxo.outpoint) {
            Some(*reason)
        } else if c.reserved || c.unresolved_lock {
            Some(MaxHeldReason::Reserved)
        } else if c.counted_denomination {
            Some(MaxHeldReason::Denomination)
        } else if path.is_none() {
            Some(MaxHeldReason::Unavailable)
        } else {
            None
        };
        if fin && let Some(reason) = held_reason {
            out.held_reason = Some(reason.first(out.held_reason));
        }
        let coin = DrainCoin {
            outpoint: utxo.outpoint,
            value,
            fully_mixed: false,
            confirmed: fin,
            held: held_reason.is_some(),
            held_reason,
            path: path.unwrap_or_default(),
        };
        if fin {
            out.coins.push(coin);
        } else {
            out.arriving_duffs += value;
            out.arriving.push(coin);
        }
    }
    out
}

/// The fenced wallet's [`CoreCoins`], refused while a replay runs.
/// `include_mixed` adds CoinJoin account 0's coins as the mixed leg.
pub(crate) async fn read(
    session: &NetworkSession,
    fence: &CoinFence,
    include_mixed: bool,
) -> Result<CoreCoins, PlatformError> {
    let id = fence.wallet_id();
    let read = async {
        let wallet = session.wallet(&id).await?;
        let snapshot = session.coin_snapshot(fence, &wallet).await?;
        let state = crate::wallet_read::info_of(&wallet).await?;
        let info = &state.core_wallet;
        let accounts = &info.accounts;
        let paths_of = |a: &ManagedCoreFundsAccount| {
            a.utxos
                .values()
                .map(|u| {
                    let path = crate::coins::own_address_info(info, &u.address);
                    (u.outpoint, path.map(|i| i.path))
                })
                .collect::<Vec<_>>()
        };
        let pooled = (accounts
            .standard_bip44_accounts
            .get(&key_wallet::ChildIndex::ZERO)
            .into_iter())
        .chain(
            accounts
                .standard_bip32_accounts
                .get(&key_wallet::ChildIndex::ZERO),
        )
        .chain(accounts.dashpay_receival_accounts.values());
        let account: HashMap<_, _> = pooled.flat_map(&paths_of).collect();
        let mixed: HashMap<_, _> = match include_mixed {
            true => accounts
                .coinjoin_accounts
                .get(&key_wallet::ChildIndex::ZERO)
                .map(|a| paths_of(a).into_iter().collect())
                .unwrap_or_default(),
            false => HashMap::new(),
        };
        let whole = !(session.hub.history).read_wallet(&id, |h| h.load_incomplete);
        Ok::<_, crate::EngineError>((snapshot, whole, account, mixed))
    };
    let (snapshot, whole, account, mixed) = session.replay_guarded(id, read).await?;
    Ok(coins_of(
        snapshot,
        whole,
        &account,
        &mixed,
        session.network.core_network(),
    ))
}

/// Whether `path` is an address a funding signer signs for: BIP44, BIP32
/// or DashPay receiving (the vault's `PlatformFunding` scope).
fn is_funding_address(path: &DerivationPath, network: dashcore::Network) -> bool {
    paths::is_bip44_address(path, network)
        || paths::is_bip32_address(path)
        || paths::is_dashpay_receiving_address(path, network)
}

/// Whether `path` is a BIP44 account-0 address, a coin `DrainAll` of that
/// account spends.
fn in_bip44_account_0(path: &DerivationPath, network: dashcore::Network) -> bool {
    paths::is_bip44_address(path, network)
        && path.as_ref().get(2) == Some(&ChildNumber::Hardened(key_wallet::ChildIndex::ZERO))
}

/// The lock of a Core Max plan of `coins` worth `total_duffs` of `key`'s
/// type, signed under `permit`: built, tracked, broadcast and waited for
/// its proof. A plan wholly in BIP44 account 0 is the library's `DrainAll`
/// of it crediting `credit_script`, under the drain signer; any other is
/// [`fund_pooled`]. A build that is not the plan is refused before any
/// signature.
pub(crate) async fn fund(
    pw: &PwLib,
    permit: &CallPermit,
    (coins, total_duffs): (&[DrainCoin], u64),
    minimum_lock_duffs: u64,
    key: FundingKey,
    credit_script: dashcore::ScriptBuf,
) -> Result<OutPoint, FundError> {
    let network = pw.session.network.core_network();
    if !coins.iter().all(|c| in_bip44_account_0(&c.path, network)) {
        return fund_pooled(pw, permit, (coins, total_duffs), minimum_lock_duffs, key).await;
    }
    let signer = drain_signer(
        permit,
        coins,
        total_duffs,
        minimum_lock_duffs,
        credit_script,
        true,
    )?;
    let account = AssetLockFundingAccount::Bip44 {
        account_index: key_wallet::ChildIndex::ZERO,
    };
    let funded = (pw.fund_drain_with(account, key, minimum_lock_duffs, &signer)).await;
    if funded.is_err()
        && let Some(refusal) = signer.drain_refusal()
    {
        return Err(drain_refused(permit, refusal));
    }
    match funded {
        Err(_) if signer.capped() => Err(FundError::TooManyInputs {
            max: MAX_LOCK_INPUTS as u64,
        }),
        funded => funded,
    }
}

/// A plan with coins outside BIP44 account 0: the library's pooled exact
/// lock (BIP44, BIP32 and DashPay receiving) of the plan's sum less its
/// fee bound, the lock the plan quoted. Its signer signs only the plan's
/// coins and at most [`MAX_LOCK_INPUTS`]: a build that selects any other
/// coin is refused before any signature, `CoinsChanged`. What the fee
/// bound leaves over the build's fee returns to the BIP44 change chain.
async fn fund_pooled(
    pw: &PwLib,
    permit: &CallPermit,
    (coins, total_duffs): (&[DrainCoin], u64),
    minimum_lock_duffs: u64,
    key: FundingKey,
) -> Result<OutPoint, FundError> {
    let duffs = total_duffs.saturating_sub(crate::fees::asset_lock_drain_fee(coins.len()));
    if duffs < minimum_lock_duffs {
        permit.abort_unsent();
        return Err(FundError::BelowMinimum {
            min: minimum_lock_duffs,
        });
    }
    let free: HashSet<_> = coins.iter().map(|c| c.outpoint).collect();
    let signer = (permit.funding_signer())
        .map_err(|e| FundError::Refused(e.into()))?
        .with_input_cap(MAX_LOCK_INPUTS)
        .with_checked_inputs(Arc::new(free));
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

/// The script the library's next lock of `funding_type` (a shield's or a
/// fund's) credits: the next unused address of its funding account, as
/// platform-wallet's `peek_next_funding_address` picks it. Read before the
/// build, which holds the wallet's lock while it signs; the shield's or
/// the fund's lock keeps any other lock of the type out.
pub(crate) async fn credit_script(
    pw: &PwLib,
    funding_type: platform_wallet::AssetLockFundingType,
) -> Result<dashcore::ScriptBuf, FundError> {
    use platform_wallet::AssetLockFundingType as T;
    let shielded = match funding_type {
        T::AssetLockShieldedAddressTopUp => true,
        T::AssetLockAddressTopUp => false,
        other => {
            return Err(FundError::Refused(PlatformError::Internal {
                detail: format!("no drain funds a {other:?} lock"),
            }));
        }
    };
    let (xpub, account) = {
        let id = pw.wallet.wallet_id();
        let wm = pw.wallet.wallet_manager().read().await;
        let Some((wallet, info)) = wm.get_wallet_and_info(&id) else {
            return Err(FundError::Refused(PlatformError::WalletNotFound));
        };
        let (keys, managed) = (&wallet.accounts, &info.core_wallet.accounts);
        let (xpub, account) = match shielded {
            true => (
                keys.asset_lock_shielded_address_topup.as_ref(),
                managed.asset_lock_shielded_address_topup.clone(),
            ),
            false => (
                keys.asset_lock_address_topup.as_ref(),
                managed.asset_lock_address_topup.clone(),
            ),
        };
        (xpub.map(|a| a.account_xpub), account)
    };
    let unavailable = |detail: &str| {
        FundError::Refused(PlatformError::Internal {
            detail: format!("the {funding_type:?} funding key: {detail}"),
        })
    };
    let mut account = account.ok_or_else(|| unavailable("no funding account"))?;
    let address = account.next_address(xpub.as_ref()).map_err(unavailable)?;
    Ok(address.script_pubkey())
}
