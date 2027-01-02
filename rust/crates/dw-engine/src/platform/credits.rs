//! Credits: the cost table, top-up and withdraw, each with a quote, the
//! recent withdrawals (DP1-06, DP6-02), and the transfer to the wallet's
//! own Platform address (C-routes D-C6).

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::credit_transfer;
use super::dashpay::DashPay;
use super::errors::{CreditsError, PlatformError};
use super::flows::{DispatchState, GrantRequest};
use super::grant_terms::PlatformPayment;
use super::platform_addresses::{PlatformActivityState, PlatformAddressRow};
use super::platform_moves;
use super::topup;
use super::unconfirmed::{self, Receipt, Undelivered};
use super::withdrawal::{self, SdkWithdrawals};

/// Why one of the wallet's coins is held: it stays, or refuses a Core Max.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MaxHeldReason {
    UserLocked,
    Dust,
    Masternode,
    Reserved,
    Denomination,
    Unavailable,
}

impl MaxHeldReason {
    pub(crate) fn priority(self) -> u8 {
        match self {
            Self::UserLocked => 0,
            Self::Dust => 1,
            Self::Masternode => 2,
            Self::Reserved => 3,
            Self::Denomination => 4,
            Self::Unavailable => 5,
        }
    }

    pub(crate) fn of(hold: crate::coins::CoinHold) -> Self {
        use crate::coins::CoinHold as H;
        match hold {
            H::UserLock => Self::UserLocked,
            H::DustLock => Self::Dust,
            H::Masternode => Self::Masternode,
            H::Reserved | H::UnresolvedLock | H::AwaitingHistory => Self::Reserved,
            H::Denomination => Self::Denomination,
            H::Unavailable => Self::Unavailable,
        }
    }

    /// The first of two by priority.
    pub(crate) fn first(self, other: Option<Self>) -> Self {
        other.map_or(self, |other| match other.priority() < self.priority() {
            true => other,
            false => self,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::UserLocked => "userLocked",
            Self::Dust => "dust",
            Self::Masternode => "masternode",
            Self::Reserved => "reserved",
            Self::Denomination => "denomination",
            Self::Unavailable => "unavailable",
        }
    }
}

/// Credit costs of the DashPay actions at the network's protocol version,
/// for "≈ N contact requests" and the low-credit warnings (F8). Every
/// price is the network's (`credit_costs.rs`); a document is priced at its
/// largest size, so each is an upper bound of what Platform charges.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CostTable {
    /// The protocol version priced: the network's, as the SDK last proved
    /// it.
    pub protocol_version: u32,
    pub contact_request: u64,
    pub profile_update: u64,
    pub contact_info: u64,
    pub enable_dashpay_keys: u64,
    pub credits_per_duff: u64,
    /// What Drive requires a top-up's lock to hold before it processes the
    /// top-up, in credits (`calculate_min_required_fee`: its 50,000-duff
    /// processing floor plus the top-up's base cost). Not the fee charged:
    /// Platform meters that at execution, and the one testnet measurement
    /// was far lower, so a lock of `duffs` added more than
    /// `duffs × credits_per_duff` less this (m4 §7 item 46).
    pub top_up_fee: u64,
    pub top_up_min_duffs: u64,
    /// What a Platform address must hold besides the amount to pay a
    /// top-up of it by itself, in credits: what the fee source keeps for
    /// the fee Platform takes. A top-up from Shielded moves it along.
    pub platform_top_up_reserve: u64,
    /// At or below this balance the credits are low.
    pub low_credits: u64,
    /// Below this balance the credits are depleted: no DashPay action fits.
    pub empty_credits: u64,
}

/// Where an identity's credit balance stands against the cost table
/// (Android `CreditBalanceInfo`; DASHPAY F8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CreditLevel {
    Ok,
    /// "Your credit balance is low".
    Low,
    /// "Your credit balance is fully depleted": below one of the dearest
    /// action.
    Empty,
}

/// What a top-up of `duffs` costs and buys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopUpQuote {
    /// The asset lock's fee bound (E0-04's `fee_bound_worst`).
    pub fee_duffs: u64,
    /// `duffs + fee_duffs`: what the grant must cover.
    pub total_duffs: u64,
    /// `duffs × credits_per_duff` less the table's `top_up_fee`: an
    /// estimate that errs low as far as measured. The top-up adds the
    /// lock's credits less Platform's metered fee, which no bound proves.
    pub credits: u64,
    pub grant: GrantRequest,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopUpOutcome {
    /// The asset lock's txid (hex, display order).
    pub txid: String,
    pub state: TopUpState,
}

/// Where a top-up's asset lock stands once the call returns. Past the
/// funding, nothing is lost: the lock stays tracked until Platform's
/// proof shows it used, `pending_top_ups` lists it and `resume_top_up`
/// (or Tools ▸ Repair "Finish transfers") applies it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TopUpState {
    /// Platform added the credits. `balance` is its new balance (proved);
    /// `credits_added` is the rise, when the balance before was read.
    Applied {
        credits_added: Option<u64>,
        balance: Option<u64>,
    },
    /// The lock was applied before (the library holds Platform's proved
    /// apply, or Platform's proved state shows the lock used): nothing was
    /// added now. `balance` is read afresh.
    AlreadyApplied { balance: Option<u64> },
    /// Platform answered that the lock is taken, an answer nothing
    /// proves: nothing was added now, and the lock stays pending
    /// (`consumption_unknown` once the library holds it final) until
    /// Platform's proof settles it. `balance` is read afresh.
    ConsumptionUnknown { balance: Option<u64> },
    /// The lock is out with no proof yet (InstantSend did not lock it in
    /// its window; a ChainLock will).
    ProofWaiting,
    /// The lock has its proof; applying it failed with `error` (a code).
    NotApplied { error: String },
}

/// A top-up lock of the wallet that Platform has not taken yet, as far as
/// the wallet can prove.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingTopUp {
    /// The asset lock's txid (hex, display order).
    pub txid: String,
    /// The identity it tops up (base58), when the wallet knows the
    /// identity at its index.
    pub identity: Option<String>,
    pub identity_index: u32,
    pub duffs: u64,
    /// The lock has its proof: `resume_top_up` applies it at once.
    pub proved: bool,
    /// A lock a top-up of this wallet funded, final on the chain, whose
    /// consumption by Platform is not known (a restart lost its apply, or
    /// Platform answered "already consumed" without proof). It blocks the
    /// identity's top-ups until `resume_top_up` applies it with proof or
    /// Platform's proved state shows it used.
    pub consumption_unknown: bool,
    /// Platform proved the lock unused in this session, whatever a call was
    /// answered before without a proof: nothing was added yet.
    #[serde(default)]
    pub proved_unused: bool,
}

/// A top-up funding of the wallet whose outcome is unknown: its step reads
/// `MaybeSent` or `WillBeSent`, so it refuses the identity's next top-up
/// (`platform.broadcast_unknown`, `platform.will_be_sent`) until it settles
/// or Repair resolves it (`resolve_stuck_funding`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StuckTopUpFunding {
    /// The funding step, `topup/<identity_index>-<k>/funding`, as
    /// `dispatch_status` and `resolve_stuck_funding` name it.
    pub step: String,
    pub identity_index: u32,
    /// The identity it tops up (base58), when the wallet knows the
    /// identity at its index.
    pub identity: Option<String>,
    /// `MaybeSent` or `WillBeSent`.
    pub state: DispatchState,
    /// Its lock (hex, display order), while the top-up that signed it runs: a
    /// [`PendingTopUp`] with nothing to repair.
    pub worked_on: Option<String>,
    /// The top-up still runs, or writes down that it sent nothing. Without a lock to work
    /// on, its `state` says nothing of its outcome then.
    pub running: bool,
}

/// How much a withdrawal takes (DP6-02).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WithdrawAmount {
    /// The balance less the fee reserve, in whole duffs. Quote only: a move
    /// signs it as [`Self::QuotedAll`].
    All,
    Credits {
        credits: u64,
    },
    /// Everything, as the quote of [`Self::All`] showed it: `credits` moved,
    /// `max_credits` its grant's cap. Planned again before the grant is spent;
    /// when it comes to anything else, more or less, it is
    /// `credits.quote_changed`, with nothing recorded and nothing signed.
    QuotedAll {
        credits: u64,
        max_credits: u64,
    },
}

impl WithdrawAmount {
    /// For a call that signs: everything only as its quote showed it.
    pub(crate) fn to_sign(self) -> Result<Self, CreditsError> {
        match self {
            Self::All => Err(CreditsError::QuoteChanged),
            amount => Ok(amount),
        }
    }

    /// Whether the plan that is about to be signed, of `credits` under a cap
    /// of `max_credits`, is the one the quote showed.
    pub(crate) fn check_quoted(self, credits: u64, max_credits: u64) -> Result<(), CreditsError> {
        match self {
            Self::QuotedAll {
                credits: shown,
                max_credits: cap,
            } if (shown, cap) != (credits, max_credits) => Err(CreditsError::QuoteChanged),
            _ => Ok(()),
        }
    }
}

/// How much of the Core balance a shield or a fund moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FundAmount {
    /// A lock of `duffs`, its fee on top.
    Duffs { duffs: u64 },
    /// Every final coin of the funding accounts (BIP44, BIP32, DashPay
    /// receiving), the fee out of the lock.
    All,
    /// As `All`, and the CoinJoin account 0 coins a move of mixed coins
    /// takes, as their own leg (`CoreMax::mixed_duffs`): the user asked to
    /// include mixed coins. Quote only, as `All` is: no one lock pools the
    /// two, so the mixed leg goes as a move of mixed coins, first.
    AllWithMixed,
    /// Execute a Core Max quote for this exact set of inputs.
    QuotedAll { coin_set: [u8; 32] },
}

/// What a Core Max quote adds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreMax {
    /// The coins the lock spends.
    pub inputs: u32,
    /// Spendable coins of the accounts Max does not fund from (CoinJoin's),
    /// which stay.
    pub left_duffs: u64,
    /// Coins of the funding accounts not final yet, which stay.
    pub arriving_duffs: u64,
    /// Coins of the funding accounts that are locked or held, which stay, and
    /// why: the first reason by priority. None that dust protection locked.
    pub held_duffs: u64,
    pub held_reason: Option<MaxHeldReason>,
    /// Identifier of the final outpoints used by this quote.
    pub coin_set: [u8; 32],
    /// The CoinJoin account's coins in the plan (`AllWithMixed` only;
    /// 0 otherwise): the mixed leg, moved as a move of mixed coins.
    pub mixed_duffs: u64,
}

/// Why Max would still refuse the combined plan if the arriving coins confirmed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CoreMaxArrivalBlock {
    Held,
    InputCap,
}

/// What a Core Max refused below the lock's floor would move.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreMaxShort {
    /// The funding accounts' final coins less the lock's fee bound: the
    /// figure held against the floor.
    pub duffs: u64,
    /// As [`CoreMax`]'s: spendable coins of the accounts Max does not fund
    /// from.
    pub left_duffs: u64,
    /// As [`CoreMax`]'s: coins of the funding accounts not final yet.
    pub arriving_duffs: u64,
    /// Whether the plan would clear the floor were every arriving coin
    /// final: none held, within the input cap, worth the floor plus the
    /// lock's fee bound over all the coins. False with nothing arriving.
    pub arriving_clears: bool,
    pub arriving_block: Option<CoreMaxArrivalBlock>,
    /// As [`CoreMax`]'s: coins of the funding accounts that are locked or held.
    pub held_duffs: u64,
    pub held_reason: Option<MaxHeldReason>,
    /// Coins still arriving in the accounts Max does not fund from.
    pub other_arriving_duffs: u64,
}

/// What a withdrawal of `amount` takes and pays out, at the network's
/// protocol version (`withdrawal.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WithdrawQuote {
    /// What the identity's balance loses to the withdrawal itself.
    pub credits: u64,
    /// The fee reserve the balance must hold besides: dpp's minimum fee
    /// for a withdrawal, or a bound on the fee Platform meters if higher.
    /// Platform charges what it meters, at most this.
    pub fee_credits: u64,
    /// What reaches the address on Core: Platform's conversion of the
    /// withdrawal (the credits in duffs, less the Core fee where the
    /// protocol version carves it out).
    pub expected_duffs: u64,
    /// `max_credits` = `credits + fee_credits`.
    pub grant: GrantRequest,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WithdrawOutcome {
    pub credits: u64,
    pub expected_duffs: Option<u64>,
    /// The identity's balance after, proved; `None` when the withdrawal
    /// was read back rather than answered.
    pub remaining_credits: Option<u64>,
    /// The withdrawal's document (base58), as `withdrawals` lists it.
    pub withdrawal: String,
}

/// What moving `amount` of an identity's credits to the wallet's own
/// Platform address takes, at the network's protocol version
/// (`credit_transfer.rs`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WithdrawToPlatformQuote {
    /// What the identity's balance loses to the transfer itself, and what
    /// the address gains.
    pub credits: u64,
    /// The fee reserve the balance must hold besides: dpp's minimum fee
    /// for the transfer, or a bound on the fee Platform meters if higher.
    /// Platform charges what it meters, at most this.
    pub fee_credits: u64,
    /// The wallet's Platform receive address (bech32m), as
    /// `platform_receive_address` names it.
    pub to: String,
    /// `max_credits` = `credits + fee_credits`.
    pub grant: GrantRequest,
}

/// What topping an identity up from the Platform addresses takes
/// (C-routes D-C3): an address move to the identity, its fee from input 0.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopUpFromPlatformQuote {
    /// What the identity gains: the claims of the inputs.
    pub credits: u64,
    /// dpp's minimum fee for the plan's inputs, an estimate: Platform
    /// meters the fee at execution and takes it from input 0's remainder.
    pub fee_credits: u64,
    /// `credits` plus the most the fee can take (#2276): a bound on the fee
    /// Platform meters for the plan's inputs
    /// (`credit_costs::top_up_metered_bound`). Platform takes only the fee
    /// it meters, from what input 0 keeps when the top-up executes, so while
    /// the bound holds this is the most the top-up takes. The grant's cap,
    /// shown as "Total, up to".
    pub debit_credits: u64,
    /// Each address (bech32m) with its claim, input 0 (the fee source)
    /// first, in `PlatformAddress` order.
    pub inputs: Vec<PlatformAddressRow>,
    /// `max_credits` = `debit_credits`.
    pub grant: GrantRequest,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopUpFromPlatformOutcome {
    /// The record's id, as its `toIdentity` activity row names it.
    pub id: String,
    /// What the identity gains.
    pub credits: u64,
    /// Once done: the fee the inputs' proved balances show it took.
    pub fee_credits: Option<u64>,
    /// `Done` only once a proof shows every input at its signed nonce;
    /// `Pending` when that is not known yet (it holds the next move), or
    /// `Failed`.
    pub state: PlatformActivityState,
    /// It may still execute: until its nonces are taken it holds the next
    /// move, send, shield or top-up from Platform.
    pub may_land: bool,
    /// The identity's balance Platform answered, proved; shown only, never
    /// evidence (the proof does not bind execution).
    pub balance: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WithdrawToPlatformOutcome {
    pub credits: u64,
    /// The address paid (bech32m).
    pub to: String,
    /// The identity's balance after, proved, from the broadcast's answer;
    /// `None` when it did not answer one. Shown only: the nonce decided.
    pub remaining_credits: Option<u64>,
    /// Platform's hash of the transition (hex SHA-256).
    pub transition: String,
}

/// Where a withdrawal stands on Platform (its document's `status`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WithdrawalStatus {
    /// Waiting for Platform to sign its asset unlock.
    Queued,
    Pooled,
    /// Its asset unlock was sent to Core.
    Broadcasted,
    /// Mined on Core: the duffs arrived.
    Complete,
    /// Core never took its asset unlock; Platform signs it again.
    Expired,
    /// Terminal: its payout can never be mined, and Platform keeps the
    /// credits.
    Failed,
    /// A status this version does not know.
    Unknown,
}

/// One of an identity's withdrawals, from its document on Platform.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Withdrawal {
    /// The document's id (base58).
    pub id: String,
    /// `None` when the document's amount does not read.
    pub credits: Option<u64>,
    /// What reaches the address, by Platform's conversion of the document.
    pub expected_duffs: Option<u64>,
    /// The address paid, when its script reads as one of the network.
    pub to: Option<String>,
    pub status: WithdrawalStatus,
    /// Unix milliseconds.
    pub created_at: Option<u64>,
    pub updated_at: Option<u64>,
}

impl DashPay {
    /// The cost table at the network's protocol version (`credit_costs.rs`).
    pub fn cost_table(&self) -> Result<CostTable, CreditsError> {
        Ok(self.session.cost_table()?)
    }

    /// What a top-up of `duffs` costs and buys, with the same refusals as
    /// [`Self::top_up`].
    pub async fn top_up_quote(
        &self,
        identity: String,
        duffs: u64,
    ) -> Result<TopUpQuote, CreditsError> {
        let wallet = self.wallet_id;
        topup::on_lib(&self.session, wallet, move |session, lib| async move {
            topup::quote(&session, wallet, &*lib, &identity, duffs).await
        })
        .await
    }

    /// Funds the identity from the Core balance: an asset lock of `duffs`,
    /// then its IdentityTopUp (`topup.rs`).
    pub async fn top_up(
        &self,
        identity: String,
        duffs: u64,
        grant: String,
    ) -> Result<TopUpOutcome, CreditsError> {
        self.session.refuse_platform_funds(self.wallet_id)?;
        let wallet = self.wallet_id;
        topup::on_lib(&self.session, wallet, move |session, lib| async move {
            topup::top_up(&session, wallet, &*lib, &identity, duffs, &grant).await
        })
        .await
    }

    /// The wallet's top-up locks Platform has not taken, oldest first. One
    /// an earlier install of the seed sent is listed once Platform's proved
    /// state shows it unused: this starts that check when one is due
    /// (`restored_locks.rs`), which ends in a Platform change when it learnt
    /// something.
    pub async fn pending_top_ups(&self) -> Result<Vec<PendingTopUp>, CreditsError> {
        let wallet = self.wallet_id;
        topup::on_lib(&self.session, wallet, move |session, lib| async move {
            let pending = topup::pending(&session, wallet, &*lib).await?;
            super::restored_locks::start(&session, wallet);
            Ok(pending)
        })
        .await
    }

    /// The wallet's top-up fundings whose outcome is unknown, by identity
    /// index then step (`topup.rs`).
    pub async fn stuck_top_up_fundings(&self) -> Result<Vec<StuckTopUpFunding>, CreditsError> {
        let wallet = self.wallet_id;
        topup::on_lib(&self.session, wallet, move |session, lib| async move {
            Ok(topup::stuck(&session, wallet, &*lib).await?)
        })
        .await
    }

    /// Applies the tracked top-up lock `txid` (a `pending_top_ups` entry),
    /// waiting briefly for its proof first. A lock applied before reads
    /// `AlreadyApplied`.
    pub async fn resume_top_up(
        &self,
        txid: String,
        grant: String,
    ) -> Result<TopUpOutcome, CreditsError> {
        self.session.refuse_platform_funds(self.wallet_id)?;
        let wallet = self.wallet_id;
        topup::on_lib(&self.session, wallet, move |session, lib| async move {
            topup::resume(&session, wallet, &*lib, &txid, &grant).await
        })
        .await
    }

    /// Settles the `consumption_unknown` top-up lock `txid`, whose credits
    /// the user saw arrive, once Platform's proved state shows it used: it
    /// no longer pends or blocks the identity's top-ups. One shown unused
    /// keeps pending, as does one with no proved answer.
    pub async fn resolve_top_up(&self, txid: String) -> Result<(), CreditsError> {
        let wallet = self.wallet_id;
        topup::on_lib(&self.session, wallet, move |session, lib| async move {
            topup::resolve(&session, wallet, &*lib, &txid).await
        })
        .await
    }

    /// What a withdrawal of `amount` from `identity` takes and pays out,
    /// with the same refusals as [`Self::withdraw`] short of the grant.
    pub async fn withdraw_quote(
        &self,
        identity: String,
        amount: WithdrawAmount,
    ) -> Result<WithdrawQuote, CreditsError> {
        self.on_wallet(move |_, manager, wallet| async move {
            let net = SdkWithdrawals(manager.sdk_arc());
            withdrawal::quote(&net, &wallet, &identity, amount).await
        })
        .await
    }

    /// Withdraws `amount` of `identity`'s credits to `to`, a P2PKH or P2SH
    /// address of the network (`withdrawal.rs`). The caller says once the
    /// answer is out ([`Undelivered::delivered`]).
    pub async fn withdraw(
        &self,
        identity: String,
        to: String,
        amount: WithdrawAmount,
        grant: String,
    ) -> Result<Undelivered<WithdrawOutcome>, CreditsError> {
        self.session.refuse_platform_funds(self.wallet_id)?;
        let wallet_id = self.wallet_id;
        self.on_wallet(move |session, manager, wallet| async move {
            let amount = amount.to_sign()?;
            let payment = PlatformPayment::withdrawal(&identity, &to, amount)?;
            session.grant_pays(wallet_id, &grant, Some(&payment))?;
            let net = SdkWithdrawals(manager.sdk_arc());
            let what = (to.as_str(), amount);
            withdrawal::withdraw(
                &net,
                &session,
                &wallet,
                (wallet_id, &identity),
                what,
                &grant,
            )
            .await
        })
        .await
    }

    /// The answer with `receipt` ([`Undelivered::with_receipt`]) is delivered: the record
    /// that this withdrawal or transfer went through is deleted. Any other record stays,
    /// an open one and another write's, and a second time nothing happens.
    pub async fn withdrawal_delivered(&self, receipt: String) -> Result<(), CreditsError> {
        let receipt = Receipt::read(&receipt)?;
        let (session, wallet_id) = (Arc::clone(&self.session), self.wallet_id);
        let gone = async move { unconfirmed::delivered(&session, wallet_id, receipt).await };
        let ran = self.session.run_on_engine(gone).await;
        Ok(ran.map_err(PlatformError::from)??)
    }

    /// What moving `amount` of `identity`'s credits to the wallet's own
    /// Platform address takes, with the refusals of
    /// [`Self::withdraw_to_platform`] short of the nonce and the grant.
    pub async fn withdraw_to_platform_quote(
        &self,
        identity: String,
        amount: WithdrawAmount,
    ) -> Result<WithdrawToPlatformQuote, CreditsError> {
        self.on_wallet(move |session, manager, wallet| async move {
            let net = SdkWithdrawals(manager.sdk_arc());
            let network = session.vault.network();
            credit_transfer::quote(&net, &session, &wallet, network, &identity, amount).await
        })
        .await
    }

    /// Moves `amount` of `identity`'s credits to `to`, one of the wallet's
    /// own Platform addresses (`credit_transfer.rs`). The caller says once the
    /// answer is out ([`Undelivered::delivered`]).
    pub async fn withdraw_to_platform(
        &self,
        identity: String,
        to: String,
        amount: WithdrawAmount,
        grant: String,
    ) -> Result<Undelivered<WithdrawToPlatformOutcome>, CreditsError> {
        self.session.refuse_platform_funds(self.wallet_id)?;
        let wallet_id = self.wallet_id;
        self.on_wallet(move |session, manager, wallet| async move {
            let net = SdkWithdrawals(manager.sdk_arc());
            let what = (to.as_str(), amount.to_sign()?);
            let who = (wallet_id, identity.as_str());
            credit_transfer::transfer(&net, &session, &wallet, who, what, &grant).await
        })
        .await
    }

    /// What topping `identity` up with `amount` of the Platform addresses'
    /// credits takes (C-routes D-C3, `platform_moves.rs`).
    pub async fn top_up_from_platform_quote(
        &self,
        identity: String,
        amount: WithdrawAmount,
    ) -> Result<TopUpFromPlatformQuote, CreditsError> {
        let wallet_id = self.wallet_id;
        self.on_wallet(move |session, manager, wallet| async move {
            let net = platform_moves::SdkMoves {
                sdk: manager.sdk_arc(),
                wallet: Arc::clone(&wallet),
            };
            let ask = (identity.as_str(), amount);
            platform_moves::top_up_quote(&net, &session, &wallet, wallet_id, ask).await
        })
        .await
    }

    /// Tops `identity` up with `amount` of the Platform addresses' credits
    /// under `grant` (a `PlatformOp` grant or a `PlatformAddressMove`
    /// lease): an address move to the identity (`platform_moves.rs`).
    /// `fee_input`: the quote's input 0; a plan that takes the fee from
    /// another address or claims another amount of it is
    /// `credits.quote_changed`, and the grant is kept.
    pub async fn top_up_from_platform(
        &self,
        identity: String,
        amount: WithdrawAmount,
        fee_input: Option<PlatformAddressRow>,
        grant: String,
    ) -> Result<TopUpFromPlatformOutcome, CreditsError> {
        self.session.refuse_platform_funds(self.wallet_id)?;
        let wallet_id = self.wallet_id;
        self.on_wallet(move |session, manager, wallet| async move {
            let net = platform_moves::SdkMoves {
                sdk: manager.sdk_arc(),
                wallet: Arc::clone(&wallet),
            };
            let ask = (identity.as_str(), amount.to_sign()?, fee_input.as_ref());
            platform_moves::top_up(&net, &session, &wallet, wallet_id, ask, &grant).await
        })
        .await
    }

    /// `identity`'s recent withdrawals on Platform, the most recently
    /// updated first, at most 20.
    pub async fn withdrawals(&self, identity: String) -> Result<Vec<Withdrawal>, CreditsError> {
        self.on_wallet(move |session, manager, wallet| async move {
            let net = SdkWithdrawals(manager.sdk_arc());
            withdrawal::recent(&net, &wallet, session.vault.network(), &identity).await
        })
        .await
    }
}
