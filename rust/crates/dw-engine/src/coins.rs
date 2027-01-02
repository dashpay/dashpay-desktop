//! Coin control: the UTXO list with labels, locks and confirmations, user
//! locks persisted in dw-appdb, and dash-qt's dust attack protection
//! (QT-068…075; docs/contracts/m1-engine.md §2.8).
//!
//! Locks are app metadata: the engine keeps "Lock unspent" and dust locks
//! in `app.sqlite` and applies them when it lists coins and builds
//! candidate sets for a payment. Into key-wallet's own lock set
//! (`ManagedWalletInfo::locked_outpoints`, where the library keeps and
//! stores masternode collaterals) the engine puts only the explicit funding
//! exclusions ([`NetworkSession::exclude_funding_under_fence`]), and never
//! hands those temporary locks to the persister.
//!
//! The inputs of the wallet's tracked `Built` and `Broadcast` asset locks
//! read as reserved (E0-04 §2a.3's F7 mitigation, H6 part 1 in Mode B):
//! such a lock may already be on the wire, and the catch-up resends it, so
//! no engine build may spend its inputs, neither by automatic selection nor
//! by coin control. They are read with the coins, from one wallet state,
//! so the exclusion holds from the first build of a session, before any
//! resume ran, and lifts once the row reaches a proof, is consumed or is
//! untracked. Repair's "Resolve stuck funding" self-spend (§6.5, §2a.5) is
//! the one build that must spend them: its draft names exactly those
//! inputs as exempt ([`WalletCoin::self_spend_selectable`]); every other
//! build still refuses them. The inputs of a lock a funding call signed
//! whose step is unresolved read the same way once its row is gone
//! ([`WalletCoin::unresolved_lock`], review Opus O-2): the library no
//! longer reserves them, and Repair's self-spend must take one of each.
//!
//! **The coin fence** (E0-04 §2a.6, DP1-02 Sol r2 R2-04). One async mutex
//! per wallet ([`CoinFence`], [`NetworkSession::coin_fence`]) orders every
//! change of what a build may spend against every build that reads it:
//! - "Lock unspent"/"Unlock unspent" hold it across their check and
//!   persist;
//! - a coin read ([`NetworkSession::coin_snapshot`]) needs it, so dust
//!   locks are only applied under it;
//! - an engine build (a `TxDraft`'s prepare, Repair's self-spend, CoinJoin's
//!   denomination and collateral funding, "Move mixed coins") holds one
//!   fence from its coin read through its selection, its signing and the
//!   reservation of its inputs ([`crate::send::PendingSpends`], under the
//!   build's own [`crate::send::SpendOwner`], DEC-179);
//! - a library funding call holds the fence its policy check read the coins
//!   under ([`NetworkSession::fenced_coins`]) inside its call permit, until
//!   the library has tracked the lock it signed (`Built`, whose inputs then
//!   read reserved) or the call ends
//!   ([`NetworkSession::funding_call_permit`]).
//!
//! So a coin locked after a build read the coins is never signed by that
//! build: the lock waits for the build's reservation, and a build that
//! starts after the lock reads it.
//!
//! Lock order: the fence before `wallet.state()` and the wallet manager
//! (no holder of either awaits the fence), and never inside J. A holder
//! passes its fence down and never asks for it again (the mutex is not
//! reentrant). Nothing the library or SPV can run while a fence is held
//! asks for one: the changeset tap, Mode B's refresh, the fee bound, the
//! event handlers and the catch-up's resume pass read no coins through it.
//! CoinJoin sessions (denominations of the CoinJoin account, unattended)
//! read their coins under a fence they release at once and reserve their
//! inputs outside it; their final-input signing takes the fence again to
//! read the funding holds, through the signing (review P2b r7).
//!
//! `broadcast_psbt` alone takes more than one fence: those of the wallets
//! owning an input, in ascending wallet id, held through its send. Every
//! other holder takes one and waits for no other, so no cycle forms.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::str::FromStr;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use dashcore::{Address, OutPoint, Txid};
use dw_appdb::{AppDb, AppDbError, GLOBAL_SCOPE, LabelKind, LockReason};
use dw_protx::params::{EVONODE_COLLATERAL, MASTERNODE_COLLATERAL};
use key_wallet::Utxo;
use key_wallet::bip32::ChildNumber;
use key_wallet::managed_account::ManagedCoreFundsAccount;
use key_wallet::managed_account::address_pool::AddressInfo;
use key_wallet::managed_account::managed_account_collection::ManagedAccountCollection;
use key_wallet::managed_account::managed_account_ref::ManagedAccountRef;
use key_wallet::managed_account::managed_account_trait::ManagedAccountTrait;
use key_wallet::managed_account::transaction_record::TransactionDirection;
use key_wallet::wallet::managed_wallet_info::ManagedWalletInfo;
use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;
use platform_wallet::wallet::platform_wallet::PlatformWallet;

use crate::{EngineError, NetworkSession, WalletId};

/// Settings key of the dust protection threshold (duffs; absent = off).
pub const DUST_PROTECTION_KEY: &str = "dust_protection_threshold";
/// dash-qt's range for the threshold (QT-075).
pub const DUST_PROTECTION_MAX: u64 = 1_000_000;

/// Settings key of "Spend unconfirmed funds" (QT-065, owner ruling
/// 2026-12-12), stored under the name of Dash Core's
/// `-spendzeroconfchange` it began as. Absent or `"1"` = on (default):
/// an ordinary payment's automatic selection may spend the wallet's own
/// unconfirmed coins once the trusted ones fall short
/// ([`WalletCoin::auto_round`]), never a coin someone else sent before it
/// is InstantSend-locked or confirmed (Core's `CachedTxIsTrusted`). `"0"` =
/// off: it spends confirmed or InstantSend-locked coins only, as Core with
/// `-spendzeroconfchange=0`.
pub const SPEND_UNCONFIRMED_CHANGE_KEY: &str = "spend_unconfirmed_change";

/// Wall clock in UNIX seconds.
pub(crate) fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// The wallet's own record of `address` (its derivation path and key), if
/// it is one of the wallet's derived addresses. A DashPay contact's
/// external account holds the contact's addresses, derived from the
/// contact's xpub (the library's `is_contact_owned`): they are not the
/// wallet's, so a payment to one leaves it, every cap counts it, and the
/// wallet neither signs for one nor claims it in a PSBT (MG-05 D19).
pub(crate) fn own_address_info(info: &ManagedWalletInfo, address: &Address) -> Option<AddressInfo> {
    own_accounts(info).find_map(|account| account.get_address_info(address))
}

/// [`own_address_info`] in an account that holds funds. key-wallet tracks
/// no coin in a keys-only account (identity, asset-lock, DIP-3 provider
/// keys), so a payment to one of its addresses leaves the wallet: every
/// cap counts it and it shows going out (MG-04 D55).
pub(crate) fn own_funds_address_info(
    info: &ManagedWalletInfo,
    address: &Address,
) -> Option<AddressInfo> {
    own_accounts(info)
        .filter(|account| account.as_funds().is_some())
        .find_map(|account| account.get_address_info(address))
}

fn own_accounts(info: &ManagedWalletInfo) -> impl Iterator<Item = ManagedAccountRef<'_>> {
    info.all_managed_accounts()
        .into_iter()
        .filter(|account| !account.managed_account_type().is_contact_owned())
}

/// Whether `address` is one of the wallet's derived addresses
/// ([`own_address_info`]).
pub(crate) fn wallet_owns(info: &ManagedWalletInfo, address: &Address) -> bool {
    own_address_info(info, address).is_some()
}

/// Whether a payment to `address` stays in the wallet's funds
/// ([`own_funds_address_info`]).
pub(crate) fn wallet_funds_address(info: &ManagedWalletInfo, address: &Address) -> bool {
    own_funds_address_info(info, address).is_some()
}

/// Tests: adds a DashPay contact's external account (watch-only, from a
/// fixed xpub) to the wallet `id` and returns the contact's first address,
/// which the account lists and the wallet does not own (MG-05 D19).
#[cfg(test)]
pub(crate) fn insert_contact_account(info: &mut ManagedWalletInfo, id: [u8; 32]) -> Address {
    use key_wallet::account::AccountType;
    use key_wallet::bip32::{ExtendedPrivKey, ExtendedPubKey};

    let network = dashcore::Network::Regtest;
    let master = ExtendedPrivKey::new_master(network, &[0x42; 32]).unwrap();
    let xpub = ExtendedPubKey::from_priv(&master);
    let child = xpub
        .derive_pub(&[ChildNumber::Normal { index: 0 }])
        .unwrap();
    let contact = Address::p2pkh(&dashcore::PublicKey::new(child.public_key), network);
    let managed = ManagedCoreFundsAccount::from_account(&key_wallet::Account {
        parent_wallet_id: Some(id),
        account_type: AccountType::DashpayExternalAccount {
            index: 0,
            user_identity_id: [1; 32],
            friend_identity_id: [2; 32],
        },
        network,
        account_xpub: xpub,
        is_watch_only: true,
    })
    .unwrap();
    info.accounts.insert_funds_bearing_account(managed).unwrap();
    let listed = info
        .all_managed_accounts()
        .into_iter()
        .any(|a| a.get_address_info(&contact).is_some());
    assert!(listed && !wallet_owns(info, &contact), "listed, not owned");
    contact
}

/// One unspent output of the wallet with what coin control shows about it.
#[derive(Debug, Clone)]
pub(crate) struct WalletCoin {
    pub utxo: Utxo,
    /// Held by an account a plain send funds from (BIP44, BIP32, DashPay
    /// receiving), as opposed to CoinJoin.
    pub send_account: bool,
    pub coinjoin_account: bool,
    /// A denomination on the CoinJoin account or a BIP44 receive or change
    /// address: Dash Core would count it as mixed or still mixing.
    pub counted_denomination: bool,
    /// On an internal (change) chain.
    pub is_change: bool,
    pub block_time: Option<u64>,
    pub chain_locked: bool,
    /// The funding transaction spent none of the wallet's coins (or, when
    /// key-wallet no longer has the record, the coin is not change).
    pub foreign_incoming: bool,
    /// Unconfirmed, and the wallet's own by Dash Core's rule
    /// (`CachedTxIsTrusted`): its transaction spends only the wallet's
    /// coins, each from a confirmed or InstantSend-locked transaction or
    /// another such own one, or it is an asset unlock paying one of the
    /// wallet's own moves to Core (its journal). Set by
    /// [`NetworkSession::coin_snapshot`] ([`own_unmined`]).
    pub own_unconfirmed: bool,
    /// Locked by the user or by dust protection (`dust_locked` says which).
    pub user_locked: bool,
    /// Dust protection (QT-075) keeps the coin out, whether or not the user
    /// locked it too.
    pub dust_locked: bool,
    pub reserved: bool,
    /// Reserved only by an active CoinJoin mixing session (`SpendOwner::Mixing`).
    pub mixing_held: bool,
    /// Handed to a coordinator. With other reservations absent, the
    /// user may replace the possible spend with a self-payment.
    pub coinjoin_handoff: Option<crate::coinjoin::CoinJoinHandoff>,
    /// Reserved only as the input of a tracked `Built` or `Broadcast`
    /// asset lock, or of an unresolved signed one (module doc), not by a
    /// payment of the engine.
    pub lock_input: bool,
    /// An input of an asset lock a funding call signed, whose funding step
    /// reads neither `Sent` nor `NotSent`, and of no tracked pending lock:
    /// nothing reserves it in the library (review Opus O-2).
    pub unresolved_lock: bool,
    /// Reserved while its transaction's event hasn't reached the history
    /// ([`NetworkSession::coin_snapshot`]).
    pub awaiting_history: bool,
    /// Kept out of spending and every balance, and why
    /// ([`crate::withhold`]): reserved as well, so every rule that skips a
    /// reserved coin skips it.
    pub excluded: Option<crate::ExclusionReason>,
}

impl WalletCoin {
    /// Dash Core `IsTrusted`: confirmed, InstantSend-locked, or our own
    /// unconfirmed change.
    fn trusted(&self) -> bool {
        self.utxo.is_confirmed || self.utxo.is_instantlocked || self.utxo.is_trusted
    }

    /// Spendable now without coin control: trusted, neither locked nor
    /// reserved, a denomination included.
    pub(crate) fn trusted_spendable(&self, height: u32) -> bool {
        self.utxo.is_spendable(height) && self.trusted() && !self.user_locked && !self.reserved
    }

    /// Eligible for automatic selection in an ordinary payment's first
    /// round ([`AutoRound::Trusted`]).
    #[cfg(test)]
    pub(crate) fn auto_selectable(&self, height: u32) -> bool {
        self.trusted_spendable(height) && !self.counted_denomination
    }

    /// The round in which an ordinary payment's automatic selection may
    /// spend the coin, or `None` (owner ruling 2026-12-12, as Dash Core
    /// does it). Every hold of [`Self::chosen_selectable`] and the
    /// denomination rule of [`Self::auto_selectable`] apply to every round.
    /// An unconfirmed coin is offered only as the wallet's own
    /// ([`Self::own_unconfirmed`]); one someone else sent that is neither
    /// locked nor confirmed, or that descends from one, is coin control's
    /// alone (Core's `include_unsafe`). With `spend_unconfirmed` off
    /// (QT-065) only trusted coins are offered, and the snapshot has
    /// already cleared unconfirmed change's trust.
    pub(crate) fn auto_round(&self, height: u32, spend_unconfirmed: bool) -> Option<AutoRound> {
        if !self.chosen_selectable(height) || self.counted_denomination {
            None
        } else if self.trusted() {
            Some(AutoRound::Trusted)
        } else if spend_unconfirmed && self.own_unconfirmed {
            Some(AutoRound::OwnUnconfirmed)
        } else {
            None
        }
    }

    /// Unconfirmed, not InstantSend-locked, and not the wallet's own: a
    /// coin someone else sent (or one that descends from one) that its
    /// sender could still replace. Automatic selection leaves it to coin
    /// control.
    pub(crate) fn received_unconfirmed(&self) -> bool {
        !self.trusted() && !self.own_unconfirmed
    }

    /// The round in which an ordinary payment's automatic selection may
    /// spend the coin as a CoinJoin denomination, or `None`: every hold of
    /// [`Self::chosen_selectable`] applies (a live session's claim, a
    /// handoff, a sweep's, a payment's), the trust rule of
    /// [`Self::auto_round`] too, and a coin of the CoinJoin account only
    /// while `mixing_idle` (no session of the wallet runs or is starting).
    /// A collateral amount is no denomination and stays out.
    pub(crate) fn denomination_round(
        &self,
        height: u32,
        spend_unconfirmed: bool,
        mixing_idle: bool,
        fully_mixed: bool,
    ) -> Option<AutoRound> {
        let account = self.send_account || (self.coinjoin_account && mixing_idle);
        let trust = self.trusted() || (spend_unconfirmed && self.own_unconfirmed);
        (self.counted_denomination && account && trust && self.chosen_selectable(height)).then_some(
            if fully_mixed {
                AutoRound::FullyMixed
            } else {
                AutoRound::Denominated
            },
        )
    }

    /// Whether the coin costs an asset lock as much as it brings: every lock
    /// leaves it out.
    pub(crate) fn costs_a_lock(&self) -> bool {
        self.utxo.value() <= crate::fees::LOCK_INPUT_FEE
    }

    pub(crate) fn asset_lock_selectable(&self, height: u32) -> bool {
        self.send_account
            && !self.counted_denomination
            && (self.utxo.is_confirmed || self.utxo.is_instantlocked)
            && self.chosen_selectable(height)
    }

    /// Eligible when picked by hand (coin control may spend untrusted
    /// unconfirmed coins, never locked, reserved or immature ones).
    pub(crate) fn chosen_selectable(&self, height: u32) -> bool {
        self.utxo.is_spendable(height) && !self.user_locked && !self.reserved
    }

    /// Whether a payment takes the coin when it is picked by hand, but for
    /// Repair's exemptions ([`Self::self_spend_selectable`]).
    pub(crate) fn payment_may_choose(&self, height: u32) -> bool {
        self.send_account && self.chosen_selectable(height)
    }

    /// Eligible for Repair's self-spend when the draft exempts it (E0-04
    /// §6.5): as when picked by hand, except that a tracked asset lock's
    /// reservation does not hold it back.
    pub(crate) fn self_spend_selectable(&self, height: u32) -> bool {
        self.utxo.is_spendable(height) && !self.user_locked && (!self.reserved || self.lock_input)
    }
}

/// The rounds of an ordinary payment's automatic selection, in the order
/// it reaches for them: each adds its coins to the earlier rounds' when
/// those cannot pay (owner ruling 2026-12-12; Dash Core's ordered
/// `CoinEligibilityFilter`s, wallet/spend.cpp `AutomaticCoinSelection`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum AutoRound {
    /// Confirmed, InstantSend-locked, or the wallet's own unconfirmed
    /// change of final coins (Core's `CachedTxIsTrusted`).
    Trusted,
    /// Unconfirmed, and the wallet's own ([`WalletCoin::own_unconfirmed`]):
    /// an unshield or a move from Platform its journal names, or an output
    /// of its own payment on final or own coins.
    OwnUnconfirmed,
    /// A CoinJoin denomination not fully mixed: created or partly mixed on
    /// the CoinJoin account while no session of the wallet runs, or on a
    /// BIP44 address, which this wallet never mixes (Dash Core's knapsack
    /// tries denominations after every other coin, wallet/coinselection.cpp
    /// `KnapsackSolver` `tryDenom`).
    Denominated,
    /// A fully mixed denomination, last: spending it beside other coins
    /// links it to them.
    FullyMixed,
}

/// Every unspent output of a wallet at its processed height.
#[derive(Debug, Clone)]
pub(crate) struct CoinSnapshot {
    pub height: u32,
    pub coins: Vec<WalletCoin>,
    /// "Spend unconfirmed funds" (QT-065) as the snapshot read it: whether
    /// automatic selection reaches past trusted coins
    /// ([`WalletCoin::auto_round`]). `false` where no setting was read.
    pub spend_unconfirmed: bool,
    /// Full exclusion map before unlisted reasons (`ForkKeptLock`,
    /// `RescanHold`, `Defeated`) are pruned from `coins`.
    pub excluded: crate::withhold::Exclusions,
    /// Excluded coins this wallet signed into a CoinJoin round whose
    /// transaction the network locked before the wallet saw it
    /// (`SessionHub::signed_round_inputs`): not in `coins`, counted only in
    /// the CoinJoin balances, reserved and with no handoff to return.
    pub in_round: Vec<WalletCoin>,
    /// Outpoints the wallet holds for a masternode: a live collateral
    /// ([`NetworkSession::lock_collaterals`]), a shared session's
    /// reservation or a ProTx operation's inputs
    /// ([`dw_appdb::AppDb::held_outpoints`]). Locked as a user's coin is,
    /// but a PSBT never spends one.
    pub masternode_held: HashSet<OutPoint>,
    /// Outpoints held by a masternode operation or shared session.
    pub masternode_operation_held: HashSet<OutPoint>,
}

/// Why a funding-account coin holds a library funding build back (E0-04
/// §2a.6): the pinned asset-lock builder takes no exclusion set, so it
/// would select the coin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum CoinHold {
    /// An input of a pending payment of the engine: it clears when the
    /// payment settles or is released.
    Reserved,
    /// "Lock unspent" by the user.
    UserLock,
    /// Dust protection's lock. Spending the coin would link its address to
    /// the wallet's others (the lock's purpose), so it is not exempted; the
    /// UI can offer "release this dust coin".
    DustLock,
    /// An input of an asset lock a funding call signed whose step is not
    /// resolved, its row gone (review Opus O-2): spent by another lock, it
    /// would leave Repair no input of it to take. It clears once Repair's
    /// self-spend resolves the step, or its lock is proved.
    UnresolvedLock,
    /// A coin of a masternode collateral amount whose transaction's event
    /// hasn't reached the history: it may be a ProRegTx's collateral.
    AwaitingHistory,
    /// Held by a masternode operation or shared session.
    Masternode,
    /// Not eligible for asset-lock funding for another reason.
    Unavailable,
    /// A CoinJoin denomination kept apart from ordinary funding.
    Denomination,
}

/// One coin that holds a funding build back, for the refusal to name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct HeldCoin {
    pub outpoint: OutPoint,
    pub value: u64,
    pub hold: CoinHold,
}

impl CoinSnapshot {
    /// The single funding policy used by all four Platform funding actions.
    /// `refused` is reported as a lock refusal. `excluded` is explicitly
    /// locked in key-wallet for this fence so the library cannot select it.
    /// `held` describes every funding-account coin absent from the free
    /// amount, including denominations and unavailable coins.
    pub(crate) fn funding_policy(&self) -> FundingPolicy {
        let mut policy = FundingPolicy::default();
        for coin in self.coins.iter().filter(|c| c.send_account) {
            // Excluded coins are already kept out by their existing fence and
            // never participate in the funding refusal policy.
            if coin.excluded.is_some() {
                continue;
            }
            let outpoint = coin.utxo.outpoint;
            let collateral = matches!(
                coin.utxo.value(),
                MASTERNODE_COLLATERAL | EVONODE_COLLATERAL
            );
            // These flags come only from app.sqlite's user/dust lock rows.
            // key-wallet's collateral lock and an operation/session hold are
            // separate sets, so a collateral can have both kinds of hold.
            let own_lock = coin.user_locked || coin.dust_locked;
            let operation_or_session_hold = self.masternode_operation_held.contains(&outpoint);
            let lock_input_collateral =
                coin.lock_input && !coin.unresolved_lock && collateral && !own_lock;
            // A tracked collateral input is the existing library exception. It
            // stays selectable and is neither refused nor temporarily fenced.
            if lock_input_collateral {
                policy.tracked.insert(outpoint);
                continue;
            }
            let hold = if operation_or_session_hold || self.masternode_held.contains(&outpoint) {
                CoinHold::Masternode
            } else if coin.awaiting_history {
                CoinHold::AwaitingHistory
            } else if coin.unresolved_lock {
                CoinHold::UnresolvedLock
            } else if coin.lock_input || coin.reserved {
                CoinHold::Reserved
            } else if coin.dust_locked {
                CoinHold::DustLock
            } else if coin.user_locked {
                CoinHold::UserLock
            } else if coin.counted_denomination {
                CoinHold::Denomination
            } else if !coin.asset_lock_selectable(self.height) {
                CoinHold::Unavailable
            } else if coin.costs_a_lock() {
                policy.excluded.push(outpoint);
                continue;
            } else {
                policy.free.push((outpoint, coin.utxo.value()));
                continue;
            };
            let held = HeldCoin {
                outpoint,
                value: coin.utxo.value(),
                hold,
            };
            policy.held.push(held);
            // A held coin of a collateral's size without its own lock refuses the funding.
            let library_only_hold = coin.utxo.is_locked
                && !operation_or_session_hold
                && !coin.reserved
                && !coin.awaiting_history;
            let collateral_refused = collateral
                && !matches!(hold, CoinHold::Unavailable | CoinHold::Denomination)
                && !library_only_hold
                && (operation_or_session_hold || coin.awaiting_history || !own_lock);
            if collateral_refused {
                policy.refused.push(held);
            } else if !matches!(hold, CoinHold::Unavailable) {
                policy.excluded.push(outpoint);
            }
        }
        policy
    }

    /// The coins an asset lock of `duffs` may take, with the tracked inputs
    /// the library still may ([`FundingPolicy::tracked`]), and the most it
    /// costs.
    pub(crate) fn lock_coins(&self, duffs: u64) -> (HashSet<OutPoint>, u64) {
        let policy = self.funding_policy();
        let lock = crate::fees::asset_lock_coins(&policy.free, duffs);
        let coins = lock.coins.into_iter().map(|c| c.0).chain(policy.tracked);
        (coins.collect(), lock.fee)
    }

    /// The coins no lock, reservation or hold keeps back: all a library
    /// funding under this read's fence may spend.
    pub(crate) fn free_outpoints(&self) -> HashSet<OutPoint> {
        (self.coins.iter())
            .filter(|c| {
                !(c.reserved || c.user_locked || c.dust_locked || c.unresolved_lock)
                    && !self.masternode_held.contains(&c.utxo.outpoint)
                    && !(c.send_account && c.counted_denomination)
            })
            .map(|c| c.utxo.outpoint)
            .collect()
    }

    /// A held coin of a collateral's size without its own lock refuses the funding.
    #[cfg(test)]
    pub(crate) fn held_funding_coins(&self) -> impl Iterator<Item = HeldCoin> {
        self.funding_policy().refused.into_iter()
    }

    /// Explicit funding coins to leave out under a fence.
    pub(crate) fn funding_coins_to_exclude(&self) -> impl Iterator<Item = OutPoint> {
        self.funding_policy().excluded.into_iter()
    }

    /// All funding-account coins absent from the free amount.
    #[cfg(test)]
    pub(crate) fn funding_held_coins(&self) -> impl Iterator<Item = HeldCoin> {
        self.funding_policy().held.into_iter()
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct FundingPolicy {
    pub tracked: HashSet<OutPoint>,
    /// The coins a lock may take, with their values.
    pub free: Vec<(OutPoint, u64)>,
    pub refused: Vec<HeldCoin>,
    pub excluded: Vec<OutPoint>,
    pub held: Vec<HeldCoin>,
}

impl FundingPolicy {
    pub(crate) fn free_values(&self) -> Vec<u64> {
        self.free.iter().map(|c| c.1).collect()
    }

    pub(crate) fn free_duffs(&self) -> u64 {
        (self.free.iter()).fold(0, |sum, c| sum.saturating_add(c.1))
    }
}

#[derive(Debug)]
pub(crate) struct FundingCheck {
    pub available: u64,
    pub tracked: HashSet<OutPoint>,
}

type ManagerArc = Arc<
    tokio::sync::RwLock<
        platform_wallet::key_wallet_manager::WalletManager<platform_wallet::PlatformWalletInfo>,
    >,
>;

struct TempUtxoLocks {
    wm: ManagerArc,
    hub: Arc<crate::events::SessionHub>,
    wallet_id: [u8; 32],
    outpoints: Vec<OutPoint>,
    rt: tokio::runtime::Handle,
}

/// The coins of every account of `core` the library counts, set aside until
/// this is dropped, by a panic too.
struct CoinsAside<'a> {
    core: &'a mut ManagedWalletInfo,
    coins: Vec<std::collections::BTreeMap<OutPoint, key_wallet::Utxo>>,
}

impl<'a> CoinsAside<'a> {
    fn new(core: &'a mut ManagedWalletInfo) -> Self {
        let coins = (core.accounts.all_funding_accounts_mut().into_iter())
            .map(|a| std::mem::take(&mut a.utxos))
            .collect();
        Self { core, coins }
    }
}

impl Drop for CoinsAside<'_> {
    fn drop(&mut self) {
        let accounts = self.core.accounts.all_funding_accounts_mut();
        for (account, coins) in accounts.into_iter().zip(self.coins.drain(..)) {
            account.utxos = coins;
        }
        self.core.update_balance();
    }
}

/// Runs `change`, which only locks or unlocks coins of `core`, with the coins
/// set aside. The library recounts every balance for each coin it holds whose
/// lock changes, seconds for thousands of them; the one recount at the end
/// gives each coin its flag from the lock set. `core` stays under the caller's
/// guard, so nobody reads it in between.
fn with_one_recount<R>(
    core: &mut ManagedWalletInfo,
    change: impl FnOnce(&mut ManagedWalletInfo) -> R,
) -> R {
    let aside = CoinsAside::new(core);
    change(&mut *aside.core)
}

/// Takes `outpoints` out of wallet `wallet_id`'s lock set, held or spent
/// since; returns the wallet, its balances recomputed.
fn unlock_temp_utxos<'a>(
    wm: &'a mut platform_wallet::key_wallet_manager::WalletManager<
        platform_wallet::PlatformWalletInfo,
    >,
    wallet_id: &[u8; 32],
    outpoints: &[OutPoint],
) -> Option<&'a ManagedWalletInfo> {
    let info = wm.get_wallet_info_mut(wallet_id)?;
    with_one_recount(&mut info.core_wallet, |core| {
        for op in outpoints {
            core.unlock_outpoint(op);
        }
    });
    Some(&info.core_wallet)
}

impl TempUtxoLocks {
    /// Unlocks the coins and, under the same manager guard, hands the
    /// recomputed balances to the hub, which took none while they were locked
    /// ([`crate::events::SessionHub::hold_balance`]).
    fn release(
        &self,
        wm: &mut platform_wallet::key_wallet_manager::WalletManager<
            platform_wallet::PlatformWalletInfo,
        >,
    ) {
        let core = unlock_temp_utxos(wm, &self.wallet_id, &self.outpoints);
        let id = WalletId(self.wallet_id);
        self.hub.let_go_of_balance(&id);
        if let Some(core) = core {
            self.hub.apply_balance_read(id, core);
        }
    }
}

/// Proof that the caller holds a wallet's coin fence (module doc): no
/// coin lock, dust lock, reservation or other build of the wallet changes
/// what may be spent until it is dropped. Taken with
/// [`NetworkSession::coin_fence`].
pub struct CoinFence {
    pub(crate) funding: Option<FundingCheck>,
    wallet: WalletId,
    guard: Option<tokio::sync::OwnedMutexGuard<()>>,
    /// The coins the last read under this fence found free
    /// ([`CoinSnapshot::free_outpoints`]): a library funding that keeps the
    /// fence signs no other ([`crate::platform::signers::CountingFundingSigner`]).
    checked: std::sync::Mutex<Option<Arc<HashSet<OutPoint>>>>,
    temp_locks: std::sync::Mutex<Option<TempUtxoLocks>>,
}

impl CoinFence {
    pub fn wallet_id(&self) -> WalletId {
        self.wallet
    }

    /// The coins the last read under this fence found free, if it read any.
    pub(crate) fn checked_coins(&self) -> Option<Arc<HashSet<OutPoint>>> {
        self.checked
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    fn record_checked(&self, free: HashSet<OutPoint>) {
        *self.checked.lock().unwrap_or_else(|p| p.into_inner()) = Some(Arc::new(free));
    }

    fn add_temp_locks(&self, locks: TempUtxoLocks) {
        let mut slot = self.temp_locks.lock().unwrap_or_else(|p| p.into_inner());
        match slot.as_mut() {
            Some(held) => held.outpoints.extend(locks.outpoints),
            None => *slot = Some(locks),
        }
    }
}

impl Drop for CoinFence {
    fn drop(&mut self) {
        let locks = self
            .temp_locks
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
        let Some(locks) = locks else { return };
        if let Ok(mut wm) = locks.wm.try_write() {
            locks.release(&mut wm);
        } else {
            let guard = self.guard.take();
            let rt = locks.rt.clone();
            rt.spawn(async move {
                let mut wm = locks.wm.write().await;
                locks.release(&mut wm);
                drop(wm);
                drop(guard);
            });
        }
    }
}

impl std::fmt::Debug for CoinFence {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CoinFence")
            .field("wallet", &self.wallet)
            .finish_non_exhaustive()
    }
}

/// The session's coin fences, one per wallet, made on first use.
#[derive(Default)]
pub(crate) struct CoinFences {
    fences: std::sync::Mutex<HashMap<WalletId, Arc<tokio::sync::Mutex<()>>>>,
    /// Tests: holds the next `TxDraft` prepare after its coin read, its
    /// fence held.
    #[cfg(test)]
    pub(crate) pause_prepare: std::sync::Mutex<Option<Arc<TestPause>>>,
    /// See [`Self::approval_pause_point`].
    #[cfg(test)]
    pub(crate) pause_approval: std::sync::Mutex<Option<Arc<TestPause>>>,
    /// Tests: holds the next PSBT broadcast after its peer wait, before it
    /// takes the coin fences.
    #[cfg(test)]
    pub(crate) pause_broadcast: std::sync::Mutex<Option<Arc<TestPause>>>,
    /// Tests: holds the next PSBT broadcast between a wallet's lookup and
    /// its ownership read.
    #[cfg(test)]
    pub(crate) pause_ownership: std::sync::Mutex<Option<Arc<TestPause>>>,
    /// Tests: holds the next PSBT broadcast between its two reads of what holds its coins.
    #[cfg(test)]
    pub(crate) pause_psbt_check: std::sync::Mutex<Option<Arc<TestPause>>>,
    /// Tests: holds the next masternode row write after its reservation,
    /// its fence held: a shared session's (`start_shared`, `join_shared`,
    /// MG-04b D63) or a ProTx operation's (`save_operation`, BL-352).
    #[cfg(test)]
    pub(crate) pause_row_write: std::sync::Mutex<Option<Arc<TestPause>>>,
}

/// A one-shot pause point for tests.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct TestPause {
    pub(crate) reached: std::sync::atomic::AtomicBool,
    pub(crate) release: tokio::sync::Notify,
    /// Set once the held work has run: by [`Self::hold_then`], and by what says so.
    pub(crate) done: std::sync::atomic::AtomicBool,
    gate: std::sync::Mutex<()>,
    signal: std::sync::Condvar,
}

#[cfg(test)]
impl TestPause {
    /// Marks the pause reached and wakes [`Self::wait_reached`].
    pub(crate) fn mark_reached(&self) {
        let _gate = self
            .gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.reached
            .store(true, std::sync::atomic::Ordering::SeqCst);
        self.signal.notify_all();
    }

    /// Blocks until the pause is reached, or `bound` passed: false then.
    /// Woken by [`Self::mark_reached`]; a pause marked by a plain store is
    /// seen within 5 ms.
    pub(crate) fn wait_reached(&self, bound: std::time::Duration) -> bool {
        let guard = std::time::Instant::now() + bound;
        let mut gate = self
            .gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        while !self.reached.load(std::sync::atomic::Ordering::SeqCst) {
            if std::time::Instant::now() >= guard {
                return false;
            }
            let slice = std::time::Duration::from_millis(5);
            gate = (self.signal.wait_timeout(gate, slice))
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
        true
    }

    /// Marks the pause reached and blocks until it is released. On a
    /// blocking-pool thread of the runtime.
    pub(crate) fn hold(&self) {
        self.mark_reached();
        tokio::runtime::Handle::current().block_on(self.release.notified());
    }

    /// [`Self::hold`], then runs `f` and marks the held work done.
    pub(crate) fn hold_then<R>(&self, f: impl FnOnce() -> R) -> R {
        self.hold();
        let done = f();
        self.done.store(true, std::sync::atomic::Ordering::SeqCst);
        done
    }
}

#[cfg(test)]
tokio::task_local! {
    /// Tests: holds the first [`NetworkSession::appdb_op`] job of the task
    /// in scope before it runs.
    pub(crate) static HOLD_APPDB_JOB: Arc<TestPause>;
    /// Tests: the gate's holds for the operations of the task in scope.
    pub(crate) static GATE_HOLDS: Arc<GateHolds>;
}

/// Tests: where [`crate::gate::OpGate::enter`] holds an operation of the
/// task in the scope of [`GATE_HOLDS`], and what it saw there.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct GateHolds {
    /// Before it is admitted: its read lock taken, the gate not closed.
    pub(crate) entering: std::sync::Mutex<Option<Arc<TestPause>>>,
    /// Admitted, between its last two loads.
    pub(crate) between_loads: std::sync::Mutex<Option<Arc<TestPause>>>,
    /// How often it was admitted, saw the pause and backed off.
    pub(crate) backed_off: std::sync::atomic::AtomicUsize,
}

/// Tests: the pause of the first app.sqlite job of a task in the scope of
/// [`HOLD_APPDB_JOB`], until it is reached.
#[cfg(test)]
pub(crate) fn held_appdb_job() -> Option<Arc<TestPause>> {
    HOLD_APPDB_JOB
        .try_with(Arc::clone)
        .ok()
        .filter(|p| !p.reached.load(std::sync::atomic::Ordering::SeqCst))
}

/// [`NetworkSession::appdb_op`] on `db`, for a future that must own it.
pub(crate) async fn appdb_job<T, F>(db: Arc<AppDb>, f: F) -> Result<T, EngineError>
where
    F: FnOnce(&AppDb) -> Result<T, AppDbError> + Send + 'static,
    T: Send + 'static,
{
    #[cfg(test)]
    let pause = held_appdb_job();
    tokio::task::spawn_blocking(move || {
        #[cfg(test)]
        if let Some(pause) = pause {
            return pause.hold_then(|| f(&db));
        }
        f(&db)
    })
    .await?
    .map_err(EngineError::from)
}

impl CoinFences {
    fn map(&self) -> std::sync::MutexGuard<'_, HashMap<WalletId, Arc<tokio::sync::Mutex<()>>>> {
        self.fences.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Waits for `wallet`'s fence.
    pub(crate) async fn acquire(&self, wallet: WalletId) -> CoinFence {
        let fence = Arc::clone(self.map().entry(wallet).or_default());
        CoinFence {
            wallet,
            guard: Some(fence.lock_owned().await),
            checked: std::sync::Mutex::new(None),
            funding: None,
            temp_locks: std::sync::Mutex::new(None),
        }
    }

    /// Tests: how many wait for `wallet`'s fence while one holds it.
    #[cfg(test)]
    pub(crate) fn waiting(&self, wallet: WalletId) -> usize {
        (self.map().get(&wallet)).map_or(0, |f| Arc::strong_count(f).saturating_sub(2))
    }

    /// `wallet`'s fence if no one holds it now.
    pub(crate) fn try_acquire(&self, wallet: WalletId) -> Option<CoinFence> {
        let fence = Arc::clone(self.map().entry(wallet).or_default());
        Some(CoinFence {
            wallet,
            guard: Some(fence.try_lock_owned().ok()?),
            checked: std::sync::Mutex::new(None),
            funding: None,
            temp_locks: std::sync::Mutex::new(None),
        })
    }

    /// Tests: how many hold or wait for `wallet`'s fence.
    #[cfg(test)]
    pub(crate) fn users(&self, wallet: WalletId) -> usize {
        self.map()
            .get(&wallet)
            .map_or(0, |f| Arc::strong_count(f) - 1)
    }

    /// Drops a removed or unloaded wallet's fence unless it is held or
    /// awaited (a new one for the same id would let two holders in).
    pub(crate) fn forget(&self, wallet: &WalletId) {
        let mut map = self.map();
        if map.get(wallet).is_some_and(|f| Arc::strong_count(f) == 1) {
            map.remove(wallet);
        }
    }

    /// Tests: the pause point of a prepare that holds its fence.
    pub(crate) async fn prepare_pause_point(&self) {
        #[cfg(test)]
        pause_at(&self.pause_prepare).await;
    }

    /// Tests: the pause point of a payment that has its coins, and has not used its approval.
    pub(crate) async fn approval_pause_point(&self) {
        #[cfg(test)]
        pause_at(&self.pause_approval).await;
    }

    /// Tests: the pause point of a PSBT broadcast past its peer wait.
    pub(crate) async fn broadcast_pause_point(&self) {
        #[cfg(test)]
        pause_at(&self.pause_broadcast).await;
    }
}

/// Tests: runs `first` up to its row write (held at
/// [`CoinFences::pause_row_write`]), then `second` for two seconds, then
/// lets both finish: `second` waits for the fence `first` holds from its
/// keys to its write, or, without it, reads the keys and coins in use
/// before `first`'s row is written.
#[cfg(test)]
pub(crate) fn write_paused<A, B>(
    engine: &crate::Engine,
    session: &NetworkSession,
    first: impl std::future::Future<Output = A> + Send + 'static,
    second: impl std::future::Future<Output = B> + Send + 'static,
) -> (A, B)
where
    A: Send + 'static,
    B: Send + 'static,
{
    use std::sync::atomic::Ordering::SeqCst;
    let pause = Arc::new(TestPause::default());
    *session.coin_fences.pause_row_write.lock().unwrap() = Some(Arc::clone(&pause));
    let first = session.rt.spawn(first);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    while !pause.reached.load(SeqCst) {
        assert!(
            std::time::Instant::now() < deadline,
            "the first call reaches its write"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let second = session.rt.spawn(second);
    std::thread::sleep(std::time::Duration::from_secs(2));
    assert!(!second.is_finished(), "the second call waits for the first");
    pause.release.notify_one();
    (
        engine.block_on(first).unwrap(),
        engine.block_on(second).unwrap(),
    )
}

#[cfg(test)]
pub(crate) async fn pause_at(
    slot: &std::sync::Mutex<Option<Arc<TestPause>>>,
) -> Option<Arc<TestPause>> {
    let pause = slot.lock().unwrap_or_else(|p| p.into_inner()).take()?;
    pause.mark_reached();
    pause.release.notified().await;
    Some(pause)
}

/// UTXO list filter (contract `UtxoFilter`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CoinFilter {
    pub include_locked: bool,
    pub fully_mixed_only: bool,
    pub min_confirmations: Option<u32>,
}

/// One row of the coin control list (contract `Utxo`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoinInfo {
    pub outpoint: OutPoint,
    pub address: String,
    pub amount: u64,
    pub confirmations: u32,
    pub block_height: Option<u32>,
    /// Block time; `None` while unconfirmed or once the record was pruned.
    pub timestamp: Option<u64>,
    pub instant_locked: bool,
    pub chain_locked: bool,
    pub user_locked: bool,
    /// Dust protection locked it (`user_locked` too), not the person.
    pub dust_locked: bool,
    /// Held for a masternode: its collateral, or a coin of a masternode
    /// transaction that isn't finished. The person cannot unlock it here.
    pub masternode_held: bool,
    pub reserved: bool,
    pub label: Option<String>,
    pub is_change: bool,
    pub is_coinbase: bool,
    pub coinjoin_denominated: bool,
    /// Rounds of a CoinJoin denomination (input-chain walk); `None` for
    /// other coins and unknown chains ("n/a").
    pub coinjoin_rounds: Option<u32>,
    /// On the CoinJoin account: a payment from coins picked by hand refuses
    /// it ([`WalletCoin::payment_may_choose`]). It takes a denomination that
    /// is on an ordinary account.
    pub coinjoin_account: bool,
    pub spendable: bool,
    /// Can fund an ordinary asset lock under the library's final-input policy.
    pub asset_lock_spendable: bool,
    /// Kept out of spending and every balance, and why
    /// ([`crate::withhold`]).
    pub excluded: Option<crate::ExclusionReason>,
    /// An output or input of a payment the restore holds while it is
    /// unproven (`restore_gate`, H1): neither offered nor counted as
    /// spendable until it is mined, dropped or abandoned.
    pub pending_unproven: bool,
    /// Someone else sent it, or it descends from such a payment, and it is
    /// neither locked nor confirmed ([`WalletCoin::received_unconfirmed`]):
    /// only coin control spends it, and Pay counts it as still confirming.
    pub received_unconfirmed: bool,
}

/// `(txid display hex, vout)`, the dw-appdb key of an outpoint.
fn lock_key(o: &OutPoint) -> (String, u32) {
    (o.txid.to_string(), o.vout)
}

fn is_internal_path(path: &key_wallet::DerivationPath) -> bool {
    let p: &[ChildNumber] = path.as_ref();
    p.len() >= 2 && p[p.len() - 2] == ChildNumber::Normal { index: 1 }
}

fn collect(
    coins: &mut Vec<WalletCoin>,
    account: &ManagedCoreFundsAccount,
    send_account: bool,
    coinjoin_account: bool,
    network: key_wallet::Network,
) {
    for utxo in account.utxos.values() {
        let txid = utxo.outpoint.txid;
        let record = account.transactions().get(&txid);
        let path = account
            .get_address_info(&utxo.address)
            .map(|info| info.path);
        let is_change = !coinjoin_account && path.as_ref().is_some_and(is_internal_path);
        let counted_denomination = dw_coinjoin::denoms::is_denominated(utxo.value())
            && (coinjoin_account
                || path
                    .as_ref()
                    .is_some_and(|p| dw_vault::is_bip44_address(p, network)));
        coins.push(WalletCoin {
            utxo: utxo.clone(),
            send_account,
            coinjoin_account,
            counted_denomination,
            is_change,
            block_time: record
                .and_then(|r| r.context.block_info())
                .map(|b| u64::from(b.timestamp())),
            chain_locked: record.is_some_and(|r| r.context.is_chain_locked())
                || account.transaction_is_finalized(&txid),
            // key-wallet drops the record of a ChainLocked transaction
            // (only its txid survives), so the direction is often gone by
            // the time coins are read. Without it, a coin on a receiving
            // (non-change) address counts as foreign: dust protection then
            // locks it, and the user can unlock it.
            foreign_incoming: record.map_or(!is_change, |r| {
                r.direction == TransactionDirection::Incoming
            }),
            own_unconfirmed: false,
            user_locked: false,
            dust_locked: false,
            reserved: false,
            mixing_held: false,
            coinjoin_handoff: None,
            lock_input: false,
            unresolved_lock: false,
            awaiting_history: false,
            excluded: None,
        });
    }
}

/// The inputs of the tracked asset locks that may be sent (`Built`,
/// `Broadcast`): reserved for them (module doc). A lock that Repair took back
/// for good is left out by the caller.
pub(crate) fn pending_lock_inputs<'a>(
    locks: impl IntoIterator<Item = &'a platform_wallet::TrackedAssetLock>,
) -> HashSet<OutPoint> {
    locks
        .into_iter()
        .filter(|l| crate::platform::lease::TrackedStatus::from(&l.status).pending())
        .flat_map(|l| l.transaction.input.iter().map(|i| i.previous_output))
        .collect()
}

/// The funding accounts: BIP44, BIP32 and DashPay receiving, which
/// platform-wallet's `ASSET_LOCK_FUNDING_SOURCES` pools (CoinJoin accounts
/// are no funding source).
fn funding_accounts(
    accounts: &ManagedAccountCollection,
) -> impl Iterator<Item = &ManagedCoreFundsAccount> {
    accounts
        .standard_bip44_accounts
        .values()
        .chain(accounts.standard_bip32_accounts.values())
        .chain(accounts.dashpay_receival_accounts.values())
}

/// Reads every funds account of `info` (key-wallet state only).
pub(crate) fn read_coins(info: &ManagedWalletInfo) -> CoinSnapshot {
    let accounts = &info.accounts;
    let mut coins = Vec::new();
    let network = info.network();
    for a in funding_accounts(accounts) {
        collect(&mut coins, a, true, false, network);
    }
    for a in accounts.coinjoin_accounts.values() {
        collect(&mut coins, a, false, true, network);
    }
    CoinSnapshot {
        height: info.last_processed_height(),
        coins,
        spend_unconfirmed: false,
        excluded: Default::default(),
        in_round: Vec::new(),
        masternode_held: HashSet::new(),
        masternode_operation_held: HashSet::new(),
    }
}

/// A coin as `app.sqlite` names it ([`lock_key`]).
type CoinKey = (String, u32);

/// Each coin dust protection may lock, by its value: small, received from
/// someone else.
fn dust_candidates(coins: &[WalletCoin]) -> Vec<(u64, CoinKey)> {
    (coins.iter())
        .filter(|c| c.foreign_incoming && !c.is_change && !c.utxo.is_coinbase)
        .map(|c| (c.utxo.value(), lock_key(&c.utxo.outpoint)))
        .collect()
}

/// Dust protection's limit in duffs; `None` while it is off.
fn dust_limit(db: &AppDb) -> Result<Option<u64>, AppDbError> {
    parse_threshold(db.setting(GLOBAL_SCOPE, DUST_PROTECTION_KEY)?)
}

/// `candidates` at or below the limit set now, none with dust protection off.
fn dust_now(db: &AppDb, candidates: Vec<(u64, CoinKey)>) -> Result<HashSet<CoinKey>, AppDbError> {
    let limit = dust_limit(db)?;
    Ok((candidates.into_iter())
        .filter(|(value, _)| limit.is_some_and(|most| *value <= most))
        .map(|(_, coin)| coin)
        .collect())
}

/// The locks of `wallet` that hold a coin, oldest first. A dust lock holds one
/// only while it is `dust`; a coin the user locked too is dust all the same.
fn standing_locks(
    db: &AppDb,
    wallet: &str,
    dust: &HashSet<CoinKey>,
) -> Result<Vec<(CoinKey, LockReason)>, AppDbError> {
    Ok((db.locks(wallet)?.into_iter())
        .filter(|row| row.is_locked())
        .map(|row| ((row.txid, row.vout), row.reason))
        .filter_map(|(coin, reason)| match dust.contains(&coin) {
            true => Some((coin, LockReason::Dust)),
            false => (reason != LockReason::Dust).then_some((coin, reason)),
        })
        .collect())
}

fn parse_threshold(value: Option<String>) -> Result<Option<u64>, AppDbError> {
    value
        .map(|v| {
            v.parse::<u64>()
                .map_err(|_| AppDbError::Corrupt(format!("{DUST_PROTECTION_KEY} {v:?}")))
        })
        .transpose()
}

/// Whether the wallet holds `txid` as ChainLocked in any of its funds
/// accounts: its record's context, or the finalized txid key-wallet keeps
/// once it drops a ChainLocked record (as [`collect`] reads a coin's).
pub(crate) fn tx_chain_locked(info: &ManagedWalletInfo, txid: &Txid) -> bool {
    let accounts = &info.accounts;
    let locked = |a: &ManagedCoreFundsAccount| {
        a.transactions()
            .get(txid)
            .is_some_and(|r| r.context.is_chain_locked())
            || a.transaction_is_finalized(txid)
    };
    funding_accounts(accounts).any(locked) || accounts.coinjoin_accounts.values().any(locked)
}

/// A transaction of the history with no inputs (an asset unlock) that is
/// neither mined, InstantSend-locked nor abandoned.
pub(crate) fn unsettled_without_inputs(e: &crate::history::TxEntry) -> bool {
    e.tx.input.is_empty()
        && !e.is_abandoned()
        && e.context.block_info().is_none()
        && !crate::history::instant_locked(e)
}

/// Where the asset unlock `e` of the history stands
/// ([`crate::platform::shielded_kept::own_unlocks`]) at tip `tip`.
pub(crate) fn unlock_standing(
    e: &crate::history::TxEntry,
    tip: u32,
) -> crate::platform::shielded_kept::Standing {
    use crate::platform::shielded_kept::Standing;
    if e.context.block_info().is_some() || crate::history::instant_locked(e) {
        Standing::Settled
    } else if !e.is_abandoned() && crate::tx_actions::unlock_minable(&e.tx, false, tip) {
        Standing::Minable
    } else {
        Standing::Dead
    }
}

/// The unmined transactions of the history whose outputs key-wallet may
/// trust only on the strength of a transaction with no inputs that is
/// neither mined, locked nor abandoned: that transaction and every unmined
/// one spending an output of one of them. key-wallet trusts an unmined
/// output paying a change address when every input of its transaction is
/// the wallet's and final or trusted, which an empty input list satisfies
/// (`managed_core_funds_account.rs:453-457` at rust-dashcore 6d86b33), and
/// a transaction with no inputs is an asset unlock, which dash-spv relays
/// without checking its quorum signature. The wallet's own unlocks pay
/// receive addresses, which key-wallet never trusts, so this takes trust
/// only from what a peer forged.
pub(crate) fn trust_on_unlock(txs: &HashMap<Txid, crate::history::TxEntry>) -> HashSet<Txid> {
    let mut out: HashSet<Txid> = (txs.iter())
        .filter(|(_, e)| unsettled_without_inputs(e))
        .map(|(t, _)| *t)
        .collect();
    if out.is_empty() {
        return out;
    }
    let pending: Vec<(&Txid, &crate::history::TxEntry)> = (txs.iter())
        .filter(|(t, e)| {
            !out.contains(*t)
                && !e.is_abandoned()
                && e.context.block_info().is_none()
                && !crate::history::instant_locked(e)
        })
        .collect();
    loop {
        let before = out.len();
        for (t, e) in &pending {
            if !out.contains(*t)
                && (e.tx.input.iter()).any(|i| out.contains(&i.previous_output.txid))
            {
                out.insert(**t);
            }
        }
        if out.len() == before {
            return out;
        }
    }
}

/// What key-wallet counts as confirmed of `core`'s coins that it trusts
/// only on the strength of an unmined transaction with no inputs
/// (`tainted`, [`trust_on_unlock`]): pending, not confirmed, in every
/// balance the app shows. `excluded` coins count in no balance and are
/// left out.
pub(crate) fn unproven_trust_value(
    core: &ManagedWalletInfo,
    excluded: &BTreeMap<OutPoint, impl Sized>,
    tainted: &HashSet<Txid>,
) -> u64 {
    if tainted.is_empty() {
        return 0;
    }
    let height = core.last_processed_height();
    let mut value = 0u64;
    for account in core.accounts.all_funding_accounts() {
        for u in account.utxos.values() {
            if u.is_trusted
                && !u.is_confirmed
                && !u.is_instantlocked
                && !u.is_locked
                && u.is_mature(height)
                && !excluded.contains_key(&u.outpoint)
                && tainted.contains(&u.outpoint.txid)
            {
                value = value.saturating_add(u.txout.value);
            }
        }
    }
    value
}

/// The wallet's transactions in no block, not abandoned and not
/// InstantSend-locked that are its own by Dash Core's `CachedTxIsTrusted`
/// (wallet/receive.cpp:257-286): every input is the wallet's and spends an
/// output of a confirmed or InstantSend-locked transaction or of another
/// such own one. A transaction with no inputs is own only when it is one
/// of `own_unlocks`, the asset unlocks paying the wallet's own moves to
/// Core. A parent the history does not hold denies it. One with inputs is
/// own only when this app signed and sent it (`sent`, its sent mark,
/// `tx_actions::SENT_PREFIX`): Core requires it in its validated mempool,
/// and SPV validates no script, so a peer knowing one of the wallet's
/// coins could relay a spend of it whose script no node accepts.
pub(crate) fn own_unmined(
    txs: &HashMap<Txid, crate::history::TxEntry>,
    own_unlocks: &HashSet<Txid>,
    sent: &HashSet<Txid>,
) -> HashSet<Txid> {
    let settled = |e: &crate::history::TxEntry| {
        e.context.block_info().is_some() || crate::history::instant_locked(e)
    };
    let pending: Vec<(&Txid, &crate::history::TxEntry)> = (txs.iter())
        .filter(|(_, e)| !settled(e) && !e.is_abandoned())
        .collect();
    let mut own = HashSet::new();
    loop {
        let before = own.len();
        for (t, e) in &pending {
            if own.contains(*t) {
                continue;
            }
            let mine = if e.tx.input.is_empty() {
                own_unlocks.contains(*t)
            } else {
                sent.contains(*t)
                    && e.own_inputs.len() == e.tx.input.len()
                    && e.tx.input.iter().all(|i| {
                        let parent = i.previous_output.txid;
                        txs.get(&parent)
                            .is_some_and(|p| settled(p) || own.contains(&parent))
                    })
            };
            if mine {
                own.insert(**t);
            }
        }
        if own.len() == before {
            return own;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum UnsettledSpend {
    Mempool,
    InstantSend,
    Mined,
}

/// The transactions of the funding accounts (BIP44, BIP32, DashPay
/// receiving) that spend one of the wallet's coins and are not ChainLocked
/// yet. Repair's self-spend waits for none (`platform/lease/repair.rs`):
/// a coin such a transaction spends is no coin of the self-spend, so a lost
/// asset lock that conflicts only with it is not beaten by the self-spend.
pub(crate) fn unsettled_spends(info: &ManagedWalletInfo) -> BTreeMap<Txid, UnsettledSpend> {
    use key_wallet::transaction_checking::TransactionContext;
    let mut out = BTreeMap::new();
    for r in (funding_accounts(&info.accounts))
        .flat_map(|a| a.transactions().values())
        .filter(|r| !r.input_details.is_empty())
    {
        let state = match r.context {
            TransactionContext::Mempool => UnsettledSpend::Mempool,
            TransactionContext::InstantSend(_) => UnsettledSpend::InstantSend,
            TransactionContext::InBlock(_) => UnsettledSpend::Mined,
            TransactionContext::InChainLockedBlock(_) => continue,
        };
        let entry = out.entry(r.txid).or_insert(state);
        *entry = (*entry).max(state);
    }
    out
}

/// The coins of exactly a masternode collateral amount whose funding
/// transaction `wallet`'s history neither holds nor held a coin of at its
/// last clean load ([`NetworkSession::coin_snapshot`]).
fn unseen_collateral_sized(
    history: &crate::history::HistoryStore,
    wallet: WalletId,
    coins: &[WalletCoin],
) -> HashSet<OutPoint> {
    use dw_protx::params::collateral_amount;
    history.read_with_loaded(&wallet, |txs, loaded| {
        (coins.iter())
            .filter(|c| {
                [collateral_amount(false), collateral_amount(true)].contains(&c.utxo.value())
            })
            .filter(|c| !txs.contains_key(&c.utxo.outpoint.txid))
            .filter(|c| !loaded.contains(&c.utxo.outpoint.txid))
            .map(|c| c.utxo.outpoint)
            .collect()
    })
}

impl NetworkSession {
    /// Runs a dw-appdb call on the blocking pool.
    pub(crate) async fn appdb_op<T, F>(&self, f: F) -> Result<T, EngineError>
    where
        F: FnOnce(&AppDb) -> Result<T, AppDbError> + Send + 'static,
        T: Send + 'static,
    {
        appdb_job(self.live()?.appdb, f).await
    }

    /// Waits for `wallet_id`'s coin fence (module doc). A holder passes it
    /// down and never asks again: the fence is not reentrant. Not to be
    /// awaited while holding the wallet's state or manager lock.
    /// `WalletNotFound` for a wallet that is not loaded.
    pub async fn coin_fence(&self, wallet_id: WalletId) -> Result<CoinFence, EngineError> {
        self.wallet(&wallet_id).await?;
        Ok(self.coin_fences.acquire(wallet_id).await)
    }

    /// [`Self::coin_fence`] if no one holds the fence now (`Ok(None)`
    /// otherwise): for reads that may be skipped.
    pub(crate) async fn try_coin_fence(
        &self,
        wallet_id: WalletId,
    ) -> Result<Option<CoinFence>, EngineError> {
        self.wallet(&wallet_id).await?;
        Ok(self.coin_fences.try_acquire(wallet_id))
    }

    /// The fenced wallet's coins ([`Self::coin_snapshot`]), read under
    /// `fence`: what DP1-02's funding policy checks
    /// ([`CoinSnapshot::funding_policy`]) before it hands the same fence
    /// to [`Self::funding_call_permit`].
    pub(crate) async fn fenced_coins(
        &self,
        fence: &CoinFence,
    ) -> Result<CoinSnapshot, EngineError> {
        let wallet = self.wallet(&fence.wallet).await?;
        self.coin_snapshot(fence, &wallet).await
    }

    /// Reads wallet `id`'s balances from the manager into the hub, under
    /// the manager's lock, once the records a fork's mark took out of their
    /// block that the header chain holds are back in it.
    pub(crate) async fn reread_balances(&self, id: WalletId) {
        self.settle_fork_marks(id).await;
        let Ok(manager) = self.manager() else { return };
        let wm = manager.wallet_manager_arc();
        let wm = wm.read().await;
        let Some(info) = wm.get_wallet_info(&id.0) else {
            return;
        };
        let core = &info.core_wallet;
        (self.hub).apply_balance_read(id, core);
        let released = self.hub.settle_rescan_holds(id, Some(core.synced_height()));
        self.released_holds(id, core, released).await;
        drop(wm);
    }

    /// Hands the hub what reads a wallet's balances again
    /// ([`Self::reread_balances`]), on the runtime: the event that asks
    /// for it holds the hub's unload guard.
    pub(crate) fn attach_balance_reread(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        let rt = self.rt.clone();
        self.hub.attach_balance_reread(Box::new(move |id| {
            let weak = weak.clone();
            #[cfg(test)]
            let running = weak.upgrade().map(|s| s.hub.reread_started());
            rt.spawn(async move {
                if let Some(session) = weak.upgrade() {
                    session.reread_balances(id).await;
                }
                #[cfg(test)]
                drop(running);
            });
        }));
    }

    /// Hands the hub what claims the coins of payments a fork took out of their
    /// block ([`Self::claim_replaced`]), as [`Self::attach_balance_reread`] does.
    pub(crate) fn attach_replaced_claims(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        let rt = self.rt.clone();
        self.hub.attach_replaced_claims(Box::new(move |id, above| {
            let weak = weak.clone();
            #[cfg(test)]
            let running = weak.upgrade().map(|s| s.hub.reread_started());
            rt.spawn(async move {
                if let Some(session) = weak.upgrade() {
                    session.claim_replaced(id, above).await;
                }
                #[cfg(test)]
                drop(running);
            });
        }));
    }

    /// Hands the hub what sweeps a redelivered ChainLock defeat again
    /// ([`NetworkSession::resweep_chainlock_defeat`]), on the runtime, and
    /// counted as a balance reread so a test that delivers the record waits
    /// for the sweep.
    pub(crate) fn attach_defeat_resweep(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        let rt = self.rt.clone();
        self.hub.attach_defeat_resweep(Box::new(move |id, txid| {
            let weak = weak.clone();
            #[cfg(test)]
            let running = weak.upgrade().map(|s| s.hub.reread_started());
            rt.spawn(async move {
                if let Some(session) = weak.upgrade() {
                    session.resweep_chainlock_defeat(id, txid).await;
                }
                #[cfg(test)]
                drop(running);
            });
        }));
    }

    /// Keeps the explicit funding policy exclusions, denominations and the
    /// CoinJoin account's coins that dust protection locked or that cost a
    /// lock as much as they bring out of the library's selection until
    /// `fence` drops.
    pub(crate) async fn exclude_funding_under_fence(
        &self,
        fence: &CoinFence,
        snapshot: &CoinSnapshot,
    ) -> Result<(), EngineError> {
        let denoms = snapshot
            .coins
            .iter()
            .filter(|c| {
                (c.send_account && (c.counted_denomination || c.excluded.is_some()))
                    || (c.coinjoin_account && (c.dust_locked || c.costs_a_lock()))
            })
            .map(|c| c.utxo.outpoint);
        self.lock_under_fence(
            fence,
            snapshot,
            denoms.chain(snapshot.funding_coins_to_exclude()),
        )
        .await
    }

    /// Coin control for a library funding: keeps every funding coin outside
    /// `chosen` out of the builder's selection until `fence` drops, with
    /// what [`Self::exclude_funding_under_fence`] keeps out, the same
    /// way: unstored locks only this call's fence releases.
    pub(crate) async fn exclude_unchosen_under_fence(
        &self,
        fence: &CoinFence,
        snapshot: &CoinSnapshot,
        chosen: &HashSet<OutPoint>,
    ) -> Result<(), EngineError> {
        let unchosen = snapshot
            .coins
            .iter()
            .filter(|c| c.send_account && !chosen.contains(&c.utxo.outpoint))
            .map(|c| c.utxo.outpoint);
        self.lock_under_fence(fence, snapshot, unchosen).await
    }

    async fn lock_under_fence(
        &self,
        fence: &CoinFence,
        snapshot: &CoinSnapshot,
        coins: impl Iterator<Item = OutPoint>,
    ) -> Result<(), EngineError> {
        let unlisted = (snapshot.excluded.iter())
            .filter(|(_, r)| !r.listed())
            .map(|(o, _)| *o);
        let held: Vec<OutPoint> = coins
            .chain(self.hub.rescan_held(&fence.wallet))
            .chain(unlisted)
            .collect();
        let wm = self.manager()?.wallet_manager_arc();
        let locked: Vec<OutPoint> = {
            let mut guard = wm.write().await;
            let info = guard
                .get_wallet_info_mut(&fence.wallet.0)
                .ok_or_else(|| EngineError::WalletNotFound(fence.wallet.to_string()))?;
            let locked: Vec<OutPoint> = with_one_recount(&mut info.core_wallet, |core| {
                (held.into_iter())
                    .filter(|op| core.lock_outpoint(*op))
                    .collect()
            });
            if !locked.is_empty() {
                self.hub.hold_balance(fence.wallet);
            }
            locked
        };
        if !locked.is_empty() {
            fence.add_temp_locks(TempUtxoLocks {
                wm,
                hub: Arc::clone(&self.hub),
                wallet_id: fence.wallet.0,
                outpoints: locked,
                rt: self.rt.clone(),
            });
        }
        Ok(())
    }

    /// The fenced wallet's coins with user/dust locks and reservations
    /// applied. First locks the collaterals a ProRegTx in the history names
    /// ([`Self::lock_collaterals`]), so no build selects one before the
    /// masternode follower has run. With dust protection on, then
    /// dust-locks small foreign incoming coins (Dash Core: value ≤
    /// threshold, funding transaction not ours; a released dust lock is not
    /// renewed). Both only under the fence (module doc).
    ///
    /// A coin of exactly a masternode collateral amount credited since the
    /// history loaded, whose transaction the history doesn't hold yet, is
    /// reserved (and collateral-sized funding is refused with `CoinsLocked`,
    /// [`CoinHold::AwaitingHistory`]): the wallet's event
    /// reaches the history one task hop after the coin reaches the wallet,
    /// and until then nothing says whether that transaction is a ProRegTx
    /// whose own output this coin is. A coin the wallet held at a clean
    /// history load whose transaction was stored is not held: a collateral
    /// among those that the history has no ProRegTx for (no record) is
    /// locked once the masternode list syncs. A contact's record comes only
    /// from a store written before platform-wallet stopped persisting
    /// those; a contact's ProRegTx is never left to the history hold alone:
    /// its collateral is locked here from the record the history keeps out
    /// of sight. After a load that failed to read a record, or read one
    /// missing or another's, every such coin missing from the history
    /// stays held for the session, and when the history misses an event (a
    /// lagged event bus), that coin does.
    pub(crate) async fn coin_snapshot(
        &self,
        fence: &CoinFence,
        wallet: &PlatformWallet,
    ) -> Result<CoinSnapshot, EngineError> {
        self.coin_snapshot_exempt(fence, wallet, None, None).await
    }

    /// [`Self::coin_snapshot`] with `exempt`'s own spend claims left out: a
    /// coin only it holds reads as unclaimed. So does one only the payment `again` holds,
    /// which is sent again ([`crate::withhold::SentAgain`]).
    pub(crate) async fn coin_snapshot_exempt(
        &self,
        fence: &CoinFence,
        wallet: &PlatformWallet,
        exempt: Option<crate::send::SpendOwner>,
        again: Option<&dashcore::Transaction>,
    ) -> Result<CoinSnapshot, EngineError> {
        let wallet_id = fence.wallet;
        debug_assert_eq!(
            wallet.wallet_id(),
            wallet_id.0,
            "the fence of another wallet"
        );
        if !self.gate.is_paused() {
            self.spends.releases_settled(&wallet_id).await;
        }
        let taken_back = self.leases.locks_taken_back(wallet_id);
        let (mut snapshot, lock_inputs, unseen, applied, (mut excluded, round_candidates, own)) = {
            let state = crate::wallet_read::info_of(wallet).await?;
            let again = again.map(|tx| crate::withhold::SentAgain { tx, origins: false });
            let mut snapshot = read_coins(&state.core_wallet);
            if let Some(locks) = fence
                .temp_locks
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .as_ref()
            {
                let temporary: HashSet<_> = locks.outpoints.iter().copied().collect();
                for coin in &mut snapshot.coins {
                    if temporary.contains(&coin.utxo.outpoint) {
                        coin.utxo.is_locked = false;
                    }
                }
            }
            let unseen = unseen_collateral_sized(&self.hub.history, wallet_id, &snapshot.coins);
            (
                snapshot,
                pending_lock_inputs(
                    (state.tracked_asset_locks.values())
                        .filter(|l| !taken_back.contains(&l.out_point.txid)),
                ),
                unseen,
                state
                    .core_wallet
                    .metadata
                    .last_applied_chain_lock
                    .as_ref()
                    .map(|c| (c.block_height, c.block_hash)),
                (self.hub).spend_exclusions_in_round(wallet_id, &state.core_wallet, again)?,
            )
        };
        // Coins before the history: a ProRegTx that lands between the two
        // reads is still seen, where the other order could read its coin
        // without it.
        let collaterals = self.hub.history.registration_collaterals(&wallet_id);
        let (unlocked, mut masternode_held) =
            (self.lock_collaterals(fence, collaterals, &snapshot.coins)).await?;
        for coin in &mut snapshot.coins {
            if unlocked.contains(&coin.utxo.outpoint) {
                coin.utxo.is_locked = false;
            }
        }
        let id = wallet_id.to_string();
        let candidates = dust_candidates(&snapshot.coins);
        let sweep_scope = dw_appdb::local_scope(&id);
        let coinjoin_outpoints: Vec<_> = self.hub.history.read(&wallet_id, |txs| {
            let mut origins = HashMap::new();
            snapshot
                .coins
                .iter()
                .filter(|coin| coin.coinjoin_account)
                .map(|coin| {
                    let outpoint = coin.utxo.outpoint;
                    let origin = *origins.entry(outpoint.txid).or_insert_with(|| {
                        txs.get(&outpoint.txid)
                            .map(|entry| crate::coinjoin::coinjoin_template(&entry.tx))
                    });
                    let may_mix = coin.counted_denomination
                        || dw_coinjoin::rounds::is_collateral_amount(coin.utxo.value());
                    (outpoint, origin, may_mix)
                })
                .collect()
        });
        let unconfirmed: HashSet<Txid> = snapshot
            .coins
            .iter()
            .filter(|coin| !coin.utxo.is_confirmed)
            .map(|coin| coin.utxo.outpoint.txid)
            .collect();
        let (locked, sweep_outs, handoffs, returning, spend_unconfirmed_change, row_held) = self
            .appdb_op(move |db| {
                let dust = dust_now(db, candidates)?;
                let now = now_secs();
                for (txid, vout) in &dust {
                    db.lock_dust(&id, txid, *vout, now)?;
                }
                let locked: HashMap<(String, u32), LockReason> =
                    standing_locks(db, &id, &dust)?.into_iter().collect();
                let sweep_outs = crate::coinjoin::SweepRows::read(db, &sweep_scope)?;
                let handoffs =
                    crate::coinjoin::read_handoffs(db, &sweep_scope, &coinjoin_outpoints)?;
                let mut returning = HashSet::new();
                for txid in unconfirmed {
                    if db
                        .setting(
                            &sweep_scope,
                            &format!("{}{txid}", crate::coinjoin::RETURN_PREFIX),
                        )?
                        .is_some()
                    {
                        returning.insert(txid);
                    }
                }
                let spend_unconf = db
                    .setting(GLOBAL_SCOPE, SPEND_UNCONFIRMED_CHANGE_KEY)?
                    .as_deref()
                    != Some("0");
                let row_held = db.held_outpoints(&id, dw_appdb::Holder::None)?;
                Ok((
                    locked,
                    sweep_outs,
                    handoffs,
                    returning,
                    spend_unconf,
                    row_held,
                ))
            })
            .await?;
        let masternode_operation_held: HashSet<OutPoint> = row_held
            .iter()
            .filter_map(|(txid, vout)| Some(OutPoint::new(Txid::from_str(txid).ok()?, *vout)))
            .collect();
        masternode_held.extend(
            row_held
                .into_iter()
                .filter_map(|(txid, vout)| Some(OutPoint::new(Txid::from_str(&txid).ok()?, vout))),
        );
        // A sweep chunk that may be on the network holds its inputs from
        // every spender, across restarts, while it is pending (`coinjoin.rs`
        // `sweep_out_state`); a sweep or a resend drops the final records.
        // Once resolved it holds nothing: the session's own claim of its
        // inputs goes too, so an input its rival did not take is free.
        let (states, _) = self.sweep_view(wallet_id, sweep_outs).await;
        let mut pending = Vec::new();
        for (o, state) in states {
            if state == crate::coinjoin::SweepOutState::Pending {
                pending.push(o);
            } else {
                self.spends
                    .release(&wallet_id, crate::send::SpendOwner::Tx(o.txid()));
            }
        }
        let swept = crate::coinjoin::held_inputs(&pending);
        let unspent: HashSet<OutPoint> = snapshot.coins.iter().map(|c| c.utxo.outpoint).collect();
        self.spends.retain_unspent(&wallet_id, &unspent);
        let (mut reserved, mixing_only) = self.spends.snapshot_by_kind(&wallet_id, exempt);
        // The payment sent again, where it holds a coin.
        let sent_again = again.map(|tx| tx.txid());
        let again = sent_again.filter(|_| !own.is_empty());
        if let Some(txid) = again {
            let mut its = vec![crate::send::SpendOwner::Tx(txid)];
            its.extend(exempt);
            let others = self.spends.held_besides(&wallet_id, &its);
            reserved.retain(|coin| !own.contains(coin) || others.contains(coin));
        }
        let unresolved = self.leases.unresolved_lock_inputs(wallet_id);
        // A replay re-credits a coin whose spender is still unconfirmed at
        // close until a block spends it (0.1.x-bal §1): held as Core holds it.
        let chainlock = applied
            .into_iter()
            .chain(self.hub.best_chainlock())
            .max_by_key(|(height, _)| *height);
        let heights = self
            .hub
            .history
            .read(&wallet_id, crate::history::rival_heights);
        let (proven_lock, active) = match chainlock {
            Some(cl) if !heights.is_empty() => {
                match self.headers_under(cl, heights.clone()).await {
                    Some(headers) => (Some(cl), headers),
                    None => (None, self.hub.header_hashes(heights).await),
                }
            }
            _ => (None, self.hub.header_hashes(heights).await),
        };
        let (spent, (restore_outputs, restore_inputs)) =
            (self.hub.history).read_wallet(&wallet_id, |h| {
                let mut txs = std::borrow::Cow::Borrowed(&h.txs);
                if let Some(txid) = &again {
                    txs.to_mut().remove(txid);
                }
                (
                    crate::history::spent_outpoints(&txs, |txid, entry, locked| {
                        let Some(block) = entry.context.block_info() else {
                            return false;
                        };
                        let (height, hash) = (block.height(), block.block_hash());
                        let final_by_height = crate::history::chain_locked(
                            &entry.context,
                            chainlock.map(|(height, _)| height),
                        );
                        if locked || final_by_height {
                            return crate::history::proven_final(
                                (height, hash),
                                proven_lock,
                                &active,
                            );
                        }
                        match active.get(&height) {
                            Some(current) => *current == hash,
                            None => h.session_held.contains(txid),
                        }
                    }),
                    h.restore_held_coins(),
                )
            });
        // A sweep publishes its retry hold before removing the old history.
        for outpoint in (self.hub).rebroadcast_held_but(&wallet_id, sent_again.as_ref()) {
            use crate::withhold::ExclusionReason;
            let reason = excluded
                .entry(outpoint)
                .or_insert(ExclusionReason::RescanHold);
            *reason = (*reason).max(ExclusionReason::RescanHold);
        }
        // QT-065: when "Spend unconfirmed funds" is off, unconfirmed change
        // that the library marked as trusted is no longer spendable until it
        // is confirmed or InstantSend-locked, and automatic selection takes
        // no unconfirmed coin.
        snapshot.spend_unconfirmed = spend_unconfirmed_change;
        self.mark_own_unconfirmed(wallet_id, &mut snapshot).await;
        if !spend_unconfirmed_change {
            for coin in &mut snapshot.coins {
                if coin.is_change
                    && coin.utxo.is_trusted
                    && !coin.utxo.is_confirmed
                    && !coin.utxo.is_instantlocked
                {
                    coin.utxo.is_trusted = false;
                }
            }
        }
        for coin in &mut snapshot.coins {
            let o = coin.utxo.outpoint;
            let lock = locked.get(&lock_key(&o));
            coin.user_locked = lock.is_some();
            coin.dust_locked = lock == Some(&LockReason::Dust);
            let lock_reserved = lock_inputs.contains(&o);
            coin.unresolved_lock = !lock_reserved && unresolved.contains(&o);
            // A lock's own input stays held as the lock's.
            let lock_held = lock_reserved || coin.unresolved_lock;
            let other_spend_reserved = swept.contains(&o)
                || returning.contains(&o.txid)
                || (spent.contains(&o) && !lock_held)
                || unseen.contains(&o)
                || restore_outputs.contains(&o.txid)
                || restore_inputs.contains(&o);
            let spend_reserved = reserved.contains(&o) || other_spend_reserved;
            // Keep the asset-lock input hold even when an upgraded wallet
            // also classifies the same denomination as a legacy CoinJoin
            // handoff. Repair's self-spend is the only path exempted from
            // this hold, as it was before handoff records existed.
            let handoff = handoffs.get(&o).cloned();
            coin.lock_input = !spend_reserved && lock_held;
            coin.mixing_held = !other_spend_reserved
                && !lock_held
                && handoff.is_none()
                && mixing_only.contains(&o);
            coin.reserved = spend_reserved || lock_held || handoff.is_some();
            if !other_spend_reserved
                && !lock_held
                && (!reserved.contains(&o) || mixing_only.contains(&o))
                && !excluded.contains_key(&o)
            {
                coin.coinjoin_handoff = handoff;
            }
            coin.awaiting_history = unseen.contains(&o);
            coin.excluded = excluded.get(&o).copied();
            if coin.excluded.is_some() {
                coin.reserved = true;
                coin.lock_input = false;
                coin.mixing_held = false;
            }
        }
        snapshot.in_round = (snapshot.coins.iter())
            .filter(|c| {
                let o = c.utxo.outpoint;
                round_candidates.contains(&o)
                    && excluded.get(&o) == Some(&crate::withhold::ExclusionReason::ForkKeptLock)
                    && matches!(
                        handoffs.get(&o),
                        Some(crate::coinjoin::CoinJoinHandoff::FinalInputs)
                    )
            })
            .map(|c| WalletCoin {
                excluded: None,
                reserved: true,
                mixing_held: false,
                coinjoin_handoff: None,
                lock_input: false,
                ..c.clone()
            })
            .collect();
        snapshot.excluded = excluded;
        snapshot.masternode_held = masternode_held;
        snapshot.masternode_operation_held = masternode_operation_held;
        // Coins of a payment whose record did not read, and every coin when
        // the sent marks did not: nothing offers them until a restart (#1221).
        let (marks_unread, unread_holds) = self
            .hub
            .history
            .read_wallet(&wallet_id, |h| (h.marks_unread, h.unread_holds.clone()));
        if marks_unread || !unread_holds.is_empty() {
            for coin in &mut snapshot.coins {
                if marks_unread || unread_holds.contains(&coin.utxo.outpoint) {
                    coin.reserved = true;
                }
            }
        }
        // An excluded coin is listed with its reason, or not at all.
        (snapshot.coins).retain(|c| c.excluded.is_none_or(|r| r.listed()));
        fence.record_checked(snapshot.free_outpoints());
        Ok(snapshot)
    }

    /// Marks the snapshot's unconfirmed coins that are the wallet's own
    /// ([`WalletCoin::own_unconfirmed`], [`own_unmined`]). An asset unlock
    /// is own only when it pays one of the wallet's own moves to Core that
    /// no other unlock contests
    /// ([`crate::platform::shielded_kept::own_unlocks`]): dash-spv checks
    /// no quorum signature, so a peer can relay a forged one paying any
    /// address, or a copy of a real one. A payment is own only with its
    /// sent mark. A journal or marks that do not read name nothing.
    async fn mark_own_unconfirmed(&self, wallet_id: WalletId, snapshot: &mut CoinSnapshot) {
        use crate::platform::shielded_kept::Standing;
        let unsettled = |c: &WalletCoin| !c.utxo.is_confirmed && !c.utxo.is_instantlocked;
        if !snapshot.coins.iter().any(unsettled) {
            return;
        }
        // An unlock already spent still decides whether the payments built
        // on it are the wallet's own.
        let tainted = (self.hub.history).read_wallet(&wallet_id, |h| trust_on_unlock(&h.txs));
        for coin in &mut snapshot.coins {
            if unsettled(coin) && tainted.contains(&coin.utxo.outpoint.txid) {
                coin.utxo.is_trusted = false;
            }
        }
        let unlock_pending = !tainted.is_empty();
        let own_unlocks: HashSet<Txid> = if unlock_pending {
            let awaited: Vec<_> = crate::platform::shielded_kept::own_payouts(self, wallet_id)
                .await
                .into_iter()
                .map(|(a, _)| a)
                .collect();
            let owned: HashSet<dashcore::ScriptBuf> = match self.wallet(&wallet_id).await {
                Ok(wallet) => match crate::wallet_read::info_of(&wallet).await {
                    Ok(state) => crate::history_ops::owned_scripts(&state)
                        .into_keys()
                        .collect(),
                    Err(_) => HashSet::new(),
                },
                Err(_) => HashSet::new(),
            };
            let tip = snapshot.height;
            let unlocks = (self.hub.history).read_wallet(&wallet_id, |h| {
                let unlocks = crate::history::unlocks_paying(&h.txs, |s| owned.contains(s));
                (unlocks.into_iter())
                    .map(|u| {
                        let standing = h
                            .txs
                            .get(&u.outpoint.txid)
                            .map_or(Standing::Dead, |e| unlock_standing(e, tip));
                        (u, standing)
                    })
                    .collect::<Vec<_>>()
            });
            crate::platform::shielded_kept::own_unlocks(&awaited, unlocks)
        } else {
            HashSet::new()
        };
        let scope = wallet_id.to_string();
        let sent: HashSet<Txid> = match self
            .appdb_op(move |db| {
                db.settings_with_prefix_lossy(&scope, crate::tx_actions::SENT_PREFIX)
            })
            .await
        {
            Ok(rows) => (rows.into_iter())
                .filter_map(|(key, _)| {
                    Txid::from_str(&key[crate::tx_actions::SENT_PREFIX.len()..]).ok()
                })
                .collect(),
            Err(e) => {
                tracing::warn!(wallet_id = %wallet_id, error = %e, "the sent marks could not be read: no payment counts as the wallet's own");
                HashSet::new()
            }
        };
        let own = (self.hub.history)
            .read_wallet(&wallet_id, |h| own_unmined(&h.txs, &own_unlocks, &sent));
        for coin in &mut snapshot.coins {
            coin.own_unconfirmed = unsettled(coin) && own.contains(&coin.utxo.outpoint.txid);
        }
    }

    /// Coin control list of `wallet_id`, largest first (dash-qt's default
    /// sort), with each CoinJoin denomination's mixing rounds (dash-qt's
    /// "Mixing Rounds" column, the input-chain walk; `None` shows "n/a").
    /// `fully_mixed_only` lists the CoinJoin page's coins (QT-071): fully
    /// mixed denominations by the QT-043 rule.
    pub async fn utxos(
        self: &Arc<Self>,
        wallet_id: WalletId,
        filter: CoinFilter,
    ) -> Result<Vec<CoinInfo>, EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            let can_spend =
                this.refuse_while_restored().is_ok() && this.vault.has_wallet_secret(&wallet_id.0);
            let view = this.read_mix_view(wallet_id).await?;
            let id = wallet_id.to_string();
            let labels: HashMap<String, String> = this
                .appdb_op(move |db| Ok(db.labels(&id, LabelKind::Address)?.into_iter().collect()))
                .await?;
            let height = view.height;
            let (restore_outputs, restore_inputs) =
                (this.hub.history).read_wallet(&wallet_id, |h| h.restore_held_coins());
            let mut rows: Vec<CoinInfo> = view
                .coins
                .iter()
                .filter(|m| filter.include_locked || !m.coin.user_locked)
                .filter(|m| !filter.fully_mixed_only || (m.denominated() && m.fully_mixed))
                .map(|m| {
                    let c = &m.coin;
                    let u = &c.utxo;
                    let address = u.address.to_string();
                    CoinInfo {
                        outpoint: u.outpoint,
                        label: labels.get(&address).cloned(),
                        address,
                        amount: u.value(),
                        confirmations: u.confirmations(height),
                        block_height: u.is_confirmed.then_some(u.height),
                        timestamp: c.block_time,
                        instant_locked: u.is_instantlocked,
                        chain_locked: c.chain_locked,
                        user_locked: c.user_locked,
                        dust_locked: c.dust_locked,
                        masternode_held: view.masternode_held.contains(&u.outpoint),
                        reserved: c.reserved,
                        is_change: c.is_change,
                        is_coinbase: u.is_coinbase,
                        coinjoin_denominated: m.denominated(),
                        coinjoin_rounds: (m.denominated() && m.rounds >= 0)
                            .then_some(m.rounds as u32),
                        coinjoin_account: c.coinjoin_account,
                        spendable: can_spend && c.chosen_selectable(height),
                        asset_lock_spendable: c.asset_lock_selectable(height) && !c.costs_a_lock(),
                        excluded: c.excluded,
                        pending_unproven: restore_outputs.contains(&u.outpoint.txid)
                            || restore_inputs.contains(&u.outpoint),
                        received_unconfirmed: c.received_unconfirmed(),
                    }
                })
                .filter(|row| {
                    filter
                        .min_confirmations
                        .is_none_or(|n| row.confirmations >= n)
                })
                .collect();
            rows.sort_by(|a, b| b.amount.cmp(&a.amount).then(a.outpoint.cmp(&b.outpoint)));
            Ok(rows)
        })
        .await
    }

    /// Checks that every outpoint is an unspent output of the wallet.
    async fn require_unspent(
        &self,
        wallet_id: WalletId,
        outpoints: &[OutPoint],
    ) -> Result<(), EngineError> {
        let wallet = self.wallet(&wallet_id).await?;
        let unspent: HashSet<OutPoint> = {
            let state = crate::wallet_read::info_of(&wallet).await?;
            read_coins(&state.core_wallet)
                .coins
                .into_iter()
                .map(|c| c.utxo.outpoint)
                .collect()
        };
        match outpoints.iter().find(|o| !unspent.contains(o)) {
            Some(o) => Err(EngineError::OutpointNotFound(*o)),
            None => Ok(()),
        }
    }

    /// "Lock unspent" (QT-070): excludes the outpoints from automatic
    /// selection and coin control until unlocked. Persisted. Holds the
    /// wallet's coin fence across its check and write, so it waits for a
    /// build that read the coins before it to reserve its inputs (module
    /// doc).
    pub async fn lock_outpoints(
        self: &Arc<Self>,
        wallet_id: WalletId,
        outpoints: Vec<OutPoint>,
    ) -> Result<(), EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            let _fence = this.coin_fence(wallet_id).await?;
            this.require_unspent(wallet_id, &outpoints).await?;
            let id = wallet_id.to_string();
            this.appdb_op(move |db| {
                let now = now_secs();
                for o in &outpoints {
                    let (txid, vout) = lock_key(o);
                    db.lock_manual(&id, &txid, vout, now)?;
                }
                Ok(())
            })
            .await
        })
        .await
    }

    /// "Unlock unspent": deletes a user lock or releases a dust lock (which
    /// dust protection then leaves alone). A masternode collateral is
    /// locked again by the next coin read or follower pass, where Core keeps
    /// the unlock until a restart: only `release-collateral` frees one. An
    /// outpoint that is neither locked nor an unspent output is
    /// `OutpointNotFound`; one a masternode
    /// row holds (a ProTx operation's inputs, a shared session's
    /// reservation, MG-04b BL-346) is refused and nothing is unlocked; an
    /// operation abandoned in Activity holds nothing (MG-10 §1.10, D49). Under
    /// the coin fence, as "Lock unspent": rows take coins only under it.
    pub async fn unlock_outpoints(
        self: &Arc<Self>,
        wallet_id: WalletId,
        outpoints: Vec<OutPoint>,
    ) -> Result<(), EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            let _fence = this.coin_fence(wallet_id).await?;
            let id = wallet_id.to_string();
            let keys: Vec<(String, u32)> = outpoints.iter().map(lock_key).collect();
            let active: HashSet<(String, u32)> = this
                .appdb_op({
                    let id = id.clone();
                    move |db| {
                        Ok(db
                            .locks(&id)?
                            .into_iter()
                            .filter(|r| r.is_locked())
                            .map(|r| (r.txid, r.vout))
                            .collect())
                    }
                })
                .await?;
            let unlisted: Vec<OutPoint> = outpoints
                .iter()
                .zip(&keys)
                .filter(|(_, k)| !active.contains(*k))
                .map(|(o, _)| *o)
                .collect();
            this.require_unspent(wallet_id, &unlisted).await?;
            // An operation whose transaction was abandoned holds nothing
            // (MG-10 §1.10, D49): settled first, also after a restart. A
            // held coin then refuses with the settling's failure, if any.
            let settled = (this.settle_operation_locks(wallet_id).await).map_err(|e| {
                EngineError::Storage(format!("releasing a masternode transaction's coins: {e}"))
            });
            this.appdb_op(move |db| {
                let held = db.held_outpoints(&id, dw_appdb::Holder::None)?;
                if keys.iter().any(|k| held.contains(k)) {
                    return Ok(Err(settled.err().unwrap_or_else(|| {
                        EngineError::InvalidArgument(
                            "the coin is reserved by a masternode transaction".into(),
                        )
                    })));
                }
                let now = now_secs();
                for (txid, vout) in &keys {
                    db.unlock(&id, txid, *vout, now)?;
                }
                Ok(Ok(()))
            })
            .await?
        })
        .await
    }

    /// Outpoints currently locked (user or dust), oldest first.
    pub async fn locked_outpoints(
        self: &Arc<Self>,
        wallet_id: WalletId,
    ) -> Result<Vec<OutPoint>, EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            let locks = this.locked_coins(wallet_id).await?;
            Ok(locks.into_iter().map(|(coin, _)| coin).collect())
        })
        .await
    }

    /// The coins a lock holds now, oldest first, and whose it is.
    pub(crate) async fn locked_coins(
        &self,
        wallet_id: WalletId,
    ) -> Result<Vec<(OutPoint, LockReason)>, EngineError> {
        let wallet = self.wallet(&wallet_id).await?;
        let candidates = {
            let state = crate::wallet_read::info_of(&wallet).await?;
            dust_candidates(&read_coins(&state.core_wallet).coins)
        };
        let id = wallet_id.to_string();
        let locks = self
            .appdb_op(move |db| standing_locks(db, &id, &dust_now(db, candidates)?))
            .await?;
        (locks.into_iter())
            .map(|((txid, vout), reason)| match Txid::from_str(&txid) {
                Ok(txid) => Ok((OutPoint::new(txid, vout), reason)),
                Err(_) => Err(EngineError::Storage(format!("bad lock txid {txid:?}"))),
            })
            .collect()
    }

    /// "Spend unconfirmed funds" (QT-065, owner ruling 2026-12-12): whether
    /// an ordinary payment's automatic selection may spend the wallet's own
    /// unconfirmed coins once the trusted ones fall short; never a coin
    /// someone else sent before it is final. Default `true`. Off, it
    /// spends confirmed or InstantSend-locked coins only (Dash Core's
    /// `-spendzeroconfchange=0`).
    pub async fn spend_unconfirmed_change(self: &Arc<Self>) -> Result<bool, EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            this.manager()?;
            this.spends_unconfirmed().await
        })
        .await
    }

    /// [`Self::spend_unconfirmed_change`] for a call already admitted.
    pub(crate) async fn spends_unconfirmed(&self) -> Result<bool, EngineError> {
        self.appdb_op(|db| {
            Ok(db
                .setting(GLOBAL_SCOPE, SPEND_UNCONFIRMED_CHANGE_KEY)?
                .as_deref()
                != Some("0"))
        })
        .await
    }

    /// Turns "Spend unconfirmed funds" on or off. The change takes effect
    /// the next time the wallet's coins are read.
    pub async fn set_spend_unconfirmed_change(
        self: &Arc<Self>,
        on: bool,
    ) -> Result<(), EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            this.manager()?;
            this.appdb_op(move |db| {
                db.set_setting(
                    GLOBAL_SCOPE,
                    SPEND_UNCONFIRMED_CHANGE_KEY,
                    if on { None } else { Some("0") },
                )
            })
            .await
        })
        .await
    }

    /// Dust attack protection threshold in duffs (`None` = off; QT-075).
    pub async fn dust_protection(self: &Arc<Self>) -> Result<Option<u64>, EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            this.manager()?;
            this.appdb_op(dust_limit).await
        })
        .await
    }

    /// Turns dust protection on (1…1,000,000 duffs) or off. Coins are locked
    /// the next time the wallet's coins are read; off, or below a coin's
    /// value, no lock it made holds that coin.
    pub async fn set_dust_protection(
        self: &Arc<Self>,
        threshold: Option<u64>,
    ) -> Result<(), EngineError> {
        if let Some(t) = threshold
            && !(1..=DUST_PROTECTION_MAX).contains(&t)
        {
            return Err(EngineError::InvalidArgument(format!(
                "dust threshold {t} is outside 1..={DUST_PROTECTION_MAX}"
            )));
        }
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            this.manager()?;
            this.appdb_op(move |db| {
                db.set_setting(
                    GLOBAL_SCOPE,
                    DUST_PROTECTION_KEY,
                    threshold.map(|t| t.to_string()).as_deref(),
                )
            })
            .await
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DENOMINATION: u64 = dw_coinjoin::denoms::DENOMINATIONS[2];

    /// Recomputes the wallet's balance, as a block or transaction does, and
    /// hands it to the hub, as that event does.
    async fn wallet_event(s: &NetworkSession, w: WalletId) {
        let manager = s.manager().unwrap();
        {
            let wm = manager.wallet_manager_arc();
            let mut wm = wm.write().await;
            wm.get_wallet_info_mut(&w.0)
                .unwrap()
                .core_wallet
                .update_balance();
        }
        s.refresh_wallet_state(&manager, w).await;
    }

    fn confirmed(s: &NetworkSession, w: WalletId) -> u64 {
        s.hub.wallet_state(&w).unwrap().balance.confirmed()
    }

    /// What the library counts as confirmed and free, which the app doesn't
    /// take while a funding holds its locks.
    async fn counted(s: &NetworkSession, w: WalletId) -> u64 {
        let wallet = s.wallet(&w).await.unwrap();
        let state = wallet.state().await;
        state.core_wallet.balance().confirmed()
    }

    async fn locked(s: &NetworkSession, w: WalletId, outpoint: OutPoint) -> Option<bool> {
        let wallet = s.wallet(&w).await.unwrap();
        let state = wallet.state().await;
        (state.core_wallet.accounts.standard_bip44_accounts[&0].utxos)
            .get(&outpoint)
            .map(|u| u.is_locked)
    }

    /// Takes the funding fence and locks the BIP44 denominations, as a
    /// Shielded, top-up or registration funding does.
    async fn funding_fence(s: &Arc<NetworkSession>, w: WalletId) -> CoinFence {
        let fence = s.coin_fence(w).await.unwrap();
        let snapshot = s.fenced_coins(&fence).await.unwrap();
        (s.exclude_funding_under_fence(&fence, &snapshot).await).unwrap();
        fence
    }

    /// An asset lock keeps every coin it doesn't take, and the denominations,
    /// locked while it is built. None of that reaches the app's balance: not
    /// with the library's event, nor a read or a refresh of the wallet. What
    /// arrives meanwhile counts once the fence drops, with no further event.
    #[test]
    fn a_funding_fence_never_shows_its_locks_in_the_balance() {
        const COIN: u64 = 100_000_000;
        const ARRIVES: u64 = 10_000_000;
        let f = crate::platform::lease::session_tests::fixture(false);
        f.credit(1, COIN);
        f.credit(2, 2 * COIN);
        f.credit(3, DENOMINATION);
        let (s, w) = (Arc::clone(&f.session), f.wallet);
        let inner = Arc::clone(&s);
        f.engine
            .block_on(s.on_runtime(async move {
                wallet_event(&inner, w).await;
                let shown = || inner.hub.wallet_state(&w).unwrap().balances();
                let before = shown();
                assert_eq!(before.confirmed, 3 * COIN + DENOMINATION);
                let manager = inner.manager()?;
                let wm = manager.wallet_manager_arc();
                let mut queue = wm.read().await.subscribe_events();
                let fence = funding_fence(&inner, w).await;
                let snapshot = inner.fenced_coins(&fence).await?;
                let (taken, _) = snapshot.lock_coins(COIN);
                assert_eq!(taken.len(), 1);
                (inner.exclude_unchosen_under_fence(&fence, &snapshot, &taken)).await?;
                arrival(&inner, w, ARRIVES).await;
                let event = queue.try_recv().expect("the library emitted an event");
                {
                    let wm = wm.read().await;
                    let core = &wm.get_wallet_info(&w.0).unwrap().core_wallet;
                    assert!(core.balance().locked() >= COIN + DENOMINATION);
                }
                inner.hub.apply_wallet_event(&event);
                assert_eq!(shown(), before, "the event");
                inner.reread_balances(w).await;
                assert_eq!(shown(), before, "a read");
                wallet_event(&inner, w).await;
                assert_eq!(shown(), before, "a refresh");
                drop(fence);
                until(|| shown() != before).await;
                let after = shown();
                assert_eq!(after.locked, 0);
                assert_eq!(after.confirmed, before.confirmed);
                assert_eq!(after.unconfirmed, before.unconfirmed + ARRIVES);
                Ok(())
            }))
            .unwrap();
    }

    /// Waits for `ok`: a release put off while the manager is read, or a read
    /// of the balances, still runs.
    async fn until(ok: impl Fn() -> bool) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while !ok() && std::time::Instant::now() < deadline {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }

    /// The library hears of a payment of `duffs` to the wallet.
    async fn arrival(s: &NetworkSession, w: WalletId, duffs: u64) {
        use platform_wallet::key_wallet_manager::WalletInterface;
        let wallet = s.wallet(&w).await.unwrap();
        let to = (wallet.core().next_receive_address_for_account(0).await).unwrap();
        let tx = dashcore::Transaction {
            version: 2,
            lock_time: 0,
            input: vec![dashcore::TxIn {
                previous_output: OutPoint::new(
                    dashcore::hashes::Hash::from_byte_array([0xee; 32]),
                    (duffs / 1_000_000) as u32,
                ),
                ..Default::default()
            }],
            output: vec![dashcore::TxOut {
                value: duffs,
                script_pubkey: to.script_pubkey(),
            }],
            special_transaction_payload: None,
        };
        let wm = s.manager().unwrap().wallet_manager_arc();
        (wm.write().await)
            .process_mempool_transaction(&tx, None)
            .await;
    }

    /// A wallet event the library emitted while a funding held its locks,
    /// delivered from its queue only after the fence dropped, carries the
    /// balance without the denominations; the app never shows it.
    #[test]
    fn a_wallet_event_queued_across_the_fence_release_leaves_the_balance_whole() {
        let f = crate::platform::lease::session_tests::fixture(false);
        f.credit(1, 100_000_000);
        f.credit(2, DENOMINATION);
        let (s, w) = (Arc::clone(&f.session), f.wallet);
        let inner = Arc::clone(&s);
        let before = f
            .engine
            .block_on(s.on_runtime(async move {
                wallet_event(&inner, w).await;
                let before = confirmed(&inner, w);
                let manager = inner.manager()?;
                let wm = manager.wallet_manager_arc();
                let mut queue = wm.read().await.subscribe_events();
                let fence = funding_fence(&inner, w).await;
                arrival(&inner, w, 10_000_000).await;
                let queued = queue.try_recv().expect("the library emitted an event");
                drop(fence);
                inner.hub.apply_wallet_event(&queued);
                assert_eq!(confirmed(&inner, w), before);
                Ok(before)
            }))
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while confirmed(&s, w) != before {
            assert!(
                std::time::Instant::now() < deadline,
                "confirmed {} after the queued event, {before} before",
                confirmed(&s, w)
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    /// Two fundings in a row, the first's release put off while the manager is
    /// read: it ends only its own hold. The second's locks show neither, and
    /// its release hands over the balance.
    #[test]
    fn a_funding_right_after_another_holds_the_balance_for_itself() {
        let f = crate::platform::lease::session_tests::fixture(false);
        f.credit(1, 100_000_000);
        f.credit(2, DENOMINATION);
        let (s, w) = (Arc::clone(&f.session), f.wallet);
        let inner = Arc::clone(&s);
        f.engine
            .block_on(s.on_runtime(async move {
                wallet_event(&inner, w).await;
                let shown = || inner.hub.wallet_state(&w).unwrap().balances();
                let before = shown();
                let wm = inner.manager()?.wallet_manager_arc();
                let first = funding_fence(&inner, w).await;
                let reading = wm.read().await;
                drop(first);
                let next = {
                    let inner = Arc::clone(&inner);
                    tokio::spawn(async move { funding_fence(&inner, w).await })
                };
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                assert!(!next.is_finished(), "the first fence is still held");
                drop(reading);
                let second = next.await.unwrap();
                arrival(&inner, w, 10_000_000).await;
                wallet_event(&inner, w).await;
                inner.reread_balances(w).await;
                assert_eq!(shown(), before);
                drop(second);
                until(|| shown() != before).await;
                assert_eq!(shown().confirmed, before.confirmed);
                assert_eq!(shown().unconfirmed, before.unconfirmed + 10_000_000);
                Ok(())
            }))
            .unwrap();
    }

    /// A wallet with a coin the library keeps locked: every event's balance
    /// has a locked share and goes through a read, which shows it.
    #[test]
    fn an_event_shows_its_payment_in_a_wallet_with_a_locked_coin() {
        let f = crate::platform::lease::session_tests::fixture(false);
        f.credit(1, 100_000_000);
        let kept = f.credit(2, 200_000_000);
        let (s, w) = (Arc::clone(&f.session), f.wallet);
        let inner = Arc::clone(&s);
        f.engine
            .block_on(s.on_runtime(async move {
                let wallet = inner.wallet(&w).await?;
                assert!(wallet.lock_outpoint(kept).await.unwrap());
                wallet_event(&inner, w).await;
                let wm = inner.manager()?.wallet_manager_arc();
                let mut queue = wm.read().await.subscribe_events();
                let shown = || inner.hub.wallet_state(&w).unwrap().balances();
                for arrived in [10_000_000, 30_000_000] {
                    let before = shown();
                    arrival(&inner, w, arrived).await;
                    inner.hub.apply_wallet_event(&queue.try_recv().unwrap());
                    until(|| shown() != before).await;
                    assert_eq!(shown().unconfirmed, before.unconfirmed + arrived);
                    assert_eq!(shown().locked, 200_000_000);
                    assert_eq!(shown().confirmed, 100_000_000);
                }
                Ok(())
            }))
            .unwrap();
    }

    /// A fence released after its wallet was unloaded hands the hub nothing:
    /// no state comes back for the closed wallet.
    #[test]
    fn a_fence_released_after_an_unload_leaves_the_closed_wallet_alone() {
        let f = crate::platform::lease::session_tests::fixture(false);
        f.credit(1, 100_000_000);
        f.credit(2, DENOMINATION);
        let (s, w) = (Arc::clone(&f.session), f.wallet);
        let inner = Arc::clone(&s);
        f.engine
            .block_on(s.on_runtime(async move {
                wallet_event(&inner, w).await;
                let fence = funding_fence(&inner, w).await;
                inner.hub.unload_wallet(&w);
                drop(fence);
                Ok(())
            }))
            .unwrap();
        assert!(s.hub.wallet_state(&w).is_none());
    }

    /// A denomination another wallet on the seed spent while a funding held
    /// it locked, given back after the fence dropped (a reorg, a dropped
    /// transaction), comes back unlocked: the release takes it out of the
    /// wallet's lock set though the coin was gone, and the next funding
    /// locks and releases it again.
    #[test]
    fn a_denomination_spent_and_given_back_around_a_fence_ends_unlocked() {
        let f = crate::platform::lease::session_tests::fixture(false);
        f.credit(1, 100_000_000);
        let denom = f.credit(2, DENOMINATION);
        let (s, w) = (Arc::clone(&f.session), f.wallet);
        let inner = Arc::clone(&s);
        let (kept_in_lock_set, returned_locked, relocked, after, balance) = f
            .engine
            .block_on(s.on_runtime(async move {
                wallet_event(&inner, w).await;
                let before = confirmed(&inner, w);
                let fence = funding_fence(&inner, w).await;
                let spent = {
                    let wallet = inner.wallet(&w).await.unwrap();
                    let mut state = wallet.state_mut().await;
                    let account = (state.core_wallet.accounts.standard_bip44_accounts)
                        .get_mut(&0)
                        .unwrap();
                    account.utxos.remove(&denom).unwrap()
                };
                drop(fence);
                let kept_in_lock_set = {
                    let wallet = inner.wallet(&w).await.unwrap();
                    let state = wallet.state().await;
                    state.core_wallet.is_outpoint_locked(&denom)
                };
                {
                    let wallet = inner.wallet(&w).await.unwrap();
                    let mut state = wallet.state_mut().await;
                    let account = (state.core_wallet.accounts.standard_bip44_accounts)
                        .get_mut(&0)
                        .unwrap();
                    account.utxos.insert(denom, spent);
                }
                wallet_event(&inner, w).await;
                let returned_locked = locked(&inner, w, denom).await;
                let second = funding_fence(&inner, w).await;
                let relocked = locked(&inner, w, denom).await;
                drop(second);
                let after = locked(&inner, w, denom).await;
                Ok((
                    kept_in_lock_set,
                    returned_locked,
                    relocked,
                    after,
                    (before, confirmed(&inner, w)),
                ))
            }))
            .unwrap();
        assert!(!kept_in_lock_set);
        assert_eq!(returned_locked, Some(false));
        assert_eq!(relocked, Some(true));
        assert_eq!(after, Some(false));
        assert_eq!(balance.1, balance.0);
    }

    /// A wallet with a coin in an account of every kind, and the coins.
    fn a_coin_in_every_account() -> (ManagedWalletInfo, Vec<OutPoint>) {
        use key_wallet::account::account_collection::DashpayAccountKey;
        use key_wallet::managed_account::managed_account_collection::ManagedAccountCollection;
        let f = crate::platform::lease::session_tests::fixture(false);
        f.credit(1, 100_000_000);
        let (s, w) = (Arc::clone(&f.session), f.wallet);
        let inner = Arc::clone(&s);
        let mut core = (f.engine)
            .block_on(s.on_runtime(async move {
                let wallet = inner.wallet(&w).await.unwrap();
                Ok(wallet.state().await.core_wallet.clone())
            }))
            .unwrap();
        // Each field by name: a new kind of account does not compile here until
        // it has its coin.
        let ManagedAccountCollection {
            standard_bip44_accounts,
            standard_bip32_accounts,
            coinjoin_accounts,
            dashpay_receival_accounts,
            dashpay_external_accounts,
            identity_registration: _,
            identity_topup: _,
            identity_topup_not_bound: _,
            identity_invitation: _,
            asset_lock_address_topup: _,
            asset_lock_shielded_address_topup: _,
            provider_voting_keys: _,
            provider_owner_keys: _,
            provider_operator_keys: _,
            provider_platform_keys: _,
            platform_payment_accounts: _,
        } = &mut core.accounts;
        let main = standard_bip44_accounts[&0].clone();
        let (_, coin) = main.utxos.iter().next().unwrap();
        let mut made = 0;
        let mut account = || {
            made += 1;
            let mut account = main.clone();
            account.utxos.clear();
            for vout in 0..2 {
                let mut coin = coin.clone();
                coin.outpoint = OutPoint::new(Txid::from_byte_array([made; 32]), vout);
                coin.txout.value = u64::from(made) * 10 + u64::from(vout) + 1_000_000;
                account.utxos.insert(coin.outpoint, coin);
            }
            account
        };
        let contact = DashpayAccountKey {
            index: 0,
            user_identity_id: [1; 32],
            friend_identity_id: [2; 32],
        };
        standard_bip44_accounts.insert(0, account());
        standard_bip44_accounts.insert(7, account());
        standard_bip32_accounts.insert(0, account());
        coinjoin_accounts.insert(0, account());
        dashpay_receival_accounts.insert(contact, account());
        dashpay_external_accounts.insert(contact, account());
        core.update_balance();
        let coins = (1..=made)
            .flat_map(|n| [0, 1].map(|vout| OutPoint::new(Txid::from_byte_array([n; 32]), vout)))
            .collect();
        (core, coins)
    }

    /// Everything a lock changes: each coin's flag, each account's balance, the
    /// lock set and the wallet's balance.
    fn lock_state(core: &ManagedWalletInfo) -> impl PartialEq + std::fmt::Debug + use<> {
        let a = &core.accounts;
        let accounts = (a.standard_bip44_accounts.values())
            .chain(a.standard_bip32_accounts.values())
            .chain(a.coinjoin_accounts.values())
            .chain(a.dashpay_receival_accounts.values())
            .chain(a.dashpay_external_accounts.values());
        let accounts: Vec<_> = accounts
            .map(|a| {
                let coins = (a.utxos.iter()).map(|(o, u)| (*o, u.outpoint, u.is_locked, u.value()));
                (coins.collect::<Vec<_>>(), format!("{:?}", a.balance))
            })
            .collect();
        (
            accounts,
            core.locked_outpoints().clone(),
            format!("{:?}", core.balance()),
        )
    }

    /// Locks and unlocks with one recount leave the wallet as the library's own
    /// do, which recount for each coin: in accounts of every kind, for a coin
    /// locked before, one the wallet does not have and one named twice.
    #[test]
    fn one_recount_leaves_what_one_for_each_coin_does() {
        let (mut one, coins) = a_coin_in_every_account();
        assert_eq!(coins.len(), 12);
        let theirs = coins[1];
        let unknown = OutPoint::new(Txid::from_byte_array([99; 32]), 0);
        assert!(one.lock_outpoint(theirs));
        let mut each = one.clone();

        let mut asked: Vec<_> = (coins.iter().copied()).filter(|o| o.vout == 0).collect();
        asked.extend([theirs, unknown, coins[0], unknown]);
        let lock = |core: &mut ManagedWalletInfo| -> Vec<OutPoint> {
            (asked.iter().copied())
                .filter(|o| core.lock_outpoint(*o))
                .collect()
        };
        let (took, expected) = (with_one_recount(&mut one, lock), lock(&mut each));
        assert_eq!(took, expected);
        assert!(!took.contains(&theirs));
        assert_eq!(took.len(), 7);
        assert_eq!(lock_state(&one), lock_state(&each));
        assert_ne!(one.balance().confirmed(), 0);

        // What a build releases is what it locked: the earlier lock stays.
        let again = [took.as_slice(), &[took[0], unknown, coins[3]]].concat();
        let unlock = |core: &mut ManagedWalletInfo| -> Vec<bool> {
            again.iter().map(|o| core.unlock_outpoint(o)).collect()
        };
        let (freed, expected) = (with_one_recount(&mut one, unlock), unlock(&mut each));
        assert_eq!(freed, expected);
        assert_eq!(freed.iter().filter(|f| **f).count(), took.len());
        assert_eq!(one.locked_outpoints().iter().collect::<Vec<_>>(), [&theirs]);
        assert_eq!(lock_state(&one), lock_state(&each));
    }

    /// A panic while the coins are set aside gives them back.
    #[test]
    fn coins_set_aside_come_back_after_a_panic() {
        let (mut core, coins) = a_coin_in_every_account();
        let mut expected = core.clone();
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            with_one_recount(&mut core, |c| {
                assert!(
                    c.accounts
                        .all_funding_accounts()
                        .iter()
                        .all(|a| a.utxos.is_empty())
                );
                c.lock_outpoint(coins[0]);
                panic!("in the middle");
            })
        }));
        assert!(panicked.is_err());
        expected.lock_outpoint(coins[0]);
        assert_eq!(lock_state(&core), lock_state(&expected));
    }

    /// A denomination the wallet's lock set already held before a funding
    /// (a lock the library or the user made) stays locked when the
    /// funding's fence drops: the fence releases only its own locks.
    #[test]
    fn a_funding_fence_leaves_a_lock_it_did_not_make() {
        let f = crate::platform::lease::session_tests::fixture(false);
        f.credit(1, 100_000_000);
        let kept = f.credit(2, DENOMINATION);
        let other = f.credit(3, DENOMINATION);
        let (s, w) = (Arc::clone(&f.session), f.wallet);
        let inner = Arc::clone(&s);
        let (other_held, kept_locked, other_locked) = f
            .engine
            .block_on(s.on_runtime(async move {
                {
                    let wallet = inner.wallet(&w).await.unwrap();
                    let mut state = wallet.state_mut().await;
                    assert!(state.core_wallet.lock_outpoint(kept));
                }
                let fence = funding_fence(&inner, w).await;
                let other_held = locked(&inner, w, other).await;
                let reread = inner.fenced_coins(&fence).await.unwrap();
                assert_eq!(reread.masternode_held, HashSet::from([kept]));
                for coin in reread.coins {
                    assert_eq!(coin.utxo.is_locked, coin.utxo.outpoint == kept);
                }
                drop(fence);
                wallet_event(&inner, w).await;
                let wallet = inner.wallet(&w).await.unwrap();
                let state = wallet.state().await;
                Ok((
                    other_held,
                    state.core_wallet.is_outpoint_locked(&kept),
                    state.core_wallet.is_outpoint_locked(&other),
                ))
            }))
            .unwrap();
        assert_eq!(other_held, Some(true));
        assert!(kept_locked);
        assert!(!other_locked);
    }

    /// A denomination taken out of the wallet and given back while a
    /// funding's fence still holds it arrives locked, through the library's
    /// next balance refresh, and is free once the fence drops.
    #[test]
    fn a_denomination_given_back_under_the_fence_arrives_locked() {
        let f = crate::platform::lease::session_tests::fixture(false);
        f.credit(1, 100_000_000);
        let denom = f.credit(2, DENOMINATION);
        let (s, w) = (Arc::clone(&f.session), f.wallet);
        let inner = Arc::clone(&s);
        let (before, during, under, after, balance) = f
            .engine
            .block_on(s.on_runtime(async move {
                wallet_event(&inner, w).await;
                let before = confirmed(&inner, w);
                let fence = funding_fence(&inner, w).await;
                {
                    let wallet = inner.wallet(&w).await.unwrap();
                    let mut state = wallet.state_mut().await;
                    let account = (state.core_wallet.accounts.standard_bip44_accounts)
                        .get_mut(&0)
                        .unwrap();
                    let mut back = account.utxos.remove(&denom).unwrap();
                    back.is_locked = false;
                    account.utxos.insert(denom, back);
                }
                wallet_event(&inner, w).await;
                let under = locked(&inner, w, denom).await;
                let during = counted(&inner, w).await;
                drop(fence);
                wallet_event(&inner, w).await;
                let after = locked(&inner, w, denom).await;
                Ok((before, during, under, after, confirmed(&inner, w)))
            }))
            .unwrap();
        assert_eq!(under, Some(true));
        assert_eq!(during, before - DENOMINATION);
        assert_eq!(after, Some(false));
        assert_eq!(balance, before);
    }

    /// A build from BIP44 for `duffs` to the wallet's own next address;
    /// `None` when selection could not fund it.
    async fn build_from_bip44(
        s: &NetworkSession,
        w: WalletId,
        duffs: u64,
        strategy: key_wallet::wallet::managed_wallet_info::coin_selection::SelectionStrategy,
    ) -> Option<HashSet<OutPoint>> {
        use key_wallet::wallet::managed_wallet_info::transaction_building::AccountTypePreference;
        let to = (s.wallet(&w).await.unwrap().core())
            .next_receive_address_for_account(0)
            .await
            .unwrap();
        let wm = s.manager().unwrap().wallet_manager_arc();
        let mut wm = wm.write().await;
        let (wallet, info) = wm.get_wallet_and_info_mut(&w.0).unwrap();
        let wallet = wallet.clone();
        let built = info.core_wallet.build_unsigned_transaction(
            &wallet,
            &[AccountTypePreference::BIP44],
            0,
            vec![(to.as_unchecked().clone(), duffs)],
            key_wallet::wallet::managed_wallet_info::fee::FeeRate::new(crate::send::MIN_FEE_PER_KB),
            strategy,
        );
        built
            .ok()
            .map(|(tx, _)| tx.input.iter().map(|i| i.previous_output).collect())
    }

    /// Wallet `w`'s lock set as the library holds it (after a load: what
    /// its store handed back).
    async fn lock_set(s: &NetworkSession, w: WalletId) -> Vec<OutPoint> {
        s.wallet(&w)
            .await
            .unwrap()
            .locked_outpoints()
            .await
            .unwrap()
    }

    /// How many locks wallet.sqlite holds for wallet `w`.
    fn stored_locks(s: &NetworkSession, w: WalletId) -> i64 {
        let db = rusqlite::Connection::open_with_flags(
            s.data_dir().join(crate::session::WALLET_DB_FILE),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .unwrap();
        db.busy_timeout(std::time::Duration::from_secs(5)).unwrap();
        db.query_row(
            "SELECT COUNT(*) FROM core_locked_outpoints WHERE wallet_id = ?1",
            [&w.0[..]],
            |r| r.get(0),
        )
        .unwrap()
    }

    /// A denomination under a funding's fence stays locked through the
    /// library's own balance refresh and funding, both of which set every
    /// coin's lock flag from the lock set again: it is neither counted
    /// spendable nor selected, whatever the strategy, until the fence drops.
    #[test]
    fn a_fenced_denomination_stays_out_of_a_balance_refresh_and_a_funding() {
        use key_wallet::wallet::managed_wallet_info::coin_selection::SelectionStrategy;
        let f = crate::platform::lease::session_tests::fixture(false);
        f.credit(1, 100_000_000);
        let denom = f.credit(2, DENOMINATION);
        let (s, w) = (Arc::clone(&f.session), f.wallet);
        let inner = Arc::clone(&s);
        let needs_both = 100_000_000 + DENOMINATION / 2;
        let (before, during, flag, large, small, freed) = f
            .engine
            .block_on(s.on_runtime(async move {
                wallet_event(&inner, w).await;
                let before = confirmed(&inner, w);
                let fence = funding_fence(&inner, w).await;
                wallet_event(&inner, w).await;
                let during = counted(&inner, w).await;
                let flag = locked(&inner, w, denom).await;
                let large =
                    build_from_bip44(&inner, w, needs_both, SelectionStrategy::LargestFirst).await;
                let small =
                    build_from_bip44(&inner, w, 10_000, SelectionStrategy::SmallestFirst).await;
                drop(fence);
                let freed =
                    build_from_bip44(&inner, w, 10_000, SelectionStrategy::SmallestFirst).await;
                Ok((before, during, flag, large, small, freed))
            }))
            .unwrap();
        assert_eq!(during, before - DENOMINATION, "counted spendable");
        assert_eq!(flag, Some(true), "the refresh unlocked it");
        assert_eq!(large, None, "a build needing it was funded under the fence");
        let small = small.expect("the other coin funds a small build");
        assert!(
            !small.contains(&denom),
            "selected under the fence: {small:?}"
        );
        assert_eq!(
            freed,
            Some(HashSet::from([denom])),
            "not free once the fence dropped"
        );
    }

    /// A process that dies while a funding holds its fence leaves no hold:
    /// the fence's locks never reach wallet.sqlite, so after the restart the
    /// coin is free and the stored lock set holds only what the library
    /// itself locked and stored.
    #[test]
    fn a_fence_held_at_a_crash_leaves_no_lock_after_the_restart() {
        let mut f = crate::platform::lease::session_tests::fixture(false);
        f.credit(1, 100_000_000);
        let denom = f.credit(2, DENOMINATION);
        let stored = OutPoint::new(Txid::from_byte_array([0x7c; 32]), 0);
        let (s, w) = (Arc::clone(&f.session), f.wallet);
        let inner = Arc::clone(&s);
        let held = f
            .engine
            .block_on(s.on_runtime(async move {
                let wallet = inner.wallet(&w).await.unwrap();
                assert!(wallet.lock_outpoint(stored).await.unwrap());
                let fence = funding_fence(&inner, w).await;
                let held = lock_set(&inner, w).await;
                std::mem::forget(fence);
                Ok(held)
            }))
            .unwrap();
        assert!(held.contains(&denom) && held.contains(&stored), "{held:?}");
        assert_eq!(stored_locks(&s, w), 1);
        drop(s);
        f.reopen();
        let s = Arc::clone(&f.session);
        assert_eq!(stored_locks(&s, w), 1);
        assert_eq!(f.credit(2, DENOMINATION), denom);
        let inner = Arc::clone(&s);
        let (set, flag, balance) = f
            .engine
            .block_on(s.on_runtime(async move {
                wallet_event(&inner, w).await;
                let set = lock_set(&inner, w).await;
                Ok((set, locked(&inner, w, denom).await, confirmed(&inner, w)))
            }))
            .unwrap();
        assert_eq!(set, vec![stored]);
        assert_eq!(flag, Some(false));
        assert_eq!(balance, DENOMINATION);
    }

    /// A lock the library or the user set on a denomination before a
    /// funding's fence is not the fence's: its release leaves it locked,
    /// and wallet.sqlite still holds it after a restart.
    #[test]
    fn a_lock_set_before_the_fence_outlives_its_release() {
        let mut f = crate::platform::lease::session_tests::fixture(false);
        f.credit(1, 100_000_000);
        let denom = f.credit(2, DENOMINATION);
        let other = f.credit(3, DENOMINATION);
        let (s, w) = (Arc::clone(&f.session), f.wallet);
        let inner = Arc::clone(&s);
        let (during, after, other_after, set) = f
            .engine
            .block_on(s.on_runtime(async move {
                let wallet = inner.wallet(&w).await.unwrap();
                assert!(wallet.lock_outpoint(denom).await.unwrap());
                let fence = funding_fence(&inner, w).await;
                let during = locked(&inner, w, other).await;
                drop(fence);
                wallet_event(&inner, w).await;
                let after = locked(&inner, w, denom).await;
                let other_after = locked(&inner, w, other).await;
                Ok((during, after, other_after, lock_set(&inner, w).await))
            }))
            .unwrap();
        assert_eq!(during, Some(true), "the fence held the other denomination");
        assert_eq!(
            after,
            Some(true),
            "the release unlocked a lock it did not make"
        );
        assert_eq!(other_after, Some(false));
        assert_eq!(set, vec![denom]);
        assert_eq!(stored_locks(&s, w), 1);
        drop(s);
        f.reopen();
        let s = Arc::clone(&f.session);
        let inner = Arc::clone(&s);
        let set = f
            .engine
            .block_on(s.on_runtime(async move { Ok(lock_set(&inner, w).await) }))
            .unwrap();
        assert_eq!(set, vec![denom]);
        assert_eq!(stored_locks(&s, w), 1);
    }

    #[test]
    fn internal_chain_detection() {
        let change = key_wallet::DerivationPath::from_str("m/44'/1'/0'/1/7").unwrap();
        let receive = key_wallet::DerivationPath::from_str("m/44'/1'/0'/0/7").unwrap();
        assert!(is_internal_path(&change));
        assert!(!is_internal_path(&receive));
    }

    fn coin(seed: u8, send_account: bool) -> WalletCoin {
        let address = Address::new(
            dashcore::Network::Regtest,
            dashcore::address::Payload::PubkeyHash(dashcore::PubkeyHash::from_byte_array(
                [seed; 20],
            )),
        );
        let utxo = Utxo::new(
            OutPoint::new(Txid::from_byte_array([seed; 32]), 0),
            dashcore::TxOut {
                value: 1_000 * u64::from(seed),
                script_pubkey: address.script_pubkey(),
            },
            address,
            100,
            false,
        );
        WalletCoin {
            utxo,
            send_account,
            coinjoin_account: !send_account,
            counted_denomination: false,
            is_change: false,
            block_time: None,
            chain_locked: false,
            foreign_incoming: false,
            own_unconfirmed: false,
            user_locked: false,
            dust_locked: false,
            reserved: false,
            mixing_held: false,
            coinjoin_handoff: None,
            lock_input: false,
            unresolved_lock: false,
            awaiting_history: false,
            excluded: None,
        }
    }

    #[test]
    fn held_funding_coins_name_their_hold() {
        let user = WalletCoin {
            user_locked: true,
            ..coin(1, true)
        };
        let dust = WalletCoin {
            user_locked: true,
            dust_locked: true,
            ..coin(2, true)
        };
        let paying = WalletCoin {
            reserved: true,
            ..coin(3, true)
        };
        let paying_and_locked = WalletCoin {
            reserved: true,
            user_locked: true,
            dust_locked: true,
            ..coin(4, true)
        };
        let lock_input = WalletCoin {
            reserved: true,
            lock_input: true,
            ..coin(5, true)
        };
        let coinjoin = WalletCoin {
            user_locked: true,
            ..coin(6, false)
        };
        let mut free = coin(7, true);
        free.utxo.is_confirmed = true;
        let unresolved = WalletCoin {
            reserved: true,
            lock_input: true,
            unresolved_lock: true,
            awaiting_history: false,
            excluded: None,
            ..coin(8, true)
        };
        let snapshot = CoinSnapshot {
            height: 200,
            coins: vec![
                user.clone(),
                dust.clone(),
                paying.clone(),
                paying_and_locked.clone(),
                lock_input.clone(),
                free,
                coinjoin,
                unresolved.clone(),
            ],
            spend_unconfirmed: true,
            excluded: Default::default(),
            in_round: Vec::new(),
            masternode_held: Default::default(),
            masternode_operation_held: Default::default(),
        };
        let held: Vec<HeldCoin> = snapshot.funding_held_coins().collect();
        let expect = |c: &WalletCoin, hold| HeldCoin {
            outpoint: c.utxo.outpoint,
            value: c.utxo.value(),
            hold,
        };
        assert_eq!(
            held,
            [
                expect(&user, CoinHold::UserLock),
                expect(&dust, CoinHold::DustLock),
                expect(&paying, CoinHold::Reserved),
                expect(&paying_and_locked, CoinHold::Reserved),
                expect(&lock_input, CoinHold::Reserved),
                expect(&unresolved, CoinHold::UnresolvedLock),
            ]
        );
    }

    #[test]
    fn funding_policy_leaves_ordinary_holds_out_and_refuses_held_collateral() {
        let mut collateral = coin(9, true);
        collateral.utxo.txout.value = MASTERNODE_COLLATERAL;
        collateral.utxo.is_confirmed = true;
        collateral.reserved = true;
        let mut collateral_locked = coin(10, true);
        collateral_locked.utxo.txout.value = MASTERNODE_COLLATERAL;
        collateral_locked.user_locked = true;
        let operation = coin(11, true);
        let snapshot = CoinSnapshot {
            height: 200,
            coins: vec![
                coin(1, true),
                WalletCoin {
                    user_locked: true,
                    ..coin(2, true)
                },
                WalletCoin {
                    lock_input: true,
                    reserved: true,
                    ..coin(3, true)
                },
                collateral,
                collateral_locked,
                operation.clone(),
            ],
            spend_unconfirmed: true,
            excluded: Default::default(),
            in_round: Vec::new(),
            masternode_held: Default::default(),
            masternode_operation_held: [operation.utxo.outpoint].into_iter().collect(),
        };
        let policy = snapshot.funding_policy();
        assert_eq!(policy.refused.len(), 1);
        assert!(
            policy
                .refused
                .iter()
                .any(|c| c.outpoint == snapshot.coins[3].utxo.outpoint)
        );
        assert!(
            !policy
                .refused
                .iter()
                .any(|c| c.outpoint == snapshot.coins[5].utxo.outpoint)
        );
        assert!(policy.excluded.contains(&snapshot.coins[5].utxo.outpoint));
        assert!(policy.excluded.contains(&snapshot.coins[1].utxo.outpoint));
        assert!(policy.excluded.contains(&snapshot.coins[2].utxo.outpoint));
        assert!(!policy.excluded.contains(&snapshot.coins[0].utxo.outpoint));
    }

    #[test]
    fn funding_policy_lock_input_collateral_is_neither_refused_nor_fenced() {
        let mut tracked_collateral = coin(30, true);
        tracked_collateral.utxo.txout.value = MASTERNODE_COLLATERAL;
        tracked_collateral.utxo.is_confirmed = true;
        tracked_collateral.lock_input = true;
        tracked_collateral.reserved = true;
        let mut tracked_other = coin(31, true);
        tracked_other.utxo.is_confirmed = true;
        tracked_other.lock_input = true;
        tracked_other.reserved = true;
        let mut excluded_collateral = coin(32, true);
        excluded_collateral.utxo.txout.value = EVONODE_COLLATERAL;
        excluded_collateral.utxo.is_confirmed = true;
        excluded_collateral.excluded = Some(crate::withhold::ExclusionReason::RescanHold);
        let snapshot = CoinSnapshot {
            height: 200,
            coins: vec![tracked_collateral, tracked_other, excluded_collateral],
            spend_unconfirmed: true,
            excluded: Default::default(),
            in_round: Vec::new(),
            masternode_held: Default::default(),
            masternode_operation_held: Default::default(),
        };
        let policy = snapshot.funding_policy();
        assert!(policy.refused.is_empty());
        assert!(!policy.excluded.contains(&snapshot.coins[0].utxo.outpoint));
        assert!(policy.excluded.contains(&snapshot.coins[1].utxo.outpoint));
        assert!(!policy.excluded.contains(&snapshot.coins[2].utxo.outpoint));
    }

    #[test]
    fn funding_policy_unresolved_collateral_lock_input_still_refuses() {
        let mut unresolved = coin(37, true);
        unresolved.utxo.txout.value = MASTERNODE_COLLATERAL;
        unresolved.utxo.is_confirmed = true;
        unresolved.lock_input = true;
        unresolved.unresolved_lock = true;
        let snapshot = CoinSnapshot {
            height: 200,
            coins: vec![unresolved],
            spend_unconfirmed: true,
            excluded: Default::default(),
            in_round: Vec::new(),
            masternode_held: Default::default(),
            masternode_operation_held: Default::default(),
        };
        let policy = snapshot.funding_policy();
        assert_eq!(policy.refused.len(), 1);
        assert!(policy.excluded.is_empty());
    }

    #[test]
    fn funding_policy_a_coin_the_library_locked_is_left_out() {
        let mut library_locked = coin(38, true);
        library_locked.utxo.txout.value = MASTERNODE_COLLATERAL;
        library_locked.utxo.is_confirmed = true;
        library_locked.utxo.is_locked = true;
        let outpoint = library_locked.utxo.outpoint;
        let mut snapshot = CoinSnapshot {
            height: 200,
            coins: vec![library_locked],
            spend_unconfirmed: true,
            excluded: Default::default(),
            in_round: Vec::new(),
            masternode_held: [outpoint].into_iter().collect(),
            masternode_operation_held: Default::default(),
        };
        let policy = snapshot.funding_policy();
        assert!(policy.refused.is_empty());
        assert_eq!(policy.held.len(), 1);
        assert!(policy.excluded.contains(&outpoint));

        snapshot.coins[0].utxo.is_locked = false;
        assert_eq!(snapshot.funding_policy().refused, policy.held);
    }

    #[test]
    fn funding_policy_collateral_operation_session_and_history_holds_refuse_with_rows() {
        let mut operation = coin(33, true);
        operation.utxo.txout.value = MASTERNODE_COLLATERAL;
        operation.utxo.is_confirmed = true;
        operation.user_locked = true;
        let mut history = coin(34, true);
        history.utxo.txout.value = EVONODE_COLLATERAL;
        history.utxo.is_confirmed = true;
        history.dust_locked = true;
        history.awaiting_history = true;
        let mut session = coin(36, true);
        session.utxo.txout.value = MASTERNODE_COLLATERAL;
        session.utxo.is_confirmed = true;
        session.user_locked = true;
        let snapshot = CoinSnapshot {
            height: 200,
            coins: vec![operation.clone(), history.clone(), session.clone()],
            spend_unconfirmed: true,
            excluded: Default::default(),
            in_round: Vec::new(),
            masternode_held: Default::default(),
            masternode_operation_held: [operation.utxo.outpoint, session.utxo.outpoint]
                .into_iter()
                .collect(),
        };
        let policy = snapshot.funding_policy();
        assert_eq!(policy.refused.len(), 3);
        assert!(
            policy
                .refused
                .iter()
                .all(|c| c.value >= MASTERNODE_COLLATERAL)
        );
    }

    #[test]
    fn funding_policy_does_not_refuse_unavailable_collateral() {
        let mut arriving = coin(35, true);
        arriving.utxo.txout.value = MASTERNODE_COLLATERAL;
        arriving.utxo.is_confirmed = false;
        let snapshot = CoinSnapshot {
            height: 200,
            coins: vec![arriving],
            spend_unconfirmed: true,
            excluded: Default::default(),
            in_round: Vec::new(),
            masternode_held: Default::default(),
            masternode_operation_held: Default::default(),
        };
        let policy = snapshot.funding_policy();
        assert!(policy.refused.is_empty());
        assert!(policy.excluded.is_empty());
        assert_eq!(policy.held[0].hold, CoinHold::Unavailable);
    }

    #[test]
    fn funding_policy_keeps_free_and_tracked_collateral_usable() {
        let mut free = coin(20, true);
        free.utxo.txout.value = MASTERNODE_COLLATERAL;
        free.utxo.is_confirmed = true;
        let mut tracked = coin(21, true);
        tracked.utxo.txout.value = MASTERNODE_COLLATERAL;
        tracked.lock_input = true;
        tracked.utxo.is_confirmed = true;
        let mut held = coin(22, true);
        held.utxo.txout.value = MASTERNODE_COLLATERAL;
        held.user_locked = true;
        held.utxo.is_confirmed = true;
        let snapshot = CoinSnapshot {
            height: 200,
            coins: vec![free, tracked, held],
            spend_unconfirmed: true,
            excluded: Default::default(),
            in_round: Vec::new(),
            masternode_held: Default::default(),
            masternode_operation_held: Default::default(),
        };
        let policy = snapshot.funding_policy();
        assert!(policy.refused.is_empty());
        assert!(policy.excluded.contains(&snapshot.coins[2].utxo.outpoint));
        assert!(!policy.excluded.contains(&snapshot.coins[0].utxo.outpoint));
        assert!(!policy.excluded.contains(&snapshot.coins[1].utxo.outpoint));
    }

    #[test]
    fn funding_policy_does_not_fence_unavailable_or_excluded_coins() {
        let mut unavailable = coin(23, true);
        unavailable.utxo.is_confirmed = false;
        let mut excluded = coin(24, true);
        excluded.excluded = Some(crate::withhold::ExclusionReason::RescanHold);
        let snapshot = CoinSnapshot {
            height: 200,
            coins: vec![unavailable, excluded],
            spend_unconfirmed: true,
            excluded: Default::default(),
            in_round: Vec::new(),
            masternode_held: Default::default(),
            masternode_operation_held: Default::default(),
        };
        let policy = snapshot.funding_policy();
        assert!(policy.refused.is_empty());
        assert!(policy.excluded.is_empty());
        assert_eq!(policy.held.len(), 1);
        assert_eq!(policy.held[0].hold, CoinHold::Unavailable);
    }

    #[test]
    fn threshold_parsing() {
        assert_eq!(parse_threshold(None).unwrap(), None);
        assert_eq!(parse_threshold(Some("10000".into())).unwrap(), Some(10_000));
        assert!(parse_threshold(Some("x".into())).is_err());
    }

    #[test]
    fn test_qt_065_trusted_needs_is_trusted_for_unconfirmed_change() {
        let mut c = coin(1, true);
        c.is_change = true;
        c.utxo.is_confirmed = false;
        c.utxo.is_instantlocked = false;
        c.utxo.is_trusted = true;

        // With is_trusted on, the coin is trusted (spendable).
        assert!(c.trusted());
        assert!(c.trusted_spendable(100));

        // Clearing is_trusted (as coin_snapshot does when the setting is off)
        // makes it untrusted: not auto-selectable.
        c.utxo.is_trusted = false;
        assert!(!c.trusted());
        assert!(!c.trusted_spendable(100));

        // A confirmed coin stays trusted regardless.
        c.utxo.is_confirmed = true;
        assert!(c.trusted());

        // An InstantSend-locked coin stays trusted too.
        c.utxo.is_confirmed = false;
        c.utxo.is_instantlocked = true;
        assert!(c.trusted());
    }

    /// The eligibility truth table of an ordinary payment (owner ruling
    /// 2026-12-12): origin × hold × "Spend unconfirmed funds" × automatic
    /// selection (`auto_round`) or coin control (`chosen_selectable`).
    #[test]
    fn auto_round_truth_table() {
        use AutoRound::{OwnUnconfirmed as Own, Trusted};
        #[derive(Clone, Copy, Debug)]
        enum Origin {
            Confirmed,
            InstantLocked,
            TrustedChange,
            /// Change of the wallet's own payment on own unconfirmed coins.
            OwnChain,
            /// Change of the wallet's payment that spent a coin someone else
            /// sent, not yet locked: not own by Core's rule.
            TaintedChange,
            OwnUnlock,
            /// An asset unlock no own move names: maybe forged by a peer.
            UnknownUnlock,
            Received,
        }
        let make = |origin: Origin| {
            let mut c = coin(5, true);
            match origin {
                Origin::Confirmed => c.utxo.is_confirmed = true,
                Origin::InstantLocked => c.utxo.is_instantlocked = true,
                Origin::TrustedChange => {
                    c.is_change = true;
                    c.utxo.is_trusted = true;
                }
                Origin::OwnChain => {
                    c.is_change = true;
                    c.own_unconfirmed = true;
                }
                Origin::TaintedChange => c.is_change = true,
                Origin::OwnUnlock => {
                    c.foreign_incoming = true;
                    c.own_unconfirmed = true;
                }
                Origin::UnknownUnlock => c.foreign_incoming = true,
                Origin::Received => c.foreign_incoming = true,
            }
            c
        };
        // The snapshot's QT-065 off step: unconfirmed change loses its trust.
        let setting = |mut c: WalletCoin, on: bool| {
            if !on && c.is_change && !c.utxo.is_confirmed && !c.utxo.is_instantlocked {
                c.utxo.is_trusted = false;
            }
            c
        };
        let rows = [
            (Origin::Confirmed, Some(Trusted), Some(Trusted)),
            (Origin::InstantLocked, Some(Trusted), Some(Trusted)),
            (Origin::TrustedChange, Some(Trusted), None),
            (Origin::OwnChain, Some(Own), None),
            (Origin::TaintedChange, None, None),
            (Origin::OwnUnlock, Some(Own), None),
            (Origin::UnknownUnlock, None, None),
            (Origin::Received, None, None),
        ];
        for (origin, on, off) in rows {
            let free = make(origin);
            assert_eq!(
                setting(free.clone(), true).auto_round(100, true),
                on,
                "{origin:?} on"
            );
            assert_eq!(
                setting(free.clone(), false).auto_round(100, false),
                off,
                "{origin:?} off"
            );
            assert!(
                free.chosen_selectable(100),
                "{origin:?}: coin control picks it"
            );
            assert_eq!(
                free.auto_selectable(100),
                on == Some(Trusted),
                "{origin:?}: the trusted round"
            );
            // Every hold keeps it out of every round and out of coin control
            // (an excluded, restore-held, awaiting-history or lock-input coin
            // reads `reserved` in the snapshot).
            let held = [
                WalletCoin {
                    user_locked: true,
                    ..free.clone()
                },
                WalletCoin {
                    user_locked: true,
                    dust_locked: true,
                    ..free.clone()
                },
                WalletCoin {
                    reserved: true,
                    ..free.clone()
                },
                WalletCoin {
                    reserved: true,
                    excluded: Some(crate::ExclusionReason::PendingUnproven),
                    ..free.clone()
                },
            ];
            for c in held {
                for on in [true, false] {
                    assert_eq!(
                        setting(c.clone(), on).auto_round(100, on),
                        None,
                        "{origin:?} held"
                    );
                }
                assert!(
                    !c.chosen_selectable(100),
                    "{origin:?} held: not by hand either"
                );
            }
            // A denomination stays out of every automatic round; coin control
            // may still pick it.
            let denomination = WalletCoin {
                counted_denomination: true,
                ..free.clone()
            };
            assert_eq!(
                denomination.auto_round(100, true),
                None,
                "{origin:?} denomination"
            );
            // An immature coinbase is never spendable.
            let mut immature = free.clone();
            immature.utxo.is_coinbase = true;
            assert_eq!(immature.auto_round(150, true), None, "{origin:?} immature");
            assert!(!immature.chosen_selectable(150));
        }
    }

    /// Dash Core's `CachedTxIsTrusted` over the wallet's unmined history
    /// (`own_unmined`): an unlock is own only when its journal names it; a
    /// payment is own only when every input is the wallet's and each parent
    /// is final or own; a coin someone else sent taints what spends it.
    #[test]
    fn own_unmined_follows_dash_cores_trust_rule() {
        use crate::history::TxEntry;
        use key_wallet::transaction_checking::{BlockInfo, TransactionContext};
        let address = coin(1, true).utxo.address;
        let tx = |seed: u8, parents: &[OutPoint]| dashcore::Transaction {
            version: 2,
            lock_time: u32::from(seed),
            input: (parents.iter())
                .map(|p| dashcore::TxIn {
                    previous_output: *p,
                    ..Default::default()
                })
                .collect(),
            output: vec![dashcore::TxOut {
                value: 1_000,
                script_pubkey: address.script_pubkey(),
            }],
            special_transaction_payload: None,
        };
        let entry = |tx: dashcore::Transaction, ours: usize, context| TxEntry {
            own_inputs: (0..ours as u32)
                .map(|i| (i, (1_000, address.clone())))
                .collect(),
            tx,
            context,
            instant_locked: false,
            first_seen: None,
            abandoned: false,
        };
        let mined = TransactionContext::InBlock(BlockInfo::new(
            10,
            dashcore::BlockHash::from_byte_array([3; 32]),
            0,
        ));
        let mempool = TransactionContext::Mempool;
        let out = |t: &dashcore::Transaction| OutPoint::new(t.txid(), 0);
        let settled = tx(1, &[OutPoint::new(Txid::from_byte_array([1; 32]), 0)]);
        let unlock = tx(2, &[]);
        let forged = tx(3, &[]);
        let received = tx(4, &[OutPoint::new(Txid::from_byte_array([4; 32]), 0)]);
        let on_unlock = tx(5, &[out(&unlock)]);
        let on_forged = tx(6, &[out(&forged)]);
        let on_received = tx(7, &[out(&received), out(&settled)]);
        let after_received = tx(8, &[out(&on_received)]);
        let own_chain = tx(9, &[out(&on_unlock), out(&settled)]);
        let half_ours = tx(
            10,
            &[
                out(&settled),
                OutPoint::new(Txid::from_byte_array([9; 32]), 0),
            ],
        );
        let txs: HashMap<Txid, TxEntry> = [
            entry(settled.clone(), 0, mined),
            entry(unlock.clone(), 0, mempool.clone()),
            entry(forged.clone(), 0, mempool.clone()),
            entry(received.clone(), 0, mempool.clone()),
            entry(on_unlock.clone(), 1, mempool.clone()),
            entry(on_forged.clone(), 1, mempool.clone()),
            entry(on_received.clone(), 2, mempool.clone()),
            entry(after_received.clone(), 1, mempool.clone()),
            entry(own_chain.clone(), 2, mempool.clone()),
            entry(half_ours.clone(), 1, mempool.clone()),
        ]
        .into_iter()
        .map(|e| (e.tx.txid(), e))
        .collect();
        let sent: HashSet<Txid> = (txs.iter())
            .filter(|(_, e)| !e.tx.input.is_empty())
            .map(|(t, _)| *t)
            .collect();
        let unlocks = HashSet::from([unlock.txid()]);
        let own = own_unmined(&txs, &unlocks, &sent);
        let want: HashSet<Txid> = [unlock.txid(), on_unlock.txid(), own_chain.txid()].into();
        assert_eq!(own, want);
        assert!(
            own_unmined(&txs, &HashSet::new(), &sent).is_empty(),
            "no journal, no own unlock"
        );
        // A spend of the wallet's coins it never sent (a peer relays one
        // whose script no node accepts) is not its own, nor what spends it.
        let unsent: HashSet<Txid> = sent
            .iter()
            .copied()
            .filter(|t| *t != on_unlock.txid())
            .collect();
        assert_eq!(
            own_unmined(&txs, &unlocks, &unsent),
            HashSet::from([unlock.txid()])
        );
    }

    /// CoinJoin denominations in an ordinary payment: account × mixing ×
    /// mixed × trust × hold (`denomination_round`), and no denomination in
    /// `auto_round`.
    #[test]
    fn denomination_round_truth_table() {
        use AutoRound::{Denominated, FullyMixed};
        let denom = |send_account: bool| {
            let mut c = coin(9, send_account);
            c.counted_denomination = true;
            c.utxo.is_confirmed = true;
            c
        };
        for send_account in [true, false] {
            let c = denom(send_account);
            assert_eq!(c.auto_round(100, true), None, "never in the plain rounds");
            for idle in [true, false] {
                let open = send_account || idle;
                let want = |r| open.then_some(r);
                assert_eq!(
                    c.denomination_round(100, true, idle, false),
                    want(Denominated)
                );
                assert_eq!(
                    c.denomination_round(100, true, idle, true),
                    want(FullyMixed)
                );
                assert_eq!(
                    c.denomination_round(100, false, idle, false),
                    want(Denominated)
                );
                let mut unconfirmed = c.clone();
                unconfirmed.utxo.is_confirmed = false;
                assert_eq!(
                    unconfirmed.denomination_round(100, false, idle, false),
                    None,
                    "unconfirmed, the setting off"
                );
                assert_eq!(
                    unconfirmed.denomination_round(100, true, idle, false),
                    None,
                    "unconfirmed and not the wallet's own (a round's others could replace it)"
                );
                let own = WalletCoin {
                    own_unconfirmed: true,
                    ..unconfirmed.clone()
                };
                assert_eq!(
                    own.denomination_round(100, true, idle, false),
                    want(Denominated)
                );
                assert_eq!(own.denomination_round(100, false, idle, false), None);
                for held in [
                    WalletCoin {
                        reserved: true,
                        mixing_held: true,
                        ..c.clone()
                    },
                    WalletCoin {
                        reserved: true,
                        ..c.clone()
                    },
                    WalletCoin {
                        user_locked: true,
                        ..c.clone()
                    },
                    WalletCoin {
                        reserved: true,
                        excluded: Some(crate::ExclusionReason::ForkKeptLock),
                        ..c.clone()
                    },
                ] {
                    assert_eq!(held.denomination_round(100, true, idle, true), None);
                }
            }
            let plain = WalletCoin {
                counted_denomination: false,
                ..c.clone()
            };
            assert_eq!(
                plain.denomination_round(100, true, true, false),
                None,
                "no denomination"
            );
        }
    }

    /// One fence per wallet, never reentrant; `try_acquire` refuses a held
    /// one. A removed wallet's fence is forgotten only when idle: a held
    /// one stays, so a later holder still waits for it.
    #[tokio::test]
    async fn a_wallets_fence_is_forgotten_only_when_idle() {
        let fences = CoinFences::default();
        let (w, other) = (WalletId([1; 32]), WalletId([2; 32]));
        let held = fences.acquire(w).await;
        assert!(fences.try_acquire(w).is_none());
        drop(fences.try_acquire(other).expect("another wallet's is free"));
        fences.forget(&w);
        assert!(fences.map().contains_key(&w), "a held fence is kept");
        assert!(fences.try_acquire(w).is_none(), "and still excludes");
        drop(held);
        drop(fences.try_acquire(w).expect("released"));
        fences.forget(&w);
        fences.forget(&other);
        assert!(fences.map().is_empty(), "idle fences are forgotten");
    }
}
