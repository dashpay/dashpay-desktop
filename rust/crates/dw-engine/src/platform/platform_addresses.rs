//! Platform addresses (release 0.1, lane E2; 0.2 X1b; m4 §2.12): the
//! balance of the wallet's DIP-17 payment addresses as the library's sync
//! loop leaves it, their activity, "Move to Dash wallet", which withdraws it
//! to the wallet's own Core receive address, the receive address (0.2), a
//! send to another Platform address (0.2) and "Add from Dash wallet", an
//! asset lock of the Core balance applied to the receive address (0.2).

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::TipBinding;
use super::credits::{FundAmount, WithdrawAmount};
use super::dashpay::DashPay;
use super::earlier_payment::KnownPayee;
use super::errors::{CreditsError, PlatformError};
use super::flows::{GrantRequest, PendingDispatch};
use super::platform_fund;
use super::platform_moves;
use super::shielded::move_progress;
use super::shielded_pool;
use super::unfinished::UnfinishedState;
use crate::MoveProgressStatus;
use crate::bounded_read::{
    abortable, bounded, interactive, quote_budget, read_budget, read_handles,
};

/// The wallet's Platform addresses (payment account 0), as the last sync
/// pass left them; no network read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformAddressBalance {
    /// The addresses' credits together.
    pub credits: u64,
    /// What "Move to Dash wallet" with `All` would withdraw from them now:
    /// 0 when it would be refused. A remainder below the least withdrawal
    /// and its fee (an `All` move leaves the fee estimate's surplus), or
    /// below the input minimum, is in `credits` only.
    pub movable_credits: u64,
    /// `movable_credits` in whole duffs, rounded down: what the Home
    /// breakdown adds to the spendable total.
    pub duffs: u64,
    /// The funded addresses, the largest first.
    pub addresses: Vec<PlatformAddressRow>,
    /// Unix seconds of this session's last completed sync pass; `None`
    /// before one (the balance is then the one stored at the last run).
    pub synced_at: Option<u64>,
    /// A sync pass runs now.
    pub syncing: bool,
    /// The network's protocol version as the session last knew it has
    /// address funds transitions: a send, a top-up of an identity or a
    /// move from these addresses. Below it they are refused
    /// (`platform.feature_off`).
    #[serde(default)]
    pub sends_active: bool,
    /// `Some(feature)`: this build keeps them off on this network
    /// (`platform.feature_off{feature}`), whatever its protocol version,
    /// and `sends_active` is `false`; what settles or exits a move signed
    /// before still runs.
    #[serde(default)]
    pub sends_off: Option<String>,
    /// From protocol version 16 Platform pays no address of the old types,
    /// P2PKH and P2SH, anyone's: a send to one is refused
    /// (`credits.recipient_invalid{old_address}`).
    #[serde(default)]
    pub old_recipients_refused: bool,
}

/// One funded Platform address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformAddressRow {
    /// The address in the network's bech32m form (DIP-18).
    pub address: String,
    pub credits: u64,
}

/// Which way an activity row moved credits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlatformActivityKind {
    /// An address's balance rose (seen by a sync pass).
    Incoming,
    /// An address's balance fell for a reason this wallet did not record
    /// (another device spent it), seen by a sync pass.
    Outgoing,
    /// A "Move to Dash wallet" this wallet made.
    MoveToCore,
    /// A send of this wallet to a Platform address (`to`).
    Send,
    /// "Add from Dash wallet": an asset lock of the Core balance this
    /// wallet applied to its Platform address (`address`); `Pending` until
    /// a proved apply, then `Done` with the credits it added.
    FromCore,
    /// A top-up of one of this wallet's identities from its Platform
    /// addresses (1.0 C3a): `to` is the identity (base58). Settled as a
    /// move, by its inputs' proved nonces.
    ToIdentity,
    /// A payment to a DashPay contact (`contact`) from the Platform balance
    /// (C-funding P10): a withdrawal to the contact's Core address (`to`).
    ContactPayment,
    /// An unshield of this wallet's to its Platform address (`address`,
    /// C-routes C1-9): `Pending` from the dispatch hook's accept until its
    /// artifact reads executed (`Done`) or not executed (`Failed`).
    FromShielded,
    /// The value left on a transfer to Shielded that Platform refused after
    /// a penalty, recovered to this wallet's Platform address (`address`)
    /// (#402); `Pending` until a proved apply, then `Done` with the credits
    /// it added.
    Recovered,
    /// What Platform returned to this wallet's Platform address
    /// (`address`) when it could not create the identity a Shielded-funded
    /// registration paid for (C-funding F13): the payment less a penalty.
    RegistrationRefund,
    /// A move of this wallet's from its Platform addresses into its own
    /// shielded account (C-routes C1-8): `to` is the account's payment
    /// address. Settled as a move, by its inputs' proved nonces.
    ToShielded,
}

/// Where an activity row stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlatformActivityState {
    /// Seen on Platform: a balance change a sync proved, or a move whose
    /// inputs Platform spent.
    Done,
    /// A move recorded and signed whose outcome is not known yet; the next
    /// read asks Platform again. No time limit; never retried by the engine.
    Pending,
    /// A move that can never execute (not every input was signed), or one
    /// a proof after its call shows unexecuted: the latter may still
    /// execute, so a next move signs the same inputs at the same nonces
    /// (m4 §2.12). No error after signing fails a move (#471).
    Failed,
    /// A move whose inputs, at the nonces it signed, another move of this
    /// wallet with other terms also signed, and Platform took: one of them
    /// executed and no proof says which, so the newest carries the group's
    /// outcome (`Done`, the proved debit, payout and fee unattributed) and
    /// the others read as replaced by it (m4 §7 item 69). A send whose
    /// identical retry executed in its place (0.2).
    Replaced,
}

/// One row of the Platform addresses' activity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformActivity {
    /// Opaque, stable across reads (m4 §1 ids).
    pub id: String,
    pub kind: PlatformActivityKind,
    pub state: PlatformActivityState,
    /// Broadcast evidence while the transfer is pending.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_dispatch: Option<PendingDispatch>,
    /// The credits the change or the move took or added.
    pub credits: u64,
    /// The Platform address an `Incoming` or `Outgoing` row changed;
    /// `None` for a move (it may spend several).
    pub address: Option<String>,
    /// A move's Core address, a send's Platform address.
    pub to: Option<String>,
    /// A move's expected payout on Core, in duffs.
    pub expected_duffs: Option<u64>,
    /// A done move's fee, as the proved balances of its inputs show it
    /// (`None` before, or when another change to them hides it).
    pub fee_credits: Option<u64>,
    /// Unix seconds the engine recorded the row.
    pub at: u64,
    /// A move or send that may still execute (`Pending`, or `Failed` by
    /// height): until its nonces are taken it holds the next one, and a
    /// `Failed` one "may still go through". A `Failed` row without it never
    /// executes; a send superseded by its identical retry is `Replaced`.
    #[serde(default)]
    pub may_land: bool,
    /// A done send whose fee the balances did not show: `credits` counts
    /// dpp's estimate for it.
    #[serde(default)]
    pub estimated: bool,
    /// A `ContactPayment`'s contact, from its payout row (C-funding P10).
    #[serde(default)]
    pub contact: Option<super::payments::Counterparty>,
    /// A row of a group whose proof does not say which member executed:
    /// one of them did, and neither this row's state nor the newest row's
    /// `Done` names which.
    #[serde(default)]
    pub unattributed: bool,
    /// A `Send` that cancels this wallet's held move or contact payment of
    /// this id (#762): to one of the wallet's own Platform addresses, it
    /// pays no one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cancels: Option<String>,
    /// The identity top-up a `FromShielded` row moved its credits for: its
    /// first step, which the top-up from Platform follows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_up: Option<TopUpIntent>,
}

/// The top-up a move from Shielded to the Platform addresses is made for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopUpIntent {
    /// The identity (base58).
    pub identity: String,
    /// What the identity is to gain; the move takes the fee's reserve
    /// along.
    pub credits: u64,
}

/// What "Move to Dash wallet" takes and pays out, at the network's
/// protocol version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveToCoreQuote {
    /// What the move may take: the withdrawal and the fee reserve, the
    /// grant's cap and the user's consent to it. The fee source keeps the
    /// reserve, at least a bound on the fee Platform meters for the move
    /// (#467). Platform takes only the fee it meters, from what the fee
    /// source keeps, and refuses a move that remainder cannot cover, so
    /// while the bound holds the move takes no more than this (#2276).
    pub credits: u64,
    /// The fee estimate: dpp's minimum fee for the inputs. The fee Platform
    /// meters may exceed it, up to the reserve while the bound holds; the
    /// done move reports it.
    pub fee_credits: u64,
    /// The withdrawal before the Core payout fee, excluding Platform's fee reserve.
    pub withdrawal_credits: u64,
    /// What reaches the Core address, in duffs.
    pub expected_duffs: u64,
    /// The wallet's own Core receive address the move pays: pass it to
    /// `move_to_core`.
    pub to: String,
    /// What to authorize: no duffs, `credits` credits.
    pub grant: GrantRequest,
    /// The held record from Platform this move is the exit of (a top-up, a
    /// send, a cancel, or a move or contact payment too small to cancel):
    /// the quote is planned on its inputs only. Pass it to `move_to_core`,
    /// which then moves only while that record still holds and is still
    /// such an exit's, at its exact inputs and nonces; beside a top-up, a
    /// send or a cancel, the exit's withdrawal document says which executed
    /// (#762, #1006).
    #[serde(default)]
    pub exit_of: Option<String>,
}

/// A move's outcome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveToCoreOutcome {
    /// The move's activity row id.
    pub id: String,
    /// What the move may take; for a group's `Done`, the proved debit.
    pub credits: u64,
    /// The payout; `None` when a group's `Done` cannot attribute it.
    pub expected_duffs: Option<u64>,
    /// The Core address paid; for a group's `Done`, `None` unless every
    /// member named the same one (no evidence says which executed).
    pub to: Option<String>,
    /// `Done` once a proved read shows every input at its signed nonce;
    /// `Pending` until then (the library's answer is no such proof);
    /// `Replaced` when another move of the group carries the outcome.
    pub state: PlatformActivityState,
    /// Broadcast evidence while the transfer is pending.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_dispatch: Option<PendingDispatch>,
    /// Done: the fee taken, as [`PlatformActivity::fee_credits`].
    pub fee_credits: Option<u64>,
    /// As [`PlatformActivity::unattributed`].
    pub unattributed: bool,
}

/// Why a string is no Platform address a send may pay
/// (`credits.recipient_invalid{reason}`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecipientProblem {
    /// A Dash Core address: Pay sends to it from the Core balance.
    Core,
    /// A shielded address.
    Shielded,
    /// A Platform (or Core, or shielded) address of another network.
    Network,
    /// One of the wallet's own Platform addresses.
    Own,
    /// Of a type Platform pays no more at the network's protocol version:
    /// P2PKH and P2SH from 16 on.
    OldAddress,
    /// Not an address.
    Malformed,
}

impl RecipientProblem {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Core => "core",
            Self::Shielded => "shielded",
            Self::Network => "network",
            Self::Own => "own",
            Self::OldAddress => "old_address",
            Self::Malformed => "malformed",
        }
    }
}

/// The wallet's Platform receive address: where another Platform wallet
/// pays it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformReceiveAddress {
    /// bech32m (DIP-18), the network's HRP; shown and encoded in a QR code
    /// as it is (no `dash:` URI carries one).
    pub address: String,
    /// Its index in the payment account (`m/9'/coin'/17'/0'/0'/index`).
    pub index: u32,
}

/// What a send to a Platform address takes, at the network's protocol
/// version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformSendQuote {
    /// The most the send takes: `amount_credits` and, unless the amount
    /// pays the fee, `fee_source_credits`. The grant's cap, the user's
    /// consent to it.
    pub credits: u64,
    /// The transfer's output: what the recipient receives, less the fee
    /// when `fee_from_amount`.
    pub amount_credits: u64,
    /// The fee estimate: dpp's minimum fee for the transfer. Platform
    /// takes the fee it meters, usually about this.
    pub fee_credits: u64,
    /// The most the fee can take (#2276): a bound on the fee Platform
    /// meters for this transfer's inputs and output
    /// (`credit_costs::transfer_metered_bound`). The fee source keeps at
    /// least three times the estimate; the plan picks the source that keeps
    /// the least. Platform takes only the fee it meters, from what the fee
    /// source keeps when the send executes (`DeductFromInput`), a deposit
    /// after signing included, so while the bound holds the fee takes no
    /// more than this. `None` for Max: the fee comes out of the amount,
    /// bounded only by it.
    pub fee_source_credits: Option<u64>,
    /// The address Platform takes the fee from; `None` for Max.
    pub fee_source: Option<String>,
    /// Max: the output pays the fee, so the recipient receives
    /// `amount_credits` less it, and nothing is left on the inputs.
    pub fee_from_amount: bool,
    /// The recipient, normalized.
    pub to: String,
    /// What to authorize: no duffs, `credits` credits.
    pub grant: GrantRequest,
    /// Pass it to `platform_send`: it pays this quote's recipient and
    /// amount, once.
    pub operation: String,
    /// The held send this quote retries on that send's stored terms (a
    /// send that may still execute, the same recipient and amount). Its
    /// send pays nothing more if that one landed meanwhile.
    pub retry_of: Option<String>,
}

/// What cancelling a held move or contact payment takes (#762): a
/// transfer of its inputs, at its nonces and amounts, to one of the
/// wallet's own Platform addresses, so only one of the two executes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformCancelQuote {
    /// The held move or contact payment it cancels.
    pub of: String,
    /// What its inputs give: the held record's amount, the grant's cap.
    /// The fee comes out of it.
    pub credits: u64,
    /// The fee estimate, taken from what reaches `to`.
    pub fee_credits: u64,
    /// The wallet's own Platform address it pays: pass it to
    /// `platform_cancel`.
    pub to: String,
    /// What to authorize: no duffs, `credits` credits.
    pub grant: GrantRequest,
}

/// A send's outcome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformSendOutcome {
    /// The send's activity row id; a retry's of a send that landed, that
    /// send's.
    pub id: String,
    /// Until it is `Done` its amount; then what it took as the balances
    /// show it: its inputs and, unless the amount paid it, the fee as the
    /// fee source's fall shows it, or the estimate when `estimated`. A
    /// deposit to the fee source while the send settled hides that much of
    /// the fee, so the gross debit can be larger: an "about" figure.
    pub credits: u64,
    /// The amount it sends (for Max, before the fee).
    pub amount_credits: u64,
    /// Max: the amount paid the fee.
    pub fee_from_amount: bool,
    /// The recipient; for a group's `Done`, `None` unless every member
    /// named it.
    pub to: Option<String>,
    /// As [`MoveToCoreOutcome::state`]; `Replaced` when its identical retry
    /// executed in its place.
    pub state: PlatformActivityState,
    /// It may still execute (`Pending`, or `Failed` by height): the
    /// recipient may still be paid, once, and only its retry may follow.
    pub may_land: bool,
    /// Done: the fee taken from the fee source as the balances show it;
    /// `None` when the amount paid it (Max) or the balances hide it.
    pub fee_credits: Option<u64>,
    /// Done: `credits` counts the fee estimate (`fee_credits` `None`).
    pub estimated: bool,
    /// As [`PlatformActivity::unattributed`].
    pub unattributed: bool,
}

/// What moving credits from the Platform addresses into Shielded takes, at
/// the network's protocol version (C-routes C1-4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformShieldQuote {
    /// The note's value: what the shielded balance gains.
    pub credits: u64,
    /// The pool's flat fee, claimed on input 0 with its share.
    pub pool_fee_credits: u64,
    /// What input 0 keeps unclaimed: Platform takes the fee it meters from
    /// it at execution, with no cap, so the fee is "about".
    pub fee_reserve_credits: u64,
    /// `credits + pool_fee_credits + fee_reserve_credits`: the planned
    /// debit, the grant's cap.
    pub debit_credits: u64,
    /// The addresses the shield takes from and what each is claimed for,
    /// in `PlatformAddress` order: input 0, the address the fee comes from,
    /// first, its claim with the pool fee. The claims less the pool fee
    /// total `credits`; Drive debits the value and the fee it meters, and
    /// leaves the pool fee's claim on input 0.
    pub inputs: Vec<PlatformAddressRow>,
    /// What to authorize: no duffs, `debit_credits` credits.
    pub grant: GrantRequest,
}

/// A move from the Platform addresses into Shielded (C-routes C1a): its
/// `toShielded` activity row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformShieldOutcome {
    /// Its `toShielded` activity row's id.
    pub id: String,
    /// The note's value: what the shielded balance gains once the scan
    /// sees it.
    pub credits: u64,
    /// The fee its inputs' balances show it took, once done; `None` before
    /// (the quote's `pool_fee_credits` is the estimate).
    pub fee_credits: Option<u64>,
    /// `Done` once a proved read shows every input at its signed nonce;
    /// `Pending` until then (Platform's answer is no such proof).
    pub state: PlatformActivityState,
    /// It may still execute: nothing else moves these credits meanwhile.
    pub may_land: bool,
}

/// What "Add from Dash wallet" of `duffs` costs and adds, at the network's
/// protocol version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformFundQuote {
    /// The asset lock's value.
    pub duffs: u64,
    /// The asset lock transaction's fee bound.
    pub fee_duffs: u64,
    /// `duffs + fee_duffs`: what leaves the Core balance at most.
    pub total_duffs: u64,
    /// Platform's fee estimate for the apply (dpp's minimum fee for one
    /// output), taken from the lock's credits. Platform takes the fee it
    /// meters.
    pub fee_credits: u64,
    /// About what the Platform address gains: the lock's credits less
    /// `fee_credits`.
    pub credits: u64,
    /// The wallet's Platform receive address the apply pays (bech32m).
    pub to: String,
    /// What to authorize: `total_duffs` duffs, no credits.
    pub grant: GrantRequest,
    /// A Core Max's (`FundAmount::All`): `total_duffs` is then the coins'
    /// sum and `duffs` the lock's value at least, the fee out of it.
    pub max: Option<super::credits::CoreMax>,
}

/// Where an "Add from Dash wallet" stands when the call returns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PlatformFundState {
    /// Platform took the lock: `credits` are on the Platform address.
    Applied { credits: u64 },
    /// The lock is out with no proof yet; `resume_platform_fund` applies it.
    ProofWaiting,
    /// The lock has its proof and this apply was refused before its
    /// transition was signed, with `error` (a code): nothing of this attempt
    /// reached Platform. `resume_platform_fund` tries again.
    NotApplied { error: String },
    /// The apply may have executed, unproved: the apply failed after its
    /// transition was signed, and the lock stays pending
    /// (`consumption_unknown`, "Checking") until a proved apply, or Platform
    /// gave no proved answer whether it took the lock. Blocks no new fund.
    ConsumptionUnknown,
    /// Platform proves the lock used, by no proved apply of this call: no
    /// longer pending, its activity ended. An earlier call's apply, this
    /// one's whose answer was lost, or another device's with the same
    /// recovery phrase.
    AlreadyAdded,
}

/// An "Add from Dash wallet" outcome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformFundOutcome {
    /// The asset lock's txid (hex, display order).
    pub txid: String,
    pub state: PlatformFundState,
    /// Broadcast evidence while the transfer is pending.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_dispatch: Option<PendingDispatch>,
}

/// An "Add from Dash wallet" asset lock of this install not applied yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingPlatformFund {
    /// The asset lock's txid (hex, display order).
    pub txid: String,
    pub duffs: u64,
    /// The lock has its proof: `resume_platform_fund` applies it at once.
    pub proved: bool,
    /// The lock may already be applied ("Checking"): Platform said so
    /// without proof, or an apply failed after signing. Its credits may
    /// already be on the Platform address. Only a proved apply clears it; it
    /// blocks no new fund.
    pub consumption_unknown: bool,
    /// The recovery's state of the lock (§2.14): `tooSmall` and
    /// `unsupported` can't be finished in this version, so the host offers
    /// no Finish, and neither blocks a new fund.
    pub state: UnfinishedState,
}

impl DashPay {
    /// The Platform addresses' balance as the sync loop left it.
    pub async fn platform_addresses(&self) -> Result<PlatformAddressBalance, CreditsError> {
        self.on_wallet(move |session, manager, wallet| async move {
            Ok(platform_moves::balance(&session, &manager, &wallet, session.vault.network()).await)
        })
        .await
    }

    /// The Platform addresses' activity, the newest first: the balance
    /// changes the sync passes saw and the moves this wallet made. Settles
    /// a pending move first when Platform can tell. `network_not_open` when
    /// the session closes during the read, unless the read may settle a move
    /// or a fund, or is a restored wallet's first.
    pub async fn platform_activity(&self) -> Result<Vec<PlatformActivity>, CreditsError> {
        let wallet_id = self.wallet_id;
        self.on_wallet(move |session, manager, wallet| async move {
            let net = platform_moves::SdkMoves {
                sdk: manager.sdk_arc(),
                wallet: Arc::clone(&wallet),
            };
            platform_moves::shown_activity(&net, &session, &wallet, wallet_id).await
        })
        .await
    }

    /// Runs a sync pass of the Platform addresses now and waits for it.
    pub async fn sync_platform_addresses(&self) -> Result<PlatformAddressBalance, CreditsError> {
        let wallet_id = self.wallet_id;
        self.on_wallet(move |session, manager, wallet| async move {
            platform_moves::sync(&session, &manager, wallet_id).await?;
            Ok(platform_moves::balance(&session, &manager, &wallet, session.vault.network()).await)
        })
        .await
    }

    /// What moving `amount` of the Platform addresses' credits to the
    /// wallet's Core receive address takes and pays out.
    pub async fn move_to_core_quote(
        &self,
        amount: WithdrawAmount,
    ) -> Result<MoveToCoreQuote, CreditsError> {
        let wallet_id = self.wallet_id;
        self.on_wallet(move |session, manager, wallet| async move {
            let net = platform_moves::SdkMoves {
                sdk: manager.sdk_arc(),
                wallet: Arc::clone(&wallet),
            };
            platform_moves::quote(&net, &session, &wallet, wallet_id, amount).await
        })
        .await
    }

    /// Moves `amount` of the Platform addresses' credits to `to` (the
    /// quote's: one of the wallet's Core receiving addresses) under `grant`
    /// (a `PlatformOp` grant or a `PlatformAddressMove` lease). `exit_of`:
    /// the quote's, the held record this move is the exit of.
    pub async fn move_to_core(
        &self,
        amount: WithdrawAmount,
        to: String,
        exit_of: Option<String>,
        grant: String,
        progress_id: Option<u32>,
        purpose: super::MovePurpose,
    ) -> Result<MoveToCoreOutcome, CreditsError> {
        let (wallet_id, asked) = (self.wallet_id, std::time::Instant::now());
        let call = async {
            self.session.refuse_platform_funds(wallet_id)?;
            self.on_wallet(move |session, manager, wallet| async move {
                let net = platform_moves::SdkMoves {
                    sdk: manager.sdk_arc(),
                    wallet: Arc::clone(&wallet),
                };
                let ask = (
                    amount.to_sign()?,
                    (to.as_str(), purpose),
                    exit_of.as_deref(),
                );
                platform_moves::move_to_core(&net, &session, &wallet, wallet_id, ask, &grant).await
            })
            .await
        };
        let call = async {
            match purpose {
                super::MovePurpose::Own => move_progress::limited(&self.session, call).await,
                super::MovePurpose::Payment => call.await,
            }
        };
        let moved =
            move_progress::report_credits(&self.session, wallet_id, progress_id, call, |outcome| {
                if outcome.state == PlatformActivityState::Done && !outcome.unattributed {
                    MoveProgressStatus::Done
                } else {
                    MoveProgressStatus::Pending
                }
            })
            .await?;
        self.session.payment_moved(wallet_id, purpose, asked);
        Ok(moved)
    }

    /// What cancelling the held move or contact payment `of` takes (#762).
    pub async fn platform_cancel_quote(
        &self,
        of: String,
    ) -> Result<PlatformCancelQuote, CreditsError> {
        let wallet_id = self.wallet_id;
        self.on_wallet(move |session, manager, wallet| async move {
            let net = platform_moves::SdkMoves {
                sdk: manager.sdk_arc(),
                wallet: Arc::clone(&wallet),
            };
            platform_moves::cancel_quote(&net, &session, &wallet, wallet_id, &of).await
        })
        .await
    }

    /// Cancels the held move or contact payment `of` under `grant` (a
    /// `PlatformOp` grant or a `PlatformAddressMove` lease): its inputs at
    /// its nonces to `to`, the quote's own Platform address. Settled by the
    /// held record's withdrawal document: only one of the two executes.
    pub async fn platform_cancel(
        &self,
        of: String,
        to: String,
        grant: String,
    ) -> Result<PlatformSendOutcome, CreditsError> {
        self.session.refuse_platform_funds(self.wallet_id)?;
        let wallet_id = self.wallet_id;
        self.on_wallet(move |session, manager, wallet| async move {
            let net = platform_moves::SdkMoves {
                sdk: manager.sdk_arc(),
                wallet: Arc::clone(&wallet),
            };
            let ask = (of.as_str(), to.as_str());
            platform_moves::cancel(&net, &session, &wallet, wallet_id, ask, &grant).await
        })
        .await
    }

    /// The wallet's Platform receive address: the lowest unused one of the
    /// payment account, the same until a sync pass sees it funded. No
    /// vault, no network.
    pub async fn platform_receive_address(&self) -> Result<PlatformReceiveAddress, CreditsError> {
        let (cancel, start) = read_handles();
        let read = self.on_wallet(move |session, manager, wallet| {
            abortable(start, async move {
                if !session.platform.enabled() {
                    return Err(PlatformError::FeatureOff {
                        feature: "platform".into(),
                    }
                    .into());
                }
                let net = platform_moves::SdkMoves {
                    sdk: manager.sdk_arc(),
                    wallet: Arc::clone(&wallet),
                };
                Ok(platform_moves::receive_address(
                    &net,
                    &session,
                    &wallet,
                    session.vault.network(),
                )
                .await?)
            })
        });
        bounded(read_budget(&self.session), &cancel, read).await
    }

    /// What sending `amount` of the Platform addresses' credits to the
    /// Platform address `to` takes; `retry_of`, the send it retries on its
    /// stored terms (the result sheet's "Retry this payment").
    pub async fn platform_send_quote(
        &self,
        to: String,
        amount: WithdrawAmount,
        retry_of: Option<String>,
    ) -> Result<PlatformSendQuote, CreditsError> {
        let wallet_id = self.wallet_id;
        let read = self.on_wallet(move |session, manager, wallet| async move {
            let net = platform_moves::SdkMoves {
                sdk: manager.sdk_arc(),
                wallet: Arc::clone(&wallet),
            };
            let ask = (to.as_str(), amount, retry_of.as_deref());
            platform_moves::send_quote(&net, &session, &wallet, wallet_id, ask).await
        });
        interactive(quote_budget(&self.session), read).await
    }

    /// The grant the quoted send `operation` takes: no duffs, and its
    /// quote's `credits` (the planned debit) as the credit cap. dw-app's
    /// `authorize_platform_send` issues it and then binds it to the
    /// operation ([`Self::platform_send_bind`]), so it pays that operation
    /// alone. An unknown or sent operation is `invalid_argument`.
    pub async fn platform_send_grant(
        &self,
        operation: String,
    ) -> Result<GrantRequest, CreditsError> {
        let max_credits = (self.session.platform.send_ops).cap(&operation, self.wallet_id)?;
        Ok(GrantRequest {
            max_duffs: 0,
            max_credits,
        })
    }

    /// Binds `grant`, which `authorize_platform_send` has just issued for
    /// the quoted send `operation`, to it: `platform_send` pays the
    /// operation under that grant only. Returns the grant an earlier bind
    /// made, for the host to revoke. An unknown or sent operation is
    /// `invalid_argument`.
    pub async fn platform_send_bind(
        &self,
        operation: String,
        grant: String,
    ) -> Result<Option<String>, CreditsError> {
        Ok((self.session.platform.send_ops).bind(&operation, self.wallet_id, &grant)?)
    }

    /// Sends the quoted `operation` (its recipient and amount) under
    /// `grant`, the fresh grant `authorize_platform_send` issued for it (no lease;
    /// any other grant is `platform.grant_invalid` and stays unused).
    pub async fn platform_send(
        &self,
        operation: String,
        grant: String,
        tip: Option<TipBinding>,
        payee: Option<KnownPayee>,
        accept_earlier: Vec<String>,
    ) -> Result<PlatformSendOutcome, CreditsError> {
        #[cfg(all(debug_assertions, feature = "test-support"))]
        {
            let held = self.session.hold_platform_send.lock().unwrap().take();
            if let Some((reached, release)) = held {
                let _ = reached.send(());
                let _ = release.await;
            }
        }
        self.session.refuse_platform_funds(self.wallet_id)?;
        let wallet_id = self.wallet_id;
        // A retry pays no second time: it is the held send itself.
        let retries = (self.session.platform.send_ops).retries(&operation, wallet_id);
        let payee = (payee.filter(|_| !retries))
            .map(|payee| payee.parse(&self.session, &accept_earlier))
            .transpose()?;
        self.on_wallet(move |session, manager, wallet| async move {
            let net = platform_moves::SdkMoves {
                sdk: manager.sdk_arc(),
                wallet: Arc::clone(&wallet),
            };
            let paid = (payee.as_ref()).map(|p| (p.to().clone(), p.accepted().to_vec()));
            let admitted = match payee {
                Some(payee) => super::admit_payee(&session, wallet_id, payee).await?,
                None => Default::default(),
            };
            let sent = platform_moves::send(
                &net,
                &session,
                &wallet,
                wallet_id,
                &operation,
                &grant,
                tip.as_ref(),
            )
            .await?;
            if sent.state == super::PlatformActivityState::Done
                && let Some((to, accepted)) = paid
            {
                let past = admitted.on_record();
                super::payee_paid(&session, wallet_id, &to, &accepted, &past).await;
            }
            Ok(sent)
        })
        .await
    }

    /// What moving `amount` of the Platform addresses' credits into the
    /// wallet's own shielded account takes: the pool's gates first, then
    /// one proved read of the addresses, the hold and the input-0 plan.
    pub async fn platform_shield_quote(
        &self,
        amount: WithdrawAmount,
    ) -> Result<PlatformShieldQuote, CreditsError> {
        let wallet_id = self.wallet_id;
        self.on_wallet(move |session, manager, wallet| async move {
            shielded_pool::session_keyset_closed(&session)?;
            let lib = shielded_pool::PwShielded::open(&session, wallet_id).await?;
            let version = shielded_pool::platform_shield_gate(&lib).await?;
            let net = platform_moves::SdkMoves {
                sdk: manager.sdk_arc(),
                wallet: Arc::clone(&wallet),
            };
            let ask = (version, amount);
            platform_moves::shield_quote(&net, &session, &wallet, wallet_id, ask).await
        })
        .await
    }

    /// Moves `amount` of the Platform addresses' credits into the wallet's
    /// own shielded account in one Shield transition, under a
    /// `PlatformAddressMove` lease begun from `grant`: the pool's gates
    /// first (by protocol version only, on every network), then the move's
    /// read, hold, plan, record before signing and settlement by the
    /// inputs' proved nonces. `progress_id` names the move for
    /// [`DashPay::cancel_move_check`].
    pub async fn platform_shield(
        &self,
        amount: WithdrawAmount,
        grant: String,
        progress_id: Option<u32>,
    ) -> Result<PlatformShieldOutcome, CreditsError> {
        let wallet_id = self.wallet_id;
        let call = self.on_wallet(move |session, manager, wallet| async move {
            shielded_pool::session_keyset_closed(&session)?;
            let lib = shielded_pool::PwShielded::open(&session, wallet_id).await?;
            shielded_pool::platform_shield_gate(&lib).await?;
            let to = shielded_pool::own_payment_address(&lib).await?;
            let net = platform_moves::SdkMoves {
                sdk: manager.sdk_arc(),
                wallet: Arc::clone(&wallet),
            };
            let ask = (amount.to_sign()?, to);
            platform_moves::shield(&net, &session, &wallet, wallet_id, ask, &grant).await
        });
        let call = move_progress::limited(&self.session, call);
        move_progress::report_credits(&self.session, wallet_id, progress_id, call, |outcome| {
            if outcome.state == PlatformActivityState::Done {
                MoveProgressStatus::Done
            } else {
                MoveProgressStatus::Pending
            }
        })
        .await
    }

    /// What adding `amount` of the Core balance to the wallet's Platform
    /// receive address costs and adds.
    pub async fn platform_fund_quote(
        &self,
        amount: FundAmount,
    ) -> Result<PlatformFundQuote, CreditsError> {
        let wallet = self.wallet_id;
        platform_fund::on_lib(
            &self.session,
            wallet,
            false,
            move |session, lib| async move {
                platform_fund::quote(&session, wallet, &lib, amount).await
            },
        )
        .await
    }

    /// "Add from Dash wallet": an asset lock of `amount` from the Core
    /// balance under a `PlatformAddressFund` lease begun from `grant`, then
    /// Platform's AddressFundingFromAssetLock of it to the wallet's Platform
    /// receive address. `QuotedAll` locks the final coins of the funding accounts.
    pub async fn platform_fund(
        &self,
        amount: FundAmount,
        grant: String,
        progress_id: Option<u32>,
    ) -> Result<PlatformFundOutcome, CreditsError> {
        let wallet = self.wallet_id;
        let call = platform_fund::on_lib(
            &self.session,
            wallet,
            true,
            move |session, lib| async move {
                platform_fund::fund(&session, wallet, &lib, amount, &grant).await
            },
        );
        let call = move_progress::limited(&self.session, call);
        move_progress::report_credits(
            &self.session,
            wallet,
            progress_id,
            call,
            platform_fund::progress_outcome,
        )
        .await
    }

    /// This install's "Add from Dash wallet" locks not applied yet.
    pub async fn pending_platform_funds(&self) -> Result<Vec<PendingPlatformFund>, CreditsError> {
        let wallet = self.wallet_id;
        platform_fund::on_lib(
            &self.session,
            wallet,
            false,
            move |session, lib| async move { platform_fund::pending(&session, wallet, &lib).await },
        )
        .await
    }

    /// Applies the pending fund lock `txid` again ("Pending — finish",
    /// "Check again"): the same outpoint, never a new lock.
    pub async fn resume_platform_fund(
        &self,
        txid: String,
        grant: String,
        progress_id: Option<u32>,
    ) -> Result<PlatformFundOutcome, CreditsError> {
        let wallet = self.wallet_id;
        let call = platform_fund::on_lib(
            &self.session,
            wallet,
            true,
            move |session, lib| async move {
                platform_fund::resume(&session, wallet, &lib, &txid, &grant).await
            },
        );
        move_progress::report_credits(
            &self.session,
            wallet,
            progress_id,
            call,
            platform_fund::progress_outcome,
        )
        .await
    }
}
