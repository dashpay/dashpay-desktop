//! Credits: the cost table, top-up and withdraw, each with a quote, and
//! the transfer to the wallet's own Platform address.

use dw_engine::platform as engine;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::flows::GrantRequest;
use super::platform_addresses::{PlatformActivityState, PlatformAddressRow};
use crate::dto::mirror_enum;
use crate::dto::platform::DispatchStateName;

/// Credit costs of the DashPay actions at the network's protocol version,
/// for "≈ N contact requests" and the low-credit warnings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CostTable {
    /// The protocol version priced.
    pub protocol_version: u32,
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub contact_request: u64,
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub profile_update: u64,
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub contact_info: u64,
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub enable_dashpay_keys: u64,
    /// Credits one duff buys.
    pub credits_per_duff: u64,
    /// What a top-up's lock must hold before Platform processes it, in
    /// credits. Not the fee charged, which is metered and has been far
    /// lower.
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub top_up_fee: u64,
    pub top_up_min_duffs: u64,
    /// What a Platform address must hold besides the amount to pay a
    /// top-up of it by itself, in credits: a top-up from Shielded moves it
    /// along.
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub platform_top_up_reserve: u64,
    /// At or below this balance the credits are low.
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub low_credits: u64,
    /// Below this balance the credits are depleted.
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub empty_credits: u64,
}

impl From<engine::CostTable> for CostTable {
    fn from(c: engine::CostTable) -> Self {
        let engine::CostTable {
            protocol_version,
            contact_request,
            profile_update,
            contact_info,
            enable_dashpay_keys,
            credits_per_duff,
            top_up_fee,
            top_up_min_duffs,
            platform_top_up_reserve,
            low_credits,
            empty_credits,
        } = c;
        CostTable {
            protocol_version,
            contact_request,
            profile_update,
            contact_info,
            enable_dashpay_keys,
            credits_per_duff,
            top_up_fee,
            top_up_min_duffs,
            platform_top_up_reserve,
            low_credits,
            empty_credits,
        }
    }
}

/// Where an identity's credit balance stands against the cost table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum CreditLevelName {
    Ok,
    /// "Your credit balance is low".
    Low,
    /// "Your credit balance is fully depleted".
    Empty,
}

mirror_enum!(engine::CreditLevel => CreditLevelName { Ok, Low, Empty });

/// What a top-up of some duffs costs and buys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct TopUpQuote {
    pub fee_duffs: u64,
    /// The duffs plus `feeDuffs`: what the grant must cover.
    pub total_duffs: u64,
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub credits: u64,
    pub grant: GrantRequest,
}

impl From<engine::TopUpQuote> for TopUpQuote {
    fn from(q: engine::TopUpQuote) -> Self {
        let engine::TopUpQuote {
            fee_duffs,
            total_duffs,
            credits,
            grant,
        } = q;
        TopUpQuote {
            fee_duffs,
            total_duffs,
            credits,
            grant: grant.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct TopUpOutcome {
    /// The asset lock's txid (hex).
    pub txid: String,
    pub state: TopUpState,
}

impl From<engine::TopUpOutcome> for TopUpOutcome {
    fn from(o: engine::TopUpOutcome) -> Self {
        let engine::TopUpOutcome { txid, state } = o;
        TopUpOutcome {
            txid,
            state: state.into(),
        }
    }
}

/// Where a top-up's asset lock stands; past the funding nothing is lost
/// (`pendingTopUps`, `resumeTopUp`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum TopUpState {
    /// Platform added the credits. `balance` is the new balance;
    /// `creditsAdded` the rise, `null` when not measured.
    Applied {
        #[ts(type = "string | null")]
        #[serde(with = "crate::dto::credits::option")]
        credits_added: Option<u64>,
        #[ts(type = "string | null")]
        #[serde(with = "crate::dto::credits::option")]
        balance: Option<u64>,
    },
    /// The lock was applied before, with proof: nothing was added now.
    /// `balance` is read afresh.
    AlreadyApplied {
        #[ts(type = "string | null")]
        #[serde(with = "crate::dto::credits::option")]
        balance: Option<u64>,
    },
    /// Platform answered "already consumed" without proof: nothing was added
    /// now, and the lock stays pending (`consumptionUnknown`) until a proved
    /// apply or `resolveTopUp`. `balance` is read afresh.
    ConsumptionUnknown {
        #[ts(type = "string | null")]
        #[serde(with = "crate::dto::credits::option")]
        balance: Option<u64>,
    },
    /// The lock waits for its proof.
    ProofWaiting,
    /// Applying the proved lock failed with `error` (a code).
    NotApplied { error: String },
}

impl From<engine::TopUpState> for TopUpState {
    fn from(s: engine::TopUpState) -> Self {
        use engine::TopUpState as S;
        match s {
            S::Applied {
                credits_added,
                balance,
            } => TopUpState::Applied {
                credits_added,
                balance,
            },
            S::AlreadyApplied { balance } => TopUpState::AlreadyApplied { balance },
            S::ConsumptionUnknown { balance } => TopUpState::ConsumptionUnknown { balance },
            S::ProofWaiting => TopUpState::ProofWaiting,
            S::NotApplied { error } => TopUpState::NotApplied { error },
        }
    }
}

/// A top-up lock of the wallet that Platform has not taken yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PendingTopUp {
    /// The asset lock's txid (hex).
    pub txid: String,
    /// The identity it tops up (Base58), when known.
    pub identity: Option<String>,
    pub identity_index: u32,
    pub duffs: u64,
    /// It has its proof: `resumeTopUp` applies it at once.
    pub proved: bool,
    /// A lock a top-up of this wallet funded, final, whose consumption by
    /// Platform is unknown: it blocks the identity's top-ups until
    /// `resumeTopUp` applies it with proof or `resolveTopUp`.
    pub consumption_unknown: bool,
    /// Platform proved it unused since, whatever a call was answered
    /// before: nothing was added yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub proved_unused: Option<bool>,
}

impl From<engine::PendingTopUp> for PendingTopUp {
    fn from(p: engine::PendingTopUp) -> Self {
        let engine::PendingTopUp {
            txid,
            identity,
            identity_index,
            duffs,
            proved,
            consumption_unknown,
            proved_unused,
        } = p;
        PendingTopUp {
            txid,
            identity,
            identity_index,
            duffs,
            proved,
            consumption_unknown,
            proved_unused: proved_unused.then_some(true),
        }
    }
}

/// A top-up funding of the wallet whose outcome is unknown: it refuses the
/// identity's next top-up until it settles or Tools ▸ Repair resolves it
/// (`resolveStuckFunding` with `step`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct StuckTopUpFunding {
    /// `topup/<identityIndex>-<k>/funding`.
    pub step: String,
    pub identity_index: u32,
    /// The identity it tops up (Base58), when known.
    pub identity: Option<String>,
    /// `maybeSent` or `willBeSent`.
    pub state: DispatchStateName,
    /// Its lock's txid while the top-up that signed it runs: a pending
    /// top-up with nothing to repair.
    pub worked_on: Option<String>,
    /// The top-up still runs, or writes down that it sent nothing: while
    /// `workedOn` is null too, `state` says nothing of its outcome.
    pub running: bool,
}

impl From<engine::StuckTopUpFunding> for StuckTopUpFunding {
    fn from(s: engine::StuckTopUpFunding) -> Self {
        let engine::StuckTopUpFunding {
            step,
            identity_index,
            identity,
            state,
            worked_on,
            running,
        } = s;
        StuckTopUpFunding {
            step,
            identity_index,
            identity,
            state: state.into(),
            worked_on,
            running,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum WithdrawAmount {
    /// The balance less the fee reserve; for quotes only.
    All,
    Credits {
        #[ts(type = "string")]
        #[serde(with = "crate::dto::credits")]
        credits: u64,
    },
    /// Everything as its quote showed it, to sign: what moves, and the cap
    /// of the quote's grant. Anything else by then is
    /// `credits.quote_changed`.
    QuotedAll {
        #[ts(type = "string")]
        #[serde(with = "crate::dto::credits")]
        credits: u64,
        #[ts(type = "string")]
        #[serde(with = "crate::dto::credits")]
        max_credits: u64,
    },
}

impl From<WithdrawAmount> for engine::WithdrawAmount {
    fn from(a: WithdrawAmount) -> Self {
        match a {
            WithdrawAmount::All => engine::WithdrawAmount::All,
            WithdrawAmount::Credits { credits } => engine::WithdrawAmount::Credits { credits },
            WithdrawAmount::QuotedAll {
                credits,
                max_credits,
            } => engine::WithdrawAmount::QuotedAll {
                credits,
                max_credits,
            },
        }
    }
}

/// What a withdrawal takes and pays out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct WithdrawQuote {
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub credits: u64,
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub fee_credits: u64,
    pub expected_duffs: u64,
    pub grant: GrantRequest,
}

impl From<engine::WithdrawQuote> for WithdrawQuote {
    fn from(q: engine::WithdrawQuote) -> Self {
        let engine::WithdrawQuote {
            credits,
            fee_credits,
            expected_duffs,
            grant,
        } = q;
        WithdrawQuote {
            credits,
            fee_credits,
            expected_duffs,
            grant: grant.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct WithdrawOutcome {
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub credits: u64,
    pub expected_duffs: Option<u64>,
    /// The identity's balance after, proved; `null` when the withdrawal was
    /// read back rather than answered.
    #[ts(type = "string | null")]
    #[serde(with = "crate::dto::credits::option")]
    pub remaining_credits: Option<u64>,
    /// The withdrawal's document (Base58), as `creditsWithdrawals` lists it.
    pub withdrawal: String,
    /// What `creditsWithdrawalReceived` takes once the page has this answer.
    pub receipt: String,
}

impl From<(engine::WithdrawOutcome, String)> for WithdrawOutcome {
    fn from((o, receipt): (engine::WithdrawOutcome, String)) -> Self {
        let engine::WithdrawOutcome {
            credits,
            expected_duffs,
            remaining_credits,
            withdrawal,
        } = o;
        WithdrawOutcome {
            credits,
            expected_duffs,
            remaining_credits,
            withdrawal,
            receipt,
        }
    }
}

/// What moving credits to the wallet's own Platform address takes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct WithdrawToPlatformQuote {
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub credits: u64,
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub fee_credits: u64,
    /// The wallet's Platform receive address (bech32m).
    pub to: String,
    pub grant: GrantRequest,
}

impl From<engine::WithdrawToPlatformQuote> for WithdrawToPlatformQuote {
    fn from(q: engine::WithdrawToPlatformQuote) -> Self {
        let engine::WithdrawToPlatformQuote {
            credits,
            fee_credits,
            to,
            grant,
        } = q;
        WithdrawToPlatformQuote {
            credits,
            fee_credits,
            to,
            grant: grant.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct WithdrawToPlatformOutcome {
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub credits: u64,
    /// The address paid (bech32m).
    pub to: String,
    /// The identity's balance after, from Platform's answer; `null` when it
    /// gave none. Shown only.
    #[ts(type = "string | null")]
    #[serde(with = "crate::dto::credits::option")]
    pub remaining_credits: Option<u64>,
    /// Platform's hash of the transition (hex).
    pub transition: String,
    /// What `creditsWithdrawalReceived` takes once the page has this answer.
    pub receipt: String,
}

impl From<(engine::WithdrawToPlatformOutcome, String)> for WithdrawToPlatformOutcome {
    fn from((o, receipt): (engine::WithdrawToPlatformOutcome, String)) -> Self {
        let engine::WithdrawToPlatformOutcome {
            credits,
            to,
            remaining_credits,
            transition,
        } = o;
        WithdrawToPlatformOutcome {
            credits,
            to,
            remaining_credits,
            transition,
            receipt,
        }
    }
}

/// What topping an identity up from the Platform addresses takes. Show
/// `credits + feeCredits` ("about"); `debitCredits` is the grant's cap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct TopUpFromPlatformQuote {
    /// What the identity gains.
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub credits: u64,
    /// The fee estimate (dpp's minimum), taken from the first input.
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub fee_credits: u64,
    /// `credits` and the most the fee can take (a bound on the fee
    /// Platform meters): the grant's cap, shown as "Total, up to".
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub debit_credits: u64,
    /// Each address with its claim, the fee's address first.
    pub inputs: Vec<PlatformAddressRow>,
    pub grant: GrantRequest,
}

impl From<engine::TopUpFromPlatformQuote> for TopUpFromPlatformQuote {
    fn from(q: engine::TopUpFromPlatformQuote) -> Self {
        let engine::TopUpFromPlatformQuote {
            credits,
            fee_credits,
            debit_credits,
            inputs,
            grant,
        } = q;
        TopUpFromPlatformQuote {
            credits,
            fee_credits,
            debit_credits,
            inputs: inputs.into_iter().map(Into::into).collect(),
            grant: grant.into(),
        }
    }
}

/// A top-up from the Platform addresses as the call left it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct TopUpFromPlatformOutcome {
    /// Its `toIdentity` activity row's id.
    pub id: String,
    /// What the identity gains.
    #[ts(type = "string")]
    #[serde(with = "crate::dto::credits")]
    pub credits: u64,
    /// Once done, the fee its inputs' proved balances show.
    #[ts(type = "string | null")]
    #[serde(with = "crate::dto::credits::option")]
    pub fee_credits: Option<u64>,
    /// `done` only on the inputs' proved nonces; `pending` holds the next
    /// move.
    pub state: PlatformActivityState,
    /// It may still go through: it holds the Platform balance.
    pub may_land: bool,
    /// The identity's balance from Platform's answer; shown only.
    #[ts(type = "string | null")]
    #[serde(with = "crate::dto::credits::option")]
    pub balance: Option<u64>,
}

impl From<engine::TopUpFromPlatformOutcome> for TopUpFromPlatformOutcome {
    fn from(o: engine::TopUpFromPlatformOutcome) -> Self {
        let engine::TopUpFromPlatformOutcome {
            id,
            credits,
            fee_credits,
            state,
            may_land,
            balance,
        } = o;
        TopUpFromPlatformOutcome {
            id,
            credits,
            fee_credits,
            state: state.into(),
            may_land,
            balance,
        }
    }
}

/// Where a withdrawal stands on Platform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum WithdrawalStatusName {
    /// Waiting for Platform to sign its asset unlock.
    Queued,
    Pooled,
    /// Sent to Core.
    Broadcasted,
    /// Mined on Core: the duffs arrived.
    Complete,
    /// Core never took it; Platform signs it again.
    Expired,
    /// Terminal: never mined, and Platform keeps the credits.
    Failed,
    Unknown,
}

mirror_enum!(engine::WithdrawalStatus => WithdrawalStatusName {
    Queued, Pooled, Broadcasted, Complete, Expired, Failed, Unknown
});

/// One of an identity's withdrawals on Platform.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct Withdrawal {
    /// The withdrawal document's id (Base58).
    pub id: String,
    /// `null` when the document's amount does not read.
    #[ts(type = "string | null")]
    #[serde(with = "crate::dto::credits::option")]
    pub credits: Option<u64>,
    /// What reaches the address, by Platform's conversion.
    pub expected_duffs: Option<u64>,
    /// The address paid, when it reads as one of the network.
    pub to: Option<String>,
    pub status: WithdrawalStatusName,
    /// Unix milliseconds.
    pub created_at: Option<u64>,
    pub updated_at: Option<u64>,
}

impl From<engine::Withdrawal> for Withdrawal {
    fn from(w: engine::Withdrawal) -> Self {
        let engine::Withdrawal {
            id,
            credits,
            expected_duffs,
            to,
            status,
            created_at,
            updated_at,
        } = w;
        Withdrawal {
            id,
            credits,
            expected_duffs,
            to,
            status: status.into(),
            created_at,
            updated_at,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn withdraw_amounts_parse_credits_from_strings() {
        let a: WithdrawAmount =
            serde_json::from_str(r#"{"kind":"credits","credits":"100000000000"}"#).unwrap();
        assert_eq!(
            engine::WithdrawAmount::from(a),
            engine::WithdrawAmount::Credits {
                credits: 100_000_000_000
            }
        );
        let a: WithdrawAmount = serde_json::from_str(r#"{"kind":"all"}"#).unwrap();
        assert_eq!(engine::WithdrawAmount::from(a), engine::WithdrawAmount::All);
        let a: WithdrawAmount =
            serde_json::from_str(r#"{"kind":"quotedAll","credits":"5","maxCredits":"6"}"#).unwrap();
        assert_eq!(
            engine::WithdrawAmount::from(a),
            engine::WithdrawAmount::QuotedAll {
                credits: 5,
                max_credits: 6
            }
        );
        assert!(
            serde_json::from_str::<WithdrawAmount>(r#"{"kind":"credits","credits":5}"#).is_err()
        );
    }

    #[test]
    fn top_up_states_carry_credits_as_strings() {
        let o = TopUpOutcome::from(engine::TopUpOutcome {
            txid: "ab".into(),
            state: engine::TopUpState::Applied {
                credits_added: Some(4_900_000_000),
                balance: None,
            },
        });
        assert_eq!(
            serde_json::to_value(o).unwrap(),
            serde_json::json!({
                "txid": "ab",
                "state": {"kind": "applied", "creditsAdded": "4900000000", "balance": null},
            })
        );
        let s = TopUpState::from(engine::TopUpState::NotApplied {
            error: "platform.unavailable".into(),
        });
        assert_eq!(
            serde_json::to_value(s).unwrap(),
            serde_json::json!({"kind": "notApplied", "error": "platform.unavailable"})
        );
        let s = TopUpState::from(engine::TopUpState::AlreadyApplied { balance: Some(7) });
        assert_eq!(
            serde_json::to_value(s).unwrap(),
            serde_json::json!({"kind": "alreadyApplied", "balance": "7"})
        );
    }

    #[test]
    fn quotes_mix_duffs_numbers_and_credit_strings() {
        let q = WithdrawQuote::from(engine::WithdrawQuote {
            credits: 5_000_000_000_000_000_000,
            fee_credits: 3,
            expected_duffs: 49,
            grant: engine::GrantRequest {
                max_duffs: 0,
                max_credits: 9,
            },
        });
        assert_eq!(
            serde_json::to_value(q).unwrap(),
            serde_json::json!({
                "credits": "5000000000000000000",
                "feeCredits": "3",
                "expectedDuffs": 49,
                "grant": {"maxDuffs": 0, "maxCredits": "9"},
            })
        );
    }

    #[test]
    fn a_transfer_to_platform_carries_credits_as_strings() {
        let q = WithdrawToPlatformQuote::from(engine::WithdrawToPlatformQuote {
            credits: 5_000_000_000_000_000_000,
            fee_credits: 3,
            to: "tdash1k".into(),
            grant: engine::GrantRequest {
                max_duffs: 0,
                max_credits: 9,
            },
        });
        assert_eq!(
            serde_json::to_value(q).unwrap(),
            serde_json::json!({
                "credits": "5000000000000000000",
                "feeCredits": "3",
                "to": "tdash1k",
                "grant": {"maxDuffs": 0, "maxCredits": "9"},
            })
        );
        let o = engine::WithdrawToPlatformOutcome {
            credits: 7,
            to: "tdash1k".into(),
            remaining_credits: None,
            transition: "ab".into(),
        };
        let o = WithdrawToPlatformOutcome::from((o, "a/1/b".into()));
        assert_eq!(
            serde_json::to_value(o).unwrap(),
            serde_json::json!({
                "credits": "7",
                "to": "tdash1k",
                "remainingCredits": null,
                "transition": "ab",
                "receipt": "a/1/b",
            })
        );
    }
}
